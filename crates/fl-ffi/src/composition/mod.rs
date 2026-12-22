mod controller;
#[cfg(test)]
mod controller_tests;
mod filters;
mod inventory;
mod notifications;
mod platform;
mod secrets;
mod sources;
mod storage;
use fl_domain::{
    action::{ActionDescriptor, ActionPlugin},
    diagnostics::ProblemCode,
    ids::{EventId, Generation},
    time::{Clock, MonoTime},
};
use fl_engine::{
    config::{ConfigService, ConfigState},
    sessions::{SessionEffect, VerifyDecision, VerifyDrop},
};
use fl_plugin_home_assistant::{HomeAssistantPlugin, ReqwestHaTransport};
use fl_plugin_webhook::{ReqwestTransport, WebhookPlugin, encode_invocation};
use fl_rpc::bootstrap::{Fault, Result, Transfers};
use fl_runtime::{
    application::{Application, Bindings, BootstrapProblems, RegisteredPlugins, register_plugins},
    host_dispatch::{Kind, Outbox},
    ingress::Ingress,
    plugins::{PluginRuntime, WorkerReport},
};
pub(crate) use secrets::Secrets;
use serde_json::{Value, json};
use sources::{Candidate, Sources};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};
use tokio::runtime::Handle;

fn notify(out: &Outbox, method: &str, params: Value) -> Result<()> {
    let data = serde_json::to_vec(&json!({"jsonrpc":"2.0","method":method,"params":params}))
        .map_err(|_| Fault::Invalid)?;
    if data.len() > 65536 {
        return Err(Fault::Invalid);
    }
    out.send(
        if method.starts_with("storage.") {
            Kind::Storage
        } else {
            Kind::Command
        },
        data,
    )
    .map_err(|_| Fault::Busy)
}

pub(crate) struct Bootstrap<C> {
    clock: Arc<dyn Clock>,
    out: Outbox,
    app: Application<C>,
    initialized: bool,
    stopping: bool,
    sources: Sources,
    transfers: Transfers,
    coverage_cache: filters::CoverageCache,
    config: ConfigService,
    state: Option<ConfigState>,
    document: Value,
    descriptors: BTreeMap<String, Vec<ActionDescriptor>>,
    generation: Generation,
    deferred: Option<fl_engine::pipeline::PipelineSet>,
    pending: Option<storage::Pending>,
    retry_storage: Option<MonoTime>,
    late_storage_replies: u64,
    operation: u64,
    problems: BootstrapProblems,
    last_origin: Option<&'static str>,
    rejected: u64,
    ui: controller::Services,
    notifications: fl_engine::notifications::NotificationPolicy,
}

fn encode(plugin: &str, event: &Value, params: &Arc<str>) -> Option<Arc<str>> {
    match plugin {
        "home-assistant" | "wled" => {
            // The compiled params are shared across runs. Resolve one override only
            // for this invocation and never send the event map to the device.
            let mut invocation: Value = serde_json::from_str(params).ok()?;
            let Some(colors) = invocation.as_object_mut()?.remove("rgbByEvent") else {
                return Some(Arc::clone(params));
            };
            // Direct tests carry a synthetic "test-action" name. A named test
            // event, in contrast, follows the same routing as an observed drop.
            if event["type"] == "drop"
                && let Some(name) = event["name"].as_str()
                && let Some(color) = colors.get(name)
            {
                invocation["rgb"] = color.clone();
            }
            Some(invocation.to_string().into())
        }
        "obs" => Some(Arc::clone(params)),
        "mqtt" => {
            fl_plugin_mqtt::encode_invocation(EventId(event["id"].as_str()?.parse().ok()?), params)
                .ok()
        }
        "webhook" => encode_invocation(&serde_json::from_value(event.clone()).ok()?, params).ok(),
        _ => None,
    }
}

fn effect_duration(plugin: &str, action: &str, params: &Value) -> Duration {
    match plugin {
        "obs" => fl_plugin_obs::effect_duration(action, params),
        "wled" => fl_plugin_wled::effect_duration(action, params),
        "home-assistant" => fl_plugin_home_assistant::effect_duration(action, params),
        _ => Duration::ZERO,
    }
}

impl<C: Send + 'static> Bootstrap<C> {
    pub(crate) fn new(
        clock: Arc<dyn Clock>,
        out: Outbox,
        ingress: Ingress<Value, C>,
        worker: fn(WorkerReport) -> C,
        executor: Handle,
        secrets: Secrets,
    ) -> Result<Self> {
        let mut plugins = Vec::new();
        let mut problems = BootstrapProblems::default();
        let secrets = Arc::new(secrets);
        match ReqwestTransport::new(Duration::from_secs(3)) {
            Ok(transport) => {
                let plugin = Arc::new(WebhookPlugin::new(
                    transport,
                    secrets.clone(),
                    clock.clone(),
                ));
                let manifest = plugin.manifest();
                plugins.push((manifest, plugin as Arc<dyn ActionPlugin>));
            }
            Err(_) => {
                problems.plugin_unavailable(ProblemCode("webhook.unavailable"));
            }
        }
        let ha = match ReqwestHaTransport::new(Duration::from_secs(3)) {
            Ok(transport) => {
                let plugin = Arc::new(HomeAssistantPlugin::new(
                    transport,
                    secrets.clone(),
                    clock.clone(),
                ));
                plugins.push((plugin.manifest(), plugin.clone() as Arc<dyn ActionPlugin>));
                Some(plugin)
            }
            Err(_) => {
                problems.plugin_unavailable(ProblemCode("ha.unavailable"));
                None
            }
        };
        plugins.push(fl_plugin_mqtt::registration(clock.clone(), secrets.clone()));
        let obs = Arc::new(fl_plugin_obs::Obs::new(clock.clone(), secrets.clone()));
        plugins.push((obs.manifest(), obs.clone() as Arc<dyn ActionPlugin>));
        let wled = match fl_plugin_wled::Wled::new(clock.clone()) {
            Ok(plugin) => {
                let plugin = Arc::new(plugin);
                plugins.push((plugin.manifest(), plugin.clone() as Arc<dyn ActionPlugin>));
                Some(plugin)
            }
            Err(_) => {
                problems.plugin_unavailable(ProblemCode("wled.unavailable"));
                None
            }
        };
        let ui = controller::Services::new(&plugins, executor.clone(), ha, obs, wled);
        let RegisteredPlugins {
            registry,
            descriptors,
        } = register_plugins(plugins).map_err(|_| Fault::Startup)?;
        let runtime = PluginRuntime::new(
            Handle::current(),
            executor,
            ingress,
            worker,
            clock.clone(),
            registry,
            Some(secrets),
        );
        let app = Application::new(runtime, clock.clone(), encode);
        Ok(Self {
            clock,
            out,
            app,
            initialized: false,
            stopping: false,
            sources: Sources::default(),
            transfers: Transfers::default(),
            coverage_cache: filters::CoverageCache::default(),
            config: ConfigService::new().map_err(|_| Fault::Startup)?,
            state: None,
            document: Value::Null,
            descriptors,
            generation: Generation(0),
            deferred: None,
            pending: None,
            retry_storage: None,
            late_storage_replies: 0,
            operation: 0,
            problems,
            last_origin: None,
            notifications: fl_engine::notifications::NotificationPolicy::default(),
            rejected: 0,
            ui,
        })
    }
    pub(crate) fn worker(&mut self, report: WorkerReport) {
        self.app.worker(report);
    }
    fn reconcile(&mut self) {
        self.problems
            .reconcile(&mut self.app, self.sources.issues());
    }

    pub(crate) fn stop(&mut self) {
        if !self.stopping {
            self.stopping = true;
            self.ui.inventory.cancel();
            self.app.shutdown();
        }
    }
    pub(crate) fn tick(&mut self) {
        let now = self.clock.now();
        self.transfers.expire(now.0);
        self.poll_ui(now);
        self.expire_storage(now);
        self.refresh_settings();
        let effects = self.sources.tick(now, &self.out);
        self.effects(effects);
        self.app.tick();
        // Keep native problem reporting independent of UI subscriptions.
        self.reconcile();
    }
    pub(crate) fn next_deadline(&self, fallback: MonoTime) -> MonoTime {
        [
            self.app.next_deadline(),
            self.sources.deadline(),
            self.pending.as_ref().map(|p| p.deadline),
            self.retry_storage,
            self.ui.deadline(),
        ]
        .into_iter()
        .flatten()
        .fold(fallback, MonoTime::min)
    }
    fn effects(&mut self, effects: Vec<SessionEffect<Candidate>>) {
        for effect in effects {
            match effect {
                SessionEffect::Started(session) => {
                    self.app.game_started(session);
                    let name = match session.game {
                        fl_domain::ids::Game::Poe1 => "poe1",
                        fl_domain::ids::Game::Poe2 => "poe2",
                    };
                    if let Some(filename) = self.document["filters"][name]["generatedName"].as_str()
                    {
                        self.app.start_filter(session.game, filename);
                    }
                }
                SessionEffect::Ended(session) => self.app.ended(session),
                SessionEffect::Raise(problem) => {
                    self.problems.session(problem);
                }
                SessionEffect::Resolve(problem) => {
                    self.problems.clear(problem.diagnostic().0);
                }
                SessionEffect::Verification(VerifyDecision::Accepted {
                    session,
                    payload,
                    confidence,
                }) if !self.stopping && self.sources.current(&payload) => {
                    if !self.sources.session_active(session) {
                        self.rejected = self.rejected.saturating_add(1);
                        self.last_origin = Some(VerifyDrop::ProcessInfoUnavailable.code());
                        continue;
                    }
                    self.last_origin = Some(match confidence {
                        fl_engine::sessions::AttributionConfidence::High => "high",
                        fl_engine::sessions::AttributionConfidence::Low => "low",
                    });
                    self.app.verified(
                        payload.seq,
                        payload.id,
                        payload.received,
                        session,
                        payload.event,
                    );
                }
                SessionEffect::Verification(VerifyDecision::Dropped { reason, .. }) => {
                    self.rejected = self.rejected.saturating_add(1);
                    self.last_origin = Some(reason.code());
                }
                _ => {}
            }
        }
    }
    pub(crate) fn source(&mut self, seq: u64, id: EventId, received: MonoTime, p: &Value) {
        if self.stopping || self.state.is_none() {
            return;
        }
        if matches!(
            p["kind"].as_str(),
            Some("iniObservation" | "logLines" | "contextReset")
        ) {
            match self.sources.context(p) {
                Ok(update) => {
                    if let Some(game) = self.app.apply_context(update, received) {
                        self.sources.context_recovered(game);
                    }
                }
                Err(_) => self.rejected = self.rejected.saturating_add(1),
            }
            return;
        }
        if p["kind"] == "sourceFault" {
            if self.sources.fault(p).is_err() {
                self.rejected = self.rejected.saturating_add(1);
            }
            return;
        }
        match self.sources.observe(seq, id, received, p) {
            Ok(ready) => {
                for item in ready {
                    let effects = self.sources.verify(item, self.clock.now(), &self.out);
                    self.effects(effects);
                }
            }
            Err(_) => self.rejected = self.rejected.saturating_add(1),
        }
    }
    pub(crate) fn request(&mut self, method: &str, p: &Value) -> Result<Value> {
        let now = self.clock.now();
        if method == "core.stop" {
            self.stop();
            return Ok(json!({"stopped":self.app.stopped()}));
        }
        if self.stopping {
            return Err(Fault::Stopping);
        }
        if method == "host.read" {
            return self.transfers.read(p);
        }
        let result = self.route(method, p, now)?;
        self.transfers.fit(result, now.0)
    }

    pub(crate) fn fit_native(&mut self, result: Value) -> Result<Value> {
        self.transfers.fit(result, self.clock.now().0)
    }
    fn route(&mut self, method: &str, p: &Value, now: MonoTime) -> Result<Value> {
        match method {
            "core.init" => {
                if self.initialized {
                    return Err(Fault::Busy);
                }
                let caps = p["capabilities"].as_array().ok_or(Fault::Invalid)?;
                for needed in ["storage", "process", "src.filterSound"] {
                    if !caps.iter().any(|v| v == needed) {
                        self.problems.missing_capability();
                    }
                }
                self.initialized = true;
                self.ui.platform = caps.iter().any(|v| v == "platform");
                Ok(
                    json!({"rpcVersion":"1.0.0","capabilities":self.descriptors.keys().map(String::as_str).chain(["environment","filterSound"]).collect::<Vec<_>>(),"problems":self.problems.codes().collect::<Vec<_>>()}),
                )
            }
            "config.chunk" if self.initialized => self.transfers.upload(p, now.0),
            "config.load" if self.initialized && self.state.is_none() => self.load(p),
            "system.report" if self.state.is_some() => {
                use fl_engine::health::{Network, Reachability};
                use fl_runtime::health::SystemObservation;
                let reach = |k| match fl_rpc::bootstrap::text(p, k)? {
                    "reachable" => Ok(Reachability::Reachable),
                    "offline" => Ok(Reachability::Offline),
                    "unknown" => Ok(Reachability::Unknown),
                    _ => Err(Fault::Invalid),
                };
                let offset = utc_offset(p)?;
                let observation = match fl_rpc::bootstrap::text(p, "kind")? {
                    "offsetChanged" => {
                        self.app.set_utc_offset(offset.ok_or(Fault::Invalid)?);
                        return Ok(json!({}));
                    }
                    "suspended" => SystemObservation::Suspended,
                    "resumed" => SystemObservation::Resumed,
                    "networkChanged" => SystemObservation::NetworkChanged(Network {
                        lan: reach("lan")?,
                        internet: reach("internet")?,
                    }),
                    _ => return Err(Fault::Invalid),
                };
                if let Some(minutes) = offset {
                    self.app.set_utc_offset(minutes);
                }
                self.app.system(observation);
                Ok(json!({}))
            }
            "targets.start" if self.state.is_some() => {
                if let Some(minutes) = utc_offset(p)? {
                    self.app.set_utc_offset(minutes);
                }
                if let Some(pipelines) = self.deferred.take() {
                    self.app
                        .configure(&self.document, pipelines, self.generation);
                }
                Ok(json!({}))
            }
            "config.patch" if self.state.is_some() && self.deferred.is_none() => self.patch(p),
            "config.patch" | "targets.start" => Err(Fault::Startup),
            "storage.complete" if self.state.is_some() => self.complete(p),
            "platform.complete" if self.ui.platform => self.ui.complete(p, &self.document),
            "notifications.poll" if self.initialized => self.notification_poll(p),
            "notifications.report" if self.initialized => self.notification_report(p),
            "filters.inspect_uploaded" if self.state.is_some() => filters::inspect_cached(
                &self.document,
                p,
                self.transfers.take("filter").ok(),
                &mut self.coverage_cache,
            ),
            "config.get" if self.state.is_some() => self
                .state
                .as_ref()
                .and_then(|state| state.snapshot().document())
                .cloned()
                .ok_or(Fault::Unavailable),
            "env.report" if self.state.is_some() => self.sources.environment(p, &self.document),
            "filters.plan" if self.state.is_some() => {
                filters::plan(&self.document, p, self.transfers.take("filter").ok())
            }
            "sources.status" if self.state.is_some() => {
                let effects = self.sources.status(p, &self.document)?;
                // Removing a configured executable retires its session without reporting a process exit.
                for effect in effects {
                    match effect {
                        SessionEffect::Ended(session) => self.app.retire_session(session),
                        other => self.effects(vec![other]),
                    }
                }
                Ok(json!({}))
            }
            "process.snapshot" | "process.complete" | "process.failed" if self.state.is_some() => {
                let effects = self
                    .sources
                    .processes(method, p, now, self.clock.utc_now())?;
                self.effects(effects);
                Ok(json!({"sessions":self.sources.snapshot_sessions(p)}))
            }
            "status.snapshot" | "status.get" if self.state.is_some() => {
                self.reconcile();
                let mut view = self.app.snapshot();
                self.sources.project(&mut view, &self.document);
                view["bootstrapProblems"] = json!(
                    self.problems
                        .codes()
                        .chain(self.sources.diagnostics())
                        .collect::<BTreeSet<_>>()
                );
                view["lastOrigin"] = json!(self.last_origin);
                view["rejectedOpens"] = json!(self.rejected);
                view["lateStorageReplies"] = json!(self.late_storage_replies);
                Ok(view)
            }
            "config.load" | "env.report" | "sources.status" => Err(Fault::Startup),
            _ => Err(Fault::Unknown),
        }
    }
}

fn utc_offset(p: &Value) -> Result<Option<i64>> {
    p.get("utcOffsetMinutes")
        .map(|value| {
            value
                .as_i64()
                .filter(|minutes| (-840..=840).contains(minutes))
                .ok_or(Fault::Invalid)
        })
        .transpose()
}

#[cfg(test)]
mod tests;
