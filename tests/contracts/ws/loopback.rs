//! Controlled loopback server and a fake application actor. No real device work.
use fl_contracts::{ContractValidator, SchemaValidator};
use fl_domain::time::MonoTime;
use fl_rpc::controller::MAX_RPC_BYTES;
use fl_rpc::{
    ApplicationPort, ApplicationReply, ApplicationRequest, Caller, Command, Controller, Method,
    RpcFault,
};
use fl_web::{
    ActorFault, ActorSession, BindRequest, LoopbackServer, NOTIFICATION_CAPACITY, ServerFuture,
    StartupImpact, StaticAssets, UiActor, UiEndpoint, UiServer,
};
use futures_util::{SinkExt, StreamExt};
use reqwest::{Client, StatusCode};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::{net::TcpStream, sync::mpsc, time::timeout};
use tokio_tungstenite::{
    WebSocketStream, client_async,
    tungstenite::{
        Message,
        client::IntoClientRequest,
        protocol::{
            CloseFrame,
            frame::{
                Frame,
                coding::{CloseCode, Data, OpCode},
            },
        },
    },
};

const RESPONSE: &str = "https://filterlight.local/schemas/rpc/response.schema.json";

struct FakeActor {
    controller: Mutex<Controller>,
    sockets: Mutex<BTreeMap<ActorSession, mpsc::Sender<Value>>>,
}

impl FakeActor {
    fn create() -> Self {
        Self {
            controller: Mutex::new(Controller::new().unwrap()),
            sockets: Mutex::new(BTreeMap::new()),
        }
    }
}

impl UiActor for FakeActor {
    fn open(&self, id: ActorSession) -> Result<mpsc::Receiver<Value>, ActorFault> {
        let (sender, receiver) = mpsc::channel(NOTIFICATION_CAPACITY);
        self.sockets.lock().unwrap().insert(id, sender);
        Ok(receiver)
    }

    fn request(
        &self,
        id: ActorSession,
        value: Value,
    ) -> ServerFuture<'_, Result<Value, ActorFault>> {
        Box::pin(async move {
            let bytes = serde_json::to_vec(&value).map_err(|_| ActorFault::Unavailable)?;
            let mut controller = self
                .controller
                .lock()
                .map_err(|_| ActorFault::Unavailable)?;
            Ok(controller.receive(Caller::AuthenticatedUi(id), &bytes, &mut FakeApp))
        })
    }

    fn close(&self, id: ActorSession) {
        self.sockets.lock().unwrap().remove(&id);
        self.controller
            .lock()
            .unwrap()
            .disconnect(Caller::AuthenticatedUi(id));
    }
}

struct FakeApp;

impl ApplicationPort for FakeApp {
    fn now(&self) -> MonoTime {
        MonoTime::default()
    }

    fn supports(&self, method: &Method) -> bool {
        matches!(method.name(), "config.get" | "process.snapshot")
    }

    fn call(&mut self, request: ApplicationRequest) -> Result<ApplicationReply, RpcFault> {
        match request.command {
            Command::ConfigGet => Ok(ApplicationReply::Immediate(json!({"revision": 7}))),
            _ => Err(RpcFault::Internal),
        }
    }
}

async fn start() -> (Arc<FakeActor>, LoopbackServer, UiEndpoint, Client) {
    let actor = Arc::new(FakeActor::create());
    let server = LoopbackServer::new(actor.clone());
    let assets = StaticAssets::from_entries(
        b"<!doctype html><title>Fixture</title>".to_vec(),
        [("/assets/proof.js".into(), b"export {};".to_vec())],
    )
    .unwrap();
    let endpoint = server
        .start(BindRequest {
            assets,
            impact: StartupImpact::AutomationContinues,
        })
        .await
        .unwrap();
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    (actor, server, endpoint, client)
}

async fn exchange(client: &Client, endpoint: UiEndpoint, code: &str) -> reqwest::Response {
    client
        .post(format!("{}/api/session", endpoint.origin()))
        .header("Origin", endpoint.origin())
        .header("Content-Type", "application/json")
        .body(json!({"launchCode":code}).to_string())
        .send()
        .await
        .unwrap()
}

async fn new_token(client: &Client, endpoint: UiEndpoint, server: &LoopbackServer) -> String {
    let launch = server.issue_launch().await.unwrap();
    let (origin, code) = launch.as_str().split_once("/#launch=").unwrap();
    assert_eq!(origin, endpoint.origin());
    let response = exchange(client, endpoint, code).await;
    assert_eq!(response.status(), StatusCode::OK);
    let value: Value = serde_json::from_slice(&response.bytes().await.unwrap()).unwrap();
    value["sessionToken"].as_str().unwrap().to_owned()
}

type ClientSocket = WebSocketStream<TcpStream>;

async fn connect(
    endpoint: UiEndpoint,
    host: &str,
    origin: Option<&str>,
) -> Result<ClientSocket, tokio_tungstenite::tungstenite::Error> {
    let mut request = format!("ws://{host}/ws").into_client_request().unwrap();
    if let Some(origin) = origin {
        request
            .headers_mut()
            .insert("Origin", origin.parse().unwrap());
    }
    let stream = TcpStream::connect(endpoint.address()).await?;
    client_async(request, stream)
        .await
        .map(|(socket, _)| socket)
}

async fn connect_ip(endpoint: UiEndpoint) -> ClientSocket {
    connect(
        endpoint,
        &endpoint.address().to_string(),
        Some(&endpoint.origin()),
    )
    .await
    .unwrap()
}

async fn authenticate(socket: &mut ClientSocket, token: &str) {
    socket
        .send(Message::Text(
            json!({"type":"authenticate","sessionToken":token})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    assert_eq!(packet(socket).await, json!({"type":"authenticated"}));
}

async fn packet(socket: &mut ClientSocket) -> Value {
    let message = timeout(Duration::from_secs(5), socket.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    serde_json::from_str(message.to_text().unwrap()).unwrap()
}

fn request(method: &str, id: u64) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": method })
}

#[tokio::test]
async fn launch_code_can_be_consumed_once() {
    let (_, server, endpoint, client) = start().await;
    let launch = server.issue_launch().await.unwrap();
    let (_, code) = launch.as_str().split_once("/#launch=").unwrap();
    assert!(!format!("{launch:?}").contains(code));

    let mutation_via_get = client
        .get(format!("{}/api/session", endpoint.origin()))
        .header("Origin", endpoint.origin())
        .send()
        .await
        .unwrap();
    assert_eq!(mutation_via_get.status(), StatusCode::METHOD_NOT_ALLOWED);
    let first = exchange(&client, endpoint, code).await;
    assert_eq!(first.status(), StatusCode::OK);
    assert_eq!(first.headers()["Cache-Control"], "no-store");
    assert!(!first.headers().contains_key("Set-Cookie"));
    let second = exchange(&client, endpoint, code).await;
    assert_eq!(second.status(), StatusCode::UNAUTHORIZED);

    let value: Value = serde_json::from_slice(&first.bytes().await.unwrap()).unwrap();
    let mut socket = connect_ip(endpoint).await;
    authenticate(&mut socket, value["sessionToken"].as_str().unwrap()).await;
    server.stop().await.unwrap();
}

#[tokio::test]
async fn foreign_origin_and_host_are_rejected() {
    let (_, server, endpoint, client) = start().await;
    let good = endpoint.origin();
    let any_host = endpoint.address().to_string();
    let alias = format!("localhost:{}", endpoint.address().port());
    let alias_origin = format!("http://{alias}");
    let invalid_host = format!("untrusted.example:{}", endpoint.address().port());
    for (host, origin) in [
        (invalid_host.as_str(), Some(good.as_str())),
        (any_host.as_str(), Some(alias_origin.as_str())),
        (alias.as_str(), Some(good.as_str())),
        (any_host.as_str(), Some("null")),
        (any_host.as_str(), Some("https://other.invalid")),
        (any_host.as_str(), None),
    ] {
        let request = client
            .post(format!("{good}/api/session"))
            .header("Host", host);
        let request = if let Some(origin) = origin {
            request.header("Origin", origin)
        } else {
            request
        };
        assert_eq!(
            request.send().await.unwrap().status(),
            StatusCode::FORBIDDEN
        );
    }
    for origin in [
        None,
        Some("null"),
        Some("http://example.invalid"),
        Some(alias_origin.as_str()),
    ] {
        let error = connect(endpoint, &any_host, origin).await.unwrap_err();
        assert!(
            matches!(error, tokio_tungstenite::tungstenite::Error::Http(response)
            if response.status() == StatusCode::FORBIDDEN)
        );
    }
    let static_page = client
        .get(good.clone())
        .header("Host", alias.clone())
        .send()
        .await
        .unwrap();
    assert_eq!(static_page.status(), StatusCode::OK);
    assert!(
        static_page.headers()["Content-Security-Policy"]
            .to_str()
            .unwrap()
            .contains("frame-ancestors 'none'")
    );
    let bundle = client
        .get(format!("{good}/assets/proof.js"))
        .send()
        .await
        .unwrap();
    assert_eq!(
        bundle.headers()["Content-Type"],
        "text/javascript; charset=utf-8"
    );
    assert_eq!(bundle.text().await.unwrap(), "export {};");
    server.stop().await.unwrap();
}

#[tokio::test]
async fn websocket_cannot_call_host_methods_and_requires_authentication() {
    let (actor, server, endpoint, client) = start().await;
    let mut unauthorized = connect_ip(endpoint).await;
    unauthorized
        .send(Message::Text(request("config.get", 1).to_string().into()))
        .await
        .unwrap();
    assert!(matches!(
        timeout(Duration::from_secs(5), unauthorized.next()).await.unwrap(),
        Some(Ok(Message::Close(Some(frame)))) if u16::from(frame.code) == 1008
    ));
    assert!(actor.sockets.lock().unwrap().is_empty());

    let token = new_token(&client, endpoint, &server).await;
    let mut socket = connect_ip(endpoint).await;
    authenticate(&mut socket, &token).await;
    for method in [
        "process.snapshot",
        "events.push",
        "storage.complete",
        "secrets.get",
    ] {
        socket
            .send(Message::Text(request(method, 2).to_string().into()))
            .await
            .unwrap();
        assert_eq!(
            packet(&mut socket).await["error"]["data"]["code"],
            "rpc.forbidden"
        );
    }
    server.stop().await.unwrap();
    assert!(actor.sockets.lock().unwrap().is_empty());
}

#[tokio::test]
async fn websocket_reconnects_with_a_fresh_identity_but_rejects_an_active_duplicate() {
    let (actor, server, endpoint, client) = start().await;
    let token = new_token(&client, endpoint, &server).await;
    let mut socket = connect_ip(endpoint).await;
    authenticate(&mut socket, &token).await;
    let first = *actor.sockets.lock().unwrap().keys().next().unwrap();
    let mut duplicate = connect_ip(endpoint).await;
    duplicate
        .send(Message::Text(
            json!({"type":"authenticate","sessionToken":token})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    assert!(matches!(
        duplicate.next().await,
        Some(Ok(Message::Close(_)))
    ));

    let normal_close = CloseFrame {
        code: CloseCode::Normal,
        reason: "fixture complete".into(),
    };
    socket.close(Some(normal_close.clone())).await.unwrap();
    let reply = timeout(Duration::from_secs(2), socket.next())
        .await
        .unwrap();
    assert!(matches!(reply, Some(Ok(Message::Close(Some(frame)))) if frame == normal_close));
    timeout(Duration::from_secs(2), async {
        while actor.sockets.lock().unwrap().contains_key(&first) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let mut again = connect_ip(endpoint).await;
    authenticate(&mut again, &token).await;
    let second = *actor.sockets.lock().unwrap().keys().next().unwrap();
    assert_ne!(first, second);
    server.stop().await.unwrap();
}

#[tokio::test]
async fn oversize_and_rate_limit_are_enforced() {
    let (_, server, endpoint, client) = start().await;
    let token = new_token(&client, endpoint, &server).await;
    let mut excess = connect_ip(endpoint).await;
    authenticate(&mut excess, &token).await;
    excess
        .send(Message::Text("x".repeat(MAX_RPC_BYTES + 1).into()))
        .await
        .unwrap();
    let reply = timeout(Duration::from_secs(5), excess.next())
        .await
        .unwrap();
    // The frame limit rejects the header before consuming the payload. On
    // Windows unread TCP bytes can reset the socket before Close arrives.
    match reply {
        Some(Ok(Message::Close(Some(frame)))) => assert_eq!(u16::from(frame.code), 1009),
        #[cfg(windows)]
        Some(Err(tokio_tungstenite::tungstenite::Error::Io(error)))
            if error.kind() == std::io::ErrorKind::ConnectionReset => {}
        other => panic!("expected oversized frame rejection, received {other:?}"),
    }

    // Exercise the message limit independently. Both frames fit, so the
    // entire payload is consumed and the close code must reach the client.
    let token = new_token(&client, endpoint, &server).await;
    let mut fragmented = connect_ip(endpoint).await;
    authenticate(&mut fragmented, &token).await;
    for (kind, size, last) in [
        (Data::Text, MAX_RPC_BYTES, false),
        (Data::Continue, 1, true),
    ] {
        fragmented
            .send(Message::Frame(Frame::message(
                vec![b'x'; size],
                OpCode::Data(kind),
                last,
            )))
            .await
            .unwrap();
    }
    let reply = timeout(Duration::from_secs(5), fragmented.next())
        .await
        .unwrap();
    assert!(
        matches!(reply, Some(Ok(Message::Close(Some(frame)))) if u16::from(frame.code) == 1009)
    );

    let token = new_token(&client, endpoint, &server).await;
    let mut burst = connect_ip(endpoint).await;
    authenticate(&mut burst, &token).await;
    for id in 0..51 {
        burst
            .send(Message::Text(request("config.get", id).to_string().into()))
            .await
            .unwrap();
    }
    let mut responses = 0;
    loop {
        let message = timeout(Duration::from_secs(5), burst.next())
            .await
            .expect("rate limit did not close the socket")
            .expect("socket closed without a close frame")
            .unwrap();
        match message {
            Message::Text(_) => responses += 1,
            Message::Close(Some(frame)) => {
                assert_eq!(u16::from(frame.code), 1013);
                break;
            }
            _ => {}
        }
    }
    assert_eq!(responses, 50);
    server.stop().await.unwrap();
}

#[tokio::test]
async fn ffi_and_websocket_share_response_contract() {
    let (actor, server, endpoint, client) = start().await;
    let token = new_token(&client, endpoint, &server).await;
    let mut socket = connect_ip(endpoint).await;
    authenticate(&mut socket, &token).await;
    let request = request("config.get", 7);
    socket
        .send(Message::Text(request.to_string().into()))
        .await
        .unwrap();
    let browser = packet(&mut socket).await;
    let native = actor.controller.lock().unwrap().receive(
        Caller::Host,
        &serde_json::to_vec(&request).unwrap(),
        &mut FakeApp,
    );
    assert_eq!(native, browser);
    ContractValidator::new()
        .unwrap()
        .validate(RESPONSE, &browser)
        .unwrap();
    server.stop().await.unwrap();
}

#[tokio::test]
async fn authenticated_session_is_bound_to_the_exchanging_origin() {
    let (_, server, endpoint, client) = start().await;
    let token = new_token(&client, endpoint, &server).await;
    let alias = format!("localhost:{}", endpoint.address().port());
    let alias_origin = format!("http://{alias}");
    let mut cross_alias = connect(endpoint, &alias, Some(&alias_origin))
        .await
        .unwrap();
    cross_alias
        .send(Message::Text(
            json!({"type":"authenticate","sessionToken":token})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    assert!(matches!(
        cross_alias.next().await,
        Some(Ok(Message::Close(_)))
    ));
    let mut original = connect_ip(endpoint).await;
    authenticate(&mut original, &token).await;

    let launch = server.issue_launch().await.unwrap();
    let (_, code) = launch.as_str().split_once("/#launch=").unwrap();
    let response = client
        .post(format!("{}/api/session", endpoint.origin()))
        .header("Host", &alias)
        .header("Origin", &alias_origin)
        .header("Content-Type", "application/json")
        .body(json!({"launchCode":code}).to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let response: Value = serde_json::from_slice(&response.bytes().await.unwrap()).unwrap();
    let mut localhost = connect(endpoint, &alias, Some(&alias_origin))
        .await
        .unwrap();
    authenticate(&mut localhost, response["sessionToken"].as_str().unwrap()).await;
    server.stop().await.unwrap();
}

mod browser;
