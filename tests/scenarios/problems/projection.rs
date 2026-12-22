use super::{clock, pipeline, target, target_problem};
use fl_domain::{
    diagnostics::{HealthState, Lifecycle, Severity, Subject},
    ids::{Game, SourceId},
    time::Clock,
};
use fl_engine::{
    problems::{CORE_NO_WORKING_CHAINS, NETWORK_OFFLINE, Observation, ProblemRegistry},
    projection::{Chain, DependencyIndex, TrayProblemView},
};
use fl_testkit::SequentialIds;
use std::collections::{BTreeMap, BTreeSet};

fn sound_source(game: Game) -> Subject {
    Subject::Source(game, SourceId("filter-sound".into()))
}

fn chain(index: usize, dependencies: impl IntoIterator<Item = Subject>) -> Chain {
    Chain {
        pipeline: pipeline(index),
        dependencies: dependencies.into_iter().collect::<BTreeSet<_>>(),
    }
}

#[test]
fn network_outage_groups_impacts() {
    let time = clock();
    let mut registry = ProblemRegistry::default();
    let mut ids = SequentialIds::new(1);
    let source = sound_source(Game::Poe1);
    let index = DependencyIndex::new((0..6).map(|id| chain(id, [source.clone(), target(id)])));
    let mut components = BTreeMap::from([
        (source, HealthState::Healthy),
        (target(5), HealthState::Healthy),
    ]);
    let root = registry
        .raise(
            Observation::new(NETWORK_OFFLINE, Subject::Network),
            time.utc_now(),
            &mut ids,
        )
        .unwrap();

    for affected in 0..5 {
        components.insert(target(affected), HealthState::Unavailable);
        let mut observation = target_problem(affected, Severity::Error);
        observation.cause = Some(root);
        registry
            .raise(observation, time.utc_now(), &mut ids)
            .unwrap();
    }
    let health = index.assess(&components);
    let view = index.project(&registry);
    assert_eq!(view.problems.len(), 6);
    let cause = view
        .problems
        .iter()
        .find(|problem| problem.id == root)
        .unwrap();
    assert_eq!(cause.code, NETWORK_OFFLINE.0);
    assert_eq!(cause.severity, Severity::Error);
    assert_eq!(cause.impact, (0..5).map(pipeline).collect::<Vec<_>>());

    let children = view
        .problems
        .iter()
        .filter(|problem| problem.cause == Some(root))
        .collect::<Vec<_>>();
    assert_eq!(children.len(), 5);
    for (affected, child) in children.iter().enumerate() {
        assert_eq!(child.subject, target(affected));
        assert_eq!(child.impact, [pipeline(affected)]);
    }
    assert_eq!(health.pipelines()[&pipeline(5)], HealthState::Healthy);
    assert_eq!(health.overall(), HealthState::Degraded);
}

#[test]
fn partial_target_failure_is_not_global_critical() {
    let time = clock();
    let mut registry = ProblemRegistry::default();
    let mut ids = SequentialIds::new(1);
    let index = DependencyIndex::new((0..5).map(|id| chain(id, [target(usize::from(id >= 2))])));
    let health = index.assess(&BTreeMap::from([
        (target(0), HealthState::Unavailable),
        (target(1), HealthState::Healthy),
    ]));
    registry
        .raise(target_problem(0, Severity::Error), time.utc_now(), &mut ids)
        .unwrap();
    health
        .reconcile_no_working_chains(&mut registry, time.utc_now(), &mut ids)
        .unwrap();

    let view = index.project(&registry);
    assert_eq!(health.overall(), HealthState::Degraded);
    assert_eq!(view.problems.len(), 1);
    assert_eq!(view.problems[0].impact, [pipeline(0), pipeline(1)]);
    assert_eq!(health.pipelines()[&pipeline(0)], HealthState::Unavailable);
    assert_eq!(health.pipelines()[&pipeline(1)], HealthState::Unavailable);
    assert_eq!(health.pipelines()[&pipeline(2)], HealthState::Healthy);
    assert_eq!(
        TrayProblemView::from_registry(&registry),
        TrayProblemView {
            severity: Some(Severity::Error),
            active_problems: 1
        }
    );
}

#[test]
fn all_working_chains_problem_requires_confirmed_outage_and_recovery() {
    let time = clock();
    let mut registry = ProblemRegistry::default();
    let mut ids = SequentialIds::new(1);
    let index = DependencyIndex::new([chain(0, [target(0)]), chain(1, [target(1)])]);
    let mut components = BTreeMap::from([(target(0), HealthState::Unavailable)]);
    let waiting = index.assess(&components);
    waiting
        .reconcile_no_working_chains(&mut registry, time.utc_now(), &mut ids)
        .unwrap();
    assert_eq!(waiting.overall(), HealthState::Unknown);
    assert_eq!(registry.active().len(), 0);

    components.insert(target(1), HealthState::Blocked);
    let down = index.assess(&components);
    down.reconcile_no_working_chains(&mut registry, time.utc_now(), &mut ids)
        .unwrap();
    down.reconcile_no_working_chains(&mut registry, time.utc_now(), &mut ids)
        .unwrap();
    let view = index.project(&registry);
    assert_eq!(view.problems.len(), 1);
    let failure = &view.problems[0];
    let first_id = failure.id;
    assert_eq!(failure.code, CORE_NO_WORKING_CHAINS.0);
    assert_eq!(failure.severity, Severity::Critical);
    assert_eq!(failure.occurrences, 1);
    assert_eq!(failure.impact, [pipeline(0), pipeline(1)]);

    components.insert(target(1), HealthState::Waiting);
    let waiting = index.assess(&components);
    waiting
        .reconcile_no_working_chains(&mut registry, time.utc_now(), &mut ids)
        .unwrap();
    assert_eq!(registry.active().next().unwrap().id, first_id);

    components.insert(target(1), HealthState::Healthy);
    let recovered = index.assess(&components);
    recovered
        .reconcile_no_working_chains(&mut registry, time.utc_now(), &mut ids)
        .unwrap();
    assert_eq!(registry.active().len(), 0);
    assert_eq!(
        registry.history().next().unwrap().lifecycle,
        Lifecycle::Resolved
    );

    down.reconcile_no_working_chains(&mut registry, time.utc_now(), &mut ids)
        .unwrap();
    assert_ne!(registry.active().next().unwrap().id, first_id);
    let removed = DependencyIndex::default().assess(&BTreeMap::new());
    removed
        .reconcile_no_working_chains(&mut registry, time.utc_now(), &mut ids)
        .unwrap();
    assert_eq!(registry.active().len(), 0);
    assert_eq!(registry.history().len(), 2);
}

#[test]
fn unaffected_route_keeps_a_multi_action_pipeline_operational() {
    let source = sound_source(Game::Poe2);
    let index = DependencyIndex::new([
        chain(0, [source.clone(), target(0)]),
        chain(0, [source.clone(), target(1)]),
        chain(1, [sound_source(Game::Poe1), target(2)]),
    ]);
    let health = index.assess(&BTreeMap::from([
        (source, HealthState::Healthy),
        (sound_source(Game::Poe1), HealthState::Waiting),
        (target(0), HealthState::Unavailable),
        (target(1), HealthState::Healthy),
        (target(2), HealthState::Healthy),
    ]));
    assert_eq!(health.pipelines()[&pipeline(0)], HealthState::Degraded);
    assert_eq!(health.pipelines()[&pipeline(1)], HealthState::Waiting);
    assert_eq!(health.overall(), HealthState::Degraded);
}
