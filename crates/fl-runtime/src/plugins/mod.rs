mod lifecycle;
mod operations;
mod registry;
mod worker;

pub use registry::{PluginRegistry, RegistrationError};
pub use worker::WorkerReport;

use crate::ingress::Ingress;
use fl_domain::{
    action::{
        ExecutionCompletion, ExecutionKind, Intent, PluginFault, TargetHandle, ValidateContext,
    },
    host::SecretPort,
    ids::{OperationId, PluginId, ResourceKey, TargetId},
    time::{Clock, MonoTime},
};
use fl_engine::{
    arbiter::{ExecutionEffect, ExecutionKey, ExecutorWork, RestoreKey, SnapshotUse},
    targets::LifecycleResult,
};
use registry::Registration;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::Arc,
    time::Duration,
};
use tokio::{runtime::Handle, task::AbortHandle};
use worker::{CancellationSignal, Worker};

const MAX_TARGETS: usize = 128;
const MAX_IN_FLIGHT: usize = 32;
const MAX_INSTANT_PARALLELISM: usize = 8;
const SHUTDOWN_GRACE: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IoTimeout(Duration);

impl IoTimeout {
    pub fn from_millis(milliseconds: u64) -> Option<Self> {
        (250..=30_000)
            .contains(&milliseconds)
            .then_some(Self(Duration::from_millis(milliseconds)))
    }

    pub fn duration(self) -> Duration {
        self.0
    }
}

impl Default for IoTimeout {
    fn default() -> Self {
        Self(Duration::from_secs(3))
    }
}

/// Resources come from validated target bindings. All aliases that identify
/// the same physical device must supply the same ResourceKey.
pub struct SetupRequest {
    pub target: TargetHandle,
    pub plugin: PluginId,
    pub settings: ValidateContext,
    pub resources: BTreeSet<ResourceKey>,
    pub timeout: IoTimeout,
}

pub enum WorkerCommand {
    Setup(SetupRequest),
    Probe {
        target: TargetHandle,
        id: OperationId,
    },
    Teardown(TargetHandle),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DispatchError {
    Busy,
    Stopping,
    Unavailable,
    UnknownPlugin,
    Obsolete,
    BindingMismatch,
}

#[derive(Debug)]
pub enum RuntimeEvent {
    Lifecycle {
        target: TargetHandle,
        result: LifecycleResult,
    },
    Probe {
        target: TargetHandle,
        id: OperationId,
        result: Result<(), PluginFault>,
    },
    ProbeInterrupted {
        target: TargetHandle,
        id: OperationId,
    },
    Completion {
        resource: ResourceKey,
        completion: ExecutionCompletion,
    },
    Restored {
        resource: ResourceKey,
        restore: RestoreKey,
        result: Result<(), PluginFault>,
    },
    /// Awake the actor's arbiter timer. No terminal delivery is manufactured
    /// while the underlying operation still owns the resource.
    Deadline,
    ExecutorStopped {
        resource: ResourceKey,
        operation: ExecutorWork,
    },
    Panicked {
        plugin: PluginId,
        target: TargetHandle,
    },
}

pub enum EffectDispatch {
    Applied(Vec<RuntimeEvent>),
    Forward(ExecutionEffect),
}

#[derive(Debug, Eq, PartialEq)]
pub enum ShutdownProgress {
    Cancelling,
    TearingDown,
    Complete,
    Retained(Vec<TargetHandle>),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Phase {
    Pending,
    Starting,
    Ready,
    Draining,
    TearingDown,
    Retained,
}

struct Plan {
    request: Arc<SetupRequest>,
    registration: Registration,
}

struct Target {
    plan: Plan,
    phase: Phase,
    replacement: Option<Plan>,
}

struct Job {
    target: TargetHandle,
    job: JobKind,
    deadline_elapsed: bool,
    abort: AbortHandle,
    probe_interrupted: bool,
}

struct DeferredAction {
    execution: ExecutionKey,
    intent: Intent,
    deadline: MonoTime,
    snapshot: SnapshotUse,
}

enum JobKind {
    Setup,
    Probe(OperationId),
    Action {
        resource: ResourceKey,
        key: ExecutionKey,
        kind: ExecutionKind,
        cancellation: Option<CancellationSignal>,
        capture: bool,
    },
    Restore {
        resource: ResourceKey,
        key: RestoreKey,
    },
    Teardown,
}

impl JobKind {
    fn resource(&self) -> Option<&ResourceKey> {
        match self {
            Self::Action { resource, .. } | Self::Restore { resource, .. } => Some(resource),
            Self::Setup | Self::Probe(_) | Self::Teardown => None,
        }
    }

    fn executor_work(&self) -> Option<ExecutorWork> {
        match self {
            Self::Action { key, .. } => Some(ExecutorWork::Action(*key)),
            Self::Restore { key, .. } => Some(ExecutorWork::Restore(*key)),
            _ => None,
        }
    }

    fn cancel(&self) {
        if let Self::Action {
            cancellation: Some(signal),
            ..
        } = self
        {
            signal.cancel();
        }
    }
}

struct Quarantine {
    owner: TargetHandle,
    operation: ExecutorWork,
}

struct Shutdown {
    cancel_until: MonoTime,
    teardown_until: MonoTime,
}

/// Single-owner dispatcher. The composition supplies a plugin-only executor
/// and a supervisor that can run even if a plugin blocks while being polled.
/// No plugin method, future, or secret-port call runs on the actor.
pub struct PluginRuntime<D, C> {
    worker: Worker<D, C>,
    registry: PluginRegistry,
    secrets: Option<Arc<dyn SecretPort>>,
    targets: BTreeMap<TargetId, Target>,
    jobs: BTreeMap<u64, Job>,
    deferred: VecDeque<DeferredAction>,
    quarantine: BTreeMap<ResourceKey, Quarantine>,
    last_exit: Option<(ResourceKey, ExecutorWork, TargetHandle)>,
    snapshots: BTreeMap<ResourceKey, (TargetHandle, ExecutionKey)>,
    next_ticket: u64,
    shutdown: Option<Shutdown>,
}

impl<D: Send + 'static, C: Send + 'static> PluginRuntime<D, C> {
    pub fn new(
        supervisor: Handle,
        executor: Handle,
        ingress: Ingress<D, C>,
        envelope: fn(WorkerReport) -> C,
        clock: Arc<dyn Clock>,
        registry: PluginRegistry,
        secrets: Option<Arc<dyn SecretPort>>,
    ) -> Self {
        Self {
            worker: Worker {
                supervisor,
                executor,
                inbox: ingress,
                envelope,
                clock,
            },
            registry,
            secrets,
            targets: BTreeMap::new(),
            jobs: BTreeMap::new(),
            deferred: VecDeque::new(),
            quarantine: BTreeMap::new(),
            last_exit: None,
            snapshots: BTreeMap::new(),
            next_ticket: 0,
            shutdown: None,
        }
    }

    pub fn submit(&mut self, command: WorkerCommand) -> Result<Vec<RuntimeEvent>, DispatchError> {
        if self.shutdown.is_some() {
            return Err(DispatchError::Stopping);
        }
        let mut events = match command {
            WorkerCommand::Setup(request) => self.configure(request)?,
            WorkerCommand::Probe { target, id } => {
                self.probe(target, id, None)?;
                Vec::new()
            }
            WorkerCommand::Teardown(target) => self.remove_target(&target).into_iter().collect(),
        };
        self.advance_deferred(&mut events);
        self.drive();
        Ok(events)
    }

    pub fn begin_shutdown(&mut self) -> Vec<RuntimeEvent> {
        if self.shutdown.is_some() {
            return Vec::new();
        }
        let now = self.worker.clock.now();
        let cancel_until = now.after(SHUTDOWN_GRACE);
        let longest_timeout = self
            .targets
            .values()
            .map(|target| target.plan.request.timeout.duration())
            .max()
            .unwrap_or_default();
        self.shutdown = Some(Shutdown {
            cancel_until,
            teardown_until: cancel_until.after(longest_timeout),
        });
        let handles: Vec<_> = self
            .targets
            .values_mut()
            .map(|target| {
                target.replacement = None;
                target.plan.request.target.clone()
            })
            .collect();
        let mut events = Vec::new();
        for target in handles {
            events.extend(self.retire(&target));
        }
        self.advance_deferred(&mut events);
        self.drive();
        events
    }

    /// Drive after each worker report or when completion capacity becomes free.
    /// Keep ingress and the plugin executor alive until shutdown is complete or
    /// the supervisor takes ownership of all retained resources.
    pub fn drive(&mut self) {
        let eligible: Vec<_> = self
            .targets
            .iter()
            .filter_map(|(id, target)| {
                let setup = target.phase == Phase::Pending;
                if !(setup || target.phase == Phase::Draining)
                    || !self.lifecycle_idle(&target.plan.request)
                    || self.snapshot_blocks(&target.plan.request)
                    || (setup
                        && target
                            .plan
                            .request
                            .resources
                            .iter()
                            .any(|key| self.lane_blocked(key)))
                {
                    return None;
                }
                Some((id.clone(), setup))
            })
            .collect();
        for (id, setup) in eligible {
            // Earlier launches in this pass can occupy lanes needed by later targets.
            if let Some(target) = self.targets.get(&id)
                && self.lifecycle_idle(&target.plan.request)
            {
                let _admission = self.launch_lifecycle(&id, setup);
            }
        }
    }

    pub fn shutdown_progress(&self) -> Option<ShutdownProgress> {
        let shutdown = self.shutdown.as_ref()?;
        let now = self.worker.clock.now();
        Some(if self.targets.is_empty() {
            ShutdownProgress::Complete
        } else if now >= shutdown.teardown_until {
            ShutdownProgress::Retained(
                self.targets
                    .values()
                    .map(|target| target.plan.request.target.clone())
                    .collect(),
            )
        } else if now >= shutdown.cancel_until {
            ShutdownProgress::TearingDown
        } else {
            ShutdownProgress::Cancelling
        })
    }

    fn launch(
        &mut self,
        target: TargetHandle,
        job: JobKind,
        deadline: MonoTime,
        future: impl Future<Output = worker::WorkOutcome> + Send + 'static,
    ) -> Result<(), DispatchError> {
        if self.jobs.len() + self.deferred.len() >= MAX_IN_FLIGHT {
            return Err(DispatchError::Busy);
        }
        let ticket = self.next_ticket;
        let next = ticket.checked_add(1).ok_or(DispatchError::Unavailable)?;
        let may_abort = matches!(job, JobKind::Setup | JobKind::Probe(_));
        let abort = self.worker.start(ticket, deadline, may_abort, future)?;
        self.next_ticket = next;
        self.jobs.insert(
            ticket,
            Job {
                target,
                job,
                deadline_elapsed: false,
                abort,
                probe_interrupted: false,
            },
        );
        Ok(())
    }

    fn snapshot_blocks(&self, request: &SetupRequest) -> bool {
        request
            .resources
            .iter()
            .any(|key| self.snapshots.contains_key(key))
    }

    fn lifecycle_idle(&self, request: &SetupRequest) -> bool {
        !self.jobs.values().any(|job| {
            job.target == request.target
                || match job.job.resource() {
                    Some(key) => request.resources.contains(key),
                    None => self.targets.get(&job.target.id).is_some_and(|target| {
                        !request
                            .resources
                            .is_disjoint(&target.plan.request.resources)
                    }),
                }
        })
    }
}

#[cfg(test)]
#[path = "../../../../tests/scenarios/execution/plugins.rs"]
mod scenarios;
