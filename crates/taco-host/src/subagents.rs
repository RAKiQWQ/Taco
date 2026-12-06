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
    BridgeBroker, BridgeRequest, BridgeResponse, BridgeWorkerConfig, run_bridge_worker,
};
pub use mcp::{MCP_PROTOCOL_VERSION, McpError, SenderThread, T3McpClient};
pub use settings::{
    DelegationMode, HubSettings, PeerSettings, PeerTransport, SubagentSettings, TABLE_OWNER,
};
pub use store::{NewSubagentTask, SubagentStore, SubagentTask, TaskStatus};
pub use supervisor::SubagentSupervisor;
pub use tools::{
    SUBAGENT_CANCEL_TOOL, SUBAGENT_INSPECT_TOOL, SUBAGENT_PEERS_TOOL, SUBAGENT_SEND_TOOL,
    SUBAGENT_SPAWN_TOOL, SUBAGENT_WAIT_TOOL, subagent_tool_specs, subagent_tools,
};

use std::{
    fmt::Write,
    path::PathBuf,
    sync::{Arc, Mutex},
};
use taco_core::RegistrationId;
use taco_kernel::{Clock, Registry, SettingsError};
use tokio::sync::Notify;

struct CachedSettings {
    registration: RegistrationId,
    settings: Result<Arc<SubagentSettings>, SettingsError>,
}

/// Shared coordinator owning the remote subagent store, T3 MCP client, and reverse-bridge broker.
pub struct Subagents {
    registry: Arc<Registry>,
    store: Arc<SubagentStore>,
    broker: Arc<BridgeBroker>,
    mcp: Arc<T3McpClient>,
    wake: Arc<Notify>,
    cached: Mutex<Option<CachedSettings>>,
}

impl Subagents {
    /// Open `subagents.db` and bind to `registry`.
    pub async fn open(
        db_path: PathBuf,
        registry: Arc<Registry>,
        clock: Arc<dyn Clock>,
    ) -> Result<Arc<Self>, String> {
        let store = SubagentStore::open(db_path, clock).await?;
        let broker = BridgeBroker::new();
        let mcp = T3McpClient::new(broker.clone())?;
        Ok(Arc::new(Self {
            registry,
            store,
            broker,
            mcp,
            wake: Arc::new(Notify::new()),
            cached: Mutex::new(None),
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

    /// Read and cache `[subagents]` settings for the current registry view.
    pub fn current_settings(&self) -> Result<Arc<SubagentSettings>, SettingsError> {
        let view = self.registry.view();
        let mut guard = self
            .cached
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(cached) = &*guard
            && cached.registration == view.config.registration
        {
            return cached.settings.clone();
        }
        let parsed = SubagentSettings::from_document(&view.config.document).map(Arc::new);
        *guard = Some(CachedSettings {
            registration: view.config.registration,
            settings: parsed.clone(),
        });
        parsed
    }

    /// Render the dynamic delegation policy and peer roster injected into owner context each Round.
    pub fn policy_markdown(&self) -> Option<String> {
        let settings = self.current_settings().ok()?;
        if !settings.enabled {
            return None;
        }
        let mut out = String::from("## Subagent & Remote T3 Code Orchestration\n\n");
        match settings.mode {
            DelegationMode::Proactive => {
                out.push_str(
                    "Proactive multi-agent delegation is **active**. Do not wait for the owner to \
                     ask for subagents: whenever a request involves parallelizable exploration, \
                     coding on a remote peer, isolated git worktree changes, test verification, or \
                     independent review angles, proactively fan out subtasks in parallel using \
                     `subagent_spawn` (for remote T3 Code peers) or `session_send` (for local \
                     child Sessions), then coordinate via `subagent_wait`, `subagent_send`, or \
                     asynchronous `<subagent_notification>` wake-ups.\n",
                );
            }
            DelegationMode::Explicit => {
                out.push_str(
                    "Explicit multi-agent mode is active: spawn remote or local subagents only \
                     when the owner or standing instructions request delegation.\n",
                );
            }
        }
        if settings.peers.is_empty() {
            out.push_str(
                "\nNo remote T3 Code peers are currently registered in `[subagents.peers]`.",
            );
            return Some(out);
        }
        out.push_str("\nConfigured remote T3 Code peers:\n");
        for peer in settings.peers.values() {
            let status = match &peer.transport {
                PeerTransport::Direct { url, .. } => format!("direct `{}`", url.url().as_str()),
                PeerTransport::Bridge => {
                    if self.broker.is_peer_online(&peer.name) {
                        "reverse-bridge `online`".to_owned()
                    } else {
                        "reverse-bridge `offline`".to_owned()
                    }
                }
            };
            let _ = writeln!(
                out,
                "- `{}` ({status}, mode ceiling `{}/{}`)",
                peer.name, peer.runtime_mode, peer.interaction_mode
            );
        }
        out.push_str(
            "\nAlways cite remote T3 threads verbatim by their `link` (`t3-thread://...`) when reporting.",
        );
        Some(out)
    }
}
