//! OAuth 2.0 Authorization Code + PKCE flow with loopback redirect
//! (`http://127.0.0.1:<port>/callback`) for desktop storage backends:
//! Google Drive (`drive.file` scope, PRV-04), OneDrive and Dropbox (STO-03,
//! STO-06, PRV-03).
//!
//! Each provider's client is built into release builds (`SPOOL_<PROVIDER>_
//! CLIENT_ID` and, for Google, `SPOOL_GDRIVE_CLIENT_SECRET`, set by the
//! release workflow) or set per backend: `client_id` in `config.toml`, its
//! secret in the OS keychain. A desktop app's client secret is not
//! confidential, PKCE protects the flow, but Google's token endpoint wants
//! it all the same.

use std::time::Duration;

use jiff::Timestamp;
use oauth2::basic::BasicClient;
use oauth2::{
    AuthType, AuthUrl, AuthorizationCode, ClientId, ClientSecret, CsrfToken, EndpointNotSet,
    EndpointSet, PkceCodeChallenge, PkceCodeVerifier, RedirectUrl, RefreshToken, Scope,
    TokenResponse, TokenUrl,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;

use crate::StorageError;
use crate::secrets::{OAuthTokens, SecretStore, store_credentials};

/// Minimal Google Drive scope (PRV-04): Spool can only access files it created.
pub const GDRIVE_SCOPE: &str = "https://www.googleapis.com/auth/drive.file";

/// Minimal OneDrive scope for uploading clips and creating share links.
pub const ONEDRIVE_SCOPE: &str = "Files.ReadWrite.AppFolder offline_access";

/// Minimal Dropbox scope for app-folder clip storage.
pub const DROPBOX_SCOPE: &str = "files.content.write files.content.read sharing.write";

/// OAuth 2.0 provider endpoints and scopes.
#[derive(Clone, Debug)]
pub struct OAuthProvider {
    pub name: &'static str,
    pub auth_url: &'static str,
    pub token_url: &'static str,
    pub scopes: &'static [&'static str],
    /// The client built into this build, if any.
    pub builtin_client_id: Option<&'static str>,
    pub builtin_client_secret: Option<&'static str>,
}

impl OAuthProvider {
    pub const GDRIVE: Self = Self {
        name: "Google Drive",
        auth_url: "https://accounts.google.com/o/oauth2/v2/auth",
        token_url: "https://oauth2.googleapis.com/token",
        scopes: &[GDRIVE_SCOPE],
        builtin_client_id: option_env!("SPOOL_GDRIVE_CLIENT_ID"),
        builtin_client_secret: option_env!("SPOOL_GDRIVE_CLIENT_SECRET"),
    };

    pub const ONEDRIVE: Self = Self {
        name: "OneDrive",
        auth_url: "https://login.microsoftonline.com/common/oauth2/v2.0/authorize",
        token_url: "https://login.microsoftonline.com/common/oauth2/v2.0/token",
        scopes: &["Files.ReadWrite.AppFolder", "offline_access"],
        builtin_client_id: option_env!("SPOOL_ONEDRIVE_CLIENT_ID"),
        builtin_client_secret: None,
    };

    pub const DROPBOX: Self = Self {
        name: "Dropbox",
        auth_url: "https://www.dropbox.com/oauth2/authorize",
        token_url: "https://api.dropboxapi.com/oauth2/token",
        scopes: &["files.content.write", "files.content.read", "sharing.write"],
        builtin_client_id: option_env!("SPOOL_DROPBOX_CLIENT_ID"),
        builtin_client_secret: None,
    };

    /// The client that backend `backend_id` signs in with: `configured`
    /// (its `client_id` in `config.toml`) with the secret saved for it in
    /// the keychain, else the one built into this build.
    pub fn client(
        &self,
        configured: Option<&str>,
        backend_id: &str,
        secrets: &dyn SecretStore,
    ) -> Result<OAuthClient, StorageError> {
        if let Some(id) = configured.map(str::trim).filter(|id| !id.is_empty()) {
            return Ok(OAuthClient {
                id: id.to_owned(),
                secret: secrets.get(&client_secret_key(backend_id))?,
            });
        }
        // Empty when the release workflow has no such secret; trimmed of
        // the newline a secret may be stored with.
        let builtin = |value: Option<&str>| {
            value
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_owned)
        };
        match builtin(self.builtin_client_id) {
            Some(id) => Ok(OAuthClient {
                id,
                secret: builtin(self.builtin_client_secret),
            }),
            None => Err(StorageError::OAuth(format!(
                "this build of Spool has no {} client: set `client_id` for `{backend_id}` in \
                 config.toml (and its secret with `spool storage set-client-secret`)",
                self.name
            ))),
        }
    }
}

/// An OAuth client of Spool's, or of the user's own.
#[derive(Clone, PartialEq, Eq)]
pub struct OAuthClient {
    pub id: String,
    pub secret: Option<String>,
}

impl std::fmt::Debug for OAuthClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OAuthClient")
            .field("id", &self.id)
            .field("secret", &self.secret.as_ref().map(|_| "[REDACTED]"))
            .finish()
    }
}

/// Keychain account of the secret of a backend's own client.
pub fn client_secret_key(backend_id: &str) -> String {
    format!("oauth-client-secret:{backend_id}")
}

type Client = BasicClient<EndpointSet, EndpointNotSet, EndpointNotSet, EndpointNotSet, EndpointSet>;

fn oauth_client(provider: &OAuthProvider, client: &OAuthClient) -> Result<Client, StorageError> {
    let auth_url = AuthUrl::new(provider.auth_url.to_owned())
        .map_err(|e| StorageError::OAuth(e.to_string()))?;
    let token_url = TokenUrl::new(provider.token_url.to_owned())
        .map_err(|e| StorageError::OAuth(e.to_string()))?;
    // In the request body: a public client (OneDrive, Dropbox) has no
    // secret to put in a Basic header.
    let mut built = BasicClient::new(ClientId::new(client.id.clone()))
        .set_auth_uri(auth_url)
        .set_token_uri(token_url)
        .set_auth_type(AuthType::RequestBody);
    if let Some(secret) = &client.secret {
        built = built.set_client_secret(ClientSecret::new(secret.clone()));
    }
    Ok(built)
}

fn http() -> Result<oauth2::reqwest::Client, StorageError> {
    oauth2::reqwest::ClientBuilder::new()
        .redirect(oauth2::reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| StorageError::OAuth(e.to_string()))
}

/// Active loopback authorization session waiting for the browser redirect.
pub struct PendingAuth {
    pub authorize_url: Url,
    listener: TcpListener,
    redirect_url: String,
    csrf_state: CsrfToken,
    pkce_verifier: PkceCodeVerifier,
    provider: OAuthProvider,
    client: OAuthClient,
}

impl PendingAuth {
    /// Binds a random loopback port on `127.0.0.1` and builds the PKCE
    /// authorization URL to open in the user's browser.
    pub async fn start(provider: OAuthProvider, client: OAuthClient) -> Result<Self, StorageError> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| StorageError::OAuth(format!("cannot bind loopback callback port: {e}")))?;
        let port = listener
            .local_addr()
            .map_err(|e| StorageError::OAuth(format!("cannot read callback address: {e}")))?
            .port();
        let redirect_url = format!("http://127.0.0.1:{port}/callback");
        let redirect = RedirectUrl::new(redirect_url.clone())
            .map_err(|e| StorageError::OAuth(e.to_string()))?;

        let (pkce_challenge, pkce_verifier) = PkceCodeChallenge::new_random_sha256();
        let oauth = oauth_client(&provider, &client)?.set_redirect_uri(redirect);
        let mut req = oauth
            .authorize_url(CsrfToken::new_random)
            .set_pkce_challenge(pkce_challenge);
        for scope in provider.scopes {
            req = req.add_scope(Scope::new((*scope).to_owned()));
        }
        // Google issues a refresh token with `access_type=offline`, and on
        // a sign-in after the first only with `prompt=consent`.
        if provider.name == OAuthProvider::GDRIVE.name {
            req = req
                .add_extra_param("access_type", "offline")
                .add_extra_param("prompt", "consent");
        }
        // Dropbox only issues a refresh token with `token_access_type=offline`.
        if provider.name == OAuthProvider::DROPBOX.name {
            req = req.add_extra_param("token_access_type", "offline");
        }
        let (authorize_url, csrf_state) = req.url();

        Ok(Self {
            authorize_url,
            listener,
            redirect_url,
            csrf_state,
            pkce_verifier,
            provider,
            client,
        })
    }

    /// Waits for the browser to redirect to the loopback server, validates the
    /// CSRF state, exchanges the authorization code for tokens and persists
    /// them in `secrets` under `backend_id`.
    pub async fn finish(
        self,
        backend_id: &str,
        secrets: &dyn SecretStore,
    ) -> Result<OAuthTokens, StorageError> {
        const CALLBACK_TIMEOUT: Duration = Duration::from_secs(300);
        const READ_TIMEOUT: Duration = Duration::from_secs(5);
        let deadline = tokio::time::Instant::now() + CALLBACK_TIMEOUT;

        let (mut stream, callback_url) = loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err(StorageError::OAuth(
                    "timed out waiting for browser authorization".into(),
                ));
            }
            let (mut stream, _) = tokio::time::timeout(remaining, self.listener.accept())
                .await
                .map_err(|_| {
                    StorageError::OAuth("timed out waiting for browser authorization".into())
                })?
                .map_err(|e| StorageError::OAuth(format!("loopback accept failed: {e}")))?;

            let mut buf = [0u8; 4096];
            let n = match tokio::time::timeout(READ_TIMEOUT, stream.read(&mut buf)).await {
                Ok(Ok(n)) if n > 0 => n,
                _ => continue,
            };
            let request = String::from_utf8_lossy(&buf[..n]);
            let Some(path) = request
                .lines()
                .next()
                .and_then(|line| line.split_whitespace().nth(1))
            else {
                continue;
            };
            let Ok(callback_url) = Url::parse(&format!("http://127.0.0.1{path}")) else {
                continue;
            };
            // Browsers routinely probe `/favicon.ico` alongside `/callback`;
            // answer 404 and keep listening for the real OAuth redirect.
            if callback_url.path() != "/callback" {
                let _ = stream
                    .write_all(
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    )
                    .await;
                continue;
            }
            break (stream, callback_url);
        };

        let mut code = None;
        let mut state = None;
        let mut error = None;
        for (k, v) in callback_url.query_pairs() {
            match k.as_ref() {
                "code" => code = Some(v.into_owned()),
                "state" => state = Some(v.into_owned()),
                "error" => error = Some(v.into_owned()),
                _ => {}
            }
        }

        let (status, body) = if let Some(err) = error {
            let _ = stream
                .write_all(
                    b"HTTP/1.1 400 Bad Request\r\nContent-Type: text/plain\r\n\r\nAuthorization declined. You may close this tab.",
                )
                .await;
            return Err(StorageError::OAuth(format!(
                "provider returned error: {err}"
            )));
        } else if state.as_deref() != Some(self.csrf_state.secret().as_str()) {
            let _ = stream
                .write_all(
                    b"HTTP/1.1 400 Bad Request\r\nContent-Type: text/plain\r\n\r\nInvalid OAuth state. You may close this tab.",
                )
                .await;
            return Err(StorageError::OAuth("OAuth CSRF state mismatch".into()));
        } else {
            (
                "200 OK",
                "Spool is now connected. You may close this browser tab.",
            )
        };

        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(response.as_bytes()).await;

        let code = code.ok_or_else(|| StorageError::OAuth("missing authorization code".into()))?;

        let redirect =
            RedirectUrl::new(self.redirect_url).map_err(|e| StorageError::OAuth(e.to_string()))?;
        let token = oauth_client(&self.provider, &self.client)?
            .set_redirect_uri(redirect)
            .exchange_code(AuthorizationCode::new(code))
            .set_pkce_verifier(self.pkce_verifier)
            .request_async(&http()?)
            .await
            .map_err(|e| StorageError::OAuth(format!("token exchange failed: {e}")))?;

        let tokens = to_oauth_tokens(token, None);
        store_credentials(secrets, backend_id, &tokens)?;
        Ok(tokens)
    }
}

/// Refreshes an expired OAuth token and persists the updated bundle into `secrets`.
pub async fn refresh_tokens(
    provider: &OAuthProvider,
    client: &OAuthClient,
    backend_id: &str,
    existing: &OAuthTokens,
    secrets: &dyn SecretStore,
) -> Result<OAuthTokens, StorageError> {
    let refresh = existing
        .refresh_token
        .as_deref()
        .ok_or_else(|| StorageError::Auth {
            backend: backend_id.to_owned(),
            message: "access token expired and no refresh token is available; sign in again".into(),
        })?;

    let token = oauth_client(provider, client)?
        .exchange_refresh_token(&RefreshToken::new(refresh.to_owned()))
        .request_async(&http()?)
        .await
        .map_err(|e| StorageError::Auth {
            backend: backend_id.to_owned(),
            message: format!("token refresh failed: {e}"),
        })?;

    let updated = to_oauth_tokens(token, existing.refresh_token.clone());
    store_credentials(secrets, backend_id, &updated)?;
    Ok(updated)
}

fn to_oauth_tokens<T: TokenResponse>(token: T, fallback_refresh: Option<String>) -> OAuthTokens {
    let now = Timestamp::now().as_second();
    let expires_at_unix = token
        .expires_in()
        .map(|d| now.saturating_add(i64::try_from(d.as_secs()).unwrap_or(3600)));
    OAuthTokens {
        access_token: token.access_token().secret().clone(),
        refresh_token: token
            .refresh_token()
            .map(|r| r.secret().clone())
            .or(fallback_refresh),
        expires_at_unix,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::MemorySecretStore;

    #[test]
    fn picks_the_configured_client_or_the_built_in_one() {
        let secrets = MemorySecretStore::new();
        let builtin = OAuthProvider {
            builtin_client_id: Some("spool"),
            builtin_client_secret: Some("spool-secret"),
            ..OAuthProvider::GDRIVE
        };
        let spool = OAuthClient {
            id: "spool".into(),
            secret: Some("spool-secret".into()),
        };
        assert_eq!(builtin.client(None, "g", &secrets).unwrap(), spool);
        assert_eq!(builtin.client(Some(" "), "g", &secrets).unwrap(), spool);

        // The user's own client, with the secret saved for its backend.
        let own = builtin.client(Some("mine"), "g", &secrets).unwrap();
        assert_eq!(own.secret, None);
        secrets.set(&client_secret_key("g"), "mine-secret").unwrap();
        let own = builtin.client(Some("mine"), "g", &secrets).unwrap();
        assert_eq!(
            (own.id.as_str(), own.secret.as_deref()),
            ("mine", Some("mine-secret"))
        );

        let none = OAuthProvider {
            builtin_client_id: None,
            ..OAuthProvider::GDRIVE
        };
        let error = none.client(None, "g", &secrets).unwrap_err();
        assert!(error.to_string().contains("client_id"), "{error}");
        let empty = OAuthProvider {
            builtin_client_id: Some(""),
            ..OAuthProvider::GDRIVE
        };
        assert!(empty.client(None, "g", &secrets).is_err());
    }

    #[tokio::test]
    async fn gdrive_pkce_uses_minimal_drive_file_scope() {
        let client = OAuthClient {
            id: "test-client-id".into(),
            secret: None,
        };
        let pending = PendingAuth::start(OAuthProvider::GDRIVE, client)
            .await
            .unwrap();
        let url = pending.authorize_url.as_str();
        assert!(
            url.contains("drive.file") && url.contains("prompt=consent"),
            "expected drive.file scope and consent: {url}"
        );
        assert!(
            url.contains("code_challenge_method=S256"),
            "expected PKCE S256: {url}"
        );
        assert!(
            url.contains("127.0.0.1"),
            "expected loopback redirect URI: {url}"
        );
    }

    #[tokio::test]
    async fn dropbox_pkce_requests_offline_refresh_tokens() {
        let client = OAuthClient {
            id: "test-client-id".into(),
            secret: None,
        };
        let pending = PendingAuth::start(OAuthProvider::DROPBOX, client)
            .await
            .unwrap();
        let url = pending.authorize_url.as_str();
        assert!(
            url.contains("token_access_type=offline"),
            "expected token_access_type=offline for Dropbox: {url}"
        );
    }
}
