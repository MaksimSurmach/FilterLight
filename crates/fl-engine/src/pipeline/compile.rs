use super::PipelineProblem;
use super::stage::{CompiledStage, EventKind, compile_stage, game};
use fl_contracts::generated::{ConfigDocument, PipelineAction, PipelineConfig, TargetConfig};
use fl_domain::action::{ActionDescriptor, ExecutionKind, TargetHandle};
use fl_domain::diagnostics::{ProblemCode, Severity};
use fl_domain::ids::{ActionId, EventName, Game, PipelineId, ResourceKey, Revision, TargetId};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CompileMode {
    LivePatch,
    Persisted,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BindingError {
    MissingPlugin,
    MissingAction,
    InvalidResource,
}

pub struct ActionBinding {
    pub target: TargetHandle,
    /// The effective resource after validating any explicit alias.
    pub resource: ResourceKey,
    pub descriptor: ActionDescriptor,
    /// Time required by the configured sequence. An explicit budget may extend it.
    pub default_duration: Duration,
}

/// Resolves configured targets and registered capabilities without doing I/O.
/// Can supply stable handles for disabled or unavailable targets.
pub trait ManifestRegistry {
    fn bind(
        &self,
        target: &TargetConfig,
        action: &ActionId,
        parameters: &Value,
    ) -> Result<ActionBinding, BindingError>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CompileError {
    DuplicatePipeline,
    DuplicateStage,
    DuplicateTarget,
    InvalidTrigger,
    InvalidStage,
    InvalidCondition,
    InvalidPriority,
    InvalidActions,
    MissingTarget,
    Binding(BindingError),
    BindingMismatch,
    InvalidParameterSchema,
    InvalidParameters,
    InvalidDuration,
    InvalidTargetTiming,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PipelineIssue {
    pub pipeline: PipelineId,
    /// A JSON Pointer relative to the pipeline object.
    pub path: String,
    pub error: CompileError,
}

impl PipelineIssue {
    pub fn diagnostic(&self) -> (ProblemCode, Severity) {
        PipelineProblem::Invalid.diagnostic()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CompileFailure {
    InvalidRevision,
    InvalidAdmissionAge,
    Pipelines(Vec<PipelineIssue>),
}

#[derive(Clone)]
pub(super) struct CompiledAction {
    pub on_else: bool,
    pub target: TargetHandle,
    pub resource: ResourceKey,
    pub id: ActionId,
    pub params: Arc<str>,
    pub execution: ExecutionKind,
    pub supports_cancel: bool,
    pub restore_after: bool,
    pub start_deadline: Duration,
    pub duration: Duration,
    pub timeout: Duration,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Trigger {
    game: Option<Game>,
    event: EventKind,
    names: BTreeSet<EventName>,
}

#[derive(Eq, Ord, PartialEq, PartialOrd)]
struct TriggerKey {
    event: EventKind,
    game: Option<Game>,
    name: Option<EventName>,
}

pub(super) struct CompiledPipeline {
    pub id: PipelineId,
    trigger: Trigger,
    pub priority: u8,
    pub stages: Vec<CompiledStage>,
    pub actions: Vec<CompiledAction>,
    pub branch: Option<super::stage::Condition>,
}

impl CompiledPipeline {
    pub fn compatible_through(&self, other: &Self, index: usize) -> bool {
        self.id == other.id
            && self.trigger == other.trigger
            && self.stages.get(..=index) == other.stages.get(..=index)
    }
}

/// A compiled, immutable configuration revision.
pub struct PipelineSet {
    pub(super) revision: Revision,
    pub(super) accept_max_age: Duration,
    pub(super) entries: Vec<CompiledPipeline>,
    by_id: BTreeMap<PipelineId, usize>,
    by_trigger: BTreeMap<TriggerKey, Vec<usize>>,
    issues: Vec<PipelineIssue>,
}

impl PipelineSet {
    pub fn revision(&self) -> Revision {
        self.revision
    }

    pub fn issues(&self) -> &[PipelineIssue] {
        &self.issues
    }

    pub fn active_count(&self) -> usize {
        self.entries.len()
    }

    pub(super) fn pipeline(&self, id: &PipelineId) -> Option<&CompiledPipeline> {
        self.by_id.get(id).map(|&index| &self.entries[index])
    }

    pub(super) fn matches(
        &self,
        event: EventKind,
        game: Game,
        name: Option<&EventName>,
    ) -> BTreeSet<usize> {
        let mut matches = BTreeSet::new();
        for game in [None, Some(game)] {
            for name in [None, name] {
                let key = TriggerKey {
                    event,
                    game,
                    name: name.cloned(),
                };
                if let Some(indices) = self.by_trigger.get(&key) {
                    matches.extend(indices);
                }
            }
        }
        matches
    }
}

pub fn compile(
    config: &ConfigDocument,
    manifests: &impl ManifestRegistry,
    mode: CompileMode,
) -> Result<PipelineSet, CompileFailure> {
    let revision = u64::try_from(config.revision)
        .map(Revision)
        .map_err(|_| CompileFailure::InvalidRevision)?;
    let accept_max_age = config.app.as_ref().and_then(|app| app.accept_max_age_ms);
    let accept_max_age = milliseconds(accept_max_age, 1500, 100, 10_000)
        .ok_or(CompileFailure::InvalidAdmissionAge)?;
    let mut targets = BTreeMap::<&str, Option<&TargetConfig>>::new();
    for target in &config.targets {
        targets
            .entry(target.id.as_str())
            .and_modify(|previous| *previous = None)
            .or_insert(Some(target));
    }
    let mut pipeline_ids = BTreeSet::new();
    let mut duplicate_ids = BTreeSet::new();
    for pipeline in &config.pipelines {
        if !pipeline_ids.insert(pipeline.id.as_str()) {
            duplicate_ids.insert(pipeline.id.as_str());
        }
    }

    let mut issues = Vec::new();
    let mut entries = Vec::new();
    for pipeline in &config.pipelines {
        if duplicate_ids.contains(pipeline.id.as_str()) {
            issues.push(issue(pipeline, "/id", CompileError::DuplicatePipeline));
            continue;
        }
        match compile_pipeline(pipeline, &targets, manifests) {
            Ok(compiled) if pipeline.enabled.unwrap_or(true) => entries.push(compiled),
            Ok(_) => {}
            Err(fault) => issues.push(fault),
        }
    }
    if mode == CompileMode::LivePatch && !issues.is_empty() {
        return Err(CompileFailure::Pipelines(issues));
    }

    entries.sort_by(|a, b| b.priority.cmp(&a.priority).then_with(|| a.id.cmp(&b.id)));
    // Bind each named cooldown to a real stage before dispatch. The first
    // pipeline to reach the stage sets the duration, regardless of ownership.
    let mut owners = BTreeMap::new();
    for pipeline in &mut entries {
        for stage in &mut pipeline.stages {
            if let super::stage::StageKind::Throttle {
                shared: Some(name),
                scope,
                by_name,
                owner,
                ..
            } = &mut stage.kind
            {
                let key = (name.clone(), *scope, *by_name);
                *owner = Some(
                    owners
                        .entry(key)
                        .or_insert_with(|| (pipeline.id.clone(), stage.id.clone()))
                        .clone(),
                );
            }
        }
    }
    let mut by_trigger = BTreeMap::<TriggerKey, Vec<usize>>::new();
    let mut by_id = BTreeMap::new();
    for (index, pipeline) in entries.iter().enumerate() {
        by_id.insert(pipeline.id.clone(), index);
        let names = &pipeline.trigger.names;
        for name in names
            .iter()
            .map(Some)
            .chain(names.is_empty().then_some(None))
        {
            let key = TriggerKey {
                event: pipeline.trigger.event,
                game: pipeline.trigger.game,
                name: name.cloned(),
            };
            by_trigger.entry(key).or_default().push(index);
        }
    }

    Ok(PipelineSet {
        revision,
        accept_max_age,
        entries,
        by_trigger,
        by_id,
        issues,
    })
}

fn issue(pipeline: &PipelineConfig, path: impl Into<String>, error: CompileError) -> PipelineIssue {
    PipelineIssue {
        pipeline: PipelineId(pipeline.id.clone()),
        path: path.into(),
        error,
    }
}

fn compile_pipeline(
    pipeline: &PipelineConfig,
    targets: &BTreeMap<&str, Option<&TargetConfig>>,
    manifests: &impl ManifestRegistry,
) -> Result<CompiledPipeline, PipelineIssue> {
    let names = pipeline
        .trigger
        .name
        .as_ref()
        .map_or_else(BTreeSet::new, |names| {
            names.iter().cloned().map(EventName).collect()
        });
    if pipeline
        .trigger
        .name
        .as_ref()
        .is_some_and(|items| items.is_empty() || items.len() != names.len())
    {
        return Err(issue(
            pipeline,
            "/trigger/name",
            CompileError::InvalidTrigger,
        ));
    }
    let trigger = Trigger {
        game: pipeline.trigger.game.as_ref().map(game),
        event: EventKind::from(&pipeline.trigger.pipeline_trigger_type),
        names,
    };
    let priority = u8::try_from(pipeline.priority.unwrap_or(50))
        .ok()
        .filter(|&value| value <= 100)
        .ok_or_else(|| issue(pipeline, "/priority", CompileError::InvalidPriority))?;
    let mut stages = Vec::new();
    let mut stage_ids = BTreeSet::new();
    for (index, stage) in pipeline.stages.iter().enumerate() {
        if !stage_ids.insert(stage.stage_id.as_str()) {
            return Err(issue(
                pipeline,
                format!("/stages/{index}/stageId"),
                CompileError::DuplicateStage,
            ));
        }
        let compiled = compile_stage(stage).map_err(|error| {
            let suffix = if error == CompileError::InvalidCondition {
                "/if"
            } else {
                ""
            };
            issue(pipeline, format!("/stages/{index}{suffix}"), error)
        })?;
        stages.push(compiled);
    }
    if pipeline.actions.is_empty() || pipeline.actions.len() > 32 {
        return Err(issue(pipeline, "/actions", CompileError::InvalidActions));
    }
    let branch = pipeline
        .branch_if
        .as_ref()
        .as_ref()
        .map(|condition| super::stage::Condition::compile(condition, 1))
        .transpose()
        .map_err(|error| issue(pipeline, "/branchIf", error))?;
    let else_count = pipeline
        .actions
        .iter()
        .filter(|action| action.on_else == Some(true))
        .count();
    if branch.is_some() != (else_count > 0) || else_count == pipeline.actions.len() {
        return Err(issue(pipeline, "/actions", CompileError::InvalidActions));
    }
    let actions = pipeline
        .actions
        .iter()
        .enumerate()
        .map(|(index, action)| {
            compile_action(action, targets, manifests).map_err(|(error, suffix)| {
                issue(pipeline, format!("/actions/{index}/{suffix}"), error)
            })
        })
        .collect::<Result<_, _>>()?;
    Ok(CompiledPipeline {
        branch,
        id: PipelineId(pipeline.id.clone()),
        trigger,
        priority,
        stages,
        actions,
    })
}

fn compile_action(
    action: &PipelineAction,
    targets: &BTreeMap<&str, Option<&TargetConfig>>,
    manifests: &impl ManifestRegistry,
) -> Result<CompiledAction, (CompileError, &'static str)> {
    let target = targets
        .get(action.target.as_str())
        .ok_or((CompileError::MissingTarget, "target"))?
        .ok_or((CompileError::DuplicateTarget, "target"))?;
    let id = ActionId(action.action.clone());
    let mut params = serde_json::to_value(&action.params)
        .map_err(|_| (CompileError::InvalidParameters, "params"))?;
    params.sort_all_objects();
    let binding = manifests
        .bind(target, &id, &params)
        .map_err(|error| (CompileError::Binding(error), "action"))?;
    if binding.target.id != TargetId(target.id.clone())
        || binding.descriptor.id != id
        || binding.resource.0.is_empty()
    {
        return Err((CompileError::BindingMismatch, "action"));
    }

    let schema: Value = serde_json::from_str(&binding.descriptor.params_schema.0)
        .map_err(|_| (CompileError::InvalidParameterSchema, "params"))?;
    let validator = jsonschema::draft7::options()
        .should_validate_formats(true)
        .build(&schema)
        .map_err(|_| (CompileError::InvalidParameterSchema, "params"))?;
    if !validator.is_valid(&params) {
        return Err((CompileError::InvalidParameters, "params"));
    }

    let duration = match action.duration_ms {
        Some(value) => milliseconds(Some(value), 0, 0, 30_000)
            .ok_or((CompileError::InvalidDuration, "durationMs"))?,
        None => binding.default_duration,
    };
    if duration < binding.default_duration
        || duration > Duration::from_secs(30)
        || (binding.descriptor.execution == ExecutionKind::Instant && !duration.is_zero())
    {
        return Err((CompileError::InvalidDuration, "durationMs"));
    }
    let timeout = milliseconds(target.timeout_ms, 3000, 250, 30_000)
        .ok_or((CompileError::InvalidTargetTiming, "target"))?;
    let restore_after = target
        .arbiter
        .as_ref()
        .and_then(|settings| settings.restore_after)
        .unwrap_or(true);
    let start_deadline = milliseconds(
        target
            .arbiter
            .as_ref()
            .and_then(|settings| settings.start_deadline_ms),
        3000,
        100,
        30_000,
    )
    .ok_or((CompileError::InvalidTargetTiming, "target"))?;

    Ok(CompiledAction {
        on_else: action.on_else.unwrap_or(false),
        target: binding.target,
        resource: binding.resource,
        id,
        params: Arc::from(params.to_string()),
        execution: binding.descriptor.execution,
        supports_cancel: binding.descriptor.supports_cancel,
        restore_after: restore_after && binding.descriptor.supports_restore,
        start_deadline,
        duration,
        timeout,
    })
}

pub(super) fn milliseconds(
    value: Option<i64>,
    default: u64,
    min: u64,
    max: u64,
) -> Option<Duration> {
    let value = match value {
        Some(value) => u64::try_from(value).ok()?,
        None => default,
    };
    (min..=max)
        .contains(&value)
        .then(|| Duration::from_millis(value))
}
