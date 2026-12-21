use fl_contracts::{ContractValidator, SchemaValidator, generated::StateDelta};
use fl_domain::{
    diagnostics::{ProblemCode, SafeParam, Severity, Subject},
    ids::{OperationId, Revision, TargetId},
    time::MonoTime,
};
use fl_engine::{
    modes::ExecutionMode,
    problems::{Observation, ProblemRegistry},
};
use fl_rpc::{
    ApplicationPort, ApplicationReply, ApplicationRequest, Caller, Command, Controller, HostMethod,
    Method, RpcFault, UiSessionId,
    authorization::UI_METHODS,
    controller::{DiagnosticFacts, MAX_OPERATIONS},
    subscriptions::{CAPACITY, MAX_SUBSCRIBERS},
};
use serde_json::{Value, json};
use std::time::{Duration, SystemTime};

const REPLY_SCHEMA: &str = "https://filterlight.local/schemas/rpc/response.schema.json";
const NOTIFICATION_SCHEMA: &str = "https://filterlight.local/schemas/rpc/notification.schema.json";
const PRIVATE: &str = "synthetic-private-http-token";

#[derive(Default)]
struct App {
    names: Vec<&'static str>,
    last_operation: Option<OperationId>,
    last_test_revision: Option<Revision>,
    revision: u64,
    now: MonoTime,
    mode: ExecutionMode,
}

impl ApplicationPort for App {
    fn now(&self) -> MonoTime {
        self.now
    }

    fn supports(&self, method: &Method) -> bool {
        matches!(
            method.name(),
            "status.snapshot"
                | "config.get"
                | "config.patch"
                | "problems.ack"
                | "events.push"
                | "core.init"
                | "diagnostics.export"
                | "secrets.set"
                | "discovery.scan"
                | "plugins.discover"
                | "pipeline.testEvent"
                | "plugins.testAction"
        )
    }

    fn execution_mode(&self) -> ExecutionMode {
        self.mode
    }

    fn call(&mut self, request: ApplicationRequest) -> Result<ApplicationReply, RpcFault> {
        self.names.push(request.method.name());
        self.last_operation = request.operation;
        match request.command {
            Command::StatusSnapshot => {
                let mut value: Value = serde_json::from_str(include_str!(
                    "../fixtures/domain/app-view/valid/application-snapshot.json"
                ))
                .unwrap();
                value["revision"] = Value::from(self.revision);
                value["lastOrigin"] = json!({"exePath":PRIVATE});
                Ok(ApplicationReply::Immediate(value))
            }
            Command::ConfigGet => Ok(ApplicationReply::Immediate(
                json!({"revision": self.revision}),
            )),
            Command::ConfigPatch { revision, .. } if revision != Revision(self.revision) => {
                Err(RpcFault::Conflict {
                    current: Revision(self.revision),
                })
            }
            Command::ConfigPatch { .. } => Ok(ApplicationReply::Pending),
            Command::Host {
                method: HostMethod::CoreInit,
                ..
            } => Ok(ApplicationReply::Immediate(json!({"ready":true}))),
            Command::ExportDiagnostics => {
                let mut registry = ProblemRegistry::default();
                let mut ids = fl_test_ids();
                let mut observed = Observation::new(
                    (ProblemCode("target.unavailable"), Severity::Error),
                    Subject::Target(TargetId("synthetic-private-device".into())),
                );
                observed
                    .details
                    .insert("authorization".into(), SafeParam::Text(PRIVATE.into()));
                observed.details.insert(
                    "chat".into(),
                    SafeParam::Text("synthetic-private-game-chat".into()),
                );
                registry
                    .raise(observed, SystemTime::UNIX_EPOCH, &mut ids)
                    .unwrap();
                Ok(ApplicationReply::Diagnostics(DiagnosticFacts::new(
                    Revision(self.revision),
                    Revision(1),
                    self.mode,
                    2,
                    registry.active(),
                )))
            }
            Command::SetSecret { id, value } => {
                assert_eq!(id, "targets/fixture/url");
                assert_eq!(value.expose(), PRIVATE.as_bytes());
                Ok(ApplicationReply::Immediate(json!({
                    "reference":"secret://targets/fixture/url/v1",
                    "echo":PRIVATE
                })))
            }
            Command::TestEvent(_) => Ok(ApplicationReply::Pending),
            Command::TestAction { revision, .. } => {
                self.last_test_revision = revision;
                Ok(ApplicationReply::Pending)
            }
            Command::DiscoverPlugin { .. }
            | Command::Service {
                method: fl_contracts::generated::UiMethod::DiscoveryScan,
                ..
            } => Ok(ApplicationReply::Pending),
            _ => Err(RpcFault::Internal),
        }
    }
}

fn fl_test_ids() -> impl fl_domain::ids::IdSource {
    struct Ids(u64);
    impl fl_domain::ids::IdSource for Ids {
        fn next_id(&mut self) -> Option<u64> {
            self.0 = self.0.checked_add(1)?;
            Some(self.0)
        }
    }
    Ids(0)
}

fn ui(id: u64) -> Caller {
    Caller::AuthenticatedUi(UiSessionId(id))
}

fn call(
    controller: &mut Controller,
    app: &mut App,
    caller: Caller,
    name: &str,
    params: Value,
) -> Value {
    let packet = json!({ "jsonrpc": "2.0", "id": "test.id", "method": name, "params": params });
    controller.receive(caller, &serde_json::to_vec(&packet).unwrap(), app)
}

fn delta(from: u64, to: u64) -> StateDelta {
    let mut value: Value = serde_json::from_str(include_str!(
        "../fixtures/domain/state-delta/valid/changed-summary-and-problems.json"
    ))
    .unwrap();
    value["fromRevision"] = json!(from);
    value["toRevision"] = json!(to);
    serde_json::from_value(value).unwrap()
}

#[test]
fn ui_cannot_inject_source_events_or_forge_host_commands() {
    let mut controller = Controller::new().unwrap();
    let mut app = App::default();
    for method in HostMethod::ALL.iter().map(|method| method.name()).chain([
        "events.push",
        "system.resume",
        "game.started",
        "game.exited",
        "log.lines",
        "storage.write",
        "secrets.get",
        "core.hello.extra",
        "CORE.HELLO",
    ]) {
        let rejected = call(
            &mut controller,
            &mut app,
            ui(1),
            method,
            json!({"caller":"Host"}),
        );
        assert_eq!(rejected["error"]["data"]["code"], "rpc.forbidden");
    }
    assert!(app.names.is_empty());
    let host_result = call(
        &mut controller,
        &mut app,
        Caller::Host,
        "core.init",
        json!({}),
    );
    assert_eq!(host_result["result"], json!({"ready":true}));
    let unknown = call(
        &mut controller,
        &mut app,
        Caller::Host,
        "secrets.get",
        json!({}),
    );
    assert_eq!(unknown["error"]["data"]["code"], "rpc.method_not_found");
}

#[test]
fn shared_ffi_and_ui_commands_return_identical_values() {
    let mut controller = Controller::new().unwrap();
    let mut app = App::default();
    let ffi = call(
        &mut controller,
        &mut app,
        Caller::Host,
        "config.get",
        json!({}),
    );
    let browser = call(&mut controller, &mut app, ui(1), "config.get", json!({}));
    assert_eq!(ffi, browser);
    let status_ffi = call(
        &mut controller,
        &mut app,
        Caller::Host,
        "status.snapshot",
        json!({}),
    );
    let status_ui = call(
        &mut controller,
        &mut app,
        ui(1),
        "status.snapshot",
        json!({}),
    );
    assert!(status_ffi["result"].get("lastOrigin").is_some());
    assert!(status_ui["result"].get("lastOrigin").is_none());
    assert_eq!(
        status_ffi["result"]["revision"],
        status_ui["result"]["revision"]
    );
}

#[test]
fn hello_only_advertises_linked_methods_for_each_caller() {
    let mut controller = Controller::new().unwrap();
    let mut app = App::default();
    let hello = call(&mut controller, &mut app, ui(1), "core.hello", json!({}));
    let capabilities = hello["result"]["capabilities"].as_array().unwrap();
    assert!(capabilities.contains(&json!("status.subscribe")));
    assert!(!capabilities.contains(&json!("core.init")));
    assert!(!capabilities.contains(&json!("sounds.upload.begin")));
    assert!(!capabilities.contains(&json!("events.push")));
    assert_eq!(hello["result"]["apiVersion"], "1.0.0");
    let native = call(
        &mut controller,
        &mut app,
        Caller::Host,
        "core.hello",
        json!({}),
    );
    assert!(
        native["result"]["capabilities"]
            .as_array()
            .unwrap()
            .contains(&json!("core.init"))
    );
    assert!(app.names.is_empty());
}

#[test]
fn canonical_ui_inventory_and_controller_allowlist_match() {
    let validator = ContractValidator::new().unwrap();
    let schema = "https://filterlight.local/schemas/rpc/ui-method.schema.json";
    let config: Value =
        serde_json::from_str(include_str!("../../../schemas/rpc/ui-method.schema.json")).unwrap();
    let names = config["enum"].as_array().unwrap();
    assert_eq!(names.len(), UI_METHODS.len());
    for name in names {
        validator.validate(schema, name).unwrap();
        let method: fl_contracts::generated::UiMethod =
            serde_json::from_value(name.clone()).unwrap();
        assert_eq!(Method::Ui(method).name(), name.as_str().unwrap());
    }
}

#[test]
fn discovery_requests_and_results_are_closed_and_scoped_to_the_owner() {
    let mut controller = Controller::new().unwrap();
    let mut app = App::default();
    let owner = ui(1);
    for (name, params) in [
        ("discovery.scan", json!({"url":"http://192.168.3.15:8123"})),
        ("plugins.discover", json!({"targetId":"ha"})),
        (
            "plugins.discover",
            json!({"targetId":"ha","revision":1,"token":PRIVATE}),
        ),
        ("plugins.discover", json!({"targetId":"a/b","revision":1})),
        (
            "plugins.discover",
            json!({"targetId":"ha","revision":9007199254740992_u64}),
        ),
    ] {
        let response = call(&mut controller, &mut app, owner, name, params);
        assert_eq!(response["error"]["data"]["code"], "rpc.invalid_params");
        assert!(!response.to_string().contains(PRIVATE));
    }
    assert!(app.names.is_empty());

    let scan = json!({"urls":["http://192.168.3.15:8123"]});
    let inventory = json!({"entities":[{"entityId":"light.desk","name":"Desk","kind":"light",
        "available":true,"color":true,"restore":true,"flash":false,"reason":"ready"}],"truncated":false});
    for (method, params, result) in [
        ("discovery.scan", json!({}), scan),
        (
            "plugins.discover",
            json!({"targetId":"ha","revision":1}),
            inventory,
        ),
    ] {
        let receipt = call(&mut controller, &mut app, owner, method, params.clone());
        assert!(controller.complete_operation(app.last_operation.unwrap(), Ok(result.clone())));
        assert!(controller.drain_notifications(ui(2), 8).is_empty());
        let completed = controller.drain_notifications(owner, 8);
        assert_eq!(
            completed[0]["params"]["operationId"],
            receipt["result"]["operationId"]
        );
        assert_eq!(completed[0]["params"]["result"], result);

        call(&mut controller, &mut app, owner, method, params);
        let mut malformed = result;
        malformed["authorization"] = json!(PRIVATE);
        assert!(controller.complete_operation(app.last_operation.unwrap(), Ok(malformed)));
        let rejected = controller.drain_notifications(owner, 8);
        assert_eq!(
            rejected[0]["params"]["error"]["data"]["code"],
            "rpc.internal"
        );
        assert!(!rejected[0].to_string().contains(PRIVATE));
    }
}

#[test]
fn malformed_and_revision_conflicts_are_typed_rpc_errors() {
    let mut controller = Controller::new().unwrap();
    let mut app = App::default();
    let validator = ContractValidator::new().unwrap();
    for (bytes, code) in [
        (b"{".as_slice(), "rpc.parse_error"),
        (
            br#"{"jsonrpc":"1.0","id":9,"method":"core.hello"}"#.as_slice(),
            "rpc.invalid_request",
        ),
        (
            br#"{"jsonrpc":"2.0","id":9,"method":"config.get","params":[]}"#.as_slice(),
            "rpc.invalid_params",
        ),
    ] {
        let response = controller.receive(ui(1), bytes, &mut app);
        validator.validate(REPLY_SCHEMA, &response).unwrap();
        assert_eq!(response["error"]["data"]["code"], code);
    }
    let invalid = call(
        &mut controller,
        &mut app,
        ui(1),
        "config.patch",
        json!({"revision":0,"patch":{}}),
    );
    assert_eq!(invalid["error"]["data"]["paths"], json!(["/patch"]));
    assert!(app.names.is_empty());
    let conflict = call(
        &mut controller,
        &mut app,
        ui(1),
        "config.patch",
        json!({"revision":1,"patch":[]}),
    );
    assert_eq!(
        conflict["error"]["data"]["code"],
        "config.revision_conflict"
    );
    assert_eq!(conflict["error"]["data"]["currentRevision"], 0);
    validator.validate(REPLY_SCHEMA, &conflict).unwrap();
}

#[test]
fn pending_operation_is_bounded_and_only_completes_for_its_caller() {
    let mut controller = Controller::new().unwrap();
    let mut app = App::default();
    let first = call(
        &mut controller,
        &mut app,
        ui(1),
        "config.patch",
        json!({"revision":0,"patch":[]}),
    );
    let id = app.last_operation.unwrap();
    let operation = first["result"]["operationId"].clone();
    assert!(operation.is_string());
    assert!(controller.complete_operation(id, Ok(json!({"revision":1}))));
    assert!(!controller.complete_operation(id, Ok(json!({"revision":2}))));
    assert!(controller.drain_notifications(ui(2), 8).is_empty());
    let notifications = controller.drain_notifications(ui(1), 8);
    assert_eq!(notifications.len(), 1);
    let completed = &notifications[0];
    assert_eq!(completed["params"]["operationId"], operation);
    assert_eq!(completed["params"]["result"]["revision"], 1);
    ContractValidator::new()
        .unwrap()
        .validate(NOTIFICATION_SCHEMA, completed)
        .unwrap();

    for id in 0..MAX_OPERATIONS {
        let pending = call(
            &mut controller,
            &mut app,
            ui(id as u64 + 20),
            "config.patch",
            json!({"revision":0,"patch":[]}),
        );
        assert!(pending["result"]["operationId"].is_string());
    }
    let full = call(
        &mut controller,
        &mut app,
        ui(90),
        "config.patch",
        json!({"revision":0,"patch":[]}),
    );
    assert_eq!(full["error"]["data"]["code"], "rpc.busy");
    controller.advance(MonoTime(Duration::from_secs(60)));
    let timed_out = controller.drain_notifications(ui(20), 8);
    assert_eq!(
        timed_out[0]["params"]["error"]["data"]["code"],
        "rpc.timeout"
    );
    let accepted_again = call(
        &mut controller,
        &mut app,
        ui(90),
        "config.patch",
        json!({"revision":0,"patch":[]}),
    );
    assert!(accepted_again["result"]["operationId"].is_string());
}

#[test]
fn slow_subscriber_receives_lagged_then_requires_snapshot() {
    let mut controller = Controller::new().unwrap();
    let mut app = App::default();
    for caller in [ui(1), ui(2)] {
        let initial = call(
            &mut controller,
            &mut app,
            caller,
            "status.subscribe",
            json!({}),
        );
        assert_eq!(initial["result"]["revision"], 0);
    }
    for from in 0..=CAPACITY as u64 {
        controller.publish_delta(delta(from, from + 1)).unwrap();
        let fast = controller.drain_notifications(ui(2), 8);
        assert_eq!(fast[0]["params"]["toRevision"], from + 1);
    }
    let lagged = controller.drain_notifications(ui(1), 8);
    assert_eq!(lagged.len(), 1);
    assert_eq!(lagged[0]["method"], "lagged");
    assert_eq!(lagged[0]["params"]["missed"], CAPACITY + 1);
    controller.publish_delta(delta(257, 258)).unwrap();
    assert!(controller.drain_notifications(ui(1), 8).is_empty());
    let stale = call(
        &mut controller,
        &mut app,
        ui(1),
        "status.snapshot",
        json!({}),
    );
    assert_eq!(stale["error"]["data"]["code"], "rpc.internal");
    app.revision = 258;
    let snapshot = call(
        &mut controller,
        &mut app,
        ui(1),
        "status.snapshot",
        json!({}),
    );
    assert_eq!(snapshot["result"]["revision"], 258);
    controller.publish_delta(delta(258, 259)).unwrap();
    assert_eq!(
        controller.drain_notifications(ui(1), 8)[0]["params"]["toRevision"],
        259
    );
}

#[test]
fn subscription_enrollment_is_bounded_and_disconnect_releases_capacity() {
    let mut controller = Controller::new().unwrap();
    let mut app = App::default();
    for id in 0..MAX_SUBSCRIBERS {
        let subscribed = call(
            &mut controller,
            &mut app,
            ui(id as u64),
            "status.subscribe",
            json!({}),
        );
        assert!(subscribed.get("result").is_some());
    }
    let full = call(
        &mut controller,
        &mut app,
        ui(20),
        "status.subscribe",
        json!({}),
    );
    assert_eq!(full["error"]["data"]["code"], "rpc.busy");
    controller.disconnect(ui(0));
    let subscribed = call(
        &mut controller,
        &mut app,
        ui(20),
        "status.subscribe",
        json!({}),
    );
    assert!(subscribed.get("result").is_some());
    controller.publish_delta(delta(5, 6)).unwrap();
    assert_eq!(
        controller.drain_notifications(ui(20), 8)[0]["method"],
        "lagged"
    );
}

#[test]
fn diagnostic_export_removes_sensitive_values_and_secret_write_never_echoes() {
    let mut controller = Controller::new().unwrap();
    let mut app = App::default();
    let export = call(
        &mut controller,
        &mut app,
        ui(1),
        "diagnostics.export",
        json!({}),
    );
    assert_eq!(
        export["result"]["problems"][0],
        json!({
            "code":"target.unavailable","severity":"Error","occurrences":1,
        })
    );
    let body = export.to_string();
    for marker in [
        PRIVATE,
        "synthetic-private-device",
        "synthetic-private-game-chat",
        "authorization",
        "chat",
    ] {
        assert!(!body.contains(marker));
    }
    let secret = call(
        &mut controller,
        &mut app,
        ui(1),
        "secrets.set",
        json!({"id":"targets/fixture/url","value":PRIVATE}),
    );
    assert_eq!(
        secret["result"],
        json!({"reference":"secret://targets/fixture/url/v1"})
    );
    assert!(!secret.to_string().contains(PRIVATE));
}

#[test]
fn explicit_test_requires_confirmation_and_cannot_bypass_suppression() {
    let mut controller = Controller::new().unwrap();
    let mut app = App {
        mode: ExecutionMode::Paused,
        ..App::default()
    };
    let unconfirmed = call(
        &mut controller,
        &mut app,
        ui(1),
        "pipeline.testEvent",
        json!({"game":"poe1","type":"drop","confirmed":false}),
    );
    assert_eq!(unconfirmed["error"]["data"]["code"], "rpc.invalid_params");
    let paused = call(
        &mut controller,
        &mut app,
        ui(1),
        "pipeline.testEvent",
        json!({"game":"poe1","type":"drop","confirmed":true}),
    );
    assert_eq!(paused["error"]["data"]["code"], "app.execution_suppressed");
    assert!(app.names.is_empty());
    app.mode = ExecutionMode::Live;
    let live = call(
        &mut controller,
        &mut app,
        ui(1),
        "pipeline.testEvent",
        json!({"game":"poe1","type":"drop","confirmed":true}),
    );
    assert!(live["result"]["operationId"].is_string());
    assert_eq!(app.names, ["pipeline.testEvent"]);
}

#[test]
fn test_action_accepts_only_an_optional_json_safe_revision() {
    let mut controller = Controller::new().unwrap();
    let mut app = App::default();
    let params = json!({"targetId":"ha","action":"fire_event","params":{},"confirmed":true});
    for revision in [
        json!(null),
        json!(false),
        json!("1"),
        json!(-1),
        json!(1.5),
        json!(9_007_199_254_740_992_u64),
    ] {
        let mut guarded = params.clone();
        guarded["revision"] = revision;
        let reply = call(
            &mut controller,
            &mut app,
            ui(1),
            "plugins.testAction",
            guarded,
        );
        assert_eq!(reply["error"]["data"]["code"], "rpc.invalid_params");
        assert_eq!(reply["error"]["data"]["paths"], json!(["/revision"]));
    }
    assert!(app.names.is_empty());

    for revision in [0, 9_007_199_254_740_991] {
        let mut guarded = params.clone();
        guarded["revision"] = json!(revision);
        let reply = call(
            &mut controller,
            &mut app,
            ui(1),
            "plugins.testAction",
            guarded,
        );
        assert!(reply["result"]["operationId"].is_string());
        assert_eq!(app.last_test_revision, Some(Revision(revision)));
    }
    let legacy = call(
        &mut controller,
        &mut app,
        ui(1),
        "plugins.testAction",
        params,
    );
    assert!(legacy["result"]["operationId"].is_string());
    assert_eq!(app.last_test_revision, None);
}

#[test]
fn oversized_completion_fails_without_retaining_its_output() {
    let mut controller = Controller::new().unwrap();
    let mut app = App::default();
    let request = call(
        &mut controller,
        &mut app,
        ui(1),
        "config.patch",
        json!({"revision":0,"patch":[]}),
    );
    let id = app.last_operation.unwrap();
    let oversized = json!({"value": "a".repeat(fl_rpc::controller::MAX_RPC_BYTES)});
    assert!(controller.complete_operation(id, Ok(oversized)));
    let output = controller.drain_notifications(ui(1), 8);
    assert_eq!(
        output[0]["params"]["operationId"],
        request["result"]["operationId"]
    );
    assert_eq!(
        output[0]["params"]["error"]["data"]["code"],
        "rpc.response_too_large"
    );
    assert!(output[0]["params"].get("result").is_none());
}

#[test]
fn operation_reserves_its_full_deadline_after_a_long_idle() {
    let mut controller = Controller::new().unwrap();
    let mut app = App {
        now: MonoTime(Duration::from_secs(1000)),
        ..App::default()
    };
    let response = call(
        &mut controller,
        &mut app,
        ui(1),
        "config.patch",
        json!({"revision":0,"patch":[]}),
    );
    let operation = response["result"]["operationId"].clone();
    assert!(operation.is_string());
    let deadline = MonoTime(Duration::from_secs(1060));
    assert_eq!(controller.next_deadline(), Some(deadline));
    controller.advance(MonoTime(Duration::from_secs(1001)));
    assert!(controller.drain_notifications(ui(1), 8).is_empty());
    assert_eq!(controller.next_deadline(), Some(deadline));
    controller.advance(deadline);
    let expired = controller.drain_notifications(ui(1), 8);
    assert_eq!(expired[0]["params"]["operationId"], operation);
    assert_eq!(expired[0]["params"]["error"]["data"]["code"], "rpc.timeout");
}

#[test]
fn raw_delta_preserves_section_specific_payloads() {
    let mut controller = Controller::new().unwrap();
    let mut app = App::default();
    let caller = ui(1);
    let initial = call(
        &mut controller,
        &mut app,
        caller,
        "status.subscribe",
        json!({}),
    );
    assert_eq!(initial["result"]["revision"], 0);
    let problem: Value = serde_json::from_str(include_str!(
        "../fixtures/domain/problem/valid/active-degraded-detector.json"
    ))
    .unwrap();
    let params = json!({
        "fromRevision":0,
        "toRevision":1,
        "changes":[
            {"section":"Metrics","value":{"droppedSourceObservations":17}},
            {"section":"Problems","value":[problem]},
        ],
    });
    let mut invalid = params.clone();
    invalid["changes"][0]["value"] = json!({"droppedSourceObservations":-1});
    assert_eq!(
        controller.publish_delta_value(invalid),
        Err(RpcFault::Internal)
    );
    assert!(controller.drain_notifications(caller, 1).is_empty());
    controller.publish_delta_value(params.clone()).unwrap();
    let packets = controller.drain_notifications(caller, 1);
    assert_eq!(packets.len(), 1);
    assert_eq!(packets[0]["method"], "status.delta");
    assert_eq!(packets[0]["params"], params);
}
