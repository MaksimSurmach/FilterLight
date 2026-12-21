use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Default)]
struct NoActor(AtomicUsize);

impl UiActor for NoActor {
    fn open(&self, _: ActorSession) -> Result<mpsc::Receiver<Value>, ActorFault> {
        self.0.fetch_add(1, Ordering::Relaxed);
        Err(ActorFault::Unavailable)
    }

    fn request(&self, _: ActorSession, _: Value) -> ServerFuture<'_, Result<Value, ActorFault>> {
        Box::pin(async { Err(ActorFault::Unavailable) })
    }

    fn close(&self, _: ActorSession) {}
}

fn fixture(impact: StartupImpact) -> BindRequest {
    BindRequest {
        assets: StaticAssets::from_entries(b"<!doctype html><title>Fixture</title>".to_vec(), [])
            .unwrap(),
        impact,
    }
}

#[tokio::test]
async fn preferred_loopback_port_is_used_or_replaced_if_busy() {
    let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let first = LoopbackServer::new(Arc::new(NoActor::default()));
    let second = LoopbackServer::new(Arc::new(NoActor::default()));
    let a = first
        .start_preferred(fixture(StartupImpact::AutomationContinues), Some(port))
        .await
        .unwrap();
    let b = second
        .start_preferred(fixture(StartupImpact::AutomationContinues), Some(port))
        .await
        .unwrap();
    assert_eq!(a.address().port(), port);
    assert_ne!(b.address().port(), port);
    assert!(b.address().ip().is_loopback());
    first.stop().await.unwrap();
    let _rebound = TcpListener::bind(a.address()).await.unwrap();
    second.stop().await.unwrap();
}

#[tokio::test]
async fn occupied_port_uses_next_candidate() {
    // Use an OS-assigned fixture port to avoid contending with parallel
    // tests or the user's existing application on 55505.
    let taken = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let port = taken.local_addr().unwrap().port();
    let second = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let next = second.local_addr().unwrap().port();
    drop(second);

    let server = LoopbackServer::new(Arc::new(NoActor::default()));
    let endpoint = server
        .start_at(
            fixture(StartupImpact::AutomationContinues),
            [port, next].into_iter(),
        )
        .await
        .unwrap();
    assert_eq!(endpoint.address().ip(), &Ipv4Addr::LOCALHOST);
    assert_eq!(endpoint.address().port(), next);
    server.stop().await.unwrap();
}

#[tokio::test]
async fn all_bind_failures_preserve_automation_and_report_setup_impact() {
    let taken = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let candidate = taken.local_addr().unwrap().port();
    let actor = Arc::new(NoActor::default());
    let server = LoopbackServer::new(actor.clone());
    for (impact, diagnostic) in [
        (
            StartupImpact::AutomationContinues,
            (ProblemCode("ui.bind_failed"), Severity::Error),
        ),
        (
            StartupImpact::SetupUnavailable,
            (ProblemCode("ui.setup_unavailable"), Severity::Critical),
        ),
    ] {
        let fault = server
            .start_at(fixture(impact), [candidate].into_iter())
            .await
            .unwrap_err();
        assert_eq!(fault.diagnostic(), Some(diagnostic));
        assert_eq!(
            server.issue_launch().await.unwrap_err(),
            AuthFault::Unavailable
        );
    }
    assert_eq!(actor.0.load(Ordering::Relaxed), 0);
    let endpoint = server
        .start_at(fixture(StartupImpact::AutomationContinues), [0].into_iter())
        .await
        .unwrap();
    assert_ne!(endpoint.address().port(), 0);
    server.stop().await.unwrap();
}

#[test]
fn vite_package_preloads_only_public_assets() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    assert!(matches!(
        StaticAssets::from_vite_directory(root),
        Err(AssetFault::MissingIndex)
    ));
    std::fs::create_dir(root.join("assets")).unwrap();
    std::fs::write(root.join("index.html"), b"fixture entry").unwrap();
    std::fs::write(root.join("assets/index-fixture.js"), b"export {};").unwrap();
    std::fs::write(root.join("assets/index-fixture.js.map"), b"fixture map").unwrap();
    std::fs::write(root.join("THIRD-PARTY-NOTICES.md"), b"fixture licenses").unwrap();
    std::fs::write(root.join("local-file.txt"), b"outside the bundle").unwrap();

    let assets = StaticAssets::from_vite_directory(root).unwrap();
    std::fs::remove_file(root.join("assets/index-fixture.js")).unwrap();
    assert_eq!(assets.get("/").unwrap().body, "fixture entry");
    assert_eq!(assets.get("/index.html").unwrap().body, "fixture entry");
    let script = assets.get("/assets/index-fixture.js").unwrap();
    assert_eq!(script.body, "export {};");
    assert_eq!(script.content_type, "text/javascript; charset=utf-8");
    assert!(assets.get("/THIRD-PARTY-NOTICES.md").is_some());
    assert!(assets.get("/assets/index-fixture.js.map").is_none());
    assert!(assets.get("/local-file.txt").is_none());
}
