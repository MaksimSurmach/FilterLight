use fl_domain::action::{ExecutionKind, Intent, TargetHandle};
use fl_domain::diagnostics::{HealthEvidence, HealthState, ProblemCode, Severity, Subject};
use fl_domain::ids::{
    ActionId, Game, Generation, IdSource, IntentId, PipelineId, ResourceKey, RunId, SourceId,
    TargetId,
};
use fl_domain::time::{Clock, Jitter, MonoTime};
use fl_engine::arbiter::{ArbiterState, ExecutionEffect, SchedulingContext, TargetStatus};
use fl_engine::health::{
    ComponentKey, HealthEffect, HealthManager, HealthPolicy, MAX_PROBES, Monitoring, Network,
    Outcome, ProbeRequest, Reachability, Readiness, Route,
};
use fl_engine::intents::{ScheduledIntent, SkipReason, TerminalState};
use fl_engine::problems::{ProblemKey, ProblemRegistry};
use fl_engine::projection::{Chain, DependencyIndex};
use fl_testkit::{SeededJitter, SequentialIds, VirtualClock};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

struct Centered;

impl Jitter for Centered {
    fn sample_ms(&mut self, maximum_ms: u64) -> u64 {
        maximum_ms / 2
    }
}

struct Context(SequentialIds);

impl IdSource for Context {
    fn next_id(&mut self) -> Option<u64> {
        self.0.next_id()
    }
}

impl SchedulingContext for Context {
    fn target_status(&self, _: &TargetHandle) -> TargetStatus {
        TargetStatus::Available
    }
}

fn target(number: usize) -> TargetHandle {
    TargetHandle {
        id: TargetId(format!("fixture-{number}")),
        generation: Generation(1),
    }
}

fn clock() -> VirtualClock {
    VirtualClock::new(SystemTime::UNIX_EPOCH)
}

fn seconds(value: u64) -> Duration {
    Duration::from_secs(value)
}

fn at(value: u64) -> MonoTime {
    MonoTime(seconds(value))
}

fn register(
    manager: &mut HealthManager,
    target: &TargetHandle,
    route: Route,
    monitoring: Monitoring,
    clock: &dyn Clock,
) {
    manager.register(
        ComponentKey::from(target),
        route,
        monitoring,
        Readiness::Starting,
        clock,
        &mut Centered,
    );
}

fn observe(
    manager: &mut HealthManager,
    target: &TargetHandle,
    outcome: Outcome,
    clock: &dyn Clock,
) {
    manager.observe(
        &ComponentKey::from(target),
        HealthEvidence::Passive,
        outcome,
        clock,
        &mut Centered,
    );
}

fn health_state(manager: &HealthManager, target: &TargetHandle) -> HealthState {
    manager
        .health(&ComponentKey::from(target).subject)
        .unwrap()
        .state
}

fn probes(effects: Vec<HealthEffect>) -> Vec<ProbeRequest> {
    effects
        .into_iter()
        .filter_map(|effect| match effect {
            HealthEffect::Probe(probe) => Some(probe),
            _ => None,
        })
        .collect()
}

fn finish(manager: &mut HealthManager, probe: &ProbeRequest, outcome: Outcome, clock: &dyn Clock) {
    manager.finish_probe(&probe.key, probe.id, outcome, None, clock, &mut Centered);
}

fn intent(
    id: u64,
    target: &TargetHandle,
    resource: &ResourceKey,
    now: MonoTime,
) -> ScheduledIntent {
    ScheduledIntent {
        intent: Intent {
            id: IntentId(id),
            run: RunId(id),
            seq: id,
            session: None,
            target: target.clone(),
            resource: resource.clone(),
            action: ActionId("post".into()),
            params: Arc::from("{}"),
            priority: 50,
            start_deadline: now.after(seconds(30)),
            duration: Duration::ZERO,
        },
        received_at: now,
        accept_max_age: seconds(2),
        pipeline: PipelineId("fixture".into()),
        pipeline_priority: 50,
        action_index: 0,
        execution: ExecutionKind::Instant,
        supports_cancel: false,
        restore_after: false,
        timeout: seconds(3),
    }
}

#[test]
fn health_three_then_five_failures_change_health() {
    let mut time = clock();
    let mut manager = HealthManager::new(HealthPolicy::default());
    let target = target(1);
    register(
        &mut manager,
        &target,
        Route::Lan,
        Monitoring::Periodic(seconds(60)),
        &time,
    );
    observe(&mut manager, &target, Outcome::Success, &time);
    assert_eq!(health_state(&manager, &target), HealthState::Healthy);
    for failure in 1..=5 {
        observe(&mut manager, &target, Outcome::TransientFailure, &time);
        let expected = match failure {
            1 | 2 => HealthState::Healthy,
            3 | 4 => HealthState::Degraded,
            _ => HealthState::Unavailable,
        };
        assert_eq!(health_state(&manager, &target), expected);
    }
    let timeline = [5, 10, 20, 30, 60, 120, 300, 300];
    let mut due_points = Vec::new();
    for delay in timeline {
        assert_eq!(
            manager.next_deadline(),
            Some(time.now().after(seconds(delay)))
        );
        time.advance(seconds(delay)).unwrap();
        let due = probes(manager.advance(&time, &mut Centered));
        assert_eq!(due.len(), 1);
        assert!(probes(manager.advance(&time, &mut Centered)).is_empty());
        due_points.push(time.now());
        finish(&mut manager, &due[0], Outcome::TransientFailure, &time);
    }
    assert_eq!(due_points, [5, 15, 35, 65, 125, 245, 545, 845].map(at));

    time.advance(seconds(300)).unwrap();
    let due = probes(manager.advance(&time, &mut Centered));
    finish(&mut manager, &due[0], Outcome::Success, &time);
    assert_eq!(health_state(&manager, &target), HealthState::Unavailable);
    time.advance(seconds(5)).unwrap();
    let due = probes(manager.advance(&time, &mut Centered));
    finish(&mut manager, &due[0], Outcome::Success, &time);
    assert_eq!(health_state(&manager, &target), HealthState::Healthy);
}

#[test]
fn health_seeded_jitter_spreads_probes() {
    let plan = |seed| {
        let time = clock();
        let mut manager = HealthManager::default();
        let mut rng = SeededJitter::new(seed);
        let handles: Vec<_> = (0..10).map(target).collect();
        for target in &handles {
            manager.register(
                ComponentKey::from(target),
                Route::Internet,
                Monitoring::Periodic(seconds(60)),
                Readiness::Starting,
                &time,
                &mut rng,
            );
        }
        let initial: Vec<_> = handles
            .iter()
            .map(|target| {
                manager
                    .health(&ComponentKey::from(target).subject)
                    .unwrap()
                    .next_check
                    .unwrap()
            })
            .collect();
        manager.network_changed(
            Network {
                lan: Reachability::Reachable,
                internet: Reachability::Offline,
            },
            &time,
            &mut rng,
        );
        manager.network_changed(
            Network {
                lan: Reachability::Reachable,
                internet: Reachability::Reachable,
            },
            &time,
            &mut rng,
        );
        let recovery: Vec<_> = handles
            .iter()
            .map(|target| {
                manager
                    .health(&ComponentKey::from(target).subject)
                    .unwrap()
                    .next_check
                    .unwrap()
            })
            .collect();
        (initial, recovery)
    };
    let (initial, recovery) = plan(1234);
    assert_eq!((initial.clone(), recovery.clone()), plan(1234));
    assert_ne!((initial.clone(), recovery.clone()), plan(1235));
    assert!(initial.iter().all(|due| (at(48)..=at(72)).contains(due)));
    assert!(recovery.iter().all(|due| (at(4)..=at(6)).contains(due)));
    assert!(recovery.windows(2).any(|window| window[0] != window[1]));
}

#[test]
fn health_game_start_checks_targets_before_first_drop_and_monitors_sources_explicitly() {
    let mut time = clock();
    let mut manager = HealthManager::default();
    let active = target(1);
    let passive = target(2);
    register(
        &mut manager,
        &active,
        Route::Lan,
        Monitoring::Periodic(seconds(60)),
        &time,
    );
    register(
        &mut manager,
        &passive,
        Route::Lan,
        Monitoring::PassiveWebhook,
        &time,
    );
    let source = ComponentKey {
        subject: Subject::Source(Game::Poe1, SourceId("fixture".into())),
        generation: Generation(1),
    };
    manager.register(
        source.clone(),
        Route::Independent,
        Monitoring::Periodic(seconds(60)),
        Readiness::Waiting,
        &time,
        &mut Centered,
    );
    manager.game_started(Game::Poe1, &time, &mut Centered);
    assert_eq!(manager.next_deadline(), Some(at(5)));

    time.advance(seconds(5)).unwrap();
    let due = probes(manager.advance(&time, &mut Centered));
    assert_eq!(due.len(), 2);
    let target = due
        .iter()
        .find(|probe| probe.key == ComponentKey::from(&active))
        .unwrap();
    finish(&mut manager, target, Outcome::Blocked, &time);
    assert_eq!(health_state(&manager, &active), HealthState::Blocked);
    let source_probe = due.iter().find(|probe| probe.key == source).unwrap();
    finish(&mut manager, source_probe, Outcome::Success, &time);
    time.advance(seconds(59)).unwrap();
    assert!(manager.advance(&time, &mut Centered).is_empty());
    assert_eq!(
        manager.health(&source.subject).unwrap().state,
        HealthState::Healthy
    );
}

#[test]
fn health_internet_loss_preserves_lan_targets_and_groups_only_affected_chains() {
    let time = clock();
    let mut manager = HealthManager::default();
    let lan = target(1);
    let cloud = target(2);
    for (target, route) in [(&lan, Route::Lan), (&cloud, Route::Internet)] {
        register(
            &mut manager,
            target,
            route,
            Monitoring::Periodic(seconds(60)),
            &time,
        );
        observe(&mut manager, target, Outcome::Success, &time);
    }
    manager.network_changed(
        Network {
            lan: Reachability::Reachable,
            internet: Reachability::Offline,
        },
        &time,
        &mut Centered,
    );
    assert_eq!(health_state(&manager, &lan), HealthState::Healthy);
    assert_eq!(health_state(&manager, &cloud), HealthState::Unavailable);

    let index = DependencyIndex::new([&lan, &cloud].map(|target| Chain {
        pipeline: PipelineId(target.id.0.clone()),
        dependencies: [ComponentKey::from(target).subject].into_iter().collect(),
    }));
    let mut registry = ProblemRegistry::default();
    let mut ids = SequentialIds::new(1);
    manager
        .reconcile_problems(&mut registry, &index, &time, &mut ids)
        .unwrap();
    let outage = registry
        .get(&ProblemKey {
            subject: Subject::Network,
            code: ProblemCode("network.offline"),
        })
        .unwrap();
    assert_eq!(outage.severity, Severity::Error);
    let dependent = registry
        .get(&ProblemKey {
            subject: ComponentKey::from(&cloud).subject,
            code: ProblemCode("target.unavailable"),
        })
        .unwrap();
    assert_eq!(dependent.cause, Some(outage.id));
    assert_eq!(registry.active().len(), 2);

    manager.network_changed(
        Network {
            lan: Reachability::Offline,
            internet: Reachability::Offline,
        },
        &time,
        &mut Centered,
    );
    manager
        .reconcile_problems(&mut registry, &index, &time, &mut ids)
        .unwrap();
    assert!(registry.active().any(
        |problem| problem.code == ProblemCode("core.no_working_chains")
            && problem.severity == Severity::Critical
    ));
}

#[test]
fn health_outage_does_not_accumulate_intents_or_admit_multiple_half_open_actions() {
    let mut manager = HealthManager::default();
    let mut time = clock();
    let target = target(1);
    let resource = ResourceKey("fixture-resource".into());
    let mut arbiter = ArbiterState::default();
    let mut ctx = Context(SequentialIds::new(10));
    register(
        &mut manager,
        &target,
        Route::Lan,
        Monitoring::PassiveWebhook,
        &time,
    );
    for _ in 0..5 {
        observe(&mut manager, &target, Outcome::TransientFailure, &time);
    }
    for id in 1..15 {
        let effects = arbiter.submit(
            intent(id, &target, &resource, time.now()),
            time.now(),
            &mut manager.scheduling(&mut ctx, time.now()),
        );
        assert!(
            matches!(effects.as_slice(), [ExecutionEffect::Terminal(result)] if result.state == TerminalState::Skipped(SkipReason::TargetUnavailable))
        );
    }
    assert_eq!(arbiter.waiting_count(&resource), 0);
    time.advance(seconds(5)).unwrap();
    assert!(manager.advance(&time, &mut Centered).is_empty());
    let trial = arbiter.submit(
        intent(15, &target, &resource, time.now()),
        time.now(),
        &mut manager.scheduling(&mut ctx, time.now()),
    );
    let [ExecutionEffect::Start { execution, .. }] = trial.as_slice() else {
        panic!("expected one real trial")
    };
    let second = arbiter.submit(
        intent(16, &target, &resource, time.now()),
        time.now(),
        &mut manager.scheduling(&mut ctx, time.now()),
    );
    assert!(
        matches!(second.as_slice(), [ExecutionEffect::Terminal(result)] if result.state == TerminalState::Skipped(SkipReason::TargetUnavailable))
    );
    manager.finish_action(
        &target,
        execution.id,
        Outcome::Success,
        None,
        &time,
        &mut Centered,
    );
    assert_eq!(health_state(&manager, &target), HealthState::Healthy);
}

#[test]
fn health_network_recovery_limits_probe_concurrency() {
    let mut manager = HealthManager::default();
    let mut time = clock();
    for i in 0..10 {
        register(
            &mut manager,
            &target(i),
            Route::Lan,
            Monitoring::Periodic(seconds(60)),
            &time,
        );
    }
    manager.network_changed(
        Network {
            lan: Reachability::Offline,
            internet: Reachability::Offline,
        },
        &time,
        &mut Centered,
    );
    manager.network_changed(
        Network {
            lan: Reachability::Reachable,
            internet: Reachability::Reachable,
        },
        &time,
        &mut Centered,
    );
    time.advance(seconds(5)).unwrap();
    let first = probes(manager.advance(&time, &mut Centered));
    assert_eq!(first.len(), MAX_PROBES);
    assert_eq!(manager.next_deadline(), Some(at(7)));
    assert!(manager.advance(&time, &mut Centered).is_empty());
    finish(&mut manager, &first[0], Outcome::Success, &time);
    let next = probes(manager.advance(&time, &mut Centered));
    assert_eq!(next.len(), 1);
    assert_ne!(first[0].id, next[0].id);
}

#[test]
fn health_resume_expires_stale_work_and_ignores_stale_probe_facts() {
    let mut time = clock();
    let mut manager = HealthManager::default();
    let target = target(1);
    register(
        &mut manager,
        &target,
        Route::Independent,
        Monitoring::Periodic(seconds(60)),
        &time,
    );
    time.advance(seconds(60)).unwrap();
    let initial = probes(manager.advance(&time, &mut Centered));
    assert_eq!(
        manager.suspend(),
        [HealthEffect::CancelProbe(initial[0].clone())]
    );

    let mut arbiter = ArbiterState::default();
    let mut ctx = Context(SequentialIds::new(10));
    let resource = ResourceKey("fixture-resource".into());
    arbiter.submit(
        intent(1, &target, &resource, time.now()),
        time.now(),
        &mut ctx,
    );
    arbiter.submit(
        intent(2, &target, &resource, time.now()),
        time.now(),
        &mut ctx,
    );
    assert_eq!(arbiter.waiting_count(&resource), 1);

    time.advance(seconds(3600)).unwrap();
    assert_eq!(
        manager.resume(&time, &mut Centered),
        [HealthEffect::Resumed]
    );
    assert!(
        matches!(arbiter.discard_expired_after_sleep(time.now()).as_slice(), [ExecutionEffect::Terminal(result)] if matches!(result.state, TerminalState::Expired(_)))
    );
    assert_eq!(arbiter.waiting_count(&resource), 0);
    finish(&mut manager, &initial[0], Outcome::Success, &time);
    assert_eq!(health_state(&manager, &target), HealthState::Starting);
    assert_eq!(manager.next_deadline(), Some(at(3665)));
    assert!(manager.advance(&time, &mut Centered).is_empty());
}

#[test]
fn wake_preserves_delivery_while_rechecking_healthy_targets() {
    let mut manager = HealthManager::default();
    let time = clock();
    let target = target(1);
    register(
        &mut manager,
        &target,
        Route::Independent,
        Monitoring::Periodic(seconds(60)),
        &time,
    );
    observe(&mut manager, &target, Outcome::Success, &time);
    assert_eq!(health_state(&manager, &target), HealthState::Healthy);
    manager.suspend();
    manager.resume(&time, &mut Centered);
    assert_eq!(health_state(&manager, &target), HealthState::Unknown);
    assert_eq!(
        manager
            .scheduling(&mut Context(SequentialIds::new(1)), time.now())
            .target_status(&target),
        TargetStatus::Available
    );
    let mut problems = ProblemRegistry::default();
    manager
        .reconcile_problems(
            &mut problems,
            &DependencyIndex::default(),
            &time,
            &mut SequentialIds::new(1),
        )
        .unwrap();
    assert_eq!(problems.active().len(), 0);
    assert_eq!(manager.next_deadline(), Some(at(5)));
}

#[test]
fn health_target_warning_is_deduplicated_until_confirmed_recovery() {
    let mut manager = HealthManager::default();
    let time = clock();
    let target = target(1);
    register(
        &mut manager,
        &target,
        Route::Independent,
        Monitoring::Periodic(seconds(60)),
        &time,
    );
    for _ in 0..3 {
        observe(&mut manager, &target, Outcome::TransientFailure, &time);
    }
    let key = ProblemKey {
        subject: ComponentKey::from(&target).subject,
        code: ProblemCode("target.degraded"),
    };
    let mut problems = ProblemRegistry::default();
    let mut ids = SequentialIds::new(1);
    let dependencies = DependencyIndex::default();
    manager
        .reconcile_problems(&mut problems, &dependencies, &time, &mut ids)
        .unwrap();
    manager
        .reconcile_problems(&mut problems, &dependencies, &time, &mut ids)
        .unwrap();
    assert_eq!(problems.get(&key).unwrap().severity, Severity::Warning);
    assert_eq!(problems.get(&key).unwrap().occurrences, 1);
    observe(&mut manager, &target, Outcome::Success, &time);
    manager
        .reconcile_problems(&mut problems, &dependencies, &time, &mut ids)
        .unwrap();
    assert!(problems.get(&key).is_some());
    observe(&mut manager, &target, Outcome::Success, &time);
    manager
        .reconcile_problems(&mut problems, &dependencies, &time, &mut ids)
        .unwrap();
    assert!(problems.get(&key).is_none());
}
