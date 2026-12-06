//! HTTPS client for Fly.io Sprites (`https://api.sprites.dev/v1`).
//!
//! Files sync through `/fs/write` and `/fs/read`, checkpoints call `/checkpoints`, and commands run
//! via `/exec` inside a per-call scratch directory so exit status, stdout and stderr stay exact.
use super::{OffloadError, RemoteCommand, RemoteOutput, SpritesSettings};
use reqwest::{Method, StatusCode};
use serde::Deserialize;
use serde_json::json;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// Client speaking the Sprites v1 HTTP API for one named Sprite VM.
pub struct SpritesClient {
    http: reqwest::Client,
    settings: SpritesSettings,
}

#[derive(Deserialize)]
struct CheckpointResponse {
    id: Option<String>,
}

impl SpritesClient {
    pub(super) fn new(settings: SpritesSettings) -> Result<Self, OffloadError> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .build()
            .map_err(|e| OffloadError::Transport(format!("sprites HTTP client: {e}")))?;
        Ok(Self { http, settings })
    }

    fn token(&self) -> Result<String, OffloadError> {
        let value = std::env::var(&self.settings.token_env)
            .ok()
            .filter(|v| !v.trim().is_empty())
            .ok_or_else(|| OffloadError::MissingCredential(self.settings.token_env.clone()))?;
        Ok(value)
    }

    fn endpoint(&self, suffix: &str) -> String {
        let base = self.settings.api_url.url().as_str().trim_end_matches('/');
        format!("{base}{suffix}")
    }

    fn sprite_url(
        &self,
        suffix: &str,
        query: &[(&str, &str)],
    ) -> Result<reqwest::Url, OffloadError> {
        let raw = self.endpoint(&format!("/v1/sprites/{}{suffix}", self.settings.sprite));
        let mut url = reqwest::Url::parse(&raw)
            .map_err(|e| OffloadError::Transport(format!("invalid sprites URL {raw}: {e}")))?;
        if !query.is_empty() {
            let mut pairs = url.query_pairs_mut();
            for (key, value) in query {
                pairs.append_pair(key, value);
            }
        }
        Ok(url)
    }

    /// Ensure the target Sprite exists, creating it on `404` when `auto_create` is enabled.
    async fn ensure_sprite(
        &self,
        token: &str,
        cancel: &CancellationToken,
    ) -> Result<(), OffloadError> {
        if !self.settings.auto_create {
            return Ok(());
        }
        let get = self
            .http
            .request(Method::GET, self.sprite_url("", &[])?)
            .bearer_auth(token);
        let response = send_cancellable(get, None, cancel).await?;
        if response.status().is_success() {
            return Ok(());
        }
        if response.status() != StatusCode::NOT_FOUND {
            let status = response.status();
            let body = read_body(response, cancel).await.unwrap_or_default();
            return Err(OffloadError::Transport(format!(
                "sprites GET /v1/sprites/{}: {status}: {}",
                self.settings.sprite,
                String::from_utf8_lossy(&body)
            )));
        }
        let payload = serde_json::to_vec(&json!({ "name": self.settings.sprite }))
            .map_err(|e| OffloadError::Transport(e.to_string()))?;
        let create = self
            .http
            .request(Method::POST, self.endpoint("/v1/sprites"))
            .bearer_auth(token)
            .header("content-type", "application/json")
            .body(payload);
        let created = send_cancellable(create, None, cancel).await?;
        // Concurrent callers may race and receive 409 Conflict after the Sprite appears.
        if !created.status().is_success() && created.status() != StatusCode::CONFLICT {
            let status = created.status();
            let body = read_body(created, cancel).await.unwrap_or_default();
            return Err(OffloadError::Transport(format!(
                "sprites POST /v1/sprites: {status}: {}",
                String::from_utf8_lossy(&body)
            )));
        }
        Ok(())
    }

    pub(super) async fn write_files(
        &self,
        root: &str,
        files: &[(&str, &[u8])],
        clean_first: bool,
        cancel: &CancellationToken,
    ) -> Result<(), OffloadError> {
        let token = self.token()?;
        self.ensure_sprite(&token, cancel).await?;
        let trimmed_root = root.trim_end_matches('/');
        if clean_first {
            let _ = self.delete_path(&token, trimmed_root, cancel).await;
        }
        for (relative, bytes) in files {
            let path = format!("{trimmed_root}/{}", relative.trim_start_matches('/'));
            let url = self.sprite_url(
                "/fs/write",
                &[("path", path.as_str()), ("mode", "0644"), ("mkdir", "true")],
            )?;
            let req = self
                .http
                .request(Method::PUT, url)
                .bearer_auth(&token)
                .body(bytes.to_vec());
            let resp = send_cancellable(req, None, cancel).await?;
            if !resp.status().is_success() {
                let status = resp.status();
                let body = read_body(resp, cancel).await.unwrap_or_default();
                return Err(OffloadError::Transport(format!(
                    "sprites fs/write {path}: {status}: {}",
                    String::from_utf8_lossy(&body)
                )));
            }
        }
        Ok(())
    }

    pub(super) async fn read_file(
        &self,
        path: &str,
        cancel: &CancellationToken,
    ) -> Result<Vec<u8>, OffloadError> {
        let token = self.token()?;
        self.ensure_sprite(&token, cancel).await?;
        self.read_file_with_token(&token, path, cancel).await
    }

    async fn read_file_with_token(
        &self,
        token: &str,
        path: &str,
        cancel: &CancellationToken,
    ) -> Result<Vec<u8>, OffloadError> {
        let url = self.sprite_url("/fs/read", &[("path", path)])?;
        let req = self.http.request(Method::GET, url).bearer_auth(token);
        let resp = send_cancellable(req, None, cancel).await?;
        if resp.status() == StatusCode::NOT_FOUND {
            return Err(OffloadError::NotFound(path.to_owned()));
        }
        if !resp.status().is_success() {
            let status = resp.status();
            let body = read_body(resp, cancel).await.unwrap_or_default();
            return Err(OffloadError::Transport(format!(
                "sprites fs/read {path}: {status}: {}",
                String::from_utf8_lossy(&body)
            )));
        }
        read_body(resp, cancel).await
    }

    async fn delete_path(
        &self,
        token: &str,
        path: &str,
        cancel: &CancellationToken,
    ) -> Result<(), OffloadError> {
        let url = self.sprite_url("/fs/delete", &[("path", path), ("recursive", "true")])?;
        let req = self.http.request(Method::DELETE, url).bearer_auth(token);
        let resp = send_cancellable(req, None, cancel).await?;
        if !resp.status().is_success() && resp.status() != StatusCode::NOT_FOUND {
            let status = resp.status();
            let body = read_body(resp, cancel).await.unwrap_or_default();
            return Err(OffloadError::Transport(format!(
                "sprites fs/delete {path}: {status}: {}",
                String::from_utf8_lossy(&body)
            )));
        }
        Ok(())
    }

    pub(super) async fn checkpoint(
        &self,
        comment: &str,
        cancel: &CancellationToken,
    ) -> Result<String, OffloadError> {
        let token = self.token()?;
        self.ensure_sprite(&token, cancel).await?;
        let body = serde_json::to_vec(&json!({ "comment": comment }))
            .map_err(|e| OffloadError::Transport(e.to_string()))?;
        let req = self
            .http
            .request(Method::POST, self.sprite_url("/checkpoints", &[])?)
            .bearer_auth(&token)
            .header("content-type", "application/json")
            .body(body);
        let resp = send_cancellable(req, None, cancel).await?;
        let status = resp.status();
        let bytes = read_body(resp, cancel).await?;
        if !status.is_success() {
            return Err(OffloadError::Transport(format!(
                "sprites POST /checkpoints: {status}: {}",
                String::from_utf8_lossy(&bytes)
            )));
        }
        if let Ok(parsed) = serde_json::from_slice::<CheckpointResponse>(&bytes)
            && let Some(id) = parsed.id
        {
            return Ok(id);
        }
        Ok(String::from_utf8_lossy(&bytes).trim().to_owned())
    }

    pub(super) async fn exec(
        &self,
        command: &RemoteCommand,
        cancel: &CancellationToken,
    ) -> Result<RemoteOutput, OffloadError> {
        let token = self.token()?;
        self.ensure_sprite(&token, cancel).await?;
        let scratch = format!("/tmp/.taco-exec-{}", ulid::Ulid::generate());
        let wrapper = "mkdir -p \"$TACO_SCRATCH\" \"$TACO_CWD\" && \
            (cd \"$TACO_CWD\" && sh -c \"$TACO_SCRIPT\") \
            >\"$TACO_SCRATCH/out\" 2>\"$TACO_SCRATCH/err\"; \
            printf '%s' \"$?\" >\"$TACO_SCRATCH/code\"";
        let mut query = vec![
            ("cmd".to_owned(), "sh".to_owned()),
            ("cmd".to_owned(), "-c".to_owned()),
            ("cmd".to_owned(), wrapper.to_owned()),
            ("stdin".to_owned(), "false".to_owned()),
            ("env".to_owned(), format!("TACO_SCRATCH={scratch}")),
            ("env".to_owned(), format!("TACO_CWD={}", command.cwd)),
            ("env".to_owned(), format!("TACO_SCRIPT={}", command.script)),
        ];
        for (key, val) in &command.env {
            query.push(("env".to_owned(), format!("{key}={val}")));
        }
        let query_refs: Vec<(&str, &str)> = query
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let req = self
            .http
            .request(Method::POST, self.sprite_url("/exec", &query_refs)?)
            .bearer_auth(&token);
        let resp = send_cancellable(req, Some(command.timeout), cancel).await?;
        let status = resp.status();
        let exec_body = read_body(resp, cancel).await?;
        if !status.is_success() {
            let _ = self.delete_path(&token, &scratch, cancel).await;
            return Err(OffloadError::Transport(format!(
                "sprites POST /exec: {status}: {}",
                String::from_utf8_lossy(&exec_body)
            )));
        }
        let stdout = self
            .read_file_with_token(&token, &format!("{scratch}/out"), cancel)
            .await
            .unwrap_or_default();
        let stderr = self
            .read_file_with_token(&token, &format!("{scratch}/err"), cancel)
            .await
            .unwrap_or_default();
        let code_bytes = self
            .read_file_with_token(&token, &format!("{scratch}/code"), cancel)
            .await
            .unwrap_or_default();
        let _ = self.delete_path(&token, &scratch, cancel).await;
        let exit_code = std::str::from_utf8(&code_bytes)
            .ok()
            .and_then(|s| s.trim().parse::<i32>().ok());
        Ok(RemoteOutput {
            exit_code,
            stdout,
            stderr,
        })
    }
}

async fn send_cancellable(
    builder: reqwest::RequestBuilder,
    timeout: Option<Duration>,
    cancel: &CancellationToken,
) -> Result<reqwest::Response, OffloadError> {
    let send = builder.send();
    match timeout {
        Some(limit) => {
            let sleep = tokio::time::sleep(limit);
            tokio::pin!(sleep);
            tokio::select! {
                biased;
                _ = cancel.cancelled() => Err(OffloadError::Cancelled),
                _ = &mut sleep => Err(OffloadError::Timeout(limit)),
                res = send => res.map_err(|e| OffloadError::Transport(e.to_string())),
            }
        }
        None => tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(OffloadError::Cancelled),
            res = send => res.map_err(|e| OffloadError::Transport(e.to_string())),
        },
    }
}

const MAX_SPRITES_BODY_BYTES: usize = 32 * 1024 * 1024;

async fn read_body(
    mut response: reqwest::Response,
    cancel: &CancellationToken,
) -> Result<Vec<u8>, OffloadError> {
    let mut out = Vec::new();
    loop {
        let next = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(OffloadError::Cancelled),
            chunk = response.chunk() => chunk.map_err(|e| OffloadError::Transport(e.to_string()))?,
        };
        let Some(chunk) = next else {
            return Ok(out);
        };
        let remaining = MAX_SPRITES_BODY_BYTES.saturating_sub(out.len());
        if remaining == 0 {
            break;
        }
        out.extend_from_slice(&chunk[..chunk.len().min(remaining)]);
    }
    Ok(out)
}
