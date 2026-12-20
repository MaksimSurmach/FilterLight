//! Isolated LAN compatibility experiment. No production registration.
#![forbid(unsafe_code)]

use std::{future::Future, time::Duration};
use tokio::time::{sleep, timeout};

pub mod lan;
pub mod plugin;
#[cfg(test)]
mod tests;

const IO: Duration = Duration::from_secs(2);
const PULSE: Duration = Duration::from_millis(300);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Fault {
    Unavailable,
    Identity,
    Unsupported,
    Cancelled,
    Unconfirmed,
    Restore,
}

#[derive(Clone, Eq, PartialEq)]
pub struct State {
    pub on: bool,
    pub mode: String,
    pub colour: String,
    pub brightness: Option<u16>,
    pub temperature: Option<u16>,
}

impl State {
    fn supported(&self) -> bool {
        let hsv = &self.colour;
        matches!(self.mode.as_str(), "white" | "colour")
            && hsv.len() == 12
            && hsv.bytes().all(|b| b.is_ascii_hexdigit())
            && [(0, 360), (4, 1000), (8, 1000)]
                .into_iter()
                .all(|(i, max)| u16::from_str_radix(&hsv[i..i + 4], 16).is_ok_and(|v| v <= max))
            && self.brightness.is_none_or(|b| (10..=1000).contains(&b))
            && self.temperature.is_none_or(|t| t <= 1000)
            && (self.mode != "white" || self.brightness.is_some())
    }
}

/// Each read must verify the configured identity on the same connection.
pub trait Transport: Send + 'static {
    fn read(&mut self) -> impl Future<Output = Result<State, Fault>> + Send;
    fn power(&mut self, on: bool) -> impl Future<Output = Result<(), Fault>> + Send;
}

pub struct Strip<T> {
    transport: T,
    retired: bool,
}

impl<T: Transport> Strip<T> {
    pub fn new(transport: T) -> Self {
        Self {
            transport,
            retired: false,
        }
    }

    async fn read(&mut self) -> Result<State, Fault> {
        let state = timeout(IO, self.transport.read())
            .await
            .map_err(|_| Fault::Unavailable)??;
        if !state.supported() {
            return Err(Fault::Unsupported);
        }
        Ok(state)
    }

    pub async fn inspect(&mut self) -> Result<(), Fault> {
        if self.retired {
            return Err(Fault::Unavailable);
        }
        self.read().await.map(|_| ())
    }

    async fn send(&mut self, on: bool) -> Result<(), Fault> {
        timeout(IO, self.transport.power(on))
            .await
            .map_err(|_| Fault::Unconfirmed)?
    }

    async fn confirm(&mut self, expected: &State) -> Result<(), Fault> {
        if self.read().await? != *expected {
            return Err(Fault::Unconfirmed);
        }
        Ok(())
    }

    async fn restore(&mut self, original: &State, pulse: &State) -> Result<(), Fault> {
        // Skip restoration if the read shows an external change. A later
        // change can still race the write. Interrupted queries invalidate LAN.
        let current = self.read().await?;
        if current == *original {
            return Ok(());
        }
        if current != *pulse {
            return Err(Fault::Restore);
        }
        self.send(original.on).await?;
        self.confirm(original).await
    }

    pub async fn flash(&mut self, cancel: impl Future<Output = ()> + Send) -> Result<(), Fault> {
        if self.retired {
            return Err(Fault::Unavailable);
        }
        tokio::pin!(cancel);
        let original = tokio::select! {
            biased;
            () = &mut cancel => return Err(Fault::Cancelled),
            state = self.read() => state?,
        };
        let pulse = State {
            on: !original.on,
            ..original.clone()
        };
        // If a caller drops this future mid-command, no next action may
        // mistakenly capture the temporary state as a new baseline.
        self.retired = true;
        // Cancellation can prevent a blocked enqueue. Once queued, drain the
        // bounded query before starting reconciliation on the same connection.
        let sent = tokio::select! {
            biased;
            () = &mut cancel => Err(Fault::Cancelled),
            result = self.send(pulse.on) => result,
        };
        let result = match sent {
            Err(Fault::Cancelled) => Err(Fault::Cancelled),
            Ok(()) if self.confirm(&pulse).await.is_ok() => tokio::select! {
                biased;
                () = &mut cancel => Err(Fault::Cancelled),
                () = sleep(PULSE) => Ok(()),
            },
            _ => Err(Fault::Unconfirmed),
        };
        self.restore(&original, &pulse)
            .await
            .map_err(|_| Fault::Restore)?;
        self.retired = result.is_err() && result != Err(Fault::Cancelled);
        // Check for cancellation during cleanup without interrupting restoration
        // or polling an already completed cancellation future.
        tokio::select! {
            biased;
            () = &mut cancel, if result.is_ok() => Err(Fault::Cancelled),
            outcome = std::future::ready(result) => outcome,
        }
    }
}
