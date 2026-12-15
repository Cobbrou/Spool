//! External storage backends (Apache OpenDAL, ADR-0005), OAuth 2.0 PKCE
//! desktop sign-in (PRV-03, PRV-04), persistent SQLite sync queue (STO-08),
//! sync rules (STO-10), pause-while-gaming (STO-09) and remote library rebuild
//! (LIB-08), and the Discord webhook that posts a clip or its link (SHR-03).

pub mod backend;
pub mod crypto;
pub mod discord;
pub mod engine;
pub mod error;
pub mod layout;
pub mod oauth;
pub mod queue;
pub mod rules;
pub mod secrets;

pub use backend::{
    OpenDalBackend, ProgressSink, Quota, RemoteEntry, RemoteStat, StorageBackend, TransferProgress,
    UploadOptions, build_backend, clip_share_link, sha256_file,
};
pub use crypto::{
    AGE_SUFFIX, AgeIdentity, ENCRYPTION_KEY_SECRET, EncryptedBackend, decrypt_bytes,
    decrypt_file_streaming, delete_identity, encrypt_bytes, encrypt_file_streaming,
    format_recovery_key, generate_identity, load_identity, parse_identity, public_key,
    store_identity,
};
pub use engine::{RemoteClipRecord, SyncEngine, rebuild_from_remote};
pub use error::StorageError;
pub use layout::{RemoteClipPaths, media_path_from_remote_sidecar, normalize_prefix, remote_paths};
pub use oauth::{
    DROPBOX_SCOPE, GDRIVE_SCOPE, OAuthClient, OAuthProvider, ONEDRIVE_SCOPE, PendingAuth,
    client_secret_key, refresh_tokens,
};
pub use queue::{EnqueueRequest, QueueSummary, SyncJob, SyncQueue, SyncState};
pub use rules::{rule_matches, target_backends};
pub use secrets::{
    MemorySecretStore, OAuthTokens, S3Credentials, SecretStore, SftpCredentials, WebDavCredentials,
    backend_secret_key, delete_credentials, load_credentials, store_credentials,
};
