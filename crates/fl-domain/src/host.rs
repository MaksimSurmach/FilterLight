use crate::ids::{Game, OperationId, Revision, SecretRef};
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
    ReadSecret(SecretRef),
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
