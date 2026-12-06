//! Configuration parser and quiet-hours window for `[proactive]`.
use chrono::Timelike;
use serde::Deserialize;
use serde_json::Value;
use taco_core::{DateTime, SessionName, Tz, Utc};
use taco_kernel::{ConfigTable, KernelSettings, SettingsError, TableOwner};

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
