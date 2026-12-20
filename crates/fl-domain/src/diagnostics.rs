use crate::ids::*;
use crate::time::MonoTime;
use std::collections::BTreeMap;
use std::time::SystemTime;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Severity {
    Warning,
    Error,
    Critical,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Lifecycle {
    Active,
    Resolved,
}

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Subject {
    Core,
    Host,
    Storage,
    WebServer,
    Network,
    Game(Game),
    Session(SessionId),
    Source(Game, SourceId),
    Filter(Game),
    Sound(Game, EventName),
    Pipeline(PipelineId),
    Stage(PipelineId, StageId),
    Plugin(PluginId),
    Target(TargetId),
    Resource(ResourceKey),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Recovery {
    Automatic,
    AfterConfigChange,
    AfterUserAction,
    AfterRestart,
    None,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Remedy {
    Retry,
    OpenSettings,
    SelectFolder,
    RegenerateFilter,
    ReplaceSecret,
    Restart,
    CopyDiagnostics,
}

/// Only named, sanitized message parameters may be projected to clients.
#[derive(Clone, PartialEq)]
pub enum SafeParam {
    Text(String),
    Number(f64),
    Flag(bool),
}

pub type SafeParams = BTreeMap<String, SafeParam>;

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ProblemCode(pub &'static str);

pub const CORE_INVARIANT_FAILED: (ProblemCode, Severity) =
    (ProblemCode("core.invariant_failed"), Severity::Critical);
pub const PLUGIN_EXECUTION_FAILED: (ProblemCode, Severity) =
    (ProblemCode("plugin.execution_failed"), Severity::Error);

#[derive(Clone, PartialEq)]
pub struct Problem {
    pub id: ProblemId,
    pub code: ProblemCode,
    pub severity: Severity,
    pub subject: Subject,
    pub lifecycle: Lifecycle,
    pub first_seen: SystemTime,
    pub last_seen: SystemTime,
    pub occurrences: u64,
    pub resolved_at: Option<SystemTime>,
    pub acknowledged_at: Option<SystemTime>,
    pub retryable: bool,
    pub recovery: Recovery,
    pub next_retry_at: Option<SystemTime>,
    pub cause: Option<ProblemId>,
    pub impact: Vec<PipelineId>,
    pub details: SafeParams,
    pub actions: Vec<Remedy>,
    pub diagnostic_id: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HealthState {
    Disabled,
    Starting,
    Waiting,
    Healthy,
    Degraded,
    Unavailable,
    Blocked,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HealthEvidence {
    Passive,
    ActiveProbe,
    UserConfirmed,
    Inferred,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Health {
    pub subject: Subject,
    pub state: HealthState,
    pub evidence: HealthEvidence,
    pub checked_at: Option<SystemTime>,
    pub last_success: Option<SystemTime>,
    pub last_failure: Option<SystemTime>,
    pub consecutive_failures: u32,
    pub consecutive_successes: u32,
    pub latency: Option<std::time::Duration>,
    pub next_check: Option<MonoTime>,
    pub problems: Vec<ProblemId>,
}
