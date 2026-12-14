//! spool-app: the Spool window. Lists the clips of the index that spoold
//! keeps (LIB-01) with their thumbnails (LIB-03), and plays them in the
//! webview (LIB-04). It reads the index and the files; it never writes them.
//!
//! The webview runs with `--enable-blink-features=AudioVideoTracks`
//! (`tauri.conf.json`): without it Chromium plays a clip's first audio
//! track only and offers no way to choose another.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use serde::Serialize;
use spool_core::paths;
use spool_library::{Library, Query, Sidecar, thumbnail_path};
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
        .map(|clip| Item {
            thumbnail: thumbnails
                .as_deref()
                .map(|dir| thumbnail_path(dir, &clip.sidecar.id))
                .filter(|path| path.exists()),
            path: clip.path,
            sidecar: clip.sidecar,
        })
        .collect())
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
        .invoke_handler(tauri::generate_handler![clips])
        .run(tauri::generate_context!());
    if let Err(e) = result {
        eprintln!("spool-app failed: {e}");
        std::process::exit(1);
    }
}
