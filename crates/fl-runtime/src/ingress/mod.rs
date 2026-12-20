use fl_domain::{
    diagnostics::{ProblemCode, Severity},
    time::MonoTime,
};
use fl_engine::{
    core_loop::{Message, SourceFact},
    metrics::{OVERFLOW, SATURATION},
};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};
use tokio::sync::Notify;

pub const DATA: usize = 1024;
pub const CONTROL: usize = 32 + 32 + 32 + 32;
pub const MAX_BYTES: usize = 64 * 1024;
pub const SATURATION_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Busy,
    Stopping,
    TooLarge,
    Faulted,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Push {
    Accepted,
    EvictedOldest,
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct QueueStats {
    pub data: usize,
    pub control: usize,
    pub reserved: usize,
    pub peak_data: usize,
    pub peak_control_use: usize,
    pub evictions: u64,
    pub refused: u64,
    pub saturated_since: Option<MonoTime>,
    pub stopping: bool,
    pub receiver_closed: bool,
}

impl QueueStats {
    pub fn warnings_since(&self, previous: Self, now: MonoTime) -> Vec<(ProblemCode, Severity)> {
        let mut issues = Vec::new();
        if self.evictions > previous.evictions {
            issues.push(OVERFLOW);
        }
        if self
            .saturated_since
            .is_some_and(|start| now.0.saturating_sub(start.0) >= SATURATION_INTERVAL)
        {
            issues.push(SATURATION);
        }
        issues
    }
}

struct Queues<D, C> {
    data: VecDeque<SourceFact<D>>,
    control: VecDeque<C>,
    stats: QueueStats,
}
struct Shared<D, C> {
    queues: Mutex<Queues<D, C>>,
    wake: Notify,
}
impl<D, C> Shared<D, C> {
    fn lock(&self) -> Result<MutexGuard<'_, Queues<D, C>>, Refusal> {
        self.queues.lock().map_err(|_| Refusal::Faulted)
    }
}

pub struct Ingress<D, C>(Arc<Shared<D, C>>);
pub struct Receiver<D, C>(Arc<Shared<D, C>>);
pub struct ControlPermit<D, C>(Option<Arc<Shared<D, C>>>);

impl<D, C> Clone for Ingress<D, C> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

pub fn channel<D, C>() -> (Ingress<D, C>, Receiver<D, C>) {
    let inner = Arc::new(Shared {
        queues: Mutex::new(Queues {
            data: VecDeque::with_capacity(DATA),
            control: VecDeque::with_capacity(CONTROL),
            stats: QueueStats::default(),
        }),
        wake: Notify::new(),
    });
    (Ingress(inner.clone()), Receiver(inner))
}

impl<D, C> Ingress<D, C> {
    pub fn stats(&self) -> Result<QueueStats, Refusal> {
        Ok(self.0.lock()?.stats)
    }
    /// The transport supplies the validated input's byte count before decoding.
    pub fn try_push_data(&self, fact: SourceFact<D>, bytes: usize) -> Result<Push, Refusal> {
        if bytes > MAX_BYTES {
            return Err(Refusal::TooLarge);
        }
        let mut q = self.0.lock()?;
        if q.stats.stopping {
            return Err(Refusal::Stopping);
        }
        let evicted = if q.data.len() == DATA {
            q.stats.evictions = q.stats.evictions.saturating_add(1);
            q.data.pop_front()
        } else {
            None
        };
        q.data.push_back(fact);
        q.stats.data = q.data.len();
        q.stats.peak_data = q.stats.peak_data.max(q.stats.data);
        drop(q);
        self.0.wake.notify_one();
        Ok(if evicted.is_some() {
            Push::EvictedOldest
        } else {
            Push::Accepted
        })
    }
    pub fn reserve_control(&self, now: MonoTime) -> Result<ControlPermit<D, C>, Refusal> {
        let mut q = self.0.lock()?;
        if q.stats.stopping {
            return Err(Refusal::Stopping);
        }
        if q.stats.control + q.stats.reserved == CONTROL {
            q.stats.refused = q.stats.refused.saturating_add(1);
            q.stats.saturated_since.get_or_insert(now);
            return Err(Refusal::Busy);
        }
        q.stats.reserved += 1;
        q.stats.peak_control_use = q
            .stats
            .peak_control_use
            .max(q.stats.control + q.stats.reserved);
        Ok(ControlPermit(Some(self.0.clone())))
    }
    pub fn begin_shutdown(&self) -> Result<(), Refusal> {
        self.0.lock()?.stats.stopping = true;
        self.0.wake.notify_one();
        Ok(())
    }
}

impl<D, C> ControlPermit<D, C> {
    /// Previously admitted operations may return a completion during shutdown.
    pub fn complete(mut self, value: C) -> Result<(), Refusal> {
        let shared = self.0.take().ok_or(Refusal::Faulted)?;
        let mut q = shared.lock()?;
        q.stats.reserved -= 1;
        if q.stats.receiver_closed {
            return Err(Refusal::Stopping);
        }
        q.control.push_back(value);
        q.stats.control += 1;
        drop(q);
        shared.wake.notify_one();
        Ok(())
    }
}
impl<D, C> Drop for ControlPermit<D, C> {
    fn drop(&mut self) {
        if let Some(shared) = self.0.take() {
            if let Ok(mut q) = shared.lock() {
                q.stats.reserved -= 1;
                q.stats.saturated_since = None;
            }
            // Poison is permanent and surfaced on the receiver's next poll.
            shared.wake.notify_one();
        }
    }
}

impl<D, C> Receiver<D, C> {
    pub(crate) fn pop(&mut self) -> Result<Option<Message<D, C>>, Refusal> {
        let mut q = self.0.lock()?;
        if let Some(value) = q.control.pop_front() {
            q.stats.control -= 1;
            q.stats.saturated_since = None;
            return Ok(Some(Message::Control(value)));
        }
        if q.stats.stopping {
            if q.stats.reserved == 0 {
                return Err(Refusal::Stopping);
            }
            return Ok(None);
        }
        let fact = q.data.pop_front();
        q.stats.data = q.data.len();
        Ok(fact.map(Message::Source))
    }
    pub(crate) async fn wait(&self, delay: Duration) {
        // A timeout and a notification both require a fresh poll of timers and queues.
        let _wake_reason = tokio::time::timeout(delay, self.0.wake.notified()).await;
    }
}
impl<D, C> Drop for Receiver<D, C> {
    fn drop(&mut self) {
        if let Ok(mut q) = self.0.lock() {
            q.stats.stopping = true;
            q.stats.receiver_closed = true;
        }
    }
}
