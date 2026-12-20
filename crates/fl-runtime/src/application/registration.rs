use crate::plugins::{PluginRegistry, RegistrationError};
use fl_domain::action::{
    ActionDescriptor, ActionPlugin, Connection, ExecutionKind, PluginManifest,
};
use serde_json::{Map, Value, json};
use std::{collections::BTreeMap, sync::Arc};

/// The actor compiles against the same manifests that its workers can execute.
pub struct RegisteredPlugins {
    pub registry: PluginRegistry,
    pub descriptors: BTreeMap<String, Vec<ActionDescriptor>>,
}

pub fn register_plugins(
    plugins: impl IntoIterator<Item = (PluginManifest, Arc<dyn ActionPlugin>)>,
) -> Result<RegisteredPlugins, RegistrationError> {
    let mut registry = PluginRegistry::default();
    let mut descriptors = BTreeMap::new();
    for (manifest, plugin) in plugins {
        let id = manifest.id.0.clone();
        let actions = manifest.actions.clone();
        registry.register(manifest, plugin)?;
        descriptors.insert(id, actions);
    }
    Ok(RegisteredPlugins {
        registry,
        descriptors,
    })
}

/// Public manifest data from an already registered plugin. Credentials and
/// runtime connections are outside this projection.
pub fn manifest_view(manifest: &PluginManifest) -> Option<Value> {
    let schema = |raw: &str| serde_json::from_str::<Map<String, Value>>(raw).ok();
    let actions = manifest
        .actions
        .iter()
        .map(|action| {
            Some(json!({
                "id": action.id.0,
                "version": action.version.get(),
                "paramsSchema": schema(&action.params_schema.0)?,
                "execution": match action.execution {
                    ExecutionKind::Instant => "instant",
                    ExecutionKind::Effect => "effect",
                },
                "supportsCancel": action.supports_cancel,
                "supportsRestore": action.supports_restore
            }))
        })
        .collect::<Option<Vec<_>>>()?;
    Some(json!({
        "id": manifest.id.0,
        "name": manifest.name,
        "version": manifest.version,
        "kind": "action",
        "connection": match manifest.connection {
            Connection::LocalPush => "local_push",
            Connection::LocalPolling => "local_polling",
            Connection::CloudPush => "cloud_push",
            Connection::CloudPolling => "cloud_polling",
        },
        "configSchema": schema(&manifest.config_schema.0)?,
        "actions": actions,
    }))
}
