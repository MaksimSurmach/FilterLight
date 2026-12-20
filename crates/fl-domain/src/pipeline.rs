use crate::ids::{EventId, EventName, Game, PipelineId, RunId, SessionId, StageId};
use crate::time::MonoTime;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Fact<T> {
    Known(T),
    Unknown,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GameContext {
    pub zone: Fact<String>,
    pub is_town: Fact<bool>,
    pub is_hideout: Fact<bool>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RunCtx {
    pub run_id: RunId,
    pub event_id: EventId,
    pub game: Game,
    pub session: Option<SessionId>,
    pub pipeline: PipelineId,
    pub name: Option<EventName>,
    pub seq: u64,
    pub now: MonoTime,
    pub context: GameContext,
    pub count: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DropReason {
    GameNotRunning,
    AmbiguousSession,
    SessionEnded,
    ConditionFalse,
    UnknownContext,
    Coalesced,
    Throttled,
    TooOld,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StageDecision {
    Continue,
    Drop(DropReason),
    Hold(MonoTime),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum StageFault {
    #[error("stage state capacity reached")]
    Capacity,
    #[error("stage state does not match the compiled stage")]
    IncompatibleState,
}

/// The engine supplies a separate state slot per compiled stage and grouping key.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum StageState {
    #[default]
    Empty,
    Window {
        until: MonoTime,
        count: u32,
    },
    Throttle {
        until: MonoTime,
    },
}

pub trait Stage: Send + Sync {
    fn id(&self) -> &StageId;
    fn process(
        &self,
        run: &mut RunCtx,
        state: &mut StageState,
    ) -> Result<StageDecision, StageFault>;
}
