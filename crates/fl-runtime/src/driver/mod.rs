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
        self.core.advance(clock.now());
        for _ in 0..BATCH {
            let Some(message) = self.inbox.pop()? else {
                break;
            };
            if let Some(effect) = self.core.step(clock.now(), message) {
                emit(effect);
            }
            processed += 1;
        }
        self.core.advance(clock.now());
        Ok(processed)
    }
}
