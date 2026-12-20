use super::*;
use std::process::Stdio;
use tokio::{process::Command, sync::Notify};

#[derive(Default)]
struct BrowserActor {
    received: Notify,
}

impl UiActor for BrowserActor {
    fn open(&self, _: ActorSession) -> Result<mpsc::Receiver<Value>, ActorFault> {
        // The script calls only config.get. Keep the notification pipe open
        // through the socket's lifetime, without supplying notifications.
        let (sender, receiver) = mpsc::channel(NOTIFICATION_CAPACITY);
        tokio::spawn(async move { sender.closed().await });
        Ok(receiver)
    }

    fn request(
        &self,
        _: ActorSession,
        value: Value,
    ) -> ServerFuture<'_, Result<Value, ActorFault>> {
        Box::pin(async move {
            if value["method"] != "config.get" {
                return Err(ActorFault::Unavailable);
            }
            if value["id"] == 2 {
                self.received.notify_one();
            }
            Ok(json!({"jsonrpc":"2.0","id":value["id"],"result":{"revision":7}}))
        })
    }

    fn close(&self, _: ActorSession) {}
}

#[tokio::test]
#[ignore = "requires FILTERLIGHT_TEST_CHROME pointing to an installed Chromium browser"]
async fn browser_replays_consumed_launch_fragment() {
    let path = std::env::var_os("FILTERLIGHT_TEST_CHROME").expect("Chromium executable path");
    let actor = Arc::new(BrowserActor::default());
    let server = LoopbackServer::new(actor.clone());
    let assets = StaticAssets::from_entries(
        include_bytes!("fixtures/browser.html").to_vec(),
        [(
            "/assets/browser.js".into(),
            include_bytes!("fixtures/browser.js").to_vec(),
        )],
    )
    .unwrap();
    server
        .start(BindRequest {
            assets,
            impact: StartupImpact::AutomationContinues,
        })
        .await
        .unwrap();
    let launch = server.issue_launch().await.unwrap();
    let deadline = Duration::from_secs(12);

    let active_profile = tempfile::tempdir().unwrap();
    let mut active_browser = chromium(&path, active_profile.path(), &launch)
        .stdout(Stdio::null())
        .spawn()
        .expect("start controlled browser");
    timeout(deadline, actor.received.notified())
        .await
        .expect("controlled browser did not authenticate and read the reply");

    active_browser.kill().await.unwrap();

    let replay_profile = tempfile::tempdir().unwrap();
    let replay = timeout(
        deadline,
        chromium(&path, replay_profile.path(), &launch)
            .arg("--dump-dom")
            .output(),
    )
    .await
    .expect("controlled replay timed out")
    .expect("start controlled replay");
    assert!(
        replay.status.success()
            && String::from_utf8_lossy(&replay.stdout).contains(">Launch rejected<"),
        "controlled replay did not reject the launch"
    );
    server.stop().await.unwrap();
}

fn chromium(
    path: &std::ffi::OsStr,
    profile: &std::path::Path,
    launch: &fl_web::LaunchUrl,
) -> Command {
    let mut command = Command::new(path);
    command
        .kill_on_drop(true)
        .stderr(Stdio::null())
        .args([
            "--headless",
            "--disable-background-networking",
            "--disable-component-update",
            "--disable-sync",
            "--no-first-run",
            "--no-proxy-server",
        ])
        .arg(format!("--user-data-dir={}", profile.display()))
        .arg(launch.as_str());
    #[cfg(windows)]
    command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    command
}
