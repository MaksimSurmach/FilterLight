use crate::plugins::{IoTimeout, SetupRequest};
use fl_contracts::generated::{Plugin, TSecretRefs, TargetConfig};
use fl_domain::{
    action::{ActionDescriptor, TargetHandle, ValidateContext},
    ids::{ActionId, Generation, PluginId, ResourceKey, SecretRef, TargetId},
};
use fl_engine::pipeline::{ActionBinding, BindingError, ManifestRegistry};
use serde_json::Value;
use std::{collections::BTreeMap, num::NonZeroU8, sync::Arc, time::Duration};

/// The composition registers trusted action descriptors before compiling the
/// configuration. Compilation and worker setup share the same target binding.
pub struct Bindings {
    generation: Generation,
    descriptors: Arc<BTreeMap<String, Vec<ActionDescriptor>>>,
    effect_duration: fn(&str, &str, &Value) -> Duration,
}

impl Bindings {
    pub fn new(
        generation: Generation,
        descriptors: BTreeMap<String, Vec<ActionDescriptor>>,
    ) -> Self {
        Self {
            generation,
            descriptors: Arc::new(descriptors),
            effect_duration: |_, _, _| Duration::ZERO,
        }
    }

    /// Supply pure plugin timing for actions that omit an explicit duration.
    pub fn with_effect_duration(mut self, resolve: fn(&str, &str, &Value) -> Duration) -> Self {
        self.effect_duration = resolve;
        self
    }

    pub(super) fn for_generation(&self, generation: Generation) -> Self {
        Self {
            generation,
            descriptors: self.descriptors.clone(),
            effect_duration: self.effect_duration,
        }
    }
}

impl ManifestRegistry for Bindings {
    fn bind(
        &self,
        target: &TargetConfig,
        action: &ActionId,
        parameters: &Value,
    ) -> Result<ActionBinding, BindingError> {
        let plugin = plugin_name(&target.plugin);
        let actions = self
            .descriptors
            .get(plugin)
            .ok_or(BindingError::MissingPlugin)?;
        let descriptor = actions
            .iter()
            .find(|descriptor| descriptor.id == *action)
            .ok_or(BindingError::MissingAction)?;
        Ok(ActionBinding {
            target: handle(target, self.generation),
            resource: resource(target)?,
            descriptor: descriptor.clone(),
            default_duration: (self.effect_duration)(plugin, &action.0, parameters),
        })
    }
}

pub(super) fn plugin_name(plugin: &Plugin) -> &'static str {
    match plugin {
        Plugin::Webhook => "webhook",
        Plugin::HomeAssistant => "home-assistant",
        Plugin::Mqtt => "mqtt",
        Plugin::Wled => "wled",
        Plugin::Obs => "obs",
    }
}

pub(super) fn handle(target: &TargetConfig, generation: Generation) -> TargetHandle {
    TargetHandle {
        id: TargetId(target.id.clone()),
        generation,
    }
}

pub(super) fn resource(target: &TargetConfig) -> Result<ResourceKey, BindingError> {
    match target
        .arbiter
        .as_ref()
        .and_then(|arbiter| arbiter.resource_key.as_deref())
    {
        Some(alias) if alias.trim().is_empty() => Err(BindingError::InvalidResource),
        Some(alias) => Ok(ResourceKey(format!("alias:{alias}"))),
        None => Ok(ResourceKey(format!("target:{}", target.id))),
    }
}

pub(super) fn limits(target: &TargetConfig) -> (u8, NonZeroU8) {
    let queue = target
        .arbiter
        .as_ref()
        .and_then(|arbiter| arbiter.max_queue)
        .and_then(|queue| u8::try_from(queue).ok())
        .unwrap_or(4);
    // MQTT owns one broker client and one in-flight packet per target.
    let parallelism = if matches!(target.plugin, Plugin::Mqtt) {
        NonZeroU8::MIN
    } else {
        target
            .parallelism
            .and_then(|count| u8::try_from(count).ok())
            .and_then(NonZeroU8::new)
            .unwrap_or(NonZeroU8::MIN)
    };
    (queue, parallelism)
}

pub(super) fn setup(target: &TargetConfig, generation: Generation) -> Option<SetupRequest> {
    let resource = resource(target).ok()?;
    let timeout = match target.timeout_ms {
        Some(timeout) => IoTimeout::from_millis(u64::try_from(timeout).ok()?)?,
        None => IoTimeout::default(),
    };
    Some(SetupRequest {
        target: handle(target, generation),
        plugin: PluginId(plugin_name(&target.plugin).into()),
        settings: settings(target)?,
        resources: [resource].into(),
        timeout,
    })
}

/// Prepare the same non-secret settings and references used during setup.
pub fn validation(target: &Value) -> Option<ValidateContext> {
    settings(&serde_json::from_value(target.clone()).ok()?)
}

fn settings(target: &TargetConfig) -> Option<ValidateContext> {
    let references = match target.secrets.as_ref() {
        Some(secrets) => references(secrets)?,
        None => BTreeMap::new(),
    };
    // A login grant cannot follow a configuration edit to another origin, path or plugin.
    for (field, reference) in &references {
        if let Some(path) = reference
            .as_str()
            .strip_prefix("secret://targets/ha-oauth/")
        {
            if field != "token" || !matches!(target.plugin, Plugin::HomeAssistant) {
                return None;
            }
            let url = target.config.url.as_deref()?;
            let digest = fl_engine::filters::digest(url.as_bytes());
            let expected: String = digest.iter().map(|b| format!("{b:02x}")).collect();
            if path.split_once('/')?.0 != expected {
                return None;
            }
        }
    }
    Some(ValidateContext {
        config: Arc::from(serde_json::to_string(&target.config).ok()?),
        references,
    })
}

fn references(secrets: &TSecretRefs) -> Option<BTreeMap<String, SecretRef>> {
    let mut references = BTreeMap::new();
    for (name, value) in [
        ("url", &secrets.url),
        ("healthUrl", &secrets.health_url),
        ("token", &secrets.token),
        ("password", &secrets.password),
    ] {
        if let Some(value) = value {
            references.insert(name.into(), SecretRef::parse(value).ok()?);
        }
    }
    if let Some(headers) = &secrets.headers {
        for (header, value) in headers {
            references.insert(format!("headers.{header}"), SecretRef::parse(value).ok()?);
        }
    }
    Some(references)
}
