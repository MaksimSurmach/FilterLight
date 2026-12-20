use super::{Application, Bindings, Mode, bindings, stamp};
use fl_domain::{
    action::ActionDescriptor,
    ids::{EventId, EventName, Game, IdSource, TargetId},
};
use fl_engine::{
    modes::ModeFault,
    pipeline::{
        BindingError, CompileError, CompileFailure, CompileMode, Event, EventKind, PipelineRuntime,
        RunOutput, SessionSnapshot, compile,
    },
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::Arc};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TestActionFault {
    Mode(ModeFault),
    InvalidTarget,
    InvalidAction,
    InvalidParams,
    Internal,
}

impl<C: Send + 'static> Application<C> {
    /// Called only after the controller checks explicit confirmation. Independent
    /// callers still cannot send in a suppressed, suspended, or stopping state.
    pub fn test_action(
        &mut self,
        target_id: &str,
        action: &str,
        params: Value,
        descriptors: &BTreeMap<String, Vec<ActionDescriptor>>,
    ) -> Result<Value, TestActionFault> {
        if self.stopping || self.health.suspended || self.log_only || self.mode() != Mode::Live {
            return Err(TestActionFault::Mode(ModeFault::ExecutionSuppressed));
        }
        let revision = self
            .pipeline
            .as_ref()
            .ok_or(TestActionFault::Mode(ModeFault::ExecutionSuppressed))?
            .snapshot()
            .revision();
        let target = self
            .scheduling
            .targets
            .get(&TargetId(target_id.into()))
            .ok_or(TestActionFault::InvalidTarget)?;
        let plugin = bindings::plugin_name(&target.config.plugin);
        let actions = descriptors
            .get(plugin)
            .ok_or(TestActionFault::InvalidAction)?;

        // This one-shot pipeline reuses ordinary action schema validation and
        // target limits. There are no stage windows or live config changes.
        let config = serde_json::from_value(json!({
            "schemaVersion": 1,
            "revision": revision.0,
            "commitId": "test-action",
            "games": {},
            "targets": [&target.config],
            "pipelines": [{
                "id": "test-action", "name": "Test action", "priority": 0,
                "trigger": {"type": "drop"}, "stages": [],
                "actions": [{"target": target_id, "action": action, "params": params}]
            }]
        }))
        .map_err(|_| TestActionFault::InvalidParams)?;
        let manifests = Bindings::new(
            target.handle.generation,
            [(plugin.into(), actions.clone())].into(),
        );
        let plan =
            compile(&config, &manifests, CompileMode::LivePatch).map_err(classify_compile)?;
        let id = self
            .scheduling
            .next_id()
            .map(EventId)
            .ok_or(TestActionFault::Mode(ModeFault::IdExhausted))?;
        let now = self.clock.now();
        let event = Arc::new(Event {
            id,
            seq: id.0,
            received_at: now,
            // A standalone target test has no observed game session. Use the
            // first active game if one exists, otherwise the projection default.
            game: self.sessions.keys().next().copied().unwrap_or(Game::Poe1),
            kind: EventKind::Drop,
            name: Some(EventName("test-action".into())),
            test: true,
        });
        let mut isolated = PipelineRuntime::new(plan);
        let mut outputs =
            isolated.process_event(event, SessionSnapshot::TestEvent, now, &mut self.scheduling);
        let Some(RunOutput::Run(run)) = outputs.pop() else {
            return Err(TestActionFault::Internal);
        };
        let run_id = run.context.run_id;
        self.dispatch_run(run, &stamp(self.clock.utc_now()), Mode::TestEvent, true);
        self.bump();
        self.traces.get(run_id).ok_or(TestActionFault::Internal)
    }
}

fn classify_compile(failure: CompileFailure) -> TestActionFault {
    if let CompileFailure::Pipelines(issues) = failure
        && let Some(issue) = issues.first()
    {
        return match issue.error {
            CompileError::Binding(BindingError::MissingAction | BindingError::MissingPlugin) => {
                TestActionFault::InvalidAction
            }
            CompileError::InvalidParameters => TestActionFault::InvalidParams,
            _ => TestActionFault::Internal,
        };
    }
    TestActionFault::Internal
}
