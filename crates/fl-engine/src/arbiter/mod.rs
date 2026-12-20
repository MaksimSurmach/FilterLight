use crate::intents::{
    CancelReason, ExpiryReason, IntentTerminal, ScheduledIntent, SkipReason, TerminalState,
};
use fl_domain::action::{
    Delivery, ExecutionCompletion, ExecutionKind, ExecutionOutcome, Intent, PluginFault,
    RestoreRequest, TargetHandle,
};
use fl_domain::diagnostics::{CORE_INVARIANT_FAILED, ProblemCode, Severity};
use fl_domain::ids::{ExecutionId, Generation, IdSource, OperationId, ResourceKey, SessionId};
use fl_domain::time::MonoTime;
use std::collections::BTreeMap;
use std::num::NonZeroU8;
use std::time::Duration;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TargetStatus {
    Available,
    /// One recovery action can start immediately. It never waits in a queue.
    Trial,
    Unavailable,
    Replaced,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ResourceLimits {
    max_queue: u8,
    instant_parallelism: NonZeroU8,
}

impl ResourceLimits {
    pub fn new(max_queue: u8, instant_parallelism: NonZeroU8) -> Option<Self> {
        (max_queue <= 64 && instant_parallelism.get() <= 8).then_some(Self {
            max_queue,
            instant_parallelism,
        })
    }
}

impl Default for ResourceLimits {
    fn default() -> Self {
        Self {
            max_queue: 4,
            instant_parallelism: NonZeroU8::MIN,
        }
    }
}

/// The core owns target generations and readiness. Capabilities can also be
/// rechecked by the caller when a queued action reaches the front.
pub trait SchedulingContext: IdSource {
    fn target_status(&self, target: &TargetHandle) -> TargetStatus;

    fn action_started(&mut self, _intent: &Intent, _execution: ExecutionId) {}

    fn capability_available(&self, _intent: &Intent) -> bool {
        true
    }

    fn limits(&self, _resource: &ResourceKey) -> ResourceLimits {
        ResourceLimits::default()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ExecutionKey {
    pub id: ExecutionId,
    pub generation: Generation,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RestoreKey {
    pub id: OperationId,
    pub generation: Generation,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExecutorWork {
    Action(ExecutionKey),
    Restore(RestoreKey),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
/// The runtime captures state before applying the first effect and retains it
/// for reuse until the matching restore. A capture that never happened leaves
/// no state to restore.
pub enum SnapshotUse {
    None,
    Capture(ExecutionKey),
    Reuse(ExecutionKey),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ArbiterProblem {
    CancelTimeout,
    RestoreFailed,
    IdExhausted,
}

impl ArbiterProblem {
    pub fn diagnostic(self) -> (ProblemCode, Severity) {
        match self {
            Self::CancelTimeout => (ProblemCode("target.cancel_timeout"), Severity::Error),
            Self::RestoreFailed => (ProblemCode("target.restore_failed"), Severity::Error),
            Self::IdExhausted => CORE_INVARIANT_FAILED,
        }
    }
}

pub enum ExecutionEffect {
    Start {
        execution: ExecutionKey,
        intent: Intent,
        deadline: MonoTime,
        snapshot: SnapshotUse,
    },
    Cancel {
        resource: ResourceKey,
        execution: ExecutionKey,
        deadline: MonoTime,
    },
    Restore {
        restore: RestoreKey,
        snapshot: ExecutionKey,
        request: RestoreRequest,
    },
    Terminal(IntentTerminal),
    Report {
        resource: ResourceKey,
        problem: ArbiterProblem,
    },
    Resolve {
        resource: ResourceKey,
        problem: ArbiterProblem,
    },
    /// The runtime must confirm that the old physical executor has stopped.
    Quarantine {
        resource: ResourceKey,
        operation: ExecutorWork,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum StopReason {
    Preempt,
    SessionEnded,
    Timeout,
}

#[derive(Clone, Copy)]
enum ActionPhase {
    Running(MonoTime),
    Cancelling {
        reason: StopReason,
        deadline: MonoTime,
    },
    Retained,
}

struct ActiveExecution {
    key: ExecutionKey,
    work: ScheduledIntent,
    phase: ActionPhase,
}

struct EffectChain {
    snapshot: ExecutionKey,
    owner: TargetHandle,
    timeout: Duration,
}

struct ActiveRestore {
    key: RestoreKey,
    deadline: MonoTime,
    retained: bool,
}

enum ResourceState {
    Idle,
    Running(Vec<ActiveExecution>),
    Restoring(ActiveRestore),
}

struct Quarantine {
    operation: ExecutorWork,
    problem: ArbiterProblem,
}

struct Resource {
    state: ResourceState,
    waiting: Vec<ScheduledIntent>,
    chain: Option<EffectChain>,
    quarantine: Option<Quarantine>,
}

impl Default for Resource {
    fn default() -> Self {
        Self {
            state: ResourceState::Idle,
            waiting: Vec::new(),
            chain: None,
            quarantine: None,
        }
    }
}

/// Resource keys come from validated target bindings. Empty resources are
/// pruned when they no longer own work or an unresolved arbiter problem.
#[derive(Default)]
pub struct ArbiterState {
    resources: BTreeMap<ResourceKey, Resource>,
}

impl ArbiterState {
    pub fn submit(
        &mut self,
        work: ScheduledIntent,
        now: MonoTime,
        context: &mut impl SchedulingContext,
    ) -> Vec<ExecutionEffect> {
        let key = work.intent.resource.clone();
        let mut effects = Vec::new();
        if let Some(state) = self.resources.get_mut(&key) {
            state.maintain(&key, now, context, &mut effects);
        }
        let immediate = if now > work.received_at.after(work.accept_max_age) {
            Some(TerminalState::Expired(ExpiryReason::AdmissionAge))
        } else if self
            .resources
            .get(&key)
            .is_some_and(|state| state.quarantine.is_some())
        {
            Some(TerminalState::Skipped(SkipReason::ResourceQuarantined))
        } else if context.target_status(&work.intent.target) == TargetStatus::Trial
            && self
                .resources
                .get(&key)
                .is_some_and(|resource| !resource.trial_can_start())
        {
            Some(TerminalState::Skipped(SkipReason::TargetUnavailable))
        } else {
            waiting_outcome(&work, now, context)
        };

        if let Some(outcome) = immediate {
            terminal(&mut effects, &work, outcome);
        } else {
            self.resources
                .entry(key.clone())
                .or_default()
                .waiting
                .push(work);
        }
        self.drive(&key, now, context, &mut effects);
        effects
    }

    /// Match both execution identity and the generation that owned the action.
    pub fn complete(
        &mut self,
        key: &ResourceKey,
        completion: ExecutionCompletion,
        now: MonoTime,
        context: &mut impl SchedulingContext,
    ) -> Vec<ExecutionEffect> {
        let mut effects = Vec::new();
        if let Some(state) = self.resources.get_mut(key)
            && state.complete(key, completion, now, &mut effects)
        {
            state.maintain(key, now, context, &mut effects);
            self.drive(key, now, context, &mut effects);
        }
        effects
    }

    pub fn complete_restore(
        &mut self,
        key: &ResourceKey,
        restore: RestoreKey,
        outcome: Result<(), PluginFault>,
        now: MonoTime,
        context: &mut impl SchedulingContext,
    ) -> Vec<ExecutionEffect> {
        let mut effects = Vec::new();
        if let Some(state) = self.resources.get_mut(key)
            && matches!(&state.state, ResourceState::Restoring(active) if active.key == restore)
        {
            state.check_restore_deadline(key, now, &mut effects);
            if let ResourceState::Restoring(active) =
                std::mem::replace(&mut state.state, ResourceState::Idle)
                && !active.retained
            {
                report_restore(key, outcome.is_ok(), &mut effects);
            }
            state.maintain(key, now, context, &mut effects);
            self.drive(key, now, context, &mut effects);
        }
        effects
    }

    /// Advance timers and remove work invalidated by target health or generation.
    pub fn tick(
        &mut self,
        now: MonoTime,
        context: &mut impl SchedulingContext,
    ) -> Vec<ExecutionEffect> {
        let mut effects = Vec::new();
        self.resources.retain(|key, state| {
            state.maintain(key, now, context, &mut effects);
            state.drive(key, now, context, &mut effects);
            state.retained()
        });
        effects
    }

    /// Sleep does not renew the time budget of work already queued.
    pub fn discard_expired_after_sleep(&mut self, now: MonoTime) -> Vec<ExecutionEffect> {
        let mut effects = Vec::new();
        for resource in self.resources.values_mut() {
            resource.waiting.retain(|work| {
                let reason = if now >= work.intent.start_deadline {
                    ExpiryReason::StartDeadline
                } else if now > work.received_at.after(work.accept_max_age) {
                    ExpiryReason::AdmissionAge
                } else {
                    return true;
                };
                terminal(&mut effects, work, TerminalState::Expired(reason));
                false
            });
        }
        effects
    }

    /// Pause stops waiting work and lets already dispatched work settle normally.
    pub fn cancel_waiting_on_pause(&mut self) -> Vec<ExecutionEffect> {
        let mut effects = Vec::new();
        for resource in self.resources.values_mut() {
            for work in resource.waiting.drain(..) {
                terminal(
                    &mut effects,
                    &work,
                    TerminalState::Cancelled {
                        reason: CancelReason::Paused,
                        delivery: Delivery::NotSent,
                    },
                );
            }
        }
        effects
    }

    pub fn cancel_session(
        &mut self,
        session: &SessionId,
        now: MonoTime,
        context: &mut impl SchedulingContext,
    ) -> Vec<ExecutionEffect> {
        let mut effects = Vec::new();
        self.resources.retain(|key, state| {
            state.cancel_session(key, session, now, &mut effects);
            state.maintain(key, now, context, &mut effects);
            state.drive(key, now, context, &mut effects);
            state.retained()
        });
        effects
    }

    /// Call after the runtime proves the quarantined physical executor stopped.
    /// A late result or a successful health probe alone cannot release it.
    pub fn executor_stopped(
        &mut self,
        key: &ResourceKey,
        operation: ExecutorWork,
    ) -> Vec<ExecutionEffect> {
        let mut effects = Vec::new();
        let Some(state) = self.resources.get_mut(key) else {
            return effects;
        };
        if state
            .quarantine
            .as_ref()
            .is_none_or(|fault| fault.operation != operation)
        {
            return effects;
        }
        if let Some(fault) = state.quarantine.take() {
            if let ResourceState::Running(actions) =
                std::mem::replace(&mut state.state, ResourceState::Idle)
            {
                for action in actions {
                    if !matches!(action.phase, ActionPhase::Retained) {
                        terminal(
                            &mut effects,
                            &action.work,
                            TerminalState::Cancelled {
                                reason: CancelReason::ExecutorStopped,
                                delivery: Delivery::Unknown,
                            },
                        );
                    }
                }
            }
            if state.chain.take().is_some() {
                report_restore(key, false, &mut effects);
            }
            if fault.problem == ArbiterProblem::CancelTimeout {
                effects.push(ExecutionEffect::Resolve {
                    resource: key.clone(),
                    problem: fault.problem,
                });
            }
        }
        if !state.retained() {
            self.resources.remove(key);
        }
        effects
    }

    /// Earliest outstanding deadline on the actor's monotonic clock.
    pub fn next_deadline(&self) -> Option<MonoTime> {
        self.resources
            .values()
            .filter_map(Resource::next_deadline)
            .min()
    }

    pub fn waiting_count(&self, key: &ResourceKey) -> usize {
        self.resources
            .get(key)
            .map_or(0, |state| state.waiting.len())
    }

    fn drive(
        &mut self,
        key: &ResourceKey,
        now: MonoTime,
        context: &mut impl SchedulingContext,
        effects: &mut Vec<ExecutionEffect>,
    ) {
        if let Some(state) = self.resources.get_mut(key) {
            state.drive(key, now, context, effects);
            if !state.retained() {
                self.resources.remove(key);
            }
        }
    }
}

fn terminal(effects: &mut Vec<ExecutionEffect>, work: &ScheduledIntent, outcome: TerminalState) {
    effects.push(ExecutionEffect::Terminal(work.terminate(outcome)));
}

fn waiting_outcome(
    work: &ScheduledIntent,
    now: MonoTime,
    context: &impl SchedulingContext,
) -> Option<TerminalState> {
    match context.target_status(&work.intent.target) {
        TargetStatus::Unavailable => {
            return Some(TerminalState::Skipped(SkipReason::TargetUnavailable));
        }
        TargetStatus::Replaced => return Some(TerminalState::Skipped(SkipReason::TargetReplaced)),
        TargetStatus::Available | TargetStatus::Trial => {}
    }
    if now >= work.intent.start_deadline {
        return Some(TerminalState::Expired(ExpiryReason::StartDeadline));
    }
    if !context.capability_available(&work.intent) {
        return Some(TerminalState::Skipped(SkipReason::CapabilityChanged));
    }
    None
}

impl Resource {
    fn retained(&self) -> bool {
        !matches!(self.state, ResourceState::Idle)
            || !self.waiting.is_empty()
            || self.chain.is_some()
            || self.quarantine.is_some()
    }

    fn next_deadline(&self) -> Option<MonoTime> {
        let active = match &self.state {
            ResourceState::Idle => None,
            ResourceState::Running(actions) => actions
                .iter()
                .filter_map(|action| match action.phase {
                    ActionPhase::Running(deadline) | ActionPhase::Cancelling { deadline, .. } => {
                        Some(deadline)
                    }
                    ActionPhase::Retained => None,
                })
                .min(),
            ResourceState::Restoring(restore) => (!restore.retained).then_some(restore.deadline),
        };
        active
            .into_iter()
            .chain(self.waiting.iter().map(|work| work.intent.start_deadline))
            .min()
    }

    fn maintain(
        &mut self,
        key: &ResourceKey,
        now: MonoTime,
        context: &impl SchedulingContext,
        effects: &mut Vec<ExecutionEffect>,
    ) {
        self.waiting.retain(|work| {
            if let Some(outcome) = waiting_outcome(work, now, context) {
                terminal(effects, work, outcome);
                false
            } else {
                true
            }
        });
        self.check_restore_deadline(key, now, effects);
        let mut expired_cancel = None;
        if let ResourceState::Running(actions) = &mut self.state {
            for action in actions {
                match action.phase {
                    ActionPhase::Running(deadline) if now >= deadline => {
                        action.request_cancel(key, StopReason::Timeout, now, effects);
                    }
                    ActionPhase::Cancelling { deadline, .. } if now >= deadline => {
                        terminal(
                            effects,
                            &action.work,
                            TerminalState::CancellationTimedOut(Delivery::Unknown),
                        );
                        action.phase = ActionPhase::Retained;
                        expired_cancel.get_or_insert(action.key);
                    }
                    _ => {}
                }
            }
        }
        if let Some(execution) = expired_cancel {
            self.quarantine(
                key,
                ExecutorWork::Action(execution),
                ArbiterProblem::CancelTimeout,
                effects,
            );
        }
    }

    fn quarantine(
        &mut self,
        key: &ResourceKey,
        operation: ExecutorWork,
        problem: ArbiterProblem,
        effects: &mut Vec<ExecutionEffect>,
    ) {
        if self.quarantine.is_some() {
            return;
        }
        self.quarantine = Some(Quarantine { operation, problem });
        if problem == ArbiterProblem::RestoreFailed {
            report_restore(key, false, effects);
        } else {
            effects.push(ExecutionEffect::Report {
                resource: key.clone(),
                problem,
            });
        }
        effects.push(ExecutionEffect::Quarantine {
            resource: key.clone(),
            operation,
        });
        for waiting in self.waiting.drain(..) {
            terminal(
                effects,
                &waiting,
                TerminalState::Skipped(SkipReason::ResourceQuarantined),
            );
        }
    }

    fn check_restore_deadline(
        &mut self,
        key: &ResourceKey,
        now: MonoTime,
        effects: &mut Vec<ExecutionEffect>,
    ) {
        if let ResourceState::Restoring(restore) = &mut self.state
            && !restore.retained
            && now >= restore.deadline
        {
            restore.retained = true;
            let operation = ExecutorWork::Restore(restore.key);
            self.quarantine(key, operation, ArbiterProblem::RestoreFailed, effects);
        }
    }

    fn complete(
        &mut self,
        key: &ResourceKey,
        completion: ExecutionCompletion,
        now: MonoTime,
        effects: &mut Vec<ExecutionEffect>,
    ) -> bool {
        let execution = match &completion {
            ExecutionCompletion::Finished(result) => ExecutionKey {
                id: result.execution_id,
                generation: result.generation,
            },
            ExecutionCompletion::Cancelled {
                execution_id,
                generation,
                ..
            } => ExecutionKey {
                id: *execution_id,
                generation: *generation,
            },
        };
        let ResourceState::Running(actions) = &mut self.state else {
            return false;
        };
        let Some(index) = actions.iter().position(|action| action.key == execution) else {
            return false;
        };
        let action = actions.remove(index);
        if actions.is_empty() {
            self.state = ResourceState::Idle;
        }

        let delivery = match &completion {
            ExecutionCompletion::Finished(result) => result.delivery,
            ExecutionCompletion::Cancelled { delivery, .. } => *delivery,
        };
        let outcome = match action.phase {
            ActionPhase::Retained => return true,
            ActionPhase::Cancelling { deadline, .. } if now >= deadline => {
                self.quarantine(
                    key,
                    ExecutorWork::Action(execution),
                    ArbiterProblem::CancelTimeout,
                    effects,
                );
                TerminalState::CancellationTimedOut(delivery)
            }
            ActionPhase::Cancelling {
                reason: StopReason::Timeout,
                ..
            } => TerminalState::ExecutionTimedOut(delivery),
            ActionPhase::Running(deadline) if now >= deadline => {
                TerminalState::ExecutionTimedOut(delivery)
            }
            phase => match completion {
                ExecutionCompletion::Finished(result) => match result.outcome {
                    ExecutionOutcome::Success => TerminalState::Done(result),
                    ExecutionOutcome::Failed(_) => TerminalState::Failed(result),
                },
                ExecutionCompletion::Cancelled { .. } => match phase {
                    ActionPhase::Cancelling {
                        reason: StopReason::Preempt,
                        ..
                    } => TerminalState::Preempted(delivery),
                    ActionPhase::Cancelling {
                        reason: StopReason::SessionEnded,
                        ..
                    } => TerminalState::Cancelled {
                        reason: CancelReason::SessionEnded,
                        delivery,
                    },
                    _ => TerminalState::Cancelled {
                        reason: CancelReason::ExecutorStopped,
                        delivery,
                    },
                },
            },
        };
        terminal(effects, &action.work, outcome);
        true
    }

    fn cancel_session(
        &mut self,
        key: &ResourceKey,
        session: &SessionId,
        now: MonoTime,
        effects: &mut Vec<ExecutionEffect>,
    ) {
        self.waiting.retain(|work| {
            if work.intent.session.as_ref() != Some(session) {
                return true;
            }
            terminal(
                effects,
                work,
                TerminalState::Cancelled {
                    reason: CancelReason::SessionEnded,
                    delivery: Delivery::NotSent,
                },
            );
            false
        });
        if let ResourceState::Running(actions) = &mut self.state {
            for action in actions {
                if action.work.intent.session.as_ref() == Some(session)
                    && matches!(action.phase, ActionPhase::Running(_))
                    && action.work.supports_cancel
                {
                    action.request_cancel(key, StopReason::SessionEnded, now, effects);
                }
            }
        }
    }

    fn drive(
        &mut self,
        key: &ResourceKey,
        now: MonoTime,
        context: &mut impl SchedulingContext,
        effects: &mut Vec<ExecutionEffect>,
    ) {
        if self.quarantine.is_some() {
            return;
        }
        let limits = context.limits(key);
        self.start_ready(key, limits, now, context, effects);
        self.trim_queue(limits, effects);
        let successor_priority = self
            .next_waiting()
            .map(|index| self.waiting[index].intent.priority);

        if let ResourceState::Running(actions) = &mut self.state
            && let [active] = actions.as_mut_slice()
            && matches!(active.phase, ActionPhase::Running(_))
            && active.work.execution == ExecutionKind::Effect
            && active.work.supports_cancel
            && successor_priority.is_some_and(|priority| priority > active.work.intent.priority)
        {
            active.request_cancel(key, StopReason::Preempt, now, effects);
        }
    }

    fn start_ready(
        &mut self,
        key: &ResourceKey,
        limits: ResourceLimits,
        now: MonoTime,
        context: &mut impl SchedulingContext,
        effects: &mut Vec<ExecutionEffect>,
    ) {
        loop {
            let next = self.next_waiting();
            if matches!(self.state, ResourceState::Idle)
                && self.chain.as_ref().is_some_and(|chain| {
                    next.is_none_or(|index| !chain.compatible(&self.waiting[index]))
                })
                && self.start_restore(key, now, context, effects)
            {
                return;
            }

            let Some(index) = next else {
                return;
            };
            if !self.can_start(&self.waiting[index], limits) {
                return;
            }
            let work = self.waiting.remove(index);
            if let Some(outcome) = waiting_outcome(&work, now, context) {
                terminal(effects, &work, outcome);
                continue;
            }
            let Some(id) = context.next_id() else {
                if self.chain.take().is_some() {
                    report_restore(key, false, effects);
                }
                terminal(effects, &work, TerminalState::IdExhausted);
                effects.push(ExecutionEffect::Report {
                    resource: key.clone(),
                    problem: ArbiterProblem::IdExhausted,
                });
                for remaining in self.waiting.drain(..) {
                    terminal(effects, &remaining, TerminalState::IdExhausted);
                }
                return;
            };
            context.action_started(&work.intent, ExecutionId(id));
            self.start(work, ExecutionId(id), now, effects);
        }
    }

    fn next_waiting(&self) -> Option<usize> {
        let instant = self
            .waiting
            .iter()
            .enumerate()
            .filter(|(_, work)| work.execution == ExecutionKind::Instant)
            .min_by(|(_, a), (_, b)| a.sequence_order(b));
        let effect = self
            .waiting
            .iter()
            .enumerate()
            .filter(|(_, work)| work.execution == ExecutionKind::Effect)
            .min_by(|(_, a), (_, b)| a.priority_order(b));
        instant
            .into_iter()
            .chain(effect)
            .min_by(|(_, a), (_, b)| a.priority_order(b))
            .map(|(index, _)| index)
    }

    fn trial_can_start(&self) -> bool {
        matches!(self.state, ResourceState::Idle) && self.chain.is_none() && self.waiting.is_empty()
    }

    fn can_start(&self, next: &ScheduledIntent, limits: ResourceLimits) -> bool {
        match &self.state {
            ResourceState::Idle => true,
            ResourceState::Restoring(_) => false,
            ResourceState::Running(actions) => {
                next.execution == ExecutionKind::Instant
                    && actions.len() < usize::from(limits.instant_parallelism.get())
                    && actions.iter().all(|action| {
                        action.work.execution == ExecutionKind::Instant
                            && action.work.intent.target == next.intent.target
                            && matches!(action.phase, ActionPhase::Running(_))
                    })
            }
        }
    }

    fn start(
        &mut self,
        work: ScheduledIntent,
        id: ExecutionId,
        now: MonoTime,
        effects: &mut Vec<ExecutionEffect>,
    ) {
        let execution = ExecutionKey {
            id,
            generation: work.intent.target.generation,
        };
        let deadline = now.after(work.intent.duration.saturating_add(work.timeout));
        let snapshot = match &self.chain {
            Some(chain) => SnapshotUse::Reuse(chain.snapshot),
            None if work.execution == ExecutionKind::Effect && work.restore_after => {
                self.chain = Some(EffectChain {
                    snapshot: execution,
                    owner: work.intent.target.clone(),
                    timeout: work.timeout,
                });
                SnapshotUse::Capture(execution)
            }
            None => SnapshotUse::None,
        };
        effects.push(ExecutionEffect::Start {
            execution,
            intent: work.intent.clone(),
            deadline,
            snapshot,
        });
        let active = ActiveExecution {
            key: execution,
            work,
            phase: ActionPhase::Running(deadline),
        };
        if let ResourceState::Running(actions) = &mut self.state {
            actions.push(active);
        } else {
            self.state = ResourceState::Running(vec![active]);
        }
    }

    fn trim_queue(&mut self, limits: ResourceLimits, effects: &mut Vec<ExecutionEffect>) {
        while self.waiting.len() > usize::from(limits.max_queue) {
            // Eviction favors fresh requests at the same priority. Dispatch
            // remains oldest-first among the requests that survived.
            let worst = self.waiting.iter().enumerate().min_by(|(_, a), (_, b)| {
                a.intent
                    .priority
                    .cmp(&b.intent.priority)
                    .then_with(|| a.sequence_order(b))
            });
            if let Some((index, _)) = worst {
                let evicted = self.waiting.remove(index);
                terminal(effects, &evicted, TerminalState::Evicted);
            }
        }
    }

    fn start_restore(
        &mut self,
        key: &ResourceKey,
        now: MonoTime,
        context: &mut impl SchedulingContext,
        effects: &mut Vec<ExecutionEffect>,
    ) -> bool {
        let Some(chain) = self.chain.take() else {
            return false;
        };
        if context.target_status(&chain.owner) == TargetStatus::Replaced {
            report_restore(key, false, effects);
            return false;
        }
        let Some(id) = context.next_id() else {
            report_restore(key, false, effects);
            effects.push(ExecutionEffect::Report {
                resource: key.clone(),
                problem: ArbiterProblem::IdExhausted,
            });
            return false;
        };
        let restore = RestoreKey {
            id: OperationId(id),
            generation: chain.owner.generation,
        };
        let deadline = now.after(chain.timeout);
        let request = RestoreRequest {
            target: chain.owner,
            resource: key.clone(),
            deadline,
        };
        self.state = ResourceState::Restoring(ActiveRestore {
            key: restore,
            deadline,
            retained: false,
        });
        effects.push(ExecutionEffect::Restore {
            restore,
            snapshot: chain.snapshot,
            request,
        });
        true
    }
}

fn report_restore(key: &ResourceKey, success: bool, effects: &mut Vec<ExecutionEffect>) {
    let resource = key.clone();
    let problem = ArbiterProblem::RestoreFailed;
    effects.push(if success {
        ExecutionEffect::Resolve { resource, problem }
    } else {
        ExecutionEffect::Report { resource, problem }
    });
}

impl EffectChain {
    fn compatible(&self, next: &ScheduledIntent) -> bool {
        next.execution == ExecutionKind::Effect
            && next.restore_after
            && next.intent.target == self.owner
    }
}

impl ActiveExecution {
    fn request_cancel(
        &mut self,
        resource: &ResourceKey,
        reason: StopReason,
        now: MonoTime,
        effects: &mut Vec<ExecutionEffect>,
    ) {
        let deadline = now.after(self.work.timeout);
        self.phase = ActionPhase::Cancelling { reason, deadline };
        effects.push(ExecutionEffect::Cancel {
            resource: resource.clone(),
            execution: self.key,
            deadline,
        });
    }
}

#[cfg(test)]
#[path = "../../../../tests/scenarios/arbiter/arbiter.rs"]
mod scenarios;
