//! Outbound reverse bridge between an edge T3 Code machine and Taco's `[subagents.hub]`.
//!
//! Lets a T3 Code instance bound strictly to `127.0.0.1:3773` (or behind NAT without inbound IPv4)
//! dial outbound over IPv6 or HTTPS to Taco, long-polling MCP JSON-RPC requests without exposing
//! local ports or transmitting its local T3 Bearer token off the edge machine.
mod worker;

pub use worker::run_bridge_worker;

use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    io,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::{Notify, oneshot},
    task::JoinHandle,
};
use tokio_util::sync::CancellationToken;

const MAX_HTTP_BYTES: usize = 8 * 1024 * 1024;
const POLL_HOLD_DURATION: Duration = Duration::from_secs(20);
const ONLINE_TTL: Duration = Duration::from_secs(45);

/// One MCP HTTP POST queued for an edge `taco bridge` worker.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BridgeRequest {
    /// Correlation ID matched by `/v1/bridge/reply`.
    pub request_id: String,
    /// Forwarded MCP/T3 headers (excluding the hub's own auth header).
    pub headers: BTreeMap<String, String>,
    /// Raw JSON-RPC request body.
    pub body: String,
}

/// HTTP response returned by the edge `taco bridge` worker after calling local `/mcp`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BridgeResponse {
    /// Correlation ID from the matching [`BridgeRequest`].
    pub request_id: String,
    /// HTTP status code returned by the local T3 Code `/mcp` endpoint.
    pub status: u16,
    /// Lowercase response headers (`mcp-session-id`, `content-type`, etc.).
    pub headers: BTreeMap<String, String>,
    /// Raw response body text.
    pub body: String,
}

/// Configuration for running an edge `taco bridge` worker process or task.
#[derive(Debug, Clone)]
pub struct BridgeWorkerConfig {
    /// Base URL of Taco's `[subagents.hub]` (for example `http://[2a09:...]:8080` or `https://...`).
    pub hub_url: String,
    /// Peer name matching `[subagents.peers.<name>]` on the Taco hub.
    pub peer: String,
    /// Shared hub Bearer secret.
    pub bridge_token: String,
    /// Local T3 Code base URL (for example `http://127.0.0.1:3773`).
    pub target_url: String,
    /// Optional Bearer credential injected locally when calling `<target_url>/mcp`.
    pub target_token: Option<String>,
}

#[derive(Default)]
struct PeerQueue {
    queue: VecDeque<BridgeRequest>,
    last_seen: Option<Instant>,
    notify: Arc<Notify>,
}

#[derive(Default)]
struct BrokerState {
    peers: HashMap<String, PeerQueue>,
    waiters: HashMap<String, oneshot::Sender<BridgeResponse>>,
}

/// In-memory rendezvous broker pairing Taco MCP calls with polling `taco bridge` workers.
#[derive(Default)]
pub struct BridgeBroker {
    state: Mutex<BrokerState>,
}

impl BridgeBroker {
    /// Create an empty bridge broker.
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Whether `peer` has polled within the online TTL window.
    pub fn is_peer_online(&self, peer: &str) -> bool {
        let guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard
            .peers
            .get(peer)
            .and_then(|q| q.last_seen)
            .is_some_and(|seen| seen.elapsed() <= ONLINE_TTL)
    }

    /// Enqueue one MCP HTTP POST for `peer` and await its bridged response.
    pub async fn roundtrip(
        &self,
        peer: &str,
        headers: BTreeMap<String, String>,
        body: String,
        timeout: Duration,
    ) -> Result<BridgeResponse, String> {
        let request_id = ulid::Ulid::generate().to_string();
        let (tx, rx) = oneshot::channel();
        let notify = {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let entry = guard.peers.entry(peer.to_owned()).or_default();
            if entry
                .last_seen
                .is_none_or(|seen| seen.elapsed() > ONLINE_TTL)
            {
                return Err(format!(
                    "bridge peer `{peer}` is offline (start `taco bridge --peer {peer}` on that machine)"
                ));
            }
            entry.queue.push_back(BridgeRequest {
                request_id: request_id.clone(),
                headers,
                body,
            });
            let notify = entry.notify.clone();
            guard.waiters.insert(request_id.clone(), tx);
            notify
        };
        notify.notify_one();
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(resp)) => Ok(resp),
            Ok(Err(_)) => Err(format!("bridge waiter for `{peer}` dropped before reply")),
            Err(_) => {
                self.state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .waiters
                    .remove(&request_id);
                Err(format!(
                    "bridge request to `{peer}` timed out after {}s",
                    timeout.as_secs()
                ))
            }
        }
    }

    /// Long-poll the next queued request for `peer`.
    pub async fn poll_next(
        &self,
        peer: &str,
        hold: Duration,
        stop: &CancellationToken,
    ) -> Option<BridgeRequest> {
        let deadline = Instant::now() + hold;
        loop {
            let notify = {
                let mut guard = self
                    .state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let entry = guard.peers.entry(peer.to_owned()).or_default();
                entry.last_seen = Some(Instant::now());
                if let Some(req) = entry.queue.pop_front() {
                    return Some(req);
                }
                entry.notify.clone()
            };
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return None;
            }
            tokio::select! {
                biased;
                () = stop.cancelled() => return None,
                () = notify.notified() => {}
                () = tokio::time::sleep(remaining) => return None,
            }
        }
    }

    /// Deliver a worker's HTTP reply back to the waiting caller.
    pub fn complete(&self, peer: Option<&str>, response: BridgeResponse) -> bool {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(name) = peer {
            guard.peers.entry(name.to_owned()).or_default().last_seen = Some(Instant::now());
        }
        guard
            .waiters
            .remove(&response.request_id)
            .is_some_and(|tx| tx.send(response).is_ok())
    }
}

/// Bind and serve the HTTP/1.1 reverse-bridge hub until `stop` is cancelled.
pub async fn start_hub_listener(
    listen: SocketAddr,
    token: String,
    broker: Arc<BridgeBroker>,
    stop: CancellationToken,
) -> io::Result<(SocketAddr, JoinHandle<()>)> {
    let listener = TcpListener::bind(listen).await?;
    let local_addr = listener.local_addr()?;
    let token = Arc::new(token);
    let handle = tokio::spawn(async move {
        loop {
            tokio::select! {
                biased;
                () = stop.cancelled() => return,
                accepted = listener.accept() => {
                    let Ok((stream, _)) = accepted else { continue };
                    let broker = broker.clone();
                    let token = token.clone();
                    let stop_conn = stop.clone();
                    tokio::spawn(async move {
                        let _ = serve_connection(stream, &token, &broker, &stop_conn).await;
                    });
                }
            }
        }
    });
    Ok((local_addr, handle))
}

async fn serve_connection(
    mut stream: TcpStream,
    expected_token: &str,
    broker: &BridgeBroker,
    stop: &CancellationToken,
) -> io::Result<()> {
    let Some((method, target, headers, body)) = read_http_request(&mut stream).await? else {
        return Ok(());
    };
    if method == "GET" && target == "/healthz" {
        return write_http_response(&mut stream, 200, "application/json", br#"{"status":"ok"}"#)
            .await;
    }
    if !authorized(&headers, expected_token) {
        return write_http_response(
            &mut stream,
            401,
            "application/json",
            br#"{"error":"unauthorized"}"#,
        )
        .await;
    }
    if method == "GET"
        && let Some(query) = target.strip_prefix("/v1/bridge/poll?")
        && let Some(peer) = query_param(query, "peer")
    {
        return match broker.poll_next(&peer, POLL_HOLD_DURATION, stop).await {
            Some(req) => {
                let bytes = serde_json::to_vec(&req).unwrap_or_default();
                write_http_response(&mut stream, 200, "application/json", &bytes).await
            }
            None => write_http_response(&mut stream, 204, "text/plain", b"").await,
        };
    }
    if method == "POST" && target.starts_with("/v1/bridge/reply") {
        let peer = target
            .split_once('?')
            .and_then(|(_, q)| query_param(q, "peer"));
        let Ok(reply) = serde_json::from_slice::<BridgeResponse>(&body) else {
            return write_http_response(
                &mut stream,
                400,
                "application/json",
                br#"{"error":"bad_json"}"#,
            )
            .await;
        };
        let matched = broker.complete(peer.as_deref(), reply);
        let payload = if matched {
            br#"{"delivered":true}"#.as_slice()
        } else {
            br#"{"delivered":false}"#.as_slice()
        };
        return write_http_response(&mut stream, 200, "application/json", payload).await;
    }
    write_http_response(
        &mut stream,
        404,
        "application/json",
        br#"{"error":"not_found"}"#,
    )
    .await
}

fn authorized(headers: &BTreeMap<String, String>, expected: &str) -> bool {
    let Some(header) = headers.get("authorization") else {
        return false;
    };
    let Some(presented) = header.strip_prefix("Bearer ").map(str::trim) else {
        return false;
    };
    if presented.len() != expected.len() || expected.is_empty() {
        return false;
    }
    let mut diff = 0_u8;
    for (&a, &b) in presented.as_bytes().iter().zip(expected.as_bytes()) {
        diff |= a ^ b;
    }
    diff == 0
}

fn query_param(query: &str, key: &str) -> Option<String> {
    for pair in query.split('&') {
        let (k, v) = pair.split_once('=')?;
        if k == key && !v.is_empty() {
            return Some(v.to_owned());
        }
    }
    None
}

async fn read_http_request(
    stream: &mut TcpStream,
) -> io::Result<Option<(String, String, BTreeMap<String, String>, Vec<u8>)>> {
    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0_u8; 4096];
    let header_end = loop {
        let n = stream.read(&mut chunk).await?;
        if n == 0 {
            if buf.is_empty() {
                return Ok(None);
            }
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "incomplete HTTP headers",
            ));
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(idx) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break idx;
        }
        if buf.len() > 65_536 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "headers too large",
            ));
        }
    };
    let head_str = String::from_utf8_lossy(&buf[..header_end]);
    let mut lines = head_str.split("\r\n");
    let first = lines
        .next()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "missing request line"))?;
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or_default().to_owned();
    let target = parts.next().unwrap_or_default().to_owned();
    let mut headers = BTreeMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
        }
    }
    let content_len = headers
        .get("content-length")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);
    if content_len > MAX_HTTP_BYTES {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "body too large"));
    }
    let body_start = header_end + 4;
    let mut body = buf[body_start..].to_vec();
    while body.len() < content_len {
        let n = stream.read(&mut chunk).await?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "incomplete HTTP body",
            ));
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(content_len);
    Ok(Some((method, target, headers, body)))
}

async fn write_http_response(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    body: &[u8],
) -> io::Result<()> {
    let reason = match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        _ => "Not Found",
    };
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes()).await?;
    if !body.is_empty() {
        stream.write_all(body).await?;
    }
    stream.flush().await
}
