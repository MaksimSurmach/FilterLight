use fl_domain::time::MonoTime;
use std::{collections::BTreeSet, time::Duration};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Probe {
    #[default]
    Pending,
    Failed,
    Detected,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct EnvironmentFacts {
    pub windows_supported: bool,
    pub cloud_library: bool,
    pub driver_running: bool,
    pub driver_disabled: bool,
    pub ntfs: bool,
    pub cloud_volume_unsupported: bool,
    pub outside_sync_roots: bool,
    pub sound_access: bool,
    pub game_access: bool,
    pub cloud: Probe,
    pub oplock: Probe,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DetectorDecision {
    ProbeCloud,
    ProbeOplock,
    Cloud,
    Oplock {
        reason: &'static str,
        remedy: &'static str,
    },
    Unavailable,
}

impl DetectorDecision {
    /// Replace the previous per-game condition only on a terminal decision.
    pub fn problem(self) -> Option<&'static str> {
        match self {
            Self::Oplock { .. } => Some("source.fallback_oplock"),
            Self::Unavailable => Some("source.no_detector"),
            _ => None,
        }
    }
}

/// Apply a configured detector constraint before evaluating the platform evidence.
/// A deliberately selected oplock is not an automatic fallback.
pub fn configured_detector(
    mode: &fl_contracts::generated::FilterSoundMode,
    mut facts: EnvironmentFacts,
) -> (DetectorDecision, Option<&'static str>) {
    use fl_contracts::generated::FilterSoundMode;
    match mode {
        FilterSoundMode::Off => return (DetectorDecision::Unavailable, None),
        FilterSoundMode::Oplock => facts.cloud = Probe::Failed,
        FilterSoundMode::Cloudfiles => facts.oplock = Probe::Failed,
        FilterSoundMode::Auto => {}
    }
    let choice = select_detector(&facts);
    let problem = match (mode, choice) {
        (FilterSoundMode::Oplock, DetectorDecision::Oplock { .. }) => None,
        _ => choice.problem(),
    };
    (choice, problem)
}

pub fn select_detector(f: &EnvironmentFacts) -> DetectorDecision {
    use DetectorDecision::*;
    if !f.sound_access {
        return Unavailable;
    }
    // A read-only game folder prevents publication, not observation of an existing filter.
    let (reason, remedy) = if !f.ntfs || f.cloud_volume_unsupported {
        ("unsupported_volume", "choose_folder")
    } else if !f.windows_supported || !f.cloud_library || !f.driver_running || f.driver_disabled {
        ("service_unavailable", "recheck")
    } else if !f.outside_sync_roots {
        ("root_unavailable", "choose_folder")
    } else {
        match f.cloud {
            Probe::Pending => return ProbeCloud,
            Probe::Detected => return Cloud,
            Probe::Failed => ("probe_failed", "recheck"),
        }
    };
    match f.oplock {
        Probe::Pending => ProbeOplock,
        Probe::Detected => Oplock { reason, remedy },
        Probe::Failed => Unavailable,
    }
}

#[derive(Clone, Copy)]
pub enum Origin {
    SelfTest,
    Cloud,
    Oplock {
        access: Option<u32>,
        share: Option<u16>,
    },
}

pub struct OpenFact<T> {
    pub file: String,
    pub origin: Origin,
    pub payload: T,
}

/// One instance per game and source generation. Replacing it drops stale pending events.
pub struct ProbeClassifier<T> {
    files: BTreeSet<String>,
    seen: BTreeSet<String>,
    pending: Vec<T>,
    deadline: Option<MonoTime>,
}

impl<T> ProbeClassifier<T> {
    pub fn new(files: impl IntoIterator<Item = String>) -> Self {
        Self {
            files: files.into_iter().collect(),
            seen: BTreeSet::new(),
            pending: vec![],
            deadline: None,
        }
    }

    pub fn deadline(&self) -> Option<MonoTime> {
        self.deadline
    }

    pub fn advance(&mut self, now: MonoTime) -> Vec<T> {
        if self.deadline.is_some_and(|d| now >= d) {
            self.deadline = None;
            self.seen.clear();
            return std::mem::take(&mut self.pending);
        }
        vec![]
    }

    pub fn classify_open(&mut self, now: MonoTime, fact: OpenFact<T>) -> Vec<T> {
        let mut ready = self.advance(now);
        if !self.files.contains(&fact.file) || fact.file.eq_ignore_ascii_case("_probe.wav") {
            return ready;
        }
        match fact.origin {
            Origin::SelfTest => {}
            Origin::Cloud => ready.push(fact.payload),
            Origin::Oplock {
                access: None,
                share: None,
            } if self.files.len() < 2 => ready.push(fact.payload),
            Origin::Oplock {
                access: None,
                share: None,
            } => {
                // Buffer at most one candidate per file. Repeats break the scan pattern.
                if self.seen.contains(&fact.file) {
                    ready.append(&mut self.pending);
                    self.seen.clear();
                    self.deadline = None;
                }
                self.deadline
                    .get_or_insert(now.after(Duration::from_millis(50)));
                self.pending.push(fact.payload);
                self.seen.insert(fact.file);
                if self.seen == self.files {
                    self.pending.clear();
                    self.seen.clear();
                    self.deadline = None;
                }
            }
            Origin::Oplock { access, .. } => {
                // Metadata-only access cannot read audio. No game-specific share
                // signature has yet been confirmed by the C11 owner exercise.
                const DATA_READ: u32 = 0x0001 | 0x8000_0000 | 0x1000_0000;
                if access.is_none_or(|a| a & DATA_READ != 0) {
                    ready.push(fact.payload);
                }
            }
        }
        ready
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod configured_tests {
    use super::*;
    use fl_contracts::generated::FilterSoundMode;

    #[test]
    fn only_automatic_oplock_is_a_fallback() {
        let facts = EnvironmentFacts {
            sound_access: true,
            oplock: Probe::Detected,
            ..Default::default()
        };
        let (auto, issue) = configured_detector(&FilterSoundMode::Auto, facts);
        assert!(matches!(auto, DetectorDecision::Oplock { .. }));
        assert_eq!(issue, Some("source.fallback_oplock"));
        assert_eq!(
            configured_detector(&FilterSoundMode::Oplock, facts),
            (auto, None)
        );
        assert_eq!(
            configured_detector(&FilterSoundMode::Off, facts),
            (DetectorDecision::Unavailable, None)
        );
        assert_eq!(
            configured_detector(&FilterSoundMode::Cloudfiles, facts),
            (DetectorDecision::Unavailable, Some("source.no_detector"))
        );
    }
}
