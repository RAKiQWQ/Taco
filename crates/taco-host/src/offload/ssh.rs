//! OpenSSH client for offloading builds and commands to any external Linux VM.
//!
//! Uses `ssh -o BatchMode=yes` so an unauthenticated connection fails immediately instead of
//! waiting on a terminal prompt, and kills + reaps child `ssh` processes on timeout or cancel.
use super::{OffloadError, RemoteCommand, RemoteOutput, SshSettings};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::{process::Stdio, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{Child, Command},
};
use tokio_util::sync::CancellationToken;

const MAX_CAPTURED_STREAM_BYTES: usize = 32 * 1024 * 1024;

/// Batch-mode OpenSSH driver targeting one remote Linux host.
pub struct SshClient {
    settings: SshSettings,
    program: Option<std::path::PathBuf>,
}

impl SshClient {
    pub(super) fn new(settings: SshSettings) -> Self {
        Self {
            settings,
            program: None,
        }
    }

    pub(super) fn with_program(settings: SshSettings, program: std::path::PathBuf) -> Self {
        Self {
            settings,
            program: Some(program),
        }
    }

    fn base_command(&self) -> Command {
        let program = self
            .program
            .clone()
            .map_or_else(|| std::ffi::OsString::from("ssh"), std::ffi::OsString::from);
        let mut cmd = Command::new(program);
        cmd.args(["-o", "BatchMode=yes", "-o", "ConnectTimeout=15"]);
        if let Some(port) = self.settings.port {
            cmd.args(["-p", &port.to_string()]);
        }
        if let Some(identity) = &self.settings.identity_file {
            cmd.arg("-i").arg(identity);
        }
        cmd.args(["--", &self.settings.destination]);
        cmd.kill_on_drop(true);
        cmd
    }

    pub(super) async fn write_files(
        &self,
        root: &str,
        files: &[(&str, &[u8])],
        clean_first: bool,
        cancel: &CancellationToken,
    ) -> Result<(), OffloadError> {
        let trimmed_root = root.trim_end_matches('/');
        let mut script = String::from("set -eu\n");
        if clean_first {
            script.push_str(&format!("rm -rf -- {}\n", shell_quote(trimmed_root)));
        }
        script.push_str(&format!("mkdir -p -- {}\n", shell_quote(trimmed_root)));
        for (relative, bytes) in files {
            let full = format!("{trimmed_root}/{}", relative.trim_start_matches('/'));
            if let Some((parent, _)) = full.rsplit_once('/')
                && !parent.is_empty()
            {
                script.push_str(&format!("mkdir -p -- {}\n", shell_quote(parent)));
            }
            script.push_str(&format!(
                "base64 -d > {} <<'__TACO_B64_EOF__'\n{}\n__TACO_B64_EOF__\n",
                shell_quote(&full),
                encode_wrapped_base64(bytes)
            ));
        }
        let mut cmd = self.base_command();
        cmd.arg("sh -eu");
        let output = run_ssh(
            cmd,
            Some(script.into_bytes()),
            Duration::from_secs(120),
            cancel,
        )
        .await?;
        if output.exit_code != Some(0) {
            return Err(OffloadError::Transport(format!(
                "ssh write_files failed ({:?}): {}",
                output.exit_code,
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        Ok(())
    }

    pub(super) async fn read_file(
        &self,
        path: &str,
        cancel: &CancellationToken,
    ) -> Result<Vec<u8>, OffloadError> {
        let remote = format!(
            "if [ ! -f {p} ]; then exit 44; fi; cat -- {p}",
            p = shell_quote(path)
        );
        let mut cmd = self.base_command();
        cmd.arg(remote);
        let output = run_ssh(cmd, None, Duration::from_secs(120), cancel).await?;
        match output.exit_code {
            Some(0) => Ok(output.stdout),
            Some(44) => Err(OffloadError::NotFound(path.to_owned())),
            code => Err(OffloadError::Transport(format!(
                "ssh read_file {path} failed ({code:?}): {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ))),
        }
    }

    pub(super) async fn exec(
        &self,
        command: &RemoteCommand,
        cancel: &CancellationToken,
    ) -> Result<RemoteOutput, OffloadError> {
        let mut script = format!(
            "mkdir -p -- {cwd} && cd -- {cwd}\n",
            cwd = shell_quote(&command.cwd)
        );
        for (key, value) in &command.env {
            if key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') && !key.is_empty() {
                script.push_str(&format!("export {key}={}\n", shell_quote(value)));
            }
        }
        script.push_str(&command.script);
        script.push('\n');
        let mut cmd = self.base_command();
        cmd.arg("sh");
        let output = run_ssh(cmd, Some(script.into_bytes()), command.timeout, cancel).await?;
        if output.exit_code == Some(255) && output.stdout.is_empty() && !output.stderr.is_empty() {
            let err = String::from_utf8_lossy(&output.stderr);
            if err.contains("ssh:")
                || err.contains("Permission denied")
                || err.contains("Connection")
            {
                return Err(OffloadError::Transport(err.trim().to_owned()));
            }
        }
        Ok(output)
    }
}

async fn run_ssh(
    mut cmd: Command,
    stdin_bytes: Option<Vec<u8>>,
    timeout: Duration,
    cancel: &CancellationToken,
) -> Result<RemoteOutput, OffloadError> {
    cmd.stdin(if stdin_bytes.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|e| OffloadError::Transport(format!("spawn ssh: {e}")))?;

    let stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let io_task = async move {
        let write_fut = async move {
            if let (Some(bytes), Some(mut pipe)) = (stdin_bytes, stdin) {
                pipe.write_all(&bytes)
                    .await
                    .map_err(|e| format!("write ssh stdin: {e}"))?;
                drop(pipe);
            }
            Ok::<(), String>(())
        };
        let out_fut = read_capped(stdout);
        let err_fut = read_capped(stderr);
        let (wres, out_bytes, err_bytes) = tokio::join!(write_fut, out_fut, err_fut);
        wres?;
        Ok::<(Vec<u8>, Vec<u8>), String>((out_bytes?, err_bytes?))
    };

    let sleep = tokio::time::sleep(timeout);
    tokio::pin!(sleep);
    tokio::select! {
        biased;
        () = cancel.cancelled() => {
            terminate_and_reap(&mut child).await;
            Err(OffloadError::Cancelled)
        }
        () = &mut sleep => {
            terminate_and_reap(&mut child).await;
            Err(OffloadError::Timeout(timeout))
        }
        res = async {
            let (io_res, status_res) = tokio::join!(io_task, child.wait());
            let (out_bytes, err_bytes) = io_res.map_err(OffloadError::Transport)?;
            let status = status_res.map_err(|e| OffloadError::Transport(format!("wait ssh: {e}")))?;
            Ok(RemoteOutput {
                exit_code: status.code(),
                stdout: out_bytes,
                stderr: err_bytes,
            })
        } => res,
    }
}

async fn terminate_and_reap(child: &mut Child) {
    let _ = child.kill().await;
    let _ = child.wait().await;
}

async fn read_capped(pipe: Option<impl tokio::io::AsyncRead + Unpin>) -> Result<Vec<u8>, String> {
    let Some(pipe) = pipe else {
        return Ok(Vec::new());
    };
    let mut buf = Vec::new();
    pipe.take((MAX_CAPTURED_STREAM_BYTES + 1) as u64)
        .read_to_end(&mut buf)
        .await
        .map_err(|e| format!("read ssh stream: {e}"))?;
    buf.truncate(MAX_CAPTURED_STREAM_BYTES);
    Ok(buf)
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn encode_wrapped_base64(input: &[u8]) -> String {
    let encoded = STANDARD.encode(input);
    let mut wrapped = String::with_capacity(encoded.len() + encoded.len() / 76 + 1);
    for (idx, chunk) in encoded.as_bytes().chunks(76).enumerate() {
        if idx > 0 {
            wrapped.push('\n');
        }
        if let Ok(line) = std::str::from_utf8(chunk) {
            wrapped.push_str(line);
        }
    }
    wrapped
}
