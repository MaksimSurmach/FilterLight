//! Experimental ActionPlugin adapter for one caller-provisioned strip.

use crate::{Fault, Strip, Transport};
use fl_domain::{
    action::{
        ActionDescriptor, ActionPlugin, ActionResult, Connection, Delivery, Execution,
        ExecutionCompletion, ExecutionKind, ExecutionOutcome, FaultKind, FieldViolation,
        PluginFault, PluginFuture, PluginManifest, Probe, ProbeResult, SchemaDocument,
        SetupContext, TargetHandle, ValidateContext, Validation,
    },
    diagnostics::ProblemCode,
    ids::{ActionId, PluginId},
    time::{Clock, MonoTime},
};
use std::{num::NonZeroU32, sync::Arc};
use tokio::sync::Mutex;

const FLASH: &str = "flash";
const EMPTY_SCHEMA: &str = r#"{"$schema":"http://json-schema.org/draft-07/schema#","type":"object","additionalProperties":false}"#;
const MAX_JSON_BYTES: usize = 64 * 1024;

const INVALID: PluginFault = fault(FaultKind::Rejected, "tuya.invalid_config");
const IDENTITY: PluginFault = fault(FaultKind::Rejected, "tuya.identity_conflict");
const UNAVAILABLE: PluginFault = fault(FaultKind::Transport, "tuya.unavailable");
const BUSY: PluginFault = fault(FaultKind::Busy, "tuya.connection_busy");
const TIMEOUT: PluginFault = fault(FaultKind::Timeout, "target.timeout");

/// A prebound, single-generation worker. Construction accepts no serialized device settings.
pub struct StripPlugin<T> {
    worker: Arc<Worker<T>>,
}

struct Worker<T> {
    target: TargetHandle,
    clock: Arc<dyn Clock>,
    state: Mutex<Slot<T>>,
}

struct Slot<T> {
    strip: Option<Strip<T>>,
    ready: bool,
}

impl<T: Transport> StripPlugin<T> {
    pub fn new(target: TargetHandle, strip: Strip<T>, clock: Arc<dyn Clock>) -> Self {
        Self {
            worker: Arc::new(Worker {
                target,
                clock,
                state: Mutex::new(Slot {
                    strip: Some(strip),
                    ready: false,
                }),
            }),
        }
    }
}

impl<T: Transport> ActionPlugin for StripPlugin<T> {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId("tuya-strip-spike".into()),
            name: "Experimental Tuya strip".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            connection: Connection::LocalPolling,
            config_schema: SchemaDocument(EMPTY_SCHEMA.into()),
            actions: vec![ActionDescriptor {
                id: ActionId(FLASH.into()),
                version: NonZeroU32::MIN,
                params_schema: SchemaDocument(EMPTY_SCHEMA.into()),
                // Instant intents can receive cooperative cancellation, but do
                // not join the arbiter's preemptible effect chains.
                execution: ExecutionKind::Instant,
                supports_cancel: true,
                supports_restore: false,
            }],
        }
    }

    fn validate(&self, ctx: ValidateContext) -> PluginFuture<Validation> {
        Box::pin(async move { validate(&ctx) })
    }

    fn setup(&self, ctx: SetupContext) -> PluginFuture<Result<TargetHandle, PluginFault>> {
        let worker = Arc::clone(&self.worker);
        Box::pin(async move {
            worker.check_target(&ctx.target)?;
            if !ctx.secrets.is_empty() || validate(&ctx.settings).is_err() {
                return Err(INVALID);
            }
            worker.check_deadline(ctx.deadline)?;
            let mut slot = worker.state.try_lock().map_err(|_| BUSY)?;
            if slot.ready {
                return Err(BUSY);
            }
            slot.strip
                .as_mut()
                .ok_or(UNAVAILABLE)?
                .inspect()
                .await
                .map_err(strip_fault)?;
            slot.ready = true;
            Ok(ctx.target)
        })
    }

    fn execute(&self, request: Execution) -> PluginFuture<ExecutionCompletion> {
        let worker = Arc::clone(&self.worker);
        Box::pin(async move { worker.execute(request).await })
    }

    fn probe(&self, request: Probe) -> PluginFuture<ProbeResult> {
        let worker = Arc::clone(&self.worker);
        Box::pin(async move {
            worker.check_target(&request.target)?;
            worker.check_deadline(request.deadline)?;
            let mut slot = worker.state.try_lock().map_err(|_| BUSY)?;
            slot.ready_strip()?.inspect().await.map_err(strip_fault)
        })
    }

    fn teardown(&self, target: TargetHandle) -> PluginFuture<ProbeResult> {
        let worker = Arc::clone(&self.worker);
        Box::pin(async move {
            worker.check_target(&target)?;
            let mut slot = worker.state.try_lock().map_err(|_| BUSY)?;
            slot.ready = false;
            slot.strip = None;
            Ok(())
        })
    }
}

impl<T: Transport> Worker<T> {
    fn check_target(&self, target: &TargetHandle) -> ProbeResult {
        if self.target == *target {
            Ok(())
        } else {
            Err(IDENTITY)
        }
    }

    fn check_deadline(&self, deadline: MonoTime) -> ProbeResult {
        if self.clock.now() >= deadline {
            Err(TIMEOUT)
        } else {
            Ok(())
        }
    }

    async fn execute(&self, request: Execution) -> ExecutionCompletion {
        let started = self.clock.now();
        let finish = |outcome, delivery| {
            ExecutionCompletion::Finished(ActionResult {
                execution_id: request.id,
                generation: request.intent.target.generation,
                outcome,
                delivery,
                latency: self.clock.now().0.saturating_sub(started.0),
            })
        };
        let reject = |fault| finish(ExecutionOutcome::Failed(fault), Delivery::NotSent);
        let cancelled = |delivery| ExecutionCompletion::Cancelled {
            execution_id: request.id,
            generation: request.intent.target.generation,
            delivery,
        };

        if let Err(fault) = self.check_target(&request.intent.target) {
            return reject(fault);
        }
        if request.intent.action.0 != FLASH {
            return reject(PluginFault::UNSUPPORTED);
        }
        if !is_empty_object(&request.intent.params) {
            return reject(INVALID);
        }
        if request.cancellation.is_cancelled() {
            return cancelled(Delivery::NotSent);
        }
        let Ok(mut slot) = self.state.try_lock() else {
            return reject(BUSY);
        };
        let strip = match slot.ready_strip() {
            Ok(strip) => strip,
            Err(fault) => return reject(fault),
        };
        let dispatch = self.clock.now();
        if dispatch >= request.deadline || dispatch > request.intent.start_deadline {
            return reject(TIMEOUT);
        }
        // Keep ownership through the strip's readback and internal restoration.
        // The deadline joins the cooperative signal, including during preflight.
        let timer = tokio::time::sleep(request.deadline.0 - dispatch.0);
        let mut timed_out = false;
        let stop = async {
            tokio::select! {
                biased;
                () = request.cancellation.cancelled() => {}
                () = timer => timed_out = true,
            }
        };
        match strip.flash(stop).await {
            Ok(()) => finish(ExecutionOutcome::Success, Delivery::Confirmed),
            Err(Fault::Cancelled) if timed_out => {
                finish(ExecutionOutcome::Failed(TIMEOUT), Delivery::Unknown)
            }
            Err(Fault::Cancelled) => cancelled(Delivery::Unknown),
            Err(fault) => finish(
                ExecutionOutcome::Failed(strip_fault(fault)),
                Delivery::Unknown,
            ),
        }
    }
}

impl<T> Slot<T> {
    fn ready_strip(&mut self) -> Result<&mut Strip<T>, PluginFault> {
        if !self.ready {
            return Err(UNAVAILABLE);
        }
        self.strip.as_mut().ok_or(UNAVAILABLE)
    }
}

fn validate(ctx: &ValidateContext) -> Validation {
    if !ctx.references.is_empty() {
        return Err(vec![invalid_field("/secrets")]);
    }
    if !is_empty_object(&ctx.config) {
        return Err(vec![invalid_field("/config")]);
    }
    Ok(())
}

fn invalid_field(path: &str) -> FieldViolation {
    FieldViolation {
        path: path.into(),
        code: INVALID.code.0,
    }
}

fn is_empty_object(text: &str) -> bool {
    text.len() <= MAX_JSON_BYTES
        && matches!(serde_json::from_str::<serde_json::Value>(text), Ok(serde_json::Value::Object(fields)) if fields.is_empty())
}

const fn fault(kind: FaultKind, code: &'static str) -> PluginFault {
    PluginFault {
        kind,
        code: ProblemCode(code),
    }
}

fn strip_fault(value: Fault) -> PluginFault {
    match value {
        Fault::Unavailable | Fault::Cancelled => UNAVAILABLE,
        Fault::Identity => IDENTITY,
        Fault::Unsupported => fault(FaultKind::Unsupported, "tuya.capability_missing"),
        Fault::Unconfirmed => fault(FaultKind::Protocol, "tuya.unconfirmed"),
        Fault::Restore => fault(FaultKind::Transport, "tuya.restore_failed"),
        Fault::Busy => BUSY,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::State;
    use fl_domain::{
        action::{Cancellation, Intent},
        ids::{
            ExecutionId, Generation, IntentId, ResourceKey, RunId, SecretLease, SecretRef, TargetId,
        },
    };
    use std::{
        future::ready,
        sync::{
            Mutex as StdMutex,
            atomic::{AtomicBool, Ordering},
        },
        time::{Duration, SystemTime, UNIX_EPOCH},
    };
    use tokio::{sync::Notify, time::Instant};

    struct FixedClock;

    impl Clock for FixedClock {
        fn now(&self) -> MonoTime {
            MonoTime(Duration::from_secs(1))
        }

        fn utc_now(&self) -> SystemTime {
            UNIX_EPOCH
        }
    }

    #[derive(Default)]
    struct FakeCancel {
        flag: Arc<AtomicBool>,
        wake: Arc<Notify>,
    }

    impl FakeCancel {
        fn cancel(&self) {
            self.flag.store(true, Ordering::Release);
            self.wake.notify_one();
        }
    }

    impl Cancellation for FakeCancel {
        fn is_cancelled(&self) -> bool {
            self.flag.load(Ordering::Acquire)
        }

        fn cancelled(&self) -> PluginFuture<()> {
            let flag = Arc::clone(&self.flag);
            let wake = Arc::clone(&self.wake);
            Box::pin(async move {
                while !flag.load(Ordering::Acquire) {
                    wake.notified().await;
                }
            })
        }
    }

    #[derive(Default)]
    struct Observed {
        reads: usize,
        writes: Vec<bool>,
    }

    struct Fake {
        state: State,
        observed: Arc<StdMutex<Observed>>,
        pulsed: Arc<Notify>,
        fail_restore: bool,
        delay_preflight: bool,
    }

    impl Transport for Fake {
        fn read(&mut self) -> impl Future<Output = Result<State, Fault>> + Send {
            let mut observed = self.observed.lock().unwrap();
            observed.reads += 1;
            let delay = self.delay_preflight && observed.reads == 2;
            let state = self.state.clone();
            async move {
                if delay {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                Ok(state)
            }
        }

        fn power(&mut self, on: bool) -> impl Future<Output = Result<(), Fault>> + Send {
            self.observed.lock().unwrap().writes.push(on);
            if !on && self.fail_restore {
                return ready(Err(Fault::Unavailable));
            }
            self.state.on = on;
            if on {
                self.pulsed.notify_one();
            }
            ready(Ok(()))
        }
    }

    struct Fixture {
        plugin: StripPlugin<Fake>,
        target: TargetHandle,
        observed: Arc<StdMutex<Observed>>,
        pulsed: Arc<Notify>,
        cancel: Arc<FakeCancel>,
    }

    impl Fixture {
        fn new(fail_restore: bool) -> Self {
            Self::with_faults(fail_restore, false)
        }

        fn with_faults(fail_restore: bool, delay_preflight: bool) -> Self {
            let target = TargetHandle {
                id: TargetId("fixture".into()),
                generation: Generation(7),
            };
            let observed = Arc::new(StdMutex::new(Observed::default()));
            let pulsed = Arc::new(Notify::new());
            let strip = Strip::new(Fake {
                state: State {
                    on: false,
                    mode: "white".into(),
                    colour: "000003e803e8".into(),
                    brightness: Some(500),
                    temperature: Some(300),
                },
                observed: Arc::clone(&observed),
                pulsed: Arc::clone(&pulsed),
                fail_restore,
                delay_preflight,
            });
            Self {
                plugin: StripPlugin::new(target.clone(), strip, Arc::new(FixedClock)),
                target,
                observed,
                pulsed,
                cancel: Arc::new(FakeCancel::default()),
            }
        }

        fn settings() -> ValidateContext {
            ValidateContext {
                config: "{}".into(),
                references: Default::default(),
            }
        }

        fn setup_request(&self) -> SetupContext {
            SetupContext {
                target: self.target.clone(),
                settings: Self::settings(),
                secrets: Default::default(),
                deadline: MonoTime(Duration::from_secs(3)),
            }
        }

        fn execution(&self) -> Execution {
            Execution {
                id: ExecutionId(11),
                intent: Intent {
                    id: IntentId(13),
                    run: RunId(17),
                    seq: 1,
                    session: None,
                    target: self.target.clone(),
                    resource: ResourceKey("fixture-strip".into()),
                    action: ActionId(FLASH.into()),
                    params: "{}".into(),
                    priority: 0,
                    start_deadline: MonoTime(Duration::from_secs(2)),
                    duration: Duration::ZERO,
                },
                deadline: MonoTime(Duration::from_secs(3)),
                cancellation: self.cancel.clone(),
            }
        }

        fn probe(&self) -> Probe {
            Probe {
                target: self.target.clone(),
                deadline: MonoTime(Duration::from_secs(3)),
            }
        }
    }

    #[tokio::test]
    async fn binding_rejects_configuration_secrets_and_stale_generation() {
        let fixture = Fixture::new(false);
        let mut settings = Fixture::settings();
        settings.config = r#"{"device":"not-a-setting"}"#.into();
        assert_eq!(
            fixture.plugin.validate(settings).await.unwrap_err()[0].path,
            "/config"
        );
        let mut settings = Fixture::settings();
        settings.references.insert(
            "unused".into(),
            SecretRef::parse("secret://targets/fixture/key").unwrap(),
        );
        assert_eq!(
            fixture.plugin.validate(settings).await.unwrap_err()[0].path,
            "/secrets"
        );

        let mut setup = fixture.setup_request();
        setup
            .secrets
            .insert("unused".into(), SecretLease::new(Box::new([0])));
        assert_eq!(fixture.plugin.setup(setup).await, Err(INVALID));
        let mut stale = fixture.setup_request();
        stale.target.generation = Generation(8);
        assert_eq!(fixture.plugin.setup(stale).await, Err(IDENTITY));
        let mut stale = fixture.execution();
        stale.intent.target.generation = Generation(8);
        assert!(matches!(
            fixture.plugin.execute(stale).await,
            ExecutionCompletion::Finished(ActionResult {
                execution_id: ExecutionId(11),
                generation: Generation(8),
                outcome: ExecutionOutcome::Failed(IDENTITY),
                delivery: Delivery::NotSent,
                ..
            })
        ));
        assert_eq!(fixture.observed.lock().unwrap().reads, 0);
    }

    #[tokio::test(start_paused = true)]
    async fn confirms_only_after_pulse_and_restoration() {
        let fixture = Fixture::new(false);
        let manifest = fixture.plugin.manifest();
        let action = &manifest.actions[0];
        assert_eq!(action.execution, ExecutionKind::Instant);
        assert!(action.supports_cancel);
        assert!(!action.supports_restore);
        assert_eq!(
            fixture.plugin.probe(fixture.probe()).await,
            Err(UNAVAILABLE)
        );
        assert_eq!(
            fixture.plugin.setup(fixture.setup_request()).await,
            Ok(fixture.target.clone())
        );
        assert_eq!(fixture.plugin.probe(fixture.probe()).await, Ok(()));

        let start = Instant::now();
        assert_eq!(
            fixture.plugin.execute(fixture.execution()).await,
            finished(ExecutionOutcome::Success, Delivery::Confirmed)
        );
        assert_eq!(start.elapsed(), Duration::from_millis(300));
        assert_eq!(fixture.observed.lock().unwrap().writes, [true, false]);
    }

    #[tokio::test]
    async fn rejects_invalid_expired_and_cancelled_requests_before_device_io() {
        let fixture = Fixture::new(false);
        fixture.plugin.setup(fixture.setup_request()).await.unwrap();
        let mut invalid = fixture.execution();
        invalid.intent.params = r#"{"durationMs":300}"#.into();
        assert_eq!(
            fixture.plugin.execute(invalid).await,
            failure(INVALID, Delivery::NotSent)
        );
        let mut expired = fixture.execution();
        expired.deadline = MonoTime(Duration::from_secs(1));
        assert_eq!(
            fixture.plugin.execute(expired).await,
            failure(TIMEOUT, Delivery::NotSent)
        );
        fixture.cancel.cancel();
        assert_eq!(
            fixture.plugin.execute(fixture.execution()).await,
            cancellation(Delivery::NotSent)
        );
        let observed = fixture.observed.lock().unwrap();
        assert_eq!(observed.reads, 1);
        assert!(observed.writes.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn in_flight_cancellation_retains_exclusive_ownership_through_restore() {
        let fixture = Fixture::new(false);
        fixture.plugin.setup(fixture.setup_request()).await.unwrap();
        let flash = tokio::spawn(fixture.plugin.execute(fixture.execution()));
        fixture.pulsed.notified().await;

        assert_eq!(fixture.plugin.probe(fixture.probe()).await, Err(BUSY));
        assert_eq!(
            fixture.plugin.teardown(fixture.target.clone()).await,
            Err(BUSY)
        );
        fixture.cancel.cancel();
        assert_eq!(flash.await.unwrap(), cancellation(Delivery::Unknown));
        assert_eq!(fixture.observed.lock().unwrap().writes, [true, false]);
        let mut other = fixture.target.clone();
        other.generation = Generation(8);
        assert_eq!(fixture.plugin.teardown(other).await, Err(IDENTITY));
        assert_eq!(fixture.plugin.probe(fixture.probe()).await, Ok(()));
        assert_eq!(
            fixture.plugin.teardown(fixture.target.clone()).await,
            Ok(())
        );
        assert_eq!(
            fixture.plugin.setup(fixture.setup_request()).await,
            Err(UNAVAILABLE)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn restoration_failure_is_a_failed_action_even_when_cancelled() {
        let fixture = Fixture::new(true);
        fixture.plugin.setup(fixture.setup_request()).await.unwrap();
        let flash = tokio::spawn(fixture.plugin.execute(fixture.execution()));
        fixture.pulsed.notified().await;
        fixture.cancel.cancel();
        let restore = fault(FaultKind::Transport, "tuya.restore_failed");
        assert_eq!(flash.await.unwrap(), failure(restore, Delivery::Unknown));
        assert_eq!(fixture.observed.lock().unwrap().writes, [true, false]);
        assert_eq!(
            fixture.plugin.probe(fixture.probe()).await,
            Err(UNAVAILABLE)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn deadline_during_preflight_prevents_device_write() {
        let fixture = Fixture::with_faults(false, true);
        fixture.plugin.setup(fixture.setup_request()).await.unwrap();
        let mut request = fixture.execution();
        request.deadline = MonoTime(Duration::from_millis(1100));
        assert_eq!(
            fixture.plugin.execute(request).await,
            failure(TIMEOUT, Delivery::Unknown)
        );
        let observed = fixture.observed.lock().unwrap();
        assert_eq!(observed.reads, 2);
        assert!(observed.writes.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn deadline_during_pulse_still_restores_device() {
        let fixture = Fixture::new(false);
        fixture.plugin.setup(fixture.setup_request()).await.unwrap();
        let mut request = fixture.execution();
        request.deadline = MonoTime(Duration::from_millis(1100));
        assert_eq!(
            fixture.plugin.execute(request).await,
            failure(TIMEOUT, Delivery::Unknown)
        );
        assert_eq!(fixture.observed.lock().unwrap().writes, [true, false]);
    }

    fn finished(outcome: ExecutionOutcome, delivery: Delivery) -> ExecutionCompletion {
        ExecutionCompletion::Finished(ActionResult {
            execution_id: ExecutionId(11),
            generation: Generation(7),
            outcome,
            delivery,
            latency: Duration::ZERO,
        })
    }

    fn failure(fault: PluginFault, delivery: Delivery) -> ExecutionCompletion {
        finished(ExecutionOutcome::Failed(fault), delivery)
    }

    fn cancellation(delivery: Delivery) -> ExecutionCompletion {
        ExecutionCompletion::Cancelled {
            execution_id: ExecutionId(11),
            generation: Generation(7),
            delivery,
        }
    }
}
