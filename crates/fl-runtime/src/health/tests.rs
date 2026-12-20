use super::*;
use fl_domain::diagnostics::{HealthState, ProblemCode};
use fl_domain::ids::{Generation, OperationId, TargetId};
use fl_engine::health::{Monitoring, Readiness, Route};
use fl_testkit::VirtualClock;
use std::time::{Duration, SystemTime};

#[test]
fn health_runtime_routes_probe_results_and_ignores_stale_attempts() {
    let mut time = VirtualClock::new(SystemTime::UNIX_EPOCH);
    let mut rng = ProbeJitter::seeded(10);
    let mut health = HealthManager::default();
    let target = TargetHandle {
        id: TargetId("fixture".into()),
        generation: Generation(1),
    };
    let key = ComponentKey::from(&target);
    health.register(
        key.clone(),
        Route::Lan,
        Monitoring::Periodic(Duration::from_secs(60)),
        Readiness::Starting,
        &time,
        &mut rng,
    );
    health.request_check(&key, &time, &mut rng);
    time.advance(Duration::from_secs(6)).unwrap();
    let due = health.advance(&time, &mut rng);
    let [HealthEffect::Probe(probe)] = due.as_slice() else {
        panic!("expected a probe")
    };

    let denied = PluginFault {
        kind: FaultKind::Auth,
        code: ProblemCode("fixture.access"),
    };
    observe_probe_event(
        &mut health,
        &RuntimeEvent::Probe {
            target: target.clone(),
            id: OperationId(probe.id.0 + 1),
            result: Err(denied),
        },
        &time,
        &mut rng,
    );
    assert_eq!(
        health.health(&key.subject).unwrap().state,
        HealthState::Starting
    );
    observe_probe_event(
        &mut health,
        &RuntimeEvent::ProbeInterrupted {
            target: target.clone(),
            id: probe.id,
        },
        &time,
        &mut rng,
    );
    assert_eq!(health.health(&key.subject).unwrap().consecutive_failures, 0);
    assert!(health.next_deadline().unwrap() > time.now());

    time.advance(Duration::from_secs(6)).unwrap();
    let due = health.advance(&time, &mut rng);
    let [HealthEffect::Probe(probe)] = due.as_slice() else {
        panic!("expected a retry")
    };
    observe_probe_event(
        &mut health,
        &RuntimeEvent::Probe {
            target,
            id: probe.id,
            result: Err(denied),
        },
        &time,
        &mut rng,
    );
    assert_eq!(
        health.health(&key.subject).unwrap().state,
        HealthState::Blocked
    );
    assert!(health.next_deadline().is_none());
}
