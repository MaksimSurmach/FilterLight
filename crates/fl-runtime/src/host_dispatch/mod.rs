//! Q4 has a dedicated consumer. The queue lock never spans a host callback.
use std::{
    collections::VecDeque,
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

const ORDINARY: usize = 256;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Response,
    Command,
    Notify,
    Tray,
    Storage,
    Critical,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DispatchError {
    Busy,
    Closed,
    Faulted,
}

#[derive(Default)]
struct State {
    queue: VecDeque<(Kind, Vec<u8>)>,
    reserved: usize,
    closed: bool,
    started: Option<Instant>,
    failures: u64,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    wake: Condvar,
}
#[derive(Clone, Default)]
pub struct Outbox(Arc<Shared>);
pub struct ReplyPermit(Option<Outbox>);

impl Outbox {
    pub fn reserve(&self) -> Result<ReplyPermit, DispatchError> {
        let mut state = self.0.state.lock().map_err(|_| DispatchError::Faulted)?;
        state.admit(Kind::Response)?;
        state.reserved += 1;
        Ok(ReplyPermit(Some(self.clone())))
    }
    pub fn send(&self, kind: Kind, packet: Vec<u8>) -> Result<(), DispatchError> {
        let mut state = self.0.state.lock().map_err(|_| DispatchError::Faulted)?;
        if state.closed {
            return Err(DispatchError::Closed);
        }
        if matches!(kind, Kind::Notify | Kind::Tray)
            && let Some((_, old)) = state.queue.iter_mut().find(|(k, _)| *k == kind)
        {
            *old = packet;
            return Ok(());
        }
        state.admit(kind)?;
        state.queue.push_back((kind, packet));
        self.0.wake.notify_one();
        Ok(())
    }
    pub fn close(&self) -> Result<(), DispatchError> {
        self.0
            .state
            .lock()
            .map_err(|_| DispatchError::Faulted)?
            .closed = true;
        self.0.wake.notify_one();
        Ok(())
    }
    pub fn health(&self) -> Result<(u64, Option<Duration>), DispatchError> {
        let state = self.0.state.lock().map_err(|_| DispatchError::Faulted)?;
        Ok((state.failures, state.started.map(|t| t.elapsed())))
    }
    pub fn dispatch(
        &self,
        mut callback: impl FnMut(Kind, Vec<u8>) -> bool,
    ) -> Result<(), DispatchError> {
        let mut state = self.0.state.lock().map_err(|_| DispatchError::Faulted)?;
        loop {
            if let Some((kind, packet)) = state.queue.pop_front() {
                state.started = Some(Instant::now());
                drop(state);
                let delivered = callback(kind, packet);
                state = self.0.state.lock().map_err(|_| DispatchError::Faulted)?;
                state.started = None;
                if !delivered {
                    state.failures = state.failures.saturating_add(1);
                }
            } else if state.closed {
                return Ok(());
            } else {
                state = self
                    .0
                    .wake
                    .wait(state)
                    .map_err(|_| DispatchError::Faulted)?;
            }
        }
    }
}

impl State {
    fn admit(&self, kind: Kind) -> Result<(), DispatchError> {
        if self.closed {
            return Err(DispatchError::Closed);
        }
        let full = match kind {
            Kind::Storage | Kind::Critical => self.queue.iter().any(|(k, _)| *k == kind),
            _ => {
                self.reserved
                    + self
                        .queue
                        .iter()
                        .filter(|(k, _)| !matches!(k, Kind::Storage | Kind::Critical))
                        .count()
                    >= ORDINARY
            }
        };
        if full {
            Err(DispatchError::Busy)
        } else {
            Ok(())
        }
    }
}
impl ReplyPermit {
    pub fn send(mut self, packet: Vec<u8>) -> Result<(), DispatchError> {
        let out = self.0.take().ok_or(DispatchError::Faulted)?;
        let mut state = out.0.state.lock().map_err(|_| DispatchError::Faulted)?;
        state.reserved -= 1;
        if state.closed {
            return Err(DispatchError::Closed);
        }
        state.queue.push_back((Kind::Response, packet));
        out.0.wake.notify_one();
        Ok(())
    }
}
impl Drop for ReplyPermit {
    fn drop(&mut self) {
        if let Some(out) = self.0.take()
            && let Ok(mut state) = out.0.state.lock()
        {
            state.reserved -= 1;
        }
        // Poison persists and fails all further dispatch operations.
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn q4_preserves_storage_commit() {
        let q = Outbox::default();
        for n in 0..1000u32 {
            q.send(Kind::Tray, n.to_le_bytes().to_vec()).unwrap();
        }
        let permit = q.reserve().unwrap();
        for _ in 2..ORDINARY {
            q.send(Kind::Response, vec![]).unwrap();
        }
        assert!(matches!(q.reserve(), Err(DispatchError::Busy)));
        q.send(Kind::Storage, vec![42]).unwrap();
        q.send(Kind::Critical, vec![12]).unwrap();
        assert_eq!(q.send(Kind::Storage, vec![]), Err(DispatchError::Busy));
        permit.send(vec![11]).unwrap();
        q.close().unwrap();
        let mut packets = vec![];
        q.dispatch(|k, v| {
            packets.push((k, v));
            k != Kind::Critical
        })
        .unwrap();
        assert_eq!(packets.len(), ORDINARY + 2);
        assert_eq!(packets[0].1, 999u32.to_le_bytes());
        assert_eq!(packets[ORDINARY - 1], (Kind::Storage, vec![42]));
        assert_eq!(q.health().unwrap(), (1, None));
    }
}
