use crate::ids::{Game, OperationId, Revision, SecretLease, SecretRef, SessionId};
use crate::pipeline::Fact;
use crate::time::MonoTime;
use std::num::NonZeroU32;

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum SubmitFault {
    #[error("host queue is full")]
    Busy,
    #[error("host is stopping")]
    Stopping,
    #[error("host is unavailable")]
    Unavailable,
}

/// Omit Debug because commits can contain private paths. Only references belong in configuration.
pub enum HostCommand {
    /// A lookup obtains the start time. No session is trusted based on a PID alone.
    LookupProcess(NonZeroU32),
    InspectEnvironment(Game),
    CommitConfig {
        revision: Revision,
        bytes: Box<[u8]>,
    },
}

pub struct HostRequest {
    pub command: HostCommand,
    pub deadline: MonoTime,
}

pub trait HostPort: Send + Sync {
    /// Nonblocking. Success transfers ownership to the host until completion or timeout.
    /// The caller reserves completion capacity before submitting a request.
    fn submit(&self, request: HostRequest) -> Result<OperationId, SubmitFault>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum HostFault {
    #[error("operation timed out")]
    Timeout,
    #[error("operation cancelled")]
    Cancelled,
    #[error("access denied")]
    AccessDenied,
    #[error("requested object is missing")]
    Missing,
    #[error("host operation failed")]
    Unavailable,
}

/// Keep private paths out of diagnostic formatting.
pub struct ProcessFacts {
    pub session: SessionId,
    pub executable_path: String,
}

/// The host measures individual prerequisites. Detector selection belongs to the engine.
pub struct EnvironmentFacts {
    pub platform_supported: Fact<bool>,
    pub cloud_api_available: Fact<bool>,
    pub provider_running: Fact<bool>,
    pub volume_supported: Fact<bool>,
    pub foreign_sync_root: Fact<bool>,
    pub sounds_writable: Fact<bool>,
    pub filters_writable: Fact<bool>,
    pub root_connected: Fact<bool>,
}

pub enum HostReply {
    Process(ProcessFacts),
    Environment(EnvironmentFacts),
    ConfigCommitted(Revision),
}

pub struct HostCompletion {
    pub id: OperationId,
    pub result: Result<HostReply, HostFault>,
}

/// Worker-only channel. A lease cannot be placed in a core HostCompletion.
pub trait SecretPort: Send + Sync {
    fn read(
        &self,
        reference: SecretRef,
        deadline: MonoTime,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<SecretLease, HostFault>> + Send>>;
}
