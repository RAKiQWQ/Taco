//! Configuration parser and validation for the `[subagents]` table in `config.toml`.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeMap, net::SocketAddr};
use taco_core::BaseUrl;
use taco_kernel::{ConfigTable, KernelSettings, SettingsError, TableOwner, parse_table};

const DEFAULT_MAX_CONCURRENT: usize = 8;
const DEFAULT_RUNTIME_MODE: &str = "full-access";
const DEFAULT_INTERACTION_MODE: &str = "default";

const VALID_RUNTIME_MODES: [&str; 4] = [
    "approval-required",
    "auto-accept-edits",
    "auto",
    "full-access",
];
const VALID_INTERACTION_MODES: [&str; 2] = ["default", "plan"];

/// Multi-agent delegation policy, modeled after Codex's `MultiAgentMode`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DelegationMode {
    /// Proactively parallelize independent exploration, implementation, review, or verification
    /// work across subagents without waiting for an explicit owner prompt.
    #[default]
    Proactive,
    /// Only spawn subagents when the owner or standing instructions explicitly request delegation.
    Explicit,
}

/// Optional reverse-bridge HTTP listener hosted by `taco serve` for NAT/localhost edge peers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HubSettings {
    /// Socket address (`[::]:8080`, `0.0.0.0:8080`, or `[::1]:0`) bound by the bridge hub.
    pub listen: SocketAddr,
    /// Environment variable holding the shared Bearer secret presented by `taco bridge` workers.
    pub token_env: String,
}

/// How Taco reaches a remote T3 Code environment's `/mcp` endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PeerTransport {
    /// Outbound HTTP/HTTPS directly to `<url>/mcp` (supports bracketed IPv6 literals and DNS).
    Direct {
        /// Base URL of the remote T3 Code server, such as `http://[2001:db8::1]:3773`.
        url: BaseUrl,
        /// Optional environment variable holding the remote T3 Code Bearer token.
        token_env: Option<String>,
    },
    /// Reverse tunnel polled outbound by `taco bridge --peer <name>` against `[subagents.hub]`.
    Bridge,
}

/// Validated settings for one named remote T3 Code peer under `[subagents.peers.<name>]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerSettings {
    /// Short peer identifier used in `subagent_spawn`.
    pub name: String,
    /// Direct HTTP(S)/IPv6 or reverse-bridge transport.
    pub transport: PeerTransport,
    /// Default T3 Code `projectId` when `subagent_spawn` omits `project_id` and `scratch`.
    pub default_project_id: Option<String>,
    /// Default T3 Code `providerInstanceId` for launched threads.
    pub default_provider: Option<String>,
    /// Default model ID for launched threads when `model` is omitted.
    pub default_model: Option<String>,
    /// Maximum T3 runtime mode (`T3-Mode-Limit` ceiling) sent on forwarded calls.
    pub runtime_mode: String,
    /// Maximum T3 interaction mode (`default` or `plan`) sent on forwarded calls.
    pub interaction_mode: String,
}

/// Validated `[subagents]` settings parsed from `config.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubagentSettings {
    /// Whether `[subagents]` was configured and enabled.
    pub enabled: bool,
    /// Proactive vs explicit-only delegation policy.
    pub mode: DelegationMode,
    /// Maximum concurrent open remote subagent tasks tracked by the follower.
    pub max_concurrent: usize,
    /// Optional reverse-bridge listener configuration.
    pub hub: Option<HubSettings>,
    /// Configured remote T3 Code peers keyed by short name.
    pub peers: BTreeMap<String, PeerSettings>,
}

impl Default for SubagentSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: DelegationMode::Proactive,
            max_concurrent: DEFAULT_MAX_CONCURRENT,
            hub: None,
            peers: BTreeMap::new(),
        }
    }
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawSubagents {
    enabled: Option<bool>,
    mode: DelegationMode,
    max_concurrent: usize,
    hub: Option<RawHub>,
    peers: BTreeMap<String, RawPeer>,
}

impl Default for RawSubagents {
    fn default() -> Self {
        Self {
            enabled: None,
            mode: DelegationMode::Proactive,
            max_concurrent: DEFAULT_MAX_CONCURRENT,
            hub: None,
            peers: BTreeMap::new(),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawHub {
    listen: String,
    token_env: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPeer {
    #[serde(default = "default_peer_kind")]
    kind: String,
    url: Option<BaseUrl>,
    token_env: Option<String>,
    default_project_id: Option<String>,
    default_provider: Option<String>,
    default_model: Option<String>,
    #[serde(default = "default_runtime_mode")]
    runtime_mode: String,
    #[serde(default = "default_interaction_mode")]
    interaction_mode: String,
}

fn default_peer_kind() -> String {
    "t3-mcp".into()
}
fn default_runtime_mode() -> String {
    DEFAULT_RUNTIME_MODE.into()
}
fn default_interaction_mode() -> String {
    DEFAULT_INTERACTION_MODE.into()
}

impl SubagentSettings {
    /// Parse and validate `[subagents]` from a configuration document.
    pub fn from_document(document: &Value) -> Result<Self, SettingsError> {
        if document.get("subagents").is_none_or(Value::is_null) {
            return Ok(Self::default());
        }
        let raw: RawSubagents = parse_table(document, "subagents")?;
        if raw.max_concurrent == 0 || raw.max_concurrent > 64 {
            return Err(SettingsError::new(
                "subagents",
                "max_concurrent must be between 1 and 64",
            ));
        }
        let hub = raw.hub.map(parse_hub).transpose()?;
        let mut peers = BTreeMap::new();
        for (name, peer) in raw.peers {
            validate_peer_name(&name)?;
            let parsed = parse_peer(&name, peer, hub.is_some())?;
            peers.insert(name, parsed);
        }
        let enabled = raw.enabled.unwrap_or(true);
        Ok(Self {
            enabled,
            mode: raw.mode,
            max_concurrent: raw.max_concurrent,
            hub,
            peers,
        })
    }
}

fn parse_hub(raw: RawHub) -> Result<HubSettings, SettingsError> {
    let listen: SocketAddr = raw.listen.parse().map_err(|error| {
        SettingsError::new(
            "subagents",
            format!("invalid hub.listen `{}`: {error}", raw.listen),
        )
    })?;
    let token_env = non_empty(raw.token_env, "hub.token_env")?;
    Ok(HubSettings { listen, token_env })
}

fn validate_peer_name(name: &str) -> Result<(), SettingsError> {
    if name.is_empty()
        || name.len() > 48
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(SettingsError::new(
            "subagents",
            format!("invalid peer name `{name}`: use 1..=48 ASCII letters, digits, '-' or '_'"),
        ));
    }
    Ok(())
}

fn parse_peer(name: &str, raw: RawPeer, has_hub: bool) -> Result<PeerSettings, SettingsError> {
    if !VALID_RUNTIME_MODES.contains(&raw.runtime_mode.as_str()) {
        return Err(SettingsError::new(
            "subagents",
            format!("peer `{name}`: invalid runtime_mode `{}`", raw.runtime_mode),
        ));
    }
    if !VALID_INTERACTION_MODES.contains(&raw.interaction_mode.as_str()) {
        return Err(SettingsError::new(
            "subagents",
            format!(
                "peer `{name}`: invalid interaction_mode `{}`",
                raw.interaction_mode
            ),
        ));
    }
    let transport = match raw.kind.as_str() {
        "t3-mcp" => {
            let url = raw.url.ok_or_else(|| {
                SettingsError::new(
                    "subagents",
                    format!("peer `{name}` with kind `t3-mcp` requires `url`"),
                )
            })?;
            let token_env = raw
                .token_env
                .map(|v| non_empty(v, "token_env"))
                .transpose()?;
            PeerTransport::Direct { url, token_env }
        }
        "t3-bridge" => {
            if !has_hub {
                return Err(SettingsError::new(
                    "subagents",
                    format!("peer `{name}` uses `t3-bridge` but `[subagents.hub]` is missing"),
                ));
            }
            PeerTransport::Bridge
        }
        other => {
            return Err(SettingsError::new(
                "subagents",
                format!("peer `{name}`: unknown kind `{other}` (expected `t3-mcp` or `t3-bridge`)"),
            ));
        }
    };
    Ok(PeerSettings {
        name: name.to_owned(),
        transport,
        default_project_id: clean_opt(raw.default_project_id),
        default_provider: clean_opt(raw.default_provider),
        default_model: clean_opt(raw.default_model),
        runtime_mode: raw.runtime_mode,
        interaction_mode: raw.interaction_mode,
    })
}

fn non_empty(value: String, field: &str) -> Result<String, SettingsError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(SettingsError::new(
            "subagents",
            format!("{field} cannot be empty"),
        ));
    }
    Ok(trimmed.to_owned())
}

fn clean_opt(value: Option<String>) -> Option<String> {
    value.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
}

/// Owner of the `[subagents]` configuration table.
pub const TABLE_OWNER: TableOwner = TableOwner {
    tables: &[ConfigTable::Single("subagents")],
    declare: |document, _kernel: &KernelSettings| {
        let _ = SubagentSettings::from_document(document)?;
        Ok(Vec::new())
    },
};
