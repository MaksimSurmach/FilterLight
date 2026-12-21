use super::*;
use fl_domain::diagnostics::{Recovery, Remedy};
use fl_engine::{notifications::NotificationSettings, problems::Observation};
use fl_rpc::bootstrap::{flag, text};

#[derive(Clone, Copy)]
enum HostProblem {
    WebviewUnavailable,
    EventLogUnavailable,
    CoreUnresponsive,
    UiBindFailed,
    UiSetupUnavailable,
}

impl HostProblem {
    fn parse(name: &str) -> Result<Self> {
        match name {
            "webviewUnavailable" => Ok(Self::WebviewUnavailable),
            "eventLogUnavailable" => Ok(Self::EventLogUnavailable),
            "coreUnresponsive" => Ok(Self::CoreUnresponsive),
            "uiBindFailed" => Ok(Self::UiBindFailed),
            "uiSetupUnavailable" => Ok(Self::UiSetupUnavailable),
            _ => Err(Fault::Invalid),
        }
    }

    fn observation(self) -> Observation {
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
        observation.actions = vec![remedy, Remedy::CopyDiagnostics];
        observation
    }
}

impl<C: Send + 'static> Bootstrap<C> {
    pub(super) fn notification_poll(&mut self, params: &Value) -> Result<Value> {
        let fields = params.as_object().ok_or(Fault::Invalid)?;
        if fields
            .keys()
            .any(|key| !matches!(key.as_str(), "foreground" | "allowModal"))
        {
            return Err(Fault::Invalid);
        }
        let allow_modal = flag(params, "allowModal")?;
        let game_fullscreen = self.sources.foreground_fullscreen(&params["foreground"])?;
        self.reconcile();

        let settings = self.document.get("notifications");
        let enabled = |key| {
            settings
                .and_then(|settings| settings.get(key))
                .and_then(Value::as_bool)
                .unwrap_or(true)
        };
        let mut view = self.app.notification_view(
            &mut self.notifications,
            NotificationSettings {
                defer_while_fullscreen: enabled("deferWhileFullscreen"),
                windows_event_log: enabled("windowsEventLog"),
            },
            game_fullscreen,
            allow_modal,
        );
        let app = &self.document["app"];
        view["language"] = app["language"].clone();
        view["history"] = serde_json::json!({"level":app["logLevel"],"days":app["logRetentionDays"],"limitMiB":app["logMaxTotalMiB"]});
        Ok(view)
    }

    pub(super) fn notification_report(&mut self, params: &Value) -> Result<Value> {
        if !params.as_object().is_some_and(|fields| fields.len() == 2) {
            return Err(Fault::Invalid);
        }
        let observation = HostProblem::parse(text(params, "kind")?)?.observation();
        self.app
            .report_host_problem(observation, flag(params, "active")?)
            .map_err(|_| Fault::Unavailable)?;
        Ok(json!({}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fl_rpc::bootstrap::encode;
    use fl_runtime::{host_dispatch::Outbox, ingress::channel, plugins::WorkerReport};
    use std::{
        sync::atomic::{AtomicU64, Ordering},
        time::SystemTime,
    };

    #[derive(Default)]
    struct TestClock(AtomicU64);

    impl Clock for TestClock {
        fn now(&self) -> MonoTime {
            MonoTime(Duration::from_secs(self.0.load(Ordering::Relaxed)))
        }

        fn utc_now(&self) -> SystemTime {
            SystemTime::UNIX_EPOCH + Duration::from_secs(1_767_229_380) + self.now().0
        }
    }

    #[tokio::test]
    async fn fullscreen_defers_active_critical_episodes_without_delaying_event_log() {
        let clock = Arc::new(TestClock::default());
        let output = Outbox::default();
        let (input, _receive) = channel();
        let secrets = Secrets::new(output.clone(), clock.clone());
        let mut actor = Bootstrap::<WorkerReport>::new(
            clock.clone(),
            output,
            input,
            std::convert::identity,
            Handle::current(),
            secrets,
        )
        .unwrap();
        actor
            .request(
                "core.init",
                &json!({"capabilities":["process","storage","src.filterSound"]}),
            )
            .unwrap();
        let config = serde_json::to_vec(&super::super::tests::config()).unwrap();
        actor
            .request(
                "config.chunk",
                &json!({"slot":"primary","offset":0,"data":encode(&config)}),
            )
            .unwrap();
        actor
            .request(
                "config.load",
                &json!({"primary":"found","lastGood":"missing"}),
            )
            .unwrap();
        actor.request("targets.start", &json!({})).unwrap();
        let exe = r"C:\Fixture\Controlled.exe";
        actor
            .request(
                "sources.status",
                &json!({"game":"poe1","running":false,"executables":[exe]}),
            )
            .unwrap();
        actor.request("process.snapshot", &json!({
            "startedAt":"2026-01-01T01:01:00Z",
            "processes":[{"pid":37,"processStartTime":"2026-01-01T01:00:00.1234567Z","exePath":exe}],
            "uninspected":[]
        })).unwrap();

        for kind in [
            "coreUnresponsive",
            "uiSetupUnavailable",
            "uiBindFailed",
            "eventLogUnavailable",
        ] {
            actor
                .request("notifications.report", &json!({"kind":kind,"active":true}))
                .unwrap();
        }
        let fullscreen = json!({
            "allowModal": true,
            "foreground":{"pid":37,"processStartTime":"2026-01-01T01:00:00.1234567Z","fullscreen":true}
        });
        let playing = actor.request("notifications.poll", &fullscreen).unwrap();
        assert_eq!(playing["gameFullscreen"], true);
        assert_eq!(playing["tray"]["games"], json!(["poe1"]));
        assert_eq!(playing["tray"]["count"], 4);
        assert_eq!(playing["tray"]["severity"], "Critical");
        assert_eq!(playing["critical"], json!([]));
        assert_eq!(playing["eventLog"].as_array().unwrap().len(), 3);
        assert!(
            playing["eventLog"]
                .as_array()
                .unwrap()
                .iter()
                .all(|episode| episode["severity"] != "Warning")
        );

        let mut stale = fullscreen.clone();
        stale["foreground"]["processStartTime"] = json!("2026-01-01T01:00:00.1234568Z");
        let exited = actor.request("notifications.poll", &stale).unwrap();
        assert_eq!(exited["gameFullscreen"], false);
        assert_eq!(exited["critical"], json!([]));
        assert_eq!(exited["eventLog"], json!([]));
        actor
            .request(
                "notifications.report",
                &json!({"kind":"coreUnresponsive","active":false}),
            )
            .unwrap();

        clock.0.store(4, Ordering::Relaxed);
        let early = actor
            .request("notifications.poll", &json!({"allowModal":true}))
            .unwrap();
        assert_eq!(early["critical"], json!([]));
        clock.0.store(5, Ordering::Relaxed);
        let occupied = actor
            .request("notifications.poll", &json!({"allowModal":false}))
            .unwrap();
        assert_eq!(occupied["critical"], json!([]));
        let ready = actor
            .request("notifications.poll", &json!({"allowModal":true}))
            .unwrap();
        assert_eq!(ready["critical"].as_array().unwrap().len(), 1);
        assert_eq!(ready["critical"][0]["code"], "ui.setup_unavailable");
        assert_eq!(ready["eventLog"], json!([]));
        assert_eq!(
            actor
                .request("notifications.poll", &json!({"allowModal":true}))
                .unwrap()["critical"],
            json!([])
        );
    }
}
