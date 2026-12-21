//! Exact transport permissions. Authentication resolves a UI identity before dispatch.
use fl_contracts::generated::UiMethod;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct UiSessionId(pub u64);

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Caller {
    Host,
    AuthenticatedUi(UiSessionId),
}

#[derive(Clone)]
pub enum Method {
    Ui(UiMethod),
    Host(HostMethod),
}

impl Method {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Ui(method) => ui_name(method),
            Self::Host(method) => method.name(),
        }
    }
}

macro_rules! ui_methods {
    ($($method:ident => $name:literal,)+) => {
        pub const UI_METHODS: &[UiMethod] = &[$(UiMethod::$method),+];

        fn ui_name(method: &UiMethod) -> &'static str {
            match method {
                $(UiMethod::$method => $name,)+
            }
        }

        fn ui_method(name: &str) -> Option<UiMethod> {
            match name {
                $($name => Some(UiMethod::$method),)+
                _ => None,
            }
        }
    };
}

ui_methods! {
    CoreHello => "core.hello",
    StatusSnapshot => "status.snapshot",
    StatusSubscribe => "status.subscribe",
    StatusUnsubscribe => "status.unsubscribe",
    ProblemsList => "problems.list",
    ProblemsAck => "problems.ack",
    HealthCheck => "health.check",
    HealthCheckAll => "health.checkAll",
    ConfigGet => "config.get",
    ConfigValidate => "config.validate",
    ConfigPatch => "config.patch",
    AppPause => "app.pause",
    AppResume => "app.resume",
    AppSetMode => "app.setMode",
    DiscoveryScan => "discovery.scan",
    HaLogin => "ha.login",
    GamesDiscover => "games.discover",
    SourcesRecheck => "sources.recheck",
    SourcesRestart => "sources.restart",
    FiltersInspect => "filters.inspect",
    FiltersGenerate => "filters.generate",
    FiltersRegenerate => "filters.regenerate",
    SoundsImport => "sounds.import",
    SoundsUploadBegin => "sounds.upload.begin",
    SoundsUploadChunk => "sounds.upload.chunk",
    SoundsUploadFinish => "sounds.upload.finish",
    SoundsUploadCancel => "sounds.upload.cancel",
    SoundsPreview => "sounds.preview",
    SoundsRestore => "sounds.restore",
    PluginsList => "plugins.list",
    PluginsDiscover => "plugins.discover",
    PluginsValidate => "plugins.validate",
    PluginsTestAction => "plugins.testAction",
    PipelineDryRun => "pipeline.dryRun",
    PipelineTestEvent => "pipeline.testEvent",
    RunsGet => "runs.get",
    TestsFeedback => "tests.feedback",
    SecretsSet => "secrets.set",
    SecretsDelete => "secrets.delete",
    DiagnosticsExport => "diagnostics.export",
}

macro_rules! host_methods {
    ($($method:ident => $name:literal,)+) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum HostMethod {
            $($method,)+
        }

        impl HostMethod {
            pub const ALL: &[Self] = &[$(Self::$method),+];

            pub const fn name(self) -> &'static str {
                match self {
                    $(Self::$method => $name,)+
                }
            }

            fn from_name(name: &str) -> Option<Self> {
                match name {
                    $($name => Some(Self::$method),)+
                    _ => None,
                }
            }
        }
    };
}

host_methods! {
    CoreInit => "core.init",
    CoreStop => "core.stop",
    HostRead => "host.read",
    ConfigChunk => "config.chunk",
    ConfigLoad => "config.load",
    StorageComplete => "storage.complete",
    EnvReport => "env.report",
    FiltersPlan => "filters.plan",
    ProcessSnapshot => "process.snapshot",
    ProcessComplete => "process.complete",
    ProcessFailed => "process.failed",
    SourcesStatus => "sources.status",
    SecretsComplete => "secrets.complete",
    SecretsChunk => "secrets.chunk",
}

pub(crate) fn resolve(caller: Caller, name: &str) -> Result<Method, crate::controller::RpcFault> {
    if let Some(method) = ui_method(name) {
        return Ok(Method::Ui(method));
    }
    match caller {
        Caller::AuthenticatedUi(_) => Err(crate::controller::RpcFault::Forbidden),
        Caller::Host => HostMethod::from_name(name)
            .map(Method::Host)
            .ok_or(crate::controller::RpcFault::MethodNotFound),
    }
}
