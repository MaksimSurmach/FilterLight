//! Validates config on the actor and coordinates I/O through typed host effects.
mod migration;
mod patch;
mod storage;
mod validation;

pub use patch::ConfigPatch;
pub use storage::{
    Backup, CommitDecision, CommitKey, ConfigState, Primary, StorageCommand, StorageResult,
    WriteFault, WriteOutcome,
};

use crate::pipeline::{CompileError, CompileMode, ManifestRegistry, PipelineSet};
use fl_contracts::{ContractValidator, SchemaSetupError};
use fl_domain::diagnostics::{ProblemCode, Severity};
use fl_domain::ids::Revision;
use migration::Migration;
use serde_json::{Value, json};

pub const CURRENT_SCHEMA_VERSION: u64 = 1;
pub const EARLIEST_SUPPORTED_SCHEMA_VERSION: u64 = 1;
const MAX_REVISION: u64 = 9_007_199_254_740_991;
const MAX_CONFIG_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConfigIssueKind {
    Schema,
    CoreOwned,
    ConflictingFields,
    DuplicateTarget,
    Pipeline(CompileError),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ConfigIssue {
    pub path: String,
    pub kind: ConfigIssueKind,
}

impl ConfigIssue {
    fn new(path: impl Into<String>, kind: ConfigIssueKind) -> Self {
        Self {
            path: path.into(),
            kind,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum ConfigFault {
    #[error("configuration is not valid")]
    Invalid(Vec<ConfigIssue>),
    #[error("the configuration patch is malformed")]
    MalformedPatch,
    #[error("configuration patch operation {operation} could not be applied")]
    PatchOperation { operation: usize },
    #[error("configuration revision conflict")]
    Conflict { current: Revision },
    #[error("an earlier write must be reconciled")]
    ReconciliationRequired,
    #[error("configuration is read-only")]
    ReadOnly,
    #[error("the configuration schema version is unsupported")]
    UnsupportedVersion,
    #[error("configuration validation is unavailable")]
    ValidationUnavailable,
    #[error("the configuration document exceeds the storage size limit")]
    DocumentTooLarge,
    #[error("configuration revisions are exhausted")]
    RevisionExhausted,
}

impl ConfigFault {
    fn invalid(path: &str, kind: ConfigIssueKind) -> Self {
        Self::Invalid(vec![ConfigIssue::new(path, kind)])
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConfigProblem {
    Invalid,
    Recovered,
    UnsupportedVersion,
    ReadFailed,
    WriteFailed,
    DiskFull,
    CommitUnknown,
}

impl ConfigProblem {
    pub const fn diagnostic(self) -> (ProblemCode, Severity) {
        match self {
            Self::Invalid => (ProblemCode("config.invalid"), Severity::Error),
            Self::Recovered => (ProblemCode("config.recovered"), Severity::Warning),
            Self::UnsupportedVersion => {
                (ProblemCode("config.unsupported_version"), Severity::Error)
            }
            Self::ReadFailed => (ProblemCode("storage.read_failed"), Severity::Error),
            Self::WriteFailed => (ProblemCode("storage.write_failed"), Severity::Error),
            Self::DiskFull => (ProblemCode("storage.disk_full"), Severity::Error),
            Self::CommitUnknown => (ProblemCode("storage.commit_unknown"), Severity::Error),
        }
    }
}

/// A private authored document is retained for full-document patch validation.
/// It has no diagnostic formatting and is never exposed while invalid rules remain.
pub struct ConfigSnapshot {
    value: Value,
    revision: Revision,
    commit_id: String,
    isolated: Vec<ConfigIssue>,
    log_only: bool,
}

impl ConfigSnapshot {
    /// Runtime settings never include unvalidated authored pipeline fragments.
    /// The compiled PipelineSet supplies all executable rules.
    pub fn runtime_settings(&self) -> Value {
        let mut settings = self.value.clone();
        settings["pipelines"] = json!([]);
        settings
    }

    pub const fn revision(&self) -> Revision {
        self.revision
    }

    pub fn commit_id(&self) -> &str {
        &self.commit_id
    }

    pub fn document(&self) -> Option<&Value> {
        self.isolated.is_empty().then_some(&self.value)
    }

    pub fn isolated_pipelines(&self) -> &[ConfigIssue] {
        &self.isolated
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LoadOrigin {
    FirstRun,
    Primary,
    LastGood,
    Setup,
    Migrating,
}

pub struct LoadDecision {
    pub origin: LoadOrigin,
    pub state: ConfigState,
    pub pipelines: PipelineSet,
    pub problem: Option<ConfigProblem>,
    /// A startup migration is activated only after the host acknowledges this command.
    pub write: Option<StorageCommand>,
}

pub struct ConfigService {
    validator: ContractValidator,
    earliest: u64,
    migrations: &'static [Migration],
}

impl ConfigService {
    /// Validate an editor draft without staging a write or mutating the live state.
    pub fn validate_document(
        &self,
        document: Value,
        manifests: &impl ManifestRegistry,
    ) -> Result<(), ConfigFault> {
        self.compile_preview(document, manifests).map(|_| ())
    }
    /// Return the same validated plan as a live edit without creating a pending commit.
    pub fn compile_preview(
        &self,
        document: Value,
        manifests: &impl ManifestRegistry,
    ) -> Result<PipelineSet, ConfigFault> {
        validation::validate(document, &self.validator, manifests, CompileMode::LivePatch)
            .map(|(_, pipelines)| pipelines)
    }
    pub fn new() -> Result<Self, SchemaSetupError> {
        Ok(Self {
            validator: ContractValidator::new()?,
            earliest: EARLIEST_SUPPORTED_SCHEMA_VERSION,
            migrations: &[],
        })
    }

    pub fn load(
        &self,
        primary: Primary<'_>,
        last_good: Option<&[u8]>,
        manifests: &impl ManifestRegistry,
    ) -> Result<LoadDecision, ConfigFault> {
        let bytes = match primary {
            Primary::Missing => {
                return self.setup(None, LoadOrigin::FirstRun, true, None, manifests);
            }
            Primary::ReadOnly | Primary::Unavailable => {
                return self.setup(
                    None,
                    LoadOrigin::Setup,
                    false,
                    Some(ConfigProblem::ReadFailed),
                    manifests,
                );
            }
            Primary::Found(bytes) if bytes.len() <= MAX_CONFIG_BYTES => bytes,
            Primary::Found(_) => {
                return self.setup(
                    None,
                    LoadOrigin::Setup,
                    false,
                    Some(ConfigProblem::ReadFailed),
                    manifests,
                );
            }
        };
        match self.load_primary(bytes, manifests) {
            Ok(loaded) => Ok(loaded),
            Err(ConfigFault::UnsupportedVersion) => self.setup(
                None,
                LoadOrigin::Setup,
                false,
                Some(ConfigProblem::UnsupportedVersion),
                manifests,
            ),
            Err(ConfigFault::Invalid(_)) => {
                if let Some(backup) = last_good {
                    match self.read_current(backup, manifests, CompileMode::LivePatch) {
                        Ok((snapshot, pipelines)) => {
                            return Ok(LoadDecision {
                                origin: LoadOrigin::LastGood,
                                state: ConfigState::new(
                                    snapshot,
                                    Some(bytes),
                                    Backup::PreserveExisting,
                                    true,
                                    false,
                                ),
                                pipelines,
                                problem: Some(ConfigProblem::Recovered),
                                write: None,
                            });
                        }
                        Err(
                            ConfigFault::Invalid(_)
                            | ConfigFault::UnsupportedVersion
                            | ConfigFault::DocumentTooLarge,
                        ) => {}
                        Err(fault) => return Err(fault),
                    }
                }
                self.setup(
                    Some(bytes),
                    LoadOrigin::Setup,
                    true,
                    Some(ConfigProblem::Invalid),
                    manifests,
                )
            }
            Err(fault) => Err(fault),
        }
    }

    pub fn prepare_patch(
        &self,
        state: &mut ConfigState,
        revision: Revision,
        patch: ConfigPatch,
        manifests: &impl ManifestRegistry,
    ) -> Result<StorageCommand, ConfigFault> {
        state.check_revision(revision)?;
        let current = &state.snapshot().value;
        let mut candidate = patch.apply(current)?;

        for field in ["/schemaVersion", "/revision", "/commitId"] {
            if current.pointer(field) != candidate.pointer(field) {
                return Err(ConfigFault::invalid(field, ConfigIssueKind::CoreOwned));
            }
        }

        let key = state.next_key(revision)?;
        validation::write_identity(&mut candidate, key.revision, &key.commit_id)?;
        let (snapshot, pipelines) = validation::validate(
            candidate,
            &self.validator,
            manifests,
            CompileMode::LivePatch,
        )?;
        state.begin(key, snapshot, pipelines)
    }

    fn load_primary(
        &self,
        bytes: &[u8],
        manifests: &impl ManifestRegistry,
    ) -> Result<LoadDecision, ConfigFault> {
        let value = parse(bytes)?;
        let schema_version = migration::version(&value)?;
        if schema_version != CURRENT_SCHEMA_VERSION {
            return self.migrate(bytes, value, schema_version, manifests);
        }

        let (snapshot, pipelines) =
            validation::validate(value, &self.validator, manifests, CompileMode::Persisted)?;
        let backup = if snapshot.isolated.is_empty() {
            Backup::SaveLastGood
        } else {
            Backup::PreserveExisting
        };
        Ok(LoadDecision {
            origin: LoadOrigin::Primary,
            state: ConfigState::new(snapshot, Some(bytes), backup, true, false),
            pipelines,
            problem: None,
            write: None,
        })
    }

    fn read_current(
        &self,
        bytes: &[u8],
        manifests: &impl ManifestRegistry,
        mode: CompileMode,
    ) -> Result<(ConfigSnapshot, PipelineSet), ConfigFault> {
        let value = parse(bytes)?;
        if migration::version(&value)? != CURRENT_SCHEMA_VERSION {
            return Err(ConfigFault::UnsupportedVersion);
        }
        validation::validate(value, &self.validator, manifests, mode)
    }

    fn migrate(
        &self,
        original: &[u8],
        value: Value,
        version: u64,
        manifests: &impl ManifestRegistry,
    ) -> Result<LoadDecision, ConfigFault> {
        let mut candidate = migration::advance(value, version, self.earliest, self.migrations)?;
        let old_revision = candidate
            .get("revision")
            .and_then(Value::as_u64)
            .map(Revision)
            .ok_or_else(|| ConfigFault::invalid("/revision", ConfigIssueKind::Schema))?;
        let (initial, empty) = self.default_snapshot(manifests)?;
        let mut state = ConfigState::new(
            initial,
            Some(original),
            Backup::SaveMigrationBackup,
            false,
            true,
        );
        let key = state.next_key(old_revision)?;
        validation::write_identity(&mut candidate, key.revision, &key.commit_id)?;
        let (snapshot, pipelines) = validation::validate(
            candidate,
            &self.validator,
            manifests,
            CompileMode::LivePatch,
        )?;
        let write = state.begin(key, snapshot, pipelines)?;
        Ok(LoadDecision {
            origin: LoadOrigin::Migrating,
            state,
            pipelines: empty,
            problem: None,
            write: Some(write),
        })
    }

    fn setup(
        &self,
        original: Option<&[u8]>,
        origin: LoadOrigin,
        writable: bool,
        problem: Option<ConfigProblem>,
        manifests: &impl ManifestRegistry,
    ) -> Result<LoadDecision, ConfigFault> {
        let (snapshot, pipelines) = self.default_snapshot(manifests)?;
        Ok(LoadDecision {
            origin,
            state: ConfigState::new(snapshot, original, Backup::PreserveExisting, writable, true),
            pipelines,
            problem,
            write: None,
        })
    }

    fn default_snapshot(
        &self,
        manifests: &impl ManifestRegistry,
    ) -> Result<(ConfigSnapshot, PipelineSet), ConfigFault> {
        validation::validate(
            json!({
                "schemaVersion": CURRENT_SCHEMA_VERSION,
                "revision": 0,
                "commitId": "first-run",
                "games": {},
                "targets": [],
                "pipelines": []
            }),
            &self.validator,
            manifests,
            CompileMode::LivePatch,
        )
    }
}

fn parse(bytes: &[u8]) -> Result<Value, ConfigFault> {
    if bytes.len() > MAX_CONFIG_BYTES {
        return Err(ConfigFault::DocumentTooLarge);
    }
    serde_json::from_slice(bytes).map_err(|_| ConfigFault::invalid("", ConfigIssueKind::Schema))
}

#[cfg(test)]
#[path = "../../../../tests/scenarios/config/migration.rs"]
mod tests;
