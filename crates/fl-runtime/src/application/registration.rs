use crate::plugins::{PluginRegistry, RegistrationError};
use fl_domain::action::{ActionDescriptor, ActionPlugin, PluginManifest};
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
