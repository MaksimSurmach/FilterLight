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
    reply: oneshot::Sender<Result<SecretLease, HostFault>>,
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
        let unavailable = match p.get("unavailable") {
            None => false,
            Some(Value::Bool(value)) if !more && p["data"].is_null() => *value,
            _ => return Err(Fault::Invalid),
        };
        if p["data"].is_null() && (more || p.get("offset").is_some()) {
            return Err(Fault::Invalid);
        }
        let mut slots = self.slots.lock().map_err(|_| Fault::Unavailable)?;
        let Some(mut slot) = slots.pending.remove(&id) else {
            return Ok(());
        };
        if p["data"].is_null() {
            let fault = if unavailable {
                HostFault::Unavailable
            } else {
                HostFault::Missing
            };
            let _expired = slot.reply.send(Err(fault));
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
            let _expired = slot
                .reply
                .send(Ok(SecretLease::new(chunk.into_boxed_slice())));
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
                .map_err(|_| HostFault::Unavailable)?
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    struct Fixed;
    impl Clock for Fixed {
        fn now(&self) -> MonoTime {
            MonoTime(Duration::ZERO)
        }
        fn utc_now(&self) -> SystemTime {
            SystemTime::UNIX_EPOCH
        }
    }

    #[test]
    fn temporary_failure_and_missing_secret_remain_distinct_across_retries() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        runtime.block_on(async {
            let secrets = Secrets::new(Outbox::default(), Arc::new(Fixed));
            let read = || {
                let mut pending = secrets.read(
                    SecretRef::parse("secret://targets/test/token").unwrap(),
                    MonoTime(Duration::from_secs(5)),
                );
                assert!(
                    pending
                        .as_mut()
                        .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
                        .is_pending()
                );
                pending
            };
            let first = read();
            for invalid in [
                json!({"operationId":1,"unavailable":"true"}),
                json!({"operationId":1,"unavailable":true,"data":"AQ=="}),
            ] {
                assert_eq!(secrets.receive(&invalid, false), Err(Fault::Invalid));
            }
            let outage = json!({"operationId":1,"unavailable":true});
            assert_eq!(secrets.receive(&outage, true), Err(Fault::Invalid));
            secrets.receive(&outage, false).unwrap();
            assert_eq!(first.await.unwrap_err(), HostFault::Unavailable);

            let retry = read();
            secrets.receive(&outage, false).unwrap();
            secrets
                .receive(&json!({"operationId":2,"data":"AQ=="}), false)
                .unwrap();
            assert_eq!(retry.await.unwrap().expose(), &[1]);

            let revoked = read();
            secrets.receive(&json!({"operationId":3}), false).unwrap();
            assert_eq!(revoked.await.unwrap_err(), HostFault::Missing);
        });
    }
}
