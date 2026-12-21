//! C ABI v1. A successful shutdown must precede exclusive destruction.
mod actor;
mod lifecycle;
mod rpc;
mod web;
use fl_contracts::{ContractValidator, SchemaValidator};
use fl_domain::{
    ids::EventId,
    time::{Clock, MonoTime},
};
use fl_engine::core_loop::SourceFact;
use fl_runtime::{
    host_dispatch::{DispatchError, Outbox, ReplyPermit},
    ingress::{Ingress, MAX_BYTES, Refusal},
};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    ffi::{CString, c_void},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};

#[repr(i32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Ok,
    Invalid,
    TooLarge,
    Busy,
    Stopping,
    Faulted,
    TimedOut,
    Evicted,
    ProtocolErrors,
    CallbackFailed,
    CallbackStalled,
}

#[repr(C)]
pub struct HostVTable {
    pub receive: Option<extern "C" fn(*mut c_void, *mut u8, usize) -> i32>,
}
#[repr(C)]
pub struct Created {
    pub handle: *mut Core,
    pub status: Status,
}

struct Epoch(Instant);
impl Clock for Epoch {
    fn now(&self) -> MonoTime {
        MonoTime(self.0.elapsed())
    }
    fn utc_now(&self) -> SystemTime {
        SystemTime::now()
    }
}

struct Request {
    packet: Value,
    reply: ReplyPermit,
}
enum Control {
    Host(Request),
    Ui(web::UiRequest),
    Worker(Box<fl_runtime::plugins::WorkerReport>),
}
type Input = Ingress<Value, Control>;
#[derive(Default)]
struct Health {
    fault: AtomicBool,
    malformed: Mutex<VecDeque<MonoTime>>,
    processed: AtomicU64,
}

pub struct Core {
    input: Input,
    secrets: crate::composition::Secrets,
    output: Outbox,
    epoch: Arc<Epoch>,
    health: Arc<Health>,
    ids: AtomicU64,
    validator: ContractValidator,
    workers: Mutex<lifecycle::Workers>,
}
impl From<Refusal> for Status {
    fn from(value: Refusal) -> Self {
        match value {
            Refusal::Busy => Self::Busy,
            Refusal::Stopping => Self::Stopping,
            Refusal::Faulted => Self::Faulted,
            Refusal::TooLarge => Self::TooLarge,
        }
    }
}
impl From<DispatchError> for Status {
    fn from(value: DispatchError) -> Self {
        match value {
            DispatchError::Busy => Self::Busy,
            DispatchError::Closed => Self::Stopping,
            DispatchError::Faulted => Self::Faulted,
        }
    }
}

impl Health {
    fn malformed(&self, now: MonoTime, record: bool) -> Result<bool, Status> {
        let mut errors = self.malformed.lock().map_err(|_| Status::Faulted)?;
        while errors
            .front()
            .is_some_and(|t| now.0.saturating_sub(t.0) >= Duration::from_secs(60))
        {
            errors.pop_front();
        }
        if record {
            if errors.len() == 10 {
                errors.pop_front();
            }
            errors.push_back(now);
        }
        Ok(errors.len() == 10)
    }
}

impl Core {
    fn submit(&self, now: MonoTime, bytes: &[u8], rpc: bool) -> Result<Status, Status> {
        let packet: Value = serde_json::from_slice(bytes).map_err(|_| Status::Invalid)?;
        let schema = if rpc {
            "https://filterlight.local/schemas/rpc/request.schema.json"
        } else {
            "https://filterlight.local/schemas/domain/source-observation.schema.json"
        };
        self.validator
            .validate(schema, &packet)
            .map_err(|_| Status::Invalid)?;
        if rpc {
            let reply = self.output.reserve()?;
            if matches!(
                packet["method"].as_str(),
                Some("secrets.complete" | "secrets.chunk")
            ) {
                let result = self
                    .secrets
                    .receive(&packet["params"], packet["method"] == "secrets.chunk")
                    .map(|()| json!({}));
                reply.send(lifecycle::answer(&packet["id"], result)?)?;
            } else {
                let slot = self.input.reserve_control(now)?;
                slot.complete(Control::Host(Request { packet, reply }))?;
            }
            Ok(Status::Ok)
        } else {
            let id = self
                .ids
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
                    v.checked_add(1).filter(|id| *id < (1 << 63))
                })
                .map_err(|_| Status::Faulted)?;
            let fact = SourceFact {
                id: EventId(id),
                received: now,
                data: packet,
            };
            match self.input.try_push_data(fact, bytes.len())? {
                fl_runtime::ingress::Push::Accepted => Ok(Status::Ok),
                fl_runtime::ingress::Push::EvictedOldest => Ok(Status::Evicted),
            }
        }
    }

    fn status(&self) -> Result<Status, Status> {
        if self.health.fault.load(Ordering::Acquire) {
            return Ok(Status::Faulted);
        }
        let (failed, active) = self.output.health()?;
        if active.is_some_and(|elapsed| elapsed >= Duration::from_secs(2)) {
            return Ok(Status::CallbackStalled);
        }
        if failed > 0 {
            return Ok(Status::CallbackFailed);
        }
        if self.health.malformed(self.epoch.now(), false)? {
            return Ok(Status::ProtocolErrors);
        }
        Ok(Status::Ok)
    }
}

fn guarded(core: Option<&Core>, body: impl FnOnce(&Core) -> Result<Status, Status>) -> Status {
    let Some(core) = core else {
        return Status::Invalid;
    };
    let status = match catch_unwind(AssertUnwindSafe(|| body(core))) {
        Ok(Ok(s) | Err(s)) => s,
        Err(_) => Status::Faulted,
    };
    if status == Status::Faulted {
        core.health.fault.store(true, Ordering::Release);
    }
    status
}

unsafe fn submit(handle: *mut Core, ptr: *const u8, len: usize, rpc: bool) -> Status {
    // SAFETY: exports require a live handle during submission; null is rejected.
    guarded(unsafe { handle.as_ref() }, |core| {
        if core.health.fault.load(Ordering::Acquire) {
            return Err(Status::Faulted);
        }
        if core.input.stats()?.stopping {
            return Err(Status::Stopping);
        }
        let now = core.epoch.now();
        let result = if len > MAX_BYTES {
            Err(Status::TooLarge)
        } else if ptr.is_null() || len == 0 {
            Err(Status::Invalid)
        } else {
            // SAFETY: input is readable for len bytes by caller contract. JSON owns all decoded fields.
            core.submit(now, unsafe { std::slice::from_raw_parts(ptr, len) }, rpc)
        };
        if matches!(result, Err(Status::Invalid | Status::TooLarge)) {
            core.health.malformed(now, true)?;
        }
        result
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn fl_abi_version() -> u32 {
    crate::ABI_MAJOR
}

/// # Safety
/// Keep the callback and its context valid through successful shutdown. It must
/// never unwind, and must release each packet exactly once using fl_free.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fl_core_create(table: HostVTable, context: *mut c_void) -> Created {
    let failed = |status| Created {
        handle: std::ptr::null_mut(),
        status,
    };
    match catch_unwind(|| lifecycle::start(table, context)) {
        Ok(Ok(core)) => Created {
            handle: Box::into_raw(core),
            status: Status::Ok,
        },
        Ok(Err(status)) => failed(status),
        Err(_) => failed(Status::Faulted),
    }
}

/// # Safety
/// Hold a live handle and provide readable immutable input for len bytes until return.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fl_core_try_push(handle: *mut Core, ptr: *const u8, len: usize) -> Status {
    // SAFETY: forwards the documented borrowed buffers.
    unsafe { submit(handle, ptr, len, false) }
}

/// # Safety
/// Hold a live handle and provide readable immutable input for len bytes until return.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fl_core_call(handle: *mut Core, ptr: *const u8, len: usize) -> Status {
    // SAFETY: forwards the documented borrowed buffers.
    unsafe { submit(handle, ptr, len, true) }
}

/// # Safety
/// The handle must remain live until return.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fl_core_status(handle: *mut Core) -> Status {
    // SAFETY: borrowed for the duration of this call only.
    guarded(unsafe { handle.as_ref() }, Core::status)
}

/// # Safety
/// Retain the handle and callback context on timeout. Retry until successful.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fl_core_shutdown(handle: *mut Core, timeout_ms: u32) -> Status {
    // SAFETY: the owner keeps the handle live until the call returns.
    guarded(unsafe { handle.as_ref() }, |core| {
        lifecycle::shutdown(core, Duration::from_millis(timeout_ms.into()))
    })
}

/// # Safety
/// Exclusive ownership required. Do not reuse the pointer after success.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fl_core_destroy(handle: *mut Core) -> Status {
    // SAFETY: the caller holds exclusive ownership; the borrow ends before destruction.
    let ready = guarded(unsafe { handle.as_ref() }, |core| {
        if core.workers.lock().map_err(|_| Status::Faulted)?.finished() {
            Ok(Status::Ok)
        } else {
            Err(Status::Busy)
        }
    });
    if ready != Status::Ok {
        return ready;
    }
    match catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: a nonnull, quiescent, uniquely owned Box from fl_core_create.
        drop(unsafe { Box::from_raw(handle) });
    })) {
        Ok(()) => Status::Ok,
        Err(_) => Status::Faulted,
    }
}

/// # Safety
/// Pass only an unmodified live callback packet from this library once, or null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fl_free(ptr: *mut u8) {
    if !ptr.is_null() {
        // SAFETY: every packet originates in CString::into_raw and the host does not change it.
        drop(unsafe { CString::from_raw(ptr.cast()) });
    }
}
#[cfg(test)]
mod tests;
#[cfg(test)]
mod web_tests;
