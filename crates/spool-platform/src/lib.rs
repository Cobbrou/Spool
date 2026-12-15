//! Desktop integration: global hotkeys and tray icon (UX-01, UX-02), run on
//! the platform's message loop, the "clip saved" feedback (UX-03) and the
//! start with the system (UX-07), what the logs say about the machine,
//! opening a folder, and a clip copied to the clipboard as a file (SHR-01).
//! Windows only for now (ADR-0008).

#[cfg(target_os = "windows")]
mod activity;
#[cfg(target_os = "windows")]
mod autostart;
#[cfg(target_os = "windows")]
mod clipboard;
mod crash;
pub mod discord;
#[cfg(target_os = "windows")]
mod gamepad;
#[cfg(target_os = "windows")]
mod i18n;
mod keychain;
#[cfg(target_os = "windows")]
mod notify;
#[cfg(target_os = "windows")]
mod overlay;
#[cfg(target_os = "windows")]
mod system;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
pub use activity::{
    AutoPausePolicy, AutoPauseReason, evaluate_auto_pause, idle_duration, is_process_minimized,
    is_workstation_locked,
};
#[cfg(target_os = "windows")]
pub use autostart::set_autostart;
#[cfg(target_os = "windows")]
pub use clipboard::copy_file;
pub use crash::install_crash_handlers;
pub use discord::{CaptureMode, DiscordPresence, PresenceConfig, PresenceState};
pub use keychain::{KeychainError, OsKeychain, SERVICE as KEYCHAIN_SERVICE};
#[cfg(target_os = "windows")]
pub use notify::Notifier;
#[cfg(target_os = "windows")]
pub use system::{free_disk_space, open_folder, open_url, read_hidden_line, system};
#[cfg(target_os = "windows")]
pub use windows::*;
