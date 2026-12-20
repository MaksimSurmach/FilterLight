use fl_domain::{
    action::{ActionDescriptor, ActionPlugin, PluginManifest},
    ids::{ActionId, PluginId},
};
use std::collections::{BTreeMap, btree_map::Entry};
use std::sync::Arc;

#[derive(Clone)]
pub(crate) struct Registration {
    pub plugin: Arc<dyn ActionPlugin>,
    actions: BTreeMap<ActionId, ActionDescriptor>,
}

impl Registration {
    pub fn action(&self, id: &ActionId) -> Option<&ActionDescriptor> {
        self.actions.get(id)
    }
}

#[derive(Default)]
pub struct PluginRegistry {
    factories: BTreeMap<PluginId, Registration>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RegistrationError {
    DuplicatePlugin,
    DuplicateAction,
}

impl PluginRegistry {
    /// Register trusted manifest data at composition. No plugin code is called
    /// here or on the actor while resolving an action.
    pub fn register(
        &mut self,
        manifest: PluginManifest,
        plugin: Arc<dyn ActionPlugin>,
    ) -> Result<(), RegistrationError> {
        let Entry::Vacant(slot) = self.factories.entry(manifest.id) else {
            return Err(RegistrationError::DuplicatePlugin);
        };
        let mut actions = BTreeMap::new();
        for action in manifest.actions {
            if actions.insert(action.id.clone(), action).is_some() {
                return Err(RegistrationError::DuplicateAction);
            }
        }
        slot.insert(Registration { plugin, actions });
        Ok(())
    }

    pub(crate) fn get(&self, plugin: &PluginId) -> Option<&Registration> {
        self.factories.get(plugin)
    }
}
