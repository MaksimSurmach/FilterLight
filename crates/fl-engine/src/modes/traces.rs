use super::{Execution, ExecutionMode};
use crate::{
    arbiter::{ExecutionEffect, SchedulingContext},
    intents::ScheduledIntent,
    pipeline::{BatchEnd, PipelineProblem, PreparedIntent, RunOutput, TraceStep},
};
use fl_domain::{
    ids::{ActionId, EventId, IntentId, PipelineId, Revision, TargetId},
    pipeline::{DropReason, RunCtx},
    time::MonoTime,
};

#[derive(Debug)]
pub struct PlannedAction {
    pub id: IntentId,
    pub target: TargetId,
    pub action: ActionId,
}

#[derive(Debug)]
pub enum RunState {
    Planned(Vec<PlannedAction>),
    Scheduled(Vec<PlannedAction>),
    Held(MonoTime),
    Dropped(DropReason),
    Invalidated,
    Failed(PipelineProblem),
}

#[derive(Debug)]
pub enum Trace {
    Run {
        mode: ExecutionMode,
        revision: Revision,
        context: RunCtx,
        steps: Vec<TraceStep>,
        state: RunState,
    },
    Batch {
        mode: ExecutionMode,
        batch: BatchEnd,
    },
    Problem {
        mode: ExecutionMode,
        pipeline: PipelineId,
        problem: PipelineProblem,
    },
}

#[derive(Default)]
pub struct ModeEffects {
    pub deferred: Option<Vec<(ExecutionMode, Vec<RunOutput>)>>,
    pub traces: Vec<Trace>,
    pub execution: Vec<ExecutionEffect>,
}

impl ModeEffects {
    pub(super) fn record(&mut self, mode: ExecutionMode, outputs: Vec<RunOutput>) {
        if let Some(batches) = &mut self.deferred {
            if !outputs.is_empty() {
                batches.push((mode, outputs));
            }
            return;
        }
        self.route(mode, outputs, |_| {});
    }

    pub(super) fn record_preview(&mut self, event_id: EventId, outputs: Vec<RunOutput>) {
        if self.deferred.is_some() {
            self.record(
                ExecutionMode::DryRun,
                outputs
                    .into_iter()
                    .filter(
                        |output| matches!(output,RunOutput::Run(r) if r.context.event_id==event_id),
                    )
                    .collect(),
            );
            return;
        }
        self.route(
            ExecutionMode::DryRun,
            outputs.into_iter().filter(
                |output| matches!(output, RunOutput::Run(run) if run.context.event_id == event_id),
            ),
            |_| {},
        );
    }

    pub(super) fn execute(
        &mut self,
        mode: ExecutionMode,
        outputs: Vec<RunOutput>,
        now: MonoTime,
        execution: &mut Execution<'_, impl SchedulingContext>,
    ) {
        if self.deferred.is_some() {
            self.record(mode, outputs);
            return;
        }
        let mut dispatch = Vec::new();
        self.route(mode, outputs, |intent| {
            dispatch.extend(
                execution
                    .arbiter
                    .submit(intent.into(), now, execution.context),
            );
        });
        self.execution.extend(dispatch);
    }

    fn route(
        &mut self,
        mode: ExecutionMode,
        outputs: impl IntoIterator<Item = RunOutput>,
        mut submit: impl FnMut(PreparedIntent),
    ) {
        for output in outputs {
            let trace = match output {
                RunOutput::Run(run) => {
                    let state = match run.state {
                        crate::pipeline::RunState::Scheduled(intents) => {
                            let actions: Vec<_> = intents
                                .iter()
                                .map(|planned| PlannedAction {
                                    id: planned.intent.id,
                                    target: planned.intent.target.id.clone(),
                                    action: planned.intent.action.clone(),
                                })
                                .collect();
                            if matches!(mode, ExecutionMode::Live | ExecutionMode::TestEvent) {
                                intents.into_iter().for_each(&mut submit);
                                RunState::Scheduled(actions)
                            } else {
                                RunState::Planned(actions)
                            }
                        }
                        crate::pipeline::RunState::Held(deadline) => RunState::Held(deadline),
                        crate::pipeline::RunState::Dropped(reason) => RunState::Dropped(reason),
                        crate::pipeline::RunState::Invalidated => RunState::Invalidated,
                        crate::pipeline::RunState::Failed(problem) => RunState::Failed(problem),
                    };
                    Trace::Run {
                        mode,
                        revision: run.revision,
                        context: run.context,
                        steps: run.steps,
                        state,
                    }
                }
                RunOutput::BatchEnd(batch) => Trace::Batch { mode, batch },
                RunOutput::Problem { pipeline, problem } => Trace::Problem {
                    mode,
                    pipeline,
                    problem,
                },
            };
            self.traces.push(trace);
        }
    }
}

impl From<PreparedIntent> for ScheduledIntent {
    fn from(value: PreparedIntent) -> Self {
        Self {
            intent: value.intent,
            received_at: value.received_at,
            accept_max_age: value.accept_max_age,
            pipeline: value.pipeline,
            pipeline_priority: value.pipeline_priority,
            action_index: value.action_index,
            execution: value.execution,
            supports_cancel: value.supports_cancel,
            restore_after: value.restore_after,
            timeout: value.timeout,
        }
    }
}
