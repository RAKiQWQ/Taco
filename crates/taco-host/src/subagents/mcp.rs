//! Streamable HTTP MCP (`2025-06-18`) client compatible with `pingdotgg/t3code` `/mcp`.
//!
//! Mirrors `PeerMcpClient.ts` in T3 Code: opens and caches an `mcp-session-id` per peer,
//! forwards `T3-Mode-Limit` and `T3-Sender-Thread`, automatically re-handshakes when a restarted
//! peer returns `HTTP 404`, and decodes both `application/json` and SSE `text/event-stream` frames.
mod codec;

use super::{
    bridge::{BridgeBroker, BridgeCallError, BridgeResponse},
    oauth::{exchange_pairing_credential, is_invalid_mcp_credential},
    settings::{PeerSettings, PeerTransport},
};
use codec::{RawHttpReply, base_headers, decode_tool_reply, session_cache_key};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::Mutex as AsyncMutex;
use tokio_util::sync::CancellationToken;

/// Exact MCP protocol version advertised and required by T3 Code's `/mcp` server.
pub const MCP_PROTOCOL_VERSION: &str = "2025-06-18";

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);
const CALL_TIMEOUT: Duration = Duration::from_secs(65);

/// Originating Taco Session metadata attached via `T3-Sender-Thread`.
#[derive(Debug, Clone)]
pub struct SenderThread {
    /// Taco Session ID.
    pub session_id: String,
    /// Human-readable Session name.
    pub session_name: String,
}

/// Errors produced while communicating with a remote T3 Code `/mcp` peer.
#[derive(Debug, Clone, thiserror::Error)]
pub enum McpError {
    /// HTTP client construction failed.
    #[error("build T3 MCP HTTP client: {0}")]
    ClientInit(String),
    /// Required Bearer secret environment variable is unset on this host.
    #[error("environment variable `{0}` is not set or empty")]
    MissingSecret(String),
    /// Caller cancelled before the MCP request was dispatched to the peer.
    #[error("remote MCP call cancelled")]
    Cancelled,
    /// Peer could not be reached before executing the tool call.
    #[error("{0}")]
    Transport(String),
    /// Request was dispatched before timeout or disconnect; remote side effects are unknown.
    #[error("{0}")]
    Ambiguous(String),
    /// Remote T3 Code rejected credentials or narrowed mode limits.
    #[error("remote T3 Code refused access (HTTP {status}): {message}")]
    Unauthorized {
        /// HTTP status code (`401` or `403`).
        status: u16,
        /// Reason reported by the peer.
        message: String,
    },
    /// Tool execution returned an MCP or JSON-RPC failure.
    #[error("{0}")]
    RemoteTool(String),
}

impl McpError {
    /// Whether the remote peer may already have applied side effects before this error occurred.
    pub fn is_ambiguous(&self) -> bool {
        matches!(self, Self::Ambiguous(_))
    }
}

/// Reusable Streamable HTTP MCP client supporting direct IPv6/HTTPS and reverse-bridge peers.
pub struct T3McpClient {
    http: reqwest::Client,
    broker: Arc<BridgeBroker>,
    sessions: Mutex<HashMap<String, String>>,
    minted_tokens: Mutex<HashMap<String, String>>,
    handshake_gate: AsyncMutex<()>,
    auth_gate: AsyncMutex<()>,
}

impl T3McpClient {
    /// Build a client backed by `broker` for `t3-bridge` peers and `reqwest` for `t3-mcp` peers.
    pub fn new(broker: Arc<BridgeBroker>) -> Result<Arc<Self>, McpError> {
        let http = reqwest::Client::builder()
            .connect_timeout(HANDSHAKE_TIMEOUT)
            .timeout(CALL_TIMEOUT)
            .build()
            .map_err(|e| McpError::ClientInit(e.to_string()))?;
        Ok(Arc::new(Self {
            http,
            broker,
            sessions: Mutex::new(HashMap::new()),
            minted_tokens: Mutex::new(HashMap::new()),
            handshake_gate: AsyncMutex::new(()),
            auth_gate: AsyncMutex::new(()),
        }))
    }

    /// Invoke an MCP `tool` with `arguments` on `peer`.
    pub async fn call_tool(
        &self,
        peer: &PeerSettings,
        sender: Option<&SenderThread>,
        tool: &str,
        arguments: Value,
        cancel: &CancellationToken,
    ) -> Result<Value, McpError> {
        let key = session_cache_key(peer);
        let session_id = self.ensure_session(peer, &key, None, cancel).await?;
        let mut reply = self
            .send_tool_call(peer, sender, &session_id, tool, &arguments, cancel)
            .await?;
        if reply.status == 404 {
            let renewed = self
                .ensure_session(peer, &key, Some(&session_id), cancel)
                .await?;
            reply = self
                .send_tool_call(peer, sender, &renewed, tool, &arguments, cancel)
                .await?;
        }
        decode_tool_reply(reply)
    }

    async fn ensure_session(
        &self,
        peer: &PeerSettings,
        key: &str,
        stale: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<String, McpError> {
        if stale.is_none()
            && let Some(cached) = self
                .sessions
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(key)
                .cloned()
        {
            return Ok(cached);
        }
        let _guard = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(McpError::Cancelled),
            g = self.handshake_gate.lock() => g,
        };
        if let Some(cached) = self
            .sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(key)
            .cloned()
            && stale != Some(cached.as_str())
        {
            return Ok(cached);
        }
        let opened = self.open_session(peer, cancel).await.map_err(|e| match e {
            McpError::Ambiguous(msg) => McpError::Transport(msg),
            other => other,
        })?;
        self.sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(key.to_owned(), opened.clone());
        Ok(opened)
    }

    async fn open_session(
        &self,
        peer: &PeerSettings,
        cancel: &CancellationToken,
    ) -> Result<String, McpError> {
        let mut headers = base_headers(peer, None);
        let init_body = json!({
            "jsonrpc": "2.0",
            "id": 0,
            "method": "initialize",
            "params": {
                "protocolVersion": MCP_PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": { "name": "taco-orchestrator", "version": "0.1.0" }
            }
        })
        .to_string();
        let init_reply = self
            .post_mcp(peer, headers.clone(), init_body, HANDSHAKE_TIMEOUT, cancel)
            .await?;
        if init_reply.status == 401 || init_reply.status == 403 {
            return Err(McpError::Unauthorized {
                status: init_reply.status,
                message: init_reply.body,
            });
        }
        if init_reply.status != 200 {
            return Err(McpError::Transport(format!(
                "peer `{}` initialize returned HTTP {}: {}",
                peer.name, init_reply.status, init_reply.body
            )));
        }
        let session_id = init_reply
            .headers
            .get("mcp-session-id")
            .cloned()
            .ok_or_else(|| {
                McpError::Transport(format!(
                    "peer `{}` omitted `mcp-session-id` header during MCP initialize",
                    peer.name
                ))
            })?;
        headers.insert("mcp-session-id".into(), session_id.clone());
        headers.insert("mcp-protocol-version".into(), MCP_PROTOCOL_VERSION.into());
        let notif_body =
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }).to_string();
        let notif_reply = self
            .post_mcp(peer, headers, notif_body, HANDSHAKE_TIMEOUT, cancel)
            .await?;
        if notif_reply.status >= 500 {
            return Err(McpError::Transport(format!(
                "peer `{}` failed `notifications/initialized` with HTTP {}",
                peer.name, notif_reply.status
            )));
        }
        Ok(session_id)
    }

    async fn send_tool_call(
        &self,
        peer: &PeerSettings,
        sender: Option<&SenderThread>,
        session_id: &str,
        tool: &str,
        arguments: &Value,
        cancel: &CancellationToken,
    ) -> Result<RawHttpReply, McpError> {
        let mut headers = base_headers(peer, sender);
        headers.insert("mcp-session-id".into(), session_id.to_owned());
        headers.insert("mcp-protocol-version".into(), MCP_PROTOCOL_VERSION.into());
        let body = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": tool, "arguments": arguments }
        })
        .to_string();
        self.post_mcp(peer, headers, body, CALL_TIMEOUT, cancel)
            .await
    }

    async fn post_mcp(
        &self,
        peer: &PeerSettings,
        headers: BTreeMap<String, String>,
        body: String,
        timeout: Duration,
        cancel: &CancellationToken,
    ) -> Result<RawHttpReply, McpError> {
        if cancel.is_cancelled() {
            return Err(McpError::Cancelled);
        }
        match &peer.transport {
            PeerTransport::Direct { url, token_env } => {
                self.post_direct(
                    peer,
                    url.url().as_str(),
                    token_env.as_deref(),
                    &headers,
                    &body,
                    timeout,
                    cancel,
                )
                .await
            }
            PeerTransport::Bridge => {
                let BridgeResponse {
                    status,
                    headers: resp_headers,
                    body: resp_body,
                    ..
                } = self
                    .broker
                    .roundtrip(&peer.name, headers, body, timeout, cancel)
                    .await
                    .map_err(|err| match err {
                        BridgeCallError::NotDispatched(msg) => McpError::Transport(msg),
                        BridgeCallError::Cancelled => McpError::Cancelled,
                        BridgeCallError::DispatchedAmbiguous(msg) => McpError::Ambiguous(msg),
                    })?;
                Ok(RawHttpReply {
                    status,
                    headers: resp_headers,
                    body: resp_body,
                })
            }
        }
    }

    #[expect(clippy::too_many_arguments, reason = "direct HTTP transport helper")]
    async fn post_direct(
        &self,
        peer: &PeerSettings,
        raw_url: &str,
        token_env: Option<&str>,
        headers: &BTreeMap<String, String>,
        body: &str,
        timeout: Duration,
        cancel: &CancellationToken,
    ) -> Result<RawHttpReply, McpError> {
        let root = raw_url.trim_end_matches('/');
        let endpoint = format!("{root}/mcp");
        let raw_secret = match token_env {
            Some(env_name) => Some(
                std::env::var(env_name)
                    .ok()
                    .filter(|v| !v.trim().is_empty())
                    .ok_or_else(|| McpError::MissingSecret(env_name.to_owned()))?,
            ),
            None => None,
        };
        let cache_key = format!("{root}:{}", raw_secret.as_deref().unwrap_or(""));
        let active_token = self
            .minted_tokens
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&cache_key)
            .cloned()
            .or_else(|| raw_secret.as_deref().map(|s| s.trim().to_owned()));
        let mut reply = self
            .send_direct_http(
                &peer.name,
                &endpoint,
                active_token.as_deref(),
                headers,
                body,
                timeout,
                cancel,
            )
            .await?;
        if let Some(secret) = raw_secret.as_deref()
            && is_invalid_mcp_credential(reply.status, &reply.body)
            && let Some(tok) = self
                .mint_pairing_token(
                    root,
                    secret.trim(),
                    &peer.runtime_mode,
                    &cache_key,
                    active_token.as_deref(),
                    cancel,
                )
                .await?
        {
            reply = self
                .send_direct_http(
                    &peer.name,
                    &endpoint,
                    Some(&tok),
                    headers,
                    body,
                    timeout,
                    cancel,
                )
                .await?;
        }
        Ok(reply)
    }

    async fn mint_pairing_token(
        &self,
        root: &str,
        secret: &str,
        runtime_mode: &str,
        cache_key: &str,
        prior: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<Option<String>, McpError> {
        let _guard = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(McpError::Cancelled),
            g = self.auth_gate.lock() => g,
        };
        if let Some(existing) = self
            .minted_tokens
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(cache_key)
            .cloned()
            .filter(|tok| prior != Some(tok.as_str()))
        {
            return Ok(Some(existing));
        }
        let Ok(fresh) = exchange_pairing_credential(&self.http, root, secret, runtime_mode).await
        else {
            return Ok(None);
        };
        self.minted_tokens
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(cache_key.to_owned(), fresh.clone());
        Ok(Some(fresh))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "low-level HTTP request execution"
    )]
    async fn send_direct_http(
        &self,
        peer_name: &str,
        endpoint: &str,
        bearer: Option<&str>,
        headers: &BTreeMap<String, String>,
        body: &str,
        timeout: Duration,
        cancel: &CancellationToken,
    ) -> Result<RawHttpReply, McpError> {
        let mut req = self
            .http
            .post(endpoint)
            .timeout(timeout)
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream");
        if let Some(tok) = bearer {
            req = req.bearer_auth(tok);
        }
        for (k, v) in headers {
            req = req.header(k, v);
        }
        let resp = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(McpError::Ambiguous(format!(
                "HTTP call to peer `{peer_name}` ({endpoint}) cancelled in flight"
            ))),
            res = req.body(body.to_owned()).send() => res.map_err(|e| {
                let msg = format!("peer `{peer_name}` ({endpoint}): {e}");
                if e.is_connect() { McpError::Transport(msg) } else { McpError::Ambiguous(msg) }
            })?,
        };
        let status = resp.status().as_u16();
        let mut resp_headers = BTreeMap::new();
        for (name, val) in resp.headers() {
            if let Ok(s) = val.to_str() {
                resp_headers.insert(name.as_str().to_ascii_lowercase(), s.to_owned());
            }
        }
        let bytes = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(McpError::Ambiguous(format!(
                "reading response from `{peer_name}` cancelled after HTTP {status}"
            ))),
            res = resp.bytes() => res.map_err(|e| {
                McpError::Ambiguous(format!("read `{peer_name}` response: {e}"))
            })?,
        };
        Ok(RawHttpReply {
            status,
            headers: resp_headers,
            body: String::from_utf8_lossy(&bytes).into_owned(),
        })
    }
}
