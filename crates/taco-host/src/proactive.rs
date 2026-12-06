//! Idle-gated autonomous background pulse and self-curation supervisor (`[proactive]`).
//!
//! Seeds timestamps at startup so boot never triggers an immediate model call, respects civil
//! quiet hours in the owner's timezone, and delivers `EventBody::Pulse` only when the target
//! Session is idle past `min_idle_minutes`.
use crate::notepad::Notepad;
use chrono::Timelike;
use serde::Deserialize;
use serde_json::Value;
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use taco_core::{
    DateTime, EntryBody, Event, EventBody, EventId, EventSource, PulseKind, RegistrationId,
    SessionId, SessionName, Tz, Utc,
};
use taco_kernel::{
    Accepted, Clock, ConfigTable, Kernel, KernelError, KernelSettings, SettingsError, TableOwner,
    View,
};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

const SUPERVISOR_TICK: Duration = Duration::from_secs(30);
const MIN_PULSE_INTERVAL_MINUTES: u32 = 5;

/// Civil time window (`HH:MM-HH:MM`) during which background pulses stay silent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuietHours {
    /// Start minute from midnight (`0..1440`).
    pub start_minute: u16,
    /// End minute from midnight (`0..1440`).
    pub end_minute: u16,
}

impl QuietHours {
    /// Parse a civil window such as `"23:00-08:00"` or `"01:30-06:00"`.
    pub fn parse(raw: &str) -> Result<Self, String> {
        let (start, end) = raw
            .trim()
            .split_once('-')
            .ok_or_else(|| format!("expected HH:MM-HH:MM, got `{raw}`"))?;
        let start_minute = parse_hhmm(start)?;
        let end_minute = parse_hhmm(end)?;
        if start_minute == end_minute {
            return Err("quiet_hours start and end must differ".into());
        }
        Ok(Self {
            start_minute,
            end_minute,
        })
    }

    /// Whether `instant` in `timezone` falls inside this quiet window.
    pub fn contains(self, instant: DateTime<Utc>, timezone: Tz) -> bool {
        let local = instant.with_timezone(&timezone);
        let minute = u16::try_from(local.hour() * 60 + local.minute()).unwrap_or(0);
        if self.start_minute < self.end_minute {
            minute >= self.start_minute && minute < self.end_minute
        } else {
            minute >= self.start_minute || minute < self.end_minute
        }
    }
}

fn parse_hhmm(part: &str) -> Result<u16, String> {
    let (h, m) = part
        .trim()
        .split_once(':')
        .ok_or_else(|| format!("invalid time `{part}`: expected HH:MM"))?;
    let hour: u16 = h.parse().map_err(|_| format!("invalid hour in `{part}`"))?;
    let minute: u16 = m
        .parse()
        .map_err(|_| format!("invalid minute in `{part}`"))?;
    if hour > 23 || minute > 59 {
        return Err(format!("time `{part}` out of 00:00..23:59 range"));
    }
    Ok(hour * 60 + minute)
}

/// Validated `[proactive]` settings parsed from `config.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProactiveSettings {
    /// Whether autonomous background pulses are active.
    pub enabled: bool,
    /// Unarchived Session name that receives background pulses (`main` by default).
    pub session: String,
    /// Minutes between `PulseKind::Check` evaluations (`0` disables check pulses).
    pub pulse_interval_minutes: u32,
    /// Minimum idle duration before a pulse may wake the target Session.
    pub min_idle_minutes: u32,
    /// Hours between `PulseKind::Curate` self-maintenance cycles (`0` disables curation).
    pub curate_interval_hours: u32,
    /// Optional quiet window in the owner's timezone.
    pub quiet_hours: Option<QuietHours>,
}

impl Default for ProactiveSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            session: "main".into(),
            pulse_interval_minutes: 30,
            min_idle_minutes: 10,
            curate_interval_hours: 12,
            quiet_hours: None,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawProactive {
    #[serde(default = "enabled_by_default")]
    enabled: bool,
    #[serde(default = "default_session")]
    session: String,
    #[serde(default = "default_pulse_interval")]
    pulse_interval_minutes: u32,
    #[serde(default = "default_min_idle")]
    min_idle_minutes: u32,
    #[serde(default = "default_curate_hours")]
    curate_interval_hours: u32,
    quiet_hours: Option<String>,
}

fn enabled_by_default() -> bool {
    true
}
fn default_session() -> String {
    "main".into()
}
fn default_pulse_interval() -> u32 {
    30
}
fn default_min_idle() -> u32 {
    10
}
fn default_curate_hours() -> u32 {
    12
}

impl ProactiveSettings {
    /// Parse and validate `[proactive]` from a configuration document; disabled when absent.
    pub fn from_document(document: &Value) -> Result<Self, SettingsError> {
        let Some(value) = document.get("proactive").filter(|v| !v.is_null()) else {
            return Ok(Self::default());
        };
        let raw: RawProactive = serde_json::from_value(value.clone())
            .map_err(|e| SettingsError::new("proactive", e))?;
        let session: SessionName = raw
            .session
            .parse()
            .map_err(|e| SettingsError::new("proactive", format!("session: {e}")))?;
        if raw.pulse_interval_minutes != 0
            && raw.pulse_interval_minutes < MIN_PULSE_INTERVAL_MINUTES
        {
            return Err(SettingsError::new(
                "proactive",
                format!(
                    "pulse_interval_minutes must be 0 or at least {MIN_PULSE_INTERVAL_MINUTES}"
                ),
            ));
        }
        if raw.min_idle_minutes == 0 {
            return Err(SettingsError::new(
                "proactive",
                "min_idle_minutes must be at least 1",
            ));
        }
        let quiet_hours = raw
            .quiet_hours
            .as_deref()
            .map(QuietHours::parse)
            .transpose()
            .map_err(|e| SettingsError::new("proactive", e))?;
        Ok(Self {
            enabled: raw.enabled,
            session: session.to_string(),
            pulse_interval_minutes: raw.pulse_interval_minutes,
            min_idle_minutes: raw.min_idle_minutes,
            curate_interval_hours: raw.curate_interval_hours,
            quiet_hours,
        })
    }
}

/// Configuration table owner that validates `[proactive]` during registration admission.
pub const TABLE_OWNER: TableOwner = TableOwner {
    tables: &[ConfigTable::Single("proactive")],
    declare: |document, _kernel: &KernelSettings| {
        ProactiveSettings::from_document(document)?;
        Ok(Vec::new())
    },
};

/// Failure reported when stopping or ticking the proactive supervisor.
#[derive(Debug, thiserror::Error)]
pub enum ProactiveError {
    /// Kernel query or Inbox acceptance failed.
    #[error(transparent)]
    Kernel(#[from] KernelError),
    /// Notepad query failed.
    #[error(transparent)]
    Notepad(#[from] crate::notepad::NotepadError),
    /// Invalid `[proactive]` table in active configuration.
    #[error(transparent)]
    Settings(#[from] SettingsError),
    /// Background task panicked before shutdown completed.
    #[error("proactive supervisor task did not join: {0}")]
    Unjoined(tokio::task::JoinError),
}

struct State {
    seeded: bool,
    last_check_at: DateTime<Utc>,
    last_curate_at: DateTime<Utc>,
    cached: Option<(
        RegistrationId,
        Result<Arc<ProactiveSettings>, SettingsError>,
    )>,
}

/// Background actor that evaluates `[proactive]` idle pulses until daemon shutdown.
pub struct PulseSupervisor {
    inner: Arc<Inner>,
    stop: CancellationToken,
    task: Mutex<Option<JoinHandle<()>>>,
}

struct Inner {
    kernel: Arc<Kernel>,
    notepad: Arc<Notepad>,
    clock: Arc<dyn Clock>,
    state: Mutex<State>,
}

impl PulseSupervisor {
    /// Spawn the background pulse loop; seeds initial timestamps so boot never fires immediately.
    pub fn start(kernel: Arc<Kernel>, notepad: Arc<Notepad>, clock: Arc<dyn Clock>) -> Self {
        let now = clock.now();
        let inner = Arc::new(Inner {
            kernel,
            notepad,
            clock,
            state: Mutex::new(State {
                seeded: true,
                last_check_at: now,
                last_curate_at: now,
                cached: None,
            }),
        });
        let stop = CancellationToken::new();
        let task = tokio::spawn(run_loop(inner.clone(), stop.clone()));
        Self {
            inner,
            stop,
            task: Mutex::new(Some(task)),
        }
    }

    /// Evaluate one supervisor cycle immediately (used by the background loop and tests).
    pub async fn tick_once(&self) -> Result<Option<PulseKind>, ProactiveError> {
        self.inner.evaluate().await
    }

    /// Cancel the background loop and wait for it to finish cleanly.
    pub async fn shutdown(&self) -> Result<(), ProactiveError> {
        self.stop.cancel();
        let handle = self
            .task
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(handle) = handle {
            handle.await.map_err(ProactiveError::Unjoined)?;
        }
        Ok(())
    }
}

impl Drop for PulseSupervisor {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

async fn run_loop(inner: Arc<Inner>, stop: CancellationToken) {
    let mut tick = tokio::time::interval(SUPERVISOR_TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // Consume the immediate first tick so evaluation waits for SUPERVISOR_TICK.
    tick.tick().await;
    loop {
        tokio::select! {
            biased;
            _ = stop.cancelled() => return,
            _ = tick.tick() => {
                if let Err(error) = inner.evaluate().await {
                    tracing::warn!(%error, "proactive pulse check failed");
                }
            }
        }
    }
}

impl Inner {
    fn settings(&self, view: &View) -> Result<Arc<ProactiveSettings>, SettingsError> {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((id, cached)) = &guard.cached
            && *id == view.config.registration
        {
            return cached.clone();
        }
        let parsed = ProactiveSettings::from_document(&view.config.document).map(Arc::new);
        guard.cached = Some((view.config.registration, parsed.clone()));
        parsed
    }

    async fn evaluate(&self) -> Result<Option<PulseKind>, ProactiveError> {
        let view = self.kernel.registry().view();
        let settings = self.settings(&view)?;
        let now = self.clock.now();
        if !settings.enabled {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.seeded = false;
            return Ok(None);
        }
        {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if !guard.seeded {
                guard.seeded = true;
                guard.last_check_at = now;
                guard.last_curate_at = now;
                return Ok(None);
            }
        }
        if let Some(quiet) = settings.quiet_hours
            && quiet.contains(now, view.config.kernel.timezone)
        {
            return Ok(None);
        }
        let Some((session_id, last_activity, has_non_curate_since)) =
            self.inspect_idle_session(&settings, now).await?
        else {
            return Ok(None);
        };
        let min_idle = chrono::Duration::minutes(i64::from(settings.min_idle_minutes));
        if now - last_activity < min_idle {
            return Ok(None);
        }
        let (last_check, last_curate) = {
            let guard = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            (guard.last_check_at, guard.last_curate_at)
        };
        if settings.curate_interval_hours > 0 && has_non_curate_since {
            let interval = chrono::Duration::hours(i64::from(settings.curate_interval_hours));
            if now - last_curate >= interval {
                let slot = now.timestamp() / interval.num_seconds().max(1);
                if self
                    .deliver(session_id, PulseKind::Curate, slot, now)
                    .await?
                {
                    self.state
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .last_curate_at = now;
                    return Ok(Some(PulseKind::Curate));
                }
            }
        }
        if settings.pulse_interval_minutes > 0 {
            let interval = chrono::Duration::minutes(i64::from(settings.pulse_interval_minutes));
            if now - last_check >= interval {
                let slot = now.timestamp() / interval.num_seconds().max(1);
                if self
                    .deliver(session_id, PulseKind::Check, slot, now)
                    .await?
                {
                    self.state
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .last_check_at = now;
                    return Ok(Some(PulseKind::Check));
                }
            }
        }
        Ok(None)
    }

    async fn inspect_idle_session(
        &self,
        settings: &ProactiveSettings,
        now: DateTime<Utc>,
    ) -> Result<Option<(SessionId, DateTime<Utc>, bool)>, ProactiveError> {
        let status = self.kernel.status().await?;
        let Some(target) = status.sessions.into_iter().find(|s| {
            s.session.archived_at.is_none() && s.session.name.as_str() == settings.session
        }) else {
            return Ok(None);
        };
        if target.running || target.stopped.is_some() {
            return Ok(None);
        }
        let entries = self.kernel.log(target.session.id, None).await?;
        let last_activity = entries
            .last()
            .map_or(target.session.created_at, |entry| entry.at);
        let last_curate = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .last_curate_at;
        let has_non_curate_since = entries.iter().rev().any(|entry| {
            entry.at > last_curate
                && !matches!(
                    &entry.body,
                    EntryBody::EventConsumed {
                        event: Event {
                            body: EventBody::Pulse {
                                cycle: PulseKind::Curate,
                                ..
                            },
                            ..
                        }
                    }
                )
        });
        let _ = now;
        Ok(Some((
            target.session.id,
            last_activity,
            has_non_curate_since,
        )))
    }

    async fn deliver(
        &self,
        session: SessionId,
        kind: PulseKind,
        slot: i64,
        now: DateTime<Utc>,
    ) -> Result<bool, ProactiveError> {
        let digest = self.notepad.pulse_digest().await?;
        let text = render_pulse_text(kind, digest.as_deref());
        let event = Event {
            id: EventId::pulse(session, kind, slot, now),
            session,
            source: EventSource::Scheduler,
            body: EventBody::Pulse { cycle: kind, text },
            received_at: now,
        };
        let accepted = self
            .kernel
            .accept(std::slice::from_ref(&event), None)
            .await?;
        Ok(matches!(accepted[0], Accepted::New | Accepted::Duplicate))
    }
}

fn render_pulse_text(kind: PulseKind, digest: Option<&str>) -> String {
    let mut text = match kind {
        PulseKind::Check => String::from(
            "Autonomous idle check pulse:\n\
             1. Review any active watch items, pending follow-ups, or cursors in `notepad`.\n\
             2. Run lightweight checks only when an item is due; update `notepad` watermarks.\n\
             3. Reply to the owner ONLY if something requires their decision or attention; \
                otherwise finish with `reply_skip`.",
        ),
        PulseKind::Curate => String::from(
            "Autonomous idle curation pulse:\n\
             1. Review recent work in this conversation for durable owner facts (`memory_save` / \
                `memory_update`) or reusable multi-step procedures (`skill_manage`).\n\
             2. Prune completed or obsolete keys from `notepad`.\n\
             3. Finish silently with `reply_skip` unless an urgent issue requires the owner.",
        ),
        PulseKind::Subagent => String::from("Asynchronous remote subagent report."),
    };
    if let Some(digest) = digest {
        text.push_str("\n\n");
        text.push_str(digest);
    } else {
        text.push_str("\n\nNo `pulse` notepad entries are currently recorded.");
    }
    text
}
