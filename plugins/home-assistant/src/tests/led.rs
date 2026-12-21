use super::*;
use crate::led::ACTION;
use tokio::time::{Instant, sleep};

struct TokioClock(Instant);

impl Clock for TokioClock {
    fn now(&self) -> MonoTime {
        MonoTime(self.0.elapsed())
    }

    fn utc_now(&self) -> SystemTime {
        UNIX_EPOCH + self.0.elapsed()
    }
}

fn parameters() -> Value {
    json!({
        "entityId":"light.fixture",
        "rgb":[255, 120, 0],
        "brightness":70,
        "flashMs":500,
        "repeatCount":2,
        "restore":true
    })
}

fn rgb_light() -> Value {
    json!({
        "entity_id":"light.fixture",
        "state":"on",
        "attributes": {
            "supported_color_modes": ["rgb", "color_temp"],
            "color_mode": "rgb",
            "brightness": 90,
            "rgb_color": [10, 20, 30]
        }
    })
}

fn led_execution(target: &TargetHandle, params: Value) -> Execution {
    let duration = effect_duration(ACTION, &params);
    let mut execution = execution(target, ACTION, params);
    execution.intent.duration = duration;
    execution.deadline = DEADLINE.after(duration);
    execution
}

struct Request {
    method: HaMethod,
    path: String,
    body: Option<Value>,
    at: Duration,
}

type Reply = Result<HaResponse, HaTransportFault>;

struct LedTransport {
    start: Instant,
    requests: Arc<Mutex<Vec<Request>>>,
    replies: Mutex<VecDeque<Reply>>,
    interruption: Option<Arc<FakeCancellation>>,
    first_post_delay: Duration,
}

impl LedTransport {
    fn new(state: Value, writes: impl IntoIterator<Item = Reply>) -> Self {
        Self {
            start: Instant::now(),
            requests: Arc::default(),
            replies: Mutex::new(
                [
                    status_response(200),
                    evidence_response(state.to_string().as_bytes()),
                ]
                .into_iter()
                .chain(writes)
                .collect(),
            ),
            interruption: None,
            first_post_delay: Duration::ZERO,
        }
    }
}

impl HaTransport for LedTransport {
    fn send(&self, request: HaRequest) -> PluginFuture<Reply> {
        assert_eq!(request.token(), FIXTURE_TOKEN);
        let first_post = {
            let mut requests = self.requests.lock().unwrap();
            requests.push(Request {
                method: request.method,
                path: request.url.path().to_owned(),
                body: request
                    .body()
                    .map(|bytes| serde_json::from_slice(bytes).unwrap()),
                at: self.start.elapsed(),
            });
            requests.len() == 3
        };
        let mut reply = self
            .replies
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected request");
        if request.method == HaMethod::Post && request.response_limit == 0 {
            // The real transport discards POST bodies unless explicitly requested.
            if let Ok(response) = &mut reply {
                response.evidence.clear();
            }
        }
        let interrupt = self.interruption.clone().filter(|_| first_post);
        let delay = if first_post {
            self.first_post_delay
        } else {
            Duration::ZERO
        };
        Box::pin(async move {
            if let Some(interruption) = interrupt {
                interruption.cancel();
            }
            if !delay.is_zero() {
                sleep(delay).await;
            }
            reply
        })
    }
}

fn plugin(
    transport: LedTransport,
) -> (HomeAssistantPlugin<LedTransport>, Arc<Mutex<Vec<Request>>>) {
    let requests = transport.requests.clone();
    let clock = Arc::new(TokioClock(transport.start));
    (
        HomeAssistantPlugin::new(transport, Arc::new(FixtureSecret), clock),
        requests,
    )
}

#[test]
fn duration_selector_and_schema_match_strict_parameters() {
    let params = parameters();
    let schema: Value = serde_json::from_str(LED_FLASH_SCHEMA).unwrap();
    let schema = jsonschema::draft7::options().build(&schema).unwrap();
    assert!(schema.is_valid(&params));
    assert_eq!(
        effect_duration(ACTION, &params),
        Duration::from_millis(1500)
    );
    assert_eq!(effect_duration(FIRE_EVENT, &params), Duration::ZERO);
    for (field, invalid) in [
        ("entityId", json!("light.all")),
        ("entityId", json!("light.*")),
        ("entityId", json!("light.fixture,light.other")),
        ("entityId", json!("scene.fixture")),
        ("rgb", json!([0, 256, 2])),
        ("rgb", json!([0, 2])),
        ("brightness", json!(0)),
        ("brightness", json!(101)),
        ("flashMs", json!(249)),
        ("flashMs", json!(3001)),
        ("repeatCount", json!(0)),
        ("repeatCount", json!(6)),
        ("restore", json!("true")),
        ("data", json!({"entity_id":"all"})),
    ] {
        let mut params = parameters();
        params[field] = invalid;
        assert!(!schema.is_valid(&params), "{field}");
        assert_eq!(effect_duration(ACTION, &params), Duration::ZERO);
    }
    let mut max = params;
    max["repeatCount"] = json!(5);
    max["flashMs"] = json!(3000);
    assert_eq!(effect_duration(ACTION, &max), Duration::from_secs(27));
}

#[test]
fn schema_and_worker_agree_on_timing_and_preset_constraints() {
    let schema: Value = serde_json::from_str(LED_FLASH_SCHEMA).unwrap();
    let schema = jsonschema::draft7::options().build(&schema).unwrap();
    let overrides = |count: usize| {
        (0..count)
            .map(|n| (format!("drop_{n}"), json!([0, 255, 0])))
            .collect::<serde_json::Map<_, _>>()
    };
    for (params, expected_ms) in [
        (
            json!({"entityId":"light.a","flashMs":250,"brightness":10}),
            250,
        ),
        (
            json!({"entityId":"light.a","flashMs":250,"brightness":10,"rgb":[1,2,3],"rgbByEvent":overrides(32)}),
            250,
        ),
        (
            json!({"entityId":"light.a","preset":"breathe","flashMs":3000,"brightness":100,"repeatCount":5}),
            30000,
        ),
        (
            json!({"entityId":"switch.a","preset":"pulse","flashMs":500,"repeatCount":2}),
            1500,
        ),
        (
            json!({"entityId":"light.a","preset":"toggle","flashMs":3000}),
            3000,
        ),
        (
            json!({"entityId":"light.a","preset":"steady","brightness":1,"flashMs":3000}),
            3000,
        ),
        (
            json!({"entityId":"light.a","preset":"steady","brightness":10,"flashMs":500,"repeatCount":2}),
            0,
        ),
        (
            json!({"entityId":"switch.a","preset":"toggle","flashMs":500,"repeatCount":2}),
            0,
        ),
        (
            json!({"entityId":"switch.a","preset":"flash","brightness":10,"flashMs":500}),
            0,
        ),
        (
            json!({"entityId":"switch.all","preset":"pulse","flashMs":500}),
            0,
        ),
        (
            json!({"entityId":"light.a","preset":"pulse","flashMs":500,"brightness":10}),
            0,
        ),
        (
            json!({"entityId":"light.a","preset":"toggle","flashMs":500,"rgb":[1,2,3]}),
            0,
        ),
        (
            json!({"entityId":"light.a","preset":"strobe","flashMs":500,"brightness":10}),
            0,
        ),
        (
            json!({"entityId":"light.a","flashMs":500,"brightness":10,"rgb":null}),
            0,
        ),
        (
            json!({"entityId":"light.a","flashMs":500,"brightness":10,"rgbByEvent":overrides(1)}),
            0,
        ),
        (
            json!({"entityId":"light.a","flashMs":500,"brightness":10,"rgb":[1,2,3],"rgbByEvent":overrides(33)}),
            0,
        ),
        (
            json!({"entityId":"light.a","flashMs":500,"brightness":10,"rgb":[1,2,3],"rgbByEvent":{"drop":[1,256,3]}}),
            0,
        ),
        (
            json!({"entityId":"light.a","flashMs":500,"brightness":10,"rgb":[1,2,3],"rgbByEvent":{"no spaces":[1,2,3]}}),
            0,
        ),
    ] {
        assert_eq!(schema.is_valid(&params), expected_ms != 0, "{params}");
        assert_eq!(
            effect_duration(ACTION, &params),
            Duration::from_millis(expected_ms),
            "{params}"
        );
    }
}

async fn successful_sequence(state: Value, params: Value, posts: usize) -> Vec<Request> {
    let (plugin, requests) = plugin(LedTransport::new(
        state,
        (0..posts).map(|_| status_response(200)),
    ));
    let target = setup(&plugin, FIXTURE_URL, 1).await;
    let result = finished(plugin.execute(led_execution(&target, params)).await);
    assert_eq!(result.outcome, ExecutionOutcome::Success);
    assert_eq!(result.delivery, Delivery::Accepted);
    let mut requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 2 + posts);
    assert_eq!(requests[1].method, HaMethod::Get);
    assert!(
        requests[2..]
            .iter()
            .all(|request| request.method == HaMethod::Post)
    );
    requests.split_off(2)
}

#[tokio::test(start_paused = true)]
async fn breathe_uses_native_transitions_and_one_initial_dimmer_snapshot() {
    let state = json!({"entity_id":"light.dimmer","state":"on","attributes":{
        "supported_color_modes":["brightness"],"color_mode":"brightness","brightness":93,"supported_features":32
    }});
    let params = json!({"entityId":"light.dimmer","preset":"breathe","flashMs":750,"repeatCount":2,"brightness":60});
    let requests = successful_sequence(state, params, 5).await;
    for (index, request) in requests[..4].iter().enumerate() {
        let (service, data) = if index % 2 == 0 {
            (
                "turn_on",
                json!({"entity_id":"light.dimmer","brightness_pct":60,"transition":0.75}),
            )
        } else {
            (
                "turn_off",
                json!({"entity_id":"light.dimmer","transition":0.75}),
            )
        };
        assert_eq!(request.body.as_ref(), Some(&data));
        assert_eq!(request.path, format!("/api/services/light/{service}"));
        assert_eq!(request.at, Duration::from_millis(750 * index as u64));
    }
    assert_eq!(requests[4].at, Duration::from_secs(3));
    assert_eq!(
        requests[4].body,
        Some(json!({"entity_id":"light.dimmer","brightness":93,"transition":0.0}))
    );
}

#[tokio::test(start_paused = true)]
async fn restores_the_reported_native_mode_instead_of_converting_it_to_rgb() {
    for (mode, key, value) in [
        ("rgbw", "rgbw_color", json!([8, 64, 32, 127])),
        ("rgbww", "rgbww_color", json!([8, 64, 32, 127, 12])),
        ("xy", "xy_color", json!([0.3, 0.6])),
        ("hs", "hs_color", json!([345.0, 60.5])),
        ("white", "white", json!(90)),
    ] {
        let mut state = rgb_light();
        let attrs = &mut state["attributes"];
        attrs["supported_color_modes"] = json!(["rgb", mode]);
        attrs["color_mode"] = json!(mode);
        if mode != "white" {
            attrs[key] = value.clone();
        }
        let mut params = parameters();
        params["repeatCount"] = json!(1);
        let posts = successful_sequence(state, params, 2).await;
        let mut expected = json!({"entity_id":"light.fixture"});
        if mode != "white" {
            expected["brightness"] = json!(90);
        }
        expected[key] = value;
        assert_eq!(posts[1].body, Some(expected), "{mode}");
    }
}

#[tokio::test(start_paused = true)]
async fn cancellation_interrupts_a_fade_and_finishes_off_without_a_second_fade() {
    let mut state = rgb_light();
    state["state"] = json!("off");
    state["attributes"]["supported_features"] = json!(32);
    let mut params = parameters();
    params["preset"] = json!("breathe");
    params["repeatCount"] = json!(1);
    let requests = successful_sequence(state.clone(), params.clone(), 2).await;
    assert_eq!(requests[1].at, Duration::from_millis(500));
    assert_eq!(requests[1].body.as_ref().unwrap()["transition"], 0.5);

    let cancel = Arc::new(FakeCancellation::default());
    let mut transport = LedTransport::new(state, [200, 200].map(status_response));
    transport.interruption = Some(cancel.clone());
    let (plugin, requests) = plugin(transport);
    let target = setup(&plugin, FIXTURE_URL, 1).await;
    let mut execution = led_execution(&target, params);
    execution.cancellation = cancel;
    assert!(matches!(
        plugin.execute(execution).await,
        ExecutionCompletion::Cancelled { .. }
    ));
    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 4);
    assert_eq!(requests[3].path, "/api/services/light/turn_off");
    assert_eq!(requests[3].at, Duration::ZERO);
    assert_eq!(
        requests[3].body,
        Some(json!({"entity_id":"light.fixture","transition":0.0}))
    );
}

#[tokio::test(start_paused = true)]
async fn power_only_targets_toggle_relative_to_initial_state_and_pulse_without_color() {
    for domain in ["switch", "light"] {
        let entity = format!("{domain}.fixture");
        let attributes = if domain == "light" {
            json!({"supported_color_modes":["onoff"]})
        } else {
            json!({})
        };
        for (state, preset, restore, expected) in [
            ("on", "toggle", true, vec!["off", "on"]),
            ("off", "toggle", false, vec!["on"]),
            ("off", "pulse", true, vec!["on", "off", "on", "off"]),
        ] {
            let requests = successful_sequence(
                json!({"entity_id":entity,"state":state,"attributes":attributes}),
                json!({"entityId":entity,"preset":preset,"flashMs":250,"restore":restore,"repeatCount":if preset == "pulse" {2} else {1}}),
                expected.len(),
            ).await;
            for (index, (request, command)) in requests.iter().zip(expected).enumerate() {
                assert_eq!(
                    request.path,
                    format!("/api/services/{domain}/turn_{command}")
                );
                assert_eq!(request.body, Some(json!({"entity_id":entity})));
                assert_eq!(request.at, Duration::from_millis(index as u64 * 250));
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn direct_steady_uses_fallback_rgb_and_can_leave_the_new_color() {
    let params = json!({"entityId":"light.fixture","preset":"steady","flashMs":500,
        "brightness":10,"rgb":[1,2,3],"rgbByEvent":{"drop":[4,5,6]},"restore":false});
    let posts = successful_sequence(rgb_light(), params, 1).await;
    assert_eq!(
        posts[0].body,
        Some(json!({"entity_id":"light.fixture","brightness_pct":10,"rgb_color":[1,2,3]}))
    );
}

#[tokio::test(start_paused = true)]
async fn incompatible_presets_and_switch_groups_never_write() {
    for (state, params) in [
        (
            rgb_light(),
            json!({"entityId":"light.fixture","preset":"breathe","brightness":40,"flashMs":500}),
        ),
        (
            json!({"entity_id":"light.fixture","state":"off","attributes":{"supported_color_modes":["onoff"]}}),
            json!({"entityId":"light.fixture","preset":"steady","brightness":40,"flashMs":500}),
        ),
        (
            json!({"entity_id":"switch.fixture","state":"on","attributes":{"entity_id":["switch.b"]}}),
            json!({"entityId":"switch.fixture","preset":"toggle","flashMs":500,"restore":false}),
        ),
    ] {
        let (plugin, requests) = plugin(LedTransport::new(state, []));
        let target = setup(&plugin, FIXTURE_URL, 1).await;
        let result = finished(plugin.execute(led_execution(&target, params)).await);
        assert!(
            matches!(result.outcome, ExecutionOutcome::Failed(fault) if fault.code == HA_LED_UNSUPPORTED.0)
        );
        assert_eq!(result.delivery, Delivery::NotSent);
        assert_eq!(requests.lock().unwrap().len(), 2);
    }
}

#[tokio::test(start_paused = true)]
async fn sends_timed_pulses_and_restores_native_color() {
    let mut state = rgb_light();
    state["attributes"]["color_mode"] = json!("color_temp");
    state["attributes"]["color_temp_kelvin"] = json!(3225);
    let (plugin, requests) = plugin(LedTransport::new(
        state,
        [200, 200, 200, 200].map(status_response),
    ));
    let target = setup(&plugin, FIXTURE_URL, 1).await;
    let result = finished(plugin.execute(led_execution(&target, parameters())).await);
    assert_eq!(result.outcome, ExecutionOutcome::Success);
    assert_eq!(result.delivery, Delivery::Accepted);
    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 6);
    assert_eq!(requests[1].method, HaMethod::Get);
    assert_eq!(requests[1].path, "/api/states/light.fixture");
    let on = json!({"entity_id":"light.fixture","rgb_color":[255,120,0],"brightness_pct":70});
    let expected = [
        ("turn_on", on.clone()),
        ("turn_off", json!({"entity_id":"light.fixture"})),
        ("turn_on", on),
        (
            "turn_on",
            json!({"entity_id":"light.fixture","brightness":90,"color_temp_kelvin":3225}),
        ),
    ];
    for (step, (request, (service, body))) in requests[2..].iter().zip(expected).enumerate() {
        assert_eq!(request.method, HaMethod::Post);
        assert_eq!(request.path, format!("/api/services/light/{service}"));
        assert_eq!(request.body.as_ref(), Some(&body));
        assert_eq!(request.at, Duration::from_millis(step as u64 * 500));
    }
}

#[tokio::test(start_paused = true)]
async fn returns_to_off_with_or_without_restoration() {
    for restore in [true, false] {
        let mut state = rgb_light();
        state["state"] = json!(if restore { "off" } else { "on" });
        let (plugin, requests) = plugin(LedTransport::new(state, [200, 200].map(status_response)));
        let target = setup(&plugin, FIXTURE_URL, 1).await;
        let mut params = parameters();
        params["restore"] = json!(restore);
        params["repeatCount"] = json!(1);
        let result = finished(plugin.execute(led_execution(&target, params)).await);
        assert_eq!(result.outcome, ExecutionOutcome::Success);
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 4);
        assert_eq!(requests[3].path, "/api/services/light/turn_off");
        assert_eq!(requests[3].body, Some(json!({"entity_id":"light.fixture"})));
    }
}

#[tokio::test(start_paused = true)]
async fn rejects_unsafe_state_before_any_post() {
    for (pointer, value, code) in [
        ("/entity_id", json!("light.other"), HA_LED_UNSUPPORTED.0),
        ("/state", json!("unavailable"), HA_LIGHT_UNAVAILABLE.0),
        (
            "/attributes/entity_id",
            json!(["light.other"]),
            HA_LED_UNSUPPORTED.0,
        ),
        (
            "/attributes/effect",
            json!("colorloop"),
            HA_LED_UNSUPPORTED.0,
        ),
        (
            "/attributes/supported_color_modes",
            json!(["color_temp"]),
            HA_LED_UNSUPPORTED.0,
        ),
        ("/attributes/color_mode", json!("xy"), HA_LED_UNSUPPORTED.0),
        ("/attributes/brightness", Value::Null, HA_LED_UNSUPPORTED.0),
        ("/attributes/rgb_color", Value::Null, HA_LED_UNSUPPORTED.0),
    ] {
        let mut state = rgb_light();
        if let Some(field) = state.pointer_mut(pointer) {
            *field = value;
        } else {
            let (path, property) = pointer.rsplit_once('/').unwrap();
            state.pointer_mut(path).unwrap()[property] = value;
        }
        let (plugin, requests) = plugin(LedTransport::new(state, []));
        let target = setup(&plugin, FIXTURE_URL, 1).await;
        let result = finished(plugin.execute(led_execution(&target, parameters())).await);
        assert!(matches!(result.outcome, ExecutionOutcome::Failed(fault) if fault.code == code));
        assert_eq!(result.delivery, Delivery::NotSent);
        assert_eq!(requests.lock().unwrap().len(), 2);
    }
}

#[tokio::test(start_paused = true)]
async fn missing_entity_is_an_unsupported_destination_without_writes() {
    let transport = LedTransport::new(rgb_light(), []);
    transport.replies.lock().unwrap()[1] = status_response(404);
    let (plugin, requests) = plugin(transport);
    let target = setup(&plugin, FIXTURE_URL, 1).await;
    let result = finished(plugin.execute(led_execution(&target, parameters())).await);
    assert!(
        matches!(result.outcome, ExecutionOutcome::Failed(fault) if fault.code == HA_LED_UNSUPPORTED.0)
    );
    assert_eq!(result.delivery, Delivery::NotSent);
    assert_eq!(requests.lock().unwrap().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn rejects_short_duration_and_missing_io_budget_without_dispatch() {
    let (plugin, requests) = plugin(LedTransport::new(rgb_light(), []));
    let target = setup(&plugin, FIXTURE_URL, 1).await;
    let mut short = led_execution(&target, parameters());
    short.intent.duration -= Duration::from_millis(1);
    let mut exhausted = led_execution(&target, parameters());
    exhausted.deadline = MonoTime(exhausted.intent.duration);
    for (operation, fault) in [(short, INVALID_CONFIGURATION), (exhausted, TIMED_OUT)] {
        let result = finished(plugin.execute(operation).await);
        assert_eq!(result.outcome, ExecutionOutcome::Failed(fault));
        assert_eq!(result.delivery, Delivery::NotSent);
    }
    assert_eq!(requests.lock().unwrap().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn cancellation_during_a_post_waits_for_it_then_cleans_up() {
    let cancellation = Arc::new(FakeCancellation::default());
    let mut transport = LedTransport::new(rgb_light(), [200, 200].map(status_response));
    transport.interruption = Some(cancellation.clone());
    transport.first_post_delay = Duration::from_millis(120);
    let (plugin, requests) = plugin(transport);
    let target = setup(&plugin, FIXTURE_URL, 1).await;
    let mut execution = led_execution(&target, parameters());
    execution.cancellation = cancellation;
    assert!(matches!(
        plugin.execute(execution).await,
        ExecutionCompletion::Cancelled {
            delivery: Delivery::Accepted,
            ..
        }
    ));
    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 4);
    assert_eq!(requests[3].at, Duration::from_millis(120));
    assert_eq!(
        requests[3].body,
        Some(json!({
            "entity_id":"light.fixture", "brightness":90, "rgb_color":[10,20,30]
        }))
    );
}

#[tokio::test(start_paused = true)]
async fn uncertain_dispatch_always_gets_one_cleanup_attempt() {
    for cleanup in [200, 503] {
        let (plugin, requests) = plugin(LedTransport::new(
            rgb_light(),
            [Err(HaTransportFault::Timeout), status_response(cleanup)],
        ));
        let target = setup(&plugin, FIXTURE_URL, 1).await;
        let result = finished(plugin.execute(led_execution(&target, parameters())).await);
        let code = if cleanup == 200 {
            TIMED_OUT.code
        } else {
            HA_LED_RESTORE_FAILED.0
        };
        assert!(matches!(result.outcome, ExecutionOutcome::Failed(fault) if fault.code == code));
        assert_eq!(result.delivery, Delivery::Unknown);
        assert_eq!(requests.lock().unwrap().len(), 4);
    }
}

#[tokio::test(start_paused = true)]
async fn reserves_cleanup_time_when_a_pulse_consumes_its_io_budget() {
    let mut transport = LedTransport::new(rgb_light(), [200, 200].map(status_response));
    transport.first_post_delay = Duration::from_millis(400);
    let (plugin, requests) = plugin(transport);
    let target = setup(&plugin, FIXTURE_URL, 1).await;
    let mut execution = led_execution(&target, parameters());
    execution.deadline = MonoTime(execution.intent.duration + Duration::from_millis(600));
    let result = finished(plugin.execute(execution).await);
    assert_eq!(result.outcome, ExecutionOutcome::Failed(TIMED_OUT));
    assert_eq!(result.delivery, Delivery::Unknown);
    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 4);
    assert_eq!(requests[3].at, Duration::from_millis(300));
    assert_eq!(requests[3].body.as_ref().unwrap()["brightness"], 90);
}

#[tokio::test(start_paused = true)]
async fn a_failed_gap_restores_and_stops_before_the_next_pulse() {
    let (plugin, requests) = plugin(LedTransport::new(
        rgb_light(),
        [200, 503, 200].map(status_response),
    ));
    let target = setup(&plugin, FIXTURE_URL, 1).await;
    let result = finished(plugin.execute(led_execution(&target, parameters())).await);
    assert_eq!(result.outcome, ExecutionOutcome::Failed(UNAVAILABLE));
    assert_eq!(result.delivery, Delivery::Unknown);
    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 5);
    assert_eq!(requests[3].path, "/api/services/light/turn_off");
    assert_eq!(requests[4].path, "/api/services/light/turn_on");
    assert_eq!(requests[4].body.as_ref().unwrap()["brightness"], 90);
}

#[tokio::test(start_paused = true)]
async fn first_auth_or_rate_rejection_never_writes_cleanup() {
    for (status, fault) in [(401, AUTH_FAILED), (403, AUTH_FAILED), (429, RATE_LIMITED)] {
        let (plugin, requests) = plugin(LedTransport::new(rgb_light(), [status_response(status)]));
        let target = setup(&plugin, FIXTURE_URL, 1).await;
        let result = finished(plugin.execute(led_execution(&target, parameters())).await);
        assert_eq!(result.outcome, ExecutionOutcome::Failed(fault));
        assert_eq!(result.delivery, Delivery::NotSent);
        let result = finished(plugin.execute(fire(&target)).await);
        assert_eq!(result.outcome, ExecutionOutcome::Failed(fault));
        assert_eq!(requests.lock().unwrap().len(), 3);
    }
}

#[tokio::test(start_paused = true)]
async fn final_restore_preserves_an_independent_user_edit_including_a_same_user_color_change() {
    for entity in ["switch.fixture", "light.fixture"] {
        for (context, user, parent, restore) in [
            ("phone", Some("same-user"), None, false),
            ("effect", Some("same-user"), None, true),
            ("reported", None, None, true),
            ("child", Some("same-user"), Some("effect"), true),
        ] {
            let switch = entity.starts_with("switch.");
            let state = if switch {
                json!({"entity_id":entity,"state":"off","attributes":{}})
            } else {
                rgb_light()
            };
            let params = if switch {
                json!({"entityId":entity,"preset":"toggle","flashMs":500})
            } else {
                json!({"entityId":entity,"preset":"steady","brightness":70,"flashMs":500})
            };
            let changed = json!([{"entity_id":"light.other","context":{"id":"other"}},{"entity_id":entity,"state":"on","context":{"id":"effect","user_id":"same-user"}}]);
            let current = json!({"entity_id":entity,"state":if switch && !restore {"off"} else {"on"},"attributes":{"rgb_color":[2,255,1]},"context":{"id":context,"user_id":user,"parent_id":parent}});
            let (plugin, requests) = plugin(LedTransport::new(
                state,
                [
                    evidence_response(changed.to_string().as_bytes()),
                    evidence_response(current.to_string().as_bytes()),
                    status_response(200),
                ],
            ));
            let target = setup(&plugin, FIXTURE_URL, 1).await;
            let result = finished(plugin.execute(led_execution(&target, params)).await);
            assert_eq!(result.outcome, ExecutionOutcome::Success);
            assert_eq!(result.delivery, Delivery::Accepted);
            let requests = requests.lock().unwrap();
            assert_eq!(requests[3].method, HaMethod::Get);
            assert_eq!(requests[3].path, format!("/api/states/{entity}"));
            assert_eq!(requests.len(), if restore { 5 } else { 4 });
        }
    }
}

#[tokio::test(start_paused = true)]
async fn unsafe_refresh_after_observing_the_effect_never_posts_a_blind_restore() {
    let mut params = parameters();
    params["repeatCount"] = json!(1);
    let (plugin, requests) = plugin(LedTransport::new(
        rgb_light(),
        [
            evidence_response(
                br#"[{"entity_id":"light.fixture","state":"on","context":{"id":"effect"}}]"#,
            ),
            status_response(503),
        ],
    ));
    let target = setup(&plugin, FIXTURE_URL, 1).await;
    let result = finished(plugin.execute(led_execution(&target, params)).await);
    assert!(
        matches!(result.outcome, ExecutionOutcome::Failed(fault) if fault.code==HA_LED_RESTORE_FAILED.0)
    );
    assert_eq!(requests.lock().unwrap().len(), 4);
}

#[tokio::test]
async fn incomplete_or_oversized_post_metadata_never_shortens_the_final_hold() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let transport = ReqwestHaTransport::new(Duration::from_secs(2)).unwrap();
    for length in [65537, 32] {
        let data = Operation::short_light_flash("light.fixture".into()).unwrap();
        let mut request = data
            .request(&url.parse().unwrap(), lease(), Duration::from_secs(2))
            .unwrap();
        request.response_limit = 65536;
        let server = async {
            let (mut socket, _) = listener.accept().await.unwrap();
            capture(&mut socket).await;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n["
            );
            socket.write_all(response.as_bytes()).await.unwrap();
        };
        let (reply, ()) = tokio::join!(transport.send(request), server);
        let reply = reply.unwrap();
        assert!(reply.evidence.is_empty());
        tokio::time::pause();
        let (plugin, requests) = plugin(LedTransport::new(
            rgb_light(),
            [Ok(reply), status_response(200)],
        ));
        let target = setup(&plugin, FIXTURE_URL, 1).await;
        let mut params = parameters();
        params["repeatCount"] = json!(1);
        let result = finished(plugin.execute(led_execution(&target, params)).await);
        assert_eq!(result.outcome, ExecutionOutcome::Success);
        assert_eq!(result.delivery, Delivery::Accepted);
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 4);
        assert!(requests[3].at - requests[2].at >= Duration::from_millis(500));
        assert_eq!(requests[3].body.as_ref().unwrap()["brightness"], 90);
        tokio::time::resume();
    }
}
