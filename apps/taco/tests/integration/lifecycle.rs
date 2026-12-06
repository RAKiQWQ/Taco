#![expect(clippy::unwrap_used, reason = "test fixtures fail with context")]
use crate::{protocol::Command, support::*};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};
use taco_core::{Entry, EntryBody, EventBody, SessionRecord};
use tokio::{io::AsyncReadExt, net::TcpListener, sync::oneshot};
use tokio_util::sync::CancellationToken;
use wiremock::{
    Mock, MockServer,
    matchers::{body_partial_json, path},
};

async fn command(home: &Path, args: &[&str]) -> std::process::Output {
    tokio::time::timeout(
        Duration::from_secs(30),
        tokio::process::Command::new(env!("CARGO_BIN_EXE_taco"))
            .args(args)
            .env("TACO_HOME", home)
            .output(),
    )
    .await
    .unwrap()
    .unwrap()
}

async fn cli(home: &Path, args: &[&str]) -> Value {
    let output = command(home, args).await;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[tokio::test]
async fn halt_waits_for_the_run_and_send_wait_returns_its_halted_outcome() {
    let embeddings_server = MockServer::start().await;
    embeddings(&embeddings_server).await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let stop = CancellationToken::new();
    let server_stop = stop.clone();
    let (arrived, request) = oneshot::channel();
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        stream.read_exact(&mut [0; 1]).await.unwrap();
        arrived.send(()).unwrap();
        server_stop.cancelled().await;
        drop(stream);
    });
    let config = Daemon::config(&embeddings_server, "openai-compatible").replacen(
        &format!("base_url = {:?}", embeddings_server.uri()),
        &format!("base_url = \"http://{address}\""),
        1,
    );
    let mut daemon = Daemon::start_config(&config).await;
    let home = daemon.root.path().to_owned();
    let sender = tokio::spawn(async move { cli(&home, &["send", "--wait", "keep working"]).await });
    tokio::time::timeout(Duration::from_secs(30), request)
        .await
        .unwrap()
        .unwrap();
    let running = cli(daemon.root.path(), &["sessions"]).await;
    let id = running[0]["id"].as_str().unwrap();
    assert_eq!(running[0]["running"], true);
    assert!(running[0]["waiting"].is_null());
    let halted = cli(daemon.root.path(), &["halt"]).await;
    assert_eq!(halted["halted"]["sessions"][0]["id"], id);
    assert_eq!(halted["halted"]["stopped"], json!([]));
    let waited = sender.await.unwrap();
    assert_eq!(waited["end"]["kind"], "halted");
    let idle = cli(daemon.root.path(), &["sessions"]).await;
    assert_eq!(idle[0]["running"], false);
    assert!(idle[0]["waiting"].is_null());
    let entries: Vec<Entry> =
        serde_json::from_value(cli(daemon.root.path(), &["log", "--session", id]).await).unwrap();
    assert!(entries.iter().any(|entry| matches!(
        &entry.body,
        EntryBody::EventConsumed { event } if matches!(&event.body, EventBody::Halt(..))
    )));
    stop.cancel();
    server.await.unwrap();
    daemon.stop().await;
}

#[tokio::test]
async fn archive_releases_the_name_but_keeps_history_addressable_by_id() {
    let service = MockServer::start().await;
    embeddings(&service).await;
    Mock::given(path("/chat/completions"))
        .respond_with(response(
            json!({ "role": "assistant", "content": "done" }),
            "stop",
        ))
        .mount(&service)
        .await;
    let mut daemon = Daemon::start(&service, "openai-compatible").await;
    let home = daemon.root.path();
    let waited = cli(home, &["send", "--wait", "hello"]).await;
    let id = waited["session_id"].as_str().unwrap();
    let inspection = cli(home, &["inspect"]).await;
    assert!(!command(home, &["archive"]).await.status.success());
    assert_eq!(cli(home, &["sessions"]).await[0]["id"], id);
    assert!(
        !command(home, &["send", "--session", "main/missing", "hello"])
            .await
            .status
            .success()
    );
    assert_eq!(
        cli(home, &["archive", "main"]).await["archived"]["sessions"][0]["id"],
        id
    );
    assert!(
        !command(home, &["send", "--session", id, "hello"])
            .await
            .status
            .success()
    );
    assert_eq!(cli(home, &["sessions"]).await, json!([]));
    let archived = cli(home, &["sessions", "--archived"]).await;
    let records: Vec<SessionRecord> = serde_json::from_value(archived).unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].id.to_string(), id);
    assert!(records[0].archived_at.is_some());
    let entries: Vec<Entry> =
        serde_json::from_value(cli(home, &["log", "--session", id]).await).unwrap();
    assert!(!entries.is_empty());
    assert_eq!(cli(home, &["inspect", "--session", id]).await, inspection);
    let by_name = command(home, &["log", "--session", "main"]).await;
    assert!(!by_name.status.success());
    assert!(String::from_utf8_lossy(&by_name.stderr).contains(id));
    daemon
        .connect()
        .await
        .request(Command::Subscribe {
            session: "main".into(),
        })
        .await
        .unwrap();
    let active = cli(home, &["sessions"]).await;
    assert_eq!(active[0]["name"], "main");
    assert_ne!(active[0]["id"], id);
    let by_name = cli(home, &["log", "--session", "main"]).await;
    assert_eq!(by_name, json!([]));
    assert_eq!(
        cli(home, &["log", "--session", id]).await,
        serde_json::to_value(entries).unwrap()
    );
    daemon.stop().await;
}

#[tokio::test]
async fn migration_restores_the_session_log_plan_and_registered_model() {
    let service = MockServer::start().await;
    embeddings(&service).await;
    Mock::given(path("/chat/completions"))
        .and(body_partial_json(json!({ "model": "mock" })))
        .respond_with(response(
            json!({ "role": "assistant", "content": "The migration record is ready." }),
            "stop",
        ))
        .mount(&service)
        .await;
    let mut source = Daemon::start(&service, "openai-compatible").await;
    let home = source.root.path();
    let sent = cli(home, &["send", "--wait", "Keep this migration record."]).await;
    assert_eq!(sent["end"]["kind"], "completed");
    let session = sent["session_id"].as_str().unwrap();
    let log = cli(home, &["log", "--session", session]).await;
    let plan = cli(home, &["inspect", "--session", session]).await;

    source.stop().await;
    let home = source.root.path();
    tokio::fs::write(home.join("workspace/notes.txt"), "keep-workspace-artifact")
        .await
        .unwrap();
    tokio::fs::create_dir_all(home.join(".data/target"))
        .await
        .unwrap();
    tokio::fs::write(home.join(".data/target/build.tmp"), "ephemeral")
        .await
        .unwrap();
    tokio::fs::write(home.join("config.toml"), "[unapplied")
        .await
        .unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let dest = tempfile::tempdir().unwrap();
    let archive = scratch.path().join("backup.taco.zst");
    let archive_str = archive.to_str().unwrap();
    for (dir, operation) in [(home, "export"), (dest.path(), "import")] {
        let output = command(dir, &[operation, archive_str]).await;
        assert!(
            output.status.success(),
            "{operation}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    assert_eq!(
        tokio::fs::read_to_string(dest.path().join("workspace/notes.txt"))
            .await
            .unwrap(),
        "keep-workspace-artifact"
    );
    assert!(!dest.path().join(".data/target").exists());

    // Importing a corrupt archive fails cleanly without clobbering the restored home.
    let bad_archive = scratch.path().join("corrupt.taco.zst");
    tokio::fs::write(&bad_archive, b"not-a-valid-zst-bundle")
        .await
        .unwrap();
    let bad = command(dest.path(), &["import", bad_archive.to_str().unwrap()]).await;
    assert!(!bad.status.success());

    let mut restored = Daemon::start_home(dest).await;
    let home = restored.root.path();
    assert_eq!(cli(home, &["log", "--session", session]).await, log);
    assert_eq!(cli(home, &["inspect", "--session", session]).await, plan);
    let resumed = cli(home, &["send", "--session", session, "--wait", "Continue."]).await;
    assert_eq!(resumed["session_id"], session);
    assert_eq!(resumed["end"]["kind"], "completed");
    restored.stop().await;
}

#[tokio::test]
async fn env_bootstrap_initializes_empty_home_once_and_restart_preserves_running_generation() {
    let service = MockServer::start().await;
    let home_dir = tempfile::tempdir().unwrap();

    let (mut first, _err1) = spawn_env_daemon(home_dir.path(), &service.uri()).await;
    let status1 = cli(home_dir.path(), &["status", "--json"]).await;
    assert_eq!(status1["registration"], 1);
    first.kill().await.unwrap();
    first.wait().await.unwrap();

    // Leave an uncommitted edit in config.toml while stopped, then restart `serve` with env vars.
    let edited = tokio::fs::read_to_string(home_dir.path().join("config.toml"))
        .await
        .unwrap()
        .replace("max_rounds = 24", "max_rounds = 12");
    tokio::fs::write(home_dir.path().join("config.toml"), edited)
        .await
        .unwrap();

    let (mut second, _err2) = spawn_env_daemon(home_dir.path(), &service.uri()).await;
    let status2 = cli(home_dir.path(), &["status", "--json"]).await;
    assert_eq!(
        status2["registration"], 1,
        "restart must never auto-apply uncommitted home edits"
    );
    assert_eq!(status2["configuration"]["home"]["state"], "changed");
    assert_eq!(status2["needs_attention"][0]["kind"], "unregistered");
    second.kill().await.unwrap();
    second.wait().await.unwrap();
}

async fn spawn_env_daemon(
    home: &Path,
    base_url: &str,
) -> (
    tokio::process::Child,
    tokio::io::Lines<tokio::io::BufReader<tokio::process::ChildStderr>>,
) {
    use tokio::io::AsyncBufReadExt;
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_taco"))
        .arg("serve")
        .env("TACO_HOME", home)
        .env("TACO_BASE_URL", base_url)
        .env("TACO_MODEL", "mock")
        .env("TACO_API_KEY", "test-key")
        .env("TACO_TIMEZONE", "UTC")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut stderr = tokio::io::BufReader::new(child.stderr.take().unwrap()).lines();
    tokio::time::timeout(Duration::from_secs(30), async {
        let mut ready = false;
        while let Some(line) = stderr.next_line().await.unwrap() {
            if line.contains("Taco ready") {
                ready = true;
                break;
            }
        }
        assert!(ready, "daemon exited before Taco ready");
    })
    .await
    .unwrap();
    (child, stderr)
}
