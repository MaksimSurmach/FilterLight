use crate::{
    ActorFault, ActorSession, AuthFault, NOTIFICATION_CAPACITY, SessionToken, UiActor, UiOrigin,
    WebState, auth::Sessions,
};
use axum::{
    Extension,
    extract::{
        State,
        ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade},
    },
    http::StatusCode,
    response::{IntoResponse, Response},
};
use fl_rpc::{RpcFault, controller::MAX_RPC_BYTES};
use futures_util::SinkExt as _;
use serde::Deserialize;
use serde_json::Value;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, atomic::Ordering};
use std::time::{Duration, Instant};
use tokio::time;
use tokio_util::sync::CancellationToken;

const AUTH_TIMEOUT: Duration = Duration::from_secs(5);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
const WRITE_TIMEOUT: Duration = Duration::from_secs(2);
const CLOSE_TIMEOUT: Duration = Duration::from_millis(500);
const REQUESTS_PER_SECOND: usize = 50;
const MAX_AUTH_BYTES: usize = 256;
const MAX_JSON_INTEGER: i64 = 9_007_199_254_740_991;

pub(crate) async fn upgrade(
    State(state): State<WebState>,
    Extension(origin): Extension<UiOrigin>,
    socket: WebSocketUpgrade,
) -> Response {
    if state.cancel.is_cancelled() {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let Ok(upgrade) = state.upgrades.clone().try_acquire_owned() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    socket
        .max_message_size(MAX_RPC_BYTES)
        .max_frame_size(MAX_RPC_BYTES)
        .write_buffer_size(MAX_RPC_BYTES)
        .max_write_buffer_size(MAX_RPC_BYTES * 3)
        .on_upgrade(move |socket| async move {
            let _slot = upgrade;
            run(socket, state, origin).await;
        })
}

#[derive(Deserialize)]
#[serde(tag = "type", deny_unknown_fields)]
enum AuthMessage {
    #[serde(rename = "authenticate")]
    Authenticate {
        #[serde(rename = "sessionToken")]
        session_token: String,
    },
}

async fn run(mut socket: WebSocket, state: WebState, origin: UiOrigin) {
    let candidate = tokio::select! {
        _ = state.cancel.cancelled() => return,
        message = time::timeout(AUTH_TIMEOUT, socket.recv()) => message,
    };
    let text = match candidate {
        Ok(Some(Ok(Message::Text(text)))) => text,
        Ok(Some(Ok(Message::Close(_)))) => {
            acknowledge_close(&mut socket).await;
            return;
        }
        _ => {
            close(&mut socket, 1008, "authentication required").await;
            return;
        }
    };
    let Ok(AuthMessage::Authenticate { session_token }) = parse_auth(text.as_str()) else {
        close(&mut socket, 1008, "authentication required").await;
        return;
    };
    let Ok(value) = state
        .next_id
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
    else {
        close(&mut socket, 1013, "session unavailable").await;
        return;
    };
    let id = ActorSession(value);
    let claim = state
        .sessions
        .lock()
        .map_err(|_| AuthFault::Unavailable)
        .and_then(|mut sessions| {
            sessions.claim(
                SessionToken::from_wire(session_token),
                origin,
                id,
                Instant::now(),
            )
        });
    match claim {
        Ok(()) => {}
        Err(AuthFault::Denied) => {
            close(&mut socket, 1008, "authentication required").await;
            return;
        }
        Err(AuthFault::Busy | AuthFault::Unavailable) => {
            close(&mut socket, 1013, "session unavailable").await;
            return;
        }
    }
    let _credential = SessionClaim {
        sessions: state.sessions.clone(),
        id,
    };
    if state.cancel.is_cancelled() {
        return;
    }
    let Ok(mut notifications) = state.actor.open(id) else {
        close(&mut socket, 1013, "controller unavailable").await;
        return;
    };
    let _actor = Connection {
        actor: state.actor.clone(),
        id,
    };
    if notifications.max_capacity() > NOTIFICATION_CAPACITY {
        close(&mut socket, 1011, "controller notification queue invalid").await;
        return;
    }
    if !send(
        &mut socket,
        Message::Text(r#"{"type":"authenticated"}"#.into()),
        &state.cancel,
    )
    .await
    {
        return;
    }

    let mut rate = RateWindow::default();
    loop {
        tokio::select! {
            _ = state.cancel.cancelled() => {
                close(&mut socket, 1001, "server stopping").await;
                break;
            }
            notification = notifications.recv() => {
                let Some(notification) = notification else {
                    close(&mut socket, 1011, "controller unavailable").await;
                    break;
                };
                if !send_packet(&mut socket, notification, &state.cancel).await {
                    break;
                }
            }
            message = socket.recv() => {
                match message {
                    Some(Ok(Message::Text(text))) => {
                        if !rate.admit(Instant::now()) {
                            close(&mut socket, 1013, "request rate exceeded").await;
                            break;
                        }
                        let Some(response) = call(&state, id, text.as_str()).await else { break };
                        if !send_packet(&mut socket, response, &state.cancel).await {
                            break;
                        }
                    }
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                    Some(Ok(Message::Binary(_))) => {
                        close(&mut socket, 1003, "text requests required").await;
                        break;
                    }
                    Some(Err(_)) => {
                        // The WebSocket implementation rejected a frame. Do
                        // not expose its text or transport-specific error.
                        close(&mut socket, 1009, "message rejected").await;
                        break;
                    }
                    Some(Ok(Message::Close(_))) => {
                        acknowledge_close(&mut socket).await;
                        break;
                    }
                    None => break,
                }
            }
        }
    }
}

fn parse_auth(text: &str) -> Result<AuthMessage, ()> {
    if text.len() > MAX_AUTH_BYTES {
        return Err(());
    }
    serde_json::from_str(text).map_err(|_| ())
}

async fn call(state: &WebState, id: ActorSession, text: &str) -> Option<Value> {
    let request: Value = match serde_json::from_str(text) {
        Ok(request) => request,
        Err(_) => return fault(Value::Null, RpcFault::Parse),
    };
    let wire_id = request
        .get("id")
        .filter(|id| {
            id.as_i64()
                .is_some_and(|number| (-MAX_JSON_INTEGER..=MAX_JSON_INTEGER).contains(&number))
                || id.as_str().is_some_and(|name| !name.is_empty())
        })
        .cloned()
        .unwrap_or(Value::Null);
    tokio::select! {
        _ = state.cancel.cancelled() => None,
        result = time::timeout(REQUEST_TIMEOUT, state.actor.request(id, request)) => {
            match result {
                Ok(Ok(reply)) => Some(reply),
                Ok(Err(ActorFault::Busy)) => fault(wire_id, RpcFault::Busy),
                Ok(Err(ActorFault::Unavailable)) => fault(wire_id, RpcFault::Internal),
                Err(_) => fault(wire_id, RpcFault::Timeout),
            }
        }
    }
}

fn fault(id: Value, fault: RpcFault) -> Option<Value> {
    let id = serde_json::from_value(id).ok();
    serde_json::to_value(fault.into_response(id)).ok()
}

async fn send_packet(socket: &mut WebSocket, packet: Value, cancel: &CancellationToken) -> bool {
    let Ok(text) = serde_json::to_string(&packet) else {
        close(socket, 1011, "controller response invalid").await;
        return false;
    };
    if text.len() > MAX_RPC_BYTES {
        close(socket, 1009, "response too large").await;
        return false;
    }
    send(socket, Message::Text(text.into()), cancel).await
}

async fn send(socket: &mut WebSocket, message: Message, cancel: &CancellationToken) -> bool {
    tokio::select! {
        _ = cancel.cancelled() => false,
        result = time::timeout(WRITE_TIMEOUT, socket.send(message)) => matches!(result, Ok(Ok(()))),
    }
}

async fn acknowledge_close(socket: &mut WebSocket) {
    // Tungstenite queues the reply when it reads the peer's close frame.
    // Flush that reply within the existing handshake budget before dropping.
    let _flushed = time::timeout(CLOSE_TIMEOUT, socket.flush()).await;
}

async fn close(socket: &mut WebSocket, code: u16, reason: &'static str) {
    let close = Message::Close(Some(CloseFrame {
        code,
        reason: reason.into(),
    }));
    let _ = time::timeout(CLOSE_TIMEOUT, socket.send(close)).await;
}

struct SessionClaim {
    sessions: Arc<Mutex<Sessions>>,
    id: ActorSession,
}

impl Drop for SessionClaim {
    fn drop(&mut self) {
        if let Ok(mut sessions) = self.sessions.lock() {
            sessions.release(self.id, Instant::now());
        }
    }
}

struct Connection {
    actor: Arc<dyn UiActor>,
    id: ActorSession,
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.actor.close(self.id);
    }
}

#[derive(Default)]
struct RateWindow(VecDeque<Instant>);

impl RateWindow {
    fn admit(&mut self, now: Instant) -> bool {
        while self
            .0
            .front()
            .is_some_and(|at| now.saturating_duration_since(*at) >= Duration::from_secs(1))
        {
            self.0.pop_front();
        }
        if self.0.len() >= REQUESTS_PER_SECOND {
            return false;
        }
        self.0.push_back(now);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_window_rolls_forward_after_one_second() {
        let start = Instant::now();
        let mut rate = RateWindow::default();
        for _ in 0..REQUESTS_PER_SECOND {
            assert!(rate.admit(start));
        }
        assert!(!rate.admit(start + Duration::from_millis(999)));
        assert!(rate.admit(start + Duration::from_secs(1)));
    }
}
