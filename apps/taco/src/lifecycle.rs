mod archive;

pub(crate) use archive::{export_home, import_home};

use crate::{compose_root, paths::Paths};
use anyhow::{Context, Result, ensure};
use std::{fs, os::unix::fs::PermissionsExt, path::Path};
use tokio::io::AsyncWriteExt;

const EXAMPLE_TIMEZONE: &str = "timezone = \"America/New_York\"";

/// Whether `TACO_BASE_URL` and `TACO_MODEL` are present to initialize an empty home on first boot.
pub(crate) fn has_env_bootstrap() -> bool {
    let has = |key: &str| {
        std::env::var(key)
            .ok()
            .is_some_and(|val| !val.trim().is_empty())
    };
    has("TACO_BASE_URL") && has("TACO_MODEL")
}

#[expect(
    clippy::print_stdout,
    reason = "printing the result is this command's interface"
)]
pub(crate) async fn init(paths: &Paths) -> Result<()> {
    tokio::fs::create_dir_all(paths.workspace()).await?;
    tokio::fs::create_dir_all(paths.data()).await?;
    tokio::fs::set_permissions(paths.data(), fs::Permissions::from_mode(0o700)).await?;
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
