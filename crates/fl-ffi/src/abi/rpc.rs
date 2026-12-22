use super::web::{Bridge, UiRequest};
use super::{Control, Epoch, Status, lifecycle::send};
use crate::composition::Bootstrap;
use fl_domain::time::{Clock, MonoTime};
use fl_rpc::{
    ApplicationPort, ApplicationReply, ApplicationRequest, Caller, Controller, Method, RpcFault,
};
use fl_runtime::{
    host_dispatch::{DispatchError, Outbox},
    ingress::Refusal,
};
use fl_web::{ActorFault, ActorSession};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use tokio::sync::mpsc;

pub(super) struct Rpc {
    pub(super) controller: Controller,
    attached: BTreeSet<ActorSession>,
    projection: Projection,
}

impl Rpc {
    pub(super) fn new() -> Result<Self, Status> {
        Ok(Self {
            controller: Controller::new().map_err(|_| Status::Faulted)?,
            attached: BTreeSet::new(),
            projection: Projection::default(),
        })
    }

    pub(super) fn dispatch(
        &mut self,
        caller: Caller,
        packet: &Value,
        app: Option<&mut Bootstrap<Control>>,
        clock: &Epoch,
    ) -> Result<Value, Status> {
        let bytes = serde_json::to_vec(packet).map_err(|_| Status::Faulted)?;
        let mut idle = IdlePort(clock);
        let port: &mut dyn ApplicationPort = if let Some(app) = app {
            if matches!(
                packet["method"].as_str(),
                Some("status.subscribe" | "status.snapshot")
            ) {
                self.project(app).map_err(|_| Status::Faulted)?;
            }
            app
        } else {
            &mut idle
        };
        Ok(self.controller.receive(caller, &bytes, port))
    }

    pub(super) fn web_request(
        &mut self,
        request: UiRequest,
        bridge: &Bridge,
        app: Option<&mut Bootstrap<Control>>,
        clock: &Epoch,
    ) {
        // A sender whose waiting socket is gone cannot admit new work.
        if !request.reply.is_closed() {
            let response = if bridge.contains(request.session) {
                let caller = Caller::AuthenticatedUi(request.session);
                self.attached.insert(request.session);
                self.dispatch(caller, &request.packet, app, clock)
                    .map_err(|_| ActorFault::Unavailable)
            } else {
                Err(ActorFault::Unavailable)
            };
            // Once admitted, the application settles work even if the socket disconnects.
            let _disconnected = request.reply.send(response);
        }
    }

    pub(super) fn project(&mut self, app: &mut Bootstrap<Control>) -> Result<(), RpcFault> {
        let (view, changed) = app.projection();
        self.projection
            .update(view, changed, &mut self.controller)?;
        app.projected();
        Ok(())
    }

    pub(super) fn ui_notifications(
        &mut self,
        bridge: &Bridge,
        mut app: Option<&mut Bootstrap<Control>>,
    ) -> Result<Vec<mpsc::Sender<Value>>, Refusal> {
        let sockets = bridge.sockets()?;
        self.attached.retain(|session| {
            if sockets.contains_key(session) {
                return true;
            }
            let caller = Caller::AuthenticatedUi(*session);
            self.controller.disconnect(caller);
            if let Some(app) = app.as_deref_mut() {
                app.disconnect(caller);
            }
            false
        });
        let mut blocked = Vec::new();
        for session in &self.attached {
            let Some(sender) = sockets.get(session) else {
                continue;
            };
            match sender.try_reserve() {
                Ok(permit) => {
                    let caller = Caller::AuthenticatedUi(*session);
                    if let Some(message) = self.controller.drain_notifications(caller, 1).pop() {
                        permit.send(message);
                        // Receiving this handoff must wake an idle actor to
                        // continue draining the Controller queue.
                        blocked.push(sender.clone());
                    }
                }
                Err(mpsc::error::TrySendError::Full(_)) => blocked.push(sender.clone()),
                Err(mpsc::error::TrySendError::Closed(_)) => {}
            }
        }
        Ok(blocked)
    }

    pub(super) fn host_notifications(&mut self, output: &Outbox) -> Result<bool, Refusal> {
        for _ in 0..16 {
            let permit = match output.reserve() {
                Ok(permit) => permit,
                Err(DispatchError::Busy) => return Ok(true),
                Err(_) => return Err(Refusal::Faulted),
            };
            let Some(message) = self.controller.drain_notifications(Caller::Host, 1).pop() else {
                return Ok(false);
            };
            send(permit, &message).map_err(|_| Refusal::Faulted)?;
        }
        Ok(true)
    }
}

struct IdlePort<'a>(&'a Epoch);

impl ApplicationPort for IdlePort<'_> {
    fn now(&self) -> MonoTime {
        self.0.now()
    }

    fn supports(&self, _: &Method) -> bool {
        false
    }

    fn call(&mut self, _: ApplicationRequest) -> Result<ApplicationReply, RpcFault> {
        Err(RpcFault::MethodNotFound)
    }
}

#[derive(Default)]
struct Projection(Option<u64>);

const SECTIONS: &[(&str, &str)] = &[
    ("configRevision", "ConfigRevision"),
    ("summary", "Summary"),
    ("games", "Games"),
    ("sources", "Sources"),
    ("targets", "Targets"),
    ("problems", "Problems"),
    ("metrics", "Metrics"),
    ("recentRuns", "RecentRuns"),
    ("capabilities", "Capabilities"),
];

impl Projection {
    fn update(
        &mut self,
        snapshot: &Value,
        changed: &BTreeSet<String>,
        controller: &mut Controller,
    ) -> Result<(), RpcFault> {
        let revision = snapshot["revision"].as_u64().ok_or(RpcFault::Internal)?;
        if let Some(from) = self.0 {
            if from == revision {
                return Ok(());
            }
            let changes: Vec<_> = SECTIONS
                .iter()
                .filter(|(key, _)| changed.contains(*key))
                .map(|(key, section)| json!({"section":section,"value":snapshot[*key]}))
                .collect();
            if !changes.is_empty() {
                controller.publish_delta_value(json!({
                    "fromRevision": from,
                    "toRevision": revision,
                    "changes": changes,
                }))?;
            }
        }
        self.0 = Some(revision);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::abi::web::Web;
    use fl_runtime::ingress::channel;
    use fl_web::UiActor as _;
    use std::sync::Arc;
    use std::time::Instant;

    struct Snapshot;

    impl ApplicationPort for Snapshot {
        fn now(&self) -> MonoTime {
            MonoTime::default()
        }

        fn supports(&self, method: &Method) -> bool {
            method.name() == "status.snapshot"
        }

        fn call(&mut self, _: ApplicationRequest) -> Result<ApplicationReply, RpcFault> {
            let mut view: Value = serde_json::from_slice(include_bytes!(
                "../../../../tests/contracts/fixtures/domain/app-view/valid/application-snapshot.json"
            )).unwrap();
            view["revision"] = json!(0);
            Ok(ApplicationReply::Immediate(view))
        }
    }

    #[tokio::test]
    async fn idle_actor_keeps_draining_after_each_handoff() {
        let (input, _ingress) = channel();
        let web = Web::new(input, Arc::new(Epoch(Instant::now())));
        let session = ActorSession(1);
        let mut notifications = web.bridge.open(session).unwrap();
        web.bridge.wait(Vec::new()).await; // Consume the wake from opening the socket.
        let mut rpc = Rpc::new().unwrap();
        rpc.attached.insert(session);
        let initial = rpc.controller.receive(
            Caller::AuthenticatedUi(session),
            br#"{"jsonrpc":"2.0","id":1,"method":"status.subscribe"}"#,
            &mut Snapshot,
        );
        assert_eq!(initial["result"]["revision"], 0);
        for from in 0..4 {
            rpc.controller
                .publish_delta_value(json!({
                    "fromRevision": from,
                    "toRevision": from + 1,
                    "changes": [{"section":"ConfigRevision","value":from + 1}],
                }))
                .unwrap();
        }

        for expected in 1..=4 {
            let blocked = rpc.ui_notifications(&web.bridge, None).unwrap();
            let delivered = notifications.try_recv().unwrap();
            assert_eq!(delivered["params"]["toRevision"], expected);
            // The ingress is idle. Freeing the socket handoff is the only
            // signal that can wake the same wait used by the actor.
            tokio::select! {
                biased;
                _ = web.bridge.wait(blocked) => {}
                _ = tokio::task::yield_now() => panic!("idle actor missed the freed handoff"),
            }
        }
        assert!(rpc.ui_notifications(&web.bridge, None).unwrap().is_empty());
        assert!(notifications.try_recv().is_err());
    }
}
