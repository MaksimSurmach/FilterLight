//! Single-actor health evidence and bounded, deterministic scheduling.
mod problems;
mod schedule;

pub use schedule::HealthPolicy;

use crate::arbiter::{SchedulingContext, TargetStatus};
use fl_domain::{
    action::{Intent, TargetHandle},
    diagnostics::{Health, HealthEvidence, HealthState, Subject},
    ids::{ExecutionId, Game, Generation, IdSource, OperationId, ResourceKey},
    time::{Clock, Jitter, MonoTime},
};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

pub const MAX_PROBES: usize = 4;
const CONFIRMATIONS: u32 = 2;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ComponentKey {
    pub subject: Subject,
    pub generation: Generation,
}

impl From<&TargetHandle> for ComponentKey {
    fn from(target: &TargetHandle) -> Self {
        Self {
            subject: Subject::Target(target.id.clone()),
            generation: target.generation,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Route {
    Independent,
    Lan,
    Internet,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Reachability {
    #[default]
    Unknown,
    Reachable,
    Offline,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Network {
    pub lan: Reachability,
    pub internet: Reachability,
}

impl Network {
    fn get(self, route: Route) -> Reachability {
        match route {
            Route::Independent => Reachability::Reachable,
            Route::Lan => self.lan,
            Route::Internet => self.internet,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Monitoring {
    Periodic(Duration),
    Passive,
    PassiveWebhook,
}

impl Monitoring {
    /// Resolve safe plugin probe behavior from the validated config.
    pub fn from_target_config(
        target: &fl_contracts::generated::TargetConfig,
        default_interval_sec: Option<i64>,
    ) -> Self {
        let interval = target
            .health_interval_sec
            .or(default_interval_sec)
            .unwrap_or(60);
        let webhook = matches!(target.plugin, fl_contracts::generated::Plugin::Webhook);
        let webhook_endpoint = target.config.health_url.is_some()
            || target
                .secrets
                .as_ref()
                .is_some_and(|secrets| secrets.health_url.is_some());
        if (10..=3600).contains(&interval) && (!webhook || webhook_endpoint) {
            Self::Periodic(Duration::from_secs(interval as u64))
        } else if webhook {
            Self::PassiveWebhook
        } else {
            Self::Passive
        }
    }

    fn interval(self) -> Option<Duration> {
        match self {
            Self::Periodic(duration) if !duration.is_zero() => Some(duration),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    Success,
    TransientFailure,
    Blocked,
    /// Busy, cancelled, or rejected without health evidence.
    Deferred,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Readiness {
    Starting,
    Waiting,
    Disabled,
    Unknown,
}

impl Readiness {
    fn state(self) -> HealthState {
        match self {
            Self::Starting => HealthState::Starting,
            Self::Waiting => HealthState::Waiting,
            Self::Disabled => HealthState::Disabled,
            Self::Unknown => HealthState::Unknown,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProbeRequest {
    pub key: ComponentKey,
    pub id: OperationId,
    pub started_at: MonoTime,
    pub deadline: MonoTime,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum HealthEffect {
    Probe(ProbeRequest),
    CancelProbe(ProbeRequest),
    /// Invalidate idle connections and recheck process and source state. The
    /// actor discards overdue work before admitting more requests.
    Resumed,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Circuit {
    Normal,
    Open,
    Blocked,
}

struct Component {
    key: ComponentKey,
    health: Health,
    route: Route,
    monitoring: Monitoring,
    circuit: Circuit,
    backoff: usize,
    probe: Option<ProbeRequest>,
    actions: BTreeSet<ExecutionId>,
    trial: Option<ExecutionId>,
    /// An auth/config fault survives an outage. Only positive evidence can
    /// clear it. A known offline route independently forbids use.
    offline: bool,
}

impl Component {
    fn is_idle(&self) -> bool {
        matches!(
            self.health.state,
            HealthState::Waiting | HealthState::Disabled
        )
    }

    fn state(&self) -> HealthState {
        if self.offline && !self.is_idle() && self.circuit != Circuit::Blocked {
            HealthState::Unavailable
        } else {
            self.health.state
        }
    }

    fn can_schedule(&self) -> bool {
        !self.offline
            && !self.is_idle()
            && self.monitoring.interval().is_some()
            && self.probe.is_none()
    }

    fn schedule(&mut self, now: MonoTime, delay: Duration) {
        self.health.next_check = Some(now.after(delay));
    }

    fn check_soon(&mut self, now: MonoTime, policy: HealthPolicy, rng: &mut dyn Jitter) {
        if self.can_schedule() || self.passive_recovery() {
            let due = now.after(policy.recovery_delay(0, rng));
            self.health.next_check = Some(
                self.health
                    .next_check
                    .map_or(due, |current| current.min(due)),
            );
        }
    }

    fn passive_recovery(&self) -> bool {
        matches!(self.key.subject, Subject::Target(_))
            && self.monitoring.interval().is_none()
            && self.circuit == Circuit::Open
            && self.trial.is_none()
            && !self.offline
    }

    fn offer_trial(&self, now: MonoTime) -> bool {
        self.passive_recovery() && self.health.next_check.is_some_and(|at| at <= now)
    }

    fn abort(&mut self, effects: &mut Vec<HealthEffect>) {
        if let Some(probe) = self.probe.take() {
            effects.push(HealthEffect::CancelProbe(probe));
        }
        self.actions.clear();
        self.trial = None;
    }

    fn open_for_recovery(&mut self) {
        if self.circuit != Circuit::Blocked {
            self.circuit = Circuit::Open;
            self.health.state = HealthState::Unavailable;
            self.health.evidence = HealthEvidence::Inferred;
            self.health.consecutive_successes = 0;
            self.backoff = 0;
        }
    }
}

/// Pass OS facts and plugin completions through the single actor. This owns no
/// external handles and never performs a probe or action itself.
#[derive(Default)]
pub struct HealthManager {
    components: BTreeMap<Subject, Component>,
    policy: HealthPolicy,
    network: Network,
    confirmed_outages: BTreeSet<Route>,
    sleeping: bool,
    next_probe: u64,
}

impl HealthManager {
    pub fn new(policy: HealthPolicy) -> Self {
        Self {
            policy,
            ..Self::default()
        }
    }

    /// The caller validates route dependency and whether a plugin supplies an active probe.
    /// Passive targets never generate a background request.
    pub fn register(
        &mut self,
        key: ComponentKey,
        route: Route,
        monitoring: Monitoring,
        initial: Readiness,
        clock: &dyn Clock,
        rng: &mut dyn Jitter,
    ) -> Vec<HealthEffect> {
        let mut effects = Vec::new();
        if let Some(previous) = self.components.get_mut(&key.subject) {
            if previous.key.generation >= key.generation {
                return effects;
            }
            previous.abort(&mut effects);
        }
        let offline = self.network.get(route) == Reachability::Offline;
        let mut component = Component {
            health: Health {
                subject: key.subject.clone(),
                state: initial.state(),
                evidence: HealthEvidence::Inferred,
                checked_at: None,
                last_success: None,
                last_failure: None,
                consecutive_failures: 0,
                consecutive_successes: 0,
                latency: None,
                next_check: None,
                problems: Vec::new(),
            },
            key,
            route,
            monitoring,
            circuit: Circuit::Normal,
            backoff: 0,
            probe: None,
            actions: BTreeSet::new(),
            trial: None,
            offline,
        };
        if component.offline && !component.is_idle() {
            component.open_for_recovery();
        }
        if component.can_schedule()
            && let Some(base) = component.monitoring.interval()
        {
            component.schedule(clock.now(), self.policy.jitter(base, rng));
        }
        self.components
            .insert(component.key.subject.clone(), component);
        effects
    }

    pub fn remove(&mut self, key: &ComponentKey) -> Vec<HealthEffect> {
        let mut effects = Vec::new();
        if self
            .components
            .get(&key.subject)
            .is_some_and(|component| component.key == *key)
            && let Some(mut component) = self.components.remove(&key.subject)
        {
            component.abort(&mut effects);
        }
        effects
    }

    pub fn health(&self, subject: &Subject) -> Option<Health> {
        self.components.get(subject).map(|component| {
            let mut health = component.health.clone();
            health.state = component.state();
            health
        })
    }

    pub fn set_readiness(
        &mut self,
        key: &ComponentKey,
        readiness: Readiness,
        clock: &dyn Clock,
        rng: &mut dyn Jitter,
    ) -> Vec<HealthEffect> {
        let policy = self.policy;
        let Some(component) = self.current(key) else {
            return Vec::new();
        };
        let mut effects = Vec::new();
        component.abort(&mut effects);
        component.health.state = readiness.state();
        component.health.evidence = HealthEvidence::Inferred;
        component.health.next_check = None;
        component.health.consecutive_failures = 0;
        component.health.consecutive_successes = 0;
        component.circuit = Circuit::Normal;
        component.backoff = 0;
        if component.offline && !component.is_idle() {
            component.open_for_recovery();
        }
        component.check_soon(clock.now(), policy, rng);
        effects
    }

    pub fn next_deadline(&self) -> Option<MonoTime> {
        if self.sleeping {
            return None;
        }
        let capacity = self.in_flight() < MAX_PROBES;
        self.components
            .values()
            .flat_map(|component| {
                let timeout = component.probe.as_ref().map(|probe| probe.deadline);
                let dispatch = component
                    .health
                    .next_check
                    .filter(|_| capacity && component.can_schedule());
                [timeout, dispatch].into_iter().flatten()
            })
            .min()
    }

    pub fn advance(&mut self, clock: &dyn Clock, rng: &mut dyn Jitter) -> Vec<HealthEffect> {
        if self.sleeping {
            return Vec::new();
        }
        let now = clock.now();
        let mut effects = Vec::new();
        for component in self.components.values_mut() {
            if component
                .probe
                .as_ref()
                .is_some_and(|probe| now >= probe.deadline)
                && let Some(probe) = component.probe.take()
            {
                effects.push(HealthEffect::CancelProbe(probe));
                record(
                    component,
                    Evidence::probe(Outcome::TransientFailure, None),
                    self.policy,
                    clock,
                    rng,
                );
            }
        }

        let budget = MAX_PROBES.saturating_sub(self.in_flight());
        let mut due: Vec<_> = self
            .components
            .values_mut()
            .filter(|component| {
                component.can_schedule() && component.health.next_check.is_some_and(|at| now >= at)
            })
            .collect();
        due.sort_by(|left, right| {
            left.health
                .next_check
                .cmp(&right.health.next_check)
                .then_with(|| left.key.subject.cmp(&right.key.subject))
        });
        for component in due.into_iter().take(budget) {
            let Some(next) = self.next_probe.checked_add(1) else {
                component.health.next_check = None;
                continue;
            };
            let probe = ProbeRequest {
                key: component.key.clone(),
                id: OperationId(self.next_probe),
                started_at: now,
                deadline: now.after(self.policy.probe_timeout),
            };
            self.next_probe = next;
            component.health.next_check = None;
            component.probe = Some(probe.clone());
            effects.push(HealthEffect::Probe(probe));
        }
        effects
    }

    pub fn finish_probe(
        &mut self,
        key: &ComponentKey,
        id: OperationId,
        outcome: Outcome,
        latency: Option<Duration>,
        clock: &dyn Clock,
        rng: &mut dyn Jitter,
    ) {
        let policy = self.policy;
        let Some(component) = self.current(key) else {
            return;
        };
        let Some(probe) = component.probe.as_ref().filter(|probe| probe.id == id) else {
            return;
        };
        let outcome = if clock.now() >= probe.deadline && outcome != Outcome::Deferred {
            Outcome::TransientFailure
        } else {
            outcome
        };
        let latency = latency.or(Some(clock.now().0.saturating_sub(probe.started_at.0)));
        component.probe = None;
        let route = component.route;
        let proves_route = outcome == Outcome::Success && !component.offline;
        record(
            component,
            Evidence::probe(outcome, latency),
            policy,
            clock,
            rng,
        );
        if proves_route {
            self.confirmed_outages.remove(&route);
        }
    }

    /// Source heartbeats and user confirmations are explicit evidence. An
    /// absent drop produces no observation.
    pub fn observe(
        &mut self,
        key: &ComponentKey,
        source: HealthEvidence,
        outcome: Outcome,
        clock: &dyn Clock,
        rng: &mut dyn Jitter,
    ) {
        if self.sleeping {
            return;
        }
        let policy = self.policy;
        if let Some(component) = self.current(key).filter(|component| !component.is_idle()) {
            record(
                component,
                Evidence {
                    source,
                    outcome,
                    latency: None,
                    real_action: false,
                },
                policy,
                clock,
                rng,
            );
        }
    }

    pub fn finish_action(
        &mut self,
        target: &TargetHandle,
        execution: ExecutionId,
        outcome: Outcome,
        latency: Option<Duration>,
        clock: &dyn Clock,
        rng: &mut dyn Jitter,
    ) {
        let policy = self.policy;
        let Some(component) = self.current(&ComponentKey::from(target)) else {
            return;
        };
        if !component.actions.remove(&execution) {
            return;
        }
        let trial = component.trial == Some(execution);
        if trial {
            component.trial = None;
        } else if component.circuit != Circuit::Normal {
            return;
        }
        let route = component.route;
        let proves_route = outcome == Outcome::Success && !component.offline;
        record(
            component,
            Evidence {
                source: HealthEvidence::Passive,
                outcome,
                latency,
                real_action: true,
            },
            policy,
            clock,
            rng,
        );
        if proves_route {
            self.confirmed_outages.remove(&route);
        }
    }

    pub fn network_changed(
        &mut self,
        network: Network,
        clock: &dyn Clock,
        rng: &mut dyn Jitter,
    ) -> Vec<HealthEffect> {
        let mut effects = Vec::new();
        self.network = network;
        for route in [Route::Lan, Route::Internet] {
            match network.get(route) {
                Reachability::Offline => {
                    self.confirmed_outages.insert(route);
                }
                Reachability::Reachable => {
                    self.confirmed_outages.remove(&route);
                }
                Reachability::Unknown => {}
            }
        }
        for component in self
            .components
            .values_mut()
            .filter(|component| component.route != Route::Independent)
        {
            let offline = network.get(component.route) == Reachability::Offline;
            if offline && !component.offline {
                component.abort(&mut effects);
                component.health.next_check = None;
                if !component.is_idle() {
                    component.open_for_recovery();
                }
            }
            component.offline = offline;
            if !self.sleeping {
                component.check_soon(clock.now(), self.policy, rng);
            }
        }
        effects
    }

    pub fn game_started(&mut self, game: Game, clock: &dyn Clock, rng: &mut dyn Jitter) {
        for component in self.components.values_mut().filter(|component| {
            matches!(component.key.subject, Subject::Target(_))
                || matches!(component.key.subject, Subject::Game(observed) | Subject::Source(observed, _) if observed == game)
        }) {
            if component.health.state == HealthState::Waiting {
                component.health.state = HealthState::Starting;
            }
            if !self.sleeping {
                component.check_soon(clock.now(), self.policy, rng);
            }
        }
    }

    pub fn request_check(&mut self, key: &ComponentKey, clock: &dyn Clock, rng: &mut dyn Jitter) {
        if !self.sleeping {
            let policy = self.policy;
            if let Some(component) = self.current(key) {
                component.check_soon(clock.now(), policy, rng);
            }
        }
    }

    pub fn suspend(&mut self) -> Vec<HealthEffect> {
        self.sleeping = true;
        let mut effects = Vec::new();
        for component in self.components.values_mut() {
            component.abort(&mut effects);
            component.health.next_check = None;
        }
        effects
    }

    pub fn resume(&mut self, clock: &dyn Clock, rng: &mut dyn Jitter) -> Vec<HealthEffect> {
        // Windows also sends an automatic resume after startup. Composition
        // forwards one resume event per wake. Never replay missed probe ticks.
        let mut effects = self.suspend();
        self.sleeping = false;
        effects.push(HealthEffect::Resumed);
        for component in self
            .components
            .values_mut()
            .filter(|component| !component.is_idle())
        {
            if matches!(component.key.subject, Subject::Target(_)) {
                component.open_for_recovery();
            } else if component.health.state == HealthState::Healthy {
                component.health.state = HealthState::Unknown;
                component.health.evidence = HealthEvidence::Inferred;
            }
            component.check_soon(clock.now(), self.policy, rng);
        }
        effects
    }

    pub fn scheduling<'a, C>(
        &'a mut self,
        context: &'a mut C,
        now: MonoTime,
    ) -> HealthScheduling<'a, C> {
        HealthScheduling {
            manager: self,
            context,
            now,
        }
    }

    fn current(&mut self, key: &ComponentKey) -> Option<&mut Component> {
        self.components
            .get_mut(&key.subject)
            .filter(|component| component.key.generation == key.generation)
    }

    fn in_flight(&self) -> usize {
        self.components
            .values()
            .filter(|component| component.probe.is_some())
            .count()
    }
}

pub struct HealthScheduling<'a, C> {
    manager: &'a mut HealthManager,
    context: &'a mut C,
    now: MonoTime,
}

impl<C: IdSource> IdSource for HealthScheduling<'_, C> {
    fn next_id(&mut self) -> Option<u64> {
        self.context.next_id()
    }
}

impl<C: SchedulingContext> SchedulingContext for HealthScheduling<'_, C> {
    fn target_status(&self, target: &TargetHandle) -> TargetStatus {
        let status = self.context.target_status(target);
        let key = ComponentKey::from(target);
        if status != TargetStatus::Available {
            return status;
        }
        if self.manager.sleeping {
            return TargetStatus::Unavailable;
        }
        let Some(component) = self.manager.components.get(&key.subject) else {
            return status;
        };
        if component.key != key {
            return TargetStatus::Replaced;
        }
        if component.offline || component.is_idle() {
            TargetStatus::Unavailable
        } else {
            match component.circuit {
                Circuit::Normal => status,
                Circuit::Open if component.offer_trial(self.now) => TargetStatus::Trial,
                Circuit::Open | Circuit::Blocked => TargetStatus::Unavailable,
            }
        }
    }

    fn action_started(&mut self, intent: &Intent, execution: ExecutionId) {
        self.context.action_started(intent, execution);
        if let Some(component) = self.manager.current(&ComponentKey::from(&intent.target)) {
            if component.offer_trial(self.now) {
                component.trial = Some(execution);
            }
            component.actions.insert(execution);
        }
    }

    fn capability_available(&self, intent: &Intent) -> bool {
        self.context.capability_available(intent)
    }

    fn limits(&self, resource: &ResourceKey) -> crate::arbiter::ResourceLimits {
        self.context.limits(resource)
    }
}

struct Evidence {
    source: HealthEvidence,
    outcome: Outcome,
    latency: Option<Duration>,
    real_action: bool,
}

impl Evidence {
    fn probe(outcome: Outcome, latency: Option<Duration>) -> Self {
        Self {
            source: HealthEvidence::ActiveProbe,
            outcome,
            latency,
            real_action: false,
        }
    }
}

fn record(
    component: &mut Component,
    evidence: Evidence,
    policy: HealthPolicy,
    clock: &dyn Clock,
    rng: &mut dyn Jitter,
) {
    if component.offline {
        return;
    }
    let now = clock.now();
    let at = clock.utc_now();
    if evidence.outcome == Outcome::Deferred {
        if evidence.source == HealthEvidence::ActiveProbe || component.passive_recovery() {
            component.check_soon(now, policy, rng);
        }
        return;
    }
    let before = component.circuit;
    let previous_check = component.health.next_check;
    let recovering =
        component.circuit != Circuit::Normal || component.health.state == HealthState::Degraded;
    component.health.evidence = evidence.source;
    component.health.checked_at = Some(at);
    component.health.latency = evidence.latency;
    let delay = match evidence.outcome {
        Outcome::Success => {
            component.health.last_success = Some(at);
            component.health.consecutive_failures = 0;
            component.health.consecutive_successes =
                component.health.consecutive_successes.saturating_add(1);
            let single_confirmation =
                evidence.real_action && component.monitoring == Monitoring::PassiveWebhook;
            if !recovering
                || single_confirmation
                || component.health.consecutive_successes >= CONFIRMATIONS
            {
                component.circuit = Circuit::Normal;
                component.health.state = HealthState::Healthy;
                component.backoff = 0;
                component
                    .monitoring
                    .interval()
                    .map(|base| policy.jitter(base, rng))
            } else {
                Some(policy.recovery_delay(0, rng))
            }
        }
        Outcome::TransientFailure => {
            component.health.last_failure = Some(at);
            component.health.consecutive_successes = 0;
            component.health.consecutive_failures =
                component.health.consecutive_failures.saturating_add(1);
            match component.circuit {
                Circuit::Blocked => None,
                Circuit::Open => {
                    component.backoff = component.backoff.saturating_add(1);
                    Some(policy.recovery_delay(component.backoff, rng))
                }
                Circuit::Normal
                    if component.health.consecutive_failures >= policy.unavailable_after =>
                {
                    component.circuit = Circuit::Open;
                    component.health.state = HealthState::Unavailable;
                    Some(policy.recovery_delay(0, rng))
                }
                Circuit::Normal => {
                    if component.health.consecutive_failures >= policy.degraded_after {
                        component.health.state = HealthState::Degraded;
                    }
                    component
                        .monitoring
                        .interval()
                        .map(|base| policy.jitter(base, rng))
                }
            }
        }
        Outcome::Blocked => {
            component.health.last_failure = Some(at);
            component.health.consecutive_failures =
                component.health.consecutive_failures.saturating_add(1);
            component.health.consecutive_successes = 0;
            component.circuit = Circuit::Blocked;
            component.health.state = HealthState::Blocked;
            None
        }
        Outcome::Deferred => None,
    };
    let next = delay.map(|duration| now.after(duration));
    component.health.next_check = if before == Circuit::Normal
        && component.circuit == Circuit::Normal
        && evidence.source != HealthEvidence::ActiveProbe
    {
        previous_check.or(next)
    } else {
        next
    };
}
