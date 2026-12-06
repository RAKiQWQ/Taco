//! Automatic T3 Code `/oauth/mcp/*` pairing-code PKCE token exchange.
//!
//! When a caller supplies a one-time `t3 auth pairing create` credential instead of a pre-minted
//! OAuth access token, `/mcp` returns HTTP 401 `invalid_mcp_credential`. This module exchanges that
//! pairing credential through `/oauth/mcp/register` -> `/oauth/mcp/decision` -> `/oauth/mcp/token`.
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::time::Duration;
use url::Url;

const OAUTH_REDIRECT_URI: &str = "http://127.0.0.1:19876/callback";
const OAUTH_TIMEOUT: Duration = Duration::from_secs(15);

/// Failure during T3 Code MCP OAuth pairing-code exchange.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{0}")]
pub struct OAuthExchangeError(pub String);

#[derive(Deserialize)]
struct RegisterReply {
    client_id: String,
}

#[derive(Deserialize)]
struct DecisionReply {
    #[serde(rename = "redirectTo")]
    redirect_to: String,
}

#[derive(Deserialize)]
struct TokenReply {
    access_token: String,
}

/// Whether an HTTP 401 reply indicates an unexchanged T3 pairing credential.
pub(crate) fn is_invalid_mcp_credential(status: u16, body: &str) -> bool {
    status == 401 && body.contains("invalid_mcp_credential")
}

/// Exchange a one-time T3 Code pairing `credential` against `base_url` for a Bearer `/mcp` token.
pub(crate) async fn exchange_pairing_credential(
    http: &reqwest::Client,
    base_url: &str,
    credential: &str,
    access: &str,
) -> Result<String, OAuthExchangeError> {
    let root = base_url.trim_end_matches('/');
    let reg_resp = http
        .post(format!("{root}/oauth/mcp/register"))
        .timeout(OAUTH_TIMEOUT)
        .header("content-type", "application/json")
        .body(
            json!({
                "client_name": "taco-orchestrator",
                "redirect_uris": [OAUTH_REDIRECT_URI],
                "grant_types": ["authorization_code"],
                "response_types": ["code"],
                "token_endpoint_auth_method": "none"
            })
            .to_string(),
        )
        .send()
        .await
        .map_err(|e| OAuthExchangeError(format!("register T3 MCP OAuth client: {e}")))?;
    if !reg_resp.status().is_success() {
        return Err(OAuthExchangeError(format!(
            "T3 OAuth client registration failed with HTTP {}",
            reg_resp.status().as_u16()
        )));
    }
    let reg: RegisterReply = serde_json::from_slice(
        &reg_resp
            .bytes()
            .await
            .map_err(|e| OAuthExchangeError(format!("read OAuth registration body: {e}")))?,
    )
    .map_err(|e| OAuthExchangeError(format!("decode OAuth registration body: {e}")))?;

    let verifier = format!("taco-{}-{}", ulid::Ulid::generate(), ulid::Ulid::generate());
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let auth_code = approve_pairing_code(
        http,
        root,
        &reg.client_id,
        &challenge,
        credential.trim(),
        access,
    )
    .await?;
    redeem_authorization_code(http, root, &reg.client_id, &auth_code, &verifier).await
}

async fn approve_pairing_code(
    http: &reqwest::Client,
    root: &str,
    client_id: &str,
    challenge: &str,
    code: &str,
    access: &str,
) -> Result<String, OAuthExchangeError> {
    let mode = match access {
        "read-only" | "approval-required" | "auto-accept-edits" | "auto" | "full-access" => access,
        _ => "full-access",
    };
    let resp = http
        .post(format!("{root}/oauth/mcp/decision"))
        .timeout(OAUTH_TIMEOUT)
        .header("content-type", "application/json")
        .body(
            json!({
                "authorization": {
                    "response_type": "code",
                    "client_id": client_id,
                    "redirect_uri": OAUTH_REDIRECT_URI,
                    "code_challenge": challenge,
                    "code_challenge_method": "S256",
                    "state": "taco"
                },
                "decision": {
                    "_tag": "pairing-code",
                    "access": mode,
                    "code": code
                }
            })
            .to_string(),
        )
        .send()
        .await
        .map_err(|e| OAuthExchangeError(format!("submit T3 pairing decision: {e}")))?;
    let status = resp.status().as_u16();
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| OAuthExchangeError(format!("read T3 pairing decision body: {e}")))?;
    if !(200..300).contains(&status) {
        return Err(OAuthExchangeError(format!(
            "T3 pairing decision rejected (HTTP {status}): {}",
            String::from_utf8_lossy(&bytes)
        )));
    }
    let parsed: DecisionReply = serde_json::from_slice(&bytes)
        .map_err(|e| OAuthExchangeError(format!("decode pairing decision: {e}")))?;
    let redirect = Url::parse(&parsed.redirect_to).or_else(|_| {
        Url::parse("http://127.0.0.1")
            .and_then(|base| base.join(&parsed.redirect_to))
            .map_err(|e| OAuthExchangeError(format!("invalid redirect URI: {e}")))
    })?;
    redirect
        .query_pairs()
        .find_map(|(k, v)| (k == "code").then(|| v.into_owned()))
        .ok_or_else(|| OAuthExchangeError("T3 pairing redirect omitted `code` parameter".into()))
}

async fn redeem_authorization_code(
    http: &reqwest::Client,
    root: &str,
    client_id: &str,
    auth_code: &str,
    verifier: &str,
) -> Result<String, OAuthExchangeError> {
    let encoded_form = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("grant_type", "authorization_code")
        .append_pair("code", auth_code)
        .append_pair("redirect_uri", OAUTH_REDIRECT_URI)
        .append_pair("client_id", client_id)
        .append_pair("code_verifier", verifier)
        .finish();
    let resp = http
        .post(format!("{root}/oauth/mcp/token"))
        .timeout(OAUTH_TIMEOUT)
        .header("content-type", "application/x-www-form-urlencoded")
        .body(encoded_form)
        .send()
        .await
        .map_err(|e| OAuthExchangeError(format!("redeem T3 MCP OAuth code: {e}")))?;
    let status = resp.status().as_u16();
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| OAuthExchangeError(format!("read T3 MCP OAuth token body: {e}")))?;
    if !(200..300).contains(&status) {
        return Err(OAuthExchangeError(format!(
            "T3 OAuth token exchange failed (HTTP {status}): {}",
            String::from_utf8_lossy(&bytes)
        )));
    }
    let tok: TokenReply = serde_json::from_slice(&bytes)
        .map_err(|e| OAuthExchangeError(format!("decode T3 OAuth token: {e}")))?;
    Ok(tok.access_token)
}
