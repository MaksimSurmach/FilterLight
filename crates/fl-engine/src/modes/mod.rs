//! Actor-owned execution modes and isolated test windows.
mod traces;

pub use traces::{ModeEffects, PlannedAction, RunState, Trace};

use crate::{
    arbiter::{ArbiterState, SchedulingContext},
    pipeline::{Event, EventKind, PipelineRuntime, SessionSnapshot},
};
use fl_domain::{
    ids::{EventId, EventName, Game, IdSource},
    time::MonoTime,
};
use std::collections::BTreeMap;
use std::sync::Arc;

const MAX_PENDING_TESTS: usize = 8;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ExecutionMode {
    #[default]
    Live,
    LogOnly,
    DryRun,
    TestEvent,
    Paused,
}

#[derive(Clone, Debug)]
pub struct SyntheticEvent {
    pub local_time: Option<crate::pipeline::LocalTime>,
    pub game: Game,
    pub kind: EventKind,
    pub name: Option<EventName>,
}

impl SyntheticEvent {
    fn build(self, id: EventId, seq: u64, now: MonoTime) -> Arc<Event> {
        Arc::new(Event {
            local_time: self.local_time,
            id,
            seq,
            received_at: now,
            game: self.game,
            kind: self.kind,
            name: self.name,
            test: true,
        })
    }
}

/// Bounded replay against a private draft. This path has no access to the
/// dispatcher, live windows, target state, or persistent event identifiers.
pub struct Simulation {
    pub event: SyntheticEvent,
    pub context: fl_domain::pipeline::GameContext,
    pub burst_count: u8,
    pub spacing_ms: u16,
}

impl Simulation {
    pub fn replay(
        self,
        plan: crate::pipeline::PipelineSet,
        start: MonoTime,
    ) -> Vec<crate::pipeline::RunOutput> {
        let mut runtime = PipelineRuntime::new(plan);
        let mut ids = PreviewIds(u64::MAX);
        let session = SessionSnapshot::Simulation(self.context);
        let mut outputs = Vec::new();
        for index in 0..u64::from(self.burst_count) {
            let delta = std::time::Duration::from_millis(index * u64::from(self.spacing_ms));
            let now = start.after(delta);
            let mut input = self.event.clone();
            input.local_time = input.local_time.map(|time| time.after(delta));
            let event = input.build(EventId(index + 1), index + 1, now);
            outputs.extend(runtime.process_event(event, session.clone(), now, &mut ids));
        }
        // Every resumed continuation advances past the stage that held it.
        // Interval-only deadlines never keep a simulation running.
        while runtime.held_runs() > 0
            && let Some(at) = runtime.next_deadline()
        {
            outputs.extend(runtime.advance(at, &mut ids));
        }
        outputs
    }
}

/// A real-action command must carry a separate explicit confirmation.
pub struct ConfirmedTest(SyntheticEvent);

impl ConfirmedTest {
    pub fn new(event: SyntheticEvent, confirmed: bool) -> Result<Self, ModeFault> {
        if confirmed {
            Ok(Self(event))
        } else {
            Err(ModeFault::ConfirmationRequired)
        }
    }

    pub fn with_host_time(mut self, time: Option<crate::pipeline::LocalTime>) -> Self {
        self.0.local_time = time;
        self
    }

    pub fn event(&self) -> &SyntheticEvent {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum ModeFault {
    #[error("use a dedicated command for a one-time execution mode")]
    TransientMode,
    #[error("confirm that the test can execute real actions")]
    ConfirmationRequired,
    #[error("real tests require live execution mode")]
    ExecutionSuppressed,
    #[error("too many test events are waiting")]
    TestCapacity,
    #[error("the core has exhausted its event identifiers")]
    IdExhausted,
}

#[derive(Default)]
pub struct Modes {
    defer_submission: bool,
    current: ExecutionMode,
    before_pause: ExecutionMode,
    log: Option<PipelineRuntime>,
    tests: BTreeMap<EventId, PipelineRuntime>,
}

impl Modes {
    /// The production actor must encode plugin parameters and start traces
    /// before submitting prepared actions to the shared arbiter.
    pub fn for_actor() -> Self {
        Self {
            defer_submission: true,
            ..Self::default()
        }
    }

    fn effects(&self) -> ModeEffects {
        ModeEffects {
            deferred: self.defer_submission.then(Vec::new),
            ..ModeEffects::default()
        }
    }

    pub fn cancel_session(&mut self, session: fl_domain::ids::SessionId) -> ModeEffects {
        let mut effects = self.effects();
        if let Some(log) = &mut self.log {
            effects.record(ExecutionMode::LogOnly, log.cancel_session(session));
        }
        effects
    }
    pub fn current(&self) -> ExecutionMode {
        self.current
    }

    pub fn resume(
        &mut self,
        live: &mut PipelineRuntime,
        arbiter: &mut ArbiterState,
    ) -> ModeEffects {
        if self.current == ExecutionMode::Paused {
            self.select(self.before_pause, live, arbiter)
        } else {
            ModeEffects::default()
        }
    }

    /// The persistent operating mode changes on the actor. Existing worker
    /// operations can finish, but waiting work cannot escape a suppression mode.
    pub fn set_mode(
        &mut self,
        mode: ExecutionMode,
        live: &mut PipelineRuntime,
        arbiter: &mut ArbiterState,
    ) -> Result<ModeEffects, ModeFault> {
        match mode {
            ExecutionMode::DryRun | ExecutionMode::TestEvent => Err(ModeFault::TransientMode),
            _ => Ok(self.select(mode, live, arbiter)),
        }
    }

    fn select(
        &mut self,
        mode: ExecutionMode,
        live: &mut PipelineRuntime,
        arbiter: &mut ArbiterState,
    ) -> ModeEffects {
        let before = self.current;
        let mut effects = self.effects();
        if before == mode {
            return effects;
        }
        if mode == ExecutionMode::Paused {
            self.before_pause = before;
        }
        if matches!(mode, ExecutionMode::LogOnly | ExecutionMode::Paused) {
            effects.execution = arbiter.cancel_waiting_on_pause();
            effects.record(ExecutionMode::Live, live.invalidate_windows());
            for (_, mut test) in std::mem::take(&mut self.tests) {
                effects.record(ExecutionMode::TestEvent, test.invalidate_windows());
            }
        }
        if let Some(mut log) = self.log.take() {
            effects.record(ExecutionMode::LogOnly, log.invalidate_windows());
        }
        self.current = mode;
        if mode == ExecutionMode::LogOnly {
            self.log = Some(live.isolated());
        }
        effects
    }

    pub fn observe_event(
        &mut self,
        event: Arc<Event>,
        session: SessionSnapshot,
        now: MonoTime,
        execution: &mut Execution<'_, impl SchedulingContext>,
    ) -> ModeEffects {
        let mut effects = self.refresh(execution.live);
        if event.test || matches!(session, SessionSnapshot::TestEvent) {
            return effects;
        }
        match self.current {
            ExecutionMode::Live => {
                let runs = execution
                    .live
                    .process_event(event, session, now, execution.context);
                effects.execute(ExecutionMode::Live, runs, now, execution);
            }
            ExecutionMode::LogOnly => {
                if let Some(log) = self.log.as_mut() {
                    let runs = log.process_event(event, session, now, execution.context);
                    effects.record(ExecutionMode::LogOnly, runs);
                }
            }
            ExecutionMode::Paused | ExecutionMode::DryRun | ExecutionMode::TestEvent => {}
        }
        effects
    }

    pub fn next_deadline(&self, live: &PipelineRuntime) -> Option<MonoTime> {
        let main = match self.current {
            ExecutionMode::Live => live.next_deadline(),
            ExecutionMode::LogOnly => self.log.as_ref().and_then(PipelineRuntime::next_deadline),
            _ => None,
        };
        main.into_iter()
            .chain(
                self.tests
                    .values()
                    .filter_map(PipelineRuntime::next_deadline),
            )
            .min()
    }

    pub fn advance(
        &mut self,
        now: MonoTime,
        execution: &mut Execution<'_, impl SchedulingContext>,
    ) -> ModeEffects {
        let mut effects = self.refresh(execution.live);
        match self.current {
            ExecutionMode::Live => {
                let runs = execution.live.advance(now, execution.context);
                effects.execute(ExecutionMode::Live, runs, now, execution);
                for test in self.tests.values_mut() {
                    let runs = test.advance(now, execution.context);
                    effects.execute(ExecutionMode::TestEvent, runs, now, execution);
                }
                self.tests.retain(|_, test| test.next_deadline().is_some());
            }
            ExecutionMode::LogOnly => {
                if let Some(log) = self.log.as_mut() {
                    effects.record(ExecutionMode::LogOnly, log.advance(now, execution.context));
                }
            }
            _ => {}
        }
        effects
    }

    /// Dry-run uses the same stage decisions with a private copy and never
    /// constructs execution effects. Timers already due in the copy may
    /// contribute to the simulation but only the requested event is returned.
    pub fn dry_run(
        &self,
        event: SyntheticEvent,
        session: SessionSnapshot,
        now: MonoTime,
        live: &PipelineRuntime,
    ) -> ModeEffects {
        let mut copy = if self.current == ExecutionMode::LogOnly {
            self.log
                .as_ref()
                .filter(|log| same_revision(log, live))
                .map_or_else(|| live.isolated(), Clone::clone)
        } else {
            live.clone()
        };
        // Private preview IDs occupy a separate range. They never enter live
        // bookkeeping, operation tracking or target scheduling.
        let mut ids = PreviewIds(u64::MAX);
        let id = EventId(u64::MAX);
        let invalid_simulated_session = matches!(session, SessionSnapshot::NoSession);
        let session = if invalid_simulated_session {
            SessionSnapshot::TestEvent
        } else {
            session
        };
        let mut effects = self.effects();
        let outputs = copy.process_event(event.build(id, u64::MAX, now), session, now, &mut ids);
        effects.record_preview(id, outputs);
        effects
    }

    pub fn test_event(
        &mut self,
        test: ConfirmedTest,
        now: MonoTime,
        execution: &mut Execution<'_, impl SchedulingContext>,
    ) -> Result<ModeEffects, ModeFault> {
        if self.current != ExecutionMode::Live {
            return Err(ModeFault::ExecutionSuppressed);
        }

        let current_tests = self
            .tests
            .values()
            .filter(|test| same_revision(test, execution.live))
            .count();
        if current_tests >= MAX_PENDING_TESTS {
            return Err(ModeFault::TestCapacity);
        }
        let id = execution
            .context
            .next_id()
            .map(EventId)
            .ok_or(ModeFault::IdExhausted)?;
        // A rejected test leaves obsolete windows for the next successful
        // refresh, which can return their terminal traces to the actor.
        let mut effects = self.refresh(execution.live);
        let mut isolated = execution.live.isolated();
        let runs = isolated.process_event(
            test.0.build(id, id.0, now),
            SessionSnapshot::TestEvent,
            now,
            execution.context,
        );
        effects.execute(ExecutionMode::TestEvent, runs, now, execution);
        if isolated.next_deadline().is_some() {
            self.tests.insert(id, isolated);
        }
        Ok(effects)
    }

    /// Invalidate isolated executions built against an older config. Live
    /// stage compatibility remains owned by PipelineRuntime::install.
    fn refresh(&mut self, live: &PipelineRuntime) -> ModeEffects {
        let mut effects = self.effects();
        let replace_log = self.current == ExecutionMode::LogOnly
            && self
                .log
                .as_ref()
                .is_none_or(|log| !same_revision(log, live));
        if replace_log && let Some(mut previous) = self.log.replace(live.isolated()) {
            effects.record(ExecutionMode::LogOnly, previous.invalidate_windows());
        }
        self.tests.retain(|_, pending| {
            if same_revision(pending, live) {
                return true;
            }
            effects.record(ExecutionMode::TestEvent, pending.invalidate_windows());
            false
        });
        effects
    }
}

fn same_revision(left: &PipelineRuntime, right: &PipelineRuntime) -> bool {
    left.snapshot().revision() == right.snapshot().revision()
}

/// The real arbiter is shared by ordinary and explicitly confirmed test actions.
pub struct Execution<'a, C> {
    pub live: &'a mut PipelineRuntime,
    pub arbiter: &'a mut ArbiterState,
    pub context: &'a mut C,
}

struct PreviewIds(u64);

impl IdSource for PreviewIds {
    fn next_id(&mut self) -> Option<u64> {
        self.0 = self.0.checked_sub(1)?;
        Some(self.0)
    }
}
