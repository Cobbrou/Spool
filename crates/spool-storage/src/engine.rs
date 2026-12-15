//! Asynchronous sync engine (STO-08, STO-09, LIB-08, `docs/storage.md` §4).
//!
//! Runs on a `tokio` runtime outside the capture critical path:
//! - pauses uploads while a game is in the foreground (`pause_while_gaming`),
//! - bounds concurrency (`max_concurrent_uploads`) and bandwidth (`bandwidth_limit_kbps`),
//! - uploads media + portable `.spool.json` sidecar (with SHA-256) + optional thumbnail,
//! - verifies remote size before marking a clip `Synced`,
//! - supports rebuilding a remote library from `.spool.json` sidecars (`LIB-08`).

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use jiff::Timestamp;
use spool_core::config::{Config, SyncSettings};
use spool_library::Sidecar;
use tokio::sync::{Notify, Semaphore, watch};
use tracing::{debug, info, warn};

use crate::StorageError;
use crate::backend::{ProgressSink, StorageBackend, UploadOptions, sha256_file};
use crate::layout::{media_path_from_remote_sidecar, normalize_prefix, remote_paths};
use crate::queue::{EnqueueRequest, SyncJob, SyncQueue};
use crate::rules::target_backends;

/// Default initial backoff after a transient failure.
const DEFAULT_BASE_BACKOFF: Duration = Duration::from_secs(5);

/// A clip discovered on a remote backend during library rebuild (`LIB-08`).
#[derive(Clone, Debug, PartialEq)]
pub struct RemoteClipRecord {
    pub backend_id: String,
    pub remote_media_path: String,
    pub remote_sidecar_path: String,
    pub sidecar: Sidecar,
}

/// Asynchronous external-storage sync engine.
pub struct SyncEngine {
    queue: Arc<SyncQueue>,
    backends: HashMap<String, Arc<dyn StorageBackend>>,
    settings: SyncSettings,
    in_game: watch::Receiver<bool>,
    wakeup: Arc<Notify>,
    base_backoff: Duration,
}

impl SyncEngine {
    pub fn new(
        queue: Arc<SyncQueue>,
        backends: impl IntoIterator<Item = Arc<dyn StorageBackend>>,
        settings: SyncSettings,
        in_game: watch::Receiver<bool>,
    ) -> Self {
        let map = backends
            .into_iter()
            .map(|b| (b.id().to_owned(), b))
            .collect();
        Self {
            queue,
            backends: map,
            settings,
            in_game,
            wakeup: Arc::new(Notify::new()),
            base_backoff: DEFAULT_BASE_BACKOFF,
        }
    }

    /// Overrides the base retry backoff (primarily for fast unit/stress tests).
    pub fn with_base_backoff(mut self, base_backoff: Duration) -> Self {
        self.base_backoff = base_backoff;
        self
    }

    /// Returns a handle to the underlying persistent sync queue.
    pub fn queue(&self) -> &Arc<SyncQueue> {
        &self.queue
    }

    /// Returns `true` when uploads are currently paused because a game is active.
    pub fn is_paused_for_game(&self) -> bool {
        self.settings.pause_while_gaming && *self.in_game.borrow()
    }

    /// Evaluates `config`'s sync rules for `sidecar` and enqueues upload jobs
    /// for every matching enabled backend that is registered in this engine.
    pub fn enqueue_matching(
        &self,
        config: &Config,
        sidecar: &Sidecar,
        local_media_path: &Path,
        local_sidecar_path: &Path,
        local_thumbnail_path: Option<&Path>,
    ) -> Result<usize, StorageError> {
        let targets = target_backends(config, sidecar);
        let mut count = 0;
        for backend_id in targets {
            if self.enqueue_for_backend(
                &backend_id,
                sidecar,
                local_media_path,
                local_sidecar_path,
                local_thumbnail_path,
            )? {
                count += 1;
            }
        }
        Ok(count)
    }

    /// Enqueues a single clip for upload to `backend_id`. Returns `true` if a
    /// new job was created (deduplicated per `(clip_id, backend_id)`).
    pub fn enqueue_for_backend(
        &self,
        backend_id: &str,
        sidecar: &Sidecar,
        local_media_path: &Path,
        local_sidecar_path: &Path,
        local_thumbnail_path: Option<&Path>,
    ) -> Result<bool, StorageError> {
        let Some(backend) = self.backends.get(backend_id) else {
            return Err(StorageError::Config {
                backend: backend_id.to_owned(),
                message: "backend is not registered in the sync engine".into(),
            });
        };
        let remote = remote_paths(backend.root(), sidecar, local_media_path);
        let inserted = self.queue.enqueue(&EnqueueRequest {
            clip_id: sidecar.id.clone(),
            backend_id: backend_id.to_owned(),
            local_media_path: local_media_path.to_owned(),
            local_sidecar_path: local_sidecar_path.to_owned(),
            local_thumbnail_path: local_thumbnail_path.map(Path::to_owned),
            remote_media_path: remote.media,
            remote_sidecar_path: remote.sidecar,
            remote_thumbnail_path: local_thumbnail_path.map(|_| remote.thumbnail),
        })?;
        if inserted {
            self.wakeup.notify_one();
        }
        Ok(inserted)
    }

    /// Claims and executes at most one due upload job. Returns `Ok(true)` if a
    /// job was processed, `Ok(false)` if paused for a game or nothing is due.
    pub async fn process_one(&self, progress: Option<ProgressSink>) -> Result<bool, StorageError> {
        if self.is_paused_for_game() {
            debug!("sync engine paused while a game is in the foreground");
            return Ok(false);
        }
        let now = Timestamp::now().as_second();
        let queue = self.queue.clone();
        let claimed = tokio::task::spawn_blocking(move || queue.claim_next(now))
            .await
            .map_err(|e| StorageError::Backend {
                backend: "sync-queue".into(),
                message: e.to_string(),
            })??;
        let Some(job) = claimed else {
            return Ok(false);
        };
        self.execute_job(job, progress).await;
        Ok(true)
    }

    /// Processes all currently due jobs using up to `max_concurrent_uploads`
    /// concurrent tasks, stopping immediately if a game starts.
    pub async fn drain_due(&self) -> Result<usize, StorageError> {
        let (_tx, mut rx) = watch::channel(false);
        self.drain_due_until(&mut rx).await
    }

    /// Like [`Self::drain_due`], but stops claiming new jobs and aborts
    /// in-flight upload tasks immediately when `shutdown` becomes `true`.
    async fn drain_due_until(
        &self,
        shutdown: &mut watch::Receiver<bool>,
    ) -> Result<usize, StorageError> {
        if self.is_paused_for_game() || *shutdown.borrow() {
            return Ok(0);
        }
        let concurrency = self.settings.max_concurrent_uploads.get() as usize;
        let sem = Arc::new(Semaphore::new(concurrency));
        let mut handles = Vec::new();

        loop {
            if self.is_paused_for_game() || *shutdown.borrow() {
                break;
            }
            let permit = tokio::select! {
                biased;
                _ = shutdown.changed() => {
                    if *shutdown.borrow() {
                        break;
                    }
                    continue;
                }
                res = sem.clone().acquire_owned() => match res {
                    Ok(p) => p,
                    Err(_) => break,
                },
            };
            if *shutdown.borrow() {
                drop(permit);
                break;
            }
            let now = Timestamp::now().as_second();
            let q = self.queue.clone();
            let claimed = tokio::task::spawn_blocking(move || q.claim_next(now))
                .await
                .map_err(|e| StorageError::Backend {
                    backend: "sync-queue".into(),
                    message: e.to_string(),
                })??;
            let Some(job) = claimed else {
                drop(permit);
                break;
            };
            let queue = self.queue.clone();
            let backend = self.backends.get(&job.backend_id).cloned();
            let bandwidth = self.settings.bandwidth_limit_kbps.map(|v| v.get());
            let base_backoff = self.base_backoff;
            handles.push(tokio::spawn(async move {
                execute_job_inner(&queue, backend, job, bandwidth, base_backoff, None).await;
                drop(permit);
            }));
        }

        let processed = handles.len();
        if *shutdown.borrow() {
            for handle in &handles {
                handle.abort();
            }
            return Ok(processed);
        }
        let mut iter = handles.into_iter();
        while let Some(handle) = iter.next() {
            let abort_handle = handle.abort_handle();
            tokio::select! {
                biased;
                _ = shutdown.changed() => {
                    if *shutdown.borrow() {
                        abort_handle.abort();
                        for remaining in iter {
                            remaining.abort();
                        }
                        break;
                    }
                }
                _ = handle => {}
            }
        }
        Ok(processed)
    }

    /// Runs the background sync loop until `shutdown` becomes `true`.
    pub async fn run_loop(&self, mut shutdown: watch::Receiver<bool>) {
        let q = self.queue.clone();
        match tokio::task::spawn_blocking(move || q.recover_interrupted()).await {
            Ok(Ok(_)) => {}
            Ok(Err(e)) => warn!("sync: failed to recover interrupted jobs: {e}"),
            Err(e) => warn!("sync: failed to recover interrupted jobs: {e}"),
        }
        let mut in_game = self.in_game.clone();

        loop {
            if *shutdown.borrow() {
                break;
            }
            if !self.is_paused_for_game() {
                if let Err(e) = self.drain_due_until(&mut shutdown).await {
                    warn!("sync: error draining due jobs: {e}");
                }
                if *shutdown.borrow() {
                    break;
                }
            }

            let sleep_dur = if self.is_paused_for_game() {
                None
            } else {
                let q = self.queue.clone();
                let next_due = tokio::task::spawn_blocking(move || q.next_due_at())
                    .await
                    .ok()
                    .and_then(Result::ok);
                match next_due {
                    Some(Some(due_at)) => {
                        let now = Timestamp::now().as_second();
                        let wait = due_at.saturating_sub(now).max(0);
                        Some(Duration::from_secs(
                            u64::try_from(wait).unwrap_or(5).clamp(1, 60),
                        ))
                    }
                    Some(None) => None,
                    None => Some(Duration::from_secs(30)),
                }
            };

            let timer = async {
                match sleep_dur {
                    Some(dur) => tokio::time::sleep(dur).await,
                    None => std::future::pending().await,
                }
            };

            tokio::select! {
                _ = shutdown.changed() => {
                    if *shutdown.borrow() {
                        break;
                    }
                }
                _ = in_game.changed() => {}
                _ = self.wakeup.notified() => {}
                _ = timer => {}
            }
        }
    }

    async fn execute_job(&self, job: SyncJob, progress: Option<ProgressSink>) {
        let backend = self.backends.get(&job.backend_id).cloned();
        let bandwidth = self.settings.bandwidth_limit_kbps.map(|v| v.get());
        execute_job_inner(
            &self.queue,
            backend,
            job,
            bandwidth,
            self.base_backoff,
            progress,
        )
        .await;
    }
}

async fn execute_job_inner(
    queue: &Arc<SyncQueue>,
    backend: Option<Arc<dyn StorageBackend>>,
    job: SyncJob,
    bandwidth_limit_kbps: Option<u32>,
    base_backoff: Duration,
    progress: Option<ProgressSink>,
) {
    let Some(backend) = backend else {
        let q = Arc::clone(queue);
        let job_id = job.id;
        let _ = tokio::task::spawn_blocking(move || {
            let _ = q.mark_failed(job_id, "backend is no longer configured");
        })
        .await;
        return;
    };

    match upload_and_verify(backend.as_ref(), &job, bandwidth_limit_kbps, progress).await {
        Ok((sha256, size_bytes, etag)) => {
            let q = Arc::clone(queue);
            let job_id = job.id;
            let mark = tokio::task::spawn_blocking(move || {
                q.mark_synced(job_id, &sha256, size_bytes, etag.as_deref())
            })
            .await;
            match mark {
                Ok(Ok(())) => {
                    info!(
                        clip_id = %job.clip_id,
                        backend = %job.backend_id,
                        remote = %job.remote_media_path,
                        size_bytes,
                        "sync: clip uploaded and verified"
                    );
                }
                Ok(Err(e)) => {
                    warn!(
                        "sync: uploaded {} but failed to mark synced: {e}",
                        job.clip_id
                    );
                }
                Err(e) => {
                    warn!(
                        "sync: uploaded {} but failed to mark synced: {e}",
                        job.clip_id
                    );
                }
            }
        }
        Err(err) if err.is_transient() => {
            let now = Timestamp::now().as_second();
            let msg = err.to_string();
            let q = Arc::clone(queue);
            let job_id = job.id;
            let msg_clone = msg.clone();
            let retry = tokio::task::spawn_blocking(move || {
                q.mark_retry(job_id, &msg_clone, now, base_backoff)
            })
            .await;
            match retry {
                Ok(Ok(next_at)) => warn!(
                    clip_id = %job.clip_id,
                    backend = %job.backend_id,
                    next_at,
                    "sync: transient failure, scheduled retry: {msg}"
                ),
                Ok(Err(e)) => warn!("sync: failed to schedule retry for {}: {e}", job.clip_id),
                Err(e) => warn!("sync: failed to schedule retry for {}: {e}", job.clip_id),
            }
        }
        Err(err) => {
            let msg = err.to_string();
            warn!(
                clip_id = %job.clip_id,
                backend = %job.backend_id,
                "sync: permanent failure: {msg}"
            );
            let q = Arc::clone(queue);
            let job_id = job.id;
            let _ = tokio::task::spawn_blocking(move || {
                let _ = q.mark_failed(job_id, &msg);
            })
            .await;
        }
    }
}

async fn upload_and_verify(
    backend: &dyn StorageBackend,
    job: &SyncJob,
    bandwidth_limit_kbps: Option<u32>,
    progress: Option<ProgressSink>,
) -> Result<(String, u64, Option<String>), StorageError> {
    // 1. Read local byte length and stream the media file (computing SHA-256
    //    in the same single pass when supported by the backend).
    let local_size = tokio::fs::metadata(&job.local_media_path)
        .await
        .map_err(|source| StorageError::Io {
            path: job.local_media_path.clone(),
            source,
        })?
        .len();
    let content_type = if job.remote_media_path.ends_with(".png") {
        Some("image/png".to_owned())
    } else {
        Some("video/mp4".to_owned())
    };
    let stat = backend
        .upload_file(
            &job.local_media_path,
            &job.remote_media_path,
            UploadOptions {
                bandwidth_limit_kbps,
                progress,
                content_type,
            },
        )
        .await?;

    // 2. Verify uploaded size matches local file.
    if stat.size != local_size {
        return Err(StorageError::Verification {
            path: job.remote_media_path.clone(),
            reason: format!(
                "remote size {} bytes does not match local size {} bytes",
                stat.size, local_size
            ),
        });
    }

    let sha256 = match stat.sha256 {
        Some(hash) => hash,
        None => sha256_file(&job.local_media_path).await?.0,
    };

    // 3. Upload portable `.spool.json` sidecar with `sha256` populated.
    let sidecar_path = job.local_sidecar_path.clone();
    let mut sidecar = tokio::task::spawn_blocking(move || Sidecar::read(&sidecar_path))
        .await
        .map_err(|e| StorageError::Io {
            path: job.local_sidecar_path.clone(),
            source: std::io::Error::other(e.to_string()),
        })?
        .map_err(|e| StorageError::Io {
            path: job.local_sidecar_path.clone(),
            source: std::io::Error::other(e.to_string()),
        })?;
    sidecar.sha256 = Some(sha256.clone());
    let portable_json = sidecar
        .to_portable_json()
        .map_err(|e| StorageError::Backend {
            backend: job.backend_id.clone(),
            message: format!("failed to serialize portable sidecar: {e}"),
        })?;
    let sidecar_bytes = Bytes::from(portable_json);
    let sidecar_len = sidecar_bytes.len() as u64;
    let sidecar_stat = backend
        .upload_bytes(
            sidecar_bytes,
            &job.remote_sidecar_path,
            Some("application/json"),
        )
        .await?;
    if sidecar_stat.size != sidecar_len {
        return Err(StorageError::Verification {
            path: job.remote_sidecar_path.clone(),
            reason: format!(
                "remote sidecar size {} does not match {}",
                sidecar_stat.size, sidecar_len
            ),
        });
    }

    // 5. Upload optional thumbnail (best-effort if file exists).
    if let (Some(local_thumb), Some(remote_thumb)) =
        (&job.local_thumbnail_path, &job.remote_thumbnail_path)
        && local_thumb.exists()
    {
        let _ = backend
            .upload_file(
                local_thumb,
                remote_thumb,
                UploadOptions {
                    bandwidth_limit_kbps,
                    progress: None,
                    content_type: Some("image/jpeg".to_owned()),
                },
            )
            .await;
    }

    Ok((sha256, local_size, stat.etag))
}

/// Scans `backend` under its configured `root` prefix for `.spool.json`
/// sidecars and returns every valid remote clip record (`LIB-08`).
pub async fn rebuild_from_remote(
    backend: &dyn StorageBackend,
) -> Result<Vec<RemoteClipRecord>, StorageError> {
    let prefix = normalize_prefix(backend.root());
    let entries = backend.list(&prefix).await?;
    let mut records = Vec::new();

    for entry in entries {
        if !entry.path.ends_with(".spool.json") {
            continue;
        }
        let raw = match backend.read_bytes(&entry.path).await {
            Ok(b) => b,
            Err(e) => {
                warn!("rebuild: skipping unreadable sidecar {}: {e}", entry.path);
                continue;
            }
        };
        let sidecar: Sidecar = match serde_json::from_slice(&raw) {
            Ok(s) => s,
            Err(e) => {
                warn!("rebuild: skipping invalid sidecar {}: {e}", entry.path);
                continue;
            }
        };
        let Some(remote_media_path) =
            media_path_from_remote_sidecar(&entry.path, sidecar.kind.extension())
        else {
            continue;
        };
        records.push(RemoteClipRecord {
            backend_id: backend.id().to_owned(),
            remote_media_path,
            remote_sidecar_path: entry.path,
            sidecar,
        });
    }

    Ok(records)
}
