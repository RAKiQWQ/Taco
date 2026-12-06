//! Durable SQLite authority tracking remote subagent tasks across turns and restarts.
use crate::sqlite;
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};
use taco_core::SessionId;
use taco_kernel::Clock;

const SCHEMA_VERSION: u32 = 1;

/// Errors raised by `SubagentStore`.
#[derive(Debug, thiserror::Error)]
pub enum SubagentStoreError {
    /// Active plus starting tasks reached `max_concurrent`.
    #[error("max_concurrent ({0}) remote subagents reached; wait or cancel an open task first")]
    QuotaExceeded(usize),
    /// Filesystem failure while creating parent directory.
    #[error("subagents database io failed: {0}")]
    Io(#[from] std::io::Error),
    /// SQLite engine or schema error.
    #[error("subagents sqlite failed: {0}")]
    Sqlite(#[from] rusqlite::Error),
    /// Blocking worker task panicked or was aborted.
    #[error("subagents blocking task failed: {0}")]
    Join(String),
    /// Schema mismatch or missing row invariant violation.
    #[error("{0}")]
    Corrupt(String),
}

/// Lifecycle state of a dispatched remote subagent task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    /// Quota slot reserved locally while `t3_thread_launch` is in flight.
    Starting,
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
            Self::Starting => "starting",
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    pub(crate) fn is_terminal(self) -> bool {
        !matches!(self, Self::Starting | Self::Running)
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

/// Parameters when reserving a concurrency slot before `t3_thread_launch`.
pub struct NewReservation {
    /// Taco-assigned ULID.
    pub task_id: String,
    /// Owning Taco Session ID.
    pub parent_session_id: SessionId,
    /// Owning Taco Session name.
    pub parent_session_name: String,
    /// Target peer name.
    pub peer: String,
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
    /// Open or initialize `<home>/.data/subagents.db`, clearing any unactivated reservations.
    pub async fn open(
        path: PathBuf,
        clock: Arc<dyn Clock>,
    ) -> Result<Arc<Self>, SubagentStoreError> {
        let connection =
            tokio::task::spawn_blocking(move || -> Result<Connection, SubagentStoreError> {
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                let (conn, version) = sqlite::open(&path)?;
                match version {
                    None => init_schema(&conn)?,
                    Some(SCHEMA_VERSION) => {
                        conn.execute("DELETE FROM remote_subagents WHERE status = 'starting'", [])?;
                    }
                    Some(found) => {
                        return Err(SubagentStoreError::Corrupt(format!(
                            "subagents database schema version {found} != {SCHEMA_VERSION}"
                        )));
                    }
                }
                Ok(conn)
            })
            .await
            .map_err(|e| SubagentStoreError::Join(e.to_string()))??;
        Ok(Arc::new(Self {
            connection: Arc::new(Mutex::new(connection)),
            clock,
        }))
    }

    async fn with_conn<T, F>(&self, op: F) -> Result<T, SubagentStoreError>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<T, SubagentStoreError> + Send + 'static,
    {
        let conn = self.connection.clone();
        tokio::task::spawn_blocking(move || {
            let mut guard = conn
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            op(&mut guard)
        })
        .await
        .map_err(|e| SubagentStoreError::Join(e.to_string()))?
    }

    /// Atomically enforce `max_concurrent` and insert a `'starting'` slot reservation.
    pub async fn reserve_slot(
        &self,
        input: NewReservation,
        max_concurrent: usize,
    ) -> Result<(), SubagentStoreError> {
        let now = sqlite::timestamp(self.clock.now());
        self.with_conn(move |conn| {
            let tx = Transaction::new(conn, TransactionBehavior::Immediate)?;
            let active: i64 = tx.query_row(
                "SELECT COUNT(*) FROM remote_subagents WHERE status IN ('starting', 'running')",
                [],
                |row| row.get(0),
            )?;
            if usize::try_from(active).unwrap_or(0) >= max_concurrent {
                return Err(SubagentStoreError::QuotaExceeded(max_concurrent));
            }
            tx.execute(
                "INSERT INTO remote_subagents (
                    task_id, parent_session_id, parent_session_name, peer,
                    remote_thread_id, remote_link, title, role,
                    status, run_seq, summary, notified, created_at, updated_at
                ) VALUES (?1, ?2, ?3, ?4, '', NULL, ?5, ?6, 'starting', 1, NULL, 1, ?7, ?7)",
                params![
                    input.task_id,
                    input.parent_session_id.to_string(),
                    input.parent_session_name,
                    input.peer,
                    input.title,
                    input.role,
                    now,
                ],
            )?;
            tx.commit()?;
            Ok(())
        })
        .await
    }

    /// Promote a `'starting'` reservation to `'running'` once `t3_thread_launch` returns `threadId`.
    pub async fn activate_started(
        &self,
        task_id: &str,
        remote_thread_id: String,
        remote_link: Option<String>,
    ) -> Result<SubagentTask, SubagentStoreError> {
        let id = task_id.to_owned();
        let now = sqlite::timestamp(self.clock.now());
        self.with_conn(move |conn| {
            conn.execute(
                "UPDATE remote_subagents
                 SET remote_thread_id = ?2, remote_link = ?3, status = 'running', notified = 0, updated_at = ?4
                 WHERE task_id = ?1",
                params![id, remote_thread_id, remote_link, now],
            )?;
            read_by_id(conn, &id)?.ok_or_else(|| {
                SubagentStoreError::Corrupt(format!("activated subagent task `{id}` missing"))
            })
        })
        .await
    }

    /// Release a `'starting'` reservation when `t3_thread_launch` did not yield a thread ID.
    pub async fn abort_starting(&self, task_id: &str) -> Result<(), SubagentStoreError> {
        let id = task_id.to_owned();
        self.with_conn(move |conn| {
            conn.execute(
                "DELETE FROM remote_subagents WHERE task_id = ?1 AND status = 'starting'",
                params![id],
            )?;
            Ok(())
        })
        .await
    }

    /// Read one task by `task_id`.
    pub async fn get(&self, task_id: &str) -> Result<Option<SubagentTask>, SubagentStoreError> {
        let id = task_id.to_owned();
        self.with_conn(move |conn| read_by_id(conn, &id)).await
    }

    /// List activated tasks belonging to `session_id`, newest first.
    pub async fn list_for_session(
        &self,
        session_id: SessionId,
        limit: usize,
    ) -> Result<Vec<SubagentTask>, SubagentStoreError> {
        let sid = session_id.to_string();
        let cap = i64::try_from(limit.clamp(1, 100)).unwrap_or(20);
        self.with_conn(move |conn| {
            let mut stmt = conn.prepare(
                "SELECT task_id, parent_session_id, parent_session_name, peer,
                        remote_thread_id, remote_link, title, role,
                        status, run_seq, summary, notified, created_at, updated_at
                 FROM remote_subagents
                 WHERE parent_session_id = ?1 AND status != 'starting'
                 ORDER BY created_at DESC
                 LIMIT ?2",
            )?;
            let rows = stmt.query_map(params![sid, cap], decode_row)?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
        .await
    }

    /// List open or unnotified tasks that need background follower attention.
    pub async fn list_pending_follow(&self) -> Result<Vec<SubagentTask>, SubagentStoreError> {
        self.with_conn(move |conn| {
            let mut stmt = conn.prepare(
                "SELECT task_id, parent_session_id, parent_session_name, peer,
                        remote_thread_id, remote_link, title, role,
                        status, run_seq, summary, notified, created_at, updated_at
                 FROM remote_subagents
                 WHERE status = 'running' OR (status != 'starting' AND notified = 0)
                 ORDER BY created_at ASC",
            )?;
            let rows = stmt.query_map([], decode_row)?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
        .await
    }

    /// Re-open a task as `Running` with `run_seq + 1` when `subagent_send` starts follow-up work.
    pub async fn mark_followup_running(
        &self,
        task_id: &str,
    ) -> Result<Option<SubagentTask>, SubagentStoreError> {
        let id = task_id.to_owned();
        let now = sqlite::timestamp(self.clock.now());
        self.with_conn(move |conn| {
            conn.execute(
                "UPDATE remote_subagents
                 SET status = 'running', run_seq = run_seq + 1, summary = NULL, notified = 0, updated_at = ?2
                 WHERE task_id = ?1 AND status != 'starting'",
                params![id, now],
            )?;
            read_by_id(conn, &id)
        })
        .await
    }

    /// Fence a transition from `'running'` at `run_seq` to a terminal status.
    pub async fn settle(
        &self,
        task_id: &str,
        run_seq: u64,
        status: TaskStatus,
        summary: String,
        remote_link: Option<String>,
        notified: bool,
    ) -> Result<(Option<SubagentTask>, bool), SubagentStoreError> {
        let id = task_id.to_owned();
        let now = sqlite::timestamp(self.clock.now());
        let seq = i64::try_from(run_seq).unwrap_or(1);
        self.with_conn(move |conn| {
            let changed = conn.execute(
                "UPDATE remote_subagents
                 SET status = ?3, summary = ?4, remote_link = COALESCE(?5, remote_link), notified = ?6, updated_at = ?7
                 WHERE task_id = ?1 AND run_seq = ?2 AND status = 'running'",
                params![id, seq, status.as_str(), summary, remote_link, i32::from(notified), now],
            )?;
            Ok((read_by_id(conn, &id)?, changed > 0))
        })
        .await
    }

    /// Mark an already-settled task's asynchronous parent Session notice as delivered.
    pub async fn mark_notified(
        &self,
        task_id: &str,
        run_seq: u64,
    ) -> Result<(), SubagentStoreError> {
        let id = task_id.to_owned();
        let seq = i64::try_from(run_seq).unwrap_or(1);
        let ts = sqlite::timestamp(self.clock.now());
        self.with_conn(move |conn| {
            conn.execute(
                "UPDATE remote_subagents SET notified = 1, updated_at = ?3 WHERE task_id = ?1 AND run_seq = ?2",
                params![id, seq, ts],
            )?;
            Ok(())
        })
        .await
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

fn read_by_id(
    conn: &Connection,
    task_id: &str,
) -> Result<Option<SubagentTask>, SubagentStoreError> {
    Ok(conn
        .query_row(
            "SELECT task_id, parent_session_id, parent_session_name, peer,
                    remote_thread_id, remote_link, title, role,
                    status, run_seq, summary, notified, created_at, updated_at
             FROM remote_subagents
             WHERE task_id = ?1",
            params![task_id],
            decode_row,
        )
        .optional()?)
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
