use super::notify;
use fl_domain::{
    host::{HostFault, SecretPort},
    ids::{SecretLease, SecretRef},
    time::{Clock, MonoTime},
};
use fl_rpc::bootstrap::{Fault, bytes, number};
use fl_runtime::host_dispatch::Outbox;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    pin::Pin,
    sync::{Arc, Mutex},
};
use tokio::sync::oneshot;

struct Transfer {
    reply: oneshot::Sender<SecretLease>,
    first: Option<SecretLease>,
}

#[derive(Default)]
struct Slots {
    next: u64,
    pending: BTreeMap<u64, Transfer>,
}

/// This worker-only channel bypasses actor state, snapshots and ordinary RPC logging.
#[derive(Clone)]
pub(crate) struct Secrets {
    slots: Arc<Mutex<Slots>>,
    clock: Arc<dyn Clock>,
    out: Outbox,
}
struct Pending(Secrets, u64);
impl Drop for Pending {
    fn drop(&mut self) {
        if let Ok(mut slots) = self.0.slots.lock() {
            slots.pending.remove(&self.1);
        }
    }
}

impl Secrets {
    pub(crate) fn new(out: Outbox, clock: Arc<dyn Clock>) -> Self {
        Self {
            out,
            clock,
            slots: Default::default(),
        }
    }
    pub(crate) fn receive(&self, p: &Value, more: bool) -> Result<(), Fault> {
        let id = number(p, "operationId")?;
        let mut slots = self.slots.lock().map_err(|_| Fault::Unavailable)?;
        let Some(mut slot) = slots.pending.remove(&id) else {
            return Ok(());
        };
        if p["data"].is_null() {
            return Ok(());
        }
        let mut chunk = bytes(p)?;
        let offset = p
            .get("offset")
            .map(|_| number(p, "offset"))
            .transpose()?
            .unwrap_or(0);
        if chunk.len() > 32768
            || offset as usize != slot.first.as_ref().map_or(0, |x| x.expose().len())
        {
            return Err(Fault::Invalid);
        }
        if more {
            if slot.first.is_some() || chunk.len() != 32768 {
                return Err(Fault::Invalid);
            }
            slot.first = Some(SecretLease::new(chunk.into_boxed_slice()));
            slots.pending.insert(id, slot);
        } else {
            if let Some(first) = slot.first {
                let mut all = first.expose().to_vec();
                all.extend_from_slice(&chunk);
                chunk.fill(0);
                chunk = all;
            }
            let _expired = slot.reply.send(SecretLease::new(chunk.into_boxed_slice()));
        }
        Ok(())
    }
}

impl SecretPort for Secrets {
    fn read(
        &self,
        reference: SecretRef,
        deadline: MonoTime,
    ) -> Pin<Box<dyn Future<Output = Result<SecretLease, HostFault>> + Send>> {
        let this = self.clone();
        Box::pin(async move {
            let (reply, rx) = oneshot::channel();
            let guard = {
                let mut slots = this.slots.lock().map_err(|_| HostFault::Unavailable)?;
                if slots.pending.len() >= 64 {
                    return Err(HostFault::Unavailable);
                }
                slots.next = slots.next.checked_add(1).ok_or(HostFault::Unavailable)?;
                let id = slots.next;
                slots.pending.insert(id, Transfer { reply, first: None });
                Pending(this.clone(), id)
            };
            let duration = deadline.0.saturating_sub(this.clock.now().0);
            if duration.is_zero() {
                return Err(HostFault::Timeout);
            }
            notify(
                &this.out,
                "secrets.get",
                json!({"operationId":guard.1,"reference":reference.as_str()}),
            )
            .map_err(|_| HostFault::Unavailable)?;
            tokio::time::timeout(duration, rx)
                .await
                .map_err(|_| HostFault::Timeout)?
                .map_err(|_| HostFault::Missing)
        })
    }
}
