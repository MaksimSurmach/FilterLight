use super::{clock, target_problem};
use fl_domain::{diagnostics::Severity, ids::ProblemId, time::Clock};
use fl_engine::{
    notifications::{NotificationEffect, NotificationPolicy, NotificationSettings},
    problems::{AckResult, ProblemRegistry, ResolutionEvidence},
    projection::DependencyIndex,
};
use fl_testkit::SequentialIds;
use std::time::Duration;

fn modals(effects: &[NotificationEffect]) -> Vec<Vec<ProblemId>> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            NotificationEffect::CriticalModal(episodes) => Some(episodes.clone()),
            NotificationEffect::EventLog(_) => None,
        })
        .collect()
}

fn logged(effects: &[NotificationEffect]) -> Vec<ProblemId> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            NotificationEffect::EventLog(problem) => Some(problem.id),
            NotificationEffect::CriticalModal(_) => None,
        })
        .collect()
}

#[test]
fn ack_preserves_active_severity() {
    let time = clock();
    let mut registry = ProblemRegistry::default();
    let mut policy = NotificationPolicy::default();
    let mut ids = SequentialIds::new(1);
    let settings = NotificationSettings::default();
    let critical = registry
        .raise(
            target_problem(0, Severity::Critical),
            time.utc_now(),
            &mut ids,
        )
        .unwrap();
    let index = DependencyIndex::default();
    let health = index.assess(&Default::default());
    let before = index.project(&health, &registry);
    let initial = policy.evaluate(&registry, false, settings, time.now());
    assert_eq!(modals(&initial), [vec![critical]]);

    assert_eq!(
        registry.acknowledge(critical, time.utc_now()),
        AckResult::Acknowledged
    );
    assert_eq!(
        registry.acknowledge(critical, time.utc_now()),
        AckResult::AlreadyAcknowledged
    );
    let after = index.project(&health, &registry);
    assert_eq!(after.severity, Some(Severity::Critical));
    assert_eq!(after.tray(), before.tray());
    assert_eq!(after.state, before.state);
    assert!(after.problems[0].acknowledged_at.is_some());
    assert!(
        policy
            .evaluate(&registry, false, settings, time.now())
            .is_empty()
    );
}

#[test]
fn fullscreen_summary_omits_recovered_problems() {
    let mut time = clock();
    let mut registry = ProblemRegistry::default();
    let mut policy = NotificationPolicy::default();
    let mut ids = SequentialIds::new(1);
    let settings = NotificationSettings::default();

    let observed = target_problem(0, Severity::Critical);
    let recovered_key = observed.key.clone();
    let recovered = registry.raise(observed, time.utc_now(), &mut ids).unwrap();
    let remaining = registry
        .raise(
            target_problem(1, Severity::Critical),
            time.utc_now(),
            &mut ids,
        )
        .unwrap();
    let fullscreen = policy.evaluate(&registry, true, settings, time.now());
    assert_eq!(logged(&fullscreen), [recovered, remaining]);
    assert!(modals(&fullscreen).is_empty());

    assert!(registry.resolve(
        &recovered_key,
        recovered,
        ResolutionEvidence::Recovered,
        time.utc_now()
    ));
    assert!(
        policy
            .evaluate(&registry, false, settings, time.now())
            .is_empty()
    );
    assert_eq!(
        policy.next_deadline(),
        Some(time.now().after(Duration::from_secs(5)))
    );
    time.advance(Duration::from_millis(4999)).unwrap();
    assert!(
        policy
            .evaluate(&registry, false, settings, time.now())
            .is_empty()
    );
    time.advance(Duration::from_millis(1)).unwrap();
    let after = policy.evaluate(&registry, false, settings, time.now());
    assert_eq!(modals(&after), [vec![remaining]]);
    assert!(logged(&after).is_empty());
    assert!(
        policy
            .evaluate(&registry, false, settings, time.now())
            .is_empty()
    );
    assert_eq!(policy.next_deadline(), None);
}

#[test]
fn fullscreen_reentry_restarts_grace_and_pending_ack_suppresses_modal() {
    let mut time = clock();
    let mut registry = ProblemRegistry::default();
    let mut policy = NotificationPolicy::default();
    let settings = NotificationSettings::default();
    let mut ids = SequentialIds::new(1);
    let dismissed = registry
        .raise(
            target_problem(0, Severity::Critical),
            time.utc_now(),
            &mut ids,
        )
        .unwrap();
    let remaining = registry
        .raise(
            target_problem(1, Severity::Critical),
            time.utc_now(),
            &mut ids,
        )
        .unwrap();
    policy.evaluate(&registry, true, settings, time.now());
    policy.evaluate(&registry, false, settings, time.now());
    time.advance(Duration::from_secs(3)).unwrap();
    policy.evaluate(&registry, true, settings, time.now());
    assert_eq!(policy.next_deadline(), None);
    time.advance(Duration::from_secs(5)).unwrap();
    assert!(
        policy
            .evaluate(&registry, true, settings, time.now())
            .is_empty()
    );
    policy.evaluate(&registry, false, settings, time.now());
    assert_eq!(
        registry.acknowledge(dismissed, time.utc_now()),
        AckResult::Acknowledged
    );
    time.advance(Duration::from_secs(5)).unwrap();
    assert_eq!(
        modals(&policy.evaluate(&registry, false, settings, time.now())),
        [vec![remaining]]
    );
}

#[test]
fn escalation_reopens_modal_without_logging_again_or_changing_episode() {
    let time = clock();
    let mut registry = ProblemRegistry::default();
    let mut policy = NotificationPolicy::default();
    let settings = NotificationSettings::default();
    let mut ids = SequentialIds::new(1);
    let id = registry
        .raise(target_problem(0, Severity::Error), time.utc_now(), &mut ids)
        .unwrap();
    let first = policy.evaluate(&registry, false, settings, time.now());
    assert_eq!(logged(&first), [id]);
    assert!(modals(&first).is_empty());
    assert_eq!(
        registry.acknowledge(id, time.utc_now()),
        AckResult::Acknowledged
    );

    assert_eq!(
        registry.raise(
            target_problem(0, Severity::Critical),
            time.utc_now(),
            &mut ids
        ),
        Ok(id)
    );
    let first_modal = policy.evaluate(&registry, false, settings, time.now());
    assert!(logged(&first_modal).is_empty());
    assert_eq!(modals(&first_modal), [vec![id]]);
    assert_eq!(registry.active().next().unwrap().acknowledged_at, None);
    assert_eq!(
        registry.acknowledge(id, time.utc_now()),
        AckResult::Acknowledged
    );

    assert_eq!(
        registry.raise(target_problem(0, Severity::Error), time.utc_now(), &mut ids),
        Ok(id)
    );
    assert!(registry.active().next().unwrap().acknowledged_at.is_some());
    assert_eq!(
        registry.raise(
            target_problem(0, Severity::Critical),
            time.utc_now(),
            &mut ids
        ),
        Ok(id)
    );
    assert_eq!(registry.active().next().unwrap().acknowledged_at, None);

    // Both severity changes reached the registry before the next notification reconciliation.
    let promoted = policy.evaluate(&registry, false, settings, time.now());
    assert!(logged(&promoted).is_empty());
    assert_eq!(modals(&promoted), [vec![id]]);
    assert!(
        policy
            .evaluate(&registry, false, settings, time.now())
            .is_empty()
    );
    assert_eq!(registry.history().len(), 0);
}

#[test]
fn warning_never_reaches_event_log() {
    let time = clock();
    let mut registry = ProblemRegistry::default();
    let mut policy = NotificationPolicy::default();
    let settings = NotificationSettings::default();
    let mut ids = SequentialIds::new(1);
    let id = registry
        .raise(
            target_problem(0, Severity::Warning),
            time.utc_now(),
            &mut ids,
        )
        .unwrap();
    assert!(
        policy
            .evaluate(&registry, false, settings, time.now())
            .is_empty()
    );

    registry
        .raise(target_problem(0, Severity::Error), time.utc_now(), &mut ids)
        .unwrap();
    let effective = policy.evaluate(&registry, false, settings, time.now());
    assert_eq!(logged(&effective), [id]);
    assert!(modals(&effective).is_empty());
    assert!(
        policy
            .evaluate(&registry, false, settings, time.now())
            .is_empty()
    );
}

#[test]
fn policies_can_disable_deferral_and_event_log_independently() {
    let time = clock();
    let mut registry = ProblemRegistry::default();
    let mut policy = NotificationPolicy::default();
    let mut ids = SequentialIds::new(1);
    let id = registry
        .raise(
            target_problem(0, Severity::Critical),
            time.utc_now(),
            &mut ids,
        )
        .unwrap();
    let settings = NotificationSettings {
        defer_while_fullscreen: false,
        windows_event_log: false,
    };
    let effects = policy.evaluate(&registry, true, settings, time.now());
    assert!(logged(&effects).is_empty());
    assert_eq!(modals(&effects), [vec![id]]);
}
