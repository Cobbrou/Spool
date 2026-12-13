//! `spoold`, the Spool daemon (`docs/architecture.md` §1): keeps the replay
//! buffer running and saves a clip on a hotkey or from its tray icon. Only
//! wiring: the logic lives in the crates.

// No console window outside debug builds: spoold starts at login.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(target_os = "windows")]
mod windows;

use std::path::Path;
use std::process::ExitCode;

use tracing::{error, info};
use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::fmt::writer::MakeWriterExt;

fn main() -> ExitCode {
    let Some(logs) = spool_core::paths::logs_dir() else {
        eprintln!("spoold: cannot find the user's local data folder");
        return ExitCode::FAILURE;
    };
    let _guard = match init_logs(&logs) {
        Ok(guard) => guard,
        Err(e) => {
            eprintln!("spoold: cannot write logs to {}: {e}", logs.display());
            return ExitCode::FAILURE;
        }
    };
    info!("spoold {} starting", env!("CARGO_PKG_VERSION"));
    match run() {
        Ok(()) => {
            info!("spoold stopped");
            ExitCode::SUCCESS
        }
        Err(e) => {
            // Spool's errors carry their cause in their message.
            error!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// Logs to `<logs>/spoold.<date>.log` (one file a day, the last 7 kept)
/// and to stderr; a panic is logged too, spoold having no console.
fn init_logs(dir: &Path) -> anyhow::Result<WorkerGuard> {
    // The appender prunes old files before it creates the folder.
    std::fs::create_dir_all(dir)?;
    let file = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix("spoold")
        .filename_suffix("log")
        .max_log_files(7)
        .build(dir)?;
    let (file, guard) = tracing_appender::non_blocking(file);
    tracing_subscriber::fmt()
        .with_writer(file.and(std::io::stderr))
        .with_ansi(false)
        .init();
    std::panic::set_hook(Box::new(|panic| error!("{panic}")));
    Ok(guard)
}

#[cfg(target_os = "windows")]
use windows::run;

#[cfg(not(target_os = "windows"))]
fn run() -> anyhow::Result<()> {
    anyhow::bail!("spoold only runs on Windows for now (ADR-0008)")
}
