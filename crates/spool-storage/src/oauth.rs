//! OAuth 2.0 Authorization Code + PKCE flow with loopback redirect
//! (`http://127.0.0.1:<port>/callback`) for desktop storage backends:
//! Google Drive (`drive.file` scope, PRV-04), OneDrive and Dropbox (STO-03,
//! STO-06, PRV-03).

use jiff::Timestamp;
use oauth2::basic::BasicClient;
use oauth2::{
    AuthUrl, AuthorizationCode, ClientId, CsrfToken, PkceCodeChallenge, PkceCodeVerifier,
    RedirectUrl, RefreshToken, Scope, TokenResponse, TokenUrl,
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
}

impl OAuthProvider {
    pub const GDRIVE: Self = Self {
        name: "Google Drive",
        auth_url: "https://accounts.google.com/o/oauth2/v2/auth",
        token_url: "https://oauth2.googleapis.com/token",
        scopes: &[GDRIVE_SCOPE],
    };

    pub const ONEDRIVE: Self = Self {
        name: "OneDrive",
        auth_url: "https://login.microsoftonline.com/common/oauth2/v2.0/authorize",
        token_url: "https://login.microsoftonline.com/common/oauth2/v2.0/token",
        scopes: &["Files.ReadWrite.AppFolder", "offline_access"],
    };

    pub const DROPBOX: Self = Self {
        name: "Dropbox",
        auth_url: "https://www.dropbox.com/oauth2/authorize",
        token_url: "https://api.dropboxapi.com/oauth2/token",
        scopes: &["files.content.write", "files.content.read", "sharing.write"],
    };
}

/// Active loopback authorization session waiting for the browser redirect.
pub struct PendingAuth {
    pub authorize_url: Url,
    listener: TcpListener,
    redirect_url: String,
    csrf_state: CsrfToken,
    pkce_verifier: PkceCodeVerifier,
    provider: OAuthProvider,
    client_id: String,
}

impl PendingAuth {
    /// Binds a random loopback port on `127.0.0.1` and builds the PKCE
    /// authorization URL to open in the user's browser.
    pub async fn start(
        provider: OAuthProvider,
        client_id: impl Into<String>,
    ) -> Result<Self, StorageError> {
        let client_id = client_id.into();
        if client_id.trim().is_empty() {
            return Err(StorageError::OAuth(format!(
                "missing OAuth client_id for {}",
                provider.name
            )));
        }
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| StorageError::OAuth(format!("cannot bind loopback callback port: {e}")))?;
        let port = listener
            .local_addr()
            .map_err(|e| StorageError::OAuth(format!("cannot read callback address: {e}")))?
            .port();
        let redirect_url = format!("http://127.0.0.1:{port}/callback");

        let auth_url = AuthUrl::new(provider.auth_url.to_owned())
            .map_err(|e| StorageError::OAuth(e.to_string()))?;
        let token_url = TokenUrl::new(provider.token_url.to_owned())
            .map_err(|e| StorageError::OAuth(e.to_string()))?;
        let redirect = RedirectUrl::new(redirect_url.clone())
            .map_err(|e| StorageError::OAuth(e.to_string()))?;

        let client = BasicClient::new(ClientId::new(client_id.clone()))
            .set_auth_uri(auth_url)
            .set_token_uri(token_url)
            .set_redirect_uri(redirect);

        let (pkce_challenge, pkce_verifier) = PkceCodeChallenge::new_random_sha256();
        let mut req = client
            .authorize_url(CsrfToken::new_random)
            .set_pkce_challenge(pkce_challenge);
        for scope in provider.scopes {
            req = req.add_scope(Scope::new((*scope).to_owned()));
        }
        // Google requires `access_type=offline` to issue a refresh token.
        if provider.name == OAuthProvider::GDRIVE.name {
            req = req.add_extra_param("access_type", "offline");
        }
        let (authorize_url, csrf_state) = req.url();

        Ok(Self {
            authorize_url,
            listener,
            redirect_url,
            csrf_state,
            pkce_verifier,
            provider,
            client_id,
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
        let (mut stream, _) = self
            .listener
            .accept()
            .await
            .map_err(|e| StorageError::OAuth(format!("loopback accept failed: {e}")))?;
        let mut buf = [0u8; 4096];
        let n = stream
            .read(&mut buf)
            .await
            .map_err(|e| StorageError::OAuth(format!("failed reading callback request: {e}")))?;
        let request = String::from_utf8_lossy(&buf[..n]);
        let path = request
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .ok_or_else(|| StorageError::OAuth("malformed HTTP callback".into()))?;

        let callback_url = Url::parse(&format!("http://127.0.0.1{path}"))
            .map_err(|e| StorageError::OAuth(format!("invalid callback URL: {e}")))?;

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

        let auth_url = AuthUrl::new(self.provider.auth_url.to_owned())
            .map_err(|e| StorageError::OAuth(e.to_string()))?;
        let token_url = TokenUrl::new(self.provider.token_url.to_owned())
            .map_err(|e| StorageError::OAuth(e.to_string()))?;
        let redirect =
            RedirectUrl::new(self.redirect_url).map_err(|e| StorageError::OAuth(e.to_string()))?;

        let client = BasicClient::new(ClientId::new(self.client_id))
            .set_auth_uri(auth_url)
            .set_token_uri(token_url)
            .set_redirect_uri(redirect);

        let http = oauth2::reqwest::ClientBuilder::new()
            .redirect(oauth2::reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| StorageError::OAuth(e.to_string()))?;

        let token = client
            .exchange_code(AuthorizationCode::new(code))
            .set_pkce_verifier(self.pkce_verifier)
            .request_async(&http)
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
    client_id: &str,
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

    let auth_url = AuthUrl::new(provider.auth_url.to_owned())
        .map_err(|e| StorageError::OAuth(e.to_string()))?;
    let token_url = TokenUrl::new(provider.token_url.to_owned())
        .map_err(|e| StorageError::OAuth(e.to_string()))?;
    let client = BasicClient::new(ClientId::new(client_id.to_owned()))
        .set_auth_uri(auth_url)
        .set_token_uri(token_url);

    let http = oauth2::reqwest::ClientBuilder::new()
        .redirect(oauth2::reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| StorageError::OAuth(e.to_string()))?;

    let token = client
        .exchange_refresh_token(&RefreshToken::new(refresh.to_owned()))
        .request_async(&http)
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

    #[tokio::test]
    async fn gdrive_pkce_uses_minimal_drive_file_scope() {
        let pending = PendingAuth::start(OAuthProvider::GDRIVE, "test-client-id")
            .await
            .unwrap();
        let url = pending.authorize_url.as_str();
        assert!(
            url.contains("drive.file"),
            "expected drive.file scope: {url}"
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
}
