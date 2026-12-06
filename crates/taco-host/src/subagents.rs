//! Proactive multi-agent & cross-machine T3 Code orchestration (`[subagents]`).
//!
//! Combines `openai/codex`'s proactive delegation lifecycle (`spawn`, `send`, `wait`, `cancel`,
//! `<subagent_notification>`) with `pingdotgg/t3code`'s Streamable HTTP `/mcp` (`2025-06-18`)
//! orchestration protocol over native IPv6/HTTPS (`t3-mcp`) or an outbound reverse tunnel
//! (`t3-bridge` via `taco bridge`).
pub mod bridge;
pub mod mcp;
mod oauth;
pub mod settings;
pub mod store;
mod supervisor;
mod tools;

pub use bridge::{
    BridgeBroker, BridgeCallError, BridgeRequest, BridgeResponse, BridgeWorkerConfig,
    BridgeWorkerError, run_bridge_worker,
};
pub use mcp::{MCP_PROTOCOL_VERSION, McpError, SenderThread, T3McpClient};
pub use settings::{
    DelegationMode, HubSettings, PeerSettings, PeerTransport, SubagentSettings, TABLE_OWNER,
};
pub use store::{NewReservation, SubagentStore, SubagentStoreError, SubagentTask, TaskStatus};
pub use supervisor::SubagentSupervisor;
pub use tools::{
    SUBAGENT_CANCEL_TOOL, SUBAGENT_INSPECT_TOOL, SUBAGENT_PEERS_TOOL, SUBAGENT_SEND_TOOL,
    SUBAGENT_SPAWN_TOOL, SUBAGENT_WAIT_TOOL, subagent_tool_specs, subagent_tools,
};

use crate::settings_cache::SettingsCache;
use std::{
    fmt::Write,
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, Mutex},
};
use taco_core::SessionId;
use taco_kernel::{Clock, Registry, SettingsError, Store};
use tokio::sync::Notify;

/// Errors raised when opening or supervising the `[subagents]` subsystem.
#[derive(Debug, thiserror::Error)]
pub enum SubagentError {
    /// Durable task store failed.
    #[error(transparent)]
    Store(#[from] SubagentStoreError),
    /// MCP client initialization failed.
    #[error(transparent)]
    Mcp(#[from] McpError),
    /// Background supervisor failed to shut down cleanly.
    #[error("subagent supervisor failed: {0}")]
    Supervisor(String),
}

#[derive(Default, Clone)]
struct HubHealth {
    bound_addr: Option<SocketAddr>,
    problem: Option<String>,
}

/// Shared coordinator owning the remote subagent store, T3 MCP client, and reverse-bridge broker.
pub struct Subagents {
    registry: Arc<Registry>,
    session_store: Arc<dyn Store>,
    store: Arc<SubagentStore>,
    broker: Arc<BridgeBroker>,
    mcp: Arc<T3McpClient>,
    wake: Arc<Notify>,
    cached: SettingsCache<SubagentSettings>,
    hub_health: Mutex<HubHealth>,
}

impl Subagents {
    /// Open `subagents.db` and bind to `registry` and `session_store`.
    pub async fn open(
        db_path: PathBuf,
        registry: Arc<Registry>,
        session_store: Arc<dyn Store>,
        clock: Arc<dyn Clock>,
    ) -> Result<Arc<Self>, SubagentError> {
        let store = SubagentStore::open(db_path, clock).await?;
        let broker = BridgeBroker::new();
        let mcp = T3McpClient::new(broker.clone())?;
        Ok(Arc::new(Self {
            registry,
            session_store,
            store,
            broker,
            mcp,
            wake: Arc::new(Notify::new()),
            cached: SettingsCache::default(),
            hub_health: Mutex::new(HubHealth::default()),
        }))
    }

    /// Durable SQLite task store.
    pub fn store(&self) -> &Arc<SubagentStore> {
        &self.store
    }

    /// Reverse-bridge broker.
    pub fn broker(&self) -> &Arc<BridgeBroker> {
        &self.broker
    }

    /// T3 Code `/mcp` HTTP client.
    pub fn mcp(&self) -> &Arc<T3McpClient> {
        &self.mcp
    }

    /// Wake the background supervisor immediately after launching, following up, or reconfiguring.
    pub fn notify_supervisor(&self) {
        self.wake.notify_one();
    }

    pub(crate) fn wake_handle(&self) -> Arc<Notify> {
        self.wake.clone()
    }

    pub(crate) fn set_hub_state(&self, bound_addr: Option<SocketAddr>, problem: Option<String>) {
        *self
            .hub_health
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = HubHealth {
            bound_addr,
            problem,
        };
    }

    pub(crate) fn hub_state(&self) -> (Option<SocketAddr>, Option<String>) {
        let guard = self
            .hub_health
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (guard.bound_addr, guard.problem.clone())
    }

    pub(crate) async fn session_name(&self, id: SessionId) -> String {
        self.session_store
            .session(id)
            .await
            .ok()
            .flatten()
            .map_or_else(|| id.to_string(), |s| s.name.to_string())
    }

    /// Read and cache `[subagents]` settings for the current registry view.
    pub fn current_settings(&self) -> Result<Arc<SubagentSettings>, SettingsError> {
        self.cached.get(&self.registry.view(), |doc, _| {
            SubagentSettings::from_document(doc)
        })
    }

    /// Render the stable delegation policy and configured peer roster for owner context.
    ///
    /// Live connectivity (`online`/`offline`) is intentionally omitted here so the prompt head
    /// stays deterministic across rounds for provider prefix caching; `subagent_peers` reports
    /// live bridge status on demand.
    pub fn policy_markdown(&self) -> Option<String> {
        let settings = self.current_settings().ok()?;
        if !settings.enabled {
            return None;
        }
        let mut out = String::from("## Subagent Delegation Policy\n\n");
        match settings.mode {
            DelegationMode::Proactive => {
                out.push_str(
                    "Proactive delegation is **active**: decompose parallelizable exploration, \
                     isolated worktree coding, test runs, or independent reviews across \
                     `subagent_spawn` (remote T3 Code peers) or `session_send` (local child \
                     Sessions) without waiting to be asked.\n",
                );
            }
            DelegationMode::Explicit => {
                out.push_str(
                    "Explicit delegation mode is active: spawn remote or local subagents only \
                     when requested by the owner or standing instructions.\n",
                );
            }
        }
        if settings.peers.is_empty() {
            out.push_str(
                "\nNo remote T3 Code peers are currently registered in `[subagents.peers]`.",
            );
            return Some(out);
        }
        out.push_str(
            "\nConfigured `[subagents.peers]` (query live status via `subagent_peers`):\n",
        );
        for peer in settings.peers.values() {
            let transport = match &peer.transport {
                PeerTransport::Direct { url, .. } => format!("direct `{}`", url.url().as_str()),
                PeerTransport::Bridge => "reverse-bridge".to_owned(),
            };
            let _ = writeln!(
                out,
                "- `{}` ({transport}, mode ceiling `{}/{}`)",
                peer.name, peer.runtime_mode, peer.interaction_mode
            );
        }
        Some(out)
    }
}
