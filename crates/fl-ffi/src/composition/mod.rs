mod filters;
mod secrets;
mod sources;
mod storage;
use fl_domain::{
    action::{ActionDescriptor, ActionPlugin},
    ids::{EventId, Generation},
    time::{Clock, MonoTime},
};
use fl_engine::{
    config::{ConfigService, ConfigState},
    sessions::{SessionEffect, VerifyDecision},
};
use fl_plugin_webhook::{ReqwestTransport, WebhookPlugin, encode_invocation};
use fl_rpc::bootstrap::{Fault, Result, Transfers};
use fl_runtime::{
    application::{Application, Bindings},
    host_dispatch::{Kind, Outbox},
    ingress::Ingress,
    plugins::{PluginRegistry, PluginRuntime, WorkerReport},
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
    config: ConfigService,
    state: Option<ConfigState>,
    document: Value,
    descriptors: BTreeMap<String, Vec<ActionDescriptor>>,
    generation: Generation,
    pending: Option<storage::Pending>,
    operation: u64,
    problems: BTreeSet<&'static str>,
    last_origin: Option<&'static str>,
    rejected: u64,
}

fn encode(plugin: &str, event: &Value, params: &str) -> Option<String> {
    match plugin {
        "webhook" => encode_invocation(&serde_json::from_value(event.clone()).ok()?, params)
            .ok()
            .map(|s| s.to_string()),
        _ => None,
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
        let mut registry = PluginRegistry::default();
        let mut descriptors = BTreeMap::new();
        let mut problems = BTreeSet::new();
        let secrets = Arc::new(secrets);
        match ReqwestTransport::new(Duration::from_secs(3)) {
            Ok(transport) => {
                let plugin = Arc::new(WebhookPlugin::new(
                    transport,
                    secrets.clone(),
                    clock.clone(),
                ));
                let manifest = plugin.manifest();
                descriptors.insert(manifest.id.0.clone(), manifest.actions.clone());
                registry
                    .register(manifest, plugin)
                    .map_err(|_| Fault::Startup)?;
            }
            Err(_) => {
                problems.insert("webhook.unavailable");
            }
        }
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
            config: ConfigService::new().map_err(|_| Fault::Startup)?,
            state: None,
            document: Value::Null,
            descriptors,
            generation: Generation(0),
            pending: None,
            operation: 0,
            problems,
            last_origin: None,
            rejected: 0,
        })
    }
    pub(crate) fn worker(&mut self, report: WorkerReport) {
        self.app.worker(report);
    }
    pub(crate) fn stop(&mut self) {
        if !self.stopping {
            self.stopping = true;
            self.app.shutdown();
        }
    }
    pub(crate) fn tick(&mut self) {
        let now = self.clock.now();
        self.transfers.expire(now.0);
        self.expire_storage(now);
        let effects = self.sources.tick(now, &self.out);
        self.effects(effects);
        self.app.tick();
    }
    pub(crate) fn next_deadline(&self, fallback: MonoTime) -> MonoTime {
        [
            self.app.next_deadline(),
            self.sources.deadline(),
            self.pending.as_ref().map(|p| p.deadline),
        ]
        .into_iter()
        .flatten()
        .fold(fallback, MonoTime::min)
    }
    fn effects(&mut self, effects: Vec<SessionEffect<Candidate>>) {
        for effect in effects {
            match effect {
                SessionEffect::Ended(session) => self.app.ended(session),
                SessionEffect::Raise(problem) => {
                    self.problems.insert(problem.diagnostic().0.0);
                }
                SessionEffect::Resolve(problem) => {
                    self.problems.remove(problem.diagnostic().0.0);
                }
                SessionEffect::Verification(VerifyDecision::Accepted {
                    session,
                    payload,
                    confidence,
                }) if !self.stopping && self.sources.current(&payload) => {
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
    fn route(&mut self, method: &str, p: &Value, now: MonoTime) -> Result<Value> {
        match method {
            "core.init" => {
                if self.initialized {
                    return Err(Fault::Busy);
                }
                let caps = p["capabilities"].as_array().ok_or(Fault::Invalid)?;
                for needed in ["storage", "process", "src.filterSound"] {
                    if !caps.iter().any(|v| v == needed) {
                        self.problems.insert("host.capability_missing");
                    }
                }
                self.initialized = true;
                Ok(
                    json!({"rpcVersion":"1.0.0","capabilities":["webhook","environment","filterSound"],"problems":self.problems}),
                )
            }
            "config.chunk" if self.initialized => self.transfers.upload(p, now.0),
            "config.load" if self.initialized && self.state.is_none() => self.load(p),
            "config.patch" if self.state.is_some() => self.patch(p),
            "storage.complete" if self.state.is_some() => self.complete(p),
            "config.get" if self.state.is_some() => self
                .state
                .as_ref()
                .and_then(|state| state.snapshot().document())
                .cloned()
                .ok_or(Fault::Unavailable),
            "env.report" if self.state.is_some() => {
                let result = self.sources.environment(p)?;
                match result["problem"].as_str() {
                    Some("source.no_detector") => {
                        self.problems.insert("source.no_detector");
                    }
                    Some("source.fallback_oplock") => {
                        self.problems.remove("source.no_detector");
                        self.problems.insert("source.fallback_oplock");
                    }
                    _ if result["decision"] == "cloudfiles" => {
                        self.problems.remove("source.no_detector");
                        self.problems.remove("source.fallback_oplock");
                    }
                    _ => {}
                }
                Ok(result)
            }
            "filters.plan" if self.state.is_some() => {
                filters::plan(&self.document, p, self.transfers.take("filter").ok())
            }
            "sources.status" if self.state.is_some() => {
                self.sources.status(p, &self.document)?;
                Ok(json!({}))
            }
            "process.snapshot" | "process.complete" | "process.failed" if self.state.is_some() => {
                let effects = self
                    .sources
                    .processes(method, p, now, self.clock.utc_now())?;
                self.effects(effects);
                Ok(json!({}))
            }
            "status.snapshot" | "status.get" if self.state.is_some() => {
                let mut view = self.app.snapshot();
                view["bootstrapProblems"] = json!(self.problems);
                view["lastOrigin"] = json!(self.last_origin);
                view["rejectedOpens"] = json!(self.rejected);
                Ok(view)
            }
            "config.load" | "env.report" | "sources.status" => Err(Fault::Startup),
            _ => Err(Fault::Unknown),
        }
    }
}

#[cfg(test)]
mod tests;
