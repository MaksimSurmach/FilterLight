use fl_domain::action::{ActionResult, Delivery, ExecutionKind, Intent};
use fl_domain::ids::{IntentId, PipelineId, RunId};
use fl_domain::time::MonoTime;
use std::cmp::{Ordering, Reverse};
use std::time::Duration;

/// An intent and the scheduling facts frozen by the pipeline compiler.
pub struct ScheduledIntent {
    pub intent: Intent,
    pub received_at: MonoTime,
    pub accept_max_age: Duration,
    pub pipeline: PipelineId,
    pub pipeline_priority: u8,
    pub action_index: usize,
    pub execution: ExecutionKind,
    pub supports_cancel: bool,
    /// The capability and the user's restoration setting both enable restoration.
    pub restore_after: bool,
    pub timeout: Duration,
}

impl ScheduledIntent {
    pub(crate) fn sequence_order(&self, other: &Self) -> Ordering {
        (
            self.intent.seq,
            Reverse(self.pipeline_priority),
            &self.pipeline,
            self.action_index,
            self.intent.id,
        )
            .cmp(&(
                other.intent.seq,
                Reverse(other.pipeline_priority),
                &other.pipeline,
                other.action_index,
                other.intent.id,
            ))
    }

    pub(crate) fn priority_order(&self, other: &Self) -> Ordering {
        other
            .intent
            .priority
            .cmp(&self.intent.priority)
            .then_with(|| self.sequence_order(other))
    }

    pub(crate) fn terminate(&self, state: TerminalState) -> IntentTerminal {
        IntentTerminal {
            intent: self.intent.id,
            run: self.intent.run,
            state,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExpiryReason {
    AdmissionAge,
    StartDeadline,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SkipReason {
    TargetUnavailable,
    TargetReplaced,
    CapabilityChanged,
    ResourceQuarantined,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CancelReason {
    SessionEnded,
    ExecutorStopped,
    Paused,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TerminalState {
    Done(ActionResult),
    Failed(ActionResult),
    ExecutionTimedOut(Delivery),
    CancellationTimedOut(Delivery),
    IdExhausted,
    Preempted(Delivery),
    Cancelled {
        reason: CancelReason,
        delivery: Delivery,
    },
    Expired(ExpiryReason),
    Evicted,
    Skipped(SkipReason),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IntentTerminal {
    pub intent: IntentId,
    pub run: RunId,
    pub state: TerminalState,
}
