//! Outbound reverse bridge between an edge T3 Code machine and Taco's `[subagents.hub]`.
//!
//! Lets a T3 Code instance bound strictly to `127.0.0.1:3773` (or behind NAT without inbound IPv4)
//! dial outbound over IPv6 or HTTPS to Taco, long-polling MCP JSON-RPC requests without exposing
//! local ports or transmitting its local T3 Bearer token off the edge machine.
mod hub;
mod worker;

pub use hub::start_hub_listener;
pub use worker::{BridgeWorkerError, run_bridge_worker};

use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::{Notify, oneshot};
use tokio_util::sync::CancellationToken;

const ONLINE_TTL: Duration = Duration::from_secs(45);
const MAX_PEER_QUEUE: usize = 64;
const MAX_PEERS: usize = 128;

/// Failure returned when dispatching a call over `BridgeBroker`.
#[derive(Debug, Clone, thiserror::Error)]
pub enum BridgeCallError {
    /// Worker is offline or request was evicted before poll; remote peer never ran it.
    #[error("{0}")]
    NotDispatched(String),
    /// Caller cancelled before the worker popped the request.
    #[error("bridge call cancelled")]
    Cancelled,
    /// Worker popped the request before timeout or disconnect; remote outcome is unknown.
    #[error("{0}")]
    DispatchedAmbiguous(String),
}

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
    /// Base URL of Taco's `[subagents.hub]` (for example `http://[2a09:...]:8080`).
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

struct RoundtripCleanup<'a> {
    broker: &'a BridgeBroker,
    peer: String,
    request_id: String,
    armed: bool,
}

impl RoundtripCleanup<'_> {
    fn evict(&mut self) -> bool {
        if !self.armed {
            return false;
        }
        self.armed = false;
        let mut guard = self
            .broker
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.waiters.remove(&self.request_id);
        if let Some(entry) = guard.peers.get_mut(&self.peer) {
            let before = entry.queue.len();
            entry.queue.retain(|req| req.request_id != self.request_id);
            return entry.queue.len() < before;
        }
        false
    }
}

impl Drop for RoundtripCleanup<'_> {
    fn drop(&mut self) {
        let _ = self.evict();
    }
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
        cancel: &CancellationToken,
    ) -> Result<BridgeResponse, BridgeCallError> {
        if cancel.is_cancelled() {
            return Err(BridgeCallError::Cancelled);
        }
        let request_id = ulid::Ulid::generate().to_string();
        let (tx, rx) = oneshot::channel();
        let notify = {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let offline = || {
                BridgeCallError::NotDispatched(format!(
                    "bridge peer `{peer}` is offline (start `taco bridge --peer {peer}` on that machine)"
                ))
            };
            let entry = guard.peers.get_mut(peer).ok_or_else(offline)?;
            if entry.last_seen.is_none_or(|s| s.elapsed() > ONLINE_TTL) {
                return Err(offline());
            }
            if entry.queue.len() >= MAX_PEER_QUEUE {
                return Err(BridgeCallError::NotDispatched(format!(
                    "bridge queue for `{peer}` is full ({MAX_PEER_QUEUE} pending requests)"
                )));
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
        let mut cleanup = RoundtripCleanup {
            broker: self,
            peer: peer.to_owned(),
            request_id,
            armed: true,
        };
        notify.notify_one();
        let sleep = tokio::time::sleep(timeout);
        tokio::pin!(sleep);
        tokio::select! {
            biased;
            () = cancel.cancelled() => if cleanup.evict() {
                Err(BridgeCallError::Cancelled)
            } else {
                Err(BridgeCallError::DispatchedAmbiguous(format!("bridge call to `{peer}` cancelled after dispatch")))
            },
            () = &mut sleep => {
                let msg = format!("bridge request to `{peer}` timed out after {}s", timeout.as_secs());
                if cleanup.evict() {
                    Err(BridgeCallError::NotDispatched(msg))
                } else {
                    Err(BridgeCallError::DispatchedAmbiguous(msg))
                }
            }
            res = rx => {
                cleanup.armed = false;
                res.map_err(|_| BridgeCallError::DispatchedAmbiguous(format!("bridge waiter for `{peer}` dropped after dispatch")))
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
                if !guard.peers.contains_key(peer) && guard.peers.len() >= MAX_PEERS {
                    guard
                        .peers
                        .retain(|_, q| q.last_seen.is_some_and(|t| t.elapsed() <= ONLINE_TTL));
                    if guard.peers.len() >= MAX_PEERS {
                        return None;
                    }
                }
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
        if let Some(name) = peer
            && (guard.peers.contains_key(name) || guard.peers.len() < MAX_PEERS)
        {
            guard.peers.entry(name.to_owned()).or_default().last_seen = Some(Instant::now());
        }
        guard
            .waiters
            .remove(&response.request_id)
            .is_some_and(|tx| tx.send(response).is_ok())
    }
}
