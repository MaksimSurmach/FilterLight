use crate::{ClientInitError, HomeAssistantPlugin, ReqwestHaTransport};
use fl_domain::{
    action::{ActionPlugin, PluginManifest},
    host::SecretPort,
    time::Clock,
};
use std::{sync::Arc, time::Duration};

/// Prepare the registration that composition supplies to the core-owned plugin registry.
pub fn registration(
    connect_timeout: Duration,
    secrets: Arc<dyn SecretPort>,
    clock: Arc<dyn Clock>,
) -> Result<(PluginManifest, Arc<dyn ActionPlugin>), ClientInitError> {
    let plugin = Arc::new(HomeAssistantPlugin::new(
        ReqwestHaTransport::new(connect_timeout)?,
        secrets,
        clock,
    ));
    Ok((plugin.manifest(), plugin))
}
