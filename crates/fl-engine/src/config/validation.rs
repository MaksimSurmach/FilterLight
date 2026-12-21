use super::{ConfigFault, ConfigIssue, ConfigIssueKind, ConfigSnapshot};
use crate::filters::first_scope_overlap;
use crate::pipeline::{
    CompileError, CompileFailure, CompileMode, ManifestRegistry, PipelineIssue, PipelineSet,
    compile,
};
use fl_contracts::generated::ConfigDocument;
use fl_contracts::{ContractError, SchemaValidator};
use fl_domain::ids::Revision;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const CONFIG_SCHEMA: &str = "https://filterlight.local/schemas/config/config-document.schema.json";

pub(super) fn validate(
    value: Value,
    validator: &impl SchemaValidator,
    manifests: &impl ManifestRegistry,
    mode: CompileMode,
) -> Result<(ConfigSnapshot, PipelineSet), ConfigFault> {
    let mut invalid_indices = BTreeSet::new();
    let mut isolated = Vec::new();
    match validator.validate(CONFIG_SCHEMA, &value) {
        Ok(()) => {}
        Err(ContractError::InvalidParams(fields)) => {
            let issues: Vec<_> = fields
                .into_iter()
                .map(|field| ConfigIssue::new(field.path, ConfigIssueKind::Schema))
                .collect();
            for issue in &issues {
                match (mode, pipeline_index(&issue.path)) {
                    (CompileMode::Persisted, Some(index)) => {
                        invalid_indices.insert(index);
                        isolated.push(issue.clone());
                    }
                    _ => return Err(ConfigFault::Invalid(issues)),
                }
            }
        }
        Err(_) => return Err(ConfigFault::ValidationUnavailable),
    }

    let mut input = value.clone();
    let Some(pipelines) = input.get_mut("pipelines").and_then(Value::as_array_mut) else {
        return Err(ConfigFault::invalid("/pipelines", ConfigIssueKind::Schema));
    };
    let mut locations = BTreeMap::<String, Vec<usize>>::new();
    for (index, pipeline) in pipelines.iter().enumerate() {
        if let Some(id) = pipeline.get("id").and_then(Value::as_str) {
            locations.entry(id.to_owned()).or_default().push(index);
        }
    }
    // A malformed entry can still claim the same ID as a valid pipeline.
    // Isolate both instead of accepting an ambiguous owner for that ID.
    for duplicates in locations.values().filter(|indices| indices.len() > 1) {
        if duplicates
            .iter()
            .any(|index| invalid_indices.contains(index))
        {
            for index in duplicates {
                invalid_indices.insert(*index);
                isolated.push(ConfigIssue::new(
                    format!("/pipelines/{index}/id"),
                    ConfigIssueKind::Pipeline(CompileError::DuplicatePipeline),
                ));
            }
        }
    }

    let mut index = 0;
    pipelines.retain(|_| {
        let keep = !invalid_indices.contains(&index);
        index += 1;
        keep
    });

    let document: ConfigDocument = serde_json::from_value(input)
        .map_err(|_| ConfigFault::invalid("", ConfigIssueKind::Schema))?;
    check_relationships(&document)?;
    let pipelines =
        compile(&document, manifests, mode).map_err(|error| compile_fault(error, &locations))?;
    isolated.extend(pipeline_issues(pipelines.issues(), &locations));
    isolated.sort_unstable_by(|left, right| left.path.cmp(&right.path));
    isolated.dedup();

    let revision = pipelines.revision();
    let commit_id = document.commit_id;
    let log_only = matches!(
        document.app.and_then(|app| app.execution_mode),
        Some(fl_contracts::generated::ExecutionMode::LogOnly)
    );
    Ok((
        ConfigSnapshot {
            value,
            revision,
            commit_id,
            isolated,
            log_only,
        },
        pipelines,
    ))
}

fn pipeline_index(path: &str) -> Option<usize> {
    path.strip_prefix("/pipelines/")?
        .split('/')
        .next()?
        .parse()
        .ok()
}

fn check_relationships(document: &ConfigDocument) -> Result<(), ConfigFault> {
    let mut issues = Vec::new();
    let mut targets = BTreeSet::new();
    for (index, target) in document.targets.iter().enumerate() {
        if !targets.insert(&target.id) {
            issues.push(ConfigIssue::new(
                format!("/targets/{index}/id"),
                ConfigIssueKind::DuplicateTarget,
            ));
        }
        if target.connect_timeout_ms.unwrap_or(2000) > target.timeout_ms.unwrap_or(3000) {
            issues.push(ConfigIssue::new(
                format!("/targets/{index}/connectTimeoutMs"),
                ConfigIssueKind::ConflictingFields,
            ));
        }
    }

    if let Some(health) = &document.health {
        if health.unavailable_after.unwrap_or(5) < health.degraded_after.unwrap_or(3) {
            issues.push(ConfigIssue::new(
                "/health/unavailableAfter",
                ConfigIssueKind::ConflictingFields,
            ));
        }
        if health.backoff_max_sec.unwrap_or(300) < health.backoff_initial_sec.unwrap_or(5) {
            issues.push(ConfigIssue::new(
                "/health/backoffMaxSec",
                ConfigIssueKind::ConflictingFields,
            ));
        }
    }

    if let Some(filters) = &document.filters {
        for (game, filter) in [("poe1", &filters.poe1), ("poe2", &filters.poe2)] {
            if let Some(index) = filter
                .as_ref()
                .and_then(|filter| first_scope_overlap(&filter.bindings))
            {
                issues.push(ConfigIssue::new(
                    format!("/filters/{game}/bindings/{index}/blockId"),
                    ConfigIssueKind::ConflictingFields,
                ));
            }
        }
    }

    if issues.is_empty() {
        Ok(())
    } else {
        Err(ConfigFault::Invalid(issues))
    }
}

fn compile_fault(error: CompileFailure, locations: &BTreeMap<String, Vec<usize>>) -> ConfigFault {
    match error {
        CompileFailure::InvalidRevision => {
            ConfigFault::invalid("/revision", ConfigIssueKind::Schema)
        }
        CompileFailure::InvalidAdmissionAge => {
            ConfigFault::invalid("/app/acceptMaxAgeMs", ConfigIssueKind::Schema)
        }
        CompileFailure::Pipelines(issues) => {
            ConfigFault::Invalid(pipeline_issues(&issues, locations))
        }
    }
}

fn pipeline_issues(
    issues: &[PipelineIssue],
    locations: &BTreeMap<String, Vec<usize>>,
) -> Vec<ConfigIssue> {
    let mut seen = BTreeSet::new();
    issues
        .iter()
        .filter(|issue| seen.insert((&issue.pipeline, &issue.path)))
        .flat_map(|issue| {
            locations
                .get(&issue.pipeline.0)
                .into_iter()
                .flatten()
                .map(|index| {
                    ConfigIssue::new(
                        format!("/pipelines/{index}{}", issue.path),
                        ConfigIssueKind::Pipeline(issue.error),
                    )
                })
        })
        .collect()
}

pub(super) fn write_identity(
    value: &mut Value,
    revision: Revision,
    commit_id: &str,
) -> Result<(), ConfigFault> {
    let object = value
        .as_object_mut()
        .ok_or_else(|| ConfigFault::invalid("", ConfigIssueKind::Schema))?;
    object.insert("revision".to_owned(), Value::from(revision.0));
    object.insert("commitId".to_owned(), Value::from(commit_id));
    Ok(())
}
