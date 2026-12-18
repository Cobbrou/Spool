//! `StorageBackend` abstraction (STO-02, ADR-0005) and its Apache OpenDAL
//! implementation covering S3/R2/B2/MinIO/Wasabi, WebDAV/Nextcloud, Google
//! Drive, OneDrive, Dropbox, SFTP (Unix), Local FS and Memory (tests).

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use bytes::Bytes;
use futures::TryStreamExt;
use jiff::Timestamp;
use opendal::{EntryMode, Operator, services};
use sha2::{Digest, Sha256};
use spool_core::config::{Config, StorageBackendConfig, StorageBackendKind};
use tokio::fs::{self, File};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use url::Url;

use crate::StorageError;
use crate::crypto::{EncryptedBackend, load_identity};
use crate::oauth::{OAuthClient, OAuthProvider, refresh_tokens};
use crate::queue::SyncQueue;
use crate::secrets::{
    OAuthTokens, S3Credentials, SecretStore, SftpCredentials, WebDavCredentials, load_credentials,
};

/// Chunk size used when streaming files to external storage (2 MiB, multiple
/// of 256 KiB as required by Google Drive resumable uploads).
const UPLOAD_CHUNK_BYTES: usize = 2 * 1024 * 1024;

/// Default lifetime of presigned S3 share URLs (7 days).
const DEFAULT_PRESIGN_EXPIRY_SECS: u64 = 7 * 24 * 60 * 60;

/// Progress reported during an upload or download.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TransferProgress {
    pub bytes_transferred: u64,
    pub total_bytes: u64,
}

/// Callback invoked after each transferred chunk.
pub type ProgressSink = Arc<dyn Fn(TransferProgress) + Send + Sync>;

/// Options controlling a single upload transfer.
#[derive(Clone, Default)]
pub struct UploadOptions {
    /// Optional bandwidth cap in kilobits per second.
    pub bandwidth_limit_kbps: Option<u32>,
    /// Optional progress callback.
    pub progress: Option<ProgressSink>,
    /// Optional MIME content type (e.g. `video/mp4`, `application/json`).
    pub content_type: Option<String>,
}

/// Metadata returned for a remote object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteStat {
    pub size: u64,
    pub etag: Option<String>,
    pub content_md5: Option<String>,
    /// Local SHA-256 hex digest computed while streaming `upload_file`, when available.
    pub sha256: Option<String>,
}

/// A remote file discovered by [`StorageBackend::list`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteEntry {
    pub path: String,
    pub size: u64,
    pub etag: Option<String>,
}

/// Storage quota reported by a backend when supported.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Quota {
    pub used_bytes: u64,
    pub total_bytes: u64,
}

impl Quota {
    pub fn available_bytes(self) -> u64 {
        self.total_bytes.saturating_sub(self.used_bytes)
    }
}

/// Core external storage abstraction (STO-02, ADR-0005).
#[async_trait]
pub trait StorageBackend: Send + Sync {
    /// Stable backend identifier from `config.toml` (e.g. `"r2-clips"`).
    fn id(&self) -> &str;

    /// Remote root prefix (e.g. `"Spool"`).
    fn root(&self) -> &str;

    /// Streams a local file to `remote_path`, reporting progress and respecting
    /// any configured bandwidth cap.
    async fn upload_file(
        &self,
        local_path: &Path,
        remote_path: &str,
        options: UploadOptions,
    ) -> Result<RemoteStat, StorageError>;

    /// Uploads in-memory bytes (used for portable `.spool.json` sidecars).
    async fn upload_bytes(
        &self,
        data: Bytes,
        remote_path: &str,
        content_type: Option<&str>,
    ) -> Result<RemoteStat, StorageError>;

    /// Downloads `remote_path` to `local_dest` atomically (temporary file + rename).
    async fn download_file(&self, remote_path: &str, local_dest: &Path)
    -> Result<(), StorageError>;

    /// Reads a small remote object into memory (e.g. `.spool.json` sidecar).
    async fn read_bytes(&self, remote_path: &str) -> Result<Bytes, StorageError>;

    /// Returns metadata for `remote_path`.
    async fn stat(&self, remote_path: &str) -> Result<RemoteStat, StorageError>;

    /// Deletes `remote_path` (idempotent if already absent).
    async fn delete(&self, remote_path: &str) -> Result<(), StorageError>;

    /// Lists all files recursively under `prefix`.
    async fn list(&self, prefix: &str) -> Result<Vec<RemoteEntry>, StorageError>;

    /// Lightweight connectivity check under `prefix` using a non-recursive
    /// listing bounded to at most one entry.
    async fn probe(&self, prefix: &str) -> Result<usize, StorageError> {
        Ok(self.list(prefix).await?.len())
    }

    /// Generates a shareable link for `remote_path` when the backend supports it
    /// (SHR-02). Returns `Ok(None)` when sharing links are not supported.
    async fn share_link(&self, remote_path: &str) -> Result<Option<Url>, StorageError>;

    /// Queries available storage quota when supported.
    async fn quota(&self) -> Result<Option<Quota>, StorageError>;
}

/// Share-link strategy for an [`OpenDalBackend`].
#[derive(Clone, Debug)]
enum ShareStrategy {
    None,
    S3 {
        public_url: Option<String>,
        presign_expiry: Duration,
    },
}

/// How an [`OpenDalBackend`] reaches its storage.
enum Access {
    /// Credentials that do not expire.
    Fixed(Operator),
    /// An OAuth access token, refreshed when it expires.
    OAuth(Box<OAuthAccess>),
}

struct OAuthAccess {
    provider: OAuthProvider,
    client: OAuthClient,
    secrets: Arc<dyn SecretStore>,
    connect: fn(&str) -> opendal::Result<Operator>,
    current: tokio::sync::Mutex<(OAuthTokens, Operator)>,
}

/// [`StorageBackend`] backed by an Apache OpenDAL [`Operator`].
pub struct OpenDalBackend {
    id: String,
    root: String,
    access: Access,
    share: ShareStrategy,
}

impl OpenDalBackend {
    /// The operator to call now: for OAuth, with an access token refreshed
    /// (and saved in the keychain) when it has expired.
    async fn op(&self) -> Result<Operator, StorageError> {
        let oauth = match &self.access {
            Access::Fixed(op) => return Ok(op.clone()),
            Access::OAuth(oauth) => oauth,
        };
        let mut current = oauth.current.lock().await;
        if current.0.is_expired(Timestamp::now().as_second()) {
            let tokens = refresh_tokens(
                &oauth.provider,
                &oauth.client,
                &self.id,
                &current.0,
                oauth.secrets.as_ref(),
            )
            .await?;
            let op = (oauth.connect)(&tokens.access_token)
                .map_err(|e| StorageError::from_opendal(&self.id, None, e))?;
            *current = (tokens, op);
        }
        Ok(current.1.clone())
    }

    /// A backend signed in to `provider` (tokens saved in the keychain by
    /// `spool storage login`), reached through `connect(access_token)`.
    fn oauth(
        config: &StorageBackendConfig,
        provider: OAuthProvider,
        client_id: Option<&str>,
        secrets: &Arc<dyn SecretStore>,
        connect: fn(&str) -> opendal::Result<Operator>,
    ) -> Result<Self, StorageError> {
        let id = config.id.clone();
        let tokens: OAuthTokens = load_credentials(secrets.as_ref(), &id)?.ok_or_else(|| {
            StorageError::MissingCredentials {
                backend: id.clone(),
                message: format!(
                    "{} is not signed in: run `spool storage login {id}`",
                    provider.name
                ),
            }
        })?;
        let client = provider.client(client_id, &id, secrets.as_ref())?;
        let op =
            connect(&tokens.access_token).map_err(|e| StorageError::from_opendal(&id, None, e))?;
        Ok(Self {
            id,
            root: config.root.clone(),
            access: Access::OAuth(Box::new(OAuthAccess {
                provider,
                client,
                secrets: Arc::clone(secrets),
                connect,
                current: tokio::sync::Mutex::new((tokens, op)),
            })),
            share: ShareStrategy::None,
        })
    }

    /// Creates an in-memory backend (useful for unit and integration tests).
    pub fn memory(id: impl Into<String>, root: impl Into<String>) -> Result<Self, StorageError> {
        let id = id.into();
        let op = Operator::new(services::Memory::default())
            .map_err(|e| StorageError::from_opendal(&id, None, e))?;
        Ok(Self {
            id,
            root: root.into(),
            access: Access::Fixed(op),
            share: ShareStrategy::None,
        })
    }

    /// Creates a local filesystem backend rooted at `path`.
    pub fn local_fs(
        id: impl Into<String>,
        root: impl Into<String>,
        path: &Path,
    ) -> Result<Self, StorageError> {
        let id = id.into();
        std::fs::create_dir_all(path).map_err(|source| StorageError::Io {
            path: path.to_owned(),
            source,
        })?;
        let builder = services::Fs::default().root(&path.to_string_lossy());
        let op = Operator::new(builder).map_err(|e| StorageError::from_opendal(&id, None, e))?;
        Ok(Self {
            id,
            root: root.into(),
            access: Access::Fixed(op),
            share: ShareStrategy::None,
        })
    }

    /// Builds a backend from `config` and credentials stored in `secrets`.
    pub fn from_config(
        config: &StorageBackendConfig,
        secrets: &Arc<dyn SecretStore>,
    ) -> Result<Self, StorageError> {
        let id = config.id.clone();
        let root = config.root.clone();

        match &config.kind {
            StorageBackendKind::Local { path } => Self::local_fs(id, root, path),
            StorageBackendKind::S3 {
                endpoint,
                region,
                bucket,
                public_url,
                presign_expiry_secs,
                force_path_style,
            } => {
                let creds: S3Credentials =
                    load_credentials(secrets.as_ref(), &id)?.ok_or_else(|| {
                        StorageError::MissingCredentials {
                            backend: id.clone(),
                            message: "S3 access key ID and secret access key not found in keychain"
                                .into(),
                        }
                    })?;
                let mut builder = services::S3::default()
                    .bucket(bucket)
                    .region(region)
                    .access_key_id(&creds.access_key_id)
                    .secret_access_key(&creds.secret_access_key);
                if let Some(ep) = endpoint {
                    builder = builder.endpoint(ep);
                }
                if !*force_path_style && endpoint.is_none() {
                    builder = builder.enable_virtual_host_style();
                }
                let op =
                    Operator::new(builder).map_err(|e| StorageError::from_opendal(&id, None, e))?;
                Ok(Self {
                    id,
                    root,
                    access: Access::Fixed(op),
                    share: ShareStrategy::S3 {
                        public_url: public_url.clone(),
                        presign_expiry: Duration::from_secs(
                            presign_expiry_secs.unwrap_or(DEFAULT_PRESIGN_EXPIRY_SECS),
                        ),
                    },
                })
            }
            StorageBackendKind::WebDav { endpoint, username } => {
                let mut builder = services::Webdav::default().endpoint(endpoint);
                if let Some(user) = username {
                    builder = builder.username(user);
                }
                if let Some(creds) = load_credentials::<WebDavCredentials>(secrets.as_ref(), &id)? {
                    builder = builder.password(&creds.password);
                }
                let op =
                    Operator::new(builder).map_err(|e| StorageError::from_opendal(&id, None, e))?;
                Ok(Self {
                    id,
                    root,
                    access: Access::Fixed(op),
                    share: ShareStrategy::None,
                })
            }
            StorageBackendKind::GDrive { client_id } => Self::oauth(
                config,
                OAuthProvider::GDRIVE,
                client_id.as_deref(),
                secrets,
                |token| Operator::new(services::Gdrive::default().access_token(token)),
            ),
            StorageBackendKind::OneDrive { client_id } => Self::oauth(
                config,
                OAuthProvider::ONEDRIVE,
                client_id.as_deref(),
                secrets,
                |token| Operator::new(services::Onedrive::default().access_token(token)),
            ),
            StorageBackendKind::Dropbox { client_id } => Self::oauth(
                config,
                OAuthProvider::DROPBOX,
                client_id.as_deref(),
                secrets,
                |token| Operator::new(services::Dropbox::default().access_token(token)),
            ),
            StorageBackendKind::Sftp {
                endpoint,
                user,
                key_path,
            } => {
                let mut builder = services::Sftp::default().endpoint(endpoint).user(user);
                if let Some(key) = key_path {
                    builder = builder.key(&key.to_string_lossy());
                }
                if let Some(creds) = load_credentials::<SftpCredentials>(secrets.as_ref(), &id)? {
                    if let Some(password) = creds.password.filter(|p| !p.is_empty()) {
                        builder = builder.password(&password);
                    }
                    if creds
                        .key_passphrase
                        .as_deref()
                        .is_some_and(|p| !p.is_empty())
                    {
                        tracing::warn!(
                            backend = %id,
                            "SFTP key passphrases are not yet supported by OpenDAL; use an SSH agent or an unencrypted key"
                        );
                    }
                }
                let op =
                    Operator::new(builder).map_err(|e| StorageError::from_opendal(&id, None, e))?;
                Ok(Self {
                    id,
                    root,
                    access: Access::Fixed(op),
                    share: ShareStrategy::None,
                })
            }
        }
    }
}

/// Factory creating a trait object from `config` and `secrets`.
/// When `config.encrypt` is `true`, wraps the backend in [`EncryptedBackend`]
/// using the `age` identity stored in `secrets` (STO-11).
pub fn build_backend(
    config: &StorageBackendConfig,
    secrets: &Arc<dyn SecretStore>,
) -> Result<Arc<dyn StorageBackend>, StorageError> {
    let base: Arc<dyn StorageBackend> = Arc::new(OpenDalBackend::from_config(config, secrets)?);
    if config.encrypt {
        let identity = load_identity(secrets.as_ref())?.ok_or_else(|| {
            StorageError::MissingCredentials {
                backend: config.id.clone(),
                message: "client-side encryption is enabled, but no age key is stored in the OS keychain (run `spool storage key generate` or generate one in Settings)".into(),
            }
        })?;
        Ok(Arc::new(EncryptedBackend::new(base, Arc::new(identity))))
    } else {
        Ok(base)
    }
}

/// The share link (SHR-02, STO-12) of the clip `clip_id` from a backend that
/// holds a verified copy of it: `backend_id` when given, or the first synced
/// destination that supports share links (skipping encrypted or SFTP/local
/// backups); `None` when the clip is not synced to any matching backend.
pub async fn clip_share_link(
    config: &Config,
    queue: &SyncQueue,
    secrets: &Arc<dyn SecretStore>,
    clip_id: &str,
    backend_id: Option<&str>,
) -> Result<Option<Url>, StorageError> {
    let jobs = match backend_id {
        Some(id) => match queue.find_synced_for_clip(clip_id, Some(id))? {
            Some(job) => vec![job],
            None => return Ok(None),
        },
        None => {
            let mut all = queue.find_all_synced_for_clip(clip_id)?;
            if all.is_empty() {
                return Ok(None);
            }
            // Prefer backends in config.toml order so the user's primary
            // backend is tried first when multiple destinations hold the clip.
            all.sort_by_key(|job| {
                config
                    .storage
                    .backends
                    .iter()
                    .position(|b| b.id == job.backend_id)
                    .unwrap_or(usize::MAX)
            });
            all
        }
    };

    let mut last_err: Option<StorageError> = None;
    for job in jobs {
        let Some(backend_config) = config
            .storage
            .backends
            .iter()
            .find(|b| b.id == job.backend_id)
        else {
            last_err = Some(StorageError::Config {
                backend: job.backend_id,
                message: "no longer in config.toml".into(),
            });
            continue;
        };
        let backend = match build_backend(backend_config, secrets) {
            Ok(b) => b,
            Err(e) => {
                last_err = Some(e);
                continue;
            }
        };
        match backend.share_link(&job.remote_media_path).await {
            Ok(Some(url)) => return Ok(Some(url)),
            Ok(None) => {
                last_err = Some(StorageError::Unsupported {
                    backend: job.backend_id,
                    operation: "share links".into(),
                });
            }
            Err(e) => {
                last_err = Some(e);
            }
        }
    }

    Err(last_err.unwrap_or_else(|| StorageError::Unsupported {
        backend: backend_id.unwrap_or("unknown").to_owned(),
        operation: "share links".into(),
    }))
}

#[async_trait]
impl StorageBackend for OpenDalBackend {
    fn id(&self) -> &str {
        &self.id
    }

    fn root(&self) -> &str {
        &self.root
    }

    async fn upload_file(
        &self,
        local_path: &Path,
        remote_path: &str,
        options: UploadOptions,
    ) -> Result<RemoteStat, StorageError> {
        let metadata = fs::metadata(local_path)
            .await
            .map_err(|source| StorageError::Io {
                path: local_path.to_owned(),
                source,
            })?;
        let total_bytes = metadata.len();
        let mut file = File::open(local_path)
            .await
            .map_err(|source| StorageError::Io {
                path: local_path.to_owned(),
                source,
            })?;

        let op = self.op().await?;
        let mut writer_builder = op.writer_with(remote_path);
        if let Some(ct) = options.content_type.as_deref() {
            writer_builder = writer_builder.content_type(ct);
        }
        let mut writer = writer_builder
            .await
            .map_err(|e| StorageError::from_opendal(&self.id, Some(remote_path), e))?;

        let mut buf = vec![0u8; UPLOAD_CHUNK_BYTES];
        let mut hasher = Sha256::new();
        let mut transferred: u64 = 0;
        let bytes_per_sec = options
            .bandwidth_limit_kbps
            .map(|kbps| (u64::from(kbps) * 1000 / 8).max(1));
        let started = Instant::now();

        loop {
            let n = file
                .read(&mut buf)
                .await
                .map_err(|source| StorageError::Io {
                    path: local_path.to_owned(),
                    source,
                })?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            writer
                .write(Bytes::copy_from_slice(&buf[..n]))
                .await
                .map_err(|e| StorageError::from_opendal(&self.id, Some(remote_path), e))?;
            transferred += n as u64;

            if let Some(cb) = &options.progress {
                cb(TransferProgress {
                    bytes_transferred: transferred,
                    total_bytes,
                });
            }

            if let Some(limit_bps) = bytes_per_sec {
                let expected = Duration::from_secs_f64(transferred as f64 / limit_bps as f64);
                let elapsed = started.elapsed();
                if expected > elapsed {
                    tokio::time::sleep(expected - elapsed).await;
                }
            }
        }

        writer
            .close()
            .await
            .map_err(|e| StorageError::from_opendal(&self.id, Some(remote_path), e))?;

        let mut stat = self.stat(remote_path).await?;
        stat.sha256 = Some(hex::encode(hasher.finalize()));
        Ok(stat)
    }

    async fn upload_bytes(
        &self,
        data: Bytes,
        remote_path: &str,
        content_type: Option<&str>,
    ) -> Result<RemoteStat, StorageError> {
        let op = self.op().await?;
        let mut write = op.write_with(remote_path, data);
        if let Some(ct) = content_type {
            write = write.content_type(ct);
        }
        write
            .await
            .map_err(|e| StorageError::from_opendal(&self.id, Some(remote_path), e))?;
        self.stat(remote_path).await
    }

    async fn download_file(
        &self,
        remote_path: &str,
        local_dest: &Path,
    ) -> Result<(), StorageError> {
        if let Some(parent) = local_dest.parent() {
            fs::create_dir_all(parent)
                .await
                .map_err(|source| StorageError::Io {
                    path: parent.to_owned(),
                    source,
                })?;
        }

        let reader = self
            .op()
            .await?
            .reader(remote_path)
            .await
            .map_err(|e| StorageError::from_opendal(&self.id, Some(remote_path), e))?;
        let mut stream = reader
            .into_bytes_stream(..)
            .await
            .map_err(|e| StorageError::from_opendal(&self.id, Some(remote_path), e))?;

        // Atomic write: stream chunks into a unique temporary file next to destination + flush + rename.
        static PART_SEQ: AtomicU64 = AtomicU64::new(0);
        let seq = PART_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp_name = format!(
            ".{}.{}.{seq}.part",
            local_dest
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("download"),
            std::process::id(),
        );
        let tmp_path = local_dest.with_file_name(tmp_name);
        let write_result: Result<(), StorageError> = async {
            let mut file = File::create(&tmp_path)
                .await
                .map_err(|source| StorageError::Io {
                    path: tmp_path.clone(),
                    source,
                })?;
            while let Some(chunk) = stream.try_next().await.map_err(|source| StorageError::Io {
                path: tmp_path.clone(),
                source,
            })? {
                file.write_all(&chunk)
                    .await
                    .map_err(|source| StorageError::Io {
                        path: tmp_path.clone(),
                        source,
                    })?;
            }
            file.sync_all().await.map_err(|source| StorageError::Io {
                path: tmp_path.clone(),
                source,
            })?;
            drop(file);
            fs::rename(&tmp_path, local_dest)
                .await
                .map_err(|source| StorageError::Io {
                    path: local_dest.to_owned(),
                    source,
                })?;
            Ok(())
        }
        .await;

        if write_result.is_err() {
            let _ = fs::remove_file(&tmp_path).await;
        }
        write_result
    }

    async fn read_bytes(&self, remote_path: &str) -> Result<Bytes, StorageError> {
        let data = self
            .op()
            .await?
            .read(remote_path)
            .await
            .map_err(|e| StorageError::from_opendal(&self.id, Some(remote_path), e))?;
        Ok(data.to_bytes())
    }

    async fn stat(&self, remote_path: &str) -> Result<RemoteStat, StorageError> {
        let meta = self
            .op()
            .await?
            .stat(remote_path)
            .await
            .map_err(|e| StorageError::from_opendal(&self.id, Some(remote_path), e))?;
        Ok(RemoteStat {
            size: meta.content_length(),
            etag: meta.etag().map(str::to_owned),
            content_md5: meta.content_md5().map(str::to_owned),
            sha256: None,
        })
    }

    async fn delete(&self, remote_path: &str) -> Result<(), StorageError> {
        match self.op().await?.delete(remote_path).await {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == opendal::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(StorageError::from_opendal(&self.id, Some(remote_path), e)),
        }
    }

    async fn list(&self, prefix: &str) -> Result<Vec<RemoteEntry>, StorageError> {
        let normalized = if prefix.is_empty() || prefix.ends_with('/') {
            prefix.to_owned()
        } else {
            format!("{prefix}/")
        };
        let entries = match self
            .op()
            .await?
            .list_with(&normalized)
            .recursive(true)
            .await
        {
            Ok(list) => list,
            Err(e) if e.kind() == opendal::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => {
                return Err(StorageError::from_opendal(&self.id, Some(&normalized), e));
            }
        };

        let mut out = Vec::new();
        for entry in entries {
            let meta = entry.metadata();
            if meta.mode() == EntryMode::FILE {
                out.push(RemoteEntry {
                    path: entry.path().to_owned(),
                    size: meta.content_length(),
                    etag: meta.etag().map(str::to_owned),
                });
            }
        }
        Ok(out)
    }

    async fn probe(&self, prefix: &str) -> Result<usize, StorageError> {
        let normalized = if prefix.is_empty() || prefix.ends_with('/') {
            prefix.to_owned()
        } else {
            format!("{prefix}/")
        };
        let entries = match self
            .op()
            .await?
            .list_with(&normalized)
            .recursive(false)
            .limit(1)
            .await
        {
            Ok(list) => list,
            Err(e) if e.kind() == opendal::ErrorKind::NotFound => return Ok(0),
            Err(e) => {
                return Err(StorageError::from_opendal(&self.id, Some(&normalized), e));
            }
        };
        Ok(entries.len())
    }

    async fn share_link(&self, remote_path: &str) -> Result<Option<Url>, StorageError> {
        match &self.share {
            ShareStrategy::None => Ok(None),
            ShareStrategy::S3 {
                public_url,
                presign_expiry,
            } => {
                if let Some(base) = public_url {
                    let base = base.trim_end_matches('/');
                    let mut url = Url::parse(base).map_err(|e| StorageError::Config {
                        backend: self.id.clone(),
                        message: format!("invalid public_url `{base}`: {e}"),
                    })?;
                    {
                        let mut segments =
                            url.path_segments_mut().map_err(|()| StorageError::Config {
                                backend: self.id.clone(),
                                message: format!("public_url `{base}` cannot be a base URL"),
                            })?;
                        segments.pop_if_empty();
                        for seg in remote_path.split('/').filter(|s| !s.is_empty()) {
                            segments.push(seg);
                        }
                    }
                    return Ok(Some(url));
                }
                let presigned = self
                    .op()
                    .await?
                    .presign_read(remote_path, *presign_expiry)
                    .await
                    .map_err(|e| StorageError::from_opendal(&self.id, Some(remote_path), e))?;
                let url = Url::parse(&presigned.uri().to_string()).map_err(|e| {
                    StorageError::Backend {
                        backend: self.id.clone(),
                        message: format!("invalid presigned URL: {e}"),
                    }
                })?;
                Ok(Some(url))
            }
        }
    }

    async fn quota(&self) -> Result<Option<Quota>, StorageError> {
        Ok(None)
    }
}

/// Computes the lowercase hex SHA-256 hash of a local file without loading it
/// all into memory.
pub async fn sha256_file(path: &Path) -> Result<(String, u64), StorageError> {
    let mut file = File::open(path).await.map_err(|source| StorageError::Io {
        path: path.to_owned(),
        source,
    })?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut size: u64 = 0;
    loop {
        let n = file
            .read(&mut buf)
            .await
            .map_err(|source| StorageError::Io {
                path: path.to_owned(),
                source,
            })?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        size += n as u64;
    }
    Ok((hex::encode(hasher.finalize()), size))
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;
    use crate::oauth::client_secret_key;
    use crate::secrets::{MemorySecretStore, store_credentials};

    /// Answers one token request with a new access token; returns the request.
    async fn token_endpoint(listener: TcpListener) -> String {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = vec![0; 16 * 1024];
        let n = socket.read(&mut request).await.unwrap();
        let body = r#"{"access_token":"fresh","token_type":"Bearer","expires_in":3600}"#;
        let answer = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
            body.len()
        );
        socket.write_all(answer.as_bytes()).await.unwrap();
        String::from_utf8_lossy(&request[..n]).into_owned()
    }

    #[tokio::test]
    async fn refreshes_an_expired_token_with_the_client_secret() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let token_url: &'static str =
            Box::leak(format!("http://{}/token", listener.local_addr().unwrap()).into_boxed_str());
        let provider = OAuthProvider {
            token_url,
            ..OAuthProvider::GDRIVE
        };
        let memory = MemorySecretStore::new();
        let expired = OAuthTokens {
            access_token: "stale".into(),
            refresh_token: Some("keep-me".into()),
            expires_at_unix: Some(0),
        };
        store_credentials(&memory, "gdrive", &expired).unwrap();
        memory.set(&client_secret_key("gdrive"), "s3cret").unwrap();
        let secrets: Arc<dyn SecretStore> = Arc::new(memory);
        let config = StorageBackendConfig {
            id: "gdrive".into(),
            name: "Google Drive".into(),
            enabled: true,
            root: "Spool".into(),
            encrypt: false,
            kind: StorageBackendKind::GDrive {
                client_id: Some("mine".into()),
            },
        };
        let backend = OpenDalBackend::oauth(&config, provider, Some("mine"), &secrets, |token| {
            Operator::new(services::Gdrive::default().access_token(token))
        })
        .unwrap();

        let server = tokio::spawn(token_endpoint(listener));
        backend.op().await.unwrap();
        let request = server.await.unwrap();
        for field in [
            "grant_type=refresh_token",
            "refresh_token=keep-me",
            "client_id=mine",
            "client_secret=s3cret",
        ] {
            assert!(request.contains(field), "{field} missing: {request}");
        }
        let saved: OAuthTokens = load_credentials(secrets.as_ref(), "gdrive")
            .unwrap()
            .unwrap();
        assert_eq!(saved.access_token, "fresh");
        assert_eq!(saved.refresh_token.as_deref(), Some("keep-me"));
        // Valid now: no second refresh (the endpoint answers only once).
        backend.op().await.unwrap();
    }
}
