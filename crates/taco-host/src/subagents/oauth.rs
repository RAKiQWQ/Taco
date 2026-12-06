//! Automatic T3 Code `/oauth/mcp/*` pairing-code PKCE token exchange.
//!
//! When a user or script supplies a one-time `t3 auth pairing create` credential instead of a
//! pre-minted OAuth access token, `/mcp` returns HTTP 401 `invalid_mcp_credential`. This module
//! exchanges that pairing credential through `/oauth/mcp/register` -> `/oauth/mcp/decision` ->
//! `/oauth/mcp/token` and caches the resulting 30-day Bearer token in memory.
use serde::Deserialize;
use serde_json::json;
use std::time::Duration;

const OAUTH_REDIRECT_URI: &str = "http://127.0.0.1:19876/callback";
const OAUTH_TIMEOUT: Duration = Duration::from_secs(15);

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

/// Check whether an HTTP 401 reply indicates an unexchanged T3 pairing credential.
pub(crate) fn is_invalid_mcp_credential(status: u16, body: &str) -> bool {
    status == 401 && body.contains("invalid_mcp_credential")
}

/// Exchange a one-time T3 Code pairing `credential` against `base_url` for a Bearer `/mcp` token.
pub(crate) async fn exchange_pairing_credential(
    http: &reqwest::Client,
    base_url: &str,
    credential: &str,
    access: &str,
) -> Result<String, String> {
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
        .map_err(|e| format!("register T3 MCP OAuth client: {e}"))?;
    if !reg_resp.status().is_success() {
        return Err(format!(
            "T3 OAuth client registration failed with HTTP {}",
            reg_resp.status().as_u16()
        ));
    }
    let reg: RegisterReply = serde_json::from_slice(
        &reg_resp
            .bytes()
            .await
            .map_err(|e| format!("read OAuth registration body: {e}"))?,
    )
    .map_err(|e| format!("decode OAuth registration body: {e}"))?;

    let verifier = format!("taco-{}-{}", ulid::Ulid::generate(), ulid::Ulid::generate());
    let challenge = sha256_base64url(verifier.as_bytes());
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
) -> Result<String, String> {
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
        .map_err(|e| format!("submit T3 pairing decision: {e}"))?;
    let status = resp.status().as_u16();
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("read T3 pairing decision body: {e}"))?;
    if !(200..300).contains(&status) {
        return Err(format!(
            "T3 pairing decision rejected (HTTP {status}): {}",
            String::from_utf8_lossy(&bytes)
        ));
    }
    let parsed: DecisionReply =
        serde_json::from_slice(&bytes).map_err(|e| format!("decode pairing decision: {e}"))?;
    extract_query_param(&parsed.redirect_to, "code")
        .ok_or_else(|| "T3 pairing redirect omitted `code` parameter".into())
}

async fn redeem_authorization_code(
    http: &reqwest::Client,
    root: &str,
    client_id: &str,
    auth_code: &str,
    verifier: &str,
) -> Result<String, String> {
    let form = format!(
        "grant_type=authorization_code&code={}&redirect_uri={}&client_id={}&code_verifier={}",
        percent_encode(auth_code),
        percent_encode(OAUTH_REDIRECT_URI),
        percent_encode(client_id),
        percent_encode(verifier),
    );
    let resp = http
        .post(format!("{root}/oauth/mcp/token"))
        .timeout(OAUTH_TIMEOUT)
        .header("content-type", "application/x-www-form-urlencoded")
        .body(form)
        .send()
        .await
        .map_err(|e| format!("redeem T3 MCP OAuth code: {e}"))?;
    let status = resp.status().as_u16();
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("read T3 MCP OAuth token body: {e}"))?;
    if !(200..300).contains(&status) {
        return Err(format!(
            "T3 OAuth token exchange failed (HTTP {status}): {}",
            String::from_utf8_lossy(&bytes)
        ));
    }
    let tok: TokenReply =
        serde_json::from_slice(&bytes).map_err(|e| format!("decode T3 OAuth token: {e}"))?;
    Ok(tok.access_token)
}

fn extract_query_param(uri: &str, key: &str) -> Option<String> {
    let (_, query) = uri.split_once('?')?;
    let query = query.split('#').next().unwrap_or(query);
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=')
            && k == key
        {
            return Some(percent_decode(v));
        }
    }
    None
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            use std::fmt::Write as _;
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

const fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

const SHA256_K: [u32; 64] = [
    0x428a_2f98,
    0x7137_4491,
    0xb5c0_fbcf,
    0xe9b5_dba5,
    0x3956_c25b,
    0x59f1_11f1,
    0x923f_82a4,
    0xab1c_5ed5,
    0xd807_aa98,
    0x1283_5b01,
    0x2431_85be,
    0x550c_7dc3,
    0x72be_5d74,
    0x80de_b1fe,
    0x9bdc_06a7,
    0xc19b_f174,
    0xe49b_69c1,
    0xefbe_4786,
    0x0fc1_9dc6,
    0x240c_a1cc,
    0x2de9_2c6f,
    0x4a74_84aa,
    0x5cb0_a9dc,
    0x76f9_88da,
    0x983e_5152,
    0xa831_c66d,
    0xb003_27c8,
    0xbf59_7fc7,
    0xc6e0_0bf3,
    0xd5a7_9147,
    0x06ca_6351,
    0x1429_2967,
    0x27b7_0a85,
    0x2e1b_2138,
    0x4d2c_6dfc,
    0x5338_0d13,
    0x650a_7354,
    0x766a_0abb,
    0x81c2_c92e,
    0x9272_2c85,
    0xa2bf_e8a1,
    0xa81a_664b,
    0xc24b_8b70,
    0xc76c_51a3,
    0xd192_e819,
    0xd699_0624,
    0xf40e_3585,
    0x106a_a070,
    0x19a4_c116,
    0x1e37_6c08,
    0x2748_774c,
    0x34b0_bcb5,
    0x391c_0cb3,
    0x4ed8_aa4a,
    0x5b9c_ca4f,
    0x682e_6ff3,
    0x748f_82ee,
    0x78a5_636f,
    0x84c8_7814,
    0x8cc7_0208,
    0x90be_fffa,
    0xa450_6ceb,
    0xbef9_a3f7,
    0xc671_78f2,
];

fn sha256_base64url(data: &[u8]) -> String {
    let digest = sha256(data);
    base64url_nopad(&digest)
}

fn sha256(data: &[u8]) -> [u8; 32] {
    let mut state: [u32; 8] = [
        0x6a09_e667,
        0xbb67_ae85,
        0x3c6e_f372,
        0xa54f_f53a,
        0x510e_527f,
        0x9b05_688c,
        0x1f83_d9ab,
        0x5be0_cd19,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity((data.len() + 9).div_ceil(64) * 64);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (i, word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA256_K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        for (s, v) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *s = s.wrapping_add(v);
        }
    }
    let mut out = [0u8; 32];
    for (slot, word) in out.as_chunks_mut::<4>().0.iter_mut().zip(state) {
        *slot = word.to_be_bytes();
    }
    out
}

fn base64url_nopad(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);
        out.push(char::from(ALPHABET[usize::from(b0 >> 2)]));
        out.push(char::from(
            ALPHABET[usize::from(((b0 & 0x03) << 4) | (b1 >> 4))],
        ));
        if chunk.len() > 1 {
            out.push(char::from(
                ALPHABET[usize::from(((b1 & 0x0f) << 2) | (b2 >> 6))],
            ));
        }
        if chunk.len() > 2 {
            out.push(char::from(ALPHABET[usize::from(b2 & 0x3f)]));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::sha256_base64url;

    #[test]
    fn rfc7636_s256_challenge_matches_reference_vector() {
        let verifier = b"dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(
            sha256_base64url(verifier),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }
}
