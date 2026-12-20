use fl_domain::{ids::OperationId, time::MonoTime};
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_TIMERS: usize = 4096;

#[derive(Debug, PartialEq, Eq)]
pub struct TimerCapacity;

#[derive(Default, Debug, PartialEq, Eq)]
pub struct TimerQueue {
    scheduled: BTreeSet<(MonoTime, OperationId)>,
    deadlines: BTreeMap<OperationId, MonoTime>,
}

impl TimerQueue {
    pub fn schedule(&mut self, id: OperationId, at: MonoTime) -> Result<(), TimerCapacity> {
        if !self.cancel(id) && self.deadlines.len() == MAX_TIMERS {
            return Err(TimerCapacity);
        }
        self.deadlines.insert(id, at);
        self.scheduled.insert((at, id));
        Ok(())
    }
    pub fn cancel(&mut self, id: OperationId) -> bool {
        self.deadlines
            .remove(&id)
            .is_some_and(|at| self.scheduled.remove(&(at, id)))
    }
    pub fn next_deadline(&self) -> Option<MonoTime> {
        self.scheduled.first().map(|(at, _)| *at)
    }
    pub(crate) fn pop_due(&mut self, now: MonoTime) -> Option<OperationId> {
        let &(at, id) = self.scheduled.first()?;
        if at > now {
            return None;
        }
        self.cancel(id);
        Some(id)
    }
}
