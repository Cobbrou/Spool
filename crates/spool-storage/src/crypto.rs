//! Client-side `age` encryption for external storage backends (STO-11,
//! `docs/storage.md` §6).
//!
//! Clips, portable `.spool.json` sidecars and thumbnails are encrypted with a
//! standard `age` identity stored in the OS keychain (`encryption:age`) before
//! upload and stored remotely with a `.age` suffix so they remain decryptable
//! outside Spool with `age -d -i recovery.txt`.
//!
//! Newly generated keys use `age`'s hybrid post-quantum ML-KEM-768 + X25519
//! identity (`AGE-SECRET-KEY-PQ-1...` / `age1pq1...`), while importing also
//! accepts classic X25519 keys (`AGE-SECRET-KEY-1...`).
//!
//! Public share links are disabled on encrypted backends by design.

use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use age::secrecy::ExposeSecret;
use async_trait::async_trait;
use bytes::Bytes;
use sha2::{Digest, Sha256};
use url::Url;

use crate::StorageError;
use crate::backend::{Quota, RemoteEntry, RemoteStat, StorageBackend, UploadOptions};
use crate::secrets::SecretStore;

/// Keychain account key for Spool's `age` secret identity (STO-11).
pub const ENCRYPTION_KEY_SECRET: &str = "encryption:age";

/// Suffix appended to every remote object stored by [`EncryptedBackend`].
pub const AGE_SUFFIX: &str = ".age";

/// Streaming I/O buffer size (256 KiB).
const STREAM_BUF_BYTES: usize = 256 * 1024;

/// An `age` secret identity: hybrid post-quantum (`AGE-SECRET-KEY-PQ-1...`)
/// for newly generated keys, or classic X25519 (`AGE-SECRET-KEY-1...`) when
/// imported by the user.
pub enum AgeIdentity {
    Pq(Box<age::pq::Identity>),
    X25519(Box<age::x25519::Identity>),
}

impl AgeIdentity {
    /// Generates a fresh hybrid post-quantum `age` identity.
    pub fn generate() -> Self {
        Self::Pq(Box::new(age::pq::Identity::generate()))
    }

    /// Returns the Bech32 public key (`age1pq1...` or `age1...`).
    pub fn public_key(&self) -> String {
        match self {
            Self::Pq(id) => id.to_public().to_string(),
            Self::X25519(id) => id.to_public().to_string(),
        }
    }

    fn secret_string(&self) -> age::secrecy::SecretString {
        match self {
            Self::Pq(id) => id.to_string(),
            Self::X25519(id) => id.to_string(),
        }
    }

    fn as_age_identity(&self) -> &dyn age::Identity {
        match self {
            Self::Pq(id) => id.as_ref(),
            Self::X25519(id) => id.as_ref(),
        }
    }

    fn make_encryptor(&self) -> Result<age::Encryptor, StorageError> {
        match self {
            Self::Pq(id) => {
                let recipient = id.to_public();
                let recipients: [&dyn age::Recipient; 1] = [&recipient];
                age::Encryptor::with_recipients(recipients.into_iter())
            }
            Self::X25519(id) => {
                let recipient = id.to_public();
                let recipients: [&dyn age::Recipient; 1] = [&recipient];
                age::Encryptor::with_recipients(recipients.into_iter())
            }
        }
        .map_err(|e| StorageError::Crypto(format!("failed to initialize age encryptor: {e}")))
    }
}

/// Generates a fresh `age` identity.
pub fn generate_identity() -> AgeIdentity {
    AgeIdentity::generate()
}

/// Parses an `age` secret key from either a bare secret key string
/// (`AGE-SECRET-KEY-PQ-1...` or `AGE-SECRET-KEY-1...`) or a standard `age`
/// recovery key file containing `#` comment lines.
pub fn parse_identity(input: &str) -> Result<AgeIdentity, StorageError> {
    let key_line = input
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('#'))
        .ok_or_else(|| {
            StorageError::Crypto("no `AGE-SECRET-KEY-...` line found in input".into())
        })?;
    if let Ok(pq) = age::pq::Identity::from_str(key_line) {
        return Ok(AgeIdentity::Pq(Box::new(pq)));
    }
    if let Ok(classic) = age::x25519::Identity::from_str(key_line) {
        return Ok(AgeIdentity::X25519(Box::new(classic)));
    }
    Err(StorageError::Crypto(
        "invalid age secret key (expected `AGE-SECRET-KEY-PQ-1...` or `AGE-SECRET-KEY-1...`)"
            .into(),
    ))
}

/// Returns the Bech32 public key (`age1pq1...` or `age1...`) for `identity`.
pub fn public_key(identity: &AgeIdentity) -> String {
    identity.public_key()
}

/// Formats `identity` as a standard `age` identity file suitable for saving
/// as a recovery key and passing directly to `age -d -i <file>`.
pub fn format_recovery_key(identity: &AgeIdentity) -> String {
    let pubkey = public_key(identity);
    let secret = identity.secret_string();
    format!(
        "# Spool client-side encryption recovery key (age)\n\
         # Keep this safe. Without it, encrypted clips cannot be decrypted.\n\
         # public key: {pubkey}\n\
         {}\n",
        secret.expose_secret()
    )
}

/// Saves `identity` in `store` under [`ENCRYPTION_KEY_SECRET`].
pub fn store_identity(store: &dyn SecretStore, identity: &AgeIdentity) -> Result<(), StorageError> {
    let secret = identity.secret_string();
    store.set(ENCRYPTION_KEY_SECRET, secret.expose_secret())
}

/// Loads the stored `age` identity from `store`, if configured.
pub fn load_identity(store: &dyn SecretStore) -> Result<Option<AgeIdentity>, StorageError> {
    let Some(raw) = store.get(ENCRYPTION_KEY_SECRET)? else {
        return Ok(None);
    };
    parse_identity(&raw).map(Some)
}

/// Removes the stored `age` identity from `store`.
pub fn delete_identity(store: &dyn SecretStore) -> Result<(), StorageError> {
    store.delete(ENCRYPTION_KEY_SECRET)
}

/// Encrypts `plaintext` in memory for `identity`'s public key.
pub fn encrypt_bytes(identity: &AgeIdentity, plaintext: &[u8]) -> Result<Vec<u8>, StorageError> {
    let encryptor = identity.make_encryptor()?;
    let mut out = Vec::with_capacity(plaintext.len() + 256);
    let mut writer = encryptor
        .wrap_output(&mut out)
        .map_err(|e| StorageError::Crypto(format!("failed to start age stream: {e}")))?;
    writer
        .write_all(plaintext)
        .map_err(|e| StorageError::Crypto(format!("failed to encrypt bytes: {e}")))?;
    writer
        .finish()
        .map_err(|e| StorageError::Crypto(format!("failed to finalize age stream: {e}")))?;
    Ok(out)
}

/// Decrypts `ciphertext` in memory using `identity`.
pub fn decrypt_bytes(identity: &AgeIdentity, ciphertext: &[u8]) -> Result<Vec<u8>, StorageError> {
    let decryptor = age::Decryptor::new(ciphertext)
        .map_err(|e| StorageError::Crypto(format!("invalid age ciphertext: {e}")))?;
    let identities: [&dyn age::Identity; 1] = [identity.as_age_identity()];
    let mut reader = decryptor
        .decrypt(identities.into_iter())
        .map_err(|e| StorageError::Crypto(format!("failed to decrypt with stored age key: {e}")))?;
    let mut out = Vec::new();
    reader
        .read_to_end(&mut out)
        .map_err(|e| StorageError::Crypto(format!("failed to read decrypted bytes: {e}")))?;
    Ok(out)
}

/// Encrypts `src` to `dst` in a single streaming pass while computing the
/// plaintext SHA-256 digest. Returns `(plaintext_bytes, plaintext_sha256_hex, ciphertext_bytes)`.
pub fn encrypt_file_streaming(
    identity: &AgeIdentity,
    src: &Path,
    dst: &Path,
) -> Result<(u64, String, u64), StorageError> {
    let mut input = BufReader::new(File::open(src).map_err(|source| StorageError::Io {
        path: src.to_owned(),
        source,
    })?);
    let output = BufWriter::new(File::create(dst).map_err(|source| StorageError::Io {
        path: dst.to_owned(),
        source,
    })?);

    let encryptor = identity.make_encryptor()?;
    let mut writer = encryptor
        .wrap_output(output)
        .map_err(|e| StorageError::Crypto(format!("failed to start age stream: {e}")))?;

    let mut buf = vec![0u8; STREAM_BUF_BYTES];
    let mut hasher = Sha256::new();
    let mut plaintext_size: u64 = 0;

    loop {
        let n = input.read(&mut buf).map_err(|source| StorageError::Io {
            path: src.to_owned(),
            source,
        })?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        plaintext_size += n as u64;
        writer
            .write_all(&buf[..n])
            .map_err(|e| StorageError::Crypto(format!("failed to encrypt stream: {e}")))?;
    }

    let mut inner = writer
        .finish()
        .map_err(|e| StorageError::Crypto(format!("failed to finalize age stream: {e}")))?;
    inner.flush().map_err(|source| StorageError::Io {
        path: dst.to_owned(),
        source,
    })?;
    drop(inner);

    let ciphertext_size = fs::metadata(dst)
        .map_err(|source| StorageError::Io {
            path: dst.to_owned(),
            source,
        })?
        .len();

    Ok((
        plaintext_size,
        hex::encode(hasher.finalize()),
        ciphertext_size,
    ))
}

/// Decrypts `src` into `dst` atomically (temporary file next to `dst` +
/// `sync_all` + rename) in a streaming pass.
pub fn decrypt_file_streaming(
    identity: &AgeIdentity,
    src: &Path,
    dst: &Path,
) -> Result<u64, StorageError> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).map_err(|source| StorageError::Io {
            path: parent.to_owned(),
            source,
        })?;
    }

    let input = BufReader::new(File::open(src).map_err(|source| StorageError::Io {
        path: src.to_owned(),
        source,
    })?);
    let decryptor = age::Decryptor::new_buffered(input)
        .map_err(|e| StorageError::Crypto(format!("invalid age file: {e}")))?;
    let identities: [&dyn age::Identity; 1] = [identity.as_age_identity()];
    let mut reader = decryptor
        .decrypt(identities.into_iter())
        .map_err(|e| StorageError::Crypto(format!("failed to decrypt with stored age key: {e}")))?;

    let tmp_path = unique_sibling_temp(dst, "decrypt");
    let _guard = TempFileGuard(tmp_path.clone());

    let mut out_file = File::create(&tmp_path).map_err(|source| StorageError::Io {
        path: tmp_path.clone(),
        source,
    })?;
    let mut buf = vec![0u8; STREAM_BUF_BYTES];
    let mut written: u64 = 0;

    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|e| StorageError::Crypto(format!("failed to decrypt stream: {e}")))?;
        if n == 0 {
            break;
        }
        out_file
            .write_all(&buf[..n])
            .map_err(|source| StorageError::Io {
                path: tmp_path.clone(),
                source,
            })?;
        written += n as u64;
    }

    out_file.sync_all().map_err(|source| StorageError::Io {
        path: tmp_path.clone(),
        source,
    })?;
    drop(out_file);

    fs::rename(&tmp_path, dst).map_err(|source| StorageError::Io {
        path: dst.to_owned(),
        source,
    })?;

    Ok(written)
}

/// Removes a temporary file on drop, ensuring aborted async uploads or errors
/// never leave `.age` staging files behind.
struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn unique_temp_path(tag: &str) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("spool-{tag}-{}-{seq}.age", std::process::id()))
}

fn unique_sibling_temp(dest: &Path, tag: &str) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let name = format!(
        ".{}.{tag}.{}.{seq}.part",
        dest.file_name().and_then(|n| n.to_str()).unwrap_or("spool"),
        std::process::id(),
    );
    dest.with_file_name(name)
}

/// Appends `.age` to a logical remote path.
fn encrypted_remote_path(logical_path: &str) -> String {
    if logical_path.ends_with(AGE_SUFFIX) {
        logical_path.to_owned()
    } else {
        format!("{logical_path}{AGE_SUFFIX}")
    }
}

/// [`StorageBackend`] decorator that transparently encrypts uploads and
/// decrypts downloads using `age` (STO-11).
pub struct EncryptedBackend {
    inner: Arc<dyn StorageBackend>,
    identity: Arc<AgeIdentity>,
}

impl EncryptedBackend {
    pub fn new(inner: Arc<dyn StorageBackend>, identity: Arc<AgeIdentity>) -> Self {
        Self { inner, identity }
    }
}

#[async_trait]
impl StorageBackend for EncryptedBackend {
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
        let tmp_path = unique_temp_path("enc");
        let _guard = TempFileGuard(tmp_path.clone());

        let identity = Arc::clone(&self.identity);
        let src = local_path.to_owned();
        let dst = tmp_path.clone();
        let (plaintext_size, plaintext_sha256, ciphertext_size) =
            tokio::task::spawn_blocking(move || encrypt_file_streaming(&identity, &src, &dst))
                .await
                .map_err(|e| StorageError::Io {
                    path: local_path.to_owned(),
                    source: io::Error::other(e.to_string()),
                })??;

        let remote_key = encrypted_remote_path(remote_path);
        let enc_options = UploadOptions {
            content_type: Some("application/octet-stream".to_owned()),
            ..options
        };
        let remote_stat = self
            .inner
            .upload_file(&tmp_path, &remote_key, enc_options)
            .await?;

        if remote_stat.size != ciphertext_size {
            return Err(StorageError::Verification {
                path: remote_key,
                reason: format!(
                    "remote encrypted size {} bytes does not match local ciphertext {} bytes",
                    remote_stat.size, ciphertext_size
                ),
            });
        }

        // Report plaintext size and plaintext SHA-256 to the sync engine so
        // verification and the portable sidecar match the local clip.
        Ok(RemoteStat {
            size: plaintext_size,
            etag: remote_stat.etag,
            content_md5: remote_stat.content_md5,
            sha256: Some(plaintext_sha256),
        })
    }

    async fn upload_bytes(
        &self,
        data: Bytes,
        remote_path: &str,
        _content_type: Option<&str>,
    ) -> Result<RemoteStat, StorageError> {
        let plaintext_len = data.len() as u64;
        let identity = Arc::clone(&self.identity);
        let ciphertext = tokio::task::spawn_blocking(move || encrypt_bytes(&identity, &data))
            .await
            .map_err(|e| StorageError::Crypto(format!("encryption task failed: {e}")))??;
        let ciphertext_len = ciphertext.len() as u64;

        let remote_key = encrypted_remote_path(remote_path);
        let remote_stat = self
            .inner
            .upload_bytes(
                Bytes::from(ciphertext),
                &remote_key,
                Some("application/octet-stream"),
            )
            .await?;

        if remote_stat.size != ciphertext_len {
            return Err(StorageError::Verification {
                path: remote_key,
                reason: format!(
                    "remote encrypted size {} bytes does not match local ciphertext {} bytes",
                    remote_stat.size, ciphertext_len
                ),
            });
        }

        Ok(RemoteStat {
            size: plaintext_len,
            etag: remote_stat.etag,
            content_md5: remote_stat.content_md5,
            sha256: remote_stat.sha256,
        })
    }

    async fn download_file(
        &self,
        remote_path: &str,
        local_dest: &Path,
    ) -> Result<(), StorageError> {
        let remote_key = encrypted_remote_path(remote_path);
        let tmp_enc = unique_temp_path("dec");
        let _guard = TempFileGuard(tmp_enc.clone());

        self.inner.download_file(&remote_key, &tmp_enc).await?;

        let identity = Arc::clone(&self.identity);
        let dest = local_dest.to_owned();
        tokio::task::spawn_blocking(move || decrypt_file_streaming(&identity, &tmp_enc, &dest))
            .await
            .map_err(|e| StorageError::Io {
                path: local_dest.to_owned(),
                source: io::Error::other(e.to_string()),
            })??;
        Ok(())
    }

    async fn read_bytes(&self, remote_path: &str) -> Result<Bytes, StorageError> {
        let remote_key = encrypted_remote_path(remote_path);
        let ciphertext = self.inner.read_bytes(&remote_key).await?;
        let identity = Arc::clone(&self.identity);
        let plaintext = tokio::task::spawn_blocking(move || decrypt_bytes(&identity, &ciphertext))
            .await
            .map_err(|e| StorageError::Crypto(format!("decryption task failed: {e}")))??;
        Ok(Bytes::from(plaintext))
    }

    async fn stat(&self, remote_path: &str) -> Result<RemoteStat, StorageError> {
        let remote_key = encrypted_remote_path(remote_path);
        self.inner.stat(&remote_key).await
    }

    async fn delete(&self, remote_path: &str) -> Result<(), StorageError> {
        let remote_key = encrypted_remote_path(remote_path);
        self.inner.delete(&remote_key).await
    }

    async fn list(&self, prefix: &str) -> Result<Vec<RemoteEntry>, StorageError> {
        let entries = self.inner.list(prefix).await?;
        Ok(entries
            .into_iter()
            .filter_map(|mut entry| {
                let logical = entry.path.strip_suffix(AGE_SUFFIX)?;
                entry.path = logical.to_owned();
                Some(entry)
            })
            .collect())
    }

    async fn probe(&self, prefix: &str) -> Result<usize, StorageError> {
        self.inner.probe(prefix).await
    }

    async fn share_link(&self, _remote_path: &str) -> Result<Option<Url>, StorageError> {
        Err(StorageError::Unsupported {
            backend: self.inner.id().to_owned(),
            operation: "share links (disabled when client-side encryption is enabled)".into(),
        })
    }

    async fn quota(&self) -> Result<Option<Quota>, StorageError> {
        self.inner.quota().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::OpenDalBackend;
    use crate::secrets::MemorySecretStore;

    #[test]
    fn recovery_key_round_trip_and_keychain_storage() {
        let store = MemorySecretStore::new();
        assert!(load_identity(&store).unwrap().is_none());

        let id = generate_identity();
        let pub_before = public_key(&id);
        assert!(pub_before.starts_with("age1pq1"));

        let recovery = format_recovery_key(&id);
        assert!(recovery.contains(&pub_before));
        assert!(recovery.contains("AGE-SECRET-KEY-PQ-1"));

        let parsed = parse_identity(&recovery).unwrap();
        assert_eq!(public_key(&parsed), pub_before);

        store_identity(&store, &parsed).unwrap();
        let loaded = load_identity(&store).unwrap().unwrap();
        assert_eq!(public_key(&loaded), pub_before);

        delete_identity(&store).unwrap();
        assert!(load_identity(&store).unwrap().is_none());
    }

    #[test]
    fn parses_classic_x25519_age_key() {
        #[allow(deprecated)]
        let classic = age::x25519::Identity::generate();
        let raw = classic.to_string();
        let id = parse_identity(raw.expose_secret()).unwrap();
        assert!(public_key(&id).starts_with("age1"));
        let ct = encrypt_bytes(&id, b"classic key works").unwrap();
        assert_eq!(decrypt_bytes(&id, &ct).unwrap(), b"classic key works");
    }

    #[test]
    fn invalid_key_is_rejected() {
        assert!(parse_identity("").is_err());
        assert!(parse_identity("# only comments\n").is_err());
        assert!(parse_identity("not-a-valid-age-key").is_err());
    }

    #[test]
    fn encrypt_decrypt_bytes_and_wrong_key_fails() {
        let id = generate_identity();
        let other = generate_identity();
        let plaintext = b"hello encrypted spool clip metadata";

        let ciphertext = encrypt_bytes(&id, plaintext).unwrap();
        assert_ne!(ciphertext.as_slice(), plaintext);
        assert!(ciphertext.starts_with(b"age-encryption.org/v1\n"));

        let decrypted = decrypt_bytes(&id, &ciphertext).unwrap();
        assert_eq!(decrypted.as_slice(), plaintext);

        assert!(decrypt_bytes(&other, &ciphertext).is_err());
    }

    #[tokio::test]
    async fn encrypted_backend_round_trip_and_blocks_share_links() {
        let tmp = tempfile::tempdir().unwrap();
        let local_clip = tmp.path().join("clip.mp4");
        let payload: Vec<u8> = (0..(200 * 1024)).map(|i| (i % 251) as u8).collect();
        fs::write(&local_clip, &payload).unwrap();

        let inner: Arc<dyn StorageBackend> =
            Arc::new(OpenDalBackend::memory("enc-mem", "Spool").unwrap());
        let id = Arc::new(generate_identity());
        let enc = EncryptedBackend::new(Arc::clone(&inner), Arc::clone(&id));

        let stat = enc
            .upload_file(
                &local_clip,
                "Spool/Game/2026-12/clip.mp4",
                UploadOptions::default(),
            )
            .await
            .unwrap();
        assert_eq!(stat.size, payload.len() as u64);
        assert!(stat.sha256.is_some());

        // Inner backend stores ciphertext under `.age` suffix.
        let raw_entries = inner.list("Spool").await.unwrap();
        assert_eq!(raw_entries.len(), 1);
        assert_eq!(raw_entries[0].path, "Spool/Game/2026-12/clip.mp4.age");
        let raw_bytes = inner.read_bytes(&raw_entries[0].path).await.unwrap();
        assert!(raw_bytes.starts_with(b"age-encryption.org/v1\n"));
        assert_ne!(raw_bytes.as_ref(), payload.as_slice());

        // Logical listing strips `.age`.
        let logical_entries = enc.list("Spool").await.unwrap();
        assert_eq!(logical_entries.len(), 1);
        assert_eq!(logical_entries[0].path, "Spool/Game/2026-12/clip.mp4");

        // Download decrypts back to exact plaintext.
        let restored = tmp.path().join("restored.mp4");
        enc.download_file("Spool/Game/2026-12/clip.mp4", &restored)
            .await
            .unwrap();
        assert_eq!(fs::read(&restored).unwrap(), payload);

        // Share links are refused by design.
        let err = enc
            .share_link("Spool/Game/2026-12/clip.mp4")
            .await
            .unwrap_err();
        assert!(matches!(err, StorageError::Unsupported { .. }));

        // Delete removes the `.age` object.
        enc.delete("Spool/Game/2026-12/clip.mp4").await.unwrap();
        assert!(inner.list("Spool").await.unwrap().is_empty());
    }
}
