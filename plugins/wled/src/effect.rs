use super::*;

pub(super) fn snapshot(response: &Value) -> Result<Value, PluginFault> {
    let info = &response["info"];
    let state = &response["state"];
    let seg = &state["seg"][0];
    let color = &seg["col"][0];
    if info["brand"] != "WLED"
        || info["live"] != false
        || state["pl"] != -1
        || state["ps"] != -1
        || state["nl"]["on"] != false
        || state["seg"].as_array().map(Vec::len) != Some(1)
        || seg["id"] != 0
        || seg["on"] != true
        || seg["frz"] != false
        || seg["lc"]
            .as_u64()
            .or_else(|| info["leds"]["lc"].as_u64())
            .is_none_or(|lc| lc & 1 == 0)
        || !state["on"].is_boolean()
        || !matches!(state["bri"].as_u64(), Some(1..=255))
        || !matches!(seg["fx"].as_u64(), Some(0..=255))
        || !color.as_array().is_some_and(|c| {
            matches!(c.len(), 3 | 4) && c.iter().all(|v| matches!(v.as_u64(), Some(0..=255)))
        })
    {
        return Err(UNSUPPORTED);
    }
    // Never replay arbitrary fields from an untrusted LAN response.
    Ok(
        json!({"on":state["on"],"bri":state["bri"],"tt":0,"udpn":{"nn":true},
      "seg":[{"id":0,"fx":seg["fx"],"col":[color]}]}),
    )
}

fn capture_chase(controller: &Value, previous: &mut Value) -> Result<(), PluginFault> {
    let segment = &controller["state"]["seg"][0];
    let background = &segment["col"][1];
    if controller["info"]["fxcount"]
        .as_u64()
        .is_none_or(|n| n <= 28)
        || segment["len"].as_u64().is_none_or(|n| n < 3)
        || !matches!(segment["sx"].as_u64(), Some(0..=255))
        || !background.as_array().is_some_and(|c| {
            matches!(c.len(), 3 | 4) && c.iter().all(|v| matches!(v.as_u64(), Some(0..=255)))
        })
    {
        return Err(UNSUPPORTED);
    }
    previous["seg"][0]["sx"] = segment["sx"].clone();
    previous["seg"][0]["col"] = json!([segment["col"][0], background]);

    Ok(())
}

pub(super) fn capabilities(controller: &Value) -> Result<Value, PluginFault> {
    let segments = controller["state"]["seg"]
        .as_array()
        .ok_or(UNSUPPORTED)?
        .len();
    let mut previous = snapshot(controller);
    let restore = previous.is_ok();
    let chase = previous
        .as_mut()
        .is_ok_and(|value| capture_chase(controller, value).is_ok());
    Ok(
        json!({"entities":[],"truncated":false,"wled":{"segments":segments,"restore":restore,"chase":chase}}),
    )
}

struct Effect {
    active: Value,
    hold: Duration,
    phases: u32,
    restore: bool,
    toggle: bool,
}

impl Effect {
    fn parse(action: &str, p: &Value) -> Option<Self> {
        if action != "led_flash" || !p.is_object() {
            return None;
        }
        let hold =
            Duration::from_millis(p["flashMs"].as_u64().filter(|n| (250..=3000).contains(n))?);
        let count = u32::try_from(p.get("repeatCount").unwrap_or(&json!(1)).as_u64()?)
            .ok()
            .filter(|n| (1..=5).contains(n))?;
        let preset = p.get("preset").map_or(Some("flash"), Value::as_str)?;
        let restore = p.get("restore").map_or(Some(true), Value::as_bool)?;
        let mut active = json!({"on":true,"udpn":{"nn":true},"tt":0});
        if (count > 1 && matches!(preset, "steady" | "toggle" | "chase"))
            || (p.get("speed").is_some() && preset != "chase")
        {
            return None;
        }
        match preset {
            "pulse" | "toggle" if p.get("rgb").is_none() && p.get("brightness").is_none() => {}
            "flash" | "steady" | "breathe" | "chase" => {
                let rgb = serde_json::from_value::<[u8; 3]>(p["rgb"].clone()).ok()?;
                let brightness = p["brightness"].as_u64().filter(|n| (1..=100).contains(n))?;
                active["seg"] = json!([{"id":0,"fx":0,"col":[rgb]}]);
                if preset == "chase" {
                    let speed = p
                        .get("speed")
                        .map_or(Some(128), Value::as_u64)
                        .filter(|n| (1..=255).contains(n))?;
                    active["seg"][0] = json!({"id":0,"fx":28,"sx":speed,"col":[rgb,[0,0,0]]});
                }
                active["bri"] = json!((brightness * 255 + 50) / 100);
            }
            _ => return None,
        }
        let breathe = preset == "breathe";
        if breathe {
            active["tt"] = json!(hold.as_millis() / 100);
        }
        Some(Self {
            active,
            hold,
            phases: count * 2 - u32::from(!breathe),
            restore,
            toggle: preset == "toggle",
        })
    }
}

pub fn effect_duration(action: &str, params: &Value) -> Duration {
    Effect::parse(action, params).map_or(Duration::ZERO, |e| e.hold * e.phases)
}

impl Wled {
    pub(super) async fn run(&self, execution: &Execution, delivery: &mut Delivery) -> ProbeResult {
        let intent = &execution.intent;
        let params = serde_json::from_str(&intent.params).map_err(|_| UNSUPPORTED)?;
        let mut effect = Effect::parse(&intent.action.0, &params).ok_or(UNSUPPORTED)?;
        let url = self.target(&intent.target)?;
        let duration = effect.hold * effect.phases;
        let spare = execution
            .deadline
            .0
            .saturating_sub(self.clock.now().after(duration).0);
        if duration > intent.duration || spare.is_zero() {
            return Err(UNAVAILABLE);
        }
        let reserve = (spare / 2).min(Duration::from_secs(1));
        let budget = |phase| {
            MonoTime(execution.deadline.0 - reserve - effect.hold * (effect.phases - phase))
        };
        let cancel = &execution.cancellation;
        if cancel.is_cancelled() {
            return Ok(());
        }
        let controller = self.controller(&url, budget(0)).await?;
        let mut previous = snapshot(&controller)?;
        if params["preset"] == "chase" {
            capture_chase(&controller, &mut previous)?;
        }
        if effect.toggle {
            effect.active["on"] = json!(previous["on"] == false);
        }
        let off = json!({"on":false,"tt":effect.active["tt"],"udpn":{"nn":true}});
        let mut result = Ok(());
        for phase in 0..effect.phases {
            if cancel.is_cancelled() {
                break;
            }
            let body = if phase % 2 == 0 { &effect.active } else { &off };
            *delivery = Delivery::Unknown;
            // Await the write before cleanup. After a timeout, device-side ordering is unknown.
            result = self.write(&url, body, budget(phase)).await;
            if result.is_err() {
                break;
            }
            *delivery = Delivery::Accepted;
            tokio::select! {
                _=cancel.cancelled()=>break,
                _=tokio::time::sleep(effect.hold)=>{}
            }
        }
        if *delivery != Delivery::NotSent {
            let finish = if effect.restore {
                Some(&previous)
            } else if matches!(
                params["preset"].as_str(),
                Some("steady" | "toggle" | "chase")
            ) {
                None
            } else {
                Some(&off)
            };
            if let Some(body) = finish
                && self.write(&url, body, execution.deadline).await.is_err()
            {
                *delivery = Delivery::Unknown;
                return Err(RESTORE_FAILED);
            }
        }
        result
    }
}
