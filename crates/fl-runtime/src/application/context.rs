use super::{Application, projection::context, stamp};
use fl_domain::{
    diagnostics::Subject,
    ids::{Game, SessionId},
    pipeline::Fact,
};
use fl_engine::{context::*, problems::ResolutionEvidence};
use serde_json::{Value, json};
use std::{collections::BTreeMap, time::SystemTime};

#[derive(Default)]
pub(super) struct Observations {
    logs: BTreeMap<(Game, SessionId), SessionContext>,
    filters: BTreeMap<Game, FilterMonitor>,
}

/// Verified context updates decoded at the host boundary.
pub enum ContextCommand<'a> {
    Ini(Game, IniObservation<'a>),
    Reset(ContextSource),
    Lines {
        source: ContextSource,
        lines: Vec<&'a str>,
        observed_at: Option<SystemTime>,
    },
}

impl<C: Send + 'static> Application<C> {
    pub fn apply_context(
        &mut self,
        update: ContextCommand<'_>,
        received: fl_domain::time::MonoTime,
    ) -> Option<Game> {
        match update {
            ContextCommand::Ini(game, observation) => {
                self.ini(game, observation);
                None
            }
            ContextCommand::Reset(source) => {
                self.context_reset(source);
                Some(source.game)
            }
            ContextCommand::Lines {
                source,
                lines,
                observed_at,
            } => {
                self.context_lines(
                    source,
                    &lines,
                    observed_at.unwrap_or_else(|| self.clock.utc_now()),
                    received,
                );
                Some(source.game)
            }
        }
    }

    pub fn recovered(&mut self, code: fl_domain::diagnostics::ProblemCode, subject: Subject) {
        self.resolve(code, subject, ResolutionEvidence::Recovered);
    }

    pub fn start_filter(&mut self, game: Game, filename: &str) {
        if let Ok(expected) = GeneratedFilterId::parse(filename) {
            self.observed
                .filters
                .entry(game)
                .or_insert_with(|| FilterMonitor::new(game, expected, self.clock.now()));
        }
    }

    pub(super) fn context_reset(&mut self, source: ContextSource) {
        let key = (source.game, source.session);
        self.observed
            .logs
            .entry(key)
            .and_modify(|ctx| {
                ctx.reset(source);
            })
            .or_insert_with(|| SessionContext::new(source));
        self.bump();
    }

    pub(super) fn context_lines(
        &mut self,
        source: ContextSource,
        lines: &[&str],
        at: std::time::SystemTime,
        received: fl_domain::time::MonoTime,
    ) {
        if !self
            .sessions
            .get(&source.game)
            .is_some_and(|sessions| sessions.contains(&source.session))
        {
            return;
        }
        let verified = super::VerifiedSession {
            game: source.game,
            id: source.session,
        };
        for line in lines {
            let ctx = self
                .observed
                .logs
                .entry((source.game, source.session))
                .or_insert_with(|| SessionContext::new(source));
            let kind = match ctx.observe_line(source, line, at) {
                ContextUpdate::ZoneChanged => super::EventKind::ZoneChanged,
                ContextUpdate::Death => super::EventKind::Death,
                _ => continue,
            };
            self.context_event(verified, kind, received);
        }
        self.bump();
    }

    fn ini(&mut self, game: Game, observation: IniObservation<'_>) {
        let Some(monitor) = self.observed.filters.get_mut(&game) else {
            return;
        };
        let transition = monitor.observe(observation, self.clock.now()).problem;
        let subject = Subject::Filter(game);
        if let ProblemTransition::Resolved(issue)
        | ProblemTransition::Replaced {
            resolved: issue, ..
        } = transition
        {
            self.resolve(issue.code(), subject.clone(), ResolutionEvidence::Recovered);
        }
        if let ProblemTransition::Raised(issue)
        | ProblemTransition::Replaced { raised: issue, .. } = transition
        {
            self.report((issue.code(), issue.severity()), subject);
        }
        self.bump();
    }

    pub(super) fn clear_observation(&mut self, game: Game, id: SessionId) {
        self.observed.logs.remove(&(game, id));
        if self.sessions.get(&game).is_none_or(|s| s.is_empty()) {
            self.observed.filters.remove(&game);
            self.resolve_subject(&Subject::Filter(game), ResolutionEvidence::ComponentRemoved);
        }
    }
}

impl Observations {
    pub(super) fn verified_open(&mut self, game: Game) {
        if let Some(monitor) = self.filters.get_mut(&game) {
            monitor.record_verified_sound_open();
        }
    }
    pub(super) fn current(&self, game: Game, id: SessionId) -> ContextSnapshot {
        self.logs
            .get(&(game, id))
            .map(|ctx| ctx.snapshot().clone())
            .unwrap_or_default()
    }
    pub(super) fn view(&self, game: Game, id: SessionId) -> Value {
        let ctx = self.current(game, id);
        let mut v = context(&ctx.game_context);
        if let Fact::Known(at) = ctx.last_death {
            v["lastDeath"] = json!(stamp(at));
        }
        let confidence = |level| match level {
            Confidence::Unknown => "Unknown",
            Confidence::High => "High",
            Confidence::Low => "Low",
        };
        v["confidence"] = json!({"zone":confidence(ctx.zone_confidence),"isTown":confidence(ctx.town_confidence()),"isHideout":confidence(ctx.hideout_confidence()),"lastDeath":confidence(ctx.death_confidence())});
        v
    }
    pub(super) fn evidence(&self, game: Game) -> Value {
        let evidence = self
            .filters
            .get(&game)
            .map(FilterMonitor::evidence)
            .unwrap_or_default();
        let selection = |state| match state {
            FilterSelection::Ours => "Ours",
            FilterSelection::Other => "Other",
            FilterSelection::Unknown => "Unknown",
        };
        let observed = match evidence.observed_our_sound {
            Fact::Known(value) => json!(value),
            Fact::Unknown => json!("Unknown"),
        };
        json!({"selection":selection(evidence.selection),"loaded":selection(evidence.loaded),"observedOurSound":observed})
    }
}
