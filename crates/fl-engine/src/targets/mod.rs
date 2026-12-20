use crate::arbiter::TargetStatus;
use fl_domain::{
    action::{FaultKind, PluginFault, TargetHandle},
    diagnostics::{ProblemCode, Severity},
};

pub const PLUGIN_PANICKED: PluginFault = PluginFault {
    kind: FaultKind::Panic,
    code: ProblemCode("plugin.panicked"),
};
pub const TARGET_TIMEOUT: PluginFault = PluginFault {
    kind: FaultKind::Timeout,
    code: ProblemCode("target.timeout"),
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TargetPhase {
    SettingUp,
    Ready,
    Retiring,
    Unavailable,
}

/// Worker evidence for the current target generation. Probe results belong to
/// health policy and do not directly change connection readiness.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LifecycleResult {
    Setup(Result<(), PluginFault>),
    Retiring,
    Teardown(Result<(), PluginFault>),
}

#[derive(Clone, Debug)]
pub struct TargetState {
    current: TargetHandle,
    phase: TargetPhase,
}

impl TargetState {
    pub fn new(current: TargetHandle) -> Self {
        Self {
            current,
            phase: TargetPhase::SettingUp,
        }
    }

    pub fn replace(&mut self, next: TargetHandle) -> bool {
        if next.id != self.current.id || next.generation <= self.current.generation {
            return false;
        }
        *self = Self::new(next);
        true
    }

    pub fn apply_result(&mut self, target: &TargetHandle, result: LifecycleResult) -> bool {
        if self.current != *target {
            return false;
        }
        let phase = match result {
            LifecycleResult::Setup(result) if self.phase == TargetPhase::SettingUp => {
                if result.is_ok() {
                    TargetPhase::Ready
                } else {
                    TargetPhase::Unavailable
                }
            }
            LifecycleResult::Setup(_) => return false,
            LifecycleResult::Retiring => TargetPhase::Retiring,
            LifecycleResult::Teardown(Ok(())) => TargetPhase::Unavailable,
            LifecycleResult::Teardown(Err(_)) => TargetPhase::Retiring,
        };
        let changed = self.phase != phase;
        self.phase = phase;
        changed
    }

    pub fn phase(&self) -> TargetPhase {
        self.phase
    }

    pub fn status(&self, target: &TargetHandle) -> TargetStatus {
        if self.current != *target {
            TargetStatus::Replaced
        } else if self.phase == TargetPhase::Ready {
            TargetStatus::Available
        } else {
            TargetStatus::Unavailable
        }
    }
}

/// A plugin panic is immediately reportable. Persistent timeouts are promoted
/// by the health policy after observing operation results.
pub fn panic_problem(fault: PluginFault) -> Option<(ProblemCode, Severity)> {
    (fault.kind == FaultKind::Panic).then_some((PLUGIN_PANICKED.code, Severity::Error))
}

#[cfg(test)]
#[path = "../../../../tests/scenarios/execution/targets.rs"]
mod scenarios;
