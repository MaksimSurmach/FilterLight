use crate::{MqttPlugin, RumqttcConnector};
use fl_domain::{
    action::{ActionPlugin, PluginManifest},
    host::SecretPort,
    time::Clock,
};
use std::sync::Arc;

/// Composition installs this manifest and factory in the shared plugin registry.
pub fn registration(
    clock: Arc<dyn Clock>,
    secrets: Arc<dyn SecretPort>,
) -> (PluginManifest, Arc<dyn ActionPlugin>) {
    let transport = Arc::new(RumqttcConnector::new(clock.clone()));
    let plugin = Arc::new(MqttPlugin::new(transport, secrets, clock));
    (plugin.manifest(), plugin)
}
