use crate::{
    BrokerSettings, DeliveryQos, MAX_INPUT_BYTES, MIBOXER_BLINK_ACTION, MqttFault, PUBLISH_ACTION,
    PublishRequest,
};
use fl_domain::{
    action::{FieldViolation, ValidateContext},
    ids::{EventId, SecretRef},
    time::MonoTime,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{net::IpAddr, path::PathBuf, sync::Arc, time::Duration};

const MAX_TOPIC_BYTES: usize = 1024;

#[derive(Clone)]
pub(crate) struct TargetSettings {
    pub broker: BrokerSettings,
    pub password: Option<SecretRef>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Config {
    broker: String,
    port: Option<u16>,
    #[serde(default)]
    tls: bool,
    ca_path: Option<PathBuf>,
    client_id: Option<String>,
    username: Option<String>,
    keepalive_sec: Option<u64>,
}

impl TargetSettings {
    pub fn parse(ctx: &ValidateContext, generated_id: String) -> Result<Self, FieldViolation> {
        if ctx.config.len() > MAX_INPUT_BYTES {
            return Err(violation("config"));
        }
        let config: Config = serde_json::from_str(&ctx.config).map_err(|_| violation("config"))?;
        let host = host(&config.broker).ok_or_else(|| violation("config.broker"))?;
        let port = config.port.unwrap_or(if config.tls { 8883 } else { 1883 });
        if port == 0 {
            return Err(violation("config.port"));
        }
        if config
            .ca_path
            .as_ref()
            .is_some_and(|path| !config.tls || !path.is_absolute())
        {
            return Err(violation("config.caPath"));
        }
        let client_id = config.client_id.unwrap_or(generated_id);
        if !valid_text(&client_id, 128) || client_id.starts_with(' ') {
            return Err(violation("config.clientId"));
        }
        if config
            .username
            .as_ref()
            .is_some_and(|name| !valid_text(name, 1024))
        {
            return Err(violation("config.username"));
        }
        if ctx.references.keys().any(|name| name != "password") {
            return Err(violation("secrets"));
        }
        let password = ctx.references.get("password").cloned();
        if password.is_some() && config.username.is_none() {
            return Err(violation("config.username"));
        }
        let keepalive = config.keepalive_sec.unwrap_or(30);
        if !(10..=300).contains(&keepalive) {
            return Err(violation("config.keepaliveSec"));
        }
        Ok(Self {
            broker: BrokerSettings {
                host,
                port,
                tls: config.tls,
                ca_path: config.ca_path,
                client_id,
                username: config.username,
                keepalive: Duration::from_secs(keepalive),
            },
            password,
        })
    }
}

fn host(input: &str) -> Option<String> {
    if input.len() > 253 {
        return None;
    }
    let raw = input
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
        .unwrap_or(input);
    if let Ok(ip) = raw.parse::<IpAddr>() {
        return Some(ip.to_string());
    }
    let labels = input.strip_suffix('.').unwrap_or(input);
    let valid_dns = labels.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && label
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
            && label
                .as_bytes()
                .last()
                .is_some_and(u8::is_ascii_alphanumeric)
            && label
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    });
    valid_dns.then(|| input.to_ascii_lowercase())
}

fn valid_text(value: &str, max_bytes: usize) -> bool {
    !value.is_empty() && value.len() <= max_bytes && !value.chars().any(|c| c.is_control())
}

fn violation(path: &'static str) -> FieldViolation {
    FieldViolation {
        path: path.into(),
        code: crate::MQTT_INVALID_CONFIG.0.0,
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PublishParams {
    topic: String,
    payload: Value,
    #[serde(default)]
    qos: u8,
    #[serde(default)]
    retain: bool,
}

impl PublishParams {
    fn validate(&self) -> Result<DeliveryQos, MqttFault> {
        if !valid_text(&self.topic, MAX_TOPIC_BYTES) || self.topic.contains(['+', '#']) {
            return Err(MqttFault::Invalid);
        }
        match self.qos {
            0 => Ok(DeliveryQos::AtMostOnce),
            1 => Ok(DeliveryQos::AtLeastOnce),
            _ => Err(MqttFault::Invalid),
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct MiboxerBlinkParams {
    device: String,
}

impl MiboxerBlinkParams {
    fn validate(&self) -> Result<(), MqttFault> {
        let (first, rest) = self
            .device
            .as_bytes()
            .split_first()
            .ok_or(MqttFault::Invalid)?;
        if self.device.len() > 64
            || !first.is_ascii_alphanumeric()
            || !rest
                .iter()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
            || ["bridge", "all"]
                .iter()
                .any(|reserved| self.device.eq_ignore_ascii_case(reserved))
        {
            return Err(MqttFault::Invalid);
        }
        Ok(())
    }
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum Params {
    Publish(PublishParams),
    MiboxerBlink(MiboxerBlinkParams),
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Invocation {
    event_id: u64,
    params: Params,
}

/// Attach the normalized source event identity at the composition boundary.
/// Keep its value separate from the configured topic and subscriber payload.
pub fn encode_invocation(event_id: EventId, params_json: &str) -> Result<Arc<str>, MqttFault> {
    if params_json.len() > MAX_INPUT_BYTES {
        return Err(MqttFault::Invalid);
    }
    let params = serde_json::from_str(params_json).map_err(|_| MqttFault::Invalid)?;
    match &params {
        Params::Publish(params) => params.validate().map(|_| ())?,
        Params::MiboxerBlink(params) => params.validate()?,
    }
    let encoded = serde_json::to_string(&Invocation {
        event_id: event_id.0,
        params,
    })
    .map_err(|_| MqttFault::Invalid)?;
    if encoded.len() > MAX_INPUT_BYTES {
        return Err(MqttFault::Invalid);
    }
    Ok(encoded.into())
}

pub(crate) fn decode_invocation(
    action: &str,
    value: &str,
    deadline: MonoTime,
) -> Result<PublishRequest, MqttFault> {
    if value.len() > MAX_INPUT_BYTES {
        return Err(MqttFault::Invalid);
    }
    let Invocation { event_id, params } =
        serde_json::from_str(value).map_err(|_| MqttFault::Invalid)?;
    let (topic, payload, qos, retain) = match (action, params) {
        (PUBLISH_ACTION, Params::Publish(params)) => {
            let qos = params.validate()?;
            let payload = match params.payload {
                Value::String(text) => text.into_bytes(),
                value => serde_json::to_vec(&value).map_err(|_| MqttFault::Invalid)?,
            };
            (params.topic, payload, qos, params.retain)
        }
        (MIBOXER_BLINK_ACTION, Params::MiboxerBlink(params)) => {
            params.validate()?;
            (
                format!("zigbee2mqtt/{}/set", params.device),
                br#"{"effect":"blink"}"#.to_vec(),
                DeliveryQos::AtMostOnce,
                false,
            )
        }
        _ => return Err(MqttFault::Invalid),
    };
    Ok(PublishRequest {
        event_id: EventId(event_id),
        deadline,
        topic,
        payload,
        qos,
        retain,
    })
}
