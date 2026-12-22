use super::{Application, bindings};
use crate::{
    health::{self, Dispatch, ProbeJitter, SystemObservation},
    plugins::{DispatchError, RuntimeEvent, WorkerCommand},
};
use fl_contracts::generated::{ConfigDocument, EventType, Game as ConfigGame, TargetConfig};
use fl_domain::{
    action::{ExecutionCompletion, FaultKind, PluginFault, TargetHandle},
    diagnostics::{HealthEvidence, Subject},
    ids::{ExecutionId, Game, Generation, IntentId, PipelineId, SourceId, TargetId},
    time::Clock,
};
use fl_engine::{
    arbiter::ExecutionKey,
    health::{
        ComponentKey, HealthEffect, HealthManager, HealthPolicy, Monitoring, Network, Outcome,
        ProbeRequest, Readiness, Route,
    },
    intents::TerminalState,
    projection::{Chain, DependencyIndex},
    sessions::VerifiedSession,
    targets::{LifecycleResult, TargetPhase, TargetState},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    hash::{BuildHasher, RandomState},
    net::IpAddr,
};

pub(super) struct HealthSupervisor {
    pub manager: HealthManager,
    jitter: ProbeJitter,
    policy: HealthPolicy,
    dependencies: DependencyIndex,
    network: Network,
    pub suspended: bool,
    active: BTreeMap<(ExecutionId, Generation), ActiveAction>,
    by_intent: BTreeMap<IntentId, (ExecutionId, Generation)>,
    pending_probes: BTreeMap<TargetId, ProbeRequest>,
}

struct ActiveAction {
    target: TargetHandle,
    intent: IntentId,
}

impl Default for HealthSupervisor {
    fn default() -> Self {
        let seed = RandomState::new().hash_one("filterlight-health");
        Self {
            manager: HealthManager::default(),
            jitter: ProbeJitter::seeded(seed),
            policy: HealthPolicy::default(),
            dependencies: DependencyIndex::default(),
            network: Network::default(),
            suspended: false,
            active: BTreeMap::new(),
            by_intent: BTreeMap::new(),
            pending_probes: BTreeMap::new(),
        }
    }
}

impl HealthSupervisor {
    pub(super) fn started(
        &mut self,
        target: &TargetHandle,
        intent: IntentId,
        execution: ExecutionKey,
    ) {
        let key = (execution.id, execution.generation);
        self.active.insert(
            key,
            ActiveAction {
                target: target.clone(),
                intent,
            },
        );
        self.by_intent.insert(intent, key);
    }

    pub(super) fn completed(
        &mut self,
        key: (ExecutionId, Generation),
        completion: &ExecutionCompletion,
        clock: &dyn Clock,
    ) {
        if let Some(active) = self.active.remove(&key) {
            self.by_intent.remove(&active.intent);
            health::observe_action(
                &mut self.manager,
                &active.target,
                completion,
                clock,
                &mut self.jitter,
            );
        }
    }

    pub(super) fn terminal(
        &mut self,
        intent: IntentId,
        terminal: &TerminalState,
        clock: &dyn Clock,
    ) {
        if let Some(key) = self.by_intent.remove(&intent)
            && let Some(active) = self.active.remove(&key)
        {
            if matches!(
                terminal,
                TerminalState::CancellationTimedOut(_) | TerminalState::ExecutionTimedOut(_)
            ) {
                self.manager.finish_action(
                    &active.target,
                    key.0,
                    Outcome::TransientFailure,
                    None,
                    clock,
                    &mut self.jitter,
                );
            } else {
                health::abandon_action(
                    &mut self.manager,
                    &active.target,
                    key.0,
                    clock,
                    &mut self.jitter,
                );
            }
        }
    }

    fn set_policy(&mut self, policy: HealthPolicy, clock: &dyn Clock) {
        if self.policy != policy {
            self.policy = policy;
            self.manager = HealthManager::new(policy);
            self.manager
                .network_changed(self.network, clock, &mut self.jitter);
            if self.suspended {
                self.manager.suspend();
            }
        }
    }
}

fn source(game: Game, generation: Generation) -> ComponentKey {
    ComponentKey {
        subject: Subject::Source(game, SourceId(super::SOUND_SOURCE.into())),
        generation,
    }
}

fn route(target: &TargetConfig) -> Route {
    let host = target.config.broker.as_deref().or_else(|| {
        let (_, http) = target.config.url.as_deref()?.split_once("://")?;
        let authority = http.split('/').next()?;
        if let Some(ipv6) = authority.strip_prefix('[') {
            ipv6.split_once(']').map(|(address, _)| address)
        } else {
            authority.split(':').next()
        }
    });
    let loopback = host.is_some_and(|host| {
        let host = host.trim_matches(['[', ']']).trim_end_matches('.');
        host.eq_ignore_ascii_case("localhost")
            || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
    });
    // User-entered DNS names do not prove an Internet dependency. Let the
    // target's own evidence detect outages on routes we cannot classify.
    if loopback {
        Route::Independent
    } else {
        Route::Lan
    }
}

fn chains(document: &ConfigDocument) -> DependencyIndex {
    let configured: BTreeSet<_> = document
        .targets
        .iter()
        .filter(|target| target.enabled.unwrap_or(true))
        .map(|target| target.id.as_str())
        .collect();
    DependencyIndex::new(
        document
            .pipelines
            .iter()
            .filter(|pipeline| pipeline.enabled.unwrap_or(true))
            .flat_map(|pipeline| {
                // Lifecycle and log events can still reach a target when the
                // sound detector is down. Only drops depend on detector health.
                let detectors: &[Option<Game>] = match (
                    &pipeline.trigger.pipeline_trigger_type,
                    &pipeline.trigger.game,
                ) {
                    (EventType::Drop, Some(ConfigGame::Poe1)) => &[Some(Game::Poe1)],
                    (EventType::Drop, Some(ConfigGame::Poe2)) => &[Some(Game::Poe2)],
                    (EventType::Drop, None) => &[Some(Game::Poe1), Some(Game::Poe2)],
                    _ => &[None],
                };
                pipeline
                    .actions
                    .iter()
                    .filter(|action| configured.contains(action.target.as_str()))
                    .flat_map(move |action| {
                        detectors.iter().map(move |detector| {
                            let mut dependencies =
                                BTreeSet::from([Subject::Target(TargetId(action.target.clone()))]);
                            if let Some(game) = detector {
                                dependencies.insert(source(*game, Generation(0)).subject);
                            }
                            Chain {
                                pipeline: PipelineId(pipeline.id.clone()),
                                dependencies,
                            }
                        })
                    })
            }),
    )
}

impl<C: Send + 'static> Application<C> {
    /// Accept a bounded health recheck. The supervisor schedules only safe
    /// probes and respects disabled targets, offline routes, and backoff.
    pub fn check_health(&mut self, subject: Option<&serde_json::Value>) -> bool {
        if self.stopping || self.health.suspended {
            return false;
        }
        let target_id = if let Some(subject) = subject {
            let (Some("Target"), Some(id)) =
                (subject["kind"].as_str(), subject["targetId"].as_str())
            else {
                return false;
            };
            let id = TargetId(id.into());
            if !self.scheduling.targets.contains_key(&id) {
                return false;
            }
            Some(id)
        } else {
            None
        };
        for target in self
            .scheduling
            .targets
            .values()
            .filter(|target| target_id.as_ref().is_none_or(|id| *id == target.handle.id))
        {
            self.health.manager.request_check(
                &ComponentKey::from(&target.handle),
                &*self.clock,
                &mut self.health.jitter,
            );
        }
        self.drive_health();
        self.bump();
        true
    }

    pub fn system(&mut self, observation: SystemObservation) {
        if self.stopping {
            return;
        }
        match observation {
            SystemObservation::NetworkChanged(network) => self.health.network = network,
            SystemObservation::Suspended => self.health.suspended = true,
            SystemObservation::Resumed => {
                self.health.suspended = false;
                if let Some(pipeline) = &mut self.pipeline {
                    let expired =
                        health::expire_after_resume(pipeline, &mut self.arbiter, &*self.clock);
                    self.runs(expired.pipeline);
                    self.handle(expired.intents.into_iter().map(super::Work::Effect));
                }
            }
        }
        let effects = health::observe_system(
            &mut self.health.manager,
            observation,
            &*self.clock,
            &mut self.health.jitter,
        );
        self.dispatch_health(effects);
        self.tick();
    }

    pub fn game_started(&mut self, session: VerifiedSession) {
        if self.stopping {
            return;
        }
        if self
            .sessions
            .entry(session.game)
            .or_default()
            .insert(session.id)
        {
            if !self.health.suspended {
                self.health.manager.game_started(
                    session.game,
                    &*self.clock,
                    &mut self.health.jitter,
                );
                self.context_event(session, super::EventKind::GameStarted, self.clock.now());
            }
            self.bump();
        }
    }

    pub(super) fn install_health(&mut self, document: &ConfigDocument, generation: Generation) {
        let config = document.health.as_ref();
        self.health.set_policy(
            config
                .and_then(HealthPolicy::from_config)
                .unwrap_or_default(),
            &*self.clock,
        );
        self.health.dependencies = chains(document);
        let mut effects = Vec::new();
        for game in [Game::Poe1, Game::Poe2] {
            let readiness = if self
                .sessions
                .get(&game)
                .is_some_and(|sessions| !sessions.is_empty())
            {
                Readiness::Starting
            } else {
                Readiness::Waiting
            };
            effects.extend(self.health.manager.register(
                source(game, generation),
                Route::Independent,
                Monitoring::Passive,
                readiness,
                &*self.clock,
                &mut self.health.jitter,
            ));
        }
        // Per-target intervals override the configured default.
        let interval = config.and_then(|config| config.target_interval_sec);
        for target in &document.targets {
            let key = ComponentKey::from(&bindings::handle(target, generation));
            let monitoring = Monitoring::from_target_config(target, interval);
            effects.extend(self.health.manager.register(
                key,
                route(target),
                monitoring,
                if !target.enabled.unwrap_or(true) || self.log_only {
                    Readiness::Disabled
                } else if monitoring == Monitoring::PassiveWebhook {
                    // Setup alone cannot prove delivery. Never probe the action URL.
                    Readiness::Unknown
                } else {
                    Readiness::Starting
                },
                &*self.clock,
                &mut self.health.jitter,
            ));
        }
        self.dispatch_health(effects);
    }

    pub(super) fn source_observed(&mut self, game: Game) {
        if let Some(generation) = self.generation {
            self.health.manager.observe(
                &source(game, generation),
                HealthEvidence::Passive,
                Outcome::Success,
                &*self.clock,
                &mut self.health.jitter,
            );
        }
    }

    pub(super) fn source_waiting(&mut self, game: Game) {
        if let Some(generation) = self.generation
            && self.sessions.get(&game).is_none_or(BTreeSet::is_empty)
        {
            let effects = self.health.manager.set_readiness(
                &source(game, generation),
                Readiness::Waiting,
                &*self.clock,
                &mut self.health.jitter,
            );
            self.dispatch_health(effects);
        }
    }

    pub(super) fn stop_monitoring(&mut self, target: &TargetHandle) {
        let effects = self.health.manager.remove(&ComponentKey::from(target));
        self.dispatch_health(effects);
    }

    pub(super) fn drive_health(&mut self) {
        if !self.stopping {
            let effects = self
                .health
                .manager
                .advance(&*self.clock, &mut self.health.jitter);
            self.dispatch_health(effects);
        }
        self.reconcile_health();
    }

    pub(super) fn project_problems(&self) -> fl_engine::projection::AppProblemView {
        self.health.dependencies.project(&self.problems)
    }

    pub(super) fn reconcile_health(&mut self) {
        if self
            .health
            .manager
            .reconcile_problems(
                &mut self.problems,
                &self.health.dependencies,
                &*self.clock,
                &mut self.scheduling,
            )
            .is_err()
        {
            self.report(fl_domain::diagnostics::CORE_INVARIANT_FAILED, Subject::Core);
        }
    }

    fn dispatch_health(&mut self, effects: Vec<HealthEffect>) {
        for effect in effects {
            if let HealthEffect::CancelProbe(probe) = &effect
                && let Subject::Target(id) = &probe.key.subject
                && self
                    .health
                    .pending_probes
                    .get(id)
                    .is_some_and(|pending| pending.id == probe.id)
            {
                self.health.pending_probes.remove(id);
            }
            match health::dispatch(
                &mut self.plugins,
                &mut self.health.manager,
                effect,
                &*self.clock,
                &mut self.health.jitter,
            ) {
                Dispatch::Applied => {}
                Dispatch::Host(HealthEffect::Resumed) => self.invalidate_mqtt_connections(),
                Dispatch::Host(_) => {} // Source observations are passive in this composition.
                Dispatch::Reconnect { target, probe } => self.reconnect_target(target, probe),
            }
        }
    }

    fn invalidate_mqtt_connections(&mut self) {
        let targets: Vec<_> = self
            .scheduling
            .targets
            .values_mut()
            .filter(|entry| {
                entry.enabled && entry.plugin == "mqtt" && entry.state.phase() == TargetPhase::Ready
            })
            .map(|entry| {
                entry.reopen = true;
                entry.handle.clone()
            })
            .collect();
        for target in targets {
            self.retire_target(target);
        }
        let pending: Vec<_> = self
            .scheduling
            .targets
            .values()
            .filter(|entry| {
                entry.enabled && entry.reopen && entry.state.phase() == TargetPhase::Unavailable
            })
            .map(|entry| entry.handle.clone())
            .collect();
        for target in pending {
            self.start_recovery_setup(&target);
        }
    }

    fn reconnect_target(&mut self, target: TargetHandle, probe: ProbeRequest) {
        let Some(current) = self
            .scheduling
            .targets
            .get_mut(&target.id)
            .filter(|entry| entry.enabled && entry.handle == target)
        else {
            self.finish_health_probe(&probe, Outcome::Deferred);
            return;
        };
        self.health.pending_probes.insert(target.id.clone(), probe);
        match current.state.phase() {
            TargetPhase::SettingUp => {}
            TargetPhase::Retiring => current.reopen = true,
            TargetPhase::Ready | TargetPhase::Unavailable => self.start_recovery_setup(&target),
        }
    }

    fn start_recovery_setup(&mut self, target: &TargetHandle) {
        if self.health.suspended || self.stopping {
            return;
        }
        let Some(entry) = self
            .scheduling
            .targets
            .get(&target.id)
            .filter(|entry| entry.handle == *target && entry.enabled)
        else {
            return;
        };
        if route(&entry.config) == Route::Lan
            && self.health.network.lan == fl_engine::health::Reachability::Offline
        {
            return;
        }
        let request = bindings::setup(&entry.config, target.generation);
        let result = request
            .ok_or(DispatchError::BindingMismatch)
            .and_then(|request| self.plugins.submit(WorkerCommand::Setup(request)));
        match result {
            Ok(events) => {
                if let Some(entry) = self.scheduling.targets.get_mut(&target.id) {
                    entry.state = TargetState::new(target.clone());
                    entry.reopen = false;
                }
                self.handle(events.into_iter().map(super::Work::Event));
            }
            Err(DispatchError::Obsolete) => {
                // A failed setup may still be tearing down this generation.
                if let Some(entry) = self.scheduling.targets.get_mut(&target.id) {
                    entry.reopen = true;
                }
            }
            Err(error) => {
                if let Some(probe) = self.health.pending_probes.remove(&target.id) {
                    let outcome = match error {
                        DispatchError::BindingMismatch | DispatchError::UnknownPlugin => {
                            Outcome::Blocked
                        }
                        _ => Outcome::Deferred,
                    };
                    self.finish_health_probe(&probe, outcome);
                }
            }
        }
    }

    pub(super) fn monitor_lifecycle(&mut self, target: &TargetHandle, result: LifecycleResult) {
        match result {
            LifecycleResult::Setup(result) => {
                if let Some(probe) = self.health.pending_probes.remove(&target.id) {
                    match result {
                        Ok(()) => self.dispatch_health(vec![HealthEffect::Probe(probe)]),
                        Err(fault) => self.finish_health_probe(&probe, setup_fault(fault)),
                    }
                    return;
                }
                health::observe_lifecycle(
                    &mut self.health.manager,
                    &RuntimeEvent::Lifecycle {
                        target: target.clone(),
                        result: LifecycleResult::Setup(result),
                    },
                    &*self.clock,
                    &mut self.health.jitter,
                );
            }
            LifecycleResult::Teardown(Ok(())) => {
                if !self.stopping
                    && self
                        .scheduling
                        .targets
                        .get(&target.id)
                        .is_some_and(|entry| entry.reopen)
                {
                    self.start_recovery_setup(target);
                }
            }
            LifecycleResult::Retiring | LifecycleResult::Teardown(Err(_)) => {}
        }
    }

    pub(super) fn monitor_probe_event(&mut self, event: &RuntimeEvent) {
        health::observe_probe_event(
            &mut self.health.manager,
            event,
            &*self.clock,
            &mut self.health.jitter,
        );
    }

    fn finish_health_probe(&mut self, probe: &ProbeRequest, outcome: Outcome) {
        self.health.manager.finish_probe(
            &probe.key,
            probe.id,
            outcome,
            None,
            &*self.clock,
            &mut self.health.jitter,
        );
    }
}

fn setup_fault(fault: PluginFault) -> Outcome {
    match fault.kind {
        FaultKind::Transport | FaultKind::Timeout => Outcome::TransientFailure,
        FaultKind::Auth | FaultKind::Rejected => Outcome::Blocked,
        _ => Outcome::Deferred,
    }
}
