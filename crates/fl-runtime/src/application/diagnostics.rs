//! Reconcile bootstrap observations with the actor's problem registry.
use super::Application;
use fl_domain::{
    diagnostics::{ProblemCode, Severity, Subject},
    ids::Game,
};
use fl_engine::{config::ConfigProblem, sessions::SessionProblem};
use std::collections::BTreeMap;

#[derive(Default)]
pub struct BootstrapProblems {
    global: BTreeMap<ProblemCode, (Subject, Severity)>,
    reported: BTreeMap<(ProblemCode, Subject), Severity>,
}

impl BootstrapProblems {
    pub fn configuration(&mut self, issue: ConfigProblem) {
        let (code, severity) = issue.diagnostic();
        self.global.insert(code, (Subject::Storage, severity));
    }
    pub fn session(&mut self, issue: SessionProblem) {
        let (code, severity) = issue.diagnostic();
        self.global.insert(code, (Subject::Host, severity));
    }
    pub fn plugin_unavailable(&mut self, code: ProblemCode) {
        self.global.insert(code, (Subject::Core, Severity::Error));
    }
    pub fn missing_capability(&mut self) {
        self.global.insert(
            ProblemCode("host.capability_missing"),
            (Subject::Host, Severity::Error),
        );
    }
    pub fn clear(&mut self, code: ProblemCode) {
        self.global.remove(&code);
    }
    pub fn codes(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.global.keys().map(|code| code.0)
    }
    pub fn reconcile<C: Send + 'static>(
        &mut self,
        app: &mut Application<C>,
        sources: impl Iterator<Item = (Game, &'static str)>,
    ) {
        let global = self
            .global
            .iter()
            .map(|(&code, (subject, severity))| ((code, subject.clone()), *severity));
        let scoped = sources.map(|(game, code)| {
            (
                (ProblemCode(code), Subject::Game(game)),
                source_severity(code),
            )
        });
        let current: BTreeMap<_, _> = global.chain(scoped).collect();
        for (code, subject) in self
            .reported
            .keys()
            .filter(|key| !current.contains_key(key))
        {
            app.recovered(*code, subject.clone());
        }
        for ((code, subject), severity) in current
            .iter()
            .filter(|(key, _)| !self.reported.contains_key(key))
        {
            app.report((*code, *severity), subject.clone());
        }
        self.reported = current;
    }
}

fn source_severity(code: &str) -> Severity {
    match code {
        "source.no_detector" => Severity::Critical,
        "source.clientlog.missing"
        | "source.clientlog.invalid_line"
        | "source.clientlog.line_too_long"
        | "source.oplock.rearm_delayed"
        | "source.fallback_oplock"
        | "source.process_info_unavailable"
        | "source.context_unknown"
        | "sound.too_long_for_reliable_detection"
        | "filter.source_changed" => Severity::Warning,
        _ => Severity::Error,
    }
}

use fl_domain::diagnostics::{Recovery, Remedy};
use fl_engine::problems::Observation;
#[derive(Clone, Copy)]
pub enum HostProblem {
    WebviewUnavailable,
    EventLogUnavailable,
    CoreUnresponsive,
    UiBindFailed,
    UiSetupUnavailable,
}

impl HostProblem {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "webviewUnavailable" => Some(Self::WebviewUnavailable),
            "eventLogUnavailable" => Some(Self::EventLogUnavailable),
            "coreUnresponsive" => Some(Self::CoreUnresponsive),
            "uiBindFailed" => Some(Self::UiBindFailed),
            "uiSetupUnavailable" => Some(Self::UiSetupUnavailable),
            _ => None,
        }
    }

    pub fn observation(self) -> Observation {
        let (code, severity, subject, remedy) = match self {
            Self::WebviewUnavailable => (
                "host.webview_unavailable",
                Severity::Warning,
                Subject::Host,
                Remedy::OpenSettings,
            ),
            Self::EventLogUnavailable => (
                "host.event_log_unavailable",
                Severity::Warning,
                Subject::Host,
                Remedy::Retry,
            ),
            Self::CoreUnresponsive => (
                "core.unresponsive",
                Severity::Critical,
                Subject::Core,
                Remedy::Restart,
            ),
            Self::UiBindFailed => (
                "ui.bind_failed",
                Severity::Error,
                Subject::WebServer,
                Remedy::Retry,
            ),
            Self::UiSetupUnavailable => (
                "ui.setup_unavailable",
                Severity::Critical,
                Subject::WebServer,
                Remedy::Retry,
            ),
        };
        let mut observation = Observation::new((ProblemCode(code), severity), subject);
        observation.recovery = match self {
            Self::CoreUnresponsive => Recovery::AfterRestart,
            _ => Recovery::AfterUserAction,
        };
        observation.actions = vec![remedy];
        observation
    }
}
