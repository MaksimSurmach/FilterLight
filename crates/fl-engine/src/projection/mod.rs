use crate::problems::{
    CORE_NO_WORKING_CHAINS, Observation, ProblemKey, ProblemRegistry, RegistryFault,
    ResolutionEvidence,
};
use fl_domain::{
    diagnostics::{HealthState, Problem, Recovery, Remedy, Severity, Subject},
    ids::{IdSource, PipelineId, ProblemId},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::SystemTime,
};

/// One applicable path from a game source to an action. A pipeline can have several paths.
pub struct Chain {
    pub pipeline: PipelineId,
    pub dependencies: BTreeSet<Subject>,
}

/// Built from one configuration snapshot. Disabled pipelines and routes are omitted by the caller.
#[derive(Default)]
pub struct DependencyIndex {
    chains: Vec<Chain>,
    dependents: BTreeMap<Subject, BTreeSet<PipelineId>>,
}

pub struct ChainHealth {
    pipelines: BTreeMap<PipelineId, HealthState>,
    overall: HealthState,
}

impl ChainHealth {
    pub fn pipelines(&self) -> &BTreeMap<PipelineId, HealthState> {
        &self.pipelines
    }

    pub fn overall(&self) -> HealthState {
        self.overall
    }

    /// Lack of evidence or a normal wait never closes a confirmed all-chains failure.
    pub fn reconcile_no_working_chains(
        &self,
        registry: &mut ProblemRegistry,
        now: SystemTime,
        ids: &mut (impl IdSource + ?Sized),
    ) -> Result<(), RegistryFault> {
        let key = ProblemKey {
            code: CORE_NO_WORKING_CHAINS.0,
            subject: Subject::Core,
        };
        let active = registry.get(&key).map(|problem| problem.id);
        if self.overall == HealthState::Unavailable && active.is_none() {
            let mut observed = Observation::new(CORE_NO_WORKING_CHAINS, Subject::Core);
            observed.recovery = Recovery::Automatic;
            observed.actions = vec![Remedy::OpenSettings, Remedy::CopyDiagnostics];
            registry.raise(observed, now, ids)?;
        }

        let recovery = if self.pipelines.is_empty() {
            Some(ResolutionEvidence::ComponentRemoved)
        } else if matches!(self.overall, HealthState::Healthy | HealthState::Degraded) {
            Some(ResolutionEvidence::Recovered)
        } else {
            None
        };
        if let (Some(episode), Some(evidence)) = (active, recovery) {
            registry.resolve(&key, episode, evidence, now);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TrayProblemView {
    pub severity: Option<Severity>,
    pub active_problems: usize,
}

/// The reliability portion of AppView. Composition supplies the other application domains.
pub struct AppProblemView {
    pub state: HealthState,
    pub severity: Option<Severity>,
    pub problems: Vec<Problem>,
}

impl AppProblemView {
    pub fn tray(&self) -> TrayProblemView {
        TrayProblemView {
            severity: self.severity,
            active_problems: self.problems.len(),
        }
    }
}

impl DependencyIndex {
    pub fn new(chains: impl IntoIterator<Item = Chain>) -> Self {
        let mut index = Self::default();
        for chain in chains {
            let own_subject = Subject::Pipeline(chain.pipeline.clone());
            for subject in chain
                .dependencies
                .iter()
                .chain(std::iter::once(&own_subject))
            {
                index
                    .dependents
                    .entry(subject.clone())
                    .or_default()
                    .insert(chain.pipeline.clone());
            }
            index.chains.push(chain);
        }
        index
    }

    pub fn assess(&self, components: &BTreeMap<Subject, HealthState>) -> ChainHealth {
        let mut by_pipeline: BTreeMap<PipelineId, Alternatives> = BTreeMap::new();
        let mut overall = Alternatives::default();

        for chain in &self.chains {
            let readiness = chain
                .dependencies
                .iter()
                .map(|subject| {
                    components
                        .get(subject)
                        .copied()
                        .unwrap_or(HealthState::Unknown)
                        .into()
                })
                .max()
                .unwrap_or(Readiness::Unknown);
            overall.observe(readiness);
            by_pipeline
                .entry(chain.pipeline.clone())
                .or_default()
                .observe(readiness);
        }

        ChainHealth {
            pipelines: by_pipeline
                .into_iter()
                .map(|(pipeline, alternatives)| (pipeline, alternatives.health()))
                .collect(),
            overall: overall.health(),
        }
    }

    pub fn project(&self, health: &ChainHealth, registry: &ProblemRegistry) -> AppProblemView {
        let active: BTreeMap<_, _> = registry
            .active()
            .map(|problem| (problem.id, problem))
            .collect();
        let mut impact = BTreeMap::<ProblemId, BTreeSet<PipelineId>>::new();
        for problem in active.values() {
            if problem.code == CORE_NO_WORKING_CHAINS.0 && problem.subject == Subject::Core {
                impact
                    .entry(problem.id)
                    .or_default()
                    .extend(health.pipelines.keys().cloned());
            }
            let Some(dependents) = self.dependents.get(&problem.subject) else {
                continue;
            };
            let mut ancestor = Some(problem.id);
            let mut visited = BTreeSet::new();
            while let Some(id) = ancestor {
                let Some(current) = active.get(&id).filter(|_| visited.insert(id)) else {
                    break;
                };
                impact
                    .entry(id)
                    .or_default()
                    .extend(dependents.iter().cloned());
                ancestor = current.cause;
            }
        }

        let severity = active.values().map(|problem| problem.severity).max();
        let problems = active
            .into_values()
            .map(|problem| {
                let mut projected = problem.clone();
                if let Some(pipelines) = impact.remove(&problem.id) {
                    projected.impact = pipelines.into_iter().collect();
                }
                projected
            })
            .collect();

        AppProblemView {
            state: health.overall,
            severity,
            problems,
        }
    }
}

/// Highest applicable readiness limitation wins along one serial path.
#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
enum Readiness {
    Ready,
    Degraded,
    Starting,
    Waiting,
    Unknown,
    Down,
}

impl From<HealthState> for Readiness {
    fn from(state: HealthState) -> Self {
        match state {
            HealthState::Healthy => Self::Ready,
            HealthState::Degraded => Self::Degraded,
            HealthState::Starting => Self::Starting,
            HealthState::Waiting => Self::Waiting,
            HealthState::Unknown => Self::Unknown,
            HealthState::Disabled | HealthState::Unavailable | HealthState::Blocked => Self::Down,
        }
    }
}

#[derive(Default)]
struct Alternatives {
    best: Option<Readiness>,
    worst: Option<Readiness>,
}

impl Alternatives {
    fn observe(&mut self, readiness: Readiness) {
        self.best = Some(self.best.map_or(readiness, |best| best.min(readiness)));
        self.worst = Some(self.worst.map_or(readiness, |worst| worst.max(readiness)));
    }

    fn health(&self) -> HealthState {
        match self.best {
            Some(Readiness::Ready) if self.worst == self.best => HealthState::Healthy,
            Some(Readiness::Ready | Readiness::Degraded) => HealthState::Degraded,
            Some(Readiness::Starting) => HealthState::Starting,
            Some(Readiness::Waiting) | None => HealthState::Waiting,
            Some(Readiness::Unknown) => HealthState::Unknown,
            Some(Readiness::Down) => HealthState::Unavailable,
        }
    }
}
