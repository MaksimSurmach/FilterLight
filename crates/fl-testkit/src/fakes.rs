use crate::SequentialIds;
use fl_domain::{
    action::*,
    host::{HostPort, HostRequest, SubmitFault},
    ids::*,
};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

#[derive(Default, Clone)]
pub struct FakeCancellation(CancellationToken);

impl FakeCancellation {
    pub fn cancel(&self) {
        self.0.cancel();
    }
}

impl Cancellation for FakeCancellation {
    fn is_cancelled(&self) -> bool {
        self.0.is_cancelled()
    }
    fn cancelled(&self) -> PluginFuture<()> {
        Box::pin(self.0.clone().cancelled_owned())
    }
}

pub struct RecordingHost {
    capacity: usize,
    pending: Mutex<(SequentialIds, Vec<(OperationId, HostRequest)>)>,
}

impl RecordingHost {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            pending: Mutex::new((SequentialIds::new(1), Vec::new())),
        }
    }

    pub fn drain(&self) -> Result<Vec<(OperationId, HostRequest)>, SubmitFault> {
        let mut pending = self.pending.lock().map_err(|_| SubmitFault::Unavailable)?;
        Ok(std::mem::take(&mut pending.1))
    }
}

impl HostPort for RecordingHost {
    fn submit(&self, request: HostRequest) -> Result<OperationId, SubmitFault> {
        let mut pending = self.pending.try_lock().map_err(|err| match err {
            std::sync::TryLockError::WouldBlock => SubmitFault::Busy,
            std::sync::TryLockError::Poisoned(_) => SubmitFault::Unavailable,
        })?;
        if pending.1.len() >= self.capacity {
            return Err(SubmitFault::Busy);
        }
        let id = OperationId(pending.0.next_id().ok_or(SubmitFault::Stopping)?);
        pending.1.push((id, request));
        Ok(id)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExecutionPlan {
    Finish {
        outcome: ExecutionOutcome,
        delivery: Delivery,
    },
    WaitForCancellation {
        delivery: Delivery,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Call {
    Validate,
    Setup(TargetHandle),
    Execute(ExecutionId),
    Complete(ExecutionCompletion),
    Probe(TargetHandle),
    Restore(TargetHandle),
    Teardown(TargetHandle),
}

#[derive(Clone)]
pub struct RecordingPlugin {
    manifest: PluginManifest,
    plan: ExecutionPlan,
    calls: Arc<Mutex<Vec<Call>>>,
}

impl RecordingPlugin {
    pub fn new(manifest: PluginManifest, plan: ExecutionPlan) -> Self {
        Self {
            manifest,
            plan,
            calls: Arc::default(),
        }
    }

    pub fn calls(&self) -> Vec<Call> {
        self.calls.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn record(&self, call: Call) {
        // Test observations contain IDs and typed outcomes only, never raw request data.
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(call);
    }
}

impl ActionPlugin for RecordingPlugin {
    fn manifest(&self) -> PluginManifest {
        self.manifest.clone()
    }

    fn validate(&self, _ctx: ValidateContext) -> PluginFuture<Validation> {
        self.record(Call::Validate);
        Box::pin(async { Ok(()) })
    }

    fn setup(&self, ctx: SetupContext) -> PluginFuture<Result<TargetHandle, PluginFault>> {
        self.record(Call::Setup(ctx.target.clone()));
        Box::pin(async move { Ok(ctx.target) })
    }

    fn execute(&self, request: Execution) -> PluginFuture<ExecutionCompletion> {
        let recorder = self.clone();
        Box::pin(async move {
            recorder.record(Call::Execute(request.id));
            let execution_id = request.id;
            let generation = request.intent.target.generation;
            let cancelled = |delivery| ExecutionCompletion::Cancelled {
                execution_id,
                generation,
                delivery,
            };
            let result = if request.cancellation.is_cancelled() {
                cancelled(Delivery::NotSent)
            } else {
                match recorder.plan {
                    ExecutionPlan::Finish { outcome, delivery } => {
                        ExecutionCompletion::Finished(ActionResult {
                            execution_id,
                            generation,
                            outcome,
                            delivery,
                            latency: Duration::ZERO,
                        })
                    }
                    ExecutionPlan::WaitForCancellation { delivery } => {
                        request.cancellation.cancelled().await;
                        cancelled(delivery)
                    }
                }
            };
            recorder.record(Call::Complete(result.clone()));
            result
        })
    }

    fn probe(&self, request: Probe) -> PluginFuture<ProbeResult> {
        self.record(Call::Probe(request.target));
        Box::pin(async { Ok(()) })
    }

    fn restore(&self, request: RestoreRequest) -> PluginFuture<Result<(), PluginFault>> {
        self.record(Call::Restore(request.target));
        Box::pin(async { Ok(()) })
    }

    fn teardown(&self, target: TargetHandle) -> PluginFuture<Result<(), PluginFault>> {
        self.record(Call::Teardown(target));
        Box::pin(async { Ok(()) })
    }
}
