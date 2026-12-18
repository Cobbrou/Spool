use std::collections::HashMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use spool_core::paths;

/// Opens `url` in the default browser.
pub fn open_in_browser(url: &str) -> Result<(), String> {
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

/// Probes local GPUs and available encoders and returns recommended settings
/// (ENC-09).
#[tauri::command(async)]
pub fn probe_capabilities() -> Result<serde_json::Value, String> {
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
pub struct GameArtworkQuery {
    name: String,
    steam_app_id: Option<u32>,
}

/// Resolved local artwork paths for one game (GAME-04).
#[derive(Serialize)]
pub struct GameArtworkInfo {
    icon: Option<PathBuf>,
    cover: Option<PathBuf>,
    header: Option<PathBuf>,
}

/// Resolves local icons and cover art for the given games from Steam's local
/// library cache and Spool's local game cache (GAME-04, zero network calls).
#[tauri::command(async)]
pub fn game_artwork(games: Vec<GameArtworkQuery>) -> HashMap<String, GameArtworkInfo> {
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
pub struct DetectedGame {
    name: String,
    dir: PathBuf,
    steam_app_id: Option<u32>,
    icon: Option<PathBuf>,
}

/// Lists installed games detected locally from Steam, Epic, GOG and Battle.net
/// (GAME-01, GAME-04, zero network calls).
#[tauri::command(async)]
pub fn detected_games() -> Vec<DetectedGame> {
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
pub struct AudioDeviceInfo {
    id: String,
    name: String,
    is_default: bool,
}

/// Active output (system audio) and input (microphone) devices.
#[derive(Serialize)]
pub struct AudioDevices {
    outputs: Vec<AudioDeviceInfo>,
    inputs: Vec<AudioDeviceInfo>,
}

/// Enumerates active WASAPI output and input audio devices (AUD-01, AUD-02).
#[tauri::command(async)]
pub fn list_audio_devices() -> AudioDevices {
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
pub fn open_crashes_folder() -> Result<(), String> {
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
