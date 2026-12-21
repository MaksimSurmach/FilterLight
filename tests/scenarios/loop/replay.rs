use fl_domain::{ids::*, time::*};
use fl_engine::{core_loop::*, state::*};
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
    assert!(core.step(t, event(1)).is_some());
    assert!(core.step(t, event(1)).is_none());
    assert_eq!(core.state().metrics().duplicates, 1);
    assert!(core.step(t.after(TTL), event(1)).is_some());
    core.advance(t.after(TTL * 2));
    assert_eq!(core.state().retained_ids(), 0);
}

#[test]
fn loop_lru_refresh_survives_capacity_eviction() {
    let mut core = CoreLoop::default();
    let t = MonoTime::default();
    for i in 0..MAX_IDS {
        assert!(core.step(t, event(i as u64)).is_some());
    }
    assert!(core.step(t, event(0)).is_none());
    assert!(core.step(t, event(MAX_IDS as u64)).is_some());
    assert!(core.step(t, event(0)).is_none());
    assert!(core.step(t, event(1)).is_some());
    assert_eq!(core.state().metrics().id_evictions, 2);
}

#[test]
fn loop_wall_clock_change_does_not_move_deadlines() {
    let mut clock = VirtualClock::new(UNIX_EPOCH);
    let mut core = CoreLoop::default();
    assert!(core.step(clock.now(), event(1)).is_some());
    core.advance(clock.now());
    let cleanup = core.next_deadline();
    clock.advance(Duration::from_millis(999)).unwrap();
    clock.set_utc(UNIX_EPOCH);
    core.advance(clock.now());
    assert_eq!(core.next_deadline(), cleanup);
    clock.advance(Duration::from_millis(1)).unwrap();
    core.advance(clock.now());
    assert!(core.next_deadline() > cleanup);
}

#[test]
fn loop_bounded_random_replay_is_deterministic() {
    fn replay(seed: u64) -> (CoreLoop, Vec<Effect<(), ()>>) {
        let mut clock = VirtualClock::new(UNIX_EPOCH);
        let mut core = CoreLoop::default();
        let mut jitter = SeededJitter::new(seed);
        let mut effects = vec![];
        for _ in 0..20000 {
            let now = clock
                .advance(Duration::from_millis(jitter.sample_ms(2)))
                .unwrap();
            effects.extend(core.step(now, event(jitter.sample_ms(10000))));
            core.advance(now);
            assert!(core.state().retained_ids() <= MAX_IDS);
        }
        (core, effects)
    }
    assert_eq!(replay(42), replay(42));
}
