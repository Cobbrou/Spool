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

mod daemon;
mod library;
mod storage;
mod system;
mod updates;

use spool_core::paths;
use tauri::Manager;

fn main() {
    #[cfg(target_os = "windows")]
    if let Some(crashes) = paths::crashes_dir() {
        spool_platform::install_crash_handlers(crashes, "spool-app", env!("CARGO_PKG_VERSION"));
    }
    #[cfg(target_os = "windows")]
    daemon::ensure_daemon_running();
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
        .manage(library::Readable::default())
        .invoke_handler(tauri::generate_handler![
            library::clips,
            library::toggle_favorite,
            library::set_tags,
            library::set_details,
            library::trim,
            library::export,
            library::delete_clip,
            library::copy,
            library::open_folder,
            daemon::get_config,
            daemon::save_config,
            daemon::daemon_status,
            daemon::daemon_action,
            daemon::pause_hotkeys,
            daemon::start_daemon,
            updates::check_update,
            updates::install_update,
            updates::open_release_notes,
            system::probe_capabilities,
            system::game_artwork,
            system::detected_games,
            system::list_audio_devices,
            system::open_crashes_folder,
            storage::sync_status,
            storage::sync_retry,
            storage::storage_test,
            storage::storage_set_s3,
            storage::storage_set_webdav,
            storage::storage_set_sftp,
            storage::storage_login,
            storage::storage_logout,
            storage::storage_encryption_status,
            storage::storage_encryption_generate,
            storage::storage_encryption_export,
            storage::storage_encryption_import,
            storage::storage_clip_sync_status,
            storage::storage_share_link,
            storage::discord_webhook_set,
            storage::discord_save_webhook,
            storage::discord_post
        ])
        .run(tauri::generate_context!());
    if let Err(e) = result {
        eprintln!("spool-app failed: {e}");
        std::process::exit(1);
    }
}
