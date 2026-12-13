//! Desktop integration: global hotkeys and tray icon (UX-01, UX-02), run on
//! the platform's message loop. Windows only for now (ADR-0008).

#[cfg(target_os = "windows")]
mod i18n;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
pub use windows::*;
