use super::*;
use std::future::pending;
use tokio::time::Instant;

struct Fake {
    state: State,
    writes: Vec<bool>,
    unavailable: bool,
    ignore: Option<usize>,
    lost_ack: bool,
    blocked_send: bool,
    slow_readback: bool,
    manual: bool,
    reads: usize,
}

fn fixture(on: bool) -> Strip<Fake> {
    Strip::new(Fake {
        state: State {
            on,
            mode: "colour".into(),
            colour: "00f003e80100".into(),
            brightness: Some(500),
            temperature: Some(250),
        },
        writes: vec![],
        unavailable: false,
        ignore: None,
        lost_ack: false,
        blocked_send: false,
        slow_readback: false,
        manual: false,
        reads: 0,
    })
}

impl Transport for Fake {
    async fn read(&mut self) -> Result<State, Fault> {
        self.reads += 1;
        if self.slow_readback && self.reads == 4 {
            sleep(Duration::from_millis(100)).await;
        }
        if self.unavailable {
            return pending().await;
        }
        if self.manual && self.reads == 3 {
            self.state.brightness = Some(300);
        }
        Ok(self.state.clone())
    }

    async fn power(&mut self, on: bool) -> Result<(), Fault> {
        if self.blocked_send {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        self.writes.push(on);
        if Some(self.writes.len()) != self.ignore {
            self.state.on = on;
        }
        if self.lost_ack && self.writes.len() == 1 {
            return pending().await;
        }
        Ok(())
    }
}

#[tokio::test(start_paused = true)]
async fn cancellation_during_final_readback_waits_for_restoration() {
    let mut strip = fixture(false);
    strip.transport.slow_readback = true;
    let start = Instant::now();
    assert_eq!(
        strip.flash(sleep(PULSE + Duration::from_millis(50))).await,
        Err(Fault::Cancelled)
    );
    assert_eq!(start.elapsed(), PULSE + Duration::from_millis(100));
    assert_eq!(strip.transport.writes, [true, false]);
    assert_eq!(strip.inspect().await, Ok(()));
}

#[tokio::test(start_paused = true)]
async fn cancellation_interrupts_a_blocked_send_before_it_can_write() {
    let mut strip = fixture(false);
    strip.transport.blocked_send = true;
    let start = Instant::now();
    assert_eq!(
        strip.flash(sleep(Duration::from_millis(50))).await,
        Err(Fault::Cancelled)
    );
    assert_eq!(start.elapsed(), Duration::from_millis(50));
    assert!(strip.transport.writes.is_empty());
    assert_eq!(strip.transport.reads, 2);
}

#[tokio::test(start_paused = true)]
async fn pulse_is_bounded_and_restores_both_start_states() {
    for on in [true, false] {
        let mut strip = fixture(on);
        let original = strip.transport.state.clone();
        let start = Instant::now();
        assert_eq!(strip.inspect().await, Ok(()));
        assert!(strip.transport.writes.is_empty());
        assert_eq!(strip.flash(pending()).await, Ok(()));
        assert_eq!(start.elapsed(), PULSE);
        assert!(strip.transport.state == original);
        assert_eq!(strip.transport.writes, [!on, on]);
    }
}

#[tokio::test(start_paused = true)]
async fn unknown_profile_or_unavailable_device_never_gets_a_write() {
    for (mode, colour) in [
        ("music", "000000000000"),
        ("scene", "000000000000"),
        ("colour", "zzzz"),
        ("colour", "ffff00000000"),
        ("colour", "000003e90000"),
    ] {
        let mut strip = fixture(false);
        strip.transport.state.mode = mode.into();
        strip.transport.state.colour = colour.into();
        assert_eq!(strip.flash(pending()).await, Err(Fault::Unsupported));
        assert!(strip.transport.writes.is_empty());
    }
    let mut strip = fixture(false);
    strip.transport.unavailable = true;
    let start = Instant::now();
    assert_eq!(strip.flash(pending()).await, Err(Fault::Unavailable));
    assert_eq!(start.elapsed(), IO);
    assert!(strip.transport.writes.is_empty());
}

#[tokio::test(start_paused = true)]
async fn cancellation_before_dispatch_and_during_hold() {
    let mut strip = fixture(true);
    assert_eq!(strip.flash(async {}).await, Err(Fault::Cancelled));
    assert!(strip.transport.writes.is_empty());
    let start = Instant::now();
    assert_eq!(
        strip.flash(sleep(Duration::from_millis(40))).await,
        Err(Fault::Cancelled)
    );
    assert_eq!(start.elapsed(), Duration::from_millis(40));
    assert_eq!(strip.transport.writes, [false, true]);
}

#[tokio::test(start_paused = true)]
async fn ambiguous_send_reconciles_without_replaying() {
    let mut strip = fixture(false);
    strip.transport.lost_ack = true;
    assert_eq!(strip.flash(pending()).await, Err(Fault::Unconfirmed));
    assert_eq!(strip.transport.writes, [true, false]);
    let mut ignored = fixture(true);
    ignored.transport.ignore = Some(1);
    assert_eq!(ignored.flash(pending()).await, Err(Fault::Unconfirmed));
    assert_eq!(ignored.transport.writes, [false]);
}

#[tokio::test(start_paused = true)]
async fn manual_change_or_failed_restore_retires_the_target() {
    for manual in [true, false] {
        let mut strip = fixture(false);
        strip.transport.ignore = Some(2);
        strip.transport.manual = manual;
        assert_eq!(strip.flash(pending()).await, Err(Fault::Restore));
        assert_eq!(strip.flash(pending()).await, Err(Fault::Unavailable));
        assert_eq!(strip.transport.writes.len(), if manual { 1 } else { 2 });
    }
}
