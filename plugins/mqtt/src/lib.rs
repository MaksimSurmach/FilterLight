//! MQTT publishing through an owned client, event loop and worker-only secret port.

mod registration;
mod rumqtt;
mod settings;
mod transport;

pub use registration::registration;
pub use rumqtt::RumqttcConnector;
pub use settings::encode_invocation;
pub use transport::{
    BrokerSettings, ConnectionEvidence, DeliveryQos, MqttConnector, MqttTransport, PublishReceipt,
    PublishRequest, TransportFuture,
};

use fl_domain::{
    action::{
        ActionDescriptor, ActionPlugin, ActionResult, Connection, Delivery, Execution,
        ExecutionCompletion, ExecutionKind, ExecutionOutcome, FaultKind, PluginFault, PluginFuture,
        PluginManifest, Probe, ProbeResult, SchemaDocument, SetupContext, TargetHandle,
        ValidateContext, Validation,
    },
    diagnostics::{ProblemCode, Severity},
    host::{HostFault, SecretPort},
    ids::{ActionId, Generation, PluginId, SecretLease, TargetId},
    time::{Clock, MonoTime},
};
use settings::{TargetSettings, decode_invocation};
use std::{
    collections::{BTreeMap, btree_map::Entry},
    hash::{BuildHasher, RandomState},
    num::NonZeroU32,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    sync::Mutex as AsyncMutex,
    time::{Instant, timeout_at},
};

pub const MQTT_INVALID_CONFIG: (ProblemCode, Severity) =
    (ProblemCode("mqtt.invalid_config"), Severity::Error);
pub const MQTT_AUTH_FAILED: (ProblemCode, Severity) =
    (ProblemCode("mqtt.auth_failed"), Severity::Error);
pub const MQTT_DISCONNECTED: (ProblemCode, Severity) =
    (ProblemCode("mqtt.disconnected"), Severity::Error);
pub const MQTT_PUBLISH_TIMEOUT: (ProblemCode, Severity) =
    (ProblemCode("mqtt.publish_timeout"), Severity::Error);

const MAX_INPUT_BYTES: usize = 64 * 1024;
const PUBLISH_ACTION: &str = "publish";
const MIBOXER_BLINK_ACTION: &str = "miboxer_blink";
const CONFIG_SCHEMA: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../schemas/plugins/mqtt/config.json"
));
const PARAMS_SCHEMA: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../schemas/plugins/mqtt/publish-params.json"
));
const MIBOXER_BLINK_SCHEMA: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../schemas/plugins/mqtt/miboxer-blink.json"
));

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum MqttFault {
    #[error("MQTT settings or action parameters are invalid")]
    Invalid,
    #[error("MQTT authentication failed")]
    Authentication,
    #[error("MQTT broker is disconnected")]
    Disconnected,
    #[error("MQTT operation timed out")]
    Timeout,
    #[error("MQTT TLS connection failed")]
    Tls,
    #[error("MQTT client received an unexpected reply")]
    Protocol,
    #[error("MQTT client is busy")]
    Busy,
}

impl From<MqttFault> for PluginFault {
    fn from(fault: MqttFault) -> Self {
        let (kind, code) = match fault {
            MqttFault::Invalid => (FaultKind::Rejected, MQTT_INVALID_CONFIG.0),
            MqttFault::Authentication => (FaultKind::Auth, MQTT_AUTH_FAILED.0),
            MqttFault::Disconnected | MqttFault::Tls => (FaultKind::Transport, MQTT_DISCONNECTED.0),
            MqttFault::Timeout => (FaultKind::Timeout, MQTT_PUBLISH_TIMEOUT.0),
            MqttFault::Protocol => (FaultKind::Protocol, MQTT_DISCONNECTED.0),
            MqttFault::Busy => (FaultKind::Busy, MQTT_DISCONNECTED.0),
        };
        Self { kind, code }
    }
}

type TargetKey = (TargetId, Generation);
type TransportSlot = Option<Box<dyn MqttTransport>>;

pub struct MqttPlugin {
    worker: Arc<Worker>,
}

struct Worker {
    connector: Arc<dyn MqttConnector>,
    secrets: Arc<dyn SecretPort>,
    clock: Arc<dyn Clock>,
    client_ids: RandomState,
    targets: Mutex<BTreeMap<TargetKey, Arc<Target>>>,
}

struct Target {
    settings: TargetSettings,
    session: AsyncMutex<TransportSlot>,
    ready: AtomicBool,
}

struct PendingSetup {
    worker: Arc<Worker>,
    key: TargetKey,
    target: Arc<Target>,
    committed: bool,
}

impl Drop for PendingSetup {
    fn drop(&mut self) {
        if !self.committed {
            self.worker.remove(&self.key, &self.target);
        }
    }
}

impl MqttPlugin {
    pub fn new(
        connector: Arc<dyn MqttConnector>,
        secrets: Arc<dyn SecretPort>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            worker: Arc::new(Worker {
                connector,
                secrets,
                clock,
                client_ids: RandomState::new(),
                targets: Mutex::default(),
            }),
        }
    }
}

impl ActionPlugin for MqttPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId("mqtt".into()),
            name: "MQTT".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            connection: Connection::LocalPush,
            config_schema: SchemaDocument(CONFIG_SCHEMA.into()),
            actions: [
                (PUBLISH_ACTION, PARAMS_SCHEMA),
                (MIBOXER_BLINK_ACTION, MIBOXER_BLINK_SCHEMA),
            ]
            .into_iter()
            .map(|(id, schema)| ActionDescriptor {
                id: ActionId(id.into()),
                version: NonZeroU32::MIN,
                params_schema: SchemaDocument(schema.into()),
                execution: ExecutionKind::Instant,
                supports_cancel: false,
                supports_restore: false,
            })
            .collect(),
        }
    }

    fn validate(&self, ctx: ValidateContext) -> PluginFuture<Validation> {
        Box::pin(async move {
            TargetSettings::parse(&ctx, "filterlight".into())
                .map(|_| ())
                .map_err(|violation| vec![violation])
        })
    }

    fn setup(&self, request: SetupContext) -> PluginFuture<Result<TargetHandle, PluginFault>> {
        let worker = self.worker.clone();
        Box::pin(async move { Worker::setup(worker, request).await.map_err(Into::into) })
    }

    fn execute(&self, request: Execution) -> PluginFuture<ExecutionCompletion> {
        let worker = self.worker.clone();
        Box::pin(async move { worker.execute(request).await })
    }

    fn probe(&self, request: Probe) -> PluginFuture<ProbeResult> {
        let worker = self.worker.clone();
        Box::pin(async move { worker.probe(request).await.map_err(Into::into) })
    }

    fn teardown(&self, target: TargetHandle) -> PluginFuture<ProbeResult> {
        let worker = self.worker.clone();
        Box::pin(async move { worker.teardown(&target).await.map_err(Into::into) })
    }
}

impl Worker {
    async fn setup(
        worker: Arc<Self>,
        mut request: SetupContext,
    ) -> Result<TargetHandle, MqttFault> {
        let key = target_key(&request.target);
        let id = format!("fl{:016x}", worker.client_ids.hash_one(&key));
        let settings =
            TargetSettings::parse(&request.settings, id).map_err(|_| MqttFault::Invalid)?;
        let target = Arc::new(Target {
            settings,
            session: AsyncMutex::new(None),
            ready: AtomicBool::new(false),
        });
        let mut pending = worker.reserve(key, target.clone())?;
        let mut slot = target.session.lock().await;
        let password = target
            .settings
            .password
            .as_ref()
            .and_then(|_| request.secrets.remove("password"));
        drop(request.secrets);
        *slot = Some(
            worker
                .connect(&target.settings, password, request.deadline)
                .await?,
        );
        target.ready.store(true, Ordering::Release);
        pending.committed = true;
        Ok(request.target)
    }

    fn reserve(
        self: &Arc<Self>,
        key: TargetKey,
        target: Arc<Target>,
    ) -> Result<PendingSetup, MqttFault> {
        let mut targets = self.targets.lock().map_err(|_| MqttFault::Disconnected)?;
        let Entry::Vacant(slot) = targets.entry(key.clone()) else {
            return Err(MqttFault::Busy);
        };
        slot.insert(target.clone());
        Ok(PendingSetup {
            worker: self.clone(),
            key,
            target,
            committed: false,
        })
    }

    fn remove(&self, key: &TargetKey, expected: &Arc<Target>) {
        if let Ok(mut targets) = self.targets.lock()
            && let Entry::Occupied(entry) = targets.entry(key.clone())
            && Arc::ptr_eq(entry.get(), expected)
        {
            entry.remove();
        }
    }

    fn find(&self, handle: &TargetHandle) -> Result<Option<Arc<Target>>, MqttFault> {
        Ok(self
            .targets
            .lock()
            .map_err(|_| MqttFault::Disconnected)?
            .get(&target_key(handle))
            .cloned())
    }

    fn ready(&self, handle: &TargetHandle) -> Result<Arc<Target>, MqttFault> {
        self.find(handle)?
            .filter(|target| target.ready.load(Ordering::Acquire))
            .ok_or(MqttFault::Disconnected)
    }

    async fn connect(
        &self,
        settings: &TargetSettings,
        supplied: Option<SecretLease>,
        deadline: MonoTime,
    ) -> Result<Box<dyn MqttTransport>, MqttFault> {
        let at = deadline_at(&*self.clock, deadline)?;
        let password = if let Some(reference) = settings.password.as_ref() {
            match supplied {
                Some(password) => Some(password),
                None => Some(
                    timeout_at(at, self.secrets.read(reference.clone(), deadline))
                        .await
                        .map_err(|_| MqttFault::Timeout)?
                        .map_err(secret_fault)?,
                ),
            }
        } else {
            None
        };
        timeout_at(
            at,
            self.connector
                .connect(settings.broker.clone(), password, deadline),
        )
        .await
        .map_err(|_| MqttFault::Timeout)?
    }

    async fn session<'a>(
        &self,
        settings: &TargetSettings,
        slot: &'a mut TransportSlot,
        deadline: MonoTime,
    ) -> Result<&'a mut Box<dyn MqttTransport>, MqttFault> {
        deadline_at(&*self.clock, deadline)?;
        if let Some(existing) = slot.as_mut()
            && existing.evidence().is_err()
        {
            existing.disconnect().await;
            *slot = None;
        }
        if slot.is_none() {
            *slot = Some(self.connect(settings, None, deadline).await?);
        }
        slot.as_mut().ok_or(MqttFault::Disconnected)
    }

    async fn execute(&self, request: Execution) -> ExecutionCompletion {
        let started = self.clock.now();
        let reply = self.publish(&request).await;
        let (outcome, delivery) = match reply {
            Ok(receipt) => (
                receipt.result.map_or_else(
                    |fault| ExecutionOutcome::Failed(fault.into()),
                    |()| ExecutionOutcome::Success,
                ),
                receipt.delivery,
            ),
            Err(fault) => (ExecutionOutcome::Failed(fault.into()), Delivery::NotSent),
        };
        ExecutionCompletion::Finished(ActionResult {
            execution_id: request.id,
            generation: request.intent.target.generation,
            outcome,
            delivery,
            latency: self.clock.now().0.saturating_sub(started.0),
        })
    }

    async fn publish(&self, request: &Execution) -> Result<PublishReceipt, MqttFault> {
        let publication = decode_invocation(
            &request.intent.action.0,
            &request.intent.params,
            request.deadline,
        )?;
        let expected = publication.event_id;
        let target = self.ready(&request.intent.target)?;
        let mut slot = target.session.try_lock().map_err(|_| MqttFault::Busy)?;
        if !target.ready.load(Ordering::Acquire) {
            return Err(MqttFault::Disconnected);
        }
        let session = self
            .session(&target.settings, &mut slot, request.deadline)
            .await?;
        let reply = session.publish(publication).await;
        if reply.event_id != expected {
            session.disconnect().await;
            return Ok(rumqtt::failed(
                expected,
                MqttFault::Protocol,
                Delivery::Unknown,
            ));
        }
        Ok(reply)
    }

    async fn probe(&self, request: Probe) -> Result<(), MqttFault> {
        let target = self.ready(&request.target)?;
        let mut slot = target.session.try_lock().map_err(|_| MqttFault::Busy)?;
        if !target.ready.load(Ordering::Acquire) {
            return Err(MqttFault::Disconnected);
        }
        self.session(&target.settings, &mut slot, request.deadline)
            .await?
            .evidence()
            .map(|_| ())
    }

    async fn teardown(&self, handle: &TargetHandle) -> Result<(), MqttFault> {
        if let Some(target) = self.find(handle)? {
            target.ready.store(false, Ordering::Release);
            let mut slot = target.session.lock().await;
            if let Some(session) = slot.as_mut() {
                session.disconnect().await;
            }
            *slot = None;
            self.remove(&target_key(handle), &target);
        }
        Ok(())
    }
}

fn target_key(handle: &TargetHandle) -> TargetKey {
    (handle.id.clone(), handle.generation)
}

fn secret_fault(fault: HostFault) -> MqttFault {
    match fault {
        HostFault::Timeout => MqttFault::Timeout,
        HostFault::AccessDenied | HostFault::Missing => MqttFault::Authentication,
        HostFault::Cancelled | HostFault::Unavailable => MqttFault::Disconnected,
    }
}

fn deadline_at(clock: &dyn Clock, deadline: MonoTime) -> Result<Instant, MqttFault> {
    let remaining = deadline
        .0
        .saturating_sub(clock.now().0)
        .min(Duration::from_secs(30));
    if remaining.is_zero() {
        Err(MqttFault::Timeout)
    } else {
        Ok(Instant::now() + remaining)
    }
}

#[cfg(test)]
mod tests;
