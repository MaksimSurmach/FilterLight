use fl_domain::{
    diagnostics::{Problem, Severity},
    ids::Revision,
};
use fl_engine::modes::ExecutionMode;
use serde_json::{Value, json};

const MAX_PROBLEMS: usize = 128;

/// Only known-safe structural facts enter diagnostics. The input problems
/// can contain sensitive details, resources, and paths, none of which are retained.
pub struct DiagnosticFacts {
    revision: Revision,
    config_revision: Revision,
    mode: ExecutionMode,
    dropped_source_observations: u64,
    problems: Vec<(&'static str, Severity, u64)>,
}

impl DiagnosticFacts {
    pub fn new<'a>(
        revision: Revision,
        config_revision: Revision,
        mode: ExecutionMode,
        dropped_source_observations: u64,
        problems: impl IntoIterator<Item = &'a Problem>,
    ) -> Self {
        Self {
            revision,
            config_revision,
            mode,
            dropped_source_observations,
            problems: problems
                .into_iter()
                .take(MAX_PROBLEMS)
                .map(|problem| (problem.code.0, problem.severity, problem.occurrences))
                .collect(),
        }
    }

    pub(super) fn export(self) -> Value {
        let problems: Vec<_> = self
            .problems
            .into_iter()
            .map(|(code, severity, occurrences)| {
                let severity = match severity {
                    Severity::Warning => "Warning",
                    Severity::Error => "Error",
                    Severity::Critical => "Critical",
                };
                json!({ "code": code, "severity": severity, "occurrences": occurrences })
            })
            .collect();
        let mode = match self.mode {
            ExecutionMode::Live => "Live",
            ExecutionMode::LogOnly => "LogOnly",
            ExecutionMode::DryRun => "DryRun",
            ExecutionMode::TestEvent => "TestEvent",
            ExecutionMode::Paused => "Paused",
        };
        json!({
            "apiVersion": super::API_VERSION,
            "revision": self.revision.0,
            "configRevision": self.config_revision.0,
            "mode": mode,
            "metrics": { "droppedSourceObservations": self.dropped_source_observations },
            "problems": problems
        })
    }
}
