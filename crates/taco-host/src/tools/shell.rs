//! The shell tool: running a command locally or on an external `[offload]` VM.
use super::{failure::*, resolve_path};
use crate::{
    limits::*,
    offload::{OffloadAccess, OffloadError, RemoteCommand},
};
use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::{
    path::{Component, Path},
    process::Stdio,
    time::Duration,
};
use taco_core::*;
use taco_kernel::{CallContext, Tool};
use tokio::{
    io::AsyncReadExt,
    process::{Child, Command},
};
use tokio_util::sync::CancellationToken;

/// Host where `shell_exec` runs the requested command.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum ExecutionTarget {
    /// Run on this Taco host in the Session's working directory.
    #[default]
    Local,
    /// Run on the external Linux VM configured under `[offload]`.
    Remote,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ShellArguments {
    /// The command line to run.
    command: String,
    /// The directory to run in, relative to the working directory or absolute; the working directory by default.
    cwd: Option<String>,
    /// How long the command may run, in milliseconds.
    #[serde(default = "default_timeout")]
    #[schemars(range(min = 1, max = SHELL_MAX_TIMEOUT_MS))]
    timeout_ms: u64,
    /// Where to run: `local` (default) or `remote` (offloads heavy CPU/RAM work to `[offload]`).
    #[serde(default)]
    target: ExecutionTarget,
    /// Relative file paths under `cwd` to upload to the remote workspace before running `command`.
    #[serde(default)]
    upload: Vec<String>,
    /// Relative file paths to download from the remote workspace into `cwd` after `command` exits.
    #[serde(default)]
    download: Vec<String>,
    /// Optional comment to snapshot the remote Sprite VM before running `command`.
    checkpoint: Option<String>,
}

fn default_timeout() -> u64 {
    SHELL_DEFAULT_TIMEOUT_MS
}

pub(super) struct Shell {
    node: NodeId,
    offload: OffloadAccess,
    spec: ToolSpec,
}

impl Shell {
    pub(super) fn new(node: NodeId, offload: OffloadAccess) -> Result<Self, SchemaError> {
        Ok(Self {
            node,
            offload,
            spec: ToolSpec::of::<ShellArguments>(
                "shell_exec",
                format!(
                    "Execute a command with sh -c locally or on the configured `[offload]` VM \
                     (`target = \"remote\"` for heavy builds or tests). Nonzero exit codes are \
                     returned as results. Cancellation stops the shell; detached descendants are \
                     not managed. After local shell exit, output is collected for up to {} ms. \
                     Redirect background output to a file: cmd > out.log 2>&1 &.",
                    SHELL_EXIT_GRACE.as_millis()
                ),
                Effect::SideEffect,
            )?,
        })
    }
}

#[async_trait]
impl Tool for Shell {
    fn code(&self) -> NativeCode {
        super::code()
    }

    fn spec(&self) -> ToolSpec {
        self.spec.clone()
    }

    async fn call(&self, ctx: CallContext, args: Map<String, Value>) -> Outcome {
        match self.execute(ctx, args).await {
            Ok(outcome) => outcome,
            Err(failure) => Outcome::Failed { failure },
        }
    }
}

impl Shell {
    async fn execute(
        &self,
        ctx: CallContext,
        args: Map<String, Value>,
    ) -> Result<Outcome, Failure> {
        let arguments: ShellArguments = parse_arguments(args)?;
        let cwd = match &arguments.cwd {
            None => super::local_working_dir(self.node, &ctx.working_dir)
                .await?
                .to_owned(),
            Some(cwd) => resolve_path(self.node, &ctx.working_dir, cwd).await?,
        };
        if arguments.target == ExecutionTarget::Remote {
            return self.execute_remote(&ctx, &cwd, arguments).await;
        }
        if !arguments.upload.is_empty()
            || !arguments.download.is_empty()
            || arguments.checkpoint.is_some()
        {
            return Err(failure(
                code::TOOL_INVALID_ARGUMENTS,
                "upload, download and checkpoint apply only when target is \"remote\"",
            ));
        }
        let child = Command::new("sh")
            .args(["-c", &arguments.command])
            .current_dir(&cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| failure(code::TOOL_FAILED, format!("{}: {e}", cwd.display())))?;
        collect_output(child, arguments.timeout_ms, &ctx.cancel).await
    }

    async fn execute_remote(
        &self,
        ctx: &CallContext,
        local_cwd: &Path,
        arguments: ShellArguments,
    ) -> Result<Outcome, Failure> {
        for relative in arguments.upload.iter().chain(&arguments.download) {
            validate_relative_path(relative)?;
        }
        let settings = self
            .offload
            .active()
            .map_err(|e| failure(code::TOOL_FAILED, e.to_string()))?;
        let Some(backend_settings) = settings.backend.as_ref().filter(|_| settings.shell) else {
            return Err(failure(
                code::TOOL_FAILED,
                "remote shell execution is not enabled in [offload]",
            ));
        };
        let backend = backend_settings
            .connect()
            .map_err(|e| failure(code::TOOL_FAILED, e.to_string()))?;
        let remote_cwd = format!("{}/shell/{}", backend_settings.work_dir(), ctx.session);
        upload_files(
            &backend,
            &remote_cwd,
            local_cwd,
            &arguments.upload,
            arguments.timeout_ms,
            &ctx.cancel,
        )
        .await?;
        let checkpoint_id = match &arguments.checkpoint {
            Some(comment) => Some(
                backend
                    .checkpoint(comment, &ctx.cancel)
                    .await
                    .map_err(|e| map_pre_exec_error(e, arguments.timeout_ms))?,
            ),
            None => None,
        };
        let command = RemoteCommand {
            script: arguments.command,
            cwd: remote_cwd.clone(),
            env: Vec::new(),
            timeout: Duration::from_millis(arguments.timeout_ms),
        };
        let output = match backend.exec(&command, &ctx.cancel).await {
            Ok(output) => output,
            Err(err) => return map_exec_error(err, arguments.timeout_ms),
        };
        if let Err(err) = download_files(
            &backend,
            &remote_cwd,
            local_cwd,
            &arguments.download,
            &ctx.cancel,
        )
        .await
        {
            return Ok(Outcome::Unknown {
                failure: failure(
                    &err.code,
                    format!(
                        "remote command finished (exit_code = {:?}), but downloading artifacts failed: {}",
                        output.exit_code, err.message
                    ),
                ),
            });
        }
        Ok(remote_outcome(output, checkpoint_id))
    }
}

fn map_exec_error(error: OffloadError, timeout_ms: u64) -> Result<Outcome, Failure> {
    match error {
        OffloadError::MissingCredential(var) => Err(failure(
            code::TOOL_FAILED,
            format!("environment variable {var} is not set"),
        )),
        OffloadError::Cancelled => Ok(Outcome::Unknown {
            failure: failure(
                code::CANCELLED,
                "remote command was cancelled; it may have partially run",
            ),
        }),
        OffloadError::Timeout(_) => Ok(Outcome::Unknown {
            failure: failure(
                code::TIMEOUT,
                format!(
                    "remote command timed out after {timeout_ms} ms; it may have partially run"
                ),
            ),
        }),
        other => Ok(Outcome::Unknown {
            failure: failure(
                code::TOOL_FAILED,
                format!("remote command transport failed ({other}); side effects are unknown"),
            ),
        }),
    }
}

fn remote_outcome(output: crate::offload::RemoteOutput, checkpoint_id: Option<String>) -> Outcome {
    let mut captured_stdout = CapturedOutput::default();
    captured_stdout.push(&output.stdout);
    let mut captured_stderr = CapturedOutput::default();
    captured_stderr.push(&output.stderr);
    let mut value = json!({
        "exit_code": output.exit_code,
        "stdout": captured_stdout.text(),
        "stderr": captured_stderr.text(),
        "target": "remote",
    });
    if let Some(id) = checkpoint_id {
        value["checkpoint_id"] = json!(id);
    }
    Outcome::Ok {
        value,
        images: vec![],
        outgoing: None,
    }
}

async fn upload_files(
    backend: &crate::offload::OffloadBackend,
    remote_cwd: &str,
    local_cwd: &Path,
    paths: &[String],
    timeout_ms: u64,
    cancel: &CancellationToken,
) -> Result<(), Failure> {
    if paths.is_empty() {
        return Ok(());
    }
    let mut staged = Vec::with_capacity(paths.len());
    for relative in paths {
        let path = local_cwd.join(relative);
        let bytes = tokio::fs::read(&path)
            .await
            .map_err(|e| failure(code::TOOL_FAILED, format!("{}: {e}", path.display())))?;
        staged.push((relative.clone(), bytes));
    }
    let refs: Vec<(&str, &[u8])> = staged
        .iter()
        .map(|(p, b)| (p.as_str(), b.as_slice()))
        .collect();
    backend
        .write_files(remote_cwd, &refs, false, cancel)
        .await
        .map_err(|e| map_pre_exec_error(e, timeout_ms))
}

async fn download_files(
    backend: &crate::offload::OffloadBackend,
    remote_cwd: &str,
    local_cwd: &Path,
    paths: &[String],
    cancel: &CancellationToken,
) -> Result<(), Failure> {
    for relative in paths {
        let remote_path = format!("{remote_cwd}/{}", relative.trim_start_matches('/'));
        let bytes = backend
            .read_file(&remote_path, cancel)
            .await
            .map_err(|e| failure(code::TOOL_FAILED, e.to_string()))?;
        let destination = local_cwd.join(relative);
        if let Some(parent) = destination.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| failure(code::TOOL_FAILED, format!("{}: {e}", parent.display())))?;
        }
        tokio::fs::write(&destination, &bytes)
            .await
            .map_err(|e| failure(code::TOOL_FAILED, format!("{}: {e}", destination.display())))?;
    }
    Ok(())
}

fn validate_relative_path(raw: &str) -> Result<(), Failure> {
    let path = Path::new(raw);
    if raw.trim().is_empty()
        || path.is_absolute()
        || path.components().any(|c| {
            matches!(
                c,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Err(failure(
            code::TOOL_INVALID_ARGUMENTS,
            format!("upload/download path must be relative without '..': {raw}"),
        ));
    }
    Ok(())
}

fn map_pre_exec_error(error: OffloadError, timeout_ms: u64) -> Failure {
    match error {
        OffloadError::Cancelled => failure(code::CANCELLED, "remote staging was cancelled"),
        OffloadError::Timeout(_) => failure(
            code::TIMEOUT,
            format!("remote staging timed out after {timeout_ms} ms"),
        ),
        other => failure(code::TOOL_FAILED, other.to_string()),
    }
}

async fn collect_output(
    mut child: Child,
    timeout_ms: u64,
    cancel: &CancellationToken,
) -> Result<Outcome, Failure> {
    let Some(mut stdout) = child.stdout.take() else {
        return Err(failure(code::TOOL_FAILED, "shell stdout was not piped"));
    };
    let Some(mut stderr) = child.stderr.take() else {
        return Err(failure(code::TOOL_FAILED, "shell stderr was not piped"));
    };
    let mut captured_stdout = CapturedOutput::default();
    let mut captured_stderr = CapturedOutput::default();
    let (mut stdout_open, mut stderr_open) = (true, true);
    let (mut stdout_buffer, mut stderr_buffer) = ([0; 8192], [0; 8192]);
    let deadline = tokio::time::sleep(Duration::from_millis(timeout_ms));
    let exit_grace = tokio::time::sleep(SHELL_EXIT_GRACE);
    tokio::pin!(deadline, exit_grace);
    let mut status: Option<std::process::ExitStatus> = None;
    // Descendants can inherit the pipes. Once the shell exits, bound the remaining drain.
    let interruption = loop {
        if let Some(status) = status
            && ((!stdout_open && !stderr_open) || exit_grace.is_elapsed())
        {
            let mut value = json!({
                "exit_code": status.code(),
                "stdout": captured_stdout.text(),
                "stderr": captured_stderr.text(),
            });
            if stdout_open || stderr_open {
                value["note"] = json!(
                    "Shell exited; background processes may still be running. \
                     Redirect their output to a file (cmd > out.log 2>&1 &)."
                );
            }
            return Ok(Outcome::Ok {
                value,
                images: vec![],
                outgoing: None,
            });
        }
        tokio::select! {
            biased;
            _ = cancel.cancelled() => break failure(
                code::CANCELLED,
                "command was cancelled and killed; it may have partially run",
            ),
            _ = &mut deadline => break failure(
                code::TIMEOUT,
                format!("command timed out after {timeout_ms} ms and was killed; it may have partially run"),
            ),
            result = child.wait(), if status.is_none() => match result {
                Ok(exit) => {
                    status = Some(exit);
                    exit_grace.as_mut().reset(tokio::time::Instant::now() + SHELL_EXIT_GRACE);
                }
                Err(e) => break failure(code::TOOL_FAILED, e.to_string()),
            },
            _ = &mut exit_grace, if status.is_some() => {},
            read = stdout.read(&mut stdout_buffer), if stdout_open => match read {
                Ok(0) => stdout_open = false,
                Ok(n) => captured_stdout.push(&stdout_buffer[..n]),
                Err(e) => break failure(code::TOOL_FAILED, e.to_string()),
            },
            read = stderr.read(&mut stderr_buffer), if stderr_open => match read {
                Ok(0) => stderr_open = false,
                Ok(n) => captured_stderr.push(&stderr_buffer[..n]),
                Err(e) => break failure(code::TOOL_FAILED, e.to_string()),
            },
        }
    };
    // P0 owns the shell process, not detached descendants. Close pipes after reaping it.
    if let Err(error) = child.kill().await {
        tracing::debug!(%error, "shell kill raced with exit");
    }
    if let Err(error) = child.wait().await {
        return Ok(Outcome::Unknown {
            failure: failure(code::TOOL_FAILED, format!("cannot reap shell: {error}")),
        });
    }
    Ok(Outcome::Unknown {
        failure: interruption,
    })
}

#[derive(Default)]
struct CapturedOutput {
    bytes: Vec<u8>,
    truncated: bool,
}

impl CapturedOutput {
    fn push(&mut self, bytes: &[u8]) {
        let remaining = SHELL_OUTPUT_BYTES.saturating_sub(self.bytes.len());
        self.bytes
            .extend_from_slice(&bytes[..bytes.len().min(remaining)]);
        self.truncated |= bytes.len() > remaining;
    }

    fn text(&self) -> String {
        let mut text = String::from_utf8_lossy(&self.bytes).into_owned();
        if self.truncated {
            text.push_str("\n[truncated]");
        }
        text
    }
}
