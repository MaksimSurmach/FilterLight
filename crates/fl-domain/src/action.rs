use crate::diagnostics::ProblemCode;
use crate::ids::*;
use crate::time::MonoTime;
use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExecutionKind {
    Instant,
    Effect,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Connection {
    LocalPush,
    LocalPolling,
    CloudPush,
    CloudPolling,
}

/// Canonical UTF-8 schema document supplied by registration, not a validator type.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SchemaDocument(pub Arc<str>);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ActionDescriptor {
    pub id: ActionId,
    pub version: NonZeroU32,
    pub params_schema: SchemaDocument,
    pub execution: ExecutionKind,
    pub supports_cancel: bool,
    pub supports_restore: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PluginManifest {
    pub id: PluginId,
    pub name: String,
    pub version: String,
    pub connection: Connection,
    pub config_schema: SchemaDocument,
    pub actions: Vec<ActionDescriptor>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BoundAction {
    pub action: ActionId,
    pub entity: Option<EntityId>,
    pub resource_key: ResourceKey,
    pub constraints: SchemaDocument,
    pub evidence: CapabilityEvidence,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CapabilityEvidence {
    Manifest,
    Observed,
    UserConfirmed,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EntityDescriptor {
    pub id: EntityId,
    pub name: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CapabilitySnapshot {
    pub target: TargetHandle,
    pub revision: Revision,
    pub entities: Vec<EntityDescriptor>,
    pub actions: Vec<BoundAction>,
    /// Static manifests do not expire. Dynamic evidence must be rechecked after this time.
    pub valid_until: Option<MonoTime>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TargetHandle {
    pub id: TargetId,
    pub generation: Generation,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Delivery {
    NotSent,
    Accepted,
    Confirmed,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum FaultKind {
    #[error("transport failed")]
    Transport,
    #[error("operation timed out")]
    Timeout,
    #[error("authentication failed")]
    Auth,
    #[error("request rejected")]
    Rejected,
    #[error("target busy")]
    Busy,
    #[error("unsupported action")]
    Unsupported,
    #[error("protocol error")]
    Protocol,
    #[error("plugin panicked")]
    Panic,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
#[error("{kind}")]
pub struct PluginFault {
    pub kind: FaultKind,
    pub code: ProblemCode,
}

impl PluginFault {
    pub const UNSUPPORTED: Self = Self {
        kind: FaultKind::Unsupported,
        code: ProblemCode("plugin.unsupported"),
    };
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExecutionOutcome {
    Success,
    Failed(PluginFault),
}

/// Acknowledging cancellation ends the intent without manufacturing an action result.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ExecutionCompletion {
    Finished(ActionResult),
    Cancelled {
        execution_id: ExecutionId,
        generation: Generation,
        delivery: Delivery,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ActionResult {
    pub execution_id: ExecutionId,
    pub generation: Generation,
    pub outcome: ExecutionOutcome,
    pub delivery: Delivery,
    pub latency: Duration,
}

/// A validated action with a fixed target generation. Parameters contain no credentials.
#[derive(Clone)]
pub struct Intent {
    pub id: IntentId,
    pub run: RunId,
    pub seq: u64,
    pub session: Option<SessionId>,
    pub target: TargetHandle,
    pub resource: ResourceKey,
    pub action: ActionId,
    pub params: Arc<str>,
    pub priority: u8,
    pub start_deadline: MonoTime,
    pub duration: Duration,
}

pub type PluginFuture<T> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;

/// Read-only worker view. The runtime owns cancellation and enforces the deadline
/// even if a plugin fails to acknowledge it. Cancellation does not imply non-delivery.
pub trait Cancellation: Send + Sync {
    fn is_cancelled(&self) -> bool;
    fn cancelled(&self) -> PluginFuture<()>;
}

pub struct Execution {
    pub id: ExecutionId,
    pub intent: Intent,
    pub deadline: MonoTime,
    pub cancellation: Arc<dyn Cancellation>,
}

pub struct ValidateContext {
    pub config: Arc<str>,
    pub references: BTreeMap<String, SecretRef>,
}

pub struct SetupContext {
    pub target: TargetHandle,
    pub settings: ValidateContext,
    pub secrets: BTreeMap<String, SecretLease>,
    pub deadline: MonoTime,
}

pub struct Probe {
    pub target: TargetHandle,
    pub deadline: MonoTime,
}

pub struct RestoreRequest {
    pub target: TargetHandle,
    pub resource: ResourceKey,
    pub deadline: MonoTime,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FieldViolation {
    pub path: String,
    pub code: &'static str,
}

pub type Validation = Result<(), Vec<FieldViolation>>;
pub type ProbeResult = Result<(), PluginFault>;

/// Futures run off the core loop. A handle identifies one worker-owned connection.
/// Submit and await setup before execution. Teardown runs once after pending work stops.
/// Setup and read-only probe futures can be dropped at their deadlines. Teardown
/// must release any connection from partial setup. Work must stay owned by the
/// returned future and worker connection; do not detach device operations.
pub trait ActionPlugin: Send + Sync {
    fn manifest(&self) -> PluginManifest;
    fn validate(&self, ctx: ValidateContext) -> PluginFuture<Validation>;
    fn setup(&self, ctx: SetupContext) -> PluginFuture<Result<TargetHandle, PluginFault>>;
    fn execute(&self, request: Execution) -> PluginFuture<ExecutionCompletion>;
    fn probe(&self, request: Probe) -> PluginFuture<ProbeResult>;
    fn discover_capabilities(
        &self,
        _request: Probe,
    ) -> PluginFuture<Result<CapabilitySnapshot, PluginFault>> {
        Box::pin(async { Err(PluginFault::UNSUPPORTED) })
    }
    /// Capture pre-effect state in the worker connection, keyed by target and resource.
    /// On failure, discard any partial snapshot. A plugin that advertises restoration
    /// must implement both capture and restore. Teardown discards unused snapshots.
    fn capture_state(&self, _request: RestoreRequest) -> PluginFuture<ProbeResult> {
        Box::pin(async { Err(PluginFault::UNSUPPORTED) })
    }

    fn restore(&self, _request: RestoreRequest) -> PluginFuture<Result<(), PluginFault>> {
        Box::pin(async { Err(PluginFault::UNSUPPORTED) })
    }
    fn teardown(&self, target: TargetHandle) -> PluginFuture<Result<(), PluginFault>>;
}
