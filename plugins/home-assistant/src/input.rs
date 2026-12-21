use crate::{HA_INVALID_CONFIG, HaMethod, HaRequest};
use fl_domain::{
    action::{FieldViolation, PluginFault, ValidateContext},
    ids::{SecretLease, SecretRef},
};
use reqwest::Url;
use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value};
use std::time::Duration;

const MAX_CONFIG_BYTES: usize = 4096;
pub(crate) const MAX_ACTION_BYTES: usize = 64 * 1024;
pub(crate) const FIRE_EVENT: &str = "fire_event";
pub(crate) const CALL_SERVICE: &str = "call_service";
pub(crate) const MIBOXER_FLASH: &str = "miboxer_flash";
pub(crate) const MIBOXER_SCENE: &str = "miboxer_scene";

pub(crate) struct Settings {
    pub base: Url,
    pub token: SecretRef,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    url: String,
}

impl Settings {
    pub fn parse(ctx: &ValidateContext) -> Result<Self, FieldViolation> {
        if ctx.config.len() > MAX_CONFIG_BYTES {
            return Err(violation("/config"));
        }
        let config: Config = serde_json::from_str(&ctx.config).map_err(|_| violation("/config"))?;
        let base = base_url(&config.url).ok_or_else(|| violation("/config/url"))?;
        let token = ctx
            .references
            .get("token")
            .filter(|_| ctx.references.len() == 1)
            .cloned()
            .ok_or_else(|| violation("/secrets/token"))?;
        Ok(Self { base, token })
    }
}

fn base_url(value: &str) -> Option<Url> {
    let authority = value
        .strip_prefix("https://")
        .or_else(|| value.strip_prefix("http://"))?
        .split(['/', '?', '#'])
        .next()?;
    if authority.is_empty()
        || authority.contains('@')
        || value.contains('\\')
        || value
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
    {
        return None;
    }
    let url = Url::parse(value).ok()?;
    (url.has_host() && url.port() != Some(0) && url.query().is_none() && url.fragment().is_none())
        .then_some(url)
}

fn violation(path: &str) -> FieldViolation {
    FieldViolation {
        path: path.into(),
        code: HA_INVALID_CONFIG.0.0,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Event {
    event: String,
    #[serde(default)]
    data: Map<String, Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ServiceCall {
    domain: String,
    service: String,
    #[serde(default, deserialize_with = "decode_entity")]
    entity_id: Option<String>,
    #[serde(default)]
    data: Map<String, Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SingleEntity {
    entity_id: String,
}

impl SingleEntity {
    fn parse(params: &str, domain: &str) -> Option<String> {
        let Self { entity_id } = serde_json::from_str(params).ok()?;
        single_entity(&entity_id, domain).then_some(entity_id)
    }
}

fn decode_entity<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    String::deserialize(deserializer).map(Some)
}

pub(crate) enum Operation {
    Status,
    Services,
    States,
    State {
        entity: String,
        not_found: PluginFault,
    },
    MiBoxerFlash {
        entity: String,
    },
    FireEvent {
        event: String,
        data: Vec<u8>,
    },
    CallService {
        domain: String,
        service: String,
        data: Vec<u8>,
    },
}

impl Operation {
    pub fn action(action: &str, params: &str) -> Option<Self> {
        if params.len() > MAX_ACTION_BYTES {
            return None;
        }
        match action {
            FIRE_EVENT => {
                let Event { event, data } = serde_json::from_str(params).ok()?;
                event_name(&event).then_some(Self::FireEvent {
                    event,
                    data: encode(data)?,
                })
            }
            CALL_SERVICE => {
                let ServiceCall {
                    domain,
                    service,
                    entity_id: entity,
                    mut data,
                } = serde_json::from_str(params).ok()?;
                if !identifier(&domain) || !identifier(&service) {
                    return None;
                }
                if let Some(entity) = entity
                    && (!entity_id(&entity)
                        || data
                            .insert("entity_id".into(), Value::String(entity))
                            .is_some())
                {
                    return None;
                }
                Some(Self::CallService {
                    domain,
                    service,
                    data: encode(data)?,
                })
            }
            MIBOXER_FLASH => {
                let entity = SingleEntity::parse(params, "light")?;
                Some(Self::MiBoxerFlash { entity })
            }
            MIBOXER_SCENE => {
                let entity = SingleEntity::parse(params, "scene")?;
                Self::entity_service("scene", "turn_on", &entity, Map::new())
            }
            _ => None,
        }
    }

    pub fn short_light_flash(entity: String) -> Option<Self> {
        let data = Map::from_iter([("flash".into(), Value::String("short".into()))]);
        Self::entity_service("light", "turn_on", &entity, data)
    }

    pub fn entity_service(
        domain: &str,
        service: &str,
        entity: &str,
        mut data: Map<String, Value>,
    ) -> Option<Self> {
        data.insert("entity_id".into(), Value::String(entity.into()));
        Some(Self::CallService {
            domain: domain.into(),
            service: service.into(),
            data: encode(data)?,
        })
    }

    pub fn request(self, base: &Url, token: SecretLease, timeout: Duration) -> Option<HaRequest> {
        let mut url = base.clone();
        let mut segments = url.path_segments_mut().ok()?;
        segments.pop_if_empty().push("api");
        let (body, response_limit) = match self {
            Self::Status => {
                segments.push("");
                (None, 1024)
            }
            Self::Services => {
                segments.push("services");
                (None, 1024 * 1024)
            }
            Self::States => {
                segments.push("states");
                (None, 1024 * 1024)
            }
            Self::State { entity, .. } => {
                segments.extend(["states", &entity]);
                (None, 16 * 1024)
            }
            Self::MiBoxerFlash { .. } => return None,
            Self::FireEvent { event, data } => {
                segments.extend(["events", &event]);
                (Some(data), 0)
            }
            Self::CallService {
                domain,
                service,
                data,
            } => {
                segments.extend(["services", &domain, &service]);
                (Some(data), 0)
            }
        };
        drop(segments);
        let method = if body.is_some() {
            HaMethod::Post
        } else {
            HaMethod::Get
        };
        Some(HaRequest {
            method,
            url,
            token,
            body,
            timeout,
            response_limit,
        })
    }
}

pub(super) fn identifier(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 128
        && text
            .bytes()
            .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'_'))
}

fn event_name(text: &str) -> bool {
    text.len() <= 128
        && text
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
}

pub(crate) fn entity_id(text: &str) -> bool {
    text.split_once('.')
        .is_some_and(|(domain, object)| identifier(domain) && identifier(object))
}

pub(crate) fn single_entity(text: &str, domain: &str) -> bool {
    text.split_once('.').is_some_and(|(actual_domain, object)| {
        actual_domain == domain && identifier(object) && object != "all"
    })
}

fn encode(data: Map<String, Value>) -> Option<Vec<u8>> {
    let body = serde_json::to_vec(&data).ok()?;
    (body.len() <= MAX_ACTION_BYTES).then_some(body)
}
