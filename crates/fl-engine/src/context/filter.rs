use super::{ContextProblem, MAX_CONTEXT_INPUT_BYTES};
use fl_domain::ids::Game;
use fl_domain::pipeline::Fact;
use fl_domain::time::MonoTime;
use std::fmt;
use std::time::Duration;

const DEBOUNCE: Duration = Duration::from_millis(500);
const STARTUP_GRACE: Duration = Duration::from_secs(10);

/// The exact, verified local filename representation of the generated filter.
/// Keeping the name opaque avoids including user paths or names in diagnostics.
pub struct GeneratedFilterId(String);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidGeneratedFilterId;

impl fmt::Display for InvalidGeneratedFilterId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("invalid generated filter filename")
    }
}

impl std::error::Error for InvalidGeneratedFilterId {}

impl GeneratedFilterId {
    pub fn parse(filename: &str) -> Result<Self, InvalidGeneratedFilterId> {
        local_filename(filename).ok_or(InvalidGeneratedFilterId)?;
        Ok(Self(filename.to_owned()))
    }
}

/// The host supplies only the two approved INI values. Missing and unreadable
/// settings are represented by None; no file content is retained.
#[derive(Clone, Copy, Default)]
pub struct IniObservation<'a> {
    pub item_filter: Option<&'a str>,
    pub item_filter_loaded_successfully: Option<&'a str>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FilterSelection {
    Ours,
    Other,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FilterEvidence {
    pub selection: FilterSelection,
    pub loaded: FilterSelection,
    pub observed_our_sound: Fact<bool>,
}

impl Default for FilterEvidence {
    fn default() -> Self {
        Self {
            selection: FilterSelection::Unknown,
            loaded: FilterSelection::Unknown,
            observed_our_sound: Fact::Unknown,
        }
    }
}

/// One observation evaluated without lifecycle or timing decisions.
pub fn evaluate_filter(
    game: Game,
    observation: IniObservation<'_>,
    expected: &GeneratedFilterId,
) -> FilterEvidence {
    let settings = verified_settings(game, observation);
    FilterEvidence {
        selection: classify_setting(settings.selection, expected),
        loaded: classify_setting(settings.loaded, expected),
        ..FilterEvidence::default()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProblemTransition {
    Unchanged,
    Raised(ContextProblem),
    Resolved(ContextProblem),
    Replaced {
        resolved: ContextProblem,
        raised: ContextProblem,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FilterUpdate {
    pub evidence: FilterEvidence,
    pub problem: ProblemTransition,
}

/// An INI belongs to the game, not a process. The core sets the start time
/// for the relevant verified session and replaces this monitor on a new
/// session scope or generated filter.
pub struct FilterMonitor {
    game: Game,
    expected: GeneratedFilterId,
    started_at: MonoTime,
    last_read_at: Option<MonoTime>,
    candidate: Option<Candidate>,
    evidence: FilterEvidence,
    active_issue: Option<ContextProblem>,
}

struct Candidate {
    selection: String,
    loaded: Option<String>,
    since: MonoTime,
}

impl FilterMonitor {
    pub fn new(game: Game, expected: GeneratedFilterId, started_at: MonoTime) -> Self {
        Self {
            game,
            expected,
            started_at,
            last_read_at: None,
            candidate: None,
            evidence: FilterEvidence::default(),
            active_issue: None,
        }
    }

    pub fn evidence(&self) -> FilterEvidence {
        self.evidence
    }

    /// Called only after the detector independently verifies a game open.
    pub fn record_verified_sound_open(&mut self) {
        self.evidence.observed_our_sound = Fact::Known(true);
    }

    pub fn observe(&mut self, observation: IniObservation<'_>, now: MonoTime) -> FilterUpdate {
        if now < self.started_at || self.last_read_at.is_some_and(|last| now < last) {
            return self.update(ProblemTransition::Unchanged);
        }
        self.last_read_at = Some(now);

        let settings = verified_settings(self.game, observation);
        let Some(selection) = settings.selection else {
            self.candidate = None;
            self.clear_saved_evidence();
            // An indeterminate read is neither new failure evidence nor recovery.
            return self.update(ProblemTransition::Unchanged);
        };

        let candidate = match &self.candidate {
            Some(candidate)
                if candidate.selection == selection
                    && candidate.loaded.as_deref() == settings.loaded =>
            {
                candidate
            }
            _ => {
                self.candidate = Some(Candidate {
                    selection: selection.to_owned(),
                    loaded: settings.loaded.map(str::to_owned),
                    since: now,
                });
                self.clear_saved_evidence();
                return self.update(ProblemTransition::Unchanged);
            }
        };
        if now.0.saturating_sub(candidate.since.0) < DEBOUNCE {
            return self.update(ProblemTransition::Unchanged);
        }

        self.evidence.selection = classify_setting(settings.selection, &self.expected);
        self.evidence.loaded = classify_setting(settings.loaded, &self.expected);
        let transition = match (self.evidence.selection, self.evidence.loaded) {
            (FilterSelection::Ours, FilterSelection::Ours) => self.set_issue(None),
            (FilterSelection::Other, _) if self.past_grace(now) => {
                self.set_issue(Some(ContextProblem::FilterNotSelected))
            }
            (FilterSelection::Ours, FilterSelection::Other) if self.past_grace(now) => {
                self.set_issue(Some(ContextProblem::FilterLoadFailed))
            }
            (FilterSelection::Ours, FilterSelection::Unknown)
                if self.active_issue == Some(ContextProblem::FilterNotSelected) =>
            {
                self.set_issue(None)
            }
            _ => ProblemTransition::Unchanged,
        };
        self.update(transition)
    }

    fn past_grace(&self, now: MonoTime) -> bool {
        now.0.saturating_sub(self.started_at.0) >= STARTUP_GRACE
    }

    fn clear_saved_evidence(&mut self) {
        self.evidence.selection = FilterSelection::Unknown;
        self.evidence.loaded = FilterSelection::Unknown;
    }

    fn set_issue(&mut self, current: Option<ContextProblem>) -> ProblemTransition {
        let previous = std::mem::replace(&mut self.active_issue, current);
        match (previous, current) {
            (None, Some(problem)) => ProblemTransition::Raised(problem),
            (Some(problem), None) => ProblemTransition::Resolved(problem),
            (Some(resolved), Some(raised)) if resolved != raised => {
                ProblemTransition::Replaced { resolved, raised }
            }
            _ => ProblemTransition::Unchanged,
        }
    }

    fn update(&self, problem: ProblemTransition) -> FilterUpdate {
        FilterUpdate {
            evidence: self.evidence,
            problem,
        }
    }
}

struct Settings<'a> {
    selection: Option<&'a str>,
    loaded: Option<&'a str>,
}

fn verified_settings(game: Game, observation: IniObservation<'_>) -> Settings<'_> {
    Settings {
        selection: observation.item_filter.and_then(local_filename),
        loaded: match game {
            Game::Poe1 => observation
                .item_filter_loaded_successfully
                .and_then(local_filename),
            // PoE2 also echoes invalid selections into the success key before login.
            Game::Poe2 => None,
        },
    }
}

fn classify_setting(filename: Option<&str>, expected: &GeneratedFilterId) -> FilterSelection {
    match filename {
        Some(name) if name == expected.0 => FilterSelection::Ours,
        // A case-only difference does not establish a different file.
        Some(name) if name.eq_ignore_ascii_case(&expected.0) => FilterSelection::Unknown,
        Some(_) => FilterSelection::Other,
        None => FilterSelection::Unknown,
    }
}

fn local_filename(value: &str) -> Option<&str> {
    if value.len() > MAX_CONTEXT_INPUT_BYTES {
        return None;
    }
    let stem = value.strip_suffix(".filter")?;
    (!stem.is_empty()
        && stem.trim() == stem
        && !stem.ends_with('.')
        && !value.chars().any(|ch| {
            ch.is_control() || matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        }))
    .then_some(value)
}
