use super::*;
use crate::{
    ingress::{Receiver, channel},
    plugins::PluginRegistry,
};
use fl_contracts::{ContractValidator, SchemaValidator};
use fl_domain::{
    action::{
        ActionDescriptor, ActionPlugin, ActionResult, Connection, Delivery, Execution,
        ExecutionCompletion, ExecutionKind, ExecutionOutcome, FaultKind, PluginFault, PluginFuture,
        PluginManifest, Probe, ProbeResult, SchemaDocument, SetupContext, TargetHandle,
        ValidateContext, Validation,
    },
    ids::{ActionId, PluginId, SessionId, TargetId},
};
use fl_engine::{
    core_loop::Message,
    pipeline::{CompileMode, compile},
};
use std::{
    future::Future,
    num::{NonZeroU8, NonZeroU32},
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
    effect_timing: Vec<(Generation, Duration, MonoTime)>,
    teardown: Vec<Generation>,
    probes: Vec<TargetId>,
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
            version: "1.0.0".into(),
            connection: Connection::LocalPush,
            config_schema: SchemaDocument(r#"{"type":"object"}"#.into()),
            actions: vec![
                ActionDescriptor {
                    id: ActionId("post".into()),
                    version: NonZeroU32::MIN,
                    params_schema: SchemaDocument(
                        r#"{"type":"object","additionalProperties":false}"#.into(),
                    ),
                    execution: ExecutionKind::Instant,
                    supports_cancel: false,
                    supports_restore: false,
                },
                ActionDescriptor {
                    id: ActionId("fixture_effect".into()),
                    version: NonZeroU32::MIN,
                    params_schema: SchemaDocument(
                        r#"{"type":"object","required":["budget"],"additionalProperties":false,"properties":{"budget":{"type":"integer","minimum":1}}}"#.into(),
                    ),
                    execution: ExecutionKind::Effect,
                    supports_cancel: false,
                    supports_restore: false,
                },
            ],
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
            let mut calls = calls.lock().unwrap();
            if request.intent.action.0 == "fixture_effect" {
                calls.effect_timing.push((
                    request.intent.target.generation,
                    request.intent.duration,
                    request.deadline,
                ));
            }
            calls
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

    fn probe(&self, request: Probe) -> PluginFuture<ProbeResult> {
        let calls = self.calls.clone();
        Box::pin(async move {
            calls.lock().unwrap().probes.push(request.target.id);
            Ok(())
        })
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

    fn bindings(&self, generation: Generation) -> Bindings {
        Bindings::new(
            generation,
            [("webhook".into(), self.actions.clone())].into(),
        )
    }

    fn compile(&self, document: &Value, generation: Generation) -> PipelineSet {
        compile(
            &serde_json::from_value(document.clone()).unwrap(),
            &self.bindings(generation),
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

fn encode(plugin: &str, event: &Value, raw: &Arc<str>) -> Option<Arc<str>> {
    (plugin == "webhook").then_some(())?;
    Some(
        json!({"event":event,"params":serde_json::from_str::<Value>(raw).ok()?})
            .to_string()
            .into(),
    )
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
        harness.app.game_started(fixture_session());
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
fn sound_open_cannot_establish_or_revive_a_game_session() {
    pause(async {
        let mut harness = Harness::new(false);
        let mut config = document(1, false, false);
        config["pipelines"][0]["stages"] = json!([]);
        harness.configure(&config, 1);
        harness.drain().await;

        let verified = fixture_session();
        harness.verified(1);
        assert_eq!(harness.app.snapshot()["events"], json!([]));
        assert_eq!(harness.app.snapshot()["runTraces"], json!([]));

        harness.app.game_started(verified);
        harness.verified(2);
        harness.drain().await;
        assert_eq!(harness.app.snapshot()["events"][0]["eventId"], "2");
        assert_eq!(
            harness.app.snapshot()["runTraces"][0]["summary"]["outcome"],
            "ok"
        );

        harness.app.ended(verified);
        let mut replacement = verified;
        replacement.id.process_start_time += Duration::from_secs(1);
        harness.app.game_started(replacement);
        harness.verified(3);
        harness.drain().await;

        let view = harness.app.snapshot();
        assert_eq!(
            view["events"]
                .as_array()
                .unwrap()
                .iter()
                .map(|event| event["type"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["game_started", "game_exited", "drop", "game_started"]
        );
        assert_eq!(view["runTraces"].as_array().unwrap().len(), 1);
        assert_eq!(view["games"][0]["sessions"].as_array().unwrap().len(), 1);
        assert_eq!(harness.calls.lock().unwrap().payloads.len(), 1);
    });
}

#[test]
fn a_session_verified_during_suspend_accepts_observations_after_resume() {
    use crate::health::SystemObservation;

    pause(async {
        let mut harness = Harness::new(false);
        harness.configure(&document(1, true, false), 1);
        harness.app.system(SystemObservation::Suspended);
        harness.app.game_started(fixture_session());
        harness.verified(1);
        assert_eq!(harness.app.snapshot()["events"], json!([]));

        harness.app.system(SystemObservation::Resumed);
        harness.verified(2);
        let view = harness.app.snapshot();
        assert_eq!(view["events"][0]["eventId"], "2");
        assert_eq!(
            view["runTraces"][0]["intents"][0]["reason"],
            "runtime.log_only"
        );
    });
}

const ENTER: &str = "2026/01/02 12:00:00 1 ff [INFO Client 42] : You have entered The Coast.";
const DEATH: &str = "2026/01/02 12:00:01 2 ff [INFO Client 42] : Fixture has been slain.";

fn game_events(log_only: bool) -> Value {
    let mut config = document(1, log_only, false);
    let sample = config["pipelines"][0].clone();
    config["pipelines"]=Value::Array(["game_started","zone_changed","death","game_exited"].into_iter().map(|kind|{
        let mut rule=sample.clone();
        rule["id"]=json!(kind);
        rule["trigger"]=json!({"type":kind});
        if kind=="death" {
            rule["stages"].as_array_mut().unwrap().push(json!({"stageId":"where","use":"condition","if":{"context.zone":"The Coast"}}));
        }
        rule
    }).collect());
    config
}

#[test]
fn verified_lifetime_routes_context_in_line_order_in_live_and_log_only() {
    pause(async {
        for log_only in [true, false] {
            let mut h = Harness::new(false);
            h.configure(&game_events(log_only), 1);
            h.drain().await;
            let session = fixture_session();
            let source = fl_engine::context::ContextSource {
                game: session.game,
                session: session.id,
                generation: Generation(1),
            };
            h.app
                .context_lines(source, &[DEATH], h.clock.utc_now(), h.clock.now());
            h.app.game_started(session);
            h.app.game_started(session);
            h.drain().await;
            h.app.context_reset(source);
            h.app.context_lines(
                source,
                &[ENTER, ENTER, DEATH],
                h.clock.utc_now(),
                h.clock.now(),
            );
            h.drain().await;
            let rotated = fl_engine::context::ContextSource {
                generation: Generation(2),
                ..source
            };
            h.app.context_reset(rotated);
            h.app
                .context_lines(source, &[DEATH], h.clock.utc_now(), h.clock.now());
            h.app.ended(session);
            h.app.ended(session);
            h.drain().await;
            let view = h.app.snapshot();
            validate_snapshot(&view);
            assert_eq!(view["metrics"]["verifiedObservations"], 0);
            let traces = view["runTraces"].as_array().unwrap();
            let history = view["events"].as_array().unwrap();
            let kinds = ["game_started", "zone_changed", "death", "game_exited"];
            assert_eq!(history.len(), 4);
            assert_eq!(traces.len(), 4);
            for (i, kind) in kinds.iter().enumerate() {
                let event = &history[3 - i];
                assert_eq!(event["type"], *kind);
                assert_eq!(event["eventSeq"], i + 1);
                assert_eq!(event["source"], "game-context");
                let trace = traces
                    .iter()
                    .find(|t| t["summary"]["eventId"] == event["eventId"])
                    .unwrap();
                assert_eq!(trace["summary"]["type"], *kind);
                assert_eq!(trace["sessionId"], event["sessionId"]);
                if log_only {
                    assert_eq!(trace["intents"][0]["reason"], "runtime.log_only");
                }
            }
            assert!(!view.to_string().contains("has been slain"));
            let calls = h.calls.lock().unwrap();
            if log_only {
                assert!(calls.payloads.is_empty());
            } else {
                assert_eq!(calls.payloads.len(), 4);
                for (payload, kind) in calls.payloads.iter().zip(kinds) {
                    assert_eq!(payload["event"]["type"], kind);
                    assert_eq!(payload["event"]["source"], "game-context");
                }
                assert_eq!(calls.payloads[2]["event"]["context"]["zone"], "The Coast");
                assert!(calls.payloads[3]["event"]["context"]["zone"].is_null());
            }
        }
    });
}

#[test]
fn unavailable_target_affects_non_drop_pipelines_even_without_a_sound_open() {
    pause(async {
        let mut h = Harness::new(true);
        h.configure(&game_events(false), 1);
        h.drain().await;
        assert!(
            h.app.snapshot()["problems"]
                .as_array()
                .unwrap()
                .iter()
                .any(|problem| problem["code"] == "core.no_working_chains")
        );
    });
}

#[test]
fn trailing_exit_keeps_ended_identity_and_reconfiguration_is_not_an_exit() {
    pause(async {
        let mut h = Harness::new(false);
        let mut config = document(1, false, true);
        config["pipelines"][0]["trigger"] = json!({"type":"game_exited"});
        h.configure(&config, 1);
        h.drain().await;
        let s = fixture_session();
        h.app.game_started(s);
        h.app.retire_session(s);
        assert!(
            h.app.snapshot()["recentRuns"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        h.app.game_started(s);
        h.app.ended(s);
        assert_eq!(h.app.snapshot()["recentRuns"][0]["state"], "Held");
        tokio::time::advance(Duration::from_millis(500)).await;
        h.app.tick();
        h.drain().await;
        let view = h.app.snapshot();
        assert_eq!(view["runTraces"][0]["sessionId"], super::session(&s.id));
        assert_eq!(view["runTraces"][0]["summary"]["outcome"], "ok");
        assert_eq!(
            h.calls.lock().unwrap().payloads[0]["event"]["type"],
            "game_exited"
        );
    });
}

#[test]
fn log_only_keeps_the_trace_and_never_starts_an_external_worker() {
    pause(async {
        let mut harness = Harness::new(false);
        harness.configure(&document(5, true, false), 1);
        harness.app.game_started(fixture_session());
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
        harness.app.game_started(fixture_session());
        harness.verified(1);
        harness.drain().await;
        let view = harness.app.snapshot();
        validate_snapshot(&view);
        let problems = view["problems"].as_array().unwrap();
        assert!(
            problems
                .iter()
                .any(|problem| problem["code"] == "webhook.auth_failed"
                    && problem["severity"] == "Error")
        );
        assert!(
            problems
                .iter()
                .any(|problem| problem["code"] == "core.no_working_chains")
        );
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
        harness.app.game_started(fixture_session());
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
        let mut doc = document(2, false, true);
        doc["pipelines"][0]["stages"]
            .as_array_mut()
            .unwrap()
            .push(json!({
                "stageId":"min_count","use":"condition","if":{"event.count":{"op":"gte","value":2}}
            }));
        harness.configure(&doc, 1);
        harness.drain().await;
        harness.app.game_started(fixture_session());
        harness.verified(10);
        harness.verified(11);
        assert!(harness.calls.lock().unwrap().payloads.is_empty());

        tokio::time::advance(Duration::from_millis(500)).await;
        harness.app.tick();
        harness.drain().await;
        let view = harness.app.snapshot();
        validate_snapshot(&view);
        assert_eq!(view["metrics"]["verifiedObservations"], 2);
        let check = view["runTraces"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|run| run["steps"].as_array().unwrap())
            .find(|step| step["stageId"] == "min_count")
            .unwrap();
        assert_eq!(
            check["countChecks"],
            json!([{"actual":2,"op":"gte","value":2,"matched":true}])
        );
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
        harness.app.game_started(fixture_session());
        harness.verified(10);
        harness.drain().await;

        assert_eq!(
            harness.app.snapshot()["runTraces"][0]["intents"][0]["result"]["generation"],
            1
        );
        assert_eq!(harness.calls.lock().unwrap().setup, [Generation(1)]);
    });
}

#[derive(Default)]
struct FixtureSecrets {
    reads: Mutex<Vec<&'static str>>,
}

impl fl_domain::host::SecretPort for FixtureSecrets {
    fn read(
        &self,
        reference: fl_domain::ids::SecretRef,
        _: MonoTime,
    ) -> PluginFuture<Result<fl_domain::ids::SecretLease, fl_domain::host::HostFault>> {
        let slot = match reference.as_str() {
            "secret://ha/token" => "ha",
            "secret://mqtt/password" => "mqtt",
            _ => return Box::pin(async { Err(fl_domain::host::HostFault::Missing) }),
        };
        self.reads.lock().unwrap().push(slot);
        Box::pin(async {
            Ok(fl_domain::ids::SecretLease::new(Box::from(
                b"synthetic-token".as_slice(),
            )))
        })
    }
}

#[derive(Default)]
struct HaFixture {
    requests: Arc<Mutex<Vec<(fl_plugin_home_assistant::HaMethod, Value)>>>,
}

impl fl_plugin_home_assistant::HaTransport for HaFixture {
    fn send(
        &self,
        request: fl_plugin_home_assistant::HaRequest,
    ) -> PluginFuture<
        Result<fl_plugin_home_assistant::HaResponse, fl_plugin_home_assistant::HaTransportFault>,
    > {
        use fl_plugin_home_assistant::{HaMethod, HaResponse};
        let requests = self.requests.clone();
        Box::pin(async move {
            assert!(request.token() == b"synthetic-token");
            let evidence = match request.method {
                HaMethod::Get if request.url().ends_with("/api/states/light.strip") => {
                    br#"{"entity_id":"light.strip","state":"off","attributes":{"supported_features":8}}"#.to_vec()
                }
                HaMethod::Get => {
                    assert!(request.url().ends_with("/api/"));
                    br#"{"message":"API running."}"#.to_vec()
                }
                HaMethod::Post if request.url().ends_with("/api/services/scene/turn_on") => {
                    assert_eq!(
                        serde_json::from_slice::<Value>(request.body().unwrap()).unwrap(),
                        json!({"entity_id":"scene.desk_strip_flash"})
                    );
                    Vec::new()
                }
                HaMethod::Post => {
                    assert!(request.url().ends_with("/api/services/light/turn_on"));
                    Vec::new()
                }
            };
            let body = request
                .body()
                .map(|bytes| serde_json::from_slice(bytes).unwrap())
                .unwrap_or_default();
            requests.lock().unwrap().push((request.method, body));
            Ok(HaResponse {
                status: 200,
                retry_after: None,
                evidence,
            })
        })
    }
}

#[derive(Default)]
struct MqttCalls {
    connections: usize,
    disconnects: usize,
    sends: Vec<(EventId, String, Vec<u8>)>,
}

struct MqttFixture(Arc<Mutex<MqttCalls>>);

impl fl_plugin_mqtt::MqttConnector for MqttFixture {
    fn connect(
        &self,
        broker: fl_plugin_mqtt::BrokerSettings,
        password: Option<fl_domain::ids::SecretLease>,
        _: MonoTime,
    ) -> PluginFuture<Result<Box<dyn fl_plugin_mqtt::MqttTransport>, fl_plugin_mqtt::MqttFault>>
    {
        let calls = self.0.clone();
        Box::pin(async move {
            assert_eq!(broker.host, "broker.example.invalid");
            assert!(password.is_some_and(|lease| lease.expose() == b"synthetic-token"));
            calls.lock().unwrap().connections += 1;
            Ok(Box::new(MqttFixture(calls)) as Box<dyn fl_plugin_mqtt::MqttTransport>)
        })
    }
}

impl fl_plugin_mqtt::MqttTransport for MqttFixture {
    fn publish(
        &mut self,
        request: fl_plugin_mqtt::PublishRequest,
    ) -> fl_plugin_mqtt::TransportFuture<'_, fl_plugin_mqtt::PublishReceipt> {
        Box::pin(async move {
            use fl_plugin_mqtt::DeliveryQos;
            let delivery = if request.topic == "zigbee2mqtt/desk_strip/set" {
                assert_eq!(request.qos, DeliveryQos::AtMostOnce);
                assert!(!request.retain);
                Delivery::Accepted
            } else {
                assert_eq!(request.qos, DeliveryQos::AtLeastOnce);
                Delivery::Confirmed
            };
            self.0
                .lock()
                .unwrap()
                .sends
                .push((request.event_id, request.topic, request.payload));
            fl_plugin_mqtt::PublishReceipt {
                event_id: request.event_id,
                delivery,
                result: Ok(()),
            }
        })
    }

    fn evidence(&self) -> Result<fl_plugin_mqtt::ConnectionEvidence, fl_plugin_mqtt::MqttFault> {
        Ok(fl_plugin_mqtt::ConnectionEvidence::ConnAck)
    }

    fn disconnect(&mut self) -> fl_plugin_mqtt::TransportFuture<'_, ()> {
        Box::pin(async move {
            self.0.lock().unwrap().disconnects += 1;
        })
    }
}

fn vendor_encode(plugin: &str, event: &Value, raw: &Arc<str>) -> Option<Arc<str>> {
    match plugin {
        "home-assistant" => Some(Arc::clone(raw)),
        "mqtt" => {
            fl_plugin_mqtt::encode_invocation(EventId(event["id"].as_str()?.parse().ok()?), raw)
                .ok()
        }
        _ => encode(plugin, event, raw),
    }
}

fn multi_vendor_document() -> Value {
    json!({
        "schemaVersion":1,"revision":7,"commitId":"mixed-config","games":{},
        "health":{"jitterPct":0},
        "targets":[
            {"id":"ha","name":"Fixture HA","plugin":"home-assistant",
             "config":{"url":"https://ha.example.invalid"},"secrets":{"token":"secret://ha/token"}},
            {"id":"mqtt","name":"Fixture MQTT","plugin":"mqtt","parallelism":8,
             "config":{"broker":"broker.example.invalid","username":"fixture"},
             "secrets":{"password":"secret://mqtt/password"}}
        ],
        "pipelines":[{
            "id":"drops","name":"Verified drops","trigger":{"type":"drop","name":["divine"]},
            "stages":[{"stageId":"verified","use":"require_game_session"}],
            "actions":[
                {"target":"ha","action":"call_service","params":{"domain":"light","service":"turn_on","entityId":"light.fixture"}},
                {"target":"mqtt","action":"publish","params":{"topic":"fixture/command","payload":"ON","qos":1}}
            ]
        },{
            "id":"strips","name":"MiBoxer strips","trigger":{"type":"drop","name":["strip-alert"]},
            "stages":[{"stageId":"verified","use":"require_game_session"}],
            "actions":[
                {"target":"ha","action":"miboxer_flash","params":{"entityId":"light.strip"}},
                {"target":"mqtt","action":"miboxer_blink","params":{"device":"desk_strip"}}
            ]
        },{
            "id":"wifi","name":"Smart Life","trigger":{"type":"drop","name":["wifi-alert"]},
            "stages":[{"stageId":"verified","use":"require_game_session"}],
            "actions":[{"target":"ha","action":"miboxer_scene","params":{"entityId":"scene.desk_strip_flash"}}]
        }]
    })
}

async fn drain_vendor(
    app: &mut Application<WorkerReport>,
    inbox: &mut Receiver<Value, WorkerReport>,
) {
    for _ in 0..24 {
        tokio::task::yield_now().await;
        while let Some(Message::Control(report)) = inbox.pop().unwrap() {
            app.worker(report);
        }
    }
}

#[test]
fn registered_ha_and_mqtt_consume_the_same_verified_event_and_worker_secrets() {
    pause(async {
        let clock = Arc::new(TestClock(Instant::now()));
        let credentials = Arc::new(FixtureSecrets::default());
        let ha_transport = HaFixture::default();
        let http = ha_transport.requests.clone();
        let mqtt = Arc::new(Mutex::new(MqttCalls::default()));
        let ha: Arc<dyn ActionPlugin> =
            Arc::new(fl_plugin_home_assistant::HomeAssistantPlugin::new(
                ha_transport,
                credentials.clone(),
                clock.clone(),
            ));
        let broker: Arc<dyn ActionPlugin> = Arc::new(fl_plugin_mqtt::MqttPlugin::new(
            Arc::new(MqttFixture(mqtt.clone())),
            credentials.clone(),
            clock.clone(),
        ));
        let RegisteredPlugins {
            registry,
            descriptors,
        } = register_plugins([(ha.manifest(), ha), (broker.manifest(), broker)]).unwrap();
        let (sender, mut inbox) = channel();
        let handle = Handle::current();
        let plugins = PluginRuntime::new(
            handle.clone(),
            handle,
            sender,
            std::convert::identity,
            clock.clone(),
            registry,
            Some(credentials.clone()),
        );
        let mut app = Application::new(plugins, clock.clone(), vendor_encode);
        let document = multi_vendor_document();
        let typed = serde_json::from_value(document.clone()).unwrap();
        let generation = Generation(3);
        let bindings = Bindings::new(generation, descriptors);
        let pipelines = compile(&typed, &bindings, CompileMode::LivePatch).unwrap();
        app.configure(&document, pipelines, generation);
        drain_vendor(&mut app, &mut inbox).await;

        assert_eq!(bindings::limits(&typed.targets[1]).1, NonZeroU8::MIN);
        app.game_started(fixture_session());
        assert_eq!(
            app.snapshot()["games"][0]["filter"]["observedOurSound"],
            "Unknown"
        );
        app.verified(
            10,
            EventId(10),
            clock.now(),
            fixture_session(),
            "divine".into(),
        );
        drain_vendor(&mut app, &mut inbox).await;
        let view = app.snapshot();
        validate_snapshot(&view);
        assert_eq!(view["runTraces"][0]["summary"]["outcome"], "ok");
        assert_eq!(view["runTraces"][0]["intents"].as_array().unwrap().len(), 2);
        assert_eq!(view["games"][0]["filter"]["observedOurSound"], true);
        assert_eq!(
            http.lock().unwrap()[1].1,
            json!({"entity_id":"light.fixture"})
        );
        assert_eq!(
            mqtt.lock().unwrap().sends,
            [(EventId(10), "fixture/command".into(), b"ON".to_vec())]
        );
        assert_eq!(
            credentials
                .reads
                .lock()
                .unwrap()
                .iter()
                .filter(|name| **name == "mqtt")
                .count(),
            1
        );

        app.system(crate::health::SystemObservation::Suspended);
        tokio::time::advance(Duration::from_secs(60)).await;
        app.system(crate::health::SystemObservation::Resumed);
        drain_vendor(&mut app, &mut inbox).await;
        assert_eq!(mqtt.lock().unwrap().connections, 2);
        assert_eq!(mqtt.lock().unwrap().disconnects, 1);
        assert_eq!(mqtt.lock().unwrap().sends.len(), 1);
        let view = app.snapshot();
        assert_eq!(view["targets"][0]["health"]["state"], "Unknown");
        assert_eq!(view["targets"][1]["health"]["state"], "Unknown");

        app.verified(
            11,
            EventId(11),
            clock.now(),
            fixture_session(),
            "divine".into(),
        );
        drain_vendor(&mut app, &mut inbox).await;
        assert_eq!(http.lock().unwrap().len(), 3);
        assert_eq!(mqtt.lock().unwrap().sends[1].0, EventId(11));
        assert_eq!(app.snapshot()["runTraces"][0]["summary"]["outcome"], "ok");

        app.verified(
            12,
            EventId(12),
            clock.now(),
            fixture_session(),
            "strip-alert".into(),
        );
        drain_vendor(&mut app, &mut inbox).await;
        assert_eq!(app.snapshot()["runTraces"][0]["summary"]["outcome"], "ok");
        assert_eq!(
            &http.lock().unwrap()[3..],
            &[
                (fl_plugin_home_assistant::HaMethod::Get, Value::Null),
                (
                    fl_plugin_home_assistant::HaMethod::Post,
                    json!({"entity_id":"light.strip","flash":"short"})
                ),
            ]
        );
        assert_eq!(
            &mqtt.lock().unwrap().sends[2..],
            &[(
                EventId(12),
                "zigbee2mqtt/desk_strip/set".into(),
                br#"{"effect":"blink"}"#.to_vec()
            ),]
        );
        app.verified(
            13,
            EventId(13),
            clock.now(),
            fixture_session(),
            "wifi-alert".into(),
        );
        drain_vendor(&mut app, &mut inbox).await;
        assert_eq!(app.snapshot()["runTraces"][0]["summary"]["outcome"], "ok");
        assert_eq!(
            &http.lock().unwrap()[5..],
            &[(
                fl_plugin_home_assistant::HaMethod::Post,
                json!({"entity_id":"scene.desk_strip_flash"})
            )]
        );
        assert_eq!(mqtt.lock().unwrap().sends.len(), 3);
        app.shutdown();
        drain_vendor(&mut app, &mut inbox).await;
        assert!(app.stopped());
        assert_eq!(mqtt.lock().unwrap().disconnects, 2);
    });
}

#[test]
fn resume_discards_elapsed_burst_without_blocking_a_fresh_action() {
    pause(async {
        let mut harness = Harness::new(false);
        harness.configure(&document(2, false, true), 1);
        harness.drain().await;
        harness.app.game_started(fixture_session());
        harness.verified(1);

        harness
            .app
            .system(crate::health::SystemObservation::Suspended);
        tokio::time::advance(Duration::from_secs(60)).await;
        harness
            .app
            .system(crate::health::SystemObservation::Resumed);
        harness.drain().await;
        assert_eq!(harness.app.snapshot()["recentRuns"][0]["state"], "Dropped");
        assert!(harness.calls.lock().unwrap().payloads.is_empty());

        harness.verified(2);
        tokio::time::advance(Duration::from_millis(500)).await;
        harness.app.tick();
        harness.drain().await;
        assert_eq!(harness.calls.lock().unwrap().payloads.len(), 1);
        assert_eq!(harness.app.snapshot()["recentRuns"][0]["outcome"], "ok");
    });
}

#[test]
fn direct_test_action_validates_parameters_and_uses_shared_worker_and_trace() {
    pause(async {
        let mut harness = Harness::new(false);
        harness.configure(&document(2, false, false), 1);
        harness.drain().await;
        let bindings = harness.bindings(Generation(1));
        assert_eq!(
            harness
                .app
                .test_action("missing", "post", json!({}), &bindings),
            Err(TestActionFault::InvalidTarget)
        );
        assert_eq!(
            harness
                .app
                .test_action("fixture", "missing", json!({}), &bindings),
            Err(TestActionFault::InvalidAction)
        );
        assert_eq!(
            harness
                .app
                .test_action("fixture", "post", json!({"unexpected":true}), &bindings),
            Err(TestActionFault::InvalidParams)
        );
        assert!(
            harness.app.snapshot()["recentRuns"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert!(harness.calls.lock().unwrap().payloads.is_empty());

        let pending = harness
            .app
            .test_action("fixture", "post", json!({}), &bindings)
            .unwrap();
        assert_eq!(pending["summary"]["type"], "test_action");
        assert_eq!(pending["summary"]["mode"], "TestEvent");
        assert!(pending["summary"].get("pipelineId").is_none());
        let run = RunId(
            pending["summary"]["runId"]
                .as_str()
                .unwrap()
                .parse()
                .unwrap(),
        );
        let intent = fl_domain::ids::IntentId(
            pending["intents"][0]["intentId"]
                .as_str()
                .unwrap()
                .parse()
                .unwrap(),
        );
        assert!(harness.app.feedback(run, intent, false));
        // A live event shares the same resource and must progress without
        // inheriting the direct test's trace, mode, or payload.
        harness.app.game_started(fixture_session());
        harness.verified(200);
        harness.drain().await;
        let trace = harness.app.run(run).unwrap();
        assert_eq!(trace["intents"][0]["result"]["delivery"], "Accepted");
        assert_eq!(trace["intents"][0]["observed"], false);
        validate_snapshot(&harness.app.snapshot());
        let calls = harness.calls.lock().unwrap();
        assert_eq!(calls.payloads.len(), 2);
        assert_eq!(calls.payloads[0]["event"]["type"], "test_action");
        assert_eq!(calls.payloads[0]["event"]["source"], "test");
        assert_eq!(calls.payloads[0]["event"]["test"], true);
        assert_eq!(calls.payloads[1]["event"]["test"], false);
    });
}

#[test]
fn pipeline_and_test_action_share_effect_duration_and_keep_active_generation() {
    pause(async {
        let mut harness = Harness::new(false);
        let generation = Generation(7);
        let bindings =
            harness
                .bindings(generation)
                .with_effect_duration(|plugin, action, params| {
                    if plugin == "webhook" && action == "fixture_effect" {
                        Duration::from_millis(params["budget"].as_u64().unwrap_or_default())
                    } else {
                        Duration::ZERO
                    }
                });
        let mut document = document(2, false, false);
        let params = json!({"budget":27_000});
        document["pipelines"][0]["actions"] = json!([
            {"target":"fixture","action":"fixture_effect","params":params},
            {"target":"fixture","action":"fixture_effect","params":params,"durationMs":10_000}
        ]);
        assert!(
            compile(
                &serde_json::from_value(document.clone()).unwrap(),
                &bindings,
                CompileMode::LivePatch,
            )
            .is_err()
        );
        document["pipelines"][0]["actions"][1]["durationMs"] = json!(29_000);
        let pipelines = compile(
            &serde_json::from_value(document.clone()).unwrap(),
            &bindings,
            CompileMode::LivePatch,
        )
        .unwrap();
        harness.app.configure(&document, pipelines, generation);
        harness.drain().await;

        harness.app.game_started(fixture_session());
        let now = harness.clock.now();
        harness.verified(200);
        harness.drain().await;
        // The FFI's compilation bindings normally target the next config generation.
        // A standalone test must use the live target instead.
        let next = bindings.for_generation(Generation(8));
        let trace = harness
            .app
            .test_action("fixture", "fixture_effect", params, &next)
            .unwrap();
        assert_eq!(trace["summary"]["type"], "test_action");
        harness.drain().await;

        let long = Duration::from_secs(27);
        let explicit = Duration::from_secs(29);
        let io = Duration::from_secs(3);
        assert_eq!(
            harness.calls.lock().unwrap().effect_timing,
            [
                (generation, long, now.after(long + io)),
                (generation, explicit, now.after(explicit + io)),
                (generation, long, now.after(long + io)),
            ]
        );
    });
}

#[test]
fn saving_edits_cannot_silently_resume_live_execution() {
    pause(async {
        let mut h = Harness::new(false);
        h.configure(&document(1, false, false), 1);
        h.app.change_mode(Some(Mode::LogOnly)).unwrap();
        h.configure(&document(2, false, true), 2);
        assert_eq!(h.app.mode(), Mode::LogOnly);
        h.app.change_mode(Some(Mode::Live)).unwrap();
        h.app.change_mode(Some(Mode::Paused)).unwrap();
        h.configure(&document(3, true, false), 3);
        assert_eq!(h.app.mode(), Mode::Paused);
        h.app.change_mode(None).unwrap();
        assert_eq!(h.app.mode(), Mode::LogOnly);
    });
}

#[test]
fn isolated_draft_simulation_closes_groups_and_routes_each_path_without_real_work() {
    use fl_domain::pipeline::{Fact, GameContext};
    use fl_engine::modes::{Simulation, SyntheticEvent};
    pause(async {
        let mut harness = Harness::new(false);
        harness.configure(&document(2, false, false), 1);
        harness.drain().await;
        let mut draft = document(2, false, true);
        draft["pipelines"][0]["branchIf"] =
            json!({"all":[{"context.zone":"Highgate"},{"event.count":{"op":"gte","value":2}}]});
        draft["pipelines"][0]["actions"]
            .as_array_mut()
            .unwrap()
            .push(json!({"target":"fixture","action":"post","params":{},"onElse":true}));
        let plan = harness.compile(&draft, Generation(1));
        let scenario = Simulation {
            event: SyntheticEvent {
                local_time: None,
                game: Game::Poe1,
                kind: EventKind::Drop,
                name: Some(EventName("divine".into())),
            },
            context: GameContext {
                zone: Fact::Known("Highgate".into()),
                is_town: Fact::Known(true),
                is_hideout: Fact::Known(false),
            },
            burst_count: 3,
            spacing_ms: 250,
        };
        let traces = harness.app.simulate(scenario, plan);
        assert_eq!(traces.len(), 3);
        for (index, branch, count) in [(0, "Then", 2), (2, "Else", 1)] {
            let trace = &traces[index];
            assert_eq!(trace["summary"]["count"], count);
            assert_eq!(trace["context"]["zone"], "Highgate");
            assert!(
                trace["steps"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|step| step["branch"] == branch && step["offsetMs"] == 500)
            );
            assert_eq!(trace["intents"][0]["reason"], "runtime.dry_run");
            assert_eq!(trace["intents"][0]["action"], "post");
            assert_eq!(trace["intents"].as_array().unwrap().len(), 1);
        }
        assert_eq!(traces[1]["summary"]["state"], "Dropped");
        assert!(
            harness.app.snapshot()["recentRuns"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert!(harness.calls.lock().unwrap().payloads.is_empty());
    });
}

#[test]
fn preview_pause_and_confirmed_event_leave_live_event_state_isolated() {
    use fl_engine::modes::{ConfirmedTest, ModeFault, SyntheticEvent};

    pause(async {
        let mut harness = Harness::new(false);
        harness.configure(&document(2, false, false), 1);
        harness.drain().await;
        let bindings = harness.bindings(Generation(1));
        let event = SyntheticEvent {
            local_time: None,
            game: Game::Poe1,
            kind: EventKind::Drop,
            name: Some(EventName("divine".into())),
        };
        let preview = harness.app.preview(event.clone()).unwrap();
        assert_eq!(preview[0]["summary"]["mode"], "DryRun");
        assert_eq!(preview[0]["intents"][0]["reason"], "runtime.dry_run");
        assert!(
            harness.app.snapshot()["recentRuns"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert!(harness.calls.lock().unwrap().payloads.is_empty());

        harness.app.change_mode(Some(Mode::Paused)).unwrap();
        assert_eq!(
            harness
                .app
                .test_action("fixture", "post", json!({}), &bindings),
            Err(TestActionFault::Mode(ModeFault::ExecutionSuppressed))
        );
        assert_eq!(
            harness
                .app
                .test_event(ConfirmedTest::new(event.clone(), true).unwrap()),
            Err(ModeFault::ExecutionSuppressed)
        );
        harness.app.game_started(fixture_session());
        harness.verified(200);
        harness.drain().await;
        assert!(harness.calls.lock().unwrap().payloads.is_empty());

        harness.app.change_mode(None).unwrap();
        assert_eq!(
            harness
                .app
                .test_event(ConfirmedTest::new(event, true).unwrap())
                .unwrap()[0]["summary"]["mode"],
            "TestEvent"
        );
        harness.verified(201);
        harness.drain().await;
        let calls = harness.calls.lock().unwrap();
        assert_eq!(calls.payloads.len(), 2);
        assert_eq!(calls.payloads[0]["event"]["test"], true);
        assert_eq!(calls.payloads[1]["event"]["test"], false);
    });
}

#[test]
fn health_rechecks_only_probe_configured_safe_health_endpoints() {
    pause(async {
        let mut harness = Harness::new(false);
        let mut config = document(2, false, false);
        config["health"] = json!({"jitterPct":0});
        config["targets"].as_array_mut().unwrap().push(json!({
            "id":"monitored","name":"Monitored","plugin":"webhook",
            "config":{"url":"https://broker.example.invalid/action","healthUrl":"https://broker.example.invalid/health"}
        }));
        harness.configure(&config, 1);
        harness.drain().await;
        assert!(
            !harness
                .app
                .check_health(Some(&json!({"kind":"Target","targetId":"missing"})))
        );
        assert!(
            harness
                .app
                .check_health(Some(&json!({"kind":"Target","targetId":"fixture"})))
        );
        tokio::time::advance(Duration::from_secs(5)).await;
        harness.app.tick();
        harness.drain().await;
        {
            // The monitored target performs its ordinary startup probe.
            // That probe provides no evidence for the passive target.
            let mut calls = harness.calls.lock().unwrap();
            assert_eq!(calls.probes, [TargetId("monitored".into())]);
            calls.probes.clear();
        }
        assert!(harness.app.check_health(None));
        tokio::time::advance(Duration::from_secs(5)).await;
        harness.app.tick();
        harness.drain().await;
        let calls = harness.calls.lock().unwrap();
        assert_eq!(calls.probes, [TargetId("monitored".into())]);
        assert!(calls.payloads.is_empty());
    });
}

#[test]
fn login_grant_cannot_be_reused_by_another_target_address_or_plugin() {
    let url = "https://ha.example.invalid/ha";
    let key: String = fl_engine::filters::digest(url.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let mut target = json!({
        "id":"fixture","name":"Fixture","plugin":"home-assistant",
        "config":{"url":url},
        "secrets":{"token":format!("secret://targets/ha-oauth/{key}/v1")}
    });
    assert!(validation(&target).is_some());
    target["config"]["url"] = json!("https://ha.example.invalid/different");
    assert!(validation(&target).is_none());
    target["config"]["url"] = json!(url);
    target["plugin"] = json!("webhook");
    assert!(validation(&target).is_none());
}

#[test]
fn manifest_and_validation_views_reuse_registered_contracts_and_secret_references() {
    let plugin = InspectPlugin {
        calls: Arc::new(Mutex::new(Calls::default())),
        fail_setup: false,
    };
    let view = manifest_view(&plugin.manifest()).unwrap();
    ContractValidator::new()
        .unwrap()
        .validate(
            "https://filterlight.local/schemas/plugins/plugin-manifest.schema.json",
            &view,
        )
        .unwrap();
    assert_eq!(view["actions"][0]["execution"], "instant");
    let target = json!({
        "id":"fixture","name":"Fixture","plugin":"home-assistant",
        "config":{"url":"https://ha.example.invalid"},
        "secrets":{"token":"secret://targets/fixture/token/v1"}
    });
    let prepared = validation(&target).unwrap();
    assert_eq!(
        prepared.references["token"].as_str(),
        "secret://targets/fixture/token/v1"
    );
    assert_eq!(
        serde_json::from_str::<Value>(&prepared.config).unwrap(),
        target["config"]
    );
    let mut invalid = target;
    invalid["secrets"]["token"] = json!("plaintext rejected");
    assert!(validation(&invalid).is_none());
}

#[test]
fn invalid_scheduled_batch_drops_the_run_and_reports_the_invariant() {
    pause(async {
        let mut harness = Harness::new(false);
        let run = traces::fixture_run(RunState::Scheduled(vec![]));
        let id = run.context.run_id;
        harness
            .app
            .dispatch_run(run, &stamp(harness.clock.utc_now()), Mode::Live, false);
        let trace = harness.app.run(id).unwrap();
        assert_eq!(trace["summary"]["state"], "Dropped");
        assert_eq!(trace["steps"][2]["reason"], "core.invariant_failed");
        assert_eq!(trace["intents"], json!([]));
        assert!(
            harness
                .app
                .problems()
                .any(|issue| (issue.code, issue.severity) == CORE_INVARIANT_FAILED)
        );
    });
}

#[test]
fn unexpected_worker_shutdown_during_retirement_reports_an_invariant() {
    pause(async {
        let mut harness = Harness::new(false);
        harness.configure(&document(1, false, false), 1);
        harness.drain().await;
        let target = harness.app.scheduling.targets[&TargetId("fixture".into())]
            .handle
            .clone();
        // Simulate the worker shutting down ahead of its owning actor.
        let events = harness.app.plugins.begin_shutdown();
        harness.app.handle(events.into_iter().map(Work::Event));
        harness.app.retire_target(target);
        assert!(
            harness
                .app
                .problems()
                .any(|issue| (issue.code, issue.severity) == CORE_INVARIANT_FAILED)
        );
    });
}

#[test]
fn unchanged_targets_refresh_after_a_wall_clock_step() {
    struct WallClock(u64);
    impl Clock for WallClock {
        fn now(&self) -> MonoTime {
            MonoTime::default()
        }
        fn utc_now(&self) -> SystemTime {
            SystemTime::UNIX_EPOCH + Duration::from_secs(self.0)
        }
    }

    pause(async {
        let mut h = Harness::new(false);
        h.configure(&document(7, false, false), 3);
        h.drain().await;
        let mut cache = DashboardCache::default();
        h.app.clock = Arc::new(WallClock(3600));
        let initial = h.app.dashboard_changes(50, &mut cache, &Value::Null);
        let unchanged = h.app.dashboard_changes(50, &mut cache, &initial);
        assert!(unchanged.get("targets").is_none());
        for seconds in [7200, 3600] {
            h.app.clock = Arc::new(WallClock(seconds));
            let changed = h.app.dashboard_changes(50, &mut cache, &initial);
            assert!(changed["targets"].is_array());
            assert_eq!(changed["targets"], h.app.snapshot()["targets"]);
        }
    });
}
