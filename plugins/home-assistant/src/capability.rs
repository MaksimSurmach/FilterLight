use crate::{
    BAD_EVIDENCE, FLASH_UNSUPPORTED, LIGHT_UNAVAILABLE,
    input::{CALL_SERVICE, entity_id},
};
use fl_domain::{
    action::{
        BoundAction, CapabilityEvidence, CapabilitySnapshot, EntityDescriptor, PluginFault,
        SchemaDocument, TargetHandle,
    },
    ids::{ActionId, EntityId, ResourceKey, Revision},
    time::MonoTime,
};
use reqwest::Url;
use serde::{Deserialize, de::IgnoredAny};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    time::Duration,
};

// Home Assistant's LightEntityFeature.FLASH. A service name alone is insufficient evidence.
const LIGHT_FLASH: u64 = 8;
const EVIDENCE_LIFETIME: Duration = Duration::from_secs(60);

#[derive(Deserialize)]
struct Services {
    domain: String,
    services: BTreeMap<String, IgnoredAny>,
}

#[derive(Deserialize)]
struct State {
    entity_id: String,
    attributes: Attributes,
}

#[derive(Deserialize)]
struct Attributes {
    supported_features: Option<u64>,
    // Home Assistant light groups expose their member entity IDs here.
    entity_id: Option<IgnoredAny>,
}

impl Attributes {
    fn supports_flash(&self) -> bool {
        self.supported_features
            .is_some_and(|bits| bits & LIGHT_FLASH != 0)
    }
}

pub(crate) fn require_native_flash(bytes: &[u8], entity: &str) -> Result<(), PluginFault> {
    #[derive(Deserialize)]
    struct LightState {
        entity_id: String,
        state: String,
        attributes: Attributes,
    }

    let light: LightState = serde_json::from_slice(bytes).map_err(|_| BAD_EVIDENCE)?;
    if light.entity_id != entity || light.attributes.entity_id.is_some() {
        return Err(FLASH_UNSUPPORTED);
    }
    if !matches!(light.state.as_str(), "on" | "off") {
        return Err(LIGHT_UNAVAILABLE);
    }
    if !light.attributes.supports_flash() {
        return Err(FLASH_UNSUPPORTED);
    }
    Ok(())
}

pub(crate) fn has_service(bytes: &[u8], domain: &str, service: &str) -> Result<bool, PluginFault> {
    let services: Vec<Services> = serde_json::from_slice(bytes).map_err(|_| BAD_EVIDENCE)?;
    Ok(services
        .iter()
        .any(|entry| entry.domain == domain && entry.services.contains_key(service)))
}

pub(crate) fn snapshot(
    target: TargetHandle,
    base: &Url,
    revision: Revision,
    now: MonoTime,
    services: &[u8],
    states: &[u8],
) -> Result<CapabilitySnapshot, PluginFault> {
    let turn_on = has_service(services, "light", "turn_on")?;
    let states: Vec<State> = serde_json::from_slice(states).map_err(|_| BAD_EVIDENCE)?;
    let mut lights = BTreeMap::new();
    for state in states
        .into_iter()
        .filter(|state| state.entity_id.starts_with("light.") && entity_id(&state.entity_id))
    {
        let supports_flash = state.attributes.supports_flash();
        if lights.insert(state.entity_id, supports_flash).is_some() {
            return Err(BAD_EVIDENCE);
        }
    }
    let entities = lights
        .keys()
        .map(|name| EntityDescriptor {
            id: EntityId(name.clone()),
            name: name.clone(),
        })
        .collect();
    let actions = if turn_on {
        lights
            .into_iter()
            .map(|(name, flash)| light_action(base, name, flash))
            .collect()
    } else {
        Vec::new()
    };
    Ok(CapabilitySnapshot {
        target,
        revision,
        entities,
        actions,
        valid_until: Some(now.after(EVIDENCE_LIFETIME)),
    })
}

fn light_action(base: &Url, entity: String, flash: bool) -> BoundAction {
    let flash = if flash {
        json!({"enum":["short", "long"]})
    } else {
        Value::Bool(false)
    };
    let constraints = json!({
        "type": "object",
        "required": ["domain", "service", "entityId"],
        "properties": {
            "domain": {"const":"light"},
            "service": {"const":"turn_on"},
            "entityId": {"const":entity},
            "data": {"type":"object", "properties": {"flash":flash}}
        }
    });
    let mut identity = DefaultHasher::new();
    (base.as_str().trim_end_matches('/'), &entity).hash(&mut identity);
    BoundAction {
        action: ActionId(CALL_SERVICE.into()),
        entity: Some(EntityId(entity)),
        resource_key: ResourceKey(format!("ha:{:016x}", identity.finish())),
        constraints: SchemaDocument(constraints.to_string().into()),
        evidence: CapabilityEvidence::Observed,
    }
}
