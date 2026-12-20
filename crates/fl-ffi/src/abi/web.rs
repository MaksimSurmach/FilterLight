use super::lifecycle::{answer, send};
use super::{Control, Epoch, Input, Request, Status};
use fl_domain::{diagnostics::Severity, time::Clock as _};
use fl_rpc::bootstrap::{Fault, text};
use fl_runtime::ingress::Refusal;
use fl_web::{
    ActorFault, ActorSession, AuthFault, BindRequest, LoopbackServer, NOTIFICATION_CAPACITY,
    ServerFault, ServerFuture, StartupImpact, StaticAssets, UiActor, UiServer,
};
use futures_util::future::select_all;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::{
    runtime::Handle,
    sync::{Notify, Semaphore, mpsc, oneshot},
    task::JoinSet,
};

pub(super) struct UiRequest {
    pub(super) session: ActorSession,
    pub(super) packet: Value,
    pub(super) reply: oneshot::Sender<Result<Value, ActorFault>>,
}

/// The socket workers own transport handles. The actor owns the Controller,
/// subscriber queues, and operations.
pub(super) struct Bridge {
    input: Input,
    clock: Arc<Epoch>,
    sockets: Mutex<BTreeMap<ActorSession, mpsc::Sender<Value>>>,
    changed: Notify,
}

impl Bridge {
    pub(super) fn sockets(&self) -> Result<BTreeMap<ActorSession, mpsc::Sender<Value>>, Refusal> {
        self.sockets
            .lock()
            .map(|active| active.clone())
            .map_err(|_| Refusal::Faulted)
    }

    pub(super) fn contains(&self, session: ActorSession) -> bool {
        self.sockets
            .lock()
            .is_ok_and(|sockets| sockets.contains_key(&session))
    }

    pub(super) fn drop_all(&self) {
        if let Ok(mut sockets) = self.sockets.lock() {
            sockets.clear();
        }
        self.changed.notify_one();
    }

    pub(super) async fn wait(&self, blocked: Vec<mpsc::Sender<Value>>) {
        if blocked.is_empty() {
            self.changed.notified().await;
        } else {
            // Reserve without removing a Controller message. Dropping this
            // permit returns capacity before the actor drains a message.
            let ready = select_all(
                blocked
                    .into_iter()
                    .map(|sender| Box::pin(sender.reserve_owned())),
            );
            tokio::select! {
                _ = self.changed.notified() => {}
                _ = ready => {}
            }
        }
    }
}

impl UiActor for Bridge {
    fn open(&self, session: ActorSession) -> Result<mpsc::Receiver<Value>, ActorFault> {
        if self.input.stats().map_err(actor_fault)?.stopping {
            return Err(ActorFault::Unavailable);
        }
        let (sender, receiver) = mpsc::channel(NOTIFICATION_CAPACITY);
        self.sockets
            .lock()
            .map_err(|_| ActorFault::Unavailable)?
            .insert(session, sender);
        self.changed.notify_one();
        Ok(receiver)
    }

    fn request(
        &self,
        session: ActorSession,
        packet: Value,
    ) -> ServerFuture<'_, Result<Value, ActorFault>> {
        Box::pin(async move {
            let permit = self
                .input
                .reserve_control(self.clock.now())
                .map_err(actor_fault)?;
            let (reply, result) = oneshot::channel();
            permit
                .complete(Control::Ui(UiRequest {
                    session,
                    packet,
                    reply,
                }))
                .map_err(actor_fault)?;
            result.await.map_err(|_| ActorFault::Unavailable)?
        })
    }

    fn close(&self, session: ActorSession) {
        if let Ok(mut sockets) = self.sockets.lock() {
            sockets.remove(&session);
        }
        self.changed.notify_one();
    }
}

fn actor_fault(refusal: Refusal) -> ActorFault {
    match refusal {
        Refusal::Busy => ActorFault::Busy,
        _ => ActorFault::Unavailable,
    }
}

pub(super) struct Web {
    pub(super) bridge: Arc<Bridge>,
    server: Arc<LoopbackServer>,
    starts: Arc<Semaphore>,
    jobs: JoinSet<Result<(), Status>>,
}

impl Web {
    pub(super) fn new(input: Input, clock: Arc<Epoch>) -> Self {
        let bridge = Arc::new(Bridge {
            input,
            clock,
            sockets: Mutex::default(),
            changed: Notify::new(),
        });
        Self {
            server: Arc::new(LoopbackServer::new(bridge.clone())),
            bridge,
            starts: Arc::new(Semaphore::new(1)),
            jobs: JoinSet::new(),
        }
    }

    pub(super) fn manage(&mut self, command: Request, executor: &Handle) -> Result<(), Status> {
        let Request { packet, reply } = command;
        let server = self.server.clone();
        let starts = self.starts.clone();
        match packet["method"].as_str() {
            Some("ui.start") => {
                let (root, impact) = match parse_start(&packet["params"]) {
                    Ok(args) => args,
                    Err(fault) => {
                        return reply
                            .send(answer(&packet["id"], Err(fault))?)
                            .map_err(Status::from);
                    }
                };
                let Ok(start) = starts.try_acquire_owned() else {
                    return reply
                        .send(answer(&packet["id"], Err(Fault::Busy))?)
                        .map_err(Status::from);
                };
                self.jobs.spawn_on(async move {
                    let _start = start;
                    let result = match tokio::task::spawn_blocking(move || StaticAssets::from_vite_directory(&root)).await {
                        Ok(Ok(assets)) => server.start(BindRequest { assets, impact }).await,
                        _ => Err(ServerFault::Bind(impact)),
                    };
                    let wire = match result {
                        Ok(endpoint) => json!({
                            "jsonrpc": "2.0", "id": packet["id"],
                            "result": { "origin": endpoint.origin(), "port": endpoint.address().port() }
                        }),
                        Err(fault) => {
                            let error = if let Some((code, severity)) = fault.diagnostic() {
                                let severity = match severity {
                                    Severity::Warning => "Warning",
                                    Severity::Error => "Error",
                                    Severity::Critical => "Critical",
                                };
                                json!({
                                    "code": -32603, "message": fault.to_string(),
                                    "data": { "code": code.0, "severity": severity }
                                })
                            } else {
                                Fault::Unavailable.response()
                            };
                            json!({"jsonrpc":"2.0","id":packet["id"],"error":error})
                        }
                    };
                    send(reply, &wire)
                }, executor);
            }
            Some("ui.launch") => {
                if !(packet["params"].is_null()
                    || packet["params"]
                        .as_object()
                        .is_some_and(serde_json::Map::is_empty))
                {
                    return reply
                        .send(answer(&packet["id"], Err(Fault::Invalid))?)
                        .map_err(Status::from);
                }
                self.jobs.spawn_on(
                    async move {
                        let result = match server.issue_launch().await {
                            Ok(launch) => Ok(json!({"launchUrl":launch.as_str()})),
                            Err(AuthFault::Busy) => Err(Fault::Busy),
                            Err(AuthFault::Denied | AuthFault::Unavailable) => {
                                Err(Fault::Unavailable)
                            }
                        };
                        reply
                            .send(answer(&packet["id"], result)?)
                            .map_err(Status::from)
                    },
                    executor,
                );
            }
            _ => {
                return reply
                    .send(answer(&packet["id"], Err(Fault::Unknown))?)
                    .map_err(Status::from);
            }
        }
        Ok(())
    }

    pub(super) fn reap(&mut self) -> Result<(), Refusal> {
        while let Some(join) = self.jobs.try_join_next() {
            if !matches!(join, Ok(Ok(()))) {
                return Err(Refusal::Faulted);
            }
        }
        Ok(())
    }

    pub(super) async fn stop(&mut self) -> Result<(), Refusal> {
        self.jobs.shutdown().await;
        self.server.stop().await.map_err(|_| Refusal::Faulted)
    }
}

fn parse_start(value: &Value) -> Result<(PathBuf, StartupImpact), Fault> {
    if !value.as_object().is_some_and(|object| object.len() == 2) {
        return Err(Fault::Invalid);
    }
    let path = PathBuf::from(text(value, "assetsDir")?);
    if !path.is_absolute() {
        return Err(Fault::Invalid);
    }
    let impact = match text(value, "impact")? {
        "automationContinues" => StartupImpact::AutomationContinues,
        "setupUnavailable" => StartupImpact::SetupUnavailable,
        _ => return Err(Fault::Invalid),
    };
    Ok((path, impact))
}
