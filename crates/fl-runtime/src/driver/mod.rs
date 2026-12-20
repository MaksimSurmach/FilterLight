use crate::ingress::{Receiver, Refusal};
use fl_domain::time::Clock;
use fl_engine::core_loop::{CoreLoop, Effect};

pub const BATCH: usize = 64;

pub struct Driver<D, C> {
    core: CoreLoop,
    inbox: Receiver<D, C>,
}

impl<D, C> Driver<D, C> {
    pub fn new(core: CoreLoop, inbox: Receiver<D, C>) -> Self {
        Self { core, inbox }
    }
    pub fn core(&self) -> &CoreLoop {
        &self.core
    }

    pub async fn wait(&self, delay: std::time::Duration) {
        self.inbox.wait(delay).await;
    }

    /// Dispatch synchronously to a nonblocking sink, outside the queue lock.
    pub fn batch(
        &mut self,
        clock: &dyn Clock,
        mut emit: impl FnMut(Effect<D, C>),
    ) -> Result<usize, Refusal> {
        let mut processed = 0;
        for effect in self.core.advance(clock.now()) {
            emit(effect);
        }
        for _ in 0..BATCH {
            let Some(message) = self.inbox.pop()? else {
                break;
            };
            for effect in self.core.step(clock.now(), message) {
                emit(effect);
            }
            processed += 1;
        }
        for effect in self.core.advance(clock.now()) {
            emit(effect);
        }
        Ok(processed)
    }

    /// The supervisor owns the shutdown deadline and cancels this future on expiry.
    pub async fn run(
        &mut self,
        clock: &dyn Clock,
        mut emit: impl FnMut(Effect<D, C>),
    ) -> Result<(), Refusal> {
        loop {
            match self.batch(clock, &mut emit) {
                Err(Refusal::Stopping) => return Ok(()),
                Err(err) => return Err(err),
                Ok(0) => {
                    let delay = self.core.next_deadline().0.saturating_sub(clock.now().0);
                    self.inbox.wait(delay).await;
                }
                Ok(_) => tokio::task::yield_now().await,
            }
        }
    }
}
