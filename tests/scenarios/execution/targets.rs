use super::*;
use fl_domain::ids::{Generation, TargetId};

fn handle(generation: u64) -> TargetHandle {
    TargetHandle {
        id: TargetId("shared-target".into()),
        generation: Generation(generation),
    }
}

#[test]
fn old_setup_and_teardown_never_change_replacement_readiness() {
    let old = handle(1);
    let next = handle(2);
    let mut state = TargetState::new(old.clone());
    assert!(state.replace(next.clone()));
    assert!(!state.apply_result(&old, LifecycleResult::Setup(Ok(()))));
    assert_eq!(state.status(&old), TargetStatus::Replaced);
    assert_eq!(state.status(&next), TargetStatus::Unavailable);
    assert!(state.apply_result(&next, LifecycleResult::Setup(Ok(()))));
    assert!(!state.apply_result(&old, LifecycleResult::Teardown(Ok(()))));
    assert!(!state.replace(old));
    assert_eq!(state.status(&next), TargetStatus::Available);
}

#[test]
fn late_setup_after_same_generation_retirement_does_not_activate() {
    let target = handle(3);
    let mut state = TargetState::new(target.clone());
    assert!(state.apply_result(&target, LifecycleResult::Retiring));
    assert!(!state.apply_result(&target, LifecycleResult::Setup(Ok(()))));
    assert_eq!(state.phase(), TargetPhase::Retiring);
    assert!(state.apply_result(&target, LifecycleResult::Teardown(Ok(()))));
    assert_eq!(state.status(&target), TargetStatus::Unavailable);
}
