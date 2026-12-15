//! Discord webhook (SHR-03): posts a clip, or a link to it, to a channel.
//!
//! The webhook URL is a secret, since anyone holding it can post to the
//! channel: it lives in the OS keychain (PRV-03), never in `config.toml`.
//! Nothing is sent unless the user asks for that one clip to be posted.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use reqwest::multipart::{Form, Part};
use spool_core::config::Config;
use spool_library::{Sidecar, existing_sidecar_path};
use url::Url;

use crate::StorageError;
use crate::backend::clip_share_link;
use crate::queue::SyncQueue;
use crate::secrets::SecretStore;

/// Keychain account of the webhook URL.
pub const WEBHOOK_SECRET_KEY: &str = "discord:webhook";
/// The largest file a webhook takes on a server without boosts.
pub const ATTACHMENT_MAX_BYTES: u64 = 10 * 1024 * 1024;

/// What to post.
#[derive(Clone, Copy, Debug)]
pub enum Post<'a> {
    /// The clip itself, as an attachment of at most [`ATTACHMENT_MAX_BYTES`].
    File(&'a Path),
    /// A link to it, such as a share link (SHR-02).
    Link(&'a Url),
}

/// Checks that `url` is a Discord webhook: clips are only ever sent to
/// Discord, whatever is pasted.
pub fn parse_webhook(url: &str) -> Result<Url, StorageError> {
    let invalid = || {
        StorageError::Discord(
            "not a Discord webhook URL: copy it from the channel's Integrations > Webhooks".into(),
        )
    };
    let parsed = Url::parse(url.trim()).map_err(|_| invalid())?;
    let host = parsed.host_str().unwrap_or_default();
    let discord = matches!(
        host,
        "discord.com" | "discordapp.com" | "ptb.discord.com" | "canary.discord.com"
    );
    if parsed.scheme() != "https" || !discord || !parsed.path().starts_with("/api/webhooks/") {
        return Err(invalid());
    }
    Ok(parsed)
}

/// Saves the webhook in the keychain, after checking it.
pub fn store_webhook(secrets: &dyn SecretStore, url: &str) -> Result<(), StorageError> {
    let url = parse_webhook(url)?;
    secrets.set(WEBHOOK_SECRET_KEY, url.as_str())
}

/// The webhook saved in the keychain, if any.
pub fn load_webhook(secrets: &dyn SecretStore) -> Result<Option<Url>, StorageError> {
    secrets
        .get(WEBHOOK_SECRET_KEY)?
        .map(|url| parse_webhook(&url))
        .transpose()
}

/// Posts `post` to `webhook`, with `message` above it.
pub async fn post(webhook: &Url, message: &str, post: Post<'_>) -> Result<(), StorageError> {
    let failed = |e: reqwest::Error| StorageError::Discord(e.to_string());
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(300))
        .build()
        .map_err(failed)?;
    let request = match post {
        Post::Link(link) => client
            .post(webhook.clone())
            .json(&serde_json::json!({ "content": format!("{message}\n{link}").trim() })),
        Post::File(path) => {
            let size = tokio::fs::metadata(path)
                .await
                .map_err(|source| StorageError::Io {
                    path: path.to_owned(),
                    source,
                })?
                .len();
            if size > ATTACHMENT_MAX_BYTES {
                return Err(StorageError::Discord(format!(
                    "{} is {:.1} MB, over the 10 MB a webhook takes: export it for Discord first",
                    path.display(),
                    size as f64 / 1e6
                )));
            }
            let bytes = tokio::fs::read(path)
                .await
                .map_err(|source| StorageError::Io {
                    path: path.to_owned(),
                    source,
                })?;
            let name = path
                .file_name()
                .map_or("clip.mp4".into(), |n| n.to_string_lossy().into_owned());
            let mime = match path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase())
                .as_deref()
            {
                Some("png") => "image/png",
                Some("jpg" | "jpeg") => "image/jpeg",
                Some("webp") => "image/webp",
                _ => "video/mp4",
            };
            let file = Part::bytes(bytes)
                .file_name(name)
                .mime_str(mime)
                .map_err(failed)?;
            let payload = serde_json::json!({ "content": message }).to_string();
            client.post(webhook.clone()).multipart(
                Form::new()
                    .text("payload_json", payload)
                    .part("files[0]", file),
            )
        }
    };
    let response = request.send().await.map_err(failed)?;
    let status = response.status();
    if status.is_success() {
        return Ok(());
    }
    let body = response.text().await.unwrap_or_default();
    Err(StorageError::Discord(match status.as_u16() {
        401 | 404 => "the webhook no longer exists: set it again".into(),
        413 => "the file is too large for this server".into(),
        429 => "Discord is rate limiting the webhook: try again in a moment".into(),
        _ => format!("Discord answered {status}: {body}"),
    }))
}

/// Posts `clip` to the webhook saved in `secrets`, with `message`: the
/// file when the webhook takes it, else its share link (SHR-02) from a
/// backend that holds a verified copy of it.
pub async fn post_clip(
    config: &Config,
    queue: &SyncQueue,
    secrets: &Arc<dyn SecretStore>,
    clip: &Path,
    message: &str,
) -> Result<(), StorageError> {
    let secrets_for_load = Arc::clone(secrets);
    let webhook = tokio::task::spawn_blocking(move || load_webhook(secrets_for_load.as_ref()))
        .await
        .map_err(|e| StorageError::Discord(e.to_string()))??
        .ok_or_else(|| {
            StorageError::Discord(
                "no webhook yet: set one in Settings or with `spool discord webhook <url>`".into(),
            )
        })?;
    let io = |source| StorageError::Io {
        path: clip.to_owned(),
        source,
    };
    if tokio::fs::metadata(clip).await.map_err(io)?.len() <= ATTACHMENT_MAX_BYTES {
        return post(&webhook, message, Post::File(clip)).await;
    }
    let too_large = || {
        StorageError::Discord(format!(
            "{} is over the 10 MB a webhook takes and is not synced: export it for Discord \
             first, or sync it for a share link",
            clip.display()
        ))
    };
    let clip_owned = clip.to_owned();
    let id = tokio::task::spawn_blocking(move || -> Result<Option<String>, StorageError> {
        let abs = std::path::absolute(&clip_owned).map_err(|source| StorageError::Io {
            path: clip_owned.clone(),
            source,
        })?;
        let Some(sidecar) = existing_sidecar_path(&abs) else {
            return Ok(None);
        };
        let id = Sidecar::read(&sidecar)
            .map_err(|e| StorageError::Discord(e.to_string()))?
            .id;
        Ok(Some(id))
    })
    .await
    .map_err(|e| StorageError::Discord(e.to_string()))??
    .ok_or_else(too_large)?;
    let link = clip_share_link(config, queue, secrets, &id, None)
        .await?
        .ok_or_else(too_large)?;
    post(&webhook, message, Post::Link(&link)).await
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;
    use crate::secrets::MemorySecretStore;

    #[test]
    fn accepts_discord_webhooks_only() {
        let ok = "https://discord.com/api/webhooks/123/abc";
        assert_eq!(parse_webhook(ok).unwrap().as_str(), ok);
        assert!(parse_webhook(" https://canary.discord.com/api/webhooks/1/x ").is_ok());
        for bad in [
            "http://discord.com/api/webhooks/123/abc",
            "https://discord.com.evil.example/api/webhooks/123/abc",
            "https://discord.com/channels/123",
            "not a url",
        ] {
            assert!(parse_webhook(bad).is_err(), "{bad}");
        }

        let secrets = MemorySecretStore::new();
        assert!(load_webhook(&secrets).unwrap().is_none());
        assert!(store_webhook(&secrets, "https://example.com/hook").is_err());
        store_webhook(&secrets, ok).unwrap();
        assert_eq!(load_webhook(&secrets).unwrap().unwrap().as_str(), ok);
    }

    /// Answers one request with `status` and returns it, as text.
    async fn serve_once(listener: TcpListener, status: &'static str) -> String {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        let mut buf = [0; 64 * 1024];
        loop {
            let n = socket.read(&mut buf).await.unwrap();
            request.extend_from_slice(&buf[..n]);
            let text = String::from_utf8_lossy(&request);
            if let Some((head, body)) = text.split_once("\r\n\r\n") {
                let length = head
                    .lines()
                    .find_map(|l| {
                        l.to_ascii_lowercase()
                            .strip_prefix("content-length: ")
                            .map(str::to_owned)
                    })
                    .and_then(|l| l.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                if body.len() >= length {
                    break;
                }
            }
        }
        let answer = format!("HTTP/1.1 {status}\r\ncontent-length: 0\r\n\r\n");
        socket.write_all(answer.as_bytes()).await.unwrap();
        String::from_utf8_lossy(&request).into_owned()
    }

    #[tokio::test]
    async fn posts_a_file_or_a_link() {
        let dir = std::env::temp_dir().join(format!("spool-discord-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let clip = dir.join("ace.mp4");
        std::fs::write(&clip, b"not really a clip").unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let hook = Url::parse(&format!("http://{}/hook", listener.local_addr().unwrap())).unwrap();
        let server = tokio::spawn(serve_once(listener, "204 No Content"));
        post(&hook, "GG", Post::File(&clip)).await.unwrap();
        let request = server.await.unwrap();
        assert!(request.contains("filename=\"ace.mp4\""), "{request}");
        assert!(request.contains("not really a clip"));
        assert!(request.contains(r#"{"content":"GG"}"#));

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let hook = Url::parse(&format!("http://{}/hook", listener.local_addr().unwrap())).unwrap();
        let server = tokio::spawn(serve_once(listener, "404 Not Found"));
        let link = Url::parse("https://clips.example/ace.mp4").unwrap();
        let error = post(&hook, "", Post::Link(&link)).await.unwrap_err();
        assert!(error.to_string().contains("no longer exists"), "{error}");
        let request = server.await.unwrap();
        assert!(request.contains(r#"{"content":"https://clips.example/ace.mp4"}"#));

        std::fs::remove_dir_all(&dir).unwrap();
    }
}
