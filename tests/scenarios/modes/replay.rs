use fl_contracts::generated::{ConfigDocument, TargetConfig};
use fl_domain::action::{ActionDescriptor, ExecutionKind, SchemaDocument, TargetHandle};
use fl_domain::ids::{
    ActionId, EventId, EventName, Game, Generation, IdSource, ResourceKey, SessionId, TargetId,
};
use fl_domain::pipeline::{DropReason, Fact, GameContext};
use fl_domain::time::MonoTime;
use fl_engine::arbiter::{ArbiterState, ExecutionEffect, SchedulingContext, TargetStatus};
use fl_engine::intents::{CancelReason, TerminalState};
use fl_engine::modes::{
    ConfirmedTest, Execution, ExecutionMode, ModeFault, Modes, RunState, SyntheticEvent, Trace,
};
use fl_engine::pipeline::{
    ActionBinding, BindingError, CompileMode, Event, EventKind, ManifestRegistry, PipelineRuntime,
    SessionSnapshot, compile,
};
use serde_json::{Value, json};
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

struct Registry;

impl ManifestRegistry for Registry {
    fn bind(
        &self,
        target: &TargetConfig,
        action: &ActionId,
        _: &Value,
    ) -> Result<ActionBinding, BindingError> {
        Ok(ActionBinding {
            target: TargetHandle {
                id: TargetId(target.id.clone()),
                generation: Generation(1),
            },
            resource: ResourceKey("fixture-resource".into()),
            descriptor: ActionDescriptor {
                id: action.clone(),
                version: NonZeroU32::MIN,
                params_schema: SchemaDocument(Arc::from(
                    r#"{"type":"object","additionalProperties":false}"#,
                )),
                execution: ExecutionKind::Instant,
                supports_cancel: false,
                supports_restore: false,
            },
            default_duration: Duration::ZERO,
        })
    }
}

#[derive(Default)]
struct Schedule(u64);
impl IdSource for Schedule {
    fn next_id(&mut self) -> Option<u64> {
        self.0 = self.0.checked_add(1)?;
        Some(self.0)
    }
}
impl SchedulingContext for Schedule {
    fn target_status(&self, _: &TargetHandle) -> TargetStatus {
        TargetStatus::Available
    }
}

fn ms(value: u64) -> MonoTime {
    MonoTime(Duration::from_millis(value))
}

fn runtime(revision: u64, stages: Vec<Value>) -> PipelineRuntime {
    let doc: ConfigDocument = serde_json::from_value(json!({
        "schemaVersion":1, "revision":revision, "commitId":"fixture",
        "games":{}, "targets":[{
            "id":"fixture", "name":"Fixture", "plugin":"webhook", "config":{},
            "secrets":{"url":"secret://targets/fixture/url/v1"}
        }],
        "pipelines":[{
            "id":"pipeline", "name":"Fixture pipeline", "trigger":{"type":"drop"},
            "stages":stages,
            "actions":[{"target":"fixture","action":"post","params":{}}]
        }]
    }))
    .unwrap();
    PipelineRuntime::new(compile(&doc, &Registry, CompileMode::LivePatch).unwrap())
}

fn leading() -> Value {
    json!({"stageId":"batch","use":"coalesce","windowMs":500,"edge":"leading"})
}

fn trailing() -> Value {
    json!({"stageId":"batch","use":"coalesce","windowMs":500,"edge":"trailing"})
}

fn requires_game() -> Value {
    json!({"stageId":"session","use":"require_game_session"})
}

fn synthetic() -> SyntheticEvent {
    SyntheticEvent {
        local_time: None,
        game: Game::Poe1,
        kind: EventKind::Drop,
        name: Some(EventName("chaos".into())),
    }
}

fn event(id: u64, now: MonoTime) -> Arc<Event> {
    Arc::new(Event {
        local_time: None,
        id: EventId(id),
        seq: id,
        received_at: now,
        game: Game::Poe1,
        kind: EventKind::Drop,
        name: Some(EventName("chaos".into())),
        test: false,
    })
}

fn session() -> SessionSnapshot {
    SessionSnapshot::Verified {
        id: SessionId {
            pid: NonZeroU32::MIN,
            process_start_time: SystemTime::UNIX_EPOCH,
        },
        game: Game::Poe1,
        context: GameContext {
            zone: Fact::Unknown,
            is_town: Fact::Unknown,
            is_hideout: Fact::Unknown,
        },
    }
}

struct Harness {
    modes: Modes,
    live: PipelineRuntime,
    arbiter: ArbiterState,
    scheduling: Schedule,
}

impl Harness {
    fn new(stages: Vec<Value>) -> Self {
        Self {
            modes: Modes::default(),
            live: runtime(1, stages),
            arbiter: ArbiterState::default(),
            scheduling: Schedule::default(),
        }
    }

    fn set(&mut self, mode: ExecutionMode) -> fl_engine::modes::ModeEffects {
        self.modes
            .set_mode(mode, &mut self.live, &mut self.arbiter)
            .unwrap()
    }

    fn feed(&mut self, id: u64, now: MonoTime) -> fl_engine::modes::ModeEffects {
        self.modes.observe_event(
            event(id, now),
            session(),
            now,
            &mut Execution {
                live: &mut self.live,
                arbiter: &mut self.arbiter,
                context: &mut self.scheduling,
            },
        )
    }

    fn advance(&mut self, now: MonoTime) -> fl_engine::modes::ModeEffects {
        self.modes.advance(
            now,
            &mut Execution {
                live: &mut self.live,
                arbiter: &mut self.arbiter,
                context: &mut self.scheduling,
            },
        )
    }

    fn test(&mut self, now: MonoTime) -> Result<fl_engine::modes::ModeEffects, ModeFault> {
        self.modes.test_event(
            ConfirmedTest::new(synthetic(), true)?,
            now,
            &mut Execution {
                live: &mut self.live,
                arbiter: &mut self.arbiter,
                context: &mut self.scheduling,
            },
        )
    }
}

#[test]
fn modes_dry_run_preserves_working_state() {
    let mut test = Harness::new(vec![requires_game(), leading()]);
    let real = test.feed(100, ms(0));
    assert!(matches!(
        real.execution.as_slice(),
        [ExecutionEffect::Start { .. }]
    ));
    let live_ids = test.scheduling.0;
    let original_deadline = test.live.next_deadline();
    let preview = test
        .modes
        .dry_run(synthetic(), session(), ms(1), &test.live);
    assert!(preview.execution.is_empty());
    assert!(matches!(
        preview.traces.as_slice(),
        [Trace::Run {
            mode: ExecutionMode::DryRun,
            state: RunState::Dropped(DropReason::Coalesced),
            ..
        }]
    ));
    assert_eq!(test.live.next_deadline(), original_deadline);
    assert_eq!(test.scheduling.0, live_ids);
    let at_end = test.advance(ms(500));
    assert!(matches!(at_end.traces.as_slice(), [Trace::Batch { batch, .. }] if batch.count == 1));
}

#[test]
fn modes_log_only_never_executes_actions() {
    let mut test = Harness::new(vec![requires_game(), trailing()]);
    test.set(ExecutionMode::LogOnly);
    let first = test.feed(100, ms(0));
    assert!(first.execution.is_empty());
    assert!(matches!(
        first.traces.as_slice(),
        [Trace::Run {
            mode: ExecutionMode::LogOnly,
            state: RunState::Held(_),
            ..
        }]
    ));
    let end = test.advance(ms(500));
    assert!(end.execution.is_empty());
    assert!(matches!(end.traces.as_slice(), [Trace::Run {
        mode: ExecutionMode::LogOnly, state: RunState::Planned(actions), ..
    }] if actions.len() == 1));
    assert_eq!(test.live.active_keys(), 0);
    test.set(ExecutionMode::Live);
    let next = test.feed(101, ms(501));
    assert!(matches!(
        next.traces.as_slice(),
        [Trace::Run {
            mode: ExecutionMode::Live,
            state: RunState::Held(_),
            ..
        }]
    ));
    assert!(matches!(
        test.advance(ms(1001)).execution.as_slice(),
        [ExecutionEffect::Start { .. }]
    ));
}

#[test]
fn modes_explicit_test_uses_real_arbiter_without_a_live_session() {
    let mut test = Harness::new(vec![requires_game(), leading()]);
    assert!(matches!(
        ConfirmedTest::new(synthetic(), false),
        Err(ModeFault::ConfirmationRequired)
    ));
    let first = test.test(ms(0)).unwrap();
    assert!(
        matches!(first.execution.as_slice(), [ExecutionEffect::Start { intent, .. }] if intent.session.is_none())
    );
    let live = test.feed(100, ms(1));
    assert!(live.execution.is_empty());
    assert_eq!(
        test.arbiter
            .waiting_count(&ResourceKey("fixture-resource".into())),
        1
    );
    assert!(matches!(
        live.traces.as_slice(),
        [Trace::Run {
            mode: ExecutionMode::Live,
            state: RunState::Scheduled(_),
            ..
        }]
    ));
    assert!(matches!(
        first.traces.as_slice(),
        [Trace::Run {
            mode: ExecutionMode::TestEvent,
            state: RunState::Scheduled(_),
            ..
        }]
    ));
    test.set(ExecutionMode::LogOnly);
    assert!(matches!(
        test.test(ms(2)),
        Err(ModeFault::ExecutionSuppressed)
    ));
}

#[test]
fn modes_pause_cancels_waiters_and_keeps_health() {
    let mut test = Harness::new(vec![]);
    let active = test.feed(100, ms(0));
    assert!(matches!(
        active.execution.as_slice(),
        [ExecutionEffect::Start { .. }]
    ));
    assert!(test.feed(101, ms(1)).execution.is_empty());
    let paused = test.set(ExecutionMode::Paused);
    assert!(
        matches!(paused.execution.as_slice(), [ExecutionEffect::Terminal(result)]
        if matches!(result.state, TerminalState::Cancelled { reason: CancelReason::Paused, .. }))
    );
    assert!(test.feed(102, ms(2)).traces.is_empty());
    assert!(test.advance(ms(3)).execution.is_empty());
    assert!(test.modes.next_deadline(&test.live).is_none());
    assert!(matches!(
        test.test(ms(4)),
        Err(ModeFault::ExecutionSuppressed)
    ));
    // No health or problem state is owned by execution modes. An actor can
    // continue processing health control observations throughout the pause.
    assert_eq!(test.modes.current(), ExecutionMode::Paused);
    test.modes.resume(&mut test.live, &mut test.arbiter);
    assert_eq!(test.modes.current(), ExecutionMode::Live);
}

#[test]
fn modes_trailing_real_tests_wait_for_virtual_deadline_and_are_cancelled_on_pause() {
    let mut test = Harness::new(vec![requires_game(), trailing()]);
    let before = test.test(ms(0)).unwrap();
    assert!(before.execution.is_empty());
    assert_eq!(test.modes.next_deadline(&test.live), Some(ms(500)));
    let paused = test.set(ExecutionMode::Paused);
    assert!(matches!(
        paused.traces.as_slice(),
        [Trace::Run {
            mode: ExecutionMode::TestEvent,
            state: RunState::Invalidated,
            ..
        }]
    ));
    test.modes.resume(&mut test.live, &mut test.arbiter);
    assert!(test.advance(ms(500)).execution.is_empty());
    test.test(ms(501)).unwrap();
    assert!(test.advance(ms(1000)).execution.is_empty());
    assert!(matches!(
        test.advance(ms(1001)).execution.as_slice(),
        [ExecutionEffect::Start { .. }]
    ));
}

#[test]
fn modes_rejected_test_preserves_obsolete_window_traces_for_refresh() {
    let mut harness = Harness::new(vec![requires_game(), trailing()]);
    harness.test(ms(0)).unwrap();
    harness.live = runtime(2, vec![requires_game(), trailing()]);
    harness.scheduling.0 = u64::MAX;
    assert!(matches!(harness.test(ms(1)), Err(ModeFault::IdExhausted)));
    let effects = harness.advance(ms(2));
    assert!(matches!(
        effects.traces.as_slice(),
        [Trace::Run {
            mode: ExecutionMode::TestEvent,
            state: RunState::Invalidated,
            ..
        }]
    ));
    assert!(effects.execution.is_empty());
}
