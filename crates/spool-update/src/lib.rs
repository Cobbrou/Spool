//! Update check (UX-14, ADR-0011): downloads the `latest.json` manifest the
//! release workflow attaches to the latest GitHub Release and tells whether
//! it names a newer version. Checking only: installing comes with the UI
//! (phase 2), through the Tauri updater.
//!
//! One HTTPS `GET` of a public file, with a generic `User-Agent` and nothing
//! else: no identifier, no cookie. Blocking: call it outside the critical
//! path.

use std::time::Duration;

use semver::Version;
use serde::Deserialize;
use thiserror::Error;

/// The stable channel: GitHub never serves a pre-release as "latest".
pub const MANIFEST_URL: &str =
    "https://github.com/Cobbrou/Spool/releases/latest/download/latest.json";

const RELEASES_URL: &str = "https://github.com/Cobbrou/Spool/releases/tag";

#[derive(Debug, Error)]
pub enum UpdateError {
    #[error("cannot reach GitHub: {0}")]
    Network(#[from] reqwest::Error),
    #[error("the latest release has no update manifest (latest.json) yet: try again later")]
    NoManifest,
    #[error("the release manifest is invalid: {0}")]
    Manifest(#[from] serde_json::Error),
    #[error("version \"{version}\" is invalid: {source}")]
    Version {
        version: String,
        source: semver::Error,
    },
}

/// A newer version than the running one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Update {
    pub version: Version,
    /// The release page, with its notes.
    pub notes_url: String,
}

/// The fields Spool reads from the Tauri updater manifest.
#[derive(Deserialize)]
struct Manifest {
    version: String,
}

/// Checks [`MANIFEST_URL`] against `current` (e.g. `CARGO_PKG_VERSION`).
pub fn check(current: &str) -> Result<Option<Update>, UpdateError> {
    check_at(MANIFEST_URL, current)
}

fn check_at(url: &str, current: &str) -> Result<Option<Update>, UpdateError> {
    let current = parse_version(current)?;
    let response = reqwest::blocking::Client::builder()
        .user_agent("Spool")
        .timeout(Duration::from_secs(30))
        .build()?
        .get(url)
        .send()?;
    // No release yet, or one published without its manifest.
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Err(UpdateError::NoManifest);
    }
    let manifest = response.error_for_status()?.text()?;
    newer(&manifest, &current)
}

/// The update `manifest` offers over `current`, if any: an older or equal
/// version (a downgrade) is not one.
fn newer(manifest: &str, current: &Version) -> Result<Option<Update>, UpdateError> {
    let manifest: Manifest = serde_json::from_str(manifest)?;
    let version = parse_version(&manifest.version)?;
    Ok((version > *current).then(|| Update {
        notes_url: format!("{RELEASES_URL}/v{version}"),
        version,
    }))
}

/// Tauri manifests may write the tag ("v1.2.3") rather than the version.
fn parse_version(text: &str) -> Result<Version, UpdateError> {
    let trimmed = text.trim().trim_start_matches('v');
    Version::parse(trimmed).map_err(|source| UpdateError::Version {
        version: text.to_owned(),
        source,
    })
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    use super::*;

    fn v(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    #[test]
    fn offers_only_newer_versions() {
        let manifest = r#"{"version":"v0.2.0","notes":"…","platforms":{}}"#;
        assert_eq!(
            newer(manifest, &v("0.1.0")).unwrap(),
            Some(Update {
                version: v("0.2.0"),
                notes_url: "https://github.com/Cobbrou/Spool/releases/tag/v0.2.0".into(),
            })
        );
        assert_eq!(newer(manifest, &v("0.2.0")).unwrap(), None);
        assert_eq!(newer(manifest, &v("0.3.0-beta.1")).unwrap(), None);
        // A beta user is offered the stable release that follows it.
        assert!(newer(manifest, &v("0.2.0-beta.3")).unwrap().is_some());
    }

    #[test]
    fn rejects_invalid_manifests() {
        assert!(matches!(
            newer("<html>", &v("0.1.0")),
            Err(UpdateError::Manifest(_))
        ));
        assert!(matches!(
            newer(r#"{"version":"latest"}"#, &v("0.1.0")),
            Err(UpdateError::Version { .. })
        ));
    }

    /// Serves `response` once on a local port; returns the URL and the
    /// request as received.
    fn serve(response: &'static str) -> (String, thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/latest.json", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = vec![0; 4096];
            let n = stream.read(&mut request).unwrap();
            stream.write_all(response.as_bytes()).unwrap();
            String::from_utf8_lossy(&request[..n]).into_owned()
        });
        (url, server)
    }

    #[test]
    fn sends_a_bare_get_and_reads_the_manifest() {
        let (url, server) = serve(
            "HTTP/1.1 200 OK\r\nContent-Length: 19\r\nConnection: close\r\n\r\n\
             {\"version\":\"9.0.0\"}",
        );
        let update = check_at(&url, "0.1.0").unwrap().unwrap();
        assert_eq!(update.version, v("9.0.0"));
        let request = server.join().unwrap().to_lowercase();
        assert!(request.starts_with("get /latest.json "), "{request}");
        assert!(request.contains("user-agent: spool\r\n"), "{request}");
        // Nothing that could tell users apart.
        assert!(!request.contains("cookie"), "{request}");
    }

    #[test]
    fn a_missing_manifest_or_a_server_error_is_an_error() {
        let (url, server) =
            serve("HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        assert!(matches!(
            check_at(&url, "0.1.0"),
            Err(UpdateError::NoManifest)
        ));
        server.join().unwrap();
        let (url, server) =
            serve("HTTP/1.1 503 Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        assert!(matches!(
            check_at(&url, "0.1.0"),
            Err(UpdateError::Network(_))
        ));
        server.join().unwrap();
    }
}
