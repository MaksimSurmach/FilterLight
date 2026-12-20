use super::{CURRENT_SCHEMA_VERSION, ConfigFault, ConfigIssueKind};
use serde_json::Value;

pub(super) struct Migration {
    pub from: u64,
    /// Validate the old document before converting it. Only a complete
    /// migration can request the host's SaveMigrationBackup policy.
    pub apply: fn(Value) -> Result<Value, ConfigFault>,
}

pub(super) fn version(value: &Value) -> Result<u64, ConfigFault> {
    let candidate = value.get("schemaVersion");
    if let Some(version) = candidate.and_then(Value::as_u64) {
        return Ok(version);
    }
    // Preserve unrecognized newer schemas even if the numeric identifier
    // overflows u64. Never route them through corrupt-file recovery.
    if candidate
        .and_then(Value::as_f64)
        .is_some_and(|version| version > CURRENT_SCHEMA_VERSION as f64)
    {
        return Err(ConfigFault::UnsupportedVersion);
    }
    Err(ConfigFault::invalid(
        "/schemaVersion",
        ConfigIssueKind::Schema,
    ))
}

pub(super) fn advance(
    mut value: Value,
    current: u64,
    earliest: u64,
    migrations: &[Migration],
) -> Result<Value, ConfigFault> {
    if !(earliest..=CURRENT_SCHEMA_VERSION).contains(&current) {
        return Err(ConfigFault::UnsupportedVersion);
    }
    for from in current..CURRENT_SCHEMA_VERSION {
        let migration = migrations
            .iter()
            .find(|step| step.from == from)
            .ok_or(ConfigFault::UnsupportedVersion)?;
        value = (migration.apply)(value)?;
        if version(&value)? != from + 1 {
            return Err(ConfigFault::ValidationUnavailable);
        }
    }
    Ok(value)
}
