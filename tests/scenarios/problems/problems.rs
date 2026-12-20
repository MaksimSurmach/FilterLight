use super::{clock, target_problem};
use fl_domain::{
    diagnostics::{Lifecycle, ProblemCode, Recovery, Remedy, SafeParam, Severity, Subject},
    ids::{EventName, Game, ProblemId},
    time::Clock,
};
use fl_engine::problems::{
    AckResult, HISTORY_LIMIT, Observation, ProblemRegistry, RegistryFault, ResolutionEvidence,
};
use fl_testkit::SequentialIds;
use std::time::Duration;

#[test]
fn hundred_failures_create_one_problem() {
    let mut time = clock();
    let first = time.utc_now();
    let mut registry = ProblemRegistry::default();
    let mut ids = SequentialIds::new(11);
    for occurrence in 1..=100 {
        let mut observed = target_problem(1, Severity::Error);
        observed
            .details
            .insert("attempt".into(), SafeParam::Number(f64::from(occurrence)));
        observed.actions = vec![Remedy::Retry];
        observed.diagnostic_id = Some(format!("diagnostic-{occurrence}"));
        observed.recovery = Recovery::Automatic;
        observed.retryable = true;
        observed.next_retry_at = Some(time.utc_now() + Duration::from_secs(2));
        assert_eq!(
            registry.raise(observed, time.utc_now(), &mut ids),
            Ok(ProblemId(11))
        );
        time.advance(Duration::from_secs(1)).unwrap();
    }
    assert_eq!(registry.active().len(), 1);
    let problem = registry.active().next().unwrap();
    assert_eq!(problem.occurrences, 100);
    assert_eq!(problem.first_seen, first);
    assert_eq!(problem.last_seen, first + Duration::from_secs(99));
    assert!(matches!(
        problem.details.get("attempt"),
        Some(SafeParam::Number(100.0))
    ));
    assert_eq!(problem.diagnostic_id.as_deref(), Some("diagnostic-100"));
    assert_eq!(problem.actions, [Remedy::Retry]);
    assert_eq!(problem.recovery, Recovery::Automatic);
    assert!(problem.retryable);
    assert_eq!(
        problem.next_retry_at,
        Some(first + Duration::from_secs(101))
    );
    assert_eq!(registry.history().len(), 0);
}

#[test]
fn resolved_problem_returns_as_new_episode() {
    let mut time = clock();
    let mut registry = ProblemRegistry::default();
    let mut ids = SequentialIds::new(1);
    let observed = target_problem(1, Severity::Error);
    let key = observed.key.clone();
    let previous = registry.raise(observed, time.utc_now(), &mut ids).unwrap();
    assert_eq!(
        registry.acknowledge(previous, time.utc_now()),
        AckResult::Acknowledged
    );

    time.advance(Duration::from_secs(90)).unwrap();
    assert_eq!(registry.get(&key).unwrap().lifecycle, Lifecycle::Active);
    assert!(registry.resolve(
        &key,
        previous,
        ResolutionEvidence::Recovered,
        time.utc_now()
    ));
    let archived = registry.history().next().unwrap();
    assert_eq!(archived.lifecycle, Lifecycle::Resolved);
    assert_eq!(archived.resolved_at, Some(time.utc_now()));
    assert!(archived.acknowledged_at.is_some());

    let observed = target_problem(1, Severity::Error);
    let current = registry.raise(observed, time.utc_now(), &mut ids).unwrap();
    assert_ne!(previous, current);
    assert_eq!(registry.get(&key).unwrap().acknowledged_at, None);
    assert_eq!(
        registry.acknowledge(previous, time.utc_now()),
        AckResult::NotActive
    );
    assert!(!registry.resolve(
        &key,
        previous,
        ResolutionEvidence::Recovered,
        time.utc_now()
    ));
    assert_eq!(registry.get(&key).unwrap().id, current);
}

#[test]
fn resolved_history_drops_oldest_without_evicting_active_episodes() {
    let now = clock().utc_now();
    let mut registry = ProblemRegistry::default();
    let mut ids = SequentialIds::new(1);
    let current = registry
        .raise(target_problem(0, Severity::Critical), now, &mut ids)
        .unwrap();
    for _ in 0..HISTORY_LIMIT + 2 {
        let observed = target_problem(1, Severity::Error);
        let key = observed.key.clone();
        let id = registry.raise(observed, now, &mut ids).unwrap();
        assert!(registry.resolve(&key, id, ResolutionEvidence::ComponentRemoved, now));
    }
    assert_eq!(registry.active().next().unwrap().id, current);
    assert_eq!(registry.history().len(), HISTORY_LIMIT);
    assert_eq!(registry.discarded_history(), 2);
    assert_eq!(registry.history().next().unwrap().id, ProblemId(4));
    assert_eq!(registry.history().last().unwrap().id, ProblemId(503));
}

#[test]
fn typed_sound_subjects_keep_distinct_episodes() {
    let now = clock().utc_now();
    let mut registry = ProblemRegistry::default();
    let mut ids = SequentialIds::new(1);
    let code = (ProblemCode("sound.restore_failed"), Severity::Error);
    for name in ["divine", "chaos", "divine"] {
        let subject = Subject::Sound(Game::Poe1, EventName(name.into()));
        registry
            .raise(Observation::new(code, subject), now, &mut ids)
            .unwrap();
    }
    assert_eq!(registry.active().len(), 2);
    assert_eq!(
        registry
            .active()
            .map(|problem| problem.occurrences)
            .sum::<u64>(),
        3
    );
}

#[test]
fn identifier_failure_leaves_registry_unchanged() {
    let now = clock().utc_now();
    let mut registry = ProblemRegistry::default();
    let mut ids = SequentialIds::new(u64::MAX);
    let first = registry
        .raise(target_problem(0, Severity::Error), now, &mut ids)
        .unwrap();
    assert_eq!(
        registry.raise(target_problem(1, Severity::Error), now, &mut ids),
        Err(RegistryFault::IdExhausted)
    );

    let mut duplicate = SequentialIds::new(u64::MAX);
    assert_eq!(
        registry.raise(target_problem(2, Severity::Error), now, &mut duplicate),
        Err(RegistryFault::DuplicateId)
    );
    assert_eq!(registry.active().len(), 1);
    assert_eq!(registry.active().next().unwrap().id, first);
}
