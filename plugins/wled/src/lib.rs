//! Local WLED JSON API. No credentials, DNS, redirects, proxy or automatic retries.
use fl_domain::{
    action::*,
    diagnostics::ProblemCode,
    ids::{ActionId, Generation, PluginId, TargetId},
    time::{Clock, MonoTime},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, btree_map::Entry},
    net::Ipv4Addr,
    num::NonZeroU32,
    sync::{Arc, Mutex},
    time::Duration,
};

mod effect;
pub use effect::effect_duration;
#[cfg(test)]
mod tests;

const UNAVAILABLE: PluginFault = PluginFault {
    kind: FaultKind::Transport,
    code: ProblemCode("wled.unavailable"),
};
const UNSUPPORTED: PluginFault = PluginFault {
    kind: FaultKind::Unsupported,
    code: ProblemCode("wled.unsupported"),
};
const RESTORE_FAILED: PluginFault = PluginFault {
    kind: FaultKind::Protocol,
    code: ProblemCode("wled.restore_failed"),
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    address: Ipv4Addr,
}

fn endpoint(ctx: &ValidateContext) -> Result<String, PluginFault> {
    let settings: Settings = serde_json::from_str(&ctx.config).map_err(|_| UNSUPPORTED)?;
    if !settings.address.is_private() || !ctx.references.is_empty() {
        return Err(UNSUPPORTED);
    }
    Ok(format!("http://{}/json", settings.address))
}

fn key(target: &TargetHandle) -> (TargetId, Generation) {
    (target.id.clone(), target.generation)
}
type Targets = BTreeMap<(TargetId, Generation), String>;

#[derive(Clone)]
pub struct Wled {
    clock: Arc<dyn Clock>,
    client: reqwest::Client,
    targets: Arc<Mutex<Targets>>,
}

impl Wled {
    pub fn new(clock: Arc<dyn Clock>) -> Result<Self, PluginFault> {
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .timeout(Duration::from_secs(3))
            .build()
            .map_err(|_| UNAVAILABLE)?;
        Ok(Self {
            clock,
            client,
            targets: Arc::default(),
        })
    }

    /// Inspect only the saved controller. A new effect always rechecks its snapshot.
    pub async fn inventory(
        &self,
        settings: ValidateContext,
        deadline: MonoTime,
    ) -> Result<Value, PluginFault> {
        let url = endpoint(&settings)?;
        effect::capabilities(&self.controller(&url, deadline).await?)
    }

    fn target(&self, target: &TargetHandle) -> Result<String, PluginFault> {
        self.targets
            .lock()
            .map_err(|_| UNAVAILABLE)?
            .get(&key(target))
            .cloned()
            .ok_or(UNAVAILABLE)
    }

    async fn request(
        &self,
        url: &str,
        body: Option<&Value>,
        deadline: MonoTime,
    ) -> Result<Value, PluginFault> {
        let remaining = deadline.0.saturating_sub(self.clock.now().0);
        if remaining.is_zero() {
            return Err(UNAVAILABLE);
        }
        let request = match body {
            None => self.client.get(format!("{url}/si")),
            Some(value) => self
                .client
                .post(format!("{url}/state"))
                .header("Content-Type", "application/json")
                .body(value.to_string()),
        };
        let mut response = request
            .timeout(remaining.min(Duration::from_secs(3)))
            .send()
            .await
            .map_err(|_| UNAVAILABLE)?;
        if response.status() != 200 {
            return Err(UNAVAILABLE);
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| UNAVAILABLE)? {
            if bytes.len() + chunk.len() > 65536 {
                return Err(UNAVAILABLE);
            }
            bytes.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&bytes).map_err(|_| UNAVAILABLE)
    }

    // A temporary lighting mode should block only the effect, not the target's health.
    async fn controller(&self, url: &str, deadline: MonoTime) -> Result<Value, PluginFault> {
        let response = self.request(url, None, deadline).await?;
        Self::verify_controller(response)
    }

    fn verify_controller(response: Value) -> Result<Value, PluginFault> {
        if response["info"]["brand"] != "WLED" || !response["state"]["on"].is_boolean() {
            return Err(UNSUPPORTED);
        }
        Ok(response)
    }

    async fn write(&self, url: &str, body: &Value, deadline: MonoTime) -> ProbeResult {
        if self.request(url, Some(body), deadline).await?["success"] != true {
            return Err(UNAVAILABLE);
        }
        Ok(())
    }
}

impl ActionPlugin for Wled {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId("wled".into()),
            name: "WLED".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            connection: Connection::LocalPush,
            config_schema: SchemaDocument(
                include_str!("../../../schemas/plugins/wled/config.json").into(),
            ),
            actions: vec![ActionDescriptor {
                id: ActionId("led_flash".into()),
                version: NonZeroU32::MIN,
                params_schema: SchemaDocument(
                    include_str!("../../../schemas/plugins/wled/led-flash.json").into(),
                ),
                execution: ExecutionKind::Effect,
                supports_cancel: true,
                supports_restore: false,
            }],
        }
    }
    fn validate(&self, ctx: ValidateContext) -> PluginFuture<Validation> {
        Box::pin(async move {
            endpoint(&ctx).map(|_| ()).map_err(|_| {
                vec![FieldViolation {
                    path: "/address".into(),
                    code: "wled.unsupported",
                }]
            })
        })
    }
    fn setup(&self, ctx: SetupContext) -> PluginFuture<Result<TargetHandle, PluginFault>> {
        let this = self.clone();
        Box::pin(async move {
            let url = endpoint(&ctx.settings)?;
            this.controller(&url, ctx.deadline).await?;
            let mut targets = this.targets.lock().map_err(|_| UNAVAILABLE)?;
            let Entry::Vacant(slot) = targets.entry(key(&ctx.target)) else {
                return Err(UNAVAILABLE);
            };
            slot.insert(url);
            Ok(ctx.target)
        })
    }
    fn probe(&self, probe: Probe) -> PluginFuture<ProbeResult> {
        let this = self.clone();
        Box::pin(async move {
            this.controller(&this.target(&probe.target)?, probe.deadline)
                .await
                .map(|_| ())
        })
    }
    fn teardown(&self, target: TargetHandle) -> PluginFuture<ProbeResult> {
        let this = self.clone();
        Box::pin(async move {
            this.targets
                .lock()
                .map_err(|_| UNAVAILABLE)?
                .remove(&key(&target));
            Ok(())
        })
    }
    fn execute(&self, execution: Execution) -> PluginFuture<ExecutionCompletion> {
        let this = self.clone();
        Box::pin(async move {
            let started = this.clock.now();
            let mut delivery = Delivery::NotSent;
            let result = this.run(&execution, &mut delivery).await;
            let execution_id = execution.id;
            let generation = execution.intent.target.generation;
            if execution.cancellation.is_cancelled() && result != Err(RESTORE_FAILED) {
                return ExecutionCompletion::Cancelled {
                    execution_id,
                    generation,
                    delivery,
                };
            }
            ExecutionCompletion::Finished(ActionResult {
                execution_id,
                generation,
                delivery,
                latency: this.clock.now().0.saturating_sub(started.0),
                outcome: match result {
                    Ok(()) => ExecutionOutcome::Success,
                    Err(f) => ExecutionOutcome::Failed(f),
                },
            })
        })
    }
}
