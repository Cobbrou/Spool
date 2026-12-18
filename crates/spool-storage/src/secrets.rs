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
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct S3Credentials {
    pub access_key_id: String,
    pub secret_access_key: String,
}

impl std::fmt::Debug for S3Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("S3Credentials")
            .field("access_key_id", &self.access_key_id)
            .field("secret_access_key", &"[REDACTED]")
            .finish()
    }
}

/// Credentials stored in the OS keychain for WebDAV / Nextcloud (STO-05).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebDavCredentials {
    pub password: String,
}

impl std::fmt::Debug for WebDavCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebDavCredentials")
            .field("password", &"[REDACTED]")
            .finish()
    }
}

/// Credentials stored in the OS keychain for SFTP (STO-07).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SftpCredentials {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_passphrase: Option<String>,
}

impl std::fmt::Debug for SftpCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SftpCredentials")
            .field("password", &self.password.as_ref().map(|_| "[REDACTED]"))
            .field(
                "key_passphrase",
                &self.key_passphrase.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

/// OAuth 2.0 token bundle stored in the OS keychain (STO-03, STO-06, PRV-03).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthTokens {
    pub access_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    /// Unix epoch timestamp in seconds when `access_token` expires.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_unix: Option<i64>,
}

impl std::fmt::Debug for OAuthTokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OAuthTokens")
            .field("access_token", &"[REDACTED]")
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("expires_at_unix", &self.expires_at_unix)
            .finish()
    }
}

impl OAuthTokens {
    /// Returns `true` if the access token is expired or within 60 seconds of expiring.
    pub fn is_expired(&self, now_unix: i64) -> bool {
        self.expires_at_unix
            .is_some_and(|exp| now_unix >= exp.saturating_sub(60))
    }
}

/// Maximum bytes per keychain entry. Windows Credential Manager enforces
/// `CRED_MAX_CREDENTIAL_BLOB_SIZE` = 2560 bytes (UTF-16 encoded in `keyring`,
/// so ~1280 ASCII characters). Keeping chunks <= 1000 bytes guarantees large
/// OAuth JWT bundles (such as OneDrive / Entra ID tokens) always fit.
const MAX_CHUNK_BYTES: usize = 1000;

#[derive(Serialize, Deserialize)]
struct ChunkManifest {
    #[serde(rename = "__spool_chunks")]
    chunks: usize,
}

fn chunk_key(backend_id: &str, index: usize) -> String {
    format!("{}:part:{index}", backend_secret_key(backend_id))
}

fn parse_manifest(raw: &str) -> Option<usize> {
    if !raw.starts_with("{\"__spool_chunks\":") {
        return None;
    }
    serde_json::from_str::<ChunkManifest>(raw)
        .ok()
        .map(|m| m.chunks)
}

fn split_utf8_chunks(s: &str, max_bytes: usize) -> Vec<&str> {
    let mut chunks = Vec::new();
    let mut start = 0;
    while start < s.len() {
        let mut end = (start + max_bytes).min(s.len());
        while end > start && !s.is_char_boundary(end) {
            end -= 1;
        }
        chunks.push(&s[start..end]);
        start = end;
    }
    chunks
}

/// Stores typed credentials for `backend_id` as JSON in `store`, transparently
/// splitting payloads larger than [`MAX_CHUNK_BYTES`] across indexed entries so
/// Windows Credential Manager's 2560-byte blob limit is never exceeded.
pub fn store_credentials<T: Serialize>(
    store: &dyn SecretStore,
    backend_id: &str,
    creds: &T,
) -> Result<(), StorageError> {
    let key = backend_secret_key(backend_id);
    let old_chunks = store
        .get(&key)?
        .and_then(|raw| parse_manifest(&raw))
        .unwrap_or(0);

    let json = serde_json::to_string(creds)?;
    let new_chunks = if json.len() <= MAX_CHUNK_BYTES {
        store.set(&key, &json)?;
        0
    } else {
        let parts = split_utf8_chunks(&json, MAX_CHUNK_BYTES);
        for (i, part) in parts.iter().enumerate() {
            store.set(&chunk_key(backend_id, i), part)?;
        }
        let manifest = serde_json::to_string(&ChunkManifest {
            chunks: parts.len(),
        })?;
        store.set(&key, &manifest)?;
        parts.len()
    };

    for i in new_chunks..old_chunks {
        let _ = store.delete(&chunk_key(backend_id, i));
    }
    Ok(())
}

/// Loads typed credentials for `backend_id` from `store`.
pub fn load_credentials<T: for<'de> Deserialize<'de>>(
    store: &dyn SecretStore,
    backend_id: &str,
) -> Result<Option<T>, StorageError> {
    let Some(raw) = store.get(&backend_secret_key(backend_id))? else {
        return Ok(None);
    };
    let full = if let Some(count) = parse_manifest(&raw) {
        let mut buf = String::with_capacity(count * MAX_CHUNK_BYTES);
        for i in 0..count {
            let part = store.get(&chunk_key(backend_id, i))?.ok_or_else(|| {
                StorageError::SecretStore(format!(
                    "missing credential chunk {i}/{count} for `{backend_id}`"
                ))
            })?;
            buf.push_str(&part);
        }
        buf
    } else {
        raw
    };
    let parsed = serde_json::from_str(&full)?;
    Ok(Some(parsed))
}

/// Removes stored credentials (and any split chunks) for `backend_id` from `store`.
pub fn delete_credentials(store: &dyn SecretStore, backend_id: &str) -> Result<(), StorageError> {
    let key = backend_secret_key(backend_id);
    if let Some(count) = store.get(&key)?.and_then(|raw| parse_manifest(&raw)) {
        for i in 0..count {
            let _ = store.delete(&chunk_key(backend_id, i));
        }
    }
    store.delete(&key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_oauth_tokens_are_chunked_and_cleaned_up() {
        let store = MemorySecretStore::new();
        let big = OAuthTokens {
            access_token: "a".repeat(2200),
            refresh_token: Some("r".repeat(1500)),
            expires_at_unix: Some(1_900_000_000),
        };
        store_credentials(&store, "onedrive", &big).unwrap();

        // Every stored entry stays well below Windows Credential Manager's limit.
        let entries = store.entries.read().unwrap();
        assert!(entries.len() > 2, "expected chunked storage");
        for (k, v) in entries.iter() {
            assert!(
                v.len() <= MAX_CHUNK_BYTES,
                "entry `{k}` exceeds {MAX_CHUNK_BYTES} bytes ({})",
                v.len()
            );
        }
        drop(entries);

        let loaded: OAuthTokens = load_credentials(&store, "onedrive").unwrap().unwrap();
        assert_eq!(loaded, big);

        // Overwriting with a small token removes the stale chunks.
        let small = OAuthTokens {
            access_token: "short".into(),
            refresh_token: None,
            expires_at_unix: None,
        };
        store_credentials(&store, "onedrive", &small).unwrap();
        assert_eq!(store.entries.read().unwrap().len(), 1);
        assert_eq!(
            load_credentials::<OAuthTokens>(&store, "onedrive")
                .unwrap()
                .unwrap(),
            small
        );

        // Re-store large and delete all chunks.
        store_credentials(&store, "onedrive", &big).unwrap();
        delete_credentials(&store, "onedrive").unwrap();
        assert!(store.entries.read().unwrap().is_empty());
    }
}
