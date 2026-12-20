use super::{Circuit, HealthManager};
use crate::problems::{
    NETWORK_OFFLINE, Observation, ProblemKey, ProblemRegistry, RegistryFault, ResolutionEvidence,
};
use crate::projection::DependencyIndex;
use fl_domain::diagnostics::{HealthState, ProblemCode, Recovery, Remedy, Severity, Subject};
use fl_domain::ids::{IdSource, ProblemId};
use fl_domain::time::Clock;

const DEGRADED: (ProblemCode, Severity) = (ProblemCode("target.degraded"), Severity::Warning);
const UNAVAILABLE: (ProblemCode, Severity) = (ProblemCode("target.unavailable"), Severity::Error);

impl HealthManager {
    /// Update existing episodes only when their evidence changes the policy
    /// projected to users. Reuse the established chain and cause logic.
    pub fn reconcile_problems(
        &mut self,
        registry: &mut ProblemRegistry,
        dependencies: &DependencyIndex,
        clock: &dyn Clock,
        ids: &mut (impl IdSource + ?Sized),
    ) -> Result<(), RegistryFault> {
        let network = if !self.confirmed_outages.is_empty() {
            let mut observed = Observation::new(NETWORK_OFFLINE, Subject::Network);
            observed.recovery = Recovery::Automatic;
            observed.retryable = true;
            observed.actions = vec![Remedy::Retry, Remedy::OpenSettings];
            Some(raise_if_changed(registry, observed, clock, ids)?)
        } else {
            resolve(
                registry,
                NETWORK_OFFLINE.0,
                &Subject::Network,
                ResolutionEvidence::Recovered,
                clock,
            );
            None
        };

        // Removed subjects must stop contributing to dependents or tray health.
        let removed: Vec<_> = registry
            .active()
            .filter(|problem| problem.code == DEGRADED.0 || problem.code == UNAVAILABLE.0)
            .filter(|problem| !self.components.contains_key(&problem.subject))
            .map(|problem| (problem.code, problem.subject.clone()))
            .collect();
        for (code, subject) in removed {
            resolve(
                registry,
                code,
                &subject,
                ResolutionEvidence::ComponentRemoved,
                clock,
            );
        }

        for component in self.components.values_mut() {
            let subject = &component.key.subject;
            if matches!(subject, Subject::Target(_)) {
                let state = component.state();
                let diagnostic = match state {
                    HealthState::Degraded => Some(DEGRADED),
                    HealthState::Blocked | HealthState::Unavailable => Some(UNAVAILABLE),
                    _ => None,
                };
                if let Some(diagnostic) = diagnostic {
                    let mut observed = Observation::new(diagnostic, subject.clone());
                    let blocked = component.circuit == Circuit::Blocked;
                    observed.retryable = !blocked;
                    observed.recovery = if blocked {
                        Recovery::AfterConfigChange
                    } else {
                        Recovery::Automatic
                    };
                    observed.cause = network
                        .filter(|_| self.confirmed_outages.contains(&component.route) && !blocked);
                    observed.actions = if blocked {
                        vec![Remedy::OpenSettings]
                    } else {
                        vec![Remedy::Retry]
                    };
                    raise_if_changed(registry, observed, clock, ids)?;
                    let displaced = if diagnostic == DEGRADED {
                        UNAVAILABLE.0
                    } else {
                        DEGRADED.0
                    };
                    resolve(
                        registry,
                        displaced,
                        subject,
                        ResolutionEvidence::Recovered,
                        clock,
                    );
                } else if matches!(
                    state,
                    HealthState::Healthy | HealthState::Disabled | HealthState::Waiting
                ) {
                    let evidence = if state == HealthState::Healthy {
                        ResolutionEvidence::Recovered
                    } else {
                        ResolutionEvidence::ComponentRemoved
                    };
                    resolve(registry, DEGRADED.0, subject, evidence, clock);
                    resolve(registry, UNAVAILABLE.0, subject, evidence, clock);
                }
            }

            component.health.problems = registry
                .active()
                .filter(|problem| problem.subject == *subject)
                .map(|problem| problem.id)
                .collect();
        }

        let states = self
            .components
            .iter()
            .map(|(subject, component)| (subject.clone(), component.state()))
            .collect();
        let chain_health = dependencies.assess(&states);
        chain_health.reconcile_no_working_chains(registry, clock.utc_now(), ids)
    }
}

fn raise_if_changed(
    registry: &mut ProblemRegistry,
    observed: Observation,
    clock: &dyn Clock,
    ids: &mut (impl IdSource + ?Sized),
) -> Result<ProblemId, RegistryFault> {
    if let Some(active) = registry.get(&observed.key)
        && active.cause == observed.cause
        && active.retryable == observed.retryable
        && active.recovery == observed.recovery
    {
        return Ok(active.id);
    }
    registry.raise(observed, clock.utc_now(), ids)
}

fn resolve(
    registry: &mut ProblemRegistry,
    code: ProblemCode,
    subject: &Subject,
    evidence: ResolutionEvidence,
    clock: &dyn Clock,
) {
    let key = ProblemKey {
        code,
        subject: subject.clone(),
    };
    if let Some(problem) = registry.get(&key) {
        registry.resolve(&key, problem.id, evidence, clock.utc_now());
    }
}
