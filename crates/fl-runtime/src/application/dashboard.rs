use super::*;
use fl_domain::{diagnostics::Health, ids::TargetId};
use std::time::{Duration, SystemTime};

#[derive(Default)]
pub struct DashboardCache {
    targets: Vec<TargetView>,
    utc_origin: Option<SystemTime>,
}

#[derive(PartialEq)]
struct TargetView {
    id: TargetId,
    plugin: &'static str,
    phase: TargetPhase,
    enabled: bool,
    health: Option<Health>,
}

impl<C: Send + 'static> Application<C> {
    pub fn snapshot(&self) -> Value {
        let mut view =
            self.dashboard_changes(usize::MAX, &mut DashboardCache::default(), &Value::Null);
        view["revision"] = json!(scalar(self.revision));
        view["runTraces"] = Value::Array(self.traces.snapshots());
        view["events"] = Value::Array(self.event_history());
        view
    }

    /// Unchanged heavy sections stay in the subscriber's snapshot. Always rebuild
    /// sources and problems before applying the host's detector overlay.
    pub fn dashboard_changes(
        &self,
        recent_limit: usize,
        cache: &mut DashboardCache,
        previous: &Value,
    ) -> Value {
        let config_revision = self.config_revision().unwrap_or(Revision(0));
        let problems = self.project_problems();
        let targets = self
            .scheduling
            .targets
            .values()
            .map(|target| {
                let subject = Subject::Target(target.handle.id.clone());
                let mut health = self.health.manager.health(&subject);
                if let Some(value) = &mut health {
                    value.problems = problems
                        .problems
                        .iter()
                        .filter(|p| p.subject == subject)
                        .map(|p| p.id)
                        .collect();
                }
                TargetView {
                    id: target.handle.id.clone(),
                    plugin: target.plugin,
                    phase: target.state.phase(),
                    enabled: target.enabled,
                    health,
                }
            })
            .collect::<Vec<_>>();
        let mut changes = json!({});
        // nextCheckAt projects a monotonic deadline onto the wall clock.
        // Ignore sampling jitter but invalidate on a clock step in either direction.
        let elapsed = self.clock.now().0;
        let origin = self.clock.utc_now().checked_sub(elapsed);
        let shifted = match (cache.utc_origin, origin) {
            (Some(old), Some(new)) => {
                old.duration_since(new).unwrap_or_else(|e| e.duration()) >= Duration::from_secs(1)
            }
            _ => true,
        };
        if shifted || previous.get("targets").is_none() || targets != cache.targets {
            cache.utc_origin = origin;
            cache.targets = targets;
            changes["targets"] = Value::Array(
                cache
                    .targets
                    .iter()
                    .map(|target| target.render(&*self.clock))
                    .collect(),
            );
        }
        let summaries = || self.traces.summaries(recent_limit);
        if !previous["recentRuns"]
            .as_array()
            .is_some_and(|runs| runs.iter().eq(summaries()))
        {
            changes["recentRuns"] = Value::Array(summaries().cloned().collect());
        }
        let sources: Vec<_> = [Game::Poe1,Game::Poe2].into_iter().filter_map(|value| {
            let subject = Subject::Source(value,SourceId(SOUND_SOURCE.into()));
            let health = self.health.manager.health(&subject)?;
            Some(json!({"game":game(value),"source":SOUND_SOURCE,"health":projection::health(&health,&*self.clock)}))
        }).collect();
        let games: Vec<_> = [Game::Poe1, Game::Poe2]
            .into_iter()
            .map(|value| {
                let sessions: Vec<_> = self
                    .sessions
                    .get(&value)
                    .into_iter()
                    .flatten()
                    .map(
                        |id| json!({"sessionId":session(id),"context":self.observed.view(value,*id)}),
                    )
                    .collect();
                let mut filter=self.observed.evidence(value);
                if self.sessions.get(&value).is_some_and(|ids|!ids.is_disjoint(&self.observed_sessions)){filter["observedOurSound"]=json!(true);}
                json!({"game":game(value),"sessions":sessions,"filter":filter})
            })
            .collect();
        let mut summary = json!({
            "mode": format!("{:?}",self.modes.current()),
            "state": self.overall()
        });
        if let Some(severity) = problems.severity {
            summary["severity"] = json!(format!("{severity:?}"));
        }
        changes["configRevision"] = json!(scalar(config_revision.0));
        changes["summary"] = summary;
        changes["games"] = Value::Array(games);
        changes["sources"] = Value::Array(sources);
        changes["problems"] = Value::Array(problems.problems.iter().map(problem).collect());
        changes["metrics"] =
            json!({"droppedSourceObservations":0,"verifiedObservations":scalar(self.observations)});
        changes["capabilities"] = json!([]);
        changes
    }

    fn event_history(&self) -> Vec<Value> {
        self.events
            .iter()
            .rev()
            .map(|event| {
                let mut view = event.view.clone();
                view["runIds"] = json!(
                    event
                        .runs
                        .iter()
                        .map(|id| id.0.to_string())
                        .collect::<Vec<_>>()
                );
                view
            })
            .collect()
    }

    fn overall(&self) -> &'static str {
        let states: Vec<_> = self
            .scheduling
            .targets
            .values()
            .filter(|target| target.enabled)
            .filter_map(|target| {
                let health = self
                    .health
                    .manager
                    .health(&Subject::Target(target.handle.id.clone()))?;
                Some(match target.state.phase() {
                    TargetPhase::Ready => health.state,
                    TargetPhase::SettingUp => HealthState::Starting,
                    TargetPhase::Retiring | TargetPhase::Unavailable => HealthState::Unavailable,
                })
            })
            .collect();
        if self.stopping {
            "Disabled"
        } else if self.pipeline.is_none() {
            "Starting"
        } else if states.contains(&HealthState::Healthy) {
            if self.problems.active().len() == 0 {
                "Healthy"
            } else {
                "Degraded"
            }
        } else if states.contains(&HealthState::Degraded) {
            "Degraded"
        } else if states.contains(&HealthState::Starting) {
            "Starting"
        } else if states.contains(&HealthState::Unknown) {
            "Unknown"
        } else if states.is_empty() {
            "Waiting"
        } else {
            "Unavailable"
        }
    }
}

impl TargetView {
    fn render(&self, clock: &dyn Clock) -> Value {
        let mut health = self.health.as_ref().map_or_else(
                || json!({
                    "subject":projection::subject(&Subject::Target(self.id.clone())),"state":"Disabled","evidence":"Inferred",
                    "consecutiveFailures":0,"consecutiveSuccesses":0,"problems":[]
                }),
                |health|projection::health(health,clock),
            );
        if !self.enabled {
            health["state"] = json!("Disabled");
        } else if self.phase == TargetPhase::SettingUp && health["state"] == "Unknown" {
            health["state"] = json!("Starting");
        } else if matches!(self.phase, TargetPhase::Retiring | TargetPhase::Unavailable)
            && !matches!(health["state"].as_str(), Some("Blocked" | "Unavailable"))
        {
            health["state"] = json!("Unavailable");
            health["evidence"] = json!("Inferred");
        }

        json!({"targetId":self.id.0,"pluginId":self.plugin,"health":health})
    }
}
