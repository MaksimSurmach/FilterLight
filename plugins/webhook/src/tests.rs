use super::*;
use fl_domain::{
    action::Intent,
    ids::{ExecutionId, IntentId, ResourceKey, RunId},
};
use fl_testkit::{FakeCancellation, VirtualClock};
use serde_json::{Value, json};
use std::{future::Future, pin::Pin, time::UNIX_EPOCH};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    sync::oneshot,
};

const FIXTURE_AUTH_REF: &str = "secret://targets/fixture/auth/v1";
const FIXTURE_URL_REF: &str = "secret://targets/fixture/url/v1";

#[derive(Default)]
struct FixtureSecrets {
    values: BTreeMap<String, Vec<u8>>,
    reads: Mutex<Vec<SecretRef>>,
}

impl SecretPort for FixtureSecrets {
    fn read(
        &self,
        reference: SecretRef,
        _deadline: MonoTime,
    ) -> Pin<Box<dyn Future<Output = Result<SecretLease, HostFault>> + Send>> {
        self.reads.lock().unwrap().push(reference.clone());
        let result = self
            .values
            .get(reference.as_str())
            .cloned()
            .map(|bytes| SecretLease::new(bytes.into_boxed_slice()))
            .ok_or(HostFault::Missing);
        Box::pin(async move { result })
    }
}

#[derive(Clone)]
struct RecordingTransport {
    requests: Arc<Mutex<Vec<HttpRequest>>>,
    outcome: Result<HttpResponse, HttpFailure>,
}

impl RecordingTransport {
    fn new(outcome: Result<HttpResponse, HttpFailure>) -> Self {
        Self {
            requests: Arc::new(Mutex::new(Vec::new())),
            outcome,
        }
    }
}

impl HttpTransport for RecordingTransport {
    fn send(&self, request: HttpRequest) -> PluginFuture<Result<HttpResponse, HttpFailure>> {
        let requests = Arc::clone(&self.requests);
        let outcome = self.outcome;
        Box::pin(async move {
            requests.lock().unwrap().push(request);
            outcome
        })
    }
}

fn settings(config: Value, refs: &[(&str, &str)]) -> ValidateContext {
    ValidateContext {
        config: config.to_string().into(),
        references: refs
            .iter()
            .map(|(slot, reference)| ((*slot).to_owned(), SecretRef::parse(reference).unwrap()))
            .collect(),
    }
}

fn handle(generation: u64) -> TargetHandle {
    TargetHandle {
        id: TargetId("fixture".into()),
        generation: Generation(generation),
    }
}

async fn setup(
    plugin: &impl ActionPlugin,
    generation: u64,
    settings: ValidateContext,
) -> TargetHandle {
    let target = handle(generation);
    plugin
        .setup(SetupContext {
            target: target.clone(),
            settings,
            secrets: BTreeMap::new(),
            deadline: MonoTime(Duration::from_secs(3)),
        })
        .await
        .unwrap();
    target
}

fn event() -> ActionEvent {
    ActionEvent {
        id: "event-1".into(),
        time: Some("2026-12-20T12:36:27.381Z".into()),
        game: ActionGame::Poe1,
        source: "filter-sound".into(),
        kind: "drop".into(),
        name: Some("divine".into()),
        count: NonZeroU32::new(2).unwrap(),
        context: ActionContext {
            zone: Some("The Coast".into()),
            is_town: Some(false),
            is_hideout: None,
        },
        test: false,
    }
}

fn execution(
    target: TargetHandle,
    event: &ActionEvent,
    params: &str,
    deadline: Duration,
) -> Execution {
    Execution {
        id: ExecutionId(23),
        intent: Intent {
            id: IntentId(11),
            run: RunId(2),
            seq: 4,
            session: None,
            target,
            resource: ResourceKey("fixture-webhook".into()),
            action: ActionId(POST_ACTION.into()),
            params: encode_invocation(event, params).unwrap(),
            priority: 1,
            start_deadline: MonoTime(deadline),
            duration: Duration::ZERO,
        },
        deadline: MonoTime(deadline),
        cancellation: Arc::new(FakeCancellation::default()),
    }
}

fn clock() -> Arc<dyn Clock> {
    Arc::new(VirtualClock::new(UNIX_EPOCH))
}

fn finished(result: ExecutionCompletion) -> ActionResult {
    let ExecutionCompletion::Finished(result) = result else {
        panic!("expected a completed execution")
    };
    result
}

struct CapturedRequest {
    line: String,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}

async fn capture(stream: &mut TcpStream) -> CapturedRequest {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    let mut headers = BTreeMap::new();
    loop {
        let mut header = String::new();
        assert!(reader.read_line(&mut header).await.unwrap() > 0);
        if header == "\r\n" {
            break;
        }
        let (name, value) = header.split_once(':').unwrap();
        headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
    }
    let length = headers
        .get("content-length")
        .map_or(0, |length| length.parse::<usize>().unwrap());
    assert!(length <= MAX_JSON_BYTES);
    let mut body = vec![0; length];
    reader.read_exact(&mut body).await.unwrap();
    CapturedRequest {
        line,
        headers,
        body,
    }
}

#[tokio::test]
async fn webhook_posts_expected_event_json() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/events", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let request = capture(&mut stream).await;
        stream
            .write_all(b"HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        request
    });
    let plugin = WebhookPlugin::new(
        ReqwestTransport::new(Duration::from_secs(1)).unwrap(),
        Arc::new(FixtureSecrets::default()),
        clock(),
    );
    let target = setup(
        &plugin,
        1,
        settings(
            json!({"url": url, "idempotencyKeyHeader":"Idempotency-Key"}),
            &[],
        ),
    )
    .await;
    let result = finished(
        plugin
            .execute(execution(target, &event(), "{}", Duration::from_secs(2)))
            .await,
    );
    assert_eq!(result.outcome, ExecutionOutcome::Success);
    assert_eq!(result.delivery, Delivery::Accepted);
    assert_eq!(result.execution_id, ExecutionId(23));
    assert_eq!(result.generation, Generation(1));

    let packet = server.await.unwrap();
    assert_eq!(packet.line, "POST /events HTTP/1.1\r\n");
    assert_eq!(packet.headers["content-type"], "application/json");
    assert_eq!(packet.headers["idempotency-key"], "filterlight-event-1-11");
    assert_eq!(
        serde_json::from_slice::<Value>(&packet.body).unwrap(),
        json!({
            "id":"event-1", "time":"2026-12-20T12:36:27.381Z", "game":"poe1", "source":"filter-sound",
            "type":"drop", "name":"divine", "count":2, "test":false,
            "context":{"zone":"The Coast", "isTown":false, "isHideout":null}
        })
    );
}

#[test]
fn template_preserves_json_escaping() {
    let mut special = event();
    special.name = Some("quoted \"name\" with slash \\ and\nnewline".into());
    let params = r#"{"template":{"label":{"$event":"name"},"items":[{"$event":"count"}],"town":{"$event":"context.isTown"},"fixed":"literal"}}"#;
    let invocation = Invocation::decode(&encode_invocation(&special, params).unwrap()).unwrap();
    let body = invocation.body().unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap(),
        json!({
            "label": special.name, "items": [2], "town": false, "fixed":"literal"
        })
    );
    let explicit_null =
        Invocation::decode(&encode_invocation(&special, r#"{"template":null}"#).unwrap()).unwrap();
    assert_eq!(explicit_null.body().unwrap(), b"null");
}

#[tokio::test]
async fn webhook_acknowledgement_does_not_wait_for_a_response_body() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/status-only", listener.local_addr().unwrap());
    let (release, released) = oneshot::channel();
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        assert_eq!(
            capture(&mut stream).await.line,
            "POST /status-only HTTP/1.1\r\n"
        );
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1048576\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        released.await.unwrap();
    });
    let plugin = WebhookPlugin::new(
        ReqwestTransport::new(Duration::from_secs(1)).unwrap(),
        Arc::new(FixtureSecrets::default()),
        clock(),
    );
    let target = setup(&plugin, 1, settings(json!({"url":url}), &[])).await;
    let response = finished(
        plugin
            .execute(execution(target, &event(), "{}", Duration::from_secs(2)))
            .await,
    );
    assert_eq!(response.outcome, ExecutionOutcome::Success);
    assert_eq!(response.delivery, Delivery::Accepted);
    release.send(()).unwrap();
    server.await.unwrap();
}

#[test]
fn template_rejects_unknown_expressions_and_bounds_repeated_fields() {
    for template in [
        json!({"$event":"environment.secret"}),
        json!({"$event":"name", "other":true}),
    ] {
        assert_eq!(
            build_payload(&PayloadTemplate(template), &event()),
            Err(WebhookFault::Payload)
        );
    }
    let mut large = event();
    large.name = Some("x".repeat(1024));
    let repetitive = PayloadTemplate(Value::Array(vec![json!({"$event":"name"}); 128]));
    assert_eq!(
        build_payload(&repetitive, &large),
        Err(WebhookFault::Payload)
    );
}

#[tokio::test]
async fn no_health_url_never_sends_background_post() {
    let transport = RecordingTransport::new(Ok(HttpResponse { status: 204 }));
    let requests = Arc::clone(&transport.requests);
    let secrets = Arc::new(FixtureSecrets::default());
    let plugin = WebhookPlugin::new(transport, secrets.clone(), clock());
    let config = json!({"url":"http://127.0.0.1/events"});
    let refs = [("headers.Authorization", FIXTURE_AUTH_REF)];
    assert!(
        plugin
            .validate(settings(config.clone(), &refs))
            .await
            .is_ok()
    );
    let target = setup(&plugin, 1, settings(config, &refs)).await;
    assert_eq!(
        plugin
            .probe(Probe {
                target,
                deadline: MonoTime(Duration::from_secs(1))
            })
            .await,
        Err(PluginFault::UNSUPPORTED)
    );
    assert!(requests.lock().unwrap().is_empty());
    assert!(secrets.reads.lock().unwrap().is_empty());
}

#[tokio::test]
async fn configured_health_probe_uses_distinct_get_without_action_headers() {
    let transport = RecordingTransport::new(Ok(HttpResponse { status: 204 }));
    let requests = Arc::clone(&transport.requests);
    let secrets = Arc::new(FixtureSecrets::default());
    let plugin = WebhookPlugin::new(transport, secrets.clone(), clock());
    let target = setup(
        &plugin,
        1,
        settings(
            json!({"url":"http://127.0.0.1/events", "healthUrl":"http://127.0.0.1/health"}),
            &[("headers.Authorization", FIXTURE_AUTH_REF)],
        ),
    )
    .await;
    assert_eq!(
        plugin
            .probe(Probe {
                target,
                deadline: MonoTime(Duration::from_secs(1))
            })
            .await,
        Ok(())
    );
    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, HttpMethod::Get);
    assert_eq!(requests[0].endpoint(), b"http://127.0.0.1/health");
    assert_eq!(requests[0].headers().count(), 0);
    assert_eq!(requests[0].body(), None);
    assert!(secrets.reads.lock().unwrap().is_empty());
}

#[tokio::test]
async fn timeout_after_dispatch_does_not_retry() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/timeout", listener.local_addr().unwrap());
    let (release, released) = oneshot::channel();
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let first = capture(&mut stream).await;
        assert_eq!(first.line, "POST /timeout HTTP/1.1\r\n");
        tokio::select! {
            biased;
            retry = listener.accept() => assert!(retry.is_err(), "dispatch must occur at most once"),
            result = released => result.unwrap(),
        }
    });
    let plugin = WebhookPlugin::new(
        ReqwestTransport::new(Duration::from_secs(1)).unwrap(),
        Arc::new(FixtureSecrets::default()),
        clock(),
    );
    let target = setup(
        &plugin,
        1,
        settings(
            json!({"url":url,"idempotencyKeyHeader":"Idempotency-Key"}),
            &[],
        ),
    )
    .await;
    let result = finished(
        plugin
            .execute(execution(
                target,
                &event(),
                "{}",
                Duration::from_millis(400),
            ))
            .await,
    );
    assert_eq!(result.delivery, Delivery::Unknown);
    assert_eq!(
        result.outcome,
        ExecutionOutcome::Failed(PluginFault {
            kind: FaultKind::Timeout,
            code: WEBHOOK_UNAVAILABLE.0
        })
    );
    release.send(()).unwrap();
    server.await.unwrap();
}

#[tokio::test]
async fn redirect_response_does_not_send_a_second_request() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (release, released) = oneshot::channel();
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        assert_eq!(capture(&mut stream).await.line, "POST /start HTTP/1.1\r\n");
        stream.write_all(format!("HTTP/1.1 307 Temporary Redirect\r\nLocation: http://{address}/other\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes()).await.unwrap();
        drop(stream);
        tokio::select! {
            biased;
            redirected = listener.accept() => assert!(redirected.is_err(), "redirects must not be followed"),
            result = released => result.unwrap(),
        }
    });
    let plugin = WebhookPlugin::new(
        ReqwestTransport::new(Duration::from_secs(1)).unwrap(),
        Arc::new(FixtureSecrets::default()),
        clock(),
    );
    let target = setup(
        &plugin,
        1,
        settings(json!({"url":format!("http://{address}/start")}), &[]),
    )
    .await;
    let result = finished(
        plugin
            .execute(execution(target, &event(), "{}", Duration::from_secs(2)))
            .await,
    );
    assert_eq!(
        result.outcome,
        ExecutionOutcome::Failed(PluginFault {
            kind: FaultKind::Rejected,
            code: WEBHOOK_UNAVAILABLE.0
        })
    );
    release.send(()).unwrap();
    server.await.unwrap();
}

#[tokio::test]
async fn cancellation_before_dispatch_neither_reads_secrets_nor_sends() {
    let transport = RecordingTransport::new(Ok(HttpResponse { status: 204 }));
    let requests = Arc::clone(&transport.requests);
    let secrets = Arc::new(FixtureSecrets::default());
    let plugin = WebhookPlugin::new(transport, secrets.clone(), clock());
    let target = setup(&plugin, 1, settings(json!({}), &[("url", FIXTURE_URL_REF)])).await;
    let mut request = execution(target, &event(), "{}", Duration::from_secs(1));
    let cancel = Arc::new(FakeCancellation::default());
    cancel.cancel();
    request.cancellation = cancel;
    assert_eq!(
        plugin.execute(request).await,
        ExecutionCompletion::Cancelled {
            execution_id: ExecutionId(23),
            generation: Generation(1),
            delivery: Delivery::NotSent,
        }
    );
    assert!(secrets.reads.lock().unwrap().is_empty());
    assert!(requests.lock().unwrap().is_empty());
}

#[tokio::test]
async fn cancellation_after_dispatch_keeps_delivery_unknown() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/waiting", listener.local_addr().unwrap());
    let cancel = Arc::new(FakeCancellation::default());
    let cancel_from_server = cancel.clone();
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        assert_eq!(
            capture(&mut stream).await.line,
            "POST /waiting HTTP/1.1\r\n"
        );
        cancel_from_server.cancel();
        let mut close = [0; 1];
        assert_eq!(stream.read(&mut close).await.unwrap(), 0);
    });
    let plugin = WebhookPlugin::new(
        ReqwestTransport::new(Duration::from_secs(1)).unwrap(),
        Arc::new(FixtureSecrets::default()),
        clock(),
    );
    let target = setup(&plugin, 1, settings(json!({"url":url}), &[])).await;
    let mut request = execution(target, &event(), "{}", Duration::from_secs(2));
    request.cancellation = cancel;
    assert_eq!(
        plugin.execute(request).await,
        ExecutionCompletion::Cancelled {
            execution_id: ExecutionId(23),
            generation: Generation(1),
            delivery: Delivery::Unknown,
        }
    );
    server.await.unwrap();
}

#[tokio::test]
async fn secret_headers_are_redacted() {
    let transport = RecordingTransport::new(Ok(HttpResponse { status: 401 }));
    let requests = Arc::clone(&transport.requests);
    let token = b"fixture-marker";
    let endpoint = b"https://example.invalid/hook?opaque=fixture-url-marker";
    let secrets = Arc::new(FixtureSecrets {
        values: BTreeMap::from([
            (FIXTURE_AUTH_REF.into(), token.to_vec()),
            (FIXTURE_URL_REF.into(), endpoint.to_vec()),
        ]),
        ..FixtureSecrets::default()
    });
    let plugin = WebhookPlugin::new(transport, secrets.clone(), clock());
    let target = setup(
        &plugin,
        1,
        settings(
            json!({}),
            &[
                ("url", FIXTURE_URL_REF),
                ("headers.AUTHORIZATION", FIXTURE_AUTH_REF),
            ],
        ),
    )
    .await;
    assert!(secrets.reads.lock().unwrap().is_empty());
    let result = finished(
        plugin
            .execute(execution(target, &event(), "{}", Duration::from_secs(1)))
            .await,
    );
    assert_eq!(
        result.outcome,
        ExecutionOutcome::Failed(WebhookFault::Authentication.into())
    );
    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert!(requests[0].endpoint() == endpoint);
    assert!(
        requests[0]
            .headers()
            .any(|(name, value)| name == "authorization" && value == token)
    );
    let diagnostics = format!("{:?} {:?}", result, requests[0]);
    assert!(!diagnostics.contains("fixture-marker"));
    assert!(!diagnostics.contains("fixture-url-marker"));
    assert!(!diagnostics.contains("Authorization"));
    assert_eq!(secrets.reads.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn invalid_settings_and_missing_secrets_fail_without_dispatch() {
    let transport = RecordingTransport::new(Ok(HttpResponse { status: 202 }));
    let requests = Arc::clone(&transport.requests);
    let plugin = WebhookPlugin::new(transport, Arc::new(FixtureSecrets::default()), clock());
    for invalid in [
        settings(json!({"url":"http://127.0.0.1/hook?opaque=marker"}), &[]),
        settings(
            json!({"url":"http://127.0.0.1/hook", "healthUrl":null}),
            &[],
        ),
        settings(json!({"url":null}), &[("url", FIXTURE_URL_REF)]),
        settings(
            json!({"url":"http://127.0.0.1/hook", "healthUrl":"http://127.0.0.1:80/hook"}),
            &[],
        ),
        settings(
            json!({"url":"http://127.0.0.1/hook"}),
            &[("headers.Host", FIXTURE_AUTH_REF)],
        ),
        settings(
            json!({"url":"http://127.0.0.1/hook"}),
            &[
                ("headers.AUTHORIZATION", FIXTURE_AUTH_REF),
                ("headers.authorization", FIXTURE_AUTH_REF),
            ],
        ),
        settings(
            json!({"url":"http://127.0.0.1/hook"}),
            &[("url", FIXTURE_URL_REF)],
        ),
    ] {
        let error = plugin.validate(invalid).await.unwrap_err();
        assert_eq!(error[0].code, WEBHOOK_INVALID_CONFIG.0.0);
        assert!(!format!("{error:?}").contains("marker"));
    }
    let target = setup(
        &plugin,
        1,
        settings(
            json!({"url":"http://127.0.0.1/hook"}),
            &[("headers.Authorization", FIXTURE_AUTH_REF)],
        ),
    )
    .await;
    let result = finished(
        plugin
            .execute(execution(target, &event(), "{}", Duration::from_secs(1)))
            .await,
    );
    assert_eq!(
        result.outcome,
        ExecutionOutcome::Failed(WebhookFault::Authentication.into())
    );
    assert_eq!(result.delivery, Delivery::NotSent);
    assert!(requests.lock().unwrap().is_empty());
}

#[tokio::test]
async fn configured_statuses_and_generation_isolate_lifecycle() {
    let transport = RecordingTransport::new(Ok(HttpResponse { status: 409 }));
    let requests = Arc::clone(&transport.requests);
    let plugin = WebhookPlugin::new(transport, Arc::new(FixtureSecrets::default()), clock());
    let old = setup(
        &plugin,
        1,
        settings(json!({"url":"http://127.0.0.1/old"}), &[]),
    )
    .await;
    let new = setup(
        &plugin,
        2,
        settings(
            json!({"url":"http://127.0.0.1/new", "expectedStatuses":[409]}),
            &[],
        ),
    )
    .await;
    plugin.teardown(old.clone()).await.unwrap();
    let stale = finished(
        plugin
            .execute(execution(old, &event(), "{}", Duration::from_secs(1)))
            .await,
    );
    assert_eq!(stale.delivery, Delivery::NotSent);
    let response = finished(
        plugin
            .execute(execution(new, &event(), "{}", Duration::from_secs(1)))
            .await,
    );
    assert_eq!(response.outcome, ExecutionOutcome::Success);
    assert_eq!(response.delivery, Delivery::Accepted);
    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].endpoint(), b"http://127.0.0.1/new");
}

#[test]
fn manifest_and_embedded_schemas_match_contract_fixtures() {
    let plugin = WebhookPlugin::new(
        RecordingTransport::new(Ok(HttpResponse { status: 204 })),
        Arc::new(FixtureSecrets::default()),
        clock(),
    );
    let manifest = plugin.manifest();
    assert_eq!(manifest.connection, Connection::LocalPush);
    let action = &manifest.actions[0];
    assert_eq!(action.execution, ExecutionKind::Instant);
    let config: Value = serde_json::from_str(&manifest.config_schema.0).unwrap();
    let schema: Value = serde_json::from_str(&action.params_schema.0).unwrap();
    let wire = json!({
        "id": manifest.id.0, "name": manifest.name, "version": manifest.version,
        "kind":"action", "connection":"local_push", "configSchema": config,
        "actions":[{"id": action.id.0, "version": action.version, "paramsSchema": schema,
            "execution":"instant", "supportsCancel":action.supports_cancel,"supportsRestore":action.supports_restore}]
    });
    let contracts = fl_contracts::ContractValidator::new().unwrap();
    use fl_contracts::SchemaValidator;
    contracts
        .validate(
            "https://filterlight.local/schemas/plugins/plugin-manifest.schema.json",
            &wire,
        )
        .unwrap();

    let config = jsonschema::draft7::options().build(&config).unwrap();
    let valid_config: Value =
        serde_json::from_str(include_str!("../fixtures/config-valid.json")).unwrap();
    let invalid_config: Value = serde_json::from_str(include_str!(
        "../fixtures/config-secret-inline-invalid.json"
    ))
    .unwrap();
    assert!(config.is_valid(&valid_config));
    assert!(!config.is_valid(&invalid_config));
    assert!(!config.is_valid(&json!({"expectedStatuses":[200,200]})));
    let params = jsonschema::draft7::options().build(&schema).unwrap();
    assert!(params.is_valid(&json!({"template":{"name":{"$event":"name"}}})));
    assert!(!params.is_valid(&json!({"rawHeaders":{"Authorization":"fixture-marker"}})));
}
