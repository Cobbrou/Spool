//! Update check (UX-14) and in-app install safety policy (UX-12, ADR-0011):
//! downloads the `latest.json` manifest the release workflow attaches to the
//! latest GitHub Release, compares versions with `semver`, detects how Spool
//! was installed, and decides whether installing an update is safe right now.
//!
//! One HTTPS `GET` of a public file, with a generic `User-Agent` and nothing
//! else: no identifier, no cookie. Blocking: call it outside the critical
//! path.

use std::path::Path;
use std::time::Duration;

use semver::Version;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// The stable channel: GitHub never serves a pre-release as "latest".
pub const MANIFEST_URL: &str =
    "https://github.com/Cobbrou/Spool/releases/latest/download/latest.json";

/// GitHub REST API listing recent releases (including pre-releases) for the
/// beta channel (UX-15, ADR-0011).
pub const RELEASES_API_URL: &str =
    "https://api.github.com/repos/Cobbrou/Spool/releases?per_page=10";

const RELEASES_URL: &str = "https://github.com/Cobbrou/Spool/releases/tag";

/// Update release channel (UX-15, ADR-0011).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    /// Stable releases only (`releases/latest/download/latest.json`).
    #[default]
    Stable,
    /// Stable releases and pre-releases via the GitHub Releases API.
    Beta,
}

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
    /// Publication timestamp from the manifest, when present.
    pub pub_date: Option<String>,
    /// URL of the `latest.json` manifest that describes this update (used by
    /// the in-app updater when installing from the beta channel).
    pub manifest_url: String,
}

/// How Spool was installed on this machine (ADR-0011).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallSource {
    /// Installed by Spool's own installer (eligible for signed in-app updates).
    #[default]
    Installer,
    /// Managed by Scoop: in-app install is disabled, user runs `scoop update`.
    Scoop,
    /// Portable build (`.portable` marker next to the executable): notify only.
    Portable,
}

impl InstallSource {
    /// Detects the installation source for the currently running executable.
    pub fn current() -> Self {
        std::env::current_exe()
            .map(|exe| Self::detect(&exe))
            .unwrap_or(Self::Installer)
    }

    /// Detects the installation source from an executable path.
    pub fn detect(exe_path: &Path) -> Self {
        let normalized = exe_path.to_string_lossy().to_ascii_lowercase();
        if normalized.contains("\\scoop\\apps\\") || normalized.contains("/scoop/apps/") {
            return Self::Scoop;
        }
        if let Some(dir) = exe_path.parent()
            && dir.join(".portable").exists()
        {
            return Self::Portable;
        }
        Self::Installer
    }
}

/// Snapshot of runtime state used to decide whether installing an update is
/// safe right now (UX-12, ADR-0011).
#[derive(Clone, Copy, Debug, Default)]
pub struct InstallContext<'a> {
    pub active_game: Option<&'a str>,
    pub recording: bool,
    pub saving_clip: bool,
    pub uploading: bool,
    pub source: InstallSource,
}

/// Reason an in-app update cannot be installed right now (UX-12, ADR-0011).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Error)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum InstallBlocker {
    #[error("close {game} before installing an update")]
    GameRunning { game: String },
    #[error("stop the active recording before installing an update")]
    RecordingActive,
    #[error("wait for the clip save to finish before installing an update")]
    SaveInProgress,
    #[error("wait for the upload to finish before installing an update")]
    UploadInProgress,
    #[error("this installation is managed externally ({install_source:?})")]
    ManagedExternally { install_source: InstallSource },
}

/// Enforces ADR-0011's "never during play" and external-package-manager rules.
pub fn check_install_safety(ctx: &InstallContext<'_>) -> Result<(), InstallBlocker> {
    if ctx.source != InstallSource::Installer {
        return Err(InstallBlocker::ManagedExternally {
            install_source: ctx.source,
        });
    }
    if ctx.recording {
        return Err(InstallBlocker::RecordingActive);
    }
    if let Some(game) = ctx.active_game.filter(|g| !g.trim().is_empty()) {
        return Err(InstallBlocker::GameRunning {
            game: game.to_owned(),
        });
    }
    if ctx.saving_clip {
        return Err(InstallBlocker::SaveInProgress);
    }
    if ctx.uploading {
        return Err(InstallBlocker::UploadInProgress);
    }
    Ok(())
}

/// The fields Spool reads from the Tauri updater manifest.
#[derive(Deserialize)]
struct Manifest {
    version: String,
    #[serde(default)]
    pub_date: Option<String>,
}

/// The fields Spool reads from a GitHub Release in the REST API (beta channel).
#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    assets: Vec<GitHubAsset>,
}

#[derive(Deserialize)]
struct GitHubAsset {
    name: String,
    browser_download_url: String,
}

/// Checks the stable channel ([`MANIFEST_URL`]) against `current` (e.g.
/// `CARGO_PKG_VERSION`).
pub fn check(current: &str) -> Result<Option<Update>, UpdateError> {
    check_channel(current, Channel::Stable)
}

/// Checks `channel` against `current` (UX-14, UX-15, ADR-0011).
pub fn check_channel(current: &str, channel: Channel) -> Result<Option<Update>, UpdateError> {
    match channel {
        Channel::Stable => check_at_with(MANIFEST_URL, current, true),
        Channel::Beta => check_beta_at(RELEASES_API_URL, current, true),
    }
}

fn http_client(https_only: bool) -> Result<reqwest::blocking::Client, UpdateError> {
    Ok(reqwest::blocking::Client::builder()
        .user_agent("Spool")
        .timeout(Duration::from_secs(30))
        .https_only(https_only)
        .build()?)
}

fn check_at_with(
    url: &str,
    current: &str,
    https_only: bool,
) -> Result<Option<Update>, UpdateError> {
    let current = parse_version(current)?;
    let response = http_client(https_only)?.get(url).send()?;
    // No release yet, or one published without its manifest.
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Err(UpdateError::NoManifest);
    }
    let manifest = response.error_for_status()?.text()?;
    newer(&manifest, &current, url)
}

fn check_beta_at(
    releases_api_url: &str,
    current: &str,
    https_only: bool,
) -> Result<Option<Update>, UpdateError> {
    let current_ver = parse_version(current)?;
    let client = http_client(https_only)?;
    let response = client
        .get(releases_api_url)
        .header("Accept", "application/vnd.github+json")
        .send()?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Err(UpdateError::NoManifest);
    }
    let body = response.error_for_status()?.text()?;
    let Some(manifest_url) = pick_beta_manifest_url(&body, &current_ver)? else {
        return Ok(None);
    };
    let manifest_resp = client.get(&manifest_url).send()?;
    if manifest_resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Err(UpdateError::NoManifest);
    }
    let manifest = manifest_resp.error_for_status()?.text()?;
    newer(&manifest, &current_ver, &manifest_url)
}

/// Selects the `latest.json` asset URL of the highest non-draft release
/// (including pre-releases) strictly newer than `current`.
fn pick_beta_manifest_url(
    releases_json: &str,
    current: &Version,
) -> Result<Option<String>, UpdateError> {
    let releases: Vec<GitHubRelease> = serde_json::from_str(releases_json)?;
    let best = releases
        .into_iter()
        .filter(|r| !r.draft)
        .filter_map(|r| {
            let version = parse_version(&r.tag_name).ok()?;
            let manifest_url = r
                .assets
                .into_iter()
                .find(|a| a.name == "latest.json")
                .map(|a| a.browser_download_url)
                .filter(|u| u.starts_with("https://"))?;
            Some((version, manifest_url))
        })
        .max_by(|(a, _), (b, _)| a.cmp(b));

    Ok(best.and_then(|(ver, url)| (ver > *current).then_some(url)))
}

/// The update `manifest` offers over `current`, if any: an older or equal
/// version (a downgrade) is not one.
fn newer(
    manifest: &str,
    current: &Version,
    manifest_url: &str,
) -> Result<Option<Update>, UpdateError> {
    let manifest: Manifest = serde_json::from_str(manifest)?;
    let version = parse_version(&manifest.version)?;
    Ok((version > *current).then(|| Update {
        notes_url: format!("{RELEASES_URL}/v{version}"),
        version,
        pub_date: manifest.pub_date,
        manifest_url: manifest_url.to_owned(),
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
    use std::fs;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    use super::*;

    fn v(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    #[test]
    fn offers_only_newer_versions() {
        let manifest =
            r#"{"version":"v0.2.0","pub_date":"2026-12-14T20:00:00Z","notes":"…","platforms":{}}"#;
        assert_eq!(
            newer(manifest, &v("0.1.0"), MANIFEST_URL).unwrap(),
            Some(Update {
                version: v("0.2.0"),
                notes_url: "https://github.com/Cobbrou/Spool/releases/tag/v0.2.0".into(),
                pub_date: Some("2026-12-14T20:00:00Z".into()),
                manifest_url: MANIFEST_URL.into(),
            })
        );
        assert_eq!(newer(manifest, &v("0.2.0"), MANIFEST_URL).unwrap(), None);
        assert_eq!(
            newer(manifest, &v("0.3.0-beta.1"), MANIFEST_URL).unwrap(),
            None
        );
        // A beta user is offered the stable release that follows it.
        assert!(
            newer(manifest, &v("0.2.0-beta.3"), MANIFEST_URL)
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn rejects_invalid_manifests() {
        assert!(matches!(
            newer("<html>", &v("0.1.0"), MANIFEST_URL),
            Err(UpdateError::Manifest(_))
        ));
        assert!(matches!(
            newer(r#"{"version":"latest"}"#, &v("0.1.0"), MANIFEST_URL),
            Err(UpdateError::Version { .. })
        ));
    }

    #[test]
    fn beta_channel_picks_highest_non_draft_release_with_manifest() {
        let releases = r#"[
            {"tag_name":"v0.3.0-beta.2","draft":true,"assets":[{"name":"latest.json","browser_download_url":"https://example.invalid/draft.json"}]},
            {"tag_name":"v0.2.0-beta.2","draft":false,"assets":[{"name":"latest.json","browser_download_url":"https://example.invalid/beta2.json"}]},
            {"tag_name":"v0.2.0-beta.3","draft":false,"assets":[{"name":"installer.exe","browser_download_url":"https://example.invalid/inst.exe"}]},
            {"tag_name":"v0.1.9","draft":false,"assets":[{"name":"latest.json","browser_download_url":"https://example.invalid/019.json"}]}
        ]"#;
        assert_eq!(
            pick_beta_manifest_url(releases, &v("0.1.0")).unwrap(),
            Some("https://example.invalid/beta2.json".into())
        );
        assert_eq!(
            pick_beta_manifest_url(releases, &v("0.2.0-beta.2")).unwrap(),
            None
        );
        assert_eq!(pick_beta_manifest_url(releases, &v("0.2.0")).unwrap(), None);
    }

    #[test]
    fn install_safety_enforces_adr_0011_rules() {
        assert_eq!(check_install_safety(&InstallContext::default()), Ok(()));

        assert_eq!(
            check_install_safety(&InstallContext {
                active_game: Some("Valorant"),
                ..Default::default()
            }),
            Err(InstallBlocker::GameRunning {
                game: "Valorant".into()
            })
        );

        assert_eq!(
            check_install_safety(&InstallContext {
                recording: true,
                ..Default::default()
            }),
            Err(InstallBlocker::RecordingActive)
        );

        assert_eq!(
            check_install_safety(&InstallContext {
                saving_clip: true,
                ..Default::default()
            }),
            Err(InstallBlocker::SaveInProgress)
        );

        assert_eq!(
            check_install_safety(&InstallContext {
                uploading: true,
                ..Default::default()
            }),
            Err(InstallBlocker::UploadInProgress)
        );

        assert_eq!(
            check_install_safety(&InstallContext {
                source: InstallSource::Scoop,
                ..Default::default()
            }),
            Err(InstallBlocker::ManagedExternally {
                install_source: InstallSource::Scoop
            })
        );
    }

    #[test]
    fn detects_scoop_and_portable_install_sources() {
        assert_eq!(
            InstallSource::detect(Path::new(
                r"C:\Users\alice\scoop\apps\spool\current\spool-app.exe"
            )),
            InstallSource::Scoop
        );
        assert_eq!(
            InstallSource::detect(Path::new(
                r"C:\Users\alice\AppData\Local\Programs\Spool\spool-app.exe"
            )),
            InstallSource::Installer
        );

        let dir = std::env::temp_dir().join(format!("spool-portable-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(".portable"), "").unwrap();
        assert_eq!(
            InstallSource::detect(&dir.join("spool-app.exe")),
            InstallSource::Portable
        );
        fs::remove_dir_all(&dir).unwrap();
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
        let update = check_at_with(&url, "0.1.0", false).unwrap().unwrap();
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
            check_at_with(&url, "0.1.0", false),
            Err(UpdateError::NoManifest)
        ));
        server.join().unwrap();
        let (url, server) =
            serve("HTTP/1.1 503 Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        assert!(matches!(
            check_at_with(&url, "0.1.0", false),
            Err(UpdateError::Network(_))
        ));
        server.join().unwrap();
    }
}
