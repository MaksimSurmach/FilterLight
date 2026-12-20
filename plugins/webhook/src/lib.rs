//! JSON webhook delivery through an injected HTTP transport and worker-only secret port.

mod config;
mod payload;
mod transport;

pub use payload::{
    ActionContext, ActionEvent, ActionGame, PayloadTemplate, build_payload, encode_invocation,
};
pub use transport::{
    ClientInitError, HttpFailure, HttpMethod, HttpRequest, HttpResponse, HttpTransport,
    ReqwestTransport,
};

use config::{Endpoint, Target};
use fl_domain::{
    action::{
        ActionDescriptor, ActionPlugin, ActionResult, Connection, Delivery, Execution,
        ExecutionCompletion, ExecutionKind, ExecutionOutcome, FaultKind, PluginFault, PluginFuture,
        PluginManifest, Probe, ProbeResult, SchemaDocument, SetupContext, TargetHandle,
        ValidateContext, Validation,
    },
    diagnostics::{PLUGIN_EXECUTION_FAILED, ProblemCode, Severity},
    host::{HostFault, SecretPort},
    ids::{ActionId, Generation, PluginId, SecretLease, SecretRef, TargetId},
    time::{Clock, MonoTime},
};
use payload::Invocation;
use std::{
    collections::{BTreeMap, btree_map::Entry},
    num::NonZeroU32,
    sync::{Arc, Mutex},
    time::Duration,
};
use transport::{HeaderContents, HttpHeader, RequestEndpoint};

pub const WEBHOOK_INVALID_CONFIG: (ProblemCode, Severity) =
    (ProblemCode("webhook.invalid_config"), Severity::Error);
pub const WEBHOOK_AUTH_FAILED: (ProblemCode, Severity) =
    (ProblemCode("webhook.auth_failed"), Severity::Error);
pub const WEBHOOK_UNAVAILABLE: (ProblemCode, Severity) =
    (ProblemCode("webhook.unavailable"), Severity::Error);

const MAX_JSON_BYTES: usize = 64 * 1024;
const MAX_SECRET_BYTES: usize = 64 * 1024;
const POST_ACTION: &str = "post";
const CONFIG_SCHEMA: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../schemas/plugins/webhook/config.json"
));
const PARAMS_SCHEMA: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../schemas/plugins/webhook/post-params.json"
));

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum WebhookFault {
    #[error("webhook configuration is invalid")]
    Config,
    #[error("webhook action payload is invalid")]
    Payload,
    #[error("webhook authentication failed")]
    Authentication,
    #[error("webhook endpoint is unavailable")]
    Unavailable,
    #[error("webhook operation timed out")]
    Timeout,
}

impl From<WebhookFault> for PluginFault {
    fn from(fault: WebhookFault) -> Self {
        let (kind, code) = match fault {
            WebhookFault::Config | WebhookFault::Payload => {
                (FaultKind::Rejected, WEBHOOK_INVALID_CONFIG.0)
            }
            WebhookFault::Authentication => (FaultKind::Auth, WEBHOOK_AUTH_FAILED.0),
            WebhookFault::Unavailable => (FaultKind::Transport, WEBHOOK_UNAVAILABLE.0),
            WebhookFault::Timeout => (FaultKind::Timeout, WEBHOOK_UNAVAILABLE.0),
        };
        Self { kind, code }
    }
}

type TargetKey = (TargetId, Generation);

pub struct WebhookPlugin<T> {
    worker: Arc<Worker<T>>,
}

struct Worker<T> {
    transport: T,
    secrets: Arc<dyn SecretPort>,
    clock: Arc<dyn Clock>,
    targets: Mutex<BTreeMap<TargetKey, Arc<Target>>>,
}

impl<T: HttpTransport + 'static> WebhookPlugin<T> {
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
}

impl<T: HttpTransport + 'static> ActionPlugin for WebhookPlugin<T> {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId("webhook".into()),
            name: "Webhook".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            connection: Connection::LocalPush,
            config_schema: SchemaDocument(CONFIG_SCHEMA.into()),
            actions: vec![ActionDescriptor {
                id: ActionId(POST_ACTION.into()),
                version: NonZeroU32::MIN,
                params_schema: SchemaDocument(PARAMS_SCHEMA.into()),
                execution: ExecutionKind::Instant,
                supports_cancel: false,
                supports_restore: false,
            }],
        }
    }

    fn validate(&self, ctx: ValidateContext) -> PluginFuture<Validation> {
        Box::pin(async move {
            Target::parse(&ctx)
                .map(|_| ())
                .map_err(|violation| vec![violation])
        })
    }

    fn setup(&self, ctx: SetupContext) -> PluginFuture<Result<TargetHandle, PluginFault>> {
        let worker = Arc::clone(&self.worker);
        let SetupContext {
            target,
            settings,
            secrets,
            deadline,
        } = ctx;
        // This worker resolves each reference at dispatch, independent of setup-time leases.
        drop(secrets);
        Box::pin(async move {
            worker.remaining(deadline)?;
            let configured = Target::parse(&settings).map_err(|_| WebhookFault::Config)?;
            let mut targets = worker.targets.lock().map_err(|_| state_fault())?;
            match targets.entry(key(&target)) {
                Entry::Vacant(vacant) => {
                    vacant.insert(Arc::new(configured));
                    Ok(target)
                }
                Entry::Occupied(_) => Err(PluginFault {
                    kind: FaultKind::Busy,
                    code: PLUGIN_EXECUTION_FAILED.0,
                }),
            }
        })
    }

    fn execute(&self, request: Execution) -> PluginFuture<ExecutionCompletion> {
        let worker = Arc::clone(&self.worker);
        Box::pin(async move { worker.execute(request).await })
    }

    fn probe(&self, request: Probe) -> PluginFuture<ProbeResult> {
        let worker = Arc::clone(&self.worker);
        Box::pin(async move { worker.probe(request).await })
    }

    fn teardown(&self, target: TargetHandle) -> PluginFuture<Result<(), PluginFault>> {
        let worker = Arc::clone(&self.worker);
        Box::pin(async move {
            worker
                .targets
                .lock()
                .map_err(|_| state_fault())?
                .remove(&key(&target));
            Ok(())
        })
    }
}

impl<T: HttpTransport> Worker<T> {
    fn target(&self, handle: &TargetHandle) -> Result<Arc<Target>, PluginFault> {
        self.targets
            .lock()
            .map_err(|_| state_fault())?
            .get(&key(handle))
            .cloned()
            .ok_or_else(|| WebhookFault::Config.into())
    }

    fn remaining(&self, deadline: MonoTime) -> Result<Duration, WebhookFault> {
        let timeout = deadline
            .0
            .saturating_sub(self.clock.now().0)
            .min(Duration::from_secs(30));
        if timeout.is_zero() {
            Err(WebhookFault::Timeout)
        } else {
            Ok(timeout)
        }
    }

    async fn secret(
        &self,
        reference: SecretRef,
        deadline: MonoTime,
    ) -> Result<SecretLease, WebhookFault> {
        let lease = self
            .secrets
            .read(reference, deadline)
            .await
            .map_err(|error| match error {
                HostFault::Timeout => WebhookFault::Timeout,
                HostFault::Missing | HostFault::AccessDenied => WebhookFault::Authentication,
                HostFault::Cancelled | HostFault::Unavailable => WebhookFault::Unavailable,
            })?;
        if lease.expose().is_empty() || lease.expose().len() > MAX_SECRET_BYTES {
            return Err(WebhookFault::Authentication);
        }
        Ok(lease)
    }

    async fn endpoint(
        &self,
        endpoint: &Endpoint,
        deadline: MonoTime,
    ) -> Result<RequestEndpoint, WebhookFault> {
        match endpoint {
            Endpoint::Public(url) => Ok(RequestEndpoint::Public(url.clone())),
            Endpoint::Secret(reference) => {
                let lease = self.secret(reference.clone(), deadline).await?;
                if !transport::valid_secret_endpoint(&lease) {
                    return Err(WebhookFault::Authentication);
                }
                Ok(RequestEndpoint::Secret(lease))
            }
        }
    }

    async fn prepare_post(
        &self,
        target: &Target,
        execution: &Execution,
    ) -> Result<HttpRequest, WebhookFault> {
        let invocation = Invocation::decode(&execution.intent.params)?;
        let body = invocation.body()?;
        let mut headers = Vec::new();
        if let Some(name) = &target.idempotency_key_header {
            let event_id = &invocation.event.id;
            if event_id.is_empty()
                || !event_id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
            {
                return Err(WebhookFault::Payload);
            }
            headers.push(HttpHeader {
                name: name.clone(),
                value: HeaderContents::Public(format!(
                    "filterlight-{event_id}-{}",
                    execution.intent.id.0
                )),
            });
        }
        let endpoint = self.endpoint(&target.url, execution.deadline).await?;
        let mut secret_bytes = 0;
        for (name, reference) in &target.headers {
            let lease = self.secret(reference.clone(), execution.deadline).await?;
            secret_bytes += lease.expose().len();
            if secret_bytes > MAX_SECRET_BYTES || !transport::valid_secret_header(&lease) {
                return Err(WebhookFault::Authentication);
            }
            headers.push(HttpHeader {
                name: name.clone(),
                value: HeaderContents::Secret(lease),
            });
        }
        Ok(HttpRequest {
            method: HttpMethod::Post,
            timeout: self.remaining(execution.deadline)?,
            endpoint,
            headers,
            body: Some(body),
        })
    }

    async fn execute(&self, execution: Execution) -> ExecutionCompletion {
        let started = self.clock.now();
        let execution_id = execution.id;
        let generation = execution.intent.target.generation;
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
        let not_sent = |fault| finish(ExecutionOutcome::Failed(fault), Delivery::NotSent);

        if execution.cancellation.is_cancelled() {
            return cancelled(Delivery::NotSent);
        }
        if execution.intent.action.0 != POST_ACTION {
            return not_sent(PluginFault::UNSUPPORTED);
        }
        let target = match self.target(&execution.intent.target) {
            Ok(target) => target,
            Err(error) => return not_sent(error),
        };
        let timeout = match self.remaining(execution.deadline) {
            Ok(timeout) => timeout,
            Err(error) => return not_sent(error.into()),
        };
        let prepared = tokio::select! {
            biased;
            () = execution.cancellation.cancelled() => return cancelled(Delivery::NotSent),
            result = tokio::time::timeout(timeout, self.prepare_post(&target, &execution)) => result,
        };
        let request = match prepared {
            Ok(Ok(request)) => request,
            Ok(Err(error)) => return not_sent(error.into()),
            Err(_) => return not_sent(WebhookFault::Timeout.into()),
        };
        if execution.cancellation.is_cancelled() {
            return cancelled(Delivery::NotSent);
        }

        let response = tokio::select! {
            biased;
            () = execution.cancellation.cancelled() => return cancelled(Delivery::Unknown),
            result = tokio::time::timeout(request.timeout, self.transport.send(request)) => {
                result.unwrap_or(Err(HttpFailure::Timeout))
            }
        };
        match response {
            Ok(response) if target.accepts(response.status) => {
                finish(ExecutionOutcome::Success, Delivery::Accepted)
            }
            Ok(response) => finish(
                ExecutionOutcome::Failed(status_fault(response.status)),
                Delivery::Unknown,
            ),
            Err(error) => {
                let (fault, delivery) = transport_fault(error);
                finish(ExecutionOutcome::Failed(fault), delivery)
            }
        }
    }

    async fn probe(&self, request: Probe) -> ProbeResult {
        let target = self.target(&request.target)?;
        let endpoint = target.health_url.as_ref().ok_or(PluginFault::UNSUPPORTED)?;
        let timeout = self.remaining(request.deadline)?;
        let response = tokio::time::timeout(timeout, async {
            let endpoint = self.endpoint(endpoint, request.deadline).await?;
            let request = HttpRequest {
                method: HttpMethod::Get,
                timeout: self.remaining(request.deadline)?,
                endpoint,
                headers: Vec::new(),
                body: None,
            };
            self.transport
                .send(request)
                .await
                .map_err(|error| transport_fault(error).0)
        })
        .await
        .map_err(|_| WebhookFault::Timeout)??;
        if (200..300).contains(&response.status) {
            Ok(())
        } else {
            Err(status_fault(response.status))
        }
    }
}

fn key(handle: &TargetHandle) -> TargetKey {
    (handle.id.clone(), handle.generation)
}

fn state_fault() -> PluginFault {
    PluginFault {
        kind: FaultKind::Protocol,
        code: PLUGIN_EXECUTION_FAILED.0,
    }
}

fn status_fault(status: u16) -> PluginFault {
    match status {
        401 | 403 => WebhookFault::Authentication.into(),
        429 => PluginFault {
            kind: FaultKind::Busy,
            code: WEBHOOK_UNAVAILABLE.0,
        },
        500..=599 => WebhookFault::Unavailable.into(),
        _ => PluginFault {
            kind: FaultKind::Rejected,
            code: WEBHOOK_UNAVAILABLE.0,
        },
    }
}

fn transport_fault(error: HttpFailure) -> (PluginFault, Delivery) {
    let (fault, delivery) = match error {
        HttpFailure::InvalidRequest => (WebhookFault::Config, Delivery::NotSent),
        HttpFailure::Connect => (WebhookFault::Unavailable, Delivery::NotSent),
        HttpFailure::Timeout => (WebhookFault::Timeout, Delivery::Unknown),
        HttpFailure::Unconfirmed => (WebhookFault::Unavailable, Delivery::Unknown),
    };
    (fault.into(), delivery)
}

#[cfg(test)]
mod tests;
