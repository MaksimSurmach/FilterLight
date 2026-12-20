use super::*;
use fl_engine::{
    notifications::{NotificationEffect, NotificationPolicy, NotificationSettings},
    problems::RegistryFault,
};

impl<C: Send + 'static> Application<C> {
    pub fn report_host_problem(
        &mut self,
        observation: Observation,
        active: bool,
    ) -> Result<(), RegistryFault> {
        if !active {
            self.resolve(
                observation.key.code,
                observation.key.subject,
                ResolutionEvidence::Recovered,
            );
        } else if self.problems.get(&observation.key).is_none() {
            self.problems
                .raise(observation, self.clock.utc_now(), &mut self.scheduling)?;
            self.bump();
        }
        Ok(())
    }

    pub fn notification_view(
        &self,
        policy: &mut NotificationPolicy,
        settings: NotificationSettings,
        game_fullscreen: bool,
        allow_modal: bool,
    ) -> Value {
        let effects = policy.evaluate_with_modal(
            &self.problems,
            game_fullscreen,
            settings,
            allow_modal,
            self.clock.now(),
        );
        let mut critical = Vec::new();
        let mut event_log = Vec::new();
        for effect in effects {
            match effect {
                NotificationEffect::EventLog(episode) => event_log.push(problem(&episode)),
                NotificationEffect::CriticalModal(ids) => {
                    let ids: BTreeSet<_> = ids.into_iter().collect();
                    critical.extend(
                        self.problems
                            .active()
                            .filter(|episode| ids.contains(&episode.id))
                            .map(problem),
                    );
                }
            }
        }
        let games: Vec<_> = self
            .sessions
            .iter()
            .filter(|(_, running)| !running.is_empty())
            .map(|(game_id, _)| game(*game_id))
            .collect();
        let latest_event = self.events.back().map(|event| {
            json!({
                "time": event.view["time"],
                "name": event.view["name"],
            })
        });
        let count = self.problems.active().len();
        let worst = self.problems.active().map(|episode| episode.severity).max();
        json!({
            "gameFullscreen": game_fullscreen,
            "tray": {
                "count": count,
                "severity": worst.map(|severity| format!("{severity:?}")),
                "mode": format!("{:?}", self.modes.current()),
                "games": games,
                "latestEvent": latest_event,
            },
            "critical": critical,
            "eventLog": event_log,
        })
    }
}
