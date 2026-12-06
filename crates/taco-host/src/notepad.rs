//! Durable topic-scoped key-value scratchpad for tracking watermarks, cursors and watch items.
//!
//! Unlike owner memories (which store facts about the person), the notepad holds operational
//! state across scheduled reminders and autonomous background pulses, bounded by per-key and
//! per-topic byte quotas.
use crate::{sqlite, tools::failure::failure};
use async_trait::async_trait;
use rusqlite::{Connection, OptionalExtension, params};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};
use taco_core::{
    DateTime, Effect, Failure, NativeCode, Outcome, SchemaError, ToolSpec, Utc, code,
    parse_arguments,
};
use taco_kernel::{CallContext, Clock, Tool};

/// Tool name exposed to Sessions for reading and updating scratchpad state.
pub const NOTEPAD_TOOL: &str = "notepad";

/// Default topic shared with autonomous background pulses when a call omits `topic`.
pub const DEFAULT_TOPIC: &str = "pulse";

/// Maximum UTF-8 byte length of one notepad value (16 KiB).
pub const MAX_VALUE_BYTES: usize = 16 * 1024;

/// Maximum aggregate UTF-8 bytes stored across all keys in a single topic (64 KiB).
pub const MAX_TOPIC_BYTES: usize = 64 * 1024;

const SCHEMA_VERSION: u32 = 1;

/// One stored scratchpad entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NotepadEntry {
    /// Logical namespace, such as `pulse` or a project name.
    pub topic: String,
    /// Entry identifier within `topic`.
    pub key: String,
    /// Stored UTF-8 value.
    pub value: String,
    /// RFC 3339 UTC timestamp when this key was last written.
    pub updated_at: String,
}

/// Compact summary of one scratchpad entry returned by `list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NotepadSummary {
    /// Logical namespace.
    pub topic: String,
    /// Entry identifier within `topic`.
    pub key: String,
    /// Size of `value` in bytes.
    pub bytes: usize,
    /// First 120 characters of `value`, single-line normalized.
    pub preview: String,
    /// RFC 3339 UTC timestamp when this key was last written.
    pub updated_at: String,
}

/// Failure while opening or mutating `notepad.db`.
#[derive(Debug, thiserror::Error)]
pub enum NotepadError {
    /// Topic or key name is empty or exceeds 128 characters.
    #[error("invalid notepad {kind} `{value}`: must be 1-128 printable non-whitespace characters")]
    InvalidIdentifier {
        /// Whether `topic` or `key` failed validation.
        kind: &'static str,
        /// Rejected identifier.
        value: String,
    },
    /// Value or topic byte quota would be exceeded.
    #[error("{0}")]
    QuotaExceeded(String),
    /// SQLite storage error.
    #[error("notepad database: {0}")]
    Sqlite(#[from] rusqlite::Error),
    /// Blocking worker task panicked.
    #[error("notepad worker: {0}")]
    Task(String),
}

/// SQLite-backed operational scratchpad (`<home>/.data/notepad.db`).
pub struct Notepad {
    conn: Arc<Mutex<Connection>>,
    clock: Arc<dyn Clock>,
}

impl Notepad {
    /// Open or initialize `notepad.db` at `path`.
    pub async fn open(path: PathBuf, clock: Arc<dyn Clock>) -> Result<Arc<Self>, NotepadError> {
        let conn = tokio::task::spawn_blocking(move || -> Result<Connection, NotepadError> {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| NotepadError::Task(format!("{}: {e}", parent.display())))?;
            }
            let (conn, version) = sqlite::open(&path)?;
            match version {
                None => {
                    conn.execute_batch(
                        "CREATE TABLE notepad_entries (
                             topic TEXT NOT NULL,
                             key TEXT NOT NULL,
                             value TEXT NOT NULL,
                             updated_at TEXT NOT NULL,
                             PRIMARY KEY (topic, key)
                         ) STRICT;
                         PRAGMA user_version = 1;",
                    )?;
                }
                Some(SCHEMA_VERSION) => {}
                Some(other) => {
                    return Err(NotepadError::Task(format!(
                        "unsupported notepad schema version {other}"
                    )));
                }
            }
            Ok(conn)
        })
        .await
        .map_err(|e| NotepadError::Task(e.to_string()))??;
        Ok(Arc::new(Self {
            conn: Arc::new(Mutex::new(conn)),
            clock,
        }))
    }

    /// Read one key from `topic`.
    pub async fn get(&self, topic: &str, key: &str) -> Result<Option<NotepadEntry>, NotepadError> {
        validate_id("topic", topic)?;
        validate_id("key", key)?;
        let (topic, key) = (topic.to_owned(), key.to_owned());
        self.with_conn(move |conn| {
            conn.query_row(
                "SELECT value, updated_at FROM notepad_entries WHERE topic = ?1 AND key = ?2",
                params![topic, key],
                |row| {
                    Ok(NotepadEntry {
                        topic: topic.clone(),
                        key: key.clone(),
                        value: row.get(0)?,
                        updated_at: row.get(1)?,
                    })
                },
            )
            .optional()
            .map_err(NotepadError::from)
        })
        .await
    }

    /// Insert or update `key` in `topic`, enforcing per-entry and per-topic byte limits.
    pub async fn set(
        &self,
        topic: &str,
        key: &str,
        value: &str,
    ) -> Result<NotepadEntry, NotepadError> {
        validate_id("topic", topic)?;
        validate_id("key", key)?;
        if value.len() > MAX_VALUE_BYTES {
            return Err(NotepadError::QuotaExceeded(format!(
                "notepad value is {} bytes (limit {MAX_VALUE_BYTES})",
                value.len()
            )));
        }
        let now: DateTime<Utc> = self.clock.now();
        let stamp = sqlite::timestamp(now);
        let (topic, key, value) = (topic.to_owned(), key.to_owned(), value.to_owned());
        self.with_conn(move |conn| {
            let other_bytes: i64 = conn.query_row(
                "SELECT COALESCE(SUM(LENGTH(CAST(value AS BLOB))), 0)
                 FROM notepad_entries WHERE topic = ?1 AND key != ?2",
                params![topic, key],
                |row| row.get(0),
            )?;
            let total = usize::try_from(other_bytes)
                .unwrap_or(usize::MAX)
                .saturating_add(value.len());
            if total > MAX_TOPIC_BYTES {
                return Err(NotepadError::QuotaExceeded(format!(
                    "topic `{topic}` would use {total} bytes (limit {MAX_TOPIC_BYTES})"
                )));
            }
            conn.execute(
                "INSERT INTO notepad_entries (topic, key, value, updated_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(topic, key) DO UPDATE SET
                     value = excluded.value,
                     updated_at = excluded.updated_at",
                params![topic, key, value, stamp],
            )?;
            Ok(NotepadEntry {
                topic,
                key,
                value,
                updated_at: stamp,
            })
        })
        .await
    }

    /// Delete `key` from `topic`, returning whether an entry existed.
    pub async fn delete(&self, topic: &str, key: &str) -> Result<bool, NotepadError> {
        validate_id("topic", topic)?;
        validate_id("key", key)?;
        let (topic, key) = (topic.to_owned(), key.to_owned());
        self.with_conn(move |conn| {
            let removed = conn.execute(
                "DELETE FROM notepad_entries WHERE topic = ?1 AND key = ?2",
                params![topic, key],
            )?;
            Ok(removed > 0)
        })
        .await
    }

    /// List summaries in `topic`, or across all topics when `topic` is `None`.
    pub async fn list(&self, topic: Option<&str>) -> Result<Vec<NotepadSummary>, NotepadError> {
        if let Some(t) = topic {
            validate_id("topic", t)?;
        }
        let filter = topic.map(str::to_owned);
        self.with_conn(move |conn| {
            let mut rows_out = Vec::new();
            let sql = if filter.is_some() {
                "SELECT topic, key, value, updated_at FROM notepad_entries
                 WHERE topic = ?1 ORDER BY key"
            } else {
                "SELECT topic, key, value, updated_at FROM notepad_entries
                 ORDER BY topic, key"
            };
            let mut stmt = conn.prepare(sql)?;
            let map_row = |row: &rusqlite::Row<'_>| -> rusqlite::Result<NotepadSummary> {
                let raw: String = row.get(2)?;
                Ok(NotepadSummary {
                    topic: row.get(0)?,
                    key: row.get(1)?,
                    bytes: raw.len(),
                    preview: preview_line(&raw, 120),
                    updated_at: row.get(3)?,
                })
            };
            let mapped = if let Some(t) = &filter {
                stmt.query_map(params![t], map_row)?
            } else {
                stmt.query_map([], map_row)?
            };
            for item in mapped {
                rows_out.push(item?);
            }
            Ok(rows_out)
        })
        .await
    }

    /// Compact Markdown snapshot of the `pulse` topic for autonomous background wake-ups.
    pub async fn pulse_digest(&self) -> Result<Option<String>, NotepadError> {
        let items = self.list(Some(DEFAULT_TOPIC)).await?;
        if items.is_empty() {
            return Ok(None);
        }
        let mut out = String::from("Current `pulse` notepad entries:");
        for item in items {
            out.push_str(&format!(
                "\n- `{}` (updated {}): {}",
                item.key, item.updated_at, item.preview
            ));
        }
        Ok(Some(out))
    }

    async fn with_conn<T: Send + 'static>(
        &self,
        op: impl FnOnce(&Connection) -> Result<T, NotepadError> + Send + 'static,
    ) -> Result<T, NotepadError> {
        let conn = self.conn.clone();
        tokio::task::spawn_blocking(move || {
            let guard = conn
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            op(&guard)
        })
        .await
        .map_err(|e| NotepadError::Task(e.to_string()))?
    }
}

fn validate_id(kind: &'static str, raw: &str) -> Result<(), NotepadError> {
    let ok = !raw.is_empty()
        && raw.len() <= 128
        && !raw.starts_with("__sys")
        && raw.chars().all(|c| !c.is_control() && !c.is_whitespace());
    if ok {
        Ok(())
    } else {
        Err(NotepadError::InvalidIdentifier {
            kind,
            value: raw.to_owned(),
        })
    }
}

fn preview_line(value: &str, max_chars: usize) -> String {
    let collapsed = value.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= max_chars {
        collapsed
    } else {
        let head: String = collapsed.chars().take(max_chars).collect();
        format!("{head}...")
    }
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Action {
    /// Read one key in `topic`.
    Get,
    /// Write or update `key` in `topic`.
    Set,
    /// Delete `key` from `topic`.
    Delete,
    /// List keys and previews in `topic`, or across all topics when `topic` is `*`.
    List,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Arguments {
    /// Operation to run on the scratchpad.
    action: Action,
    /// Topic namespace; defaults to `pulse` (`*` lists every topic on `list`).
    topic: Option<String>,
    /// Entry key within `topic` (required for `get`, `set` and `delete`).
    key: Option<String>,
    #[schemars(description = format!("Text to store when `action` is `set` (at most {} KiB).", MAX_VALUE_BYTES / 1024))]
    value: Option<String>,
}

/// Tool specification of `notepad` for host reservation.
pub fn notepad_tool_specs() -> Result<Vec<ToolSpec>, SchemaError> {
    Ok(vec![spec()?])
}

/// Construct the `notepad` tool bound to `notepad`.
pub fn notepad_tools(notepad: Arc<Notepad>) -> Result<Vec<Arc<dyn Tool>>, SchemaError> {
    Ok(vec![Arc::new(NotepadTool {
        notepad,
        spec: spec()?,
    })])
}

fn spec() -> Result<ToolSpec, SchemaError> {
    ToolSpec::of::<Arguments>(
        NOTEPAD_TOOL,
        format!(
            "Read or update durable key-value notes across runs, schedules and background pulses \
             ({} KiB per key, {} KiB per topic; default topic is `{DEFAULT_TOPIC}`). Use this for \
             watermarks, cursors, checklists and watch state.",
            MAX_VALUE_BYTES / 1024,
            MAX_TOPIC_BYTES / 1024,
        ),
        Effect::SideEffect,
    )
}

struct NotepadTool {
    notepad: Arc<Notepad>,
    spec: ToolSpec,
}

#[async_trait]
impl Tool for NotepadTool {
    fn spec(&self) -> ToolSpec {
        self.spec.clone()
    }

    fn code(&self) -> NativeCode {
        NativeCode {
            name: "notepad".into(),
            version: env!("CARGO_PKG_VERSION").into(),
        }
    }

    async fn call(&self, _ctx: CallContext, args: Map<String, Value>) -> Outcome {
        match self.execute(args).await {
            Ok(value) => Outcome::Ok {
                value,
                images: Vec::new(),
                outgoing: None,
            },
            Err(err) => Outcome::Failed { failure: err },
        }
    }
}

impl NotepadTool {
    async fn execute(&self, args: Map<String, Value>) -> Result<Value, Failure> {
        let arguments: Arguments = parse_arguments(args)?;
        let topic = arguments.topic.as_deref().unwrap_or(DEFAULT_TOPIC);
        let require_key = || {
            arguments
                .key
                .as_deref()
                .ok_or_else(|| failure(code::TOOL_INVALID_ARGUMENTS, "key is required"))
        };
        match arguments.action {
            Action::Get => match self
                .notepad
                .get(topic, require_key()?)
                .await
                .map_err(map_err)?
            {
                Some(entry) => Ok(json!({ "found": true, "entry": entry })),
                None => Ok(json!({ "found": false, "topic": topic, "key": require_key()? })),
            },
            Action::Set => {
                let value = arguments
                    .value
                    .as_deref()
                    .ok_or_else(|| failure(code::TOOL_INVALID_ARGUMENTS, "value is required"))?;
                let entry = self
                    .notepad
                    .set(topic, require_key()?, value)
                    .await
                    .map_err(map_err)?;
                Ok(json!({ "saved": entry }))
            }
            Action::Delete => {
                let key = require_key()?;
                let deleted = self.notepad.delete(topic, key).await.map_err(map_err)?;
                Ok(json!({ "topic": topic, "key": key, "deleted": deleted }))
            }
            Action::List => {
                let filter = (topic != "*").then_some(topic);
                let entries = self.notepad.list(filter).await.map_err(map_err)?;
                Ok(json!({ "entries": entries }))
            }
        }
    }
}

fn map_err(error: NotepadError) -> Failure {
    let kind = match &error {
        NotepadError::InvalidIdentifier { .. } | NotepadError::QuotaExceeded(_) => {
            code::TOOL_INVALID_ARGUMENTS
        }
        NotepadError::Sqlite(_) | NotepadError::Task(_) => code::TOOL_FAILED,
    };
    failure(kind, error.to_string())
}
