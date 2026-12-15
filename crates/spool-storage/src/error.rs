//! Error types for external storage and sync, distinguishing transient
//! failures (retryable with backoff) from permanent ones (auth, quota, config).

use std::io;
use std::path::PathBuf;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("storage backend `{backend}` is not configured properly: {message}")]
    Config { backend: String, message: String },

    #[error("missing credentials for backend `{backend}`: {message}")]
    MissingCredentials { backend: String, message: String },

    #[error("authentication failed for backend `{backend}`: {message}")]
    Auth { backend: String, message: String },

    #[error("storage quota exceeded on backend `{backend}`: {message}")]
    QuotaExceeded { backend: String, message: String },

    #[error("rate limited by backend `{backend}`: {message}")]
    RateLimited { backend: String, message: String },

    #[error("network or transient error on backend `{backend}`: {message}")]
    Transient { backend: String, message: String },

    #[error("remote object not found on backend `{backend}`: {path}")]
    NotFound { backend: String, path: String },

    #[error("upload verification failed for `{path}`: {reason}")]
    Verification { path: String, reason: String },

    #[error("operation unsupported on backend `{backend}`: {operation}")]
    Unsupported { backend: String, operation: String },

    #[error("secret store error: {0}")]
    SecretStore(String),

    #[error("OAuth flow failed: {0}")]
    OAuth(String),

    #[error("local I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },

    #[error("sync database error: {0}")]
    Database(#[from] rusqlite::Error),

    #[error("sync database migration error: {0}")]
    Migration(String),

    #[error("serialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("cannot post to Discord: {0}")]
    Discord(String),

    #[error("encryption error: {0}")]
    Crypto(String),

    #[error("backend `{backend}` failed: {message}")]
    Backend { backend: String, message: String },
}

impl StorageError {
    /// Whether this failure is transient and should be retried automatically
    /// with exponential backoff (`docs/storage.md` §4).
    ///
    /// Permanent errors (revoked auth, full quota, invalid config, missing
    /// local file) transition the job to `Failed` until the user intervenes.
    /// Other local I/O errors (a file locked by an antivirus scan, a read cut
    /// short by a shutdown) are retried.
    pub fn is_transient(&self) -> bool {
        match self {
            Self::Transient { .. } | Self::RateLimited { .. } | Self::Verification { .. } => true,
            Self::Io { source, .. } => source.kind() != io::ErrorKind::NotFound,
            _ => false,
        }
    }

    /// Maps an OpenDAL error into a classified [`StorageError`].
    pub(crate) fn from_opendal(
        backend: impl Into<String>,
        path: Option<&str>,
        err: opendal::Error,
    ) -> Self {
        let backend = backend.into();
        let message = err.to_string();
        match err.kind() {
            opendal::ErrorKind::NotFound => Self::NotFound {
                backend,
                path: path.unwrap_or_default().to_owned(),
            },
            opendal::ErrorKind::PermissionDenied => Self::Auth { backend, message },
            opendal::ErrorKind::RateLimited => Self::RateLimited { backend, message },
            opendal::ErrorKind::ConfigInvalid => Self::Config { backend, message },
            opendal::ErrorKind::Unsupported => Self::Unsupported {
                backend,
                operation: message,
            },
            _ if err.is_temporary() => Self::Transient { backend, message },
            _ => {
                let lower = message.to_ascii_lowercase();
                if lower.contains("quota") || lower.contains("insufficient storage") {
                    Self::QuotaExceeded { backend, message }
                } else if lower.contains("unauthorized")
                    || lower.contains("invalid_grant")
                    || lower.contains("forbidden")
                {
                    Self::Auth { backend, message }
                } else if lower.contains("timeout")
                    || lower.contains("connection")
                    || lower.contains("503")
                    || lower.contains("502")
                    || lower.contains("500")
                {
                    Self::Transient { backend, message }
                } else {
                    Self::Backend { backend, message }
                }
            }
        }
    }
}
