use super::{
    Control, Epoch, Health, Input, Request, Status,
    lifecycle::{answer, send},
    rpc::Rpc,
    web::Web,
};
use crate::composition::{Bootstrap, Secrets};
use fl_domain::time::{Clock as _, MonoTime};
use fl_engine::core_loop::{CoreLoop, Effect};
use fl_rpc::bootstrap::Fault;
use fl_rpc::{Caller, HostMethod};
use fl_runtime::{
    driver::Driver,
    host_dispatch::Outbox,
    ingress::{Receiver, Refusal},
};
use serde_json::{Value, json};
use std::sync::{Arc, atomic::Ordering};
use std::time::Duration;
use tokio::runtime::Handle;

const COMPLETION_POLL: Duration = Duration::from_millis(25);

pub(super) struct Actor {
    app: Option<Bootstrap<Control>>,
    clock: Arc<Epoch>,
    executor: Handle,
    health: Arc<Health>,
    inbox: Input,
    out: Outbox,
    rpc: Rpc,
    secrets: Secrets,
    web: Web,
}

impl Actor {
    pub(super) fn new(
        rpc: Rpc,
        clock: Arc<Epoch>,
        executor: Handle,
        health: Arc<Health>,
        inbox: Input,
        out: Outbox,
        secrets: Secrets,
    ) -> Self {
        Self {
            app: None,
            web: Web::new(inbox.clone(), clock.clone()),
            clock,
            executor,
            health,
            inbox,
            out,
            rpc,
            secrets,
        }
    }

    pub(super) async fn run(mut self, inbox: Receiver<Value, Control>) -> Result<(), Refusal> {
        let result = self.drive(inbox).await;
        let cleanup = self.web.stop().await;
        self.web.bridge.drop_all();
        self.rpc
            .ui_notifications(&self.web.bridge, self.app.as_mut())?;
        result.and(cleanup)
    }

    async fn drive(&mut self, inbox: Receiver<Value, Control>) -> Result<(), Refusal> {
        let mut driver = Driver::new(CoreLoop::default(), inbox);
        let clock = self.clock.clone();
        loop {
            self.rpc.controller.advance(clock.now());
            let processed = driver.batch(clock.as_ref(), |effect| self.effect(effect));
            self.web.reap();
            if let Some(app) = &mut self.app {
                if self.inbox.stats()?.stopping {
                    app.stop();
                }
                app.tick();
                for (id, result) in app.take_completions() {
                    // A timed-out or disconnected caller has released its receipt.
                    self.rpc.controller.complete_operation(id, result);
                }
                if self.rpc.controller.has_subscribers() && self.rpc.project(app).is_err() {
                    // Close affected subscriptions when a projection cannot
                    // satisfy the contract. Native automation remains active.
                    self.web.bridge.drop_all();
                }
            }
            self.rpc.controller.advance(clock.now());
            let blocked_sockets = self
                .rpc
                .ui_notifications(&self.web.bridge, self.app.as_mut())?;
            let host_blocked = self.rpc.host_notifications(&self.out)?;
            match processed {
                Err(Refusal::Stopping) => return Ok(()),
                Err(other) => return Err(other),
                Ok(0) => {
                    let timeout = self.idle_deadline(driver.core().next_deadline(), host_blocked);
                    tokio::select! {
                        _ = driver.wait(timeout.0.saturating_sub(clock.now().0)) => {}
                        _ = self.web.bridge.wait(blocked_sockets) => {}
                    }
                }
                Ok(_) => tokio::task::yield_now().await,
            }
        }
    }

    fn idle_deadline(&self, mut deadline: MonoTime, host_blocked: bool) -> MonoTime {
        if let Some(app) = &self.app {
            deadline = app.next_deadline(deadline);
        }
        let controller = self.rpc.controller.next_deadline();
        if let Some(next) = controller {
            deadline = deadline.min(next);
        }
        // Some async plugin completions become visible through Bootstrap's
        // receiver without sending an ingress wakeup.
        if host_blocked || controller.is_some() {
            deadline = deadline.min(self.clock.now().after(COMPLETION_POLL));
        }
        deadline
    }

    fn effect(&mut self, effect: Effect<Value, Control>) {
        match effect {
            Effect::Control {
                command: Control::Host(request),
                ..
            } => {
                if self.host_request(request).is_err() {
                    self.health.fault.store(true, Ordering::Release);
                }
            }
            Effect::Control {
                command: Control::Worker(report),
                ..
            } => {
                if let Some(app) = &mut self.app {
                    app.worker(*report);
                }
            }
            Effect::Control {
                command: Control::Ui(request),
                ..
            } => {
                self.rpc
                    .web_request(request, &self.web.bridge, self.app.as_mut(), &self.clock);
            }
            Effect::Accepted { seq, fact } => {
                self.health.processed.fetch_add(1, Ordering::Relaxed);
                if let Some(app) = &mut self.app {
                    app.source(seq, fact.id, fact.received, &fact.data);
                }
            }
            Effect::SequenceExhausted => self.health.fault.store(true, Ordering::Release),
        }
    }

    fn host_request(&mut self, command: Request) -> Result<(), Status> {
        let method = command.packet["method"].as_str().unwrap_or_default();
        if matches!(method, "ui.start" | "ui.launch") {
            let preferred = self.app.as_ref().and_then(|app| app.dashboard_port());
            return self.web.manage(command, &self.executor, preferred);
        }
        let Request { packet, reply } = command;
        let method = packet["method"].as_str().unwrap_or_default();
        if method == "core.init" && self.app.is_none() {
            let bootstrap = Bootstrap::new(
                self.clock.clone(),
                self.out.clone(),
                self.inbox.clone(),
                |report| Control::Worker(Box::new(report)),
                self.executor.clone(),
                self.secrets.clone(),
            );
            match bootstrap {
                Ok(app) => self.app = Some(app),
                Err(fault) => {
                    return reply
                        .send(answer(&packet["id"], Err(fault))?)
                        .map_err(Status::from);
                }
            }
        }

        // Keep the native bootstrap's version probe, chunked snapshots,
        // and host-only callbacks compatible with existing hosts.
        if method == "core.hello" {
            return reply
                .send(answer(
                    &packet["id"],
                    Ok(json!({"apiVersion":"1.0.0","capabilities":[]})),
                )?)
                .map_err(Status::from);
        }
        if host_bootstrap(method) {
            let result = match &mut self.app {
                Some(app) => app.request(method, &packet["params"]),
                None if matches!(method, "core.init" | "config.load") => Err(Fault::Startup),
                None => Err(Fault::Unknown),
            };
            return reply
                .send(answer(&packet["id"], result)?)
                .map_err(Status::from);
        }
        let mut response =
            self.rpc
                .dispatch(Caller::Host, &packet, self.app.as_mut(), &self.clock)?;
        if method == "config.get"
            && let Some(app) = &mut self.app
        {
            // The browser is bounded to one message. Native callers have
            // an existing host.read transfer path for large configurations.
            if response["error"]["data"]["code"] == "rpc.response_too_large" {
                let result = app.request(method, &packet["params"]);
                return reply
                    .send(answer(&packet["id"], result)?)
                    .map_err(Status::from);
            }
            if let Some(result) = response.get_mut("result") {
                let result = app.fit_native(result.take());
                return reply
                    .send(answer(&packet["id"], result)?)
                    .map_err(Status::from);
            }
        }
        send(reply, &response)
    }
}

fn host_bootstrap(method: &str) -> bool {
    HostMethod::ALL.iter().any(|entry| entry.name() == method)
        || matches!(
            method,
            "system.report"
                | "targets.start"
                | "status.get"
                | "status.snapshot"
                | "platform.complete"
                | "notifications.poll"
                | "notifications.report"
                | "filters.inspect_uploaded"
                | "config.patch"
        )
}
