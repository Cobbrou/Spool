use std::collections::HashSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use serde::Serialize;
use spool_core::config::Config;
use spool_core::paths;
use spool_library::{Clip, Library, Query, Sidecar, export_clip, thumbnail_path, trim_clip};
use tauri::{AppHandle, Manager, State};

/// A clip or screenshot of the library, as the page shows it.
#[derive(Serialize)]
pub struct Item {
    path: PathBuf,
    /// Its thumbnail, once spoold has made it.
    thumbnail: Option<PathBuf>,
    /// Size of its file, for the disk usage per game (LIB-13); 0 if unreadable.
    size_bytes: u64,
    #[serde(flatten)]
    sidecar: Sidecar,
}

/// The folders the page may read files from: the thumbnails', and those of
/// the clips listed so far.
#[derive(Default)]
pub struct Readable(Mutex<HashSet<PathBuf>>);

/// The index spoold keeps, or `None` before spoold has made it.
pub fn open_library() -> Result<Option<Library>, String> {
    let db = paths::library_db().ok_or("cannot find the local application data folder")?;
    if !db.exists() {
        return Ok(None);
    }
    Library::open(&db).map(Some).map_err(|e| e.to_string())
}

/// Opens the SQLite library index, creating it if needed.
pub fn require_library() -> Result<Library, String> {
    let db = paths::library_db().ok_or("cannot find the local application data folder")?;
    Library::open(&db).map_err(|e| e.to_string())
}

/// Verifies `path` is currently indexed in the library before acting on it,
/// preventing a compromised webview from operating on arbitrary local files.
pub fn require_indexed_clip(path: &Path) -> Result<Library, String> {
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

/// Every clip and screenshot of the index, newest first.
// Off the main thread: reading 5,000+ rows and checking thumbnails must never
// stall the webview (Phase 2 exit criterion).
#[tauri::command(async)]
pub fn clips(app: AppHandle, readable: State<'_, Readable>) -> Result<Vec<Item>, String> {
    let Some(library) = open_library()? else {
        return Ok(Vec::new());
    };
    let thumbnails = paths::thumbnails_dir();
    let _ = library.prune_missing(thumbnails.as_deref());
    let clips = library.list(&Query::default()).map_err(|e| e.to_string())?;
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

/// Toggles the favorite flag of `path` in its sidecar and index (LIB-06).
#[tauri::command(async)]
pub fn toggle_favorite(path: PathBuf) -> Result<Item, String> {
    let library = require_library()?;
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
pub fn set_tags(path: PathBuf, tags: Vec<String>) -> Result<Item, String> {
    let library = require_library()?;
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
pub fn set_details(path: PathBuf, title: String, notes: String) -> Result<Item, String> {
    let library = require_library()?;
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
/// to it (EDT-01), and indexes it.
#[tauri::command(async)]
pub fn trim(path: PathBuf, start_ms: u64, end_ms: u64) -> Result<Item, String> {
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
/// EDT-04) as a new clip next to it, and indexes it.
#[tauri::command(async)]
pub fn export(path: PathBuf, preset: String) -> Result<Item, String> {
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

/// Deletes a clip or screenshot from disk (media file, sidecar, thumbnail) and
/// removes it from the SQLite index.
#[tauri::command(async)]
pub fn delete_clip(path: PathBuf) -> Result<(), String> {
    let library = require_indexed_clip(&path)?;
    library
        .delete(&path, paths::thumbnails_dir().as_deref())
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Puts the clip or screenshot at `path` on the clipboard as a file
/// (SHR-01), to paste it into Discord, a chat or a folder.
#[tauri::command(async)]
pub fn copy(path: PathBuf) -> Result<(), String> {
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
pub fn open_folder(path: PathBuf) -> Result<(), String> {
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
