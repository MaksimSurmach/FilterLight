//! Sequential OBS WebSocket v5 RPC. Only accept replies to the outstanding request.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use futures_util::{SinkExt, StreamExt};
use sha2::{Digest, Sha256};
use std::net::Ipv4Addr;
use tokio::net::TcpStream;
use tokio_tungstenite::{
    WebSocketStream, client_async_with_config,
    tungstenite::{Message, protocol::WebSocketConfig},
};
use zeroize::Zeroizing;

pub(super) struct Session {
    socket: WebSocketStream<TcpStream>,
    sequence: u32,
}

impl Session {
    pub async fn open(port: u16, password: SecretLease) -> Result<Self, PluginFault> {
        let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
            .await
            .map_err(|_| UNAVAILABLE)?;
        let config = WebSocketConfig::default()
            .max_frame_size(Some(262144))
            .max_message_size(Some(262144));
        let (socket, _) =
            client_async_with_config(format!("ws://127.0.0.1:{port}"), stream, Some(config))
                .await
                .map_err(|_| UNAVAILABLE)?;
        let mut session = Self {
            socket,
            sequence: 0,
        };
        let hello = session.receive(0).await?;
        if hello["rpcVersion"].as_u64().unwrap_or_default() < 1 {
            return Err(UNAVAILABLE);
        }
        let auth = &hello["authentication"];
        let token = |key: &str| {
            auth[key]
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 256)
                .ok_or(AUTH)
        };
        if password.expose().is_empty() {
            return Err(AUTH);
        }
        let digest = |data: &[u8], suffix: &str| {
            STANDARD.encode(
                Sha256::new()
                    .chain_update(data)
                    .chain_update(suffix)
                    .finalize(),
            )
        };
        let secret = Zeroizing::new(digest(password.expose(), token("salt")?));
        drop(password);
        let response = digest(secret.as_bytes(), token("challenge")?);
        drop(secret);
        session.send(json!({"op":1,"d":{"rpcVersion":1,"eventSubscriptions":0,"authentication":response}})).await?;
        if session.receive(2).await?["negotiatedRpcVersion"] != 1 {
            return Err(UNAVAILABLE);
        }
        Ok(session)
    }

    async fn receive(&mut self, op: u8) -> Result<Value, PluginFault> {
        loop {
            match self.socket.next().await {
                Some(Ok(Message::Text(text))) => {
                    let mut msg: Value = serde_json::from_str(&text).map_err(|_| UNAVAILABLE)?;
                    if msg["op"] != op || !msg["d"].is_object() {
                        return Err(UNAVAILABLE);
                    }
                    return Ok(msg["d"].take());
                }
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                Some(Ok(Message::Close(Some(frame)))) if u16::from(frame.code) == 4009 => {
                    return Err(AUTH);
                }
                _ => return Err(UNAVAILABLE),
            }
        }
    }

    async fn send(&mut self, data: Value) -> ProbeResult {
        self.socket
            .send(Message::Text(data.to_string().into()))
            .await
            .map_err(|_| UNAVAILABLE)
    }

    pub async fn call(&mut self, method: &str, data: Value) -> Result<Value, PluginFault> {
        self.sequence += 1;
        let id = self.sequence.to_string();
        self.send(json!({"op":6,"d":{"requestType":method,"requestId":id,"requestData":data}}))
            .await?;
        let mut response = self.receive(7).await?;
        if response["requestType"] != method || response["requestId"] != id {
            return Err(UNAVAILABLE);
        }
        let status = &response["requestStatus"];
        match (status["result"].as_bool(), status["code"].as_u64()) {
            (Some(true), Some(100)) => Ok(response
                .get_mut("responseData")
                .map_or(Value::Null, Value::take)),
            (Some(false), Some(600)) => Err(MISSING),
            (Some(false), Some(501 | 604))
                if matches!(method, "SaveReplayBuffer" | "GetReplayBufferStatus") =>
            {
                Err(INACTIVE)
            }
            _ => Err(UNAVAILABLE),
        }
    }
}
