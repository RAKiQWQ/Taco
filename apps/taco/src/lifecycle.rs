use crate::{compose_root, paths::Paths};
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs,
    io::{Read, Write},
    os::unix::fs::PermissionsExt,
    path::{Component, Path},
};
use taco_core::Initiator;
use tokio::io::AsyncWriteExt;
use tokio_util::sync::CancellationToken;

const EXAMPLE_TIMEZONE: &str = "timezone = \"America/New_York\"";
const BUNDLE_MAGIC: &[u8; 9] = b"TACOZST1\n";

#[expect(
    clippy::print_stdout,
    reason = "printing the result is this command's interface"
)]
pub(crate) async fn init(paths: &Paths) -> Result<()> {
    tokio::fs::create_dir_all(paths.workspace()).await?;
    tokio::fs::create_dir_all(paths.data()).await?;
    tokio::fs::create_dir_all(paths.profiles()).await?;
    tokio::fs::create_dir_all(paths.skills()).await?;
    let timezone = detected_timezone();
    let config = match env_bootstrap_config(timezone) {
        Some(generated) => generated,
        None => template_config(timezone)?,
    };
    if create_new(&paths.config(), config.as_bytes()).await?
        && timezone.is_none()
        && std::env::var_os("TACO_TIMEZONE").is_none()
    {
        println!(
            "Could not detect an IANA time zone. Set timezone in {} before starting Taco.",
            paths.config().display()
        );
    }
    compose_root::sdk()?.write(&paths.home).await?;
    taco_host::development::Development::initialize(&paths.home).await?;
    println!(
        "Taco home: {}\nEdit {}, set its API key environment variables, then run `taco serve` and `taco chat`.",
        paths.home.display(),
        paths.config().display()
    );
    Ok(())
}

/// Automatically apply `config.toml` on first boot when `TACO_BASE_URL` and `TACO_MODEL` are set.
pub(crate) async fn maybe_auto_apply(
    application: &compose_root::Application,
    stop: &CancellationToken,
) {
    let from_env =
        std::env::var_os("TACO_BASE_URL").is_some() && std::env::var_os("TACO_MODEL").is_some();
    let explicit = std::env::var("TACO_AUTO_APPLY")
        .ok()
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
    if !from_env && !explicit {
        return;
    }
    let view = application.kernel.registry().view();
    if view.config.registration.0 > 1 {
        return;
    }
    let reason = "auto-apply initial environment configuration".parse().ok();
    match application
        .development
        .apply(
            application.kernel.registry(),
            Initiator::Owner { reason },
            stop,
        )
        .await
    {
        Ok(_) => {
            application.subagents.notify_supervisor();
            tracing::info!("Auto-applied initial configuration from environment");
        }
        Err(error) => {
            tracing::warn!(%error, "Auto-apply skipped; fix config.toml and run `taco apply`");
        }
    }
}

#[expect(
    clippy::print_stdout,
    reason = "printing the result is this command's interface"
)]
pub(crate) fn export_home(paths: &Paths, archive: &Path) -> Result<()> {
    ensure!(
        paths.data().exists(),
        "{} is not initialized; run `taco init` first",
        paths.home.display()
    );
    let mut files = Vec::new();
    for item in ["config.toml", "AGENTS.md"] {
        let p = paths.home.join(item);
        if p.is_file() {
            files.push((item.to_owned(), p));
        }
    }
    for dir in ["profiles", "skills", "plugins", ".data"] {
        let root = paths.home.join(dir);
        if root.is_dir() {
            collect_export_files(&paths.home, &root, &mut files)?;
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));

    let mut raw = Vec::new();
    raw.extend_from_slice(BUNDLE_MAGIC);
    let count = u32::try_from(files.len()).context("too many files in Taco home")?;
    raw.extend_from_slice(&count.to_le_bytes());
    for (rel, full) in &files {
        let bytes = fs::read(full).with_context(|| format!("read {}", full.display()))?;
        let path_bytes = rel.as_bytes();
        let plen = u32::try_from(path_bytes.len())?;
        let blen = u64::try_from(bytes.len())?;
        raw.extend_from_slice(&plen.to_le_bytes());
        raw.extend_from_slice(path_bytes);
        raw.extend_from_slice(&blen.to_le_bytes());
        raw.extend_from_slice(&bytes);
    }
    let compressed = zstd::encode_all(raw.as_slice(), 3).context("compress migration bundle")?;
    if let Some(parent) = archive.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    fs::write(archive, &compressed).with_context(|| format!("write {}", archive.display()))?;
    println!(
        "Exported {} files ({} KiB compressed) from {} to {}",
        files.len(),
        compressed.len() / 1024,
        paths.home.display(),
        archive.display()
    );
    Ok(())
}

#[expect(
    clippy::print_stdout,
    reason = "printing the result is this command's interface"
)]
pub(crate) async fn import_home(paths: &Paths, archive: &Path) -> Result<()> {
    if let Ok(lock) = fs::OpenOptions::new().write(true).open(paths.lock())
        && lock.try_lock().is_err()
    {
        bail!(
            "stop `taco serve` before importing into {}",
            paths.home.display()
        );
    }
    let compressed = fs::read(archive).with_context(|| format!("read {}", archive.display()))?;
    let raw = zstd::decode_all(compressed.as_slice()).context("decompress migration bundle")?;
    let mut cursor = raw.as_slice();
    let mut magic = [0_u8; 9];
    cursor
        .read_exact(&mut magic)
        .context("truncated migration bundle header")?;
    ensure!(&magic == BUNDLE_MAGIC, "not a Taco migration bundle (.zst)");

    let count = read_u32(&mut cursor)?;
    fs::create_dir_all(paths.workspace())?;
    fs::create_dir_all(paths.data())?;
    fs::set_permissions(paths.data(), fs::Permissions::from_mode(0o700))?;
    fs::create_dir_all(paths.profiles())?;
    fs::create_dir_all(paths.skills())?;

    for _ in 0..count {
        let plen = usize::try_from(read_u32(&mut cursor)?)?;
        let mut pbuf = vec![0_u8; plen];
        cursor.read_exact(&mut pbuf)?;
        let rel = String::from_utf8(pbuf).context("non-UTF-8 path in bundle")?;
        validate_rel_path(&rel)?;
        let blen = usize::try_from(read_u64(&mut cursor)?)?;
        let mut data = vec![0_u8; blen];
        cursor.read_exact(&mut data)?;
        let dest = paths.home.join(&rel);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out = fs::File::create(&dest)?;
        out.write_all(&data)?;
        if rel.starts_with(".data/") {
            fs::set_permissions(&dest, fs::Permissions::from_mode(0o600))?;
        }
    }
    compose_root::sdk()?.write(&paths.home).await?;
    println!(
        "Imported {count} files from {} into {}",
        archive.display(),
        paths.home.display()
    );
    Ok(())
}

fn collect_export_files(
    home: &Path,
    dir: &Path,
    out: &mut Vec<(String, std::path::PathBuf)>,
) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let rel = path
            .strip_prefix(home)?
            .to_str()
            .context("non-UTF-8 file path in Taco home")?
            .replace('\\', "/");
        if matches!(
            rel.as_str(),
            ".data/taco.sock" | ".data/taco.lock" | ".data/wasm-cache" | ".data/memory-index"
        ) {
            continue;
        }
        let ft = entry.file_type()?;
        if ft.is_dir() {
            collect_export_files(home, &path, out)?;
        } else if ft.is_file() {
            out.push((rel, path));
        }
    }
    Ok(())
}

fn validate_rel_path(rel: &str) -> Result<()> {
    let p = Path::new(rel);
    ensure!(!p.is_absolute(), "absolute path `{rel}` rejected");
    for comp in p.components() {
        ensure!(
            matches!(comp, Component::Normal(_)),
            "unsafe relative path `{rel}` rejected"
        );
    }
    Ok(())
}

fn read_u32(cursor: &mut &[u8]) -> Result<u32> {
    let mut b = [0_u8; 4];
    cursor.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}

fn read_u64(cursor: &mut &[u8]) -> Result<u64> {
    let mut b = [0_u8; 8];
    cursor.read_exact(&mut b)?;
    Ok(u64::from_le_bytes(b))
}

fn detected_timezone() -> Option<taco_core::Tz> {
    std::env::var("TACO_TIMEZONE")
        .ok()
        .or_else(|| iana_time_zone::get_timezone().ok())
        .and_then(|name| name.trim().parse::<taco_core::Tz>().ok())
}

fn template_config(timezone: Option<taco_core::Tz>) -> Result<String> {
    let template = include_str!("../../../examples/deepseek-gemini.toml");
    ensure!(
        template.matches(EXAMPLE_TIMEZONE).count() == 1,
        "the configuration template must contain `{EXAMPLE_TIMEZONE}` exactly once"
    );
    let line = timezone.map_or_else(
        || format!("# {EXAMPLE_TIMEZONE}  # Set your IANA time zone before starting Taco."),
        |zone| format!("timezone = \"{zone}\""),
    );
    Ok(template.replacen(EXAMPLE_TIMEZONE, &line, 1))
}

fn env_bootstrap_config(timezone: Option<taco_core::Tz>) -> Option<String> {
    let base_url = std::env::var("TACO_BASE_URL")
        .ok()
        .filter(|s| !s.trim().is_empty())?;
    let model = std::env::var("TACO_MODEL")
        .ok()
        .filter(|s| !s.trim().is_empty())?;
    let plugin = std::env::var("TACO_PLUGIN")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "openai-compatible".into());
    let key_env = std::env::var("TACO_API_KEY_ENV")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "TACO_API_KEY".into());
    let tz = timezone.map_or_else(|| "UTC".to_owned(), |z| z.to_string());
    let mut doc = format!(
        "[owner]\n\
         timezone = {tz:?}\n\n\
         [endpoint.chat]\n\
         plugin = {plugin:?}\n\
         base_url = {:?}\n\
         model = {:?}\n\
         api_key_env = {key_env:?}\n\
         window_tokens = 128000\n\
         max_output_tokens = 16384\n\n\
         [profile.default]\n\
         reply = [\"chat\"]\n\
         compaction = [\"chat\"]\n\n\
         [run]\n\
         max_rounds = 24\n\
         max_depth = 2\n",
        base_url.trim(),
        model.trim()
    );
    if std::env::var_os("TACO_BRIDGE_TOKEN").is_some() {
        let listen = std::env::var("TACO_BRIDGE_LISTEN")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "[::]:8080".into());
        let peer = std::env::var("TACO_BRIDGE_PEER")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "workstation".into());
        doc.push_str(&format!(
            "\n[subagents]\n\
             mode = \"proactive\"\n\n\
             [subagents.hub]\n\
             listen = {listen:?}\n\
             token_env = \"TACO_BRIDGE_TOKEN\"\n\n\
             [subagents.peers.{peer}]\n\
             kind = \"t3-bridge\"\n"
        ));
    }
    Some(doc)
}

async fn create_new(path: &Path, bytes: &[u8]) -> Result<bool> {
    match tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .await
    {
        Ok(mut file) => {
            file.write_all(bytes).await?;
            Ok(true)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(e).with_context(|| format!("create {}", path.display())),
    }
}
