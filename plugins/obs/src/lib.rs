//! Authenticated loopback OBS Studio control. Never receives audio or video.
use fl_domain::{
    action::*,
    diagnostics::ProblemCode,
    host::SecretPort,
    ids::{ActionId, Generation, PluginId, SecretLease, SecretRef, TargetId},
    time::{Clock, MonoTime},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, btree_map::Entry},
    num::NonZeroU32,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::time::timeout;
mod actions;
mod wire;
pub use actions::effect_duration;
use wire::Session;
#[cfg(test)]
mod tests;

const UNAVAILABLE: PluginFault = PluginFault {
    kind: FaultKind::Transport,
    code: ProblemCode("obs.unavailable"),
};
const AUTH: PluginFault = PluginFault {
    kind: FaultKind::Auth,
    code: ProblemCode("obs.authentication"),
};
const MISSING: PluginFault = PluginFault {
    kind: FaultKind::Rejected,
    code: ProblemCode("obs.missing_item"),
};
const INACTIVE: PluginFault = PluginFault {
    kind: FaultKind::Rejected,
    code: ProblemCode("obs.replay_inactive"),
};
const RESTORE_FAILED: PluginFault = PluginFault {
    kind: FaultKind::Protocol,
    code: ProblemCode("obs.restore_failed"),
};

#[derive(Clone)]
struct Settings {
    port: u16,
    password: SecretRef,
}
fn settings(ctx: &ValidateContext) -> Result<Settings, PluginFault> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Config {
        port: u16,
    }
    let Config { port } = serde_json::from_str(&ctx.config).map_err(|_| UNAVAILABLE)?;
    if port < 1024 {
        return Err(UNAVAILABLE);
    }
    if ctx.references.len() != 1 {
        return Err(AUTH);
    }
    Ok(Settings {
        port,
        password: ctx.references.get("password").ok_or(AUTH)?.clone(),
    })
}
fn key(target: &TargetHandle) -> (TargetId, Generation) {
    (target.id.clone(), target.generation)
}
type Targets = BTreeMap<(TargetId, Generation), Settings>;
#[derive(Clone)]
pub struct Obs {
    clock: Arc<dyn Clock>,
    secrets: Arc<dyn SecretPort>,
    targets: Arc<Mutex<Targets>>,
}

impl Obs {
    pub fn new(clock: Arc<dyn Clock>, secrets: Arc<dyn SecretPort>) -> Self {
        Self {
            clock,
            secrets,
            targets: Arc::default(),
        }
    }
    fn target(&self, target: &TargetHandle) -> Result<Settings, PluginFault> {
        self.targets
            .lock()
            .map_err(|_| UNAVAILABLE)?
            .get(&key(target))
            .cloned()
            .ok_or(UNAVAILABLE)
    }
    fn remaining(&self, deadline: MonoTime) -> Result<Duration, PluginFault> {
        let budget = deadline.0.saturating_sub(self.clock.now().0);
        if budget.is_zero() {
            Err(UNAVAILABLE)
        } else {
            Ok(budget)
        }
    }
    async fn connect(&self, target: Settings, deadline: MonoTime) -> Result<Session, PluginFault> {
        let password =
            self.secrets
                .read(target.password, deadline)
                .await
                .map_err(|fault| match fault {
                    fl_domain::host::HostFault::Missing
                    | fl_domain::host::HostFault::AccessDenied => AUTH,
                    _ => UNAVAILABLE,
                })?;
        Session::open(target.port, password).await
    }
    pub async fn inventory(
        &self,
        ctx: ValidateContext,
        deadline: MonoTime,
    ) -> Result<Value, PluginFault> {
        timeout(self.remaining(deadline)?, async {
            self.connect(settings(&ctx)?, deadline)
                .await?
                .inventory()
                .await
        })
        .await
        .map_err(|_| UNAVAILABLE)?
    }
}

impl ActionPlugin for Obs {
    fn manifest(&self) -> PluginManifest {
        let action = |id: &str, schema: &str, execution| ActionDescriptor {
            id: ActionId(id.into()),
            version: NonZeroU32::MIN,
            params_schema: SchemaDocument(schema.into()),
            execution,
            supports_cancel: true,
            supports_restore: false,
        };
        PluginManifest {
            id: PluginId("obs".into()),
            name: "OBS Studio".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            connection: Connection::LocalPush,
            config_schema: SchemaDocument(
                include_str!("../../../schemas/plugins/obs/config.json").into(),
            ),
            actions: vec![
                action(
                    "save_replay",
                    include_str!("../../../schemas/plugins/obs/save-replay.json"),
                    ExecutionKind::Instant,
                ),
                action(
                    "switch_scene",
                    include_str!("../../../schemas/plugins/obs/switch-scene.json"),
                    ExecutionKind::Instant,
                ),
                action(
                    "source_visibility",
                    include_str!("../../../schemas/plugins/obs/source-visibility.json"),
                    ExecutionKind::Effect,
                ),
            ],
        }
    }
    fn validate(&self, ctx: ValidateContext) -> PluginFuture<Validation> {
        Box::pin(async move {
            settings(&ctx).map(|_| ()).map_err(|fault| {
                vec![FieldViolation {
                    path: if fault == AUTH { "/password" } else { "/port" }.into(),
                    code: fault.code.0,
                }]
            })
        })
    }
    fn setup(&self, mut ctx: SetupContext) -> PluginFuture<Result<TargetHandle, PluginFault>> {
        let this = self.clone();
        Box::pin(async move {
            let target = settings(&ctx.settings)?;
            let password = ctx.secrets.remove("password").ok_or(AUTH)?;
            timeout(
                this.remaining(ctx.deadline)?,
                Session::open(target.port, password),
            )
            .await
            .map_err(|_| UNAVAILABLE)??;
            let mut targets = this.targets.lock().map_err(|_| UNAVAILABLE)?;
            let Entry::Vacant(slot) = targets.entry(key(&ctx.target)) else {
                return Err(UNAVAILABLE);
            };
            slot.insert(target);
            Ok(ctx.target)
        })
    }
    fn probe(&self, probe: Probe) -> PluginFuture<ProbeResult> {
        let this = self.clone();
        Box::pin(async move {
            timeout(
                this.remaining(probe.deadline)?,
                this.connect(this.target(&probe.target)?, probe.deadline),
            )
            .await
            .map_err(|_| UNAVAILABLE)?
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
