use std::time::{Duration, SystemTime};

/// Elapsed time since this core instance started. Never compare across restarts.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Ord, PartialOrd)]
pub struct MonoTime(pub Duration);

impl MonoTime {
    pub fn after(self, delay: Duration) -> Self {
        Self(self.0.saturating_add(delay))
    }
}

pub trait Clock: Send + Sync {
    fn now(&self) -> MonoTime;
    fn utc_now(&self) -> SystemTime;
}

pub trait Jitter {
    /// Return a deterministic sample in 0..=maximum_ms for replay.
    fn sample_ms(&mut self, maximum_ms: u64) -> u64;
}
