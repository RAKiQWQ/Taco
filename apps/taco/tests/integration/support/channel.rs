//! Real factory channel fixtures use a child process for their fixed transport credential.
use serde_json::json;
use std::sync::Arc;
use taco_core::PluginSettings;
use taco_host::{SqliteStore, StorePaths};
use taco_kernel::{ChannelAdapter, ChannelCallError, ChannelFault, ChannelSettings, Runtime};
use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};

pub const TELEGRAM: &[u8] = include_bytes!(env!("TACO_FACTORY_TELEGRAM"));

pub fn child(test: &str) -> bool {
    if std::env::var_os("TACO_CHANNEL_TEST_CHILD").is_some() {
        return false;
    }
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test, "--nocapture"])
        .env("TACO_CHANNEL_TEST_CHILD", "1")
        .env("TACO_CHANNEL_FIXTURE_TOKEN", "42:test-secret")
        .status()
        .unwrap();
    assert!(status.success());
    true
}

pub async fn telegram(
    server: &MockServer,
) -> (tempfile::TempDir, Arc<SqliteStore>, Arc<dyn ChannelAdapter>) {
    Mock::given(path("/bot42:test-secret/getMe"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"ok": true, "result": {"id": 42, "username": "FixtureBot"}})),
        )
        .mount(server)
        .await;
    open(TELEGRAM, "token", &server.uri()).await
}

/// Open the factory `plugin` at `base`, filling its `secret` with the fixture token.
pub async fn open(
    plugin: &[u8],
    secret: &str,
    base: &str,
) -> (tempfile::TempDir, Arc<SqliteStore>, Arc<dyn ChannelAdapter>) {
    let root = tempfile::tempdir().unwrap();
    let store = Arc::new(
        SqliteStore::open(
            StorePaths {
                db: root.path().join("taco.db"),
                blobs: root.path().join("blobs"),
                artifacts: root.path().join("artifacts"),
            },
            root.path().join("workspace"),
        )
        .await
        .unwrap(),
    );
    let loaded = taco_wasm::WasmRuntime::new()
        .unwrap()
        .load(plugin, &PluginSettings::default())
        .await
        .unwrap();
    let adapter = loaded
        .channel
        .unwrap()
        .open(
            &ChannelSettings {
                base_url: base.parse().unwrap(),
                secrets: [(secret.into(), "TACO_CHANNEL_FIXTURE_TOKEN".into())].into(),
            },
            super::registered_code(31),
            store.clone(),
        )
        .await
        .unwrap();
    (root, store, adapter)
}

pub fn fault<T>(result: Result<T, ChannelCallError>) -> ChannelFault {
    match result {
        Err(ChannelCallError::Protocol(fault)) => *fault,
        Err(error) => panic!("expected protocol failure: {error}"),
        Ok(_) => panic!("expected protocol failure"),
    }
}

/// Read one batch, then stop before the next request can confirm its protocol state.
pub async fn reading(
    adapter: Arc<dyn ChannelAdapter>,
    protocol: Option<serde_json::Value>,
) -> Result<taco_kernel::ChannelReading, ChannelCallError> {
    let (send, mut readings) = tokio::sync::mpsc::unbounded_channel();
    let stop = tokio_util::sync::CancellationToken::new();
    let cancelled = stop.clone();
    let mut task = tokio::spawn(async move { adapter.receive(protocol, send, cancelled).await });
    let reading = tokio::select! {
        result = readings.recv() => result,
        result = &mut task => { result.unwrap()?; panic!("receiver stopped without a reading") }
    };
    stop.cancel();
    task.await.unwrap()?;
    Ok(reading.unwrap())
}

pub async fn messages(adapter: Arc<dyn ChannelAdapter>) -> Vec<taco_kernel::ChannelMessage> {
    let taco_kernel::ChannelReading::Batch { messages, .. } = reading(adapter, None).await.unwrap()
    else {
        panic!("expected messages")
    };
    messages
}
