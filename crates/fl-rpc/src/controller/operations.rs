use super::RpcFault;
use crate::authorization::{Caller, Method};
use fl_contracts::{
    SchemaValidator,
    generated::{OperationReceipt, UiMethod},
};
use fl_domain::{
    ids::{OperationId, SecretRef},
    time::MonoTime,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::Duration;

pub const MAX_OPERATIONS: usize = 32;
const MAX_OWNER_OPERATIONS: usize = 8;
const OPERATION_WAIT: Duration = Duration::from_secs(60);

#[derive(Default)]
pub(super) struct Operations {
    next: u64,
    pending: BTreeMap<OperationId, PendingOperation>,
}

struct PendingOperation {
    caller: Caller,
    method: Method,
    deadline: MonoTime,
    packet: Option<Value>,
}

impl Operations {
    pub fn reserve(
        &mut self,
        caller: Caller,
        method: Method,
        now: MonoTime,
    ) -> Result<OperationId, RpcFault> {
        if self.pending.len() >= MAX_OPERATIONS
            || self
                .pending
                .values()
                .filter(|entry| entry.caller == caller)
                .count()
                >= MAX_OWNER_OPERATIONS
        {
            return Err(RpcFault::Busy);
        }
        let next = self.next.checked_add(1).ok_or(RpcFault::Internal)?;
        self.next = next;
        let id = OperationId(next);
        let wait = if matches!(method, Method::Ui(UiMethod::HaLogin)) {
            Duration::from_secs(135)
        } else {
            OPERATION_WAIT
        };
        self.pending.insert(
            id,
            PendingOperation {
                caller,
                method,
                deadline: now.after(wait),
                packet: None,
            },
        );
        Ok(id)
    }

    pub fn forget(&mut self, id: OperationId) {
        self.pending.remove(&id);
    }

    pub fn complete(
        &mut self,
        id: OperationId,
        outcome: Result<Value, RpcFault>,
        validator: &impl SchemaValidator,
    ) -> bool {
        let Some(operation) = self
            .pending
            .get_mut(&id)
            .filter(|entry| entry.packet.is_none())
        else {
            return false;
        };
        let packet = completion(
            id,
            outcome.and_then(|value| safe_output(&operation.method, value, validator)),
        );
        operation.packet = Some(if super::fits_wire(&packet) {
            packet
        } else {
            completion(id, Err(RpcFault::ResponseTooLarge))
        });
        true
    }

    pub fn next_deadline(&self) -> Option<MonoTime> {
        self.pending
            .values()
            .filter(|entry| entry.packet.is_none())
            .map(|entry| entry.deadline)
            .min()
    }

    pub fn expire(&mut self, now: MonoTime) {
        for (&id, entry) in self
            .pending
            .iter_mut()
            .filter(|(_, operation)| now >= operation.deadline && operation.packet.is_none())
        {
            entry.packet = Some(completion(id, Err(RpcFault::Timeout)));
        }
    }

    pub fn disconnect(&mut self, caller: Caller) {
        self.pending.retain(|_, entry| entry.caller != caller);
    }

    pub fn next(&mut self, caller: Caller) -> Option<Value> {
        let (&id, _) = self
            .pending
            .iter()
            .find(|(_, entry)| entry.caller == caller && entry.packet.is_some())?;
        self.pending.remove(&id)?.packet
    }
}

fn completion(id: OperationId, outcome: Result<Value, RpcFault>) -> Value {
    let mut params = json!(receipt(id));
    match outcome {
        Ok(value) => params["result"] = value,
        Err(error) => params["error"] = error.wire_error(),
    }
    json!({ "jsonrpc": "2.0", "method": "operation.completed", "params": params })
}

pub(super) fn receipt(id: OperationId) -> OperationReceipt {
    OperationReceipt {
        operation_id: format!("operation-{}", id.0),
    }
}

pub(super) fn safe_output(
    method: &Method,
    value: Value,
    validator: &impl SchemaValidator,
) -> Result<Value, RpcFault> {
    let schema = match method {
        Method::Ui(UiMethod::SecretsSet) => {
            let reference = value
                .get("reference")
                .and_then(Value::as_str)
                .filter(|reference| reference.starts_with("secret://targets/"))
                .ok_or(RpcFault::Internal)?;
            let reference = SecretRef::parse(reference).map_err(|_| RpcFault::Internal)?;
            return Ok(json!({ "reference": reference.as_str() }));
        }
        Method::Ui(UiMethod::SecretsDelete) => return Ok(Value::Null),
        Method::Ui(UiMethod::HaLogin) => {
            "https://filterlight.local/schemas/rpc/ha-login.schema.json"
        }
        Method::Ui(UiMethod::DiscoveryScan) => {
            "https://filterlight.local/schemas/rpc/ha-scan.schema.json"
        }
        Method::Ui(UiMethod::PluginsDiscover) => {
            "https://filterlight.local/schemas/rpc/light-inventory.schema.json"
        }
        Method::Ui(UiMethod::SoundsFolders) => {
            "https://filterlight.local/schemas/rpc/sound-folders.schema.json"
        }
        Method::Ui(UiMethod::GamesDiscover) => {
            "https://filterlight.local/schemas/rpc/game-discovery.schema.json"
        }
        Method::Ui(UiMethod::FiltersInspect) => {
            "https://filterlight.local/schemas/rpc/filter-inspection.schema.json"
        }
        _ => return Ok(value),
    };
    validator
        .validate(schema, &value)
        .map_err(|_| RpcFault::Internal)?;
    Ok(value)
}
