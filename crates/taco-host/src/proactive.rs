//! Idle-gated autonomous background pulse and self-curation supervisor (`[proactive]`).
//!
//! Seeds timestamps at startup so boot never triggers an immediate model call, respects civil
//! quiet hours in the owner's timezone, checks elapsed intervals in `O(1)` before touching the
//! kernel, and folds the Session Log incrementally (`O(delta)`) via `LogPos` cursors.
mod settings;

pub use settings::{ProactiveSettings, QuietHours, TABLE_OWNER};

use crate::{notepad::Notepad, settings_cache::SettingsCache};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use taco_core::{
    DateTime, Entry, EntryBody, Event, EventBody, EventId, EventSource, LogPos, PulseKind,
    RoundEnd, SessionId, Utc,
};
use taco_kernel::{Accepted, Clock, Kernel, KernelError, SettingsError};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

const SUPERVISOR_TICK: Duration = Duration::from_secs(30);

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

#[derive(Clone)]
struct SessionCursor {
    session_id: SessionId,
    last_pos: Option<LogPos>,
    last_activity: DateTime<Utc>,
    has_uncurated_work: bool,
    unanswered_interactive: bool,
    in_autonomous_pulse: bool,
}

impl SessionCursor {
    fn new(session_id: SessionId, created_at: DateTime<Utc>) -> Self {
        Self {
            session_id,
            last_pos: None,
            last_activity: created_at,
            has_uncurated_work: false,
            unanswered_interactive: false,
            in_autonomous_pulse: false,
        }
    }

    fn advance(&mut self, entries: &[Entry]) {
        for entry in entries {
            self.last_pos = Some(entry.pos);
            self.last_activity = entry.at;
            match &entry.body {
                EntryBody::EventConsumed { event } => match &event.body {
                    EventBody::UserMessage { .. } | EventBody::SessionMessage(..) => {
                        self.unanswered_interactive = true;
                        self.in_autonomous_pulse = false;
                        self.has_uncurated_work = true;
                    }
                    EventBody::Halt(..) | EventBody::Backtrack { .. } => {
                        self.unanswered_interactive = false;
                        self.in_autonomous_pulse = false;
                    }
                    EventBody::Pulse {
                        cycle: PulseKind::Curate,
                        ..
                    } => {
                        self.in_autonomous_pulse = true;
                        self.has_uncurated_work = false;
                    }
                    EventBody::Pulse {
                        cycle: PulseKind::Check,
                        ..
                    } => {
                        self.in_autonomous_pulse = true;
                    }
                    EventBody::Reminder { .. }
                    | EventBody::ChildRunEnded { .. }
                    | EventBody::Pulse {
                        cycle: PulseKind::Subagent,
                        ..
                    } => {
                        self.in_autonomous_pulse = false;
                        self.has_uncurated_work = true;
                    }
                    _ => {}
                },
                EntryBody::ToolCallSettled { outgoing, .. } => {
                    if outgoing.is_some() {
                        self.unanswered_interactive = false;
                    }
                    if !self.in_autonomous_pulse || outgoing.is_some() {
                        self.has_uncurated_work = true;
                    }
                }
                EntryBody::RoundEnded {
                    end: RoundEnd::Replied,
                    ..
                } => {
                    self.unanswered_interactive = false;
                    self.has_uncurated_work = true;
                }
                EntryBody::RunEnded { .. } => {
                    self.in_autonomous_pulse = false;
                }
                _ => {}
            }
        }
    }
}

struct State {
    seeded: bool,
    last_check_at: DateTime<Utc>,
    last_curate_at: DateTime<Utc>,
    cursor: Option<SessionCursor>,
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
    cached: SettingsCache<ProactiveSettings>,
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
            cached: SettingsCache::default(),
            state: Mutex::new(State {
                seeded: true,
                last_check_at: now,
                last_curate_at: now,
                cursor: None,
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
    tick.tick().await;
    loop {
        tokio::select! {
            biased;
            () = stop.cancelled() => return,
            _ = tick.tick() => {
                if let Err(error) = inner.evaluate().await {
                    tracing::warn!(%error, "proactive pulse check failed");
                }
            }
        }
    }
}

impl Inner {
    async fn evaluate(&self) -> Result<Option<PulseKind>, ProactiveError> {
        let view = self.kernel.registry().view();
        let settings = self
            .cached
            .get(&view, |doc, _| ProactiveSettings::from_document(doc))?;
        let now = self.clock.now();
        let (curate_due, check_due) = {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if !settings.enabled {
                guard.seeded = false;
                return Ok(None);
            }
            if !guard.seeded {
                guard.seeded = true;
                guard.last_check_at = now;
                guard.last_curate_at = now;
                return Ok(None);
            }
            let curate_due = settings.curate_interval_hours > 0
                && now - guard.last_curate_at
                    >= chrono::Duration::hours(i64::from(settings.curate_interval_hours));
            let check_due = settings.pulse_interval_minutes > 0
                && now - guard.last_check_at
                    >= chrono::Duration::minutes(i64::from(settings.pulse_interval_minutes));
            (curate_due, check_due)
        };
        if !curate_due && !check_due {
            return Ok(None);
        }
        if let Some(quiet) = settings.quiet_hours
            && quiet.contains(now, view.config.kernel.timezone)
        {
            return Ok(None);
        }
        let Some(cursor) = self.inspect_idle_session(&settings).await? else {
            return Ok(None);
        };
        let min_idle = chrono::Duration::minutes(i64::from(settings.min_idle_minutes));
        if cursor.unanswered_interactive || now - cursor.last_activity < min_idle {
            return Ok(None);
        }
        if curate_due && cursor.has_uncurated_work {
            let slot = now.timestamp() / (i64::from(settings.curate_interval_hours) * 3600).max(1);
            if self
                .deliver(cursor.session_id, PulseKind::Curate, slot, now)
                .await?
            {
                self.state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .last_curate_at = now;
                return Ok(Some(PulseKind::Curate));
            }
        }
        if check_due {
            let slot = now.timestamp() / (i64::from(settings.pulse_interval_minutes) * 60).max(1);
            if self
                .deliver(cursor.session_id, PulseKind::Check, slot, now)
                .await?
            {
                self.state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .last_check_at = now;
                return Ok(Some(PulseKind::Check));
            }
        }
        Ok(None)
    }

    async fn inspect_idle_session(
        &self,
        settings: &ProactiveSettings,
    ) -> Result<Option<SessionCursor>, ProactiveError> {
        let status = self.kernel.status().await?;
        let Some(target) = status.sessions.into_iter().find(|s| {
            s.session.archived_at.is_none() && s.session.name.as_str() == settings.session
        }) else {
            return Ok(None);
        };
        if target.running || target.stopped.is_some() || target.waiting.is_some() {
            return Ok(None);
        }
        let mut cursor = {
            let guard = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard
                .cursor
                .clone()
                .filter(|c| c.session_id == target.session.id)
                .unwrap_or_else(|| SessionCursor::new(target.session.id, target.session.created_at))
        };
        let delta = self.kernel.log(target.session.id, cursor.last_pos).await?;
        cursor.advance(&delta);
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .cursor = Some(cursor.clone());
        Ok(Some(cursor))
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
            id: EventId::pulse(session, kind, slot),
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
    let mut text = if matches!(kind, PulseKind::Curate) {
        String::from(
            "Autonomous idle curation pulse:\n\
             1. Review recent work in this conversation for durable owner facts (`memory_save` / \
                `memory_update`) or reusable multi-step procedures (`skill_manage`).\n\
             2. Prune completed or obsolete keys from `notepad`.\n\
             3. Finish silently with `reply_skip` unless an urgent issue requires the owner.",
        )
    } else {
        String::from(
            "Autonomous idle check pulse:\n\
             1. Review any active watch items, pending follow-ups, or cursors in `notepad`.\n\
             2. Run lightweight checks only when an item is due; update `notepad` watermarks.\n\
             3. Reply to the owner ONLY if something requires their decision or attention; \
                otherwise finish with `reply_skip`.",
        )
    };
    if let Some(digest) = digest {
        text.push_str("\n\n");
        text.push_str(digest);
    } else {
        text.push_str("\n\nNo `pulse` notepad entries are currently recorded.");
    }
    text
}
