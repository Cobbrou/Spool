//! Secret storage abstraction (PRV-03): OAuth tokens, S3 access keys and
//! passwords are never stored in `config.toml`; they live in the OS keychain
//! (implemented in `spool-platform`) behind [`SecretStore`].

use std::collections::HashMap;
use std::sync::RwLock;

use serde::{Deserialize, Serialize};

use crate::StorageError;

/// Platform-agnostic secret store (OS keychain in production, in-memory in tests).
pub trait SecretStore: Send + Sync {
    fn get(&self, key: &str) -> Result<Option<String>, StorageError>;
    fn set(&self, key: &str, value: &str) -> Result<(), StorageError>;
    fn delete(&self, key: &str) -> Result<(), StorageError>;
}

/// In-memory secret store for tests and ephemeral sessions.
#[derive(Debug, Default)]
pub struct MemorySecretStore {
    entries: RwLock<HashMap<String, String>>,
}

impl MemorySecretStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl SecretStore for MemorySecretStore {
    fn get(&self, key: &str) -> Result<Option<String>, StorageError> {
        let guard = self
            .entries
            .read()
            .map_err(|e| StorageError::SecretStore(format!("lock poisoned: {e}")))?;
        Ok(guard.get(key).cloned())
    }

    fn set(&self, key: &str, value: &str) -> Result<(), StorageError> {
        let mut guard = self
            .entries
            .write()
            .map_err(|e| StorageError::SecretStore(format!("lock poisoned: {e}")))?;
        guard.insert(key.to_owned(), value.to_owned());
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<(), StorageError> {
        let mut guard = self
            .entries
            .write()
            .map_err(|e| StorageError::SecretStore(format!("lock poisoned: {e}")))?;
        guard.remove(key);
        Ok(())
    }
}

/// Keychain account key for a storage backend's credentials JSON blob.
pub fn backend_secret_key(backend_id: &str) -> String {
    format!("storage:{backend_id}")
}

/// Credentials stored in the OS keychain for S3-compatible backends (STO-04).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct S3Credentials {
    pub access_key_id: String,
    pub secret_access_key: String,
}

/// Credentials stored in the OS keychain for WebDAV / Nextcloud (STO-05).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebDavCredentials {
    pub password: String,
}

/// Credentials stored in the OS keychain for SFTP (STO-07).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SftpCredentials {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_passphrase: Option<String>,
}

/// OAuth 2.0 token bundle stored in the OS keychain (STO-03, STO-06, PRV-03).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthTokens {
    pub access_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    /// Unix epoch timestamp in seconds when `access_token` expires.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_unix: Option<i64>,
}

impl OAuthTokens {
    /// Returns `true` if the access token is expired or within 60 seconds of expiring.
    pub fn is_expired(&self, now_unix: i64) -> bool {
        self.expires_at_unix
            .is_some_and(|exp| now_unix >= exp.saturating_sub(60))
    }
}

/// Stores typed credentials for `backend_id` as JSON in `store`.
pub fn store_credentials<T: Serialize>(
    store: &dyn SecretStore,
    backend_id: &str,
    creds: &T,
) -> Result<(), StorageError> {
    let json = serde_json::to_string(creds)?;
    store.set(&backend_secret_key(backend_id), &json)
}

/// Loads typed credentials for `backend_id` from `store`.
pub fn load_credentials<T: for<'de> Deserialize<'de>>(
    store: &dyn SecretStore,
    backend_id: &str,
) -> Result<Option<T>, StorageError> {
    let Some(raw) = store.get(&backend_secret_key(backend_id))? else {
        return Ok(None);
    };
    let parsed = serde_json::from_str(&raw)?;
    Ok(Some(parsed))
}

/// Removes stored credentials for `backend_id` from `store`.
pub fn delete_credentials(store: &dyn SecretStore, backend_id: &str) -> Result<(), StorageError> {
    store.delete(&backend_secret_key(backend_id))
}
