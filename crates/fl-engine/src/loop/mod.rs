use crate::{
    state::{AppState, RecentRun},
    timers::TimerQueue,
};
use fl_domain::{
    ids::{EventId, OperationId},
    time::MonoTime,
};
use std::time::Duration;

#[derive(Debug, PartialEq, Eq)]
pub struct SourceFact<D> {
    pub id: EventId,
    pub received: MonoTime,
    pub data: D,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Message<D, C> {
    Source(SourceFact<D>),
    Control(C),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Effect<D, C> {
    Accepted { seq: u64, fact: SourceFact<D> },
    Control { seq: u64, command: C },
    Timer(OperationId),
    SequenceExhausted,
}

#[derive(Default, Debug, PartialEq, Eq)]
pub struct CoreLoop {
    state: AppState,
    timers: TimerQueue,
    next_cleanup: MonoTime,
}

impl CoreLoop {
    pub fn state(&self) -> &AppState {
        &self.state
    }
    pub fn retain_run(&mut self, run: RecentRun) {
        self.state.retain_run(run);
    }
    pub fn timers(&mut self) -> &mut TimerQueue {
        &mut self.timers
    }
    pub fn next_deadline(&self) -> MonoTime {
        self.timers
            .next_deadline()
            .map_or(self.next_cleanup, |d| d.min(self.next_cleanup))
    }
    pub fn step<D, C>(&mut self, now: MonoTime, message: Message<D, C>) -> Vec<Effect<D, C>> {
        let Some(seq) = self.state.metrics.dequeued.checked_add(1) else {
            return vec![Effect::SequenceExhausted];
        };
        self.state.metrics.dequeued = seq;
        match message {
            Message::Source(fact) => {
                if self.state.admit(fact.id, now, seq) {
                    self.state.metrics.accepted += 1;
                    vec![Effect::Accepted { seq, fact }]
                } else {
                    self.state.metrics.duplicates += 1;
                    vec![]
                }
            }
            Message::Control(command) => vec![Effect::Control { seq, command }],
        }
    }
    pub fn advance<D, C>(&mut self, now: MonoTime) -> Vec<Effect<D, C>> {
        if now >= self.next_cleanup {
            self.state.expire(now);
            self.next_cleanup = now.after(Duration::from_secs(1));
        }
        let mut due = Vec::new();
        while let Some(id) = self.timers.pop_due(now) {
            self.state.metrics.expired_timers = self.state.metrics.expired_timers.saturating_add(1);
            due.push(Effect::Timer(id));
        }
        due
    }
}
