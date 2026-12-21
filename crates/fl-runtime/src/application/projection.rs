use fl_domain::{
    diagnostics::{Health, Problem, SafeParam, Subject},
    ids::{Game, SessionId},
    pipeline::{Fact, GameContext, RunCtx},
    time::Clock,
};
use fl_engine::pipeline::EventKind;
use serde_json::{Map, Value, json};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    time::{SystemTime, UNIX_EPOCH},
};

pub(super) const SOUND_SOURCE: &str = "filter-sound";
const MAX_JSON_INTEGER: u64 = 9_007_199_254_740_991;

pub(super) fn scalar(value: u64) -> u64 {
    value.min(MAX_JSON_INTEGER)
}

pub fn parse_utc(value: &str) -> Option<SystemTime> {
    if !value.ends_with('Z') || value.as_bytes().get(10) != Some(&b'T') {
        return None;
    }
    value.parse::<jiff::Timestamp>().ok()?.try_into().ok()
}

pub fn stamp(time: SystemTime) -> String {
    // The checked range is RFC 3339's four-digit year range after UNIX_EPOCH.
    let supported = time
        .duration_since(UNIX_EPOCH)
        .is_ok_and(|since| since.as_secs() < 253_402_300_800);
    jiff::Timestamp::try_from(if supported { time } else { UNIX_EPOCH })
        .unwrap_or(jiff::Timestamp::UNIX_EPOCH)
        .to_string()
}

pub(super) fn game(value: Game) -> &'static str {
    match value {
        Game::Poe1 => "poe1",
        Game::Poe2 => "poe2",
    }
}

pub(super) fn session(value: &SessionId) -> Value {
    json!({"pid":value.pid.get(), "processStartTime":stamp(value.process_start_time)})
}

pub(super) fn context(value: &GameContext) -> Value {
    let (zone, zone_confidence) = match &value.zone {
        Fact::Known(zone) => (zone.as_str(), "High"),
        Fact::Unknown => ("Unknown", "Unknown"),
    };
    json!({
        "zone":zone,
        "isTown":flag(value.is_town), "isHideout":flag(value.is_hideout),
        "lastDeath":"Unknown",
        "confidence":{
            "zone":zone_confidence, "isTown":confidence(value.is_town), "isHideout":confidence(value.is_hideout),
            "lastDeath":"Unknown"
        }
    })
}

pub(super) fn event_type(kind: EventKind) -> &'static str {
    match kind {
        EventKind::Drop => "drop",
        EventKind::Death => "death",
        EventKind::ZoneChanged => "zone_changed",
        EventKind::GameStarted => "game_started",
        EventKind::GameExited => "game_exited",
    }
}

pub(super) fn event_source(kind: EventKind) -> &'static str {
    if kind == EventKind::Drop {
        SOUND_SOURCE
    } else {
        "game-context"
    }
}

pub(super) fn action_event(run: &RunCtx, kind: EventKind, time: &str) -> Value {
    json!({
        "id":run.event_id.0.to_string(),
        "time":time,"game":game(run.game),"source":event_source(kind),"type":event_type(kind),
        "name":run.name.as_ref().map(|name|name.0.as_str()),
        "count":run.count,
        "context":{
            "zone": match &run.context.zone {Fact::Known(zone)=>Some(zone.as_str()),Fact::Unknown=>None},
            "isTown":known(run.context.is_town), "isHideout":known(run.context.is_hideout)
        },
        "test":false,
    })
}

fn known(value: Fact<bool>) -> Option<bool> {
    match value {
        Fact::Known(value) => Some(value),
        Fact::Unknown => None,
    }
}

fn flag(value: Fact<bool>) -> Value {
    known(value).map_or_else(|| json!("Unknown"), Value::Bool)
}

fn confidence(value: Fact<bool>) -> &'static str {
    if known(value).is_some() {
        "High"
    } else {
        "Unknown"
    }
}

pub(super) fn problem(value: &Problem) -> Value {
    let details: Map<String, Value> = value
        .details
        .iter()
        .map(|(key, value)| {
            let data = match value {
                SafeParam::Text(text) => json!(text),
                SafeParam::Number(number) => json!(number),
                SafeParam::Flag(flag) => json!(flag),
            };
            (key.clone(), data)
        })
        .collect();
    let mut view = json!({
        "id":value.id.0.to_string(),"code":value.code.0,"severity":format!("{:?}",value.severity),
        "subject":subject(&value.subject),"lifecycle":format!("{:?}",value.lifecycle),
        "firstSeen":stamp(value.first_seen),"lastSeen":stamp(value.last_seen),
        "occurrences":scalar(value.occurrences),"retryable":value.retryable,"recovery":format!("{:?}",value.recovery),
        "impact":value.impact.iter().map(|pipeline|&pipeline.0).collect::<Vec<_>>(),
        "details":details,"actions":value.actions.iter().map(|action|json!({"kind":format!("{action:?}")})).collect::<Vec<_>>(),
    });
    for (name, instant) in [
        ("resolvedAt", value.resolved_at),
        ("acknowledgedAt", value.acknowledged_at),
        ("nextRetryAt", value.next_retry_at),
    ] {
        if let Some(instant) = instant {
            view[name] = json!(stamp(instant));
        }
    }
    if let Some(cause) = value.cause {
        view["cause"] = json!(cause.0.to_string());
    }
    if let Some(id) = &value.diagnostic_id {
        view["diagnosticId"] = json!(id);
    }
    view
}

pub(super) fn health(value: &Health, clock: &dyn Clock) -> Value {
    let mut view = json!({
        "subject":subject(&value.subject), "state":format!("{:?}",value.state),
        "evidence":format!("{:?}",value.evidence), "consecutiveFailures":value.consecutive_failures,
        "consecutiveSuccesses":value.consecutive_successes,
        "problems":value.problems.iter().map(|id|id.0.to_string()).collect::<Vec<_>>(),
    });
    let next = value.next_check.and_then(|next| {
        clock
            .utc_now()
            .checked_add(next.0.saturating_sub(clock.now().0))
    });
    for (field, instant) in [
        ("checkedAt", value.checked_at),
        ("lastSuccess", value.last_success),
        ("lastFailure", value.last_failure),
        ("nextCheckAt", next),
    ] {
        if let Some(instant) = instant {
            view[field] = json!(stamp(instant));
        }
    }
    if let Some(latency) = value.latency {
        view["latencyMs"] = json!(u32::try_from(latency.as_millis()).unwrap_or(u32::MAX));
    }
    view
}

pub(super) fn subject(item: &Subject) -> Value {
    match item {
        Subject::Core => json!({"kind":"Core"}),
        Subject::Host => json!({"kind":"Host"}),
        Subject::Storage => json!({"kind":"Storage"}),
        Subject::WebServer => json!({"kind":"WebServer"}),
        Subject::Network => json!({"kind":"Network"}),
        Subject::Game(value) => json!({"kind":"Game", "game":game(*value)}),
        Subject::Session(value) => json!({"kind":"Session", "sessionId":session(value)}),
        Subject::Source(value, source) => {
            json!({"kind":"Source","game":game(*value),"source":source.0})
        }
        Subject::Filter(value) => json!({"kind":"Filter","game":game(*value)}),
        Subject::Sound(value, name) => {
            json!({"kind":"Sound","game":game(*value),"eventName":name.0})
        }
        Subject::Pipeline(pipeline) => json!({"kind":"Pipeline","pipelineId":pipeline.0}),
        Subject::Stage(pipeline, stage) => {
            json!({"kind":"Stage","pipelineId":pipeline.0,"stageId":stage.0})
        }
        Subject::Plugin(plugin) => json!({"kind":"Plugin","pluginId":plugin.0}),
        Subject::Target(target) => json!({"kind":"Target","targetId":target.0}),
        Subject::Resource(resource) => {
            // Alias strings are configuration data and can contain private text.
            let mut opaque_id = DefaultHasher::new();
            resource.hash(&mut opaque_id);
            json!({"kind":"Resource","resourceKey":format!("resource-{:016x}",opaque_id.finish())})
        }
    }
}
