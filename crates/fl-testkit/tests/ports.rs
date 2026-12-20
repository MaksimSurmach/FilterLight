use fl_domain::{action::*, host::*, ids::*, pipeline::*, time::*};
use fl_testkit::*;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};
use std::time::{Duration, UNIX_EPOCH};

#[test]
fn host_completions_preserve_identity_and_typed_failure() {
    let host = RecordingHost::new(2);
    let submit = |revision| {
        host.submit(HostRequest {
            command: HostCommand::CommitConfig {
                revision: Revision(revision),
                bytes: Box::default(),
            },
            deadline: MonoTime(Duration::from_secs(2)),
        })
        .unwrap()
    };
    let first = submit(1);
    let second = submit(2);
    let mut replies = host
        .drain()
        .unwrap()
        .into_iter()
        .rev()
        .map(|(id, request)| {
            let HostCommand::CommitConfig { revision, .. } = request.command else {
                panic!()
            };
            HostCompletion {
                id,
                result: if id == first {
                    Err(HostFault::Timeout)
                } else {
                    Ok(HostReply::ConfigCommitted(revision))
                },
            }
        });
    let success = replies.next().unwrap();
    assert_eq!(success.id, second);
    assert!(matches!(
        success.result,
        Ok(HostReply::ConfigCommitted(Revision(2)))
    ));
    let failure = replies.next().unwrap();
    assert_eq!(failure.id, first);
    assert!(matches!(failure.result, Err(HostFault::Timeout)));
}

#[test]
fn worker_only_secret_port_can_report_missing_without_exposing_a_lease() {
    struct Missing;
    impl SecretPort for Missing {
        fn read(&self, _: SecretRef, _: MonoTime) -> PluginFuture<Result<SecretLease, HostFault>> {
            Box::pin(async { Err(HostFault::Missing) })
        }
    }
    let port: &dyn SecretPort = &Missing;
    let mut read = port.read(
        SecretRef::parse("secret://test/missing").unwrap(),
        MonoTime::default(),
    );
    assert!(matches!(
        read.as_mut().poll(&mut Context::from_waker(Waker::noop())),
        Poll::Ready(Err(HostFault::Missing))
    ));
}

#[test]
fn virtual_clock_advances_without_sleep() {
    let mut clock = VirtualClock::new(UNIX_EPOCH);
    let deadline = clock.now().after(Duration::from_secs(3));
    assert_eq!(
        clock.advance(Duration::from_millis(2999)),
        Some(MonoTime(Duration::from_millis(2999)))
    );
    assert!(clock.now() < deadline);
    let utc = clock.utc_now();
    assert_eq!(clock.advance(Duration::MAX), None);
    assert_eq!(clock.utc_now(), utc);
    clock.set_utc(UNIX_EPOCH);
    assert_eq!(clock.advance(Duration::from_millis(1)), Some(deadline));
    assert_eq!(clock.utc_now(), UNIX_EPOCH + Duration::from_millis(1));
}

#[test]
fn same_seed_produces_same_sequence() {
    fn replay(seed: u64) -> Vec<(u64, u64)> {
        let mut ids = SequentialIds::new(seed);
        let mut jitter = SeededJitter::new(seed);
        (0..100)
            .map(|_| (ids.next_id().unwrap(), jitter.sample_ms(200)))
            .collect()
    }
    let series = replay(27);
    assert_eq!(series, replay(27));
    assert!(series.windows(2).any(|s| s[0].1 != s[1].1));
    assert!(series.iter().all(|(_, j)| *j <= 200));
    assert_eq!(SeededJitter::new(8).sample_ms(0), 0);
    let mut ids = SequentialIds::new(u64::MAX);
    assert_eq!(ids.next_id(), Some(u64::MAX));
    assert_eq!(ids.next_id(), None);
}

#[test]
fn busy_host_rejects_before_assigning_an_id() {
    let host = RecordingHost::new(1);
    let request = || HostRequest {
        command: HostCommand::InspectEnvironment(Game::Poe1),
        deadline: MonoTime(Duration::from_secs(2)),
    };
    let port: &dyn HostPort = &host;
    assert_eq!(port.submit(request()), Ok(OperationId(1)));
    assert_eq!(port.submit(request()), Err(SubmitFault::Busy));
    assert_eq!(host.drain().unwrap().len(), 1);
    assert_eq!(port.submit(request()), Ok(OperationId(2)));
}

fn plugin(plan: ExecutionPlan) -> RecordingPlugin {
    RecordingPlugin::new(
        PluginManifest {
            id: PluginId("test".into()),
            name: "Fixture".into(),
            version: "1.0.0".into(),
            connection: Connection::LocalPush,
            config_schema: SchemaDocument(r#"{"type":"object"}"#.into()),
            actions: vec![ActionDescriptor {
                id: ActionId("flash".into()),
                version: std::num::NonZeroU32::MIN,
                params_schema: SchemaDocument(r#"{"type":"object"}"#.into()),
                execution: ExecutionKind::Effect,
                supports_cancel: true,
                supports_restore: true,
            }],
        },
        plan,
    )
}

fn execution(cancellation: &FakeCancellation) -> Execution {
    Execution {
        id: ExecutionId(3),
        deadline: MonoTime(Duration::from_secs(3)),
        cancellation: Arc::new(cancellation.clone()),
        intent: Intent {
            id: IntentId(5),
            run: RunId(1),
            seq: 11,
            session: None,
            target: TargetHandle {
                id: TargetId("fixture".into()),
                generation: Generation(7),
            },
            resource: ResourceKey("device".into()),
            action: ActionId("flash".into()),
            params: "{}".into(),
            priority: 10,
            start_deadline: MonoTime(Duration::from_secs(1)),
            duration: Duration::from_millis(100),
        },
    }
}

fn poll<T>(future: &mut PluginFuture<T>) -> Poll<T> {
    future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
}

#[test]
fn fake_plugin_records_cancellation() {
    let plugin = plugin(ExecutionPlan::WaitForCancellation {
        delivery: Delivery::Unknown,
    });
    let port: &dyn ActionPlugin = &plugin;
    let token = FakeCancellation::default();
    let mut operation = port.execute(execution(&token));
    assert!(poll(&mut operation).is_pending());
    assert_eq!(plugin.calls(), vec![Call::Execute(ExecutionId(3))]);
    token.cancel();
    token.cancel();
    let expected = ExecutionCompletion::Cancelled {
        execution_id: ExecutionId(3),
        generation: Generation(7),
        delivery: Delivery::Unknown,
    };
    assert_eq!(poll(&mut operation), Poll::Ready(expected.clone()));
    assert_eq!(
        plugin.calls(),
        vec![Call::Execute(ExecutionId(3)), Call::Complete(expected)]
    );
}

#[test]
fn cancellation_before_dispatch_and_timeout_after_dispatch_differ() {
    let plugin = plugin(ExecutionPlan::Finish {
        outcome: ExecutionOutcome::Failed(PluginFault {
            kind: FaultKind::Timeout,
            code: fl_domain::diagnostics::ProblemCode("target.timeout"),
        }),
        delivery: Delivery::Unknown,
    });
    let token = FakeCancellation::default();
    let Poll::Ready(ExecutionCompletion::Finished(timeout)) =
        poll(&mut plugin.execute(execution(&token)))
    else {
        panic!()
    };
    assert_eq!(
        timeout.outcome,
        ExecutionOutcome::Failed(PluginFault {
            kind: FaultKind::Timeout,
            code: fl_domain::diagnostics::ProblemCode("target.timeout")
        })
    );
    assert_eq!(timeout.delivery, Delivery::Unknown);
    token.cancel();
    let Poll::Ready(cancelled) = poll(&mut plugin.execute(execution(&token))) else {
        panic!()
    };
    assert!(matches!(
        cancelled,
        ExecutionCompletion::Cancelled {
            delivery: Delivery::NotSent,
            ..
        }
    ));
}

#[test]
fn stage_drop_is_a_normal_result() {
    struct Reject(StageId);
    impl Stage for Reject {
        fn id(&self) -> &StageId {
            &self.0
        }
        fn process(&self, _: &mut RunCtx, _: &mut StageState) -> Result<StageDecision, StageFault> {
            Ok(StageDecision::Drop(DropReason::UnknownContext))
        }
    }
    let stage: &dyn Stage = &Reject(StageId("fixture".into()));
    let mut run = RunCtx {
        run_id: RunId(1),
        event_id: EventId(2),
        game: Game::Poe2,
        session: None,
        pipeline: PipelineId("test".into()),
        name: None,
        seq: 4,
        now: MonoTime::default(),
        context: GameContext {
            zone: Fact::Unknown,
            is_town: Fact::Unknown,
            is_hideout: Fact::Unknown,
        },
        count: 1,
    };
    assert_eq!(
        stage.process(&mut run, &mut StageState::Empty),
        Ok(StageDecision::Drop(DropReason::UnknownContext))
    );
}
