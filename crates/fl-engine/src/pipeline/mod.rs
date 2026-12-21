//! Compiled pipelines and deterministic, actor-owned stage state.
mod compile;
mod stage;

pub use compile::{
    ActionBinding, BindingError, CompileError, CompileFailure, CompileMode, ManifestRegistry,
    PipelineIssue, PipelineSet, compile,
};
pub use stage::{CountCheck, EventKind, LocalTime};

pub use crate::intents::ScheduledIntent as PreparedIntent;
use fl_domain::action::Intent;
use fl_domain::diagnostics::{CORE_INVARIANT_FAILED, ProblemCode, Severity};
use fl_domain::ids::{
    EventId, EventName, Game, IdSource, IntentId, PipelineId, Revision, RunId, SessionId, StageId,
};
use fl_domain::pipeline::{
    DropReason, Fact, GameContext, RunCtx, StageDecision, StageFault, StageState,
};
use fl_domain::time::MonoTime;
use stage::{CompiledStage, Edge, StageInvocation, StageKind};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

pub const MAX_WINDOW_KEYS: usize = 1024;
pub const MAX_HELD_RUNS: usize = 256;
const MAX_TRACE_STEPS: usize = 32;

/// A normalized event already verified by the source/core boundary.
#[derive(Clone, Debug)]
pub struct Event {
    pub local_time: Option<LocalTime>,
    pub id: EventId,
    pub seq: u64,
    pub received_at: MonoTime,
    pub game: Game,
    pub kind: EventKind,
    pub name: Option<EventName>,
    pub test: bool,
}

#[derive(Clone, Debug)]
pub enum SessionSnapshot {
    Verified {
        id: SessionId,
        game: Game,
        context: GameContext,
    },
    NoSession,
    Ambiguous,
    /// Selected by the actor after an explicit TestEvent command.
    TestEvent,
    /// Synthetic facts exist only in the isolated simulator.
    Simulation(GameContext),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PipelineProblem {
    Invalid,
    WindowLimit,
    StageFault,
    IdExhausted,
}

impl PipelineProblem {
    pub fn diagnostic(self) -> (ProblemCode, Severity) {
        match self {
            Self::Invalid => (ProblemCode("pipeline.invalid"), Severity::Error),
            Self::WindowLimit => (ProblemCode("pipeline.window_limit"), Severity::Warning),
            Self::StageFault => (ProblemCode("pipeline.stage_fault"), Severity::Error),
            Self::IdExhausted => CORE_INVARIANT_FAILED,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TraceStep {
    pub stage: StageId,
    pub at: MonoTime,
    pub decision: Result<StageDecision, StageFault>,
    pub count_checks: Vec<CountCheck>,
    pub cooldown: Option<String>,
    pub branch: Option<&'static str>,
}

pub enum RunState {
    Scheduled(Vec<PreparedIntent>),
    Held(MonoTime),
    Dropped(DropReason),
    Invalidated,
    Failed(PipelineProblem),
}

pub struct RunRecord {
    pub kind: EventKind,
    pub revision: Revision,
    pub context: RunCtx,
    pub steps: Vec<TraceStep>,
    pub state: RunState,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BatchEnd {
    pub pipeline: PipelineId,
    pub run: RunId,
    pub revision: Revision,
    pub game: Game,
    pub session: Option<SessionId>,
    /// Set only when the window was grouped by event name.
    pub name: Option<EventName>,
    pub count: u32,
    pub at: MonoTime,
}

pub enum RunOutput {
    Run(RunRecord),
    BatchEnd(BatchEnd),
    Problem {
        pipeline: PipelineId,
        problem: PipelineProblem,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InstallError {
    StaleRevision,
    Busy,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct SlotKey {
    zone_scoped: bool,
    revision: Revision,
    pipeline: PipelineId,
    stage: StageId,
    game: Game,
    session: Option<SessionId>,
    name: Option<EventName>,
}

#[derive(Clone)]
struct Slot {
    state: StageState,
    deadline: MonoTime,
    activity: Activity,
}

#[derive(Clone)]
enum Activity {
    Leading { run: RunId, revision: Revision },
    Trailing(Box<PendingRun>),
    Throttle { exit: bool },
}

#[derive(Clone)]
struct PendingRun {
    stale_zone: bool,
    snapshot: Arc<PipelineSet>,
    index: usize,
    next_stage: usize,
    event: Arc<Event>,
    session: SessionSnapshot,
    context: RunCtx,
    trace: Vec<TraceStep>,
    held_time: Duration,
}

impl PendingRun {
    fn record(&self, state: RunState) -> RunOutput {
        RunOutput::Run(RunRecord {
            kind: self.event.kind,
            revision: self.snapshot.revision(),
            context: self.context.clone(),
            steps: self.trace.clone(),
            state,
        })
    }

    fn trace(
        &mut self,
        stage: &CompiledStage,
        decision: Result<StageDecision, StageFault>,
        count_checks: Vec<CountCheck>,
    ) {
        // Reserve the final slot before a held run publishes its partial trace.
        // Replacing an already-published step would hide the branch on resume.
        let reserved = usize::from(self.snapshot.entries[self.index].branch.is_some());
        if self.trace.len() < MAX_TRACE_STEPS - reserved {
            self.trace.push(TraceStep {
                stage: stage.id.clone(),
                branch: None,
                cooldown: match (&stage.kind, decision) {
                    (
                        StageKind::Throttle { shared, .. },
                        Ok(StageDecision::Drop(DropReason::Throttled)),
                    ) => Some(shared.clone().unwrap_or_else(|| stage.id.0.clone())),
                    _ => None,
                },
                at: self.context.now,
                decision,
                count_checks,
            });
        }
    }

    fn report(&self, problem: PipelineProblem, outputs: &mut Vec<RunOutput>) {
        outputs.push(RunOutput::Problem {
            pipeline: self.context.pipeline.clone(),
            problem,
        });
        outputs.push(self.record(RunState::Failed(problem)));
    }
}

/// A pure pipeline state machine. Invoke methods on the core actor and supply
/// a monotonic time and the actor's ID source.
#[derive(Clone)]
pub struct PipelineRuntime {
    current: Arc<PipelineSet>,
    slots: BTreeMap<SlotKey, Slot>,
    deadlines: BTreeSet<(MonoTime, SlotKey)>,
    held: usize,
}

impl PipelineRuntime {
    pub fn new(snapshot: PipelineSet) -> Self {
        Self {
            current: Arc::new(snapshot),
            slots: BTreeMap::new(),
            deadlines: BTreeSet::new(),
            held: 0,
        }
    }

    pub(crate) fn isolated(&self) -> Self {
        Self {
            current: Arc::clone(&self.current),
            slots: BTreeMap::new(),
            deadlines: BTreeSet::new(),
            held: 0,
        }
    }

    pub(crate) fn invalidate_windows(&mut self) -> Vec<RunOutput> {
        self.deadlines.clear();
        self.held = 0;
        std::mem::take(&mut self.slots)
            .into_values()
            .filter_map(|slot| match slot.activity {
                Activity::Trailing(run) => Some(run.record(RunState::Invalidated)),
                _ => None,
            })
            .collect()
    }

    pub fn snapshot(&self) -> &PipelineSet {
        &self.current
    }

    pub fn active_keys(&self) -> usize {
        self.slots.len()
    }

    pub fn held_runs(&self) -> usize {
        self.held
    }

    pub fn next_deadline(&self) -> Option<MonoTime> {
        self.deadlines.first().map(|(at, _)| *at)
    }

    pub fn process_event(
        &mut self,
        event: Arc<Event>,
        session: SessionSnapshot,
        now: MonoTime,
        ids: &mut impl IdSource,
    ) -> Vec<RunOutput> {
        let (session_id, context) = match &session {
            SessionSnapshot::Verified { id, game, context } if *game == event.game => {
                (Some(*id), context.clone())
            }
            _ if !event.test => return Vec::new(),
            SessionSnapshot::Simulation(context) => (None, context.clone()),
            _ => (
                None,
                GameContext {
                    zone: Fact::Unknown,
                    is_town: Fact::Unknown,
                    is_hideout: Fact::Unknown,
                },
            ),
        };
        let mut outputs = self.advance(now, ids);
        if event.kind == EventKind::ZoneChanged && !event.test {
            self.slots.retain(|key, slot| {
                if key.session == session_id && key.game == event.game {
                    if let Activity::Trailing(run) = &mut slot.activity {
                        run.stale_zone = true;
                    }
                    if key.zone_scoped && slot.deadline.0 == Duration::MAX {
                        return false;
                    }
                }
                true
            });
        }
        let snapshot = Arc::clone(&self.current);
        for index in snapshot.matches(event.kind, event.game, event.name.as_ref()) {
            let pipeline = &snapshot.entries[index];
            let Some(run_id) = ids.next_id().map(RunId) else {
                outputs.push(RunOutput::Problem {
                    pipeline: pipeline.id.clone(),
                    problem: PipelineProblem::IdExhausted,
                });
                break;
            };
            let run = PendingRun {
                stale_zone: false,
                snapshot: Arc::clone(&snapshot),
                index,
                event: Arc::clone(&event),
                session: session.clone(),
                context: RunCtx {
                    run_id,
                    event_id: event.id,
                    game: event.game,
                    session: session_id,
                    pipeline: pipeline.id.clone(),
                    name: event.name.clone(),
                    seq: event.seq,
                    now,
                    context: context.clone(),
                    count: 1,
                },
                next_stage: 0,
                trace: Vec::new(),
                held_time: Duration::ZERO,
            };
            if now > event.received_at.after(snapshot.accept_max_age) {
                outputs.push(run.record(RunState::Dropped(DropReason::TooOld)));
            } else {
                self.run_stages(run, ids, &mut outputs);
            }
        }
        if event.kind == EventKind::GameExited {
            self.reclaim_exit_cooldowns();
        }
        outputs
    }

    // Exit pipelines start after session cancellation. Keep their cooldowns
    // through delayed continuations, including groups held by another pipeline.
    fn reclaim_exit_cooldowns(&mut self) {
        let pending: BTreeSet<_> = self
            .slots
            .iter()
            .filter_map(|(key, slot)| match &slot.activity {
                Activity::Trailing(run) if run.event.kind == EventKind::GameExited => {
                    Some((key.game, key.session))
                }
                _ => None,
            })
            .collect();
        self.slots.retain(|key, slot| {
            if matches!(slot.activity, Activity::Throttle { exit: true })
                && !pending.contains(&(key.game, key.session))
            {
                self.deadlines.remove(&(slot.deadline, key.clone()));
                return false;
            }
            true
        });
    }

    /// Early-timer callbacks and repeated advances are harmless. Due windows are
    /// closed together per deadline before resuming held runs in event order.
    pub fn advance(&mut self, now: MonoTime, ids: &mut impl IdSource) -> Vec<RunOutput> {
        let mut outputs = Vec::new();
        while let Some(deadline) = self.next_deadline()
            && deadline <= now
        {
            // End every half-open window at this instant before resuming any
            // continuation. A stage name cannot change boundary membership.
            let mut due = Vec::new();
            while let Some((at, key)) = self.deadlines.first()
                && *at == deadline
            {
                let key = key.clone();
                let Some(slot) = self.remove_slot(&key) else {
                    self.deadlines.pop_first();
                    outputs.push(RunOutput::Problem {
                        pipeline: key.pipeline,
                        problem: PipelineProblem::StageFault,
                    });
                    continue;
                };
                due.push((key, slot));
            }
            // At a shared deadline, release older runs first, even when their
            // downstream stage ID sorts after a newly resumed upstream stage.
            due.sort_by_key(|(_, slot)| match &slot.activity {
                Activity::Trailing(run) => Some((run.context.seq, run.index)),
                _ => None,
            });
            let mut resumed_exit = false;
            for (key, slot) in due {
                let StageState::Window { count, .. } = slot.state else {
                    continue;
                };
                match slot.activity {
                    Activity::Leading { run, revision } => {
                        outputs.push(RunOutput::BatchEnd(BatchEnd {
                            pipeline: key.pipeline,
                            run,
                            revision,
                            game: key.game,
                            session: key.session,
                            name: key.name,
                            count,
                            at: slot.deadline,
                        }))
                    }
                    Activity::Trailing(mut run) => {
                        resumed_exit |= run.event.kind == EventKind::GameExited;
                        let delay = slot.deadline.0.saturating_sub(run.context.now.0);
                        run.held_time = run.held_time.saturating_add(delay);
                        run.context.now = slot.deadline;
                        run.context.count = count;
                        self.run_stages(*run, ids, &mut outputs);
                    }
                    Activity::Throttle { .. } => {}
                }
            }
            if resumed_exit {
                self.reclaim_exit_cooldowns();
            }
        }
        outputs
    }

    /// Check the revision retention limit before requesting storage.
    pub fn check_install(&self, new: &PipelineSet) -> Result<(), InstallError> {
        if new.revision <= self.current.revision {
            return Err(InstallError::StaleRevision);
        }
        let retained_revisions: BTreeSet<_> = self
            .slots
            .iter()
            .filter(|(key, _)| self.keep_slot(key, new))
            .filter_map(|(_, slot)| match &slot.activity {
                Activity::Trailing(run) => Some(run.snapshot.revision),
                _ => None,
            })
            .collect();
        if retained_revisions.len() > 1 {
            return Err(InstallError::Busy);
        }
        Ok(())
    }

    /// Swap only if the new snapshot and any retained continuation snapshots
    /// fit within the two-revision limit. An error leaves all state untouched.
    pub fn install(&mut self, new: PipelineSet) -> Result<Vec<RunOutput>, InstallError> {
        self.check_install(&new)?;
        let old_revision = self.current.revision;
        let mut outputs = Vec::new();
        self.deadlines.clear();
        self.held = 0;
        for (mut key, slot) in std::mem::take(&mut self.slots) {
            if self.keep_slot(&key, &new) {
                if key.revision == old_revision {
                    key.revision = new.revision;
                }
                self.insert_slot(key, slot);
            } else if let Activity::Trailing(run) = slot.activity {
                outputs.push(run.record(RunState::Invalidated));
            }
        }
        self.current = Arc::new(new);
        self.reclaim_exit_cooldowns();
        Ok(outputs)
    }

    /// Discard windows that elapsed while suspended without replaying them.
    pub fn discard_expired_after_sleep(&mut self, now: MonoTime) -> Vec<RunOutput> {
        let mut outputs = Vec::new();
        while let Some((deadline, key)) = self.deadlines.first() {
            if *deadline > now {
                break;
            }
            let key = key.clone();
            match self.remove_slot(&key) {
                Some(Slot {
                    activity: Activity::Trailing(run),
                    ..
                }) => {
                    outputs.push(run.record(RunState::Dropped(DropReason::TooOld)));
                }
                Some(_) => {}
                None => {
                    self.deadlines.pop_first();
                    outputs.push(RunOutput::Problem {
                        pipeline: key.pipeline,
                        problem: PipelineProblem::StageFault,
                    });
                }
            }
        }
        self.reclaim_exit_cooldowns();
        outputs
    }

    pub fn cancel_session(&mut self, session: SessionId) -> Vec<RunOutput> {
        let keys: Vec<_> = self
            .slots
            .keys()
            .filter(|key| key.session == Some(session))
            .cloned()
            .collect();
        let mut outputs = Vec::new();
        for key in keys {
            if let Some(Slot {
                activity: Activity::Trailing(run),
                ..
            }) = self.remove_slot(&key)
            {
                outputs.push(run.record(RunState::Dropped(DropReason::SessionEnded)));
            }
        }
        outputs
    }

    fn keep_slot(&self, key: &SlotKey, new: &PipelineSet) -> bool {
        if key.revision != self.current.revision {
            return true;
        }
        let (Some(old_pipeline), Some(new_pipeline)) = (
            self.current.pipeline(&key.pipeline),
            new.pipeline(&key.pipeline),
        ) else {
            return false;
        };
        old_pipeline
            .stages
            .iter()
            .position(|stage| stage.id == key.stage)
            .is_some_and(|index| old_pipeline.compatible_through(new_pipeline, index))
    }

    fn slot_key(&self, run: &PendingRun, index: usize, stage: &CompiledStage) -> SlotKey {
        let original = &run.snapshot.entries[run.index];
        let shares_current = self
            .current
            .pipeline(&original.id)
            .is_some_and(|current| original.compatible_through(current, index));
        let (pipeline, stage_id) = match &stage.kind {
            StageKind::Throttle {
                owner: Some(owner), ..
            } => owner.clone(),
            _ => (run.context.pipeline.clone(), stage.id.clone()),
        };
        SlotKey {
            zone_scoped: matches!(
                stage.kind,
                StageKind::Throttle {
                    scope: stage::Scope::Zone,
                    ..
                }
            ),
            revision: if shares_current {
                self.current.revision
            } else {
                run.snapshot.revision
            },
            pipeline,
            stage: stage_id,
            game: run.context.game,
            session: run.context.session,
            name: match stage.kind {
                StageKind::Coalesce { by_name: true, .. }
                | StageKind::Throttle { by_name: true, .. } => run.context.name.clone(),
                _ => None,
            },
        }
    }

    fn insert_slot(&mut self, key: SlotKey, slot: Slot) {
        if slot.deadline.0 != Duration::MAX {
            self.deadlines.insert((slot.deadline, key.clone()));
        }
        if matches!(slot.activity, Activity::Trailing(_)) {
            self.held += 1;
        }
        self.slots.insert(key, slot);
    }

    fn remove_slot(&mut self, key: &SlotKey) -> Option<Slot> {
        let slot = self.slots.remove(key)?;
        self.deadlines.remove(&(slot.deadline, key.clone()));
        if matches!(slot.activity, Activity::Trailing(_)) {
            self.held -= 1;
        }
        Some(slot)
    }

    fn run_stages(
        &mut self,
        mut run: PendingRun,
        ids: &mut impl IdSource,
        outputs: &mut Vec<RunOutput>,
    ) {
        let snapshot = Arc::clone(&run.snapshot);
        let pipeline = &snapshot.entries[run.index];
        for (index, stage) in pipeline.stages.iter().enumerate().skip(run.next_stage) {
            run.next_stage = index + 1;
            let invocation = StageInvocation {
                stage,
                event: &run.event,
                session: &run.session,
                stale_zone: run.stale_zone,
            };
            let key = self.slot_key(&run, index, stage);
            let slots = self.slots.len();
            let existing = self.slots.get_mut(&key);
            if existing.is_none() && exceeds_limits(stage, slots, self.held) {
                run.trace(stage, Err(StageFault::Capacity), Vec::new());
                run.report(PipelineProblem::WindowLimit, outputs);
                return;
            }

            let mut fresh = StageState::Empty;
            let state = existing.map_or(&mut fresh, |slot| &mut slot.state);
            let mut checks = Vec::new();
            let decision = invocation.process_traced(&mut run.context, state, &mut checks);
            run.trace(stage, decision, checks);
            match decision {
                Ok(StageDecision::Continue) => match fresh {
                    StageState::Empty => {}
                    StageState::Window { until, .. } => self.insert_slot(
                        key,
                        Slot {
                            state: fresh,
                            deadline: until,
                            activity: Activity::Leading {
                                run: run.context.run_id,
                                revision: run.snapshot.revision,
                            },
                        },
                    ),
                    StageState::Throttle { until } => self.insert_slot(
                        key,
                        Slot {
                            state: fresh,
                            deadline: until,
                            activity: Activity::Throttle {
                                exit: run.event.kind == EventKind::GameExited,
                            },
                        },
                    ),
                },
                Ok(StageDecision::Hold(deadline)) => {
                    outputs.push(run.record(RunState::Held(deadline)));
                    self.insert_slot(
                        key,
                        Slot {
                            state: fresh,
                            deadline,
                            activity: Activity::Trailing(Box::new(run)),
                        },
                    );
                    return;
                }
                Ok(StageDecision::Drop(reason)) => {
                    outputs.push(run.record(RunState::Dropped(reason)));
                    return;
                }
                Err(_) => {
                    run.report(PipelineProblem::StageFault, outputs);
                    return;
                }
            }
        }
        schedule(run, ids, outputs);
    }
}

fn exceeds_limits(stage: &CompiledStage, slots: usize, held: usize) -> bool {
    match stage.kind {
        StageKind::Coalesce { window, edge, .. } if !window.is_zero() => {
            slots >= MAX_WINDOW_KEYS || edge == Edge::Trailing && held >= MAX_HELD_RUNS
        }
        StageKind::Throttle { window, .. } if !window.is_zero() => slots >= MAX_WINDOW_KEYS,
        _ => false,
    }
}

fn schedule(mut run: PendingRun, ids: &mut impl IdSource, outputs: &mut Vec<RunOutput>) {
    let pipeline = &run.snapshot.entries[run.index];
    // The branch sees the same frozen facts and post-group count as the last stage.
    let mut use_else = false;
    if let Some(condition) = &pipeline.branch {
        let mut count_checks = Vec::new();
        let result = condition.evaluate(&run.event, &run.context, &mut count_checks);
        let (branch, decision) = match result {
            Fact::Known(true) => ("Then", StageDecision::Continue),
            Fact::Known(false) => ("Else", StageDecision::Continue),
            Fact::Unknown => ("Unknown", StageDecision::Drop(DropReason::UnknownContext)),
        };
        run.trace.push(TraceStep {
            stage: StageId("branch".into()),
            at: run.context.now,
            decision: Ok(decision),
            count_checks,
            cooldown: None,
            branch: Some(branch),
        });
        let Fact::Known(matches) = result else {
            outputs.push(run.record(RunState::Dropped(DropReason::UnknownContext)));
            return;
        };
        use_else = !matches;
    }
    // Admission of the source event took place before any stage was held.
    // Discount scheduled hold time when the arbiter checks a prepared intent.
    let received_at = run.event.received_at.after(run.held_time);
    let mut intents = Vec::with_capacity(pipeline.actions.len());
    for (index, action) in pipeline.actions.iter().enumerate() {
        if action.on_else != use_else {
            continue;
        }
        let Some(id) = ids.next_id().map(IntentId) else {
            run.report(PipelineProblem::IdExhausted, outputs);
            return;
        };
        let intent = Intent {
            id,
            run: run.context.run_id,
            seq: run.context.seq,
            session: run.context.session,
            target: action.target.clone(),
            resource: action.resource.clone(),
            action: action.id.clone(),
            params: Arc::clone(&action.params),
            priority: pipeline.priority,
            start_deadline: received_at.after(action.start_deadline),
            duration: action.duration,
        };
        intents.push(PreparedIntent {
            intent,
            received_at,
            accept_max_age: run.snapshot.accept_max_age,
            pipeline: pipeline.id.clone(),
            pipeline_priority: pipeline.priority,
            action_index: index,
            execution: action.execution,
            supports_cancel: action.supports_cancel,
            restore_after: action.restore_after,
            timeout: action.timeout,
        });
    }
    outputs.push(run.record(RunState::Scheduled(intents)));
}
