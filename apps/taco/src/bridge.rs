use anyhow::{Context, Result, ensure};
use taco_host::{BridgeWorkerConfig, run_bridge_worker};
use tokio_util::sync::CancellationToken;

pub(crate) async fn run(
    hub: String,
    peer: String,
    bridge_token_env: String,
    target: String,
    target_token_env: Option<String>,
) -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("TACO_LOG")
                .unwrap_or_else(|_| "info".into()),
        )
        .with_writer(std::io::stderr)
        .init();
    let bridge_token = std::env::var(&bridge_token_env)
        .with_context(|| format!("read bridge token from env `{bridge_token_env}`"))?;
    ensure!(
        !bridge_token.trim().is_empty(),
        "env `{bridge_token_env}` is empty"
    );
    let target_token = match target_token_env {
        Some(env_name) => {
            let val = std::env::var(&env_name)
                .with_context(|| format!("read target T3 token from env `{env_name}`"))?;
            ensure!(!val.trim().is_empty(), "env `{env_name}` is empty");
            Some(val.trim().to_owned())
        }
        None => None,
    };
    let stop = CancellationToken::new();
    let stop_sig = stop.clone();
    tokio::spawn(async move {
        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = async {
                if let Some(sig) = &mut terminate {
                    let _ = sig.recv().await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => {}
        }
        stop_sig.cancel();
    });
    tracing::info!(%hub, %peer, %target, "Taco reverse bridge connected");
    run_bridge_worker(
        BridgeWorkerConfig {
            hub_url: hub,
            peer,
            bridge_token: bridge_token.trim().to_owned(),
            target_url: target,
            target_token,
        },
        stop,
    )
    .await
    .map_err(|e| anyhow::anyhow!(e))
}
