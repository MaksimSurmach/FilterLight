use crate::{MAX_JSON_BYTES, WebhookFault};
use fl_domain::ids::Game;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use std::{num::NonZeroU32, sync::Arc};

const MAX_TEMPLATE_DEPTH: usize = 64;

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ActionGame {
    Poe1,
    Poe2,
}

impl From<Game> for ActionGame {
    fn from(game: Game) -> Self {
        match game {
            Game::Poe1 => Self::Poe1,
            Game::Poe2 => Self::Poe2,
        }
    }
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ActionContext {
    pub zone: Option<String>,
    pub is_town: Option<bool>,
    pub is_hideout: Option<bool>,
}

/// Safe action projection assembled by the composition boundary from the normalized game event.
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ActionEvent {
    pub id: String,
    pub time: Option<String>,
    pub game: ActionGame,
    pub source: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub name: Option<String>,
    pub count: NonZeroU32,
    pub context: ActionContext,
    pub test: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(transparent)]
pub struct PayloadTemplate(pub Value);

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Params {
    #[serde(
        default,
        deserialize_with = "decode_template",
        skip_serializing_if = "Option::is_none"
    )]
    template: Option<PayloadTemplate>,
}

fn decode_template<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<PayloadTemplate>, D::Error> {
    PayloadTemplate::deserialize(deserializer).map(Some)
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Invocation {
    pub event: ActionEvent,
    params: Params,
}

impl Invocation {
    pub fn decode(encoded: &str) -> Result<Self, WebhookFault> {
        if encoded.len() > MAX_JSON_BYTES {
            return Err(WebhookFault::Payload);
        }
        serde_json::from_str(encoded).map_err(|_| WebhookFault::Payload)
    }

    pub fn body(&self) -> Result<Vec<u8>, WebhookFault> {
        let value = match &self.params.template {
            Some(template) => build_payload(template, &self.event)?,
            None => serde_json::to_value(&self.event).map_err(|_| WebhookFault::Payload)?,
        };
        let bytes = serde_json::to_vec(&value).map_err(|_| WebhookFault::Payload)?;
        if bytes.len() > MAX_JSON_BYTES {
            return Err(WebhookFault::Payload);
        }
        Ok(bytes)
    }
}

/// Turn the pipeline's declarative action parameters and normalized event into `Intent.params`.
pub fn encode_invocation(event: &ActionEvent, params_json: &str) -> Result<Arc<str>, WebhookFault> {
    if params_json.len() > MAX_JSON_BYTES {
        return Err(WebhookFault::Payload);
    }
    let params = serde_json::from_str(params_json).map_err(|_| WebhookFault::Payload)?;
    let invocation = Invocation {
        event: event.clone(),
        params,
    };
    let encoded = serde_json::to_string(&invocation).map_err(|_| WebhookFault::Payload)?;
    if encoded.len() > MAX_JSON_BYTES {
        return Err(WebhookFault::Payload);
    }
    Ok(encoded.into())
}

pub fn build_payload(
    template: &PayloadTemplate,
    event: &ActionEvent,
) -> Result<Value, WebhookFault> {
    let event = serde_json::to_value(event).map_err(|_| WebhookFault::Payload)?;
    let mut budget = MAX_JSON_BYTES;
    expand(&template.0, &event, 0, &mut budget)
}

fn expand(
    template: &Value,
    event: &Value,
    depth: usize,
    budget: &mut usize,
) -> Result<Value, WebhookFault> {
    if depth > MAX_TEMPLATE_DEPTH {
        return Err(WebhookFault::Payload);
    }
    match template {
        Value::Object(object) if object.contains_key("$event") => {
            if object.len() != 1 {
                return Err(WebhookFault::Payload);
            }
            let field = object["$event"].as_str().ok_or(WebhookFault::Payload)?;
            let pointer = match field {
                "id" => "/id",
                "time" => "/time",
                "game" => "/game",
                "source" => "/source",
                "type" => "/type",
                "name" => "/name",
                "count" => "/count",
                "test" => "/test",
                "context" => "/context",
                "context.zone" => "/context/zone",
                "context.isTown" => "/context/isTown",
                "context.isHideout" => "/context/isHideout",
                _ => return Err(WebhookFault::Payload),
            };
            let value = event.pointer(pointer).ok_or(WebhookFault::Payload)?;
            count_json(value, budget)?;
            Ok(value.clone())
        }
        Value::Object(object) => {
            consume(budget, 2)?;
            let mut result = Map::new();
            for (key, value) in object {
                consume(budget, key.len() + 4)?;
                result.insert(key.clone(), expand(value, event, depth + 1, budget)?);
            }
            Ok(Value::Object(result))
        }
        Value::Array(values) => {
            consume(budget, 2 + values.len())?;
            let expanded = values
                .iter()
                .map(|item| expand(item, event, depth + 1, budget))
                .collect::<Result<_, _>>()?;
            Ok(Value::Array(expanded))
        }
        literal => {
            count_json(literal, budget)?;
            Ok(literal.clone())
        }
    }
}

fn count_json(value: &Value, budget: &mut usize) -> Result<(), WebhookFault> {
    let bytes = serde_json::to_vec(value).map_err(|_| WebhookFault::Payload)?;
    consume(budget, bytes.len())
}

fn consume(budget: &mut usize, bytes: usize) -> Result<(), WebhookFault> {
    *budget = budget.checked_sub(bytes).ok_or(WebhookFault::Payload)?;
    Ok(())
}
