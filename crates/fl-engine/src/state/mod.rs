use crate::metrics::Metrics;
use fl_domain::{ids::EventId, time::MonoTime};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

pub const MAX_IDS: usize = 4096;
pub const TTL: Duration = Duration::from_secs(10);
pub const MAX_RUNS: usize = 1000;
pub const MAX_STEPS: usize = 32;

#[derive(Default, Debug, PartialEq, Eq)]
pub struct AppState {
    pub(crate) metrics: Metrics,
    by_id: BTreeMap<EventId, (MonoTime, u64)>,
    by_access: BTreeSet<(MonoTime, u64, EventId)>,
}

impl AppState {
    pub fn metrics(&self) -> Metrics {
        self.metrics
    }
    pub fn retained_ids(&self) -> usize {
        self.by_id.len()
    }
    pub(crate) fn expire(&mut self, now: MonoTime) {
        while let Some(&(time, _, id)) = self.by_access.first() {
            if now.0.saturating_sub(time.0) < TTL {
                break;
            }
            self.by_access.pop_first();
            self.by_id.remove(&id);
        }
    }

    // Refresh on duplicate receipt. The sequence breaks ties at the same clock tick.
    pub(crate) fn admit(&mut self, id: EventId, now: MonoTime, seq: u64) -> bool {
        self.expire(now);
        let previous = self.by_id.remove(&id);
        if let Some((time, order)) = previous {
            self.by_access.remove(&(time, order, id));
        } else if self.by_id.len() == MAX_IDS
            && let Some((_, _, old)) = self.by_access.pop_first()
        {
            self.by_id.remove(&old);
            self.metrics.id_evictions += 1;
        }
        self.by_id.insert(id, (now, seq));
        self.by_access.insert((now, seq, id));
        previous.is_none()
    }
}
