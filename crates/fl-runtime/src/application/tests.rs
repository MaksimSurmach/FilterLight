use super::*;
use crate::{
    ingress::{Receiver, channel},
    plugins::PluginRegistry,
};
use fl_contracts::{ContractValidator, SchemaValidator};
use fl_domain::{
    action::{
        ActionDescriptor, ActionPlugin, ActionResult, Connection, Delivery, Execution,
        ExecutionKind, ExecutionOutcome, PluginFuture, PluginManifest, Probe, ProbeResult,
        SchemaDocument, SetupContext, ValidateContext, Validation,
    },
    ids::{ActionId, PluginId, SessionId},
};
use fl_engine::{
    core_loop::Message,
    pipeline::{CompileMode, compile},
};
use std::{
    future::Future,
    num::NonZeroU32,
    sync::Mutex,
    time::{Duration, SystemTime},
};
use tokio::{
    runtime::{Builder, Handle},
    time::Instant,
};

#[derive(Default)]
struct Calls {
    setup: Vec<Generation>,
    payloads: Vec<Value>,
    teardown: Vec<Generation>,
}

struct InspectPlugin {
    calls: Arc<Mutex<Calls>>,
    fail_setup: bool,
}

impl ActionPlugin for InspectPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId("webhook".into()),
            name: "Synthetic webhooks".into(),
            version: "1".into(),
            connection: Connection::LocalPush,
            config_schema: SchemaDocument(r#"{"type":"object"}"#.into()),
            actions: vec![ActionDescriptor {
                id: ActionId("post".into()),
                version: NonZeroU32::MIN,
                params_schema: SchemaDocument(
                    r#"{"type":"object","additionalProperties":false}"#.into(),
                ),
                execution: ExecutionKind::Instant,
                supports_cancel: false,
                supports_restore: false,
            }],
        }
    }

    fn validate(&self, _: ValidateContext) -> PluginFuture<Validation> {
        Box::pin(async { Ok(()) })
    }

    fn setup(&self, ctx: SetupContext) -> PluginFuture<Result<TargetHandle, PluginFault>> {
        let calls = self.calls.clone();
        let fail = self.fail_setup;
        Box::pin(async move {
            calls.lock().unwrap().setup.push(ctx.target.generation);
            if fail {
                Err(PluginFault {
                    kind: FaultKind::Auth,
                    code: ProblemCode("webhook.auth_failed"),
                })
            } else {
                Ok(ctx.target)
            }
        })
    }

    fn execute(&self, request: Execution) -> PluginFuture<ExecutionCompletion> {
        let calls = self.calls.clone();
        Box::pin(async move {
            calls
                .lock()
                .unwrap()
                .payloads
                .push(serde_json::from_str(&request.intent.params).unwrap());
            ExecutionCompletion::Finished(ActionResult {
                execution_id: request.id,
                generation: request.intent.target.generation,
                outcome: ExecutionOutcome::Success,
                delivery: Delivery::Accepted,
                latency: Duration::ZERO,
            })
        })
    }

    fn probe(&self, _: Probe) -> PluginFuture<ProbeResult> {
        Box::pin(async { Ok(()) })
    }

    fn teardown(&self, handle: TargetHandle) -> PluginFuture<ProbeResult> {
        let calls = self.calls.clone();
        Box::pin(async move {
            calls.lock().unwrap().teardown.push(handle.generation);
            Ok(())
        })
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

struct Harness {
    app: Application<WorkerReport>,
    inbox: Receiver<Value, WorkerReport>,
    clock: Arc<TestClock>,
    calls: Arc<Mutex<Calls>>,
    actions: Vec<ActionDescriptor>,
}

impl Harness {
    fn new(fail_setup: bool) -> Self {
        let calls = Arc::new(Mutex::new(Calls::default()));
        let plugin = Arc::new(InspectPlugin {
            calls: calls.clone(),
            fail_setup,
        });
        let manifest = plugin.manifest();
        let actions = manifest.actions.clone();
        let mut registry = PluginRegistry::default();
        registry.register(manifest, plugin).unwrap();
        let (sender, inbox) = channel();
        let handle = Handle::current();
        let clock = Arc::new(TestClock(Instant::now()));
        let plugins = PluginRuntime::new(
            handle.clone(),
            handle,
            sender,
            std::convert::identity,
            clock.clone(),
            registry,
            None,
        );
        let app = Application::new(plugins, clock.clone(), encode);
        Self {
            app,
            inbox,
            clock,
            calls,
            actions,
        }
    }

    fn compile(&self, document: &Value, generation: Generation) -> PipelineSet {
        let bindings = Bindings::new(
            generation,
            [("webhook".into(), self.actions.clone())].into(),
        );
        compile(
            &serde_json::from_value(document.clone()).unwrap(),
            &bindings,
            CompileMode::LivePatch,
        )
        .unwrap()
    }

    fn configure(&mut self, document: &Value, generation: u64) {
        let generation = Generation(generation);
        let pipelines = self.compile(document, generation);
        self.app.configure(document, pipelines, generation);
    }

    fn verified(&mut self, id: u64) {
        self.app.verified(
            id,
            EventId(id),
            self.clock.now(),
            fixture_session(),
            "divine".into(),
        );
    }

    async fn drain(&mut self) {
        for _ in 0..24 {
            tokio::task::yield_now().await;
            while let Some(Message::Control(report)) = self.inbox.pop().unwrap() {
                self.app.worker(report);
            }
        }
    }
}

fn encode(plugin: &str, event: &Value, raw: &str) -> Option<String> {
    (plugin == "webhook").then_some(())?;
    Some(json!({"event":event,"params":serde_json::from_str::<Value>(raw).ok()?}).to_string())
}

fn fixture_session() -> VerifiedSession {
    VerifiedSession {
        game: Game::Poe1,
        id: SessionId {
            pid: NonZeroU32::new(42).unwrap(),
            process_start_time: SystemTime::UNIX_EPOCH + Duration::from_nanos(123),
        },
    }
}

fn document(revision: u64, log_only: bool, trail: bool) -> Value {
    let mut stages = vec![json!({"stageId":"verified","use":"require_game_session"})];
    if trail {
        stages.push(json!({"stageId":"hold","use":"coalesce","windowMs":500,"edge":"trailing","groupBy":"name"}));
    }
    json!({
        "schemaVersion":1,"revision":revision,"commitId":format!("fixture-{revision}"),
        "games":{},"app":{"executionMode":if log_only{"logOnly"}else{"live"}},
        "targets":[{"id":"fixture","name":"Fixture","plugin":"webhook","config":{"url":"https://broker.example.invalid"}}],
        "pipelines":[{
            "id":"drops","name":"Verified drops","trigger":{"type":"drop","name":["divine"]},
            "stages":stages,"actions":[{"target":"fixture","action":"post","params":{}}]
        }]
    })
}

fn pause(future: impl Future<Output = ()>) {
    Builder::new_current_thread()
        .enable_time()
        .start_paused(true)
        .build()
        .unwrap()
        .block_on(future);
}

fn validate_snapshot(view: &Value) {
    let validator = ContractValidator::new().unwrap();
    validator
        .validate(
            "https://filterlight.local/schemas/domain/app-view.schema.json",
            view,
        )
        .unwrap();
    for trace in view["runTraces"].as_array().unwrap() {
        validator
            .validate(
                "https://filterlight.local/schemas/domain/run-trace.schema.json",
                trace,
            )
            .unwrap();
    }
}

#[test]
fn verified_open_reaches_the_registered_worker_and_records_a_terminal_run() {
    pause(async {
        let mut harness = Harness::new(false);
        harness.configure(&document(7, false, false), 3);
        harness.drain().await;
        harness.verified(10);
        harness.drain().await;

        let view = harness.app.snapshot();
        validate_snapshot(&view);
        assert_eq!(view["configRevision"], 7);
        assert_eq!(view["events"][0]["verification"], "Verified");
        assert_eq!(
            view["events"][0]["runIds"][0],
            view["recentRuns"][0]["runId"]
        );
        assert_eq!(view["runTraces"][0]["summary"]["outcome"], "ok");
        let intent = &view["runTraces"][0]["intents"][0];
        assert_eq!(intent["state"], "Done");
        assert_eq!(intent["result"]["generation"], 3);
        assert_eq!(intent["result"]["delivery"], "Accepted");

        let calls = harness.calls.lock().unwrap();
        assert_eq!(calls.setup, [Generation(3)]);
        assert_eq!(calls.payloads.len(), 1);
        assert_eq!(calls.payloads[0]["event"]["id"], "10");
        assert_eq!(calls.payloads[0]["event"]["source"], "filter-sound");
        assert_eq!(calls.payloads[0]["event"]["name"], "divine");
        assert_eq!(calls.payloads[0]["event"]["context"]["isTown"], Value::Null);
    });
}

#[test]
fn log_only_keeps_the_trace_and_never_starts_an_external_worker() {
    pause(async {
        let mut harness = Harness::new(false);
        harness.configure(&document(5, true, false), 1);
        harness.verified(11);
        harness.drain().await;
        let view = harness.app.snapshot();
        validate_snapshot(&view);
        assert_eq!(view["summary"]["mode"], "LogOnly");
        assert_eq!(view["runTraces"][0]["intents"][0]["state"], "Skipped");
        assert_eq!(
            view["runTraces"][0]["intents"][0]["reason"],
            "runtime.log_only"
        );
        assert!(harness.calls.lock().unwrap().setup.is_empty());
        assert!(harness.calls.lock().unwrap().payloads.is_empty());
    });
}

#[test]
fn failed_plugin_setup_is_a_problem_while_verified_events_continue() {
    pause(async {
        let mut harness = Harness::new(true);
        harness.configure(&document(1, false, false), 1);
        harness.drain().await;
        harness.verified(1);
        harness.drain().await;
        let view = harness.app.snapshot();
        validate_snapshot(&view);
        assert_eq!(view["problems"][0]["code"], "webhook.auth_failed");
        assert_eq!(view["problems"][0]["severity"], "Error");
        assert_eq!(view["metrics"]["verifiedObservations"], 1);
        assert_eq!(
            view["runTraces"][0]["intents"][0]["reason"],
            "target.unavailable"
        );
        assert!(harness.calls.lock().unwrap().payloads.is_empty());
    });
}

#[test]
fn shutting_down_cancels_the_held_continuation_and_releases_the_target() {
    pause(async {
        let mut harness = Harness::new(false);
        harness.configure(&document(2, false, true), 1);
        harness.drain().await;
        harness.verified(1);
        assert_eq!(harness.app.snapshot()["recentRuns"][0]["state"], "Held");
        assert!(harness.app.next_deadline().is_some());

        harness.app.shutdown();
        harness.drain().await;
        assert!(harness.app.stopped());
        assert_eq!(harness.app.snapshot()["recentRuns"][0]["state"], "Dropped");
        assert_eq!(harness.calls.lock().unwrap().teardown, [Generation(1)]);
        assert!(harness.calls.lock().unwrap().payloads.is_empty());
    });
}

#[test]
fn trailing_burst_delivers_one_action_with_the_frozen_count() {
    pause(async {
        let mut harness = Harness::new(false);
        harness.configure(&document(2, false, true), 1);
        harness.drain().await;
        harness.verified(10);
        harness.verified(11);
        assert!(harness.calls.lock().unwrap().payloads.is_empty());

        tokio::time::advance(Duration::from_millis(500)).await;
        harness.app.tick();
        harness.drain().await;
        let view = harness.app.snapshot();
        validate_snapshot(&view);
        assert_eq!(view["metrics"]["verifiedObservations"], 2);
        let calls = harness.calls.lock().unwrap();
        assert_eq!(calls.payloads.len(), 1);
        assert_eq!(calls.payloads[0]["event"]["count"], 2);
    });
}

#[test]
fn stale_preflight_rejects_reinstallation_without_changing_the_active_binding() {
    pause(async {
        let mut harness = Harness::new(false);
        let config = document(3, false, false);
        harness.configure(&config, 1);
        harness.drain().await;

        let stale = harness.compile(&config, Generation(2));
        assert!(!harness.app.check_install(&stale));
        harness.verified(10);
        harness.drain().await;

        assert_eq!(
            harness.app.snapshot()["runTraces"][0]["intents"][0]["result"]["generation"],
            1
        );
        assert_eq!(harness.calls.lock().unwrap().setup, [Generation(1)]);
    });
}
