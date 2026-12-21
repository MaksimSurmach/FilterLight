//! The loopback UI transport. Application state remains in fl-rpc's actor.
mod assets;
mod auth;
mod http;
mod socket;

pub use assets::{AssetFault, StaticAssets};
pub use auth::{AuthFault, LaunchCode, SessionIssuer, SessionToken, UiOrigin};
pub use fl_rpc::UiSessionId as ActorSession;

use auth::Sessions;
use fl_domain::diagnostics::{ProblemCode, Severity};
use serde_json::Value;
use std::fmt;
use std::future::Future;
use std::io;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::pin::Pin;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::{Mutex as AsyncMutex, Semaphore, mpsc};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

pub const FIRST_PORT: u16 = 55505;
pub const LAST_PORT: u16 = 55515;
pub const NOTIFICATION_CAPACITY: usize = 1;
const MAX_UPGRADES: u32 = 16;
const STOP_TIMEOUT: Duration = Duration::from_secs(8);

pub type ServerFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum ActorFault {
    #[error("the controller is busy")]
    Busy,
    #[error("the controller is unavailable")]
    Unavailable,
}

/// The native composition assigns this port to the actor's UI ingress.
/// Each identity belongs to one authenticated socket. The notification
/// channel is an in-flight handoff, not a second application queue.
pub trait UiActor: Send + Sync + 'static {
    fn open(&self, session: ActorSession) -> Result<mpsc::Receiver<Value>, ActorFault>;
    fn request(
        &self,
        session: ActorSession,
        request: Value,
    ) -> ServerFuture<'_, Result<Value, ActorFault>>;
    fn close(&self, session: ActorSession);
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StartupImpact {
    AutomationContinues,
    SetupUnavailable,
}

#[derive(Clone)]
pub struct BindRequest {
    pub assets: StaticAssets,
    pub impact: StartupImpact,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UiEndpoint {
    address: SocketAddrV4,
}

impl UiEndpoint {
    pub fn address(self) -> SocketAddrV4 {
        self.address
    }

    pub fn origin(self) -> String {
        format!("http://{}", self.address)
    }
}

/// Pass this directly to the host's UI navigation. Formatting never exposes
/// the launch code. The fragment must never be logged by the recipient.
pub struct LaunchUrl(zeroize::Zeroizing<String>);

impl LaunchUrl {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for LaunchUrl {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("LaunchUrl([redacted])")
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum ServerFault {
    #[error("the local UI listener could not start")]
    Bind(StartupImpact),
    #[error("the local UI server is stopping")]
    Stopping,
    #[error("the local UI server did not stop in time")]
    StopTimeout,
    #[error("the local UI task stopped unexpectedly")]
    TaskFailed,
}

impl ServerFault {
    pub fn diagnostic(self) -> Option<(ProblemCode, Severity)> {
        match self {
            Self::Bind(StartupImpact::AutomationContinues) => {
                Some((ProblemCode("ui.bind_failed"), Severity::Error))
            }
            Self::Bind(StartupImpact::SetupUnavailable) => {
                Some((ProblemCode("ui.setup_unavailable"), Severity::Critical))
            }
            _ => None,
        }
    }
}

pub trait UiServer {
    fn start(&self, request: BindRequest) -> ServerFuture<'_, Result<UiEndpoint, ServerFault>>;
    fn issue_launch(&self) -> ServerFuture<'_, Result<LaunchUrl, AuthFault>>;
    fn stop(&self) -> ServerFuture<'_, Result<(), ServerFault>>;
}

#[derive(Clone)]
struct WebState {
    endpoint: UiEndpoint,
    assets: StaticAssets,
    actor: Arc<dyn UiActor>,
    sessions: Arc<Mutex<Sessions>>,
    next_id: Arc<AtomicU64>,
    upgrades: Arc<Semaphore>,
    cancel: CancellationToken,
}

struct Running {
    state: WebState,
    task: JoinHandle<io::Result<()>>,
    joined: Option<bool>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.state.cancel.cancel();
    }
}

pub struct LoopbackServer {
    actor: Arc<dyn UiActor>,
    state: AsyncMutex<Option<Running>>,
    next_id: Arc<AtomicU64>,
}

impl LoopbackServer {
    pub fn new(actor: Arc<dyn UiActor>) -> Self {
        Self {
            actor,
            state: AsyncMutex::new(None),
            next_id: Arc::new(AtomicU64::new(1)),
        }
    }

    /// Only the configured loopback port and the operating system fallback are tried.
    pub async fn start_preferred(
        &self,
        request: BindRequest,
        preferred: Option<u16>,
    ) -> Result<UiEndpoint, ServerFault> {
        match preferred {
            Some(port @ 1024..=65535) if port != FIRST_PORT => {
                self.start_at(request, [port, 0].into_iter()).await
            }
            _ => self.start(request).await,
        }
    }

    async fn start_at(
        &self,
        request: BindRequest,
        ports: impl Iterator<Item = u16>,
    ) -> Result<UiEndpoint, ServerFault> {
        let mut current = self.state.lock().await;
        if let Some(running) = current.as_ref() {
            if running.state.cancel.is_cancelled() {
                return Err(ServerFault::Stopping);
            }
            if running.task.is_finished() {
                return Err(ServerFault::TaskFailed);
            }
            return Ok(running.state.endpoint);
        }
        let listener = bind(ports)
            .await
            .map_err(|_| ServerFault::Bind(request.impact))?;
        let port = listener
            .local_addr()
            .map_err(|_| ServerFault::Bind(request.impact))?
            .port();
        let endpoint = UiEndpoint {
            address: SocketAddrV4::new(Ipv4Addr::LOCALHOST, port),
        };
        let state = WebState {
            endpoint,
            assets: request.assets,
            actor: self.actor.clone(),
            sessions: Arc::new(Mutex::new(Sessions::default())),
            next_id: self.next_id.clone(),
            upgrades: Arc::new(Semaphore::new(MAX_UPGRADES as usize)),
            cancel: CancellationToken::new(),
        };
        let router = http::router(state.clone());
        let cancel = state.cancel.clone();
        let task = tokio::spawn(async move {
            axum::serve(listener, router)
                .with_graceful_shutdown(cancel.cancelled_owned())
                .await
        });
        *current = Some(Running {
            state,
            task,
            joined: None,
        });
        Ok(endpoint)
    }
}

impl UiServer for LoopbackServer {
    fn start(&self, request: BindRequest) -> ServerFuture<'_, Result<UiEndpoint, ServerFault>> {
        Box::pin(self.start_at(request, (FIRST_PORT..=LAST_PORT).chain([0])))
    }

    fn issue_launch(&self) -> ServerFuture<'_, Result<LaunchUrl, AuthFault>> {
        Box::pin(async move {
            let current = self.state.lock().await;
            let running = current
                .as_ref()
                .filter(|running| {
                    !running.state.cancel.is_cancelled() && !running.task.is_finished()
                })
                .ok_or(AuthFault::Unavailable)?;
            let code = running
                .state
                .sessions
                .lock()
                .map_err(|_| AuthFault::Unavailable)?
                .issue_launch_code()?;
            Ok(LaunchUrl(zeroize::Zeroizing::new(format!(
                "{}/#launch={}",
                running.state.endpoint.origin(),
                code.as_str()
            ))))
        })
    }

    fn stop(&self) -> ServerFuture<'_, Result<(), ServerFault>> {
        Box::pin(async move {
            let mut current = self.state.lock().await;
            let Some(running) = current.as_mut() else {
                return Ok(());
            };
            running.state.cancel.cancel();

            // The HTTP server and upgraded sessions have separate lifetimes.
            // Keep the handle on timeout so composition can retry shutdown.
            let result = tokio::time::timeout(STOP_TIMEOUT, async {
                let succeeded = if let Some(succeeded) = running.joined {
                    succeeded
                } else {
                    let succeeded = matches!((&mut running.task).await, Ok(Ok(())));
                    running.joined = Some(succeeded);
                    succeeded
                };
                let permit = running
                    .state
                    .upgrades
                    .acquire_many(MAX_UPGRADES)
                    .await
                    .map_err(|_| ServerFault::TaskFailed)?;
                drop(permit);
                if succeeded {
                    Ok(())
                } else {
                    Err(ServerFault::TaskFailed)
                }
            })
            .await
            .map_err(|_| ServerFault::StopTimeout)?;
            *current = None;
            result
        })
    }
}

async fn bind(ports: impl Iterator<Item = u16>) -> io::Result<TcpListener> {
    let mut last = io::ErrorKind::AddrNotAvailable.into();
    for port in ports {
        let address = SocketAddrV4::new(Ipv4Addr::LOCALHOST, port);
        match TcpListener::bind(address).await {
            Ok(listener) => return Ok(listener),
            Err(error) => last = error,
        }
    }
    Err(last)
}

#[cfg(test)]
mod tests;
