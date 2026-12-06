//! HTTP/1.1 listener serving `/healthz`, `/v1/bridge/poll`, and `/v1/bridge/reply`.
use super::{BridgeBroker, BridgeResponse};
use std::{collections::BTreeMap, io, net::SocketAddr, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    task::{JoinHandle, JoinSet},
};
use tokio_util::sync::CancellationToken;
use url::Url;

const MAX_HTTP_BYTES: usize = 8 * 1024 * 1024;
const POLL_HOLD_DURATION: Duration = Duration::from_secs(20);
const HTTP_READ_TIMEOUT: Duration = Duration::from_secs(15);

/// Bind and serve the HTTP/1.1 reverse-bridge hub until `stop` is cancelled and connections drain.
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
        let mut connections = JoinSet::new();
        loop {
            tokio::select! {
                biased;
                () = stop.cancelled() => break,
                Some(_) = connections.join_next(), if !connections.is_empty() => {}
                accepted = listener.accept() => {
                    let Ok((stream, _)) = accepted else { continue };
                    let (broker, token, stop_conn) = (broker.clone(), token.clone(), stop.clone());
                    connections.spawn(async move {
                        let _ = serve_connection(stream, &token, &broker, &stop_conn).await;
                    });
                }
            }
        }
        while connections.join_next().await.is_some() {}
    });
    Ok((local_addr, handle))
}

async fn serve_connection(
    mut stream: TcpStream,
    expected_token: &str,
    broker: &BridgeBroker,
    stop: &CancellationToken,
) -> io::Result<()> {
    let parsed = tokio::select! {
        biased;
        () = stop.cancelled() => return Ok(()),
        res = tokio::time::timeout(HTTP_READ_TIMEOUT, read_http_request(&mut stream)) => match res {
            Ok(inner) => inner?,
            Err(_) => return Ok(()),
        },
    };
    let Some((method, target, headers, body)) = parsed else {
        return Ok(());
    };
    if method == "GET" && target == "/healthz" {
        return write_http_response(&mut stream, 200, "application/json", br#"{"status":"ok"}"#)
            .await;
    }
    if !headers
        .get("authorization")
        .is_some_and(|v| v.trim() == format!("Bearer {expected_token}"))
    {
        return write_http_response(
            &mut stream,
            401,
            "application/json",
            br#"{"error":"unauthorized"}"#,
        )
        .await;
    }
    let (path, peer) = parse_target_and_peer(&target);
    match (method.as_str(), path.as_str()) {
        ("GET", "/v1/bridge/poll") => {
            let Some(peer) = peer.filter(|s| !s.is_empty()) else {
                return write_http_response(
                    &mut stream,
                    400,
                    "application/json",
                    br#"{"error":"missing peer"}"#,
                )
                .await;
            };
            match broker.poll_next(&peer, POLL_HOLD_DURATION, stop).await {
                Some(req) => {
                    write_http_response(
                        &mut stream,
                        200,
                        "application/json",
                        &serde_json::to_vec(&req).unwrap_or_default(),
                    )
                    .await
                }
                None => write_http_response(&mut stream, 204, "text/plain", b"").await,
            }
        }
        ("POST", "/v1/bridge/reply") => {
            let Ok(reply) = serde_json::from_slice::<BridgeResponse>(&body) else {
                return write_http_response(
                    &mut stream,
                    400,
                    "application/json",
                    br#"{"error":"invalid BridgeResponse"}"#,
                )
                .await;
            };
            let out = serde_json::json!({ "delivered": broker.complete(peer.as_deref(), reply) })
                .to_string();
            write_http_response(&mut stream, 200, "application/json", out.as_bytes()).await
        }
        _ => {
            write_http_response(
                &mut stream,
                404,
                "application/json",
                br#"{"error":"not found"}"#,
            )
            .await
        }
    }
}

fn parse_target_and_peer(target: &str) -> (String, Option<String>) {
    if let Ok(base) = Url::parse("http://localhost")
        && let Ok(parsed) = base.join(target)
    {
        let peer = parsed
            .query_pairs()
            .find_map(|(k, v)| (k == "peer").then(|| v.into_owned()));
        return (parsed.path().to_owned(), peer);
    }
    (target.split('?').next().unwrap_or(target).to_owned(), None)
}

async fn read_http_request(
    stream: &mut TcpStream,
) -> io::Result<Option<(String, String, BTreeMap<String, String>, Vec<u8>)>> {
    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        let n = stream.read(&mut chunk).await?;
        if n == 0 {
            return if buf.is_empty() {
                Ok(None)
            } else {
                Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "truncated HTTP header",
                ))
            };
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(idx) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break idx;
        }
        if buf.len() > 65_536 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "HTTP header exceeds 64 KiB",
            ));
        }
    };
    let head = String::from_utf8_lossy(&buf[..header_end]);
    let mut lines = head.split("\r\n");
    let mut parts = lines.next().unwrap_or("").split_whitespace();
    let method = parts.next().unwrap_or("").to_owned();
    let target = parts.next().unwrap_or("").to_owned();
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
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "HTTP body exceeds 8 MiB limit",
        ));
    }
    let body_start = header_end + 4;
    let mut body = Vec::with_capacity(content_len);
    if buf.len() > body_start {
        let take = (buf.len() - body_start).min(content_len);
        body.extend_from_slice(&buf[body_start..body_start + take]);
    }
    while body.len() < content_len {
        let n = stream.read(&mut chunk).await?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "truncated HTTP body",
            ));
        }
        body.extend_from_slice(&chunk[..n.min(content_len - body.len())]);
    }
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
        404 => "Not Found",
        _ => "Server Response",
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await?;
    if !body.is_empty() {
        stream.write_all(body).await?;
    }
    stream.flush().await
}
