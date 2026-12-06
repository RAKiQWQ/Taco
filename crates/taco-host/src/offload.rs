//! Offloading plugin builds and heavy shell commands to an external Linux VM.
//!
//! A constrained 1c1g host keeps Taco's SQLite log, Wasmtime runtime and channels locally while
//! delegating Cargo builds and opt-in shell workloads to Fly.io Sprites or an SSH host.
mod sprites;
mod ssh;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};
use taco_core::{BaseUrl, RegistrationId};
use taco_kernel::{ConfigTable, KernelSettings, Registry, SettingsError, TableOwner, View};
use tokio_util::sync::CancellationToken;

/// Default remote scratch root where Taco stages SDK projections, plugin sources and caches.
pub const DEFAULT_WORK_DIR: &str = "/var/tmp/taco-offload";

/// Default Fly.io Sprites control-plane base URL.
pub const DEFAULT_SPRITES_API_URL: &str = "https://api.sprites.dev";

/// Default environment variable holding the Sprites Bearer token.
pub const DEFAULT_SPRITES_TOKEN_ENV: &str = "SPRITES_TOKEN";

/// Where plugin compilation runs during `apply` and startup preparation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BuildTarget {
    /// Run `rustc`, `cargo clippy`, `cargo build` and `cargo doc` on this host.
    #[default]
    Local,
    /// Ship plugin sources and the embedded SDK to the configured remote VM.
    Remote,
}

/// Parsed `[offload]` configuration from `config.toml`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OffloadSettings {
    /// Where plugin sources are compiled.
    pub build: BuildTarget,
    /// Whether `shell_exec` accepts `target = "remote"`.
    pub shell: bool,
    /// External Linux VM driver, absent when `[offload]` is omitted or inert.
    pub backend: Option<BackendSettings>,
}

/// External VM driver configured under `[offload.backend]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackendSettings {
    /// Fly.io Sprites persistent Firecracker microVM accessed over HTTPS.
    Sprites(SpritesSettings),
    /// Any reachable Linux machine accessed over OpenSSH.
    Ssh(SshSettings),
}

/// Connection and lifecycle parameters for a Fly.io Sprite VM.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpritesSettings {
    /// Control-plane base URL, normally `https://api.sprites.dev`.
    pub api_url: BaseUrl,
    /// Sprite instance name within the authenticated organization.
    pub sprite: String,
    /// Environment variable on the Taco host containing the Bearer token.
    pub token_env: String,
    /// Absolute directory inside the Sprite VM used for builds and staged files.
    pub work_dir: String,
    /// Create the Sprite automatically on `404 Not Found` before running work.
    pub auto_create: bool,
    /// Install `rustup`, the pinned Rust channel and `wasm32-wasip2` remotely when absent.
    pub auto_bootstrap_toolchain: bool,
}

/// Connection parameters for an external Linux machine over OpenSSH.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshSettings {
    /// Target host or `user@host` passed to `ssh`.
    pub destination: String,
    /// Optional TCP port passed via `-p`.
    pub port: Option<u16>,
    /// Optional private key file on the Taco host passed via `-i`.
    pub identity_file: Option<PathBuf>,
    /// Absolute directory on the remote host used for builds and staged files.
    pub work_dir: String,
    /// Install `rustup`, the pinned Rust channel and `wasm32-wasip2` remotely when absent.
    pub auto_bootstrap_toolchain: bool,
}

/// One non-interactive command execution request sent to a remote VM.
#[derive(Debug, Clone)]
pub struct RemoteCommand {
    /// Shell script executed via `sh -c`.
    pub script: String,
    /// Remote working directory, created before the script runs.
    pub cwd: String,
    /// Extra environment variables exported exclusively for this command.
    pub env: Vec<(String, String)>,
    /// Wall-clock limit for the remote execution.
    pub timeout: Duration,
}

/// Exit status and captured streams returned by a completed remote command.
#[derive(Debug, Clone)]
pub struct RemoteOutput {
    /// Process exit code, or `None` when terminated by a signal.
    pub exit_code: Option<i32>,
    /// Raw bytes written to standard output.
    pub stdout: Vec<u8>,
    /// Raw bytes written to standard error.
    pub stderr: Vec<u8>,
}

/// Failure while communicating with or executing on an offload VM.
#[derive(Debug, thiserror::Error)]
pub enum OffloadError {
    /// Required credential environment variable is unset or empty on the Taco host.
    #[error("environment variable {0} is not set")]
    MissingCredential(String),
    /// Remote execution exceeded its wall-clock deadline.
    #[error("remote command timed out after {} ms", .0.as_millis())]
    Timeout(Duration),
    /// Caller cancelled the operation before completion.
    #[error("remote operation cancelled")]
    Cancelled,
    /// Requested operation, such as live CoW checkpointing, is not supported by this driver.
    #[error("{0}")]
    Unsupported(String),
    /// Remote file was missing when Taco tried to read it back.
    #[error("remote file not found: {0}")]
    NotFound(String),
    /// Transport, HTTP API, or remote process setup failed.
    #[error("{0}")]
    Transport(String),
}

/// Executable handle to a configured remote VM backend.
pub enum OffloadBackend {
    /// HTTPS client speaking the Sprites v1 REST protocol.
    Sprites(sprites::SpritesClient),
    /// OpenSSH client invoking `ssh` in batch mode.
    Ssh(ssh::SshClient),
}

impl BackendSettings {
    /// Remote scratch root configured for this backend.
    pub fn work_dir(&self) -> &str {
        match self {
            Self::Sprites(settings) => &settings.work_dir,
            Self::Ssh(settings) => &settings.work_dir,
        }
    }

    /// Whether missing Rust toolchains on the remote VM should be installed automatically.
    pub fn auto_bootstrap_toolchain(&self) -> bool {
        match self {
            Self::Sprites(settings) => settings.auto_bootstrap_toolchain,
            Self::Ssh(settings) => settings.auto_bootstrap_toolchain,
        }
    }

    /// Construct a driver client from these validated settings.
    pub fn connect(&self) -> Result<OffloadBackend, OffloadError> {
        match self {
            Self::Sprites(settings) => {
                sprites::SpritesClient::new(settings.clone()).map(OffloadBackend::Sprites)
            }
            Self::Ssh(settings) => Ok(OffloadBackend::Ssh(ssh::SshClient::new(settings.clone()))),
        }
    }
}

impl OffloadBackend {
    /// Construct an SSH backend invoking a custom executable path instead of `ssh`.
    pub fn ssh_with_program(settings: SshSettings, program: PathBuf) -> Self {
        Self::Ssh(ssh::SshClient::with_program(settings, program))
    }

    /// Upload `files` (relative paths and contents) under `root`, optionally clearing `root` first.
    pub async fn write_files(
        &self,
        root: &str,
        files: &[(&str, &[u8])],
        clean_first: bool,
        cancel: &CancellationToken,
    ) -> Result<(), OffloadError> {
        match self {
            Self::Sprites(client) => client.write_files(root, files, clean_first, cancel).await,
            Self::Ssh(client) => client.write_files(root, files, clean_first, cancel).await,
        }
    }

    /// Read the exact bytes of a remote file at `path`.
    pub async fn read_file(
        &self,
        path: &str,
        cancel: &CancellationToken,
    ) -> Result<Vec<u8>, OffloadError> {
        match self {
            Self::Sprites(client) => client.read_file(path, cancel).await,
            Self::Ssh(client) => client.read_file(path, cancel).await,
        }
    }

    /// Run `command` on the remote VM and capture its exit code, stdout and stderr.
    pub async fn exec(
        &self,
        command: &RemoteCommand,
        cancel: &CancellationToken,
    ) -> Result<RemoteOutput, OffloadError> {
        match self {
            Self::Sprites(client) => client.exec(command, cancel).await,
            Self::Ssh(client) => client.exec(command, cancel).await,
        }
    }

    /// Take a point-in-time CoW filesystem checkpoint of the remote VM when supported.
    pub async fn checkpoint(
        &self,
        comment: &str,
        cancel: &CancellationToken,
    ) -> Result<String, OffloadError> {
        match self {
            Self::Sprites(client) => client.checkpoint(comment, cancel).await,
            Self::Ssh(_) => Err(OffloadError::Unsupported(
                "live VM checkpoints require [offload.backend] kind = \"sprites\"".into(),
            )),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawOffload {
    build: Option<BuildTarget>,
    shell: Option<bool>,
    backend: Option<RawBackend>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum RawBackend {
    Sprites {
        sprite: String,
        #[serde(default = "default_token_env")]
        token_env: String,
        #[serde(default = "default_api_url")]
        api_url: String,
        #[serde(default = "default_work_dir")]
        work_dir: String,
        #[serde(default = "enabled_by_default")]
        auto_create: bool,
        #[serde(default = "enabled_by_default")]
        auto_bootstrap_toolchain: bool,
    },
    Ssh {
        destination: String,
        port: Option<u16>,
        identity_file: Option<PathBuf>,
        #[serde(default = "default_work_dir")]
        work_dir: String,
        #[serde(default)]
        auto_bootstrap_toolchain: bool,
    },
}

fn default_token_env() -> String {
    DEFAULT_SPRITES_TOKEN_ENV.into()
}
fn default_api_url() -> String {
    DEFAULT_SPRITES_API_URL.into()
}
fn default_work_dir() -> String {
    DEFAULT_WORK_DIR.into()
}
fn enabled_by_default() -> bool {
    true
}

impl OffloadSettings {
    /// Parse and validate `[offload]` from a configuration document; returns defaults when absent.
    pub fn from_document(document: &Value) -> Result<Self, SettingsError> {
        let Some(value) = document.get("offload").filter(|v| !v.is_null()) else {
            return Ok(Self::default());
        };
        let raw: RawOffload =
            serde_json::from_value(value.clone()).map_err(|e| SettingsError::new("offload", e))?;
        let has_backend = raw.backend.is_some();
        let build = raw.build.unwrap_or(if has_backend {
            BuildTarget::Remote
        } else {
            BuildTarget::Local
        });
        let shell = raw.shell.unwrap_or(has_backend);
        let backend = raw.backend.map(parse_backend).transpose()?;
        if (build == BuildTarget::Remote || shell) && backend.is_none() {
            return Err(SettingsError::new(
                "offload",
                "backend is required when build = \"remote\" or shell = true",
            ));
        }
        Ok(Self {
            build,
            shell,
            backend,
        })
    }
}

fn parse_backend(raw: RawBackend) -> Result<BackendSettings, SettingsError> {
    let table = "offload.backend";
    let check_work_dir = |dir: &str| {
        if !dir.starts_with('/') || dir == "/" {
            return Err(SettingsError::new(
                table,
                "work_dir must be an absolute Unix path other than /",
            ));
        }
        Ok(())
    };
    match raw {
        RawBackend::Sprites {
            sprite,
            token_env,
            api_url,
            work_dir,
            auto_create,
            auto_bootstrap_toolchain,
        } => {
            if sprite.trim().is_empty()
                || !sprite
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
            {
                return Err(SettingsError::new(
                    table,
                    "sprite must contain only ASCII letters, digits, '-', '_' or '.'",
                ));
            }
            if token_env.trim().is_empty() {
                return Err(SettingsError::new(table, "token_env must not be empty"));
            }
            check_work_dir(&work_dir)?;
            let api_url: BaseUrl = api_url
                .parse()
                .map_err(|e| SettingsError::new(table, format!("api_url: {e}")))?;
            Ok(BackendSettings::Sprites(SpritesSettings {
                api_url,
                sprite,
                token_env,
                work_dir: work_dir.trim_end_matches('/').to_owned(),
                auto_create,
                auto_bootstrap_toolchain,
            }))
        }
        RawBackend::Ssh {
            destination,
            port,
            identity_file,
            work_dir,
            auto_bootstrap_toolchain,
        } => {
            let trimmed = destination.trim();
            if trimmed.is_empty() || trimmed.starts_with('-') {
                return Err(SettingsError::new(
                    table,
                    "destination must be a non-empty host or user@host",
                ));
            }
            check_work_dir(&work_dir)?;
            Ok(BackendSettings::Ssh(SshSettings {
                destination: trimmed.to_owned(),
                port,
                identity_file,
                work_dir: work_dir.trim_end_matches('/').to_owned(),
                auto_bootstrap_toolchain,
            }))
        }
    }
}

/// Configuration table owner that validates `[offload]` during registration admission.
pub const TABLE_OWNER: TableOwner = TableOwner {
    tables: &[ConfigTable::Single("offload")],
    declare: |document, _kernel: &KernelSettings| {
        OffloadSettings::from_document(document)?;
        Ok(Vec::new())
    },
};

type CachedOffload = (RegistrationId, Result<Arc<OffloadSettings>, SettingsError>);

/// Shared runtime reader for the active `[offload]` settings, bound once `Registry` opens.
#[derive(Clone, Default)]
pub struct OffloadAccess {
    registry: Arc<OnceLock<Arc<Registry>>>,
    cache: Arc<Mutex<Option<CachedOffload>>>,
}

impl OffloadAccess {
    /// Construct an unbound handle before the registry is opened.
    pub fn new() -> Self {
        Self::default()
    }

    /// Bind the live registry so tools sample the active generation's `[offload]` table.
    pub fn bind(&self, registry: Arc<Registry>) {
        let _ = self.registry.set(registry);
    }

    /// Read the active `[offload]` settings, returning defaults when unbound or unconfigured.
    pub fn active(&self) -> Result<Arc<OffloadSettings>, SettingsError> {
        let Some(registry) = self.registry.get() else {
            return Ok(Arc::new(OffloadSettings::default()));
        };
        self.read_view(&registry.view())
    }

    fn read_view(&self, view: &View) -> Result<Arc<OffloadSettings>, SettingsError> {
        let mut guard = self
            .cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((id, cached)) = &*guard
            && *id == view.config.registration
        {
            return cached.clone();
        }
        let parsed = OffloadSettings::from_document(&view.config.document).map(Arc::new);
        *guard = Some((view.config.registration, parsed.clone()));
        parsed
    }
}
