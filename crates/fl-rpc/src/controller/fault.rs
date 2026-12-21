use fl_contracts::generated::{Data, Error, Jsonrpc, RpcResponse, RpcResponseId};
use fl_domain::{action::PluginFault, ids::Revision};
use fl_engine::{config::ConfigFault, modes::ModeFault};
use serde_json::Value;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RpcFault {
    Parse,
    InvalidRequest,
    MethodNotFound,
    InvalidParams { paths: Vec<String> },
    Forbidden,
    Busy,
    Conflict { current: Revision },
    ReadOnly,
    ModeSuppressed,
    Timeout,
    ResponseTooLarge,
    InvalidAudio,
    Plugin(PluginFault),
    Internal,
}

impl RpcFault {
    pub fn invalid(path: &str) -> Self {
        Self::InvalidParams {
            paths: vec![path.to_owned()],
        }
    }

    pub const fn code(&self) -> &'static str {
        match self {
            Self::Parse => "rpc.parse_error",
            Self::InvalidRequest => "rpc.invalid_request",
            Self::MethodNotFound => "rpc.method_not_found",
            Self::InvalidParams { .. } => "rpc.invalid_params",
            Self::Forbidden => "rpc.forbidden",
            Self::Busy => "rpc.busy",
            Self::Conflict { .. } => "config.revision_conflict",
            Self::ReadOnly => "config.read_only",
            Self::ModeSuppressed => "app.execution_suppressed",
            Self::Timeout => "rpc.timeout",
            Self::ResponseTooLarge => "rpc.response_too_large",
            Self::InvalidAudio => "sound.invalid_audio",
            Self::Plugin(fault) => fault.code.0,
            Self::Internal => "rpc.internal",
        }
    }

    pub fn into_response(self, id: Option<RpcResponseId>) -> RpcResponse {
        RpcResponse {
            error: Some(self.error()),
            id,
            jsonrpc: Jsonrpc::The20,
            result: None,
        }
    }

    pub(super) fn wire_error(&self) -> Value {
        let error = self.error();
        let mut wire = serde_json::json!({ "code": error.code, "message": error.message, "data": { "code": self.code() } });
        match self {
            Self::InvalidParams { paths } => {
                wire["data"]["paths"] = serde_json::json!(safe_paths(paths))
            }
            Self::Conflict { current } => wire["data"]["currentRevision"] = Value::from(current.0),
            _ => {}
        }
        wire
    }

    fn error(&self) -> Error {
        let (code, message) = match self {
            Self::Parse => (-32700, "Parse error"),
            Self::InvalidRequest => (-32600, "Invalid Request"),
            Self::MethodNotFound => (-32601, "Method not found"),
            Self::InvalidParams { .. } => (-32602, "Invalid params"),
            Self::Forbidden => (-32001, "Command is forbidden"),
            Self::Busy => (-32002, "Controller is busy"),
            Self::Conflict { .. } => (-32003, "Configuration revision conflict"),
            Self::ReadOnly => (-32004, "Configuration is read-only"),
            Self::ModeSuppressed => (-32005, "Real actions require Live mode"),
            Self::Timeout => (-32006, "Operation completion was not confirmed"),
            Self::ResponseTooLarge => (-32007, "Response exceeded the message size limit"),
            Self::Plugin(_) => (-32008, "Plugin operation failed"),
            Self::InvalidAudio => (-32009, "Audio import failed"),
            Self::Internal => (-32603, "Internal error"),
        };
        Error {
            code,
            data: Some(Data {
                code: self.code().to_owned(),
            }),
            message: message.to_owned(),
        }
    }
}

fn safe_paths(paths: &[String]) -> Vec<String> {
    // Additional property names and keys inside open plugin maps can contain
    // private input. Report the nearest known field when a path enters one.
    const FIELDS: &[&str] = &[
        "params",
        "mode",
        "confirmed",
        "revision",
        "patch",
        "document",
        "schemaVersion",
        "commitId",
        "game",
        "type",
        "name",
        "target",
        "targetId",
        "action",
        "id",
        "value",
        "reference",
        "problemId",
        "runId",
        "intentId",
        "subject",
        "path",
        "query",
        "kind",
        "blockOffset",
        "coverage",
        "coverageOffset",
        "includeAppearance",
        "eventName",
        "offset",
        "data",
        "uploadId",
        "length",
        "checksum",
        "observed",
        "app",
        "games",
        "sources",
        "filters",
        "sounds",
        "targets",
        "pipelines",
        "health",
        "notifications",
        "ui",
        "language",
        "uiPort",
        "executionMode",
        "acceptMaxAgeMs",
        "plugin",
        "config",
        "secrets",
        "headers",
        "url",
        "service",
        "healthUrl",
        "token",
        "password",
        "timeoutMs",
        "connectTimeoutMs",
        "trigger",
        "priority",
        "enabled",
        "stages",
        "actions",
        "durationMs",
        "stageId",
        "use",
        "if",
        "all",
        "any",
        "not",
        "windowMs",
        "edge",
        "throttleMs",
        "generatedName",
        "bindings",
        "poe1",
        "poe2",
        "unavailableAfter",
        "degradedAfter",
        "backoffInitialSec",
        "backoffMaxSec",
    ];
    let mut result = Vec::new();
    for path in paths.iter().take(32) {
        let mut safe = String::new();
        if let Some(path) = path.strip_prefix('/') {
            for part in path.split('/').take(32) {
                let index = !part.is_empty()
                    && part.len() <= 9
                    && part.bytes().all(|byte| byte.is_ascii_digit());
                if !index && !FIELDS.contains(&part) {
                    break;
                }
                safe.push('/');
                safe.push_str(part);
            }
        }
        if !result.contains(&safe) {
            result.push(safe);
        }
    }
    result
}

impl From<ConfigFault> for RpcFault {
    fn from(value: ConfigFault) -> Self {
        match value {
            ConfigFault::Invalid(issues) => Self::InvalidParams {
                paths: issues.into_iter().map(|issue| issue.path).collect(),
            },
            ConfigFault::MalformedPatch => Self::invalid("/patch"),
            ConfigFault::PatchOperation { operation } => {
                Self::invalid(&format!("/patch/{operation}"))
            }
            ConfigFault::Conflict { current } => Self::Conflict { current },
            ConfigFault::ReconciliationRequired => Self::Busy,
            ConfigFault::ReadOnly | ConfigFault::UnsupportedVersion => Self::ReadOnly,
            ConfigFault::DocumentTooLarge => Self::invalid("/patch"),
            ConfigFault::ValidationUnavailable | ConfigFault::RevisionExhausted => Self::Internal,
        }
    }
}

impl From<ModeFault> for RpcFault {
    fn from(value: ModeFault) -> Self {
        match value {
            ModeFault::TransientMode => Self::invalid("/mode"),
            ModeFault::ConfirmationRequired => Self::invalid("/confirmed"),
            ModeFault::ExecutionSuppressed => Self::ModeSuppressed,
            ModeFault::TestCapacity => Self::Busy,
            ModeFault::IdExhausted => Self::Internal,
        }
    }
}
