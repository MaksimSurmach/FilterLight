use std::{fs, path::Path};

use fl_contracts::{
    ContractValidator, SCHEMA_DOCUMENTS, SchemaValidator, decode,
    generated::{GameContext, RpcResponse, SessionId},
};
use serde_json::{Value, json};

const PREFIX: &str = "https://filterlight.local/schemas/";

fn reserialize(
    stem: &str,
    id: &str,
    value: Value,
    registry: &ContractValidator,
) -> Result<Value, String> {
    fn typed<T: serde::de::DeserializeOwned + serde::Serialize>(
        id: &str,
        value: Value,
        registry: &ContractValidator,
    ) -> Result<Value, String> {
        let dto: T = decode(id, value, registry).map_err(|error| format!("{error:?}"))?;
        serde_json::to_value(dto).map_err(|error| error.to_string())
    }

    match stem {
        "config/config-document" => {
            typed::<fl_contracts::generated::ConfigDocument>(id, value, registry)
        }
        "config/pipeline-config" => {
            typed::<fl_contracts::generated::PipelineConfig>(id, value, registry)
        }
        "config/secret-ref" => typed::<fl_contracts::generated::SecretRef>(id, value, registry),
        "config/target-config" => {
            typed::<fl_contracts::generated::TargetConfig>(id, value, registry)
        }
        "domain/action-result" => {
            typed::<fl_contracts::generated::ActionResult>(id, value, registry)
        }
        "domain/app-view" => typed::<fl_contracts::generated::AppView>(id, value, registry),
        "domain/event-envelope" => {
            typed::<fl_contracts::generated::EventEnvelope>(id, value, registry)
        }
        "domain/game-context" => typed::<fl_contracts::generated::GameContext>(id, value, registry),
        "domain/health" => typed::<fl_contracts::generated::Health>(id, value, registry),
        "domain/problem" => typed::<fl_contracts::generated::Problem>(id, value, registry),
        "domain/run-trace" => typed::<fl_contracts::generated::RunTrace>(id, value, registry),
        "domain/session-id" => typed::<fl_contracts::generated::SessionId>(id, value, registry),
        "domain/source-observation" => {
            typed::<fl_contracts::generated::SourceObservation>(id, value, registry)
        }
        "domain/state-delta" => typed::<fl_contracts::generated::StateDelta>(id, value, registry),
        "domain/tray-view" => typed::<fl_contracts::generated::TrayView>(id, value, registry),
        "plugins/plugin-manifest" => {
            typed::<fl_contracts::generated::PluginManifest>(id, value, registry)
        }
        "rpc/filter-inspection" => {
            typed::<fl_contracts::generated::FilterRulePage>(id, value, registry)
        }
        "rpc/sound-folders" => {
            typed::<fl_contracts::generated::SoundFolderResult>(id, value, registry)
        }
        "rpc/game-discovery" => {
            typed::<fl_contracts::generated::GameDiscoveryResult>(id, value, registry)
        }
        "rpc/ha-login" => typed::<fl_contracts::generated::HaLogin>(id, value, registry),
        "rpc/ha-scan" => typed::<fl_contracts::generated::HaScan>(id, value, registry),
        "rpc/light-inventory" => {
            typed::<fl_contracts::generated::LightInventory>(id, value, registry)
        }
        "rpc/hello" => typed::<fl_contracts::generated::HelloResult>(id, value, registry),
        "rpc/lagged" => typed::<fl_contracts::generated::LaggedParams>(id, value, registry),
        "rpc/notification" => {
            typed::<fl_contracts::generated::RpcNotification>(id, value, registry)
        }
        "rpc/operation" => typed::<fl_contracts::generated::OperationReceipt>(id, value, registry),
        "rpc/request" => typed::<fl_contracts::generated::RpcRequest>(id, value, registry),
        "rpc/response" => typed::<fl_contracts::generated::RpcResponse>(id, value, registry),
        "rpc/ui-method" => typed::<fl_contracts::generated::UiMethod>(id, value, registry),
        _ => Err("fixture has no generated DTO mapping".to_owned()),
    }
}

fn check_corpus(dir_name: &str, expected: bool) {
    let registry = ContractValidator::new().unwrap();
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/contracts/fixtures");
    let mut count = 0;
    for &(id, _) in SCHEMA_DOCUMENTS {
        let stem = id
            .strip_prefix(PREFIX)
            .unwrap()
            .strip_suffix(".schema.json")
            .unwrap();
        let dir = fixtures.join(stem).join(dir_name);
        let mut cases = 0;
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let mut value: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            assert_eq!(
                registry.validate(id, &value).is_ok(),
                expected,
                "{}",
                path.display()
            );
            if expected {
                let output = reserialize(stem, id, value.clone(), &registry)
                    .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
                match (stem, path.file_name().unwrap().to_str().unwrap()) {
                    ("domain/app-view", "additive-response-field.json") => {
                        value.as_object_mut().unwrap().remove("futureViewField");
                        value["summary"]
                            .as_object_mut()
                            .unwrap()
                            .remove("futureStatusField");
                    }
                    ("rpc/hello", "additive.json") => {
                        value.as_object_mut().unwrap().remove("extra");
                    }
                    ("rpc/response", "older_client_accepts_added_response_field.json") => {
                        value.as_object_mut().unwrap().remove("futureField");
                    }
                    _ => {}
                }
                assert_eq!(
                    output,
                    value,
                    "DTO changed known data in {}",
                    path.display()
                );
                assert!(
                    registry.validate(id, &output).is_ok(),
                    "DTO serialized to an invalid document: {}",
                    path.display()
                );
            }
            cases += 1;
        }
        assert!(cases > 0, "missing {dir_name} fixtures for {stem}");
        count += cases;
    }
    assert!(count > 0);
}

#[test]
fn accepts_all_positive_contract_fixtures() {
    check_corpus("valid", true);
}

#[test]
fn rejects_all_negative_contract_fixtures() {
    check_corpus("invalid", false);
}

#[test]
fn rpc_rejections_report_safe_field_paths() {
    let registry = ContractValidator::new().unwrap();
    let result = registry
        .validate(
            "https://filterlight.local/schemas/domain/session-id.schema.json",
            &json!({"pid": "fixture"}),
        )
        .unwrap_err();
    assert_eq!(result.rpc_code(), Some("rpc.invalid_params"));
    let fl_contracts::ContractError::InvalidParams(violations) = result else {
        panic!("expected invalid parameters");
    };
    assert!(violations.iter().any(|violation| violation.path == "/pid"));
}

#[test]
fn generated_dtos_preserve_open_responses_and_wire_values() {
    let registry = ContractValidator::new().unwrap();
    let session_id = "https://filterlight.local/schemas/domain/session-id.schema.json";
    let session: SessionId = decode(
        session_id,
        json!({"pid": 42, "processStartTime": "2026-12-20T12:36:27.123456789Z"}),
        &registry,
    )
    .unwrap();
    assert_eq!(session.process_start_time, "2026-12-20T12:36:27.123456789Z");

    let rpc = "https://filterlight.local/schemas/rpc/response.schema.json";
    for (response, expected) in [
        (
            json!({"id": 42, "jsonrpc": "2.0", "result": null, "futureField": "ignored"}),
            json!({"id": 42, "jsonrpc": "2.0", "result": null}),
        ),
        (
            json!({"id": null, "jsonrpc": "2.0", "error": {"code": -32602, "message":"Invalid"}}),
            json!({"id": null, "jsonrpc": "2.0", "error": {"code": -32602, "message":"Invalid"}}),
        ),
    ] {
        let decoded: RpcResponse = decode(rpc, response, &registry).unwrap();
        let serialized = serde_json::to_value(decoded).unwrap();
        assert_eq!(serialized, expected);
        registry.validate(rpc, &serialized).unwrap();
    }

    let context_id = "https://filterlight.local/schemas/domain/game-context.schema.json";
    let context: Value = serde_json::from_str(include_str!(
        "../../../tests/contracts/fixtures/domain/game-context/valid/unknown-flags.json"
    ))
    .unwrap();
    let decoded: GameContext = decode(context_id, context, &registry).unwrap();
    let serialized = serde_json::to_value(decoded).unwrap();
    assert_eq!(serialized["isTown"], "Unknown");
    assert_eq!(serialized["isHideout"], "Unknown");
}
