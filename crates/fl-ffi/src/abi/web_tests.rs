use super::tests::{Sink, callback};
use super::*;
use fl_rpc::bootstrap::encode;
use futures_util::{SinkExt, StreamExt};
use reqwest::{Client, StatusCode};
use std::sync::mpsc::{self, Receiver, SyncSender};
use tokio::{net::TcpStream, time::timeout};
use tokio_tungstenite::{
    WebSocketStream, client_async,
    tungstenite::{Error, Message, client::IntoClientRequest, error::ProtocolError},
};

const WAIT: Duration = Duration::from_secs(8);
type Socket = WebSocketStream<TcpStream>;

struct Host {
    core: *mut Core,
    callback_state: *mut Sink,
    received: Receiver<Vec<u8>>,
    release: SyncSender<()>,
}

impl Host {
    fn new() -> Self {
        let (arrived, received) = mpsc::sync_channel(64);
        let (release, unblock) = mpsc::sync_channel(64);
        let callback_state = Box::into_raw(Box::new(Sink {
            arrived,
            unblock: Mutex::new(unblock),
        }));
        // SAFETY: The boxed callback state stays live until shutdown.
        let created = unsafe {
            fl_core_create(
                HostVTable {
                    receive: Some(callback),
                },
                callback_state.cast(),
            )
        };
        assert_eq!(created.status, Status::Ok);
        Self {
            core: created.handle,
            callback_state,
            received,
            release,
        }
    }

    fn call(&self, method: &str, params: Value) -> Value {
        let packet =
            serde_json::to_vec(&json!({"jsonrpc":"2.0","id":9,"method":method,"params":params}))
                .unwrap();
        // SAFETY: The core handle and input slice live through the synchronous call.
        assert_eq!(
            unsafe { fl_core_call(self.core, packet.as_ptr(), packet.len()) },
            Status::Ok
        );
        let deadline = Instant::now() + WAIT;
        loop {
            let packet = self
                .received
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .unwrap();
            self.release.send(()).unwrap();
            let value: Value = serde_json::from_slice(&packet).unwrap();
            if value["id"] == 9 {
                return value;
            }
        }
    }

    fn stop(&self) {
        for _ in 0..32 {
            let _fixture_permit = self.release.try_send(());
        }
        // SAFETY: Host keeps the handle and callback context valid until shutdown returns.
        assert_eq!(unsafe { fl_core_shutdown(self.core, 5000) }, Status::Ok);
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        for _ in 0..32 {
            let _fixture_permit = self.release.try_send(());
        }
        // SAFETY: The handle is exclusively owned. Keep the callback state alive on a timeout.
        unsafe {
            if fl_core_shutdown(self.core, 5000) == Status::Ok
                && fl_core_destroy(self.core) == Status::Ok
            {
                drop(Box::from_raw(self.callback_state));
            }
        }
    }
}

async fn socket(port: u16, origin: &str, launch: &str) -> Socket {
    let code = launch.split_once("/#launch=").expect("launch fragment").1;
    let client = Client::builder().no_proxy().timeout(WAIT).build().unwrap();
    let response = client
        .post(format!("{origin}/api/session"))
        .header("Origin", origin)
        .header("Content-Type", "application/json")
        .body(json!({"launchCode":code}).to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let response: Value = serde_json::from_slice(&response.bytes().await.unwrap()).unwrap();
    let mut request = format!("ws://127.0.0.1:{port}/ws")
        .into_client_request()
        .unwrap();
    request
        .headers_mut()
        .insert("Origin", origin.parse().unwrap());
    let transport = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let (mut socket, _) = timeout(WAIT, client_async(request, transport))
        .await
        .unwrap()
        .unwrap();
    socket
        .send(Message::Text(
            json!({"type":"authenticate","sessionToken":response["sessionToken"]})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    assert_eq!(packet(&mut socket).await["type"], "authenticated");
    socket
}

async fn packet(socket: &mut Socket) -> Value {
    let frame = timeout(WAIT, socket.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    serde_json::from_str(frame.to_text().unwrap()).unwrap()
}

async fn request(socket: &mut Socket, method: &str, id: u64) -> Value {
    socket
        .send(Message::Text(
            json!({"jsonrpc":"2.0","id":id,"method":method,"params":{}})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let response = packet(socket).await;
    assert_eq!(response["id"], id);
    response
}

#[tokio::test]
async fn native_host_and_authenticated_socket_share_one_actor() {
    let host = Host::new();
    let assets = tempfile::tempdir().unwrap();
    let absent = host.call(
        "ui.start",
        json!({
            "assetsDir":assets.path(), "impact":"setupUnavailable",
        }),
    );
    assert_eq!(
        absent["error"]["data"],
        json!({
            "code":"ui.setup_unavailable", "severity":"Critical",
        })
    );
    std::fs::write(
        assets.path().join("index.html"),
        b"<!doctype html><title>Fixture</title>",
    )
    .unwrap();
    let init = host.call(
        "core.init",
        json!({"capabilities":["storage","process","src.filterSound"]}),
    );
    assert!(init.get("result").is_some());
    let config = include_bytes!(
        "../../../../tests/contracts/fixtures/config/config-document/valid/first-run.json"
    );
    let chunk = host.call(
        "config.chunk",
        json!({"slot":"primary","offset":0,"data":encode(config)}),
    );
    assert!(chunk.get("result").is_some());
    let document = host.call(
        "config.load",
        json!({"primary":"found","lastGood":"missing"}),
    );
    assert!(document.get("result").is_some());
    assert!(
        host.call("targets.start", json!({}))
            .get("result")
            .is_some()
    );
    let start = host.call(
        "ui.start",
        json!({"assetsDir":assets.path(),"impact":"automationContinues"}),
    );
    let port = u16::try_from(start["result"]["port"].as_u64().unwrap()).unwrap();
    let origin = start["result"]["origin"].as_str().unwrap();
    assert_eq!(origin, format!("http://127.0.0.1:{port}"));

    let launch = host.call("ui.launch", json!({}));
    let second = host.call("ui.launch", json!({}));
    let launch_url = launch["result"]["launchUrl"].as_str().unwrap();
    let second_url = second["result"]["launchUrl"].as_str().unwrap();
    assert!(launch_url != second_url);
    let mut browser = socket(port, origin, launch_url).await;
    let mut peer = socket(port, origin, second_url).await;
    let deny = request(&mut browser, "ui.launch", 12).await;
    assert_eq!(deny["error"]["data"]["code"], "rpc.forbidden");

    let native = host.call("config.get", json!({}));
    let shared = request(&mut browser, "config.get", 9).await;
    assert!(native.get("result").is_some());
    assert_eq!(native, shared);

    let initial = request(&mut browser, "status.subscribe", 13).await;
    let peer_initial = request(&mut peer, "status.subscribe", 13).await;
    assert!(initial["result"]["revision"].is_u64());
    assert_eq!(initial, peer_initial);
    assert!(initial["result"].get("bootstrapProblems").is_none());
    let native_snapshot = host.call("status.snapshot", json!({}));
    assert!(native_snapshot["result"].get("bootstrapProblems").is_some());

    let mode = if initial["result"]["summary"]["mode"] == "Paused" {
        "LogOnly"
    } else {
        "Paused"
    };
    assert!(
        host.call("app.setMode", json!({"mode":mode}))
            .get("result")
            .is_some()
    );
    let updated = packet(&mut browser).await;
    let peer_updated = packet(&mut peer).await;
    assert_eq!(updated, peer_updated);
    assert_eq!(updated["method"], "status.delta");
    assert_eq!(
        updated["params"]["fromRevision"],
        initial["result"]["revision"]
    );
    assert!(
        updated["params"]["changes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|change| { change["section"] == "Summary" && change["value"]["mode"] == mode })
    );

    host.stop();
    // Another host can claim the preferred port immediately. Observe our own sessions.
    for socket in [&mut browser, &mut peer] {
        // Drain any final status deltas. Shutdown can interrupt the closing handshake.
        timeout(WAIT, async {
            loop {
                match socket.next().await {
                    Some(Ok(Message::Text(_))) => continue,
                    Some(
                        Ok(Message::Close(_))
                        | Err(Error::Protocol(ProtocolError::ResetWithoutClosingHandshake)),
                    ) => break,
                    Some(Err(Error::Io(e))) if e.kind() == std::io::ErrorKind::ConnectionReset => {
                        break;
                    }
                    _ => panic!("unexpected socket state during shutdown"),
                }
            }
        })
        .await
        .unwrap();
    }
}

#[test]
fn native_large_config_get_preserves_the_chunked_host_transfer() {
    let host = Host::new();
    let init = host.call(
        "core.init",
        json!({"capabilities":["storage","process","src.filterSound"]}),
    );
    assert!(init.get("result").is_some());
    let fixture = json!({
        "schemaVersion":1, "revision":1, "commitId":"large-config-fixture",
        "games":{"poe1":{"enabled":false,"installPath":"a".repeat(70 * 1024)}},
        "targets":[], "pipelines":[]
    });
    let config = serde_json::to_vec(&fixture).unwrap();
    for (index, chunk) in config.chunks(32 * 1024).enumerate() {
        let response = host.call(
            "config.chunk",
            json!({
                "slot":"primary","offset":index * 32 * 1024,"data":encode(chunk),
            }),
        );
        assert!(response.get("result").is_some());
    }
    let loaded = host.call(
        "config.load",
        json!({"primary":"found","lastGood":"missing"}),
    );
    assert!(
        loaded["result"]["blobId"].is_u64(),
        "native bootstrap snapshot should be chunked"
    );

    let result = host.call("config.get", json!({}));
    let blob_id = result["result"]["blobId"].as_u64().unwrap();
    let length = result["result"]["size"].as_u64().unwrap();
    let mut buffer = Vec::new();
    loop {
        let response = host.call("host.read", json!({"blobId":blob_id,"offset":buffer.len()}));
        buffer.extend(fl_rpc::bootstrap::bytes(&response["result"]).unwrap());
        if response["result"]["done"] == true {
            break;
        }
    }
    assert_eq!(length, buffer.len() as u64);
    assert!(serde_json::from_slice::<Value>(&buffer).unwrap() == fixture);
}
