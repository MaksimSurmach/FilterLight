//! Single-owner application flow from a verified game event to a plugin result.

mod bindings;
mod commands;
mod context;
pub use context::ContextCommand;
mod diagnostics;
pub use diagnostics::{BootstrapProblems, HostProblem};
mod dashboard;
pub use dashboard::DashboardCache;
mod execution;
mod notifications;
mod projection;
mod registration;
mod supervisor;
mod targets;
mod test_action;
mod traces;

pub use bindings::{Bindings, validation};
pub use projection::{parse_utc, stamp};
pub use registration::{RegisteredPlugins, manifest_view, register_plugins};
pub use test_action::TestActionFault;

use crate::plugins::{PluginRuntime, ShutdownProgress, WorkerReport};
use execution::Work;
use fl_contracts::generated::{ConfigDocument, ExecutionMode};
use fl_domain::{
    diagnostics::{
        CORE_INVARIANT_FAILED, HealthState, ProblemCode, Recovery, Remedy, Severity, Subject,
    },
    ids::{EventId, EventName, Game, Generation, Revision, RunId, SessionId, SourceId},
    time::{Clock, MonoTime},
};
use fl_engine::{
    arbiter::ArbiterState,
    intents::{IntentTerminal, SkipReason, TerminalState},
    modes::{Execution, ExecutionMode as Mode, Modes},
    pipeline::{
        Event, EventKind, PipelineRuntime, PipelineSet, RunOutput, RunState, SessionSnapshot,
    },
    problems::{Observation, ProblemKey, ProblemRegistry, ResolutionEvidence},
    sessions::VerifiedSession,
    state::MAX_RUNS,
    targets::TargetPhase,
};
use projection::{SOUND_SOURCE, game, problem, scalar, session};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::Arc,
};
use supervisor::HealthSupervisor;
use targets::Scheduling;
use traces::Traces;

type Encoder = fn(&str, &Value, &Arc<str>) -> Option<Arc<str>>;
pub struct Application<C> {
    utc_offset_minutes: Option<i64>,
    plugins: PluginRuntime<Value, C>,
    clock: Arc<dyn Clock>,
    encode: Encoder,
    pipeline: Option<PipelineRuntime>,
    arbiter: ArbiterState,
    scheduling: Scheduling,
    health: HealthSupervisor,
    problems: ProblemRegistry,
    traces: Traces,
    events: VecDeque<SeenEvent>,
    observed: context::Observations,
    sessions: BTreeMap<Game, BTreeSet<SessionId>>,
    observed_sessions: BTreeSet<SessionId>,
    generation: Option<Generation>,
    log_only: bool,
    modes: Modes,
    stopping: bool,
    revision: u64,
    observations: u64,
    event_seq: u64,
}

struct SeenEvent {
    id: EventId,
    view: Value,
    started_at: String,
    runs: Vec<RunId>,
}

impl<C: Send + 'static> Application<C> {
    pub fn config_revision(&self) -> Option<Revision> {
        self.pipeline
            .as_ref()
            .map(|pipeline| pipeline.snapshot().revision())
    }

    pub fn new(plugins: PluginRuntime<Value, C>, clock: Arc<dyn Clock>, encoder: Encoder) -> Self {
        Self {
            plugins,
            clock,
            utc_offset_minutes: None,
            encode: encoder,
            pipeline: None,
            arbiter: ArbiterState::default(),
            scheduling: Scheduling::default(),
            health: HealthSupervisor::default(),
            problems: ProblemRegistry::default(),
            traces: Traces::default(),
            events: VecDeque::new(),
            observed: context::Observations::default(),
            sessions: BTreeMap::new(),
            observed_sessions: BTreeSet::new(),
            generation: None,
            log_only: true,
            modes: Modes::for_actor(),
            stopping: false,
            revision: 0,
            observations: 0,
            event_seq: 0,
        }
    }

    pub fn check_install(&self, pipelines: &PipelineSet) -> bool {
        !self.stopping
            && self
                .pipeline
                .as_ref()
                .is_none_or(|current| current.check_install(pipelines).is_ok())
    }

    /// The caller invokes this after bootstrap or after confirming persistence.
    pub fn configure(&mut self, document: &Value, pipelines: PipelineSet, generation: Generation) {
        if self.stopping || self.generation.is_some_and(|current| generation <= current) {
            return;
        }
        let Ok(document) = serde_json::from_value::<ConfigDocument>(document.clone()) else {
            self.report(CORE_INVARIANT_FAILED, Subject::Core);
            return;
        };
        if u64::try_from(document.revision).ok() != Some(pipelines.revision().0) {
            self.report(CORE_INVARIANT_FAILED, Subject::Core);
            return;
        }
        let issues: Vec<_> = pipelines
            .issues()
            .iter()
            .map(|issue| {
                (
                    issue.diagnostic(),
                    Subject::Pipeline(issue.pipeline.clone()),
                )
            })
            .collect();
        let outputs = if let Some(current) = &mut self.pipeline {
            match current.install(pipelines) {
                Ok(outputs) => outputs,
                Err(_) => {
                    self.report(CORE_INVARIANT_FAILED, Subject::Core);
                    return;
                }
            }
        } else {
            self.pipeline = Some(PipelineRuntime::new(pipelines));
            Vec::new()
        };

        let initial = self.generation.is_none();
        let previous_log_only = self.log_only;
        self.generation = Some(generation);
        self.log_only = document
            .app
            .as_ref()
            .and_then(|app| app.execution_mode.as_ref())
            .is_some_and(|mode| matches!(mode, ExecutionMode::LogOnly));
        let configured = if self.log_only {
            Mode::LogOnly
        } else {
            Mode::Live
        };
        // Saving an unrelated edit must never turn a user's quiet session live.
        if (initial || self.log_only != previous_log_only)
            && self.modes.current() != Mode::Paused
            && let Some(live) = &mut self.pipeline
        {
            match self.modes.set_mode(configured, live, &mut self.arbiter) {
                Ok(effects) => self.apply_modes(effects),
                Err(_) => self.report(CORE_INVARIANT_FAILED, Subject::Core),
            }
        }
        self.install_health(&document, generation);
        for (code, subject) in issues {
            self.report(code, subject);
        }
        self.install_targets(document.targets, generation);
        self.runs(outputs);
        self.tick();
    }

    pub fn verified(
        &mut self,
        seq: u64,
        id: EventId,
        received: MonoTime,
        verified: VerifiedSession,
        event_name: String,
    ) {
        if self.stopping
            || self.health.suspended
            || !self
                .sessions
                .get(&verified.game)
                .is_some_and(|sessions| sessions.contains(&verified.id))
        {
            return;
        }
        self.observed_sessions.insert(verified.id);
        self.source_observed(verified.game);
        self.observed.verified_open(verified.game);
        self.observations = self.observations.saturating_add(1);
        self.route_event(
            verified,
            Event {
                local_time: self.local_time(),
                id,
                seq,
                received_at: received,
                game: verified.game,
                kind: EventKind::Drop,
                name: Some(EventName(event_name)),
                test: false,
            },
        );
    }

    fn context_event(&mut self, verified: VerifiedSession, kind: EventKind, received_at: MonoTime) {
        if self.stopping || self.health.suspended {
            return;
        }
        // One log packet may contain multiple facts. Reserve the high bit for derived events.
        let seq = self.event_seq.saturating_add(1);
        self.route_event(
            verified,
            Event {
                local_time: self.local_time(),
                id: EventId((1 << 63) | seq),
                seq,
                received_at,
                game: verified.game,
                kind,
                name: None,
                test: false,
            },
        );
    }

    pub fn set_utc_offset(&mut self, minutes: i64) {
        self.utc_offset_minutes = Some(minutes);
    }
    fn local_time(&self) -> Option<fl_engine::pipeline::LocalTime> {
        fl_engine::pipeline::LocalTime::from_utc(self.clock.utc_now(), self.utc_offset_minutes?)
    }

    fn route_event(&mut self, verified: VerifiedSession, mut event: Event) {
        self.event_seq = self.event_seq.saturating_add(1).max(event.seq);
        event.seq = self.event_seq;
        let started_at = stamp(self.clock.utc_now());
        self.bump();
        if self.events.len() == MAX_RUNS {
            self.events.pop_front();
        }
        let mut view = json!({
            "eventId":event.id.0.to_string(),"eventSeq":scalar(event.seq),"game":game(verified.game),
            "type":projection::event_type(event.kind),"source":projection::event_source(event.kind),
            "receivedAt":started_at,"verification":"Verified","sessionId":session(&verified.id)
        });
        if let Some(name) = &event.name {
            view["name"] = json!(name.0);
        }
        self.events.push_back(SeenEvent {
            id: event.id,
            view,
            started_at,
            runs: Vec::new(),
        });
        if let Some(pipeline) = &mut self.pipeline {
            let outputs = self.modes.observe_event(
                Arc::new(event),
                SessionSnapshot::Verified {
                    id: verified.id,
                    game: verified.game,
                    context: self
                        .observed
                        .current(verified.game, verified.id)
                        .game_context,
                },
                self.clock.now(),
                &mut Execution {
                    live: pipeline,
                    arbiter: &mut self.arbiter,
                    context: &mut self.scheduling,
                },
            );
            self.apply_modes(outputs);
        }
    }

    pub fn ended(&mut self, verified: VerifiedSession) {
        self.finish_session(verified, true);
    }

    pub fn retire_session(&mut self, verified: VerifiedSession) {
        self.finish_session(verified, false);
    }

    fn finish_session(&mut self, verified: VerifiedSession, observed_exit: bool) {
        if !self
            .sessions
            .get_mut(&verified.game)
            .is_some_and(|sessions| sessions.remove(&verified.id))
        {
            return;
        }
        self.observed_sessions.remove(&verified.id);
        let cancelled = self.modes.cancel_session(verified.id);
        self.apply_modes(cancelled);
        if let Some(pipeline) = &mut self.pipeline {
            let outputs = pipeline.cancel_session(verified.id);
            self.runs(outputs);
        }
        self.source_waiting(verified.game);
        let now = self.clock.now();
        let effects = self.arbiter.cancel_session(
            &verified.id,
            now,
            &mut self.health.manager.scheduling(&mut self.scheduling, now),
        );
        self.handle(effects.into_iter().map(Work::Effect));
        // Retire old work first. The exit event keeps the final verified snapshot,
        // including its session key for deferred windows and device arbitration.
        if observed_exit {
            self.context_event(verified, EventKind::GameExited, now);
        }
        self.clear_observation(verified.game, verified.id);
        self.bump();
    }

    pub fn worker(&mut self, report: WorkerReport) {
        let events = self.plugins.apply_result(report);
        self.handle(events.into_iter().map(Work::Event));
        self.reconcile_health();
        self.bump();
    }

    pub fn next_deadline(&self) -> Option<MonoTime> {
        if self.health.suspended {
            return None;
        }
        [
            self.pipeline
                .as_ref()
                .and_then(|live| self.modes.next_deadline(live)),
            self.arbiter.next_deadline(),
            self.health.manager.next_deadline(),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    pub fn tick(&mut self) {
        if self.health.suspended && !self.stopping {
            return;
        }
        let now = self.clock.now();
        if !self.stopping
            && let Some(pipeline) = &mut self.pipeline
        {
            let effects = self.modes.advance(
                now,
                &mut Execution {
                    live: pipeline,
                    arbiter: &mut self.arbiter,
                    context: &mut self.scheduling,
                },
            );
            self.apply_modes(effects);
        }
        self.drive_health();
        let effects = self.arbiter.tick(
            now,
            &mut self.health.manager.scheduling(&mut self.scheduling, now),
        );
        self.handle(effects.into_iter().map(Work::Effect));
        self.plugins.drive();
        self.bump();
    }

    pub fn shutdown(&mut self) {
        if self.stopping {
            return;
        }
        self.stopping = true;
        let targets: Vec<_> = self
            .scheduling
            .targets
            .values_mut()
            .map(|target| {
                target.enabled = false;
                target.handle.clone()
            })
            .collect();
        for target in targets {
            self.stop_monitoring(&target);
        }
        let sessions: Vec<_> = self
            .sessions
            .iter()
            .flat_map(|(game, sessions)| {
                sessions.iter().map(|id| VerifiedSession {
                    game: *game,
                    id: *id,
                })
            })
            .collect();
        for verified in sessions {
            self.retire_session(verified);
        }
        let events = self.plugins.begin_shutdown();
        self.handle(events.into_iter().map(Work::Event));
        self.tick();
    }

    /// True when shutdown finished or the caller must retain the plugin
    /// executor and its outstanding resources beyond the ordinary deadline.
    pub fn stopped(&self) -> bool {
        matches!(
            self.plugins.shutdown_progress(),
            Some(ShutdownProgress::Complete | ShutdownProgress::Retained(_))
        )
    }

    pub fn report(&mut self, diagnostic: (ProblemCode, Severity), subject: Subject) {
        let mut report = Observation::new(diagnostic, subject);
        report.recovery = Recovery::Automatic;
        report.actions = vec![Remedy::OpenSettings];
        let _recorded = self
            .problems
            .raise(report, self.clock.utc_now(), &mut self.scheduling);
        self.bump();
    }

    fn resolve_subject(&mut self, subject: &Subject, evidence: ResolutionEvidence) {
        let codes: Vec<_> = self
            .problems
            .active()
            .filter(|problem| &problem.subject == subject)
            .map(|problem| problem.code)
            .collect();
        for code in codes {
            self.resolve(code, subject.clone(), evidence);
        }
    }

    fn resolve(&mut self, code: ProblemCode, subject: Subject, evidence: ResolutionEvidence) {
        let key = ProblemKey { code, subject };
        if let Some(episode) = self.problems.get(&key).map(|problem| problem.id) {
            self.problems
                .resolve(&key, episode, evidence, self.clock.utc_now());
            self.bump();
        }
    }

    fn bump(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }
}

#[cfg(test)]
mod tests;
