//! Run admission, arbiter effects and worker feedback on the application actor.
use super::{Application, Mode, projection::action_event, stamp};
use crate::plugins::{EffectDispatch, RuntimeEvent};
use fl_domain::{
    action::ExecutionCompletion,
    diagnostics::{CORE_INVARIANT_FAILED, Severity, Subject},
    time::MonoTime,
};
use fl_engine::{
    arbiter::ExecutionEffect,
    intents::{IntentTerminal, SkipReason, TerminalState},
    pipeline::{PreparedIntent, RunOutput, RunState},
    problems::ResolutionEvidence,
    state::MAX_RUNS,
    targets::PLUGIN_PANICKED,
};
use serde_json::{Value, json};
use std::collections::VecDeque;

pub(super) enum Work {
    Effect(ExecutionEffect),
    Event(RuntimeEvent),
}

impl<C: Send + 'static> Application<C> {
    pub(super) fn runs(&mut self, outputs: Vec<RunOutput>) {
        self.mode_runs(self.modes.current(), outputs);
    }

    pub(super) fn mode_runs(&mut self, mode: Mode, outputs: Vec<RunOutput>) {
        for output in outputs {
            match output {
                RunOutput::Run(record) => {
                    let event = self.events.iter_mut().rev().find(|event| {
                        mode != Mode::TestEvent && event.id == record.context.event_id
                    });
                    let started_at = if let Some(event) = event {
                        if event.runs.last() != Some(&record.context.run_id)
                            && !event.runs.contains(&record.context.run_id)
                            && event.runs.len() < MAX_RUNS
                        {
                            event.runs.push(record.context.run_id);
                        }
                        event.started_at.clone()
                    } else {
                        stamp(self.clock.utc_now())
                    };
                    self.dispatch_run(record, &started_at, mode, false);
                }
                RunOutput::Problem { pipeline, problem } => {
                    self.report(problem.diagnostic(), Subject::Pipeline(pipeline))
                }
                RunOutput::BatchEnd(_) => {}
            }
        }
    }

    pub(super) fn dispatch_run(
        &mut self,
        record: fl_engine::pipeline::RunRecord,
        started_at: &str,
        mode: Mode,
        direct_test: bool,
    ) {
        let run = record.context.run_id;
        self.traces.record(&record, started_at, mode);
        if direct_test {
            self.traces.mark_direct_test(run);
        }
        if let RunState::Scheduled(intents) = record.state {
            if self
                .traces
                .schedule(run, &intents, self.clock.now())
                .is_err()
            {
                self.report(CORE_INVARIANT_FAILED, Subject::Core);
                return;
            }
            let mut event = action_event(&record.context, record.kind, started_at);
            if mode == Mode::TestEvent {
                event["test"] = json!(true);
                event["source"] = json!("test");
            }
            if direct_test {
                event["type"] = json!("test_action");
            }
            for intent in intents {
                self.schedule(intent, &event, mode);
            }
        }
    }

    fn schedule(&mut self, mut work: PreparedIntent, event: &Value, mode: Mode) {
        let now = self.clock.now();
        let reason =
            if self.log_only || self.stopping || !matches!(mode, Mode::Live | Mode::TestEvent) {
                Some("runtime.log_only")
            } else if let Some(target) = self.scheduling.targets.get(&work.intent.target.id)
                && target.handle == work.intent.target
            {
                if let Some(encoded) = (self.encode)(target.plugin, event, &work.intent.params) {
                    work.intent.params = encoded;
                    None
                } else {
                    Some("intent.invalid_invocation")
                }
            } else {
                None
            };
        if let Some(reason) = reason {
            self.traces.terminal(
                IntentTerminal {
                    intent: work.intent.id,
                    run: work.intent.run,
                    state: TerminalState::Skipped(SkipReason::TargetUnavailable),
                },
                Some(reason),
                now,
            );
            return;
        }
        let effects = self.arbiter.submit(
            work,
            now,
            &mut self.health.manager.scheduling(&mut self.scheduling, now),
        );
        self.handle(effects.into_iter().map(Work::Effect));
    }

    pub(super) fn handle(&mut self, input: impl IntoIterator<Item = Work>) {
        let mut queue: VecDeque<_> = input.into_iter().collect();
        while let Some(work) = queue.pop_front() {
            let now = self.clock.now();
            match work {
                Work::Effect(effect) => {
                    if let ExecutionEffect::Start {
                        execution, intent, ..
                    } = &effect
                    {
                        self.health.started(&intent.target, intent.id, *execution);
                        self.traces
                            .dispatched(intent.run, intent.id, *execution, now);
                    }
                    match self.plugins.dispatch(effect) {
                        EffectDispatch::Applied(events) => {
                            queue.extend(events.into_iter().map(Work::Event))
                        }
                        EffectDispatch::Forward(ExecutionEffect::Terminal(terminal)) => {
                            self.health
                                .terminal(terminal.intent, &terminal.state, &*self.clock);
                            self.traces.terminal(terminal, None, now);
                        }
                        EffectDispatch::Forward(ExecutionEffect::Report { resource, problem }) => {
                            self.report(problem.diagnostic(), Subject::Resource(resource));
                        }
                        EffectDispatch::Forward(ExecutionEffect::Resolve { resource, problem }) => {
                            self.resolve(
                                problem.diagnostic().0,
                                Subject::Resource(resource),
                                ResolutionEvidence::Recovered,
                            );
                        }
                        EffectDispatch::Forward(_) => {
                            self.report(CORE_INVARIANT_FAILED, Subject::Core)
                        }
                    }
                }
                Work::Event(event) => {
                    let effects = self.apply_event(event, now);
                    queue.extend(effects.into_iter().map(Work::Effect));
                }
            }
        }
    }

    fn apply_event(&mut self, event: RuntimeEvent, now: MonoTime) -> Vec<ExecutionEffect> {
        match event {
            RuntimeEvent::Completion {
                resource,
                completion,
            } => {
                let (id, generation) = match &completion {
                    ExecutionCompletion::Finished(result) => {
                        (result.execution_id, result.generation)
                    }
                    ExecutionCompletion::Cancelled {
                        execution_id,
                        generation,
                        ..
                    } => (*execution_id, *generation),
                };
                self.health
                    .completed((id, generation), &completion, &*self.clock);
                self.traces.acknowledged(id, generation, now);
                self.arbiter.complete(
                    &resource,
                    completion,
                    now,
                    &mut self.health.manager.scheduling(&mut self.scheduling, now),
                )
            }
            RuntimeEvent::Restored {
                resource,
                restore,
                result,
            } => self.arbiter.complete_restore(
                &resource,
                restore,
                result,
                now,
                &mut self.health.manager.scheduling(&mut self.scheduling, now),
            ),
            RuntimeEvent::Deadline => self.arbiter.tick(
                now,
                &mut self.health.manager.scheduling(&mut self.scheduling, now),
            ),
            RuntimeEvent::ExecutorStopped {
                resource,
                operation,
            } => self.arbiter.executor_stopped(&resource, operation),
            RuntimeEvent::Lifecycle { target, result } => {
                self.lifecycle(&target, result);
                Vec::new()
            }
            RuntimeEvent::Panicked { plugin, target } => {
                if self
                    .scheduling
                    .targets
                    .get(&target.id)
                    .is_some_and(|entry| entry.handle == target)
                {
                    self.report(
                        (PLUGIN_PANICKED.code, Severity::Error),
                        Subject::Plugin(plugin),
                    );
                }
                Vec::new()
            }
            event @ (RuntimeEvent::Probe { .. } | RuntimeEvent::ProbeInterrupted { .. }) => {
                self.monitor_probe_event(&event);
                self.arbiter.tick(
                    now,
                    &mut self.health.manager.scheduling(&mut self.scheduling, now),
                )
            }
        }
    }
}
