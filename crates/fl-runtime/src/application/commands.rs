use super::*;
use fl_domain::ids::{IntentId, ProblemId};
use fl_engine::modes::{ConfirmedTest, ModeEffects, ModeFault, SyntheticEvent};

impl<C: Send + 'static> Application<C> {
    pub fn mode(&self) -> Mode {
        self.modes.current()
    }

    pub fn change_mode(&mut self, desired: Option<Mode>) -> Result<(), ModeFault> {
        let pipeline = self
            .pipeline
            .as_mut()
            .ok_or(ModeFault::ExecutionSuppressed)?;
        if self.stopping || self.log_only && desired == Some(Mode::Live) {
            return Err(ModeFault::ExecutionSuppressed);
        }
        let effects = match desired {
            Some(mode) => self.modes.set_mode(mode, pipeline, &mut self.arbiter)?,
            None if self.log_only => {
                self.modes
                    .set_mode(Mode::LogOnly, pipeline, &mut self.arbiter)?
            }
            None => self.modes.resume(pipeline, &mut self.arbiter),
        };
        self.apply_modes(effects);
        self.bump();
        Ok(())
    }

    pub(super) fn apply_modes(&mut self, effects: ModeEffects) {
        self.handle(effects.execution.into_iter().map(Work::Effect));
        for (mode, outputs) in effects.deferred.into_iter().flatten() {
            self.mode_runs(mode, outputs);
        }
    }

    pub fn preview(&self, mut event: SyntheticEvent) -> Result<Vec<Value>, ModeFault> {
        event.local_time = event.local_time.or_else(|| self.local_time());
        let live = self
            .pipeline
            .as_ref()
            .ok_or(ModeFault::ExecutionSuppressed)?;
        let game = event.game;
        let mut ids = self.sessions.get(&game).into_iter().flatten();
        let session = match (ids.next(), ids.next()) {
            (Some(id), None) => SessionSnapshot::Verified {
                id: *id,
                game,
                context: self.observed.current(game, *id).game_context,
            },
            (None, _) => SessionSnapshot::NoSession,
            _ => SessionSnapshot::Ambiguous,
        };
        let simulated = matches!(session, SessionSnapshot::NoSession);
        let now = self.clock.now();
        let outputs = self
            .modes
            .dry_run(event, session, now, live)
            .deferred
            .into_iter()
            .flatten()
            .flat_map(|(_, runs)| runs);
        Ok(self.preview_traces(outputs, simulated))
    }

    pub fn simulate(
        &self,
        mut scenario: fl_engine::modes::Simulation,
        plan: PipelineSet,
    ) -> Vec<Value> {
        scenario.event.local_time = scenario.event.local_time.or_else(|| self.local_time());
        let mut runs = self.preview_traces(scenario.replay(plan, self.clock.now()), true);
        runs.reverse();
        runs
    }

    fn preview_traces(
        &self,
        outputs: impl IntoIterator<Item = RunOutput>,
        simulated: bool,
    ) -> Vec<Value> {
        let mut preview = Traces::default();
        let started_at = stamp(self.clock.utc_now());
        for output in outputs {
            if let RunOutput::Run(record) = output {
                let now = record.context.now;
                preview.record(&record, &started_at, Mode::DryRun);
                if let RunState::Scheduled(intents) = record.state {
                    if preview
                        .schedule(record.context.run_id, &intents, now)
                        .is_err()
                    {
                        // Preview keeps the dropped trace without changing live health.
                        continue;
                    }
                    for work in intents {
                        preview.terminal(
                            IntentTerminal {
                                intent: work.intent.id,
                                run: work.intent.run,
                                state: TerminalState::Skipped(SkipReason::TargetUnavailable),
                            },
                            Some("runtime.dry_run"),
                            now,
                        );
                    }
                }
            }
        }
        let mut results = preview.snapshots();
        for view in &mut results {
            view["simulatedSession"] = json!(simulated);
        }
        results
    }

    pub fn test_event(&mut self, event: ConfirmedTest) -> Result<Vec<Value>, ModeFault> {
        let event = event.with_host_time(self.local_time());
        if self.stopping || self.health.suspended || self.log_only {
            return Err(ModeFault::ExecutionSuppressed);
        }
        let live = self
            .pipeline
            .as_mut()
            .ok_or(ModeFault::ExecutionSuppressed)?;
        let effects = self.modes.test_event(
            event,
            self.clock.now(),
            &mut Execution {
                live,
                arbiter: &mut self.arbiter,
                context: &mut self.scheduling,
            },
        )?;
        let ids = effects
            .deferred
            .iter()
            .flatten()
            .filter(|(mode, _)| *mode == Mode::TestEvent)
            .flat_map(|(_, runs)| runs)
            .filter_map(|run| match run {
                RunOutput::Run(r) if !matches!(r.state, RunState::Invalidated) => {
                    Some(r.context.run_id)
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        self.apply_modes(effects);
        self.bump();
        Ok(ids
            .into_iter()
            .filter_map(|id| self.traces.get(id))
            .collect())
    }

    pub fn run(&self, id: RunId) -> Option<Value> {
        self.traces.get(id)
    }

    pub fn acknowledge(&mut self, id: ProblemId) -> bool {
        let accepted = !matches!(
            self.problems.acknowledge(id, self.clock.utc_now()),
            fl_engine::problems::AckResult::NotActive
        );
        if accepted {
            self.bump();
        }
        accepted
    }

    pub fn feedback(&mut self, id: RunId, intent: IntentId, observed: bool) -> bool {
        if self.traces.feedback(id, intent, observed) {
            self.bump();
            true
        } else {
            false
        }
    }

    pub fn problems(&self) -> impl Iterator<Item = &fl_domain::diagnostics::Problem> {
        self.problems.active()
    }
}
