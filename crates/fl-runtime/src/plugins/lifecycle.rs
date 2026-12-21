use super::worker::{WorkOutcome, WorkProgress};
use super::*;
use fl_domain::action::{FaultKind, Probe, SetupContext};
use fl_domain::diagnostics::ProblemCode;
use fl_domain::host::HostFault;
use fl_engine::targets::{TARGET_TIMEOUT, panic_problem};

const SECRET_UNAVAILABLE: PluginFault = PluginFault {
    kind: FaultKind::Auth,
    code: ProblemCode("storage.secret_unavailable"),
};
const INVALID_SETUP: PluginFault = PluginFault {
    kind: FaultKind::Rejected,
    code: ProblemCode("plugin.execution_failed"),
};
pub(super) const MISMATCHED_REPLY: PluginFault = PluginFault {
    kind: FaultKind::Protocol,
    code: ProblemCode("plugin.execution_failed"),
};

impl<D: Send + 'static, C: Send + 'static> PluginRuntime<D, C> {
    pub(super) fn configure(
        &mut self,
        request: SetupRequest,
    ) -> Result<Vec<RuntimeEvent>, DispatchError> {
        let registration = self
            .registry
            .get(&request.plugin)
            .ok_or(DispatchError::UnknownPlugin)?
            .clone();
        let handle = request.target.clone();
        let plan = Plan {
            request: Arc::new(request),
            registration,
        };
        if let Some(current) = self.targets.get_mut(&handle.id) {
            let most_recent = current.replacement.as_ref().unwrap_or(&current.plan);
            if handle.generation <= most_recent.request.target.generation {
                return Err(DispatchError::Obsolete);
            }
            if current.phase == Phase::Pending {
                current.plan = plan;
                return Ok(Vec::new());
            }
            let old = current.plan.request.target.clone();
            current.replacement = Some(plan);
            return Ok(self.retire(&old).into_iter().collect());
        }
        if self.targets.len() >= MAX_TARGETS {
            return Err(DispatchError::Busy);
        }
        self.targets.insert(
            handle.id,
            Target {
                plan,
                phase: Phase::Pending,
                replacement: None,
            },
        );
        Ok(Vec::new())
    }

    pub(super) fn remove_target(&mut self, target: &TargetHandle) -> Option<RuntimeEvent> {
        let current = self.targets.get_mut(&target.id)?;
        if current
            .replacement
            .as_ref()
            .is_some_and(|plan| plan.request.target == *target)
        {
            current.replacement = None;
            return Some(lifecycle(target.clone(), LifecycleResult::Teardown(Ok(()))));
        }
        self.retire(target)
    }

    pub(super) fn retire(&mut self, target: &TargetHandle) -> Option<RuntimeEvent> {
        let current = self.targets.get_mut(&target.id)?;
        if current.plan.request.target != *target {
            return None;
        }
        match current.phase {
            Phase::Draining | Phase::TearingDown | Phase::Retained => return None,
            Phase::Pending => {
                self.targets.remove(&target.id);
                return Some(lifecycle(target.clone(), LifecycleResult::Teardown(Ok(()))));
            }
            Phase::Starting | Phase::Ready => current.phase = Phase::Draining,
        }
        // A retired connection cannot restore state on a new generation.
        self.snapshots.retain(|_, (owner, _)| *owner != *target);
        for job in self.jobs.values().filter(|job| job.target == *target) {
            job.job.cancel();
        }
        Some(lifecycle(target.clone(), LifecycleResult::Retiring))
    }

    pub(super) fn launch_lifecycle(
        &mut self,
        id: &TargetId,
        setup: bool,
    ) -> Result<(), DispatchError> {
        let target = self.targets.get(id).ok_or(DispatchError::Obsolete)?;
        let plan = target.plan.request.clone();
        let plugin = target.plan.registration.plugin.clone();
        let secrets = self.secrets.clone();
        let clock = self.worker.clock.clone();
        let deadline = clock.now().after(plan.timeout.duration());
        let job = if setup {
            JobKind::Setup
        } else {
            JobKind::Teardown
        };
        self.launch(plan.target.clone(), job, deadline, async move {
            let result = if setup {
                run_setup(&*plugin, plan, secrets, clock, deadline).await
            } else {
                plugin.teardown(plan.target.clone()).await
            };
            WorkOutcome::Lifecycle(result)
        })?;
        if let Some(target) = self.targets.get_mut(id) {
            target.phase = if setup {
                Phase::Starting
            } else {
                Phase::TearingDown
            };
        }
        Ok(())
    }

    pub(crate) fn probe(
        &mut self,
        target: TargetHandle,
        id: OperationId,
        health_deadline: Option<MonoTime>,
    ) -> Result<(), DispatchError> {
        if self.shutdown.is_some() {
            return Err(DispatchError::Stopping);
        }
        let current = self.ready(&target)?;
        if !self.lifecycle_idle(&current.plan.request)
            || self.snapshot_blocks(&current.plan.request)
            || current
                .plan
                .request
                .resources
                .iter()
                .any(|key| self.lane_blocked(key))
        {
            return Err(DispatchError::Busy);
        }
        let plugin = current.plan.registration.plugin.clone();
        let clock = self.worker.clock.clone();
        let deadline = clock.now().after(current.plan.request.timeout.duration());
        let deadline = health_deadline.map_or(deadline, |health| health.min(deadline));
        if clock.now() >= deadline {
            return Err(DispatchError::Unavailable);
        }
        self.launch(target.clone(), JobKind::Probe(id), deadline, async move {
            let outcome = if clock.now() >= deadline {
                Err(TARGET_TIMEOUT)
            } else {
                plugin.probe(Probe { target, deadline }).await
            };
            WorkOutcome::Lifecycle(outcome)
        })
    }

    pub(crate) fn cancel_probe(&mut self, target: &TargetHandle, id: OperationId) {
        if let Some(job) = self.jobs.values_mut().find(|job| {
            job.target == *target && matches!(job.job, JobKind::Probe(probe) if probe == id)
        }) {
            job.probe_interrupted = true;
            job.abort.abort();
        }
    }

    pub(super) fn ready(&self, target: &TargetHandle) -> Result<&Target, DispatchError> {
        let current = self
            .targets
            .get(&target.id)
            .ok_or(DispatchError::Obsolete)?;
        if current.plan.request.target != *target {
            return Err(DispatchError::Obsolete);
        }
        if current.phase != Phase::Ready {
            return Err(DispatchError::Unavailable);
        }
        Ok(current)
    }

    pub fn apply_result(&mut self, report: WorkerReport) -> Vec<RuntimeEvent> {
        let mut events = Vec::new();
        match report.progress {
            WorkProgress::Deadline => self.deadline(report.ticket, &mut events),
            WorkProgress::Finished(result) => self.finished(report.ticket, result, &mut events),
        }
        self.advance_deferred(&mut events);
        self.drive();
        events
    }

    fn deadline(&mut self, ticket: u64, events: &mut Vec<RuntimeEvent>) {
        let Some(job) = self.jobs.get_mut(&ticket) else {
            return;
        };
        job.deadline_elapsed = true;
        if job.probe_interrupted {
            return;
        }
        let target = job.target.clone();
        match job.job {
            JobKind::Setup => {
                if self
                    .targets
                    .get(&target.id)
                    .is_some_and(|target| target.phase == Phase::Starting)
                {
                    self.retire(&target);
                    events.push(lifecycle(
                        target,
                        LifecycleResult::Setup(Err(TARGET_TIMEOUT)),
                    ));
                }
            }
            JobKind::Probe(id)
                if self
                    .targets
                    .get(&target.id)
                    .is_some_and(|target| target.phase == Phase::Ready) =>
            {
                events.push(RuntimeEvent::Probe {
                    target,
                    id,
                    result: Err(TARGET_TIMEOUT),
                })
            }
            JobKind::Probe(_) => {}
            JobKind::Action { .. } | JobKind::Restore { .. } => {
                events.push(RuntimeEvent::Deadline);
            }
            JobKind::Teardown => events.push(lifecycle(
                target,
                LifecycleResult::Teardown(Err(TARGET_TIMEOUT)),
            )),
        }
    }

    fn finished(
        &mut self,
        ticket: u64,
        result: Result<WorkOutcome, PluginFault>,
        events: &mut Vec<RuntimeEvent>,
    ) {
        let Some(job) = self.jobs.remove(&ticket) else {
            return;
        };
        let Some(current) = self.targets.get(&job.target.id) else {
            return;
        };
        if job.target != current.plan.request.target {
            return;
        }
        if let (Some(resource), Some(operation)) = (job.job.resource(), job.job.executor_work()) {
            self.last_exit = Some((resource.clone(), operation, job.target.clone()));
        }
        let fault = match &result {
            Err(fault) => Some(*fault),
            Ok(WorkOutcome::Lifecycle(Err(fault))) => Some(*fault),
            Ok(WorkOutcome::Execute { completion, .. }) => {
                super::operations::execution_fault(completion)
            }
            _ => None,
        };
        if fault.and_then(panic_problem).is_some() {
            events.push(RuntimeEvent::Panicked {
                plugin: current.plan.request.plugin.clone(),
                target: job.target.clone(),
            });
            if !matches!(job.job, JobKind::Setup | JobKind::Teardown) {
                events.extend(self.retire(&job.target));
            }
        }
        self.complete_job(job, result, events);
    }

    fn complete_job(
        &mut self,
        job: Job,
        result: Result<WorkOutcome, PluginFault>,
        events: &mut Vec<RuntimeEvent>,
    ) {
        let target = job.target;
        match job.job {
            JobKind::Setup => self.setup_finished(target, result, events),
            JobKind::Probe(id)
                if !job.deadline_elapsed
                    && !job.probe_interrupted
                    && self.ready(&target).is_ok() =>
            {
                events.push(RuntimeEvent::Probe {
                    target,
                    id,
                    result: lifecycle_outcome(result),
                })
            }
            JobKind::Probe(_) => {}
            JobKind::Action {
                resource,
                key,
                capture,
                ..
            } => {
                events.push(self.action_finished(target, resource, key, capture, result));
            }
            JobKind::Restore { resource, key } => events.push(RuntimeEvent::Restored {
                resource,
                restore: key,
                result: lifecycle_outcome(result),
            }),
            JobKind::Teardown => self.teardown_finished(target, result, events),
        }
    }

    fn setup_finished(
        &mut self,
        target: TargetHandle,
        result: Result<WorkOutcome, PluginFault>,
        events: &mut Vec<RuntimeEvent>,
    ) {
        if let Some(current) = self.targets.get_mut(&target.id)
            && current.phase == Phase::Starting
        {
            let result = lifecycle_outcome(result);
            current.phase = if result.is_ok() {
                Phase::Ready
            } else {
                Phase::Draining
            };
            events.push(lifecycle(target, LifecycleResult::Setup(result)));
        }
    }

    fn teardown_finished(
        &mut self,
        target: TargetHandle,
        result: Result<WorkOutcome, PluginFault>,
        events: &mut Vec<RuntimeEvent>,
    ) {
        let result = lifecycle_outcome(result);
        if result.is_ok() {
            if let Some(old) = self.targets.remove(&target.id)
                && let Some(plan) = old.replacement
            {
                self.targets.insert(
                    target.id.clone(),
                    Target {
                        plan,
                        phase: Phase::Pending,
                        replacement: None,
                    },
                );
            }
            self.snapshots.retain(|_, (owner, _)| *owner != target);
            self.quarantine.retain(|resource, quarantine| {
                if quarantine.owner != target {
                    return true;
                }
                events.push(RuntimeEvent::ExecutorStopped {
                    resource: resource.clone(),
                    operation: quarantine.operation,
                });
                false
            });
        } else if let Some(current) = self.targets.get_mut(&target.id) {
            // An error is not proof the old worker released its connection.
            current.phase = Phase::Retained;
        }
        events.push(lifecycle(target, LifecycleResult::Teardown(result)));
    }
}

async fn run_setup(
    plugin: &dyn fl_domain::action::ActionPlugin,
    plan: Arc<SetupRequest>,
    secrets: Option<Arc<dyn SecretPort>>,
    clock: Arc<dyn Clock>,
    deadline: MonoTime,
) -> Result<(), PluginFault> {
    let settings = || ValidateContext {
        config: plan.settings.config.clone(),
        references: plan.settings.references.clone(),
    };
    if clock.now() >= deadline {
        return Err(TARGET_TIMEOUT);
    }
    plugin
        .validate(settings())
        .await
        .map_err(|_| INVALID_SETUP)?;
    let mut leases = BTreeMap::new();
    for (name, reference) in &plan.settings.references {
        if clock.now() >= deadline {
            return Err(TARGET_TIMEOUT);
        }
        let lease = secrets
            .as_ref()
            .ok_or(SECRET_UNAVAILABLE)?
            .read(reference.clone(), deadline)
            .await
            .map_err(secret_fault)?;
        leases.insert(name.clone(), lease);
    }
    if clock.now() >= deadline {
        return Err(TARGET_TIMEOUT);
    }
    let handle = plugin
        .setup(SetupContext {
            target: plan.target.clone(),
            settings: settings(),
            secrets: leases,
            deadline,
        })
        .await?;
    if handle != plan.target {
        return Err(MISMATCHED_REPLY);
    }
    Ok(())
}

fn secret_fault(fault: HostFault) -> PluginFault {
    match fault {
        HostFault::Missing | HostFault::AccessDenied => SECRET_UNAVAILABLE,
        HostFault::Timeout => TARGET_TIMEOUT,
        HostFault::Unavailable | HostFault::Cancelled => PluginFault {
            kind: FaultKind::Transport,
            code: ProblemCode("target.unavailable"),
        },
    }
}

pub(super) fn lifecycle(target: TargetHandle, result: LifecycleResult) -> RuntimeEvent {
    RuntimeEvent::Lifecycle { target, result }
}

fn lifecycle_outcome(result: Result<WorkOutcome, PluginFault>) -> Result<(), PluginFault> {
    match result {
        Ok(WorkOutcome::Lifecycle(outcome)) => outcome,
        Ok(WorkOutcome::Execute { .. }) => Err(MISMATCHED_REPLY),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::health::{ProbeJitter, observe_lifecycle, observe_probe_event};
    use fl_domain::{diagnostics::HealthState, ids::Generation};
    use fl_engine::health::{
        ComponentKey, HealthEffect, HealthManager, Monitoring, Readiness, Route,
    };
    use fl_testkit::VirtualClock;
    use std::time::SystemTime;

    #[test]
    fn setup_retries_temporary_secret_failure_but_blocks_revoked_credentials() {
        let mut clock = VirtualClock::new(SystemTime::UNIX_EPOCH);
        let mut jitter = ProbeJitter::seeded(10);
        let mut health = HealthManager::default();
        let target = TargetHandle {
            id: TargetId("fixture".into()),
            generation: Generation(1),
        };
        let key = ComponentKey::from(&target);
        health.register(
            key.clone(),
            Route::Lan,
            Monitoring::Periodic(Duration::from_secs(60)),
            Readiness::Starting,
            &clock,
            &mut jitter,
        );
        let failure = |fault| {
            lifecycle(
                target.clone(),
                LifecycleResult::Setup(Err(secret_fault(fault))),
            )
        };
        observe_lifecycle(
            &mut health,
            &failure(HostFault::Unavailable),
            &clock,
            &mut jitter,
        );
        let retry = health.next_deadline().unwrap();
        clock.advance(retry.0).unwrap();
        let due = health.advance(&clock, &mut jitter);
        let [HealthEffect::Probe(probe)] = due.as_slice() else {
            panic!("expected retry after outage")
        };
        observe_probe_event(
            &mut health,
            &RuntimeEvent::Probe {
                target: target.clone(),
                id: probe.id,
                result: Ok(()),
            },
            &clock,
            &mut jitter,
        );
        assert_eq!(
            health.health(&key.subject).unwrap().state,
            HealthState::Healthy
        );
        observe_lifecycle(
            &mut health,
            &failure(HostFault::Missing),
            &clock,
            &mut jitter,
        );
        assert_eq!(
            health.health(&key.subject).unwrap().state,
            HealthState::Blocked
        );
        assert!(health.next_deadline().is_none());
    }
}
