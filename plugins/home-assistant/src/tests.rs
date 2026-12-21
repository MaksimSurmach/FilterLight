use super::*;
use fl_domain::{
    action::Intent,
    ids::{ExecutionId, IntentId, ResourceKey, RunId, SecretRef},
};
use fl_testkit::{FakeCancellation, VirtualClock};
use serde_json::{Value, json};
use std::{collections::VecDeque, time::UNIX_EPOCH};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

mod inventory;
mod led;

const FIXTURE_TOKEN: &[u8] = b"synthetic-ha-fixture-token";
const TOKEN_REF: &str = "secret://targets/ha-fixture/token/v1";
const FIXTURE_URL: &str = "https://ha.example.invalid";
const DEADLINE: MonoTime = MonoTime(Duration::from_secs(3));
const STATUS_BODY: &[u8] = br#"{"message":"API running."}"#;
const FLASH_LIGHT: &[u8] =
    br#"{"entity_id":"light.fixture","state":"off","attributes":{"supported_features":40}}"#;

struct FixtureSecret;

impl SecretPort for FixtureSecret {
    fn read(
        &self,
        reference: SecretRef,
        _deadline: MonoTime,
    ) -> PluginFuture<Result<SecretLease, HostFault>> {
        Box::pin(async move {
            if reference.as_str() == TOKEN_REF {
                Ok(lease())
            } else {
                Err(HostFault::Missing)
            }
        })
    }
}

fn lease() -> SecretLease {
    SecretLease::new(FIXTURE_TOKEN.into())
}

struct ManualClock(Mutex<VirtualClock>);

impl ManualClock {
    fn new() -> Arc<Self> {
        Arc::new(Self(Mutex::new(VirtualClock::new(UNIX_EPOCH))))
    }

    fn advance(&self, seconds: u64) {
        self.0
            .lock()
            .unwrap()
            .advance(Duration::from_secs(seconds))
            .unwrap();
    }
}

impl Clock for ManualClock {
    fn now(&self) -> MonoTime {
        self.0.lock().unwrap().now()
    }
    fn utc_now(&self) -> SystemTime {
        self.0.lock().unwrap().utc_now()
    }
}

fn settings(url: &str) -> ValidateContext {
    ValidateContext {
        config: json!({"url":url}).to_string().into(),
        references: BTreeMap::from([("token".into(), SecretRef::parse(TOKEN_REF).unwrap())]),
    }
}

fn handle(generation: u64) -> TargetHandle {
    TargetHandle {
        id: TargetId("ha-fixture".into()),
        generation: Generation(generation),
    }
}

async fn setup(plugin: &dyn ActionPlugin, url: &str, generation: u64) -> TargetHandle {
    plugin
        .setup(SetupContext {
            target: handle(generation),
            settings: settings(url),
            secrets: BTreeMap::from([("token".into(), lease())]),
            deadline: DEADLINE,
        })
        .await
        .unwrap()
}

fn execution(target: &TargetHandle, action: &str, parameters: Value) -> Execution {
    Execution {
        id: ExecutionId(1),
        deadline: DEADLINE,
        cancellation: Arc::new(FakeCancellation::default()),
        intent: Intent {
            id: IntentId(1),
            run: RunId(1),
            seq: 1,
            session: None,
            target: target.clone(),
            resource: ResourceKey("fixture-lamp".into()),
            action: ActionId(action.into()),
            params: parameters.to_string().into(),
            priority: 1,
            start_deadline: DEADLINE,
            duration: Duration::ZERO,
        },
    }
}

fn fire(target: &TargetHandle) -> Execution {
    execution(target, FIRE_EVENT, json!({"event":"fixture_drop"}))
}

fn flash(target: &TargetHandle) -> Execution {
    execution(target, MIBOXER_FLASH, json!({"entityId":"light.fixture"}))
}

fn invalid_flash_params() -> Vec<Value> {
    vec![
        json!({}),
        json!({"entityId":null}),
        json!({"entityId":"all"}),
        json!({"entityId":"light.all"}),
        json!({"entityId":"light.*"}),
        json!({"entityId":"light.fixture,light.other"}),
        json!({"entityId":"group.fixture"}),
        json!({"entityId":"light.fixture\n"}),
        json!({"entityId":["light.fixture","light.other"]}),
        json!({"entityId":"light.fixture","flash":"long"}),
    ]
}

fn invalid_scene_params() -> Vec<Value> {
    vec![
        json!({}),
        json!({"entityId":null}),
        json!({"entityId":"all"}),
        json!({"entityId":"scene.all"}),
        json!({"entityId":"scene.*"}),
        json!({"entityId":"scene.flash,scene.other"}),
        json!({"entityId":"light.fixture"}),
        json!({"entityId":"scene.flash\n"}),
        json!({"entityId":["scene.flash","scene.other"]}),
        json!({"entityId":"scene.flash","data":{"entity_id":"scene.other"}}),
    ]
}

fn finished(result: ExecutionCompletion) -> ActionResult {
    let ExecutionCompletion::Finished(result) = result else {
        panic!("expected action completion")
    };
    result
}

fn probe(target: &TargetHandle, clock: &dyn Clock) -> Probe {
    Probe {
        target: target.clone(),
        deadline: clock.now().after(Duration::from_secs(3)),
    }
}

#[derive(Default)]
struct RecordingTransport {
    requests: Arc<Mutex<Vec<(HaMethod, String)>>>,
    replies: Mutex<VecDeque<Result<HaResponse, HaTransportFault>>>,
}

impl RecordingTransport {
    fn with_replies(
        replies: impl IntoIterator<Item = Result<HaResponse, HaTransportFault>>,
    ) -> Self {
        Self {
            replies: Mutex::new(replies.into_iter().collect()),
            ..Self::default()
        }
    }
}

impl HaTransport for RecordingTransport {
    fn send(&self, request: HaRequest) -> PluginFuture<Result<HaResponse, HaTransportFault>> {
        assert!(request.token() == FIXTURE_TOKEN);
        self.requests
            .lock()
            .unwrap()
            .push((request.method, request.url().to_owned()));
        let reply = self
            .replies
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected HTTP request");
        Box::pin(async move { reply })
    }
}

fn status_response(status: u16) -> Result<HaResponse, HaTransportFault> {
    Ok(HaResponse {
        status,
        retry_after: None,
        evidence: STATUS_BODY.to_vec(),
    })
}

fn evidence_response(evidence: &[u8]) -> Result<HaResponse, HaTransportFault> {
    Ok(HaResponse {
        status: 200,
        retry_after: None,
        evidence: evidence.to_vec(),
    })
}

struct Captured {
    line: String,
    body: Vec<u8>,
    authorized: bool,
    json: bool,
}

async fn capture(stream: &mut TcpStream) -> Captured {
    let mut buffer = Vec::new();
    let mut chunk = [0; 1024];
    let header_end = loop {
        let read = stream.read(&mut chunk).await.unwrap();
        assert!(read > 0);
        buffer.extend_from_slice(&chunk[..read]);
        assert!(buffer.len() <= 65536);
        if let Some(position) = buffer.windows(4).position(|part| part == b"\r\n\r\n") {
            break position + 4;
        }
    };
    let head = std::str::from_utf8(&buffer[..header_end]).unwrap();
    let mut lines = head.lines();
    let line = lines.next().unwrap().to_owned();
    let headers: BTreeMap<_, _> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.to_ascii_lowercase(), value.trim()))
        .collect();
    let authorized = headers
        .get("authorization")
        .and_then(|value| value.strip_prefix("Bearer "))
        .is_some_and(|value| value.as_bytes() == FIXTURE_TOKEN);
    let json = headers.get("content-type") == Some(&"application/json");
    let bytes = headers
        .get("content-length")
        .map_or(0, |value| value.parse::<usize>().unwrap());
    assert!(bytes <= 65536);
    let mut body = buffer.split_off(header_end);
    while body.len() < bytes {
        let read = stream.read(&mut chunk).await.unwrap();
        assert!(read > 0);
        body.extend_from_slice(&chunk[..read]);
    }
    Captured {
        line,
        body,
        authorized,
        json,
    }
}

async fn accept_ok(listener: &TcpListener) -> Captured {
    accept_ok_with(listener, STATUS_BODY).await
}

async fn accept_ok_with(listener: &TcpListener, get_response: &[u8]) -> Captured {
    let (mut socket, _) = listener.accept().await.unwrap();
    let captured = capture(&mut socket).await;
    let response: &[u8] = if captured.line.starts_with("GET ") {
        get_response
    } else {
        b""
    };
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        response.len()
    );
    socket.write_all(head.as_bytes()).await.unwrap();
    socket.write_all(response).await.unwrap();
    captured
}

#[tokio::test]
async fn miboxer_flash_sends_one_short_flash_after_targeted_preflight() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/proxy/ha/", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        accept_ok(&listener).await;
        let state = accept_ok_with(&listener, FLASH_LIGHT).await;
        let action = accept_ok(&listener).await;
        (state, action)
    });
    let plugin = HomeAssistantPlugin::new(
        ReqwestHaTransport::new(Duration::from_secs(1)).unwrap(),
        Arc::new(FixtureSecret),
        ManualClock::new(),
    );
    let target = setup(&plugin, &url, 1).await;
    let result = finished(plugin.execute(flash(&target)).await);
    assert_eq!(result.outcome, ExecutionOutcome::Success);
    assert_eq!(result.delivery, Delivery::Accepted);
    let (state, action) = server.await.unwrap();
    assert_eq!(
        state.line,
        "GET /proxy/ha/api/states/light.fixture HTTP/1.1"
    );
    assert!(state.authorized && state.body.is_empty());
    assert_eq!(
        action.line,
        "POST /proxy/ha/api/services/light/turn_on HTTP/1.1"
    );
    assert!(action.authorized && action.json);
    assert_eq!(
        serde_json::from_slice::<Value>(&action.body).unwrap(),
        json!({"entity_id":"light.fixture","flash":"short"})
    );
}

#[tokio::test]
async fn miboxer_flash_does_not_dispatch_without_available_single_light() {
    for (response, fault) in [
        (status_response(404), FLASH_UNSUPPORTED),
        (status_response(200), BAD_EVIDENCE),
        (
            evidence_response(br#"{"entity_id":"light.other","state":"on","attributes":{"supported_features":8}}"#),
            FLASH_UNSUPPORTED,
        ),
        (
            evidence_response(br#"{"entity_id":"light.fixture","state":"unavailable","attributes":{"supported_features":8}}"#),
            LIGHT_UNAVAILABLE,
        ),
        (
            evidence_response(br#"{"entity_id":"light.fixture","state":"unknown","attributes":{"supported_features":8}}"#),
            LIGHT_UNAVAILABLE,
        ),
        (
            evidence_response(br#"{"entity_id":"light.fixture","state":"on","attributes":{"supported_features":32}}"#),
            FLASH_UNSUPPORTED,
        ),
        (
            evidence_response(br#"{"entity_id":"light.fixture","state":"on","attributes":{}}"#),
            FLASH_UNSUPPORTED,
        ),
        (
            evidence_response(br#"{"entity_id":"light.fixture","state":"on","attributes":{"supported_features":8,"entity_id":["light.other"]}}"#),
            FLASH_UNSUPPORTED,
        ),
    ] {
        let transport = RecordingTransport::with_replies([status_response(200), response]);
        let requests = transport.requests.clone();
        let plugin = HomeAssistantPlugin::new(transport, Arc::new(FixtureSecret), ManualClock::new());
        let target = setup(&plugin, FIXTURE_URL, 1).await;
        let result = finished(plugin.execute(flash(&target)).await);
        assert_eq!(result.outcome, ExecutionOutcome::Failed(fault));
        assert_eq!(result.delivery, Delivery::NotSent);
        assert_eq!(
            *requests.lock().unwrap(),
            [
                (HaMethod::Get, format!("{FIXTURE_URL}/api/")),
                (HaMethod::Get, format!("{FIXTURE_URL}/api/states/light.fixture")),
            ]
        );
    }
}

#[tokio::test]
async fn miboxer_flash_preflight_preserves_authentication_block() {
    let transport = RecordingTransport::with_replies([status_response(200), status_response(401)]);
    let requests = transport.requests.clone();
    let plugin = HomeAssistantPlugin::new(transport, Arc::new(FixtureSecret), ManualClock::new());
    let target = setup(&plugin, FIXTURE_URL, 1).await;
    for action in [flash(&target), fire(&target)] {
        let result = finished(plugin.execute(action).await);
        assert_eq!(result.outcome, ExecutionOutcome::Failed(AUTH_FAILED));
        assert_eq!(result.delivery, Delivery::NotSent);
    }
    assert_eq!(requests.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn miboxer_flash_preflight_does_not_extend_original_deadline() {
    struct SlowState(Arc<ManualClock>);

    impl HaTransport for SlowState {
        fn send(&self, request: HaRequest) -> PluginFuture<Result<HaResponse, HaTransportFault>> {
            assert_eq!(request.method, HaMethod::Get);
            let response = match request.url().rsplit('/').next() {
                Some("") => status_response(200),
                Some("light.fixture") => {
                    self.0.advance(3);
                    evidence_response(FLASH_LIGHT)
                }
                _ => panic!("unexpected preflight request"),
            };
            Box::pin(async move { response })
        }
    }

    let clock = ManualClock::new();
    let plugin = HomeAssistantPlugin::new(SlowState(clock.clone()), Arc::new(FixtureSecret), clock);
    let target = setup(&plugin, FIXTURE_URL, 1).await;
    let result = finished(plugin.execute(flash(&target)).await);
    assert_eq!(result.outcome, ExecutionOutcome::Failed(TIMED_OUT));
    assert_eq!(result.delivery, Delivery::NotSent);
}

#[tokio::test]
async fn miboxer_flash_preserves_service_rejection() {
    let transport = RecordingTransport::with_replies([
        status_response(200),
        evidence_response(FLASH_LIGHT),
        status_response(404),
        evidence_response(b"[]"),
    ]);
    let requests = transport.requests.clone();
    let plugin = HomeAssistantPlugin::new(transport, Arc::new(FixtureSecret), ManualClock::new());
    let target = setup(&plugin, FIXTURE_URL, 1).await;
    let result = finished(plugin.execute(flash(&target)).await);
    assert_eq!(result.outcome, ExecutionOutcome::Failed(CAPABILITY_MISSING));
    assert_eq!(result.delivery, Delivery::Unknown);
    assert_eq!(
        &requests.lock().unwrap()[2..],
        [
            (
                HaMethod::Post,
                format!("{FIXTURE_URL}/api/services/light/turn_on")
            ),
            (HaMethod::Get, format!("{FIXTURE_URL}/api/services")),
        ]
    );
}

#[tokio::test]
async fn miboxer_flash_rejects_broadcast_and_overrides_before_network_io() {
    let transport = RecordingTransport::with_replies([status_response(200)]);
    let requests = transport.requests.clone();
    let plugin = HomeAssistantPlugin::new(transport, Arc::new(FixtureSecret), ManualClock::new());
    let target = setup(&plugin, FIXTURE_URL, 1).await;
    for params in invalid_flash_params() {
        let result = finished(
            plugin
                .execute(execution(&target, MIBOXER_FLASH, params))
                .await,
        );
        assert_eq!(
            result.outcome,
            ExecutionOutcome::Failed(INVALID_CONFIGURATION)
        );
        assert_eq!(result.delivery, Delivery::NotSent);
    }
    assert_eq!(requests.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn discovered_automations_post_one_entity_without_preflight() {
    for (domain, action_id, params) in [
        (
            "scene",
            MIBOXER_SCENE,
            json!({"entityId":"scene.desk_strip_flash"}),
        ),
        (
            "script",
            CALL_SERVICE,
            json!({"domain":"script","service":"turn_on","entityId":"script.desk_strip_flash"}),
        ),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/proxy/ha/", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            accept_ok(&listener).await;
            accept_ok(&listener).await
        });
        let plugin = HomeAssistantPlugin::new(
            ReqwestHaTransport::new(Duration::from_secs(1)).unwrap(),
            Arc::new(FixtureSecret),
            ManualClock::new(),
        );
        let target = setup(&plugin, &url, 1).await;
        let result = finished(plugin.execute(execution(&target, action_id, params)).await);
        assert_eq!(result.outcome, ExecutionOutcome::Success);
        assert_eq!(result.delivery, Delivery::Accepted);
        let action = server.await.unwrap();
        assert_eq!(
            action.line,
            format!("POST /proxy/ha/api/services/{domain}/turn_on HTTP/1.1")
        );
        assert!(action.authorized && action.json);
        assert_eq!(
            serde_json::from_slice::<Value>(&action.body).unwrap(),
            json!({"entity_id":format!("{domain}.desk_strip_flash")})
        );
    }
}

#[tokio::test]
async fn miboxer_scene_rejects_broadcast_and_overrides_before_network_io() {
    let transport = RecordingTransport::with_replies([status_response(200)]);
    let requests = transport.requests.clone();
    let plugin = HomeAssistantPlugin::new(transport, Arc::new(FixtureSecret), ManualClock::new());
    let target = setup(&plugin, FIXTURE_URL, 1).await;
    for params in invalid_scene_params() {
        let result = finished(
            plugin
                .execute(execution(&target, MIBOXER_SCENE, params))
                .await,
        );
        assert_eq!(
            result.outcome,
            ExecutionOutcome::Failed(INVALID_CONFIGURATION)
        );
        assert_eq!(result.delivery, Delivery::NotSent);
    }
    assert_eq!(requests.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn validate_uses_authenticated_get() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/proxy/ha/", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { accept_ok(&listener).await });
    let plugin = HomeAssistantPlugin::new(
        ReqwestHaTransport::new(Duration::from_secs(1)).unwrap(),
        Arc::new(FixtureSecret),
        ManualClock::new(),
    );
    assert_eq!(
        plugin.validate_connection(settings(&url), DEADLINE).await,
        Ok(())
    );
    let request = server.await.unwrap();
    assert_eq!(request.line, "GET /proxy/ha/api/ HTTP/1.1");
    assert!(request.authorized);
    assert!(request.body.is_empty());
}

#[tokio::test]
async fn service_and_event_payloads_match_contract() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let setup = accept_ok(&listener).await;
        let event = accept_ok(&listener).await;
        let service = accept_ok(&listener).await;
        (setup, event, service)
    });
    let plugin = HomeAssistantPlugin::new(
        ReqwestHaTransport::new(Duration::from_secs(1)).unwrap(),
        Arc::new(FixtureSecret),
        ManualClock::new(),
    );
    let target = setup(&plugin, &url, 1).await;
    let name = "Fixture \"drop\"\nΩ";
    let event = execution(
        &target,
        FIRE_EVENT,
        json!({"event":"fixture_drop", "data":{"name":name,"count":2}}),
    );
    let service = execution(
        &target,
        CALL_SERVICE,
        json!({"domain":"light", "service":"turn_on", "entityId":"light.fixture", "data":{"brightness":128}}),
    );
    for action in [event, service] {
        let result = finished(plugin.execute(action).await);
        assert_eq!(result.outcome, ExecutionOutcome::Success);
        assert_eq!(result.delivery, Delivery::Accepted);
    }
    let (setup, event, service) = server.await.unwrap();
    assert_eq!(setup.line, "GET /api/ HTTP/1.1");
    assert_eq!(event.line, "POST /api/events/fixture_drop HTTP/1.1");
    assert_eq!(service.line, "POST /api/services/light/turn_on HTTP/1.1");
    assert!(setup.authorized && event.authorized && service.authorized);
    assert!(event.json && service.json);
    assert_eq!(
        serde_json::from_slice::<Value>(&event.body).unwrap(),
        json!({"name":name,"count":2})
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&service.body).unwrap(),
        json!({"entity_id":"light.fixture","brightness":128})
    );
}

#[tokio::test]
async fn unauthorized_blocks_target() {
    let transport = RecordingTransport::with_replies([
        status_response(200),
        status_response(401),
        status_response(200),
        status_response(200),
    ]);
    let requests = transport.requests.clone();
    let clock = ManualClock::new();
    let plugin = HomeAssistantPlugin::new(transport, Arc::new(FixtureSecret), clock.clone());
    let target = setup(&plugin, FIXTURE_URL, 1).await;
    assert_eq!(
        finished(plugin.execute(fire(&target)).await).outcome,
        ExecutionOutcome::Failed(AUTH_FAILED)
    );
    assert_eq!(
        plugin.probe(probe(&target, &*clock)).await,
        Err(AUTH_FAILED)
    );
    let suppressed = finished(plugin.execute(fire(&target)).await);
    assert_eq!(suppressed.outcome, ExecutionOutcome::Failed(AUTH_FAILED));
    assert_eq!(suppressed.delivery, Delivery::NotSent);
    assert_eq!(requests.lock().unwrap().len(), 2);
    plugin.teardown(target.clone()).await.unwrap();
    let updated = setup(&plugin, FIXTURE_URL, 2).await;
    assert_eq!(plugin.probe(probe(&updated, &*clock)).await, Ok(()));
    assert_eq!(
        plugin.probe(probe(&target, &*clock)).await,
        Err(UNAVAILABLE)
    );
}

#[tokio::test]
async fn retry_after_controls_recovery() {
    for header in [
        "15".to_owned(),
        httpdate::fmt_http_date(UNIX_EPOCH + Duration::from_secs(15)),
    ] {
        let limited = Ok(HaResponse {
            status: 429,
            retry_after: Some(header),
            evidence: Vec::new(),
        });
        let transport =
            RecordingTransport::with_replies([status_response(200), limited, status_response(200)]);
        let requests = transport.requests.clone();
        let clock = ManualClock::new();
        let plugin = HomeAssistantPlugin::new(transport, Arc::new(FixtureSecret), clock.clone());
        let target = setup(&plugin, FIXTURE_URL, 1).await;
        assert_eq!(
            finished(plugin.execute(fire(&target)).await).outcome,
            ExecutionOutcome::Failed(RATE_LIMITED)
        );
        clock.advance(14);
        assert_eq!(
            plugin.probe(probe(&target, &*clock)).await,
            Err(RATE_LIMITED)
        );
        assert_eq!(requests.lock().unwrap().len(), 2);
        clock.advance(1);
        assert_eq!(plugin.probe(probe(&target, &*clock)).await, Ok(()));
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 3);
        assert_eq!(requests[2].0, HaMethod::Get);
    }
}

#[tokio::test]
async fn lost_response_is_not_replayed() {
    let transport =
        RecordingTransport::with_replies([status_response(200), Err(HaTransportFault::Timeout)]);
    let requests = transport.requests.clone();
    let plugin = HomeAssistantPlugin::new(transport, Arc::new(FixtureSecret), ManualClock::new());
    let target = setup(&plugin, FIXTURE_URL, 1).await;
    let completion = finished(plugin.execute(fire(&target)).await);
    assert_eq!(completion.outcome, ExecutionOutcome::Failed(TIMED_OUT));
    assert_eq!(completion.delivery, Delivery::Unknown);
    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1].0, HaMethod::Post);
}

#[tokio::test]
async fn transport_does_not_repeat_a_post_after_the_peer_closes() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        accept_ok(&listener).await;
        let (mut socket, _) = listener.accept().await.unwrap();
        let captured = capture(&mut socket).await;
        assert_eq!(captured.line, "POST /api/events/fixture_drop HTTP/1.1");
        assert!(captured.authorized);
        drop(socket);
        listener
    });
    let plugin = HomeAssistantPlugin::new(
        ReqwestHaTransport::new(Duration::from_secs(1)).unwrap(),
        Arc::new(FixtureSecret),
        ManualClock::new(),
    );
    let target = setup(&plugin, &url, 1).await;
    let result = finished(plugin.execute(fire(&target)).await);
    assert_eq!(result.outcome, ExecutionOutcome::Failed(UNAVAILABLE));
    assert_eq!(result.delivery, Delivery::Unknown);
    let listener = server.await.unwrap();
    tokio::select! {
        biased;
        _ = listener.accept() => panic!("a POST was repeated"),
        () = std::future::ready(()) => {},
    }
}

#[tokio::test]
async fn unsupported_flash_is_not_advertised() {
    let transport = RecordingTransport::with_replies([
        status_response(200),
        evidence_response(include_bytes!("../fixtures/services.json")),
        evidence_response(include_bytes!("../fixtures/states.json")),
    ]);
    let requests = transport.requests.clone();
    let clock = ManualClock::new();
    let plugin = HomeAssistantPlugin::new(transport, Arc::new(FixtureSecret), clock.clone());
    let target = setup(&plugin, FIXTURE_URL, 1).await;
    let snapshot = plugin
        .discover_capabilities(probe(&target, &*clock))
        .await
        .unwrap();
    assert_eq!(snapshot.revision, Revision(1));
    assert_eq!(
        snapshot.valid_until,
        Some(MonoTime(Duration::from_secs(60)))
    );
    assert_eq!(snapshot.entities.len(), 3);
    let constraint = |id: &str| {
        let bound = snapshot
            .actions
            .iter()
            .find(|action| action.entity.as_ref().is_some_and(|entity| entity.0 == id))
            .unwrap();
        assert_eq!(bound.action.0, CALL_SERVICE);
        assert_eq!(
            bound.evidence,
            fl_domain::action::CapabilityEvidence::Observed
        );
        serde_json::from_str::<Value>(&bound.constraints.0).unwrap()
    };
    let path = "/properties/data/properties/flash";
    assert_eq!(
        constraint("light.plain").pointer(path),
        Some(&Value::Bool(false))
    );
    assert_eq!(
        constraint("light.unknown").pointer(path),
        Some(&Value::Bool(false))
    );
    assert_eq!(
        constraint("light.flash_fixture").pointer(path),
        Some(&json!({"enum":["short","long"]}))
    );
    assert_eq!(
        *requests.lock().unwrap(),
        vec![
            (HaMethod::Get, format!("{FIXTURE_URL}/api/")),
            (HaMethod::Get, format!("{FIXTURE_URL}/api/services")),
            (HaMethod::Get, format!("{FIXTURE_URL}/api/states")),
        ]
    );
}

#[tokio::test]
async fn invalid_settings_actions_and_missing_secrets_fail_before_dispatch() {
    let transport = RecordingTransport::with_replies([status_response(200)]);
    let requests = transport.requests.clone();
    let plugin = HomeAssistantPlugin::new(transport, Arc::new(FixtureSecret), ManualClock::new());
    for url in [
        "http://user:fixture@ha.example.invalid",
        "https://ha.example.invalid/?marker=redacted",
        "file:///ha",
    ] {
        assert_eq!(
            plugin.validate_connection(settings(url), DEADLINE).await,
            Err(INVALID_CONFIGURATION)
        );
    }
    let mut absent_reference = settings(FIXTURE_URL);
    absent_reference.references.clear();
    assert_eq!(
        plugin.validate_connection(absent_reference, DEADLINE).await,
        Err(INVALID_CONFIGURATION)
    );
    let mut missing_secret = settings(FIXTURE_URL);
    missing_secret.references.insert(
        "token".into(),
        SecretRef::parse("secret://targets/ha-fixture/missing").unwrap(),
    );
    assert_eq!(
        plugin.validate_connection(missing_secret, DEADLINE).await,
        Err(AUTH_FAILED)
    );
    assert!(requests.lock().unwrap().is_empty());
    let target = setup(&plugin, FIXTURE_URL, 1).await;
    for operation in [
        execution(&target, FIRE_EVENT, json!({"event":"../services"})),
        execution(
            &target,
            CALL_SERVICE,
            json!({"domain":"light","service":"turn_on","entityId":"light.fixture","data":{"entity_id":"light.other"}}),
        ),
        execution(
            &target,
            CALL_SERVICE,
            json!({"domain":"light","service":"turn_on","entityId":null}),
        ),
    ] {
        let result = finished(plugin.execute(operation).await);
        assert_eq!(
            result.outcome,
            ExecutionOutcome::Failed(INVALID_CONFIGURATION)
        );
        assert_eq!(result.delivery, Delivery::NotSent);
    }
    assert_eq!(requests.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn redirect_never_forwards_authentication() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let redirect = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let redirect_to = format!("http://{}/redirected", redirect.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        assert!(capture(&mut socket).await.authorized);
        let reply = format!(
            "HTTP/1.1 307 Temporary Redirect\r\nLocation: {redirect_to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
        socket.write_all(reply.as_bytes()).await.unwrap();
    });
    let plugin = HomeAssistantPlugin::new(
        ReqwestHaTransport::new(Duration::from_secs(1)).unwrap(),
        Arc::new(FixtureSecret),
        ManualClock::new(),
    );
    assert_eq!(
        plugin.validate_connection(settings(&url), DEADLINE).await,
        Err(UNAVAILABLE)
    );
    server.await.unwrap();
    tokio::select! {
        biased;
        _ = redirect.accept() => panic!("a redirect was followed"),
        () = std::future::ready(()) => {},
    }
}

#[tokio::test]
async fn service_absence_and_server_failure_report_distinct_faults() {
    let transport = RecordingTransport::with_replies([
        status_response(200),
        status_response(400),
        evidence_response(b"[]"),
        status_response(400),
        evidence_response(include_bytes!("../fixtures/services.json")),
        status_response(503),
    ]);
    let plugin = HomeAssistantPlugin::new(transport, Arc::new(FixtureSecret), ManualClock::new());
    let target = setup(&plugin, FIXTURE_URL, 1).await;
    let service = execution(
        &target,
        CALL_SERVICE,
        json!({"domain":"light","service":"turn_on"}),
    );
    assert_eq!(
        finished(plugin.execute(service).await).outcome,
        ExecutionOutcome::Failed(CAPABILITY_MISSING)
    );
    let service = execution(
        &target,
        CALL_SERVICE,
        json!({"domain":"light","service":"turn_on","data":{"unknown_parameter":true}}),
    );
    assert_eq!(
        finished(plugin.execute(service).await).outcome,
        ExecutionOutcome::Failed(INVALID_CONFIGURATION)
    );
    assert_eq!(
        finished(plugin.execute(fire(&target)).await).outcome,
        ExecutionOutcome::Failed(UNAVAILABLE)
    );
}

#[tokio::test]
async fn successful_non_home_assistant_response_fails_validation() {
    let transport =
        RecordingTransport::with_replies([evidence_response(b"<html>Fixture proxy</html>")]);
    let plugin = HomeAssistantPlugin::new(transport, Arc::new(FixtureSecret), ManualClock::new());
    assert_eq!(
        plugin
            .validate_connection(settings(FIXTURE_URL), DEADLINE)
            .await,
        Err(BAD_EVIDENCE)
    );
}

#[test]
fn registration_and_plugin_schema_match_contract() {
    let (manifest, plugin) = registration(
        Duration::from_secs(1),
        Arc::new(FixtureSecret),
        ManualClock::new(),
    )
    .unwrap();
    assert_eq!(manifest, plugin.manifest());
    let config: Value = serde_json::from_str(&manifest.config_schema.0).unwrap();
    let actions: Vec<_> = manifest
        .actions
        .iter()
        .map(|action| {
            let effect = action.id.0 == crate::led::ACTION;
            assert_eq!(
                action.execution,
                if effect {
                    ExecutionKind::Effect
                } else {
                    ExecutionKind::Instant
                }
            );
            assert_eq!(action.supports_cancel, effect);
            assert!(!action.supports_restore);
            let params: Value = serde_json::from_str(&action.params_schema.0).unwrap();
            json!({"id":action.id.0, "version":action.version, "paramsSchema":params,
               "execution":if effect { "effect" } else { "instant" },
               "supportsCancel":effect, "supportsRestore":false})
        })
        .collect();
    let wire = json!({"id":manifest.id.0,"name":manifest.name,"version":manifest.version,
        "kind":"action","connection":"local_push","configSchema":config,"actions":actions});
    use fl_contracts::SchemaValidator;
    let schema = fl_contracts::ContractValidator::new().unwrap();
    schema
        .validate(
            "https://filterlight.local/schemas/plugins/plugin-manifest.schema.json",
            &wire,
        )
        .unwrap();
    let service = jsonschema::draft7::options()
        .build(&wire["actions"][1]["paramsSchema"])
        .unwrap();
    assert!(
        service.is_valid(&json!({"domain":"light","service":"turn_on","entityId":"light.fixture"}))
    );
    assert!(!service.is_valid(&json!({"domain":"light","service":"turn_on","entityId":"light.fixture","data":{"entity_id":"light.other"}})));
    for (id, entity, invalid_params) in [
        (MIBOXER_FLASH, "light.fixture", invalid_flash_params()),
        (
            MIBOXER_SCENE,
            "scene.desk_strip_flash",
            invalid_scene_params(),
        ),
    ] {
        let action = wire["actions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|action| action["id"] == id)
            .unwrap();
        let schema = jsonschema::draft7::options()
            .build(&action["paramsSchema"])
            .unwrap();
        assert!(schema.is_valid(&json!({"entityId":entity})));
        for params in invalid_params {
            assert!(!schema.is_valid(&params));
        }
    }
}
