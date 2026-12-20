use super::*;
use crate::{
    driver::Driver,
    ingress::{CONTROL, Receiver, channel},
};
use fl_domain::{action::*, ids::*, time::Jitter};
use fl_engine::{
    arbiter::{ArbiterState, SchedulingContext, SnapshotUse, TargetStatus},
    core_loop::{CoreLoop, Effect, Message, SourceFact},
    intents::{ScheduledIntent, TerminalState},
    targets::{PLUGIN_PANICKED, TARGET_TIMEOUT},
};
use fl_testkit::{SeededJitter, SequentialIds};
use std::{future::Future, num::NonZeroU32, sync::Mutex, time::SystemTime};
use tokio::{runtime::Builder, sync::Notify, time::Instant};

#[derive(Debug, Eq, PartialEq)]
enum Call {
    Validation,
    Setup(TargetHandle),
    Probe(TargetHandle),
    ProbeStopped(TargetHandle),
    Capture(TargetHandle),
    Execute(TargetHandle),
    Signalled(TargetHandle),
    Restore(TargetHandle),
    Teardown(TargetHandle),
}

#[derive(Clone, Copy)]
enum Behavior {
    Finish,
    WaitForRelease,
    WaitForAcknowledgement,
    Panic,
}

#[derive(Clone)]
struct TestPlugin {
    name: &'static str,
    supports_cancel: bool,
    behavior: Behavior,
    fail_capture: bool,
    block_teardown: bool,
    block_probe: bool,
    teardown_fault: Option<PluginFault>,
    calls: Arc<Mutex<Vec<Call>>>,
    release_action: Arc<Notify>,
    release_teardown: Arc<Notify>,
}

impl TestPlugin {
    fn new(name: &'static str, behavior: Behavior) -> Self {
        Self {
            name,
            behavior,
            supports_cancel: true,
            fail_capture: false,
            block_teardown: false,
            block_probe: false,
            teardown_fault: None,
            calls: Arc::default(),
            release_action: Arc::default(),
            release_teardown: Arc::default(),
        }
    }

    fn record(&self, call: Call) {
        self.calls.lock().unwrap().push(call);
    }

    fn count(&self, predicate: impl Fn(&Call) -> bool) -> usize {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|call| predicate(call))
            .count()
    }
}

impl ActionPlugin for TestPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId(self.name.into()),
            name: self.name.into(),
            version: "1".into(),
            connection: Connection::LocalPush,
            config_schema: SchemaDocument("{}".into()),
            actions: vec![ActionDescriptor {
                id: ActionId("flash".into()),
                version: NonZeroU32::MIN,
                params_schema: SchemaDocument("{}".into()),
                execution: ExecutionKind::Effect,
                supports_cancel: self.supports_cancel,
                supports_restore: true,
            }],
        }
    }

    fn validate(&self, _: ValidateContext) -> PluginFuture<Validation> {
        self.record(Call::Validation);
        Box::pin(async { Ok(()) })
    }

    fn setup(&self, request: SetupContext) -> PluginFuture<Result<TargetHandle, PluginFault>> {
        self.record(Call::Setup(request.target.clone()));
        Box::pin(async { Ok(request.target) })
    }

    fn probe(&self, request: Probe) -> PluginFuture<ProbeResult> {
        let plugin = self.clone();
        let target = request.target;
        self.record(Call::Probe(target.clone()));
        Box::pin(async move {
            if plugin.block_probe {
                let _guard = ProbeGuard { plugin, target };
                std::future::pending::<()>().await;
            }
            Ok(())
        })
    }

    fn capture_state(&self, request: RestoreRequest) -> PluginFuture<ProbeResult> {
        self.record(Call::Capture(request.target));
        let result = if self.fail_capture {
            Err(TARGET_TIMEOUT)
        } else {
            Ok(())
        };
        Box::pin(async move { result })
    }

    fn execute(&self, request: Execution) -> PluginFuture<ExecutionCompletion> {
        let plugin = self.clone();
        let target = request.intent.target;
        let key = request.id;
        self.record(Call::Execute(target.clone()));
        Box::pin(async move {
            let (outcome, delivery) = match plugin.behavior {
                Behavior::Panic => panic!("controlled synthetic plugin panic"),
                Behavior::Finish => (ExecutionOutcome::Success, Delivery::Confirmed),
                Behavior::WaitForRelease => {
                    plugin.release_action.notified().await;
                    (ExecutionOutcome::Failed(TARGET_TIMEOUT), Delivery::Unknown)
                }
                Behavior::WaitForAcknowledgement => {
                    request.cancellation.cancelled().await;
                    plugin.record(Call::Signalled(target.clone()));
                    plugin.release_action.notified().await;
                    return ExecutionCompletion::Cancelled {
                        execution_id: key,
                        generation: target.generation,
                        delivery: Delivery::Unknown,
                    };
                }
            };
            ExecutionCompletion::Finished(ActionResult {
                execution_id: key,
                generation: target.generation,
                outcome,
                delivery,
                latency: Duration::ZERO,
            })
        })
    }

    fn restore(&self, request: RestoreRequest) -> PluginFuture<ProbeResult> {
        self.record(Call::Restore(request.target));
        Box::pin(async { Ok(()) })
    }

    fn teardown(&self, target: TargetHandle) -> PluginFuture<ProbeResult> {
        self.record(Call::Teardown(target));
        let gate = self.release_teardown.clone();
        let blocked = self.block_teardown;
        let failure = self.teardown_fault;
        Box::pin(async move {
            if blocked {
                gate.notified().await;
            }
            failure.map_or(Ok(()), Err)
        })
    }
}

struct ProbeGuard {
    plugin: TestPlugin,
    target: TargetHandle,
}

impl Drop for ProbeGuard {
    fn drop(&mut self) {
        self.plugin.record(Call::ProbeStopped(self.target.clone()));
    }
}

struct TestClock(Instant);

impl Clock for TestClock {
    fn now(&self) -> MonoTime {
        MonoTime(self.0.elapsed())
    }

    fn utc_now(&self) -> SystemTime {
        SystemTime::UNIX_EPOCH + self.0.elapsed()
    }
}

struct Context {
    ids: SequentialIds,
    current: BTreeMap<TargetId, fl_engine::targets::TargetState>,
}

impl IdSource for Context {
    fn next_id(&mut self) -> Option<u64> {
        self.ids.next_id()
    }
}

impl SchedulingContext for Context {
    fn target_status(&self, target: &TargetHandle) -> TargetStatus {
        self.current
            .get(&target.id)
            .map_or(TargetStatus::Unavailable, |state| state.status(target))
    }
}

struct Scenario {
    runtime: PluginRuntime<(), WorkerReport>,
    inbox: Receiver<(), WorkerReport>,
    sender: Ingress<(), WorkerReport>,
    clock: Arc<TestClock>,
    core: ArbiterState,
    context: Context,
    terminal: Vec<(IntentId, TerminalState)>,
    events: Vec<RuntimeEvent>,
}

impl Scenario {
    fn new(plugins: &[&TestPlugin]) -> Self {
        let clock = Arc::new(TestClock(Instant::now()));
        let mut registry = PluginRegistry::default();
        for plugin in plugins {
            registry
                .register(plugin.manifest(), Arc::new((*plugin).clone()))
                .unwrap();
        }
        let (sender, inbox) = channel();
        let handle = Handle::current();
        let runtime = PluginRuntime::new(
            handle.clone(),
            handle,
            sender.clone(),
            std::convert::identity,
            clock.clone(),
            registry,
            None,
        );
        Self {
            runtime,
            inbox,
            sender,
            clock,
            core: ArbiterState::default(),
            context: Context {
                ids: SequentialIds::new(1),
                current: BTreeMap::new(),
            },
            terminal: Vec::new(),
            events: Vec::new(),
        }
    }

    fn configure(&mut self, plugin: &TestPlugin, target: TargetHandle, resource: &ResourceKey) {
        let entry = self.context.current.entry(target.id.clone());
        match entry {
            std::collections::btree_map::Entry::Vacant(slot) => {
                slot.insert(fl_engine::targets::TargetState::new(target.clone()));
            }
            std::collections::btree_map::Entry::Occupied(mut slot) => {
                assert!(slot.get_mut().replace(target.clone()));
            }
        }
        let result = self
            .runtime
            .submit(WorkerCommand::Setup(SetupRequest {
                target,
                plugin: PluginId(plugin.name.into()),
                settings: ValidateContext {
                    config: "{}".into(),
                    references: BTreeMap::new(),
                },
                resources: [resource.clone()].into(),
                timeout: IoTimeout::default(),
            }))
            .unwrap();
        self.receive(result);
    }

    async fn pump(&mut self) {
        // Keep yielding until spawned work, its supervisor and follow-up
        // lifecycle calls have each had an opportunity to run.
        for _ in 0..24 {
            tokio::task::yield_now().await;
            while let Some(Message::Control(report)) = self.inbox.pop().unwrap() {
                let events = self.runtime.apply_result(report);
                self.receive(events);
            }
        }
    }

    async fn advance(&mut self, duration: Duration) {
        tokio::time::advance(duration).await;
        self.tick();
        self.pump().await;
    }

    fn tick(&mut self) {
        let effects = self.core.tick(self.clock.now(), &mut self.context);
        self.dispatch(effects);
    }

    fn submit(
        &mut self,
        number: u64,
        target: &TargetHandle,
        resource: &ResourceKey,
        settings: WorkSettings,
    ) {
        let now = self.clock.now();
        let work = ScheduledIntent {
            intent: intent(number, target, resource, now),
            received_at: now,
            accept_max_age: Duration::from_secs(10),
            pipeline: PipelineId("synthetic".into()),
            pipeline_priority: 0,
            action_index: 0,
            execution: ExecutionKind::Effect,
            supports_cancel: settings.supports_cancel,
            restore_after: settings.restore_after,
            timeout: IoTimeout::default().duration(),
        };
        let mut work = work;
        work.intent.priority = settings.priority;
        let effects = self.core.submit(work, now, &mut self.context);
        self.dispatch(effects);
    }

    fn dispatch(&mut self, effects: Vec<ExecutionEffect>) {
        for effect in effects {
            match self.runtime.dispatch(effect) {
                EffectDispatch::Applied(events) => self.receive(events),
                EffectDispatch::Forward(ExecutionEffect::Terminal(result)) => {
                    self.terminal.push((result.intent, result.state));
                }
                EffectDispatch::Forward(_) => {}
            }
        }
    }

    fn receive(&mut self, events: Vec<RuntimeEvent>) {
        for event in events {
            let now = self.clock.now();
            let effects = match &event {
                RuntimeEvent::Lifecycle { target, result } => {
                    self.context
                        .current
                        .get_mut(&target.id)
                        .unwrap()
                        .apply_result(target, *result);
                    Vec::new()
                }
                RuntimeEvent::Completion {
                    resource,
                    completion,
                } => self
                    .core
                    .complete(resource, completion.clone(), now, &mut self.context),
                RuntimeEvent::Restored {
                    resource,
                    restore,
                    result,
                } => {
                    self.core
                        .complete_restore(resource, *restore, *result, now, &mut self.context)
                }
                RuntimeEvent::Deadline => self.core.tick(now, &mut self.context),
                RuntimeEvent::ExecutorStopped {
                    resource,
                    operation,
                } => self.core.executor_stopped(resource, *operation),
                RuntimeEvent::Probe { .. }
                | RuntimeEvent::ProbeInterrupted { .. }
                | RuntimeEvent::Panicked { .. } => Vec::new(),
            };
            self.events.push(event);
            self.dispatch(effects);
        }
    }
}

#[derive(Clone, Copy)]
struct WorkSettings {
    priority: u8,
    supports_cancel: bool,
    restore_after: bool,
}

impl WorkSettings {
    const DEFAULT: Self = Self {
        priority: 10,
        supports_cancel: true,
        restore_after: false,
    };
}

fn target(name: &str, generation: u64) -> TargetHandle {
    TargetHandle {
        id: TargetId(name.into()),
        generation: Generation(generation),
    }
}

fn key(name: &str) -> ResourceKey {
    ResourceKey(name.into())
}

fn intent(number: u64, target: &TargetHandle, resource: &ResourceKey, now: MonoTime) -> Intent {
    Intent {
        id: IntentId(number),
        run: RunId(number),
        seq: number,
        session: None,
        target: target.clone(),
        resource: resource.clone(),
        action: ActionId("flash".into()),
        params: "{}".into(),
        priority: 10,
        start_deadline: now.after(Duration::from_secs(15)),
        duration: Duration::ZERO,
    }
}

fn using_virtual_runtime(future: impl Future<Output = ()>) {
    Builder::new_current_thread()
        .enable_time()
        .start_paused(true)
        .build()
        .unwrap()
        .block_on(future);
}

#[test]
fn plugin_panic_isolated_from_other_targets() {
    using_virtual_runtime(async {
        let panics = TestPlugin::new("mock-panics", Behavior::Panic);
        let healthy = TestPlugin::new("mock-healthy", Behavior::Finish);
        let a = target("first", 1);
        let b = target("second", 2);
        let x = key("one-device");
        let y = key("different-device");
        let mut scenario = Scenario::new(&[&panics, &healthy]);
        scenario.configure(&panics, a.clone(), &x);
        scenario.configure(&healthy, b.clone(), &y);
        scenario.pump().await;
        scenario.submit(1, &a, &x, WorkSettings::DEFAULT);
        scenario.submit(2, &b, &y, WorkSettings::DEFAULT);
        scenario.pump().await;

        assert!(
            scenario.events.iter().any(
                |event| matches!(event, RuntimeEvent::Panicked { target, .. } if *target == a)
            )
        );
        assert!(
            scenario
                .terminal
                .iter()
                .any(|(id, terminal)| *id == IntentId(1)
                    && matches!(
                        terminal,
                        TerminalState::Failed(ActionResult {
                            outcome: ExecutionOutcome::Failed(PLUGIN_PANICKED),
                            delivery: Delivery::Unknown,
                            ..
                        })
                    ))
        );
        assert!(
            scenario
                .terminal
                .iter()
                .any(|(id, terminal)| *id == IntentId(2)
                    && matches!(terminal, TerminalState::Done(_)))
        );
        assert_eq!(panics.count(|call| matches!(call, Call::Teardown(_))), 1);
        assert_eq!(scenario.context.target_status(&b), TargetStatus::Available);
    });
}

#[test]
fn ignored_cancel_quarantines_resource() {
    using_virtual_runtime(async {
        let mut blocked = TestPlugin::new("mock-blocked", Behavior::WaitForRelease);
        blocked.block_teardown = true;
        let other = TestPlugin::new("mock-other", Behavior::Finish);
        let a = target("first", 1);
        let b = target("alias", 2);
        let resource = key("shared-device");
        let mut scenario = Scenario::new(&[&blocked, &other]);
        scenario.configure(&blocked, a.clone(), &resource);
        scenario.configure(&other, b.clone(), &resource);
        scenario.pump().await;
        scenario.submit(1, &a, &resource, WorkSettings::DEFAULT);
        scenario.pump().await;
        scenario.submit(
            2,
            &b,
            &resource,
            WorkSettings {
                priority: 20,
                ..WorkSettings::DEFAULT
            },
        );
        scenario.advance(Duration::from_secs(3)).await;
        scenario.submit(3, &b, &resource, WorkSettings::DEFAULT);
        scenario.pump().await;

        assert!(
            scenario
                .terminal
                .iter()
                .any(|(id, state)| *id == IntentId(1)
                    && *state == TerminalState::CancellationTimedOut(Delivery::Unknown))
        );
        assert!(scenario.terminal.iter().any(|(id, state)| *id == IntentId(3)
            && matches!(state, TerminalState::Skipped(_))));
        assert_eq!(other.count(|call| matches!(call, Call::Execute(_))), 0);

        blocked.release_action.notify_one();
        scenario.pump().await;
        assert_eq!(blocked.count(|call| matches!(call, Call::Teardown(_))), 1);
        assert!(
            !scenario
                .events
                .iter()
                .any(|event| matches!(event, RuntimeEvent::ExecutorStopped { .. }))
        );
        blocked.release_teardown.notify_one();
        scenario.pump().await;
        assert!(
            scenario
                .events
                .iter()
                .any(|event| matches!(event, RuntimeEvent::ExecutorStopped { .. }))
        );
        scenario.submit(4, &b, &resource, WorkSettings::DEFAULT);
        scenario.pump().await;
        assert_eq!(other.count(|call| matches!(call, Call::Execute(_))), 1);
    });
}

#[test]
fn changed_target_never_receives_old_intent() {
    using_virtual_runtime(async {
        let old_plugin = TestPlugin::new("old-plugin", Behavior::WaitForAcknowledgement);
        let replacement_plugin = TestPlugin::new("new-plugin", Behavior::Finish);
        let old = target("target", 10);
        let next = target("target", 11);
        let resource = key("device");
        let mut scenario = Scenario::new(&[&old_plugin, &replacement_plugin]);
        scenario.configure(&old_plugin, old.clone(), &resource);
        scenario.pump().await;
        scenario.submit(1, &old, &resource, WorkSettings::DEFAULT);
        scenario.pump().await;
        scenario.configure(&replacement_plugin, next.clone(), &resource);
        scenario.tick();
        scenario.pump().await;
        assert_eq!(
            old_plugin.count(|call| matches!(call, Call::Signalled(_))),
            1
        );
        assert_eq!(
            replacement_plugin.count(|call| matches!(call, Call::Setup(_))),
            0
        );
        scenario.submit(2, &old, &resource, WorkSettings::DEFAULT);
        scenario.submit(3, &next, &resource, WorkSettings::DEFAULT);

        old_plugin.release_action.notify_one();
        scenario.pump().await;
        assert_eq!(
            old_plugin.count(|call| matches!(call, Call::Teardown(_))),
            1
        );
        assert_eq!(
            replacement_plugin.count(|call| matches!(call, Call::Setup(_))),
            1
        );
        assert_eq!(
            replacement_plugin.count(|call| matches!(call, Call::Execute(_))),
            0
        );
        scenario.submit(4, &next, &resource, WorkSettings::DEFAULT);
        scenario.pump().await;
        assert_eq!(
            replacement_plugin.count(|call| *call == Call::Execute(next.clone())),
            1
        );
    });
}

#[test]
fn timeout_after_send_is_unknown_and_noncancellable_plugins_are_not_signalled() {
    using_virtual_runtime(async {
        let mut plugin = TestPlugin::new("mock-slow", Behavior::WaitForRelease);
        plugin.supports_cancel = false;
        let target = target("target", 10);
        let resource = key("device");
        let mut scenario = Scenario::new(&[&plugin]);
        scenario.configure(&plugin, target.clone(), &resource);
        scenario.pump().await;
        scenario.submit(
            1,
            &target,
            &resource,
            WorkSettings {
                supports_cancel: false,
                ..WorkSettings::DEFAULT
            },
        );
        scenario.pump().await;
        scenario.advance(Duration::from_secs(3)).await;
        assert!(scenario.terminal.is_empty());
        assert!(scenario.runtime.jobs.values().all(|job| matches!(
            job.job,
            JobKind::Action {
                cancellation: None,
                ..
            }
        )));
        plugin.release_action.notify_one();
        scenario.pump().await;

        assert_eq!(
            scenario.terminal,
            vec![(
                IntentId(1),
                TerminalState::ExecutionTimedOut(Delivery::Unknown)
            )]
        );
        assert_eq!(plugin.count(|call| matches!(call, Call::Execute(_))), 1);
    });
}

#[test]
fn shutdown_finishes_or_retains_owned_resources() {
    using_virtual_runtime(async {
        let mut plugin = TestPlugin::new("mock-shutdown", Behavior::WaitForRelease);
        plugin.block_teardown = true;
        let target = target("target", 15);
        let resource = key("device");
        let mut scenario = Scenario::new(&[&plugin]);
        scenario.configure(&plugin, target.clone(), &resource);
        scenario.pump().await;
        scenario.submit(1, &target, &resource, WorkSettings::DEFAULT);
        scenario.pump().await;
        let events = scenario.runtime.begin_shutdown();
        scenario.receive(events);
        assert_eq!(
            scenario.runtime.shutdown_progress(),
            Some(ShutdownProgress::Cancelling)
        );
        scenario.advance(Duration::from_secs(2)).await;
        assert_eq!(
            scenario.runtime.shutdown_progress(),
            Some(ShutdownProgress::TearingDown)
        );
        assert_eq!(plugin.count(|call| matches!(call, Call::Teardown(_))), 0);
        scenario.advance(Duration::from_secs(3)).await;
        assert_eq!(
            scenario.runtime.shutdown_progress(),
            Some(ShutdownProgress::Retained(vec![target.clone()]))
        );
        plugin.release_action.notify_one();
        scenario.pump().await;
        assert_eq!(plugin.count(|call| matches!(call, Call::Teardown(_))), 1);
        assert_eq!(
            scenario.runtime.shutdown_progress(),
            Some(ShutdownProgress::Retained(vec![target.clone()]))
        );
        plugin.release_teardown.notify_one();
        scenario.pump().await;
        assert_eq!(
            scenario.runtime.shutdown_progress(),
            Some(ShutdownProgress::Complete)
        );
    });
}

#[test]
fn capture_failure_never_runs_or_restores_the_action() {
    using_virtual_runtime(async {
        let mut plugin = TestPlugin::new("mock-failed-capture", Behavior::Finish);
        plugin.fail_capture = true;
        let target = target("target", 10);
        let resource = key("device");
        let mut scenario = Scenario::new(&[&plugin]);
        scenario.configure(&plugin, target.clone(), &resource);
        scenario.pump().await;
        scenario.submit(
            1,
            &target,
            &resource,
            WorkSettings {
                restore_after: true,
                ..WorkSettings::DEFAULT
            },
        );
        scenario.pump().await;
        assert_eq!(plugin.count(|call| matches!(call, Call::Capture(_))), 1);
        assert_eq!(
            plugin.count(|call| matches!(
                call,
                Call::Execute(_) | Call::Restore(_) | Call::Teardown(_)
            )),
            0
        );
        assert!(scenario.runtime.snapshots.is_empty());
        assert!(matches!(
            scenario.terminal.as_slice(),
            [(
                IntentId(1),
                TerminalState::Failed(ActionResult {
                    delivery: Delivery::NotSent,
                    ..
                })
            )]
        ));
    });
}

#[test]
fn original_state_is_captured_once_across_a_preempted_chain() {
    using_virtual_runtime(async {
        let plugin = TestPlugin::new("mock-snapshot", Behavior::WaitForAcknowledgement);
        let target = target("target", 6);
        let resource = key("device");
        let mut scenario = Scenario::new(&[&plugin]);
        scenario.configure(&plugin, target.clone(), &resource);
        scenario.pump().await;
        let work = WorkSettings {
            restore_after: true,
            ..WorkSettings::DEFAULT
        };
        scenario.submit(1, &target, &resource, work);
        scenario.pump().await;
        scenario.submit(
            2,
            &target,
            &resource,
            WorkSettings {
                priority: 30,
                ..work
            },
        );
        scenario.pump().await;

        assert_eq!(plugin.count(|call| matches!(call, Call::Execute(_))), 1);
        assert_eq!(plugin.count(|call| matches!(call, Call::Signalled(_))), 1);
        plugin.release_action.notify_one();
        scenario.pump().await;
        assert_eq!(plugin.count(|call| matches!(call, Call::Execute(_))), 2);
        assert_eq!(plugin.count(|call| matches!(call, Call::Capture(_))), 1);
        assert_eq!(plugin.count(|call| matches!(call, Call::Restore(_))), 0);

        scenario.advance(Duration::from_secs(3)).await;
        plugin.release_action.notify_one();
        scenario.pump().await;
        assert_eq!(plugin.count(|call| matches!(call, Call::Restore(_))), 1);
        assert!(scenario.runtime.snapshots.is_empty());
    });
}

#[test]
fn completion_capacity_is_reserved_before_starting_any_action() {
    using_virtual_runtime(async {
        let plugin = TestPlugin::new("mock-capacity", Behavior::Finish);
        let target = target("target", 10);
        let resource = key("device");
        let mut scenario = Scenario::new(&[&plugin]);
        scenario.configure(&plugin, target.clone(), &resource);
        scenario.pump().await;
        let permits: Vec<_> = (0..CONTROL - 1)
            .map(|_| {
                scenario
                    .sender
                    .reserve_control(scenario.clock.now())
                    .unwrap()
            })
            .collect();
        scenario.submit(1, &target, &resource, WorkSettings::DEFAULT);
        scenario.pump().await;

        assert_eq!(plugin.count(|call| matches!(call, Call::Execute(_))), 0);
        assert_eq!(scenario.sender.stats().unwrap().reserved, CONTROL - 1);
        assert!(matches!(
            scenario.terminal.as_slice(),
            [(
                IntentId(1),
                TerminalState::Failed(ActionResult {
                    delivery: Delivery::NotSent,
                    ..
                })
            )]
        ));
        drop(permits);
    });
}

#[test]
fn blocked_workers_leave_actor_progress_and_ingress_capacity_available() {
    using_virtual_runtime(async {
        let plugin = TestPlugin::new("mock-flood", Behavior::WaitForRelease);
        let mut scenario = Scenario::new(&[&plugin]);
        let targets: Vec<_> = (0..24)
            .map(|i| {
                (
                    target(&format!("target-{i}"), i + 1),
                    key(&format!("resource-{i}")),
                )
            })
            .collect();
        for (target, resource) in &targets {
            scenario.configure(&plugin, target.clone(), resource);
        }
        scenario.pump().await;
        for (index, (target, resource)) in targets.iter().enumerate() {
            scenario.submit(index as u64 + 1, target, resource, WorkSettings::DEFAULT);
        }
        scenario.pump().await;
        assert_eq!(scenario.sender.stats().unwrap().reserved, 48);

        let (sender, receiver) = channel::<u64, ()>();
        let mut driver = Driver::new(CoreLoop::default(), receiver);
        for id in 0..100 {
            sender
                .try_push_data(
                    SourceFact {
                        id: EventId(id),
                        received: scenario.clock.now(),
                        data: id,
                    },
                    1,
                )
                .unwrap();
        }
        let mut accepted = 0;
        while driver
            .batch(&*scenario.clock, |effect| {
                if matches!(effect, Effect::Accepted { .. }) {
                    accepted += 1;
                }
            })
            .unwrap()
            > 0
        {}
        assert_eq!(accepted, 100);
        assert_eq!(scenario.runtime.jobs.len(), 24);
        plugin.release_action.notify_waiters();
        scenario.pump().await;
        assert!(scenario.runtime.jobs.is_empty());
    });
}

#[test]
fn random_execution_sequences_terminate() {
    using_virtual_runtime(async {
        let plugin = TestPlugin::new("mock-random", Behavior::Finish);
        let target = target("target", 11);
        let resource = key("device");
        let mut scenario = Scenario::new(&[&plugin]);
        scenario.configure(&plugin, target.clone(), &resource);
        scenario.pump().await;
        let mut jitter = SeededJitter::new(593);
        for id in 1..=90 {
            scenario.submit(
                id,
                &target,
                &resource,
                WorkSettings {
                    priority: jitter.sample_ms(100) as u8,
                    restore_after: jitter.sample_ms(1) == 1,
                    ..WorkSettings::DEFAULT
                },
            );
            if jitter.sample_ms(4) == 0 {
                scenario
                    .advance(Duration::from_millis(jitter.sample_ms(4_000)))
                    .await;
            }
        }
        scenario.advance(Duration::from_secs(20)).await;
        assert_eq!(scenario.terminal.len(), 90);
        let ids: BTreeSet<_> = scenario.terminal.iter().map(|(id, _)| *id).collect();
        assert_eq!(ids.len(), 90);
        assert_eq!(scenario.core.next_deadline(), None);
        assert!(scenario.runtime.jobs.is_empty());
    });
}

#[test]
fn dispatch_rejects_an_obsolete_start_without_executing_it() {
    using_virtual_runtime(async {
        let plugin = TestPlugin::new("mock-stale", Behavior::Finish);
        let old = target("target", 1);
        let next = target("target", 2);
        let resource = key("device");
        let mut scenario = Scenario::new(&[&plugin]);
        scenario.configure(&plugin, old.clone(), &resource);
        scenario.pump().await;
        scenario.configure(&plugin, next, &resource);
        scenario.pump().await;

        let dispatch = scenario.runtime.dispatch(ExecutionEffect::Start {
            execution: ExecutionKey {
                id: ExecutionId(1),
                generation: old.generation,
            },
            intent: intent(1, &old, &resource, scenario.clock.now()),
            deadline: scenario.clock.now().after(Duration::from_secs(3)),
            snapshot: SnapshotUse::None,
        });
        assert!(
            matches!(dispatch, EffectDispatch::Applied(events) if matches!(events.as_slice(), [RuntimeEvent::Completion {
                completion: ExecutionCompletion::Finished(ActionResult { delivery: Delivery::NotSent, .. }), ..
            }]))
        );
        assert_eq!(plugin.count(|call| matches!(call, Call::Execute(_))), 0);
    });
}

#[test]
fn action_aborts_an_advisory_probe_and_waits_for_the_physical_lane() {
    using_virtual_runtime(async {
        let mut plugin = TestPlugin::new("mock-probe", Behavior::Finish);
        plugin.block_probe = true;
        let target = target("target", 10);
        let resource = key("device");
        let mut scenario = Scenario::new(&[&plugin]);
        scenario.configure(&plugin, target.clone(), &resource);
        scenario.pump().await;
        scenario
            .runtime
            .submit(WorkerCommand::Probe {
                target: target.clone(),
                id: OperationId(10),
            })
            .unwrap();
        scenario.pump().await;
        assert_eq!(plugin.count(|call| matches!(call, Call::Probe(_))), 1);

        scenario.submit(1, &target, &resource, WorkSettings::DEFAULT);
        assert_eq!(scenario.runtime.deferred.len(), 1);
        assert_eq!(plugin.count(|call| matches!(call, Call::Execute(_))), 0);
        scenario.pump().await;

        let calls = plugin.calls.lock().unwrap();
        let stopped = calls
            .iter()
            .position(|call| matches!(call, Call::ProbeStopped(_)))
            .unwrap();
        let executed = calls
            .iter()
            .position(|call| matches!(call, Call::Execute(_)))
            .unwrap();
        assert!(stopped < executed);
        assert!(scenario.runtime.deferred.is_empty());
        assert!(
            !scenario
                .events
                .iter()
                .any(|event| matches!(event, RuntimeEvent::Probe { .. }))
        );
        assert!(matches!(
            scenario.terminal.as_slice(),
            [(IntentId(1), TerminalState::Done(_))]
        ));
    });
}

#[test]
fn deferred_action_can_expire_without_sending() {
    using_virtual_runtime(async {
        let mut plugin = TestPlugin::new("mock-probe-expiry", Behavior::Finish);
        plugin.block_probe = true;
        let target = target("target", 10);
        let resource = key("device");
        let mut scenario = Scenario::new(&[&plugin]);
        scenario.configure(&plugin, target.clone(), &resource);
        scenario.pump().await;
        scenario
            .runtime
            .submit(WorkerCommand::Probe {
                target: target.clone(),
                id: OperationId(10),
            })
            .unwrap();
        scenario.pump().await;
        scenario.submit(1, &target, &resource, WorkSettings::DEFAULT);
        assert_eq!(scenario.runtime.deferred.len(), 1);

        scenario.advance(Duration::from_secs(3)).await;

        assert_eq!(
            scenario.terminal,
            vec![(
                IntentId(1),
                TerminalState::ExecutionTimedOut(Delivery::NotSent)
            )]
        );
        assert!(scenario.runtime.deferred.is_empty());
        assert_eq!(plugin.count(|call| matches!(call, Call::Execute(_))), 0);
    });
}

#[test]
fn timed_out_probe_reports_once_and_releases_lane_after_stopping() {
    using_virtual_runtime(async {
        let mut plugin = TestPlugin::new("mock-probe-timeout", Behavior::Finish);
        plugin.block_probe = true;
        let target = target("target", 10);
        let resource = key("device");
        let mut scenario = Scenario::new(&[&plugin]);
        scenario.configure(&plugin, target.clone(), &resource);
        scenario.pump().await;
        scenario
            .runtime
            .submit(WorkerCommand::Probe {
                target: target.clone(),
                id: OperationId(10),
            })
            .unwrap();
        scenario.pump().await;
        scenario.advance(Duration::from_secs(3)).await;

        assert_eq!(
            scenario
                .events
                .iter()
                .filter(|event| matches!(
                    event,
                    RuntimeEvent::Probe {
                        id: OperationId(10),
                        result: Err(TARGET_TIMEOUT),
                        ..
                    }
                ))
                .count(),
            1
        );
        assert_eq!(
            plugin.count(|call| matches!(call, Call::ProbeStopped(_))),
            1
        );
        scenario.submit(1, &target, &resource, WorkSettings::DEFAULT);
        scenario.pump().await;
        assert!(matches!(
            scenario.terminal.as_slice(),
            [(IntentId(1), TerminalState::Done(_))]
        ));
    });
}

#[test]
fn deleting_a_replacement_while_the_old_connection_drains_prevents_activation() {
    using_virtual_runtime(async {
        let mut old_plugin = TestPlugin::new("mock-old", Behavior::Finish);
        old_plugin.block_teardown = true;
        let new_plugin = TestPlugin::new("mock-new", Behavior::Finish);
        let old = target("target", 10);
        let next = target("target", 11);
        let resource = key("device");
        let mut scenario = Scenario::new(&[&old_plugin, &new_plugin]);
        scenario.configure(&old_plugin, old.clone(), &resource);
        scenario.pump().await;
        scenario.configure(&new_plugin, next.clone(), &resource);
        scenario.pump().await;
        assert_eq!(
            old_plugin.count(|call| matches!(call, Call::Teardown(_))),
            1
        );

        let removed = scenario
            .runtime
            .submit(WorkerCommand::Teardown(next.clone()))
            .unwrap();
        scenario.receive(removed);
        old_plugin.release_teardown.notify_one();
        scenario.pump().await;

        assert_eq!(new_plugin.count(|call| matches!(call, Call::Setup(_))), 0);
        assert_eq!(
            scenario.context.target_status(&next),
            TargetStatus::Unavailable
        );
    });
}

#[test]
fn failed_teardown_retains_resource_ownership_across_aliases() {
    using_virtual_runtime(async {
        let mut old = TestPlugin::new("mock-retained", Behavior::Finish);
        old.teardown_fault = Some(TARGET_TIMEOUT);
        let other = TestPlugin::new("mock-alias", Behavior::Finish);
        let owner = target("owner", 1);
        let alias = target("alias", 2);
        let resource = key("device");
        let mut scenario = Scenario::new(&[&old, &other]);
        scenario.configure(&old, owner.clone(), &resource);
        scenario.configure(&other, alias.clone(), &resource);
        scenario.pump().await;

        let events = scenario
            .runtime
            .submit(WorkerCommand::Teardown(owner))
            .unwrap();
        scenario.receive(events);
        scenario.pump().await;
        scenario.submit(1, &alias, &resource, WorkSettings::DEFAULT);
        scenario.pump().await;

        assert_eq!(other.count(|call| matches!(call, Call::Execute(_))), 0);
        assert!(matches!(
            scenario.terminal.as_slice(),
            [(
                IntentId(1),
                TerminalState::Failed(ActionResult {
                    delivery: Delivery::NotSent,
                    ..
                })
            )]
        ));
    });
}

#[test]
fn quarantine_arriving_after_the_job_exits_still_waits_for_teardown() {
    using_virtual_runtime(async {
        let mut plugin = TestPlugin::new("mock-late-quarantine", Behavior::Finish);
        plugin.block_teardown = true;
        let target = target("target", 10);
        let resource = key("device");
        let mut scenario = Scenario::new(&[&plugin]);
        scenario.configure(&plugin, target.clone(), &resource);
        scenario.pump().await;
        let execution = ExecutionKey {
            id: ExecutionId(1),
            generation: target.generation,
        };
        scenario.dispatch(vec![ExecutionEffect::Start {
            execution,
            intent: intent(1, &target, &resource, scenario.clock.now()),
            deadline: scenario.clock.now().after(Duration::from_secs(3)),
            snapshot: SnapshotUse::None,
        }]);
        scenario.pump().await;
        assert!(scenario.runtime.jobs.is_empty());

        scenario.dispatch(vec![ExecutionEffect::Quarantine {
            resource,
            operation: ExecutorWork::Action(execution),
        }]);
        scenario.pump().await;
        assert_eq!(plugin.count(|call| matches!(call, Call::Teardown(_))), 1);
        assert!(
            !scenario
                .events
                .iter()
                .any(|event| matches!(event, RuntimeEvent::ExecutorStopped { .. }))
        );

        plugin.release_teardown.notify_one();
        scenario.pump().await;
        assert!(
            scenario
                .events
                .iter()
                .any(|event| matches!(event, RuntimeEvent::ExecutorStopped { .. }))
        );
    });
}

#[test]
fn retirement_releases_snapshots_without_blocking_a_shared_lane_teardown() {
    using_virtual_runtime(async {
        let plugin = TestPlugin::new("mock-retired-snapshot", Behavior::Finish);
        let target = target("target", 10);
        let resource = key("device");
        let mut scenario = Scenario::new(&[&plugin]);
        scenario.configure(&plugin, target.clone(), &resource);
        scenario.pump().await;
        let execution = ExecutionKey {
            id: ExecutionId(1),
            generation: target.generation,
        };
        scenario.dispatch(vec![ExecutionEffect::Start {
            execution,
            intent: intent(1, &target, &resource, scenario.clock.now()),
            deadline: scenario.clock.now().after(Duration::from_secs(3)),
            snapshot: SnapshotUse::Capture(execution),
        }]);
        scenario.pump().await;
        assert_eq!(scenario.runtime.snapshots.len(), 1);

        let events = scenario.runtime.begin_shutdown();
        scenario.receive(events);
        scenario.pump().await;

        assert_eq!(
            scenario.runtime.shutdown_progress(),
            Some(ShutdownProgress::Complete)
        );
        assert!(scenario.runtime.snapshots.is_empty());
        assert_eq!(plugin.count(|call| matches!(call, Call::Teardown(_))), 1);
    });
}
