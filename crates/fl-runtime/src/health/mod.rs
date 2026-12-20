//! Actor-side adapters between health policy, host observations and plugin workers.
use crate::plugins::{DispatchError, PluginRuntime, RuntimeEvent};
use fl_domain::{
    action::{ExecutionCompletion, ExecutionOutcome, FaultKind, PluginFault, TargetHandle},
    diagnostics::{HealthEvidence, Subject},
    ids::ExecutionId,
    time::{Clock, Jitter},
};
use fl_engine::{
    arbiter::{ArbiterState, ExecutionEffect},
    health::{ComponentKey, HealthEffect, HealthManager, Network, Outcome, ProbeRequest},
    pipeline::{PipelineRuntime, RunOutput},
};

pub struct ProbeJitter(fastrand::Rng);

impl ProbeJitter {
    pub fn seeded(seed: u64) -> Self {
        Self(fastrand::Rng::with_seed(seed))
    }
}

impl Jitter for ProbeJitter {
    fn sample_ms(&mut self, maximum_ms: u64) -> u64 {
        self.0.u64(..=maximum_ms)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SystemObservation {
    NetworkChanged(Network),
    Suspended,
    Resumed,
}

/// Handle resume before advancing ordinary timers. The composition handles
/// Resumed by invalidating stale connections and reconciling sources and processes.
pub fn observe_system(
    manager: &mut HealthManager,
    observation: SystemObservation,
    clock: &dyn Clock,
    rng: &mut dyn Jitter,
) -> Vec<HealthEffect> {
    match observation {
        SystemObservation::NetworkChanged(network) => manager.network_changed(network, clock, rng),
        SystemObservation::Suspended => manager.suspend(),
        SystemObservation::Resumed => manager.resume(clock, rng),
    }
}

pub struct ResumeExpiry {
    pub pipeline: Vec<RunOutput>,
    pub intents: Vec<ExecutionEffect>,
}

pub fn expire_after_resume(
    pipelines: &mut PipelineRuntime,
    arbiter: &mut ArbiterState,
    clock: &dyn Clock,
) -> ResumeExpiry {
    let now = clock.now();
    ResumeExpiry {
        pipeline: pipelines.discard_expired_after_sleep(now),
        intents: arbiter.discard_expired_after_sleep(now),
    }
}

pub enum Dispatch {
    Applied,
    Host(HealthEffect),
    /// The actor owns the registered setup recipe. Rebuild the worker and,
    /// when ready, dispatch this same correlated probe within its deadline.
    Reconnect {
        target: TargetHandle,
        probe: ProbeRequest,
    },
}

/// PluginRuntime reserves completion capacity and enforces physical resource
/// ownership. Other probes remain explicit host effects for the composition root.
pub fn dispatch<D: Send + 'static, C: Send + 'static>(
    plugins: &mut PluginRuntime<D, C>,
    manager: &mut HealthManager,
    effect: HealthEffect,
    clock: &dyn Clock,
    rng: &mut dyn Jitter,
) -> Dispatch {
    match effect {
        HealthEffect::Probe(probe) => {
            let Subject::Target(id) = &probe.key.subject else {
                return Dispatch::Host(HealthEffect::Probe(probe));
            };
            let target = TargetHandle {
                id: id.clone(),
                generation: probe.key.generation,
            };
            match plugins.probe(target.clone(), probe.id, Some(probe.deadline)) {
                Ok(()) => Dispatch::Applied,
                Err(DispatchError::Unavailable | DispatchError::Obsolete)
                    if clock.now() < probe.deadline =>
                {
                    Dispatch::Reconnect { target, probe }
                }
                Err(_) => {
                    manager.finish_probe(&probe.key, probe.id, Outcome::Deferred, None, clock, rng);
                    Dispatch::Applied
                }
            }
        }
        HealthEffect::CancelProbe(probe) => {
            let Subject::Target(id) = &probe.key.subject else {
                return Dispatch::Host(HealthEffect::CancelProbe(probe));
            };
            plugins.cancel_probe(
                &TargetHandle {
                    id: id.clone(),
                    generation: probe.key.generation,
                },
                probe.id,
            );
            Dispatch::Applied
        }
        HealthEffect::Resumed => Dispatch::Host(effect),
    }
}

/// Probe and dispatcher facts are distinct from an individual action result.
pub fn observe_probe_event(
    manager: &mut HealthManager,
    event: &RuntimeEvent,
    clock: &dyn Clock,
    rng: &mut dyn Jitter,
) -> bool {
    let (target, id, result) = match event {
        RuntimeEvent::Probe { target, id, result } => (target, *id, outcome(*result)),
        RuntimeEvent::ProbeInterrupted { target, id } => (target, *id, Outcome::Deferred),
        _ => return false,
    };
    manager.finish_probe(&ComponentKey::from(target), id, result, None, clock, rng);
    true
}

pub fn observe_lifecycle(
    manager: &mut HealthManager,
    event: &RuntimeEvent,
    clock: &dyn Clock,
    rng: &mut dyn Jitter,
) {
    use fl_engine::targets::LifecycleResult;
    if let RuntimeEvent::Lifecycle { target, result } = event {
        let key = ComponentKey::from(target);
        match result {
            LifecycleResult::Setup(Err(fault)) => {
                let evidence = if fault.kind == FaultKind::Rejected {
                    Outcome::Blocked
                } else {
                    outcome(Err(*fault))
                };
                manager.observe(&key, HealthEvidence::Passive, evidence, clock, rng);
            }
            LifecycleResult::Setup(Ok(())) => manager.request_check(&key, clock, rng),
            LifecycleResult::Retiring | LifecycleResult::Teardown(_) => {}
        }
    }
}

pub fn observe_action(
    manager: &mut HealthManager,
    target: &TargetHandle,
    completion: &ExecutionCompletion,
    clock: &dyn Clock,
    rng: &mut dyn Jitter,
) {
    match completion {
        ExecutionCompletion::Finished(result) if result.generation == target.generation => {
            let outcome = match result.outcome {
                ExecutionOutcome::Success => Outcome::Success,
                ExecutionOutcome::Failed(fault) => outcome(Err(fault)),
            };
            manager.finish_action(
                target,
                result.execution_id,
                outcome,
                Some(result.latency),
                clock,
                rng,
            );
        }
        ExecutionCompletion::Cancelled {
            generation,
            execution_id,
            ..
        } if *generation == target.generation => {
            abandon_action(manager, target, *execution_id, clock, rng);
        }
        _ => {}
    }
}

/// A dropped execution can release the half-open trial without recording a failure.
pub fn abandon_action(
    manager: &mut HealthManager,
    target: &TargetHandle,
    execution: ExecutionId,
    clock: &dyn Clock,
    rng: &mut dyn Jitter,
) {
    manager.finish_action(target, execution, Outcome::Deferred, None, clock, rng);
}

fn outcome(result: Result<(), PluginFault>) -> Outcome {
    match result {
        Ok(()) => Outcome::Success,
        Err(fault) => match fault.kind {
            FaultKind::Transport | FaultKind::Timeout => Outcome::TransientFailure,
            FaultKind::Auth => Outcome::Blocked,
            FaultKind::Rejected
            | FaultKind::Busy
            | FaultKind::Unsupported
            | FaultKind::Protocol
            | FaultKind::Panic => Outcome::Deferred,
        },
    }
}

#[cfg(test)]
mod tests;
