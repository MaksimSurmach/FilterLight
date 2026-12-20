use super::DispatchError;
use crate::ingress::{Ingress, Refusal};
use fl_domain::{
    action::{Cancellation, ExecutionCompletion, PluginFault, PluginFuture},
    time::{Clock, MonoTime},
};
use fl_engine::targets::{PLUGIN_PANICKED, TARGET_TIMEOUT};
use std::{future::Future, sync::Arc};
use tokio::{runtime::Handle, task::AbortHandle, time::Instant};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Default)]
pub(super) struct CancellationSignal(CancellationToken);

impl CancellationSignal {
    pub fn cancel(&self) {
        self.0.cancel();
    }
}

impl Cancellation for CancellationSignal {
    fn is_cancelled(&self) -> bool {
        self.0.is_cancelled()
    }

    fn cancelled(&self) -> PluginFuture<()> {
        Box::pin(self.0.clone().cancelled_owned())
    }
}

pub(super) enum WorkOutcome {
    Lifecycle(Result<(), PluginFault>),
    Execute {
        completion: ExecutionCompletion,
        captured: bool,
    },
}

pub(super) enum WorkProgress {
    Deadline,
    Finished(Result<WorkOutcome, PluginFault>),
}

/// Opaque completion. It must return to the runtime that submitted this job.
pub struct WorkerReport {
    pub(super) ticket: u64,
    pub(super) progress: WorkProgress,
}

pub(super) struct Worker<D, C> {
    pub supervisor: Handle,
    pub executor: Handle,
    pub inbox: Ingress<D, C>,
    pub envelope: fn(WorkerReport) -> C,
    pub clock: Arc<dyn Clock>,
}

impl<D: Send + 'static, C: Send + 'static> Worker<D, C> {
    pub fn start<F>(
        &self,
        ticket: u64,
        deadline: MonoTime,
        may_abort: bool,
        task: F,
    ) -> Result<AbortHandle, DispatchError>
    where
        F: Future<Output = WorkOutcome> + Send + 'static,
    {
        let now = self.clock.now();
        let limit = Instant::now()
            .checked_add(deadline.0.saturating_sub(now.0))
            .ok_or(DispatchError::BindingMismatch)?;
        let expired = self.inbox.reserve_control(now).map_err(queue_error)?;
        let finished = self.inbox.reserve_control(now).map_err(queue_error)?;
        let envelope = self.envelope;
        // Tokio joins both panics during method invocation and panics while
        // polling the returned future. The report never carries the payload.
        let mut task = self.executor.spawn(task);
        let abort = task.abort_handle();
        self.supervisor.spawn(async move {
            let result = match tokio::time::timeout_at(limit, &mut task).await {
                Ok(result) => {
                    drop(expired);
                    result
                }
                Err(_) => {
                    let _dispatched = expired.complete(envelope(WorkerReport {
                        ticket,
                        progress: WorkProgress::Deadline,
                    }));
                    // For read-only probes and incomplete setup, aborting the
                    // local future can start cleanup. Still wait for the join.
                    if may_abort {
                        task.abort();
                    }
                    // A deadline alone never proves that an executor stopped.
                    task.await
                }
            };
            let _dispatched = finished.complete(envelope(WorkerReport {
                ticket,
                progress: WorkProgress::Finished(result.map_err(|error| {
                    if error.is_panic() {
                        PLUGIN_PANICKED
                    } else {
                        TARGET_TIMEOUT
                    }
                })),
            }));
        });
        Ok(abort)
    }
}

fn queue_error(error: Refusal) -> DispatchError {
    match error {
        Refusal::Busy => DispatchError::Busy,
        Refusal::Stopping => DispatchError::Stopping,
        Refusal::Faulted | Refusal::TooLarge => DispatchError::Unavailable,
    }
}
