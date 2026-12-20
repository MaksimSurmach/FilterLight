use super::migration::Migration;
use super::*;
use crate::pipeline::{ActionBinding, BindingError};
use fl_contracts::generated::TargetConfig;
use fl_domain::ids::ActionId;

struct NoActions;

impl ManifestRegistry for NoActions {
    fn bind(
        &self,
        _: &TargetConfig,
        _: &ActionId,
        _: &Value,
    ) -> Result<ActionBinding, BindingError> {
        panic!("this configuration has no actions")
    }
}

fn test_predecessor(mut value: Value) -> Result<Value, ConfigFault> {
    // The test-only predecessor differs from v1 by the addition of commitId.
    // The transformed document still goes through all v1 validation.
    if value.get("commitId").is_some() {
        return Err(ConfigFault::invalid("/commitId", ConfigIssueKind::Schema));
    }
    value["schemaVersion"] = json!(1);
    Ok(value)
}

#[test]
fn config_migration_preserves_previous_document() {
    let mut service = ConfigService::new().unwrap();
    service.earliest = 0;
    service.migrations = &[Migration {
        from: 0,
        apply: test_predecessor,
    }];

    let old = include_bytes!("fixtures/v0.json");
    let mut loaded = service.load(Primary::Found(old), None, &NoActions).unwrap();
    assert_eq!(loaded.origin, LoadOrigin::Migrating);
    assert!(!loaded.state.external_execution_allowed());
    assert_eq!(loaded.pipelines.revision(), Revision(0));

    let Some(StorageCommand::Write {
        key,
        document,
        expected_primary,
        backup,
    }) = loaded.write
    else {
        panic!("expected migration write")
    };
    assert_eq!(backup, Backup::SaveMigrationBackup);
    assert_eq!(expected_primary.as_deref(), Some(old.as_slice()));
    let migrated: Value = serde_json::from_slice(&document).unwrap();
    assert_eq!(migrated["schemaVersion"], 1);
    assert_eq!(migrated["revision"], 8);
    assert_eq!(migrated["commitId"], key.commit_id);
    assert!(matches!(
        loaded.state.finish_commit(StorageResult::Written { key: &key, outcome: WriteOutcome::Committed }),
        CommitDecision::Activated { pipelines, .. } if pipelines.revision() == Revision(8)
    ));
    assert_eq!(loaded.state.snapshot().document(), Some(&migrated));
    assert!(!loaded.state.is_read_only());
}

#[test]
fn config_earliest_production_schema_does_not_invent_a_predecessor() {
    let service = ConfigService::new().unwrap();
    let old = include_bytes!("fixtures/v0.json");
    let loaded = service.load(Primary::Found(old), None, &NoActions).unwrap();
    assert_eq!(loaded.problem, Some(ConfigProblem::UnsupportedVersion));
    assert!(loaded.state.is_read_only());
    assert!(loaded.write.is_none());
}
