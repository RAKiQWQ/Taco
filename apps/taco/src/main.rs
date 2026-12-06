mod bridge;
mod chat;
mod client;
mod compose_root;
mod daemon;
mod lifecycle;
mod paths;
mod protocol;
mod send;
mod status;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use paths::Paths;
use protocol::{Command, Output};
use std::path::PathBuf;
use taco_core::{AttemptId, EventId, MemoryId, Reason, RegistrationId, ScheduleId};

#[derive(Parser)]
#[command(
    name = "taco",
    version = env!("TACO_VERSION"),
    about = "A personal agent with a durable execution log"
)]
struct Cli {
    #[command(subcommand)]
    command: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Build and register changed source and configuration intent in Taco's store.
    Apply {
        #[arg(long)]
        json: bool,
        #[arg(long)]
        reason: Option<Reason>,
    },
    /// Read registration history or compare a registration number with the files in the home.
    History {
        #[arg(long)]
        json: bool,
        #[arg(long)]
        from: Option<taco_host::development::HistoryPoint>,
        #[arg(long)]
        to: Option<taco_host::development::HistoryPoint>,
        #[arg(long)]
        before: Option<u64>,
    },
    /// Restore the files in the home; review them, then apply to register the change.
    Rewind {
        #[arg(long)]
        json: bool,
        registration: u64,
        paths: Vec<taco_core::IntentPath>,
    },
    /// Restore the still-effective parts of a registration without builds or model calls.
    Rollback,
    Plugin {
        #[command(subcommand)]
        command: PluginAction,
    },
    /// Initialize the home directories and bundled SDK without replacing existing intent.
    Init,
    /// Pack Taco's home and SQLite databases into a portable `.zst` migration bundle.
    Export {
        archive: PathBuf,
    },
    /// Restore a portable `.zst` migration bundle into Taco's home.
    Import {
        archive: PathBuf,
    },
    Serve,
    /// Connect a local T3 Code `/mcp` endpoint outbound to a remote Taco `[subagents.hub]`.
    Bridge {
        #[arg(long)]
        hub: String,
        #[arg(long)]
        peer: String,
        #[arg(long, default_value = "TACO_BRIDGE_TOKEN")]
        bridge_token_env: String,
        #[arg(long, default_value = "http://127.0.0.1:3773")]
        target: String,
        #[arg(long)]
        target_token_env: Option<String>,
    },
    Chat {
        #[arg(long, default_value = "main")]
        session: String,
    },
    Send {
        #[arg(long, default_value = "main")]
        session: String,
        #[arg(long)]
        wait: bool,
        /// Attach a file; repeat for multiple files. PNG, JPEG and WebP files within the image
        /// limit are kept as images.
        #[arg(long = "file")]
        files: Vec<PathBuf>,
        #[arg(required_unless_present = "files")]
        text: Option<String>,
    },
    Schedules {
        #[arg(long)]
        cancel: Option<ScheduleId>,
    },
    Memory {
        #[arg(long)]
        forget: Option<MemoryId>,
    },
    Status {
        #[arg(long)]
        json: bool,
    },
    Sessions {
        /// List archived Sessions instead of active ones.
        #[arg(long)]
        archived: bool,
    },
    Log {
        #[arg(long, default_value = "main", help = "Session name or ID")]
        session: String,
    },
    Inspect {
        #[arg(long, default_value = "main", help = "Session name or ID")]
        session: String,
        #[arg(long)]
        attempt: Option<AttemptId>,
    },
    /// Set a Session's working directory, effective from its next Round.
    WorkingDir {
        session: String,
        path: PathBuf,
    },
    Profile {
        session: String,
        profile: taco_core::ProfileName,
    },
    SafeMode {
        state: Switch,
    },
    Cancel {
        #[arg(long, default_value = "main")]
        session: String,
    },
    /// Halt a Session and its descendants, waiting until their work has stopped.
    Halt {
        #[arg(long, default_value = "main")]
        session: String,
    },
    /// Archive a Session and its descendants so they accept no more input.
    Archive {
        session: String,
    },
    /// Take a conversation back to a Log position; changes made after it outside the conversation stay.
    Backtrack {
        #[arg(long, default_value = "main")]
        session: String,
        /// The position as `<epoch>:<seq>`, from an entry's `pos` in `taco log`.
        #[arg(value_parser = position)]
        to: taco_core::LogPos,
    },
}

#[derive(Subcommand)]
enum PluginAction {
    /// Create a plugin directory for the next apply: a tool template, or a factory plugin's source.
    Scaffold { name: taco_core::PluginName },
    /// Rename registered source while preserving identity and unregistered edits.
    Rename {
        #[arg(long)]
        json: bool,
        name: taco_core::PluginName,
        to: taco_core::PluginName,
        #[arg(long)]
        reason: Option<Reason>,
    },
}

#[derive(Clone, ValueEnum)]
enum Switch {
    On,
    Off,
}

// glibc keeps freed memory in per-thread arenas, so a long-running daemon's footprint only grows.
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// How often the daemon lets mimalloc return freed memory.
const RETURN_FREED_MEMORY: std::time::Duration = std::time::Duration::from_secs(2);

/// Start a thread that returns freed memory to the system for the life of the process.
///
/// mimalloc returns memory only when the program next calls into it, so a daemon that goes quiet
/// would keep it. Returning it at every free instead flushes the TLB for pages about to be reused.
fn return_freed_memory() -> std::io::Result<()> {
    let force_release = linux_total_memory_mib().is_some_and(|mib| mib <= 1024);
    std::thread::Builder::new()
        .name("taco-allocator".into())
        .stack_size(256 * 1024)
        .spawn(move || {
            loop {
                std::thread::sleep(RETURN_FREED_MEMORY);
                mimalloc::collect(force_release);
            }
        })
        .map(drop)
}

fn main() -> Result<()> {
    build_runtime()?.block_on(run_cli())
}

/// Bound Tokio worker and blocking pools for 256M-1G hosts instead of keeping 512 8MiB stacks.
fn build_runtime() -> std::io::Result<tokio::runtime::Runtime> {
    let mem_mib = linux_total_memory_mib();
    let ultra_low = mem_mib.is_some_and(|mib| mib <= 512)
        || std::env::var_os("TACO_LOW_MEMORY")
            .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
    let low_mem = ultra_low || mem_mib.is_some_and(|mib| mib <= 2048);
    let default_workers = if ultra_low {
        1
    } else {
        std::thread::available_parallelism()
            .map(|cores| cores.get().clamp(1, if low_mem { 2 } else { 4 }))
            .unwrap_or(2)
    };
    let workers = std::env::var("TACO_TOKIO_WORKERS")
        .ok()
        .and_then(|raw| raw.parse::<usize>().ok())
        .filter(|count| *count >= 1)
        .unwrap_or(default_workers);
    let mut builder = tokio::runtime::Builder::new_multi_thread();
    builder
        .worker_threads(workers)
        .max_blocking_threads(if ultra_low {
            6
        } else if low_mem {
            16
        } else {
            64
        })
        .enable_all();
    if low_mem {
        builder.thread_stack_size(512 * 1024);
    }
    builder.build()
}

fn linux_total_memory_mib() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    let kib = text
        .lines()
        .find_map(|line| line.strip_prefix("MemTotal:"))?
        .split_whitespace()
        .next()?
        .parse::<u64>()
        .ok()?;
    Some(kib / 1024)
}

#[expect(clippy::too_many_lines, reason = "one dispatch arm per CLI command")]
#[expect(
    clippy::print_stdout,
    reason = "printing the result is this command's interface"
)]
async fn run_cli() -> Result<()> {
    let paths = Paths::from_env()?;
    let cli = Cli::parse();
    let command = match cli.command {
        Action::Apply { reason, json } => Command::Apply {
            reason,
            output: Output::for_json(json),
        },
        Action::History {
            from,
            to,
            before,
            json,
        } => Command::History {
            output: Output::for_json(json),
            query: taco_host::development::HistoryQuery::new(from, to, before.map(RegistrationId))
                .map_err(|error| anyhow::anyhow!(error))?,
        },
        Action::Rewind {
            registration,
            paths,
            json,
        } => Command::Rewind {
            output: Output::for_json(json),
            arguments: taco_host::development::RewindArguments {
                registration: RegistrationId(registration),
                paths: (!paths.is_empty()).then_some(paths),
            },
        },
        Action::Rollback => Command::Rollback {},
        Action::Plugin { command } => match command {
            PluginAction::Scaffold { name } => Command::PluginScaffold { name },
            PluginAction::Rename {
                name,
                to,
                reason,
                json,
            } => Command::PluginRename {
                name,
                to,
                reason,
                output: Output::for_json(json),
            },
        },
        Action::Init => return lifecycle::init(&paths).await,
        Action::Export { archive } => return lifecycle::export_home(&paths, &archive),
        Action::Import { archive } => return lifecycle::import_home(&paths, &archive).await,
        Action::Bridge {
            hub,
            peer,
            bridge_token_env,
            target,
            target_token_env,
        } => {
            return bridge::run(hub, peer, bridge_token_env, target, target_token_env).await;
        }
        Action::Serve => {
            tracing_subscriber::fmt()
                .with_env_filter(
                    tracing_subscriber::EnvFilter::try_from_env("TACO_LOG")
                        .unwrap_or_else(|_| "info".into()),
                )
                .with_writer(std::io::stderr)
                .init();
            return_freed_memory().context("start the allocator thread")?;
            return daemon::serve(paths).await;
        }
        Action::Chat { session } => return chat::chat(&paths, session).await,
        Action::Send {
            session,
            text,
            files,
            wait: true,
        } => {
            println!(
                "{:#}",
                send::wait(&paths, session, text.unwrap_or_default(), absolute(files)?).await?
            );
            return Ok(());
        }
        Action::Send {
            session,
            text,
            files,
            wait: false,
        } => Command::Send {
            session,
            text: text.unwrap_or_default(),
            files: absolute(files)?,
            event_id: EventId::new(),
        },
        Action::Schedules { cancel } => match cancel {
            Some(schedule_id) => Command::CancelSchedule { schedule_id },
            None => Command::Schedules {},
        },
        Action::Memory { forget } => match forget {
            Some(memory_id) => Command::ForgetMemory { memory_id },
            None => Command::Memories {},
        },
        Action::WorkingDir { session, path } => Command::SetWorkingDir {
            session,
            path: std::path::absolute(path)?,
        },
        Action::Profile { session, profile } => Command::SetProfile { session, profile },
        Action::Status { json } => Command::Status {
            output: Output::for_json(json),
        },
        Action::Sessions { archived } => Command::Sessions { archived },
        Action::Log { session } => Command::Log {
            session,
            after: None,
        },
        Action::Inspect { session, attempt } => Command::Inspect {
            session,
            attempt_id: attempt,
        },
        Action::SafeMode { state } => Command::SafeMode {
            enabled: matches!(state, Switch::On),
        },
        Action::Cancel { session } => Command::Cancel { session },
        Action::Halt { session } => Command::Halt { session },
        Action::Archive { session } => Command::Archive { session },
        Action::Backtrack { session, to } => Command::Backtrack {
            session,
            to,
            event_id: EventId::new(),
        },
    };
    let output = command.output();
    let data = client::Client::connect(&paths.socket())
        .await?
        .request(command)
        .await?;
    match output {
        Output::Json => println!("{data:#}"),
        Output::Document => {
            let document: String = serde_json::from_value(data)?;
            println!("{document}");
        }
    }
    Ok(())
}

/// The daemon reads these paths from its own working directory.
fn absolute(paths: Vec<PathBuf>) -> Result<Vec<PathBuf>> {
    Ok(paths
        .iter()
        .map(std::path::absolute)
        .collect::<Result<_, _>>()?)
}

impl Output {
    pub(crate) fn for_json(json: bool) -> Self {
        if json { Self::Json } else { Self::Document }
    }
}

impl Command {
    pub(crate) fn output(&self) -> Output {
        match self {
            Self::Status { output }
            | Self::Apply { output, .. }
            | Self::History { output, .. }
            | Self::Rewind { output, .. }
            | Self::PluginRename { output, .. } => *output,
            Self::Send { .. }
            | Self::Subscribe { .. }
            | Self::Cancel { .. }
            | Self::Halt { .. }
            | Self::Archive { .. }
            | Self::Backtrack { .. }
            | Self::Schedules { .. }
            | Self::CancelSchedule { .. }
            | Self::Memories { .. }
            | Self::ForgetMemory { .. }
            | Self::Sessions { .. }
            | Self::Log { .. }
            | Self::Rollback { .. }
            | Self::PluginScaffold { .. }
            | Self::Inspect { .. }
            | Self::SetProfile { .. }
            | Self::SetWorkingDir { .. }
            | Self::SafeMode { .. } => Output::Json,
        }
    }
}

/// A Log position written `<epoch>:<seq>`.
fn position(text: &str) -> Result<taco_core::LogPos, String> {
    let (epoch, seq) = text
        .split_once(':')
        .ok_or_else(|| format!("{text}: expected <epoch>:<seq>"))?;
    let number = |part: &str| {
        part.parse::<u64>()
            .map_err(|error| format!("{text}: {part}: {error}"))
    };
    Ok(taco_core::LogPos {
        epoch: taco_core::Epoch(number(epoch)?),
        seq: taco_core::Seq(number(seq)?),
    })
}
