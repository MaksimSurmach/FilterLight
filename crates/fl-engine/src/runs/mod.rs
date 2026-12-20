use crate::intents::{IntentTerminal, TerminalState};
use fl_domain::ids::{IntentId, RunId};
use std::collections::{BTreeMap, btree_map::Entry};

const MAX_INTENTS: usize = 32;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RunOutcome {
    Ok,
    Partial,
    Failed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RunIntentError {
    Empty,
    Capacity,
    Duplicate,
}

/// Bounded accounting for a scheduled run. The caller retains the run trace.
pub struct RunIntents {
    id: RunId,
    intents: BTreeMap<IntentId, Option<TerminalState>>,
    remaining: usize,
    successful: usize,
}

impl RunIntents {
    pub fn new(
        id: RunId,
        expected: impl IntoIterator<Item = IntentId>,
    ) -> Result<Self, RunIntentError> {
        let mut intents = BTreeMap::new();
        for intent in expected {
            if intents.len() == MAX_INTENTS {
                return Err(RunIntentError::Capacity);
            }
            match intents.entry(intent) {
                Entry::Vacant(slot) => {
                    slot.insert(None);
                }
                Entry::Occupied(_) => return Err(RunIntentError::Duplicate),
            }
        }
        let remaining = intents.len();
        if remaining == 0 {
            return Err(RunIntentError::Empty);
        }
        Ok(Self {
            id,
            intents,
            remaining,
            successful: 0,
        })
    }

    /// Ignores unknown, duplicate, or unrelated completions.
    pub fn record(&mut self, terminal: IntentTerminal) -> bool {
        if terminal.run != self.id {
            return false;
        }
        let Some(slot @ None) = self.intents.get_mut(&terminal.intent) else {
            return false;
        };
        self.remaining -= 1;
        if matches!(terminal.state, TerminalState::Done(_)) {
            self.successful += 1;
        }
        *slot = Some(terminal.state);
        true
    }

    pub fn terminal(&self, intent: IntentId) -> Option<&TerminalState> {
        self.intents.get(&intent).and_then(Option::as_ref)
    }

    pub fn outcome(&self) -> Option<RunOutcome> {
        if self.remaining != 0 {
            return None;
        }
        Some(match self.successful {
            0 => RunOutcome::Failed,
            count if count == self.intents.len() => RunOutcome::Ok,
            _ => RunOutcome::Partial,
        })
    }
}

#[cfg(test)]
mod tests;
