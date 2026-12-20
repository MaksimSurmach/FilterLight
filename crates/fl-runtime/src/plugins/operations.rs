use super::lifecycle::MISMATCHED_REPLY;
use super::worker::WorkOutcome;
use super::*;
use fl_domain::action::{
    ActionResult, Cancellation, Delivery, Execution, ExecutionOutcome, FaultKind, Intent,
    RestoreRequest,
};
use fl_domain::diagnostics::ProblemCode;
use fl_engine::{arbiter::SnapshotUse, targets::TARGET_TIMEOUT};

impl<D: Send + 'static, C: Send + 'static> PluginRuntime<D, C> {
    pub fn dispatch(&mut self, effect: ExecutionEffect) -> EffectDispatch {
        let events = match effect {
            ExecutionEffect::Start {
                execution,
                intent,
                deadline,
                snapshot,
            } => self
                .start_or_defer(DeferredAction {
                    execution,
                    intent,
                    deadline,
                    snapshot,
                })
                .into_iter()
                .collect(),
            ExecutionEffect::Cancel {
                resource,
                execution,
                ..
            } => {
                if let Some(index) = self.deferred.iter().position(|action| {
                    action.execution == execution && action.intent.resource == resource
                }) {
                    self.deferred.remove(index);
                    vec![RuntimeEvent::Completion {
                        resource,
                        completion: ExecutionCompletion::Cancelled {
                            execution_id: execution.id,
                            generation: execution.generation,
                            delivery: Delivery::NotSent,
                        },
                    }]
                } else {
                    if let Some(job) = self.jobs.values().find(|job| {
                        job.job.resource() == Some(&resource)
                            && job.job.executor_work() == Some(ExecutorWork::Action(execution))
                    }) {
                        job.job.cancel();
                    }
                    Vec::new()
                }
            }
            ExecutionEffect::Restore {
                restore,
                snapshot,
                request,
            } => {
                let resource = request.resource.clone();
                match self.start_restore(restore, snapshot, request) {
                    Ok(true) => Vec::new(),
                    Ok(false) => vec![RuntimeEvent::Restored {
                        resource,
                        restore,
                        result: Ok(()),
                    }],
                    Err(error) => {
                        if self
                            .snapshots
                            .get(&resource)
                            .is_some_and(|(_, key)| *key == snapshot)
                        {
                            self.snapshots.remove(&resource);
                        }
                        vec![RuntimeEvent::Restored {
                            resource,
                            restore,
                            result: Err(dispatch_fault(error)),
                        }]
                    }
                }
            }
            ExecutionEffect::Quarantine {
                resource,
                operation,
            } => self.quarantine(resource, operation),
            remaining => return EffectDispatch::Forward(remaining),
        };
        EffectDispatch::Applied(events)
    }

    fn start_or_defer(&mut self, action: DeferredAction) -> Option<RuntimeEvent> {
        let Some(probe) = self.covering_probe(&action.intent.resource) else {
            return self.start_deferred_action(action);
        };
        let resource = &action.intent.resource;
        let target = &action.intent.target;
        let now = self.worker.clock.now();
        if now >= action.deadline || now > action.intent.start_deadline {
            return Some(rejected_action(action, TARGET_TIMEOUT));
        }
        let current = match self.ready(target) {
            Ok(current) => current,
            Err(error) => return Some(rejected_action(action, dispatch_fault(error))),
        };
        let outstanding = self
            .deferred
            .iter()
            .filter(|waiting| waiting.intent.resource == *resource)
            .count();
        let rejection = if self.shutdown.is_some() {
            Some(DispatchError::Stopping)
        } else if action.execution.generation != target.generation
            || !current.plan.request.resources.contains(resource)
            || current
                .plan
                .registration
                .action(&action.intent.action)
                .is_none()
        {
            Some(DispatchError::BindingMismatch)
        } else if self.lane_blocked(resource) {
            Some(DispatchError::Unavailable)
        } else if self.jobs.len() + self.deferred.len() >= MAX_IN_FLIGHT
            || outstanding >= MAX_INSTANT_PARALLELISM
        {
            Some(DispatchError::Busy)
        } else {
            None
        };
        if let Some(error) = rejection {
            return Some(rejected_action(action, dispatch_fault(error)));
        }
        let interrupted = self.jobs.get_mut(&probe).and_then(|job| {
            if job.probe_interrupted || job.deadline_elapsed {
                return None;
            }
            let JobKind::Probe(id) = job.job else {
                return None;
            };
            job.probe_interrupted = true;
            job.abort.abort();
            Some(RuntimeEvent::ProbeInterrupted {
                target: job.target.clone(),
                id,
            })
        });
        self.deferred.push_back(action);
        interrupted
    }

    fn covering_probe(&self, resource: &ResourceKey) -> Option<u64> {
        self.jobs.iter().find_map(|(ticket, job)| {
            (matches!(job.job, JobKind::Probe(_))
                && self
                    .targets
                    .get(&job.target.id)
                    .is_some_and(|target| target.plan.request.resources.contains(resource)))
            .then_some(*ticket)
        })
    }

    pub(super) fn advance_deferred(&mut self, events: &mut Vec<RuntimeEvent>) {
        for _ in 0..self.deferred.len() {
            let Some(action) = self.deferred.pop_front() else {
                break;
            };
            if self.shutdown.is_some() || self.ready(&action.intent.target).is_err() {
                events.push(rejected_action(
                    action,
                    dispatch_fault(DispatchError::Unavailable),
                ));
            } else if self.worker.clock.now() >= action.deadline
                || self.worker.clock.now() > action.intent.start_deadline
            {
                events.push(rejected_action(action, TARGET_TIMEOUT));
            } else if self.covering_probe(&action.intent.resource).is_some() {
                self.deferred.push_back(action);
            } else {
                events.extend(self.start_deferred_action(action));
            }
        }
    }

    fn start_deferred_action(&mut self, action: DeferredAction) -> Option<RuntimeEvent> {
        let DeferredAction {
            execution,
            intent,
            deadline,
            snapshot,
        } = action;
        let resource = intent.resource.clone();
        self.start_action(execution, intent, deadline, snapshot)
            .err()
            .map(|error| RuntimeEvent::Completion {
                resource,
                completion: failed(execution, dispatch_fault(error), Delivery::NotSent),
            })
    }

    fn start_action(
        &mut self,
        key: ExecutionKey,
        intent: Intent,
        deadline: MonoTime,
        snapshot: SnapshotUse,
    ) -> Result<(), DispatchError> {
        if self.shutdown.is_some() {
            return Err(DispatchError::Stopping);
        }
        if key.generation != intent.target.generation {
            return Err(DispatchError::BindingMismatch);
        }
        let current = self.ready(&intent.target)?;
        if !current.plan.request.resources.contains(&intent.resource) {
            return Err(DispatchError::BindingMismatch);
        }
        let descriptor = current
            .plan
            .registration
            .action(&intent.action)
            .ok_or(DispatchError::BindingMismatch)?;
        let reuses_snapshot = matches!(snapshot, SnapshotUse::Reuse(_));
        if self.quarantine.contains_key(&intent.resource)
            || (!reuses_snapshot && self.lane_blocked(&intent.resource))
            || !self.lane_available(&intent.target, &intent.resource, Some(descriptor.execution))
        {
            return Err(DispatchError::Busy);
        }
        let capture = match snapshot {
            SnapshotUse::None => false,
            SnapshotUse::Capture(snapshot_key)
                if snapshot_key == key && descriptor.supports_restore =>
            {
                true
            }
            SnapshotUse::Reuse(snapshot_key)
                if self.snapshots.get(&intent.resource)
                    == Some(&(intent.target.clone(), snapshot_key)) =>
            {
                false
            }
            _ => return Err(DispatchError::BindingMismatch),
        };
        if capture && self.snapshots.contains_key(&intent.resource) {
            return Err(DispatchError::Busy);
        }
        let cancellation = CancellationSignal::default();
        let kind = descriptor.execution;
        let signal = descriptor.supports_cancel.then(|| cancellation.clone());
        let target = intent.target.clone();
        let resource = intent.resource.clone();
        let plugin = current.plan.registration.plugin.clone();
        let clock = self.worker.clock.clone();
        let job = JobKind::Action {
            resource,
            key,
            kind,
            cancellation: signal,
            capture,
        };
        self.launch(target, job, deadline, async move {
            let no_send = |fault| WorkOutcome::Execute {
                completion: failed(key, fault, Delivery::NotSent),
                captured: false,
            };
            let now = clock.now();
            if now >= deadline || now > intent.start_deadline {
                return no_send(TARGET_TIMEOUT);
            }
            if cancellation.is_cancelled() {
                return cancelled_before_send(key, false);
            }
            if capture {
                let request = RestoreRequest {
                    target: intent.target.clone(),
                    resource: intent.resource.clone(),
                    deadline,
                };
                if let Err(fault) = plugin.capture_state(request).await {
                    return no_send(fault);
                }
            }
            if cancellation.is_cancelled() {
                return cancelled_before_send(key, capture);
            }
            if clock.now() >= deadline {
                return WorkOutcome::Execute {
                    completion: failed(key, TARGET_TIMEOUT, Delivery::NotSent),
                    captured: capture,
                };
            }
            let completion = plugin
                .execute(Execution {
                    id: key.id,
                    intent,
                    deadline,
                    cancellation: Arc::new(cancellation.clone()),
                })
                .await;
            let completion = if valid_completion(&completion, key, cancellation.is_cancelled()) {
                completion
            } else {
                failed(key, MISMATCHED_REPLY, Delivery::Unknown)
            };
            WorkOutcome::Execute {
                completion,
                captured: capture,
            }
        })
    }

    fn start_restore(
        &mut self,
        key: RestoreKey,
        snapshot: ExecutionKey,
        request: RestoreRequest,
    ) -> Result<bool, DispatchError> {
        if self.shutdown.is_some() {
            return Err(DispatchError::Stopping);
        }
        if key.generation != request.target.generation {
            return Err(DispatchError::BindingMismatch);
        }
        let current = self.ready(&request.target)?;
        if !current.plan.request.resources.contains(&request.resource)
            || self.quarantine.contains_key(&request.resource)
        {
            return Err(DispatchError::BindingMismatch);
        }
        let Some((owner, installed)) = self.snapshots.get(&request.resource) else {
            // A capture refused before dispatch had no device state to restore.
            return Ok(false);
        };
        if *owner != request.target || *installed != snapshot {
            return Err(DispatchError::Obsolete);
        }
        if !self.lane_available(&request.target, &request.resource, None) {
            return Err(DispatchError::Busy);
        }
        let plugin = current.plan.registration.plugin.clone();
        let clock = self.worker.clock.clone();
        let resource = request.resource.clone();
        self.launch(
            request.target.clone(),
            JobKind::Restore {
                resource: resource.clone(),
                key,
            },
            request.deadline,
            async move {
                let result = if clock.now() >= request.deadline {
                    Err(TARGET_TIMEOUT)
                } else {
                    plugin.restore(request).await
                };
                WorkOutcome::Lifecycle(result)
            },
        )?;
        self.snapshots.remove(&resource);
        Ok(true)
    }

    pub(super) fn lane_blocked(&self, resource: &ResourceKey) -> bool {
        self.quarantine.contains_key(resource)
            || self.targets.values().any(|target| {
                matches!(target.phase, Phase::Draining | Phase::Retained)
                    && target.plan.request.resources.contains(resource)
            })
    }

    fn lane_available(
        &self,
        target: &TargetHandle,
        resource: &ResourceKey,
        proposed: Option<ExecutionKind>,
    ) -> bool {
        let mut parallel = 0;
        for job in self.jobs.values() {
            match &job.job {
                JobKind::Action {
                    resource: active,
                    kind,
                    cancellation,
                    ..
                } if active == resource => {
                    if *kind != ExecutionKind::Instant
                        || proposed != Some(ExecutionKind::Instant)
                        || *target != job.target
                        || job.deadline_elapsed
                        || cancellation
                            .as_ref()
                            .is_some_and(Cancellation::is_cancelled)
                    {
                        return false;
                    }
                    parallel += 1;
                }
                JobKind::Restore {
                    resource: active, ..
                } if active == resource => return false,
                JobKind::Setup | JobKind::Probe(_) | JobKind::Teardown
                    if self
                        .targets
                        .get(&job.target.id)
                        .is_some_and(|target| target.plan.request.resources.contains(resource)) =>
                {
                    return false;
                }
                _ => {}
            }
        }
        parallel < MAX_INSTANT_PARALLELISM
    }

    fn quarantine(&mut self, resource: ResourceKey, operation: ExecutorWork) -> Vec<RuntimeEvent> {
        if self.quarantine.contains_key(&resource) {
            return Vec::new();
        }
        let owner = self.jobs.values().find(|job| {
            job.job.resource() == Some(&resource) && job.job.executor_work() == Some(operation)
        });
        let Some(owner) = owner.map(|job| job.target.clone()).or_else(|| {
            // The triggering attempt can exit just before the arbiter emits
            // quarantine. Match the exact prior exit before retiring its owner.
            self.last_exit.as_ref().and_then(|(key, stopped, target)| {
                (*key == resource
                    && *stopped == operation
                    && self
                        .targets
                        .get(&target.id)
                        .is_some_and(|current| current.plan.request.target == *target))
                .then(|| target.clone())
            })
        }) else {
            if let ExecutorWork::Action(execution) = operation
                && self
                    .snapshots
                    .get(&resource)
                    .is_some_and(|(_, key)| *key == execution)
            {
                self.snapshots.remove(&resource);
            }
            return vec![RuntimeEvent::ExecutorStopped {
                resource,
                operation,
            }];
        };
        self.quarantine.insert(
            resource,
            Quarantine {
                owner: owner.clone(),
                operation,
            },
        );
        let events = self.retire(&owner).into_iter().collect();
        self.drive();
        events
    }

    pub(super) fn action_finished(
        &mut self,
        target: TargetHandle,
        resource: ResourceKey,
        key: ExecutionKey,
        capture: bool,
        result: Result<WorkOutcome, PluginFault>,
    ) -> RuntimeEvent {
        let completion = match result {
            Ok(WorkOutcome::Execute {
                completion,
                captured,
            }) => {
                if capture
                    && captured
                    && self.ready(&target).is_ok()
                    && !self.quarantine.contains_key(&resource)
                {
                    self.snapshots.insert(resource.clone(), (target, key));
                }
                completion
            }
            Ok(WorkOutcome::Lifecycle(_)) => failed(key, MISMATCHED_REPLY, Delivery::Unknown),
            Err(error) => failed(key, error, Delivery::Unknown),
        };
        RuntimeEvent::Completion {
            resource,
            completion,
        }
    }
}

fn rejected_action(action: DeferredAction, fault: PluginFault) -> RuntimeEvent {
    RuntimeEvent::Completion {
        resource: action.intent.resource,
        completion: failed(action.execution, fault, Delivery::NotSent),
    }
}

fn valid_completion(completion: &ExecutionCompletion, key: ExecutionKey, signalled: bool) -> bool {
    match completion {
        ExecutionCompletion::Finished(result) => {
            result.execution_id == key.id && result.generation == key.generation
        }
        ExecutionCompletion::Cancelled {
            execution_id,
            generation,
            ..
        } => *execution_id == key.id && *generation == key.generation && signalled,
    }
}

fn failed(key: ExecutionKey, fault: PluginFault, delivery: Delivery) -> ExecutionCompletion {
    ExecutionCompletion::Finished(ActionResult {
        execution_id: key.id,
        generation: key.generation,
        outcome: ExecutionOutcome::Failed(fault),
        delivery,
        latency: Duration::ZERO,
    })
}

fn cancelled_before_send(key: ExecutionKey, captured: bool) -> WorkOutcome {
    WorkOutcome::Execute {
        completion: ExecutionCompletion::Cancelled {
            execution_id: key.id,
            generation: key.generation,
            delivery: Delivery::NotSent,
        },
        captured,
    }
}

fn dispatch_fault(error: DispatchError) -> PluginFault {
    let kind = match error {
        DispatchError::Busy => FaultKind::Busy,
        DispatchError::Stopping | DispatchError::Unavailable | DispatchError::Obsolete => {
            FaultKind::Rejected
        }
        DispatchError::BindingMismatch | DispatchError::UnknownPlugin => FaultKind::Unsupported,
    };
    PluginFault {
        kind,
        code: ProblemCode("plugin.execution_failed"),
    }
}

pub(super) fn execution_fault(completion: &ExecutionCompletion) -> Option<PluginFault> {
    match completion {
        ExecutionCompletion::Finished(ActionResult {
            outcome: ExecutionOutcome::Failed(fault),
            ..
        }) => Some(*fault),
        _ => None,
    }
}
