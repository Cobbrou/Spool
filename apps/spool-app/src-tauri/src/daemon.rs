use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};
#[cfg(target_os = "windows")]
use std::time::Duration;

use serde::Serialize;
use spool_core::config::Config;
use spool_core::paths;
use spool_ipc::{Client, IpcError, Request, Response, Status};

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(target_os = "windows")]
const DAEMON_START_POLLS: usize = 20;
#[cfg(target_os = "windows")]
const DAEMON_START_INTERVAL: Duration = Duration::from_millis(200);
#[cfg(target_os = "windows")]
const DAEMON_STOP_POLLS: usize = 20;
#[cfg(target_os = "windows")]
const DAEMON_STOP_INTERVAL: Duration = Duration::from_millis(100);

/// Configuration state returned to the Settings view and first-run wizard.
#[derive(Serialize)]
pub struct ConfigState {
    config: Config,
    /// True when `config.toml` did not exist before this call (UX-06).
    first_run: bool,
    config_path: PathBuf,
    default_clips_dir: Option<PathBuf>,
}

/// Live daemon status returned over IPC when `spoold` is running.
#[derive(Serialize)]
pub struct DaemonInfo {
    pub version: String,
    #[serde(flatten)]
    pub status: Status,
}

/// Reads `config.toml`, reporting whether it existed yet (for UX-06).
#[tauri::command(async)]
pub fn get_config() -> Result<ConfigState, String> {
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
pub fn save_config(config: Config) -> Result<(), String> {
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
pub fn start_daemon() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        if Client::connect().is_ok() {
            return Ok(());
        }
        let spoold = find_spoold_exe()
            .ok_or_else(|| "spoold.exe was not found next to spool-app.exe".to_owned())?;
        spawn_spoold(&spoold).map_err(|e| e.to_string())?;
        for _ in 0..DAEMON_START_POLLS {
            std::thread::sleep(DAEMON_START_INTERVAL);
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
pub fn query_daemon() -> Option<DaemonInfo> {
    let mut client = Client::connect().ok()?;
    let version = client.version.clone();
    match client.request(&Request::GetStatus).ok()? {
        Response::Status(status) => Some(DaemonInfo { version, status }),
        _ => None,
    }
}

/// Asks `spoold` for its status over IPC; returns `None` when not running.
#[tauri::command(async)]
pub fn daemon_status() -> Option<DaemonInfo> {
    query_daemon()
}

/// Sends a quick capture command to `spoold` over IPC.
#[tauri::command(async)]
pub fn daemon_action(action: String) -> Result<String, String> {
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
pub fn pause_hotkeys(paused: bool) -> Result<(), String> {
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
fn spawn_spoold(path: &std::path::Path) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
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
    for _ in 0..DAEMON_STOP_POLLS {
        std::thread::sleep(DAEMON_STOP_INTERVAL);
        if matches!(Client::connect(), Err(IpcError::NotRunning)) {
            break;
        }
    }
    let _ = spawn_spoold(&spoold);
}

/// Starts `spoold.exe` in the background if it sits alongside `spool-app.exe`
/// and is not already running, so opening Spool works out of the box.
#[cfg(target_os = "windows")]
pub fn ensure_daemon_running() {
    std::thread::spawn(|| {
        if Client::connect().is_ok() {
            return;
        }
        if let Some(spoold) = find_spoold_exe() {
            let _ = spawn_spoold(&spoold);
        }
    });
}
