use super::*;
use crate::intents::SkipReason;
use fl_domain::action::{ActionResult, Delivery, ExecutionOutcome};
use fl_domain::ids::{ExecutionId, Generation};
use std::time::Duration;

#[test]
fn mixed_intents_produce_partial_run_without_counting_duplicates() {
    let run = RunId(9);
    let mut intents = RunIntents::new(run, [IntentId(1), IntentId(2)]).unwrap();
    let success = IntentTerminal {
        run,
        intent: IntentId(1),
        state: TerminalState::Done(ActionResult {
            execution_id: ExecutionId(3),
            generation: Generation(1),
            outcome: ExecutionOutcome::Success,
            delivery: Delivery::Confirmed,
            latency: Duration::ZERO,
        }),
    };
    assert!(intents.record(success.clone()));
    assert!(!intents.record(success));
    assert_eq!(intents.outcome(), None);
    assert!(!intents.record(IntentTerminal {
        run: RunId(8),
        intent: IntentId(2),
        state: TerminalState::Skipped(SkipReason::TargetUnavailable),
    }));
    assert!(intents.record(IntentTerminal {
        run,
        intent: IntentId(2),
        state: TerminalState::Skipped(SkipReason::TargetUnavailable),
    }));
    assert_eq!(intents.outcome(), Some(RunOutcome::Partial));
}

#[test]
fn only_successful_intents_produce_ok_and_no_successes_fail() {
    let run = RunId(1);
    let intent = IntentId(1);
    let mut intents = RunIntents::new(run, [intent]).unwrap();
    assert!(intents.record(IntentTerminal {
        run,
        intent,
        state: TerminalState::Evicted,
    }));
    assert_eq!(intents.outcome(), Some(RunOutcome::Failed));

    let mut intents = RunIntents::new(run, [intent]).unwrap();
    assert!(intents.record(IntentTerminal {
        run,
        intent,
        state: TerminalState::Done(ActionResult {
            execution_id: ExecutionId(1),
            generation: Generation(1),
            outcome: ExecutionOutcome::Success,
            delivery: Delivery::Accepted,
            latency: Duration::ZERO,
        }),
    }));
    assert_eq!(intents.outcome(), Some(RunOutcome::Ok));
}
