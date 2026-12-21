use super::compile::{CompileError, milliseconds};
use super::{Event, SessionSnapshot};
use fl_contracts::generated as wire;
use fl_domain::ids::{EventName, Game, PipelineId, StageId};
use fl_domain::pipeline::{DropReason, Fact, RunCtx, Stage, StageDecision, StageFault, StageState};
use std::time::Duration;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum EventKind {
    Drop,
    Death,
    ZoneChanged,
    GameStarted,
    GameExited,
}

impl From<&wire::EventType> for EventKind {
    fn from(value: &wire::EventType) -> Self {
        match value {
            wire::EventType::Drop => Self::Drop,
            wire::EventType::Death => Self::Death,
            wire::EventType::ZoneChanged => Self::ZoneChanged,
            wire::EventType::GameStarted => Self::GameStarted,
            wire::EventType::GameExited => Self::GameExited,
        }
    }
}

pub(super) fn game(value: &wire::Game) -> Game {
    match value {
        wire::Game::Poe1 => Game::Poe1,
        wire::Game::Poe2 => Game::Poe2,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Edge {
    Leading,
    Trailing,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum StageKind {
    RequireSession,
    Coalesce {
        window: Duration,
        edge: Edge,
        by_name: bool,
    },
    Condition {
        condition: Condition,
        pass_unknown: bool,
    },
    Throttle {
        window: Duration,
        scope: Scope,
        by_name: bool,
        pass_unknown: bool,
        shared: Option<String>,
        owner: Option<(PipelineId, StageId)>,
    },
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum Scope {
    Interval,
    Zone,
    Session,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct CompiledStage {
    pub id: StageId,
    pub kind: StageKind,
}

pub(super) fn compile_stage(stage: &wire::PipelineStage) -> Result<CompiledStage, CompileError> {
    let bad = CompileError::InvalidStage;
    let kind = match stage.pipeline_stage_use {
        wire::Use::RequireGameSession => StageKind::RequireSession,
        wire::Use::Coalesce => {
            let window = match stage.window_ms {
                Some(0) => Duration::ZERO,
                Some(ms) => milliseconds(Some(ms), 0, 10, 10_000).ok_or(bad)?,
                None => return Err(bad),
            };
            let edge = match stage.edge {
                Some(wire::Edge::Leading) => Edge::Leading,
                Some(wire::Edge::Trailing) => Edge::Trailing,
                None => return Err(bad),
            };
            StageKind::Coalesce {
                window,
                edge,
                by_name: stage.group_by.is_some(),
            }
        }
        wire::Use::Condition => StageKind::Condition {
            condition: Condition::compile(
                stage.pipeline_stage_if.as_ref().as_ref().ok_or(bad)?,
                1,
            )?,
            pass_unknown: matches!(stage.unknown_context, Some(wire::UnknownContext::Pass)),
        },
        wire::Use::Throttle => {
            let duration = milliseconds(stage.throttle_ms, 0, 0, 86_400_000)
                .filter(|_| stage.throttle_ms.is_some())
                .ok_or(bad)?;
            let scope = match stage.cooldown_scope {
                Some(wire::CooldownScope::Session) => Scope::Session,
                Some(wire::CooldownScope::Zone) => Scope::Zone,
                _ => Scope::Interval,
            };
            StageKind::Throttle {
                window: if scope == Scope::Interval {
                    duration
                } else {
                    Duration::MAX
                },
                scope,
                by_name: stage.group_by.is_some(),
                pass_unknown: matches!(stage.unknown_context, Some(wire::UnknownContext::Pass)),
                shared: stage.shared_cooldown.clone(),
                owner: None,
            }
        }
    };
    Ok(CompiledStage {
        id: StageId(stage.stage_id.clone()),
        kind,
    })
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum CountOp {
    Gte,
    Gt,
    Eq,
    Lt,
    Lte,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CountCheck {
    pub actual: u32,
    pub op: &'static str,
    pub value: u32,
    pub matched: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Condition {
    Count(CountOp, u32),
    All(Vec<Condition>),
    Any(Vec<Condition>),
    Not(Box<Condition>),
    Town(bool),
    Hideout(bool),
    Zone(String),
    Game(Game),
    Name(EventName),
    Type(EventKind),
    Test(bool),
}

impl Condition {
    fn compile(condition: &wire::PipelineCondition, depth: usize) -> Result<Self, CompileError> {
        let bad = CompileError::InvalidCondition;
        if depth > 8 {
            return Err(bad);
        }
        let fields = [
            condition.all.is_some(),
            condition.any.is_some(),
            condition.not.is_some(),
            condition.context_is_town.is_some(),
            condition.context_is_hideout.is_some(),
            condition.context_zone.is_some(),
            condition.event_game.is_some(),
            condition.event_name.is_some(),
            condition.event_type.is_some(),
            condition.event_test.is_some(),
            condition.event_count.is_some(),
        ];
        if fields.into_iter().filter(|present| *present).count() != 1 {
            return Err(bad);
        }
        let group = |conditions: &[wire::PipelineCondition]| {
            if conditions.is_empty() {
                return Err(bad);
            }
            conditions
                .iter()
                .map(|child| Self::compile(child, depth + 1))
                .collect()
        };
        if let Some(children) = &condition.all {
            return group(children).map(Self::All);
        }
        if let Some(children) = &condition.any {
            return group(children).map(Self::Any);
        }
        if let Some(child) = condition.not.as_ref() {
            return Ok(Self::Not(Box::new(Self::compile(child, depth + 1)?)));
        }
        if let Some(value) = condition.context_is_town {
            return Ok(Self::Town(value));
        }
        if let Some(value) = condition.context_is_hideout {
            return Ok(Self::Hideout(value));
        }
        if let Some(value) = &condition.context_zone {
            return Ok(Self::Zone(value.clone()));
        }
        if let Some(value) = &condition.event_game {
            return Ok(Self::Game(game(value)));
        }
        if let Some(value) = &condition.event_name {
            return Ok(Self::Name(EventName(value.clone())));
        }
        if let Some(value) = &condition.event_type {
            return Ok(Self::Type(value.into()));
        }
        if let Some(count) = &condition.event_count {
            let op = match count.op {
                wire::CountOperator::Gte => CountOp::Gte,
                wire::CountOperator::Gt => CountOp::Gt,
                wire::CountOperator::Eq => CountOp::Eq,
                wire::CountOperator::Lt => CountOp::Lt,
                wire::CountOperator::Lte => CountOp::Lte,
            };
            let value = u32::try_from(count.value)
                .ok()
                .filter(|v| *v > 0)
                .ok_or(bad)?;
            return Ok(Self::Count(op, value));
        }
        condition.event_test.map(Self::Test).ok_or(bad)
    }

    fn evaluate(&self, event: &Event, run: &RunCtx, checks: &mut Vec<CountCheck>) -> Fact<bool> {
        match self {
            Self::Count(op, value) => {
                let actual = run.count;
                let value = *value;
                let (op, matched) = match op {
                    CountOp::Gte => ("gte", actual >= value),
                    CountOp::Gt => ("gt", actual > value),
                    CountOp::Eq => ("eq", actual == value),
                    CountOp::Lt => ("lt", actual < value),
                    CountOp::Lte => ("lte", actual <= value),
                };
                if checks.len() < 8 {
                    checks.push(CountCheck {
                        actual,
                        op,
                        value,
                        matched,
                    })
                }
                Fact::Known(matched)
            }
            Self::All(children) => fold(children, false, event, run, checks),
            Self::Any(children) => fold(children, true, event, run, checks),
            Self::Not(child) => equal(fact_ref(&child.evaluate(event, run, checks)), &false),
            Self::Town(value) => equal(fact_ref(&run.context.is_town), value),
            Self::Hideout(value) => equal(fact_ref(&run.context.is_hideout), value),
            Self::Zone(value) => equal(fact_ref(&run.context.zone), value),
            Self::Game(value) => Fact::Known(run.game == *value),
            Self::Name(value) => Fact::Known(run.name.as_ref() == Some(value)),
            Self::Type(value) => Fact::Known(event.kind == *value),
            Self::Test(value) => Fact::Known(event.test == *value),
        }
    }
}

fn fact_ref<T>(fact: &Fact<T>) -> Fact<&T> {
    match fact {
        Fact::Known(value) => Fact::Known(value),
        Fact::Unknown => Fact::Unknown,
    }
}

fn equal<T: PartialEq>(actual: Fact<&T>, expected: &T) -> Fact<bool> {
    match actual {
        Fact::Known(value) => Fact::Known(value == expected),
        Fact::Unknown => Fact::Unknown,
    }
}

fn fold(
    children: &[Condition],
    decisive: bool,
    event: &Event,
    run: &RunCtx,
    checks: &mut Vec<CountCheck>,
) -> Fact<bool> {
    let mut unknown = false;
    for child in children {
        match child.evaluate(event, run, checks) {
            Fact::Known(value) if value == decisive => return Fact::Known(decisive),
            Fact::Unknown => unknown = true,
            Fact::Known(_) => {}
        }
    }
    if unknown {
        Fact::Unknown
    } else {
        Fact::Known(!decisive)
    }
}

/// Supplies the additional frozen event facts to the existing Stage port.
pub(super) struct StageInvocation<'a> {
    pub stage: &'a CompiledStage,
    pub event: &'a Event,
    pub session: &'a SessionSnapshot,
    pub stale_zone: bool,
}

impl Stage for StageInvocation<'_> {
    fn id(&self) -> &StageId {
        &self.stage.id
    }

    fn process(
        &self,
        run: &mut RunCtx,
        state: &mut StageState,
    ) -> Result<StageDecision, StageFault> {
        self.process_traced(run, state, &mut Vec::new())
    }
}

impl StageInvocation<'_> {
    pub(super) fn process_traced(
        &self,
        run: &mut RunCtx,
        state: &mut StageState,
        checks: &mut Vec<CountCheck>,
    ) -> Result<StageDecision, StageFault> {
        match &self.stage.kind {
            StageKind::RequireSession => Ok(
                if run.session.is_some()
                    || matches!(self.session, SessionSnapshot::TestEvent) && self.event.test
                {
                    StageDecision::Continue
                } else if matches!(self.session, SessionSnapshot::Ambiguous) {
                    StageDecision::Drop(DropReason::AmbiguousSession)
                } else {
                    StageDecision::Drop(DropReason::GameNotRunning)
                },
            ),
            StageKind::Condition {
                condition,
                pass_unknown,
            } => Ok(match condition.evaluate(self.event, run, checks) {
                Fact::Known(true) => StageDecision::Continue,
                Fact::Known(false) => StageDecision::Drop(DropReason::ConditionFalse),
                Fact::Unknown if *pass_unknown => StageDecision::Continue,
                Fact::Unknown => StageDecision::Drop(DropReason::UnknownContext),
            }),
            StageKind::Coalesce { window, edge, .. } if !window.is_zero() => match state {
                StageState::Empty => {
                    let until = run.now.after(*window);
                    *state = StageState::Window {
                        until,
                        count: run.count,
                    };
                    Ok(match edge {
                        Edge::Leading => StageDecision::Continue,
                        Edge::Trailing => StageDecision::Hold(until),
                    })
                }
                StageState::Window { until, count } if run.now < *until => {
                    *count = count.saturating_add(run.count);
                    Ok(StageDecision::Drop(DropReason::Coalesced))
                }
                _ => Err(StageFault::IncompatibleState),
            },
            StageKind::Throttle {
                scope: Scope::Zone,
                pass_unknown,
                ..
            } if self.stale_zone || matches!(run.context.zone, Fact::Unknown) => {
                Ok(if *pass_unknown {
                    StageDecision::Continue
                } else {
                    StageDecision::Drop(DropReason::UnknownContext)
                })
            }
            StageKind::Throttle { window, .. } if !window.is_zero() => match state {
                StageState::Empty => {
                    *state = StageState::Throttle {
                        // Exit events arrive after cancellation, so their lifetime is just the current dispatch.
                        until: if self.event.kind == EventKind::GameExited {
                            run.now.after(Duration::from_millis(1))
                        } else {
                            run.now.after(*window)
                        },
                    };
                    Ok(StageDecision::Continue)
                }
                StageState::Throttle { until } if run.now < *until => {
                    Ok(StageDecision::Drop(DropReason::Throttled))
                }
                _ => Err(StageFault::IncompatibleState),
            },
            StageKind::Coalesce { .. } | StageKind::Throttle { .. } => Ok(StageDecision::Continue),
        }
    }
}
