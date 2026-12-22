use super::inventory::{HomeAssistant, Inventory};
use super::platform::Upload;
use super::{
    ActionPlugin, Arc, BTreeMap, Bootstrap, Duration, Fault, Handle, MonoTime, Value, json,
};
use fl_contracts::generated::UiMethod;
use fl_domain::{
    action::PluginManifest,
    ids::{IntentId, OperationId, ProblemId, RunId},
};
use fl_engine::modes::ExecutionMode;
use fl_rpc::{
    ApplicationPort, ApplicationReply as Reply, ApplicationRequest, Caller, Command, Method,
    RpcFault,
};
use tokio::sync::oneshot;

pub(super) type Outcome = Result<Value, RpcFault>;
type Plugin = (PluginManifest, Arc<dyn ActionPlugin>);
const SCAN_TIMEOUT: Duration = Duration::from_secs(10);
pub(super) struct Services {
    pub platform: bool,
    pub settings_dirty: bool,
    pub patch: Option<OperationId>,
    pub ready: Vec<(OperationId, Outcome)>,
    pub pending: BTreeMap<OperationId, MonoTime>,
    pub uploads: BTreeMap<Caller, Upload>,
    pub serial: u64,
    pub inventory: Inventory,
    pub game_discovery: Option<OperationId>,
    scan: Option<OperationId>,
    scan_after: MonoTime,
    plugins: BTreeMap<String, Plugin>,
    executor: Handle,
    validations: BTreeMap<OperationId, oneshot::Receiver<Outcome>>,
    dashboard: fl_runtime::application::DashboardCache,
    changed: std::collections::BTreeSet<String>,
    last: Value,
    revision: u64,
}

impl Services {
    pub fn new(
        plugins: &[Plugin],
        executor: Handle,
        ha: Option<HomeAssistant>,
        obs: Arc<fl_plugin_obs::Obs>,
        wled: Option<Arc<fl_plugin_wled::Wled>>,
    ) -> Self {
        Self {
            platform: false,
            settings_dirty: false,
            patch: None,
            ready: Vec::new(),
            pending: BTreeMap::new(),
            uploads: BTreeMap::new(),
            serial: 0,
            inventory: Inventory::new(ha, obs, wled, executor.clone()),
            game_discovery: None,
            scan: None,
            scan_after: MonoTime::default(),
            plugins: plugins
                .iter()
                .map(|p| (p.0.id.0.clone(), p.clone()))
                .collect(),
            executor,
            validations: BTreeMap::new(),
            dashboard: Default::default(),
            changed: Default::default(),
            last: json!({}),
            revision: 0,
        }
    }
    pub fn mutating(&self) -> bool {
        !self.pending.is_empty() || self.settings_dirty
    }
    pub fn poll(&mut self, now: MonoTime) {
        self.pending.retain(|id, end| {
            if *end > now {
                return true;
            }
            self.ready.push((*id, Err(RpcFault::Timeout)));
            false
        });
        self.uploads.retain(|_, u| u.end > now);
        self.validations.retain(|id, rx| {
            let outcome = match rx.try_recv() {
                Ok(value) => value,
                Err(oneshot::error::TryRecvError::Empty) => return true,
                Err(oneshot::error::TryRecvError::Closed) => Err(RpcFault::Internal),
            };
            self.ready.push((*id, outcome));
            false
        });
    }
    pub fn deadline(&self) -> Option<MonoTime> {
        self.pending
            .values()
            .copied()
            .chain(self.uploads.values().map(|u| u.end))
            .min()
    }
    fn validate(&mut self, id: OperationId, target: &Value) -> Result<Reply, RpcFault> {
        if self.validations.len() >= 8 {
            return Err(RpcFault::Busy);
        }
        let (_, plugin) = self
            .plugins
            .get(
                target["plugin"]
                    .as_str()
                    .ok_or_else(|| RpcFault::invalid("/target/plugin"))?,
            )
            .ok_or_else(|| RpcFault::invalid("/target/plugin"))?;
        let ctx = fl_runtime::application::validation(target)
            .ok_or_else(|| RpcFault::invalid("/target"))?;
        let plugin = plugin.clone();
        let (tx, rx) = oneshot::channel();
        self.executor.spawn(async move {
            let result =
                match tokio::time::timeout(Duration::from_secs(5), plugin.validate(ctx)).await {
                    Ok(Ok(())) => Ok(Value::Null),
                    Ok(Err(issues)) => Err(RpcFault::InvalidParams {
                        paths: issues.into_iter().map(|i| i.path).collect(),
                    }),
                    Err(_) => Err(RpcFault::Timeout),
                };
            let _disconnected = tx.send(result);
        });
        self.validations.insert(id, rx);
        Ok(Reply::Pending)
    }
}
fn numeric(p: &Value, key: &str) -> Result<u64, RpcFault> {
    p[key]
        .as_str()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| RpcFault::invalid(&format!("/{key}")))
}
impl<C: Send + 'static> Bootstrap<C> {
    pub(crate) fn take_completions(&mut self) -> Vec<(OperationId, Outcome)> {
        self.poll_ui(self.clock.now());
        std::mem::take(&mut self.ui.ready)
    }
    pub(super) fn poll_ui(&mut self, now: MonoTime) {
        self.ui.poll(now);
        let revision = self.state.as_ref().map(|state| state.snapshot().revision());
        self.ui.inventory.poll(now, revision, &mut self.ui.ready);
    }
    pub(crate) fn disconnect(&mut self, caller: Caller) {
        self.ui.uploads.remove(&caller);
        self.ui.inventory.disconnect(caller);
    }
    pub(crate) fn status(&mut self) -> &Value {
        self.reconcile();
        let mut changes = self
            .app
            .dashboard_changes(50, &mut self.ui.dashboard, &self.ui.last);
        self.sources.project(&mut changes, &self.document);
        let mut changed = false;
        if let Value::Object(fields) = changes {
            for (key, value) in fields {
                if self.ui.last.get(&key) != Some(&value) {
                    self.ui.last[&key] = value;
                    self.ui.changed.insert(key);
                    changed = true;
                }
            }
        }
        if changed {
            self.ui.revision = self.ui.revision.saturating_add(1);
            self.ui.last["revision"] = json!(self.ui.revision);
        }
        &self.ui.last
    }
    pub(crate) fn projection(&mut self) -> (&Value, &std::collections::BTreeSet<String>) {
        self.status();
        (&self.ui.last, &self.ui.changed)
    }
    pub(crate) fn projected(&mut self) {
        self.ui.changed.clear();
    }

    fn scan(&mut self, id: OperationId, params: Value) -> Result<Reply, RpcFault> {
        let now = self.clock.now();
        if now < self.ui.scan_after
            || self
                .ui
                .scan
                .is_some_and(|id| self.ui.pending.contains_key(&id))
        {
            return Err(RpcFault::Busy);
        }
        let reply = self.dispatch(id, "discovery.scan", params, false)?;
        let deadline = now.after(SCAN_TIMEOUT);
        self.ui.pending.insert(id, deadline);
        self.ui.scan = Some(id);
        self.ui.scan_after = deadline;
        Ok(reply)
    }
    fn discover_games(&mut self, id: OperationId, params: Value) -> Result<Reply, RpcFault> {
        if self
            .ui
            .game_discovery
            .is_some_and(|active| self.ui.pending.contains_key(&active))
        {
            return Err(RpcFault::Busy);
        }
        let reply = self.dispatch(id, "games.discover", params, false)?;
        self.ui
            .pending
            .insert(id, self.clock.now().after(Duration::from_secs(10)));
        self.ui.game_discovery = Some(id);
        Ok(reply)
    }
    fn service(&mut self, request: ApplicationRequest) -> Result<Reply, RpcFault> {
        use UiMethod::*;
        let operation = || request.operation.ok_or(RpcFault::Internal);
        let name = request.method.name();
        let result = match request.command {
            Command::Host { params, .. } => self.request(name, &params).map_err(|e| match e {
                Fault::Invalid => RpcFault::invalid("/params"),
                Fault::Busy => RpcFault::Busy,
                Fault::Unknown => RpcFault::MethodNotFound,
                _ => RpcFault::Internal,
            })?,
            Command::StatusSnapshot => self.status().clone(),
            Command::ConfigGet => self
                .state
                .as_ref()
                .and_then(|s| s.snapshot().document())
                .cloned()
                .ok_or(RpcFault::ReadOnly)?,
            Command::ConfigValidate { document } => {
                self.config.validate_document(document, &self.bindings())?;
                Value::Null
            }
            Command::ConfigPatch { revision, patch } => {
                let id = operation()?;
                self.stage(revision, patch)?;
                self.ui.patch = Some(id);
                return Ok(Reply::Pending);
            }
            Command::Pause => {
                self.app.change_mode(Some(ExecutionMode::Paused))?;
                Value::Null
            }
            Command::Resume => {
                self.app.change_mode(None)?;
                Value::Null
            }
            Command::SetMode(mode) => {
                self.app.change_mode(Some(mode))?;
                Value::Null
            }
            Command::Simulate { draft, simulation } => {
                let mut document = self.document.clone();
                document["pipelines"] = json!([draft]);
                let plan = self.config.compile_preview(document, &self.bindings())?;
                Value::Array(self.app.simulate(simulation, plan))
            }
            Command::DryRun(event) => Value::Array(self.app.preview(event)?),
            Command::TestEvent(event) => Value::Array(self.app.test_event(event)?),
            Command::TestAction {
                target_id,
                action,
                params,
                revision,
            } => {
                if let Some(expected) = revision {
                    let current = self
                        .state
                        .as_ref()
                        .ok_or(RpcFault::Busy)?
                        .snapshot()
                        .revision();
                    if expected != current {
                        return Err(RpcFault::Conflict { current });
                    }
                    if self.app.config_revision() != Some(current) {
                        return Err(RpcFault::Busy);
                    }
                }
                let bindings = self.bindings();
                self.app
                    .test_action(&target_id, &action, params, &bindings)
                    .map_err(|fault| {
                        use fl_runtime::application::TestActionFault::*;
                        match fault {
                            Mode(e) => e.into(),
                            InvalidTarget => RpcFault::invalid("/targetId"),
                            InvalidAction => RpcFault::invalid("/action"),
                            InvalidParams => RpcFault::invalid("/params"),
                            Internal => RpcFault::Internal,
                        }
                    })?
            }
            Command::DiscoverPlugin {
                target_id,
                revision,
            } => {
                return self.discover_plugin(operation()?, request.caller, target_id, revision);
            }
            Command::SetSecret { id, value } => {
                let value =
                    std::str::from_utf8(value.expose()).map_err(|_| RpcFault::invalid("/value"))?;
                return self.dispatch(operation()?, name, json!({"id":id,"value":value}), false);
            }
            Command::DeleteSecret(reference) => {
                return self.dispatch(
                    operation()?,
                    name,
                    json!({"reference":reference.as_str()}),
                    false,
                );
            }
            Command::Service { method, params } => match method {
                DiscoveryScan => return self.scan(operation()?, params),
                HaLogin => return self.dispatch(operation()?, name, params, false),
                GamesDiscover => return self.discover_games(operation()?, params),
                ProblemsList => self.status()["problems"].clone(),
                ProblemsAck => {
                    if !self
                        .app
                        .acknowledge(ProblemId(numeric(&params, "problemId")?))
                    {
                        return Err(RpcFault::invalid("/problemId"));
                    }
                    Value::Null
                }
                HealthCheck | HealthCheckAll => {
                    if !self.app.check_health(params.get("subject")) {
                        return Err(RpcFault::invalid("/subject"));
                    }
                    Value::Null
                }
                PluginsList => Value::Array(
                    self.ui
                        .plugins
                        .values()
                        .map(|(manifest, _)| fl_runtime::application::manifest_view(manifest))
                        .collect::<Option<_>>()
                        .ok_or(RpcFault::Internal)?,
                ),
                PluginsValidate => return self.ui.validate(operation()?, &params["target"]),
                RunsGet => self
                    .app
                    .run(RunId(numeric(&params, "runId")?))
                    .ok_or_else(|| RpcFault::invalid("/runId"))?,
                TestsFeedback => {
                    if !self.app.feedback(
                        RunId(numeric(&params, "runId")?),
                        IntentId(numeric(&params, "intentId")?),
                        params["observed"] == true,
                    ) {
                        return Err(RpcFault::invalid("/intentId"));
                    }
                    Value::Null
                }
                SoundsUploadBegin | SoundsUploadChunk | SoundsUploadFinish | SoundsUploadCancel => {
                    return self.upload(request.caller, method, params, request.operation);
                }
                SourcesRecheck | SourcesRestart | FiltersInspect | FiltersGenerate
                | FiltersRegenerate | SoundsFolders | SoundsImport | SoundsPreview
                | SoundsRestore => {
                    return self.dispatch(operation()?, name, params, true);
                }
                _ => return Err(RpcFault::MethodNotFound),
            },
        };
        Ok(Reply::Immediate(result))
    }
}
impl<C: Send + 'static> ApplicationPort for Bootstrap<C> {
    fn now(&self) -> MonoTime {
        self.clock.now()
    }
    fn execution_mode(&self) -> ExecutionMode {
        self.app.mode()
    }
    fn supports(&self, method: &Method) -> bool {
        match method {
            Method::Ui(
                UiMethod::SourcesRecheck
                | UiMethod::SourcesRestart
                | UiMethod::FiltersInspect
                | UiMethod::FiltersGenerate
                | UiMethod::FiltersRegenerate
                | UiMethod::SoundsFolders
                | UiMethod::SoundsImport
                | UiMethod::SoundsPreview
                | UiMethod::SoundsRestore
                | UiMethod::SoundsUploadBegin
                | UiMethod::SoundsUploadChunk
                | UiMethod::SoundsUploadFinish
                | UiMethod::SoundsUploadCancel
                | UiMethod::DiscoveryScan
                | UiMethod::HaLogin
                | UiMethod::GamesDiscover
                | UiMethod::SecretsSet
                | UiMethod::SecretsDelete,
            ) => self.ui.platform,
            _ => true,
        }
    }
    fn call(&mut self, request: ApplicationRequest) -> Result<Reply, RpcFault> {
        if self.stopping || self.state.is_none() && matches!(request.method, Method::Ui(_)) {
            return Err(RpcFault::Busy);
        }
        self.service(request)
    }
}
