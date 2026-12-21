use crate::{
    BAD_EVIDENCE,
    capability::{ServiceInventory, has_native_flash, light_available},
    input::single_entity,
    led::{Device, Restriction},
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
    power: bool,
    brightness: bool,
    transition: bool,
    color: bool,
    restore: bool,
    flash: bool,
    reason: &'static str,
}

impl Entity<'_> {
    fn usable(&self) -> bool {
        self.power || self.flash || matches!(self.reason, "scene" | "script")
    }

    fn lighting_hint(&self) -> bool {
        let name = self.name.to_ascii_lowercase();
        ["miboxer", "wled", "hue", "openrgb"]
            .iter()
            .any(|hint| self.entity_id.contains(hint) || name.contains(hint))
    }
}

pub(super) fn project(services: &[u8], states: &[u8]) -> Result<Value, PluginFault> {
    let services = ServiceInventory::parse(services)?;
    let light_on = services.contains("light", "turn_on");
    let light_off = services.contains("light", "turn_off");
    let switch_ready =
        services.contains("switch", "turn_on") && services.contains("switch", "turn_off");
    let states: Vec<Value> = serde_json::from_slice(states).map_err(|_| BAD_EVIDENCE)?;
    let mut entities = Vec::new();
    let mut seen = BTreeSet::new();

    for state in &states {
        let Some(entity_id) = state.get("entity_id").and_then(Value::as_str) else {
            continue;
        };
        let kind = if single_entity(entity_id, "light") {
            "light"
        } else if single_entity(entity_id, "switch") {
            "switch"
        } else if single_entity(entity_id, "scene") {
            "scene"
        } else if single_entity(entity_id, "script") {
            "script"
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
            power: false,
            brightness: false,
            transition: false,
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
            if matches!(kind, "scene" | "script") {
                // A never-activated scene can report "unknown" and still be callable.
                row.available = if kind == "scene" {
                    power != "unavailable"
                } else {
                    light_available(power)
                };
                row.reason = match (row.available, services.contains(kind, "turn_on")) {
                    (false, _) => "unavailable",
                    (true, false) => "services",
                    (true, true) => kind,
                };
            } else {
                row.available = light_available(power);
                row.flash = kind == "light" && light_on && has_native_flash(state, entity_id);
                let ready = if kind == "switch" {
                    switch_ready
                } else {
                    light_on && light_off
                };
                row.reason = device_reason(state, &mut row, ready);
            }
        }
        entities.push(row);
    }

    entities.sort_by_cached_key(|row| (!row.lighting_hint(), !row.usable(), row.entity_id));
    let truncated = entities.len() > MAX_ENTITIES;
    entities.truncate(MAX_ENTITIES);
    serde_json::to_value(Inventory {
        entities,
        truncated,
    })
    .map_err(|_| BAD_EVIDENCE)
}

fn device_reason(state: &Value, row: &mut Entity<'_>, services_ready: bool) -> &'static str {
    if !row.available {
        return "unavailable";
    }
    let Ok(device) = Device::deserialize(state) else {
        return "unknown";
    };
    match device.capabilities() {
        Err(Restriction::Group) => "group",
        Err(Restriction::Unavailable) => "unavailable",
        Err(Restriction::Effect) => "effect",
        Err(Restriction::UnknownMode) => "color",
        Ok(_) if !services_ready => "services",
        Ok(capabilities) => {
            row.power = true;
            row.color = capabilities.color;
            row.brightness = capabilities.brightness;
            row.transition = capabilities.transition;
            row.restore = device.can_restore();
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
