use super::{Arc, BTreeMap, Bootstrap, Duration, Handle, MonoTime, Value, controller::Outcome};
use fl_domain::{
    action::{FaultKind, ValidateContext},
    ids::{OperationId, Revision},
};
use fl_plugin_home_assistant::{HomeAssistantPlugin, ReqwestHaTransport};
use fl_rpc::{ApplicationReply as Reply, Caller, RpcFault};
use tokio::{sync::oneshot, task::AbortHandle};

const TIMEOUT: Duration = Duration::from_secs(5);
const MAX_ACTIVE: usize = 4;

pub(super) type HomeAssistant = Arc<HomeAssistantPlugin<ReqwestHaTransport>>;

pub(super) struct Inventory {
    plugin: Option<HomeAssistant>,
    obs: Arc<fl_plugin_obs::Obs>,
    wled: Option<Arc<fl_plugin_wled::Wled>>,
    executor: Handle,
    active: BTreeMap<OperationId, Lookup>,
}

struct Lookup {
    caller: Caller,
    revision: Revision,
    target: String,
    deadline: MonoTime,
    response: oneshot::Receiver<Outcome>,
    worker: AbortHandle,
}

impl Drop for Lookup {
    fn drop(&mut self) {
        self.worker.abort();
    }
}

impl Inventory {
    pub fn new(
        plugin: Option<HomeAssistant>,
        obs: Arc<fl_plugin_obs::Obs>,
        wled: Option<Arc<fl_plugin_wled::Wled>>,
        executor: Handle,
    ) -> Self {
        Self {
            plugin,
            obs,
            wled,
            executor,
            active: BTreeMap::new(),
        }
    }

    pub fn disconnect(&mut self, caller: Caller) {
        self.active.retain(|_, lookup| lookup.caller != caller);
    }

    pub fn cancel(&mut self) {
        self.active.clear();
    }

    pub fn poll(
        &mut self,
        now: MonoTime,
        current: Option<Revision>,
        ready: &mut Vec<(OperationId, Outcome)>,
    ) {
        self.active.retain(|id, lookup| {
            let outcome = if current != Some(lookup.revision) {
                Err(current.map_or(RpcFault::ReadOnly, |current| RpcFault::Conflict { current }))
            } else if now >= lookup.deadline {
                Err(RpcFault::Timeout)
            } else {
                match lookup.response.try_recv() {
                    Ok(value) => value,
                    Err(oneshot::error::TryRecvError::Empty) => return true,
                    Err(oneshot::error::TryRecvError::Closed) => Err(RpcFault::Internal),
                }
            };
            ready.push((*id, outcome));
            false
        });
    }

    fn start(
        &mut self,
        id: OperationId,
        caller: Caller,
        revision: Revision,
        target: String,
        (plugin, settings): (&str, ValidateContext),
        now: MonoTime,
    ) -> Result<Reply, RpcFault> {
        if self.active.len() >= MAX_ACTIVE || self.active.values().any(|job| job.target == target) {
            return Err(RpcFault::Busy);
        }
        let deadline = now.after(TIMEOUT);
        let discover: fl_domain::action::PluginFuture<_> = match plugin {
            "home-assistant" => {
                let plugin = self.plugin.clone().ok_or(RpcFault::MethodNotFound)?;
                Box::pin(async move { plugin.inventory(settings, deadline).await })
            }
            "wled" => {
                let wled = self.wled.clone().ok_or(RpcFault::MethodNotFound)?;
                Box::pin(async move { wled.inventory(settings, deadline).await })
            }
            "obs" => {
                let obs = self.obs.clone();
                Box::pin(async move { obs.inventory(settings, deadline).await })
            }
            _ => return Err(RpcFault::invalid("/targetId")),
        };
        let (sender, response) = oneshot::channel();
        let worker = self.executor.spawn(async move {
            let result = tokio::time::timeout(TIMEOUT, discover).await;
            let result = match result {
                Ok(Ok(value)) => Ok(value),
                Ok(Err(fault)) if fault.kind != FaultKind::Timeout => Err(RpcFault::Plugin(fault)),
                Ok(Err(_)) | Err(_) => Err(RpcFault::Timeout),
            };
            let _disconnected = sender.send(result);
        });
        self.active.insert(
            id,
            Lookup {
                caller,
                revision,
                target,
                deadline,
                response,
                worker: worker.abort_handle(),
            },
        );
        Ok(Reply::Pending)
    }
}

impl<C: Send + 'static> Bootstrap<C> {
    pub(super) fn discover_plugin(
        &mut self,
        id: OperationId,
        caller: Caller,
        target_id: String,
        revision: Revision,
    ) -> Result<Reply, RpcFault> {
        let config = self.state.as_ref().ok_or(RpcFault::ReadOnly)?.snapshot();
        let current = config.revision();
        if current != revision {
            return Err(RpcFault::Conflict { current });
        }
        if self.deferred.is_some() {
            return Err(RpcFault::Busy);
        }
        let settings = config.document().ok_or(RpcFault::ReadOnly)?;
        let target = settings
            .get("targets")
            .and_then(Value::as_array)
            .and_then(|targets| {
                targets
                    .iter()
                    .find(|target| target["id"].as_str() == Some(target_id.as_str()))
            })
            .filter(|target| target["enabled"] != false)
            .ok_or_else(|| RpcFault::invalid("/targetId"))?;
        let settings = fl_runtime::application::validation(target)
            .ok_or_else(|| RpcFault::invalid("/targetId"))?;
        self.ui.inventory.start(
            id,
            caller,
            revision,
            target_id,
            (
                target["plugin"]
                    .as_str()
                    .ok_or_else(|| RpcFault::invalid("/targetId"))?,
                settings,
            ),
            self.clock.now(),
        )
    }
}
