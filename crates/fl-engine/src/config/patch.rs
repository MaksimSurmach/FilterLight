use super::{ConfigFault, ConfigIssueKind, MAX_CONFIG_BYTES};
use serde_json::Value;
use std::io;

// Match serde_json's input recursion limit so the host can read any document we publish.
const MAX_CONTAINER_DEPTH: usize = 127;

pub struct ConfigPatch(json_patch::Patch);

impl ConfigPatch {
    pub fn from_json(operations: Value) -> Result<Self, ConfigFault> {
        serde_json::from_value(operations)
            .map(Self)
            .map_err(|_| ConfigFault::MalformedPatch)
    }

    pub(super) fn apply(self, current: &Value) -> Result<Value, ConfigFault> {
        let mut candidate = current.clone();
        for (index, operation) in self.0.0.iter().enumerate() {
            // The candidate is disposable. Apply one operation at a time to
            // reject oversized intermediate copies before another can amplify them.
            json_patch::patch_unsafe(&mut candidate, std::slice::from_ref(operation))
                .map_err(|_| ConfigFault::PatchOperation { operation: index })?;
            if !matches!(operation, json_patch::PatchOperation::Test(_)) {
                check_limits(&candidate)?;
            }
        }
        Ok(candidate)
    }
}

fn check_limits(candidate: &Value) -> Result<(), ConfigFault> {
    if !fits_depth(candidate, MAX_CONTAINER_DEPTH) {
        return Err(ConfigFault::invalid("", ConfigIssueKind::Schema));
    }
    let mut counter = SizeCounter(MAX_CONFIG_BYTES);
    serde_json::to_writer(&mut counter, candidate).map_err(|_| ConfigFault::DocumentTooLarge)
}

fn fits_depth(value: &Value, remaining: usize) -> bool {
    match value {
        Value::Array(values) => {
            remaining > 0 && values.iter().all(|value| fits_depth(value, remaining - 1))
        }
        Value::Object(object) => {
            remaining > 0
                && object
                    .values()
                    .all(|value| fits_depth(value, remaining - 1))
        }
        _ => true,
    }
}

struct SizeCounter(usize);

impl io::Write for SizeCounter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0 = self
            .0
            .checked_sub(bytes.len())
            .ok_or(io::ErrorKind::FileTooLarge)?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
