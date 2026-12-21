//! Host-only bootstrap transport. The UI method allowlist never delegates here.
pub mod game_discovery;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::Arc, time::Duration};

pub type Result<T> = std::result::Result<T, Fault>;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    Invalid,
    Conflict(u64),
    Busy,
    Unknown,
    Startup,
    Unavailable,
    StaleGeneration,
    Stopping,
}
impl Fault {
    pub fn response(self) -> Value {
        let (code, message, key) = match self {
            Self::Conflict(current) => {
                return json!({"code":-32003,"message":"Configuration revision conflict","data":{"code":"config.revision_conflict","currentRevision":current}});
            }
            Self::Invalid => (-32602, "Invalid params", "rpc.invalid_params"),
            Self::Busy => (-32001, "Busy", "rpc.busy"),
            Self::Unknown => (-32601, "Method not found", "rpc.method_not_found"),
            Self::Startup => (-32603, "Initialization failed", "core.startup_failed"),
            Self::Unavailable => (-32002, "Unavailable", "rpc.unavailable"),
            Self::StaleGeneration => (
                -32008,
                "Published sounds do not match the saved bindings",
                "rpc.stale_generation",
            ),
            Self::Stopping => (-32003, "Stopping", "rpc.stopping"),
        };
        json!({"code":code,"message":message,"data":{"code":key}})
    }
}

pub fn text<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    v[k].as_str()
        .filter(|s| !s.is_empty())
        .ok_or(Fault::Invalid)
}
pub fn number(v: &Value, k: &str) -> Result<u64> {
    v[k].as_u64()
        .filter(|n| *n <= 9007199254740991)
        .ok_or(Fault::Invalid)
}
pub fn flag(v: &Value, k: &str) -> Result<bool> {
    v[k].as_bool().ok_or(Fault::Invalid)
}
pub fn bytes(v: &Value) -> Result<Vec<u8>> {
    STANDARD
        .decode(v["data"].as_str().ok_or(Fault::Invalid)?)
        .map_err(|_| Fault::Invalid)
}
pub fn encode(v: &[u8]) -> String {
    STANDARD.encode(v)
}

const CHUNK: usize = 32768;
const LIMIT: usize = 4 * 1024 * 1024;
const TTL: Duration = Duration::from_secs(30);

#[derive(Default)]
pub struct Transfers {
    incoming: BTreeMap<String, (Duration, Vec<u8>)>,
    outgoing: BTreeMap<u64, (Duration, Arc<[u8]>)>,
    next: u64,
}

impl Transfers {
    pub fn expire(&mut self, now: Duration) {
        self.incoming.retain(|_, (end, _)| *end > now);
        self.outgoing.retain(|_, (end, _)| *end > now);
    }
    pub fn upload(&mut self, p: &Value, now: Duration) -> Result<Value> {
        let slot = text(p, "slot")?;
        if !matches!(slot, "primary" | "lastGood" | "filter" | "readback") {
            return Err(Fault::Invalid);
        }
        let offset = number(p, "offset")? as usize;
        let data = bytes(p)?;
        if data.len() > CHUNK || offset.saturating_add(data.len()) > LIMIT {
            return Err(Fault::Invalid);
        }
        let (end, buffer) = self.incoming.entry(slot.into()).or_default();
        if offset == 0 {
            buffer.clear();
        }
        if buffer.len() != offset {
            return Err(Fault::Invalid);
        }
        *end = now.saturating_add(TTL);
        buffer.extend(data);
        Ok(json!({"offset":buffer.len()}))
    }
    pub fn take(&mut self, k: &str) -> Result<Vec<u8>> {
        self.incoming
            .remove(k)
            .map(|(_, b)| b)
            .ok_or(Fault::Invalid)
    }
    pub fn store(&mut self, data: Arc<[u8]>, now: Duration) -> Result<u64> {
        if self.outgoing.len() >= 8 || data.len() > 2 * LIMIT {
            return Err(Fault::Busy);
        }
        self.next = self.next.checked_add(1).ok_or(Fault::Busy)?;
        self.outgoing
            .insert(self.next, (now.saturating_add(TTL), data));
        Ok(self.next)
    }
    pub fn fit(&mut self, result: Value, now: Duration) -> Result<Value> {
        let data = serde_json::to_vec(&result).map_err(|_| Fault::Invalid)?;
        if data.len() < 40960 {
            return Ok(result);
        }
        let size = data.len();
        Ok(json!({"blobId":self.store(data.into(),now)?,"size":size}))
    }
    pub fn read(&mut self, p: &Value) -> Result<Value> {
        let id = number(p, "blobId")?;
        let offset = number(p, "offset")? as usize;
        let (_, bytes) = self.outgoing.get(&id).ok_or(Fault::Invalid)?;
        let part = bytes.get(offset..).ok_or(Fault::Invalid)?;
        let done = part.len() <= CHUNK;
        let data = encode(&part[..part.len().min(CHUNK)]);
        if done {
            self.outgoing.remove(&id);
        }
        Ok(json!({"data":data,"done":done}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn discontinuities_and_expired_transfers_fail_closed() {
        let mut x = Transfers::default();
        let data = json!({"slot":"primary","offset":1,"data":"YQ=="});
        assert_eq!(x.upload(&data, Duration::ZERO), Err(Fault::Invalid));
        let blob = x.fit(json!("x".repeat(65536)), Duration::ZERO).unwrap();
        let request = json!({"blobId":blob["blobId"],"offset":0});
        assert!(x.read(&request).unwrap().to_string().len() < 65536);
        x.expire(TTL);
        assert_eq!(x.read(&request), Err(Fault::Invalid));
    }
}
