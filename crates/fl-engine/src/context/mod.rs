//! Pure game-context interpretation for the core loop. Host input is already scoped to a verified process lifetime.

mod filter;
mod profile;

const MAX_CONTEXT_INPUT_BYTES: usize = 64 * 1024;

pub use filter::{
    FilterEvidence, FilterMonitor, FilterSelection, FilterUpdate, GeneratedFilterId,
    IniObservation, InvalidGeneratedFilterId, ProblemTransition, evaluate_filter,
};
pub use profile::{Confidence, ContextFact, ParsedContext, ZoneKind, parse_line};

use fl_domain::diagnostics::{ProblemCode, Severity};
use fl_domain::ids::{Game, Generation, SessionId};
use fl_domain::pipeline::{Fact, GameContext};
use std::time::SystemTime;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContextProblem {
    FilterNotSelected,
    FilterLoadFailed,
    SourceUnknown,
}

impl ContextProblem {
    pub const fn code(self) -> ProblemCode {
        ProblemCode(match self {
            Self::FilterNotSelected => "filter.not_selected",
            Self::FilterLoadFailed => "filter.load_failed",
            Self::SourceUnknown => "source.context_unknown",
        })
    }

    pub const fn severity(self) -> Severity {
        match self {
            Self::FilterNotSelected | Self::FilterLoadFailed => Severity::Error,
            Self::SourceUnknown => Severity::Warning,
        }
    }
}

/// Source health supplies persistence evidence. Silence alone is not a failure.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContextAvailability {
    Disabled,
    Available,
    TransientLoss,
    PersistentLoss,
}

impl ContextAvailability {
    pub const fn problem(self) -> Option<ContextProblem> {
        match self {
            Self::PersistentLoss => Some(ContextProblem::SourceUnknown),
            Self::Disabled | Self::Available | Self::TransientLoss => None,
        }
    }
}

/// Distinguishes process reuse, different games and successive log cursors.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ContextSource {
    pub game: Game,
    pub session: SessionId,
    pub generation: Generation,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ContextSnapshot {
    pub game_context: GameContext,
    pub last_death: Fact<SystemTime>,
    pub updated_at: Option<SystemTime>,
    pub zone_confidence: Confidence,
}

impl Default for ContextSnapshot {
    fn default() -> Self {
        Self {
            game_context: GameContext {
                zone: Fact::Unknown,
                is_town: Fact::Unknown,
                is_hideout: Fact::Unknown,
            },
            last_death: Fact::Unknown,
            updated_at: None,
            zone_confidence: Confidence::Unknown,
        }
    }
}

impl ContextSnapshot {
    pub fn town_confidence(&self) -> Confidence {
        classify_confidence(self.game_context.is_town, self.zone_confidence)
    }

    pub fn hideout_confidence(&self) -> Confidence {
        classify_confidence(self.game_context.is_hideout, self.zone_confidence)
    }

    pub fn death_confidence(&self) -> Confidence {
        classify_confidence(self.last_death, Confidence::High)
    }
}

fn classify_confidence<T>(fact: Fact<T>, when_known: Confidence) -> Confidence {
    match fact {
        Fact::Known(_) => when_known,
        Fact::Unknown => Confidence::Unknown,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContextUpdate {
    Ignored,
    Updated,
    ZoneChanged,
    Death,
}

/// Mutable session state owned by the core loop. Clone its snapshot when enqueuing a run.
pub struct SessionContext {
    source: ContextSource,
    snapshot: ContextSnapshot,
}

impl SessionContext {
    pub fn new(source: ContextSource) -> Self {
        Self {
            source,
            snapshot: ContextSnapshot::default(),
        }
    }

    pub fn snapshot(&self) -> &ContextSnapshot {
        &self.snapshot
    }

    /// The host advances the source generation when a file rotates or is truncated.
    /// A process lifetime change creates its own SessionContext.
    pub fn reset(&mut self, source: ContextSource) -> bool {
        if source.game != self.source.game
            || source.session != self.source.session
            || source.generation <= self.source.generation
        {
            return false;
        }
        self.source = source;
        self.snapshot = ContextSnapshot::default();
        true
    }

    /// Use the observation or receipt time supplied by the core. The local-time
    /// timestamp in Client.txt has no offset and is not converted into UTC.
    pub fn observe_line(
        &mut self,
        source: ContextSource,
        line: &str,
        observed_at: SystemTime,
    ) -> ContextUpdate {
        if source != self.source {
            return ContextUpdate::Ignored;
        }
        match parse_line(source.game, line) {
            Some(record) if record.pid == source.session.pid => {
                self.apply(record.fact, observed_at)
            }
            _ => ContextUpdate::Ignored,
        }
    }

    fn apply(&mut self, fact: ContextFact<'_>, observed_at: SystemTime) -> ContextUpdate {
        let context = &mut self.snapshot.game_context;
        let update = match fact {
            ContextFact::Zone {
                name,
                kind,
                confidence,
            } => {
                let same_zone = matches!(&context.zone, Fact::Known(previous) if previous == name);
                let (is_town, is_hideout) = match kind {
                    ZoneKind::Town => (Fact::Known(true), Fact::Known(false)),
                    ZoneKind::Hideout => (Fact::Known(false), Fact::Known(true)),
                    ZoneKind::Field => (Fact::Known(false), Fact::Known(false)),
                    ZoneKind::Unknown => (Fact::Unknown, Fact::Unknown),
                };
                if !same_zone {
                    context.zone = Fact::Known(name.to_owned());
                }
                context.is_town = is_town;
                context.is_hideout = is_hideout;
                if !same_zone
                    || confidence == Confidence::High
                    || self.snapshot.zone_confidence == Confidence::Unknown
                {
                    self.snapshot.zone_confidence = confidence;
                }
                // A scene and the matching system entry may describe the same transition.
                if same_zone {
                    ContextUpdate::Updated
                } else {
                    ContextUpdate::ZoneChanged
                }
            }
            ContextFact::UnclassifiedScene => {
                context.zone = Fact::Unknown;
                context.is_town = Fact::Unknown;
                context.is_hideout = Fact::Unknown;
                self.snapshot.zone_confidence = Confidence::Unknown;
                ContextUpdate::Updated
            }
            ContextFact::Death => {
                self.snapshot.last_death = Fact::Known(observed_at);
                ContextUpdate::Death
            }
        };
        self.snapshot.updated_at = Some(observed_at);
        update
    }
}
