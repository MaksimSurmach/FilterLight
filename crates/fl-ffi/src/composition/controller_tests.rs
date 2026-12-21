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
        Self::run_with(config(), test);
    }

    fn run_with(document: Value, test: impl FnOnce(&mut Fixture)) {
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
        actor.request("config.chunk",&json!({"slot":"primary","offset":0,"data":encode(&serde_json::to_vec(&document).unwrap())})).unwrap();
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
fn draft_simulator_validates_locally_and_never_promotes_a_draft_to_a_test_event() {
    let mut document = config();
    document["targets"] = json!([{"id":"local","name":"Fixture","plugin":"webhook","config":{"url":"http://127.0.0.1:1/capture"}}]);
    Fixture::run_with(document, |f| {
        let before = f.call("config.get", json!({}));
        let params = json!({
            "game":"poe1","type":"drop","name":"currency","burstCount":2,"spacingMs":100,
            "localDay":7,"localMinute":1380,"town":false,"zone":"Highgate",
            "draft":{
                "id":"draft","name":"Unsaved","trigger":{"type":"drop"},
                "stages":[{"stageId":"group","use":"coalesce","windowMs":200,"edge":"trailing"}],
                "branchIf":{"all":[{"time.local":{"startMinute":1320,"endMinute":120,"weekdays":[7]}},{"event.count":{"op":"gte","value":2}}]},
                "actions":[{"target":"local","action":"post","params":{}},{"target":"local","action":"post","params":{},"onElse":true}]
            }
        });
        let result = f.call("pipeline.dryRun", params.clone());
        assert_eq!(result[0]["summary"]["count"], 2);
        assert!(
            result[0]["steps"]
                .as_array()
                .unwrap()
                .iter()
                .any(|s| s["branch"] == "Then")
        );
        assert_eq!(result[0]["intents"][0]["reason"], "runtime.dry_run");
        assert_eq!(f.call("config.get", json!({})), before);
        for (key, value) in [
            ("burstCount", json!(0)),
            ("burstCount", json!(17)),
            ("spacingMs", json!(10001)),
            ("town", json!("false")),
            ("zone", json!("x\ny")),
            ("localMinute", json!(1440)),
        ] {
            let mut bad = params.clone();
            bad[key] = value;
            assert_eq!(
                f.request(OWNER, "pipeline.dryRun", bad)["error"]["data"]["code"],
                "rpc.invalid_params"
            );
        }
        let mut bad = params.clone();
        bad["draft"]["actions"][1]["onElse"] = json!(false);
        assert_eq!(
            f.request(OWNER, "pipeline.dryRun", bad)["error"]["data"]["code"],
            "rpc.invalid_params"
        );
        // Even when a held group has already filled the trace, its eventual
        // branch decision must survive the incremental runtime projection.
        let mut long = params.clone();
        let mut stages: Vec<_> = (0..36)
            .map(|id| json!({"stageId":format!("off-{id}"),"use":"throttle","throttleMs":0}))
            .collect();
        stages.push(params["draft"]["stages"][0].clone());
        long["draft"]["stages"] = json!(stages);
        let runs = f.call("pipeline.dryRun", long);
        let steps = runs[0]["steps"].as_array().unwrap();
        assert_eq!(steps.len(), 32);
        assert!(
            steps
                .iter()
                .any(|s| s["branch"] == "Then" && s["offsetMs"] == 200)
        );

        let mut large = params.clone();
        large["draft"].as_object_mut().unwrap().remove("branchIf");
        large["draft"]["stages"] = json!([]);
        large["draft"]["actions"] = json!(vec![params["draft"]["actions"][0].clone(); 32]);
        large["burstCount"] = json!(16);
        let typed = serde_json::from_value(
            json!({"jsonrpc":"2.0","id":9,"method":"pipeline.dryRun","params":large}),
        )
        .unwrap();
        assert!(matches!(
            f.rpc.dispatch(OWNER, typed, &mut f.actor),
            Err(fl_rpc::RpcFault::ResponseTooLarge)
        ));
        let response = f.request(OWNER, "pipeline.dryRun", large.clone());
        assert_eq!(response["error"]["data"]["code"], "rpc.response_too_large");
        large["burstCount"] = json!(1);
        assert_eq!(
            f.call("pipeline.dryRun", large)[0]["intents"]
                .as_array()
                .unwrap()
                .len(),
            32
        );

        let mut send = params;
        send["confirmed"] = json!(true);
        assert_eq!(
            f.request(OWNER, "pipeline.testEvent", send)["error"]["data"]["code"],
            "rpc.invalid_params"
        );
    });
}

#[test]
fn game_discovery_requires_empty_input_and_returns_core_suggestions_only() {
    Fixture::run(|f| {
        let invalid = f.request(OWNER, "games.discover", json!({"path":r"C:\Windows"}));
        assert_eq!(invalid["error"]["data"]["code"], "rpc.invalid_params");
        let receipt = f.call("games.discover", json!({}));
        let id = receipt["operationId"]
            .as_str()
            .unwrap()
            .strip_prefix("operation-")
            .unwrap()
            .parse::<u64>()
            .unwrap();
        assert_eq!(
            f.request(OTHER, "games.discover", json!({}))["error"]["data"]["code"],
            "rpc.busy"
        );
        let evidence = json!({"games":[{"game":"poe1","installPaths":[r"C:\Games\Path of Exile"],
            "myGamesPath":r"C:\Documents\My Games\Path of Exile","filters":[{"fileName":"Loot.filter","generated":false}],
            "filtersComplete":true,"selection":{"itemFilter":"Loot.filter","itemFilterLoadedSuccessfully":"Stale.filter"}}]});
        f.actor
            .request(
                "platform.complete",
                &json!({"operationId":id,"result":evidence}),
            )
            .unwrap();
        let completion = f.completions();
        let game = &completion[0]["params"]["result"]["games"][0];
        assert_eq!(
            game["filterPath"],
            r"C:\Documents\My Games\Path of Exile\Loot.filter"
        );
        assert!(!game.to_string().contains("Stale.filter"));
        assert!(f.rpc.drain_notifications(OTHER, 8).is_empty());

        f.actor.out.close().unwrap();
        let mut requests = Vec::new();
        f.actor
            .out
            .dispatch(|_, body| {
                let request: Value = serde_json::from_slice(&body).unwrap();
                if request["params"]["method"] == "games.discover" {
                    requests.push(request["params"].clone());
                }
                true
            })
            .unwrap();
        assert_eq!(
            requests,
            [json!({"operationId":id,"method":"games.discover","params":{}})]
        );
    });
}

#[test]
fn filter_inspection_validates_and_forwards_optional_search_parameters() {
    Fixture::run(|f| {
        let basic = json!({"game":"poe1","path":"template"});
        for (field, invalid) in [
            ("query", json!(null)),
            ("query", json!("search\n")),
            ("query", json!("a".repeat(129))),
            ("kind", json!("rarity")),
            ("blockOffset", json!(-1)),
            ("blockOffset", json!(9007199254740992_u64)),
        ] {
            let mut params = basic.clone();
            params[field] = invalid;
            let reply = f.request(OWNER, "filters.inspect", params);
            assert_eq!(reply["error"]["data"]["code"], "rpc.invalid_params");
            assert_eq!(
                reply["error"]["data"]["paths"],
                json!([format!("/{field}")])
            );
        }
        let typed = json!({"game":"poe1","path":"template","query":"Chaos Orb","kind":"item","blockOffset":128});
        assert!(f.call("filters.inspect", basic.clone())["operationId"].is_string());
        assert!(f.call("filters.inspect", typed.clone())["operationId"].is_string());

        f.actor.out.close().unwrap();
        let mut inspections = Vec::new();
        f.actor
            .out
            .dispatch(|_, body| {
                let mut request: Value = serde_json::from_slice(&body).unwrap();
                if request["params"]["method"] == "filters.inspect" {
                    let mut params = request["params"]["params"].take();
                    assert!(
                        params
                            .as_object_mut()
                            .unwrap()
                            .remove("config")
                            .unwrap()
                            .is_number()
                    );
                    inspections.push(params);
                }
                true
            })
            .unwrap();
        assert_eq!(inspections, [basic, typed]);
    });
}

#[test]
fn test_action_rejects_replaced_configuration_before_recording_a_run() {
    let mut document = config();
    document["targets"] = json!([{"id":"ha","name":"HA","plugin":"home-assistant",
        "config":{"url":"http://127.0.0.1:8123"},
        "secrets":{"token":"secret://targets/ha/token/v1"}}]);
    Fixture::run_with(document, |f| {
        f.call("config.patch", json!({"revision":1,"patch":[{"op":"replace","path":"/targets/0/config/url","value":"http://127.0.0.1:8124"}]}));
        f.actor
            .request(
                "storage.complete",
                &json!({"operationId":f.actor.operation,"outcome":"Committed"}),
            )
            .unwrap();
        assert_eq!(f.completions()[0]["params"]["result"]["revision"], 2);

        let legacy = json!({"targetId":"ha","action":"fire_event","params":{"event":"fixture"},"confirmed":true});
        let mut guarded = legacy.clone();
        guarded["revision"] = json!(1);
        let stale = f.request(OWNER, "plugins.testAction", guarded.clone());
        assert_eq!(stale["error"]["data"]["code"], "config.revision_conflict");
        assert_eq!(stale["error"]["data"]["currentRevision"], 2);
        assert_eq!(f.actor.status()["recentRuns"], json!([]));

        guarded["revision"] = json!(2);
        for request in [guarded, legacy] {
            let trace = f.call("plugins.testAction", request);
            assert_eq!(trace["summary"]["type"], "test_action");
        }
    });
}

#[test]
fn discovery_uses_only_saved_enabled_home_assistant_targets_and_current_revision() {
    let mut document = config();
    let ha = json!({"id":"ha","name":"HA","plugin":"home-assistant",
        "config":{"url":"http://127.0.0.1:8123"},
        "secrets":{"token":"secret://targets/ha/token/v1"}});
    let mut disabled = ha.clone();
    disabled["id"] = json!("disabled");
    disabled["enabled"] = json!(false);
    document["targets"] = json!([ha, disabled]);
    Fixture::run_with(document, |f| {
        let stale = f.request(
            OWNER,
            "plugins.discover",
            json!({"targetId":"ha","revision":0}),
        );
        assert_eq!(stale["error"]["data"]["code"], "config.revision_conflict");
        assert_eq!(stale["error"]["data"]["currentRevision"], 1);
        for id in ["missing", "disabled"] {
            let reply = f.request(
                OWNER,
                "plugins.discover",
                json!({"targetId":id,"revision":1}),
            );
            assert_eq!(reply["error"]["data"]["paths"], json!(["/targetId"]));
        }

        let params = json!({"targetId":"ha","revision":1});
        assert!(f.call("plugins.discover", params.clone())["operationId"].is_string());
        let overlapping = f.request(OTHER, "plugins.discover", params.clone());
        assert_eq!(overlapping["error"]["data"]["code"], "rpc.busy");
        f.actor.disconnect(OWNER);
        f.rpc.disconnect(OWNER);
        assert!(f.completions().is_empty());

        let receipt = f.call("plugins.discover", params);
        f.call(
            "config.patch",
            json!({"revision":1,"patch":[{"op":"add","path":"/app","value":{"uiPort":54321}}]}),
        );
        f.actor
            .request(
                "storage.complete",
                &json!({"operationId":f.actor.operation,"outcome":"Committed"}),
            )
            .unwrap();
        let completed = f.completions();
        let inventory = completed
            .iter()
            .find(|notice| notice["params"]["operationId"] == receipt["operationId"])
            .unwrap();
        assert_eq!(
            inventory["params"]["error"]["data"]["code"],
            "config.revision_conflict"
        );
        assert_eq!(inventory["params"]["error"]["data"]["currentRevision"], 2);
        assert!(f.rpc.drain_notifications(OTHER, 8).is_empty());
    });
}

#[test]
fn lighting_discovery_only_allows_known_services() {
    for service in ["wled", "hue"] {
        Fixture::run(|f| {
            let bad = f.request(OWNER, "discovery.scan", json!({"service":"_http._tcp"}));
            assert!(bad["error"].is_object());
            let receipt = f.call("discovery.scan", json!({"service":service}));
            assert!(receipt["operationId"].is_string());
        });
    }
}

#[test]
fn scan_dispatches_one_bounded_platform_operation_without_configuration() {
    Fixture::run(|f| {
        let receipt = f.call("discovery.scan", json!({}));
        let id = receipt["operationId"]
            .as_str()
            .unwrap()
            .strip_prefix("operation-")
            .unwrap()
            .parse::<u64>()
            .unwrap();
        assert_eq!(
            f.actor.ui.pending.get(&fl_domain::ids::OperationId(id)),
            Some(&MonoTime(Duration::from_secs(13)))
        );
        let overlapping = f.request(OTHER, "discovery.scan", json!({}));
        assert_eq!(overlapping["error"]["data"]["code"], "rpc.busy");
        let urls = json!({"urls":["http://192.168.3.15:8123"]});
        f.actor
            .request(
                "platform.complete",
                &json!({"operationId":id,"result":urls}),
            )
            .unwrap();
        let completed = f.completions();
        assert_eq!(completed[0]["params"]["result"], urls);
        let repeated = f.request(OWNER, "discovery.scan", json!({}));
        assert_eq!(repeated["error"]["data"]["code"], "rpc.busy");
        f.actor.out.close().unwrap();
        let mut scans = Vec::new();
        f.actor
            .out
            .dispatch(|_, bytes| {
                let request: Value = serde_json::from_slice(&bytes).unwrap();
                if request["method"] == "platform.request"
                    && request["params"]["method"] == "discovery.scan"
                {
                    scans.push(request["params"].clone());
                }
                true
            })
            .unwrap();
        assert_eq!(
            scans,
            [json!({"operationId":id,"method":"discovery.scan","params":{}})]
        );
    });
}

#[test]
fn installed_wled_target_validates_the_profile_and_effect_budget_without_connecting() {
    Fixture::run(|f| {
        let target = json!({"id":"desk","name":"Fixture","plugin":"wled","enabled":false,"config":{"address":"192.168.3.15"}});
        let mut document = config();
        document["targets"] = json!([target]);
        f.call("config.validate", json!({"document":document}));
        let bindings = f.actor.bindings();
        let target = serde_json::from_value(target).unwrap();
        let params = json!({"preset":"breathe","rgb":[255,120,0],"rgbByEvent":{"unique":[170,103,255]},"brightness":70,"flashMs":500,"repeatCount":3});
        let action = ActionId("led_flash".into());
        assert_eq!(
            bindings
                .bind(&target, &action, &params)
                .unwrap()
                .default_duration,
            Duration::from_secs(3)
        );
        document["targets"][0]["enabled"] = json!(true);
        document["pipelines"] = json!([{"id":"test","name":"Effect","trigger":{"game":"poe1","type":"drop","name":["currency","unique"]},"stages":[],"actions":[{"target":"desk","action":"led_flash","params":params}]}]);
        let compile = |doc: Value| {
            fl_engine::pipeline::compile(
                &serde_json::from_value(doc).unwrap(),
                &bindings,
                fl_engine::pipeline::CompileMode::LivePatch,
            )
        };
        assert_eq!(compile(document.clone()).unwrap().active_count(), 1);
        document["pipelines"][0]["actions"][0]["params"]["rgbByEvent"]["unique"] =
            json!([999, 0, 0]);
        assert!(compile(document).is_err());
    });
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
        f.actor
            .sources
            .fault(&json!({"game":"poe1","sourceGeneration":1,"code":"filter.publish_failed"}))
            .unwrap();
        let failed = f.call("status.snapshot", json!({}));
        assert!(
            failed["problems"]
                .as_array()
                .unwrap()
                .iter()
                .any(|issue| issue["code"] == "filter.publish_failed")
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
                .any(|issue| issue["code"] == "filter.source_changed"
                    || issue["code"] == "filter.publish_failed")
        );
    })
}

#[test]
fn retry_clears_the_failed_probe_only_after_a_matching_source_is_running() {
    Fixture::run(|f| {
        let mut probe = json!({
            "game": "poe1", "windowsSupported": true, "cloudLibrary": true,
            "driverRunning": true, "driverDisabled": false, "ntfs": true,
            "outsideSyncRoots": true, "soundAccess": true, "gameAccess": true,
            "cloud": "failed", "oplock": "failed"
        });
        assert_eq!(
            f.actor.request("env.report", &probe).unwrap()["decision"],
            "unavailable"
        );
        f.actor.source(
            1,
            fl_domain::ids::EventId(1),
            Fixed.now(),
            &json!({
                "kind": "sourceFault", "game": "poe1", "sourceGeneration": 1,
                "source": "unavailable", "code": "host.capability_missing"
            }),
        );
        let missing = |f: &mut Fixture| {
            f.call("status.snapshot", json!({}))["problems"]
                .as_array()
                .unwrap()
                .iter()
                .any(|issue| {
                    issue["code"] == "host.capability_missing" && issue["subject"]["game"] == "poe1"
                })
        };
        assert!(missing(f));
        probe["cloud"] = json!("detected");
        assert_eq!(
            f.actor.request("env.report", &probe).unwrap()["decision"],
            "cloudfiles"
        );
        let mut status = json!({
            "game":"poe1", "running":true, "detector":"cloudfiles", "sourceGeneration":2,
            "fileIds":["old"], "executables":[r"C:\Fixture\Controlled.exe"]
        });
        assert!(f.actor.request("sources.status", &status).is_err());
        assert!(missing(f));
        status["fileIds"] = json!(["currency"]);
        status["sourceGeneration"] = json!(3);
        f.actor.request("sources.status", &status).unwrap();
        assert!(!missing(f));
    });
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

#[test]
fn dashboard_preserves_pending_changes_across_intermediate_reads() {
    Fixture::run(|f| {
        let (initial, fields) = f.actor.projection();
        assert!(fields.contains("targets") && fields.contains("recentRuns"));
        let initial = initial.clone();
        f.actor.projected();
        let (same, fields) = f.actor.projection();
        assert_eq!(same, &initial);
        assert!(fields.is_empty());

        f.actor
            .problems
            .configuration(fl_engine::config::ConfigProblem::Recovered);
        let intermediate = f.actor.status().clone();
        let (updated, fields) = f.actor.projection();
        assert_eq!(updated, &intermediate);
        assert_eq!(
            updated["revision"],
            initial["revision"].as_u64().unwrap() + 1
        );
        assert!(fields.contains("problems") && fields.contains("summary"));
        assert!(!fields.contains("targets") && !fields.contains("recentRuns"));
        let recovered = updated["problems"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["code"] == "config.recovered")
            .unwrap();
        assert_eq!(recovered["severity"], "Warning");
        assert_eq!(recovered["subject"]["kind"], "Storage");
        f.actor.projected();
        assert!(f.actor.projection().1.is_empty());
    });
}
