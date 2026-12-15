//! `spool sync`, `spool storage` and `spool share` subcommands (STO-02..STO-10,
//! LIB-08, PRV-03, PRV-04, SHR-02) and `spool discord` (SHR-03).

use std::sync::Arc;

use anyhow::{Context, bail};
use spool_core::config::{Config, StorageBackendConfig, StorageBackendKind};
use spool_core::paths;
use spool_platform::OsKeychain;
use spool_storage::discord::{WEBHOOK_SECRET_KEY, store_webhook};
use spool_storage::{
    OAuthProvider, PendingAuth, S3Credentials, SecretStore, StorageBackend, StorageError,
    SyncEngine, SyncQueue, SyncState, WebDavCredentials, build_backend, client_secret_key,
    clip_share_link, delete_credentials, delete_identity, discord, format_recovery_key,
    generate_identity, load_identity, parse_identity, public_key, rebuild_from_remote,
    store_credentials, store_identity,
};
use tokio::sync::watch;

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

pub(crate) fn load_config() -> anyhow::Result<Config> {
    let path = paths::config_file().context("cannot find the configuration folder")?;
    Ok(Config::load(&path)?)
}

fn open_queue() -> anyhow::Result<SyncQueue> {
    let path = paths::sync_db().context("cannot find the local application data folder")?;
    Ok(SyncQueue::open(&path)?)
}

fn find_backend<'a>(config: &'a Config, id: &str) -> anyhow::Result<&'a StorageBackendConfig> {
    config
        .storage
        .backends
        .iter()
        .find(|b| b.id == id)
        .with_context(|| format!("unknown storage backend `{id}` (check config.toml)"))
}

fn runtime() -> anyhow::Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?)
}

pub fn sync_status(json: bool) -> anyhow::Result<()> {
    let queue = open_queue()?;
    let s = queue.summary()?;
    let by_backend = queue.summary_by_backend()?;
    if json {
        let failed: Vec<_> = queue
            .list(Some(SyncState::Failed))?
            .into_iter()
            .map(|job| {
                serde_json::json!({
                    "clip_id": job.clip_id,
                    "backend_id": job.backend_id,
                    "error": job.last_error,
                })
            })
            .collect();
        let per_backend: serde_json::Map<String, serde_json::Value> = by_backend
            .into_iter()
            .map(|(id, summary)| (id, serde_json::to_value(summary).unwrap_or_default()))
            .collect();
        let report = serde_json::json!({
            "summary": s,
            "by_backend": per_backend,
            "failed": failed,
        });
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }
    println!(
        "queued: {} | uploading: {} | synced: {} | failed: {} | remote_only: {}",
        s.queued, s.uploading, s.synced, s.failed, s.remote_only
    );
    if by_backend.len() > 1 {
        println!("\nBy backend:");
        for (backend_id, b) in &by_backend {
            println!(
                "  {backend_id}: queued {} | uploading {} | synced {} | failed {} | remote_only {}",
                b.queued, b.uploading, b.synced, b.failed, b.remote_only
            );
        }
    }
    let failed = queue.list(Some(SyncState::Failed))?;
    if !failed.is_empty() {
        println!("\nFailed jobs:");
        for job in failed {
            println!(
                "  {} -> {} ({})",
                job.clip_id,
                job.backend_id,
                job.last_error.as_deref().unwrap_or("unknown error")
            );
        }
    }
    Ok(())
}

pub fn sync_retry(clip_id: Option<&str>) -> anyhow::Result<()> {
    let queue = open_queue()?;
    let n = queue.retry_failed(clip_id)?;
    println!("re-queued {n} failed upload(s)");
    Ok(())
}

pub fn sync_run() -> anyhow::Result<()> {
    let config = load_config()?;
    let queue = Arc::new(open_queue()?);
    // Only reset interrupted `uploading` jobs when `spoold` is not running;
    // otherwise we could re-queue an upload that `spoold` is actively running.
    if spool_ipc::Client::connect().is_err() {
        queue.recover_interrupted()?;
    }

    let secrets: Arc<dyn SecretStore> = Arc::new(KeychainSecrets::default());
    let mut backends: Vec<Arc<dyn StorageBackend>> = Vec::new();
    for cfg in &config.storage.backends {
        if !cfg.enabled {
            continue;
        }
        match build_backend(cfg, &secrets) {
            Ok(b) => backends.push(b),
            Err(e) => eprintln!("warning: skipping backend `{}`: {e}", cfg.id),
        }
    }

    let (_tx, rx) = watch::channel(false);
    let engine = SyncEngine::new(queue.clone(), backends, config.storage.sync, rx);
    let rt = runtime()?;
    let processed = rt.block_on(engine.drain_due())?;
    let s = queue.summary()?;
    println!(
        "processed {processed} job(s) (queued: {}, synced: {}, failed: {})",
        s.queued, s.synced, s.failed
    );
    Ok(())
}

pub fn sync_rebuild(backend_id: &str) -> anyhow::Result<()> {
    let config = load_config()?;
    let cfg = find_backend(&config, backend_id)?;
    let secrets: Arc<dyn SecretStore> = Arc::new(KeychainSecrets::default());
    let backend = build_backend(cfg, &secrets)?;
    let rt = runtime()?;
    let records = rt.block_on(rebuild_from_remote(backend.as_ref()))?;
    println!(
        "found {} remote clip(s) on `{}`:",
        records.len(),
        backend.id()
    );
    for rec in records {
        println!(
            "  {}  {}  {}",
            rec.sidecar.id, rec.sidecar.game.name, rec.remote_media_path
        );
    }
    Ok(())
}

pub fn storage_list() -> anyhow::Result<()> {
    let config = load_config()?;
    if config.storage.backends.is_empty() {
        println!("no external storage backends configured in config.toml");
        return Ok(());
    }
    for b in &config.storage.backends {
        let kind = match &b.kind {
            StorageBackendKind::S3 { .. } => "s3",
            StorageBackendKind::WebDav { .. } => "webdav",
            StorageBackendKind::GDrive { .. } => "gdrive",
            StorageBackendKind::OneDrive { .. } => "onedrive",
            StorageBackendKind::Dropbox { .. } => "dropbox",
            StorageBackendKind::Sftp { .. } => "sftp",
            StorageBackendKind::Local { .. } => "local",
        };
        let state = if b.enabled { "enabled" } else { "disabled" };
        let enc = if b.encrypt { ", encrypted" } else { "" };
        println!(
            "{}  [{}]  {}  (root: {}, {}{})",
            b.id, kind, b.name, b.root, state, enc
        );
    }
    Ok(())
}

pub fn storage_test(backend_id: &str) -> anyhow::Result<()> {
    let config = load_config()?;
    let cfg = find_backend(&config, backend_id)?;
    let secrets: Arc<dyn SecretStore> = Arc::new(KeychainSecrets::default());
    let backend = build_backend(cfg, &secrets)?;
    let rt = runtime()?;
    let _ = rt.block_on(backend.probe(backend.root()))?;
    println!(
        "connection to `{}` OK (root: `{}`)",
        backend.id(),
        backend.root()
    );
    Ok(())
}

pub fn storage_set_s3(
    backend_id: &str,
    access_key_id: &str,
    secret_access_key: &str,
) -> anyhow::Result<()> {
    let config = load_config()?;
    let _ = find_backend(&config, backend_id)?;
    let secrets = KeychainSecrets::default();
    store_credentials(
        &secrets,
        backend_id,
        &S3Credentials {
            access_key_id: access_key_id.to_owned(),
            secret_access_key: secret_access_key.to_owned(),
        },
    )?;
    println!("stored S3 credentials for `{backend_id}` in the OS keychain");
    Ok(())
}

pub fn storage_set_webdav(backend_id: &str, password: &str) -> anyhow::Result<()> {
    let config = load_config()?;
    let _ = find_backend(&config, backend_id)?;
    let secrets = KeychainSecrets::default();
    store_credentials(
        &secrets,
        backend_id,
        &WebDavCredentials {
            password: password.to_owned(),
        },
    )?;
    println!("stored WebDAV password for `{backend_id}` in the OS keychain");
    Ok(())
}

pub fn storage_login(backend_id: &str) -> anyhow::Result<()> {
    let config = load_config()?;
    let cfg = find_backend(&config, backend_id)?;
    let (provider, client_id) = match &cfg.kind {
        StorageBackendKind::GDrive { client_id } => (OAuthProvider::GDRIVE, client_id.as_deref()),
        StorageBackendKind::OneDrive { client_id } => {
            (OAuthProvider::ONEDRIVE, client_id.as_deref())
        }
        StorageBackendKind::Dropbox { client_id } => (OAuthProvider::DROPBOX, client_id.as_deref()),
        _ => bail!("backend `{backend_id}` does not use OAuth sign-in"),
    };
    let secrets = KeychainSecrets::default();
    let client = provider.client(client_id, backend_id, &secrets)?;
    let rt = runtime()?;
    rt.block_on(async {
        let pending = PendingAuth::start(provider, client).await?;
        println!("Open this URL in your browser to authorize Spool:\n");
        println!("  {}\n", pending.authorize_url);
        println!("Waiting for browser callback...");
        let _tokens = pending.finish(backend_id, &secrets).await?;
        println!("signed in to `{backend_id}` (tokens saved in the OS keychain)");
        Ok::<(), anyhow::Error>(())
    })
}

pub fn storage_logout(backend_id: &str) -> anyhow::Result<()> {
    let secrets = KeychainSecrets::default();
    delete_credentials(&secrets, backend_id)?;
    println!("removed credentials for `{backend_id}` from the OS keychain");
    Ok(())
}

/// Shows whether a client-side `age` encryption key is stored in the OS keychain (STO-11).
pub fn storage_key_status() -> anyhow::Result<()> {
    let secrets = KeychainSecrets::default();
    match load_identity(&secrets)? {
        Some(identity) => {
            println!("encryption key configured in the OS keychain");
            println!("public key: {}", public_key(&identity));
        }
        None => {
            println!("no encryption key configured (run `spool storage key generate`)");
        }
    }
    Ok(())
}

/// Generates a new `age` encryption key and saves it in the OS keychain (STO-11).
pub fn storage_key_generate(force: bool) -> anyhow::Result<()> {
    let secrets = KeychainSecrets::default();
    if !force && load_identity(&secrets)?.is_some() {
        bail!(
            "an encryption key is already stored in the OS keychain; \
             back it up with `spool storage key export` first, then pass `--force` to replace it"
        );
    }
    let identity = generate_identity();
    store_identity(&secrets, &identity)?;
    println!("generated new age encryption key and saved it in the OS keychain");
    println!("public key: {}", public_key(&identity));
    println!(
        "run `spool storage key export` and store the recovery key somewhere safe: \
         without it, encrypted clips cannot be decrypted"
    );
    Ok(())
}

/// Prints the `age` recovery key file to stdout (STO-11).
pub fn storage_key_export() -> anyhow::Result<()> {
    let secrets = KeychainSecrets::default();
    let identity = load_identity(&secrets)?.context(
        "no encryption key stored in the OS keychain (run `spool storage key generate` first)",
    )?;
    print!("{}", format_recovery_key(&identity));
    Ok(())
}

/// Imports an `age` secret key or recovery key file into the OS keychain (STO-11).
pub fn storage_key_import(raw_key: &str) -> anyhow::Result<()> {
    let identity = parse_identity(raw_key)?;
    let secrets = KeychainSecrets::default();
    store_identity(&secrets, &identity)?;
    println!("imported age encryption key into the OS keychain");
    println!("public key: {}", public_key(&identity));
    Ok(())
}

/// Deletes the stored `age` encryption key from the OS keychain (STO-11).
pub fn storage_key_delete(yes: bool) -> anyhow::Result<()> {
    if !yes {
        bail!(
            "deleting the encryption key makes encrypted remote clips unreadable unless you have a recovery copy; \
             pass `--yes` to confirm"
        );
    }
    let secrets = KeychainSecrets::default();
    delete_identity(&secrets)?;
    println!("removed age encryption key from the OS keychain");
    Ok(())
}

pub fn share_clip(clip_id: &str, backend_id: Option<&str>) -> anyhow::Result<()> {
    let (config, queue) = (load_config()?, open_queue()?);
    let secrets: Arc<dyn SecretStore> = Arc::new(KeychainSecrets::default());
    let link = runtime()?.block_on(clip_share_link(
        &config, &queue, &secrets, clip_id, backend_id,
    ))?;
    println!(
        "{}",
        link.with_context(|| format!("clip `{clip_id}` is not synced to any matching backend"))?
    );
    Ok(())
}

/// Saves the Discord webhook in the OS keychain (SHR-03).
pub fn discord_webhook(url: &str) -> anyhow::Result<()> {
    store_webhook(&KeychainSecrets::default(), url)?;
    println!("Discord webhook saved in the OS keychain");
    Ok(())
}

/// Forgets the Discord webhook.
pub fn discord_forget() -> anyhow::Result<()> {
    KeychainSecrets::default().delete(WEBHOOK_SECRET_KEY)?;
    println!("Discord webhook removed from the OS keychain");
    Ok(())
}

/// Posts a clip to the Discord webhook (SHR-03): the file when a webhook
/// takes it, else its share link (SHR-02) when it is synced.
pub fn discord_post(clip: &str, message: &str) -> anyhow::Result<()> {
    let (config, queue) = (load_config()?, open_queue()?);
    let secrets: Arc<dyn SecretStore> = Arc::new(KeychainSecrets::default());
    runtime()?.block_on(discord::post_clip(
        &config,
        &queue,
        &secrets,
        std::path::Path::new(clip),
        message,
    ))?;
    println!("Posted to Discord");
    Ok(())
}

/// Saves the client secret of a backend's own OAuth client (`client_id` in
/// config.toml) in the OS keychain: Google's desktop clients need it.
pub fn storage_set_client_secret(backend_id: &str, secret: &str) -> anyhow::Result<()> {
    let config = load_config()?;
    find_backend(&config, backend_id)?;
    KeychainSecrets::default().set(&client_secret_key(backend_id), secret.trim())?;
    println!("stored the OAuth client secret for `{backend_id}` in the OS keychain");
    Ok(())
}
