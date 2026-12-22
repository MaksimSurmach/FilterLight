//! Actor-owned Q3 fanout. Slow subscribers cannot backpressure the application.
use crate::authorization::Caller;
use crate::controller::RpcFault;
use fl_contracts::generated::LaggedParams;
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

pub const MAX_SUBSCRIBERS: usize = 8;
pub const CAPACITY: usize = 256;

#[derive(Default)]
pub(crate) struct Subscriptions {
    subscribers: BTreeMap<Caller, Subscriber>,
}

struct Subscriber {
    revision: u64,
    queue: VecDeque<Arc<Value>>,
    lag: Option<Lag>,
}

struct Lag {
    missed: i64,
    notified: bool,
}

impl Subscriptions {
    pub fn is_empty(&self) -> bool {
        self.subscribers.is_empty()
    }

    pub fn subscribe(&mut self, caller: Caller, revision: u64) -> Result<(), RpcFault> {
        if self.subscribers.contains_key(&caller) {
            return self.resynchronize(caller, revision);
        }
        if self.subscribers.len() >= MAX_SUBSCRIBERS {
            return Err(RpcFault::Busy);
        }
        self.subscribers.insert(
            caller,
            Subscriber {
                revision,
                queue: VecDeque::new(),
                lag: None,
            },
        );
        Ok(())
    }

    pub fn unsubscribe(&mut self, caller: Caller) {
        self.subscribers.remove(&caller);
    }

    pub fn resynchronize(&mut self, caller: Caller, revision: u64) -> Result<(), RpcFault> {
        if let Some(subscriber) = self.subscribers.get_mut(&caller) {
            if revision < subscriber.revision {
                return Err(RpcFault::Internal);
            }
            subscriber.revision = revision;
            subscriber.queue.clear();
            subscriber.lag = None;
        }
        Ok(())
    }

    pub fn publish(&mut self, from: u64, to: u64, notification: Value) {
        self.publish_optional(from, to, Some(Arc::new(notification)));
    }

    pub fn missed_delta(&mut self, from: u64, to: u64) {
        self.publish_optional(from, to, None);
    }

    fn publish_optional(&mut self, from: u64, to: u64, notification: Option<Arc<Value>>) {
        for subscriber in self.subscribers.values_mut() {
            if to <= subscriber.revision {
                continue;
            }
            if let Some(lag) = &mut subscriber.lag {
                lag.missed = lag.missed.saturating_add(1);
            } else if let Some(notification) = &notification
                && from == subscriber.revision
                && subscriber.queue.len() < CAPACITY
            {
                subscriber.queue.push_back(notification.clone());
            } else {
                let missed = i64::try_from(subscriber.queue.len() + 1).unwrap_or(i64::MAX);
                subscriber.queue.clear();
                subscriber.lag = Some(Lag {
                    missed,
                    notified: false,
                });
            }
            subscriber.revision = to;
        }
    }

    /// The caller can pull only its own stream. Once lagged, a complete
    /// authoritative snapshot is required before any more deltas are emitted.
    pub fn next(&mut self, caller: Caller) -> Option<Value> {
        let subscriber = self.subscribers.get_mut(&caller)?;
        if let Some(lag) = &mut subscriber.lag {
            if lag.notified {
                return None;
            }
            lag.notified = true;
            return Some(json!({
                "jsonrpc": "2.0",
                "method": "lagged",
                "params": LaggedParams { missed: lag.missed },
            }));
        }
        subscriber.queue.pop_front().map(Arc::unwrap_or_clone)
    }
}
