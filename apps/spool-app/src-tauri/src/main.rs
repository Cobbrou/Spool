//! spool-app: the Spool window. Lists the clips of the index that spoold
//! keeps (LIB-01) with their thumbnails (LIB-03), plays them in the webview
//! (LIB-04), manages tags and favorites (LIB-06), saves trims and exports
//! of them (EDT-01, EDT-03, EDT-04), copies them to the clipboard as files
//! (SHR-01), edits `config.toml` (settings and first-run wizard, UX-06) and
//! talks to `spoold` over IPC when it is running.
//!
//! The webview runs with `--enable-blink-features=AudioVideoTracks`
//! (`tauri.conf.json`): without it Chromium plays a clip's first audio
//! track only and offers no way to choose another.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use spool_core::config::{Config, StorageBackendConfig, StorageBackendKind};
use spool_core::paths;
use spool_ipc::{Client, IpcError, Request, Response, Status};
use spool_library::{Clip, Library, Query, Sidecar, export_clip, thumbnail_path, trim_clip};
use spool_platform::OsKeychain;
use spool_storage::{
    OAuthProvider, PendingAuth, QueueSummary, S3Credentials, SecretStore, SftpCredentials,
    StorageError, SyncQueue, WebDavCredentials, build_backend, clip_share_link, delete_credentials,
    discord, format_recovery_key, generate_identity, load_identity, parse_identity, public_key,
    store_credentials, store_identity,
};
use spool_update::{InstallBlocker, InstallContext, InstallSource, check_install_safety};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_updater::UpdaterExt;

/// A clip or screenshot of the library, as the page shows it.
#[derive(Serialize)]
struct Item {
    path: PathBuf,
    /// Its thumbnail, once spoold has made it.
    thumbnail: Option<PathBuf>,
    /// Size of its file, for the disk usage per game (LIB-13); 0 if unreadable.
    size_bytes: u64,
    #[serde(flatten)]
    sidecar: Sidecar,
}

/// Configuration state returned to the Settings view and first-run wizard.
#[derive(Serialize)]
struct ConfigState {
    config: Config,
    /// True when `config.toml` did not exist before this call (UX-06).
    first_run: bool,
    config_path: PathBuf,
    default_clips_dir: Option<PathBuf>,
}

/// Live daemon status returned over IPC when `spoold` is running.
#[derive(Serialize)]
struct DaemonInfo {
    version: String,
    #[serde(flatten)]
    status: Status,
}

/// Update availability and install-safety snapshot returned to the UI (UX-12).
#[derive(Serialize)]
struct UpdateCheckResult {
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

/// The folders the page may read files from: the thumbnails', and those of
/// the clips listed so far.
#[derive(Default)]
struct Readable(Mutex<HashSet<PathBuf>>);

/// Every clip and screenshot of the index, newest first.
// Off the main thread: reading 5,000+ rows and checking thumbnails must never
// stall the webview (Phase 2 exit criterion).
#[tauri::command(async)]
fn clips(app: AppHandle, readable: State<'_, Readable>) -> Result<Vec<Item>, String> {
    let db = paths::library_db().ok_or("cannot find the local application data folder")?;
    // No index yet: spoold has not run, there is nothing to show.
    if !db.exists() {
        return Ok(Vec::new());
    }
    let thumbnails = paths::thumbnails_dir();
    let clips = Library::open(&db)
        .and_then(|library| {
            let _ = library.prune_missing(thumbnails.as_deref());
            library.list(&Query::default())
        })
        .map_err(|e| e.to_string())?;
    let mut readable = readable.0.lock().unwrap_or_else(PoisonError::into_inner);
    for clip in &clips {
        if let Some(dir) = clip.path.parent()
            && readable.insert(dir.to_owned())
        {
            app.asset_protocol_scope()
                .allow_directory(dir, false)
                .map_err(|e| e.to_string())?;
        }
    }
    let existing_thumbs: HashSet<OsString> = thumbnails
        .as_deref()
        .and_then(|dir| std::fs::read_dir(dir).ok())
        .map(|entries| entries.flatten().map(|e| e.file_name()).collect())
        .unwrap_or_default();
    Ok(clips
        .into_iter()
        .map(|clip| {
            let thumbnail = thumbnails.as_deref().and_then(|dir| {
                let path = thumbnail_path(dir, &clip.sidecar.id);
                let name = path.file_name()?;
                existing_thumbs.contains(name).then_some(path)
            });
            Item {
                thumbnail,
                size_bytes: file_size(&clip.path),
                path: clip.path,
                sidecar: clip.sidecar,
            }
        })
        .collect())
}

/// The size of the file at `path`, 0 when it cannot be read.
fn file_size(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |m| m.len())
}

fn item(clip: Clip, thumbnails: Option<&Path>) -> Item {
    Item {
        size_bytes: file_size(&clip.path),
        thumbnail: thumbnails
            .map(|dir| thumbnail_path(dir, &clip.sidecar.id))
            .filter(|path| path.exists()),
        path: clip.path,
        sidecar: clip.sidecar,
    }
}

/// Toggles the favorite flag of `path` in its sidecar and index (LIB-06).
#[tauri::command(async)]
fn toggle_favorite(path: PathBuf) -> Result<Item, String> {
    let db = paths::library_db().ok_or("cannot find the local application data folder")?;
    let library = Library::open(&db).map_err(|e| e.to_string())?;
    let sidecar = library
        .edit(&path, |s| s.favorite = !s.favorite)
        .map_err(|e| e.to_string())?;
    Ok(item(
        Clip { path, sidecar },
        paths::thumbnails_dir().as_deref(),
    ))
}

/// Replaces the tag list of `path` in its sidecar and index (LIB-06).
#[tauri::command(async)]
fn set_tags(path: PathBuf, tags: Vec<String>) -> Result<Item, String> {
    let db = paths::library_db().ok_or("cannot find the local application data folder")?;
    let library = Library::open(&db).map_err(|e| e.to_string())?;
    let mut clean: Vec<String> = Vec::new();
    for raw in tags {
        let tag = raw.trim().to_owned();
        if !tag.is_empty()
            && !clean
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(&tag))
        {
            clean.push(tag);
        }
    }
    let sidecar = library
        .edit(&path, |s| s.tags = clean)
        .map_err(|e| e.to_string())?;
    Ok(item(
        Clip { path, sidecar },
        paths::thumbnails_dir().as_deref(),
    ))
}

/// Sets the title and notes of `path` in its sidecar and index (LIB-12);
/// blank text removes them.
#[tauri::command(async)]
fn set_details(path: PathBuf, title: String, notes: String) -> Result<Item, String> {
    let db = paths::library_db().ok_or("cannot find the local application data folder")?;
    let library = Library::open(&db).map_err(|e| e.to_string())?;
    let text = |s: String| Some(s.trim().to_owned()).filter(|s| !s.is_empty());
    let sidecar = library
        .edit(&path, |s| {
            s.title = text(title);
            s.notes = text(notes);
        })
        .map_err(|e| e.to_string())?;
    Ok(item(
        Clip { path, sidecar },
        paths::thumbnails_dir().as_deref(),
    ))
}

/// Saves the part of `path` from `start_ms` to `end_ms` as a new clip next
/// to it (EDT-01), and indexes it if spoold has made the index. Its
/// thumbnail comes with spoold's next pass; its folder is already readable.
// Off the main thread: reading the clip takes a moment.
#[tauri::command(async)]
fn trim(path: PathBuf, start_ms: u64, end_ms: u64) -> Result<Item, String> {
    let (start, end) = (
        Duration::from_millis(start_ms),
        Duration::from_millis(end_ms),
    );
    if start >= end {
        return Err("the end must come after the start".into());
    }
    let library = require_indexed_clip(&path)?;
    #[cfg(target_os = "windows")]
    let cut = |to: &Path| spool_mux::mp4::trim(&path, to, start, end);
    #[cfg(not(target_os = "windows"))]
    let cut = |_: &Path| {
        Err::<(Duration, Duration), _>("trimming needs FFmpeg, built for Windows only so far")
    };
    trim_clip(Some(&library), &path, cut)
        .map(|clip| item(clip, paths::thumbnails_dir().as_deref()))
        .map_err(|e| e.to_string())
}

/// Saves `path` re-encoded on the GPU to fit `preset`'s size (EDT-03,
/// EDT-04) as a new clip next to it, and indexes it if spoold has made the
/// index.
#[tauri::command(async)]
fn export(path: PathBuf, preset: String) -> Result<Item, String> {
    let preset: spool_export::Preset = preset.parse().map_err(|e| format!("{e}"))?;
    let library = require_indexed_clip(&path)?;
    #[cfg(target_os = "windows")]
    let make = |to: &Path| {
        let adapter = paths::config_file()
            .and_then(|p| Config::load(&p).ok())
            .map_or(0, |c| c.video.adapter);
        spool_export::export(&path, to, preset.max_bytes(), adapter)
    };
    #[cfg(not(target_os = "windows"))]
    let make = |_: &Path| {
        Err::<Duration, _>("exporting needs FFmpeg and Media Foundation: Windows only so far")
    };
    let suffix = preset.name().replace('-', "_");
    export_clip(Some(&library), &path, &suffix, make)
        .map(|clip| item(clip, paths::thumbnails_dir().as_deref()))
        .map_err(|e| e.to_string())
}

#[derive(Serialize)]
struct CompressResult {
    compressed: bool,
    old_bytes: u64,
    new_bytes: u64,
    codec: Option<String>,
}

/// Re-encodes `path` in place to HEVC or AV1 on the GPU (LIB-10), updating its
/// sidecar and index row when smaller.
#[tauri::command(async)]
fn compress_clip(
    path: PathBuf,
    codec: Option<String>,
    quality: Option<String>,
) -> Result<CompressResult, String> {
    use spool_core::config::{CompressionCodec, CompressionQuality};

    let cfg = paths::config_file()
        .and_then(|p| Config::load(&p).ok())
        .unwrap_or_default();
    let target_codec = match codec.as_deref().map(str::to_ascii_lowercase).as_deref() {
        None => cfg.compression.codec,
        Some("hevc" | "h265") => CompressionCodec::Hevc,
        Some("av1") => CompressionCodec::Av1,
        Some(other) => return Err(format!("unknown codec `{other}`: use `hevc` or `av1`")),
    };
    let target_quality = match quality.as_deref().map(str::to_ascii_lowercase).as_deref() {
        None => cfg.compression.quality,
        Some("low") => CompressionQuality::Low,
        Some("medium") => CompressionQuality::Medium,
        Some("high") => CompressionQuality::High,
        Some("ultra") => CompressionQuality::Ultra,
        Some(other) => {
            return Err(format!(
                "unknown quality `{other}`: use `low`, `medium`, `high` or `ultra`"
            ));
        }
    };

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (path, target_codec, target_quality);
        Err("compressing clips needs FFmpeg and Media Foundation: Windows only so far".into())
    }

    #[cfg(target_os = "windows")]
    {
        use spool_export::{CompressOptions, CompressOutcome};
        use spool_library::{edit_sidecar, existing_sidecar_path};

        let options = CompressOptions {
            codec: target_codec,
            quality: target_quality,
            adapter: cfg.video.adapter,
        };
        match spool_export::compress(&path, options).map_err(|e| e.to_string())? {
            CompressOutcome::Compressed {
                old_bytes,
                new_bytes,
                codec: actual,
                hdr,
            } => {
                if existing_sidecar_path(&path).is_some() {
                    let sidecar = edit_sidecar(&path, |s| {
                        s.video.codec = actual.as_str().to_owned();
                        s.video.hdr = hdr;
                        s.sha256 = None;
                    })
                    .map_err(|e| e.to_string())?;
                    if let Some(lib) = open_library()? {
                        lib.add(&path, &sidecar).map_err(|e| e.to_string())?;
                    }
                }
                Ok(CompressResult {
                    compressed: true,
                    old_bytes,
                    new_bytes,
                    codec: Some(actual.as_str().to_owned()),
                })
            }
            CompressOutcome::NotSmaller {
                old_bytes,
                new_bytes,
            } => Ok(CompressResult {
                compressed: false,
                old_bytes,
                new_bytes,
                codec: None,
            }),
        }
    }
}

/// The index spoold keeps, or `None` before spoold has made it.
fn open_library() -> Result<Option<Library>, String> {
    let db = paths::library_db().ok_or("cannot find the local application data folder")?;
    if !db.exists() {
        return Ok(None);
    }
    Library::open(&db).map(Some).map_err(|e| e.to_string())
}

/// Opens the SQLite library index, creating it if needed.
fn require_library() -> Result<Library, String> {
    let db = paths::library_db().ok_or("cannot find the local application data folder")?;
    Library::open(&db).map_err(|e| e.to_string())
}

/// Verifies `path` is currently indexed in the library before acting on it,
/// preventing a compromised webview from operating on arbitrary local files.
fn require_indexed_clip(path: &Path) -> Result<Library, String> {
    let library = require_library()?;
    if !library.contains_path(path).map_err(|e| e.to_string())? {
        return Err(format!("clip not found in library: {}", path.display()));
    }
    Ok(library)
}

fn is_allowed_folder_target(path: &Path) -> bool {
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    if open_library()
        .ok()
        .flatten()
        .and_then(|lib| lib.contains_path(&abs).ok())
        .unwrap_or(false)
    {
        return true;
    }
    if let Some(cfg_file) = paths::config_file() {
        let cfg_abs = std::path::absolute(&cfg_file).unwrap_or(cfg_file);
        if abs == cfg_abs || cfg_abs.parent().is_some_and(|p| abs == p) {
            return true;
        }
    }
    if let Some(clips_dir) = paths::config_file()
        .and_then(|p| Config::load(&p).ok())
        .and_then(|c| c.storage.folder)
        .or_else(paths::default_clips_dir)
    {
        let clips_abs = std::path::absolute(&clips_dir).unwrap_or(clips_dir);
        if abs == clips_abs || abs.starts_with(&clips_abs) {
            return true;
        }
    }
    false
}

/// Deletes a clip or screenshot from disk (media file, sidecar, thumbnail) and
/// removes it from the SQLite index.
#[tauri::command(async)]
fn delete_clip(path: PathBuf) -> Result<(), String> {
    let library = require_indexed_clip(&path)?;
    library
        .delete(&path, paths::thumbnails_dir().as_deref())
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Puts the clip or screenshot at `path` on the clipboard as a file
/// (SHR-01), to paste it into Discord, a chat or a folder.
#[tauri::command(async)]
fn copy(path: PathBuf) -> Result<(), String> {
    let _ = require_indexed_clip(&path)?;
    #[cfg(target_os = "windows")]
    return spool_platform::copy_file(&path).map_err(|e| e.to_string());
    #[cfg(not(target_os = "windows"))]
    Err(format!(
        "cannot copy {}: the clipboard works on Windows only so far",
        path.display()
    ))
}

/// Opens the folder containing `path` (or `path` itself if it is a directory)
/// in the system file manager.
#[tauri::command(async)]
fn open_folder(path: PathBuf) -> Result<(), String> {
    if !is_allowed_folder_target(&path) {
        return Err(format!(
            "cannot open {}: path is outside the Spool library and configuration folders",
            path.display()
        ));
    }
    let dir = if path.is_dir() {
        path
    } else {
        path.parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| format!("cannot find the parent folder of {}", path.display()))?
    };
    #[cfg(target_os = "windows")]
    return spool_platform::open_folder(&dir).map_err(|e| e.to_string());
    #[cfg(not(target_os = "windows"))]
    Err(format!(
        "cannot open {}: opening folders works on Windows only so far",
        dir.display()
    ))
}

/// Reads `config.toml`, reporting whether it existed yet (for UX-06).
#[tauri::command(async)]
fn get_config() -> Result<ConfigState, String> {
    let config_path = paths::config_file().ok_or("cannot find the configuration folder")?;
    let first_run = !config_path.exists();
    let config = Config::load(&config_path).map_err(|e| e.to_string())?;
    Ok(ConfigState {
        config,
        first_run,
        config_path,
        default_clips_dir: paths::default_clips_dir(),
    })
}

/// Validates and writes `config.toml` atomically, then asks `spoold` over IPC
/// to reload it live so changed hotkeys and settings take effect immediately
/// without dropping the replay buffer. Falls back to restarting an older
/// daemon whose IPC protocol predates live reload.
#[tauri::command(async)]
fn save_config(config: Config) -> Result<(), String> {
    let config_path = paths::config_file().ok_or("cannot find the configuration folder")?;
    config.save(&config_path).map_err(|e| e.to_string())?;
    reload_daemon()
}

fn reload_daemon() -> Result<(), String> {
    match Client::connect() {
        Ok(mut client) => match client
            .request(&Request::ReloadConfig)
            .map_err(|e| e.to_string())?
        {
            Response::ConfigReloaded => Ok(()),
            Response::Error { message } => Err(message),
            other => Err(format!("unexpected daemon response: {other:?}")),
        },
        Err(IpcError::NotRunning) => Ok(()),
        Err(IpcError::Protocol { .. }) => {
            #[cfg(target_os = "windows")]
            restart_daemon_if_safe();
            Ok(())
        }
        Err(e) => Err(e.to_string()),
    }
}

/// Starts `spoold.exe` if it is not already running and waits briefly for its
/// IPC pipe to accept connections.
#[tauri::command(async)]
fn start_daemon() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        if Client::connect().is_ok() {
            return Ok(());
        }
        let spoold = find_spoold_exe()
            .ok_or_else(|| "spoold.exe was not found next to spool-app.exe".to_owned())?;
        spawn_spoold(&spoold).map_err(|e| e.to_string())?;
        for _ in 0..20 {
            std::thread::sleep(Duration::from_millis(200));
            if Client::connect().is_ok() {
                return Ok(());
            }
        }
        Err("spoold started but did not answer over IPC in time".into())
    }
    #[cfg(not(target_os = "windows"))]
    Err("starting spoold from the UI works on Windows only so far".into())
}

/// Queries `spoold` over IPC for its live status; `None` if not running.
fn query_daemon() -> Option<DaemonInfo> {
    let mut client = Client::connect().ok()?;
    let version = client.version.clone();
    match client.request(&Request::GetStatus).ok()? {
        Response::Status(status) => Some(DaemonInfo { version, status }),
        _ => None,
    }
}

/// Asks `spoold` for its status over IPC; returns `None` when not running.
#[tauri::command(async)]
fn daemon_status() -> Option<DaemonInfo> {
    query_daemon()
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
fn check_update() -> Result<UpdateCheckResult, String> {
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
async fn install_update(app: AppHandle) -> Result<(), String> {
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
fn open_release_notes(url: String) -> Result<(), String> {
    if !url.starts_with("https://github.com/Cobbrou/Spool/") {
        return Err("only Spool GitHub URLs may be opened".into());
    }
    open_in_browser(&url)
}

/// Sends a quick capture command to `spoold` over IPC.
#[tauri::command(async)]
fn daemon_action(action: String) -> Result<String, String> {
    let request = match action.as_str() {
        "save_clip" => Request::SaveClip {
            duration_secs: None,
            after_secs: None,
            ago_secs: None,
        },
        "save_screenshot" => Request::SaveScreenshot,
        "start_recording" => Request::StartRecording,
        "stop_recording" => Request::StopRecording,
        other => return Err(format!("unknown action: {other}")),
    };
    let mut client = Client::connect().map_err(|e| e.to_string())?;
    match client.request(&request).map_err(|e| e.to_string())? {
        Response::ClipSaved { path, .. }
        | Response::ScreenshotSaved { path }
        | Response::RecordingStarted { path }
        | Response::RecordingStopped { path, .. } => Ok(path.display().to_string()),
        Response::Error { message } => Err(message),
        other => Err(format!("unexpected daemon response: {other:?}")),
    }
}

/// The connection that holds spoold's hotkeys paused while a hotkey field
/// records keys: spoold registers them again when it closes, even if the
/// window crashes.
static HOTKEY_PAUSE: Mutex<Option<Client>> = Mutex::new(None);

/// Pauses spoold's global hotkeys, which would otherwise take the keys a
/// hotkey field records, or registers them again.
#[tauri::command(async)]
fn pause_hotkeys(paused: bool) -> Result<(), String> {
    let mut held = HOTKEY_PAUSE.lock().unwrap_or_else(PoisonError::into_inner);
    if !paused {
        // Closing the connection resumes them.
        *held = None;
        return Ok(());
    }
    if held.is_none() {
        let mut client = Client::connect().map_err(|e| e.to_string())?;
        match client
            .request(&Request::PauseHotkeys { paused })
            .map_err(|e| e.to_string())?
        {
            Response::HotkeysPaused { .. } => *held = Some(client),
            Response::Error { message } => return Err(message),
            other => return Err(format!("unexpected daemon response: {other:?}")),
        }
    }
    Ok(())
}

/// Probes local GPUs and available encoders and returns recommended settings
/// (ENC-09).
#[tauri::command(async)]
fn probe_capabilities() -> Result<serde_json::Value, String> {
    #[cfg(target_os = "windows")]
    {
        let report = spool_encode::probe::probe();
        serde_json::to_value(&report).map_err(|e| e.to_string())
    }
    #[cfg(not(target_os = "windows"))]
    Err("hardware encoder probing works on Windows only so far".into())
}

/// Query for local game artwork (GAME-04).
#[derive(Deserialize)]
struct GameArtworkQuery {
    name: String,
    steam_app_id: Option<u32>,
}

/// Resolved local artwork paths for one game (GAME-04).
#[derive(Serialize)]
struct GameArtworkInfo {
    icon: Option<PathBuf>,
    cover: Option<PathBuf>,
    header: Option<PathBuf>,
}

/// Resolves local icons and cover art for the given games from Steam's local
/// library cache and Spool's local game cache (GAME-04, zero network calls).
#[tauri::command(async)]
fn game_artwork(games: Vec<GameArtworkQuery>) -> HashMap<String, GameArtworkInfo> {
    #[cfg(target_os = "windows")]
    let steam = spool_games::steam_dir();
    #[cfg(not(target_os = "windows"))]
    let steam: Option<PathBuf> = None;
    let custom = paths::games_cache_dir();

    let mut out = HashMap::with_capacity(games.len());
    for g in games {
        let art = spool_games::resolve_artwork(
            &g.name,
            g.steam_app_id,
            steam.as_deref(),
            custom.as_deref(),
        );
        if !art.is_empty() {
            out.insert(
                g.name,
                GameArtworkInfo {
                    icon: art.icon,
                    cover: art.cover,
                    header: art.header,
                },
            );
        }
    }
    out
}

/// An installed game automatically detected from local launchers (GAME-01).
#[derive(Serialize)]
struct DetectedGame {
    name: String,
    dir: PathBuf,
    steam_app_id: Option<u32>,
    icon: Option<PathBuf>,
}

/// Lists installed games detected locally from Steam, Epic, GOG and Battle.net
/// (GAME-01, GAME-04, zero network calls).
#[tauri::command(async)]
fn detected_games() -> Vec<DetectedGame> {
    #[cfg(target_os = "windows")]
    {
        let steam = spool_games::steam_dir();
        let custom = paths::games_cache_dir();
        let mut games: Vec<DetectedGame> = spool_games::installed_games()
            .into_iter()
            .map(|g| {
                let art = spool_games::resolve_artwork(
                    &g.name,
                    g.steam_app_id,
                    steam.as_deref(),
                    custom.as_deref(),
                );
                DetectedGame {
                    name: g.name,
                    dir: g.dir,
                    steam_app_id: g.steam_app_id,
                    icon: art.icon,
                }
            })
            .collect();
        games.sort_by_key(|g| g.name.to_lowercase());
        games
    }
    #[cfg(not(target_os = "windows"))]
    Vec::new()
}

/// Active Windows audio device entry returned to Settings (AUD-01, AUD-02).
#[derive(Serialize)]
struct AudioDeviceInfo {
    id: String,
    name: String,
    is_default: bool,
}

/// Active output (system audio) and input (microphone) devices.
#[derive(Serialize)]
struct AudioDevices {
    outputs: Vec<AudioDeviceInfo>,
    inputs: Vec<AudioDeviceInfo>,
}

/// Enumerates active WASAPI output and input audio devices (AUD-01, AUD-02).
#[tauri::command(async)]
fn list_audio_devices() -> AudioDevices {
    #[cfg(target_os = "windows")]
    {
        let map = |endpoint| {
            spool_audio::wasapi::list_devices(endpoint)
                .unwrap_or_default()
                .into_iter()
                .map(|d| AudioDeviceInfo {
                    id: d.id,
                    name: d.name,
                    is_default: d.is_default,
                })
                .collect()
        };
        AudioDevices {
            outputs: map(spool_audio::wasapi::Endpoint::System),
            inputs: map(spool_audio::wasapi::Endpoint::Microphone),
        }
    }
    #[cfg(not(target_os = "windows"))]
    AudioDevices {
        outputs: Vec::new(),
        inputs: Vec::new(),
    }
}

/// Opens the local crash reports and minidumps folder (PRV-05).
#[tauri::command(async)]
fn open_crashes_folder() -> Result<(), String> {
    let dir = paths::crashes_dir().ok_or("cannot find the local application data folder")?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    #[cfg(target_os = "windows")]
    return spool_platform::open_folder(&dir).map_err(|e| e.to_string());
    #[cfg(not(target_os = "windows"))]
    Err(format!(
        "cannot open {}: opening folders works on Windows only so far",
        dir.display()
    ))
}

#[cfg(target_os = "windows")]
fn find_spoold_exe() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let adjacent = dir.join("spoold.exe");
        if adjacent.is_file() {
            return Some(adjacent);
        }
    }
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        let installed = PathBuf::from(local_app_data)
            .join("Programs")
            .join("Spool")
            .join("spoold.exe");
        if installed.is_file() {
            return Some(installed);
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn spawn_spoold(path: &Path) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new(path)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(|_| ())
}

/// Fallback for restarting an older `spoold.exe` that does not speak
/// `Request::ReloadConfig` yet.
#[cfg(target_os = "windows")]
fn restart_daemon_if_safe() {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    if let Some(info) = query_daemon()
        && info.status.recording
    {
        return;
    }
    let Some(spoold) = find_spoold_exe() else {
        return;
    };
    let _ = std::process::Command::new("taskkill")
        .args(["/F", "/IM", "spoold.exe"])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(100));
        if matches!(Client::connect(), Err(IpcError::NotRunning)) {
            break;
        }
    }
    let _ = spawn_spoold(&spoold);
}

/// Starts `spoold.exe` in the background if it sits alongside `spool-app.exe`
/// and is not already running, so opening Spool works out of the box.
#[cfg(target_os = "windows")]
fn ensure_daemon_running() {
    std::thread::spawn(|| {
        if Client::connect().is_ok() {
            return;
        }
        if let Some(spoold) = find_spoold_exe() {
            let _ = spawn_spoold(&spoold);
        }
    });
}

/// OS keychain adapter for `spool-storage` commands (PRV-03).
#[derive(Default)]
struct KeychainSecrets(OsKeychain);

impl SecretStore for KeychainSecrets {
    fn get(&self, key: &str) -> Result<Option<String>, StorageError> {
        self.0
            .get(key)
            .map_err(|e| StorageError::SecretStore(e.to_string()))
    }

    fn set(&self, key: &str, value: &str) -> Result<(), StorageError> {
        self.0
            .set(key, value)
            .map_err(|e| StorageError::SecretStore(e.to_string()))
    }

    fn delete(&self, key: &str) -> Result<(), StorageError> {
        self.0
            .delete(key)
            .map_err(|e| StorageError::SecretStore(e.to_string()))
    }
}

fn is_upload_in_progress() -> bool {
    paths::sync_db()
        .filter(|p| p.exists())
        .and_then(|p| SyncQueue::open(&p).ok())
        .and_then(|q| q.summary().ok())
        .is_some_and(|s| s.uploading > 0)
}

/// Returns aggregate external-storage sync counters (STO-08).
#[tauri::command(async)]
fn sync_status() -> Result<QueueSummary, String> {
    let Some(db) = paths::sync_db() else {
        return Ok(QueueSummary::default());
    };
    if !db.exists() {
        return Ok(QueueSummary::default());
    }
    let queue = SyncQueue::open(&db).map_err(|e| e.to_string())?;
    queue.summary().map_err(|e| e.to_string())
}

/// Re-queues failed external-storage upload jobs (STO-08).
#[tauri::command(async)]
fn sync_retry(clip_id: Option<String>) -> Result<usize, String> {
    let db = paths::sync_db().ok_or("cannot find the local application data folder")?;
    let queue = SyncQueue::open(&db).map_err(|e| e.to_string())?;
    queue
        .retry_failed(clip_id.as_deref())
        .map_err(|e| e.to_string())
}

/// Tests the credentials of `backend`, as the settings show it, saved or
/// not, and the connection to it (STO-02).
#[tauri::command]
async fn storage_test(backend: StorageBackendConfig) -> Result<usize, String> {
    let secrets: Arc<dyn SecretStore> = Arc::new(KeychainSecrets::default());
    let backend = build_backend(&backend, &secrets).map_err(|e| e.to_string())?;
    backend
        .probe(backend.root())
        .await
        .map_err(|e| e.to_string())
}

/// How long the browser has to bring an OAuth sign-in back.
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(300);

/// Signs `backend` in to its provider (STO-03, STO-06, PRV-04): opens the
/// provider's page in the browser, waits for it to call back on the
/// loopback port, and saves the tokens in the OS keychain.
#[tauri::command]
async fn storage_login(backend: StorageBackendConfig) -> Result<(), String> {
    let (provider, client_id) = match &backend.kind {
        StorageBackendKind::GDrive { client_id } => (OAuthProvider::GDRIVE, client_id),
        StorageBackendKind::OneDrive { client_id } => (OAuthProvider::ONEDRIVE, client_id),
        StorageBackendKind::Dropbox { client_id } => (OAuthProvider::DROPBOX, client_id),
        _ => {
            return Err(format!(
                "{} does not sign in through a browser",
                backend.name
            ));
        }
    };
    let secrets = KeychainSecrets::default();
    let client = provider
        .client(client_id.as_deref(), &backend.id, &secrets)
        .map_err(|e| e.to_string())?;
    let pending = PendingAuth::start(provider, client)
        .await
        .map_err(|e| e.to_string())?;
    open_in_browser(pending.authorize_url.as_str())?;
    tokio::time::timeout(SIGN_IN_TIMEOUT, pending.finish(&backend.id, &secrets))
        .await
        .map_err(|_| "the sign-in took longer than 5 minutes: try again".to_owned())?
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Opens `url` in the default browser.
fn open_in_browser(url: &str) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        spool_platform::open_url(url).map_err(|e| format!("cannot open the browser: {e}"))
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = url;
        Err("signing in works on Windows only so far".into())
    }
}

/// Stores an SFTP password or key passphrase in the OS keychain (STO-07,
/// PRV-03).
#[tauri::command(async)]
fn storage_set_sftp(
    backend_id: String,
    password: Option<String>,
    key_passphrase: Option<String>,
) -> Result<(), String> {
    let secrets = KeychainSecrets::default();
    store_credentials(
        &secrets,
        &backend_id,
        &SftpCredentials {
            password,
            key_passphrase,
        },
    )
    .map_err(|e| e.to_string())
}

/// Stores S3 access keys in the OS keychain (STO-04, PRV-03).
#[tauri::command(async)]
fn storage_set_s3(
    backend_id: String,
    access_key_id: String,
    secret_access_key: String,
) -> Result<(), String> {
    let secrets = KeychainSecrets::default();
    store_credentials(
        &secrets,
        &backend_id,
        &S3Credentials {
            access_key_id,
            secret_access_key,
        },
    )
    .map_err(|e| e.to_string())
}

/// Stores a WebDAV password in the OS keychain (STO-05, PRV-03).
#[tauri::command(async)]
fn storage_set_webdav(backend_id: String, password: String) -> Result<(), String> {
    let secrets = KeychainSecrets::default();
    store_credentials(&secrets, &backend_id, &WebDavCredentials { password })
        .map_err(|e| e.to_string())
}

/// Deletes stored credentials for a backend from the OS keychain (PRV-03).
#[tauri::command(async)]
fn storage_logout(backend_id: String) -> Result<(), String> {
    let secrets = KeychainSecrets::default();
    delete_credentials(&secrets, &backend_id).map_err(|e| e.to_string())
}

/// Public key and recovery key returned when generating a new `age` encryption
/// identity (STO-11).
#[derive(Serialize)]
struct GeneratedEncryptionKey {
    public_key: String,
    recovery_key: String,
}

/// Returns the Bech32 public key (`age1...`) of the stored client-side
/// encryption key, or `None` when none is configured (STO-11).
#[tauri::command(async)]
fn storage_encryption_status() -> Result<Option<String>, String> {
    let secrets = KeychainSecrets::default();
    load_identity(&secrets)
        .map(|opt| opt.map(|id| public_key(&id)))
        .map_err(|e| e.to_string())
}

/// Generates a new `age` encryption key, stores it in the OS keychain, and
/// returns its public key and formatted recovery key (STO-11).
#[tauri::command(async)]
fn storage_encryption_generate() -> Result<GeneratedEncryptionKey, String> {
    let secrets = KeychainSecrets::default();
    let identity = generate_identity();
    store_identity(&secrets, &identity).map_err(|e| e.to_string())?;
    Ok(GeneratedEncryptionKey {
        public_key: public_key(&identity),
        recovery_key: format_recovery_key(&identity),
    })
}

/// Exports the stored `age` recovery key from the OS keychain (STO-11).
#[tauri::command(async)]
fn storage_encryption_export() -> Result<String, String> {
    let secrets = KeychainSecrets::default();
    let identity = load_identity(&secrets)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "no encryption key configured".to_owned())?;
    Ok(format_recovery_key(&identity))
}

/// Imports an `age` secret key or recovery key file into the OS keychain and
/// returns its public key (STO-11).
#[tauri::command(async)]
fn storage_encryption_import(key: String) -> Result<String, String> {
    let identity = parse_identity(&key).map_err(|e| e.to_string())?;
    let secrets = KeychainSecrets::default();
    store_identity(&secrets, &identity).map_err(|e| e.to_string())?;
    Ok(public_key(&identity))
}

/// Per-destination sync status for a single clip (STO-12).
#[derive(Serialize)]
struct ClipDestinationStatus {
    backend_id: String,
    backend_name: String,
    status: spool_storage::SyncState,
    last_error: Option<String>,
    encrypted: bool,
}

/// Returns the sync status of `clip_id` across every configured destination (STO-12).
#[tauri::command(async)]
fn storage_clip_sync_status(clip_id: String) -> Result<Vec<ClipDestinationStatus>, String> {
    let (config, queue) = config_and_queue()?;
    let jobs = queue.list_for_clip(&clip_id).map_err(|e| e.to_string())?;
    Ok(jobs
        .into_iter()
        .map(|job| {
            let cfg = config
                .storage
                .backends
                .iter()
                .find(|b| b.id == job.backend_id);
            ClipDestinationStatus {
                backend_name: cfg.map_or_else(|| job.backend_id.clone(), |b| b.name.clone()),
                encrypted: cfg.is_some_and(|b| b.encrypt),
                backend_id: job.backend_id,
                status: job.status,
                last_error: job.last_error,
            }
        })
        .collect())
}

/// Generates a shareable URL for a synced clip (SHR-02, STO-12).
#[tauri::command]
async fn storage_share_link(clip_id: String, backend_id: Option<String>) -> Result<String, String> {
    let (config, queue) = tauri::async_runtime::spawn_blocking(config_and_queue)
        .await
        .map_err(|e| e.to_string())??;
    let secrets: Arc<dyn SecretStore> = Arc::new(KeychainSecrets::default());
    clip_share_link(&config, &queue, &secrets, &clip_id, backend_id.as_deref())
        .await
        .map_err(|e| e.to_string())?
        .map(|u| u.to_string())
        .ok_or_else(|| format!("clip `{clip_id}` is not synced to any matching backend"))
}

fn config_and_queue() -> Result<(Config, SyncQueue), String> {
    let cfg_path = paths::config_file().ok_or("cannot find the configuration folder")?;
    let config = Config::load(&cfg_path).map_err(|e| e.to_string())?;
    let db = paths::sync_db().ok_or("cannot find the local application data folder")?;
    let queue = SyncQueue::open(&db).map_err(|e| e.to_string())?;
    Ok((config, queue))
}

/// Whether a Discord webhook is saved in the OS keychain (SHR-03).
#[tauri::command(async)]
fn discord_webhook_set() -> Result<bool, String> {
    discord::load_webhook(&KeychainSecrets::default())
        .map(|url| url.is_some())
        .map_err(|e| e.to_string())
}

/// Saves the Discord webhook in the OS keychain, or forgets it when `url`
/// is empty.
#[tauri::command(async)]
fn discord_save_webhook(url: String) -> Result<(), String> {
    let secrets = KeychainSecrets::default();
    if url.trim().is_empty() {
        secrets.delete(discord::WEBHOOK_SECRET_KEY)
    } else {
        discord::store_webhook(&secrets, &url)
    }
    .map_err(|e| e.to_string())
}

/// Posts the clip at `path` to the Discord webhook: the file up to 10 MB,
/// else its share link when it is synced.
#[tauri::command]
async fn discord_post(path: PathBuf, message: String) -> Result<(), String> {
    let check_path = path.clone();
    let (config, queue) = tauri::async_runtime::spawn_blocking(move || {
        let _ = require_indexed_clip(&check_path)?;
        config_and_queue()
    })
    .await
    .map_err(|e| e.to_string())??;
    discord::post_clip(
        &config,
        &queue,
        &(Arc::new(KeychainSecrets::default()) as Arc<dyn SecretStore>),
        &path,
        &message,
    )
    .await
    .map_err(|e| e.to_string())
}

fn main() {
    #[cfg(target_os = "windows")]
    if let Some(crashes) = paths::crashes_dir() {
        spool_platform::install_crash_handlers(crashes, "spool-app", env!("CARGO_PKG_VERSION"));
    }
    #[cfg(target_os = "windows")]
    ensure_daemon_running();
    let result = tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            if let Some(dir) = paths::thumbnails_dir() {
                app.asset_protocol_scope().allow_directory(&dir, false)?;
            }
            if let Some(dir) = paths::games_cache_dir() {
                let _ = app.asset_protocol_scope().allow_directory(&dir, true);
            }
            #[cfg(target_os = "windows")]
            if let Some(steam) = spool_games::steam_dir() {
                let cache = steam.join("appcache").join("librarycache");
                if cache.is_dir() {
                    let _ = app.asset_protocol_scope().allow_directory(&cache, true);
                }
            }
            Ok(())
        })
        .manage(Readable::default())
        .invoke_handler(tauri::generate_handler![
            clips,
            toggle_favorite,
            set_tags,
            set_details,
            trim,
            export,
            compress_clip,
            delete_clip,
            copy,
            open_folder,
            get_config,
            save_config,
            daemon_status,
            daemon_action,
            pause_hotkeys,
            start_daemon,
            check_update,
            install_update,
            open_release_notes,
            probe_capabilities,
            game_artwork,
            detected_games,
            list_audio_devices,
            open_crashes_folder,
            sync_status,
            sync_retry,
            storage_test,
            storage_set_s3,
            storage_set_webdav,
            storage_set_sftp,
            storage_login,
            storage_logout,
            storage_encryption_status,
            storage_encryption_generate,
            storage_encryption_export,
            storage_encryption_import,
            storage_clip_sync_status,
            storage_share_link,
            discord_webhook_set,
            discord_save_webhook,
            discord_post
        ])
        .run(tauri::generate_context!());
    if let Err(e) = result {
        eprintln!("spool-app failed: {e}");
        std::process::exit(1);
    }
}
