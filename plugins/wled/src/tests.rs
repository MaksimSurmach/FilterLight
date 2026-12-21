use super::*;
use fl_domain::ids::{ExecutionId, IntentId, ResourceKey, RunId};
use fl_testkit::{FakeCancellation, VirtualClock};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
};

fn state() -> Value {
    json!({"info":{"brand":"WLED","fxcount":100,"live":false,"leds":{"lc":1}},
        "state":{"on":false,"bri":80,"pl":-1,"ps":-1,"nl":{"on":false},"seg":[{"id":0,"on":true,"frz":false,"sx":88,"len":30,"col":[[1,2,3,4],[5,6,7,8]],"fx":42}],"rb":true}})
}

#[test]
fn rejects_unsafe_destinations_and_ambiguous_controller_states() {
    for ip in [
        "localhost",
        "::1",
        "127.0.0.1",
        "169.254.169.254",
        "8.8.8.8",
        "192.168.3.2:81",
        "192.168.3.2/path",
        "10.0.0.2",
    ] {
        let ctx = ValidateContext {
            config: json!({"address":ip}).to_string().into(),
            references: BTreeMap::new(),
        };
        assert_eq!(endpoint(&ctx).is_ok(), ip == "10.0.0.2");
    }
    for (path, v) in [
        ("/info/brand", json!("Other")),
        ("/info/live", json!(true)),
        ("/state/pl", json!(0)),
        ("/state/ps", json!(8)),
        ("/state/nl/on", json!(true)),
        ("/state/seg/0/frz", json!(true)),
        ("/state/seg/0/col/0", json!([999, 0, 0])),
        ("/info/leds/lc", json!(2)),
    ] {
        let mut s = state();
        *s.pointer_mut(path).unwrap() = v;
        assert_eq!(effect::snapshot(&s), Err(UNSUPPORTED));
    }
}

#[test]
fn active_preset_blocks_effect_but_not_target_health() {
    let mut device = state();
    device["state"]["ps"] = json!(7);
    let known = Wled::verify_controller(device.clone()).unwrap();
    assert_eq!(effect::snapshot(&known), Err(UNSUPPORTED));
    device["info"]["brand"] = json!("Other");
    assert_eq!(Wled::verify_controller(device), Err(UNSUPPORTED));
}

#[tokio::test]
async fn chase_restores_speed_and_background_on_cancellation() {
    let (done, writes) = scenario(
        json!({"preset":"chase","speed":174,"rgb":[0,128,255],"brightness":80,"flashMs":500}),
        Some(1),
        None,
    )
    .await;
    assert!(matches!(done, ExecutionCompletion::Cancelled { .. }));
    assert_eq!(writes.len(), 2);
    assert_eq!(
        writes[0]["seg"][0],
        json!({"id":0,"fx":28,"sx":174,"col":[[0,128,255],[0,0,0]]})
    );
    assert_eq!(
        writes[1]["seg"][0],
        json!({"id":0,"fx":42,"sx":88,"col":[[1,2,3,4],[5,6,7,8]]})
    );
}
fn flash() -> Value {
    json!({"flashMs":250,"repeatCount":2,"rgb":[0,128,255],"brightness":100})
}

#[test]
fn duration_respects_repeats_and_breathe_fades() {
    let mut p = flash();
    assert_eq!(effect_duration("led_flash", &p), Duration::from_millis(750));
    p["preset"] = json!("breathe");
    assert_eq!(effect_duration("led_flash", &p), Duration::from_secs(1));
    for n in [0, 6] {
        p["repeatCount"] = json!(n);
        assert_eq!(effect_duration("led_flash", &p), Duration::ZERO)
    }
}

async fn scenario(
    params: Value,
    cancel_at: Option<usize>,
    fail_at: Option<usize>,
) -> (ExecutionCompletion, Vec<Value>) {
    let socket = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let plugin = Wled::new(Arc::new(VirtualClock::new(std::time::UNIX_EPOCH))).unwrap();
    let target = TargetHandle {
        id: TargetId("fixture".into()),
        generation: Generation(1),
    };
    plugin.targets.lock().unwrap().insert(
        key(&target),
        format!("http://{}/json", socket.local_addr().unwrap()),
    );
    let cancellation = Arc::new(FakeCancellation::default());
    let exec = Execution {
        id: ExecutionId(1),
        deadline: MonoTime(Duration::from_secs(10)),
        cancellation: cancellation.clone(),
        intent: Intent {
            id: IntentId(1),
            run: RunId(1),
            seq: 1,
            session: None,
            target,
            resource: ResourceKey("strip".into()),
            action: ActionId("led_flash".into()),
            params: params.to_string().into(),
            priority: 1,
            start_deadline: MonoTime(Duration::from_secs(1)),
            duration: effect_duration("led_flash", &params),
        },
    };
    let mut writes = Vec::new();
    let mut task = tokio::spawn(plugin.execute(exec));
    loop {
        let stream = tokio::select! {
            done=&mut task=>return(done.unwrap(),writes),
            accepted=socket.accept()=>accepted.unwrap().0
        };
        // Poll the client while serving each request on the loopback connection.
        let mut io = BufReader::new(stream);
        let mut line = String::new();
        io.read_line(&mut line).await.unwrap();
        let get = line.starts_with("GET /json/si ");
        assert!(get || line.starts_with("POST /json/state "));
        let mut length = 0;
        loop {
            line.clear();
            assert!(io.read_line(&mut line).await.unwrap() > 0);
            if line == "\r\n" {
                break;
            }
            if let Some(size) = line.to_lowercase().strip_prefix("content-length: ") {
                length = size.trim().parse::<usize>().unwrap()
            }
        }
        let response = if get {
            assert!(writes.is_empty());
            state()
        } else {
            let mut body = vec![0; length];
            io.read_exact(&mut body).await.unwrap();
            writes.push(serde_json::from_slice::<Value>(&body).unwrap());
            if cancel_at == Some(writes.len()) {
                cancellation.cancel()
            }
            json!({"success":fail_at!=Some(writes.len())})
        }
        .to_string();
        io.write_all(
            format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                response.len(),
                response
            )
            .as_bytes(),
        )
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn restores_one_snapshot_after_repeats_failure_or_cancellation() {
    for (cancel, fail, len) in [
        (None, None, 4),
        (Some(1), None, 2),
        (None, Some(1), 2),
        (None, Some(4), 4),
    ] {
        let (done, writes) = scenario(flash(), cancel, fail).await;
        assert_eq!(writes.len(), len);
        assert!(writes.iter().all(|w| w["udpn"]["nn"] == true));
        assert_eq!(writes[0]["seg"][0]["col"], json!([[0, 128, 255]]));
        assert_eq!(
            writes.last(),
            Some(
                &json!({"on":false,"bri":80,"tt":0,"udpn":{"nn":true},"seg":[{"id":0,"fx":42,"col":[[1,2,3,4]]}]})
            )
        );
        match done {
            ExecutionCompletion::Cancelled { .. } => assert!(cancel.is_some()),
            ExecutionCompletion::Finished(r) => assert_eq!(
                r.outcome,
                match fail {
                    Some(4) => ExecutionOutcome::Failed(RESTORE_FAILED),
                    Some(_) => ExecutionOutcome::Failed(UNAVAILABLE),
                    None => ExecutionOutcome::Success,
                }
            ),
        }
    }
}

#[tokio::test]
async fn toggle_can_leave_the_device_on_without_editing_colors() {
    let (_, writes) = scenario(
        json!({"preset":"toggle","restore":false,"flashMs":250}),
        None,
        None,
    )
    .await;
    assert_eq!(writes, [json!({"on":true,"tt":0,"udpn":{"nn":true}})]);
}
#[test]
fn discovery_checks_restore_and_chase_separately_and_exposes_only_capabilities() {
    let mut device = state();
    device["info"]["name"] = json!("private");
    assert_eq!(
        effect::capabilities(&device).unwrap(),
        json!({
            "entities": [], "truncated":false,
            "wled":{"segments":1,"restore":true,"chase":true}
        })
    );
    device["state"]["seg"][0]["len"] = json!(2);
    assert_eq!(
        effect::capabilities(&device).unwrap()["wled"],
        json!({"segments":1,"restore":true,"chase":false})
    );
    device["state"]["seg"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":1}));
    assert_eq!(
        effect::capabilities(&device).unwrap()["wled"],
        json!({"segments":2,"restore":false,"chase":false})
    );
}
