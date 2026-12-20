use super::*;
use fl_engine::core_loop::{CoreLoop, Effect};
use fl_runtime::{driver::Driver, host_dispatch::Kind, ingress::channel};
use std::{
    sync::mpsc::{self, Receiver, RecvTimeoutError},
    thread::{Builder, JoinHandle},
};

pub(super) struct Workers {
    threads: Vec<JoinHandle<()>>,
    done: Receiver<()>,
    remaining: usize,
}
impl Workers {
    pub(super) fn finished(&self) -> bool {
        self.threads.is_empty()
    }
}

use crate::composition::{Bootstrap, Secrets};
use fl_rpc::bootstrap::{Fault, Result as RpcResult};

pub(super) fn answer(id: &Value, result: RpcResult<Value>) -> Result<Vec<u8>, Status> {
    let value = match result {
        Ok(value) => json!({"jsonrpc":"2.0","id":id,"result":value}),
        Err(error) => json!({"jsonrpc":"2.0","id":id,"error":error.response()}),
    };
    serde_json::to_vec(&value).map_err(|_| Status::Faulted)
}

pub(super) fn start(table: HostVTable, context: *mut c_void) -> Result<Box<Core>, Status> {
    let receive = table.receive.ok_or(Status::Invalid)?;
    // The address is opaque to Rust. The host guarantees its lifetime and thread safety.
    let context = context.expose_provenance();
    let validator = ContractValidator::new().map_err(|_| Status::Faulted)?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .map_err(|_| Status::Faulted)?;
    let (input, rx) = channel::<Value, Control>();
    let output = Outbox::default();
    let epoch = Arc::new(Epoch(Instant::now()));
    let health = Arc::new(Health::default());
    let (done_tx, done) = mpsc::sync_channel(2);
    let callbacks = output.clone();
    let fault = health.clone();
    let finished = done_tx.clone();
    let dispatcher = Builder::new()
        .name("fl-callbacks".into())
        .spawn(move || {
            let result = catch_unwind(AssertUnwindSafe(|| {
                callbacks.dispatch(|_, payload| {
                    let Ok(bytes) = CString::new(payload) else {
                        return false;
                    };
                    let length = bytes.as_bytes().len();
                    receive(
                        std::ptr::with_exposed_provenance_mut(context),
                        bytes.into_raw().cast(),
                        length,
                    ) == 0
                })
            }));
            if !matches!(result, Ok(Ok(()))) {
                fault.fault.store(true, Ordering::Release);
            }
            // A dropped supervisor cannot receive this notification.
            let _disconnected = finished.send(());
        })
        .map_err(|_| Status::Faulted)?;
    let clock = epoch.clone();
    let out = output.clone();
    let state = health.clone();
    let secrets = Secrets::new(out.clone(), clock.clone());
    let worker_secrets = secrets.clone();
    let inbox = input.clone();
    let actor = Builder::new().name("fl-core".into()).spawn(move || {
        let result = catch_unwind(AssertUnwindSafe(|| {
            let mut driver = Driver::new(CoreLoop::default(), rx);
            let executor = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .thread_name("fl-actions")
                .build()
                .map_err(|_| Refusal::Faulted)?;
            let result = rt.block_on(async {
                let mut app: Option<Bootstrap<Control>> = None;
                loop {
                    let processed = driver.batch(clock.as_ref(), |effect| match effect {
                        Effect::Control {
                            command: Control::Worker(report),
                            ..
                        } => {
                            if let Some(app) = &mut app {
                                app.worker(*report);
                            }
                        }
                        Effect::Control {
                            command: Control::Host(command),
                            ..
                        } => {
                            let p = command.packet;
                            let method = p["method"].as_str().unwrap_or_default();
                            let result = if method == "core.hello" {
                                Ok(json!({"apiVersion":"1.0.0","capabilities":[]}))
                            } else {
                                if method == "core.init" && app.is_none() {
                                    app = Bootstrap::new(
                                        clock.clone(),
                                        out.clone(),
                                        inbox.clone(),
                                        |report| Control::Worker(Box::new(report)),
                                        executor.handle().clone(),
                                        worker_secrets.clone(),
                                    )
                                    .ok();
                                }
                                match app.as_mut() {
                                    Some(app) => app.request(method, &p["params"]),
                                    None if method == "core.init" || method == "config.load" => {
                                        Err(Fault::Startup)
                                    }
                                    None => Err(Fault::Unknown),
                                }
                            };
                            if answer(&p["id"], result)
                                .and_then(|v| command.reply.send(v).map_err(Status::from))
                                .is_err()
                            {
                                state.fault.store(true, Ordering::Release);
                            }
                        }
                        Effect::Accepted { seq, fact } => {
                            state.processed.fetch_add(1, Ordering::Relaxed);
                            if let Some(app) = &mut app {
                                app.source(seq, fact.id, fact.received, &fact.data);
                            }
                        }
                        Effect::SequenceExhausted => state.fault.store(true, Ordering::Release),
                        Effect::Timer(_) => {}
                    });
                    if let Some(app) = &mut app {
                        if inbox.stats()?.stopping {
                            app.stop();
                        }
                        app.tick();
                    }
                    match processed {
                        Err(Refusal::Stopping) => return Ok(()),
                        Err(other) => return Err(other),
                        Ok(0) => {
                            driver
                                .wait(if app.is_some() {
                                    Duration::from_millis(5)
                                } else {
                                    Duration::from_millis(1000)
                                })
                                .await
                        }
                        Ok(_) => tokio::task::yield_now().await,
                    }
                }
            });
            executor.shutdown_timeout(Duration::from_secs(2));
            result
        }));
        if !matches!(result, Ok(Ok(()))) {
            state.fault.store(true, Ordering::Release);
        }
        if out
            .send(
                Kind::Critical,
                br#"{"jsonrpc":"2.0","method":"sources.stop"}"#.to_vec(),
            )
            .is_err()
        {
            state.fault.store(true, Ordering::Release);
        }
        if out.close().is_err() {
            state.fault.store(true, Ordering::Release);
        }
        let _disconnected = done_tx.send(());
    });
    let Ok(actor) = actor else {
        output.close()?;
        dispatcher.join().map_err(|_| Status::Faulted)?;
        return Err(Status::Faulted);
    };
    Ok(Box::new(Core {
        input,
        secrets,
        output,
        epoch,
        health,
        validator,
        ids: AtomicU64::new(1),
        workers: Mutex::new(Workers {
            threads: vec![actor, dispatcher],
            done,
            remaining: 2,
        }),
    }))
}

pub(super) fn shutdown(core: &Core, budget: Duration) -> Result<Status, Status> {
    let start = Instant::now();
    let mut workers = core.workers.try_lock().map_err(|e| match e {
        std::sync::TryLockError::WouldBlock => Status::Busy,
        std::sync::TryLockError::Poisoned(_) => Status::Faulted,
    })?;
    if workers.finished() {
        return Ok(Status::Ok);
    }
    if !core.input.stats()?.stopping {
        core.input.begin_shutdown()?;
    }
    while workers.remaining > 0 {
        match workers
            .done
            .recv_timeout(budget.saturating_sub(start.elapsed()))
        {
            Ok(()) => workers.remaining -= 1,
            Err(RecvTimeoutError::Timeout) => return Err(Status::TimedOut),
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    for worker in workers.threads.drain(..) {
        if worker.join().is_err() {
            core.health.fault.store(true, Ordering::Release);
        }
    }
    Ok(Status::Ok)
}
