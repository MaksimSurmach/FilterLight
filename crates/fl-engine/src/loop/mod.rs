use crate::state::AppState;
use fl_domain::{ids::EventId, time::MonoTime};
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
    SequenceExhausted,
}

#[derive(Default, Debug, PartialEq, Eq)]
pub struct CoreLoop {
    state: AppState,
    next_cleanup: MonoTime,
}

impl CoreLoop {
    pub fn state(&self) -> &AppState {
        &self.state
    }
    pub fn next_deadline(&self) -> MonoTime {
        self.next_cleanup
    }
    pub fn step<D, C>(&mut self, now: MonoTime, message: Message<D, C>) -> Option<Effect<D, C>> {
        let Some(seq) = self.state.metrics.dequeued.checked_add(1) else {
            return Some(Effect::SequenceExhausted);
        };
        self.state.metrics.dequeued = seq;
        match message {
            Message::Source(fact) => {
                if self.state.admit(fact.id, now, seq) {
                    self.state.metrics.accepted += 1;
                    Some(Effect::Accepted { seq, fact })
                } else {
                    self.state.metrics.duplicates += 1;
                    None
                }
            }
            Message::Control(command) => Some(Effect::Control { seq, command }),
        }
    }
    pub fn advance(&mut self, now: MonoTime) {
        if now >= self.next_cleanup {
            self.state.expire(now);
            self.next_cleanup = now.after(Duration::from_secs(1));
        }
    }
}
