use fl_domain::{ids::*, time::*};
use fl_engine::{core_loop::*, metrics::*};
use fl_runtime::{driver::*, ingress::*};
use fl_testkit::VirtualClock;
use std::time::{Duration, UNIX_EPOCH};

#[test]
fn ingress_closed_receiver_rejects_late_completion() {
    let (tx, rx) = channel::<(), ()>();
    let permit = tx.reserve_control(MonoTime::default()).unwrap();
    drop(rx);
    assert_eq!(permit.complete(()), Err(Refusal::Stopping));
    assert_eq!(tx.stats().unwrap().reserved, 0);
    assert_eq!(tx.stats().unwrap().control, 0);
}

fn fact(id: u64) -> SourceFact<()> {
    SourceFact {
        id: EventId(id),
        received: MonoTime::default(),
        data: (),
    }
}

#[test]
fn ingress_data_overflow_evicts_oldest() {
    let (tx, rx) = channel::<(), u32>();
    assert_eq!(
        tx.try_push_data(fact(1), MAX_BYTES + 1),
        Err(Refusal::TooLarge)
    );
    let total = 100_000;
    for id in 0..total {
        let outcome = tx.try_push_data(fact(id), MAX_BYTES).unwrap();
        assert_eq!(
            outcome,
            if id < DATA as u64 {
                Push::Accepted
            } else {
                Push::EvictedOldest
            }
        );
    }
    let clock = VirtualClock::new(UNIX_EPOCH);
    tx.reserve_control(clock.now())
        .unwrap()
        .complete(42)
        .unwrap();
    let stats = tx.stats().unwrap();
    println!("{stats:?}");
    assert_eq!(stats.peak_data, DATA);
    assert_eq!(stats.evictions, total - DATA as u64);
    assert_eq!(
        stats.warnings_since(QueueStats::default(), clock.now()),
        [OVERFLOW]
    );
    let mut driver = Driver::new(CoreLoop::default(), rx);
    let mut effects = vec![];
    while driver.batch(&clock, |e| effects.push(e)).unwrap() > 0 {}
    assert_eq!(effects.len(), DATA + 1);
    assert_eq!(
        effects[0],
        Effect::Control {
            seq: 1,
            command: 42
        }
    );
    assert_eq!(
        effects[1],
        Effect::Accepted {
            seq: 2,
            fact: fact(total - DATA as u64)
        }
    );
    assert_eq!(
        effects[DATA],
        Effect::Accepted {
            seq: DATA as u64 + 1,
            fact: fact(total - 1)
        }
    );
}

#[test]
fn ingress_control_reservation_precedes_effect() {
    let (tx, rx) = channel::<(), usize>();
    let t = MonoTime::default();
    let mut permits: Vec<_> = (0..CONTROL)
        .map(|_| tx.reserve_control(t).unwrap())
        .collect();
    let mut started = false;
    let result = tx.reserve_control(t).map(|_| started = true);
    assert_eq!(result, Err(Refusal::Busy));
    assert!(!started);
    let stats = tx.stats().unwrap();
    assert!(stats.warnings_since(stats, t).is_empty());
    assert_eq!(
        stats.warnings_since(stats, t.after(SATURATION_INTERVAL)),
        [SATURATION]
    );
    drop(permits.pop());
    assert_eq!(tx.stats().unwrap().saturated_since, None);
    permits.push(tx.reserve_control(t).unwrap());
    tx.begin_shutdown().unwrap();
    assert_eq!(tx.try_push_data(fact(1), 1), Err(Refusal::Stopping));
    assert!(matches!(tx.reserve_control(t), Err(Refusal::Stopping)));
    for (i, p) in permits.into_iter().enumerate() {
        p.complete(i).unwrap();
    }
    let mut driver = Driver::new(CoreLoop::default(), rx);
    let mut completions = vec![];
    tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap()
        .block_on(driver.run(&VirtualClock::new(UNIX_EPOCH), |effect| {
            completions.push(effect)
        }))
        .unwrap();
    assert_eq!(completions.len(), CONTROL);
    assert_eq!(tx.stats().unwrap().reserved, 0);
}

#[test]
fn ingress_timer_runs_during_continuous_ingress() {
    use std::sync::atomic::{AtomicU64, Ordering};
    struct AutoClock(AtomicU64);
    impl Clock for AutoClock {
        fn now(&self) -> MonoTime {
            MonoTime(Duration::from_millis(
                self.0.fetch_add(1, Ordering::Relaxed),
            ))
        }
        fn utc_now(&self) -> std::time::SystemTime {
            UNIX_EPOCH
        }
    }
    let (tx, rx) = channel::<(), ()>();
    for id in 0..DATA {
        tx.try_push_data(fact(id as u64), 1).unwrap();
    }
    let mut core = CoreLoop::default();
    core.timers()
        .schedule(OperationId(11), MonoTime(Duration::from_millis(3)))
        .unwrap();
    let mut driver = Driver::new(core, rx);
    let mut effects = vec![];
    assert_eq!(
        driver
            .batch(&AutoClock(AtomicU64::default()), |e| effects.push(e))
            .unwrap(),
        BATCH
    );
    assert_eq!(effects[BATCH], Effect::Timer(OperationId(11)));
    assert_eq!(tx.stats().unwrap().data, DATA - BATCH);
}

#[test]
fn ingress_concurrent_producers_respect_capacity() {
    let (tx, _rx) = channel::<(), ()>();
    std::thread::scope(|scope| {
        for thread in 0..4 {
            let tx = tx.clone();
            scope.spawn(move || {
                for i in 0..10000 {
                    tx.try_push_data(fact(thread * 10000 + i), 1).unwrap();
                }
            });
        }
    });
    let stats = tx.stats().unwrap();
    assert_eq!(stats.data, DATA);
    assert_eq!(stats.evictions, 40000 - DATA as u64);
}
