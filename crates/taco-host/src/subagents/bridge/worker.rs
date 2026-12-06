//! Outbound `taco bridge` edge worker forwarding queued MCP calls to a local T3 Code `/mcp`.
use super::{BridgeRequest, BridgeResponse, BridgeWorkerConfig};
use crate::subagents::oauth::{exchange_pairing_credential, is_invalid_mcp_credential};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio_util::sync::CancellationToken;

/// Run the outbound `taco bridge` loop until `stop` is cancelled.
pub async fn run_bridge_worker(
    config: BridgeWorkerConfig,
    stop: CancellationToken,
) -> Result<(), String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| format!("build HTTP client: {e}"))?;
    let hub = config.hub_url.trim_end_matches('/').to_owned();
    let target_root = config.target_url.trim_end_matches('/').to_owned();
    let target_mcp = format!("{target_root}/mcp");
    let poll_url = format!("{hub}/v1/bridge/poll?peer={}", config.peer);
    let reply_url = format!("{hub}/v1/bridge/reply?peer={}", config.peer);
    let minted_token: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let mut backoff = Duration::from_secs(1);

    loop {
        if stop.is_cancelled() {
            return Ok(());
        }
        let poll = tokio::select! {
            biased;
            () = stop.cancelled() => return Ok(()),
            res = client.get(&poll_url).bearer_auth(&config.bridge_token).send() => res,
        };
        let resp = match poll {
            Ok(r) => r,
            Err(err) => {
                tracing::warn!(%err, "bridge poll failed; backing off");
                tokio::select! {
                    () = stop.cancelled() => return Ok(()),
                    () = tokio::time::sleep(backoff) => {}
                }
                backoff = (backoff * 2).min(Duration::from_secs(15));
                continue;
            }
        };
        backoff = Duration::from_secs(1);
        if resp.status().as_u16() == 204 {
            continue;
        }
        if resp.status().as_u16() == 401 {
            return Err("hub rejected bridge token (HTTP 401)".into());
        }
        if !resp.status().is_success() {
            tokio::time::sleep(Duration::from_secs(1)).await;
            continue;
        }
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| format!("read poll body: {e}"))?;
        let Ok(req) = serde_json::from_slice::<BridgeRequest>(&bytes) else {
            continue;
        };
        let client_clone = client.clone();
        let root_clone = target_root.clone();
        let target_url = target_mcp.clone();
        let target_tok = config.target_token.clone();
        let minted_slot = minted_token.clone();
        let reply_endpoint = reply_url.clone();
        let hub_tok = config.bridge_token.clone();
        tokio::spawn(async move {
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
                    .post(&reply_endpoint)
                    .bearer_auth(&hub_tok)
                    .header("content-type", "application/json")
                    .body(payload)
                    .send()
                    .await;
            }
        });
    }
}

async fn forward_to_local_mcp(
    client: &reqwest::Client,
    target_root: &str,
    target_mcp: &str,
    target_token: Option<&str>,
    minted_slot: &Mutex<Option<String>>,
    req: BridgeRequest,
) -> BridgeResponse {
    let cached_tok = minted_slot
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let effective = cached_tok.as_deref().or(target_token);
    let mut reply = send_once(client, target_mcp, effective, &req).await;
    if let Some(raw_secret) = target_token
        && is_invalid_mcp_credential(reply.status, &reply.body)
        && let Ok(minted) =
            exchange_pairing_credential(client, target_root, raw_secret, "full-access").await
    {
        *minted_slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(minted.clone());
        reply = send_once(client, target_mcp, Some(&minted), &req).await;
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
