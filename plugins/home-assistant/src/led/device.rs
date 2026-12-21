use super::UNSUPPORTED;
use crate::{capability::light_available, input::Operation};
use fl_domain::action::PluginFault;
use serde::{Deserialize, de::IgnoredAny};
use serde_json::{Map, Value, json};
use std::time::Duration;

// Home Assistant's LightEntityFeature.TRANSITION covers both turn_on and turn_off.
const TRANSITION: u64 = 32;

#[derive(Deserialize)]
pub(crate) struct Device {
    pub(super) entity_id: String,
    pub(super) state: String,
    attributes: Attributes,
}

#[derive(Deserialize)]
struct Attributes {
    entity_id: Option<IgnoredAny>,
    supported_features: Option<u64>,
    supported_color_modes: Option<Vec<String>>,
    effect: Option<String>,
    color_mode: Option<String>,
    brightness: Option<u8>,
    rgb_color: Option<[u8; 3]>,
    rgbw_color: Option<[u8; 4]>,
    rgbww_color: Option<[u8; 5]>,
    hs_color: Option<[f64; 2]>,
    xy_color: Option<[f64; 2]>,
    color_temp_kelvin: Option<u16>,
}

pub(super) enum Power {
    On(Map<String, Value>),
    Off,
}

impl Power {
    pub fn operation(&self, entity: &str, transition: Option<Duration>) -> Option<Operation> {
        let (domain, _) = entity.split_once('.')?;
        let (service, mut data) = match self {
            Self::On(data) => ("turn_on", data.clone()),
            Self::Off => ("turn_off", Map::new()),
        };
        if let Some(duration) = transition {
            data.insert("transition".into(), json!(duration.as_secs_f64()));
        }
        Operation::entity_service(domain, service, entity, data)
    }
}

pub(crate) struct Capabilities {
    pub brightness: bool,
    pub color: bool,
    pub transition: bool,
}

pub(crate) enum Restriction {
    Group,
    Unavailable,
    Effect,
    UnknownMode,
}

impl Device {
    pub fn capabilities(&self) -> Result<Capabilities, Restriction> {
        if self.attributes.entity_id.is_some() {
            return Err(Restriction::Group);
        }
        if !light_available(&self.state) {
            return Err(Restriction::Unavailable);
        }
        if self.entity_id.starts_with("switch.") {
            return Ok(Capabilities {
                brightness: false,
                color: false,
                transition: false,
            });
        }
        // A WLED segment reports the static primary color as the "Solid" effect.
        if !matches!(
            self.attributes.effect.as_deref(),
            None | Some("off" | "Solid")
        ) {
            return Err(Restriction::Effect);
        }
        let modes = self
            .attributes
            .supported_color_modes
            .as_deref()
            .unwrap_or_default();
        let color = modes
            .iter()
            .any(|mode| matches!(mode.as_str(), "rgb" | "rgbw" | "rgbww" | "hs" | "xy"));
        let brightness = color
            || modes
                .iter()
                .any(|mode| matches!(mode.as_str(), "brightness" | "color_temp" | "white"));
        if !brightness && !modes.iter().any(|mode| mode == "onoff") {
            return Err(Restriction::UnknownMode);
        }
        let transition = brightness
            && self
                .attributes
                .supported_features
                .is_some_and(|bits| bits & TRANSITION != 0);
        Ok(Capabilities {
            brightness,
            color,
            transition,
        })
    }

    pub fn can_restore(&self) -> bool {
        self.restoration().is_ok()
    }

    pub(super) fn restoration(&self) -> Result<Power, PluginFault> {
        if self.state == "off" {
            // HA does not expose a restorable color while the entity is off.
            return Ok(Power::Off);
        }
        let attributes = &self.attributes;
        if self.entity_id.starts_with("switch.")
            || attributes
                .supported_color_modes
                .as_deref()
                .is_some_and(|modes| matches!(modes, [mode] if mode == "onoff"))
        {
            return Ok(Power::On(Map::new()));
        }
        let mode = attributes
            .color_mode
            .as_ref()
            .filter(|mode| {
                attributes
                    .supported_color_modes
                    .as_ref()
                    .is_some_and(|modes| modes.contains(mode))
            })
            .ok_or(UNSUPPORTED)?;
        let brightness = attributes
            .brightness
            .filter(|value| *value != 0)
            .ok_or(UNSUPPORTED)?;
        let (key, value) = match mode.as_str() {
            "brightness" => {
                return Ok(Power::On(Map::from_iter([(
                    "brightness".into(),
                    json!(brightness),
                )])));
            }
            "rgb" => ("rgb_color", json!(attributes.rgb_color.ok_or(UNSUPPORTED)?)),
            "rgbw" => (
                "rgbw_color",
                json!(attributes.rgbw_color.ok_or(UNSUPPORTED)?),
            ),
            "rgbww" => (
                "rgbww_color",
                json!(attributes.rgbww_color.ok_or(UNSUPPORTED)?),
            ),
            "hs" => {
                let [h, s] = attributes.hs_color.ok_or(UNSUPPORTED)?;
                if !(0.0..=360.0).contains(&h) || !(0.0..=100.0).contains(&s) {
                    return Err(UNSUPPORTED);
                }
                ("hs_color", json!([h, s]))
            }
            "xy" => {
                let [x, y] = attributes.xy_color.ok_or(UNSUPPORTED)?;
                if !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y) {
                    return Err(UNSUPPORTED);
                }
                ("xy_color", json!([x, y]))
            }
            "color_temp" => (
                "color_temp_kelvin",
                json!(
                    attributes
                        .color_temp_kelvin
                        .filter(|value| *value != 0)
                        .ok_or(UNSUPPORTED)?
                ),
            ),
            "white" => {
                return Ok(Power::On(Map::from_iter([(
                    "white".into(),
                    json!(brightness),
                )])));
            }
            _ => return Err(UNSUPPORTED),
        };
        Ok(Power::On(Map::from_iter([
            ("brightness".into(), json!(brightness)),
            (key.into(), value),
        ])))
    }
}
