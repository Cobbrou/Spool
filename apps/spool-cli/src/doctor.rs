//! `spool doctor` (UX-19): checks what Spool needs, one line each, to read
//! before a bug report or to paste into it. Repairs nothing.

use anyhow::bail;
use spool_core::config::Config;
use spool_core::paths;
use spool_ipc::{Client, Request, Response};
use spool_library::Library;
use spool_platform::OsKeychain;
use spool_storage::SyncQueue;

#[derive(Clone, Copy, PartialEq)]
enum Level {
    Ok,
    Warn,
    Fail,
}

impl Level {
    fn name(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Warn => "warn",
            Self::Fail => "FAIL",
        }
    }
}

struct Check {
    name: &'static str,
    level: Level,
    detail: String,
}

pub fn doctor(json: bool) -> anyhow::Result<()> {
    let mut checks = Vec::new();
    let mut add = |name, level, detail: String| {
        checks.push(Check {
            name,
            level,
            detail,
        })
    };

    let config = match paths::config_file() {
        None => {
            add(
                "config",
                Level::Fail,
                "cannot find the configuration folder".into(),
            );
            None
        }
        Some(path) => match Config::load(&path) {
            Ok(config) => {
                add("config", Level::Ok, path.display().to_string());
                Some(config)
            }
            Err(e) => {
                add("config", Level::Fail, e.to_string());
                None
            }
        },
    };

    match Client::connect() {
        Err(e) => add("daemon", Level::Fail, e.to_string()),
        Ok(mut client) => match client.request(&Request::GetStatus) {
            Ok(Response::Status(status)) if !status.stopped_threads.is_empty() => add(
                "daemon",
                Level::Fail,
                format!(
                    "spoold {}: stopped threads {}; restart Spool and see `spool logs`",
                    client.version,
                    status.stopped_threads.join(", ")
                ),
            ),
            Ok(Response::Status(status)) => add(
                "daemon",
                Level::Ok,
                format!(
                    "spoold {}, up {} s, {} s buffer",
                    client.version, status.uptime_secs, status.buffer_secs
                ),
            ),
            Ok(other) => add(
                "daemon",
                Level::Fail,
                format!("unexpected answer {other:?}"),
            ),
            Err(e) => add("daemon", Level::Fail, e.to_string()),
        },
    }

    let folder = config
        .as_ref()
        .and_then(|c| c.storage.folder.clone())
        .or_else(paths::default_clips_dir);
    match folder {
        None => add(
            "disk",
            Level::Fail,
            "cannot find the Videos folder: set storage.folder in config.toml".into(),
        ),
        Some(folder) if !folder.exists() => add(
            "disk",
            Level::Warn,
            format!("{} does not exist yet: spoold makes it", folder.display()),
        ),
        Some(folder) => {
            #[cfg(target_os = "windows")]
            match spool_platform::free_disk_space(&folder) {
                Ok(free) => {
                    let gb = free as f64 / f64::from(1u32 << 30);
                    // A recording needs 1 GB free to start (BUF-10).
                    let level = if free < 1 << 30 {
                        Level::Fail
                    } else if free < 10 << 30 {
                        Level::Warn
                    } else {
                        Level::Ok
                    };
                    add(
                        "disk",
                        level,
                        format!("{}: {gb:.1} GB free", folder.display()),
                    );
                }
                Err(e) => add("disk", Level::Warn, format!("{}: {e}", folder.display())),
            }
            #[cfg(not(target_os = "windows"))]
            add("disk", Level::Ok, folder.display().to_string());
        }
    }

    match paths::library_db() {
        None => add(
            "library",
            Level::Fail,
            "cannot find the local data folder".into(),
        ),
        Some(db) if !db.exists() => add(
            "library",
            Level::Warn,
            "no index yet: spoold builds it at start".into(),
        ),
        Some(db) => match Library::open(&db).and_then(|l| Ok((l.quick_check()?, l.count()?))) {
            Ok((None, count)) => add("library", Level::Ok, format!("{count} items indexed")),
            Ok((Some(report), _)) => add(
                "library",
                Level::Fail,
                format!("index corrupt ({report}): restart Spool, which rebuilds it"),
            ),
            Err(e) => add("library", Level::Fail, e.to_string()),
        },
    }

    match paths::sync_db() {
        None => add(
            "sync",
            Level::Fail,
            "cannot find the local data folder".into(),
        ),
        Some(db) if !db.exists() => add("sync", Level::Ok, "no uploads yet".into()),
        Some(db) => match SyncQueue::open(&db).and_then(|q| q.summary()) {
            Ok(s) if s.failed > 0 => add(
                "sync",
                Level::Warn,
                format!("{} failed uploads: see `spool sync status`", s.failed),
            ),
            Ok(s) => add(
                "sync",
                Level::Ok,
                format!("{} queued, {} synced", s.queued, s.synced),
            ),
            Err(e) => add("sync", Level::Fail, e.to_string()),
        },
    }

    // Reading an account that does not exist still goes through the store.
    match OsKeychain::default().get("doctor") {
        Ok(_) => add("keychain", Level::Ok, "reachable".into()),
        Err(e) => add("keychain", Level::Fail, e.to_string()),
    }

    #[cfg(target_os = "windows")]
    {
        let adapter = config.as_ref().map_or(0, |c| c.video.adapter);
        let report = spool_encode::probe::probe();
        match report.adapters.iter().find(|a| a.index == adapter) {
            None => add(
                "encoder",
                Level::Fail,
                format!("no GPU {adapter}: fix video.adapter (see `spool probe`)"),
            ),
            Some(a) => match &a.hardware_encoder {
                Some(encoder) => add("encoder", Level::Ok, format!("{}: {encoder}", a.name)),
                None => add(
                    "encoder",
                    Level::Warn,
                    format!(
                        "{}: no hardware encoder, x264 encodes on the CPU and costs FPS",
                        a.name
                    ),
                ),
            },
        }
    }

    if json {
        let checks: Vec<_> = checks
            .iter()
            .map(|c| {
                serde_json::json!({
                    "check": c.name,
                    "status": c.level.name().to_lowercase(),
                    "detail": c.detail,
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&checks)?);
    } else {
        for c in &checks {
            println!("{:<4}  {:<8}  {}", c.level.name(), c.name, c.detail);
        }
    }
    let failed = checks.iter().filter(|c| c.level == Level::Fail).count();
    if failed > 0 {
        bail!("{failed} of {} checks failed", checks.len());
    }
    Ok(())
}
