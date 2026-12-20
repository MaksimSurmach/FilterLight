use fl_domain::time::Jitter;
use std::time::Duration;

const BACKOFF: [u64; 7] = [5, 10, 20, 30, 60, 120, 300];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HealthPolicy {
    pub(super) degraded_after: u32,
    pub(super) unavailable_after: u32,
    pub(super) first_backoff: Duration,
    pub(super) max_backoff: Duration,
    pub(super) jitter_pct: u8,
    pub(super) probe_timeout: Duration,
}

impl Default for HealthPolicy {
    fn default() -> Self {
        Self {
            degraded_after: 3,
            unavailable_after: 5,
            first_backoff: Duration::from_secs(5),
            max_backoff: Duration::from_secs(300),
            jitter_pct: 20,
            probe_timeout: Duration::from_secs(2),
        }
    }
}

impl HealthPolicy {
    /// Build policy from the validated config snapshot. Keep the defensive
    /// checks here for independent callers and the runtime test boundary.
    pub fn from_config(config: &fl_contracts::generated::HealthConfig) -> Option<Self> {
        let degraded_after = u32::try_from(config.degraded_after.unwrap_or(3)).ok()?;
        let unavailable_after = u32::try_from(config.unavailable_after.unwrap_or(5)).ok()?;
        let first = u64::try_from(config.backoff_initial_sec.unwrap_or(5)).ok()?;
        let max = u64::try_from(config.backoff_max_sec.unwrap_or(300)).ok()?;
        let jitter_pct = u8::try_from(config.jitter_pct.unwrap_or(20)).ok()?;
        let timeout = u64::try_from(config.probe_timeout_ms.unwrap_or(2000)).ok()?;
        if !(1..=20).contains(&degraded_after)
            || !(degraded_after..=20).contains(&unavailable_after)
            || !(1..=60).contains(&first)
            || !(30..=3600).contains(&max)
            || first > max
            || jitter_pct > 50
            || !(250..=10_000).contains(&timeout)
        {
            return None;
        }
        Some(Self {
            degraded_after,
            unavailable_after,
            first_backoff: Duration::from_secs(first),
            max_backoff: Duration::from_secs(max),
            jitter_pct,
            probe_timeout: Duration::from_millis(timeout),
        })
    }

    pub(super) fn recovery_delay(self, attempt: usize, rng: &mut dyn Jitter) -> Duration {
        let base = BACKOFF.get(attempt).map_or(self.max_backoff, |seconds| {
            self.first_backoff.saturating_mul(*seconds as u32) / BACKOFF[0] as u32
        });
        self.jitter(base.min(self.max_backoff), rng)
    }

    pub(super) fn jitter(self, base: Duration, rng: &mut dyn Jitter) -> Duration {
        let span_ms = u64::try_from(base.as_millis() / 100 * u128::from(self.jitter_pct))
            .unwrap_or(u64::MAX / 2)
            .min(u64::MAX / 2);
        let sample = rng.sample_ms(span_ms * 2).min(span_ms * 2);
        base.saturating_sub(Duration::from_millis(span_ms))
            .saturating_add(Duration::from_millis(sample))
    }
}
