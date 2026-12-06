//! Streamable HTTP MCP (`2025-06-18`) client compatible with `pingdotgg/t3code` `/mcp`.
//!
//! Mirrors `PeerMcpClient.ts` in T3 Code: opens and caches an `mcp-session-id` per peer,
//! forwards `T3-Mode-Limit` and `T3-Sender-Thread`, automatically re-handshakes when a restarted
//! peer returns `HTTP 404`, and decodes both `application/json` and SSE `text/event-stream` frames.
use super::{
    bridge::{BridgeBroker, BridgeResponse},
    oauth::{exchange_pairing_credential, is_invalid_mcp_credential},
    settings::{PeerSettings, PeerTransport},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex},
    time::Duration,
};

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
    /// Required Bearer secret environment variable is unset on this host.
    #[error("environment variable `{0}` is not set or empty")]
    MissingSecret(String),
    /// Peer could not be reached or bridge worker is disconnected.
    #[error("{0}")]
    Transport(String),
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

struct RawHttpReply {
    status: u16,
    headers: BTreeMap<String, String>,
    body: String,
}

#[derive(Deserialize)]
struct JsonRpcEnvelope {
    result: Option<McpToolResult>,
    error: Option<JsonRpcError>,
}

#[derive(Deserialize)]
struct JsonRpcError {
    code: i64,
    message: String,
}

#[derive(Deserialize)]
struct McpToolResult {
    #[serde(default)]
    content: Vec<McpContentItem>,
    #[serde(rename = "structuredContent")]
    structured_content: Option<Value>,
    #[serde(rename = "isError", default)]
    is_error: bool,
}

#[derive(Deserialize)]
struct McpContentItem {
    text: Option<String>,
}

/// Reusable Streamable HTTP MCP client supporting direct IPv6/HTTPS and reverse-bridge peers.
pub struct T3McpClient {
    http: reqwest::Client,
    broker: Arc<BridgeBroker>,
    sessions: Mutex<HashMap<String, String>>,
    minted_tokens: Mutex<HashMap<String, String>>,
}

impl T3McpClient {
    /// Build a client backed by `broker` for `t3-bridge` peers and `reqwest` for `t3-mcp` peers.
    pub fn new(broker: Arc<BridgeBroker>) -> Result<Arc<Self>, String> {
        let http = reqwest::Client::builder()
            .connect_timeout(HANDSHAKE_TIMEOUT)
            .timeout(CALL_TIMEOUT)
            .build()
            .map_err(|e| format!("build T3 MCP HTTP client: {e}"))?;
        Ok(Arc::new(Self {
            http,
            broker,
            sessions: Mutex::new(HashMap::new()),
            minted_tokens: Mutex::new(HashMap::new()),
        }))
    }

    /// Invoke an MCP `tool` with `arguments` on `peer`.
    pub async fn call_tool(
        &self,
        peer: &PeerSettings,
        sender: Option<&SenderThread>,
        tool: &str,
        arguments: Value,
    ) -> Result<Value, McpError> {
        let key = session_cache_key(peer);
        let cached = self
            .sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&key)
            .cloned();
        let session_id = match cached {
            Some(id) => id,
            None => {
                let opened = self.open_session(peer).await?;
                self.sessions
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .insert(key.clone(), opened.clone());
                opened
            }
        };
        let mut reply = self
            .send_tool_call(peer, sender, &session_id, tool, &arguments)
            .await?;
        if reply.status == 404 {
            let renewed = self.open_session(peer).await?;
            self.sessions
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(key, renewed.clone());
            reply = self
                .send_tool_call(peer, sender, &renewed, tool, &arguments)
                .await?;
        }
        decode_tool_reply(reply)
    }

    async fn open_session(&self, peer: &PeerSettings) -> Result<String, McpError> {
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
            .post_mcp(peer, headers.clone(), init_body, HANDSHAKE_TIMEOUT)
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
        let notif_body = json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        })
        .to_string();
        let notif_reply = self
            .post_mcp(peer, headers, notif_body, HANDSHAKE_TIMEOUT)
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
    ) -> Result<RawHttpReply, McpError> {
        let mut headers = base_headers(peer, sender);
        headers.insert("mcp-session-id".into(), session_id.to_owned());
        headers.insert("mcp-protocol-version".into(), MCP_PROTOCOL_VERSION.into());
        let body = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": tool,
                "arguments": arguments
            }
        })
        .to_string();
        self.post_mcp(peer, headers, body, CALL_TIMEOUT).await
    }

    async fn post_mcp(
        &self,
        peer: &PeerSettings,
        headers: BTreeMap<String, String>,
        body: String,
        timeout: Duration,
    ) -> Result<RawHttpReply, McpError> {
        match &peer.transport {
            PeerTransport::Direct { url, token_env } => {
                let root = url.url().as_str().trim_end_matches('/');
                let endpoint = format!("{root}/mcp");
                let raw_secret = match token_env {
                    Some(env_name) => Some(
                        std::env::var(env_name)
                            .ok()
                            .filter(|v| !v.trim().is_empty())
                            .ok_or_else(|| McpError::MissingSecret(env_name.clone()))?,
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
                        &headers,
                        &body,
                        timeout,
                    )
                    .await?;
                if let Some(secret) = raw_secret.as_deref()
                    && is_invalid_mcp_credential(reply.status, &reply.body)
                    && let Ok(minted) = exchange_pairing_credential(
                        &self.http,
                        root,
                        secret.trim(),
                        &peer.runtime_mode,
                    )
                    .await
                {
                    self.minted_tokens
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .insert(cache_key, minted.clone());
                    reply = self
                        .send_direct_http(
                            &peer.name,
                            &endpoint,
                            Some(&minted),
                            &headers,
                            &body,
                            timeout,
                        )
                        .await?;
                }
                Ok(reply)
            }
            PeerTransport::Bridge => {
                let BridgeResponse {
                    status,
                    headers: resp_headers,
                    body: resp_body,
                    ..
                } = self
                    .broker
                    .roundtrip(&peer.name, headers, body, timeout)
                    .await
                    .map_err(McpError::Transport)?;
                Ok(RawHttpReply {
                    status,
                    headers: resp_headers,
                    body: resp_body,
                })
            }
        }
    }

    async fn send_direct_http(
        &self,
        peer_name: &str,
        endpoint: &str,
        bearer: Option<&str>,
        headers: &BTreeMap<String, String>,
        body: &str,
        timeout: Duration,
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
        let resp =
            req.body(body.to_owned()).send().await.map_err(|e| {
                McpError::Transport(format!("peer `{peer_name}` ({endpoint}): {e}"))
            })?;
        let status = resp.status().as_u16();
        let mut resp_headers = BTreeMap::new();
        for (name, val) in resp.headers() {
            if let Ok(s) = val.to_str() {
                resp_headers.insert(name.as_str().to_ascii_lowercase(), s.to_owned());
            }
        }
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| McpError::Transport(format!("read `{peer_name}` response: {e}")))?;
        Ok(RawHttpReply {
            status,
            headers: resp_headers,
            body: String::from_utf8_lossy(&bytes).into_owned(),
        })
    }
}

fn session_cache_key(peer: &PeerSettings) -> String {
    match &peer.transport {
        PeerTransport::Direct { url, .. } => format!("direct:{}@{}", peer.name, url.url().as_str()),
        PeerTransport::Bridge => format!("bridge:{}", peer.name),
    }
}

fn base_headers(peer: &PeerSettings, sender: Option<&SenderThread>) -> BTreeMap<String, String> {
    let mut headers = BTreeMap::new();
    headers.insert(
        "t3-mode-limit".into(),
        format!("{}/{}", peer.runtime_mode, peer.interaction_mode),
    );
    headers.insert("x-t3-mcp-tool-exposure".into(), "direct".into());
    if let Some(s) = sender {
        let safe_name: String = s
            .session_name
            .chars()
            .take(80)
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        headers.insert(
            "t3-sender-thread".into(),
            format!("taco/{}/{safe_name}", s.session_id),
        );
    }
    headers
}

fn decode_tool_reply(reply: RawHttpReply) -> Result<Value, McpError> {
    if reply.status == 401 || reply.status == 403 {
        return Err(McpError::Unauthorized {
            status: reply.status,
            message: reply.body,
        });
    }
    if reply.status != 200 {
        return Err(McpError::Transport(format!(
            "HTTP {}: {}",
            reply.status, reply.body
        )));
    }
    let json_payload = extract_sse_or_json(
        reply.headers.get("content-type").map(String::as_str),
        &reply.body,
    );
    let envelope: JsonRpcEnvelope = serde_json::from_str(&json_payload).map_err(|e| {
        McpError::Transport(format!(
            "invalid MCP JSON-RPC response ({e}): {json_payload}"
        ))
    })?;
    if let Some(err) = envelope.error {
        return Err(McpError::RemoteTool(format!(
            "JSON-RPC error {}: {}",
            err.code, err.message
        )));
    }
    let Some(result) = envelope.result else {
        return Ok(Value::Null);
    };
    let value = if let Some(structured) = result.structured_content {
        structured
    } else if let Some(first_text) = result.content.into_iter().find_map(|c| c.text) {
        serde_json::from_str::<Value>(&first_text).unwrap_or(Value::String(first_text))
    } else {
        Value::Null
    };
    if result.is_error {
        return Err(McpError::RemoteTool(match &value {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        }));
    }
    Ok(value)
}

fn extract_sse_or_json(content_type: Option<&str>, text: &str) -> String {
    if content_type.is_some_and(|ct| ct.contains("text/event-stream")) {
        let mut last_event = String::new();
        for block in text.split("\n\n") {
            let joined: String = block
                .lines()
                .filter_map(|line| line.strip_prefix("data:").map(str::trim))
                .collect::<Vec<_>>()
                .join("");
            if !joined.is_empty() {
                last_event = joined;
            }
        }
        if !last_event.is_empty() {
            return last_event;
        }
    }
    text.to_owned()
}
