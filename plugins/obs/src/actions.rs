use super::*;
use std::collections::BTreeSet;

pub fn effect_duration(action: &str, params: &Value) -> Duration {
    match (action, params["holdMs"].as_u64()) {
        ("source_visibility", Some(ms @ 250..=10000)) => Duration::from_millis(ms),
        _ => Duration::ZERO,
    }
}
fn name(value: &Value) -> Result<&str, PluginFault> {
    value
        .as_str()
        .filter(|s| !s.is_empty() && s.chars().count() <= 96 && !s.chars().any(char::is_control))
        .ok_or(MISSING)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    scene_item_id: u64,
    scene_item_enabled: bool,
    source_uuid: Option<String>,
}

impl Session {
    async fn items(&mut self, scene: &str) -> Result<Vec<Value>, PluginFault> {
        match self
            .call("GetSceneItemList", json!({"sceneName":scene}))
            .await?
            .get_mut("sceneItems")
            .map(Value::take)
        {
            Some(Value::Array(items)) => Ok(items),
            _ => Err(UNAVAILABLE),
        }
    }
    async fn item(&mut self, scene: &str, source: &str) -> Result<Item, PluginFault> {
        let mut items = self
            .items(scene)
            .await?
            .into_iter()
            .filter(|item| item["sourceName"] == source);
        let item = items.next().ok_or(MISSING)?;
        if items.next().is_some() {
            return Err(MISSING);
        }
        serde_json::from_value(item).map_err(|_| MISSING)
    }
    pub(super) async fn inventory(&mut self) -> Result<Value, PluginFault> {
        let result = self.call("GetSceneList", json!({})).await?;
        let scenes = result["scenes"].as_array().ok_or(UNAVAILABLE)?;
        let mut truncated = scenes.len() > 32;
        let mut output = Vec::new();
        let mut bytes = 0;
        for row in scenes.iter().take(32) {
            let Ok(scene) = name(&row["sceneName"]) else {
                truncated = true;
                continue;
            };
            let items = self.items(scene).await?;
            let mut seen = BTreeSet::new();
            let mut unique = BTreeSet::new();
            for item in &items {
                let Ok(source) = name(&item["sourceName"]) else {
                    truncated = true;
                    continue;
                };
                if seen.insert(source) {
                    unique.insert(source);
                } else {
                    unique.remove(source);
                    truncated = true;
                }
            }
            truncated |= unique.len() > 64;
            let sources: Vec<_> = unique.into_iter().take(64).collect();
            let entry = json!({"name":scene,"sources":sources});
            bytes += entry.to_string().len() + 1;
            if bytes > 38000 {
                truncated = true;
                break;
            }
            output.push(entry);
        }
        Ok(json!({"entities":[],"obsScenes":output,"truncated":truncated}))
    }
    async fn change(&mut self, scene: &str, id: u64, visible: bool) -> ProbeResult {
        self.call(
            "SetSceneItemEnabled",
            json!({"sceneName":scene,"sceneItemId":id,"sceneItemEnabled":visible}),
        )
        .await
        .map(|_| ())
    }

    async fn restore(&mut self, scene: &str, source: &str, before: Item) -> ProbeResult {
        let now = self.item(scene, source).await?;
        if now.scene_item_id != before.scene_item_id || now.source_uuid != before.source_uuid {
            return Err(RESTORE_FAILED);
        }
        if now.scene_item_enabled != before.scene_item_enabled {
            self.change(scene, before.scene_item_id, before.scene_item_enabled)
                .await?;
        }
        Ok(())
    }
}

impl Obs {
    pub(super) async fn run(&self, execution: &Execution, delivery: &mut Delivery) -> ProbeResult {
        let intent = &execution.intent;
        let params: Value =
            serde_json::from_str(&intent.params).map_err(|_| PluginFault::UNSUPPORTED)?;
        let action = intent.action.0.as_str();
        let hold = effect_duration(action, &params);
        let spare = self.remaining(execution.deadline)?.saturating_sub(hold);
        if hold > intent.duration || spare.is_zero() {
            return Err(UNAVAILABLE);
        }
        let cancel = &execution.cancellation;
        if cancel.is_cancelled() {
            return Ok(());
        }
        // Keep time in reserve to re-read the item and restore even on cancellation.
        let reserve = if hold.is_zero() {
            Duration::ZERO
        } else {
            (spare / 2).min(Duration::from_secs(1))
        };
        let work = MonoTime(execution.deadline.0 - reserve - hold);
        let mut session = timeout(
            self.remaining(work)?,
            self.connect(self.target(&intent.target)?, work),
        )
        .await
        .map_err(|_| UNAVAILABLE)??;
        if action == "source_visibility" {
            if hold.is_zero() {
                return Err(PluginFault::UNSUPPORTED);
            }
            let scene = name(&params["scene"])?;
            let source = name(&params["source"])?;
            let visible = params["visible"].as_bool().ok_or(MISSING)?;
            let before = timeout(self.remaining(work)?, session.item(scene, source))
                .await
                .map_err(|_| UNAVAILABLE)??;
            if cancel.is_cancelled() || before.scene_item_enabled == visible {
                return Ok(());
            }
            let budget = self.remaining(work)?;
            *delivery = Delivery::Unknown;
            // A lost acknowledgement makes ownership of the visible state uncertain.
            match timeout(budget, session.change(scene, before.scene_item_id, visible)).await {
                Ok(Ok(())) => {}
                Ok(Err(MISSING)) => return Err(MISSING),
                _ => return Err(RESTORE_FAILED),
            }
            *delivery = Delivery::Accepted;
            tokio::select! {_=cancel.cancelled()=>{},_=tokio::time::sleep(hold)=>{}}
            let remaining = execution.deadline.0.saturating_sub(self.clock.now().0);
            if remaining.is_zero()
                || !matches!(
                    timeout(remaining, session.restore(scene, source, before)).await,
                    Ok(Ok(()))
                )
            {
                *delivery = Delivery::Unknown;
                return Err(RESTORE_FAILED);
            }
            return Ok(());
        }
        let (method, data) = match action {
            "save_replay" => {
                let status = timeout(
                    self.remaining(work)?,
                    session.call("GetReplayBufferStatus", json!({})),
                )
                .await
                .map_err(|_| UNAVAILABLE)??;
                if status["outputActive"] != true {
                    return Err(INACTIVE);
                }
                ("SaveReplayBuffer", json!({}))
            }
            "switch_scene" => (
                "SetCurrentProgramScene",
                json!({"sceneName":name(&params["scene"])?}),
            ),
            _ => return Err(PluginFault::UNSUPPORTED),
        };
        if cancel.is_cancelled() {
            return Ok(());
        }
        let budget = self.remaining(work)?;
        *delivery = Delivery::Unknown;
        timeout(budget, session.call(method, data))
            .await
            .map_err(|_| UNAVAILABLE)??;
        *delivery = Delivery::Accepted;
        Ok(())
    }
}
