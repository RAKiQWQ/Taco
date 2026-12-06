//! OpenSSH client for offloading builds and commands to any external Linux VM.
//!
//! Uses `ssh -o BatchMode=yes` so an unauthenticated connection fails immediately instead of
//! waiting on a terminal prompt. Tests may point `TACO_SSH_BIN` at a local mock script.
use super::{OffloadError, RemoteCommand, RemoteOutput, SshSettings};
use std::{process::Stdio, time::Duration};
use tokio::{io::AsyncWriteExt, process::Command};
use tokio_util::sync::CancellationToken;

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
            .map(std::ffi::OsString::from)
            .or_else(|| std::env::var_os("TACO_SSH_BIN"))
            .unwrap_or_else(|| "ssh".into());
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
                encode_base64(bytes)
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
        // OpenSSH returns 255 for its own connection/authentication errors before running remote sh.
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
    if let Some(bytes) = stdin_bytes
        && let Some(mut stdin) = child.stdin.take()
    {
        stdin
            .write_all(&bytes)
            .await
            .map_err(|e| OffloadError::Transport(format!("write ssh stdin: {e}")))?;
        drop(stdin);
    }
    let sleep = tokio::time::sleep(timeout);
    tokio::pin!(sleep);
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(OffloadError::Cancelled),
        _ = &mut sleep => Err(OffloadError::Timeout(timeout)),
        res = child.wait_with_output() => {
            let out = res.map_err(|e| OffloadError::Transport(format!("wait ssh: {e}")))?;
            Ok(RemoteOutput {
                exit_code: out.status.code(),
                stdout: out.stdout,
                stderr: out.stderr,
            })
        }
    }
}

/// Single-quote a POSIX shell argument safely.
fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// Standard RFC 4648 Base64 encoding wrapped at 76 columns for universal `base64 -d` compatibility.
fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((input.len().div_ceil(3) * 4) + (input.len() / 57));
    let mut col = 0usize;
    let mut push = |ch: char| {
        if col == 76 {
            out.push('\n');
            col = 0;
        }
        out.push(ch);
        col += 1;
    };
    for chunk in input.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);
        push(TABLE[usize::from(b0 >> 2)] as char);
        push(TABLE[usize::from(((b0 & 0x03) << 4) | (b1 >> 4))] as char);
        push(if chunk.len() > 1 {
            TABLE[usize::from(((b1 & 0x0f) << 2) | (b2 >> 6))] as char
        } else {
            '='
        });
        push(if chunk.len() > 2 {
            TABLE[usize::from(b2 & 0x3f)] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{encode_base64, shell_quote};

    #[test]
    fn base64_matches_rfc4648_vectors() {
        assert_eq!(encode_base64(b""), "");
        assert_eq!(encode_base64(b"f"), "Zg==");
        assert_eq!(encode_base64(b"fo"), "Zm8=");
        assert_eq!(encode_base64(b"foo"), "Zm9v");
        assert_eq!(encode_base64(b"taco"), "dGFjbw==");
    }

    #[test]
    fn single_quotes_escape_embedded_apostrophes() {
        assert_eq!(shell_quote("/var/tmp/a'b"), "'/var/tmp/a'\\''b'");
    }
}
