//! Shared SQLite representation rules; each authority retains its own schema and owner.
use rusqlite::{Connection, OpenFlags, Row, types::Type};
use serde::de::DeserializeOwned;
use std::{path::Path, time::Duration};
use taco_core::{DateTime, Utc};

/// Failure while snapshotting or checking a SQLite database file during migration.
#[derive(Debug, thiserror::Error)]
#[error("{path}: {message}")]
pub struct SqliteSnapshotError {
    /// Database file path that failed.
    pub path: std::path::PathBuf,
    /// Underlying SQLite or path-encoding failure.
    pub message: String,
}
pub(crate) fn open(path: &Path) -> rusqlite::Result<(Connection, Option<u32>)> {
    let connection = Connection::open(path)?;
    let version = schema_version(&connection)?;
    if version.is_none() {
        // WAL initializes the file header, after which changing this mode requires VACUUM.
        connection.pragma_update(None, "auto_vacuum", "INCREMENTAL")?;
    }
    connection.execute_batch(
        "PRAGMA journal_mode=WAL;
         PRAGMA synchronous=FULL;
         PRAGMA foreign_keys=ON;
         PRAGMA cache_size=-512;
         PRAGMA temp_store=FILE;
         PRAGMA busy_timeout=5000;",
    )?;
    Ok((connection, version))
}

/// `PRAGMA user_version` of an existing schema, or `None` for a database with no schema yet.
fn schema_version(connection: &Connection) -> rusqlite::Result<Option<u32>> {
    let empty: bool = connection.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM sqlite_master)",
        [],
        |row| row.get(0),
    )?;
    if empty {
        return Ok(None);
    }
    connection
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map(Some)
}

pub(crate) fn timestamp(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

pub(crate) fn text<T: DeserializeOwned>(row: &Row<'_>, col: usize) -> rusqlite::Result<T> {
    serde_json::from_value(serde_json::Value::String(row.get(col)?))
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(col, Type::Text, Box::new(e)))
}

pub(crate) fn document<T: DeserializeOwned>(row: &Row<'_>, col: usize) -> rusqlite::Result<T> {
    let raw: String = row.get(col)?;
    serde_json::from_str(&raw)
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(col, Type::Text, Box::new(e)))
}

pub(crate) fn unsigned(row: &Row<'_>, col: usize) -> rusqlite::Result<u64> {
    let value: i64 = row.get(col)?;
    u64::try_from(value).map_err(|_| rusqlite::Error::IntegralValueOutOfRange(col, value))
}

pub(crate) fn optional_unsigned(row: &Row<'_>, col: usize) -> rusqlite::Result<Option<u64>> {
    match row.get_ref(col)? {
        rusqlite::types::ValueRef::Null => Ok(None),
        _ => unsigned(row, col).map(Some),
    }
}

pub(crate) fn optional_text<T: DeserializeOwned>(
    row: &Row<'_>,
    col: usize,
) -> rusqlite::Result<Option<T>> {
    match row.get_ref(col)? {
        rusqlite::types::ValueRef::Null => Ok(None),
        _ => text(row, col).map(Some),
    }
}

/// Produce a consistent, WAL-free snapshot of `source` at `destination` via `VACUUM INTO`.
pub fn snapshot_database(source: &Path, destination: &Path) -> Result<(), SqliteSnapshotError> {
    let dest_str = destination.to_str().ok_or_else(|| SqliteSnapshotError {
        path: destination.to_owned(),
        message: "destination path is not valid UTF-8".into(),
    })?;
    let conn = Connection::open_with_flags(
        source,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| SqliteSnapshotError {
        path: source.to_owned(),
        message: e.to_string(),
    })?;
    conn.busy_timeout(Duration::from_secs(5))
        .map_err(|e| SqliteSnapshotError {
            path: source.to_owned(),
            message: e.to_string(),
        })?;
    conn.execute("VACUUM INTO ?1", [dest_str])
        .map(|_| ())
        .map_err(|e| SqliteSnapshotError {
            path: source.to_owned(),
            message: e.to_string(),
        })
}

/// Verify that `path` opens cleanly as a non-corrupt SQLite database.
pub fn verify_database(path: &Path) -> Result<(), SqliteSnapshotError> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| SqliteSnapshotError {
        path: path.to_owned(),
        message: e.to_string(),
    })?;
    let check: String = conn
        .query_row("PRAGMA quick_check(1)", [], |row| row.get(0))
        .map_err(|e| SqliteSnapshotError {
            path: path.to_owned(),
            message: e.to_string(),
        })?;
    if check != "ok" {
        return Err(SqliteSnapshotError {
            path: path.to_owned(),
            message: format!("integrity check failed: {check}"),
        });
    }
    Ok(())
}
