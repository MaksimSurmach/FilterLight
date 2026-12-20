use super::{ConfigFault, ConfigProblem, ConfigSnapshot, MAX_REVISION};
use crate::pipeline::PipelineSet;
use fl_domain::ids::Revision;
use std::sync::Arc;

/// Mirrors the selected host configuration slots. No path or disk behavior is core-owned.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Backup {
    PreserveExisting,
    SaveLastGood,
    SaveMigrationBackup,
}

#[derive(Clone, Copy)]
pub enum Primary<'a> {
    Found(&'a [u8]),
    Missing,
    Unavailable,
    ReadOnly,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommitKey {
    pub revision: Revision,
    pub commit_id: String,
}

/// Passed to the host without formatting the private document contents.
pub enum StorageCommand {
    Write {
        key: CommitKey,
        document: Arc<[u8]>,
        expected_primary: Option<Arc<[u8]>>,
        backup: Backup,
    },
    /// The host must enqueue this read behind the corresponding write.
    ReadPrimary { key: CommitKey, attempt: u64 },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WriteOutcome {
    Committed,
    Rejected(WriteFault),
    /// The requester timed out or the host could not determine the publication result.
    Indeterminate,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WriteFault {
    AccessDenied,
    DiskFull,
    PrimaryChanged,
    Unavailable,
    ReadOnly,
}

impl WriteFault {
    pub const fn problem(self) -> ConfigProblem {
        match self {
            Self::DiskFull => ConfigProblem::DiskFull,
            Self::AccessDenied | Self::PrimaryChanged | Self::Unavailable | Self::ReadOnly => {
                ConfigProblem::WriteFailed
            }
        }
    }
}

pub enum StorageResult<'a> {
    Written {
        key: &'a CommitKey,
        outcome: WriteOutcome,
    },
    ReadPrimary {
        key: &'a CommitKey,
        attempt: u64,
        primary: Primary<'a>,
    },
}

pub enum CommitDecision {
    Ignored,
    Activated {
        pipelines: PipelineSet,
        reconciled: bool,
    },
    Rejected(WriteFault),
    ReadBack(StorageCommand),
    ReadBackUnavailable,
    NotCommitted,
    ReloadRequired,
}

impl CommitDecision {
    /// Pending uncertainty remains active during a failed read and after a divergent read.
    pub const fn problem(&self) -> Option<ConfigProblem> {
        match self {
            Self::Rejected(fault) => Some(fault.problem()),
            Self::ReadBack(_) | Self::ReadBackUnavailable | Self::ReloadRequired => {
                Some(ConfigProblem::CommitUnknown)
            }
            Self::Ignored | Self::Activated { .. } | Self::NotCommitted => None,
        }
    }
}

struct PendingCommit {
    key: CommitKey,
    next: ConfigSnapshot,
    pipelines: PipelineSet,
    bytes: Arc<[u8]>,
}

enum Transaction {
    Idle,
    Writing(PendingCommit),
    Reconciling {
        pending: PendingCommit,
        attempt: u64,
        reading: bool,
    },
    ReloadRequired,
}

pub struct ConfigState {
    current: ConfigSnapshot,
    primary: Option<Arc<[u8]>>,
    backup: Backup,
    writable: bool,
    safe_setup: bool,
    next_commit: u64,
    transaction: Transaction,
}

impl ConfigState {
    pub fn pending_pipelines(&self) -> Option<&PipelineSet> {
        match &self.transaction {
            Transaction::Writing(pending) => Some(&pending.pipelines),
            _ => None,
        }
    }

    pub fn cancel_before_dispatch(&mut self, key: &CommitKey) {
        if matches!(&self.transaction, Transaction::Writing(pending) if pending.key == *key) {
            self.transaction = Transaction::Idle;
        }
    }

    pub(super) fn new(
        current: ConfigSnapshot,
        primary: Option<&[u8]>,
        backup: Backup,
        writable: bool,
        safe_setup: bool,
    ) -> Self {
        Self {
            current,
            primary: primary.map(Arc::from),
            backup,
            writable,
            safe_setup,
            next_commit: 1,
            transaction: Transaction::Idle,
        }
    }

    pub const fn snapshot(&self) -> &ConfigSnapshot {
        &self.current
    }

    pub const fn external_execution_allowed(&self) -> bool {
        !self.safe_setup && !self.current.log_only
    }

    pub const fn is_read_only(&self) -> bool {
        !self.writable || matches!(self.transaction, Transaction::ReloadRequired)
    }

    pub(super) fn check_revision(&self, revision: Revision) -> Result<(), ConfigFault> {
        if revision != self.current.revision || matches!(self.transaction, Transaction::Writing(_))
        {
            return Err(ConfigFault::Conflict {
                current: self.current.revision,
            });
        }
        if matches!(self.transaction, Transaction::Reconciling { .. }) {
            return Err(ConfigFault::ReconciliationRequired);
        }
        if self.is_read_only() {
            return Err(ConfigFault::ReadOnly);
        }
        Ok(())
    }

    pub(super) fn next_key(&self, old_revision: Revision) -> Result<CommitKey, ConfigFault> {
        let revision = old_revision
            .0
            .checked_add(1)
            .filter(|&value| value <= MAX_REVISION)
            .map(Revision)
            .ok_or(ConfigFault::RevisionExhausted)?;
        // A changed attempt number always distinguishes retries within the actor.
        // Reconciliation additionally verifies exact bytes across process lifetimes.
        let commit_id = format!("r{}-{}", revision.0, self.next_commit);
        Ok(CommitKey {
            revision,
            commit_id,
        })
    }

    pub(super) fn begin(
        &mut self,
        key: CommitKey,
        next: ConfigSnapshot,
        pipelines: PipelineSet,
    ) -> Result<StorageCommand, ConfigFault> {
        let bytes =
            serde_json::to_vec(&next.value).map_err(|_| ConfigFault::ValidationUnavailable)?;
        if bytes.len() > super::MAX_CONFIG_BYTES {
            return Err(ConfigFault::DocumentTooLarge);
        }
        let bytes: Arc<[u8]> = bytes.into();
        let command = StorageCommand::Write {
            key: key.clone(),
            document: bytes.clone(),
            expected_primary: self.primary.clone(),
            backup: self.backup,
        };
        self.next_commit = self
            .next_commit
            .checked_add(1)
            .ok_or(ConfigFault::RevisionExhausted)?;
        self.transaction = Transaction::Writing(PendingCommit {
            key,
            next,
            pipelines,
            bytes,
        });
        Ok(command)
    }

    /// The actor calls this with a typed host completion or its own deadline outcome.
    pub fn finish_commit(&mut self, result: StorageResult<'_>) -> CommitDecision {
        let phase = std::mem::replace(&mut self.transaction, Transaction::Idle);
        match (phase, result) {
            (Transaction::Writing(pending), StorageResult::Written { key, outcome })
                if pending.key == *key =>
            {
                match outcome {
                    WriteOutcome::Committed => self.activate(pending, false),
                    WriteOutcome::Rejected(fault) => {
                        if matches!(fault, WriteFault::PrimaryChanged | WriteFault::ReadOnly) {
                            self.transaction = Transaction::ReloadRequired;
                        }
                        CommitDecision::Rejected(fault)
                    }
                    WriteOutcome::Indeterminate => {
                        let command = StorageCommand::ReadPrimary {
                            key: pending.key.clone(),
                            attempt: 1,
                        };
                        self.transaction = Transaction::Reconciling {
                            pending,
                            attempt: 1,
                            reading: true,
                        };
                        CommitDecision::ReadBack(command)
                    }
                }
            }
            (
                Transaction::Reconciling {
                    pending,
                    attempt,
                    reading: true,
                },
                StorageResult::ReadPrimary {
                    key,
                    attempt: received,
                    primary,
                },
            ) if pending.key == *key && received == attempt => match primary {
                Primary::Found(bytes) if bytes == pending.bytes.as_ref() => {
                    self.activate(pending, true)
                }
                Primary::Found(bytes) if Some(bytes) == self.primary.as_deref() => {
                    CommitDecision::NotCommitted
                }
                Primary::Missing if self.primary.is_none() => CommitDecision::NotCommitted,
                Primary::Unavailable => {
                    self.transaction = Transaction::Reconciling {
                        pending,
                        attempt,
                        reading: false,
                    };
                    CommitDecision::ReadBackUnavailable
                }
                Primary::Found(_) | Primary::Missing | Primary::ReadOnly => {
                    self.transaction = Transaction::ReloadRequired;
                    CommitDecision::ReloadRequired
                }
            },
            (phase, _) => {
                self.transaction = phase;
                CommitDecision::Ignored
            }
        }
    }

    pub fn retry_read_back(&mut self) -> Option<StorageCommand> {
        let Transaction::Reconciling {
            pending,
            attempt,
            reading,
        } = &mut self.transaction
        else {
            return None;
        };
        if *reading {
            return None;
        }
        *attempt = attempt.checked_add(1)?;
        *reading = true;
        Some(StorageCommand::ReadPrimary {
            key: pending.key.clone(),
            attempt: *attempt,
        })
    }

    fn activate(&mut self, pending: PendingCommit, reconciled: bool) -> CommitDecision {
        self.current = pending.next;
        self.primary = Some(pending.bytes);
        self.backup = Backup::SaveLastGood;
        self.safe_setup = false;
        self.writable = true;
        CommitDecision::Activated {
            pipelines: pending.pipelines,
            reconciled,
        }
    }
}
