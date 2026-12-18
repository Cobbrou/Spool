use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use spool_core::config::{Config, StorageBackendConfig, StorageBackendKind};
use spool_core::paths;
use spool_platform::OsKeychain;
use spool_storage::{
    OAuthProvider, PendingAuth, QueueSummary, S3Credentials, SecretStore, SftpCredentials,
    StorageError, SyncQueue, WebDavCredentials, build_backend, clip_share_link, delete_credentials,
    discord, format_recovery_key, generate_identity, load_identity, parse_identity, public_key,
    store_credentials, store_identity,
};

use crate::library::require_indexed_clip;
use crate::system::open_in_browser;

/// How long the browser has to bring an OAuth sign-in back.
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(300);

/// OS keychain adapter for `spool-storage` commands (PRV-03).
#[derive(Default)]
struct KeychainSecrets(OsKeychain);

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

pub fn is_upload_in_progress() -> bool {
    paths::sync_db()
        .filter(|p| p.exists())
        .and_then(|p| SyncQueue::open(&p).ok())
        .and_then(|q| q.summary().ok())
        .is_some_and(|s| s.uploading > 0)
}

fn config_and_queue() -> Result<(Config, SyncQueue), String> {
    let cfg_path = paths::config_file().ok_or("cannot find the configuration folder")?;
    let config = Config::load(&cfg_path).map_err(|e| e.to_string())?;
    let db = paths::sync_db().ok_or("cannot find the local application data folder")?;
    let queue = SyncQueue::open(&db).map_err(|e| e.to_string())?;
    Ok((config, queue))
}

/// Returns aggregate external-storage sync counters (STO-08).
#[tauri::command(async)]
pub fn sync_status() -> Result<QueueSummary, String> {
    let Some(db) = paths::sync_db() else {
        return Ok(QueueSummary::default());
    };
    if !db.exists() {
        return Ok(QueueSummary::default());
    }
    let queue = SyncQueue::open(&db).map_err(|e| e.to_string())?;
    queue.summary().map_err(|e| e.to_string())
}

/// Re-queues failed external-storage upload jobs (STO-08).
#[tauri::command(async)]
pub fn sync_retry(clip_id: Option<String>) -> Result<usize, String> {
    let db = paths::sync_db().ok_or("cannot find the local application data folder")?;
    let queue = SyncQueue::open(&db).map_err(|e| e.to_string())?;
    queue
        .retry_failed(clip_id.as_deref())
        .map_err(|e| e.to_string())
}

/// Tests the credentials of `backend`, as the settings show it, saved or
/// not, and the connection to it (STO-02).
#[tauri::command]
pub async fn storage_test(backend: StorageBackendConfig) -> Result<usize, String> {
    let secrets: Arc<dyn SecretStore> = Arc::new(KeychainSecrets::default());
    let backend = build_backend(&backend, &secrets).map_err(|e| e.to_string())?;
    backend
        .probe(backend.root())
        .await
        .map_err(|e| e.to_string())
}

/// Signs `backend` in to its provider (STO-03, STO-06, PRV-04): opens the
/// provider's page in the browser, waits for it to call back on the
/// loopback port, and saves the tokens in the OS keychain.
#[tauri::command]
pub async fn storage_login(backend: StorageBackendConfig) -> Result<(), String> {
    let (provider, client_id) = match &backend.kind {
        StorageBackendKind::GDrive { client_id } => (OAuthProvider::GDRIVE, client_id),
        StorageBackendKind::OneDrive { client_id } => (OAuthProvider::ONEDRIVE, client_id),
        StorageBackendKind::Dropbox { client_id } => (OAuthProvider::DROPBOX, client_id),
        _ => {
            return Err(format!(
                "{} does not sign in through a browser",
                backend.name
            ));
        }
    };
    let secrets = KeychainSecrets::default();
    let client = provider
        .client(client_id.as_deref(), &backend.id, &secrets)
        .map_err(|e| e.to_string())?;
    let pending = PendingAuth::start(provider, client)
        .await
        .map_err(|e| e.to_string())?;
    open_in_browser(pending.authorize_url.as_str())?;
    tokio::time::timeout(SIGN_IN_TIMEOUT, pending.finish(&backend.id, &secrets))
        .await
        .map_err(|_| "the sign-in took longer than 5 minutes: try again".to_owned())?
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Stores an SFTP password or key passphrase in the OS keychain (STO-07,
/// PRV-03).
#[tauri::command(async)]
pub fn storage_set_sftp(
    backend_id: String,
    password: Option<String>,
    key_passphrase: Option<String>,
) -> Result<(), String> {
    let secrets = KeychainSecrets::default();
    store_credentials(
        &secrets,
        &backend_id,
        &SftpCredentials {
            password,
            key_passphrase,
        },
    )
    .map_err(|e| e.to_string())
}

/// Stores S3 access keys in the OS keychain (STO-04, PRV-03).
#[tauri::command(async)]
pub fn storage_set_s3(
    backend_id: String,
    access_key_id: String,
    secret_access_key: String,
) -> Result<(), String> {
    let secrets = KeychainSecrets::default();
    store_credentials(
        &secrets,
        &backend_id,
        &S3Credentials {
            access_key_id,
            secret_access_key,
        },
    )
    .map_err(|e| e.to_string())
}

/// Stores a WebDAV password in the OS keychain (STO-05, PRV-03).
#[tauri::command(async)]
pub fn storage_set_webdav(backend_id: String, password: String) -> Result<(), String> {
    let secrets = KeychainSecrets::default();
    store_credentials(&secrets, &backend_id, &WebDavCredentials { password })
        .map_err(|e| e.to_string())
}

/// Deletes stored credentials for a backend from the OS keychain (PRV-03).
#[tauri::command(async)]
pub fn storage_logout(backend_id: String) -> Result<(), String> {
    let secrets = KeychainSecrets::default();
    delete_credentials(&secrets, &backend_id).map_err(|e| e.to_string())
}

/// Public key and recovery key returned when generating a new `age` encryption
/// identity (STO-11).
#[derive(Serialize)]
pub struct GeneratedEncryptionKey {
    public_key: String,
    recovery_key: String,
}

/// Returns the Bech32 public key (`age1...`) of the stored client-side
/// encryption key, or `None` when none is configured (STO-11).
#[tauri::command(async)]
pub fn storage_encryption_status() -> Result<Option<String>, String> {
    let secrets = KeychainSecrets::default();
    load_identity(&secrets)
        .map(|opt| opt.map(|id| public_key(&id)))
        .map_err(|e| e.to_string())
}

/// Generates a new `age` encryption key, stores it in the OS keychain, and
/// returns its public key and formatted recovery key (STO-11).
#[tauri::command(async)]
pub fn storage_encryption_generate() -> Result<GeneratedEncryptionKey, String> {
    let secrets = KeychainSecrets::default();
    let identity = generate_identity();
    store_identity(&secrets, &identity).map_err(|e| e.to_string())?;
    Ok(GeneratedEncryptionKey {
        public_key: public_key(&identity),
        recovery_key: format_recovery_key(&identity),
    })
}

/// Exports the stored `age` recovery key from the OS keychain (STO-11).
#[tauri::command(async)]
pub fn storage_encryption_export() -> Result<String, String> {
    let secrets = KeychainSecrets::default();
    let identity = load_identity(&secrets)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "no encryption key configured".to_owned())?;
    Ok(format_recovery_key(&identity))
}

/// Imports an `age` secret key or recovery key file into the OS keychain and
/// returns its public key (STO-11).
#[tauri::command(async)]
pub fn storage_encryption_import(key: String) -> Result<String, String> {
    let identity = parse_identity(&key).map_err(|e| e.to_string())?;
    let secrets = KeychainSecrets::default();
    store_identity(&secrets, &identity).map_err(|e| e.to_string())?;
    Ok(public_key(&identity))
}

/// Per-destination sync status for a single clip (STO-12).
#[derive(Serialize)]
pub struct ClipDestinationStatus {
    backend_id: String,
    backend_name: String,
    status: spool_storage::SyncState,
    last_error: Option<String>,
    encrypted: bool,
}

/// Returns the sync status of `clip_id` across every configured destination (STO-12).
#[tauri::command(async)]
pub fn storage_clip_sync_status(clip_id: String) -> Result<Vec<ClipDestinationStatus>, String> {
    let (config, queue) = config_and_queue()?;
    let jobs = queue.list_for_clip(&clip_id).map_err(|e| e.to_string())?;
    Ok(jobs
        .into_iter()
        .map(|job| {
            let cfg = config
                .storage
                .backends
                .iter()
                .find(|b| b.id == job.backend_id);
            ClipDestinationStatus {
                backend_name: cfg.map_or_else(|| job.backend_id.clone(), |b| b.name.clone()),
                encrypted: cfg.is_some_and(|b| b.encrypt),
                backend_id: job.backend_id,
                status: job.status,
                last_error: job.last_error,
            }
        })
        .collect())
}

/// Generates a shareable URL for a synced clip (SHR-02, STO-12).
#[tauri::command]
pub async fn storage_share_link(
    clip_id: String,
    backend_id: Option<String>,
) -> Result<String, String> {
    let (config, queue) = tauri::async_runtime::spawn_blocking(config_and_queue)
        .await
        .map_err(|e| e.to_string())??;
    let secrets: Arc<dyn SecretStore> = Arc::new(KeychainSecrets::default());
    clip_share_link(&config, &queue, &secrets, &clip_id, backend_id.as_deref())
        .await
        .map_err(|e| e.to_string())?
        .map(|u| u.to_string())
        .ok_or_else(|| format!("clip `{clip_id}` is not synced to any matching backend"))
}

/// Whether a Discord webhook is saved in the OS keychain (SHR-03).
#[tauri::command(async)]
pub fn discord_webhook_set() -> Result<bool, String> {
    discord::load_webhook(&KeychainSecrets::default())
        .map(|url| url.is_some())
        .map_err(|e| e.to_string())
}

/// Saves the Discord webhook in the OS keychain, or forgets it when `url`
/// is empty.
#[tauri::command(async)]
pub fn discord_save_webhook(url: String) -> Result<(), String> {
    let secrets = KeychainSecrets::default();
    if url.trim().is_empty() {
        secrets.delete(discord::WEBHOOK_SECRET_KEY)
    } else {
        discord::store_webhook(&secrets, &url)
    }
    .map_err(|e| e.to_string())
}

/// Posts the clip at `path` to the Discord webhook: the file up to 10 MB,
/// else its share link when it is synced.
#[tauri::command]
pub async fn discord_post(path: PathBuf, message: String) -> Result<(), String> {
    let check_path = path.clone();
    let (config, queue) = tauri::async_runtime::spawn_blocking(move || {
        let _ = require_indexed_clip(&check_path)?;
        config_and_queue()
    })
    .await
    .map_err(|e| e.to_string())??;
    discord::post_clip(
        &config,
        &queue,
        &(Arc::new(KeychainSecrets::default()) as Arc<dyn SecretStore>),
        &path,
        &message,
    )
    .await
    .map_err(|e| e.to_string())
}
