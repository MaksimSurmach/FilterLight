use crate::metrics::Metrics;
use fl_domain::{
    ids::{EventId, RunId},
    time::MonoTime,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::Duration;

pub const MAX_IDS: usize = 4096;
pub const TTL: Duration = Duration::from_secs(10);
pub const MAX_RUNS: usize = 1000;
pub const MAX_STEPS: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecentRun {
    pub id: RunId,
    steps: Vec<&'static str>,
}

impl RecentRun {
    pub fn new(id: RunId) -> Self {
        Self {
            id,
            steps: Vec::new(),
        }
    }
    pub fn record(&mut self, code: &'static str) -> bool {
        if self.steps.len() == MAX_STEPS {
            return false;
        }
        self.steps.push(code);
        true
    }
    pub fn steps(&self) -> &[&'static str] {
        &self.steps
    }
}

#[derive(Default, Debug, PartialEq, Eq)]
pub struct AppState {
    pub(crate) metrics: Metrics,
    by_id: BTreeMap<EventId, (MonoTime, u64)>,
    by_access: BTreeSet<(MonoTime, u64, EventId)>,
    recent: VecDeque<RecentRun>,
}

impl AppState {
    pub fn metrics(&self) -> Metrics {
        self.metrics
    }
    pub fn retained_ids(&self) -> usize {
        self.by_id.len()
    }
    pub fn recent(&self) -> &VecDeque<RecentRun> {
        &self.recent
    }
    pub(crate) fn retain_run(&mut self, run: RecentRun) {
        if self.recent.len() == MAX_RUNS {
            self.recent.pop_front();
        }
        self.recent.push_back(run);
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
