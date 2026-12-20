use crate::problems::ProblemRegistry;
use fl_domain::{
    diagnostics::{Problem, Severity},
    ids::ProblemId,
    time::MonoTime,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

const FULLSCREEN_GRACE: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NotificationSettings {
    pub defer_while_fullscreen: bool,
    pub windows_event_log: bool,
}

impl Default for NotificationSettings {
    fn default() -> Self {
        Self {
            defer_while_fullscreen: true,
            windows_event_log: true,
        }
    }
}

pub enum NotificationEffect {
    EventLog(Box<Problem>),
    CriticalModal(Vec<ProblemId>),
}

#[derive(Default)]
struct Routes {
    event_log_sent: bool,
    last_critical_modal: Option<u64>,
}

/// Produces effects without opening windows or writing to an external log.
#[derive(Default)]
pub struct NotificationPolicy {
    routes: BTreeMap<ProblemId, Routes>,
    fullscreen: bool,
    resume_at: Option<MonoTime>,
}

impl NotificationPolicy {
    pub fn next_deadline(&self) -> Option<MonoTime> {
        self.resume_at
    }

    /// Reconcile after problem mutations and foreground/configuration changes, and at the deadline.
    pub fn evaluate(
        &mut self,
        registry: &ProblemRegistry,
        game_fullscreen: bool,
        settings: NotificationSettings,
        now: MonoTime,
    ) -> Vec<NotificationEffect> {
        self.evaluate_with_modal(registry, game_fullscreen, settings, true, now)
    }

    /// Keep critical episodes eligible while the host already has a modal open.
    /// Foreground deferral and independent Event Log routing continue as usual.
    pub fn evaluate_with_modal(
        &mut self,
        registry: &ProblemRegistry,
        game_fullscreen: bool,
        settings: NotificationSettings,
        allow_modal: bool,
        now: MonoTime,
    ) -> Vec<NotificationEffect> {
        self.update_fullscreen(game_fullscreen, settings.defer_while_fullscreen, now);
        let modal_deferred = !allow_modal || self.fullscreen || self.resume_at.is_some();
        let mut active = BTreeSet::new();
        let mut effects = Vec::new();
        let mut pending = Vec::new();

        for (problem, critical_transition) in registry.notification_candidates() {
            active.insert(problem.id);
            let routes = self.routes.entry(problem.id).or_default();
            if settings.windows_event_log
                && problem.severity >= Severity::Error
                && !routes.event_log_sent
            {
                routes.event_log_sent = true;
                effects.push(NotificationEffect::EventLog(Box::new(problem.clone())));
            }
            if problem.severity == Severity::Critical
                && !modal_deferred
                && problem.acknowledged_at.is_none()
                && routes.last_critical_modal != Some(critical_transition)
            {
                routes.last_critical_modal = Some(critical_transition);
                pending.push(problem.id);
            }
        }

        self.routes.retain(|id, _| active.contains(id));
        if !pending.is_empty() {
            effects.push(NotificationEffect::CriticalModal(pending));
        }
        effects
    }

    fn update_fullscreen(&mut self, game_fullscreen: bool, defer: bool, now: MonoTime) {
        if !defer || game_fullscreen {
            self.resume_at = None;
        } else if self.fullscreen {
            self.resume_at = Some(now.after(FULLSCREEN_GRACE));
        }
        if self.resume_at.is_some_and(|deadline| now >= deadline) {
            self.resume_at = None;
        }
        self.fullscreen = defer && game_fullscreen;
    }
}
