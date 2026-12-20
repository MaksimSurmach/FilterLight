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

fn response(mut packet: Value) -> Result<Vec<u8>, Status> {
    let id = packet["id"].take();
    let value = match packet["method"].as_str() {
        Some("core.hello") => {
            json!({"jsonrpc":"2.0","id":id,"result":{"apiVersion":"1.0.0","capabilities":[]}})
        }
        _ => {
            json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Method not found","data":{"code":"rpc.method_not_found"}}})
        }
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
    let (input, rx) = channel::<Value, Request>();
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
    let actor = Builder::new().name("fl-core".into()).spawn(move || {
        let result = catch_unwind(AssertUnwindSafe(|| {
            let mut driver = Driver::new(CoreLoop::default(), rx);
            rt.block_on(driver.run(clock.as_ref(), |effect| {
                match effect {
                    Effect::Control { command, .. } => {
                        if response(command.packet)
                            .and_then(|v| command.reply.send(v).map_err(Status::from))
                            .is_err()
                        {
                            state.fault.store(true, Ordering::Release);
                        }
                    }
                    Effect::Accepted { .. } => {
                        state.processed.fetch_add(1, Ordering::Relaxed);
                    }
                    Effect::SequenceExhausted => state.fault.store(true, Ordering::Release),
                    Effect::Timer(_) => {} // No business timers are registered at this boundary.
                }
            }))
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
