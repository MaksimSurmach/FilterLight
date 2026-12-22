use crate::abi::*;
use fl_rpc::bootstrap::encode;
use serde_json::{Value, json};
use std::{
    ffi::c_void,
    io::{Read, Write},
    net::TcpListener,
    sync::mpsc::{self, Receiver, SyncSender},
    time::{Duration, Instant},
};

#[test]
fn light_colors_match_exact_drop_names_per_invocation_and_direct_tests_use_the_base() {
    for plugin in ["home-assistant", "wled"] {
        let mut action = json!({
            "flashMs":500, "brightness":65, "rgb":[10,20,30],
            "rgbByEvent":{"Orb.Divine":[255,180,0],"test-action":[1,2,3]}
        });
        if plugin == "home-assistant" {
            action["entityId"] = json!("light.desk");
        }
        let params = action.to_string().into();
        let mut expected = action.clone();
        expected.as_object_mut().unwrap().remove("rgbByEvent");
        for (event, color) in [
            (
                json!({"type":"drop","name":"Orb.Divine","count":3}),
                [255, 180, 0],
            ),
            (json!({"type":"drop","name":"orb.divine"}), [10, 20, 30]),
            (
                json!({"type":"drop","name":"Orb.Divine","test":true,"source":"test"}),
                [255, 180, 0],
            ),
            (
                json!({"type":"test_action","name":"test-action","test":true}),
                [10, 20, 30],
            ),
            (json!({"type":"drop","name":"test-action"}), [1, 2, 3]),
            (json!({"type":"drop","name":null}), [10, 20, 30]),
        ] {
            let encoded = super::encode(plugin, &event, &params).unwrap();
            expected["rgb"] = json!(color);
            assert_eq!(serde_json::from_str::<Value>(&encoded).unwrap(), expected);
        }
    }
}

#[test]
fn ordinary_home_assistant_payloads_are_opaque_even_with_similar_nested_names() {
    let params = json!({"event":"alert","data":{"rgbByEvent":{"Orb":[1,2,3]}}})
        .to_string()
        .into();
    let encoded = super::encode(
        "home-assistant",
        &json!({"type":"drop","name":"Orb"}),
        &params,
    )
    .unwrap();
    assert!(std::sync::Arc::ptr_eq(&params, &encoded));
}

extern "C" fn callback(context: *mut c_void, ptr: *mut u8, len: usize) -> i32 {
    // SAFETY: the fixture owns the sender through shutdown. Free every transferred buffer once.
    let result = unsafe {
        let sender = &*context.cast::<SyncSender<Value>>();
        let data = serde_json::from_slice(std::slice::from_raw_parts(ptr, len));
        fl_free(ptr);
        data.ok().is_some_and(|p| sender.try_send(p).is_ok())
    };
    i32::from(!result)
}

struct Host {
    core: *mut Core,
    sender: *mut SyncSender<Value>,
    packets: Receiver<Value>,
    notifications: Vec<Value>,
}
impl Drop for Host {
    fn drop(&mut self) {
        // SAFETY: no other thread can submit now. Preserve callback storage if shutdown times out.
        unsafe {
            if fl_core_shutdown(self.core, 5000) == Status::Ok
                && fl_core_destroy(self.core) == Status::Ok
            {
                drop(Box::from_raw(self.sender));
            }
        }
    }
}
impl Host {
    fn new() -> Self {
        let (tx, packets) = mpsc::sync_channel(64);
        let sender = Box::into_raw(Box::new(tx));
        // SAFETY: stable boxed context outlives every callback, including on panic.
        let created = unsafe {
            fl_core_create(
                HostVTable {
                    receive: Some(callback),
                },
                sender.cast(),
            )
        };
        assert_eq!(created.status, Status::Ok);
        Self {
            core: created.handle,
            sender,
            packets,
            notifications: vec![],
        }
    }
    fn rpc(&mut self, method: &str, params: Value) -> Value {
        let data =
            serde_json::to_vec(&json!({"jsonrpc":"2.0","id":9,"method":method,"params":params}))
                .unwrap();
        // SAFETY: synchronous input copy and valid live handle.
        assert_eq!(
            unsafe { fl_core_call(self.core, data.as_ptr(), data.len()) },
            Status::Ok
        );
        loop {
            let value = self.packets.recv_timeout(Duration::from_secs(8)).unwrap();
            if value["id"] == 9 {
                return value;
            }
            self.notifications.push(value);
        }
    }
    fn call(&mut self, method: &str, params: Value) -> Value {
        let v = self.rpc(method, params);
        assert!(
            v.get("result").is_some(),
            "{method} failed: {:?}",
            v.get("error")
        );
        v["result"].clone()
    }
    fn init(&mut self) {
        self.call("core.init",json!({"os":"windows","hostVersion":"1","capabilities":["storage","process","src.filterSound"]}));
    }
    fn load(&mut self, config: Value) {
        self.call("config.chunk",json!({"slot":"primary","offset":0,"data":encode(&serde_json::to_vec(&config).unwrap())}));
        let loaded = self.call(
            "config.load",
            json!({"primary":"found","lastGood":"missing"}),
        );
        assert_eq!(loaded["revision"], 1);
        assert_eq!(loaded["problems"], json!([]));
    }
    fn push(&self, exe: &str) {
        let input = serde_json::to_vec(
            &json!({"kind":"fileOpen","game":"poe1","sourceGeneration":1,
       "fileId":"currency","observedAt":"2026-01-01T01:02:03Z","detector":"cloudfiles",
       "origin":{"pid":37,"processStartTime":"2026-01-01T01:00:00.1234567Z","exePath":exe}}),
        )
        .unwrap();
        // SAFETY: the ABI copies the bytes before returning.
        assert_eq!(
            unsafe { fl_core_try_push(self.core, input.as_ptr(), input.len()) },
            Status::Ok
        );
    }
    #[track_caller]
    fn until(&mut self, method: &str, condition: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            let v = self.call(method, json!({}));
            if condition(&v) {
                return v;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {method} with target state {}",
                v["targets"][0]["health"]["state"]
            );
            std::thread::yield_now();
        }
    }
}

pub(super) fn config() -> Value {
    json!({"schemaVersion":1,"revision":1,"commitId":"test",
    "games":{"poe1":{"enabled":true}},
    "filters":{"poe1":{"source":{"kind":"template"},"generatedName":"own.filter",
        "bindings":[{"blockId":"first","eventName":"currency"}]}},
    "targets":[],"pipelines":[]})
}

#[test]
fn startup_loads_config_before_sources() {
    let mut host = Host::new();
    host.init();
    assert_eq!(
        host.rpc("sources.status", json!({}))["error"]["data"]["code"],
        "core.startup_failed"
    );
    host.load(config());
    host.call("targets.start", json!({}));
    host.call("system.report", json!({"kind":"suspended"}));
    host.call("system.report", json!({"kind":"resumed"}));
    host.call(
        "system.report",
        json!({"kind":"networkChanged","lan":"reachable","internet":"unknown"}),
    );
    assert_eq!(host.call("config.get", json!({}))["revision"], 1);
}

#[test]
fn approved_ini_keys_come_from_nested_settings_only() {
    let frame = json!({"kind":"iniObservation","game":"poe1","sourceGeneration":1,"itemFilter":"wrong.filter","settings":{"itemFilter":"own.filter","itemFilterLoadedSuccessfully":"previous.filter"}});
    let observation = super::sources::ini(&frame).unwrap();
    assert_eq!(observation.item_filter, Some("own.filter"));
    assert_eq!(
        observation.item_filter_loaded_successfully,
        Some("previous.filter")
    );
    assert!(super::sources::ini(&json!({"itemFilter":"wrong.filter"})).is_err());
}

#[test]
fn forced_detector_choice_and_faults_are_scoped_by_game() {
    let mut sources = super::sources::Sources::default();
    let mut document = config();
    let mut facts = json!({"game":"poe1","windowsSupported":true,"cloudLibrary":true,"driverRunning":true,"driverDisabled":false,"ntfs":true,"outsideSyncRoots":true,"soundAccess":true,"gameAccess":true,"cloud":"detected","oplock":"detected"});
    document["sources"] = json!({"poe1":{"filterSound":{"mode":"oplock"}}});
    assert_eq!(
        sources.environment(&facts, &document).unwrap(),
        json!({"decision":"oplock","problem":null})
    );
    document["sources"]["poe1"]["filterSound"]["mode"] = json!("cloudfiles");
    facts["cloud"] = json!("failed");
    assert_eq!(
        sources.environment(&facts, &document).unwrap()["decision"],
        "unavailable"
    );
    facts["game"] = json!("poe2");
    facts["cloud"] = json!("detected");
    sources.environment(&facts, &document).unwrap();
    assert_eq!(
        sources.diagnostics().collect::<Vec<_>>(),
        ["source.no_detector"]
    );
    let mut fault = json!({"game":"poe1","sourceGeneration":1,"code":"private exception"});
    assert!(sources.fault(&fault).is_err());
    fault["code"] = json!("filter.publish_failed");
    sources.fault(&fault).unwrap();
    assert!(sources.diagnostics().any(|v| v == "filter.publish_failed"));
}

#[test]
fn updating_detector_paths_keeps_unaffected_sessions_and_ends_removed_ones() {
    let mut host = Host::new();
    host.init();
    host.load(config());
    host.call("targets.start", json!({}));
    let exe = r"C:\Fixture\PathOfExile.exe";
    let paths = json!({"game":"poe1","running":false,"executables":[exe]});
    host.call("sources.status", paths.clone());
    host.call("process.snapshot",json!({"startedAt":"2026-01-01T01:01:00Z","processes":[{"pid":37,"processStartTime":"2026-01-01T01:00:00Z","exePath":exe}],"uninspected":[]}));
    host.call("sources.status", paths);
    host.call(
        "sources.status",
        json!({"game":"poe2","running":false,"executables":[]}),
    );
    assert_eq!(
        host.call("status.snapshot", json!({}))["games"][0]["sessions"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    host.call(
        "sources.status",
        json!({"game":"poe1","running":false,"executables":[]}),
    );
    assert_eq!(
        host.call("status.snapshot", json!({}))["games"][0]["sessions"],
        json!([])
    );
}

#[test]
fn committed_filter_change_closes_old_source_before_platform_callback() {
    use super::sources::Sources;
    use fl_domain::{ids::EventId, time::MonoTime};
    let mut sources = Sources::default();
    let env = json!({"game":"poe1","windowsSupported":true,"cloudLibrary":true,"driverRunning":true,"driverDisabled":false,"ntfs":true,"outsideSyncRoots":true,"soundAccess":true,"gameAccess":true,"cloud":"detected","oplock":"pending"});
    let base = config();
    sources.environment(&env, &base).unwrap();
    sources.status(&json!({"game":"poe1","running":true,"sourceGeneration":1,"detector":"cloudfiles","fileIds":["currency"],"executables":[r"C:\Fixture\Controlled.exe"]}),&base).unwrap();
    let open = json!({"kind":"fileOpen","game":"poe1","sourceGeneration":1,"detector":"cloudfiles","fileId":"currency","origin":{"pid":37}});
    let mut updated = base.clone();
    updated["revision"] = json!(2);
    sources.invalidate_changes(&base, &updated);
    let candidate = sources
        .observe(1, EventId(1), MonoTime::default(), &open)
        .unwrap()
        .pop()
        .unwrap();
    assert!(sources.current(&candidate));
    updated["filters"]["poe1"]["bindings"] = json!([]);
    sources.invalidate_changes(&base, &updated);
    assert!(!sources.current(&candidate));
    assert!(
        sources
            .observe(2, EventId(2), MonoTime::default(), &open)
            .is_err()
    );
}

#[test]
fn stopped_source_rejects_late_process_completion() {
    use super::sources::Sources;
    use fl_domain::{ids::EventId, time::MonoTime};
    use fl_engine::sessions::{SessionEffect, VerifyDecision};
    use fl_runtime::host_dispatch::Outbox;
    let mut sources = Sources::default();
    sources.environment(&json!({"game":"poe1","windowsSupported":true,"cloudLibrary":true,"driverRunning":true,"driverDisabled":false,"ntfs":true,"outsideSyncRoots":true,"soundAccess":true,"gameAccess":true,"cloud":"detected","oplock":"pending"}),&config()).unwrap();
    let exe = r"C:\Fixture\Controlled.exe";
    sources.status(&json!({"game":"poe1","running":true,"sourceGeneration":1,"detector":"cloudfiles","fileIds":["currency"],"executables":[exe]}),&config()).unwrap();
    let t = MonoTime::default();
    let mut ready=sources.observe(1,EventId(1),t,&json!({"kind":"fileOpen","game":"poe1","sourceGeneration":1,"detector":"cloudfiles","fileId":"currency","observedAt":"2026-01-01T01:02:03Z","origin":{"pid":37}})).unwrap();
    let effects = sources.verify(ready.pop().unwrap(), t, &Outbox::default());
    assert!(matches!(
        effects.last(),
        Some(SessionEffect::Verification(VerifyDecision::Pending(_)))
    ));
    sources
        .status(&json!({"game":"poe1","running":false}), &config())
        .unwrap();
    let events=sources.processes("process.complete",&json!({"operationId":1,"process":{"pid":37,"processStartTime":"2026-01-01T01:00:00Z","exePath":exe}}),t,fl_runtime::application::parse_utc("2026-01-01T01:02:04Z").unwrap()).unwrap();
    assert!(events.iter().any(|e|matches!(e,SessionEffect::Verification(VerifyDecision::Accepted{payload,..}) if !sources.current(payload))));
}

#[test]
fn late_storage_reply_cannot_abort_readback_or_activate_a_revision() {
    use fl_domain::time::{Clock, MonoTime};
    use fl_runtime::{host_dispatch::Outbox, ingress::channel};
    use std::{
        sync::{
            Arc,
            atomic::{AtomicU64, Ordering},
        },
        time::SystemTime,
    };
    struct Manual(AtomicU64);
    impl Clock for Manual {
        fn now(&self) -> MonoTime {
            MonoTime(Duration::from_secs(self.0.load(Ordering::Relaxed)))
        }
        fn utc_now(&self) -> SystemTime {
            SystemTime::UNIX_EPOCH + self.now().0
        }
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = runtime.enter();
    let clock = Arc::new(Manual(AtomicU64::new(0)));
    let out = Outbox::default();
    let dispatcher = out.clone();
    let (sent, received) = mpsc::channel();
    let thread = std::thread::spawn(move || {
        dispatcher.dispatch(|_, bytes| {
            let packet: Value = serde_json::from_slice(&bytes).unwrap();
            sent.send(packet["method"].clone()).is_ok()
        })
    });
    let (ingress, _rx) = channel();
    let secrets = super::Secrets::new(out.clone(), clock.clone());
    let mut actor = super::Bootstrap::new(
        clock.clone(),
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
            &json!({"capabilities":["process","storage","src.filterSound"]}),
        )
        .unwrap();
    let doc = encode(&serde_json::to_vec(&config()).unwrap());
    actor
        .request(
            "config.chunk",
            &json!({"slot":"primary","offset":0,"data":doc}),
        )
        .unwrap();
    actor
        .request(
            "config.load",
            &json!({"primary":"found","lastGood":"missing"}),
        )
        .unwrap();
    actor.request("targets.start", &json!({})).unwrap();
    let write = actor
        .request(
            "config.patch",
            &json!({"revision":1,"patch":[{"op":"add","path":"/app","value":{"uiPort":54321}}]}),
        )
        .unwrap();
    assert_eq!(
        received.recv_timeout(Duration::from_secs(3)).unwrap(),
        "storage.write"
    );
    clock.0.store(11, Ordering::Relaxed);
    actor.tick();
    let read = actor.operation;
    assert_eq!(
        received.recv_timeout(Duration::from_secs(3)).unwrap(),
        "storage.read"
    );
    let reply = actor
        .request(
            "storage.complete",
            &json!({"operationId":write["operationId"],"outcome":"Committed"}),
        )
        .unwrap();
    assert_eq!(reply["ignored"], true);
    assert!(
        actor
            .problems
            .codes()
            .any(|code| code == "storage.commit_unknown")
    );
    actor
        .request(
            "storage.complete",
            &json!({"operationId":read,"primary":"failed"}),
        )
        .unwrap();
    clock.0.store(22, Ordering::Relaxed);
    actor.tick();
    assert!(actor.operation > read);
    assert_eq!(
        received.recv_timeout(Duration::from_secs(3)).unwrap(),
        "storage.read"
    );
    actor.out.close().unwrap();
    thread.join().unwrap().unwrap();
    actor
        .request(
            "config.chunk",
            &json!({"slot":"readback","offset":0,"data":doc}),
        )
        .unwrap();
    actor
        .request(
            "storage.complete",
            &json!({"operationId":actor.operation,"primary":"found"}),
        )
        .unwrap();
    assert!(
        !actor
            .problems
            .codes()
            .any(|code| code == "storage.commit_unknown")
    );
    assert_eq!(actor.request("config.get", &json!({})).unwrap(), config());
    assert_eq!(
        actor.request("status.snapshot", &json!({})).unwrap()["lateStorageReplies"],
        1
    );
}

#[test]
fn storage_failure_preserves_previous_pipeline() {
    let mut host = Host::new();
    host.init();
    host.load(config());
    host.call("targets.start", json!({}));
    let stale = host.rpc(
        "config.patch",
        json!({"revision":2,"patch":[{"op":"add","path":"/app","value":{"uiPort":54321}}]}),
    );
    assert_eq!(
        stale["error"]["data"],
        json!({"code":"config.revision_conflict","currentRevision":1})
    );
    let saved = host.call(
        "config.patch",
        json!({"revision":1,"patch":[{"op":"add","path":"/app","value":{"uiPort":54321}}]}),
    );
    host.call(
        "storage.complete",
        json!({"operationId":saved["operationId"],"outcome":"DiskFull"}),
    );
    assert_eq!(host.call("config.get", json!({})), config());
    let snapshot = host.call("status.snapshot", json!({}));
    assert!(
        snapshot["problems"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["code"] == "storage.disk_full")
    );
    assert!(
        host.notifications
            .iter()
            .any(|n| n["method"] == "storage.write")
    );
}

#[test]
fn first_cloud_files_open_can_establish_a_session_before_the_first_process_poll() {
    let exe = r"C:\Fixture\Controlled.exe";
    let start_time = "2026-01-01T01:00:00.1234567Z";
    let mut document = config();
    document["app"] = json!({"executionMode":"logOnly"});
    document["targets"] = json!([{"id":"local","name":"Fixture","plugin":"webhook","config":{"url":"http://127.0.0.1:1/capture"}}]);
    document["pipelines"] = json!([{"id":"notify","name":"Notify","trigger":{"type":"drop"},"stages":[],"actions":[{"target":"local","action":"post","params":{}}]}]);
    let mut host = Host::new();
    host.init();
    host.load(document);
    host.call("env.report",json!({"game":"poe1","windowsSupported":true,"cloudLibrary":true,"driverRunning":true,"driverDisabled":false,"ntfs":true,"outsideSyncRoots":true,"soundAccess":true,"gameAccess":true,"cloud":"detected","oplock":"pending"}));
    host.call("sources.status",json!({"game":"poe1","running":true,"sourceGeneration":1,"detector":"cloudfiles","fileIds":["currency"],"executables":[exe]}));
    host.call("targets.start", json!({}));
    assert_eq!(
        host.call("status.snapshot", json!({}))["runTraces"],
        json!([])
    );

    host.push(exe);
    let lookup_id = loop {
        let packet = host.packets.recv_timeout(Duration::from_secs(8)).unwrap();
        if packet["method"] == "process.lookup" {
            break packet["params"]["operationId"].clone();
        }
        host.notifications.push(packet);
    };
    host.call("process.complete", json!({"operationId":lookup_id,"process":{"pid":37,"processStartTime":start_time,"exePath":exe}}));

    let accepted = host.call("status.snapshot", json!({}));
    assert_eq!(accepted["lastOrigin"], "high");
    assert_eq!(
        accepted["events"][0]["sessionId"]["processStartTime"],
        start_time
    );
    assert_eq!(
        accepted["runTraces"][0]["intents"][0]["reason"],
        "runtime.log_only"
    );

    let exited_at =
        fl_runtime::application::stamp(std::time::SystemTime::now() + Duration::from_secs(1));
    host.call(
        "process.snapshot",
        json!({"startedAt":exited_at,"processes":[],"uninspected":[]}),
    );
    host.push(exe);
    let retired = host.until("status.snapshot", |v| v["lastOrigin"] == "session_ended");
    assert_eq!(retired["games"][0]["sessions"], json!([]));
    assert_eq!(retired["runTraces"].as_array().unwrap().len(), 1);
}

#[test]
fn verified_open_reaches_webhook_and_foreign_open_never_reaches_plugin() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut document = config();
    document["targets"] = json!([{"id":"local","name":"Fixture","plugin":"webhook","config":{"url":format!("http://{}/capture",listener.local_addr().unwrap())}}]);
    document["pipelines"] = json!([{"id":"notify","name":"Notify","trigger":{"type":"drop"},"stages":[],"actions":[{"target":"local","action":"post","params":{}}]}]);
    let mut host = Host::new();
    host.init();
    host.load(document);
    let env=host.call("env.report",json!({"game":"poe1","windowsSupported":true,"cloudLibrary":true,"driverRunning":true,"driverDisabled":false,"ntfs":true,"outsideSyncRoots":true,"soundAccess":true,"gameAccess":true,"cloud":"detected","oplock":"pending"}));
    assert_eq!(env["decision"], "cloudfiles");
    let exe = r"C:\Fixture\Controlled.exe";
    host.call("sources.status",json!({"game":"poe1","running":true,"sourceGeneration":1,"detector":"cloudfiles","fileIds":["currency"],"executables":[exe]}));
    host.call("targets.start", json!({}));
    let verified=host.call("process.snapshot",json!({"startedAt":"2026-01-01T01:01:00Z","processes":[{"pid":37,"processStartTime":"2026-01-01T01:00:00.1234567Z","exePath":exe}],"uninspected":[]}));
    let session = &verified["sessions"][0]["sessionId"];
    assert_eq!(session["pid"], 37);
    for fact in [
        json!({"kind":"contextReset","game":"poe1","sessionId":session,"reason":"Rotation","sourceGeneration":2}),
        json!({"kind":"logLines","game":"poe1","sessionId":session,"sourceGeneration":2,"lines":["2026/12/20 12:00:00 42 abcdef12 [INFO Client 37] : You have entered The Coast."]}),
        json!({"kind":"logLines","game":"poe1","sessionId":session,"sourceGeneration":1,"lines":["2026/12/20 12:00:01 42 abcdef12 [INFO Client 37] : You have entered Stale."]}),
    ] {
        let input = serde_json::to_vec(&fact).unwrap();
        // SAFETY: the live core copies this slice before the call returns.
        assert_eq!(
            unsafe { fl_core_try_push(host.core, input.as_ptr(), input.len()) },
            Status::Ok
        );
    }
    host.until("status.snapshot", |v| {
        v["targets"][0]["health"]["state"] == "Unknown"
    });
    host.push(r"C:\Fixture\Foreign.exe");
    host.until("status.snapshot", |v| v["lastOrigin"] == "foreign_process");
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    host.push(exe);
    let deadline = Instant::now() + Duration::from_secs(6);
    let mut stream = loop {
        match listener.accept() {
            Ok((s, _)) => break s,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                std::thread::yield_now()
            }
            _ => panic!("no webhook: {:?}", host.call("status.snapshot", json!({}))),
        }
    };
    stream.set_nonblocking(false).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut header = Vec::new();
    while !header.ends_with(b"\r\n\r\n") {
        let mut b = [0];
        stream.read_exact(&mut b).unwrap();
        header.push(b[0]);
        assert!(header.len() < 16384);
    }
    assert!(header.starts_with(b"POST /capture HTTP/1.1"));
    let length = String::from_utf8(header)
        .unwrap()
        .lines()
        .find_map(|s| {
            s.to_ascii_lowercase()
                .strip_prefix("content-length: ")?
                .parse::<usize>()
                .ok()
        })
        .unwrap();
    let mut body = vec![0; length];
    stream.read_exact(&mut body).unwrap();
    let payload: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(payload["name"], "currency");
    assert_eq!(payload["context"]["zone"], "The Coast");
    stream
        .write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
        .unwrap();
    let snapshot = host.until("status.snapshot", |v| {
        v["targets"][0]["health"]["state"] == "Healthy"
            && v["runTraces"].as_array().is_some_and(|r| !r.is_empty())
    });
    assert_eq!(snapshot["lastOrigin"], "high");
    host.until("core.stop", |v| v["stopped"] == true);
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn native_notification_routes_accept_only_typed_host_reports() {
    let mut host = Host::new();
    host.init();
    host.load(config());
    host.call("targets.start", json!({}));
    let refused = host.rpc(
        "notifications.report",
        json!({
            "kind":"untrusted.host.text","active":true
        }),
    );
    assert_eq!(refused["error"]["data"]["code"], "rpc.invalid_params");
    host.call(
        "notifications.report",
        json!({"kind":"webviewUnavailable","active":true}),
    );
    host.call(
        "notifications.report",
        json!({"kind":"webviewUnavailable","active":true}),
    );
    let warning = host.call("notifications.poll", json!({"allowModal":true}));
    assert_eq!(warning["tray"]["count"], 1);
    assert_eq!(warning["tray"]["severity"], "Warning");
    assert_eq!(warning["critical"], json!([]));
    assert_eq!(warning["eventLog"], json!([]));
    let snapshot = host.call("status.snapshot", json!({}));
    assert_eq!(snapshot["problems"][0]["code"], "host.webview_unavailable");
    assert_eq!(snapshot["problems"][0]["occurrences"], 1);
    host.call(
        "notifications.report",
        json!({"kind":"webviewUnavailable","active":false}),
    );
    assert_eq!(
        host.call("notifications.poll", json!({"allowModal":true}))["tray"]["count"],
        0
    );
}
