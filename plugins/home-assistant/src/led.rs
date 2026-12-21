use crate::{
    BAD_EVIDENCE, HA_LED_RESTORE_FAILED, HA_LED_UNSUPPORTED, HaTransport, INVALID_CONFIGURATION,
    LIGHT_UNAVAILABLE, TIMED_OUT, Target, Worker,
    input::{MAX_ACTION_BYTES, Operation, single_entity},
    status, transport_fault,
};
use fl_domain::{
    action::{Delivery, Execution, FaultKind, PluginFault},
    time::MonoTime,
};
use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value, json};
use std::{collections::BTreeMap, time::Duration};

mod device;

use device::Power;
pub(super) use device::{Device, Restriction};

pub(super) const ACTION: &str = "led_flash";
const UNSUPPORTED: PluginFault = PluginFault {
    kind: FaultKind::Unsupported,
    code: HA_LED_UNSUPPORTED.0,
};
const RESTORE_FAILED: PluginFault = PluginFault {
    kind: FaultKind::Protocol,
    code: HA_LED_RESTORE_FAILED.0,
};

#[derive(Clone, Copy, Default, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Preset {
    #[default]
    Flash,
    Breathe,
    Steady,
    Pulse,
    Toggle,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Effect {
    entity_id: String,
    #[serde(default)]
    preset: Preset,
    #[serde(default, deserialize_with = "present")]
    rgb: Option<[u8; 3]>,
    #[serde(default, deserialize_with = "present")]
    rgb_by_event: Option<BTreeMap<String, [u8; 3]>>,
    #[serde(default, deserialize_with = "present")]
    brightness: Option<u8>,
    flash_ms: u32,
    #[serde(default = "one")]
    repeat_count: u32,
    #[serde(default = "enabled")]
    restore: bool,
}

// Optional fields can be omitted but cannot be explicitly null.
fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    input: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(input).map(Some)
}

fn one() -> u32 {
    1
}
fn enabled() -> bool {
    true
}

impl Effect {
    fn validate(self) -> Option<Self> {
        let light = single_entity(&self.entity_id, "light");
        let valid_target = match self.preset {
            Preset::Pulse | Preset::Toggle => {
                (light || single_entity(&self.entity_id, "switch"))
                    && self.brightness.is_none()
                    && self.rgb.is_none()
            }
            _ => light && matches!(self.brightness, Some(1..=100)),
        };
        let valid_colors = self.rgb_by_event.as_ref().is_none_or(|colors| {
            self.rgb.is_some()
                && colors.len() <= 32
                && colors.keys().all(|name| {
                    name.as_bytes()
                        .first()
                        .is_some_and(u8::is_ascii_alphanumeric)
                        && name
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
                })
        });
        (valid_target
            && valid_colors
            && (250..=3000).contains(&self.flash_ms)
            && (1..=5).contains(&self.repeat_count)
            && (self.repeat_count == 1 || !self.single_step()))
        .then_some(self)
    }

    fn single_step(&self) -> bool {
        matches!(self.preset, Preset::Steady | Preset::Toggle)
    }

    fn hold(&self) -> Duration {
        Duration::from_millis(u64::from(self.flash_ms))
    }

    fn phases(&self) -> u32 {
        match self.preset {
            Preset::Breathe => 2 * self.repeat_count,
            _ => 2 * self.repeat_count - 1,
        }
    }

    fn duration(&self) -> Duration {
        self.hold() * self.phases()
    }

    fn plan(&self, bytes: &[u8]) -> Result<Plan, PluginFault> {
        let device: Device = serde_json::from_slice(bytes).map_err(|_| BAD_EVIDENCE)?;
        if device.entity_id != self.entity_id {
            return Err(UNSUPPORTED);
        }
        let capabilities = device.capabilities().map_err(|reason| match reason {
            Restriction::Unavailable => LIGHT_UNAVAILABLE,
            _ => UNSUPPORTED,
        })?;
        if (self.rgb.is_some() && !capabilities.color)
            || (self.brightness.is_some() && !capabilities.brightness)
            || (self.preset == Preset::Breathe && !capabilities.transition)
        {
            return Err(UNSUPPORTED);
        }
        let finish = if self.restore {
            Some(device.restoration()?)
        } else if self.single_step() {
            None
        } else {
            Some(Power::Off)
        };
        let start = if self.preset == Preset::Toggle && device.state == "on" {
            Power::Off
        } else {
            let mut data = Map::new();
            if let Some(rgb) = self.rgb {
                data.insert("rgb_color".into(), json!(rgb));
            }
            if let Some(brightness) = self.brightness {
                data.insert("brightness_pct".into(), json!(brightness));
            }
            Power::On(data)
        };
        let fade = (self.preset == Preset::Breathe).then(|| self.hold());
        Ok(Plan {
            start,
            finish,
            fade,
        })
    }
}

struct Plan {
    start: Power,
    finish: Option<Power>,
    fade: Option<Duration>,
}

/// Return the duration of a valid LED sequence, before transport overhead.
pub fn effect_duration(action: &str, params: &Value) -> Duration {
    if action != ACTION {
        return Duration::ZERO;
    }
    Effect::deserialize(params)
        .ok()
        .and_then(Effect::validate)
        .map_or(Duration::ZERO, |effect| effect.duration())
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
    let effect = (text.len() <= MAX_ACTION_BYTES)
        .then(|| serde_json::from_str::<Effect>(text).ok())
        .flatten()
        .and_then(Effect::validate)
        .ok_or_else(|| failed(INVALID_CONFIGURATION))?;
    if effect.duration() > execution.intent.duration {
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
    let work_deadline = now.after(effect.duration() + overhead - reserve);
    let io_deadline = |holds_left| MonoTime(work_deadline.0 - effect.hold() * holds_left);
    let phases = effect.phases();
    let cancellation = &execution.cancellation;
    let read = worker.read(
        &target,
        Operation::State {
            entity: effect.entity_id.clone(),
            not_found: UNSUPPORTED,
        },
        io_deadline(phases),
    );
    let evidence = tokio::select! {
        biased;
        () = cancellation.cancelled() => return Err(Stopped::Cancelled),
        evidence = read => evidence.map_err(failed)?,
    };
    let plan = effect.plan(&evidence.evidence).map_err(failed)?;
    let mut last_context = None;
    let sequence = async {
        for phase in 0..phases {
            let power = if phase % 2 == 0 {
                &plan.start
            } else {
                &Power::Off
            };
            let operation = power
                .operation(&effect.entity_id, plan.fade)
                .ok_or_else(|| failed(INVALID_CONFIGURATION))?;
            let prepare = worker.prepare(&target, operation, io_deadline(phases - phase));
            let mut request = tokio::select! {
                biased;
                () = cancellation.cancelled() => return Err(Stopped::Cancelled),
                request = prepare => request.map_err(failed)?,
            };
            if cancellation.is_cancelled() {
                return Err(Stopped::Cancelled);
            }
            // Let the bounded in-flight POST finish before selecting the final state.
            // Only the last phase needs optional HA changed-state evidence.
            if effect.restore && phase + 1 == phases {
                request.response_limit = 64 * 1024;
            }
            let changed = post(worker, &target, request, delivery)
                .await
                .map_err(failed)?;
            if effect.restore && phase + 1 == phases {
                last_context = changed_context(&changed, &effect.entity_id, power);
            }
            let hold_left = work_deadline.0.saturating_sub(worker.clock.now().0);
            if hold_left < effect.hold() {
                return Err(failed(TIMED_OUT));
            }
            tokio::select! {
                biased;
                () = cancellation.cancelled() => return Err(Stopped::Cancelled),
                () = tokio::time::sleep(effect.hold()) => {}
            }
        }
        Ok(())
    }
    .await;

    // A completed fade-out already left the entity off. On interruption, explicitly
    // terminate any outstanding transition before releasing the resource lane.
    if *delivery != Delivery::NotSent
        && let Some(finish) = plan.finish
        && !(sequence.is_ok() && plan.fade.is_some() && matches!(finish, Power::Off))
    {
        let Some(operation) =
            finish.operation(&effect.entity_id, plan.fade.map(|_| Duration::ZERO))
        else {
            return Err(failed(RESTORE_FAILED));
        };
        let deadline = worker.clock.now().after(reserve).min(execution.deadline);
        // The check shares the cleanup deadline. A successful phone edit supersedes
        // restoration, even if the same HA user owns both sessions.
        if let Some(context) = last_context {
            let state = worker
                .read(
                    &target,
                    Operation::State {
                        entity: effect.entity_id.clone(),
                        not_found: UNSUPPORTED,
                    },
                    worker.clock.now().after(reserve / 2).min(deadline),
                )
                .await
                .map_err(|_| failed(RESTORE_FAILED))?;
            if user_override(&state.evidence, &effect.entity_id, &context).map_err(failed)? {
                return if sequence.is_ok() && cancellation.is_cancelled() {
                    Err(Stopped::Cancelled)
                } else {
                    sequence
                };
            }
        }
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

// Service replies can also contain unrelated changes. Retain only the matching
// context ID in this worker, never the state list or any user's ID.
fn changed_context(bytes: &[u8], entity: &str, power: &Power) -> Option<String> {
    let states: Vec<Value> = serde_json::from_slice(bytes).ok()?;
    let mut matching = states.iter().filter(|s| s["entity_id"] == entity);
    let state = matching.next()?;
    let expected = if matches!(power, Power::Off) {
        "off"
    } else {
        "on"
    };
    if matching.next().is_some() || state["state"] != expected {
        return None;
    }
    state
        .pointer("/context/id")?
        .as_str()
        .filter(|id| !id.is_empty() && id.len() <= 128)
        .map(str::to_owned)
}

fn user_override(bytes: &[u8], entity: &str, context: &str) -> Result<bool, PluginFault> {
    let state: Value = serde_json::from_slice(bytes).map_err(|_| RESTORE_FAILED)?;
    if state["entity_id"] != entity || !matches!(state["state"].as_str(), Some("on" | "off")) {
        return Err(RESTORE_FAILED);
    }
    let current = &state["context"];
    let id = current["id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or(RESTORE_FAILED)?;
    Ok(id != context
        && current["parent_id"] != context
        && current["user_id"]
            .as_str()
            .is_some_and(|user| !user.is_empty()))
}

async fn post<T: HaTransport>(
    worker: &Worker<T>,
    target: &Target,
    request: crate::HaRequest,
    delivery: &mut Delivery,
) -> Result<Vec<u8>, PluginFault> {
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
            (result.map(|_| response.evidence), observed)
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
