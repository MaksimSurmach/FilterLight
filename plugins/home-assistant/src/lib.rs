//! Worker-owned Home Assistant REST targets. Authentication and health checks are read-only.

mod capability;
mod input;
mod inventory;
mod led;
mod registration;
mod registry;
mod transport;

pub use led::effect_duration;
pub use registration::registration;
pub use transport::{
    ClientInitError, HaMethod, HaRequest, HaResponse, HaTransport, HaTransportFault,
    ReqwestHaTransport,
};

use fl_domain::{
    action::{
        ActionDescriptor, ActionPlugin, ActionResult, CapabilitySnapshot, Connection, Delivery,
        Execution, ExecutionCompletion, ExecutionKind, ExecutionOutcome, FaultKind, PluginFault,
        PluginFuture, PluginManifest, Probe, ProbeResult, SchemaDocument, SetupContext,
        TargetHandle, ValidateContext, Validation,
    },
    diagnostics::{PLUGIN_EXECUTION_FAILED, ProblemCode, Severity},
    host::{HostFault, SecretPort},
    ids::{ActionId, Generation, PluginId, Revision, SecretLease, TargetId},
    time::{Clock, MonoTime},
};
use input::{CALL_SERVICE, FIRE_EVENT, MIBOXER_FLASH, MIBOXER_SCENE, Operation, Settings};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, btree_map::Entry},
    num::NonZeroU32,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};

pub const HA_INVALID_CONFIG: (ProblemCode, Severity) =
    (ProblemCode("ha.invalid_config"), Severity::Error);
pub const HA_AUTH_FAILED: (ProblemCode, Severity) =
    (ProblemCode("ha.auth_failed"), Severity::Error);
pub const HA_RATE_LIMITED: (ProblemCode, Severity) =
    (ProblemCode("ha.rate_limited"), Severity::Warning);
pub const HA_UNAVAILABLE: (ProblemCode, Severity) =
    (ProblemCode("ha.unavailable"), Severity::Error);
pub const HA_CAPABILITY_MISSING: (ProblemCode, Severity) =
    (ProblemCode("ha.capability_missing"), Severity::Error);
pub const HA_FLASH_UNSUPPORTED: (ProblemCode, Severity) =
    (ProblemCode("ha.flash_unsupported"), Severity::Error);
pub const HA_LIGHT_UNAVAILABLE: (ProblemCode, Severity) =
    (ProblemCode("ha.light_unavailable"), Severity::Error);
pub const HA_LED_UNSUPPORTED: (ProblemCode, Severity) =
    (ProblemCode("ha.led_unsupported"), Severity::Error);
pub const HA_LED_RESTORE_FAILED: (ProblemCode, Severity) =
    (ProblemCode("ha.led_restore_failed"), Severity::Error);

const CONFIG_SCHEMA: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../schemas/plugins/home-assistant/config.json"
));
const EVENT_SCHEMA: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../schemas/plugins/home-assistant/fire-event.json"
));
const SERVICE_SCHEMA: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../schemas/plugins/home-assistant/call-service.json"
));
const MIBOXER_FLASH_SCHEMA: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../schemas/plugins/home-assistant/miboxer-flash.json"
));
const MIBOXER_SCENE_SCHEMA: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../schemas/plugins/home-assistant/miboxer-scene.json"
));
const LED_FLASH_SCHEMA: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../schemas/plugins/home-assistant/led-flash.json"
));

const INVALID_CONFIGURATION: PluginFault = PluginFault {
    kind: FaultKind::Rejected,
    code: HA_INVALID_CONFIG.0,
};
const AUTH_FAILED: PluginFault = PluginFault {
    kind: FaultKind::Auth,
    code: HA_AUTH_FAILED.0,
};
const RATE_LIMITED: PluginFault = PluginFault {
    kind: FaultKind::Busy,
    code: HA_RATE_LIMITED.0,
};
const UNAVAILABLE: PluginFault = PluginFault {
    kind: FaultKind::Transport,
    code: HA_UNAVAILABLE.0,
};
const TIMED_OUT: PluginFault = PluginFault {
    kind: FaultKind::Timeout,
    code: HA_UNAVAILABLE.0,
};
const BAD_EVIDENCE: PluginFault = PluginFault {
    kind: FaultKind::Protocol,
    code: HA_UNAVAILABLE.0,
};
const CAPABILITY_MISSING: PluginFault = PluginFault {
    kind: FaultKind::Rejected,
    code: HA_CAPABILITY_MISSING.0,
};
const FLASH_UNSUPPORTED: PluginFault = PluginFault {
    kind: FaultKind::Unsupported,
    code: HA_FLASH_UNSUPPORTED.0,
};
const LIGHT_UNAVAILABLE: PluginFault = PluginFault {
    kind: FaultKind::Busy,
    code: HA_LIGHT_UNAVAILABLE.0,
};
const STATE_FAULT: PluginFault = PluginFault {
    kind: FaultKind::Protocol,
    code: PLUGIN_EXECUTION_FAILED.0,
};

pub struct HomeAssistantPlugin<T> {
    worker: Arc<Worker<T>>,
}

struct Worker<T> {
    transport: T,
    secrets: Arc<dyn SecretPort>,
    clock: Arc<dyn Clock>,
    targets: Mutex<BTreeMap<(TargetId, Generation), Arc<Target>>>,
}

struct Target {
    settings: Settings,
    observations: Mutex<Observations>,
}

#[derive(Default)]
struct Observations {
    auth_blocked: bool,
    retry_at: Option<MonoTime>,
    revision: u64,
}

impl Target {
    fn allow_request(&self, now: MonoTime) -> ProbeResult {
        let observations = self.observations.lock().map_err(|_| STATE_FAULT)?;
        if observations.auth_blocked {
            return Err(AUTH_FAILED);
        }
        if observations.retry_at.is_some_and(|retry_at| now < retry_at) {
            return Err(RATE_LIMITED);
        }
        Ok(())
    }

    fn observe(&self, clock: &dyn Clock, response: &HaResponse) -> ProbeResult {
        match response.status {
            401 | 403 => {
                self.observations
                    .lock()
                    .map_err(|_| STATE_FAULT)?
                    .auth_blocked = true;
            }
            429 => {
                let retry_at = clock.now().after(retry_delay(
                    response.retry_after.as_deref(),
                    clock.utc_now(),
                ));
                let mut observations = self.observations.lock().map_err(|_| STATE_FAULT)?;
                observations.retry_at = observations.retry_at.max(Some(retry_at));
            }
            _ => {}
        }
        Ok(())
    }

    fn next_revision(&self) -> Result<Revision, PluginFault> {
        let mut observations = self.observations.lock().map_err(|_| STATE_FAULT)?;
        observations.revision = observations.revision.checked_add(1).ok_or(STATE_FAULT)?;
        Ok(Revision(observations.revision))
    }
}

impl<T: HaTransport + 'static> HomeAssistantPlugin<T> {
    pub fn new(transport: T, secrets: Arc<dyn SecretPort>, clock: Arc<dyn Clock>) -> Self {
        Self {
            worker: Arc::new(Worker {
                transport,
                secrets,
                clock,
                targets: Mutex::default(),
            }),
        }
    }

    /// Run only after the user confirms the manually entered endpoint and token reference.
    #[cfg(test)]
    fn validate_connection(
        &self,
        settings: ValidateContext,
        deadline: MonoTime,
    ) -> PluginFuture<ProbeResult> {
        let worker = self.worker.clone();
        Box::pin(async move {
            let settings = Settings::parse(&settings).map_err(|_| INVALID_CONFIGURATION)?;
            let token = worker.token(&settings, deadline).await?;
            worker.status(&settings, token, deadline).await
        })
    }

    /// Read a bounded entity and service projection from a confirmed, saved target.
    pub async fn inventory(
        &self,
        settings: ValidateContext,
        deadline: MonoTime,
    ) -> Result<serde_json::Value, PluginFault> {
        let target = Target {
            settings: Settings::parse(&settings).map_err(|_| INVALID_CONFIGURATION)?,
            observations: Mutex::default(),
        };
        let services = self
            .worker
            .read(&target, Operation::Services, deadline)
            .await?;
        let states = self
            .worker
            .read(&target, Operation::States, deadline)
            .await?;
        let mut result = inventory::project(&services.evidence, &states.evidence)?;
        if result["entities"]
            .as_array()
            .is_some_and(|rows| !rows.is_empty())
        {
            // Metadata is optional. Leave time to send the REST projection on timeout.
            let budget = self.worker.remaining(deadline).unwrap_or_default();
            let enrich = async {
                let token = self.worker.token(&target.settings, deadline).await?;
                self.worker
                    .transport
                    .registry(target.settings.base, token)
                    .await
                    .map_err(|_| BAD_EVIDENCE)
            };
            match tokio::time::timeout((budget / 2).min(Duration::from_secs(2)), enrich).await {
                Ok(Ok(metadata)) => registry::merge(&mut result, metadata),
                _ => result["registryUnavailable"] = true.into(),
            }
        }
        Ok(result)
    }
}

impl<T: HaTransport + 'static> ActionPlugin for HomeAssistantPlugin<T> {
    fn manifest(&self) -> PluginManifest {
        let action = |name: &str, schema: &str, execution| ActionDescriptor {
            id: ActionId(name.into()),
            version: NonZeroU32::MIN,
            params_schema: SchemaDocument(schema.into()),
            execution,
            supports_cancel: execution == ExecutionKind::Effect,
            supports_restore: false,
        };
        PluginManifest {
            id: PluginId("home-assistant".into()),
            name: "Home Assistant".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            connection: Connection::LocalPush,
            config_schema: SchemaDocument(CONFIG_SCHEMA.into()),
            actions: vec![
                action(FIRE_EVENT, EVENT_SCHEMA, ExecutionKind::Instant),
                action(CALL_SERVICE, SERVICE_SCHEMA, ExecutionKind::Instant),
                action(MIBOXER_FLASH, MIBOXER_FLASH_SCHEMA, ExecutionKind::Instant),
                action(MIBOXER_SCENE, MIBOXER_SCENE_SCHEMA, ExecutionKind::Instant),
                action(led::ACTION, LED_FLASH_SCHEMA, ExecutionKind::Effect),
            ],
        }
    }

    fn validate(&self, settings: ValidateContext) -> PluginFuture<Validation> {
        Box::pin(async move {
            Settings::parse(&settings)
                .map(|_| ())
                .map_err(|failure| vec![failure])
        })
    }

    fn setup(&self, context: SetupContext) -> PluginFuture<Result<TargetHandle, PluginFault>> {
        let worker = self.worker.clone();
        Box::pin(async move {
            let SetupContext {
                target,
                settings,
                mut secrets,
                deadline,
            } = context;
            let settings = Settings::parse(&settings).map_err(|_| INVALID_CONFIGURATION)?;
            let token = secrets.remove("token").ok_or(AUTH_FAILED)?;
            drop(secrets);
            worker.status(&settings, token, deadline).await?;
            let mut targets = worker.targets.lock().map_err(|_| STATE_FAULT)?;
            let Entry::Vacant(slot) = targets.entry(key(&target)) else {
                return Err(STATE_FAULT);
            };
            slot.insert(Arc::new(Target {
                settings,
                observations: Mutex::default(),
            }));
            Ok(target)
        })
    }

    fn execute(&self, execution: Execution) -> PluginFuture<ExecutionCompletion> {
        let worker = self.worker.clone();
        Box::pin(async move { worker.execute(execution).await })
    }

    fn probe(&self, probe: Probe) -> PluginFuture<ProbeResult> {
        let worker = self.worker.clone();
        Box::pin(async move {
            let target = worker.target(&probe.target)?;
            worker
                .read(&target, Operation::Status, probe.deadline)
                .await
                .and_then(|response| api_status(&response))
        })
    }

    fn discover_capabilities(
        &self,
        probe: Probe,
    ) -> PluginFuture<Result<CapabilitySnapshot, PluginFault>> {
        let worker = self.worker.clone();
        Box::pin(async move {
            let target = worker.target(&probe.target)?;
            let services = worker
                .read(&target, Operation::Services, probe.deadline)
                .await?;
            let states = worker
                .read(&target, Operation::States, probe.deadline)
                .await?;
            let revision = target.next_revision()?;
            capability::snapshot(
                probe.target,
                &target.settings.base,
                revision,
                worker.clock.now(),
                &services.evidence,
                &states.evidence,
            )
        })
    }

    fn teardown(&self, target: TargetHandle) -> PluginFuture<ProbeResult> {
        let worker = self.worker.clone();
        Box::pin(async move {
            worker
                .targets
                .lock()
                .map_err(|_| STATE_FAULT)?
                .remove(&key(&target));
            Ok(())
        })
    }
}

impl<T: HaTransport> Worker<T> {
    fn target(&self, handle: &TargetHandle) -> Result<Arc<Target>, PluginFault> {
        self.targets
            .lock()
            .map_err(|_| STATE_FAULT)?
            .get(&key(handle))
            .cloned()
            .ok_or(UNAVAILABLE)
    }

    fn remaining(&self, deadline: MonoTime) -> Result<Duration, PluginFault> {
        let left = deadline
            .0
            .saturating_sub(self.clock.now().0)
            .min(Duration::from_secs(30));
        if left.is_zero() {
            Err(TIMED_OUT)
        } else {
            Ok(left)
        }
    }

    async fn token(
        &self,
        settings: &Settings,
        deadline: MonoTime,
    ) -> Result<SecretLease, PluginFault> {
        tokio::time::timeout(
            self.remaining(deadline)?,
            self.secrets.read(settings.token.clone(), deadline),
        )
        .await
        .map_err(|_| TIMED_OUT)?
        .map_err(|error| match error {
            HostFault::Missing | HostFault::AccessDenied => AUTH_FAILED,
            HostFault::Timeout => TIMED_OUT,
            HostFault::Cancelled | HostFault::Unavailable => UNAVAILABLE,
        })
    }

    fn request(
        &self,
        settings: &Settings,
        operation: Operation,
        token: SecretLease,
        deadline: MonoTime,
    ) -> Result<HaRequest, PluginFault> {
        if !transport::valid_token(&token) {
            return Err(AUTH_FAILED);
        }
        operation
            .request(&settings.base, token, self.remaining(deadline)?)
            .ok_or(INVALID_CONFIGURATION)
    }

    async fn send(&self, request: HaRequest) -> Result<HaResponse, HaTransportFault> {
        tokio::time::timeout(request.timeout, self.transport.send(request))
            .await
            .unwrap_or(Err(HaTransportFault::Timeout))
    }

    async fn status(
        &self,
        settings: &Settings,
        token: SecretLease,
        deadline: MonoTime,
    ) -> ProbeResult {
        let request = self.request(settings, Operation::Status, token, deadline)?;
        let response = self
            .send(request)
            .await
            .map_err(|error| transport_fault(error).0)?;
        status(response.status)?;
        api_status(&response)
    }

    async fn prepare(
        &self,
        target: &Target,
        operation: Operation,
        deadline: MonoTime,
    ) -> Result<HaRequest, PluginFault> {
        target.allow_request(self.clock.now())?;
        let token = self.token(&target.settings, deadline).await?;
        target.allow_request(self.clock.now())?;
        self.request(&target.settings, operation, token, deadline)
    }

    async fn read(
        &self,
        target: &Target,
        operation: Operation,
        deadline: MonoTime,
    ) -> Result<HaResponse, PluginFault> {
        let not_found = match &operation {
            Operation::State { not_found, .. } => Some(*not_found),
            _ => None,
        };
        let request = self.prepare(target, operation, deadline).await?;
        let response = self
            .send(request)
            .await
            .map_err(|error| transport_fault(error).0)?;
        target.observe(&*self.clock, &response)?;
        if response.status == 404
            && let Some(fault) = not_found
        {
            return Err(fault);
        }
        status(response.status)?;
        Ok(response)
    }

    async fn prepare_action(
        &self,
        target: &Target,
        operation: Operation,
        deadline: MonoTime,
    ) -> Result<(HaRequest, Option<(String, String)>), PluginFault> {
        let operation = match operation {
            Operation::MiBoxerFlash { entity } => {
                let response = self
                    .read(
                        target,
                        Operation::State {
                            entity: entity.clone(),
                            not_found: FLASH_UNSUPPORTED,
                        },
                        deadline,
                    )
                    .await?;
                capability::require_native_flash(&response.evidence, &entity)?;
                Operation::short_light_flash(entity).ok_or(INVALID_CONFIGURATION)?
            }
            operation => operation,
        };
        let service = match &operation {
            Operation::CallService {
                domain, service, ..
            } => Some((domain.clone(), service.clone())),
            _ => None,
        };
        let request = self.prepare(target, operation, deadline).await?;
        Ok((request, service))
    }

    async fn confirm_rejected_service(
        &self,
        target: &Target,
        domain: &str,
        service: &str,
        deadline: MonoTime,
    ) -> PluginFault {
        // HA may return the same rejection status for a missing service and bad parameters.
        // Only a successful service inventory can establish absence. Preserve the POST
        // rejection if the optional evidence read fails or the service still exists.
        let evidence = self
            .read(target, Operation::Services, deadline)
            .await
            .and_then(|reply| capability::has_service(&reply.evidence, domain, service));
        if matches!(evidence, Ok(false)) {
            CAPABILITY_MISSING
        } else {
            INVALID_CONFIGURATION
        }
    }

    async fn execute(&self, execution: Execution) -> ExecutionCompletion {
        let started = self.clock.now();
        let generation = execution.intent.target.generation;
        let execution_id = execution.id;
        let cancelled = |delivery| ExecutionCompletion::Cancelled {
            execution_id,
            generation,
            delivery,
        };
        let finish = |outcome, delivery| {
            ExecutionCompletion::Finished(ActionResult {
                execution_id,
                generation,
                outcome,
                delivery,
                latency: self.clock.now().0.saturating_sub(started.0),
            })
        };
        let not_sent = |error| finish(ExecutionOutcome::Failed(error), Delivery::NotSent);
        if execution.cancellation.is_cancelled() {
            return cancelled(Delivery::NotSent);
        }
        let action = &execution.intent.action.0;
        if action == led::ACTION {
            let (outcome, delivery) = led::execute(self, &execution).await;
            return match outcome {
                Ok(()) => finish(ExecutionOutcome::Success, delivery),
                Err(led::Stopped::Cancelled) => cancelled(delivery),
                Err(led::Stopped::Failed(error)) => {
                    finish(ExecutionOutcome::Failed(error), delivery)
                }
            };
        }
        if !matches!(
            action.as_str(),
            FIRE_EVENT | CALL_SERVICE | MIBOXER_FLASH | MIBOXER_SCENE
        ) {
            return not_sent(PluginFault::UNSUPPORTED);
        }
        let Some(operation) = Operation::action(action, &execution.intent.params) else {
            return not_sent(INVALID_CONFIGURATION);
        };
        let target = match self.target(&execution.intent.target) {
            Ok(target) => target,
            Err(error) => return not_sent(error),
        };
        let (request, service) = tokio::select! {
            biased;
            () = execution.cancellation.cancelled() => return cancelled(Delivery::NotSent),
            request = self.prepare_action(&target, operation, execution.deadline) => match request {
                Ok(request) => request,
                Err(error) => return not_sent(error),
            },
        };
        if execution.cancellation.is_cancelled() {
            return cancelled(Delivery::NotSent);
        }
        let response = tokio::select! {
            biased;
            () = execution.cancellation.cancelled() => return cancelled(Delivery::Unknown),
            response = self.send(request) => response,
        };
        let response = match response {
            Ok(response) => response,
            Err(error) => {
                let (fault, delivery) = transport_fault(error);
                return finish(ExecutionOutcome::Failed(fault), delivery);
            }
        };
        let outcome = target
            .observe(&*self.clock, &response)
            .and_then(|_| status(response.status));
        if matches!(response.status, 400 | 404)
            && let Some((domain, service)) = service
        {
            let fault = tokio::select! {
                biased;
                () = execution.cancellation.cancelled() => return cancelled(Delivery::Unknown),
                fault = self.confirm_rejected_service(&target, &domain, &service, execution.deadline) => fault,
            };
            return finish(ExecutionOutcome::Failed(fault), Delivery::Unknown);
        }
        match outcome {
            Ok(()) => finish(ExecutionOutcome::Success, Delivery::Accepted),
            Err(error) => finish(ExecutionOutcome::Failed(error), Delivery::Unknown),
        }
    }
}

fn key(target: &TargetHandle) -> (TargetId, Generation) {
    (target.id.clone(), target.generation)
}

fn status(status: u16) -> ProbeResult {
    match status {
        200..=299 => Ok(()),
        401 | 403 => Err(AUTH_FAILED),
        400 => Err(INVALID_CONFIGURATION),
        429 => Err(RATE_LIMITED),
        _ => Err(UNAVAILABLE),
    }
}

#[derive(Deserialize)]
struct ApiStatus {
    message: String,
}

fn api_status(response: &HaResponse) -> ProbeResult {
    let status: ApiStatus = serde_json::from_slice(&response.evidence).map_err(|_| BAD_EVIDENCE)?;
    if status.message == "API running." {
        Ok(())
    } else {
        Err(BAD_EVIDENCE)
    }
}

fn retry_delay(value: Option<&str>, now: SystemTime) -> Duration {
    let Some(value) = value.map(str::trim) else {
        return Duration::from_secs(60);
    };
    if let Ok(seconds) = value.parse::<u64>() {
        Duration::from_secs(seconds)
    } else if let Ok(date) = httpdate::parse_http_date(value) {
        date.duration_since(now).unwrap_or_default()
    } else {
        Duration::from_secs(60)
    }
}

fn transport_fault(error: HaTransportFault) -> (PluginFault, Delivery) {
    match error {
        HaTransportFault::InvalidRequest => (INVALID_CONFIGURATION, Delivery::NotSent),
        HaTransportFault::Connect => (UNAVAILABLE, Delivery::NotSent),
        HaTransportFault::Timeout => (TIMED_OUT, Delivery::Unknown),
        HaTransportFault::Unconfirmed => (UNAVAILABLE, Delivery::Unknown),
        HaTransportFault::InvalidEvidence => (BAD_EVIDENCE, Delivery::Unknown),
    }
}

#[cfg(test)]
mod tests;
