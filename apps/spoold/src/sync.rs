//! Background external-storage sync worker for `spoold` (STO-08, STO-09, STO-10).
//!
//! Runs its own lightweight `tokio` runtime on a dedicated OS thread, completely
//! isolated from the real-time capture → encode → buffer threads.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use spool_core::config::Config;
use spool_core::paths;
use spool_library::Sidecar;
use spool_platform::OsKeychain;
use spool_storage::{
    SecretStore, StorageBackend, StorageError, SyncEngine, SyncQueue, build_backend,
};
use tokio::sync::watch;
use tracing::{info, warn};

/// Adapter exposing `spool-platform`'s OS keychain as a `spool-storage::SecretStore`.
#[derive(Default)]
pub struct KeychainSecrets(OsKeychain);

impl SecretStore for KeychainSecrets {
    fn get(&self, key: &str) -> Result<Option<String>, StorageError> {
        self.0
            .get(key)
            .map_err(|e| StorageError::SecretStore(e.to_string()))
    }

    fn set(&self, key: &str, value: &str) -> Result<(), StorageError> {
        self.0
            .set(key, value)
            .map_err(|e| StorageError::SecretStore(e.to_string()))
    }

    fn delete(&self, key: &str) -> Result<(), StorageError> {
        self.0
            .delete(key)
            .map_err(|e| StorageError::SecretStore(e.to_string()))
    }
}

/// Running background sync worker owned by the `spoold` controller thread.
pub struct SyncWorker {
    queue: Arc<SyncQueue>,
    engine: Arc<SyncEngine>,
    in_game_tx: watch::Sender<bool>,
    shutdown_tx: watch::Sender<bool>,
    thread: Option<JoinHandle<()>>,
}

impl SyncWorker {
    /// Opens `sync.db` and starts the background sync worker if `sync.db` is
    /// available. Backends whose credentials are missing or invalid are logged
    /// and skipped without preventing `spoold` from starting.
    pub fn start(config: &Config, initially_in_game: bool) -> Option<Self> {
        if !config.storage.backends.iter().any(|b| b.enabled) {
            return None;
        }
        let Some(db_path) = paths::sync_db() else {
            warn!("sync: cannot find local app data folder; external sync disabled");
            return None;
        };
        let queue = match SyncQueue::open(&db_path) {
            Ok(q) => Arc::new(q),
            Err(e) => {
                warn!(
                    "sync: cannot open {}: {e}; external sync disabled",
                    db_path.display()
                );
                return None;
            }
        };

        let secrets: Arc<dyn SecretStore> = Arc::new(KeychainSecrets::default());
        let mut backends: Vec<Arc<dyn StorageBackend>> = Vec::new();
        for cfg in &config.storage.backends {
            if !cfg.enabled {
                continue;
            }
            match build_backend(cfg, &secrets) {
                Ok(b) => {
                    info!(backend = %cfg.id, name = %cfg.name, "sync: backend ready");
                    backends.push(b);
                }
                Err(e) => {
                    warn!(backend = %cfg.id, "sync: skipping backend: {e}");
                }
            }
        }

        let (in_game_tx, in_game_rx) = watch::channel(initially_in_game);
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let engine = Arc::new(SyncEngine::new(
            queue.clone(),
            backends,
            config.storage.sync.clone(),
            in_game_rx,
        ));

        let loop_engine = engine.clone();
        let thread = match thread::Builder::new().name("sync".into()).spawn(move || {
            let rt = match tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    warn!("sync: cannot start tokio runtime: {e}");
                    return;
                }
            };
            rt.block_on(loop_engine.run_loop(shutdown_rx));
        }) {
            Ok(handle) => Some(handle),
            Err(e) => {
                warn!("sync: cannot spawn sync thread: {e}");
                None
            }
        };

        Some(Self {
            queue,
            engine,
            in_game_tx,
            shutdown_tx,
            thread,
        })
    }

    /// Updates whether a game is currently in the foreground (`STO-09`).
    pub fn set_in_game(&self, in_game: bool) {
        let _ = self.in_game_tx.send_if_modified(|cur| {
            if *cur == in_game {
                false
            } else {
                *cur = in_game;
                true
            }
        });
    }

    /// Evaluates sync rules for a newly saved clip and enqueues uploads.
    pub fn enqueue_clip(
        &self,
        config: &Config,
        sidecar: &Sidecar,
        media_path: &Path,
        sidecar_path: &Path,
    ) {
        let thumb_path = paths::thumbnails_dir().map(|dir| dir.join(format!("{}.jpg", sidecar.id)));
        match self.engine.enqueue_matching(
            config,
            sidecar,
            media_path,
            sidecar_path,
            thumb_path.as_deref(),
        ) {
            Ok(0) => {}
            Ok(n) => info!(clip_id = %sidecar.id, backends = n, "sync: clip queued for upload"),
            Err(e) => warn!(clip_id = %sidecar.id, "sync: failed to enqueue clip: {e}"),
        }
    }

    /// Returns all clip IDs with at least one verified remote copy (`LIB-07`).
    pub fn synced_clip_ids(&self) -> HashSet<String> {
        self.queue.synced_clip_ids().unwrap_or_default()
    }

    /// Marks a clip as `RemoteOnly` after local retention deletes its local copy.
    pub fn mark_remote_only(&self, clip_id: &str) {
        if let Err(e) = self.queue.mark_remote_only(clip_id) {
            warn!(clip_id, "sync: failed to mark clip remote_only: {e}");
        }
    }
}

impl Drop for SyncWorker {
    fn drop(&mut self) {
        let _ = self.shutdown_tx.send(true);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}
