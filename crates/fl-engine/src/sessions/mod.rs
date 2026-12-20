//! Process lifetimes and asynchronous source verification, owned by the core actor.
mod paths;

pub use paths::{ConfirmedExecutables, ConfirmedPathError};

use fl_domain::diagnostics::{ProblemCode, Severity};
use fl_domain::host::{
    HostCommand, HostCompletion, HostFault, HostReply, HostRequest, ProcessFacts, SubmitFault,
};
use fl_domain::ids::{Game, OperationId, SessionId};
use fl_domain::time::MonoTime;
use paths::normalize;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::num::NonZeroU32;
use std::time::{Duration, SystemTime};

pub const VERIFY_TIMEOUT: Duration = Duration::from_millis(200);
pub const MAX_PENDING_VERIFY: usize = 32;
const MAX_RETIRED_SESSIONS: usize = 4096;
const PERSISTENT_INFO_FAILURES: u8 = 3;

pub struct ProcessSnapshot {
    /// Time at which enumeration began, before any individual PID lookup.
    pub started_at: SystemTime,
    pub processes: Vec<ProcessFacts>,
    pub uninspected_pids: BTreeSet<NonZeroU32>,
}

pub enum OpenOrigin {
    CloudFiles {
        pid: Option<NonZeroU32>,
        process_start_time: Option<SystemTime>,
        executable_path: Option<String>,
    },
    Oplock,
}

pub struct SourceOrigin {
    pub game: Game,
    /// Host timestamp at the open observation, before an asynchronous lookup.
    pub observed_at: Option<SystemTime>,
    pub detector: OpenOrigin,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VerifiedSession {
    pub game: Game,
    pub id: SessionId,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AttributionConfidence {
    High,
    Low,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VerifyDrop {
    ForeignProcess,
    GameNotRunning,
    AmbiguousSession,
    SessionEnded,
    StaleProcess,
    ProcessInfoUnavailable,
    Timeout,
    Capacity,
}

impl VerifyDrop {
    pub const fn code(self) -> &'static str {
        match self {
            Self::ForeignProcess => "foreign_process",
            Self::GameNotRunning => "game_not_running",
            Self::AmbiguousSession => "ambiguous_session",
            Self::SessionEnded => "session_ended",
            Self::StaleProcess => "stale_process",
            Self::ProcessInfoUnavailable => "process_info_unavailable",
            Self::Timeout => "process_verify_timeout",
            Self::Capacity => "process_verify_capacity",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PendingVerify {
    pub id: OperationId,
    pub deadline: MonoTime,
}

#[derive(Debug, Eq, PartialEq)]
pub enum VerifyDecision<T> {
    Accepted {
        session: VerifiedSession,
        confidence: AttributionConfidence,
        payload: T,
    },
    Pending(PendingVerify),
    Dropped {
        reason: VerifyDrop,
        payload: T,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SessionProblem {
    WatcherFailed,
    ProcessInfoUnavailable(Game),
}

impl SessionProblem {
    pub const fn diagnostic(self) -> (ProblemCode, Severity) {
        match self {
            Self::WatcherFailed => (
                ProblemCode("source.process_watcher_failed"),
                Severity::Error,
            ),
            Self::ProcessInfoUnavailable(_) => (
                ProblemCode("source.process_info_unavailable"),
                Severity::Warning,
            ),
        }
    }
}

#[derive(Debug, Eq, PartialEq)]
pub enum SessionEffect<T> {
    Started(VerifiedSession),
    /// The actor clears session-owned context, windows and queued intents for
    /// this exact lifetime. Pending verifications are purged here.
    Ended(VerifiedSession),
    Verification(VerifyDecision<T>),
    Raise(SessionProblem),
    Resolve(SessionProblem),
}

struct Running {
    session: VerifiedSession,
    observed_at: SystemTime,
    path: String,
    confirmed: bool,
}

struct Pending<T> {
    request: PendingVerify,
    game: Game,
    pid: NonZeroU32,
    expected_start: Option<SystemTime>,
    observed_at: Option<SystemTime>,
    reported_path: Option<String>,
    payload: T,
}

struct LookupClue {
    game: Game,
    pid: NonZeroU32,
    expected_start: Option<SystemTime>,
    observed_at: Option<SystemTime>,
    reported_path: Option<String>,
}

/// Single-owner session state. The payload is returned exactly once on a
/// terminal verification decision, including timeout and exact session exit.
pub struct Sessions<T> {
    installations: ConfirmedExecutables,
    running: BTreeMap<NonZeroU32, Running>,
    retired: VecDeque<SessionId>,
    pending: BTreeMap<OperationId, Pending<T>>,
    last_snapshot: Option<SystemTime>,
    watcher_failed: bool,
    snapshot_incomplete: bool,
    lookup_failures: BTreeMap<Game, u8>,
}

impl<T> Sessions<T> {
    pub fn new(installations: ConfirmedExecutables) -> Self {
        Self {
            installations,
            running: BTreeMap::new(),
            retired: VecDeque::new(),
            pending: BTreeMap::new(),
            last_snapshot: None,
            watcher_failed: false,
            snapshot_incomplete: false,
            lookup_failures: BTreeMap::new(),
        }
    }

    /// Keep confirmed sessions across detector restarts. A path removed from
    /// the allowlist loses trust immediately, even before the next process poll.
    pub fn reconfigure(&mut self, installations: ConfirmedExecutables) -> Vec<SessionEffect<T>> {
        self.installations = installations;
        let mut effects = Vec::new();
        self.running.retain(|_, entry| {
            if self.installations.game(&entry.path) == Some(entry.session.game) {
                return true;
            }
            effects.push(SessionEffect::Ended(entry.session));
            false
        });
        effects
    }

    pub fn session(&self, pid: NonZeroU32) -> Option<VerifiedSession> {
        self.running
            .get(&pid)
            .filter(|entry| entry.confirmed)
            .map(|entry| entry.session)
    }

    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }

    pub fn next_deadline(&self) -> Option<MonoTime> {
        self.pending
            .values()
            .map(|pending| pending.request.deadline)
            .min()
    }

    /// The submission adapter reserves Q1-control completion capacity before
    /// forwarding the nonblocking HostRequest to the host.
    pub fn verify_origin(
        &mut self,
        origin: SourceOrigin,
        payload: T,
        now: MonoTime,
        submit: impl FnOnce(HostRequest) -> Result<OperationId, SubmitFault>,
    ) -> Vec<SessionEffect<T>> {
        let mut effects = self.advance(now);
        let OpenOrigin::CloudFiles {
            pid,
            process_start_time,
            executable_path,
        } = origin.detector
        else {
            effects.push(SessionEffect::Verification(
                match self.resolve_oplock(origin.game) {
                    Ok(session) => VerifyDecision::Accepted {
                        session,
                        confidence: AttributionConfidence::Low,
                        payload,
                    },
                    Err(reason) => VerifyDecision::Dropped { reason, payload },
                },
            ));
            return effects;
        };
        let Some(pid) = pid else {
            self.info_failure(origin.game, &mut effects);
            return finish_drop(effects, payload, VerifyDrop::ProcessInfoUnavailable);
        };
        if process_start_time
            .zip(origin.observed_at)
            .is_some_and(|(start, observed)| start > observed)
        {
            return finish_drop(effects, payload, VerifyDrop::StaleProcess);
        }
        let reported_path = executable_path.as_deref().and_then(normalize);
        if executable_path.is_some()
            && reported_path
                .as_ref()
                .and_then(|path| self.installations.game(path))
                != Some(origin.game)
        {
            return finish_drop(effects, payload, VerifyDrop::ForeignProcess);
        }

        let clue = LookupClue {
            game: origin.game,
            pid,
            expected_start: process_start_time,
            observed_at: origin.observed_at,
            reported_path,
        };
        match self.check_known(&clue) {
            Ok(Some(session)) => {
                effects.push(SessionEffect::Verification(VerifyDecision::Accepted {
                    session,
                    confidence: AttributionConfidence::High,
                    payload,
                }));
                return effects;
            }
            Err(reason) => return finish_drop(effects, payload, reason),
            Ok(None) => {}
        }

        if clue.expected_start.is_none() && clue.observed_at.is_none() {
            self.info_failure(origin.game, &mut effects);
            return finish_drop(effects, payload, VerifyDrop::ProcessInfoUnavailable);
        }
        if self.pending.len() >= MAX_PENDING_VERIFY || now.after(VERIFY_TIMEOUT) == now {
            return finish_drop(effects, payload, VerifyDrop::Capacity);
        }

        // If a known lifetime was already present when this event was observed,
        // retain that expectation across an exit or PID reuse during lookup.
        let expected_start = clue.expected_start.or_else(|| {
            self.running
                .get(&pid)
                .map(|entry| entry.session.id.process_start_time)
                .filter(|start| clue.observed_at.is_some_and(|observed| *start <= observed))
        });
        let deadline = now.after(VERIFY_TIMEOUT);
        let id = match submit(HostRequest {
            command: HostCommand::LookupProcess(pid),
            deadline,
        }) {
            Ok(id) if !self.pending.contains_key(&id) => id,
            Err(SubmitFault::Busy | SubmitFault::Stopping) => {
                return finish_drop(effects, payload, VerifyDrop::Capacity);
            }
            Ok(_) | Err(SubmitFault::Unavailable) => {
                self.info_failure(origin.game, &mut effects);
                return finish_drop(effects, payload, VerifyDrop::ProcessInfoUnavailable);
            }
        };
        let request = PendingVerify { id, deadline };
        self.pending.insert(
            id,
            Pending {
                request,
                game: origin.game,
                pid,
                expected_start,
                observed_at: clue.observed_at,
                reported_path: clue.reported_path,
                payload,
            },
        );
        effects.push(SessionEffect::Verification(VerifyDecision::Pending(
            request,
        )));
        effects
    }

    pub fn complete_lookup(
        &mut self,
        completion: HostCompletion,
        now: MonoTime,
        observed_at: SystemTime,
    ) -> Vec<SessionEffect<T>> {
        let Some(pending) = self.pending.remove(&completion.id) else {
            return Vec::new();
        };
        let mut effects = Vec::new();
        if now >= pending.request.deadline {
            self.info_failure(pending.game, &mut effects);
            return finish_drop(effects, pending.payload, VerifyDrop::Timeout);
        }

        let facts = match completion.result {
            Ok(HostReply::Process(facts)) if facts.session.pid == pending.pid => facts,
            Err(HostFault::Missing) => {
                return finish_drop(effects, pending.payload, VerifyDrop::GameNotRunning);
            }
            Err(HostFault::Cancelled) => {
                return finish_drop(effects, pending.payload, VerifyDrop::ProcessInfoUnavailable);
            }
            Err(HostFault::Timeout) => {
                self.info_failure(pending.game, &mut effects);
                return finish_drop(effects, pending.payload, VerifyDrop::Timeout);
            }
            _ => {
                self.info_failure(pending.game, &mut effects);
                return finish_drop(effects, pending.payload, VerifyDrop::ProcessInfoUnavailable);
            }
        };
        let path = normalize(&facts.executable_path);
        if path.is_none() {
            self.info_failure(pending.game, &mut effects);
            return finish_drop(effects, pending.payload, VerifyDrop::ProcessInfoUnavailable);
        }
        self.info_success(pending.game, &mut effects);

        let same_identity = pending.expected_start.map_or_else(
            || {
                pending
                    .observed_at
                    .is_some_and(|observed| facts.session.process_start_time <= observed)
            },
            |expected| expected == facts.session.process_start_time,
        );
        let session = self.observe_process(facts, observed_at, &mut effects);
        if !same_identity {
            return finish_drop(effects, pending.payload, VerifyDrop::StaleProcess);
        }
        if pending.reported_path.is_some() && pending.reported_path != path {
            return finish_drop(effects, pending.payload, VerifyDrop::ForeignProcess);
        }
        let Some(session) = session else {
            let reason = if path.as_ref().and_then(|path| self.installations.game(path))
                == Some(pending.game)
            {
                VerifyDrop::StaleProcess
            } else {
                VerifyDrop::ForeignProcess
            };
            return finish_drop(effects, pending.payload, reason);
        };
        if session.game != pending.game {
            return finish_drop(effects, pending.payload, VerifyDrop::ForeignProcess);
        }
        effects.push(SessionEffect::Verification(VerifyDecision::Accepted {
            session,
            confidence: AttributionConfidence::High,
            payload: pending.payload,
        }));
        effects
    }

    pub fn advance(&mut self, now: MonoTime) -> Vec<SessionEffect<T>> {
        let mut effects = Vec::new();
        let due: Vec<_> = self
            .pending
            .iter()
            .filter(|(_, pending)| pending.request.deadline <= now)
            .map(|(&id, _)| id)
            .collect();
        for id in due {
            if let Some(pending) = self.pending.remove(&id) {
                self.info_failure(pending.game, &mut effects);
                effects.push(SessionEffect::Verification(VerifyDecision::Dropped {
                    reason: VerifyDrop::Timeout,
                    payload: pending.payload,
                }));
            }
        }
        effects
    }

    pub fn observed_start(
        &mut self,
        facts: ProcessFacts,
        observed_at: SystemTime,
    ) -> Vec<SessionEffect<T>> {
        let mut effects = Vec::new();
        self.observe_process(facts, observed_at, &mut effects);
        effects
    }

    pub fn observed_exit(&mut self, session: SessionId) -> Vec<SessionEffect<T>> {
        let mut effects = Vec::new();
        self.end_session(session, &mut effects);
        effects
    }

    pub fn watcher_failed(&mut self) -> Vec<SessionEffect<T>> {
        if self.watcher_failed {
            return Vec::new();
        }
        self.watcher_failed = true;
        for entry in self.running.values_mut() {
            entry.confirmed = false;
        }
        vec![SessionEffect::Raise(SessionProblem::WatcherFailed)]
    }

    /// Reconcile a complete poll without turning inaccessible or newly
    /// observed processes into exits.
    pub fn reconcile(&mut self, snapshot: ProcessSnapshot) -> Vec<SessionEffect<T>> {
        if self
            .last_snapshot
            .is_some_and(|last| snapshot.started_at < last)
        {
            return Vec::new();
        }
        self.last_snapshot = Some(snapshot.started_at);
        self.snapshot_incomplete = !snapshot.uninspected_pids.is_empty();
        let mut effects = Vec::new();
        if std::mem::take(&mut self.watcher_failed) {
            effects.push(SessionEffect::Resolve(SessionProblem::WatcherFailed));
        }

        let observed: BTreeSet<_> = snapshot
            .processes
            .iter()
            .map(|process| process.session.pid)
            .collect();
        for process in snapshot.processes {
            self.observe_process(process, snapshot.started_at, &mut effects);
        }
        let mut exited = Vec::new();
        for (&pid, entry) in &mut self.running {
            if observed.contains(&pid)
                || entry.observed_at > snapshot.started_at
                || entry.session.id.process_start_time > snapshot.started_at
            {
                continue;
            }
            if snapshot.uninspected_pids.contains(&pid) {
                entry.confirmed = false;
            } else {
                exited.push(entry.session.id);
            }
        }
        for session in exited {
            self.end_session(session, &mut effects);
        }
        effects
    }

    fn check_known(&self, clue: &LookupClue) -> Result<Option<VerifiedSession>, VerifyDrop> {
        let Some(start) = clue.expected_start else {
            return Ok(None);
        };
        let session = SessionId {
            pid: clue.pid,
            process_start_time: start,
        };
        if self.retired.contains(&session) {
            return Err(VerifyDrop::SessionEnded);
        }
        let Some(current) = self.running.get(&clue.pid) else {
            return Ok(None);
        };
        if start < current.session.id.process_start_time {
            return Err(VerifyDrop::StaleProcess);
        }
        if start == current.session.id.process_start_time {
            if current.session.game != clue.game
                || clue
                    .reported_path
                    .as_ref()
                    .is_some_and(|path| *path != current.path)
            {
                return Err(VerifyDrop::ForeignProcess);
            }
            if current.confirmed {
                return Ok(Some(current.session));
            }
        }
        Ok(None)
    }

    fn resolve_oplock(&self, game: Game) -> Result<VerifiedSession, VerifyDrop> {
        let mut candidates = self
            .running
            .values()
            .filter(|entry| entry.session.game == game);
        let first = candidates.next();
        if candidates.next().is_some() {
            return Err(VerifyDrop::AmbiguousSession);
        }
        if self.watcher_failed
            || self.snapshot_incomplete
            || first.is_some_and(|entry| !entry.confirmed)
        {
            return Err(VerifyDrop::ProcessInfoUnavailable);
        }
        first
            .map(|entry| entry.session)
            .ok_or(VerifyDrop::GameNotRunning)
    }

    fn observe_process(
        &mut self,
        facts: ProcessFacts,
        observed_at: SystemTime,
        effects: &mut Vec<SessionEffect<T>>,
    ) -> Option<VerifiedSession> {
        let id = facts.session;
        if self.retired.contains(&id) {
            return None;
        }
        let path = normalize(&facts.executable_path);
        let game = path.as_ref().and_then(|path| self.installations.game(path));
        if let Some(current) = self.running.get_mut(&id.pid) {
            if id.process_start_time < current.session.id.process_start_time {
                return None;
            }
            if current.session.id == id {
                if game != Some(current.session.game) || path.as_ref() != Some(&current.path) {
                    if observed_at >= current.observed_at {
                        current.observed_at = observed_at;
                        current.confirmed = false;
                    }
                    return None;
                }
                if observed_at >= current.observed_at {
                    current.observed_at = observed_at;
                    current.confirmed = true;
                }
                let session = current.confirmed.then_some(current.session);
                if let Some(session) = session {
                    self.info_success(session.game, effects);
                }
                return session;
            }
            let previous = current.session.id;
            self.end_session(previous, effects);
        }

        let session = VerifiedSession { game: game?, id };
        self.running.insert(
            id.pid,
            Running {
                session,
                observed_at,
                path: path?,
                confirmed: true,
            },
        );
        self.info_success(session.game, effects);
        effects.push(SessionEffect::Started(session));
        Some(session)
    }

    fn end_session(&mut self, id: SessionId, effects: &mut Vec<SessionEffect<T>>) {
        if !self.retired.contains(&id) {
            if self.retired.len() == MAX_RETIRED_SESSIONS {
                self.retired.pop_front();
            }
            self.retired.push_back(id);
        }
        if self
            .running
            .get(&id.pid)
            .is_some_and(|entry| entry.session.id == id)
            && let Some(entry) = self.running.remove(&id.pid)
        {
            effects.push(SessionEffect::Ended(entry.session));
        }

        let retiring: Vec<_> = self
            .pending
            .iter()
            .filter(|(_, pending)| {
                pending.pid == id.pid && pending.expected_start == Some(id.process_start_time)
            })
            .map(|(&operation, _)| operation)
            .collect();
        for operation in retiring {
            if let Some(pending) = self.pending.remove(&operation) {
                effects.push(SessionEffect::Verification(VerifyDecision::Dropped {
                    reason: VerifyDrop::SessionEnded,
                    payload: pending.payload,
                }));
            }
        }
    }

    fn info_failure(&mut self, game: Game, effects: &mut Vec<SessionEffect<T>>) {
        let failures = self.lookup_failures.entry(game).or_default();
        if *failures < PERSISTENT_INFO_FAILURES {
            *failures += 1;
            if *failures == PERSISTENT_INFO_FAILURES {
                effects.push(SessionEffect::Raise(
                    SessionProblem::ProcessInfoUnavailable(game),
                ));
            }
        }
    }

    fn info_success(&mut self, game: Game, effects: &mut Vec<SessionEffect<T>>) {
        if self.lookup_failures.remove(&game) == Some(PERSISTENT_INFO_FAILURES) {
            effects.push(SessionEffect::Resolve(
                SessionProblem::ProcessInfoUnavailable(game),
            ));
        }
    }
}

fn finish_drop<T>(
    mut effects: Vec<SessionEffect<T>>,
    payload: T,
    reason: VerifyDrop,
) -> Vec<SessionEffect<T>> {
    effects.push(SessionEffect::Verification(VerifyDecision::Dropped {
        reason,
        payload,
    }));
    effects
}
