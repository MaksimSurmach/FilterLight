use fl_domain::{
    action::{ActionResult, Delivery, ExecutionOutcome},
    diagnostics::CORE_INVARIANT_FAILED,
    ids::{ExecutionId, Generation, IntentId, RunId, TargetId},
    pipeline::{DropReason, RunCtx, StageDecision},
    time::MonoTime,
};
use fl_engine::{
    arbiter::ExecutionKey,
    intents::{CancelReason, ExpiryReason, IntentTerminal, SkipReason, TerminalState},
    pipeline::{PreparedIntent, RunRecord, RunState},
    runs::{RunIntents, RunOutcome},
    state::{MAX_RUNS, MAX_STEPS},
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};

use super::projection::{context, game, scalar, session};

#[derive(Default)]
pub(super) struct Traces {
    runs: BTreeMap<RunId, Trace>,
    order: VecDeque<RunId>,
    executions: BTreeMap<(ExecutionId, Generation), (RunId, IntentId)>,
}

struct Trace {
    summary: Value,
    context: Value,
    session: Option<Value>,
    started: MonoTime,
    steps: Vec<Value>,
    pipeline_steps: usize,
    intents: BTreeMap<IntentId, IntentTrace>,
    aggregate: Option<RunIntents>,
}

struct IntentTrace {
    target: TargetId,
    view: Value,
    execution: Option<(ExecutionId, Generation)>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum ScheduleFault {
    MissingRun,
    InvalidIntents,
}

impl Traces {
    pub fn get(&self, id: RunId) -> Option<Value> {
        self.runs.get(&id).map(Trace::view)
    }
    pub fn mark_direct_test(&mut self, id: RunId) {
        if let Some(trace) = self.runs.get_mut(&id)
            && let Some(summary) = trace.summary.as_object_mut()
        {
            summary.remove("pipelineId");
            summary.insert("type".into(), json!("test_action"));
        }
    }

    pub fn feedback(&mut self, id: RunId, intent: IntentId, observed: bool) -> bool {
        let Some(trace) = self.runs.get_mut(&id) else {
            return false;
        };
        if trace.summary["mode"] != "TestEvent" {
            return false;
        }
        let Some(item) = trace.intents.get_mut(&intent) else {
            return false;
        };
        item.view["observed"] = json!(observed);
        true
    }
    pub fn record(&mut self, run: &RunRecord, started_at: &str, mode: super::Mode) {
        let id = run.context.run_id;
        if !self.runs.contains_key(&id) {
            if self.order.len() == MAX_RUNS
                && let Some(old) = self.order.pop_front()
                && let Some(trace) = self.runs.remove(&old)
            {
                for removed in trace.intents.values().filter_map(|intent| intent.execution) {
                    self.executions.remove(&removed);
                }
            }
            self.order.push_back(id);
            self.runs.insert(id, Trace::new(run, started_at, mode));
        }
        let Some(trace) = self.runs.get_mut(&id) else {
            return;
        };
        let (state, reason) = match &run.state {
            RunState::Scheduled(_) => ("Scheduled", None),
            RunState::Held(_) => ("Held", None),
            RunState::Dropped(reason) => ("Dropped", Some(drop_reason(*reason))),
            RunState::Invalidated => ("Dropped", Some("pipeline.reconfigured")),
            RunState::Failed(problem) => ("Dropped", Some(problem.diagnostic().0.0)),
        };
        trace.summary["state"] = json!(state);
        trace.summary["count"] = json!(run.context.count);
        for step in run.steps.iter().skip(trace.pipeline_steps) {
            let (decision, reason) = match step.decision {
                Ok(StageDecision::Continue) => ("Continue", None),
                Ok(StageDecision::Hold(_)) => ("Hold", None),
                Ok(StageDecision::Drop(reason)) => ("Drop", Some(drop_reason(reason))),
                Err(_) => ("Drop", Some("pipeline.stage_fault")),
            };
            let mut view = json!({
                "phase": "Stage",
                "offsetMs": offset(trace.started, step.at),
                "stageId": step.stage.0,
                "decision": decision
            });
            if let Some(branch) = step.branch {
                view["branch"] = json!(branch);
            }
            if let Some(cooldown) = &step.cooldown {
                view["cooldown"] = json!(cooldown);
            }
            if !step.count_checks.is_empty() {
                view["countChecks"]=Value::Array(step.count_checks.iter().map(|check|json!({
                    "actual":check.actual, "op":check.op, "value":check.value, "matched":check.matched
                })).collect());
            }
            if let Some(reason) = reason {
                view["reason"] = json!(reason);
            }
            trace.push(view, step.branch.is_some());
        }
        trace.pipeline_steps = run.steps.len();
        if let Some(reason) = reason {
            trace.push(
                json!({
                    "phase":"Complete", "offsetMs":offset(trace.started, run.context.now),
                    "state":state, "reason":reason
                }),
                true,
            );
        }
    }

    pub fn schedule(
        &mut self,
        id: RunId,
        prepared: &[PreparedIntent],
        now: MonoTime,
    ) -> Result<(), ScheduleFault> {
        let trace = self.runs.get_mut(&id).ok_or(ScheduleFault::MissingRun)?;
        // Validate the entire batch before exposing any queued action or dispatching work.
        let aggregate = RunIntents::new(id, prepared.iter().map(|item| item.intent.id));
        let Ok(aggregate) = aggregate else {
            trace.summary["state"] = json!("Dropped");
            trace.push(
                json!({
                    "phase":"Complete", "offsetMs":offset(trace.started, now), "state":"Dropped",
                    "reason":CORE_INVARIANT_FAILED.0.0
                }),
                true,
            );
            return Err(ScheduleFault::InvalidIntents);
        };
        trace.aggregate = Some(aggregate);
        for item in prepared {
            let intent = &item.intent;
            trace.intents.insert(intent.id, IntentTrace {
                target: intent.target.id.clone(),
                view: json!({"intentId":intent.id.0.to_string(), "targetId":intent.target.id.0,"action":intent.action.0, "state":"Queued"}),
                execution: None,
            });
            trace.push(json!({
                "phase":"Arbitrate", "offsetMs":offset(trace.started, now), "intentId":intent.id.0.to_string()
            }), false);
        }
        Ok(())
    }

    pub fn dispatched(&mut self, run: RunId, id: IntentId, key: ExecutionKey, now: MonoTime) {
        let Some(trace) = self.runs.get_mut(&run) else {
            return;
        };
        let Some(intent) = trace.intents.get_mut(&id) else {
            return;
        };
        let execution = (key.id, key.generation);
        intent.execution = Some(execution);
        intent.view["state"] = json!("Running");
        self.executions.insert(execution, (run, id));
        trace.push(json!({
            "phase":"Dispatch", "offsetMs":offset(trace.started, now), "intentId":id.0.to_string()
        }), false);
    }

    pub fn acknowledged(&mut self, execution: ExecutionId, generation: Generation, now: MonoTime) {
        if let Some((run, intent)) = self.executions.get(&(execution, generation))
            && let Some(trace) = self.runs.get_mut(run)
        {
            trace.push(json!({
                "phase":"Acknowledge", "offsetMs":offset(trace.started, now), "intentId":intent.0.to_string()
            }), false);
        }
    }

    pub fn terminal(&mut self, terminal: IntentTerminal, reason: Option<&str>, now: MonoTime) {
        let Some(trace) = self.runs.get_mut(&terminal.run) else {
            return;
        };
        let Some(intent) = trace.intents.get_mut(&terminal.intent) else {
            return;
        };
        let id = terminal.intent;
        let view = terminal_view(id, &intent.target, &terminal.state, reason);
        if !trace
            .aggregate
            .as_mut()
            .is_some_and(|aggregate| aggregate.record(terminal))
        {
            return;
        }
        if let Some(key) = intent.execution.take() {
            self.executions.remove(&key);
        }
        let observed = intent.view.get("observed").cloned();
        let action = intent.view.get("action").cloned();
        intent.view = view;
        if let Some(action) = action {
            intent.view["action"] = action;
        }
        if let Some(observed) = observed {
            intent.view["observed"] = observed;
        }
        trace.push(json!({"phase":"Complete", "offsetMs":offset(trace.started, now), "intentId":id.0.to_string()}), true);
        if trace.summary["mode"] != "DryRun"
            && let Some(outcome) = trace.aggregate.as_ref().and_then(RunIntents::outcome)
        {
            trace.summary["outcome"] = json!(match outcome {
                RunOutcome::Ok => "ok",
                RunOutcome::Partial => "partial",
                RunOutcome::Failed => "failed",
            });
        }
    }

    pub fn summaries(&self, limit: usize) -> impl Iterator<Item = &Value> {
        self.order
            .iter()
            .rev()
            .filter_map(|id| self.runs.get(id))
            .take(limit)
            .map(|trace| &trace.summary)
    }

    pub fn snapshots(&self) -> Vec<Value> {
        self.order
            .iter()
            .rev()
            .filter_map(|id| self.runs.get(id))
            .map(Trace::view)
            .collect()
    }
}

impl Trace {
    fn new(run: &RunRecord, started_at: &str, mode: super::Mode) -> Self {
        let RunCtx {
            run_id,
            event_id,
            game: run_game,
            session: run_session,
            pipeline,
            name,
            seq,
            now,
            count,
            ..
        } = &run.context;
        let mut summary = json!({
            "runId":run_id.0.to_string(), "eventId":event_id.0.to_string(), "eventSeq":scalar(*seq),
            "game": game(*run_game), "type":super::projection::event_type(run.kind), "configRevision":scalar(run.revision.0),
            "pipelineId":pipeline.0, "mode":format!("{mode:?}"),
            "startedAt":started_at, "state":"Scheduled", "count":count
        });
        if let Some(name) = name {
            summary["name"] = json!(name.0);
        }
        Self {
            summary,
            context: context(&run.context.context),
            session: run_session.as_ref().map(session),
            started: *now,
            steps: vec![
                json!({"phase":"Verify","offsetMs":0}),
                json!({"phase":"Enrich","offsetMs":0}),
            ],
            pipeline_steps: 0,
            intents: BTreeMap::new(),
            aggregate: None,
        }
    }

    fn push(&mut self, step: Value, terminal: bool) {
        if self.steps.len() == MAX_STEPS {
            if !terminal {
                return;
            }
            // Preserve verification, enrichment and the selected branch even with 32 actions.
            let remove = if self.steps[2].get("branch").is_some() {
                3
            } else {
                2
            };
            self.steps.remove(remove);
        }
        self.steps.push(step);
    }

    fn view(&self) -> Value {
        let mut view = json!({
            "summary":self.summary, "context":self.context, "confidence":"High",
            "steps":self.steps, "intents":self.intents.values().map(|trace| &trace.view).collect::<Vec<_>>(),
        });
        // Private dry-run identifiers count down. Present actions in declaration order.
        if self.summary["mode"] == "DryRun"
            && let Some(items) = view["intents"].as_array_mut()
        {
            items.reverse();
        }
        if let Some(session) = &self.session {
            view["sessionId"] = session.clone();
        }
        view
    }
}

fn offset(start: MonoTime, now: MonoTime) -> u64 {
    scalar(u64::try_from(now.0.saturating_sub(start.0).as_millis()).unwrap_or(u64::MAX))
}

fn terminal_view(
    id: IntentId,
    target: &TargetId,
    terminal: &TerminalState,
    reason_override: Option<&str>,
) -> Value {
    let (state, reason, delivery, result) = match terminal {
        TerminalState::Done(result) => ("Done", None, Some(result.delivery), Some(result)),
        TerminalState::Failed(result) => ("Failed", None, Some(result.delivery), Some(result)),
        TerminalState::ExecutionTimedOut(delivery) => {
            ("Failed", Some("target.timeout"), Some(*delivery), None)
        }
        TerminalState::CancellationTimedOut(delivery) => (
            "Failed",
            Some("target.cancel_timeout"),
            Some(*delivery),
            None,
        ),
        TerminalState::IdExhausted => ("Failed", Some("core.invariant_failed"), None, None),
        TerminalState::Preempted(delivery) => {
            ("Preempted", Some("target.preempted"), Some(*delivery), None)
        }
        TerminalState::Cancelled { reason, delivery } => (
            "Cancelled",
            Some(match reason {
                CancelReason::SessionEnded => "session.ended",
                CancelReason::Paused => "app.paused",
                CancelReason::ExecutorStopped => "target.executor_stopped",
            }),
            Some(*delivery),
            None,
        ),
        TerminalState::Expired(reason) => (
            "Expired",
            Some(match reason {
                ExpiryReason::AdmissionAge => "intent.admission_age",
                ExpiryReason::StartDeadline => "intent.start_deadline",
            }),
            Some(Delivery::NotSent),
            None,
        ),
        TerminalState::Evicted => (
            "Skipped",
            Some("intent.evicted"),
            Some(Delivery::NotSent),
            None,
        ),
        TerminalState::Skipped(reason) => (
            "Skipped",
            Some(match reason {
                SkipReason::TargetUnavailable => "target.unavailable",
                SkipReason::TargetReplaced => "target.replaced",
                SkipReason::CapabilityChanged => "target.capability_changed",
                SkipReason::ResourceQuarantined => "target.resource_quarantined",
            }),
            Some(Delivery::NotSent),
            None,
        ),
    };
    let mut view = json!({"intentId":id.0.to_string(), "targetId":target.0, "state":state});
    if let Some(reason) = reason_override.or(reason) {
        view["reason"] = json!(reason);
    }
    if let Some(delivery) = delivery {
        view["delivery"] = json!(format!("{delivery:?}"));
    }
    if let Some(result) = result {
        view["result"] = action_result(result);
    }
    view
}

#[test]
fn pause_keeps_cancellation_out_of_action_results() {
    let view = terminal_view(
        IntentId(1),
        &TargetId("fixture".into()),
        &TerminalState::Cancelled {
            reason: CancelReason::Paused,
            delivery: Delivery::NotSent,
        },
        None,
    );
    assert_eq!(view["state"], "Cancelled");
    assert_eq!(view["reason"], "app.paused");
    assert_eq!(view["delivery"], "NotSent");
    assert!(view.get("result").is_none());
}

fn action_result(result: &ActionResult) -> Value {
    let outcome = match result.outcome {
        ExecutionOutcome::Success => json!({"kind":"Success"}),
        ExecutionOutcome::Failed(fault) => json!({
            "kind":"Failure", "fault":{"kind":format!("{:?}",fault.kind), "code":fault.code.0}
        }),
    };
    json!({
        "executionId":result.execution_id.0.to_string(), "generation":scalar(result.generation.0),
        "outcome":outcome,"delivery":format!("{:?}",result.delivery),
        "latencyMs":u32::try_from(result.latency.as_millis()).unwrap_or(u32::MAX)
    })
}

fn drop_reason(reason: DropReason) -> &'static str {
    match reason {
        DropReason::GameNotRunning => "session.game_not_running",
        DropReason::AmbiguousSession => "session.ambiguous",
        DropReason::SessionEnded => "session.ended",
        DropReason::ConditionFalse => "pipeline.condition_false",
        DropReason::UnknownContext => "pipeline.unknown_context",
        DropReason::Coalesced => "pipeline.coalesced",
        DropReason::Throttled => "pipeline.throttled",
        DropReason::TooOld => "event.too_old",
    }
}

#[test]
fn real_history_evicts_oldest_runs_and_preserves_terminal_steps() {
    let mut traces = Traces::default();
    let mut run = fixture_run(RunState::Invalidated);
    for id in 1..=MAX_RUNS as u64 + 1 {
        run.context.run_id = RunId(id);
        traces.record(&run, "2026-01-01T00:00:00Z", super::Mode::Live);
    }
    assert!(traces.get(RunId(1)).is_none());
    assert!(traces.get(RunId(2)).is_some());
    assert_eq!(traces.summaries(usize::MAX).count(), MAX_RUNS);
    let trace = traces.runs.get_mut(&RunId(2)).unwrap();
    for _ in 0..MAX_STEPS {
        trace.push(json!({"phase":"Stage"}), false);
    }
    trace.push(json!({"phase":"Complete"}), true);
    assert_eq!(trace.steps.len(), MAX_STEPS);
    assert_eq!(trace.steps[0]["phase"], "Verify");
    assert_eq!(trace.steps[1]["phase"], "Enrich");
    assert_eq!(trace.steps[MAX_STEPS - 1]["phase"], "Complete");
}

#[cfg(test)]
pub(super) fn fixture_run(state: RunState) -> RunRecord {
    use fl_domain::{
        ids::{EventId, Game, PipelineId, Revision},
        pipeline::{Fact, GameContext},
    };
    use fl_engine::pipeline::EventKind;

    RunRecord {
        kind: EventKind::Death,
        revision: Revision(1),
        context: RunCtx {
            run_id: RunId(0),
            event_id: EventId(1),
            game: Game::Poe1,
            session: None,
            pipeline: PipelineId("fixture".into()),
            name: None,
            seq: 1,
            now: MonoTime::default(),
            context: GameContext {
                zone: Fact::Unknown,
                is_town: Fact::Unknown,
                is_hideout: Fact::Unknown,
            },
            count: 1,
        },
        steps: Vec::new(),
        state,
    }
}
