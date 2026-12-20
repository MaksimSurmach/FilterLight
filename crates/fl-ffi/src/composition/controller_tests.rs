use super::{Bootstrap, Secrets, tests::config};
use fl_domain::{
    ids::ActionId,
    time::{Clock, MonoTime},
};
use fl_engine::pipeline::ManifestRegistry;
use fl_rpc::{Caller, Controller, UiSessionId, bootstrap::encode};
use fl_runtime::{host_dispatch::Outbox, ingress::channel, plugins::WorkerReport};
use serde_json::{Value, json};
use std::{
    sync::Arc,
    time::{Duration, SystemTime},
};

struct Fixed;
impl Clock for Fixed {
    fn now(&self) -> MonoTime {
        MonoTime(Duration::from_secs(3))
    }
    fn utc_now(&self) -> SystemTime {
        SystemTime::UNIX_EPOCH + self.now().0
    }
}
struct Fixture {
    actor: Bootstrap<WorkerReport>,
    rpc: Controller,
}
const OWNER: Caller = Caller::AuthenticatedUi(UiSessionId(1));
const OTHER: Caller = Caller::AuthenticatedUi(UiSessionId(2));
impl Fixture {
    fn run(test: impl FnOnce(&mut Fixture)) {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _guard = runtime.enter();
        let out = Outbox::default();
        let clock = Arc::new(Fixed);
        let (ingress, _rx) = channel();
        let secrets = Secrets::new(out.clone(), clock.clone());
        let mut actor = Bootstrap::new(
            clock,
            out,
            ingress,
            std::convert::identity,
            runtime.handle().clone(),
            secrets,
        )
        .unwrap();
        actor
            .request(
                "core.init",
                &json!({"capabilities":["process","storage","src.filterSound","platform"]}),
            )
            .unwrap();
        actor.request("config.chunk",&json!({"slot":"primary","offset":0,"data":encode(&serde_json::to_vec(&config()).unwrap())})).unwrap();
        actor
            .request(
                "config.load",
                &json!({"primary":"found","lastGood":"missing"}),
            )
            .unwrap();
        actor.request("targets.start", &json!({})).unwrap();
        test(&mut Fixture {
            actor,
            rpc: Controller::new().unwrap(),
        });
    }
    fn request(&mut self, caller: Caller, name: &str, p: Value) -> Value {
        let bytes =
            serde_json::to_vec(&json!({"jsonrpc":"2.0","id":1,"method":name,"params":p})).unwrap();
        self.rpc.receive(caller, &bytes, &mut self.actor)
    }
    fn call(&mut self, name: &str, p: Value) -> Value {
        let packet = self.request(OWNER, name, p);
        assert!(packet.get("error").is_none(), "{name}: {packet}");
        packet["result"].clone()
    }
    fn completions(&mut self) -> Vec<Value> {
        for (id, result) in self.actor.take_completions() {
            assert!(self.rpc.complete_operation(id, result));
        }
        self.rpc.drain_notifications(OWNER, 8)
    }
}

#[test]
fn installed_home_assistant_binding_uses_the_led_effect_budget() {
    Fixture::run(|f| {
        let target = serde_json::from_value(json!({
            "id":"ha", "name":"Fixture", "plugin":"home-assistant",
            "config":{"url":"http://127.0.0.1:8123"}
        }))
        .unwrap();
        let bindings = f.actor.bindings();
        let mut params = json!({
            "entityId":"light.desk_strip", "rgb":[255,120,0], "brightness":70,
            "flashMs":500, "repeatCount":2, "restore":true
        });
        let action = ActionId("led_flash".into());
        let binding = bindings.bind(&target, &action, &params).unwrap();
        assert_eq!(binding.default_duration, Duration::from_millis(1500));

        params["flashMs"] = json!(3000);
        params["repeatCount"] = json!(5);
        let binding = bindings.bind(&target, &action, &params).unwrap();
        assert_eq!(binding.default_duration, Duration::from_secs(27));
    });
}

#[test]
fn editor_commit_waits_for_storage_and_refreshes_the_host() {
    Fixture::run(|f| {
        let first = f.call("status.subscribe", json!({}));
        f.actor.tick();
        assert_eq!(f.call("status.snapshot", json!({})), first);
        assert!(first.get("runTraces").is_none());
        f.call("config.validate", json!({"document":config()}));
        let receipt = f.call(
            "config.patch",
            json!({"revision":1,"patch":[{"op":"add","path":"/app","value":{"uiPort":54321}}]}),
        );
        assert_eq!(f.call("config.get", json!({})), config());
        assert!(f.completions().is_empty());
        f.actor
            .request(
                "storage.complete",
                &json!({"operationId":f.actor.operation,"outcome":"Committed"}),
            )
            .unwrap();
        let done = f.completions();
        assert_eq!(done[0]["params"]["operationId"], receipt["operationId"]);
        assert_eq!(done[0]["params"]["result"]["revision"], 2);
        assert_eq!(f.call("config.get", json!({}))["app"]["uiPort"], 54321);
        assert_eq!(f.call("status.snapshot", json!({}))["configRevision"], 2);
        assert_eq!(
            f.request(
                OWNER,
                "config.patch",
                json!({"revision":1,"patch":[{"op":"remove","path":"/app"}]})
            )["error"]["data"]["currentRevision"],
            2
        );
    })
}

#[test]
fn inspection_returns_binding_metadata_only_and_rejects_stale_revision() {
    Fixture::run(|f| {
        let params = json!({"game":"poe1","revision":1});
        let view = f
            .actor
            .request("filters.inspect_uploaded", &params)
            .unwrap();
        assert!(view["blocks"][0]["blockId"].is_string());
        assert!(view["blocks"][0].get("original").is_none());
        assert!(
            f.actor
                .request(
                    "filters.inspect_uploaded",
                    &json!({"game":"poe1","revision":2})
                )
                .is_err()
        );
        assert_eq!(
            f.request(OWNER, "filters.inspect_uploaded", params)["error"]["data"]["code"],
            "rpc.forbidden"
        );
    })
}

#[test]
fn owner_only_upload_rejects_gaps_bad_checksum_and_disconnected_sessions() {
    Fixture::run(|f| {
        let receipt=f.call("sounds.upload.begin",json!({"eventName":"currency","game":"poe1","name":"custom.wav","length":1,"checksum":"0".repeat(64)}));
        let id = &receipt["uploadId"];
        let mut chunk = json!({"uploadId":id,"data":"YQ==","offset":0});
        assert!(
            f.request(OTHER, "sounds.upload.chunk", chunk.clone())
                .get("error")
                .is_some()
        );
        chunk["offset"] = json!(1);
        assert!(
            f.request(OWNER, "sounds.upload.chunk", chunk.clone())
                .get("error")
                .is_some()
        );
        chunk["offset"] = json!(0);
        assert_eq!(f.call("sounds.upload.chunk", chunk)["offset"], 1);
        let finish = json!({"uploadId":id});
        assert_eq!(
            f.request(OWNER, "sounds.upload.finish", finish.clone())["error"]["data"]["paths"][0],
            "/checksum"
        );
        f.actor.disconnect(OWNER);
        assert!(
            f.request(OWNER, "sounds.upload.cancel", finish)
                .get("error")
                .is_some()
        );
    })
}

#[test]
fn platform_completions_are_private_and_late_results_are_discarded() {
    Fixture::run(|f| {
        let receipt = f.call(
            "secrets.set",
            json!({"id":"targets/mock/token","value":"synthetic"}),
        );
        let id = receipt["operationId"]
            .as_str()
            .unwrap()
            .strip_prefix("operation-")
            .unwrap()
            .parse::<u64>()
            .unwrap();
        let done = json!({"operationId":id,"result":{"reference":"secret://targets/mock/token/v1","value":"synthetic"}});
        assert!(
            f.request(OTHER, "platform.complete", done.clone())
                .get("error")
                .is_some()
        );
        f.actor.request("platform.complete", &done).unwrap();
        assert_eq!(
            f.actor.request("platform.complete", &done).unwrap()["ignored"],
            true
        );
        let notifications = f.completions();
        assert_eq!(
            notifications[0]["params"]["result"],
            json!({"reference":"secret://targets/mock/token/v1"})
        );
        assert!(f.rpc.drain_notifications(OTHER, 8).is_empty());
    })
}

#[test]
fn platform_timeout_keeps_its_code_and_discards_native_details() {
    Fixture::run(|f| {
        let receipt = f.call("filters.inspect", json!({"game":"poe1","path":"template"}));
        let id = receipt["operationId"]
            .as_str()
            .unwrap()
            .strip_prefix("operation-")
            .unwrap()
            .parse::<u64>()
            .unwrap();
        f.actor.request("platform.complete",&json!({"operationId":id,"error":{"code":"rpc.timeout","message":"private fixture"}})).unwrap();
        let events = f.completions();
        assert_eq!(events[0]["params"]["error"]["data"]["code"], "rpc.timeout");
        assert!(!events[0].to_string().contains("private fixture"));
    })
}

#[test]
fn mismatched_sound_ids_have_a_distinct_native_rejection_and_allow_rearm() {
    Fixture::run(|f| {
        f.actor.request("env.report",&json!({"game":"poe1","windowsSupported":true,"cloudLibrary":true,"driverRunning":true,"driverDisabled":false,"ntfs":true,"outsideSyncRoots":true,"soundAccess":true,"gameAccess":true,"cloud":"detected","oplock":"pending"})).unwrap();
        let mut status = json!({"game":"poe1","running":true,"detector":"cloudfiles","sourceGeneration":1,"fileIds":["old"],"executables":[r"C:\Fixture\Controlled.exe"]});
        let fault = f.actor.request("sources.status", &status).unwrap_err();
        assert_eq!(fault.response()["data"]["code"], "rpc.stale_generation");
        let stale = f.call("status.snapshot", json!({}));
        assert!(
            stale["problems"]
                .as_array()
                .unwrap()
                .iter()
                .any(|issue| issue["code"] == "filter.source_changed"
                    && issue["severity"] == "Warning"
                    && issue["subject"]["game"] == "poe1")
        );
        status["fileIds"] = json!(["currency"]);
        status["sourceGeneration"] = json!(2);
        f.actor.request("sources.status", &status).unwrap();
        let view = f.call("status.snapshot", json!({}));
        assert_eq!(view["sources"][0]["detector"], "cloudfiles");
        assert!(
            !view["problems"]
                .as_array()
                .unwrap()
                .iter()
                .any(|issue| issue["code"] == "filter.source_changed")
        );
    })
}

#[test]
fn fallback_snapshot_carries_both_catalog_parameters() {
    Fixture::run(|f| {
        f.actor.request("env.report",&json!({"game":"poe1","windowsSupported":true,"cloudLibrary":true,"driverRunning":true,"driverDisabled":false,"ntfs":true,"outsideSyncRoots":true,"soundAccess":true,"gameAccess":true,"cloud":"failed","oplock":"detected"})).unwrap();
        let status = f.call("status.snapshot", json!({}));
        let problem = status["problems"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["code"] == "source.fallback_oplock")
            .unwrap();
        assert_eq!(
            problem["details"],
            json!({"reason":"probe_failed","remedy":"recheck"})
        );
    })
}
