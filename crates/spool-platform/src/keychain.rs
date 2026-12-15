//! OS keychain storage for secrets (PRV-03): OAuth tokens, S3 keys and
//! WebDAV/SFTP passwords live in Windows Credential Manager (or Secret Service
//! on Linux / Keychain on macOS), never in `config.toml`.

use keyring::{Entry, Error as KeyringError};
use thiserror::Error;

/// Service name under which Spool stores credentials in the OS keychain.
pub const SERVICE: &str = "spool";

#[derive(Debug, Error)]
pub enum KeychainError {
    #[error("keychain entry `{account}` failed: {source}")]
    Backend {
        account: String,
        #[source]
        source: KeyringError,
    },
}

/// Thin wrapper around the OS credential store (`keyring`).
#[derive(Clone, Debug)]
pub struct OsKeychain {
    service: String,
}

impl Default for OsKeychain {
    fn default() -> Self {
        Self::new(SERVICE)
    }
}

impl OsKeychain {
    pub fn new(service: impl Into<String>) -> Self {
        Self {
            service: service.into(),
        }
    }

    pub fn get(&self, account: &str) -> Result<Option<String>, KeychainError> {
        let entry =
            Entry::new(&self.service, account).map_err(|source| KeychainError::Backend {
                account: account.to_owned(),
                source,
            })?;
        match entry.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(KeyringError::NoEntry) => Ok(None),
            Err(source) => Err(KeychainError::Backend {
                account: account.to_owned(),
                source,
            }),
        }
    }

    pub fn set(&self, account: &str, secret: &str) -> Result<(), KeychainError> {
        let entry =
            Entry::new(&self.service, account).map_err(|source| KeychainError::Backend {
                account: account.to_owned(),
                source,
            })?;
        entry
            .set_password(secret)
            .map_err(|source| KeychainError::Backend {
                account: account.to_owned(),
                source,
            })
    }

    pub fn delete(&self, account: &str) -> Result<(), KeychainError> {
        let entry =
            Entry::new(&self.service, account).map_err(|source| KeychainError::Backend {
                account: account.to_owned(),
                source,
            })?;
        match entry.delete_credential() {
            Ok(()) | Err(KeyringError::NoEntry) => Ok(()),
            Err(source) => Err(KeychainError::Backend {
                account: account.to_owned(),
                source,
            }),
        }
    }
}
