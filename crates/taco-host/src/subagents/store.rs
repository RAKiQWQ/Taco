//! Durable SQLite authority tracking remote subagent tasks across turns and restarts.
use crate::sqlite;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};
use taco_core::{DateTime, SessionId, Utc};
use taco_kernel::Clock;

const SCHEMA_VERSION: u32 = 1;

/// Lifecycle state of a dispatched remote subagent task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    /// Active or queued on the remote T3 Code peer.
    Running,
    /// Remote run settled cleanly and final summary was captured.
    Completed,
    /// Remote run failed or exceeded follower retry budget.
    Failed,
    /// Explicitly interrupted via `subagent_cancel`.
    Cancelled,
}

impl TaskStatus {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    pub(crate) fn is_terminal(self) -> bool {
        !matches!(self, Self::Running)
    }
}

/// Stored record for one remote T3 Code subagent task.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubagentTask {
    /// Stable Taco-assigned ULID for `subagent_wait`, `subagent_send`, and `subagent_cancel`.
    pub task_id: String,
    /// Originating Taco Session ID that owns this task.
    pub parent_session_id: SessionId,
    /// Originating Taco Session name.
    pub parent_session_name: String,
    /// Peer name under `[subagents.peers.<name>]`.
    pub peer: String,
    /// Remote T3 Code `threadId`.
    pub remote_thread_id: String,
    /// Verbatim T3 thread `link` (`t3-thread://...`), when reported by the peer.
    pub remote_link: Option<String>,
    /// Concise task title.
    pub title: String,
    /// Optional role (`research`, `implementation`, `review`, `test`).
    pub role: Option<String>,
    /// Current lifecycle state.
    pub status: TaskStatus,
    /// Monotonic sequence incremented on each `subagent_send` follow-up run.
    pub run_seq: u64,
    /// Final summary or failure reason once settled.
    pub summary: Option<String>,
    /// Whether an asynchronous wakeup notice has been delivered for the current `run_seq`.
    pub notified: bool,
    /// Creation timestamp (RFC 3339 UTC).
    pub created_at: String,
    /// Last status change timestamp (RFC 3339 UTC).
    pub updated_at: String,
}

/// Parameters when recording a newly launched remote subagent task.
pub struct NewSubagentTask {
    /// Taco-assigned ULID.
    pub task_id: String,
    /// Owning Taco Session ID.
    pub parent_session_id: SessionId,
    /// Owning Taco Session name.
    pub parent_session_name: String,
    /// Target peer name.
    pub peer: String,
    /// Remote T3 Code `threadId`.
    pub remote_thread_id: String,
    /// Verbatim `t3-thread://...` link if returned by `t3_thread_launch`.
    pub remote_link: Option<String>,
    /// Short task title.
    pub title: String,
    /// Optional subagent role.
    pub role: Option<String>,
}

/// SQLite store for remote subagent tasks.
pub struct SubagentStore {
    connection: Arc<Mutex<Connection>>,
    clock: Arc<dyn Clock>,
}

impl SubagentStore {
    /// Open or initialize `<home>/.data/subagents.db`.
    pub async fn open(path: PathBuf, clock: Arc<dyn Clock>) -> Result<Arc<Self>, String> {
        let connection = tokio::task::spawn_blocking(move || -> Result<Connection, String> {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| format!("create dir: {e}"))?;
            }
            let (conn, version) =
                sqlite::open(&path).map_err(|e| format!("open subagents db: {e}"))?;
            match version {
                None => init_schema(&conn).map_err(|e| format!("init subagents schema: {e}"))?,
                Some(SCHEMA_VERSION) => {}
                Some(found) => {
                    return Err(format!(
                        "subagents database schema version {found} != {SCHEMA_VERSION}"
                    ));
                }
            }
            Ok(conn)
        })
        .await
        .map_err(|e| format!("join subagents db open: {e}"))??;
        Ok(Arc::new(Self {
            connection: Arc::new(Mutex::new(connection)),
            clock,
        }))
    }

    /// Record a newly launched task in `Running` state.
    pub async fn insert(&self, input: NewSubagentTask) -> Result<SubagentTask, String> {
        let now = sqlite::timestamp(self.clock.now());
        let conn = self.connection.clone();
        tokio::task::spawn_blocking(move || {
            let guard = conn
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard
                .execute(
                    "INSERT INTO remote_subagents (
                        task_id, parent_session_id, parent_session_name, peer,
                        remote_thread_id, remote_link, title, role,
                        status, run_seq, summary, notified, created_at, updated_at
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'running', 1, NULL, 0, ?9, ?9)",
                    params![
                        input.task_id,
                        input.parent_session_id.to_string(),
                        input.parent_session_name,
                        input.peer,
                        input.remote_thread_id,
                        input.remote_link,
                        input.title,
                        input.role,
                        now,
                    ],
                )
                .map_err(|e| format!("insert subagent task: {e}"))?;
            read_by_id(&guard, &input.task_id)?
                .ok_or_else(|| "inserted subagent task missing".to_owned())
        })
        .await
        .map_err(|e| format!("join insert: {e}"))?
    }

    /// Read one task by `task_id`.
    pub async fn get(&self, task_id: &str) -> Result<Option<SubagentTask>, String> {
        let id = task_id.to_owned();
        let conn = self.connection.clone();
        tokio::task::spawn_blocking(move || {
            let guard = conn
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            read_by_id(&guard, &id)
        })
        .await
        .map_err(|e| format!("join get: {e}"))?
    }

    /// List tasks belonging to `session_id`, newest first.
    pub async fn list_for_session(
        &self,
        session_id: SessionId,
        limit: usize,
    ) -> Result<Vec<SubagentTask>, String> {
        let sid = session_id.to_string();
        let cap = i64::try_from(limit.clamp(1, 100)).unwrap_or(20);
        let conn = self.connection.clone();
        tokio::task::spawn_blocking(move || {
            let guard = conn
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut stmt = guard
                .prepare(
                    "SELECT task_id, parent_session_id, parent_session_name, peer,
                            remote_thread_id, remote_link, title, role,
                            status, run_seq, summary, notified, created_at, updated_at
                     FROM remote_subagents
                     WHERE parent_session_id = ?1
                     ORDER BY created_at DESC
                     LIMIT ?2",
                )
                .map_err(|e| format!("prepare list_for_session: {e}"))?;
            let rows = stmt
                .query_map(params![sid, cap], decode_row)
                .map_err(|e| format!("query list_for_session: {e}"))?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| format!("decode subagent rows: {e}"))
        })
        .await
        .map_err(|e| format!("join list_for_session: {e}"))?
    }

    /// List open or unnotified tasks that need background follower attention.
    pub async fn list_pending_follow(&self) -> Result<Vec<SubagentTask>, String> {
        let conn = self.connection.clone();
        tokio::task::spawn_blocking(move || {
            let guard = conn
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut stmt = guard
                .prepare(
                    "SELECT task_id, parent_session_id, parent_session_name, peer,
                            remote_thread_id, remote_link, title, role,
                            status, run_seq, summary, notified, created_at, updated_at
                     FROM remote_subagents
                     WHERE status = 'running' OR notified = 0
                     ORDER BY created_at ASC",
                )
                .map_err(|e| format!("prepare list_pending_follow: {e}"))?;
            let rows = stmt
                .query_map([], decode_row)
                .map_err(|e| format!("query list_pending_follow: {e}"))?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| format!("decode pending rows: {e}"))
        })
        .await
        .map_err(|e| format!("join list_pending_follow: {e}"))?
    }

    /// Count currently running tasks across all Sessions.
    pub async fn count_running(&self) -> Result<usize, String> {
        let conn = self.connection.clone();
        tokio::task::spawn_blocking(move || {
            let guard = conn
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let count: i64 = guard
                .query_row(
                    "SELECT COUNT(*) FROM remote_subagents WHERE status = 'running'",
                    [],
                    |row| row.get(0),
                )
                .map_err(|e| format!("count running subagents: {e}"))?;
            Ok(usize::try_from(count).unwrap_or(0))
        })
        .await
        .map_err(|e| format!("join count_running: {e}"))?
    }

    /// Re-open a task as `Running` with `run_seq + 1` when `subagent_send` starts follow-up work.
    pub async fn mark_followup_running(
        &self,
        task_id: &str,
    ) -> Result<Option<SubagentTask>, String> {
        let id = task_id.to_owned();
        let now = sqlite::timestamp(self.clock.now());
        let conn = self.connection.clone();
        tokio::task::spawn_blocking(move || {
            let guard = conn.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            guard
                .execute(
                    "UPDATE remote_subagents
                     SET status = 'running', run_seq = run_seq + 1, summary = NULL, notified = 0, updated_at = ?2
                     WHERE task_id = ?1",
                    params![id, now],
                )
                .map_err(|e| format!("update follow-up running: {e}"))?;
            read_by_id(&guard, &id)
        })
        .await
        .map_err(|e| format!("join mark_followup_running: {e}"))?
    }

    /// Record a terminal status, summary, optional discovered thread link, and notification flag.
    pub async fn settle(
        &self,
        task_id: &str,
        run_seq: u64,
        status: TaskStatus,
        summary: String,
        remote_link: Option<String>,
        notified: bool,
    ) -> Result<Option<SubagentTask>, String> {
        let id = task_id.to_owned();
        let now = sqlite::timestamp(self.clock.now());
        let seq = i64::try_from(run_seq).unwrap_or(1);
        let conn = self.connection.clone();
        tokio::task::spawn_blocking(move || {
            let guard = conn
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard
                .execute(
                    "UPDATE remote_subagents
                     SET status = ?3,
                         summary = ?4,
                         remote_link = COALESCE(?5, remote_link),
                         notified = ?6,
                         updated_at = ?7
                     WHERE task_id = ?1 AND run_seq = ?2",
                    params![
                        id,
                        seq,
                        status.as_str(),
                        summary,
                        remote_link,
                        i32::from(notified),
                        now,
                    ],
                )
                .map_err(|e| format!("settle subagent task: {e}"))?;
            read_by_id(&guard, &id)
        })
        .await
        .map_err(|e| format!("join settle: {e}"))?
    }

    /// Mark an already-settled task's asynchronous parent Session notice as delivered.
    pub async fn mark_notified(&self, task_id: &str, run_seq: u64) -> Result<(), String> {
        let id = task_id.to_owned();
        let seq = i64::try_from(run_seq).unwrap_or(1);
        let now: DateTime<Utc> = self.clock.now();
        let ts = sqlite::timestamp(now);
        let conn = self.connection.clone();
        tokio::task::spawn_blocking(move || {
            let guard = conn.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            guard
                .execute(
                    "UPDATE remote_subagents SET notified = 1, updated_at = ?3 WHERE task_id = ?1 AND run_seq = ?2",
                    params![id, seq, ts],
                )
                .map(|_| ())
                .map_err(|e| format!("mark_notified: {e}"))
        })
        .await
        .map_err(|e| format!("join mark_notified: {e}"))?
    }
}

fn init_schema(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE remote_subagents (
            task_id TEXT PRIMARY KEY,
            parent_session_id TEXT NOT NULL,
            parent_session_name TEXT NOT NULL,
            peer TEXT NOT NULL,
            remote_thread_id TEXT NOT NULL,
            remote_link TEXT,
            title TEXT NOT NULL,
            role TEXT,
            status TEXT NOT NULL,
            run_seq INTEGER NOT NULL DEFAULT 1,
            summary TEXT,
            notified INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );
        CREATE INDEX idx_remote_subagents_parent ON remote_subagents(parent_session_id, created_at DESC);
        CREATE INDEX idx_remote_subagents_pending ON remote_subagents(status, notified);
        PRAGMA user_version = 1;",
    )
}

fn read_by_id(conn: &Connection, task_id: &str) -> Result<Option<SubagentTask>, String> {
    conn.query_row(
        "SELECT task_id, parent_session_id, parent_session_name, peer,
                remote_thread_id, remote_link, title, role,
                status, run_seq, summary, notified, created_at, updated_at
         FROM remote_subagents
         WHERE task_id = ?1",
        params![task_id],
        decode_row,
    )
    .optional()
    .map_err(|e| format!("read subagent task `{task_id}`: {e}"))
}

fn decode_row(row: &Row<'_>) -> rusqlite::Result<SubagentTask> {
    let status: TaskStatus = sqlite::text(row, 8)?;
    let notified_int: i64 = row.get(11)?;
    Ok(SubagentTask {
        task_id: row.get(0)?,
        parent_session_id: sqlite::text(row, 1)?,
        parent_session_name: row.get(2)?,
        peer: row.get(3)?,
        remote_thread_id: row.get(4)?,
        remote_link: row.get(5)?,
        title: row.get(6)?,
        role: row.get(7)?,
        status,
        run_seq: sqlite::unsigned(row, 9)?,
        summary: row.get(10)?,
        notified: notified_int != 0,
        created_at: row.get(12)?,
        updated_at: row.get(13)?,
    })
}
