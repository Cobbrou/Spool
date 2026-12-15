//! Persistent SQLite sync queue (`sync.db`, STO-08, `docs/storage.md` §4).
//!
//! Survives daemon and PC restarts, deduplicates `(clip_id, backend_id)` pairs,
//! tracks exponential backoff on transient failures, and records verified
//! remote copies so local retention (`LIB-07`) knows which clips are safely
//! backed up.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use jiff::Timestamp;
use rusqlite::{Connection, OptionalExtension, params};
use rusqlite_migration::{M, Migrations};
use serde::{Deserialize, Serialize};

use crate::StorageError;

const MIGRATIONS: &[M<'static>] = &[M::up(
    "CREATE TABLE sync_jobs (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        clip_id TEXT NOT NULL,
        backend_id TEXT NOT NULL,
        local_media_path TEXT NOT NULL,
        local_sidecar_path TEXT NOT NULL,
        local_thumbnail_path TEXT,
        remote_media_path TEXT NOT NULL,
        remote_sidecar_path TEXT NOT NULL,
        remote_thumbnail_path TEXT,
        status TEXT NOT NULL,
        attempts INTEGER NOT NULL DEFAULT 0,
        next_attempt_at INTEGER NOT NULL DEFAULT 0,
        last_error TEXT,
        sha256 TEXT,
        size_bytes INTEGER,
        etag TEXT,
        created_at INTEGER NOT NULL,
        updated_at INTEGER NOT NULL,
        synced_at INTEGER,
        UNIQUE(clip_id, backend_id)
    );
    CREATE INDEX idx_sync_jobs_status_next ON sync_jobs(status, next_attempt_at);
    CREATE INDEX idx_sync_jobs_clip_id ON sync_jobs(clip_id);",
)];

/// Lifecycle state of a clip on a specific remote backend (`docs/storage.md` §4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncState {
    Queued,
    Uploading,
    Synced,
    Failed,
    RemoteOnly,
}

impl SyncState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Uploading => "uploading",
            Self::Synced => "synced",
            Self::Failed => "failed",
            Self::RemoteOnly => "remote_only",
        }
    }

    fn parse(s: &str) -> Self {
        match s {
            "uploading" => Self::Uploading,
            "synced" => Self::Synced,
            "failed" => Self::Failed,
            "remote_only" => Self::RemoteOnly,
            _ => Self::Queued,
        }
    }
}

/// Request to enqueue a clip for upload to a backend.
#[derive(Clone, Debug)]
pub struct EnqueueRequest {
    pub clip_id: String,
    pub backend_id: String,
    pub local_media_path: PathBuf,
    pub local_sidecar_path: PathBuf,
    pub local_thumbnail_path: Option<PathBuf>,
    pub remote_media_path: String,
    pub remote_sidecar_path: String,
    pub remote_thumbnail_path: Option<String>,
}

/// A persisted row in the sync queue.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncJob {
    pub id: i64,
    pub clip_id: String,
    pub backend_id: String,
    pub local_media_path: PathBuf,
    pub local_sidecar_path: PathBuf,
    pub local_thumbnail_path: Option<PathBuf>,
    pub remote_media_path: String,
    pub remote_sidecar_path: String,
    pub remote_thumbnail_path: Option<String>,
    pub status: SyncState,
    pub attempts: u32,
    pub next_attempt_at: i64,
    pub last_error: Option<String>,
    pub sha256: Option<String>,
    pub size_bytes: Option<u64>,
    pub etag: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub synced_at: Option<i64>,
}

/// Aggregate counters for UI/CLI status display.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueSummary {
    pub queued: u64,
    pub uploading: u64,
    pub synced: u64,
    pub failed: u64,
    pub remote_only: u64,
}

/// Thread-safe handle to the persistent SQLite sync queue.
pub struct SyncQueue {
    conn: Mutex<Connection>,
}

impl SyncQueue {
    /// Opens or creates the SQLite sync database at `path` (WAL mode, 5 s busy timeout).
    pub fn open(path: &Path) -> Result<Self, StorageError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|source| StorageError::Io {
                path: parent.to_owned(),
                source,
            })?;
        }
        let mut conn = Connection::open(path)?;
        configure_connection(&mut conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// Opens an in-memory SQLite sync queue (for tests).
    pub fn in_memory() -> Result<Self, StorageError> {
        let mut conn = Connection::open_in_memory()?;
        configure_connection(&mut conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Connection>, StorageError> {
        self.conn.lock().map_err(|e| StorageError::Backend {
            backend: "sync-queue".into(),
            message: format!("database mutex poisoned: {e}"),
        })
    }

    /// Resets any `Uploading` rows left behind by a crash or restart back to `Queued`.
    pub fn recover_interrupted(&self) -> Result<usize, StorageError> {
        let now = Timestamp::now().as_second();
        let conn = self.lock()?;
        let changed = conn.execute(
            "UPDATE sync_jobs
             SET status = 'queued', next_attempt_at = ?1, updated_at = ?1
             WHERE status = 'uploading'",
            params![now],
        )?;
        Ok(changed)
    }

    /// Enqueues a clip for upload if no job for `(clip_id, backend_id)` exists yet.
    /// Returns `true` if a new job was inserted, `false` if it was already present.
    pub fn enqueue(&self, req: &EnqueueRequest) -> Result<bool, StorageError> {
        let now = Timestamp::now().as_second();
        let conn = self.lock()?;
        let inserted = conn.execute(
            "INSERT OR IGNORE INTO sync_jobs (
                clip_id, backend_id,
                local_media_path, local_sidecar_path, local_thumbnail_path,
                remote_media_path, remote_sidecar_path, remote_thumbnail_path,
                status, attempts, next_attempt_at, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'queued', 0, ?9, ?9, ?9)",
            params![
                req.clip_id,
                req.backend_id,
                req.local_media_path.to_string_lossy().as_ref(),
                req.local_sidecar_path.to_string_lossy().as_ref(),
                req.local_thumbnail_path
                    .as_ref()
                    .map(|p| p.to_string_lossy().into_owned()),
                req.remote_media_path,
                req.remote_sidecar_path,
                req.remote_thumbnail_path,
                now,
            ],
        )?;
        Ok(inserted > 0)
    }

    /// Atomically claims the oldest due `Queued` job (where `next_attempt_at <= now_unix`)
    /// and transitions it to `Uploading`.
    pub fn claim_next(&self, now_unix: i64) -> Result<Option<SyncJob>, StorageError> {
        let mut conn = self.lock()?;
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let job = tx
            .query_row(
                "SELECT id, clip_id, backend_id,
                        local_media_path, local_sidecar_path, local_thumbnail_path,
                        remote_media_path, remote_sidecar_path, remote_thumbnail_path,
                        status, attempts, next_attempt_at, last_error,
                        sha256, size_bytes, etag, created_at, updated_at, synced_at
                 FROM sync_jobs
                 WHERE status = 'queued' AND next_attempt_at <= ?1
                 ORDER BY next_attempt_at ASC, id ASC
                 LIMIT 1",
                params![now_unix],
                row_to_job,
            )
            .optional()?;

        let Some(mut job) = job else {
            tx.commit()?;
            return Ok(None);
        };

        tx.execute(
            "UPDATE sync_jobs SET status = 'uploading', updated_at = ?1 WHERE id = ?2",
            params![now_unix, job.id],
        )?;
        tx.commit()?;

        job.status = SyncState::Uploading;
        job.updated_at = now_unix;
        Ok(Some(job))
    }

    /// Marks a job as verified and `Synced`.
    pub fn mark_synced(
        &self,
        job_id: i64,
        sha256: &str,
        size_bytes: u64,
        etag: Option<&str>,
    ) -> Result<(), StorageError> {
        let now = Timestamp::now().as_second();
        let conn = self.lock()?;
        conn.execute(
            "UPDATE sync_jobs
             SET status = 'synced',
                 last_error = NULL,
                 sha256 = ?1,
                 size_bytes = ?2,
                 etag = ?3,
                 updated_at = ?4,
                 synced_at = ?4
             WHERE id = ?5",
            params![
                sha256,
                i64::try_from(size_bytes).unwrap_or(i64::MAX),
                etag,
                now,
                job_id,
            ],
        )?;
        Ok(())
    }

    /// Re-queues a job after a transient failure with exponential backoff and jitter.
    pub fn mark_retry(
        &self,
        job_id: i64,
        error: &str,
        now_unix: i64,
        base_backoff: Duration,
    ) -> Result<i64, StorageError> {
        let conn = self.lock()?;
        let attempts: u32 = conn.query_row(
            "SELECT attempts FROM sync_jobs WHERE id = ?1",
            params![job_id],
            |r| r.get(0),
        )?;
        let next_attempts = attempts.saturating_add(1);
        let delay_secs = compute_backoff_secs(base_backoff, next_attempts, job_id);
        let next_at = now_unix.saturating_add(delay_secs);
        conn.execute(
            "UPDATE sync_jobs
             SET status = 'queued',
                 attempts = ?1,
                 next_attempt_at = ?2,
                 last_error = ?3,
                 updated_at = ?4
             WHERE id = ?5",
            params![next_attempts, next_at, error, now_unix, job_id],
        )?;
        Ok(next_at)
    }

    /// Transitions a job to `Failed` after a permanent error (quota, auth, missing file).
    pub fn mark_failed(&self, job_id: i64, error: &str) -> Result<(), StorageError> {
        let now = Timestamp::now().as_second();
        let conn = self.lock()?;
        conn.execute(
            "UPDATE sync_jobs
             SET status = 'failed',
                 attempts = attempts + 1,
                 last_error = ?1,
                 updated_at = ?2
             WHERE id = ?3",
            params![error, now, job_id],
        )?;
        Ok(())
    }

    /// Re-queues failed jobs (for one clip, or all failed jobs when `clip_id` is `None`).
    pub fn retry_failed(&self, clip_id: Option<&str>) -> Result<usize, StorageError> {
        let now = Timestamp::now().as_second();
        let conn = self.lock()?;
        let changed = match clip_id {
            Some(id) => conn.execute(
                "UPDATE sync_jobs
                 SET status = 'queued', next_attempt_at = ?1, last_error = NULL, updated_at = ?1
                 WHERE status = 'failed' AND clip_id = ?2",
                params![now, id],
            )?,
            None => conn.execute(
                "UPDATE sync_jobs
                 SET status = 'queued', next_attempt_at = ?1, last_error = NULL, updated_at = ?1
                 WHERE status = 'failed'",
                params![now],
            )?,
        };
        Ok(changed)
    }

    /// Marks a synced clip as `RemoteOnly` after local retention deletes the local copy.
    pub fn mark_remote_only(&self, clip_id: &str) -> Result<usize, StorageError> {
        let now = Timestamp::now().as_second();
        let conn = self.lock()?;
        let changed = conn.execute(
            "UPDATE sync_jobs
             SET status = 'remote_only', updated_at = ?1
             WHERE clip_id = ?2 AND status = 'synced'",
            params![now, clip_id],
        )?;
        Ok(changed)
    }

    /// Returns `true` if `clip_id` has at least one verified remote copy (`Synced` or `RemoteOnly`).
    pub fn is_synced(&self, clip_id: &str) -> Result<bool, StorageError> {
        let conn = self.lock()?;
        let exists: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM sync_jobs
                 WHERE clip_id = ?1 AND status IN ('synced', 'remote_only')
                 LIMIT 1",
                params![clip_id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(exists.is_some())
    }

    /// Returns the set of all clip IDs that have at least one verified remote copy.
    pub fn synced_clip_ids(&self) -> Result<HashSet<String>, StorageError> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT DISTINCT clip_id FROM sync_jobs WHERE status IN ('synced', 'remote_only')",
        )?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut out = HashSet::new();
        for row in rows {
            out.insert(row?);
        }
        Ok(out)
    }

    /// Returns the first `Synced` job for `clip_id` (optionally restricted to
    /// `backend_id`), using `idx_sync_jobs_clip_id` instead of scanning all jobs.
    pub fn find_synced_for_clip(
        &self,
        clip_id: &str,
        backend_id: Option<&str>,
    ) -> Result<Option<SyncJob>, StorageError> {
        let conn = self.lock()?;
        let job = match backend_id {
            Some(backend) => conn
                .query_row(
                    "SELECT id, clip_id, backend_id,
                            local_media_path, local_sidecar_path, local_thumbnail_path,
                            remote_media_path, remote_sidecar_path, remote_thumbnail_path,
                            status, attempts, next_attempt_at, last_error,
                            sha256, size_bytes, etag, created_at, updated_at, synced_at
                     FROM sync_jobs
                     WHERE clip_id = ?1 AND backend_id = ?2 AND status = 'synced'
                     ORDER BY id ASC
                     LIMIT 1",
                    params![clip_id, backend],
                    row_to_job,
                )
                .optional()?,
            None => conn
                .query_row(
                    "SELECT id, clip_id, backend_id,
                            local_media_path, local_sidecar_path, local_thumbnail_path,
                            remote_media_path, remote_sidecar_path, remote_thumbnail_path,
                            status, attempts, next_attempt_at, last_error,
                            sha256, size_bytes, etag, created_at, updated_at, synced_at
                     FROM sync_jobs
                     WHERE clip_id = ?1 AND status = 'synced'
                     ORDER BY id ASC
                     LIMIT 1",
                    params![clip_id],
                    row_to_job,
                )
                .optional()?,
        };
        Ok(job)
    }

    /// Returns all `Synced` jobs for `clip_id`, ordered by insertion (`id ASC`).
    pub fn find_all_synced_for_clip(&self, clip_id: &str) -> Result<Vec<SyncJob>, StorageError> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT id, clip_id, backend_id,
                    local_media_path, local_sidecar_path, local_thumbnail_path,
                    remote_media_path, remote_sidecar_path, remote_thumbnail_path,
                    status, attempts, next_attempt_at, last_error,
                    sha256, size_bytes, etag, created_at, updated_at, synced_at
             FROM sync_jobs
             WHERE clip_id = ?1 AND status = 'synced'
             ORDER BY id ASC",
        )?;
        let rows = stmt.query_map(params![clip_id], row_to_job)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Lists all sync jobs for `clip_id` across every destination, ordered by `backend_id ASC`.
    pub fn list_for_clip(&self, clip_id: &str) -> Result<Vec<SyncJob>, StorageError> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT id, clip_id, backend_id,
                    local_media_path, local_sidecar_path, local_thumbnail_path,
                    remote_media_path, remote_sidecar_path, remote_thumbnail_path,
                    status, attempts, next_attempt_at, last_error,
                    sha256, size_bytes, etag, created_at, updated_at, synced_at
             FROM sync_jobs
             WHERE clip_id = ?1
             ORDER BY backend_id ASC, id ASC",
        )?;
        let rows = stmt.query_map(params![clip_id], row_to_job)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Returns aggregate counts by status grouped per backend (`backend_id ASC`).
    pub fn summary_by_backend(&self) -> Result<Vec<(String, QueueSummary)>, StorageError> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT backend_id, status, COUNT(*)
             FROM sync_jobs
             GROUP BY backend_id, status
             ORDER BY backend_id ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?;
        let mut by_backend: std::collections::BTreeMap<String, QueueSummary> =
            std::collections::BTreeMap::new();
        for row in rows {
            let (backend_id, status, count) = row?;
            let count = u64::try_from(count).unwrap_or(0);
            let entry = by_backend.entry(backend_id).or_default();
            match SyncState::parse(&status) {
                SyncState::Queued => entry.queued = count,
                SyncState::Uploading => entry.uploading = count,
                SyncState::Synced => entry.synced = count,
                SyncState::Failed => entry.failed = count,
                SyncState::RemoteOnly => entry.remote_only = count,
            }
        }
        Ok(by_backend.into_iter().collect())
    }

    /// Lists all jobs, optionally filtered by state.
    pub fn list(&self, state: Option<SyncState>) -> Result<Vec<SyncJob>, StorageError> {
        let conn = self.lock()?;
        let mut out = Vec::new();
        match state {
            Some(st) => {
                let mut stmt = conn.prepare(
                    "SELECT id, clip_id, backend_id,
                            local_media_path, local_sidecar_path, local_thumbnail_path,
                            remote_media_path, remote_sidecar_path, remote_thumbnail_path,
                            status, attempts, next_attempt_at, last_error,
                            sha256, size_bytes, etag, created_at, updated_at, synced_at
                     FROM sync_jobs WHERE status = ?1 ORDER BY id ASC",
                )?;
                let rows = stmt.query_map(params![st.as_str()], row_to_job)?;
                for row in rows {
                    out.push(row?);
                }
            }
            None => {
                let mut stmt = conn.prepare(
                    "SELECT id, clip_id, backend_id,
                            local_media_path, local_sidecar_path, local_thumbnail_path,
                            remote_media_path, remote_sidecar_path, remote_thumbnail_path,
                            status, attempts, next_attempt_at, last_error,
                            sha256, size_bytes, etag, created_at, updated_at, synced_at
                     FROM sync_jobs ORDER BY id ASC",
                )?;
                let rows = stmt.query_map([], row_to_job)?;
                for row in rows {
                    out.push(row?);
                }
            }
        }
        Ok(out)
    }

    /// Returns aggregate counts by status.
    pub fn summary(&self) -> Result<QueueSummary, StorageError> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare("SELECT status, COUNT(*) FROM sync_jobs GROUP BY status")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        let mut summary = QueueSummary::default();
        for row in rows {
            let (status, count) = row?;
            let count = u64::try_from(count).unwrap_or(0);
            match SyncState::parse(&status) {
                SyncState::Queued => summary.queued = count,
                SyncState::Uploading => summary.uploading = count,
                SyncState::Synced => summary.synced = count,
                SyncState::Failed => summary.failed = count,
                SyncState::RemoteOnly => summary.remote_only = count,
            }
        }
        Ok(summary)
    }

    /// Earliest `next_attempt_at` timestamp among currently `Queued` jobs.
    pub fn next_due_at(&self) -> Result<Option<i64>, StorageError> {
        let conn = self.lock()?;
        let next: Option<i64> = conn
            .query_row(
                "SELECT MIN(next_attempt_at) FROM sync_jobs WHERE status = 'queued'",
                [],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        Ok(next)
    }
}

fn configure_connection(conn: &mut Connection) -> Result<(), StorageError> {
    conn.busy_timeout(Duration::from_secs(5))?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    Migrations::from_slice(MIGRATIONS)
        .to_latest(conn)
        .map_err(|e| StorageError::Migration(e.to_string()))?;
    Ok(())
}

fn compute_backoff_secs(base: Duration, attempts: u32, salt: i64) -> i64 {
    let base_secs = base.as_secs();
    if base_secs == 0 {
        return 0;
    }
    let exp = attempts.saturating_sub(1).min(10);
    let raw = base_secs.saturating_mul(1u64 << exp).min(3600);
    // Deterministic jitter in [0, raw / 4] to avoid thundering-herd retries.
    let jitter_max = (raw / 4).max(1);
    let jitter =
        (salt.unsigned_abs().wrapping_mul(2_654_435_761) ^ u64::from(attempts)) % jitter_max;
    i64::try_from(raw.saturating_add(jitter)).unwrap_or(3600)
}

fn row_to_job(row: &rusqlite::Row<'_>) -> rusqlite::Result<SyncJob> {
    let local_media: String = row.get(3)?;
    let local_sidecar: String = row.get(4)?;
    let local_thumb: Option<String> = row.get(5)?;
    let status: String = row.get(9)?;
    let size_bytes: Option<i64> = row.get(14)?;
    Ok(SyncJob {
        id: row.get(0)?,
        clip_id: row.get(1)?,
        backend_id: row.get(2)?,
        local_media_path: PathBuf::from(local_media),
        local_sidecar_path: PathBuf::from(local_sidecar),
        local_thumbnail_path: local_thumb.map(PathBuf::from),
        remote_media_path: row.get(6)?,
        remote_sidecar_path: row.get(7)?,
        remote_thumbnail_path: row.get(8)?,
        status: SyncState::parse(&status),
        attempts: row.get(10)?,
        next_attempt_at: row.get(11)?,
        last_error: row.get(12)?,
        sha256: row.get(13)?,
        size_bytes: size_bytes.and_then(|v| u64::try_from(v).ok()),
        etag: row.get(15)?,
        created_at: row.get(16)?,
        updated_at: row.get(17)?,
        synced_at: row.get(18)?,
    })
}
