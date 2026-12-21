use crate::{HaTransportFault as Fault, inventory::safe_label, transport::valid_token};
use fl_domain::ids::SecretLease;
use futures_util::{SinkExt, StreamExt};
use reqwest::Url;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use tokio::net::TcpStream;
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, client_async_tls_with_config,
    tungstenite::{Message, protocol::WebSocketConfig},
};

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;
const INVALID: Fault = Fault::InvalidEvidence;
const LIMIT: usize = 1024 * 1024;

#[derive(Deserialize)]
struct Entity {
    entity_id: String,
    device_id: Option<String>,
    area_id: Option<String>,
}
#[derive(Deserialize)]
struct Device {
    id: String,
    name_by_user: Option<String>,
    name: Option<String>,
    model: Option<String>,
    manufacturer: Option<String>,
    area_id: Option<String>,
}
#[derive(Deserialize)]
struct Area {
    area_id: String,
    name: String,
}

#[derive(Deserialize)]
struct Response<T> {
    #[serde(rename = "type")]
    kind: String,
    id: Option<u32>,
    success: Option<bool>,
    result: Option<Vec<T>>,
}

async fn read<T: DeserializeOwned>(ws: &mut Socket) -> Result<Response<T>, Fault> {
    for _ in 0..8 {
        match ws.next().await.ok_or(INVALID)?.map_err(|_| INVALID)? {
            Message::Text(body) => return serde_json::from_str(&body).map_err(|_| INVALID),
            Message::Ping(_) | Message::Pong(_) => continue,
            _ => return Err(INVALID),
        }
    }
    Err(INVALID)
}

async fn list<T: DeserializeOwned>(ws: &mut Socket, id: u32, kind: &str) -> Result<Vec<T>, Fault> {
    ws.send(Message::text(json!({"type":kind,"id":id}).to_string()))
        .await
        .map_err(|_| INVALID)?;
    let response = read(ws).await?;
    if response.kind != "result" || response.id != Some(id) || response.success != Some(true) {
        return Err(INVALID);
    }
    response.result.ok_or(INVALID)
}

fn endpoint(mut url: Url) -> Result<Url, Fault> {
    let scheme = match url.scheme() {
        "https" => "wss",
        "http" => "ws",
        _ => return Err(Fault::InvalidRequest),
    };
    url.set_scheme(scheme).map_err(|_| Fault::InvalidRequest)?;
    url.path_segments_mut()
        .map_err(|_| Fault::InvalidRequest)?
        .pop_if_empty()
        .extend(["api", "websocket"]);
    Ok(url)
}

pub(super) async fn load(base: Url, token: SecretLease) -> Result<Value, Fault> {
    if !valid_token(&token) {
        return Err(Fault::InvalidRequest);
    }
    let url = endpoint(base)?;
    let host = url.host_str().ok_or(INVALID)?.trim_matches(['[', ']']);
    let stream = TcpStream::connect((host, url.port_or_known_default().ok_or(INVALID)?))
        .await
        .map_err(|_| Fault::Connect)?;
    let config = WebSocketConfig::default()
        .max_message_size(Some(LIMIT))
        .max_frame_size(Some(LIMIT));
    // A single handshake on this socket. Native TLS verifies WSS, redirects are rejected.
    let (mut ws, _) = client_async_tls_with_config(url.as_str(), stream, Some(config), None)
        .await
        .map_err(|_| Fault::Connect)?;
    if read::<()>(&mut ws).await?.kind != "auth_required" {
        return Err(INVALID);
    }
    let access = std::str::from_utf8(token.expose()).map_err(|_| Fault::InvalidRequest)?;
    ws.send(Message::text(
        json!({"type":"auth","access_token":access}).to_string(),
    ))
    .await
    .map_err(|_| INVALID)?;
    drop(token);
    if read::<()>(&mut ws).await?.kind != "auth_ok" {
        return Err(INVALID);
    }
    let entities: Vec<Entity> = list(&mut ws, 1, "config/entity_registry/list").await?;
    let devices: Vec<Device> = list(&mut ws, 2, "config/device_registry/list").await?;
    let areas: Vec<Area> = list(&mut ws, 3, "config/area_registry/list").await?;
    let devices: BTreeMap<_, _> = devices.iter().map(|d| (&d.id, d)).collect();
    let areas: BTreeMap<_, _> = areas
        .iter()
        .map(|a| (&a.area_id, a.name.as_str()))
        .collect();
    let mut metadata = json!({});
    for entity in entities {
        let device = entity.device_id.as_ref().and_then(|id| devices.get(id));
        let area = entity
            .area_id
            .as_ref()
            .or_else(|| device.and_then(|d| d.area_id.as_ref()))
            .and_then(|id| areas.get(id).copied());
        for (key, value) in [
            ("area", area),
            (
                "deviceName",
                device.and_then(|d| d.name_by_user.as_deref().or(d.name.as_deref())),
            ),
            (
                "manufacturer",
                device.and_then(|d| d.manufacturer.as_deref()),
            ),
            ("model", device.and_then(|d| d.model.as_deref())),
        ] {
            if let Some(label) = safe_label(value) {
                metadata[&entity.entity_id][key] = label.into();
            }
        }
    }
    Ok(metadata)
}

pub(super) fn merge(inventory: &mut Value, metadata: Value) {
    // Stay below the 64 KiB RPC envelope even for heavily escaped labels.
    let mut remaining = (60usize * 1024).saturating_sub(inventory.to_string().len());
    if let Some(rows) = inventory["entities"].as_array_mut() {
        for row in rows {
            let Some(details) = row["entityId"].as_str().and_then(|id| metadata.get(id)) else {
                continue;
            };
            let size = details.to_string().len();
            if size <= remaining
                && let (Some(row), Some(fields)) = (row.as_object_mut(), details.as_object())
            {
                row.extend(fields.clone());
                remaining -= size;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn registry_preserves_secure_origin_and_proxy_path() {
        let url = Url::parse("https://example.test:8123/ha/").unwrap();
        assert_eq!(
            endpoint(url).unwrap().as_str(),
            "wss://example.test:8123/ha/api/websocket"
        );
    }
}
