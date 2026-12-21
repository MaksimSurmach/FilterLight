//! Target admission and lifecycle reconciliation on the application actor.
use super::{Application, Work, bindings};
use crate::plugins::{DispatchError, SetupRequest, WorkerCommand};
use fl_contracts::generated::TargetConfig;
use fl_domain::{
    action::{FaultKind, PluginFault, TargetHandle},
    diagnostics::{CORE_INVARIANT_FAILED, ProblemCode, Severity, Subject},
    ids::{Generation, IdSource, ResourceKey, TargetId},
};
use fl_engine::{
    arbiter::{ResourceLimits, SchedulingContext, TargetStatus},
    problems::ResolutionEvidence,
    targets::{LifecycleResult, TargetState},
};
use std::collections::{BTreeMap, BTreeSet};

const TARGET_UNAVAILABLE: (ProblemCode, Severity) =
    (ProblemCode("target.unavailable"), Severity::Error);

pub(super) struct Target {
    pub(super) handle: TargetHandle,
    pub(super) plugin: &'static str,
    pub(super) state: TargetState,
    pub(super) enabled: bool,
    pub(super) config: TargetConfig,
    pub(super) reopen: bool,
}

pub(super) struct Scheduling {
    ids: Option<u64>,
    pub(super) targets: BTreeMap<TargetId, Target>,
    resources: BTreeMap<ResourceKey, ResourceLimits>,
}

impl Default for Scheduling {
    fn default() -> Self {
        Self {
            ids: Some(1),
            targets: BTreeMap::new(),
            resources: BTreeMap::new(),
        }
    }
}

impl IdSource for Scheduling {
    fn next_id(&mut self) -> Option<u64> {
        let id = self.ids?;
        self.ids = id.checked_add(1);
        Some(id)
    }
}

impl SchedulingContext for Scheduling {
    fn target_status(&self, target: &TargetHandle) -> TargetStatus {
        self.targets
            .get(&target.id)
            .map_or(TargetStatus::Replaced, |entry| {
                if entry.handle != *target {
                    TargetStatus::Replaced
                } else if entry.enabled {
                    entry.state.status(target)
                } else {
                    TargetStatus::Unavailable
                }
            })
    }

    fn limits(&self, resource: &ResourceKey) -> ResourceLimits {
        self.resources.get(resource).copied().unwrap_or_default()
    }
}

struct Installation {
    old: BTreeMap<TargetId, Target>,
    setups: Vec<SetupRequest>,
    unsupported: Vec<TargetHandle>,
}

impl Scheduling {
    /// Build the complete scheduling table before processing any worker callbacks.
    fn replace(
        &mut self,
        targets: Vec<TargetConfig>,
        generation: Generation,
        log_only: bool,
    ) -> Installation {
        let old = std::mem::take(&mut self.targets);
        let mut resource_limits = BTreeMap::new();
        let mut setups = Vec::new();
        let mut unsupported = Vec::new();
        for target in targets {
            let handle = bindings::handle(&target, generation);
            let enabled = target.enabled.unwrap_or(true) && !log_only;
            let plugin = bindings::plugin_name(&target.plugin);
            if enabled && let Ok(resource) = bindings::resource(&target) {
                let (queue, parallel) = bindings::limits(&target);
                resource_limits
                    .entry(resource)
                    .and_modify(|limits: &mut (u8, std::num::NonZeroU8)| {
                        *limits = (limits.0.min(queue), limits.1.min(parallel));
                    })
                    .or_insert((queue, parallel));
            }
            if enabled {
                if let Some(setup) = bindings::setup(&target, generation) {
                    setups.push(setup);
                } else {
                    unsupported.push(handle.clone());
                }
            }
            self.targets.insert(
                handle.id.clone(),
                Target {
                    state: TargetState::new(handle.clone()),
                    handle,
                    plugin,
                    enabled,
                    config: target,
                    reopen: false,
                },
            );
        }
        self.resources = resource_limits
            .into_iter()
            .map(|(key, (queue, parallel))| {
                (
                    key,
                    ResourceLimits::new(queue, parallel).unwrap_or_default(),
                )
            })
            .collect();

        Installation {
            old,
            setups,
            unsupported,
        }
    }
}

impl<C: Send + 'static> Application<C> {
    pub(super) fn install_targets(&mut self, targets: Vec<TargetConfig>, generation: Generation) {
        let Installation {
            mut old,
            setups,
            unsupported,
        } = self.scheduling.replace(targets, generation, self.log_only);
        for handle in unsupported {
            self.target_setup_failed(&handle, PluginFault::UNSUPPORTED);
        }
        let replacing: BTreeSet<_> = setups.iter().map(|setup| setup.target.id.clone()).collect();
        old.retain(|id, prior| {
            self.stop_monitoring(&prior.handle);
            if replacing.contains(id) {
                return true;
            }
            self.resolve_subject(
                &Subject::Target(id.clone()),
                ResolutionEvidence::ComponentRemoved,
            );
            self.retire_target(prior.handle.clone());
            false
        });
        for setup in setups {
            let handle = setup.target.clone();
            match self.plugins.submit(WorkerCommand::Setup(setup)) {
                Ok(events) => self.handle(events.into_iter().map(Work::Event)),
                Err(_) => {
                    if let Some(prior) = old.remove(&handle.id) {
                        self.retire_target(prior.handle);
                    }
                    self.target_setup_failed(
                        &handle,
                        PluginFault {
                            kind: FaultKind::Rejected,
                            code: TARGET_UNAVAILABLE.0,
                        },
                    );
                }
            }
        }
    }

    pub(super) fn retire_target(&mut self, target: TargetHandle) {
        match self.plugins.submit(WorkerCommand::Teardown(target)) {
            Ok(events) => self.handle(events.into_iter().map(Work::Event)),
            // Once shutdown has begun, the runtime already owns all pending teardowns.
            Err(DispatchError::Stopping) if self.stopping => {}
            Err(_) => self.report(CORE_INVARIANT_FAILED, Subject::Core),
        }
    }

    fn target_setup_failed(&mut self, target: &TargetHandle, fault: PluginFault) {
        self.lifecycle(target, LifecycleResult::Setup(Err(fault)));
    }

    pub(super) fn lifecycle(&mut self, target: &TargetHandle, result: LifecycleResult) {
        let Some(entry) = self.scheduling.targets.get_mut(&target.id) else {
            return;
        };
        if entry.handle != *target {
            return;
        }
        let changed = entry.state.apply_result(target, result);
        if !changed && matches!(result, LifecycleResult::Setup(_)) {
            return;
        }
        self.monitor_lifecycle(target, result);
        match result {
            LifecycleResult::Setup(Err(fault)) | LifecycleResult::Teardown(Err(fault)) => {
                let diagnostic = match fault.kind {
                    FaultKind::Timeout | FaultKind::Busy | FaultKind::Unsupported => {
                        TARGET_UNAVAILABLE
                    }
                    _ => (fault.code, Severity::Error),
                };
                self.report(diagnostic, Subject::Target(target.id.clone()));
            }
            LifecycleResult::Setup(Ok(())) => {
                self.resolve_subject(
                    &Subject::Target(target.id.clone()),
                    ResolutionEvidence::Recovered,
                );
            }
            _ => {}
        }
    }
}
