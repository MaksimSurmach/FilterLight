use fl_contracts::generated::TargetConfig;
use fl_domain::action::{ActionDescriptor, ExecutionKind, SchemaDocument, TargetHandle};
use fl_domain::diagnostics::{ProblemCode, Severity};
use fl_domain::ids::{ActionId, Generation, ResourceKey, Revision, TargetId};
use fl_engine::config::{
    Backup, CommitDecision, CommitKey, ConfigFault, ConfigIssueKind, ConfigPatch, ConfigProblem,
    ConfigService, ConfigState, LoadOrigin, Primary, StorageCommand, StorageResult, WriteFault,
    WriteOutcome,
};
use fl_engine::filters::{SelectorKind, inspect_filter};
use fl_engine::pipeline::{ActionBinding, BindingError, ManifestRegistry};
use serde_json::{Value, json, to_vec};
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::Duration;

struct Registry;

impl ManifestRegistry for Registry {
    fn bind(
        &self,
        target: &TargetConfig,
        action: &ActionId,
        _: &Value,
    ) -> Result<ActionBinding, BindingError> {
        if action.0 != "post" {
            return Err(BindingError::MissingAction);
        }
        Ok(ActionBinding {
            target: TargetHandle {
                id: TargetId(target.id.clone()),
                generation: Generation(1),
            },
            resource: ResourceKey("fixture-resource".into()),
            descriptor: ActionDescriptor {
                id: action.clone(),
                version: NonZeroU32::MIN,
                params_schema: SchemaDocument(Arc::from(
                    r#"{"type":"object","additionalProperties":false}"#,
                )),
                execution: ExecutionKind::Instant,
                supports_cancel: false,
                supports_restore: false,
            },
            default_duration: Duration::ZERO,
        })
    }
}

fn valid_document() -> Value {
    json!({
        "schemaVersion": 1,
        "revision": 7,
        "commitId": "fixture-current",
        "games": {"poe1": {"enabled": true}},
        "targets": [{
            "id": "fixture-hook",
            "name": "Fixture webhook",
            "plugin": "webhook",
            "config": {},
            "secrets": {"url": "secret://targets/fixture-hook/url/v1"}
        }],
        "pipelines": [{
            "id": "fixture-pipeline",
            "name": "Fixture pipeline",
            "trigger": {"type": "drop"},
            "stages": [],
            "actions": [{"target": "fixture-hook", "action": "post", "params": {}}]
        }]
    })
}

fn load(service: &ConfigService, bytes: &[u8]) -> ConfigState {
    service
        .load(Primary::Found(bytes), None, &Registry)
        .unwrap()
        .state
}

fn patch(ops: Value) -> ConfigPatch {
    ConfigPatch::from_json(ops).unwrap()
}

fn port_change(port: u16) -> ConfigPatch {
    patch(json!([{"op": "add", "path": "/app", "value": {"uiPort": port}}]))
}

fn write_key(command: &StorageCommand) -> &CommitKey {
    let StorageCommand::Write { key, .. } = command else {
        panic!("expected write")
    };
    key
}

fn finish(
    state: &mut ConfigState,
    command: &StorageCommand,
    outcome: WriteOutcome,
) -> CommitDecision {
    state.finish_commit(StorageResult::Written {
        key: write_key(command),
        outcome,
    })
}

#[test]
fn mixed_selectors_fail_before_storage_but_explicit_group_exceptions_are_valid() {
    let service = ConfigService::new().unwrap();
    let filter =
        inspect_filter(b"Show\n  BaseType == Orb Shard\n  Class == Currency Cards\n").unwrap();
    let specific_id = |kind, value: &str| {
        let (suggestions, _) = filter.suggest(value, Some(kind));
        suggestions
            .into_iter()
            .find(|row| row.value == value)
            .unwrap()
            .specific_block_id
            .unwrap()
    };
    let orb = specific_id(SelectorKind::Item, "Orb");
    let shard = specific_id(SelectorKind::Item, "Shard");
    let class = specific_id(SelectorKind::Class, "Currency");
    let whole = filter.blocks()[0].id();
    let mut document = valid_document();
    document["filters"] = json!({
        "poe1": {
            "source": {"kind":"template"},
            "generatedName":"Fixture-One.filter",
            "bindings":[{"blockId":orb,"eventName":"orb"}]
        },
        "poe2": {
            "source": {"kind":"template"},
            "generatedName":"Fixture-Two.filter",
            "bindings":[{"blockId":whole,"eventName":"whole"}]
        }
    });
    let bytes = to_vec(&document).unwrap();
    let mut state = load(&service, &bytes);
    for (game, block) in [("poe1", &class), ("poe1", &orb)] {
        let rejected = service.prepare_patch(
            &mut state,
            Revision(7),
            patch(
                json!([{"op":"add","path":format!("/filters/{game}/bindings/-"),
                "value":{"blockId":block,"eventName":"conflict"}}]),
            ),
            &Registry,
        );
        let Err(ConfigFault::Invalid(issues)) = rejected else {
            panic!("an overlapping binding must not produce a storage command");
        };
        assert_eq!(issues.len(), 1);
        assert_eq!(
            issues[0].path,
            format!("/filters/{game}/bindings/1/blockId")
        );
        assert_eq!(issues[0].kind, ConfigIssueKind::ConflictingFields);
        assert_eq!(state.snapshot().revision(), Revision(7));
        assert_eq!(state.snapshot().document(), Some(&document));
    }

    let accepted = service
        .prepare_patch(
            &mut state,
            Revision(7),
            patch(json!([
                {"op":"add","path":"/filters/poe1/bindings/-","value":{"blockId":shard,"eventName":"shard"}},
                {"op":"add","path":"/filters/poe1/bindings/-","value":{"blockId":whole,"eventName":"fallback"}},
                {"op":"add","path":"/filters/poe2/bindings/-","value":{"blockId":orb,"eventName":"special"}}
            ])),
            &Registry,
        )
        .unwrap();
    assert!(matches!(
        finish(&mut state, &accepted, WriteOutcome::Committed),
        CommitDecision::Activated { .. }
    ));
    assert_eq!(state.snapshot().revision(), Revision(8));
}

#[test]
fn config_missing_file_is_first_run() {
    let service = ConfigService::new().unwrap();
    let mut loaded = service.load(Primary::Missing, None, &Registry).unwrap();
    assert_eq!(loaded.origin, LoadOrigin::FirstRun);
    assert_eq!(loaded.problem, None);
    assert!(loaded.write.is_none());
    assert_eq!(loaded.pipelines.active_count(), 0);
    assert!(!loaded.state.external_execution_allowed());
    let command = service
        .prepare_patch(
            &mut loaded.state,
            Revision(0),
            port_change(55504),
            &Registry,
        )
        .unwrap();
    assert!(matches!(
        command,
        StorageCommand::Write {
            expected_primary: None,
            backup: Backup::PreserveExisting,
            ..
        }
    ));
}

#[test]
fn config_corrupt_primary_loads_valid_last_good_without_overwriting() {
    let service = ConfigService::new().unwrap();
    let good = to_vec(&valid_document()).unwrap();
    let mut loaded = service
        .load(Primary::Found(b"{"), Some(&good), &Registry)
        .unwrap();
    assert_eq!(loaded.origin, LoadOrigin::LastGood);
    assert_eq!(loaded.problem, Some(ConfigProblem::Recovered));
    assert_eq!(
        ConfigProblem::Recovered.diagnostic(),
        (ProblemCode("config.recovered"), Severity::Warning)
    );
    assert_eq!(loaded.pipelines.active_count(), 1);
    assert_eq!(loaded.state.snapshot().revision(), Revision(7));
    assert!(loaded.state.external_execution_allowed());
    assert!(loaded.write.is_none());
    let command = service
        .prepare_patch(
            &mut loaded.state,
            Revision(7),
            port_change(55504),
            &Registry,
        )
        .unwrap();
    let StorageCommand::Write {
        expected_primary,
        backup,
        ..
    } = command
    else {
        panic!("expected write")
    };
    assert_eq!(expected_primary.as_deref(), Some(b"{".as_slice()));
    assert_eq!(backup, Backup::PreserveExisting);
}

#[test]
fn config_both_configs_invalid_disable_execution() {
    let service = ConfigService::new().unwrap();
    let loaded = service
        .load(Primary::Found(b"{"), Some(b"[]"), &Registry)
        .unwrap();
    assert_eq!(loaded.origin, LoadOrigin::Setup);
    assert_eq!(loaded.problem, Some(ConfigProblem::Invalid));
    assert_eq!(
        ConfigProblem::Invalid.diagnostic(),
        (ProblemCode("config.invalid"), Severity::Error)
    );
    assert!(!loaded.state.external_execution_allowed());
    assert_eq!(loaded.pipelines.active_count(), 0);
    assert!(loaded.write.is_none());
}

#[test]
fn config_future_version_is_never_overwritten() {
    let service = ConfigService::new().unwrap();
    let good = to_vec(&valid_document()).unwrap();
    for future in [
        br#"{"schemaVersion":2}"#.as_slice(),
        br#"{"schemaVersion":1e30}"#,
    ] {
        let mut loaded = service
            .load(Primary::Found(future), Some(&good), &Registry)
            .unwrap();
        assert_eq!(loaded.origin, LoadOrigin::Setup);
        assert_eq!(loaded.problem, Some(ConfigProblem::UnsupportedVersion));
        assert!(loaded.state.is_read_only());
        assert!(!loaded.state.external_execution_allowed());
        assert!(loaded.write.is_none());
        assert!(matches!(
            service.prepare_patch(
                &mut loaded.state,
                Revision(0),
                port_change(55504),
                &Registry
            ),
            Err(ConfigFault::ReadOnly)
        ));
    }
    assert_eq!(
        ConfigProblem::UnsupportedVersion.diagnostic(),
        (ProblemCode("config.unsupported_version"), Severity::Error)
    );
}

#[test]
fn config_unreadable_primary_is_not_treated_as_missing() {
    let service = ConfigService::new().unwrap();
    let good = to_vec(&valid_document()).unwrap();
    let loaded = service
        .load(Primary::Unavailable, Some(&good), &Registry)
        .unwrap();
    assert_eq!(loaded.origin, LoadOrigin::Setup);
    assert_eq!(loaded.problem, Some(ConfigProblem::ReadFailed));
    assert!(loaded.state.is_read_only());
    assert!(!loaded.state.external_execution_allowed());
    assert!(loaded.write.is_none());
}

#[test]
fn config_invalid_file_pipeline_is_isolated_until_repaired() {
    let service = ConfigService::new().unwrap();
    let mut doc = valid_document();
    let mut unknown_action = doc["pipelines"][0].clone();
    unknown_action["id"] = json!("invalid-action");
    unknown_action["actions"][0]["action"] = json!("unregistered");
    let mut invalid_shape = doc["pipelines"][0].clone();
    invalid_shape["id"] = json!("invalid-shape");
    invalid_shape["trigger"]["type"] = json!(17);
    doc["pipelines"]
        .as_array_mut()
        .unwrap()
        .extend([unknown_action, invalid_shape]);
    let bytes = to_vec(&doc).unwrap();
    let mut loaded = service
        .load(Primary::Found(&bytes), None, &Registry)
        .unwrap();
    assert_eq!(loaded.origin, LoadOrigin::Primary);
    assert_eq!(loaded.pipelines.active_count(), 1);
    let issues = loaded.state.snapshot().isolated_pipelines();
    assert!(
        issues
            .iter()
            .any(|issue| issue.path == "/pipelines/1/actions/0/action")
    );
    assert!(
        issues
            .iter()
            .any(|issue| issue.path.starts_with("/pipelines/2/"))
    );
    assert!(loaded.state.snapshot().document().is_none());
    assert!(matches!(
        service.prepare_patch(
            &mut loaded.state,
            Revision(7),
            port_change(55504),
            &Registry
        ),
        Err(ConfigFault::Invalid(_))
    ));
    let repair = patch(json!([
        {"op": "remove", "path": "/pipelines/2"},
        {"op": "remove", "path": "/pipelines/1"}
    ]));
    let command = service
        .prepare_patch(&mut loaded.state, Revision(7), repair, &Registry)
        .unwrap();
    assert!(matches!(
        command,
        StorageCommand::Write {
            backup: Backup::PreserveExisting,
            ..
        }
    ));
    let outcome = finish(&mut loaded.state, &command, WriteOutcome::Committed);
    assert!(
        matches!(outcome, CommitDecision::Activated { pipelines, .. } if pipelines.active_count() == 1)
    );
    assert!(loaded.state.snapshot().document().is_some());
}

#[test]
fn config_invalid_patch_is_atomic_and_returns_the_field() {
    let service = ConfigService::new().unwrap();
    let base = valid_document();
    let mut state = load(&service, &to_vec(&base).unwrap());
    let invalid = patch(json!([
        {"op": "add", "path": "/app", "value": {"language": "en"}},
        {"op": "add", "path": "/app/uiPort", "value": 55}
    ]));
    let result = service.prepare_patch(&mut state, Revision(7), invalid, &Registry);
    assert!(matches!(result, Err(ConfigFault::Invalid(issues)) if issues[0].path == "/app/uiPort"));
    assert_eq!(state.snapshot().document(), Some(&base));

    let invalid = patch(json!([
        {"op": "replace", "path": "/revision", "value": 8}
    ]));
    let result = service.prepare_patch(&mut state, Revision(7), invalid, &Registry);
    assert!(matches!(result, Err(ConfigFault::Invalid(issues)) if
        issues[0].path == "/revision" && issues[0].kind == ConfigIssueKind::CoreOwned));
    assert_eq!(state.snapshot().revision(), Revision(7));
    assert_eq!(state.snapshot().document(), Some(&base));
}

#[test]
fn config_checks_target_relationships_and_secret_fields() {
    let service = ConfigService::new().unwrap();
    let original = valid_document();
    let mut state = load(&service, &to_vec(&original).unwrap());
    let timing = patch(json!([
        {"op": "add", "path": "/targets/0/timeoutMs", "value": 1000},
        {"op": "add", "path": "/targets/0/connectTimeoutMs", "value": 2000}
    ]));
    let result = service.prepare_patch(&mut state, Revision(7), timing, &Registry);
    assert!(
        matches!(result, Err(ConfigFault::Invalid(issues)) if issues[0].path == "/targets/0/connectTimeoutMs")
    );
    let malformed = patch(json!([
        {"op": "replace", "path": "/targets/0/secrets/url", "value": "invalid-reference"}
    ]));
    let result = service.prepare_patch(&mut state, Revision(7), malformed, &Registry);
    assert!(
        matches!(result, Err(ConfigFault::Invalid(issues)) if issues[0].path.starts_with("/targets/0"))
    );
    assert_eq!(state.snapshot().document(), Some(&original));
}

#[test]
fn config_concurrent_revision_allows_one_commit() {
    let service = ConfigService::new().unwrap();
    let current = to_vec(&valid_document()).unwrap();
    let mut state = load(&service, &current);
    let first = service
        .prepare_patch(&mut state, Revision(7), port_change(55504), &Registry)
        .unwrap();
    let StorageCommand::Write {
        document,
        expected_primary,
        backup,
        key,
    } = &first
    else {
        panic!("expected write")
    };
    assert_eq!(expected_primary.as_deref(), Some(current.as_slice()));
    assert_eq!(*backup, Backup::SaveLastGood);
    let persisted: Value = serde_json::from_slice(document).unwrap();
    assert_eq!(persisted["revision"], 8);
    assert_eq!(persisted["commitId"], key.commit_id);
    assert_eq!(state.snapshot().revision(), Revision(7));
    assert!(matches!(
        service.prepare_patch(&mut state, Revision(7), port_change(55506), &Registry),
        Err(ConfigFault::Conflict {
            current: Revision(7)
        })
    ));
    let wrong = CommitKey {
        revision: key.revision,
        commit_id: "stale-attempt".into(),
    };
    assert!(matches!(
        state.finish_commit(StorageResult::Written {
            key: &wrong,
            outcome: WriteOutcome::Committed
        }),
        CommitDecision::Ignored
    ));
    assert!(
        matches!(finish(&mut state, &first, WriteOutcome::Committed), CommitDecision::Activated {
        pipelines, reconciled: false
    } if pipelines.revision() == Revision(8))
    );
    assert_eq!(state.snapshot().revision(), Revision(8));
    assert_eq!(state.snapshot().document(), Some(&persisted));
    assert!(matches!(
        service.prepare_patch(&mut state, Revision(7), port_change(55506), &Registry),
        Err(ConfigFault::Conflict {
            current: Revision(8)
        })
    ));
}

#[test]
fn config_definite_storage_errors_preserve_the_old_revision() {
    let service = ConfigService::new().unwrap();
    let original = valid_document();
    let mut state = load(&service, &to_vec(&original).unwrap());
    let mut keys = Vec::new();
    for (fault, problem) in [
        (WriteFault::AccessDenied, ConfigProblem::WriteFailed),
        (WriteFault::DiskFull, ConfigProblem::DiskFull),
    ] {
        let command = service
            .prepare_patch(&mut state, Revision(7), port_change(55504), &Registry)
            .unwrap();
        keys.push(write_key(&command).clone());
        let result = finish(&mut state, &command, WriteOutcome::Rejected(fault));
        assert!(matches!(result, CommitDecision::Rejected(reported) if reported == fault));
        assert_eq!(result.problem(), Some(problem));
        assert_eq!(state.snapshot().document(), Some(&original));
    }
    assert_ne!(keys[0].commit_id, keys[1].commit_id);
}

#[test]
fn config_late_rename_requires_reconciliation_before_switching() {
    let service = ConfigService::new().unwrap();
    let current = to_vec(&valid_document()).unwrap();
    let mut state = load(&service, &current);
    let command = service
        .prepare_patch(&mut state, Revision(7), port_change(55504), &Registry)
        .unwrap();
    let StorageCommand::Write { document, .. } = &command else {
        panic!("expected write")
    };
    let result = finish(&mut state, &command, WriteOutcome::Indeterminate);
    assert_eq!(result.problem(), Some(ConfigProblem::CommitUnknown));
    assert_eq!(
        ConfigProblem::CommitUnknown.diagnostic(),
        (ProblemCode("storage.commit_unknown"), Severity::Error)
    );
    let CommitDecision::ReadBack(StorageCommand::ReadPrimary { key, attempt }) = result else {
        panic!("expected readback")
    };
    assert_eq!(state.snapshot().revision(), Revision(7));
    assert!(matches!(
        service.prepare_patch(&mut state, Revision(7), port_change(55505), &Registry),
        Err(ConfigFault::ReconciliationRequired)
    ));
    assert!(matches!(
        finish(&mut state, &command, WriteOutcome::Committed),
        CommitDecision::Ignored
    ));
    let unavailable = state.finish_commit(StorageResult::ReadPrimary {
        key: &key,
        attempt,
        primary: Primary::Unavailable,
    });
    assert!(matches!(unavailable, CommitDecision::ReadBackUnavailable));

    let Some(StorageCommand::ReadPrimary { attempt: retry, .. }) = state.retry_read_back() else {
        panic!("expected retry")
    };
    assert!(retry > attempt);
    assert!(state.retry_read_back().is_none());
    assert!(matches!(
        state.finish_commit(StorageResult::ReadPrimary {
            key: &key,
            attempt,
            primary: Primary::Found(document),
        }),
        CommitDecision::Ignored
    ));
    assert!(matches!(state.finish_commit(StorageResult::ReadPrimary {
        key: &key, attempt: retry, primary: Primary::Found(document),
    }), CommitDecision::Activated { reconciled: true, pipelines } if pipelines.revision() == Revision(8)));
    assert_eq!(state.snapshot().revision(), Revision(8));
}

#[test]
fn config_readback_distinguishes_previous_and_divergent_primary() {
    let service = ConfigService::new().unwrap();
    let current = to_vec(&valid_document()).unwrap();
    for divergent in [false, true] {
        let mut state = load(&service, &current);
        let command = service
            .prepare_patch(&mut state, Revision(7), port_change(55504), &Registry)
            .unwrap();
        let CommitDecision::ReadBack(StorageCommand::ReadPrimary { key, attempt }) =
            finish(&mut state, &command, WriteOutcome::Indeterminate)
        else {
            panic!("expected readback")
        };
        // Same identifier with a different document cannot prove this write committed.
        let alternate =
            to_vec(&json!({"revision": key.revision.0, "commitId": key.commit_id})).unwrap();
        let bytes = if divergent { &alternate } else { &current };
        let result = state.finish_commit(StorageResult::ReadPrimary {
            key: &key,
            attempt,
            primary: Primary::Found(bytes),
        });
        assert_eq!(state.snapshot().revision(), Revision(7));
        if divergent {
            assert!(matches!(result, CommitDecision::ReloadRequired));
            assert!(matches!(
                service.prepare_patch(&mut state, Revision(7), port_change(55505), &Registry),
                Err(ConfigFault::ReadOnly)
            ));
        } else {
            assert!(matches!(result, CommitDecision::NotCommitted));
            assert!(
                service
                    .prepare_patch(&mut state, Revision(7), port_change(55505), &Registry)
                    .is_ok()
            );
        }
    }
}

#[test]
fn config_rejects_an_amplified_intermediate_patch_document() {
    let service = ConfigService::new().unwrap();
    let base = to_vec(&valid_document()).unwrap();
    let mut state = load(&service, &base);
    let large = "x".repeat(33_000);
    let mut operations = vec![json!({"op":"add","path":"/temporary","value":[large]})];
    // Double the document on each copy. A later remove would make the
    // finished patch small, but the actor must reject excessive expansion.
    operations
        .extend((0..10).map(|_| json!({"op":"copy","from":"/temporary","path":"/temporary/-"})));
    operations.push(json!({"op":"remove","path":"/temporary"}));
    assert!(matches!(
        service.prepare_patch(
            &mut state,
            Revision(7),
            patch(Value::Array(operations)),
            &Registry
        ),
        Err(ConfigFault::DocumentTooLarge)
    ));
    assert_eq!(state.snapshot().revision(), Revision(7));
}

#[test]
fn config_invalid_duplicate_cannot_leave_one_owner_active() {
    let service = ConfigService::new().unwrap();
    let mut doc = valid_document();
    let mut invalid_duplicate = doc["pipelines"][0].clone();
    invalid_duplicate["trigger"]["type"] = json!(17);
    doc["pipelines"]
        .as_array_mut()
        .unwrap()
        .push(invalid_duplicate);
    let bytes = to_vec(&doc).unwrap();
    let loaded = service
        .load(Primary::Found(&bytes), None, &Registry)
        .unwrap();
    assert_eq!(loaded.pipelines.active_count(), 0);
    assert!(
        loaded
            .state
            .snapshot()
            .isolated_pipelines()
            .iter()
            .any(|issue| issue.path == "/pipelines/0/id")
    );
}

#[test]
fn config_read_only_reconciliation_blocks_further_writes() {
    let service = ConfigService::new().unwrap();
    let current = to_vec(&valid_document()).unwrap();
    let mut state = load(&service, &current);
    let command = service
        .prepare_patch(&mut state, Revision(7), port_change(55504), &Registry)
        .unwrap();
    let CommitDecision::ReadBack(StorageCommand::ReadPrimary { key, attempt }) =
        finish(&mut state, &command, WriteOutcome::Indeterminate)
    else {
        panic!("expected readback")
    };
    assert!(matches!(
        state.finish_commit(StorageResult::ReadPrimary {
            key: &key,
            attempt,
            primary: Primary::ReadOnly
        }),
        CommitDecision::ReloadRequired
    ));
    assert!(state.is_read_only());
    assert_eq!(state.snapshot().revision(), Revision(7));
    assert!(state.retry_read_back().is_none());
}
