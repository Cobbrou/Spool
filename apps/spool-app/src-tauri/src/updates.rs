use serde::Serialize;
use spool_core::config::Config;
use spool_core::paths;
use spool_update::{InstallBlocker, InstallContext, InstallSource, check_install_safety};
use tauri::{AppHandle, Emitter};
use tauri_plugin_updater::UpdaterExt;

use crate::daemon::query_daemon;
use crate::storage::is_upload_in_progress;
use crate::system::open_in_browser;

/// Update availability and install-safety snapshot returned to the UI (UX-12).
#[derive(Serialize)]
pub struct UpdateCheckResult {
    current_version: String,
    available: Option<AvailableUpdate>,
    install_source: InstallSource,
    blocker: Option<InstallBlocker>,
}

#[derive(Serialize)]
struct AvailableUpdate {
    version: String,
    notes_url: String,
    pub_date: Option<String>,
}

/// Download progress emitted during `install_update` (UX-12).
#[derive(Clone, Serialize)]
struct UpdateProgress {
    downloaded: u64,
    total: Option<u64>,
}

fn configured_update_channel() -> spool_update::Channel {
    let channel = paths::config_file()
        .and_then(|p| Config::load(&p).ok())
        .map(|c| c.updates.channel)
        .unwrap_or_default();
    match channel {
        spool_core::config::UpdateChannel::Stable => spool_update::Channel::Stable,
        spool_core::config::UpdateChannel::Beta => spool_update::Channel::Beta,
    }
}

/// Checks GitHub Releases for a newer Spool version and evaluates whether
/// installing right now is safe (UX-12, UX-14, UX-15, ADR-0011).
#[tauri::command(async)]
pub fn check_update() -> Result<UpdateCheckResult, String> {
    let current_version = env!("CARGO_PKG_VERSION").to_owned();
    let channel = configured_update_channel();
    let update =
        spool_update::check_channel(&current_version, channel).map_err(|e| e.to_string())?;
    let install_source = InstallSource::current();
    let daemon = query_daemon();
    let blocker = check_install_safety(&InstallContext {
        active_game: daemon.as_ref().and_then(|d| d.status.game.as_deref()),
        recording: daemon.as_ref().is_some_and(|d| d.status.recording),
        saving_clip: false,
        uploading: is_upload_in_progress(),
        source: install_source,
    })
    .err();

    Ok(UpdateCheckResult {
        current_version,
        available: update.map(|u| AvailableUpdate {
            version: u.version.to_string(),
            notes_url: u.notes_url,
            pub_date: u.pub_date,
        }),
        install_source,
        blocker,
    })
}

/// Downloads, verifies the Ed25519 signature, and installs the available
/// update through `tauri-plugin-updater` (UX-12, UX-15, ADR-0011). Refuses to
/// run while a game is active, a recording is in progress, or when Spool is
/// managed by a package manager / portable build.
#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<(), String> {
    let install_source = InstallSource::current();
    let daemon = query_daemon();
    check_install_safety(&InstallContext {
        active_game: daemon.as_ref().and_then(|d| d.status.game.as_deref()),
        recording: daemon.as_ref().is_some_and(|d| d.status.recording),
        saving_clip: false,
        uploading: is_upload_in_progress(),
        source: install_source,
    })
    .map_err(|e| e.to_string())?;

    let channel = configured_update_channel();
    let updater = match channel {
        spool_update::Channel::Stable => app.updater().map_err(|e| {
            format!(
                "signed updates are not configured in this build (missing updater public key): {e}"
            )
        })?,
        spool_update::Channel::Beta => {
            let current_version = env!("CARGO_PKG_VERSION").to_owned();
            let resolved = tauri::async_runtime::spawn_blocking(move || {
                spool_update::check_channel(&current_version, spool_update::Channel::Beta)
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
            let Some(avail) = resolved else {
                return Err("already up to date".into());
            };
            let endpoint = avail
                .manifest_url
                .parse()
                .map_err(|e| format!("invalid manifest URL: {e}"))?;
            app.updater_builder()
                .endpoints(vec![endpoint])
                .map_err(|e| e.to_string())?
                .build()
                .map_err(|e| {
                    format!(
                        "signed updates are not configured in this build (missing updater public key): {e}"
                    )
                })?
        }
    };
    let Some(update) = updater.check().await.map_err(|e| e.to_string())? else {
        return Err("already up to date".into());
    };

    let mut downloaded: u64 = 0;
    let progress_app = app.clone();
    update
        .download_and_install(
            move |chunk, total| {
                downloaded = downloaded.saturating_add(chunk as u64);
                let _ = progress_app.emit("update-progress", UpdateProgress { downloaded, total });
            },
            || {},
        )
        .await
        .map_err(|e| e.to_string())?;

    app.restart();
}

/// Opens a Spool GitHub release notes URL in the default browser.
#[tauri::command(async)]
pub fn open_release_notes(url: String) -> Result<(), String> {
    if !url.starts_with("https://github.com/Cobbrou/Spool/") {
        return Err("only Spool GitHub URLs may be opened".into());
    }
    open_in_browser(&url)
}
