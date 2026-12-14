//! spool-app: the Spool window. Lists the clips of the index that spoold
//! keeps (LIB-01) with their thumbnails (LIB-03), plays them in the webview
//! (LIB-04), saves trims of them (EDT-01, ADR-0020) and copies them to the
//! clipboard as files (SHR-01). Trims are the only files it writes, with
//! their sidecar and index row, as `spool trim` does.
//!
//! The webview runs with `--enable-blink-features=AudioVideoTracks`
//! (`tauri.conf.json`): without it Chromium plays a clip's first audio
//! track only and offers no way to choose another.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use serde::Serialize;
use spool_core::paths;
use spool_library::{Clip, Library, Query, Sidecar, thumbnail_path, trim_clip};
use tauri::{AppHandle, Manager, State};

/// A clip or screenshot of the library, as the page shows it.
#[derive(Serialize)]
struct Item {
    path: PathBuf,
    /// Its thumbnail, once spoold has made it.
    thumbnail: Option<PathBuf>,
    #[serde(flatten)]
    sidecar: Sidecar,
}

/// The folders the page may read files from: the thumbnails', and those of
/// the clips listed so far.
#[derive(Default)]
struct Readable(Mutex<HashSet<PathBuf>>);

/// Every clip and screenshot of the index, newest first.
#[tauri::command]
fn clips(app: AppHandle, readable: State<'_, Readable>) -> Result<Vec<Item>, String> {
    let db = paths::library_db().ok_or("cannot find the local application data folder")?;
    // No index yet: spoold has not run, there is nothing to show.
    if !db.exists() {
        return Ok(Vec::new());
    }
    let clips = Library::open(&db)
        .and_then(|library| library.list(&Query::default()))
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
    let thumbnails = paths::thumbnails_dir();
    Ok(clips
        .into_iter()
        .map(|clip| item(clip, thumbnails.as_deref()))
        .collect())
}

fn item(clip: Clip, thumbnails: Option<&Path>) -> Item {
    Item {
        thumbnail: thumbnails
            .map(|dir| thumbnail_path(dir, &clip.sidecar.id))
            .filter(|path| path.exists()),
        path: clip.path,
        sidecar: clip.sidecar,
    }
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
    let db = paths::library_db().ok_or("cannot find the local application data folder")?;
    let library = if db.exists() {
        Some(Library::open(&db).map_err(|e| e.to_string())?)
    } else {
        None
    };
    #[cfg(target_os = "windows")]
    let cut = |to: &Path| spool_mux::mp4::trim(&path, to, start, end).map(|(from, to)| to - from);
    #[cfg(not(target_os = "windows"))]
    let cut = |_: &Path| Err::<Duration, _>("trimming needs FFmpeg, built for Windows only so far");
    trim_clip(library.as_ref(), &path, cut)
        .map(|clip| item(clip, paths::thumbnails_dir().as_deref()))
        .map_err(|e| e.to_string())
}

/// Puts the clip or screenshot at `path` on the clipboard as a file
/// (SHR-01), to paste it into Discord, a chat or a folder.
#[tauri::command]
fn copy(path: PathBuf) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    return spool_platform::copy_file(&path).map_err(|e| e.to_string());
    #[cfg(not(target_os = "windows"))]
    Err(format!(
        "cannot copy {}: the clipboard works on Windows only so far",
        path.display()
    ))
}

fn main() {
    let result = tauri::Builder::default()
        .setup(|app| {
            if let Some(dir) = paths::thumbnails_dir() {
                app.asset_protocol_scope().allow_directory(&dir, false)?;
            }
            Ok(())
        })
        .manage(Readable::default())
        .invoke_handler(tauri::generate_handler![clips, trim, copy])
        .run(tauri::generate_context!());
    if let Err(e) = result {
        eprintln!("spool-app failed: {e}");
        std::process::exit(1);
    }
}
