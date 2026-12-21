use crate::{
    BAD_EVIDENCE,
    capability::{ServiceInventory, has_native_flash, light_available},
    input::single_entity,
    led::{ColorRestriction, Light},
};
use fl_domain::action::PluginFault;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;

const MAX_ENTITIES: usize = 100;
const MAX_NAME_BYTES: usize = 96;

#[derive(Serialize)]
struct Inventory<'a> {
    entities: Vec<Entity<'a>>,
    truncated: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Entity<'a> {
    entity_id: &'a str,
    name: &'a str,
    kind: &'static str,
    available: bool,
    color: bool,
    restore: bool,
    flash: bool,
    reason: &'static str,
}

impl Entity<'_> {
    fn usable(&self) -> bool {
        self.color || self.flash || self.reason == "scene"
    }

    fn miboxer_hint(&self) -> bool {
        self.entity_id.contains("miboxer") || self.name.to_ascii_lowercase().contains("miboxer")
    }
}

pub(super) fn project(services: &[u8], states: &[u8]) -> Result<Value, PluginFault> {
    let services = ServiceInventory::parse(services)?;
    let light_on = services.contains("light", "turn_on");
    let light_off = services.contains("light", "turn_off");
    let scene_on = services.contains("scene", "turn_on");
    let states: Vec<Value> = serde_json::from_slice(states).map_err(|_| BAD_EVIDENCE)?;
    let mut entities = Vec::new();
    let mut seen = BTreeSet::new();

    for state in &states {
        let Some(entity_id) = state.get("entity_id").and_then(Value::as_str) else {
            continue;
        };
        let kind = if single_entity(entity_id, "light") {
            "light"
        } else if single_entity(entity_id, "scene") {
            "scene"
        } else {
            continue;
        };
        if !seen.insert(entity_id) {
            return Err(BAD_EVIDENCE);
        }
        let mut row = Entity {
            entity_id,
            name: display_name(state, entity_id),
            kind,
            available: false,
            color: false,
            restore: false,
            flash: false,
            reason: "unknown",
        };
        if let Some(power) = state
            .get("state")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            if kind == "scene" {
                // A never-activated scene can report "unknown" and still be callable.
                row.available = power != "unavailable";
                row.reason = match (row.available, scene_on) {
                    (false, _) => "unavailable",
                    (true, false) => "services",
                    (true, true) => "scene",
                };
            } else {
                row.available = light_available(power);
                row.flash = light_on && has_native_flash(state, entity_id);
                row.reason = light_reason(state, &mut row, light_on && light_off);
            }
        }
        entities.push(row);
    }

    entities.sort_by_cached_key(|row| (!row.miboxer_hint(), !row.usable(), row.entity_id));
    let truncated = entities.len() > MAX_ENTITIES;
    entities.truncate(MAX_ENTITIES);
    serde_json::to_value(Inventory {
        entities,
        truncated,
    })
    .map_err(|_| BAD_EVIDENCE)
}

fn light_reason(state: &Value, row: &mut Entity<'_>, services_ready: bool) -> &'static str {
    if !row.available {
        return "unavailable";
    }
    let Ok(light) = Light::deserialize(state) else {
        return "unknown";
    };
    match light.color() {
        Err(ColorRestriction::Group) => "group",
        Err(ColorRestriction::Unavailable) => "unavailable",
        Err(ColorRestriction::Effect) => "effect",
        Err(ColorRestriction::Color) => "color",
        Ok(()) if !services_ready => "services",
        Ok(()) => {
            row.color = true;
            row.restore = light.can_restore();
            if row.restore { "ready" } else { "restore" }
        }
    }
}

fn display_name<'a>(state: &'a Value, entity_id: &'a str) -> &'a str {
    let name = state
        .pointer("/attributes/friendly_name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty() && !name.contains("://"))
        .filter(|name| {
            !name.chars().any(|c| {
                c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            })
        })
        .unwrap_or(entity_id);
    let mut end = name.len().min(MAX_NAME_BYTES);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    name[..end].trim_end()
}
