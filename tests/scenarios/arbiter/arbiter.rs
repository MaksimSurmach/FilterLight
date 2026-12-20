use super::*;
use fl_domain::action::{ActionResult, FaultKind};
use fl_domain::ids::{ActionId, IntentId, PipelineId, RunId, TargetId};
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::SystemTime;

struct Context {
    next: u64,
    targets: BTreeMap<TargetId, (Generation, bool)>,
    limits: ResourceLimits,
    incapable: bool,
}

impl Context {
    fn new() -> Self {
        Self {
            next: 0,
            targets: ["lamp", "alias"]
                .into_iter()
                .map(|name| (TargetId(name.into()), (Generation(1), true)))
                .collect(),
            limits: ResourceLimits::default(),
            incapable: false,
        }
    }

    fn set_target(&mut self, name: &str, generation: u64, available: bool) {
        self.targets
            .insert(TargetId(name.into()), (Generation(generation), available));
    }
}

impl IdSource for Context {
    fn next_id(&mut self) -> Option<u64> {
        self.next = self.next.checked_add(1)?;
        Some(self.next)
    }
}

impl SchedulingContext for Context {
    fn target_status(&self, target: &TargetHandle) -> TargetStatus {
        match self.targets.get(&target.id) {
            Some(&(generation, available)) if generation == target.generation => {
                if available {
                    TargetStatus::Available
                } else {
                    TargetStatus::Unavailable
                }
            }
            _ => TargetStatus::Replaced,
        }
    }

    fn limits(&self, _resource: &ResourceKey) -> ResourceLimits {
        self.limits
    }

    fn capability_available(&self, _intent: &Intent) -> bool {
        !self.incapable
    }
}

fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

fn time(value: u64) -> MonoTime {
    MonoTime(ms(value))
}

fn resource() -> ResourceKey {
    ResourceKey("physical-lamp".into())
}

fn work(id: u64, priority: u8) -> ScheduledIntent {
    ScheduledIntent {
        intent: Intent {
            id: IntentId(id),
            run: RunId(id),
            seq: id,
            session: None,
            target: TargetHandle {
                id: TargetId("lamp".into()),
                generation: Generation(1),
            },
            resource: resource(),
            action: ActionId("flash".into()),
            params: Arc::from("{}"),
            priority,
            start_deadline: time(3_000),
            duration: ms(1_000),
        },
        received_at: time(0),
        accept_max_age: ms(1_500),
        pipeline: PipelineId("pipeline".into()),
        pipeline_priority: 50,
        action_index: 0,
        execution: ExecutionKind::Effect,
        supports_cancel: true,
        restore_after: true,
        timeout: ms(3_000),
    }
}

fn instant(id: u64, priority: u8) -> ScheduledIntent {
    let mut entry = work(id, priority);
    entry.execution = ExecutionKind::Instant;
    entry.intent.duration = Duration::ZERO;
    entry.restore_after = false;
    entry.supports_cancel = false;
    entry
}

fn start(effects: &[ExecutionEffect]) -> (IntentId, ExecutionKey, SnapshotUse) {
    let started: Vec<_> = effects
        .iter()
        .filter_map(|effect| match effect {
            ExecutionEffect::Start {
                execution,
                intent,
                snapshot,
                ..
            } => Some((intent.id, *execution, *snapshot)),
            _ => None,
        })
        .collect();
    assert_eq!(started.len(), 1);
    started[0]
}

fn no_start(effects: &[ExecutionEffect]) {
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, ExecutionEffect::Start { .. }))
    );
}

fn terminals(effects: &[ExecutionEffect]) -> Vec<(IntentId, TerminalState)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            ExecutionEffect::Terminal(result) => Some((result.intent, result.state.clone())),
            _ => None,
        })
        .collect()
}

fn restore(effects: &[ExecutionEffect]) -> (RestoreKey, ExecutionKey) {
    effects
        .iter()
        .find_map(|effect| match effect {
            ExecutionEffect::Restore {
                restore, snapshot, ..
            } => Some((*restore, *snapshot)),
            _ => None,
        })
        .expect("one restore operation")
}

fn completed(key: ExecutionKey) -> ExecutionCompletion {
    ExecutionCompletion::Finished(ActionResult {
        execution_id: key.id,
        generation: key.generation,
        outcome: ExecutionOutcome::Success,
        delivery: Delivery::Confirmed,
        latency: ms(20),
    })
}

fn cancelled(key: ExecutionKey, delivery: Delivery) -> ExecutionCompletion {
    ExecutionCompletion::Cancelled {
        execution_id: key.id,
        generation: key.generation,
        delivery,
    }
}

fn reports(effects: &[ExecutionEffect], expected: ArbiterProblem) -> usize {
    effects.iter().filter(|effect| matches!(effect, ExecutionEffect::Report { problem, .. } if *problem == expected)).count()
}

#[test]
fn higher_priority_preempts_cancellable_effect() {
    let mut arbiter = ArbiterState::default();
    let mut context = Context::new();
    let (_, original, snapshot) = start(&arbiter.submit(work(101, 80), time(0), &mut context));
    assert_eq!(snapshot, SnapshotUse::Capture(original));
    let mut death = work(102, 90);
    death.intent.duration = ms(2_000);
    let interruption = arbiter.submit(death, time(20), &mut context);
    assert!(
        matches!(interruption.as_slice(), [ExecutionEffect::Cancel { execution, deadline, .. }]
        if *execution == original && *deadline == time(3_020))
    );

    let acknowledgement = arbiter.complete(
        &resource(),
        cancelled(original, Delivery::Accepted),
        time(35),
        &mut context,
    );
    assert_eq!(
        terminals(&acknowledgement),
        [(IntentId(101), TerminalState::Preempted(Delivery::Accepted))]
    );
    let (intent, successor, snapshot) = start(&acknowledgement);
    assert_eq!(intent, IntentId(102));
    assert_eq!(snapshot, SnapshotUse::Reuse(original));
    assert_ne!(original, successor);
    assert!(acknowledgement.iter().any(|effect| matches!(effect,
        ExecutionEffect::Start { deadline, .. } if *deadline == time(5_035))));

    let finished = arbiter.complete(&resource(), completed(successor), time(2_035), &mut context);
    let (restore_key, snapshot) = restore(&finished);
    assert_eq!(snapshot, original);
    assert!(matches!(
        finished.as_slice(),
        [
            ExecutionEffect::Terminal(_),
            ExecutionEffect::Restore { .. }
        ]
    ));
    let recovered =
        arbiter.complete_restore(&resource(), restore_key, Ok(()), time(2_050), &mut context);
    assert!(matches!(
        recovered.as_slice(),
        [ExecutionEffect::Resolve {
            problem: ArbiterProblem::RestoreFailed,
            ..
        }]
    ));
    assert_eq!(arbiter.next_deadline(), None);
}

#[test]
fn noncancellable_target_finishes_first() {
    let mut arbiter = ArbiterState::default();
    let mut context = Context::new();
    let mut first = work(1, 80);
    first.supports_cancel = false;
    let (_, execution, _) = start(&arbiter.submit(first, time(0), &mut context));
    assert!(
        arbiter
            .submit(work(2, 90), time(20), &mut context)
            .is_empty()
    );
    assert_eq!(arbiter.waiting_count(&resource()), 1);
    let finished = arbiter.complete(&resource(), completed(execution), time(200), &mut context);
    assert!(matches!(
        terminals(&finished).as_slice(),
        [(IntentId(1), TerminalState::Done(_))]
    ));
    assert_eq!(start(&finished).0, IntentId(2));
}

#[test]
fn queue_overflow_preserves_best_waiters_and_prefers_freshness_at_equal_priority() {
    let mut arbiter = ArbiterState::default();
    let mut context = Context::new();
    let (_, execution, _) = start(&arbiter.submit(work(1, 100), time(0), &mut context));
    for (id, priority) in [(2, 20), (3, 10), (4, 20), (5, 5)] {
        assert!(
            arbiter
                .submit(work(id, priority), time(id), &mut context)
                .is_empty()
        );
    }

    let rejected = arbiter.submit(work(6, 1), time(6), &mut context);
    assert_eq!(
        terminals(&rejected),
        [(IntentId(6), TerminalState::Evicted)]
    );
    let replaced = arbiter.submit(work(7, 5), time(7), &mut context);
    assert_eq!(
        terminals(&replaced),
        [(IntentId(5), TerminalState::Evicted)]
    );
    assert_eq!(arbiter.waiting_count(&resource()), 4);

    let mut key = execution;
    for next in [2, 4, 3, 7] {
        let effects = arbiter.complete(&resource(), completed(key), time(100), &mut context);
        let (id, next_key, _) = start(&effects);
        assert_eq!(id, IntentId(next));
        key = next_key;
    }
}

#[test]
fn expired_high_priority_cannot_preempt_and_operation_deadline_is_independent() {
    let mut arbiter = ArbiterState::default();
    let mut context = Context::new();
    let (_, running, _) = start(&arbiter.submit(work(1, 10), time(0), &mut context));
    let mut stale = work(2, 100);
    stale.accept_max_age = ms(5);
    assert_eq!(
        terminals(&arbiter.submit(stale, time(6), &mut context)),
        [(
            IntentId(2),
            TerminalState::Expired(ExpiryReason::AdmissionAge)
        )]
    );

    let mut overdue = work(3, 100);
    overdue.intent.start_deadline = time(7);
    let expired = arbiter.submit(overdue, time(7), &mut context);
    assert_eq!(
        terminals(&expired),
        [(
            IntentId(3),
            TerminalState::Expired(ExpiryReason::StartDeadline)
        )]
    );
    assert!(matches!(expired.as_slice(), [ExecutionEffect::Terminal(_)]));

    let mut queued = work(4, 1);
    queued.intent.start_deadline = time(100);
    assert!(arbiter.submit(queued, time(8), &mut context).is_empty());
    assert_eq!(arbiter.next_deadline(), Some(time(100)));
    assert_eq!(
        terminals(&arbiter.tick(time(100), &mut context)),
        [(
            IntentId(4),
            TerminalState::Expired(ExpiryReason::StartDeadline)
        )]
    );
    assert_eq!(arbiter.next_deadline(), Some(time(4_000)));
    assert!(matches!(arbiter.tick(time(4_000), &mut context).as_slice(),
        [ExecutionEffect::Cancel { execution, .. }] if *execution == running));
    let timeout = arbiter.complete(
        &resource(),
        cancelled(running, Delivery::Unknown),
        time(4_001),
        &mut context,
    );
    assert_eq!(
        terminals(&timeout),
        [(
            IntentId(1),
            TerminalState::ExecutionTimedOut(Delivery::Unknown)
        )]
    );
    no_start(&timeout);
}

#[test]
fn aliases_share_one_physical_executor_and_serialize_restoration() {
    let mut arbiter = ArbiterState::default();
    let mut context = Context::new();
    let (_, first, _) = start(&arbiter.submit(work(1, 80), time(0), &mut context));
    let mut alias = work(2, 50);
    alias.intent.target.id = TargetId("alias".into());
    assert!(arbiter.submit(alias, time(10), &mut context).is_empty());

    let stopped = arbiter.complete(&resource(), completed(first), time(20), &mut context);
    let (ticket, saved) = restore(&stopped);
    assert_eq!(saved, first);
    no_start(&stopped);
    let restored = arbiter.complete_restore(&resource(), ticket, Ok(()), time(21), &mut context);
    let (id, second, capture) = start(&restored);
    assert_eq!(id, IntentId(2));
    assert_eq!(capture, SnapshotUse::Capture(second));
}

#[test]
fn effect_chain_restores_once_and_ignores_predecessor_callbacks() {
    let mut arbiter = ArbiterState::default();
    let mut context = Context::new();
    let (_, first, _) = start(&arbiter.submit(work(1, 100), time(0), &mut context));
    assert!(
        arbiter
            .submit(work(2, 90), time(10), &mut context)
            .is_empty()
    );
    assert!(
        arbiter
            .submit(work(3, 80), time(20), &mut context)
            .is_empty()
    );

    let result1 = arbiter.complete(&resource(), completed(first), time(30), &mut context);
    let (_, second, snapshot) = start(&result1);
    assert_eq!(snapshot, SnapshotUse::Reuse(first));
    assert!(
        !result1
            .iter()
            .any(|effect| matches!(effect, ExecutionEffect::Restore { .. }))
    );

    let result2 = arbiter.complete(&resource(), completed(second), time(40), &mut context);
    let (_, third, snapshot) = start(&result2);
    assert_eq!(snapshot, SnapshotUse::Reuse(first));
    assert!(
        !result2
            .iter()
            .any(|effect| matches!(effect, ExecutionEffect::Restore { .. }))
    );

    assert!(
        arbiter
            .complete(&resource(), completed(first), time(8_000), &mut context)
            .is_empty()
    );
    assert!(
        arbiter
            .complete(
                &resource(),
                completed(ExecutionKey {
                    id: third.id,
                    generation: Generation(8)
                }),
                time(50),
                &mut context
            )
            .is_empty()
    );
    let last = arbiter.complete(&resource(), completed(third), time(60), &mut context);
    let (restore_key, snapshot) = restore(&last);
    assert_eq!(snapshot, first);
    assert!(
        arbiter
            .complete_restore(
                &resource(),
                RestoreKey {
                    id: restore_key.id,
                    generation: Generation(8)
                },
                Ok(()),
                time(8_000),
                &mut context,
            )
            .is_empty()
    );
    arbiter.complete_restore(&resource(), restore_key, Ok(()), time(61), &mut context);
    assert!(
        arbiter
            .complete_restore(&resource(), restore_key, Ok(()), time(62), &mut context)
            .is_empty()
    );
}

#[test]
fn unavailable_target_has_empty_queue_and_does_not_redirect_old_work() {
    let mut arbiter = ArbiterState::default();
    let mut context = Context::new();
    let (_, active, _) = start(&arbiter.submit(instant(1, 0), time(0), &mut context));
    assert!(
        arbiter
            .submit(instant(2, 0), time(1), &mut context)
            .is_empty()
    );
    context.set_target("lamp", 1, false);
    assert_eq!(
        terminals(&arbiter.tick(time(2), &mut context)),
        [(
            IntentId(2),
            TerminalState::Skipped(SkipReason::TargetUnavailable)
        )]
    );
    for id in 3..20 {
        let effects = arbiter.submit(instant(id, 100), time(id), &mut context);
        assert_eq!(
            terminals(&effects),
            [(
                IntentId(id),
                TerminalState::Skipped(SkipReason::TargetUnavailable)
            )]
        );
        assert_eq!(arbiter.waiting_count(&resource()), 0);
    }
    context.set_target("lamp", 2, true);
    assert_eq!(
        terminals(&arbiter.submit(instant(20, 100), time(20), &mut context)),
        [(
            IntentId(20),
            TerminalState::Skipped(SkipReason::TargetReplaced)
        )]
    );

    let finished = arbiter.complete(&resource(), completed(active), time(30), &mut context);
    no_start(&finished);
    let mut current = instant(21, 100);
    current.intent.target.generation = Generation(2);
    assert_eq!(
        start(&arbiter.submit(current, time(31), &mut context))
            .1
            .generation,
        Generation(2)
    );
}

#[test]
fn instant_dispatch_preserves_sequence_and_parallelism_does_not_cross_aliases() {
    let mut arbiter = ArbiterState::default();
    let mut context = Context::new();
    let (_, first, _) = start(&arbiter.submit(instant(1, 0), time(0), &mut context));
    assert!(
        arbiter
            .submit(instant(2, 0), time(1), &mut context)
            .is_empty()
    );
    assert!(
        arbiter
            .submit(instant(3, 100), time(2), &mut context)
            .is_empty()
    );
    let ready = arbiter.complete(&resource(), completed(first), time(3), &mut context);
    let (id, second, _) = start(&ready);
    assert_eq!(id, IntentId(2));

    context.limits = ResourceLimits::new(4, NonZeroU8::new(2).unwrap()).unwrap();
    let (_, third, _) = start(&arbiter.tick(time(4), &mut context));
    let mut alias = instant(4, 100);
    alias.intent.target.id = TargetId("alias".into());
    assert!(arbiter.submit(alias, time(5), &mut context).is_empty());
    let completed_second = arbiter.complete(&resource(), completed(second), time(6), &mut context);
    no_start(&completed_second);
    let completed_third = arbiter.complete(&resource(), completed(third), time(7), &mut context);
    assert_eq!(start(&completed_third).0, IntentId(4));
}

#[test]
fn equal_sequence_uses_pipeline_priority_pipeline_id_and_action_index() {
    let mut arbiter = ArbiterState::default();
    let mut context = Context::new();
    let (_, first, _) = start(&arbiter.submit(instant(1, 0), time(0), &mut context));
    for (id, pipeline_priority, pipeline, action_index) in [
        (2, 5, "a", 0),
        (3, 20, "b", 0),
        (4, 20, "a", 1),
        (5, 20, "a", 0),
    ] {
        let mut queued = instant(id, 0);
        queued.intent.seq = 20;
        queued.pipeline_priority = pipeline_priority;
        queued.pipeline = PipelineId(pipeline.into());
        queued.action_index = action_index;
        assert!(arbiter.submit(queued, time(id), &mut context).is_empty());
    }
    let mut key = first;
    for expected in [5, 4, 3, 2] {
        let (id, next, _) =
            start(&arbiter.complete(&resource(), completed(key), time(20), &mut context));
        assert_eq!(id, IntentId(expected));
        key = next;
    }
}

#[test]
fn cancellation_timeout_quarantines_even_after_a_late_acknowledgement() {
    let mut arbiter = ArbiterState::default();
    let mut context = Context::new();
    let mut first = work(1, 50);
    first.restore_after = false;
    first.timeout = ms(100);
    let (_, active, _) = start(&arbiter.submit(first, time(0), &mut context));
    let interrupt = arbiter.submit(work(2, 70), time(10), &mut context);
    assert!(matches!(
        interrupt.as_slice(),
        [ExecutionEffect::Cancel { .. }]
    ));
    let expired = arbiter.tick(time(110), &mut context);
    assert_eq!(reports(&expired, ArbiterProblem::CancelTimeout), 1);
    assert!(expired.iter().any(|effect| matches!(effect,
        ExecutionEffect::Quarantine { operation: ExecutorWork::Action(execution), .. } if *execution == active)));
    assert_eq!(
        terminals(&expired),
        [
            (
                IntentId(1),
                TerminalState::CancellationTimedOut(Delivery::Unknown)
            ),
            (
                IntentId(2),
                TerminalState::Skipped(SkipReason::ResourceQuarantined)
            ),
        ]
    );
    assert!(arbiter.tick(time(120), &mut context).is_empty());
    assert!(
        arbiter
            .complete(
                &resource(),
                cancelled(active, Delivery::Confirmed),
                time(121),
                &mut context
            )
            .is_empty()
    );
    assert_eq!(
        terminals(&arbiter.submit(work(3, 100), time(122), &mut context)),
        [(
            IntentId(3),
            TerminalState::Skipped(SkipReason::ResourceQuarantined)
        )]
    );
    assert!(
        arbiter
            .executor_stopped(
                &resource(),
                ExecutorWork::Action(ExecutionKey {
                    id: active.id,
                    generation: Generation(9),
                })
            )
            .is_empty()
    );
    assert!(matches!(
        arbiter
            .executor_stopped(&resource(), ExecutorWork::Action(active))
            .as_slice(),
        [ExecutionEffect::Resolve {
            problem: ArbiterProblem::CancelTimeout,
            ..
        }]
    ));
    assert_eq!(
        start(&arbiter.submit(work(4, 100), time(123), &mut context)).0,
        IntentId(4)
    );
}

#[test]
fn failed_restore_reports_separately_and_a_later_restore_resolves() {
    let mut arbiter = ArbiterState::default();
    let mut context = Context::new();
    let (_, initial, _) = start(&arbiter.submit(work(1, 50), time(0), &mut context));
    let (failed, _) =
        restore(&arbiter.complete(&resource(), completed(initial), time(10), &mut context));
    let error = PluginFault {
        kind: FaultKind::Transport,
        code: ProblemCode("fake.transport"),
    };
    let failed = arbiter.complete_restore(&resource(), failed, Err(error), time(11), &mut context);
    assert_eq!(reports(&failed, ArbiterProblem::RestoreFailed), 1);

    let (_, retry, snapshot) = start(&arbiter.submit(work(2, 50), time(20), &mut context));
    assert_eq!(snapshot, SnapshotUse::Capture(retry));
    let (next, _) =
        restore(&arbiter.complete(&resource(), completed(retry), time(21), &mut context));
    let resolved = arbiter.complete_restore(&resource(), next, Ok(()), time(22), &mut context);
    assert!(matches!(
        resolved.as_slice(),
        [ExecutionEffect::Resolve {
            problem: ArbiterProblem::RestoreFailed,
            ..
        }]
    ));
}

#[test]
fn replaced_generation_never_receives_an_old_restore() {
    let mut arbiter = ArbiterState::default();
    let mut context = Context::new();
    let (_, initial, _) = start(&arbiter.submit(work(1, 50), time(0), &mut context));
    context.set_target("lamp", 2, true);
    let mut new_generation = work(2, 40);
    new_generation.intent.target.generation = Generation(2);
    assert!(
        arbiter
            .submit(new_generation, time(1), &mut context)
            .is_empty()
    );

    let result = arbiter.complete(&resource(), completed(initial), time(2), &mut context);
    assert!(
        !result
            .iter()
            .any(|effect| matches!(effect, ExecutionEffect::Restore { .. }))
    );
    assert_eq!(reports(&result, ArbiterProblem::RestoreFailed), 1);
    let (id, next, snapshot) = start(&result);
    assert_eq!(id, IntentId(2));
    assert_eq!(next.generation, Generation(2));
    assert_eq!(snapshot, SnapshotUse::Capture(next));
}

#[test]
fn session_cancellation_removes_only_matching_waiters() {
    let mut arbiter = ArbiterState::default();
    let mut context = Context::new();
    let session_a = SessionId {
        pid: NonZeroU32::new(100).unwrap(),
        process_start_time: SystemTime::UNIX_EPOCH,
    };
    let session_b = SessionId {
        pid: session_a.pid,
        process_start_time: SystemTime::UNIX_EPOCH + ms(1),
    };
    let mut active = work(1, 50);
    active.intent.session = Some(session_a);
    let (_, first, _) = start(&arbiter.submit(active, time(0), &mut context));
    let mut waiting_a = work(2, 40);
    waiting_a.intent.session = Some(session_a);
    let mut waiting_b = work(3, 40);
    waiting_b.intent.session = Some(session_b);
    assert!(arbiter.submit(waiting_a, time(1), &mut context).is_empty());
    assert!(arbiter.submit(waiting_b, time(2), &mut context).is_empty());
    let stopped = arbiter.cancel_session(&session_a, time(3), &mut context);
    assert_eq!(
        terminals(&stopped),
        [(
            IntentId(2),
            TerminalState::Cancelled {
                reason: CancelReason::SessionEnded,
                delivery: Delivery::NotSent,
            }
        )]
    );
    assert!(stopped.iter().any(
        |effect| matches!(effect, ExecutionEffect::Cancel { execution, .. } if *execution == first)
    ));
    let ack = arbiter.complete(
        &resource(),
        cancelled(first, Delivery::Accepted),
        time(4),
        &mut context,
    );
    assert_eq!(
        terminals(&ack),
        [(
            IntentId(1),
            TerminalState::Cancelled {
                reason: CancelReason::SessionEnded,
                delivery: Delivery::Accepted,
            }
        )]
    );
    assert_eq!(start(&ack).0, IntentId(3));
}

#[test]
fn zero_queue_capacity_never_cancels_for_a_discarded_waiter() {
    let mut arbiter = ArbiterState::default();
    let mut context = Context::new();
    context.limits = ResourceLimits::new(0, NonZeroU8::MIN).unwrap();
    start(&arbiter.submit(work(1, 50), time(0), &mut context));
    let dropped = arbiter.submit(work(2, 100), time(1), &mut context);
    assert!(
        matches!(dropped.as_slice(), [ExecutionEffect::Terminal(result)] if result.state == TerminalState::Evicted)
    );
    assert_eq!(arbiter.waiting_count(&resource()), 0);
}

#[test]
fn restores_that_exceed_the_deadline_hold_the_resource_until_worker_stop() {
    let mut arbiter = ArbiterState::default();
    let mut context = Context::new();
    let mut first = work(1, 50);
    first.timeout = ms(5);
    let (_, active, _) = start(&arbiter.submit(first, time(0), &mut context));
    let finished = arbiter.complete(&resource(), completed(active), time(10), &mut context);
    let (ticket, _) = restore(&finished);
    assert_eq!(arbiter.next_deadline(), Some(time(15)));
    let timeout = arbiter.tick(time(15), &mut context);
    assert_eq!(reports(&timeout, ArbiterProblem::RestoreFailed), 1);
    assert!(timeout.iter().any(|effect| matches!(effect,
        ExecutionEffect::Quarantine { operation: ExecutorWork::Restore(key), .. } if *key == ticket)));
    assert!(
        arbiter
            .complete_restore(&resource(), ticket, Ok(()), time(16), &mut context)
            .is_empty()
    );
    assert_eq!(
        terminals(&arbiter.submit(work(2, 50), time(17), &mut context)),
        [(
            IntentId(2),
            TerminalState::Skipped(SkipReason::ResourceQuarantined)
        )]
    );
    assert!(
        arbiter
            .executor_stopped(&resource(), ExecutorWork::Restore(ticket))
            .is_empty()
    );
    assert_eq!(
        start(&arbiter.submit(work(3, 50), time(18), &mut context)).0,
        IntentId(3)
    );
}

#[test]
fn rechecks_capabilities_before_dispatching_queued_work() {
    let mut arbiter = ArbiterState::default();
    let mut context = Context::new();
    let (_, active, _) = start(&arbiter.submit(instant(1, 50), time(0), &mut context));
    assert!(
        arbiter
            .submit(instant(2, 50), time(1), &mut context)
            .is_empty()
    );
    context.incapable = true;
    let effects = arbiter.complete(&resource(), completed(active), time(2), &mut context);
    no_start(&effects);
    assert!(matches!(
        terminals(&effects).as_slice(),
        [
            (IntentId(1), TerminalState::Done(_)),
            (
                IntentId(2),
                TerminalState::Skipped(SkipReason::CapabilityChanged)
            )
        ]
    ));
}

#[test]
fn natural_completion_before_cancellation_ack_preserves_the_observed_outcome() {
    let mut arbiter = ArbiterState::default();
    let mut context = Context::new();
    let (_, active, _) = start(&arbiter.submit(work(1, 50), time(0), &mut context));
    let cancel = arbiter.submit(work(2, 60), time(20), &mut context);
    assert!(matches!(
        cancel.as_slice(),
        [ExecutionEffect::Cancel { .. }]
    ));
    let outcome = arbiter.complete(&resource(), completed(active), time(25), &mut context);
    assert!(matches!(
        terminals(&outcome).as_slice(),
        [(IntentId(1), TerminalState::Done(_))]
    ));
    assert_eq!(start(&outcome).0, IntentId(2));
    assert!(
        arbiter
            .complete(
                &resource(),
                cancelled(active, Delivery::Confirmed),
                time(30),
                &mut context
            )
            .is_empty()
    );
}

#[test]
fn exhausted_execution_ids_report_abandoned_restoration_and_finish_waiters() {
    let mut arbiter = ArbiterState::default();
    let mut context = Context::new();
    context.next = u64::MAX - 1;
    let (_, active, _) = start(&arbiter.submit(work(1, 50), time(0), &mut context));
    assert!(
        arbiter
            .submit(work(2, 40), time(1), &mut context)
            .is_empty()
    );
    let exhausted = arbiter.complete(&resource(), completed(active), time(2), &mut context);
    assert_eq!(reports(&exhausted, ArbiterProblem::IdExhausted), 1);
    assert_eq!(reports(&exhausted, ArbiterProblem::RestoreFailed), 1);
    assert!(matches!(
        terminals(&exhausted).as_slice(),
        [
            (IntentId(1), TerminalState::Done(_)),
            (IntentId(2), TerminalState::IdExhausted)
        ]
    ));
    assert_eq!(arbiter.next_deadline(), None);
}
