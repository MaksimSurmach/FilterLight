use fl_domain::{
    diagnostics::{
        Lifecycle, Problem, ProblemCode, Recovery, Remedy, SafeParams, Severity, Subject,
    },
    ids::{IdSource, ProblemId},
};
use std::{
    collections::{BTreeMap, VecDeque},
    time::SystemTime,
};

pub const HISTORY_LIMIT: usize = 500;
pub const NETWORK_OFFLINE: (ProblemCode, Severity) =
    (ProblemCode("network.offline"), Severity::Error);
pub const CORE_NO_WORKING_CHAINS: (ProblemCode, Severity) =
    (ProblemCode("core.no_working_chains"), Severity::Critical);

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct ProblemKey {
    pub code: ProblemCode,
    pub subject: Subject,
}

pub struct Observation {
    pub key: ProblemKey,
    pub severity: Severity,
    pub retryable: bool,
    pub recovery: Recovery,
    pub next_retry_at: Option<SystemTime>,
    pub cause: Option<ProblemId>,
    pub details: SafeParams,
    pub actions: Vec<Remedy>,
    pub diagnostic_id: Option<String>,
}

impl Observation {
    pub fn new((code, severity): (ProblemCode, Severity), subject: Subject) -> Self {
        Self {
            key: ProblemKey { code, subject },
            severity,
            retryable: false,
            recovery: Recovery::None,
            next_retry_at: None,
            cause: None,
            details: SafeParams::new(),
            actions: Vec::new(),
            diagnostic_id: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AckResult {
    Acknowledged,
    AlreadyAcknowledged,
    NotActive,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResolutionEvidence {
    Recovered,
    ComponentRemoved,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum RegistryFault {
    #[error("no problem episode identifier is available")]
    IdExhausted,
    #[error("the problem episode identifier is already in use")]
    DuplicateId,
}

/// Owned by the core loop. Each reporting component uses its typed subject as part of the key.
#[derive(Default)]
pub struct ProblemRegistry {
    active: BTreeMap<ProblemKey, ActiveEpisode>,
    history: VecDeque<Problem>,
    discarded_history: u64,
}

struct ActiveEpisode {
    problem: Problem,
    last_critical_transition: u64,
}

impl ProblemRegistry {
    pub fn active(&self) -> impl ExactSizeIterator<Item = &Problem> {
        self.active.values().map(|episode| &episode.problem)
    }

    pub(crate) fn notification_candidates(&self) -> impl Iterator<Item = (&Problem, u64)> {
        self.active
            .values()
            .map(|episode| (&episode.problem, episode.last_critical_transition))
    }

    /// Oldest to newest by resolution order.
    pub fn history(&self) -> impl ExactSizeIterator<Item = &Problem> {
        self.history.iter()
    }

    pub fn discarded_history(&self) -> u64 {
        self.discarded_history
    }

    pub fn get(&self, key: &ProblemKey) -> Option<&Problem> {
        self.active.get(key).map(|episode| &episode.problem)
    }

    pub fn raise(
        &mut self,
        observation: Observation,
        now: SystemTime,
        ids: &mut (impl IdSource + ?Sized),
    ) -> Result<ProblemId, RegistryFault> {
        if let Some(episode) = self.active.get_mut(&observation.key) {
            let problem = &mut episode.problem;
            problem.occurrences = problem.occurrences.saturating_add(1);
            if observation.severity > problem.severity {
                problem.acknowledged_at = None;
                if observation.severity == Severity::Critical {
                    episode.last_critical_transition = problem.occurrences;
                }
            }
            problem.last_seen = problem.last_seen.max(now);
            problem.severity = observation.severity;
            problem.retryable = observation.retryable;
            problem.recovery = observation.recovery;
            problem.next_retry_at = observation.next_retry_at;
            problem.cause = observation.cause;
            problem.details = observation.details;
            problem.actions = observation.actions;
            problem.diagnostic_id = observation.diagnostic_id;
            return Ok(problem.id);
        }

        let id = ProblemId(ids.next_id().ok_or(RegistryFault::IdExhausted)?);
        if self.active().chain(&self.history).any(|p| p.id == id) {
            return Err(RegistryFault::DuplicateId);
        }

        let problem = Problem {
            id,
            code: observation.key.code,
            severity: observation.severity,
            subject: observation.key.subject.clone(),
            lifecycle: Lifecycle::Active,
            first_seen: now,
            last_seen: now,
            occurrences: 1,
            resolved_at: None,
            acknowledged_at: None,
            retryable: observation.retryable,
            recovery: observation.recovery,
            next_retry_at: observation.next_retry_at,
            cause: observation.cause,
            impact: Vec::new(),
            details: observation.details,
            actions: observation.actions,
            diagnostic_id: observation.diagnostic_id,
        };
        self.active.insert(
            observation.key,
            ActiveEpisode {
                problem,
                last_critical_transition: u64::from(observation.severity == Severity::Critical),
            },
        );
        Ok(id)
    }

    pub fn acknowledge(&mut self, id: ProblemId, now: SystemTime) -> AckResult {
        let Some(problem) = self
            .active
            .values_mut()
            .map(|episode| &mut episode.problem)
            .find(|problem| problem.id == id)
        else {
            return AckResult::NotActive;
        };
        if problem.acknowledged_at.is_some() {
            return AckResult::AlreadyAcknowledged;
        }
        problem.acknowledged_at = Some(problem.last_seen.max(now));
        AckResult::Acknowledged
    }

    /// The episode ID protects a replacement episode against a late recovery result.
    pub fn resolve(
        &mut self,
        key: &ProblemKey,
        episode: ProblemId,
        _evidence: ResolutionEvidence,
        now: SystemTime,
    ) -> bool {
        if self.get(key).is_none_or(|problem| problem.id != episode) {
            return false;
        }
        let Some(ActiveEpisode { mut problem, .. }) = self.active.remove(key) else {
            return false;
        };
        problem.lifecycle = Lifecycle::Resolved;
        problem.resolved_at = Some(problem.last_seen.max(now));
        problem.next_retry_at = None;
        if self.history.len() == HISTORY_LIMIT {
            self.history.pop_front();
            self.discarded_history = self.discarded_history.saturating_add(1);
        }
        self.history.push_back(problem);
        true
    }
}
