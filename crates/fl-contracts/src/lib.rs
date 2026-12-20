//! Canonical v1 wire DTOs and structural validation. Validate before decoding at the boundary.
mod generated_schemas;

pub mod generated;
pub const SCHEMA_DOCUMENTS: &[(&str, &str)] = generated_schemas::SCHEMAS;

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, de::DeserializeOwned};
use serde_json::Value;

/// Case-sensitive canonical schema identifier.
pub type SchemaId = str;

/// The JSON Pointer of the invalid instance location. Never includes the input value.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FieldViolation {
    pub path: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ContractError {
    UnknownSchema,
    InvalidParams(Vec<FieldViolation>),
    DtoMismatch,
}

impl ContractError {
    /// An RPC rejection for malformed inbound parameters, independent of application Problems.
    pub const fn rpc_code(&self) -> Option<&'static str> {
        match self {
            Self::InvalidParams(_) => Some("rpc.invalid_params"),
            Self::UnknownSchema | Self::DtoMismatch => None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SchemaSetupError {
    pub schema_id: &'static SchemaId,
}

pub trait SchemaValidator {
    fn validate(&self, schema_id: &SchemaId, value: &Value) -> Result<(), ContractError>;
}

/// Draft 7 validators registered from embedded documents. HTTP and file retrieval are disabled.
pub struct ContractValidator {
    validators: BTreeMap<&'static SchemaId, jsonschema::Validator>,
}

impl ContractValidator {
    /// Build and check all canonical validators before accepting input.
    pub fn new() -> Result<Self, SchemaSetupError> {
        let documents: Vec<_> = SCHEMA_DOCUMENTS
            .iter()
            .map(|&(schema_id, text)| {
                let schema = serde_json::from_str::<Value>(text)
                    .map_err(|_| SchemaSetupError { schema_id })?;
                let resource = jsonschema::Resource::from_contents(schema.clone())
                    .map_err(|_| SchemaSetupError { schema_id })?;
                Ok((schema_id, schema, resource))
            })
            .collect::<Result<_, _>>()?;

        let options = jsonschema::draft7::options()
            .should_validate_formats(true)
            .with_resources(
                documents
                    .iter()
                    .map(|(id, _, resource)| (id.to_string(), resource.clone())),
            );
        let validators = documents
            .iter()
            .map(|(schema_id, schema, _)| {
                let validator = options
                    .build(schema)
                    .map_err(|_| SchemaSetupError { schema_id })?;
                Ok((*schema_id, validator))
            })
            .collect::<Result<_, _>>()?;
        Ok(Self { validators })
    }
}

impl SchemaValidator for ContractValidator {
    fn validate(&self, schema_id: &SchemaId, value: &Value) -> Result<(), ContractError> {
        let validator = self
            .validators
            .get(schema_id)
            .ok_or(ContractError::UnknownSchema)?;

        let mut paths: Vec<_> = validator
            .iter_errors(value)
            .map(|error| error.instance_path.to_string())
            .collect();
        if paths.is_empty() {
            return Ok(());
        }
        paths.sort_unstable();
        paths.dedup();
        Err(ContractError::InvalidParams(
            paths
                .into_iter()
                .map(|path| FieldViolation { path })
                .collect(),
        ))
    }
}

pub fn decode<T: DeserializeOwned>(
    schema_id: &SchemaId,
    value: Value,
    validator: &impl SchemaValidator,
) -> Result<T, ContractError> {
    validator.validate(schema_id, &value)?;
    serde_json::from_value(value).map_err(|_| ContractError::DtoMismatch)
}

// Presence of an unconstrained RPC result is significant even if its value is null.
fn deserialize_present_value<'de, D>(deserializer: D) -> Result<Option<Value>, D::Error>
where
    D: Deserializer<'de>,
{
    Value::deserialize(deserializer).map(Some)
}
