//! `spoold`, the Spool daemon (`docs/architecture.md` §1): keeps the replay
//! buffer running and saves a clip on a hotkey or from its tray icon. Only
//! wiring: the logic lives in the crates.

// No console window outside debug builds: spoold starts at login.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(target_os = "windows")]
mod compression;
#[cfg(target_os = "windows")]
mod sync;
#[cfg(target_os = "windows")]
mod windows;

use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;

use anyhow::Context;
use spool_core::config::{Config, LogLevel};
use spool_core::paths;
use tracing::{Level, error, info};
use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::fmt::writer::MakeWriterExt;

fn main() -> ExitCode {
    let Some(logs) = paths::logs_dir() else {
        eprintln!("spoold: cannot find the user's local data folder");
        return ExitCode::FAILURE;
    };
    // Read before the logs start, since it sets their level; an error in it
    // is logged once they have.
    let config = paths::config_file()
        .context("cannot find the user's configuration folder")
        .and_then(|path| Ok((Config::load(&path)?, path)));
    let level = config
        .as_ref()
        .map_or(LogLevel::Info, |(config, _)| config.logs.level);
    let _guard = match init_logs(&logs, level) {
        Ok(guard) => guard,
        Err(e) => {
            eprintln!("spoold: cannot write logs to {}: {e}", logs.display());
            return ExitCode::FAILURE;
        }
    };
    if let Some(crashes) = paths::crashes_dir() {
        spool_platform::install_crash_handlers(crashes, "spoold", env!("CARGO_PKG_VERSION"));
    }
    info!("spoold {} starting", env!("CARGO_PKG_VERSION"));
    match config.and_then(|(config, path)| run(config, path)) {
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

/// Logs from `level` up to `<logs>/spoold.<date>.log` (one file a day, the
/// last 7 kept) and to stderr, the user's home folder redacted: logs are
/// meant to be sent with bug reports. A panic is logged too, spoold having
/// no console.
fn init_logs(dir: &Path, level: LogLevel) -> anyhow::Result<WorkerGuard> {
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
        .with_writer(Redacted {
            make: file.and(io::stderr),
            home: paths::home_dir()
                .map(|home| home.display().to_string())
                .unwrap_or_default(),
        })
        .with_max_level(match level {
            LogLevel::Error => Level::ERROR,
            LogLevel::Warn => Level::WARN,
            LogLevel::Info => Level::INFO,
            LogLevel::Debug => Level::DEBUG,
            LogLevel::Trace => Level::TRACE,
        })
        .with_ansi(false)
        .init();
    std::panic::set_hook(Box::new(|panic| error!("{panic}")));
    Ok(guard)
}

/// The writers of `make`, with `home` redacted ([`paths::redact_home`]).
struct Redacted<M> {
    make: M,
    home: String,
}

struct RedactedWriter<'a, W> {
    inner: W,
    home: &'a str,
}

impl<'a, M: MakeWriter<'a>> MakeWriter<'a> for Redacted<M> {
    type Writer = RedactedWriter<'a, M::Writer>;

    fn make_writer(&'a self) -> Self::Writer {
        RedactedWriter {
            inner: self.make.make_writer(),
            home: &self.home,
        }
    }
}

impl<W: Write> Write for RedactedWriter<'_, W> {
    /// The fmt layer writes each event in one call: a path is never split
    /// across two.
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let text = String::from_utf8_lossy(buf);
        self.inner
            .write_all(paths::redact_home(&text, self.home).as_bytes())?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

#[cfg(target_os = "windows")]
use windows::run;

#[cfg(not(target_os = "windows"))]
fn run(_config: Config, _path: std::path::PathBuf) -> anyhow::Result<()> {
    anyhow::bail!("spoold only runs on Windows for now (ADR-0008)")
}
