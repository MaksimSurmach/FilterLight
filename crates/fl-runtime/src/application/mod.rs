//! Single-owner application flow from a verified game event to a plugin result.

mod bindings;
mod commands;
mod context;
mod notifications;
mod projection;
use fl_engine::modes::{Execution, ExecutionMode as Mode, Modes};
mod registration;
mod supervisor;
mod test_action;
mod traces;

pub use bindings::{Bindings, validation};
pub use projection::{parse_utc, stamp};
pub use registration::{RegisteredPlugins, manifest_view, register_plugins};
pub use test_action::TestActionFault;

use crate::plugins::{
    EffectDispatch, PluginRuntime, RuntimeEvent, ShutdownProgress, WorkerCommand, WorkerReport,
};
use fl_contracts::generated::{ConfigDocument, ExecutionMode, TargetConfig};
use fl_domain::{
    action::{ExecutionCompletion, FaultKind, PluginFault, TargetHandle},
    diagnostics::{
        CORE_INVARIANT_FAILED, HealthState, ProblemCode, Recovery, Remedy, Severity, Subject,
    },
    ids::{
        EventId, EventName, Game, Generation, IdSource, ResourceKey, Revision, RunId, SessionId,
        SourceId, TargetId,
    },
    time::{Clock, MonoTime},
};
use fl_engine::{
    arbiter::{ArbiterState, ExecutionEffect, ResourceLimits, SchedulingContext, TargetStatus},
    intents::{IntentTerminal, SkipReason, TerminalState},
    pipeline::{
        Event, EventKind, PipelineRuntime, PipelineSet, PreparedIntent, RunOutput, RunState,
        SessionSnapshot,
    },
    problems::{Observation, ProblemKey, ProblemRegistry, ResolutionEvidence},
    sessions::VerifiedSession,
    state::MAX_RUNS,
    targets::{LifecycleResult, PLUGIN_PANICKED, TargetPhase, TargetState},
};
use projection::{SOUND_SOURCE, action_event, game, problem, scalar, session};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::Arc,
};
use supervisor::HealthSupervisor;
use traces::Traces;

type Encoder = fn(&str, &Value, &Arc<str>) -> Option<Arc<str>>;
const TARGET_UNAVAILABLE: (ProblemCode, Severity) =
    (ProblemCode("target.unavailable"), Severity::Error);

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

struct Target {
    handle: TargetHandle,
    plugin: &'static str,
    state: TargetState,
    enabled: bool,
    config: TargetConfig,
    reopen: bool,
}

struct Scheduling {
    ids: Option<u64>,
    targets: BTreeMap<TargetId, Target>,
    resources: BTreeMap<ResourceKey, ResourceLimits>,
}

impl Default for Scheduling {
    fn default() -> Self {
        Self {
            ids: Some(1),
            targets: BTreeMap::new(),
            resources: BTreeMap::new(),
        }
    }
}

impl IdSource for Scheduling {
    fn next_id(&mut self) -> Option<u64> {
        let id = self.ids?;
        self.ids = id.checked_add(1);
        Some(id)
    }
}

impl SchedulingContext for Scheduling {
    fn target_status(&self, target: &TargetHandle) -> TargetStatus {
        self.targets
            .get(&target.id)
            .map_or(TargetStatus::Replaced, |entry| {
                if entry.handle != *target {
                    TargetStatus::Replaced
                } else if entry.enabled {
                    entry.state.status(target)
                } else {
                    TargetStatus::Unavailable
                }
            })
    }

    fn limits(&self, resource: &ResourceKey) -> ResourceLimits {
        self.resources.get(resource).copied().unwrap_or_default()
    }
}

enum Work {
    Effect(ExecutionEffect),
    Event(RuntimeEvent),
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
            && let Ok(effects) = self.modes.set_mode(configured, live, &mut self.arbiter)
        {
            self.apply_modes(effects);
        }
        self.install_health(&document, generation);
        for (code, subject) in issues {
            self.report(code, subject);
        }
        self.install_targets(document.targets, generation);
        self.runs(outputs);
        self.tick();
    }

    fn install_targets(&mut self, targets: Vec<TargetConfig>, generation: Generation) {
        let mut old = std::mem::take(&mut self.scheduling.targets);
        let mut resource_limits = BTreeMap::new();
        let mut setups = Vec::new();
        for target in &targets {
            let handle = bindings::handle(target, generation);
            let enabled = target.enabled.unwrap_or(true) && !self.log_only;
            let plugin = bindings::plugin_name(&target.plugin);
            if enabled && let Ok(resource) = bindings::resource(target) {
                let (queue, parallel) = bindings::limits(target);
                resource_limits
                    .entry(resource)
                    .and_modify(|limits: &mut (u8, std::num::NonZeroU8)| {
                        *limits = (limits.0.min(queue), limits.1.min(parallel));
                    })
                    .or_insert((queue, parallel));
            }
            self.scheduling.targets.insert(
                handle.id.clone(),
                Target {
                    handle: handle.clone(),
                    plugin,
                    state: TargetState::new(handle.clone()),
                    enabled,
                    config: target.clone(),
                    reopen: false,
                },
            );
            if enabled {
                if let Some(setup) = bindings::setup(target, generation) {
                    setups.push(setup);
                } else {
                    self.target_setup_failed(&handle, PluginFault::UNSUPPORTED);
                }
            }
        }
        self.scheduling.resources = resource_limits
            .into_iter()
            .map(|(key, (queue, parallel))| {
                (
                    key,
                    ResourceLimits::new(queue, parallel).unwrap_or_default(),
                )
            })
            .collect();
        let replacing: BTreeSet<_> = setups.iter().map(|setup| setup.target.id.clone()).collect();
        old.retain(|id, prior| {
            self.stop_monitoring(&prior.handle);
            if replacing.contains(id) {
                return true;
            }
            self.resolve_subject(
                &Subject::Target(id.clone()),
                ResolutionEvidence::ComponentRemoved,
            );
            self.retire_target(prior.handle.clone());
            false
        });
        for setup in setups {
            let handle = setup.target.clone();
            match self.plugins.submit(WorkerCommand::Setup(setup)) {
                Ok(events) => self.handle(events.into_iter().map(Work::Event)),
                Err(_) => {
                    if let Some(prior) = old.remove(&handle.id) {
                        self.retire_target(prior.handle);
                    }
                    self.target_setup_failed(
                        &handle,
                        PluginFault {
                            kind: FaultKind::Rejected,
                            code: TARGET_UNAVAILABLE.0,
                        },
                    );
                }
            }
        }
    }

    fn retire_target(&mut self, target: TargetHandle) {
        if let Ok(events) = self.plugins.submit(WorkerCommand::Teardown(target)) {
            self.handle(events.into_iter().map(Work::Event));
        }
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

    fn runs(&mut self, outputs: Vec<RunOutput>) {
        self.mode_runs(self.modes.current(), outputs);
    }

    fn mode_runs(&mut self, mode: Mode, outputs: Vec<RunOutput>) {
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

    fn dispatch_run(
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
            let mut event = action_event(&record.context, record.kind, started_at);
            if mode == Mode::TestEvent {
                event["test"] = json!(true);
                event["source"] = json!("test");
            }
            if direct_test {
                event["type"] = json!("test_action");
            }
            self.traces.schedule(run, &intents, self.clock.now());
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

    fn handle(&mut self, input: impl IntoIterator<Item = Work>) {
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

    fn target_setup_failed(&mut self, target: &TargetHandle, fault: PluginFault) {
        self.lifecycle(target, LifecycleResult::Setup(Err(fault)));
    }

    fn lifecycle(&mut self, target: &TargetHandle, result: LifecycleResult) {
        let Some(entry) = self.scheduling.targets.get_mut(&target.id) else {
            return;
        };
        if entry.handle != *target {
            return;
        }
        let changed = entry.state.apply_result(target, result);
        if !changed && matches!(result, LifecycleResult::Setup(_)) {
            return;
        }
        self.monitor_lifecycle(target, result);
        match result {
            LifecycleResult::Setup(Err(fault)) | LifecycleResult::Teardown(Err(fault)) => {
                let diagnostic = match fault.kind {
                    FaultKind::Timeout | FaultKind::Busy | FaultKind::Unsupported => {
                        TARGET_UNAVAILABLE
                    }
                    _ => (fault.code, Severity::Error),
                };
                self.report(diagnostic, Subject::Target(target.id.clone()));
            }
            LifecycleResult::Setup(Ok(())) => {
                self.resolve_subject(
                    &Subject::Target(target.id.clone()),
                    ResolutionEvidence::Recovered,
                );
            }
            _ => {}
        }
    }

    pub fn report(&mut self, diagnostic: (ProblemCode, Severity), subject: Subject) {
        let mut report = Observation::new(diagnostic, subject);
        report.recovery = Recovery::Automatic;
        report.actions = vec![Remedy::OpenSettings, Remedy::CopyDiagnostics];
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

    pub fn snapshot(&self) -> Value {
        let mut view = self.dashboard(usize::MAX);
        view["runTraces"] = Value::Array(self.traces.snapshots());
        view["events"] = Value::Array(self.event_history());
        view
    }

    /// Frequent subscriber updates need only the run summaries. Full traces
    /// stay on the actor until a client requests one by ID.
    pub fn dashboard(&self, recent_limit: usize) -> Value {
        let config_revision = self.config_revision().unwrap_or(Revision(0));
        let target_view: Vec<_> = self.scheduling.targets.values().map(|target|{
            let subject = Subject::Target(target.handle.id.clone());
            let mut health = self.health.manager.health(&subject).map_or_else(
                || json!({
                    "subject":projection::subject(&subject),"state":"Disabled","evidence":"Inferred",
                    "consecutiveFailures":0,"consecutiveSuccesses":0,"problems":[]
                }),
                |health|projection::health(&health,&*self.clock),
            );
            if !target.enabled {
                health["state"] = json!("Disabled");
            } else if target.state.phase()==TargetPhase::SettingUp && health["state"]=="Unknown" {
                health["state"]=json!("Starting");
            } else if matches!(target.state.phase(),TargetPhase::Retiring | TargetPhase::Unavailable)
                && !matches!(health["state"].as_str(),Some("Blocked" | "Unavailable"))
            {
                health["state"] = json!("Unavailable");
                health["evidence"] = json!("Inferred");
            }
            health["problems"] = json!(self.problems.active()
                .filter(|problem|problem.subject == subject)
                .map(|problem|problem.id.0.to_string()).collect::<Vec<_>>());
            json!({"targetId":target.handle.id.0,"pluginId":target.plugin,"health":health})
        }).collect();
        let sources: Vec<_> = [Game::Poe1,Game::Poe2].into_iter().filter_map(|value| {
            let subject = Subject::Source(value,SourceId(SOUND_SOURCE.into()));
            let health = self.health.manager.health(&subject)?;
            Some(json!({"game":game(value),"source":SOUND_SOURCE,"health":projection::health(&health,&*self.clock)}))
        }).collect();
        let games: Vec<_> = [Game::Poe1, Game::Poe2]
            .into_iter()
            .map(|value| {
                let sessions: Vec<_> = self
                    .sessions
                    .get(&value)
                    .into_iter()
                    .flatten()
                    .map(
                        |id| json!({"sessionId":session(id),"context":self.observed.view(value,*id)}),
                    )
                    .collect();
                let mut filter=self.observed.evidence(value);
                if self.sessions.get(&value).is_some_and(|ids|!ids.is_disjoint(&self.observed_sessions)){filter["observedOurSound"]=json!(true);}
                json!({"game":game(value),"sessions":sessions,"filter":filter})
            })
            .collect();
        let mut summary = json!({
            "mode": format!("{:?}",self.modes.current()),
            "state": self.overall()
        });
        if let Some(severity) = self.problems.active().map(|problem| problem.severity).max() {
            summary["severity"] = json!(format!("{severity:?}"));
        }
        json!({
            "revision":scalar(self.revision), "configRevision":scalar(config_revision.0), "summary":summary,
            "games":games, "sources":sources, "targets":target_view, "problems":self.problems.active().map(problem).collect::<Vec<_>>(),
            "metrics":{"droppedSourceObservations":0,"verifiedObservations":scalar(self.observations)},
            "recentRuns":self.traces.summaries(recent_limit),"capabilities":[]
        })
    }

    fn event_history(&self) -> Vec<Value> {
        self.events
            .iter()
            .rev()
            .map(|event| {
                let mut view = event.view.clone();
                view["runIds"] = json!(
                    event
                        .runs
                        .iter()
                        .map(|id| id.0.to_string())
                        .collect::<Vec<_>>()
                );
                view
            })
            .collect()
    }

    fn overall(&self) -> &'static str {
        let states: Vec<_> = self
            .scheduling
            .targets
            .values()
            .filter(|target| target.enabled)
            .filter_map(|target| {
                let health = self
                    .health
                    .manager
                    .health(&Subject::Target(target.handle.id.clone()))?;
                Some(match target.state.phase() {
                    TargetPhase::Ready => health.state,
                    TargetPhase::SettingUp => HealthState::Starting,
                    TargetPhase::Retiring | TargetPhase::Unavailable => HealthState::Unavailable,
                })
            })
            .collect();
        if self.stopping {
            "Disabled"
        } else if self.pipeline.is_none() {
            "Starting"
        } else if states.contains(&HealthState::Healthy) {
            if self.problems.active().len() == 0 {
                "Healthy"
            } else {
                "Degraded"
            }
        } else if states.contains(&HealthState::Degraded) {
            "Degraded"
        } else if states.contains(&HealthState::Starting) {
            "Starting"
        } else if states.contains(&HealthState::Unknown) {
            "Unknown"
        } else if states.is_empty() {
            "Waiting"
        } else {
            "Unavailable"
        }
    }
}

#[cfg(test)]
mod tests;
