use fl_domain::{ids::*, time::*};
use fl_engine::{core_loop::*, state::*, timers::*};
use fl_testkit::{SeededJitter, VirtualClock};
use std::time::{Duration, UNIX_EPOCH};

fn event(id: u64) -> Message<(), ()> {
    Message::Source(SourceFact {
        id: EventId(id),
        received: MonoTime::default(),
        data: (),
    })
}

#[test]
fn loop_duplicate_id_is_accepted_once() {
    let mut core = CoreLoop::default();
    let t = MonoTime::default();
    assert_eq!(core.step(t, event(1)).len(), 1);
    assert!(core.step(t, event(1)).is_empty());
    assert_eq!(core.state().metrics().duplicates, 1);
    assert_eq!(core.step(t.after(TTL), event(1)).len(), 1);
    core.advance::<(), ()>(t.after(TTL * 2));
    assert_eq!(core.state().retained_ids(), 0);
}

#[test]
fn loop_lru_refresh_survives_capacity_eviction() {
    let mut core = CoreLoop::default();
    let t = MonoTime::default();
    for i in 0..MAX_IDS {
        core.step(t, event(i as u64));
    }
    core.step(t, event(0));
    core.step(t, event(MAX_IDS as u64));
    assert!(core.step(t, event(0)).is_empty());
    assert_eq!(core.step(t, event(1)).len(), 1);
    assert_eq!(core.state().metrics().id_evictions, 2);
}

#[test]
fn loop_wall_clock_change_does_not_move_deadlines() {
    let mut clock = VirtualClock::new(UNIX_EPOCH);
    let mut core = CoreLoop::default();
    let at = clock.now().after(Duration::from_secs(3));
    for id in [2, 1, 3] {
        core.timers().schedule(OperationId(id), at).unwrap();
    }
    assert!(core.timers().cancel(OperationId(3)));
    clock.advance(Duration::from_millis(2999)).unwrap();
    clock.set_utc(UNIX_EPOCH);
    assert!(core.advance::<(), ()>(clock.now()).is_empty());
    clock.advance(Duration::from_millis(1)).unwrap();
    assert_eq!(
        core.advance::<(), ()>(clock.now()),
        [Effect::Timer(OperationId(1)), Effect::Timer(OperationId(2))]
    );
}

#[test]
fn loop_rearming_does_not_consume_extra_timer_capacity() {
    let mut queue = TimerQueue::default();
    for id in 0..MAX_TIMERS {
        queue
            .schedule(OperationId(id as u64), MonoTime::default())
            .unwrap();
    }
    assert_eq!(
        queue.schedule(OperationId(u64::MAX), MonoTime::default()),
        Err(TimerCapacity)
    );
    queue.schedule(OperationId(1), MonoTime(TTL)).unwrap();
    assert!(queue.cancel(OperationId(1)));
    assert!(!queue.cancel(OperationId(1)));
    queue
        .schedule(OperationId(u64::MAX), MonoTime::default())
        .unwrap();
}

#[test]
fn loop_bounded_random_replay_is_deterministic() {
    fn replay(seed: u64) -> (CoreLoop, Vec<Effect<(), ()>>) {
        let mut clock = VirtualClock::new(UNIX_EPOCH);
        let mut core = CoreLoop::default();
        let mut jitter = SeededJitter::new(seed);
        let mut effects = vec![];
        for i in 0..20000 {
            let now = clock
                .advance(Duration::from_millis(jitter.sample_ms(2)))
                .unwrap();
            effects.extend(core.step(now, event(jitter.sample_ms(10000))));
            effects.extend(core.advance(now));
            let mut run = RecentRun::new(RunId(i));
            for j in 0..=MAX_STEPS {
                assert_eq!(run.record("source.accepted"), j < MAX_STEPS);
            }
            core.retain_run(run);
            assert!(core.state().retained_ids() <= MAX_IDS);
            assert!(core.state().recent().len() <= MAX_RUNS);
        }
        assert_eq!(core.state().recent().front().unwrap().id, RunId(19000));
        (core, effects)
    }
    assert_eq!(replay(42), replay(42));
}
