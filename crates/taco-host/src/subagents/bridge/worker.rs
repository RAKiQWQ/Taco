//! Outbound `taco bridge` edge worker forwarding queued MCP calls to a local T3 Code `/mcp`.
use super::{BridgeRequest, BridgeResponse, BridgeWorkerConfig};
use crate::subagents::oauth::{exchange_pairing_credential, is_invalid_mcp_credential};
use std::{collections::BTreeMap, sync::Arc, time::Duration};
use tokio::{sync::Mutex, task::JoinSet};
use tokio_util::sync::CancellationToken;

/// Failure while running the outbound `taco bridge` worker loop.
#[derive(Debug, thiserror::Error)]
pub enum BridgeWorkerError {
    /// Failed to construct the local HTTP client.
    #[error("build HTTP client: {0}")]
    HttpClient(#[from] reqwest::Error),
    /// Remote hub rejected `bridge_token`.
    #[error("hub rejected bridge token (HTTP 401)")]
    Unauthorized,
}

fn hub_peer_endpoint(hub: &str, path: &str, peer: &str) -> String {
    let raw = format!("{hub}{path}");
    if let Ok(mut parsed) = url::Url::parse(&raw) {
        parsed.query_pairs_mut().append_pair("peer", peer);
        parsed.into()
    } else {
        format!("{raw}?peer={peer}")
    }
}

/// Run the outbound `taco bridge` loop until `stop` is cancelled and in-flight calls complete.
pub async fn run_bridge_worker(
    config: BridgeWorkerConfig,
    stop: CancellationToken,
) -> Result<(), BridgeWorkerError> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()?;
    let hub = config.hub_url.trim_end_matches('/').to_owned();
    let target_root = config.target_url.trim_end_matches('/').to_owned();
    let target_mcp = format!("{target_root}/mcp");
    let poll_endpoint = hub_peer_endpoint(&hub, "/v1/bridge/poll", &config.peer);
    let reply_endpoint = hub_peer_endpoint(&hub, "/v1/bridge/reply", &config.peer);

    let minted_token: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let mut tasks = JoinSet::new();
    let mut backoff = Duration::from_secs(1);

    loop {
        while tasks.try_join_next().is_some() {}
        if stop.is_cancelled() {
            break;
        }
        let poll = tokio::select! {
            biased;
            () = stop.cancelled() => break,
            res = client.get(&poll_endpoint).bearer_auth(&config.bridge_token).send() => res,
        };
        let resp = match poll {
            Ok(r) => r,
            Err(err) => {
                tracing::warn!(%err, "bridge poll failed; backing off");
                tokio::select! {
                    () = stop.cancelled() => break,
                    () = tokio::time::sleep(backoff) => {}
                }
                backoff = (backoff * 2).min(Duration::from_secs(15));
                continue;
            }
        };
        backoff = Duration::from_secs(1);
        match resp.status().as_u16() {
            204 => continue,
            401 => {
                while tasks.join_next().await.is_some() {}
                return Err(BridgeWorkerError::Unauthorized);
            }
            code if !(200..300).contains(&code) => {
                tokio::select! {
                    () = stop.cancelled() => break,
                    () = tokio::time::sleep(Duration::from_secs(1)) => {}
                }
                continue;
            }
            _ => {}
        }
        let bytes = tokio::select! {
            biased;
            () = stop.cancelled() => break,
            b = resp.bytes() => match b {
                Ok(bytes) => bytes,
                Err(_) => continue,
            },
        };
        let Ok(req) = serde_json::from_slice::<BridgeRequest>(&bytes) else {
            continue;
        };
        let client_clone = client.clone();
        let root_clone = target_root.clone();
        let target_url = target_mcp.clone();
        let target_tok = config.target_token.clone();
        let minted_slot = minted_token.clone();
        let reply_dest = reply_endpoint.clone();
        let hub_tok = config.bridge_token.clone();
        tasks.spawn(async move {
            let bridged = forward_to_local_mcp(
                &client_clone,
                &root_clone,
                &target_url,
                target_tok.as_deref(),
                &minted_slot,
                req,
            )
            .await;
            if let Ok(payload) = serde_json::to_vec(&bridged) {
                let _ = client_clone
                    .post(&reply_dest)
                    .bearer_auth(&hub_tok)
                    .header("content-type", "application/json")
                    .body(payload)
                    .send()
                    .await;
            }
        });
    }
    while tasks.join_next().await.is_some() {}
    Ok(())
}

async fn forward_to_local_mcp(
    client: &reqwest::Client,
    target_root: &str,
    target_mcp: &str,
    target_token: Option<&str>,
    minted_slot: &Mutex<Option<String>>,
    req: BridgeRequest,
) -> BridgeResponse {
    let cached_tok = minted_slot.lock().await.clone();
    let effective = cached_tok.as_deref().or(target_token);
    let mut reply = send_once(client, target_mcp, effective, &req).await;
    if let Some(raw_secret) = target_token
        && is_invalid_mcp_credential(reply.status, &reply.body)
    {
        let mut guard = minted_slot.lock().await;
        let tok = match guard.clone() {
            Some(already_minted) if cached_tok.as_deref() != Some(already_minted.as_str()) => {
                Some(already_minted)
            }
            _ => exchange_pairing_credential(client, target_root, raw_secret, "full-access")
                .await
                .ok()
                .inspect(|fresh| *guard = Some(fresh.clone())),
        };
        drop(guard);
        if let Some(minted) = tok {
            reply = send_once(client, target_mcp, Some(&minted), &req).await;
        }
    }
    reply
}

async fn send_once(
    client: &reqwest::Client,
    target_mcp: &str,
    bearer: Option<&str>,
    req: &BridgeRequest,
) -> BridgeResponse {
    let mut builder = client
        .post(target_mcp)
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream");
    for (k, v) in &req.headers {
        let lower = k.to_ascii_lowercase();
        if lower != "authorization" && lower != "host" && lower != "content-length" {
            builder = builder.header(lower, v);
        }
    }
    if let Some(tok) = bearer {
        builder = builder.bearer_auth(tok);
    } else if let Some(auth) = req.headers.get("authorization") {
        builder = builder.header("authorization", auth);
    }
    match builder.body(req.body.clone()).send().await {
        Ok(resp) => {
            let status = resp.status().as_u16();
            let mut headers = BTreeMap::new();
            for (name, val) in resp.headers() {
                if let Ok(text) = val.to_str() {
                    headers.insert(name.as_str().to_ascii_lowercase(), text.to_owned());
                }
            }
            let body = resp
                .bytes()
                .await
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .unwrap_or_default();
            BridgeResponse {
                request_id: req.request_id.clone(),
                status,
                headers,
                body,
            }
        }
        Err(err) => BridgeResponse {
            request_id: req.request_id.clone(),
            status: 502,
            headers: BTreeMap::new(),
            body: serde_json::json!({ "error": format!("local T3 Code unreachable: {err}") })
                .to_string(),
        },
    }
}
