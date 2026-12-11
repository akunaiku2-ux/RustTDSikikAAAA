//! SQLite store: schema, migrations, repositories, FTS.
//!
//! Schema (see docs/ARCHITECTURE.md §14.5): accounts, channels, bots,
//! folders, files, parts, jobs, job_parts, oplog, sync_mappings, sync_state,
//! cache_entries, settings + FTS5 for name/tag search. WAL mode.
//!
//! F0 status: schema constants + migration runner + open helper.
//! Repository methods land in F3 (see docs/STATUS.md).

#![forbid(unsafe_code)]

use rusqlite::{Connection, Result as SqlResult};
use tg_core_types::{CoreError, CoreResult};

/// Current schema version.
pub const SCHEMA_VERSION: i64 = 1;

/// Migration SQL for v1 (idempotent `CREATE TABLE IF NOT EXISTS`).
pub const MIGRATION_V1: &str = r#"
PRAGMA journal_mode=WAL;
CREATE TABLE IF NOT EXISTS accounts (
  id TEXT PRIMARY KEY,
  phone_hint TEXT NOT NULL DEFAULT '',
  session_blob_enc BLOB,
  is_premium INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS channels (
  id TEXT PRIMARY KEY,
  account_id TEXT NOT NULL,
  tg_channel_id INTEGER NOT NULL,
  access_hash_enc BLOB,
  title TEXT NOT NULL DEFAULT '',
  is_default INTEGER NOT NULL DEFAULT 0,
  kind TEXT NOT NULL DEFAULT 'channel'
);
CREATE TABLE IF NOT EXISTS bots (
  id INTEGER PRIMARY KEY,
  token_enc BLOB,
  username TEXT NOT NULL DEFAULT '',
  status TEXT NOT NULL DEFAULT 'active',
  cooldown_until INTEGER NOT NULL DEFAULT 0,
  ok_count INTEGER NOT NULL DEFAULT 0,
  fail_count INTEGER NOT NULL DEFAULT 0,
  ewma_latency_ms REAL NOT NULL DEFAULT 100.0,
  disabled_reason TEXT
);
CREATE TABLE IF NOT EXISTS folders (
  id TEXT PRIMARY KEY,
  parent_id TEXT,
  name TEXT NOT NULL,
  auto_rule TEXT,
  hlc TEXT NOT NULL DEFAULT '',
  deleted INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS files (
  id TEXT PRIMARY KEY,
  folder_id TEXT,
  name TEXT NOT NULL,
  size INTEGER NOT NULL,
  mime TEXT NOT NULL DEFAULT '',
  sha256 TEXT NOT NULL DEFAULT '',
  enc_key_id TEXT,
  state TEXT NOT NULL DEFAULT 'pending',
  hlc TEXT NOT NULL DEFAULT '',
  deleted INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS parts (
  id TEXT PRIMARY KEY,
  file_id TEXT NOT NULL,
  idx INTEGER NOT NULL,
  size INTEGER NOT NULL,
  sha256 TEXT NOT NULL DEFAULT '',
  channel_id TEXT,
  message_id INTEGER,
  tg_file_id TEXT,
  bot_id INTEGER,
  state TEXT NOT NULL DEFAULT 'pending'
);
CREATE TABLE IF NOT EXISTS jobs (
  id TEXT PRIMARY KEY,
  kind TEXT NOT NULL,
  state TEXT NOT NULL DEFAULT 'waiting',
  priority INTEGER NOT NULL DEFAULT 0,
  src_uri TEXT,
  dest_folder_id TEXT,
  progress_bytes INTEGER NOT NULL DEFAULT 0,
  total_bytes INTEGER NOT NULL DEFAULT 0,
  error TEXT,
  cooldown_until INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL DEFAULT 0,
  updated_at INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS job_parts (
  job_id TEXT NOT NULL,
  part_idx INTEGER NOT NULL,
  state TEXT NOT NULL DEFAULT 'pending',
  attempts INTEGER NOT NULL DEFAULT 0,
  last_error TEXT,
  bot_id INTEGER,
  PRIMARY KEY (job_id, part_idx)
);
CREATE TABLE IF NOT EXISTS oplog (
  hlc TEXT PRIMARY KEY,
  device_id TEXT NOT NULL,
  op_kind TEXT NOT NULL,
  payload TEXT NOT NULL,
  synced INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS sync_mappings (
  id TEXT PRIMARY KEY,
  local_tree_uri TEXT NOT NULL,
  channel_id TEXT NOT NULL,
  remote_folder_id TEXT,
  enabled INTEGER NOT NULL DEFAULT 0,
  encrypted INTEGER NOT NULL DEFAULT 0,
  last_synced_state_blob BLOB
);
CREATE TABLE IF NOT EXISTS sync_state (
  mapping_id TEXT NOT NULL,
  path TEXT NOT NULL,
  local_sig TEXT NOT NULL DEFAULT '',
  remote_sig TEXT NOT NULL DEFAULT '',
  base_sig TEXT NOT NULL DEFAULT '',
  status TEXT NOT NULL DEFAULT 'synced',
  PRIMARY KEY (mapping_id, path)
);
CREATE TABLE IF NOT EXISTS cache_entries (
  key TEXT PRIMARY KEY,
  kind TEXT NOT NULL,
  size INTEGER NOT NULL DEFAULT 0,
  last_access INTEGER NOT NULL DEFAULT 0,
  path TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS settings (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_files_folder ON files(folder_id);
CREATE INDEX IF NOT EXISTS idx_files_sha ON files(sha256);
CREATE INDEX IF NOT EXISTS idx_files_state ON files(state);
CREATE INDEX IF NOT EXISTS idx_parts_file ON parts(file_id);
CREATE INDEX IF NOT EXISTS idx_jobs_state ON jobs(state);
"#;

/// Open (or create) a SQLite database at `path` and apply migrations.
pub fn open(path: &str) -> CoreResult<Connection> {
    let conn = Connection::open(path).map_err(|e| CoreError::InvalidArgument(e.to_string()))?;
    migrate(&conn)?;
    Ok(conn)
}

/// Open an in-memory database (tests).
pub fn open_in_memory() -> CoreResult<Connection> {
    let conn = Connection::open_in_memory()
        .map_err(|e| CoreError::InvalidArgument(e.to_string()))?;
    migrate(&conn)?;
    Ok(conn)
}

/// Apply all migrations up to [`SCHEMA_VERSION`].
pub fn migrate(conn: &Connection) -> CoreResult<()> {
    conn.execute_batch(MIGRATION_V1)
        .map_err(|e| CoreError::InvalidArgument(e.to_string()))?;
    let v: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(|e| CoreError::InvalidArgument(e.to_string()))?;
    if v < SCHEMA_VERSION {
        conn.execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION};"))
            .map_err(|e| CoreError::InvalidArgument(e.to_string()))?;
    }
    Ok(())
}

/// Current schema version of a connection.
pub fn schema_version(conn: &Connection) -> SqlResult<i64> {
    conn.query_row("PRAGMA user_version", [], |r| r.get(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrate_creates_tables() {
        let conn = open_in_memory().unwrap();
        assert_eq!(schema_version(&conn).unwrap(), SCHEMA_VERSION);
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(count >= 13);
    }

    #[test]
    fn migrate_is_idempotent() {
        let conn = open_in_memory().unwrap();
        migrate(&conn).unwrap();
        migrate(&conn).unwrap();
    }
}
