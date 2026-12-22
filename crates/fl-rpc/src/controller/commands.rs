use super::RpcFault;
use crate::authorization::{HostMethod, Method};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use fl_contracts::generated::{EventType, Game as WireGame, ModeEnum, Params, UiMethod};
use fl_contracts::{ContractError, SchemaValidator};
use fl_domain::ids::{EventName, Game, Revision, SecretLease, SecretRef};
use fl_engine::{
    config::ConfigPatch,
    modes::{ConfirmedTest, ExecutionMode, SyntheticEvent},
    pipeline::EventKind,
};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;
const MAX_UPLOAD_CHUNK: usize = 32 * 1024;
const MAX_SOUND_BYTES: u64 = 5 * 1024 * 1024;

pub enum Command {
    Host {
        method: HostMethod,
        params: Value,
    },
    StatusSnapshot,
    ConfigGet,
    ConfigValidate {
        document: Value,
    },
    ConfigPatch {
        revision: Revision,
        patch: ConfigPatch,
    },
    Pause,
    Resume,
    SetMode(ExecutionMode),
    DryRun(SyntheticEvent),
    Simulate {
        draft: Value,
        simulation: fl_engine::modes::Simulation,
    },
    TestEvent(ConfirmedTest),
    TestAction {
        target_id: String,
        action: String,
        params: Value,
        revision: Option<Revision>,
    },
    DiscoverPlugin {
        target_id: String,
        revision: Revision,
    },
    SetSecret {
        id: String,
        value: SecretLease,
    },
    DeleteSecret(SecretRef),
    /// Domain-specific handlers own endpoint and asset semantics. The
    /// controller has already checked authority and the parameter shape.
    Service {
        method: UiMethod,
        params: Value,
    },
}

pub(super) fn named(params: Option<Params>) -> Result<Map<String, Value>, RpcFault> {
    match params {
        None => Ok(Map::new()),
        Some(Params::AnythingMap(fields)) => Ok(fields
            .into_iter()
            .map(|(key, value)| (key, value.unwrap_or(Value::Null)))
            .collect()),
        Some(Params::AnythingArray(_)) => Err(RpcFault::invalid("/params")),
    }
}

pub(super) fn empty(params: &Map<String, Value>) -> Result<(), RpcFault> {
    if params.is_empty() {
        Ok(())
    } else {
        Err(RpcFault::invalid("/params"))
    }
}

pub(super) fn prepare(
    method: Method,
    mut params: Map<String, Value>,
    validator: &impl SchemaValidator,
) -> Result<Command, RpcFault> {
    let ui = match method {
        Method::Host(method) => {
            return Ok(Command::Host {
                method,
                params: Value::Object(params),
            });
        }
        Method::Ui(method) => method,
    };
    match ui {
        UiMethod::StatusSnapshot => {
            empty(&params)?;
            Ok(Command::StatusSnapshot)
        }
        UiMethod::ConfigGet => {
            empty(&params)?;
            Ok(Command::ConfigGet)
        }
        UiMethod::ConfigValidate => {
            shape(&params, &["document"], &[])?;
            let document = take(&mut params, "document")?;
            validate(
                validator,
                "https://filterlight.local/schemas/config/config-document.schema.json",
                &document,
            )?;
            Ok(Command::ConfigValidate { document })
        }
        UiMethod::ConfigPatch => {
            shape(&params, &["revision", "patch"], &[])?;
            let revision = Revision(integer(&params, "revision", 0..=MAX_SAFE_INTEGER)?);
            let operations = take(&mut params, "patch")?;
            let patch = ConfigPatch::from_json(operations)?;
            Ok(Command::ConfigPatch { revision, patch })
        }
        UiMethod::PluginsDiscover => {
            shape(&params, &["targetId", "revision"], &[])?;
            let target_id = identifier(&params, "targetId")?.to_owned();
            let revision = Revision(integer(&params, "revision", 0..=MAX_SAFE_INTEGER)?);
            Ok(Command::DiscoverPlugin {
                target_id,
                revision,
            })
        }
        UiMethod::AppPause => {
            empty(&params)?;
            Ok(Command::Pause)
        }
        UiMethod::AppResume => {
            empty(&params)?;
            Ok(Command::Resume)
        }
        UiMethod::AppSetMode => {
            shape(&params, &["mode"], &[])?;
            match field::<ModeEnum>(&params, "mode")? {
                ModeEnum::Live => Ok(Command::SetMode(ExecutionMode::Live)),
                ModeEnum::LogOnly => Ok(Command::SetMode(ExecutionMode::LogOnly)),
                ModeEnum::Paused => Ok(Command::SetMode(ExecutionMode::Paused)),
                ModeEnum::DryRun | ModeEnum::TestEvent => Err(RpcFault::invalid("/mode")),
            }
        }
        UiMethod::PipelineDryRun if params.contains_key("draft") => {
            use fl_domain::pipeline::{Fact, GameContext};
            shape(
                &params,
                &["game", "type", "draft", "burstCount", "spacingMs"],
                &["name", "localDay", "localMinute", "zone", "town", "hideout"],
            )?;
            let zone = if params.contains_key("zone") {
                let name = nonempty(&params, "zone")?;
                if name.len() > 256 || name.chars().any(char::is_control) {
                    return Err(RpcFault::invalid("/zone"));
                }
                Fact::Known(name.to_owned())
            } else {
                Fact::Unknown
            };
            let flag = |name: &str| {
                if params.contains_key(name) {
                    field::<bool>(&params, name).map(Fact::Known)
                } else {
                    Ok(Fact::Unknown)
                }
            };
            let simulation = fl_engine::modes::Simulation {
                event: event(&params)?,
                context: GameContext {
                    zone,
                    is_town: flag("town")?,
                    is_hideout: flag("hideout")?,
                },
                burst_count: integer(&params, "burstCount", 1..=16)? as u8,
                spacing_ms: integer(&params, "spacingMs", 0..=10_000)? as u16,
            };
            Ok(Command::Simulate {
                draft: take(&mut params, "draft")?,
                simulation,
            })
        }
        UiMethod::PipelineDryRun => {
            shape(
                &params,
                &["game", "type"],
                &["name", "localDay", "localMinute"],
            )?;
            Ok(Command::DryRun(event(&params)?))
        }
        UiMethod::PipelineTestEvent => {
            shape(&params, &["game", "type", "confirmed"], &["name"])?;
            Ok(Command::TestEvent(ConfirmedTest::new(
                event(&params)?,
                field(&params, "confirmed")?,
            )?))
        }
        UiMethod::PluginsTestAction => {
            shape(
                &params,
                &["targetId", "action", "params", "confirmed"],
                &["revision"],
            )?;
            if !field::<bool>(&params, "confirmed")? {
                return Err(RpcFault::invalid("/confirmed"));
            }
            let target_id = identifier(&params, "targetId")?.to_owned();
            let action = identifier(&params, "action")?.to_owned();
            let revision = params
                .get("revision")
                .map(|_| integer(&params, "revision", 0..=MAX_SAFE_INTEGER).map(Revision))
                .transpose()?;
            let params = take(&mut params, "params")?;
            if !params.is_object() {
                return Err(RpcFault::invalid("/params"));
            }
            Ok(Command::TestAction {
                target_id,
                action,
                params,
                revision,
            })
        }
        UiMethod::SecretsSet => {
            shape(&params, &["id", "value"], &[])?;
            let id: String = field(&params, "id")?;
            // Match the native logical identifier limit, including room for
            // the host-assigned version suffix in the stored reference.
            if id.len() > 470
                || !id.starts_with("targets/")
                || id.split('/').count() < 3
                || SecretRef::parse(&format!("secret://{id}/v")).is_err()
            {
                return Err(RpcFault::invalid("/id"));
            }
            let Value::String(value) = take(&mut params, "value")? else {
                return Err(RpcFault::invalid("/value"));
            };
            let value = SecretLease::new(value.into_bytes().into_boxed_slice());
            if value.expose().is_empty() || value.expose().len() > 64 * 1024 {
                return Err(RpcFault::invalid("/value"));
            }
            Ok(Command::SetSecret { id, value })
        }
        UiMethod::SecretsDelete => {
            shape(&params, &["reference"], &[])?;
            let reference: String = field(&params, "reference")?;
            if !reference.starts_with("secret://targets/") {
                return Err(RpcFault::invalid("/reference"));
            }
            let reference =
                SecretRef::parse(&reference).map_err(|_| RpcFault::invalid("/reference"))?;
            Ok(Command::DeleteSecret(reference))
        }
        UiMethod::CoreHello | UiMethod::StatusSubscribe | UiMethod::StatusUnsubscribe => {
            Err(RpcFault::Internal)
        }
        other => {
            service_params(&other, &params, validator)?;
            Ok(Command::Service {
                method: other,
                params: Value::Object(params),
            })
        }
    }
}

fn service_params(
    method: &UiMethod,
    fields: &Map<String, Value>,
    validator: &impl SchemaValidator,
) -> Result<(), RpcFault> {
    match method {
        UiMethod::DiscoveryScan => {
            shape(fields, &[], &["service"])?;
            if fields.contains_key("service")
                && !matches!(nonempty(fields, "service")?, "wled" | "hue" | "all")
            {
                return Err(RpcFault::invalid("/service"));
            }
            Ok(())
        }
        UiMethod::HaLogin => {
            shape(fields, &["url"], &[])?;
            let url = nonempty(fields, "url")?;
            if url.len() > 2048
                || !(url.starts_with("https://") || url.starts_with("http://"))
                || url.contains(['@', '?', '#', '\\'])
                || url.chars().any(|c| c.is_control() || c.is_whitespace())
            {
                return Err(RpcFault::invalid("/url"));
            }
            Ok(())
        }
        UiMethod::GamesDiscover => empty(fields),
        UiMethod::SoundsFolders => {
            shape(fields, &["game"], &["path"])?;
            field::<WireGame>(fields, "game")?;
            if fields.contains_key("path") {
                let path = nonempty(fields, "path")?;
                if path.len() > 1024 || path.chars().any(char::is_control) {
                    return Err(RpcFault::invalid("/path"));
                }
            }
            Ok(())
        }
        UiMethod::ProblemsList | UiMethod::HealthCheckAll | UiMethod::PluginsList => empty(fields),
        UiMethod::ProblemsAck => {
            shape(fields, &["problemId"], &[])?;
            identifier(fields, "problemId").map(|_| ())
        }
        UiMethod::HealthCheck => {
            shape(fields, &["subject"], &[])?;
            match fields.get("subject").and_then(Value::as_object) {
                Some(subject) if subject.get("kind").is_some_and(Value::is_string) => Ok(()),
                _ => Err(RpcFault::invalid("/subject")),
            }
        }
        UiMethod::SourcesRecheck
        | UiMethod::SourcesRestart
        | UiMethod::FiltersGenerate
        | UiMethod::FiltersRegenerate => {
            shape(fields, &["game"], &[])?;
            field::<WireGame>(fields, "game").map(|_| ())
        }
        UiMethod::FiltersInspect => {
            shape(
                fields,
                &["game", "path"],
                &[
                    "query",
                    "kind",
                    "blockOffset",
                    "coverage",
                    "coverageOffset",
                    "includeAppearance",
                ],
            )?;
            field::<WireGame>(fields, "game")?;
            nonempty(fields, "path")?;
            if fields.contains_key("query") {
                let query: String = field(fields, "query")?;
                if query.chars().count() > 128 || query.chars().any(char::is_control) {
                    return Err(RpcFault::invalid("/query"));
                }
            }
            if fields.contains_key("kind") && !matches!(nonempty(fields, "kind")?, "item" | "class")
            {
                return Err(RpcFault::invalid("/kind"));
            }
            if fields.contains_key("blockOffset") {
                integer(fields, "blockOffset", 0..=MAX_SAFE_INTEGER)?;
            }
            if fields.contains_key("coverage") {
                field::<bool>(fields, "coverage")?;
            }
            if fields.contains_key("includeAppearance") {
                field::<bool>(fields, "includeAppearance")?;
                if fields.get("coverage") != Some(&Value::Bool(true)) {
                    return Err(RpcFault::invalid("/coverage"));
                }
            }
            if fields.contains_key("coverageOffset") {
                if fields.get("coverage") != Some(&Value::Bool(true)) {
                    return Err(RpcFault::invalid("/coverage"));
                }
                integer(fields, "coverageOffset", 0..=MAX_SAFE_INTEGER)?;
            }
            Ok(())
        }
        UiMethod::SoundsImport => {
            shape(fields, &["game", "eventName", "path"], &[])?;
            field::<WireGame>(fields, "game")?;
            identifier(fields, "eventName")?;
            nonempty(fields, "path").map(|_| ())
        }
        UiMethod::SoundsPreview | UiMethod::SoundsRestore => {
            shape(fields, &["game", "eventName"], &[])?;
            field::<WireGame>(fields, "game")?;
            identifier(fields, "eventName").map(|_| ())
        }
        UiMethod::SoundsUploadBegin => {
            shape(
                fields,
                &["game", "eventName", "name", "length", "checksum"],
                &[],
            )?;
            field::<WireGame>(fields, "game")?;
            identifier(fields, "eventName")?;
            nonempty(fields, "name")?;
            integer(fields, "length", 1..=MAX_SOUND_BYTES)?;
            let checksum = nonempty(fields, "checksum")?;
            if checksum.len() != 64 || !checksum.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return Err(RpcFault::invalid("/checksum"));
            }
            Ok(())
        }
        UiMethod::SoundsUploadChunk => {
            shape(fields, &["uploadId", "offset", "data"], &[])?;
            identifier(fields, "uploadId")?;
            integer(fields, "offset", 0..MAX_SOUND_BYTES)?;
            let encoded = nonempty(fields, "data")?;
            if encoded.len() > MAX_UPLOAD_CHUNK.div_ceil(3) * 4
                || STANDARD.decode(encoded).map_or(true, |data| {
                    data.len() > MAX_UPLOAD_CHUNK || data.is_empty()
                })
            {
                return Err(RpcFault::invalid("/data"));
            }
            Ok(())
        }
        UiMethod::SoundsUploadFinish | UiMethod::SoundsUploadCancel => {
            shape(fields, &["uploadId"], &[])?;
            identifier(fields, "uploadId").map(|_| ())
        }
        UiMethod::PluginsValidate => {
            shape(fields, &["target"], &[])?;
            let target = fields
                .get("target")
                .ok_or_else(|| RpcFault::invalid("/target"))?;
            validate(
                validator,
                "https://filterlight.local/schemas/config/target-config.schema.json",
                target,
            )
        }
        UiMethod::RunsGet => {
            shape(fields, &["runId"], &[])?;
            identifier(fields, "runId").map(|_| ())
        }
        UiMethod::TestsFeedback => {
            shape(fields, &["runId", "intentId", "observed"], &[])?;
            identifier(fields, "runId")?;
            identifier(fields, "intentId")?;
            field::<bool>(fields, "observed").map(|_| ())
        }
        _ => Err(RpcFault::Internal),
    }
}

fn event(fields: &Map<String, Value>) -> Result<SyntheticEvent, RpcFault> {
    let game = match field::<WireGame>(fields, "game")? {
        WireGame::Poe1 => Game::Poe1,
        WireGame::Poe2 => Game::Poe2,
    };
    let kind = EventKind::from(&field::<EventType>(fields, "type")?);
    let name = fields
        .get("name")
        .map(|_| identifier(fields, "name").map(|name| EventName(name.to_owned())))
        .transpose()?;
    let local_time = if fields.contains_key("localDay") || fields.contains_key("localMinute") {
        Some(
            fl_engine::pipeline::LocalTime::new(
                field(fields, "localDay")?,
                field(fields, "localMinute")?,
            )
            .ok_or_else(|| RpcFault::invalid("/localMinute"))?,
        )
    } else {
        None
    };
    Ok(SyntheticEvent {
        game,
        kind,
        name,
        local_time,
    })
}

fn validate(validator: &impl SchemaValidator, schema: &str, value: &Value) -> Result<(), RpcFault> {
    validator
        .validate(schema, value)
        .map_err(|error| match error {
            ContractError::InvalidParams(fields) => RpcFault::InvalidParams {
                paths: fields.into_iter().map(|field| field.path).collect(),
            },
            _ => RpcFault::Internal,
        })
}

fn shape(
    fields: &Map<String, Value>,
    required: &[&str],
    optional: &[&str],
) -> Result<(), RpcFault> {
    if let Some(key) = required.iter().find(|key| !fields.contains_key(**key)) {
        return Err(RpcFault::invalid(&format!("/{key}")));
    }
    if fields
        .keys()
        .any(|key| !required.contains(&key.as_str()) && !optional.contains(&key.as_str()))
    {
        return Err(RpcFault::invalid("/params"));
    }
    Ok(())
}

fn take(fields: &mut Map<String, Value>, key: &str) -> Result<Value, RpcFault> {
    fields
        .remove(key)
        .ok_or_else(|| RpcFault::invalid(&format!("/{key}")))
}

fn field<T: DeserializeOwned>(fields: &Map<String, Value>, key: &str) -> Result<T, RpcFault> {
    fields
        .get(key)
        .and_then(|value| T::deserialize(value).ok())
        .ok_or_else(|| RpcFault::invalid(&format!("/{key}")))
}

fn integer(
    fields: &Map<String, Value>,
    key: &str,
    range: impl std::ops::RangeBounds<u64>,
) -> Result<u64, RpcFault> {
    fields
        .get(key)
        .and_then(Value::as_u64)
        .filter(|number| range.contains(number))
        .ok_or_else(|| RpcFault::invalid(&format!("/{key}")))
}

fn nonempty<'a>(fields: &'a Map<String, Value>, key: &str) -> Result<&'a str, RpcFault> {
    fields
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty() && !value.chars().any(char::is_control))
        .ok_or_else(|| RpcFault::invalid(&format!("/{key}")))
}

fn identifier<'a>(fields: &'a Map<String, Value>, key: &str) -> Result<&'a str, RpcFault> {
    let value = nonempty(fields, key)?;
    if value.as_bytes()[0].is_ascii_alphanumeric()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
    {
        Ok(value)
    } else {
        Err(RpcFault::invalid(&format!("/{key}")))
    }
}

pub(super) fn can_pend(method: &Method) -> bool {
    matches!(
        method,
        Method::Ui(
            UiMethod::ConfigPatch
                | UiMethod::DiscoveryScan
                | UiMethod::HaLogin
                | UiMethod::GamesDiscover
                | UiMethod::HealthCheck
                | UiMethod::HealthCheckAll
                | UiMethod::SourcesRecheck
                | UiMethod::SourcesRestart
                | UiMethod::FiltersInspect
                | UiMethod::FiltersGenerate
                | UiMethod::FiltersRegenerate
                | UiMethod::SoundsFolders
                | UiMethod::SoundsImport
                | UiMethod::SoundsUploadFinish
                | UiMethod::SoundsPreview
                | UiMethod::SoundsRestore
                | UiMethod::PluginsValidate
                | UiMethod::PluginsDiscover
                | UiMethod::PluginsTestAction
                | UiMethod::PipelineTestEvent
                | UiMethod::SecretsSet
                | UiMethod::SecretsDelete
        )
    )
}
