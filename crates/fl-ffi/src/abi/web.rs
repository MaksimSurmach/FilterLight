use super::lifecycle::{answer, send};
use super::{Control, Epoch, Input, ReplyPermit, Request, Status};
use fl_domain::{diagnostics::Severity, time::Clock as _};
use fl_rpc::bootstrap::{Fault, text};
use fl_runtime::ingress::Refusal;
use fl_web::{
    ActorFault, ActorSession, AuthFault, BindRequest, LoopbackServer, NOTIFICATION_CAPACITY,
    ServerFault, ServerFuture, StartupImpact, StaticAssets, UiActor, UiServer,
};
use futures_util::{FutureExt as _, future::select_all};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::{collections::BTreeMap, future::Future, panic::AssertUnwindSafe};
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
    jobs: JoinSet<()>,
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

    pub(super) fn manage(
        &mut self,
        command: Request,
        executor: &Handle,
        preferred: Option<u16>,
    ) -> Result<(), Status> {
        let Request { packet, reply } = command;
        let server = self.server.clone();
        let id = packet["id"].clone();
        match packet["method"].as_str() {
            Some("ui.start") => {
                let (root, impact) = match parse_start(&packet["params"]) {
                    Ok(args) => args,
                    Err(fault) => {
                        return reply.send(answer(&id, Err(fault))?).map_err(Status::from);
                    }
                };
                let Ok(start) = self.starts.clone().try_acquire_owned() else {
                    return reply
                        .send(answer(&id, Err(Fault::Busy))?)
                        .map_err(Status::from);
                };
                self.spawn_reply(executor, id, reply, async move {
                    let _start = start;
                    let assets = tokio::task::spawn_blocking(move || {
                        StaticAssets::from_vite_directory(&root)
                    })
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .ok_or(UiJobFault::Start(ServerFault::Bind(impact)))?;
                    let endpoint = server
                        .start_preferred(BindRequest { assets, impact }, preferred)
                        .await
                        .map_err(UiJobFault::Start)?;
                    Ok(json!({ "origin": endpoint.origin(), "port": endpoint.address().port() }))
                });
            }
            Some("ui.launch") => {
                if !(packet["params"].is_null()
                    || packet["params"]
                        .as_object()
                        .is_some_and(serde_json::Map::is_empty))
                {
                    return reply
                        .send(answer(&id, Err(Fault::Invalid))?)
                        .map_err(Status::from);
                }
                self.spawn_reply(executor, id, reply, async move {
                    match server.issue_launch().await {
                        Ok(launch) => Ok(json!({"launchUrl":launch.as_str()})),
                        Err(AuthFault::Busy) => Err(UiJobFault::Bootstrap(Fault::Busy)),
                        Err(AuthFault::Denied | AuthFault::Unavailable) => {
                            Err(UiJobFault::Bootstrap(Fault::Unavailable))
                        }
                    }
                });
            }
            _ => {
                return reply
                    .send(answer(&id, Err(Fault::Unknown))?)
                    .map_err(Status::from);
            }
        }
        Ok(())
    }

    fn spawn_reply(
        &mut self,
        executor: &Handle,
        id: Value,
        reply: ReplyPermit,
        job: impl Future<Output = Result<Value, UiJobFault>> + Send + 'static,
    ) {
        self.jobs.spawn_on(
            async move {
                let result = AssertUnwindSafe(job)
                    .catch_unwind()
                    .await
                    .unwrap_or(Err(UiJobFault::Bootstrap(Fault::Unavailable)));
                let packet = match result {
                    Ok(value) => json!({"jsonrpc":"2.0","id":id,"result":value}),
                    Err(fault) => json!({"jsonrpc":"2.0","id":id,"error":fault.response()}),
                };
                // A disabled callback cannot receive a second reply. The UI
                // request ends here, while the core keeps processing other work.
                let _delivery = send(reply, &packet);
            },
            executor,
        );
    }

    pub(super) fn reap(&mut self) {
        while self.jobs.try_join_next().is_some() {
            // Each job owns its reply and failure handling.
        }
    }

    pub(super) async fn stop(&mut self) -> Result<(), Refusal> {
        self.jobs.shutdown().await;
        self.server.stop().await.map_err(|_| Refusal::Faulted)
    }
}

enum UiJobFault {
    Bootstrap(Fault),
    Start(ServerFault),
}

impl UiJobFault {
    fn response(self) -> Value {
        match self {
            Self::Bootstrap(fault) => fault.response(),
            Self::Start(fault) => {
                let Some((code, severity)) = fault.diagnostic() else {
                    return Fault::Unavailable.response();
                };
                let severity = match severity {
                    Severity::Warning => "Warning",
                    Severity::Error => "Error",
                    Severity::Critical => "Critical",
                };
                json!({
                    "code": -32603, "message": fault.to_string(),
                    "data": { "code": code.0, "severity": severity }
                })
            }
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use fl_runtime::{host_dispatch::Outbox, ingress::channel};
    use std::time::Instant;

    #[tokio::test]
    async fn failed_ui_job_replies_unavailable_and_the_next_job_still_runs() {
        let (input, _ingress) = channel();
        let mut web = Web::new(input, Arc::new(Epoch(Instant::now())));
        let output = Outbox::default();
        let executor = Handle::current();

        web.spawn_reply(&executor, json!(1), output.reserve().unwrap(), async {
            panic!("synthetic UI worker fault");
        });
        web.jobs.join_next().await.unwrap().unwrap();
        web.reap();

        web.spawn_reply(&executor, json!(2), output.reserve().unwrap(), async {
            Ok(json!({}))
        });
        web.jobs.join_next().await.unwrap().unwrap();
        web.reap();

        output.close().unwrap();
        let mut replies = Vec::<Value>::new();
        output
            .dispatch(|_, value| {
                replies.push(serde_json::from_slice(&value).unwrap());
                true
            })
            .unwrap();
        assert_eq!(replies.len(), 2);
        assert_eq!(replies[0]["id"], 1);
        assert_eq!(replies[0]["error"], Fault::Unavailable.response());
        assert_eq!(replies[1]["id"], 2);
        assert_eq!(replies[1]["result"], json!({}));
    }
}
