use super::*;
use fl_contracts::SchemaValidator;

const INVENTORY_SCHEMA: &str = "https://filterlight.local/schemas/rpc/light-inventory.schema.json";
const SERVICES: &[u8] = br#"[
  {"domain":"light","services":{"turn_on":{},"turn_off":{}}},
  {"domain":"scene","services":{"turn_on":{}}}
]"#;

#[tokio::test]
async fn saved_target_inventory_reads_only_and_projects_safe_entity_facts() {
    let states = br#"[
      {"entity_id":"light.miboxer_desk","state":"off","attributes":{"friendly_name":"Desk strip","supported_features":8,"supported_color_modes":["rgb"],"raw_private":"private-state-marker"}},
      {"entity_id":"light.restorable","state":"on","attributes":{"supported_color_modes":["rgb","color_temp"],"color_mode":"color_temp","color_temp_kelvin":3400,"brightness":123}},
      {"entity_id":"light.no_snapshot","state":"on","attributes":{"supported_color_modes":["rgb"],"color_mode":"rgb"}},
      {"entity_id":"light.grouped","state":"on","attributes":{"entity_id":["light.miboxer_desk"],"supported_features":8,"supported_color_modes":["rgb"]}},
      {"entity_id":"light.effect","state":"on","attributes":{"effect":"colorloop","supported_color_modes":["rgb"]}},
      {"entity_id":"light.offline","state":"unavailable","attributes":{"supported_features":8,"supported_color_modes":["rgb"]}},
      {"entity_id":"light.native","state":"off","attributes":{"supported_features":8,"supported_color_modes":["brightness"]}},
      {"entity_id":"light.unknown","state":"on","attributes":{"supported_color_modes":123}},
      {"entity_id":"scene.desk_flash","state":"unknown","attributes":{"friendly_name":"Strip effect","entity_id":["light.miboxer_desk"]}},
      {"entity_id":"scene.offline","state":"unavailable","attributes":{}},
      {"entity_id":"scene.all","state":"unknown","attributes":{}},
      {"entity_id":"light.first,light.second","state":"off","attributes":{}},
      {"entity_id":"sensor.ignored","state":"private-state-marker","attributes":{}}
    ]"#;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/proxy/ha/", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let services = accept_ok_with(&listener, SERVICES).await;
        let states = accept_ok_with(&listener, states).await;
        (services, states)
    });
    let plugin = HomeAssistantPlugin::new(
        ReqwestHaTransport::new(Duration::from_secs(1)).unwrap(),
        Arc::new(FixtureSecret),
        ManualClock::new(),
    );
    let result = plugin.inventory(settings(&url), DEADLINE).await.unwrap();
    let (services, states) = server.await.unwrap();
    assert_eq!(services.line, "GET /proxy/ha/api/services HTTP/1.1");
    assert_eq!(states.line, "GET /proxy/ha/api/states HTTP/1.1");
    assert!(services.authorized && states.authorized);
    assert!(services.body.is_empty() && states.body.is_empty());
    assert!(!result.to_string().contains("private-state-marker"));
    assert_eq!(result["truncated"], false);
    assert_eq!(result["registryUnavailable"], true);
    fl_contracts::ContractValidator::new()
        .unwrap()
        .validate(INVENTORY_SCHEMA, &result)
        .unwrap();
    let rows = result["entities"].as_array().unwrap();
    assert_eq!(rows.len(), 10);
    assert_eq!(
        rows[0],
        json!({
            "entityId":"light.miboxer_desk", "name":"Desk strip", "kind":"light",
            "power":true, "brightness":true, "transition":false,
            "available":true, "color":true, "restore":true, "flash":true, "reason":"ready"
        })
    );
    for (entity, available, color, restore, flash, reason) in [
        ("light.restorable", true, true, true, false, "ready"),
        ("light.no_snapshot", true, true, false, false, "restore"),
        ("light.grouped", true, false, false, false, "group"),
        ("light.effect", true, false, false, false, "effect"),
        ("light.offline", false, false, false, false, "unavailable"),
        ("light.native", true, false, true, true, "ready"),
        ("light.unknown", true, false, false, false, "unknown"),
        ("scene.desk_flash", true, false, false, false, "scene"),
        ("scene.offline", false, false, false, false, "unavailable"),
    ] {
        let row = rows.iter().find(|row| row["entityId"] == entity).unwrap();
        assert_eq!(row["available"], available, "{entity}");
        assert_eq!(row["color"], color, "{entity}");
        assert_eq!(row["restore"], restore, "{entity}");
        assert_eq!(row["flash"], flash, "{entity}");
        assert_eq!(row["reason"], reason, "{entity}");
    }
}

#[test]
fn inventory_uses_live_modes_and_services_independently_of_names() {
    let states = br#"[
      {"entity_id":"light.wled_segment","state":"off","attributes":{"supported_color_modes":["rgbw"],"supported_features":36,"effect":"Solid"}},
      {"entity_id":"light.hue","state":"on","attributes":{"supported_color_modes":["brightness"],"color_mode":"brightness","brightness":70,"supported_features":32}},
      {"entity_id":"light.openrgb","state":"off","attributes":{"supported_color_modes":["onoff"]}},
      {"entity_id":"light.dimmer","state":"on","attributes":{"supported_color_modes":["brightness"],"color_mode":"brightness"}},
      {"entity_id":"light.animated","state":"on","attributes":{"supported_color_modes":["rgbw"],"effect":"Solid Glitter","supported_features":32}},
      {"entity_id":"switch.lamp","state":"on","attributes":{"supported_features":40,"supported_color_modes":["rgb"]}},
      {"entity_id":"switch.group","state":"off","attributes":{"entity_id":["switch.lamp"]}},
      {"entity_id":"switch.all","state":"on","attributes":{}}
    ]"#;
    let services = br#"[
      {"domain":"light","services":{"turn_on":{},"turn_off":{}}},
      {"domain":"switch","services":{"turn_on":{},"turn_off":{}}}
    ]"#;
    let result = crate::inventory::project(services, states).unwrap();
    fl_contracts::ContractValidator::new()
        .unwrap()
        .validate(INVENTORY_SCHEMA, &result)
        .unwrap();
    let rows = result["entities"].as_array().unwrap();
    assert_eq!(rows.len(), 7);
    for (id, power, brightness, color, transition, restore) in [
        ("light.wled_segment", true, true, true, true, true),
        ("light.hue", true, true, false, true, true),
        ("light.openrgb", true, false, false, false, true),
        ("light.dimmer", true, true, false, false, false),
        ("light.animated", false, false, false, false, false),
        ("switch.lamp", true, false, false, false, true),
        ("switch.group", false, false, false, false, false),
    ] {
        let row = rows.iter().find(|row| row["entityId"] == id).unwrap();
        assert_eq!(row["power"], power, "{id}");
        assert_eq!(row["brightness"], brightness, "{id}");
        assert_eq!(row["color"], color, "{id}");
        assert_eq!(row["transition"], transition, "{id}");
        assert_eq!(row["restore"], restore, "{id}");
        assert_eq!(row["flash"], false, "{id}");
    }
    let result = crate::inventory::project(SERVICES, states).unwrap();
    let row = result["entities"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["entityId"] == "switch.lamp")
        .unwrap();
    assert_eq!(row["kind"], "switch");
    assert_eq!(row["power"], false);
    assert_eq!(row["reason"], "services");
}

#[tokio::test]
async fn inventory_respects_service_availability() {
    let transport = RecordingTransport::with_replies([
        evidence_response(br#"[{"domain":"light","services":{"turn_on":{}}}]"#),
        evidence_response(br#"[
          {"entity_id":"light.strip","state":"off","attributes":{"supported_features":8,"supported_color_modes":["rgb"]}},
          {"entity_id":"scene.strip","state":"unknown","attributes":{}}
        ]"#),
    ]);
    let plugin = HomeAssistantPlugin::new(transport, Arc::new(FixtureSecret), ManualClock::new());
    let result = plugin
        .inventory(settings(FIXTURE_URL), DEADLINE)
        .await
        .unwrap();
    let rows = result["entities"].as_array().unwrap();
    assert_eq!(rows[0]["reason"], "services");
    assert_eq!(rows[0]["flash"], true);
    assert_eq!(rows[0]["color"], false);
    assert_eq!(rows[0]["restore"], false);
    assert_eq!(rows[1]["reason"], "services");
}

#[tokio::test]
async fn inventory_reports_auth_and_rate_failures_without_retrying() {
    for (response, fault) in [(401, AUTH_FAILED), (403, AUTH_FAILED), (429, RATE_LIMITED)] {
        for fail_on_states in [false, true] {
            let replies = fail_on_states.then(|| evidence_response(SERVICES));
            let transport = RecordingTransport::with_replies(
                replies.into_iter().chain([status_response(response)]),
            );
            let requests = transport.requests.clone();
            let plugin =
                HomeAssistantPlugin::new(transport, Arc::new(FixtureSecret), ManualClock::new());
            assert_eq!(
                plugin.inventory(settings(FIXTURE_URL), DEADLINE).await,
                Err(fault)
            );
            let requests = requests.lock().unwrap();
            assert_eq!(requests.len(), 1 + usize::from(fail_on_states));
            assert!(requests.iter().all(|(method, _)| *method == HaMethod::Get));
        }
    }
}

#[test]
fn caps_utf8_friendly_names_and_fallback_names_and_prioritizes_hints() {
    let mut states: Vec<_> = (0..105)
        .map(|id| {
            json!({
                "entity_id":format!("light.a{id:03}{}", "x".repeat(120)),
                "state":"off",
                "attributes":{"friendly_name":"\"".repeat(140),"supported_color_modes":["rgb"]}
            })
        })
        .collect();
    states.push(json!({"entity_id":"scene.z", "state":"unknown","attributes":{"friendly_name":format!("MiBoxer {}", "💡".repeat(100))}}));
    states.push(json!({
        "entity_id":format!("light.miboxer_{}", "z".repeat(110)), "state":"off",
        "attributes":{"friendly_name":"https://synthetic-private.example/sensitive","supported_color_modes":["rgb"]}
    }));
    let result =
        crate::inventory::project(SERVICES, &serde_json::to_vec(&states).unwrap()).unwrap();
    let rows = result["entities"].as_array().unwrap();
    assert_eq!(rows.len(), 100);
    assert_eq!(result["truncated"], true);
    assert!(rows[..2].iter().all(|row| {
        row["name"]
            .as_str()
            .unwrap()
            .to_ascii_lowercase()
            .starts_with("miboxer")
            || row["entityId"].as_str().unwrap().contains("miboxer")
    }));
    assert!(
        rows.iter()
            .all(|row| row["name"].as_str().unwrap().len() <= 96)
    );
    assert!(!result.to_string().contains("synthetic-private"));
    assert!(serde_json::to_vec(&result).unwrap().len() < 64 * 1024);
    fl_contracts::ContractValidator::new()
        .unwrap()
        .validate(INVENTORY_SCHEMA, &result)
        .unwrap();
}

#[test]
fn malformed_inventory_and_conflicting_entity_ids_fail_closed() {
    assert_eq!(
        crate::inventory::project(SERVICES, b"{}"),
        Err(BAD_EVIDENCE)
    );
    assert_eq!(crate::inventory::project(b"{}", b"[]"), Err(BAD_EVIDENCE));
    assert_eq!(
        crate::inventory::project(
            SERVICES,
            br#"[{"entity_id":"light.same"},{"entity_id":"light.same"}]"#
        ),
        Err(BAD_EVIDENCE)
    );
}

#[test]
fn script_inventory_requires_an_individual_available_script_and_turn_on_service() {
    let states = br#"[
      {"entity_id":"script.alert","state":"off","attributes":{"friendly_name":"Drop","variables":{"private":"hidden"}}},
      {"entity_id":"script.offline","state":"unavailable"},
      {"entity_id":"script.all","state":"off"},
      {"entity_id":"script.unknown","state":"unknown"}
    ]"#;
    let services = br#"[{"domain":"script","services":{"turn_on":{}}}]"#;
    let mut result = crate::inventory::project(services, states).unwrap();
    let validator = fl_contracts::ContractValidator::new().unwrap();
    validator.validate(INVENTORY_SCHEMA, &result).unwrap();
    let rows = result["entities"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["reason"], "script");
    assert_eq!(rows[0]["name"], "Drop");
    assert_eq!(rows[0]["restore"], false);
    assert!(rows[1..].iter().all(|row| row["reason"] == "unavailable"));
    assert!(!result.to_string().contains("hidden"));
    result["entities"][0]["kind"] = json!("scene");
    assert!(validator.validate(INVENTORY_SCHEMA, &result).is_err());
    let missing = crate::inventory::project(b"[]", states).unwrap();
    assert_eq!(missing["entities"][0]["reason"], "services");
}

#[test]
fn action_inventory_checks_services_and_projects_identifiers_only() {
    let states = br#"[
        {"entity_id":"automation.drop","state":"on"},
        {"entity_id":"automation.disabled","state":"off"},
        {"entity_id":"input_boolean.drop","state":"off"},
        {"entity_id":"input_boolean.all","state":"on"}
    ]"#;
    let services = br#"[
        {"domain":"automation","services":{"trigger":{}}},
        {"domain":"input_boolean","services":{"turn_on":{}}},
        {"domain":"custom","services":{"run":{"private":"hidden"},"bad/name":{}}}
    ]"#;
    let result = crate::inventory::project(services, states).unwrap();
    let validator = fl_contracts::ContractValidator::new().unwrap();
    validator.validate(INVENTORY_SCHEMA, &result).unwrap();
    assert_eq!(
        result["services"],
        json!(["automation.trigger", "custom.run", "input_boolean.turn_on"])
    );
    assert_eq!(result["servicesTruncated"], false);
    let rows = result["entities"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["reason"], "automation");
    assert_eq!(rows[1]["reason"], "input_boolean");
    assert_eq!(rows[2]["reason"], "disabled");
    assert!(
        rows.iter()
            .all(|row| row["power"] == false && row["restore"] == false)
    );
    let missing = crate::inventory::project(b"[]", states).unwrap();
    assert!(
        missing["entities"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["reason"] != row["kind"])
    );
}

#[test]
fn service_inventory_is_bounded_even_for_long_names() {
    for size in [1, 120] {
        let names = (0..300)
            .map(|id| (format!("{}{id}", "a".repeat(size)), json!({})))
            .collect::<serde_json::Map<_, _>>();
        let services = json!([{"domain":"example","services":names}]);
        let result =
            crate::inventory::project(&serde_json::to_vec(&services).unwrap(), b"[]").unwrap();
        assert_eq!(result["servicesTruncated"], true);
        assert!(result["services"].as_array().unwrap().len() <= 256);
        assert!(serde_json::to_vec(&result["services"]).unwrap().len() <= 12 * 1024 + 1);
    }
}

#[tokio::test]
async fn websocket_registry_returns_only_safe_labels_after_rest_inventory() {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::{accept_async, tungstenite::Message};

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/proxy/ha/", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        accept_ok_with(&listener, SERVICES).await;
        accept_ok_with(&listener,br#"[{"entity_id":"light.desk","state":"off"},{"entity_id":"light.wall","state":"on"},{"entity_id":"light.window","state":"on"}]"#).await;
        let (stream, _) = listener.accept().await.unwrap();
        let mut ws = accept_async(stream).await.unwrap();
        ws.send(Message::text(r#"{"type":"auth_required"}"#))
            .await
            .unwrap();
        let auth: Value =
            serde_json::from_slice(&ws.next().await.unwrap().unwrap().into_data()).unwrap();
        assert!(
            auth["type"] == "auth"
                && auth["access_token"].as_str().unwrap().as_bytes() == FIXTURE_TOKEN
        );
        ws.send(Message::text(r#"{"type":"auth_ok"}"#))
            .await
            .unwrap();
        for (id, kind, result) in [
            (
                1,
                "config/entity_registry/list",
                json!([
                {"entity_id":"light.desk","area_id":"a","device_id":"private-id"},
                {"entity_id":"light.wall","device_id":"private-id"}, {"entity_id":"light.window","device_id":"other-id"}]),
            ),
            (
                2,
                "config/device_registry/list",
                json!([
                {"id":"private-id","area_id":"b","name":"original","name_by_user":"Backlight","model":"X","manufacturer":"https://private","serial_number":"hidden"}, {"id":"other-id","name_by_user":"   ","name":"Window light"}]),
            ),
            (
                3,
                "config/area_registry/list",
                json!([{"area_id":"a","name":"Office"},{"area_id":"b","name":"Hall"}]),
            ),
        ] {
            let query: Value =
                serde_json::from_slice(&ws.next().await.unwrap().unwrap().into_data()).unwrap();
            assert_eq!(query, json!({"type":kind,"id":id}));
            ws.send(Message::text(
                json!({"type":"result","id":id,"success":true,"result":result}).to_string(),
            ))
            .await
            .unwrap();
        }
    });
    let plugin = HomeAssistantPlugin::new(
        ReqwestHaTransport::new(Duration::from_secs(1)).unwrap(),
        Arc::new(FixtureSecret),
        ManualClock::new(),
    );
    let result = plugin.inventory(settings(&url), DEADLINE).await.unwrap();
    server.await.unwrap();
    fl_contracts::ContractValidator::new()
        .unwrap()
        .validate(INVENTORY_SCHEMA, &result)
        .unwrap();
    let rows = result["entities"].as_array().unwrap();
    assert_eq!(rows[0]["area"], "Office");
    assert_eq!(rows[1]["area"], "Hall");
    assert_eq!(rows[2]["deviceName"], "Window light");
    for row in &rows[..2] {
        assert_eq!(row["deviceName"], "Backlight");
        assert_eq!(row["model"], "X");
        assert!(row.get("manufacturer").is_none());
    }
    for denied in ["private", "hidden", "original"] {
        assert!(!result.to_string().contains(denied));
    }
}

#[test]
fn automation_count_does_not_crowd_out_scripts_or_lights() {
    let mut states: Vec<_> = (0..120)
        .map(|id| json!({"entity_id":format!("automation.a{id}"),"state":"on"}))
        .collect();
    states.push(json!({"entity_id":"script.alert","state":"off"}));
    states.push(json!({"entity_id":"light.desk","state":"off","attributes":{"supported_color_modes":["onoff"]}}));
    let services = br#"[{"domain":"automation","services":{"trigger":{}}},{"domain":"script","services":{"turn_on":{}}},{"domain":"light","services":{"turn_on":{},"turn_off":{}}}]"#;
    let result =
        crate::inventory::project(services, &serde_json::to_vec(&states).unwrap()).unwrap();
    let rows = result["entities"].as_array().unwrap();
    assert_eq!(rows.len(), 100);
    assert!(rows.iter().any(|row| row["kind"] == "script"));
    assert!(rows.iter().any(|row| row["kind"] == "light"));
}

#[tokio::test]
async fn capability_snapshot_uses_the_same_flash_checks_as_discovery_and_dispatch() {
    let states = br#"[
        {"entity_id":"light.all","state":"off","attributes":{"supported_features":8}},
        {"entity_id":"light.group","state":"on","attributes":{"supported_features":8,"entity_id":["light.desk"]}},
        {"entity_id":"light.offline","state":"unavailable","attributes":{"supported_features":8}},
        {"entity_id":"light.desk","state":"on","attributes":{"supported_features":8}},
        {"entity_id":"sensor.other","state":"unknown","attributes":{"supported_features":"invalid"}}
    ]"#;
    let transport = RecordingTransport::with_replies([
        status_response(200),
        evidence_response(SERVICES),
        evidence_response(states),
    ]);
    let clock = ManualClock::new();
    let plugin = HomeAssistantPlugin::new(transport, Arc::new(FixtureSecret), clock.clone());
    let target = setup(&plugin, FIXTURE_URL, 1).await;
    let snapshot = plugin
        .discover_capabilities(probe(&target, &*clock))
        .await
        .unwrap();
    let inventory = crate::inventory::project(SERVICES, states).unwrap();
    let rows = inventory["entities"].as_array().unwrap();
    assert_eq!(snapshot.actions.len(), 3);
    for action in snapshot.actions {
        let entity = action.entity.unwrap().0;
        let row = rows.iter().find(|row| row["entityId"] == entity).unwrap();
        let constraints: Value = serde_json::from_str(&action.constraints.0).unwrap();
        assert_eq!(
            constraints["properties"]["data"]["properties"]["flash"].is_object(),
            row["flash"]
        );
    }
}
