use crate::{
    BAD_EVIDENCE, HA_LED_RESTORE_FAILED, HA_LED_UNSUPPORTED, HaTransport, INVALID_CONFIGURATION,
    LIGHT_UNAVAILABLE, TIMED_OUT, Target, Worker,
    capability::light_available,
    input::{MAX_ACTION_BYTES, Operation, single_entity},
    status, transport_fault,
};
use fl_domain::{
    action::{Delivery, Execution, FaultKind, PluginFault},
    time::MonoTime,
};
use serde::{Deserialize, de::IgnoredAny};
use serde_json::{Map, Value, json};
use std::time::Duration;

pub(super) const ACTION: &str = "led_flash";
const UNSUPPORTED: PluginFault = PluginFault {
    kind: FaultKind::Unsupported,
    code: HA_LED_UNSUPPORTED.0,
};
const RESTORE_FAILED: PluginFault = PluginFault {
    kind: FaultKind::Protocol,
    code: HA_LED_RESTORE_FAILED.0,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Flash {
    entity_id: String,
    rgb: [u8; 3],
    brightness: u8,
    flash_ms: u32,
    repeat_count: u32,
    restore: bool,
}

impl Flash {
    fn validate(self) -> Option<Self> {
        (single_entity(&self.entity_id, "light")
            && (1..=100).contains(&self.brightness)
            && (250..=3000).contains(&self.flash_ms)
            && (1..=5).contains(&self.repeat_count))
        .then_some(self)
    }

    fn hold(&self) -> Duration {
        Duration::from_millis(u64::from(self.flash_ms))
    }

    fn duration(&self) -> Duration {
        self.hold() * (2 * self.repeat_count - 1)
    }
}

/// Return the duration of a valid LED flash sequence, before transport overhead.
pub fn effect_duration(action: &str, params: &Value) -> Duration {
    if action != ACTION {
        return Duration::ZERO;
    }
    Flash::deserialize(params)
        .ok()
        .and_then(Flash::validate)
        .map_or(Duration::ZERO, |flash| flash.duration())
}

#[derive(Deserialize)]
pub(super) struct Light {
    entity_id: String,
    state: String,
    attributes: Attributes,
}

#[derive(Deserialize)]
struct Attributes {
    entity_id: Option<IgnoredAny>,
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

enum Power {
    On(Map<String, Value>),
    Off,
}

impl Power {
    fn operation(&self, entity: &str) -> Option<Operation> {
        match self {
            Self::On(data) => Operation::entity_service("light", "turn_on", entity, data.clone()),
            Self::Off => Operation::entity_service("light", "turn_off", entity, Map::new()),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum ColorRestriction {
    Group,
    Unavailable,
    Effect,
    Color,
}

impl Light {
    pub fn color(&self) -> Result<(), ColorRestriction> {
        if self.attributes.entity_id.is_some() {
            return Err(ColorRestriction::Group);
        }
        if !light_available(&self.state) {
            return Err(ColorRestriction::Unavailable);
        }
        if self
            .attributes
            .effect
            .as_deref()
            .is_some_and(|effect| effect != "off")
        {
            return Err(ColorRestriction::Effect);
        }
        // Home Assistant translates RGB service input to these native color modes.
        if !self
            .attributes
            .supported_color_modes
            .as_ref()
            .is_some_and(|modes| {
                modes
                    .iter()
                    .any(|mode| matches!(mode.as_str(), "rgb" | "rgbw" | "rgbww" | "hs" | "xy"))
            })
        {
            return Err(ColorRestriction::Color);
        }
        Ok(())
    }

    pub fn can_restore(&self) -> bool {
        self.restoration().is_ok()
    }

    fn restoration(&self) -> Result<Power, PluginFault> {
        if self.state == "off" {
            // HA does not expose a restorable color while the entity is off.
            return Ok(Power::Off);
        }
        let attributes = &self.attributes;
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

fn final_power(bytes: &[u8], flash: &Flash) -> Result<Power, PluginFault> {
    let light: Light = serde_json::from_slice(bytes).map_err(|_| BAD_EVIDENCE)?;
    if light.entity_id != flash.entity_id {
        return Err(UNSUPPORTED);
    }
    light.color().map_err(|reason| match reason {
        ColorRestriction::Unavailable => LIGHT_UNAVAILABLE,
        _ => UNSUPPORTED,
    })?;
    if flash.restore {
        light.restoration()
    } else {
        Ok(Power::Off)
    }
}

pub(super) enum Stopped {
    Cancelled,
    Failed(PluginFault),
}

pub(super) async fn execute<T: HaTransport>(
    worker: &Worker<T>,
    execution: &Execution,
) -> (Result<(), Stopped>, Delivery) {
    let mut delivery = Delivery::NotSent;
    let result = run(worker, execution, &mut delivery).await;
    (result, delivery)
}

async fn run<T: HaTransport>(
    worker: &Worker<T>,
    execution: &Execution,
    delivery: &mut Delivery,
) -> Result<(), Stopped> {
    let failed = Stopped::Failed;
    let text = &execution.intent.params;
    let flash = (text.len() <= MAX_ACTION_BYTES)
        .then(|| serde_json::from_str::<Flash>(text).ok())
        .flatten()
        .and_then(Flash::validate)
        .ok_or_else(|| failed(INVALID_CONFIGURATION))?;
    if flash.duration() > execution.intent.duration {
        return Err(failed(INVALID_CONFIGURATION));
    }
    let target = worker.target(&execution.intent.target).map_err(failed)?;
    let now = worker.clock.now();
    let overhead = execution
        .deadline
        .0
        .saturating_sub(now.0)
        .saturating_sub(execution.intent.duration);
    // Divide the remaining I/O budget so a slow pulse cannot consume the final write.
    let reserve = (overhead / 2).min(Duration::from_secs(1));
    if reserve.is_zero() {
        return Err(failed(TIMED_OUT));
    }
    let work_deadline = now.after(flash.duration() + overhead - reserve);
    let io_deadline = |holds_left| MonoTime(work_deadline.0 - flash.hold() * holds_left);
    let phases = 2 * flash.repeat_count - 1;
    let cancellation = &execution.cancellation;
    let read = worker.read(
        &target,
        Operation::State {
            entity: flash.entity_id.clone(),
            not_found: UNSUPPORTED,
        },
        io_deadline(phases),
    );
    let evidence = tokio::select! {
        biased;
        () = cancellation.cancelled() => return Err(Stopped::Cancelled),
        evidence = read => evidence.map_err(failed)?,
    };
    let final_state = final_power(&evidence.evidence, &flash).map_err(failed)?;
    let on = Power::On(Map::from_iter([
        ("rgb_color".into(), json!(flash.rgb)),
        ("brightness_pct".into(), json!(flash.brightness)),
    ]));
    let sequence = async {
        for phase in 0..phases {
            let power = if phase % 2 == 0 { &on } else { &Power::Off };
            let operation = power
                .operation(&flash.entity_id)
                .ok_or_else(|| failed(INVALID_CONFIGURATION))?;
            let prepare = worker.prepare(&target, operation, io_deadline(phases - phase));
            let request = tokio::select! {
                biased;
                () = cancellation.cancelled() => return Err(Stopped::Cancelled),
                request = prepare => request.map_err(failed)?,
            };
            if cancellation.is_cancelled() {
                return Err(Stopped::Cancelled);
            }
            // Let the bounded in-flight POST finish before selecting the final state.
            post(worker, &target, request, delivery)
                .await
                .map_err(failed)?;
            let hold_left = work_deadline.0.saturating_sub(worker.clock.now().0);
            if hold_left < flash.hold() {
                return Err(failed(TIMED_OUT));
            }
            tokio::select! {
                biased;
                () = cancellation.cancelled() => return Err(Stopped::Cancelled),
                () = tokio::time::sleep(flash.hold()) => {}
            }
        }
        Ok(())
    }
    .await;

    if *delivery != Delivery::NotSent {
        let Some(operation) = final_state.operation(&flash.entity_id) else {
            return Err(failed(RESTORE_FAILED));
        };
        let deadline = worker.clock.now().after(reserve).min(execution.deadline);
        let request = worker
            .prepare(&target, operation, deadline)
            .await
            .map_err(|_| failed(RESTORE_FAILED))?;
        post(worker, &target, request, delivery)
            .await
            .map_err(|_| failed(RESTORE_FAILED))?;
    }
    if sequence.is_ok() && cancellation.is_cancelled() {
        return Err(Stopped::Cancelled);
    }
    sequence
}

async fn post<T: HaTransport>(
    worker: &Worker<T>,
    target: &Target,
    request: crate::HaRequest,
    delivery: &mut Delivery,
) -> Result<(), PluginFault> {
    let (result, observed) = match worker.send(request).await {
        Ok(response) => {
            let result = target
                .observe(&*worker.clock, &response)
                .and_then(|_| status(response.status));
            let observed = if result.is_ok() {
                Delivery::Accepted
            } else if matches!(response.status, 401 | 403 | 429) {
                Delivery::NotSent
            } else {
                Delivery::Unknown
            };
            (result, observed)
        }
        Err(error) => {
            let (fault, observed) = transport_fault(error);
            (Err(fault), observed)
        }
    };
    // A later successful cleanup does not confirm the outcome of an earlier uncertain write.
    if *delivery == Delivery::NotSent || observed == Delivery::Unknown {
        *delivery = observed;
    }
    result
}
