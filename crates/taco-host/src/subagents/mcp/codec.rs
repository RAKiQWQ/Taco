//! Wire framing, headers, and SSE/JSON-RPC decoding for T3 Code `/mcp` responses.
use super::{McpError, SenderThread};
use crate::subagents::settings::{PeerSettings, PeerTransport};
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;

pub(super) struct RawHttpReply {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub body: String,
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

pub(super) fn session_cache_key(peer: &PeerSettings) -> String {
    match &peer.transport {
        PeerTransport::Direct { url, .. } => format!("direct:{}@{}", peer.name, url.url().as_str()),
        PeerTransport::Bridge => format!("bridge:{}", peer.name),
    }
}

pub(super) fn base_headers(
    peer: &PeerSettings,
    sender: Option<&SenderThread>,
) -> BTreeMap<String, String> {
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

pub(super) fn decode_tool_reply(reply: RawHttpReply) -> Result<Value, McpError> {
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
        McpError::Ambiguous(format!(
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
