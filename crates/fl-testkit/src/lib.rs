//! Deterministic adapters for core tests. No network, device access or real sleeps.
mod fakes;
pub use fakes::{Call, ExecutionPlan, FakeCancellation, RecordingHost, RecordingPlugin};

use fl_domain::{
    ids::IdSource,
    time::{Clock, Jitter, MonoTime},
};
use std::time::{Duration, SystemTime};

#[derive(Clone, Debug)]
pub struct VirtualClock {
    now: MonoTime,
    utc: SystemTime,
}

impl VirtualClock {
    pub fn new(utc: SystemTime) -> Self {
        Self {
            now: MonoTime::default(),
            utc,
        }
    }

    /// Reject overflow atomically so a failed replay step leaves both clocks intact.
    pub fn advance(&mut self, duration: Duration) -> Option<MonoTime> {
        let next = self.now.0.checked_add(duration)?;
        let utc = self.utc.checked_add(duration)?;
        self.now = MonoTime(next);
        self.utc = utc;
        Some(self.now)
    }

    pub fn set_utc(&mut self, utc: SystemTime) {
        self.utc = utc;
    }
}

impl Clock for VirtualClock {
    fn now(&self) -> MonoTime {
        self.now
    }
    fn utc_now(&self) -> SystemTime {
        self.utc
    }
}

pub struct SequentialIds(Option<u64>);

impl SequentialIds {
    pub fn new(first: u64) -> Self {
        Self(Some(first))
    }
}

impl IdSource for SequentialIds {
    fn next_id(&mut self) -> Option<u64> {
        let id = self.0?;
        self.0 = id.checked_add(1);
        Some(id)
    }
}

/// Isolate the jitter stream from ID allocation so a new diagnostic cannot change probe times.
pub struct SeededJitter(fastrand::Rng);
impl SeededJitter {
    pub fn new(seed: u64) -> Self {
        Self(fastrand::Rng::with_seed(seed))
    }
}
impl Jitter for SeededJitter {
    fn sample_ms(&mut self, maximum_ms: u64) -> u64 {
        self.0.u64(..=maximum_ms)
    }
}
