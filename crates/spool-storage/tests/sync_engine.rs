#![allow(clippy::unwrap_used)]

use std::num::NonZeroU32;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use bytes::Bytes;
use spool_core::config::{StorageBackendConfig, StorageBackendKind, SyncSettings};
use spool_library::{AudioTrack, Game, Kind, SCHEMA, Sidecar, Video};
use spool_storage::{
    MemorySecretStore, OpenDalBackend, Quota, RemoteEntry, RemoteStat, S3Credentials,
    StorageBackend, StorageError, SyncEngine, SyncQueue, SyncState, UploadOptions, build_backend,
    rebuild_from_remote, sha256_file, store_credentials,
};
use tempfile::TempDir;
use tokio::sync::watch;
use url::Url;

fn make_clip(
    dir: &Path,
    id: &str,
    game: &str,
    payload: &[u8],
) -> (std::path::PathBuf, std::path::PathBuf, Sidecar) {
    let media_path = dir.join(format!("{id}.mp4"));
    std::fs::write(&media_path, payload).unwrap();

    let sidecar = Sidecar {
        schema: SCHEMA,
        id: id.to_owned(),
        kind: Kind::Clip,
        created_at: "2026-12-15T12:00:00Z".parse().unwrap(),
        game: Game {
            name: game.to_owned(),
            exe: Some("cs2.exe".into()),
            steam_app_id: Some(730),
        },
        duration_ms: 30_000,
        video: Video {
            codec: "h264".into(),
            width: 1920,
            height: 1080,
            fps: 60,
        },
        audio_tracks: vec![AudioTrack {
            label: "system audio".into(),
            codec: "aac".into(),
        }],
        tags: vec!["ace".into()],
        favorite: true,
        title: None,
        notes: None,
        markers_ms: Vec::new(),
        path: Some(media_path.clone()),
        sha256: None,
    };

    let sidecar_path = dir.join(format!("{id}.spool.json"));
    std::fs::write(
        &sidecar_path,
        serde_json::to_string_pretty(&sidecar).unwrap(),
    )
    .unwrap();
    (media_path, sidecar_path, sidecar)
}

/// Wrapper that injects deterministic transient failures on ~40% of uploads
/// to exercise retry, crash recovery and deduplication.
struct FlakyBackend {
    inner: Arc<OpenDalBackend>,
    calls: AtomicU64,
    fail_permanent: std::sync::atomic::AtomicBool,
}

impl FlakyBackend {
    fn new(id: &str, root: &str) -> Self {
        Self {
            inner: Arc::new(OpenDalBackend::memory(id, root).unwrap()),
            calls: AtomicU64::new(0),
            fail_permanent: std::sync::atomic::AtomicBool::new(false),
        }
    }
}

#[async_trait]
impl StorageBackend for FlakyBackend {
    fn id(&self) -> &str {
        self.inner.id()
    }

    fn root(&self) -> &str {
        self.inner.root()
    }

    async fn upload_file(
        &self,
        local_path: &Path,
        remote_path: &str,
        options: UploadOptions,
    ) -> Result<RemoteStat, StorageError> {
        if self.fail_permanent.load(Ordering::Relaxed) {
            return Err(StorageError::QuotaExceeded {
                backend: self.id().to_owned(),
                message: "15 GB quota full".into(),
            });
        }
        let n = self.calls.fetch_add(1, Ordering::Relaxed);
        // A network round trip: the point where a killed daemon stops mid-upload.
        tokio::time::sleep(Duration::from_millis(2)).await;
        if n.is_multiple_of(5) || n % 5 == 2 {
            return Err(StorageError::Transient {
                backend: self.id().to_owned(),
                message: "simulated connection reset".into(),
            });
        }
        let stat = self
            .inner
            .upload_file(local_path, remote_path, options)
            .await?;
        if n % 7 == 3 {
            // The bytes reached the remote but the connection dropped before the reply.
            return Err(StorageError::Transient {
                backend: self.id().to_owned(),
                message: "simulated connection drop after write".into(),
            });
        }
        Ok(stat)
    }

    async fn upload_bytes(
        &self,
        data: Bytes,
        remote_path: &str,
        content_type: Option<&str>,
    ) -> Result<RemoteStat, StorageError> {
        self.inner
            .upload_bytes(data, remote_path, content_type)
            .await
    }

    async fn download_file(
        &self,
        remote_path: &str,
        local_dest: &Path,
    ) -> Result<(), StorageError> {
        self.inner.download_file(remote_path, local_dest).await
    }

    async fn read_bytes(&self, remote_path: &str) -> Result<Bytes, StorageError> {
        self.inner.read_bytes(remote_path).await
    }

    async fn stat(&self, remote_path: &str) -> Result<RemoteStat, StorageError> {
        self.inner.stat(remote_path).await
    }

    async fn delete(&self, remote_path: &str) -> Result<(), StorageError> {
        self.inner.delete(remote_path).await
    }

    async fn list(&self, prefix: &str) -> Result<Vec<RemoteEntry>, StorageError> {
        self.inner.list(prefix).await
    }

    async fn share_link(&self, remote_path: &str) -> Result<Option<Url>, StorageError> {
        self.inner.share_link(remote_path).await
    }

    async fn quota(&self) -> Result<Option<Quota>, StorageError> {
        self.inner.quota().await
    }
}

#[tokio::test]
async fn local_fs_roundtrip_upload_download_and_remote_rebuild() {
    let local_dir = TempDir::new().unwrap();
    let remote_dir = TempDir::new().unwrap();
    let db_path = local_dir.path().join("sync.db");

    let payload = b"fake-mp4-data-for-roundtrip-verification-1234567890";
    let (media_path, sidecar_path, sidecar) = make_clip(
        local_dir.path(),
        "01JF3Z8Q7X5K2M9N4P6R8T0V1W",
        "Counter-Strike 2",
        payload,
    );
    let thumb_path = local_dir.path().join("thumb.jpg");
    std::fs::write(&thumb_path, b"fake-jpeg").unwrap();

    let backend: Arc<dyn StorageBackend> =
        Arc::new(OpenDalBackend::local_fs("nas", "Spool", remote_dir.path()).unwrap());
    let queue = Arc::new(SyncQueue::open(&db_path).unwrap());
    let (_tx, rx) = watch::channel(false);
    let engine = SyncEngine::new(
        queue.clone(),
        [backend.clone()],
        SyncSettings::default(),
        rx,
    );

    assert!(
        engine
            .enqueue_for_backend(
                "nas",
                &sidecar,
                &media_path,
                &sidecar_path,
                Some(&thumb_path)
            )
            .unwrap()
    );
    // Duplicate enqueue must be ignored.
    assert!(
        !engine
            .enqueue_for_backend(
                "nas",
                &sidecar,
                &media_path,
                &sidecar_path,
                Some(&thumb_path)
            )
            .unwrap()
    );

    let last_bytes = Arc::new(AtomicU64::new(0));
    let last_bytes_cb = last_bytes.clone();
    let processed = engine
        .process_one(Some(Arc::new(move |p| {
            last_bytes_cb.store(p.bytes_transferred, Ordering::Relaxed);
        })))
        .await
        .unwrap();
    assert!(processed);
    assert_eq!(last_bytes.load(Ordering::Relaxed), payload.len() as u64);
    assert!(queue.is_synced(&sidecar.id).unwrap());

    // Verify LIB-08 remote rebuild finds the clip with portable sidecar + SHA-256.
    let discovered = rebuild_from_remote(backend.as_ref()).await.unwrap();
    assert_eq!(discovered.len(), 1);
    assert_eq!(discovered[0].sidecar.id, sidecar.id);
    assert!(discovered[0].sidecar.path.is_none());
    let (expected_sha, _) = sha256_file(&media_path).await.unwrap();
    assert_eq!(
        discovered[0].sidecar.sha256.as_deref(),
        Some(expected_sha.as_str())
    );

    // Verify atomic download reproduces the exact file.
    let restored = local_dir.path().join("restored/clip.mp4");
    backend
        .download_file(&discovered[0].remote_media_path, &restored)
        .await
        .unwrap();
    assert_eq!(std::fs::read(&restored).unwrap(), payload);
}

#[tokio::test]
async fn pause_while_gaming_blocks_uploads_until_game_exits() {
    let dir = TempDir::new().unwrap();
    let (media_path, sidecar_path, sidecar) = make_clip(
        dir.path(),
        "01JF3Z8Q7X5K2M9N4P6R8T0V2A",
        "Valorant",
        b"clip-bytes",
    );

    let backend: Arc<dyn StorageBackend> =
        Arc::new(OpenDalBackend::memory("mem", "Spool").unwrap());
    let queue = Arc::new(SyncQueue::in_memory().unwrap());
    let (in_game_tx, in_game_rx) = watch::channel(true);
    let engine = SyncEngine::new(
        queue.clone(),
        [backend.clone()],
        SyncSettings::default(),
        in_game_rx,
    );

    engine
        .enqueue_for_backend("mem", &sidecar, &media_path, &sidecar_path, None)
        .unwrap();

    // While in game, nothing uploads.
    assert!(engine.is_paused_for_game());
    assert!(!engine.process_one(None).await.unwrap());
    assert_eq!(engine.drain_due().await.unwrap(), 0);
    assert_eq!(queue.summary().unwrap().queued, 1);
    assert_eq!(queue.summary().unwrap().synced, 0);

    // Exiting the game allows the upload to complete immediately.
    in_game_tx.send(false).unwrap();
    assert!(!engine.is_paused_for_game());
    assert_eq!(engine.drain_due().await.unwrap(), 1);
    assert_eq!(queue.summary().unwrap().synced, 1);
}

/// Phase 3 exit criterion: 100 uploads randomly interrupted by network drops
/// and daemon restarts. Each "daemon run" is its own runtime, killed after a
/// varying time with uploads still in flight, and the next one reopens
/// `sync.db` from disk, as `spoold` does after a crash.
#[test]
fn hundred_clips_randomly_interrupted_zero_loss_zero_duplicates() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("sync-100.db");
    let flaky = Arc::new(FlakyBackend::new("flaky", "Spool"));
    let backend: Arc<dyn StorageBackend> = flaky.clone();

    let (_tx, rx) = watch::channel(false);
    let settings = SyncSettings {
        pause_while_gaming: true,
        max_concurrent_uploads: NonZeroU32::new(4).unwrap(),
        bandwidth_limit_kbps: None,
    };
    let start_daemon = || {
        let queue = Arc::new(SyncQueue::open(&db_path).unwrap());
        let engine = SyncEngine::new(
            queue.clone(),
            [backend.clone()],
            settings.clone(),
            rx.clone(),
        )
        .with_base_backoff(Duration::ZERO);
        (queue, engine)
    };

    let (queue, engine) = start_daemon();
    for i in 0..100u32 {
        let id = format!("01JF3Z8Q7X5K2M9N4P6R{:06}", i);
        let payload = format!("clip-payload-{i:04}").into_bytes();
        let (media_path, sidecar_path, sidecar) =
            make_clip(dir.path(), &id, "Counter-Strike 2", &payload);
        assert!(
            engine
                .enqueue_for_backend("flaky", &sidecar, &media_path, &sidecar_path, None)
                .unwrap()
        );
        // Re-enqueuing the same clip must never create a duplicate job.
        assert!(
            !engine
                .enqueue_for_backend("flaky", &sidecar, &media_path, &sidecar_path, None)
                .unwrap()
        );
    }

    drop((queue, engine));

    let mut kills = 0;
    let mut recovered = 0;
    for round in 0..200u64 {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let (queue, engine) = start_daemon();
        recovered += queue.recover_interrupted().unwrap();
        // The first 30 runs are killed after 3–25 ms; later ones may finish.
        let budget = if round < 30 {
            Duration::from_millis(3 + round * 7 % 23)
        } else {
            Duration::from_secs(10)
        };
        let finished =
            rt.block_on(async { tokio::time::timeout(budget, engine.drain_due()).await });
        // Kill: in-flight upload tasks are dropped at their next await point.
        rt.shutdown_timeout(Duration::from_secs(1));
        match finished {
            Ok(drained) => {
                drained.unwrap();
            }
            Err(_) => kills += 1,
        }
        if queue.summary().unwrap().synced == 100 {
            break;
        }
    }
    assert!(kills > 0, "no daemon run was killed mid-drain");
    assert!(recovered > 0, "no upload was interrupted mid-flight");

    let queue = SyncQueue::open(&db_path).unwrap();
    let summary = queue.summary().unwrap();
    let failed = queue.list(Some(SyncState::Failed)).unwrap();
    assert_eq!(
        summary.synced,
        100,
        "all 100 clips must sync: {summary:?}, first failure: {:?}",
        failed.first().and_then(|j| j.last_error.as_deref())
    );
    assert_eq!(summary.queued, 0);
    assert_eq!(summary.uploading, 0);
    assert_eq!(summary.failed, 0);

    let rt = tokio::runtime::Runtime::new().unwrap();
    let remote_files = rt.block_on(backend.list("Spool")).unwrap();
    let mp4_count = remote_files
        .iter()
        .filter(|e| e.path.ends_with(".mp4"))
        .count();
    let sidecar_count = remote_files
        .iter()
        .filter(|e| e.path.ends_with(".spool.json"))
        .count();
    assert_eq!(mp4_count, 100, "expected exactly 100 unique remote MP4s");
    assert_eq!(
        sidecar_count, 100,
        "expected exactly 100 unique remote sidecars"
    );
}

#[tokio::test]
async fn permanent_error_marks_failed_and_manual_retry_recovers() {
    let dir = TempDir::new().unwrap();
    let (media_path, sidecar_path, sidecar) = make_clip(
        dir.path(),
        "01JF3Z8Q7X5K2M9N4P6R8T0V9Z",
        "Elden Ring",
        b"boss-kill",
    );

    let flaky = Arc::new(FlakyBackend::new("gdrive", "Spool"));
    flaky.fail_permanent.store(true, Ordering::Relaxed);
    let backend: Arc<dyn StorageBackend> = flaky.clone();

    let queue = Arc::new(SyncQueue::in_memory().unwrap());
    let (_tx, rx) = watch::channel(false);
    let engine = SyncEngine::new(queue.clone(), [backend], SyncSettings::default(), rx)
        .with_base_backoff(Duration::ZERO);

    engine
        .enqueue_for_backend("gdrive", &sidecar, &media_path, &sidecar_path, None)
        .unwrap();

    // Permanent quota failure transitions to `Failed`.
    assert!(engine.process_one(None).await.unwrap());
    let jobs = queue.list(Some(SyncState::Failed)).unwrap();
    assert_eq!(jobs.len(), 1);
    assert!(jobs[0].last_error.as_deref().unwrap().contains("quota"));

    // Subsequent automatic pass does not retry `Failed` jobs.
    assert!(!engine.process_one(None).await.unwrap());

    // User frees space and retries manually.
    flaky.fail_permanent.store(false, Ordering::Relaxed);
    flaky.calls.store(1, Ordering::Relaxed);
    assert_eq!(queue.retry_failed(Some(&sidecar.id)).unwrap(), 1);
    assert!(engine.process_one(None).await.unwrap());
    assert!(queue.is_synced(&sidecar.id).unwrap());
}

#[tokio::test]
async fn s3_public_share_link_uses_configured_public_url() {
    let secrets = MemorySecretStore::new();
    store_credentials(
        &secrets,
        "r2",
        &S3Credentials {
            access_key_id: "AKIA_TEST".into(),
            secret_access_key: "SECRET_TEST".into(),
        },
    )
    .unwrap();

    let cfg = StorageBackendConfig {
        id: "r2".into(),
        name: "Cloudflare R2".into(),
        enabled: true,
        root: "Spool".into(),
        encrypt: false,
        kind: StorageBackendKind::S3 {
            endpoint: Some("https://example.r2.cloudflarestorage.com".into()),
            region: "auto".into(),
            bucket: "spool-clips".into(),
            public_url: Some("https://clips.example.com/".into()),
            presign_expiry_secs: None,
            force_path_style: false,
        },
    };
    let secrets: Arc<dyn spool_storage::SecretStore> = Arc::new(secrets);
    let backend = build_backend(&cfg, &secrets).unwrap();
    let link = backend
        .share_link("Spool/Counter-Strike 2/2026-12/clip.mp4")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        link.as_str(),
        "https://clips.example.com/Spool/Counter-Strike%202/2026-12/clip.mp4"
    );
}

#[tokio::test]
async fn encrypted_backend_syncs_rebuilds_downloads_and_refuses_share_links() {
    use spool_storage::{EncryptedBackend, generate_identity, store_identity};

    let tmp = tempfile::tempdir().unwrap();
    let remote_dir = tmp.path().join("remote");
    let secrets = MemorySecretStore::new();
    let secrets_arc: Arc<dyn spool_storage::SecretStore> = Arc::new(secrets);

    let cfg = StorageBackendConfig {
        id: "enc-nas".into(),
        name: "Encrypted NAS".into(),
        enabled: true,
        root: "Spool".into(),
        encrypt: true,
        kind: StorageBackendKind::Local {
            path: remote_dir.clone(),
        },
    };

    // Building an encrypted backend without a key in the keychain fails clearly.
    let err = match build_backend(&cfg, &secrets_arc) {
        Err(e) => e,
        Ok(_) => panic!("expected MissingCredentials when no age key is stored"),
    };
    assert!(matches!(err, StorageError::MissingCredentials { .. }));

    // Generate and store the age key, then build the encrypted backend.
    let identity = generate_identity();
    store_identity(secrets_arc.as_ref(), &identity).unwrap();
    let backend = build_backend(&cfg, &secrets_arc).unwrap();

    // Also test a SyncEngine full cycle: enqueue -> upload -> verify -> rebuild -> download.
    let queue = Arc::new(SyncQueue::open(&tmp.path().join("sync.db")).unwrap());
    let (_tx, in_game) = watch::channel(false);
    let engine = SyncEngine::new(
        queue.clone(),
        [Arc::clone(&backend)],
        SyncSettings::default(),
        in_game,
    );

    let payload: Vec<u8> = (0..(128 * 1024)).map(|i| (i % 251) as u8).collect();
    let (media_path, sidecar_path, sidecar) =
        make_clip(tmp.path(), "enc-clip-1", "Counter-Strike 2", &payload);
    let original_bytes = payload;
    engine
        .enqueue_for_backend("enc-nas", &sidecar, &media_path, &sidecar_path, None)
        .unwrap();
    let processed = engine.drain_due().await.unwrap();
    assert_eq!(processed, 1);
    assert_eq!(queue.summary().unwrap().synced, 1);

    // Raw files on disk must be `.age`-suffixed ciphertext, not plaintext.
    let raw_backend = OpenDalBackend::local_fs("raw", "Spool", &remote_dir).unwrap();
    let raw_files = raw_backend.list("Spool").await.unwrap();
    assert_eq!(raw_files.len(), 2);
    assert!(raw_files.iter().all(|e| e.path.ends_with(".age")));

    // Rebuild decrypts sidecars transparently.
    let discovered = rebuild_from_remote(backend.as_ref()).await.unwrap();
    assert_eq!(discovered.len(), 1);
    assert_eq!(discovered[0].sidecar.id, sidecar.id);
    assert_eq!(
        discovered[0].sidecar.sha256,
        Some(sha256_file(&media_path).await.unwrap().0)
    );

    // Download decrypts media back to exact original bytes.
    let restored = tmp.path().join("restored.mp4");
    backend
        .download_file(&discovered[0].remote_media_path, &restored)
        .await
        .unwrap();
    assert_eq!(std::fs::read(&restored).unwrap(), original_bytes);

    // Share links are rejected on encrypted backends.
    let link_err = backend
        .share_link(&discovered[0].remote_media_path)
        .await
        .unwrap_err();
    assert!(matches!(link_err, StorageError::Unsupported { .. }));

    // A different identity cannot decrypt the remote files.
    let wrong = EncryptedBackend::new(Arc::new(raw_backend), Arc::new(generate_identity()));
    let wrong_dl = tmp.path().join("wrong.mp4");
    assert!(
        wrong
            .download_file(&discovered[0].remote_media_path, &wrong_dl)
            .await
            .is_err()
    );
}
