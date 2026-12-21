use fl_contracts::generated::{ConfigDocument, TargetConfig};
use fl_domain::action::{ActionDescriptor, ExecutionKind, SchemaDocument, TargetHandle};
use fl_domain::ids::{
    ActionId, EventId, EventName, Game, Generation, IdSource, ResourceKey, Revision, SessionId,
    TargetId,
};
use fl_domain::pipeline::{DropReason, Fact, GameContext};
use fl_domain::time::MonoTime;
use fl_engine::pipeline::*;
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};
use serde_json::{Value, json};
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

struct Registry;

impl ManifestRegistry for Registry {
    fn bind(
        &self,
        target: &TargetConfig,
        action: &ActionId,
        _parameters: &Value,
    ) -> Result<ActionBinding, BindingError> {
        if action.0 != "post" {
            return Err(BindingError::MissingAction);
        }
        Ok(ActionBinding {
            target: TargetHandle {
                id: TargetId(target.id.clone()),
                generation: Generation(9),
            },
            resource: ResourceKey("fixture-resource".into()),
            descriptor: ActionDescriptor {
                id: action.clone(),
                version: NonZeroU32::MIN,
                params_schema: SchemaDocument(Arc::from(
                    r#"{"type":"object","properties":{"weight":{"type":"integer","minimum":1}},"required":["weight"],"additionalProperties":false}"#,
                )),
                execution: ExecutionKind::Instant,
                supports_cancel: false,
                supports_restore: false,
            },
            default_duration: Duration::ZERO,
        })
    }
}

#[derive(Default)]
struct Ids(u64);
impl IdSource for Ids {
    fn next_id(&mut self) -> Option<u64> {
        self.0 = self.0.checked_add(1)?;
        Some(self.0)
    }
}

fn ms(value: u64) -> MonoTime {
    MonoTime(Duration::from_millis(value))
}

fn entry(id: &str, stages: Vec<Value>) -> Value {
    json!({
        "id": id, "name": id,
        "trigger": {"type":"drop"},
        "stages":stages,
        "actions":[{"target":"hook-fixture","action":"post","params":{"weight":1}}]
    })
}

fn source_config(revision: u64, pipelines: Vec<Value>) -> ConfigDocument {
    serde_json::from_value(json!({
        "schemaVersion":1, "revision":revision, "commitId":format!("fixture-{revision}"),
        "games":{"poe1":{"enabled":true},"poe2":{"enabled":true}},
        "targets":[{"id":"hook-fixture","name":"Fixture webhook","plugin":"webhook","config":{"method":"POST"},
            "secrets":{"url":"secret://targets/hook-fixture/url/v1"}}],
        "pipelines":pipelines
    })).unwrap()
}

fn window(window: u64, edge: &str, by_name: bool) -> Value {
    let mut stage = json!({"stageId":"batch","use":"coalesce","windowMs":window,"edge":edge});
    if by_name {
        stage["groupBy"] = json!("name");
    }
    stage
}

fn condition(expression: Value) -> Value {
    json!({"stageId":"condition","use":"condition","if":expression})
}

fn fixture_set(revision: u64, stages: Vec<Value>) -> PipelineSet {
    compile(
        &source_config(revision, vec![entry("fixture", stages)]),
        &Registry,
        CompileMode::LivePatch,
    )
    .unwrap()
}

fn running(window_ms: u64, edge: &str, by_name: bool) -> PipelineRuntime {
    PipelineRuntime::new(fixture_set(1, vec![window(window_ms, edge, by_name)]))
}

fn event(id: u64, at: u64, game: Game, name: &str) -> Arc<Event> {
    Arc::new(Event {
        local_time: None,
        id: EventId(id),
        seq: id,
        received_at: ms(at),
        game,
        kind: EventKind::Drop,
        name: Some(EventName(name.into())),
        test: false,
    })
}

fn session(game: Game, pid: u32) -> SessionSnapshot {
    SessionSnapshot::Verified {
        id: SessionId {
            pid: NonZeroU32::new(pid).unwrap(),
            process_start_time: SystemTime::UNIX_EPOCH,
        },
        game,
        context: GameContext {
            zone: Fact::Known("First".into()),
            is_town: Fact::Known(false),
            is_hideout: Fact::Unknown,
        },
    }
}

fn session_with_unknown_town() -> SessionSnapshot {
    let mut verified = session(Game::Poe1, 7);
    if let SessionSnapshot::Verified { context, .. } = &mut verified {
        context.is_town = Fact::Unknown;
    }
    verified
}

fn feed(runtime: &mut PipelineRuntime, ids: &mut Ids, at: u64, name: &str) -> Vec<RunOutput> {
    let id = ids.0.saturating_add(100);
    runtime.process_event(
        event(id, at, Game::Poe1, name),
        session(Game::Poe1, 7),
        ms(at),
        ids,
    )
}

fn scheduled(outputs: &[RunOutput]) -> Vec<&RunRecord> {
    outputs
        .iter()
        .filter_map(|output| match output {
            RunOutput::Run(record) if matches!(record.state, RunState::Scheduled(_)) => {
                Some(record)
            }
            _ => None,
        })
        .collect()
}

fn batches(outputs: &[RunOutput]) -> Vec<(MonoTime, u32)> {
    outputs
        .iter()
        .filter_map(|output| match output {
            RunOutput::BatchEnd(batch) => Some((batch.at, batch.count)),
            _ => None,
        })
        .collect()
}

fn replay(
    runtime: &mut PipelineRuntime,
    ids: &mut Ids,
    times: impl IntoIterator<Item = u64>,
    end: u64,
) -> Vec<RunOutput> {
    let mut outputs = Vec::new();
    for at in times {
        outputs.extend(feed(runtime, ids, at, "chaos"));
    }
    outputs.extend(runtime.advance(ms(end), ids));
    outputs
}

fn weight(record: &RunRecord) -> i64 {
    let RunState::Scheduled(intents) = &record.state else {
        panic!("scheduled run");
    };
    let params: Value = serde_json::from_str(&intents[0].intent.params).unwrap();
    params["weight"].as_i64().unwrap()
}

#[test]
fn conditional_paths_preserve_order_and_unknown_never_chooses_else() {
    let mut item = entry("fork", vec![]);
    item["branchIf"] = json!({"all":[{"context.isTown":false},{"any":[{"event.name":"divine"},{"event.name":"chaos"}]}]});
    item["actions"] = json!([
        {"target":"hook-fixture","action":"post","params":{"weight":1}},
        {"target":"hook-fixture","action":"post","params":{"weight":2},"onElse":true},
        {"target":"hook-fixture","action":"post","params":{"weight":3}}
    ]);
    let compile_one = |pipeline| {
        compile(
            &source_config(1, vec![pipeline]),
            &Registry,
            CompileMode::LivePatch,
        )
    };
    let mut runtime = PipelineRuntime::new(compile_one(item.clone()).unwrap());
    let mut ids = Ids::default();
    for (name, path, weights) in [("chaos", "Then", vec![1, 3]), ("other", "Else", vec![2])] {
        let runs = feed(&mut runtime, &mut ids, 0, name);
        let run = scheduled(&runs)[0];
        let RunState::Scheduled(intents) = &run.state else {
            panic!("expected scheduling")
        };
        let actual: Vec<_> = intents
            .iter()
            .map(|plan| {
                serde_json::from_str::<Value>(&plan.intent.params).unwrap()["weight"]
                    .as_i64()
                    .unwrap()
            })
            .collect();
        assert_eq!(actual, weights);
        assert_eq!(run.steps.last().unwrap().branch, Some(path));
    }
    let unknown = runtime.process_event(
        event(88, 1, Game::Poe1, "divine"),
        session_with_unknown_town(),
        ms(1),
        &mut ids,
    );
    assert!(
        matches!(unknown.as_slice(),[RunOutput::Run(record)] if matches!(record.state,RunState::Dropped(DropReason::UnknownContext)) && record.steps.last().unwrap().branch==Some("Unknown"))
    );
    let mut missing_else = item.clone();
    missing_else["actions"].as_array_mut().unwrap().remove(1);
    assert!(compile_one(missing_else).is_err());
    item.as_object_mut().unwrap().remove("branchIf");
    assert!(compile_one(item).is_err());
}

#[test]
fn leading_eight_events_emit_once() {
    let mut pipeline = running(500, "leading", false);
    let outputs = replay(
        &mut pipeline,
        &mut Ids::default(),
        (0..8).map(|i| i * 50),
        500,
    );
    let scheduled = scheduled(&outputs);
    assert_eq!(scheduled.len(), 1);
    assert_eq!(scheduled[0].context.now, ms(0));
    assert_eq!(batches(&outputs), [(ms(500), 8)]);
    assert_eq!(pipeline.active_keys(), 0);
}

#[test]
fn trailing_emits_final_count_using_held_context_and_approved_deadline_offset() {
    let mut pipeline = running(3000, "trailing", false);
    let mut ids = Ids::default();
    let first = feed(&mut pipeline, &mut ids, 0, "chaos");
    let [RunOutput::Run(held)] = first.as_slice() else {
        panic!("held run");
    };
    assert!(matches!(held.state, RunState::Held(at) if at == ms(3000)));
    for at in [50, 100, 150, 200, 250, 300, 350] {
        let mut later = session(Game::Poe1, 7);
        if let SessionSnapshot::Verified { context, .. } = &mut later {
            context.zone = Fact::Known("Later".into());
        }
        let output =
            pipeline.process_event(event(at, at, Game::Poe1, "chaos"), later, ms(at), &mut ids);
        assert!(scheduled(&output).is_empty());
    }
    assert_eq!(pipeline.held_runs(), 1);
    let outputs = pipeline.advance(ms(3000), &mut ids);
    let scheduled = scheduled(&outputs);
    assert_eq!(scheduled.len(), 1);
    assert_eq!(scheduled[0].context.run_id, held.context.run_id);
    assert_eq!(scheduled[0].context.count, 8);
    assert_eq!(
        scheduled[0].context.context.zone,
        Fact::Known("First".into())
    );
    let RunState::Scheduled(intents) = &scheduled[0].state else {
        panic!("scheduled run");
    };
    assert_eq!(intents[0].received_at, ms(3000));
    assert_eq!(intents[0].intent.start_deadline, ms(6000));
    assert_eq!(intents[0].intent.target.generation, Generation(9));
    assert!(batches(&outputs).is_empty());
    assert_eq!(pipeline.held_runs(), 0);
}

#[test]
fn count_threshold_uses_the_closed_name_group_and_cancels_with_its_session() {
    let count = condition(json!({"event.count":{"op":"gte","value":3}}));
    let mut pipeline =
        PipelineRuntime::new(fixture_set(1, vec![window(5000, "trailing", true), count]));
    let mut ids = Ids::default();
    for (at, name) in [
        (0, "chaos"),
        (100, "divine"),
        (200, "chaos"),
        (300, "divine"),
        (4999, "chaos"),
    ] {
        assert!(scheduled(&feed(&mut pipeline, &mut ids, at, name)).is_empty());
    }
    let boundary = feed(&mut pipeline, &mut ids, 5000, "chaos");
    let runs = scheduled(&boundary);
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].context.count, 3);
    assert_eq!(runs[0].context.name, Some(EventName("chaos".into())));
    let below = pipeline.advance(ms(5100), &mut ids);
    assert!(
        matches!(below.as_slice(),[RunOutput::Run(run)] if matches!(run.state,RunState::Dropped(DropReason::ConditionFalse)) && run.context.count==2)
    );
    feed(&mut pipeline, &mut ids, 5200, "chaos");
    feed(&mut pipeline, &mut ids, 5300, "chaos");
    let SessionSnapshot::Verified { id, .. } = session(Game::Poe1, 7) else {
        panic!("session")
    };
    let cancelled = pipeline.cancel_session(id);
    assert!(
        matches!(cancelled.as_slice(),[RunOutput::Run(run)] if matches!(run.state,RunState::Dropped(DropReason::SessionEnded)))
    );
    assert!(pipeline.advance(ms(10000), &mut ids).is_empty());
}

#[test]
fn count_before_grouping_or_on_the_leading_edge_is_one() {
    for mut stages in [vec![], vec![window(5000, "leading", false)]] {
        stages.push(condition(json!({"all":[
            {"event.count":{"op":"eq","value":1}},
            {"event.count":{"op":"lt","value":2}},
            {"event.count":{"op":"lte","value":1}},
            {"not":{"event.count":{"op":"gt","value":1}}}
        ]})));
        let mut pipeline = PipelineRuntime::new(fixture_set(1, stages));
        let out = feed(&mut pipeline, &mut Ids::default(), 0, "chaos");
        assert_eq!(scheduled(&out).len(), 1);
    }
}

#[test]
fn boundary_belongs_to_next_window() {
    let mut pipeline = running(500, "leading", false);
    let outputs = replay(&mut pipeline, &mut Ids::default(), [0, 499, 500], 1000);
    assert_eq!(
        scheduled(&outputs)
            .iter()
            .map(|run| run.context.now)
            .collect::<Vec<_>>(),
        [ms(0), ms(500)]
    );
    assert_eq!(batches(&outputs), [(ms(500), 2), (ms(1000), 1)]);
}

#[test]
fn seven_then_three_produces_two_flashes() {
    let mut pipeline = running(3000, "leading", false);
    let outputs = replay(
        &mut pipeline,
        &mut Ids::default(),
        [0, 100, 200, 300, 400, 500, 600, 6000, 6001, 6002],
        9000,
    );
    assert_eq!(
        scheduled(&outputs)
            .iter()
            .map(|run| run.context.now)
            .collect::<Vec<_>>(),
        [ms(0), ms(6000)]
    );
    assert_eq!(batches(&outputs), [(ms(3000), 7), (ms(9000), 3)]);
}

#[test]
fn continuous_stream_does_not_extend_window() {
    let mut pipeline = running(3000, "leading", false);
    let outputs = replay(
        &mut pipeline,
        &mut Ids::default(),
        (0..10).map(|i| i * 1000),
        12000,
    );
    assert_eq!(
        scheduled(&outputs)
            .iter()
            .map(|run| run.context.now)
            .collect::<Vec<_>>(),
        [ms(0), ms(3000), ms(6000), ms(9000)]
    );
}

#[test]
fn group_by_name_is_opt_in() {
    for (group, expected) in [(false, 1), (true, 2)] {
        let mut pipeline = running(500, "leading", group);
        let mut ids = Ids::default();
        let mut outputs = feed(&mut pipeline, &mut ids, 0, "divine");
        outputs.extend(feed(&mut pipeline, &mut ids, 1, "chaos"));
        assert_eq!(scheduled(&outputs).len(), expected);
        let end = pipeline.advance(ms(501), &mut ids);
        let names = end
            .iter()
            .filter_map(|output| match output {
                RunOutput::BatchEnd(batch) => Some(batch.name.as_ref().map(|name| name.0.as_str())),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            names,
            if group {
                vec![Some("divine"), Some("chaos")]
            } else {
                vec![None]
            }
        );
    }
}

#[test]
fn two_games_and_distinct_sessions_have_independent_windows() {
    let mut pipeline = running(500, "leading", false);
    let mut ids = Ids::default();
    for (id, game, pid) in [(1, Game::Poe1, 7), (2, Game::Poe2, 9), (3, Game::Poe1, 12)] {
        let output = pipeline.process_event(
            event(id, id, game, "chaos"),
            session(game, pid),
            ms(id),
            &mut ids,
        );
        assert_eq!(scheduled(&output).len(), 1);
    }
    assert_eq!(pipeline.active_keys(), 3);
}

#[test]
fn unknown_town_does_not_pass_negation_and_policy_is_applied_after_evaluation() {
    let expression = json!({"not":{"context.isTown":true}});
    let mut allow_unknown = condition(expression.clone());
    allow_unknown["unknownContext"] = json!("pass");
    let config = source_config(
        1,
        vec![
            entry("skip", vec![condition(expression)]),
            entry("pass", vec![allow_unknown]),
        ],
    );
    let mut pipeline =
        PipelineRuntime::new(compile(&config, &Registry, CompileMode::LivePatch).unwrap());
    let outputs = pipeline.process_event(
        event(1, 0, Game::Poe1, "chaos"),
        session_with_unknown_town(),
        ms(0),
        &mut Ids::default(),
    );
    assert_eq!(
        scheduled(&outputs)
            .iter()
            .map(|run| run.context.pipeline.0.as_str())
            .collect::<Vec<_>>(),
        ["pass"]
    );
    assert!(outputs.iter().any(
        |output| matches!(output, RunOutput::Run(run) if run.context.pipeline.0 == "skip"
        && matches!(run.state, RunState::Dropped(DropReason::UnknownContext)))
    ));
}

#[test]
fn real_game_events_require_a_matching_verified_session_before_creating_a_run() {
    let mut pipeline = PipelineRuntime::new(fixture_set(1, Vec::new()));
    let mut ids = Ids::default();
    for rejected in [
        SessionSnapshot::NoSession,
        SessionSnapshot::Ambiguous,
        SessionSnapshot::TestEvent,
        session(Game::Poe2, 7),
    ] {
        assert!(
            pipeline
                .process_event(event(1, 0, Game::Poe1, "chaos"), rejected, ms(0), &mut ids)
                .is_empty()
        );
    }
    assert_eq!(ids.0, 0);
    let accepted = pipeline.process_event(
        event(2, 1, Game::Poe1, "chaos"),
        session(Game::Poe1, 7),
        ms(1),
        &mut ids,
    );
    assert_eq!(scheduled(&accepted).len(), 1);
}

#[test]
fn exit_cooldowns_survive_delayed_competitors_then_release_all_slots() {
    for (scope, interval, expected) in [
        ("session", 0, 0),
        ("zone", 0, 0),
        ("interval", 1000, 0),
        ("interval", 100, 1),
    ] {
        let gate = json!({"stageId":"once","use":"throttle","cooldownScope":scope,"throttleMs":interval,"sharedCooldown":"exit"});
        let mut pipelines = vec![
            entry("first", vec![gate.clone()]),
            entry("second", vec![window(100, "trailing", false), gate]),
        ];
        for pipeline in &mut pipelines {
            pipeline["trigger"]["type"] = json!("game_exited");
        }
        let set = compile(
            &source_config(1, pipelines),
            &Registry,
            CompileMode::LivePatch,
        )
        .unwrap();
        let mut runtime = PipelineRuntime::new(set);
        let mut ids = Ids::default();
        let mut exit = event(1, 0, Game::Poe1, "");
        Arc::make_mut(&mut exit).kind = EventKind::GameExited;
        let output = runtime.process_event(exit, session(Game::Poe1, 7), ms(0), &mut ids);
        assert_eq!(scheduled(&output).len(), 1);
        assert_eq!(runtime.next_deadline(), Some(ms(100)));
        let mut sleeping = runtime.clone();
        sleeping.discard_expired_after_sleep(ms(100));
        assert_eq!(sleeping.active_keys(), 0);
        assert_eq!(
            scheduled(&runtime.advance(ms(100), &mut ids)).len(),
            expected
        );
        assert_eq!(runtime.active_keys(), 0);
        assert_eq!(runtime.next_deadline(), None);
    }
}

#[test]
fn verified_lifecycle_events_are_eligible_for_pipeline_matching() {
    for (wire_kind, kind) in [
        ("game_started", EventKind::GameStarted),
        ("game_exited", EventKind::GameExited),
    ] {
        let mut pipeline_config = entry("lifecycle", Vec::new());
        pipeline_config["trigger"]["type"] = json!(wire_kind);
        let compiled = compile(
            &source_config(1, vec![pipeline_config]),
            &Registry,
            CompileMode::LivePatch,
        )
        .unwrap();
        let mut pipeline = PipelineRuntime::new(compiled);
        let mut lifecycle = event(1, 0, Game::Poe1, "");
        let event = Arc::get_mut(&mut lifecycle).unwrap();
        event.kind = kind;
        event.name = None;
        let outputs = pipeline.process_event(
            lifecycle,
            session(Game::Poe1, 7),
            ms(0),
            &mut Ids::default(),
        );
        assert_eq!(scheduled(&outputs).len(), 1);
    }
}

#[test]
fn explicit_test_events_keep_the_require_session_stage_bypass() {
    let mut pipeline = PipelineRuntime::new(fixture_set(
        1,
        vec![json!({"stageId":"session","use":"require_game_session"})],
    ));
    let mut ids = Ids::default();
    let mut synthetic = event(3, 2, Game::Poe1, "chaos");
    Arc::get_mut(&mut synthetic).unwrap().test = true;
    let explicit = pipeline.process_event(synthetic, SessionSnapshot::TestEvent, ms(2), &mut ids);
    assert_eq!(scheduled(&explicit).len(), 1);
}

#[test]
fn throttle_waits_for_the_boundary_and_zero_disables_both_window_stages() {
    let mut pipeline = PipelineRuntime::new(fixture_set(
        1,
        vec![
            window(0, "trailing", false),
            json!({"stageId":"rate","use":"throttle","throttleMs":1000}),
        ],
    ));
    let outputs = replay(
        &mut pipeline,
        &mut Ids::default(),
        [0, 500, 999, 1000],
        2000,
    );
    assert_eq!(
        scheduled(&outputs)
            .iter()
            .map(|run| run.context.now)
            .collect::<Vec<_>>(),
        [ms(0), ms(1000)]
    );
    assert!(batches(&outputs).is_empty());
    assert_eq!(pipeline.active_keys(), 0);

    let mut disabled = PipelineRuntime::new(fixture_set(
        1,
        vec![
            window(0, "leading", false),
            json!({"stageId":"rate","use":"throttle","throttleMs":0}),
        ],
    ));
    assert_eq!(
        scheduled(&replay(&mut disabled, &mut Ids::default(), [0, 1, 2], 3)).len(),
        3
    );
    assert_eq!(disabled.next_deadline(), None);
}

#[test]
fn shared_cooldown_uses_priority_then_id_even_after_a_hold_and_survives_an_unrelated_edit() {
    let set = |revision| {
        let mut pipelines = Vec::new();
        for (name, priority) in [("low", 1), ("z", 70), ("b", 70)] {
            let mut item = entry(
                name,
                vec![
                    window(100, "trailing", true),
                    json!({"stageId":"rate","use":"throttle","throttleMs":86400000,"sharedCooldown":"room","groupBy":"name"}),
                ],
            );
            item["priority"] = json!(priority);
            pipelines.push(item);
        }
        if revision > 1 {
            pipelines.push(entry("extra", vec![]));
        }
        compile(
            &source_config(revision, pipelines),
            &Registry,
            CompileMode::LivePatch,
        )
        .unwrap()
    };
    let mut runtime = PipelineRuntime::new(set(1));
    let mut ids = Ids::default();
    feed(&mut runtime, &mut ids, 0, "divine");
    let runs = runtime.advance(ms(100), &mut ids);
    assert_eq!(scheduled(&runs).len(), 1);
    assert_eq!(scheduled(&runs)[0].context.pipeline.0, "b");
    assert_eq!(runs.iter().filter(|r|matches!(r,RunOutput::Run(record) if record.steps.last().unwrap().cooldown.as_deref()==Some("room"))).count(),2);
    runtime.install(set(2)).unwrap();
    feed(&mut runtime, &mut ids, 200, "divine");
    feed(&mut runtime, &mut ids, 200, "chaos");
    let later = runtime.advance(ms(300), &mut ids);
    assert_eq!(scheduled(&later).len(), 1);
    assert_eq!(
        scheduled(&later)[0].context.name.as_ref().unwrap().0,
        "chaos"
    );
    feed(&mut runtime, &mut ids, 86_400_000, "divine");
    assert_eq!(
        scheduled(&runtime.advance(ms(86_400_100), &mut ids)).len(),
        1
    );
}

#[test]
fn active_hours_follow_the_host_offset_and_the_start_weekday_across_midnight() {
    use fl_engine::pipeline::LocalTime;
    let mut ids = Ids::default();
    let mut check = |hours: Value, day: u64, minute: u64, offset: i64| {
        let mut runtime =
            PipelineRuntime::new(fixture_set(1, vec![condition(json!({"time.local":hours}))]));
        let mut input = event(1, 0, Game::Poe1, "chaos");
        Arc::make_mut(&mut input).local_time = LocalTime::from_utc(
            SystemTime::UNIX_EPOCH + Duration::from_secs((day * 1440 + minute) * 60),
            offset,
        );
        !scheduled(&runtime.process_event(input, session(Game::Poe1, 7), ms(0), &mut ids))
            .is_empty()
    };
    let overnight = json!({"startMinute":1320,"endMinute":120,"weekdays":[7]});
    // 4 January 1970 was a Sunday.
    assert!(!check(overnight.clone(), 3, 1319, 0));
    assert!(check(overnight.clone(), 3, 1320, 0));
    assert!(check(overnight.clone(), 4, 119, 0));
    assert!(!check(overnight.clone(), 4, 120, 0));
    assert!(!check(overnight.clone(), 4, 1320, 0));
    assert!(check(overnight, 4, 60, -120));
    let hour = json!({"startMinute":120,"endMinute":180});
    // Spring forward skips the local hour. Fall back visits it twice.
    assert!(!check(hour.clone(), 3, 59, 60));
    assert!(!check(hour.clone(), 3, 60, 120));
    assert!(check(hour.clone(), 3, 30, 120));
    assert!(check(hour.clone(), 3, 90, 60));
    assert!(!check(hour, 3, 90, 841));
    let all_day = json!({"startMinute":60,"endMinute":60,"weekdays":[7]});
    assert!(check(all_day.clone(), 4, 59, 0));
    assert!(!check(all_day, 4, 60, 0));
}

#[test]
fn zone_lists_match_exactly_and_unknown_does_not_pass_negation() {
    let mut ids = Ids::default();
    for expression in [
        json!({"context.zone":"First"}),
        json!({"context.zones":["First","Second"]}),
    ] {
        let mut runtime = PipelineRuntime::new(fixture_set(1, vec![condition(expression.clone())]));
        assert_eq!(
            scheduled(&feed(&mut runtime, &mut ids, 0, "divine")).len(),
            1
        );
        let mut runtime =
            PipelineRuntime::new(fixture_set(1, vec![condition(json!({"not":expression}))]));
        let mut unknown = session(Game::Poe1, 7);
        if let SessionSnapshot::Verified { context, .. } = &mut unknown {
            context.zone = Fact::Unknown;
        }
        let result =
            runtime.process_event(event(2, 1, Game::Poe1, "divine"), unknown, ms(1), &mut ids);
        assert!(result.iter().any(|r|matches!(r,RunOutput::Run(record) if matches!(record.state,RunState::Dropped(DropReason::UnknownContext)))));
    }
}

#[test]
fn lifetime_cooldowns_distinguish_new_visits_new_sessions_and_unknown_context() {
    for scope in ["zone", "session"] {
        let throttle =
            json!({"stageId":"once","use":"throttle","throttleMs":0,"cooldownScope":scope});
        let mut runtime = PipelineRuntime::new(fixture_set(1, vec![throttle.clone()]));
        let mut ids = Ids::default();
        assert_eq!(
            scheduled(&feed(&mut runtime, &mut ids, 0, "chaos")).len(),
            1
        );
        assert!(scheduled(&feed(&mut runtime, &mut ids, 1, "divine")).is_empty());
        assert_eq!(runtime.next_deadline(), None);
        let mut zone = event(20, 2, Game::Poe1, "chaos");
        Arc::make_mut(&mut zone).kind = EventKind::ZoneChanged;
        runtime.process_event(zone, session(Game::Poe1, 7), ms(2), &mut ids);
        assert_eq!(
            scheduled(&feed(&mut runtime, &mut ids, 3, "chaos")).len(),
            usize::from(scope == "zone")
        );
        assert_eq!(
            scheduled(&runtime.process_event(
                event(21, 4, Game::Poe1, "chaos"),
                session(Game::Poe1, 8),
                ms(4),
                &mut ids
            ))
            .len(),
            1
        );
        if scope == "zone" {
            let mut unknown = session(Game::Poe1, 7);
            if let SessionSnapshot::Verified { context, .. } = &mut unknown {
                context.zone = Fact::Unknown;
            }
            for policy in ["skip", "pass"] {
                let mut stage = throttle.clone();
                stage["unknownContext"] = json!(policy);
                let mut runtime = PipelineRuntime::new(fixture_set(1, vec![stage]));
                let result = runtime.process_event(
                    event(23, 5, Game::Poe1, "chaos"),
                    unknown.clone(),
                    ms(5),
                    &mut ids,
                );
                assert_eq!(scheduled(&result).len(), usize::from(policy == "pass"));
                assert_eq!(
                    scheduled(&feed(&mut runtime, &mut ids, 6, "chaos")).len(),
                    1
                );
            }
        }
    }
}

#[test]
fn compatible_swap_preserves_windows_and_changes_actions_for_new_runs() {
    let mut pipeline = running(500, "leading", false);
    let mut ids = Ids::default();
    let first = feed(&mut pipeline, &mut ids, 0, "chaos");
    assert_eq!(weight(scheduled(&first)[0]), 1);

    let mut current = entry("fixture", vec![window(500, "leading", false)]);
    current["actions"][0]["params"]["weight"] = json!(2);
    let changed = compile(
        &source_config(2, vec![current]),
        &Registry,
        CompileMode::LivePatch,
    )
    .unwrap();
    assert!(pipeline.install(changed).unwrap().is_empty());
    assert!(scheduled(&feed(&mut pipeline, &mut ids, 499, "chaos")).is_empty());
    let latest = feed(&mut pipeline, &mut ids, 500, "chaos");
    assert_eq!(batches(&latest), [(ms(500), 2)]);
    let run = scheduled(&latest);
    assert_eq!(run[0].revision, Revision(2));
    assert_eq!(weight(run[0]), 2);
}

#[test]
fn changed_prefix_resets_windows_and_invalidates_held_run() {
    let mut pipeline = PipelineRuntime::new(fixture_set(
        1,
        vec![
            condition(json!({"context.isTown":false})),
            window(500, "trailing", false),
        ],
    ));
    let mut ids = Ids::default();
    let first = feed(&mut pipeline, &mut ids, 0, "chaos");
    let [RunOutput::Run(held)] = first.as_slice() else {
        panic!("held run");
    };
    let invalidated = pipeline
        .install(fixture_set(
            2,
            vec![
                condition(json!({"event.test":false})),
                window(500, "trailing", false),
            ],
        ))
        .unwrap();
    assert!(matches!(invalidated.as_slice(), [RunOutput::Run(run)] if
        run.context.run_id == held.context.run_id && matches!(run.state, RunState::Invalidated)));
    assert_eq!(pipeline.active_keys(), 0);
    feed(&mut pipeline, &mut ids, 100, "chaos");
    assert!(pipeline.advance(ms(500), &mut ids).is_empty());
    assert_eq!(scheduled(&pipeline.advance(ms(600), &mut ids)).len(), 1);
}

#[test]
fn retains_original_held_pipeline_and_rejects_a_third_live_snapshot() {
    let mut pipeline = PipelineRuntime::new(fixture_set(
        1,
        vec![
            window(500, "trailing", true),
            condition(json!({"context.zone":"First"})),
        ],
    ));
    let mut ids = Ids::default();
    feed(&mut pipeline, &mut ids, 0, "chaos");
    let mut later = entry(
        "fixture",
        vec![
            window(500, "trailing", true),
            condition(json!({"event.test":false})),
        ],
    );
    later["actions"][0]["params"]["weight"] = json!(2);
    let current = source_config(2, vec![later.clone()]);
    pipeline
        .install(compile(&current, &Registry, CompileMode::LivePatch).unwrap())
        .unwrap();
    feed(&mut pipeline, &mut ids, 50, "divine");
    assert_eq!(pipeline.held_runs(), 2);

    later["actions"][0]["params"]["weight"] = json!(3);
    let proposed = source_config(3, vec![later]);
    let result = pipeline.install(compile(&proposed, &Registry, CompileMode::LivePatch).unwrap());
    assert!(matches!(result, Err(InstallError::Busy)));
    assert_eq!(pipeline.snapshot().revision(), Revision(2));
    assert_eq!(pipeline.held_runs(), 2);

    let old_output = pipeline.advance(ms(500), &mut ids);
    let old = scheduled(&old_output);
    assert_eq!(old[0].revision, Revision(1));
    assert_eq!(weight(old[0]), 1);
    pipeline
        .install(compile(&proposed, &Registry, CompileMode::LivePatch).unwrap())
        .unwrap();
    let output = pipeline.advance(ms(550), &mut ids);
    let second = scheduled(&output);
    assert_eq!(second[0].revision, Revision(2));
    assert_eq!(weight(second[0]), 2);
}

#[test]
fn closes_only_the_ended_session_and_preserves_a_reused_pid() {
    let mut pipeline = running(500, "trailing", false);
    let mut ids = Ids::default();
    let old_session = session(Game::Poe1, 7);
    let SessionSnapshot::Verified { id: old, .. } = old_session else {
        panic!("verified session");
    };
    let new = SessionId {
        pid: old.pid,
        process_start_time: SystemTime::UNIX_EPOCH + Duration::from_secs(5),
    };
    let new_session = SessionSnapshot::Verified {
        id: new,
        game: Game::Poe1,
        context: GameContext {
            zone: Fact::Unknown,
            is_town: Fact::Unknown,
            is_hideout: Fact::Unknown,
        },
    };
    pipeline.process_event(
        event(1, 0, Game::Poe1, "chaos"),
        old_session,
        ms(0),
        &mut ids,
    );
    pipeline.process_event(
        event(2, 1, Game::Poe1, "chaos"),
        new_session,
        ms(1),
        &mut ids,
    );
    let removed = pipeline.cancel_session(old);
    assert!(
        matches!(removed.as_slice(), [RunOutput::Run(run)] if run.context.session == Some(old)
        && matches!(run.state,RunState::Dropped(DropReason::SessionEnded)))
    );
    let output = pipeline.advance(ms(501), &mut ids);
    let scheduled = scheduled(&output);
    assert_eq!(scheduled.len(), 1);
    assert_eq!(scheduled[0].context.session, Some(new));
}

#[test]
fn persisted_invalid_pipelines_are_isolated_and_live_edits_reject() {
    let mut malformed = entry("bad-params", vec![]);
    malformed["actions"][0]["params"]["weight"] = json!("invalid");
    let mut unknown = entry("missing-binding", vec![]);
    unknown["actions"][0]["action"] = json!("unknown");
    let mut duplicate_stage = entry(
        "duplicate-stage",
        vec![window(500, "leading", false), window(500, "leading", false)],
    );
    duplicate_stage["trigger"]["game"] = json!("poe1");
    let mut deep = json!({"event.test":false});
    for _ in 0..8 {
        deep = json!({"not":deep});
    }
    let config = source_config(
        1,
        vec![
            entry("valid", vec![]),
            malformed,
            unknown,
            duplicate_stage,
            entry("deep", vec![condition(deep)]),
            entry("duplicated", vec![]),
            entry("duplicated", vec![]),
        ],
    );
    let strict = compile(&config, &Registry, CompileMode::LivePatch);
    let Err(CompileFailure::Pipelines(errors)) = strict else {
        panic!("reject invalid live config");
    };
    assert_eq!(errors.len(), 6);
    let persisted = compile(&config, &Registry, CompileMode::Persisted).unwrap();
    assert_eq!(persisted.issues(), errors);
    assert_eq!(persisted.active_count(), 1);
    assert_eq!(errors[0].path, "/actions/0/params");
    assert_eq!(errors[0].error, CompileError::InvalidParameters);
    assert_eq!(
        errors[1].error,
        CompileError::Binding(BindingError::MissingAction)
    );
    assert_eq!(errors[2].error, CompileError::DuplicateStage);
    assert_eq!(errors[3].error, CompileError::InvalidCondition);
    let mut pipeline = PipelineRuntime::new(persisted);
    assert_eq!(
        scheduled(&feed(&mut pipeline, &mut Ids::default(), 0, "chaos")).len(),
        1
    );
}

#[test]
fn indexed_matches_respect_filters_priority_and_action_declaration_order() {
    let mut specific = entry("named", vec![]);
    specific["trigger"] = json!({"type":"drop","game":"poe1","name":["chaos","divine"]});
    specific["priority"] = json!(80);
    specific["actions"]
        .as_array_mut()
        .unwrap()
        .push(json!({"target":"hook-fixture","action":"post","params":{"weight":2}}));
    let mut same_priority = entry("alpha", vec![]);
    same_priority["priority"] = json!(80);
    let mut other_game = entry("other", vec![]);
    other_game["trigger"] = json!({"type":"drop","game":"poe2"});
    let config = source_config(
        1,
        vec![
            entry("wildcard", vec![]),
            specific,
            same_priority,
            other_game,
        ],
    );
    let mut pipeline =
        PipelineRuntime::new(compile(&config, &Registry, CompileMode::LivePatch).unwrap());
    let output = feed(&mut pipeline, &mut Ids::default(), 0, "chaos");
    let scheduled = scheduled(&output);
    assert_eq!(
        scheduled
            .iter()
            .map(|run| run.context.pipeline.0.as_str())
            .collect::<Vec<_>>(),
        ["alpha", "named", "wildcard"]
    );
    let RunState::Scheduled(actions) = &scheduled[1].state else {
        panic!("scheduled run");
    };
    assert_eq!(
        actions
            .iter()
            .map(|action| action.action_index)
            .collect::<Vec<_>>(),
        [0, 1]
    );
}

#[test]
fn capacity_limits_refuse_only_the_excess_work() {
    for (mode, capacity) in [("leading", MAX_WINDOW_KEYS), ("trailing", MAX_HELD_RUNS)] {
        let mut pipeline = running(500, mode, true);
        let mut ids = Ids::default();
        for index in 0..capacity {
            let outputs = feed(&mut pipeline, &mut ids, 0, &format!("event-{index}"));
            assert!(
                !outputs
                    .iter()
                    .any(|o| matches!(o, RunOutput::Problem { .. }))
            );
        }
        let overflow = feed(&mut pipeline, &mut ids, 0, "overflow");
        assert!(overflow.iter().any(|o| matches!(
            o,
            RunOutput::Problem {
                problem: PipelineProblem::WindowLimit,
                ..
            }
        )));
        assert_eq!(pipeline.active_keys(), capacity);
        assert!(matches!(pipeline.next_deadline(),Some(at) if at==ms(500)));
        pipeline.advance(ms(500), &mut ids);
        assert_eq!(pipeline.active_keys(), 0);
        assert_eq!(pipeline.held_runs(), 0);
    }
}

#[test]
fn admission_age_and_trace_limit_are_independent() {
    let stages = (0..40)
        .map(|id| json!({"stageId":format!("off-{id}"),"use":"throttle","throttleMs":0}))
        .collect();
    let mut pipeline = PipelineRuntime::new(fixture_set(1, stages));
    let mut ids = Ids::default();
    let stale = pipeline.process_event(
        event(1, 0, Game::Poe1, "chaos"),
        session(Game::Poe1, 7),
        ms(1501),
        &mut ids,
    );
    assert!(matches!(stale.as_slice(),[RunOutput::Run(run)] if
        run.steps.is_empty() && matches!(run.state,RunState::Dropped(DropReason::TooOld))));
    let output = feed(&mut pipeline, &mut ids, 1502, "chaos");
    assert_eq!(scheduled(&output)[0].steps.len(), 32);
}

proptest! {
    #![proptest_config(Config {
        cases: 128,
        rng_seed: RngSeed::Fixed(0xF109),
        failure_persistence: None,
        .. Config::default()
    })]
    #[test]
    fn seeded_pipeline_windows_match_fixed_interval_oracle_and_replay(
        window_ms in 10u64..=3000,
        offsets in prop::collection::vec(0u64..=2000,1..60),
    ) {
        let starts = offsets.into_iter().scan(0, |time, gap| { *time += gap; Some(*time) }).collect::<Vec<_>>();
        let mut expected = Vec::<(u64,u32)>::new();
        for at in &starts {
            if let Some((start,count)) = expected.last_mut()
                && *at < *start + window_ms
            {
                *count += 1;
            } else {
                expected.push((*at,1));
            }
        }
        let end = starts.last().unwrap() + window_ms;
        let observe = |edge| {
            let mut pipeline = running(window_ms,edge,false);
            let outputs = replay(&mut pipeline,&mut Ids::default(),starts.iter().copied(),end);
            let scheduled = scheduled(&outputs).iter()
                .map(|run| (run.context.now,run.context.count,run.context.run_id,run.steps.clone()))
                .collect::<Vec<_>>();
            (scheduled,batches(&outputs),pipeline.active_keys(),pipeline.held_runs())
        };
        let observed = observe("leading");
        let rerun = observe("leading");
        prop_assert_eq!(&observed,&rerun);
        prop_assert_eq!(observed.0.iter().map(|(at,_,_,_)|*at).collect::<Vec<_>>(),
            expected.iter().map(|(at,_)|ms(*at)).collect::<Vec<_>>());
        prop_assert_eq!(observed.1,expected.iter().map(|(at,count)|(ms(*at+window_ms),*count)).collect::<Vec<_>>());
        prop_assert_eq!((observed.2,observed.3),(0,0));

        let trailing=observe("trailing");
        prop_assert_eq!(trailing.0.iter().map(|(at,count,_,_)|(*at,*count)).collect::<Vec<_>>(),
            expected.iter().map(|(at,count)|(ms(*at+window_ms),*count)).collect::<Vec<_>>());
        prop_assert!(trailing.1.is_empty());
        prop_assert_eq!((trailing.2,trailing.3),(0,0));
    }
}

#[test]
fn old_continuation_does_not_share_changed_downstream_window_with_current_snapshot() {
    fn after(ms: u64, edge: &str) -> Value {
        let mut stage = window(ms, edge, false);
        stage["stageId"] = json!("after");
        stage
    }

    let mut pipeline = PipelineRuntime::new(fixture_set(
        1,
        vec![window(100, "trailing", true), after(300, "trailing")],
    ));
    let mut ids = Ids::default();
    feed(&mut pipeline, &mut ids, 0, "chaos");
    let changed = fixture_set(
        2,
        vec![window(100, "trailing", true), after(500, "leading")],
    );
    assert!(pipeline.install(changed).unwrap().is_empty());
    assert!(scheduled(&pipeline.advance(ms(100), &mut ids)).is_empty());
    assert_eq!(pipeline.next_deadline(), Some(ms(400)));

    assert!(scheduled(&feed(&mut pipeline, &mut ids, 150, "divine")).is_empty());
    let latest = pipeline.advance(ms(250), &mut ids);
    assert_eq!(scheduled(&latest)[0].revision, Revision(2));
    let original = pipeline.advance(ms(400), &mut ids);
    assert_eq!(scheduled(&original)[0].revision, Revision(1));
    assert_eq!(
        batches(&pipeline.advance(ms(750), &mut ids)),
        [(ms(750), 1)]
    );
    assert_eq!((pipeline.active_keys(), pipeline.held_runs()), (0, 0));
}

#[test]
fn known_condition_values_dominate_unknown_for_any_and_all() {
    let known_true = json!({"event.test":false});
    let known_false = json!({"event.test":true});
    let unknown = json!({"context.isTown":false});
    let any = condition(json!({"any":[unknown.clone(),known_true]}));
    let mut all = condition(json!({"all":[unknown,known_false]}));
    all["unknownContext"] = json!("pass");
    let config = source_config(1, vec![entry("any", vec![any]), entry("all", vec![all])]);
    let mut pipeline =
        PipelineRuntime::new(compile(&config, &Registry, CompileMode::LivePatch).unwrap());
    let out = pipeline.process_event(
        event(1, 0, Game::Poe1, "chaos"),
        session_with_unknown_town(),
        ms(0),
        &mut Ids::default(),
    );
    assert_eq!(
        scheduled(&out)
            .iter()
            .map(|run| run.context.pipeline.0.as_str())
            .collect::<Vec<_>>(),
        ["any"]
    );
    assert!(out.iter().any(
        |output| matches!(output,RunOutput::Run(run) if run.context.pipeline.0 == "all"
        && matches!(run.state,RunState::Dropped(DropReason::ConditionFalse)))
    ));
}

#[test]
fn simultaneous_deadlines_do_not_depend_on_stage_names() {
    for name in ["aaa", "zzz"] {
        for (kind, expected) in [
            ("throttle", [ms(500), ms(1500)]),
            ("leading", [ms(500), ms(1500)]),
            ("trailing", [ms(1500), ms(2500)]),
        ] {
            let mut next = if kind == "throttle" {
                json!({"use":"throttle","throttleMs":1000})
            } else {
                window(1000, kind, false)
            };
            next["stageId"] = json!(name);
            let mut runtime =
                PipelineRuntime::new(fixture_set(1, vec![window(500, "trailing", false), next]));
            let outputs = replay(&mut runtime, &mut Ids::default(), [0, 1000], 3000);
            assert_eq!(
                scheduled(&outputs)
                    .iter()
                    .map(|run| run.context.now)
                    .collect::<Vec<_>>(),
                expected,
                "{name} / {kind}"
            );
            assert!(
                !outputs
                    .iter()
                    .any(|o| matches!(o, RunOutput::Problem { .. }))
            );
            assert_eq!(runtime.active_keys(), 0);
            assert_eq!(runtime.held_runs(), 0);
        }
    }
}

#[test]
fn health_resume_closes_elapsed_trailing_windows_without_replaying() {
    let mut pipeline = running(500, "trailing", false);
    let mut ids = Ids::default();
    feed(&mut pipeline, &mut ids, 1, "chaos");
    assert_eq!(pipeline.held_runs(), 1);
    let wake = ms(3_600_000);
    let discarded = pipeline.discard_expired_after_sleep(wake);
    assert!(
        matches!(discarded.as_slice(), [RunOutput::Run(record)] if matches!(record.state, RunState::Dropped(DropReason::TooOld)))
    );
    assert!(pipeline.advance(wake, &mut ids).is_empty());
    assert_eq!(pipeline.held_runs(), 0);
}
