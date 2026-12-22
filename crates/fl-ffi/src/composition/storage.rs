use super::{Bindings, Bootstrap, effect_duration, notify};
use fl_domain::{
    ids::{Generation, Revision},
    time::MonoTime,
};
use fl_engine::{config::*, pipeline::PipelineSet};
use fl_rpc::bootstrap::{Fault, Result, number, text};
use serde_json::{Value, json};
use std::time::Duration;

pub(super) struct Pending {
    id: u64,
    key: CommitKey,
    attempt: Option<u64>,
    pub(super) deadline: MonoTime,
}

fn primary<'a>(status: &str, data: &'a [u8]) -> Result<Primary<'a>> {
    match status {
        "found" => Ok(Primary::Found(data)),
        "missing" => Ok(Primary::Missing),
        "readOnly" => Ok(Primary::ReadOnly),
        "failed" => Ok(Primary::Unavailable),
        _ => Err(Fault::Invalid),
    }
}
impl<C: Send + 'static> Bootstrap<C> {
    pub(super) fn bindings(&self) -> Bindings {
        Bindings::new(Generation(self.generation.0 + 1), self.descriptors.clone())
            .with_effect_duration(effect_duration)
    }
    fn activate(&mut self, pipelines: PipelineSet) -> Result<()> {
        let state = self.state.as_ref().ok_or(Fault::Startup)?;
        let snapshot = state.snapshot();
        // Keep dependency information for health only when all authored rules validated.
        let next = snapshot
            .document()
            .cloned()
            .unwrap_or_else(|| snapshot.runtime_settings());
        self.sources.invalidate_changes(&self.document, &next);
        self.document = next;
        if !state.external_execution_allowed() {
            self.document["app"]["executionMode"] = json!("logOnly");
        }
        if !state.snapshot().isolated_pipelines().is_empty() {
            self.problems.configuration(ConfigProblem::Invalid);
        }
        self.generation.0 += 1;
        if self.generation.0 == 1 || self.deferred.is_some() {
            self.deferred = Some(pipelines);
        } else {
            self.app
                .configure(&self.document, pipelines, self.generation);
        }
        Ok(())
    }
    pub(super) fn load(&mut self, p: &Value) -> Result<Value> {
        let status = text(p, "primary")?;
        let good = text(p, "lastGood")?;
        let data = self.transfers.take("primary").unwrap_or_default();
        let last = self.transfers.take("lastGood").unwrap_or_default();
        let decision = self
            .config
            .load(
                primary(status, &data)?,
                (good == "found").then_some(last.as_slice()),
                &self.bindings(),
            )
            .map_err(|_| Fault::Startup)?;
        if let Some(problem) = decision.problem {
            self.problems.configuration(problem);
        }
        self.state = Some(decision.state);
        self.activate(decision.pipelines)?;
        if let Some(write) = decision.write {
            self.send_storage(write)?;
        }
        let doc = &self.document;
        Ok(
            json!({"firstRun":matches!(decision.origin,LoadOrigin::FirstRun|LoadOrigin::Setup),
        "needsSetup":matches!(decision.origin,LoadOrigin::FirstRun|LoadOrigin::Setup) || doc["ui"]["wizardCompleted"]!=true,
        "revision":doc["revision"],"health":doc.get("health").cloned().unwrap_or(json!({})),"games":doc["games"],"sources":doc.get("sources").cloned().unwrap_or(json!({})),
        "filters":doc.get("filters").cloned().unwrap_or(json!({})),
        "sounds":doc.get("sounds").cloned().unwrap_or(json!({})),"problems":self.problems.codes().collect::<Vec<_>>()}),
        )
    }
    pub(super) fn patch(&mut self, p: &Value) -> Result<Value> {
        self.stage(
            Revision(number(p, "revision")?),
            ConfigPatch::from_json(p["patch"].clone()).map_err(|_| Fault::Invalid)?,
        )
        .map_err(|fault| match fault {
            fl_rpc::RpcFault::Conflict { current } => Fault::Conflict(current.0),
            fl_rpc::RpcFault::Busy => Fault::Busy,
            _ => Fault::Invalid,
        })?;
        Ok(json!({"operationId":self.operation}))
    }
    pub(super) fn stage(
        &mut self,
        revision: Revision,
        patch: ConfigPatch,
    ) -> std::result::Result<(), fl_rpc::RpcFault> {
        use fl_rpc::RpcFault;
        if self.pending.is_some() || self.deferred.is_some() || self.ui.mutating() {
            return Err(RpcFault::Busy);
        }
        let registry = self.bindings();
        let state = self.state.as_mut().ok_or(RpcFault::Busy)?;
        let command = self
            .config
            .prepare_patch(state, revision, patch, &registry)?;
        let StorageCommand::Write { ref key, .. } = command else {
            return Err(RpcFault::Internal);
        };
        let key = key.clone();
        if !state
            .pending_pipelines()
            .is_some_and(|p| self.app.check_install(p))
            || self.send_storage(command).is_err()
        {
            if let Some(state) = self.state.as_mut() {
                state.cancel_before_dispatch(&key);
            }
            return Err(RpcFault::Busy);
        }
        Ok(())
    }
    fn send_storage(&mut self, cmd: StorageCommand) -> Result<()> {
        let now = self.clock.now();
        self.operation = self.operation.checked_add(1).ok_or(Fault::Busy)?;
        let id = self.operation;
        let (key, attempt) = match cmd {
            StorageCommand::Write {
                key,
                document,
                expected_primary,
                backup,
            } => {
                let document = self.transfers.store(document, now.0)?;
                let previous = expected_primary
                    .map(|v| self.transfers.store(v, now.0))
                    .transpose()?;
                notify(
                    &self.out,
                    "storage.write",
                    json!({"operationId":id,"document":document,"expectedPrimary":previous,"backup":format!("{backup:?}")}),
                )?;
                (key, None)
            }
            StorageCommand::ReadPrimary { key, attempt } => {
                notify(&self.out, "storage.read", json!({"operationId":id}))?;
                (key, Some(attempt))
            }
        };
        self.pending = Some(Pending {
            id,
            key,
            attempt,
            deadline: now.after(Duration::from_secs(10)),
        });
        Ok(())
    }
    pub(super) fn expire_storage(&mut self, now: MonoTime) {
        if self.retry_storage.is_some_and(|deadline| deadline <= now) {
            self.retry_storage = None;
            if let Some(command) = self.state.as_mut().and_then(ConfigState::retry_read_back) {
                self.read_back(command);
            }
        }
        if let Some(pending) = &self.pending
            && pending.deadline <= now
        {
            let id = pending.id;
            if self
                .complete(&json!({"operationId":id,"outcome":"Indeterminate","primary":"failed"}))
                .is_err()
            {
                self.problems.configuration(ConfigProblem::CommitUnknown);
            }
        }
    }
    fn read_back(&mut self, command: StorageCommand) {
        let StorageCommand::ReadPrimary { key, attempt } = &command else {
            return;
        };
        let key = key.clone();
        let attempt = *attempt;
        if self.send_storage(command).is_err() {
            // Return the transaction to its retryable phase if Q4 is full.
            if let Some(state) = self.state.as_mut() {
                state.finish_commit(StorageResult::ReadPrimary {
                    key: &key,
                    attempt,
                    primary: Primary::Unavailable,
                });
            }
            self.retry_storage = Some(self.clock.now().after(Duration::from_secs(10)));
        }
    }
    pub(super) fn complete(&mut self, p: &Value) -> Result<Value> {
        let id = number(p, "operationId")?;
        let Some(pending) = self.pending.as_ref().filter(|x| x.id == id) else {
            // Once the deadline passes only a matching read-back can establish
            // the active revision. A late reply must not kill the host pump.
            self.late_storage_replies = self.late_storage_replies.saturating_add(1);
            return Ok(json!({"ignored":true}));
        };
        let state = self.state.as_mut().ok_or(Fault::Startup)?;
        let readback;
        let result = if let Some(attempt) = pending.attempt {
            readback = self.transfers.take("readback").unwrap_or_default();
            StorageResult::ReadPrimary {
                key: &pending.key,
                attempt,
                primary: primary(text(p, "primary")?, &readback)?,
            }
        } else {
            let outcome = match text(p, "outcome")? {
                "Committed" => WriteOutcome::Committed,
                "Indeterminate" => WriteOutcome::Indeterminate,
                "AccessDenied" => WriteOutcome::Rejected(WriteFault::AccessDenied),
                "DiskFull" => WriteOutcome::Rejected(WriteFault::DiskFull),
                "PrimaryChanged" => WriteOutcome::Rejected(WriteFault::PrimaryChanged),
                "Unavailable" => WriteOutcome::Rejected(WriteFault::Unavailable),
                "ReadOnly" => WriteOutcome::Rejected(WriteFault::ReadOnly),
                _ => return Err(Fault::Invalid),
            };
            StorageResult::Written {
                key: &pending.key,
                outcome,
            }
        };
        let decision = state.finish_commit(result);
        self.pending = None;
        if let Some(problem) = decision.problem() {
            self.problems.configuration(problem);
        }
        let finished = !matches!(
            decision,
            CommitDecision::ReadBack(_) | CommitDecision::ReadBackUnavailable
        );
        let activated = matches!(decision, CommitDecision::Activated { .. });
        match decision {
            CommitDecision::Activated { pipelines, .. } => {
                self.activate(pipelines)?;
                for issue in [
                    ConfigProblem::CommitUnknown,
                    ConfigProblem::WriteFailed,
                    ConfigProblem::DiskFull,
                ] {
                    self.problems.clear(issue.diagnostic().0);
                }
            }
            CommitDecision::ReadBack(command) => self.read_back(command),
            CommitDecision::ReadBackUnavailable => {
                self.retry_storage = Some(self.clock.now().after(Duration::from_secs(10)));
            }
            CommitDecision::NotCommitted => {
                self.problems
                    .clear(ConfigProblem::CommitUnknown.diagnostic().0);
                self.problems.configuration(ConfigProblem::WriteFailed);
            }
            _ => {}
        }
        if activated && self.ui.platform {
            self.ui.settings_dirty = true;
            self.refresh_settings();
        }
        if finished && let Some(id) = self.ui.patch.take() {
            self.ui.ready.push((
                id,
                if activated {
                    Ok(json!({"revision":self.document["revision"]}))
                } else {
                    Err(fl_rpc::RpcFault::Internal)
                },
            ));
        }
        Ok(
            json!({"revision":self.document["revision"],"problems":self.problems.codes().collect::<Vec<_>>()}),
        )
    }
}
