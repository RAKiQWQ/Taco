//! Compiling plugin sources and rustdoc manuals on a remote offload VM.
//!
//! Mirrors `<home>/sdk` and `<home>/plugins/<name>` under `<work_dir>/home-<sdk>/` so relative
//! `../../sdk` manifest and WIT paths resolve identically without altering source manifests.
use super::{
    BuildFailure, Development, DevelopmentError, ToolchainProblem,
    build::{Built, Compiled, TARGET, excerpts, parse_messages},
    cache::Build,
    error::io,
    navigation, readme,
    tree::FileTree,
};
use crate::offload::{BackendSettings, OffloadBackend, OffloadError, RemoteCommand};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use taco_core::{ContentHash, PluginName, PluginSettings, Utc};
use taco_kernel::ArtifactSource;
use tokio_util::sync::CancellationToken;

/// Maximum wall-clock time allowed for one remote Cargo stage (`clippy`, `build`, or `doc`).
const STAGE_TIMEOUT: Duration = Duration::from_secs(600);

/// Marker written after uploading the embedded SDK for one content hash.
const SDK_READY_MARKER: &str = ".taco-sdk-ready";

impl Development {
    /// Render only the missing navigation manual on the remote VM when a cached build is reused.
    pub(super) async fn remote_cached_navigation(
        &self,
        name: &PluginName,
        directory: &Path,
        source: &FileTree,
        settings: &BackendSettings,
        cancel: &CancellationToken,
    ) -> Result<(), DevelopmentError> {
        let backend = connect(name, settings)?;
        let remote_home = self.remote_home(settings);
        let _toolchain = self
            .check_remote_toolchain(name, &backend, settings, cancel)
            .await?;
        self.ensure_remote_sdk(name, &backend, &remote_home, cancel)
            .await?;
        self.stage_plugin_source(name, &backend, &remote_home, source, cancel)
            .await?;
        let manual = self
            .remote_navigation(name, &backend, settings, &remote_home, cancel)
            .await?;
        self.unchanged(name, directory, source).await?;
        self.remember_navigation(source.hash(), &manual).await
    }

    /// Compile, validate, document and cache a plugin using the remote VM instead of local Cargo.
    pub(super) async fn build_remote(
        &self,
        name: &PluginName,
        directory: &Path,
        source: FileTree,
        settings: &BackendSettings,
        cancel: &CancellationToken,
    ) -> Result<Built, DevelopmentError> {
        let sdk_hash = self.sdk.hash();
        let backend = connect(name, settings)?;
        let remote_home = self.remote_home(settings);
        let toolchain = self
            .check_remote_toolchain(name, &backend, settings, cancel)
            .await?;
        self.ensure_remote_sdk(name, &backend, &remote_home, cancel)
            .await?;
        self.stage_plugin_source(name, &backend, &remote_home, &source, cancel)
            .await?;
        let (bytes, compiled) = self
            .remote_compile(name, directory, &source, &backend, settings, cancel)
            .await?;
        let loaded = self
            .runtime
            .load(&bytes, &PluginSettings::default())
            .await
            .map_err(|error| DevelopmentError::Build {
                name: name.clone(),
                failure: BuildFailure::EmptySettings(error),
            })?;
        readme::write(directory, &loaded).await?;
        let manual = self
            .remote_navigation(name, &backend, settings, &remote_home, cancel)
            .await?;
        let after = self.unchanged(name, directory, &source).await?;
        self.store
            .remember_build(Build {
                source: after.hash(),
                sdk: sdk_hash,
                artifact: ContentHash::of(&bytes),
                toolchain,
                created_at: Utc::now(),
            })
            .await?;
        self.remember_navigation(after.hash(), &manual).await?;
        Ok(Built {
            artifact: ArtifactSource::Bytes(bytes),
            tree: after,
            compiled,
        })
    }

    fn remote_home(&self, settings: &BackendSettings) -> String {
        let hash = self.sdk.hash().to_string().replace(':', "-");
        let short = &hash[..hash.len().min(23)];
        format!("{}/home-{short}", settings.work_dir())
    }

    async fn ensure_remote_sdk(
        &self,
        name: &PluginName,
        backend: &OffloadBackend,
        remote_home: &str,
        cancel: &CancellationToken,
    ) -> Result<(), DevelopmentError> {
        let sdk_dir = format!("{remote_home}/sdk");
        let marker = format!("{sdk_dir}/{SDK_READY_MARKER}");
        match backend.read_file(&marker, cancel).await {
            Ok(_) => return Ok(()),
            Err(OffloadError::NotFound(_)) => {}
            Err(error) => return Err(map_offload_error(name, error)),
        }
        let mut files = self.sdk.files();
        files.push((SDK_READY_MARKER, b"ok\n"));
        backend
            .write_files(&sdk_dir, &files, true, cancel)
            .await
            .map_err(|e| map_offload_error(name, e))
    }

    async fn stage_plugin_source(
        &self,
        name: &PluginName,
        backend: &OffloadBackend,
        remote_home: &str,
        source: &FileTree,
        cancel: &CancellationToken,
    ) -> Result<(), DevelopmentError> {
        let plugin_dir = format!("{remote_home}/plugins/{name}");
        let files: Vec<(&str, &[u8])> = source
            .files
            .iter()
            .map(|(p, b)| (p.as_str(), b.as_slice()))
            .collect();
        backend
            .write_files(&plugin_dir, &files, true, cancel)
            .await
            .map_err(|e| map_offload_error(name, e))
    }

    async fn remote_compile(
        &self,
        name: &PluginName,
        local_dir: &Path,
        source: &FileTree,
        backend: &OffloadBackend,
        settings: &BackendSettings,
        cancel: &CancellationToken,
    ) -> Result<(Vec<u8>, Compiled), DevelopmentError> {
        let remote_home = self.remote_home(settings);
        let plugin_dir = format!("{remote_home}/plugins/{name}");
        let manifest = PathBuf::from(format!("{plugin_dir}/Cargo.toml"));
        let target_dir = format!("{}/target", settings.work_dir());
        let mut log = Vec::new();
        let mut messages = Vec::new();
        let mut artifact = None;
        for stage in ["clippy", "build"] {
            let extra = if stage == "clippy" {
                " -- -D warnings"
            } else {
                ""
            };
            let script = format!(
                "export PATH=\"$HOME/.cargo/bin:$PATH\"; \
                 cargo {stage} --lib --release --target {TARGET} \
                 --message-format=json-render-diagnostics \
                 --target-dir \"$TACO_TARGET_DIR\"{extra}"
            );
            let output = backend
                .exec(
                    &RemoteCommand {
                        script,
                        cwd: plugin_dir.clone(),
                        env: vec![
                            ("RUSTUP_TOOLCHAIN".into(), self.sdk.toolchain().to_owned()),
                            ("RUSTUP_AUTO_INSTALL".into(), "0".into()),
                            ("TACO_TARGET_DIR".into(), target_dir.clone()),
                        ],
                        timeout: STAGE_TIMEOUT,
                    },
                    cancel,
                )
                .await
                .map_err(|e| map_offload_error(name, e))?;
            log.extend_from_slice(&output.stdout);
            log.extend_from_slice(&output.stderr);
            parse_messages(&output.stdout, &manifest, &mut messages, &mut artifact);
            if output.exit_code != Some(0) {
                return Err(self
                    .stage_failed(name, stage, &log, messages, &output.stderr)
                    .await);
            }
        }
        let log_path = self.build_log(name, &log).await?;
        let Some(remote_wasm) = artifact else {
            return Err(DevelopmentError::Build {
                name: name.clone(),
                failure: BuildFailure::NoArtifact(log_path),
            });
        };
        let wasm_path = remote_wasm.to_string_lossy();
        let bytes = backend
            .read_file(&wasm_path, cancel)
            .await
            .map_err(|e| map_offload_error(name, e))?;
        self.sync_remote_lockfile(name, local_dir, source, backend, &plugin_dir, cancel)
            .await?;
        Ok((
            bytes,
            Compiled {
                reused: false,
                diagnostics: excerpts(messages),
                log: Some(log_path),
            },
        ))
    }

    async fn sync_remote_lockfile(
        &self,
        name: &PluginName,
        local_dir: &Path,
        source: &FileTree,
        backend: &OffloadBackend,
        plugin_dir: &str,
        cancel: &CancellationToken,
    ) -> Result<(), DevelopmentError> {
        let remote_lock = format!("{plugin_dir}/Cargo.lock");
        let lock_bytes = match backend.read_file(&remote_lock, cancel).await {
            Ok(bytes) => bytes,
            Err(OffloadError::NotFound(_)) => return Ok(()),
            Err(error) => return Err(map_offload_error(name, error)),
        };
        let unchanged = source
            .files
            .iter()
            .find(|(p, _)| p.as_str() == "Cargo.lock")
            .is_some_and(|(_, existing)| existing.as_slice() == lock_bytes.as_slice());
        if !unchanged {
            let local_lock = local_dir.join("Cargo.lock");
            tokio::fs::write(&local_lock, &lock_bytes)
                .await
                .map_err(|error| io(&local_lock, &error))?;
        }
        Ok(())
    }

    async fn remote_navigation(
        &self,
        name: &PluginName,
        backend: &OffloadBackend,
        settings: &BackendSettings,
        remote_home: &str,
        cancel: &CancellationToken,
    ) -> Result<FileTree, DevelopmentError> {
        let plugin_dir = format!("{remote_home}/plugins/{name}");
        let manifest = PathBuf::from(format!("{plugin_dir}/Cargo.toml"));
        let target_dir = format!("{}/target-doc", settings.work_dir());
        let script = format!(
            "export PATH=\"$HOME/.cargo/bin:$PATH\"; \
             cargo doc --lib --no-deps --target {TARGET} \
             --message-format=json-render-diagnostics \
             --target-dir \"$TACO_TARGET_DIR\""
        );
        let output = backend
            .exec(
                &RemoteCommand {
                    script,
                    cwd: plugin_dir,
                    env: vec![
                        ("RUSTUP_TOOLCHAIN".into(), self.sdk.toolchain().to_owned()),
                        ("RUSTC_BOOTSTRAP".into(), "1".into()),
                        ("RUSTUP_AUTO_INSTALL".into(), "0".into()),
                        ("RUSTDOCFLAGS".into(), taco_manual::RUSTDOCFLAGS.into()),
                        ("TACO_TARGET_DIR".into(), target_dir.clone()),
                    ],
                    timeout: STAGE_TIMEOUT,
                },
                cancel,
            )
            .await
            .map_err(|e| map_offload_error(name, e))?;
        let mut messages = Vec::new();
        parse_messages(&output.stdout, &manifest, &mut messages, &mut None);
        if output.exit_code != Some(0) {
            let log = [output.stdout.as_slice(), &output.stderr].concat();
            return Err(self
                .stage_failed(name, "doc", &log, messages, &output.stderr)
                .await);
        }
        let library = navigation::library(&output.stdout, &manifest).ok_or_else(|| {
            DevelopmentError::Host(format!("remote cargo doc named no library for {name}"))
        })?;
        let json_path = format!(
            "{target_dir}/{TARGET}/doc/{}.json",
            library.replace('-', "_")
        );
        let bytes = backend
            .read_file(&json_path, cancel)
            .await
            .map_err(|e| map_offload_error(name, e))?;
        let krate = taco_manual::read(&bytes)
            .map_err(|error| DevelopmentError::Host(format!("{json_path}: {error}")))?;
        let files = taco_manual::navigation(&krate, "");
        FileTree::from_files(
            files
                .iter()
                .map(|(path, text)| (path.as_str(), text.clone().into_bytes())),
        )
    }

    async fn check_remote_toolchain(
        &self,
        name: &PluginName,
        backend: &OffloadBackend,
        settings: &BackendSettings,
        cancel: &CancellationToken,
    ) -> Result<String, DevelopmentError> {
        let channel = self.sdk.toolchain();
        match probe_remote_rustc(name, backend, settings.work_dir(), channel, cancel).await? {
            Ok(version) => return Ok(version),
            Err(_) if settings.auto_bootstrap_toolchain() => {
                bootstrap_remote_toolchain(name, backend, settings.work_dir(), channel, cancel)
                    .await?;
            }
            Err(problem) => {
                return Err(DevelopmentError::Build {
                    name: name.clone(),
                    failure: BuildFailure::Toolchain {
                        channel: channel.to_owned(),
                        problem,
                    },
                });
            }
        }
        probe_remote_rustc(name, backend, settings.work_dir(), channel, cancel)
            .await?
            .map_err(|problem| DevelopmentError::Build {
                name: name.clone(),
                failure: BuildFailure::Toolchain {
                    channel: channel.to_owned(),
                    problem,
                },
            })
    }
}

fn connect(
    name: &PluginName,
    settings: &BackendSettings,
) -> Result<OffloadBackend, DevelopmentError> {
    settings.connect().map_err(|e| map_offload_error(name, e))
}

fn map_offload_error(name: &PluginName, error: OffloadError) -> DevelopmentError {
    match error {
        OffloadError::Cancelled => DevelopmentError::Cancelled,
        other => DevelopmentError::Build {
            name: name.clone(),
            failure: BuildFailure::Offload(other.to_string()),
        },
    }
}

async fn probe_remote_rustc(
    name: &PluginName,
    backend: &OffloadBackend,
    work_dir: &str,
    channel: &str,
    cancel: &CancellationToken,
) -> Result<Result<String, ToolchainProblem>, DevelopmentError> {
    let script = format!(
        "export PATH=\"$HOME/.cargo/bin:$PATH\"; \
         rustc -vV || exit 41; \
         sysroot=$(rustc --print sysroot) || exit 41; \
         [ -d \"$sysroot/lib/rustlib/{TARGET}\" ] || exit 42"
    );
    let out = backend
        .exec(
            &RemoteCommand {
                script,
                cwd: work_dir.to_owned(),
                env: vec![
                    ("RUSTUP_TOOLCHAIN".into(), channel.to_owned()),
                    ("RUSTUP_AUTO_INSTALL".into(), "0".into()),
                ],
                timeout: Duration::from_secs(60),
            },
            cancel,
        )
        .await
        .map_err(|e| map_offload_error(name, e))?;
    match out.exit_code {
        Some(41) | None => return Ok(Err(ToolchainProblem::Missing)),
        Some(42) => {
            let version = String::from_utf8_lossy(&out.stdout);
            if let Some(found) = version.lines().find_map(|l| l.strip_prefix("release: "))
                && found != channel
            {
                return Ok(Err(ToolchainProblem::Release {
                    found: found.to_owned(),
                }));
            }
            return Ok(Err(ToolchainProblem::Target));
        }
        Some(0) => {}
        _ => return Ok(Err(ToolchainProblem::Missing)),
    }
    let version = String::from_utf8(out.stdout)
        .map_err(|e| DevelopmentError::Host(format!("remote rustc -vV UTF-8: {e}")))?;
    let release = version
        .lines()
        .find_map(|line| line.strip_prefix("release: "))
        .ok_or_else(|| {
            DevelopmentError::Host(format!("remote rustc -vV names no release: {version}"))
        })?;
    if release != channel {
        return Ok(Err(ToolchainProblem::Release {
            found: release.to_owned(),
        }));
    }
    Ok(Ok(version))
}

async fn bootstrap_remote_toolchain(
    name: &PluginName,
    backend: &OffloadBackend,
    work_dir: &str,
    channel: &str,
    cancel: &CancellationToken,
) -> Result<(), DevelopmentError> {
    let script = format!(
        "set -eu; export PATH=\"$HOME/.cargo/bin:$PATH\"; \
         if ! command -v rustup >/dev/null 2>&1; then \
             curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | \
                 sh -s -- -y --profile minimal --default-toolchain none; \
             export PATH=\"$HOME/.cargo/bin:$PATH\"; \
         fi; \
         rustup toolchain install \"$TACO_CHANNEL\" --profile minimal --component clippy --target {TARGET}"
    );
    let out = backend
        .exec(
            &RemoteCommand {
                script,
                cwd: work_dir.to_owned(),
                env: vec![("TACO_CHANNEL".into(), channel.to_owned())],
                timeout: STAGE_TIMEOUT,
            },
            cancel,
        )
        .await
        .map_err(|e| map_offload_error(name, e))?;
    if out.exit_code != Some(0) {
        return Err(DevelopmentError::Build {
            name: name.clone(),
            failure: BuildFailure::Offload(format!(
                "remote toolchain bootstrap failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            )),
        });
    }
    Ok(())
}
