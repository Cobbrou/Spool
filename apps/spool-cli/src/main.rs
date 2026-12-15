//! `spool`, the command line of the daemon (UX-10): sends one request to
//! `spoold` and prints its answer, or organizes a clip of the library
//! itself (LIB-06, EDT-01, EDT-03, SHR-01, SHR-03), or checks the
//! installation (UX-19).

mod doctor;
mod storage;

use std::io::IsTerminal;
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use anyhow::{Context, bail};
use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use spool_ipc::{Client, Request, Response};
use spool_library::{
    Kind, Library, Query, Sidecar, Sort, edit_sidecar, existing_sidecar_path, export_clip,
    trim_clip,
};

const USAGE: &str = "\
Usage: spool <command> [--json]

--json prints `status`, `list`, `sync status` and `doctor` as JSON.
A secret left off the command line is read from a hidden prompt, or from
standard input when it is piped, and stays out of the shell's history.

Commands:
  clip [<seconds>] [--after <seconds>] [--ago <seconds>]
            Save the replay buffer as a clip, optionally continuing for
            --after seconds (0–60) or rewinding --ago seconds into the buffer
  screenshot
            Save what the capture shows as a PNG
  record start | stop
            Start or stop a manual recording (crash-safe fragmented MP4)
  status    Show what spoold is doing
  reload    Make spoold read config.toml again
  doctor    Check spoold, the configuration, the disk, the library, the
            sync queue, the keychain and the encoder
  logs      Open the folder of spoold's logs, to attach to a bug report
  crashes   Open the folder of local crash reports and minidumps
  list [<option>...]
            List the clips and screenshots of the library, newest first:
              --kind <kind>      clip or screenshot only
              --game <name>      of this game
              --tag <tag>        with this tag (repeat for several)
              --favorites        favorites only
              --since <date>     saved on or after this day (2026-12-31)
              --until <date>     saved on or before this day
              --min <seconds>    at least this long
              --max <seconds>    at most this long
              --search <text>    with this text in the game or a tag
              --sort <order>     newest, oldest, longest, shortest or game
              --limit <count>    at most this many
  favorite <clip>
            Mark a clip as a favorite
  unfavorite <clip>
            Remove a clip from the favorites
  tag <clip> <tag>...
            Add tags to a clip
  untag <clip> <tag>...
            Remove tags from a clip
  delete <clip> [--yes]
            Delete a clip or screenshot, its sidecar and thumbnail, after
            asking; --yes does not ask. Remote copies are kept
  library rebuild | prune
            Rebuild the library index from the sidecars, or forget the
            items whose file was deleted outside Spool
  copy <clip>
            Copy a clip to the clipboard as a file, to paste it into
            Discord, a chat or a folder
  trim <clip> <start> <end>
            Save the part of a clip between two times, in seconds (12.5),
            as a new clip next to it, without re-encoding: it starts on
            the keyframe at or before <start>, up to 1 s earlier
  export <clip> [<preset> | <MB>]
            Save a clip re-encoded on the GPU to fit a size, as a new clip
            next to it: discord (10 MB, the default), discord-nitro-basic
            (50 MB), discord-nitro (500 MB), or a size in MB (25)
  compress (<clip> | --all) [--codec hevc|av1] [--quality low|medium|high|ultra] [--after-hours <N>]
            Re-encode a clip (or all eligible library clips) in place to HEVC
            or AV1 on the GPU to save space; keeps the original if not smaller
  update check
            Ask GitHub whether a newer Spool is out
  sync status | retry [<clip-id>] | run | rebuild <backend-id>
            Inspect, retry, run or rebuild external storage sync
  storage list | test <id> | login <id> | logout <id> | set-s3 <id> <key> [<secret>] | set-webdav <id> [<password>] | set-client-secret <id> [<secret>]
            Manage external storage backends and OS keychain credentials;
            set-client-secret is for a backend's own Google client
  storage key status | generate [--force] | export | import [<key>] | delete [--yes]
            Manage the client-side `age` encryption key in the OS keychain
            (used by backends with `encrypt = true`)
  share <clip-id> [<backend-id>]
            Generate a shareable link for a synced clip
  discord webhook [<url>] | --remove
            Save the Discord webhook of a channel in the OS keychain, or
            forget it
  discord post <clip> [<message>...]
            Post a clip to that channel: the file up to 10 MB, else its
            share link when it is synced
  probe     Probe local GPUs and encoders and suggest capture settings
  help      Show this help
  version   Show the versions of spool and spoold";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("spool: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[&str]) -> anyhow::Result<()> {
    let json = args.contains(&"--json");
    let args: Vec<&str> = args.iter().copied().filter(|&a| a != "--json").collect();
    let request = match args.as_slice() {
        [] | ["help" | "--help" | "-h"] => {
            println!("{USAGE}");
            return Ok(());
        }
        ["version" | "--version" | "-V"] => {
            println!("spool {}", env!("CARGO_PKG_VERSION"));
            let daemon = Client::connect().map(|c| c.version);
            println!("spoold {}", daemon.unwrap_or_else(|e| format!("({e})")));
            return Ok(());
        }
        ["logs"] => return logs(),
        ["crashes"] => return crashes(),
        ["probe"] => return probe(),
        ["doctor"] => return doctor::doctor(json),
        ["delete", clip] => return delete(clip, false),
        ["delete", clip, "--yes"] | ["delete", "--yes", clip] => return delete(clip, true),
        ["library", "rebuild"] => return library_rebuild(),
        ["library", "prune"] => return library_prune(),
        ["sync", "status"] => return storage::sync_status(json),
        ["sync", "retry"] => return storage::sync_retry(None),
        ["sync", "retry", clip_id] => return storage::sync_retry(Some(clip_id)),
        ["sync", "run"] => return storage::sync_run(),
        ["sync", "rebuild", backend_id] => return storage::sync_rebuild(backend_id),
        ["storage", "list"] => return storage::storage_list(),
        ["storage", "test", backend_id] => return storage::storage_test(backend_id),
        ["storage", "login", backend_id] => return storage::storage_login(backend_id),
        ["storage", "logout", backend_id] => return storage::storage_logout(backend_id),
        ["storage", "set-s3", backend_id, key] => {
            return storage::storage_set_s3(backend_id, key, &secret("Secret access key")?);
        }
        ["storage", "set-s3", backend_id, key, secret] => {
            return storage::storage_set_s3(backend_id, key, secret);
        }
        ["storage", "set-client-secret", backend_id] => {
            return storage::storage_set_client_secret(backend_id, &secret("Client secret")?);
        }
        ["storage", "set-client-secret", backend_id, secret] => {
            return storage::storage_set_client_secret(backend_id, secret);
        }
        ["storage", "set-webdav", backend_id] => {
            return storage::storage_set_webdav(backend_id, &secret("Password")?);
        }
        ["storage", "set-webdav", backend_id, password] => {
            return storage::storage_set_webdav(backend_id, password);
        }
        ["storage", "key", "status"] => return storage::storage_key_status(),
        ["storage", "key", "generate"] => return storage::storage_key_generate(false),
        ["storage", "key", "generate", "--force"] => return storage::storage_key_generate(true),
        ["storage", "key", "export"] => return storage::storage_key_export(),
        ["storage", "key", "import"] => {
            let raw = if std::io::stdin().is_terminal() {
                secret("age secret key")?
            } else {
                use std::io::Read;
                let mut buf = String::new();
                std::io::stdin().take(16 * 1024).read_to_string(&mut buf)?;
                buf
            };
            return storage::storage_key_import(&raw);
        }
        ["storage", "key", "import", key] => return storage::storage_key_import(key),
        ["storage", "key", "delete"] => return storage::storage_key_delete(false),
        ["storage", "key", "delete", "--yes"] => return storage::storage_key_delete(true),
        ["share", clip_id] => return storage::share_clip(clip_id, None),
        ["share", clip_id, backend_id] => return storage::share_clip(clip_id, Some(backend_id)),
        ["discord", "webhook", "--remove"] => return storage::discord_forget(),
        ["discord", "webhook"] => return storage::discord_webhook(&secret("Webhook URL")?),
        ["discord", "webhook", url] => return storage::discord_webhook(url),
        ["discord", "post", clip, message @ ..] => {
            return storage::discord_post(clip, &message.join(" "));
        }
        ["copy", clip] => return copy(clip),
        ["list", options @ ..] => return list(options, json),
        ["favorite", clip] => return edit(clip, |s| s.favorite = true),
        ["unfavorite", clip] => return edit(clip, |s| s.favorite = false),
        ["tag", clip, tags @ ..] if !tags.is_empty() => {
            return edit(clip, |s| s.add_tags(tags.iter().copied()));
        }
        ["untag", clip, tags @ ..] if !tags.is_empty() => {
            return edit(clip, |s| s.remove_tags(tags.iter().copied()));
        }
        ["trim", clip, start, end] => return trim(clip, start, end),
        ["export", clip] => return export(clip, "discord"),
        ["export", clip, size] => return export(clip, size),
        ["compress", rest @ ..] => return compress_cmd(rest),
        ["clip", rest @ ..] => {
            let mut duration_secs: Option<u32> = None;
            let mut after_secs: Option<u32> = None;
            let mut ago_secs: Option<u32> = None;
            let mut idx = 0;
            while idx < rest.len() {
                match rest[idx] {
                    "--after" => {
                        let val = rest
                            .get(idx + 1)
                            .context("`--after` requires a number of seconds (0 to 60)")?;
                        after_secs =
                            Some(val.parse().ok().filter(|&s| s <= 60).context(
                                "`--after` takes a whole number of seconds from 0 to 60",
                            )?);
                        idx += 2;
                    }
                    "--ago" => {
                        let val = rest
                            .get(idx + 1)
                            .context("`--ago` requires a number of seconds to rewind")?;
                        ago_secs = Some(
                            val.parse()
                                .ok()
                                .context("`--ago` takes a whole number of seconds")?,
                        );
                        idx += 2;
                    }
                    secs if duration_secs.is_none() => {
                        duration_secs = Some(
                            secs.parse()
                                .ok()
                                .filter(|&s| s > 0)
                                .context("`clip` takes a whole number of seconds, from 1")?,
                        );
                        idx += 1;
                    }
                    other => bail!("unknown `clip` argument `{other}`\n\n{USAGE}"),
                }
            }
            Request::SaveClip {
                duration_secs,
                after_secs,
                ago_secs,
            }
        }
        ["screenshot"] => Request::SaveScreenshot,
        ["record", "start"] => Request::StartRecording,
        ["record", "stop"] => Request::StopRecording,
        ["status"] => Request::GetStatus,
        ["reload"] => Request::ReloadConfig,
        ["update", "check"] => Request::CheckUpdate,
        _ => bail!("unknown command `{}`\n\n{USAGE}", args.join(" ")),
    };
    match Client::connect()?.request(&request)? {
        Response::ClipSaved { path, duration_ms } => {
            println!(
                "Clip saved: {} ({:.1} s)",
                path.display(),
                duration_ms as f64 / 1000.0
            );
        }
        Response::ScreenshotSaved { path } => println!("Screenshot saved: {}", path.display()),
        Response::RecordingStarted { path } => println!("Recording started: {}", path.display()),
        Response::RecordingStopped { path, duration_ms } => {
            println!(
                "Recording saved: {} ({:.1} s)",
                path.display(),
                duration_ms as f64 / 1000.0
            );
        }
        Response::Status(status) if json => {
            println!("{}", serde_json::to_string_pretty(&status)?);
        }
        Response::Status(status) => {
            let up = status.uptime_secs;
            println!(
                "spoold is running (up {}h {:02}m {:02}s)",
                up / 3600,
                up / 60 % 60,
                up % 60
            );
            println!("Replay buffer: {} s", status.buffer_secs);
            println!("Skipped frames: {}", status.skipped_frames);
            println!("Repeated frames: {}", status.duplicated_frames);
            println!("Audio gaps: {}", status.audio_discontinuities);
            if status.recording_dropped_packets > 0 {
                println!(
                    "Recording dropped packets: {} (the disk could not keep up)",
                    status.recording_dropped_packets
                );
            }
            if !status.stopped_threads.is_empty() {
                println!(
                    "Stopped threads: {} (restart Spool; see the log)",
                    status.stopped_threads.join(", ")
                );
            }
            println!("Clips: {}", status.clips_folder.display());
            println!("Game: {}", status.game.as_deref().unwrap_or("none"));
            if status.recording {
                println!("Recording: on");
            }
        }
        Response::UpdateAvailable { version, notes_url } => {
            println!("Spool {version} is available: {notes_url}");
        }
        Response::UpToDate { version } => println!("Spool {version} is up to date"),
        Response::ConfigReloaded => println!("Configuration reloaded"),
        Response::Marked => println!("Moment marked"),
        Response::MicMuted { muted } => {
            println!("Microphone {}", if muted { "muted" } else { "unmuted" });
        }
        Response::Error { message } => bail!("{message}"),
        Response::Hello { .. } | Response::HotkeysPaused { .. } => {
            bail!("spoold answered out of turn")
        }
    }
    Ok(())
}

/// Lists the clips of the library, sorted and filtered (LIB-05), without
/// spoold. Never creates the index: spoold builds it whole.
fn list(options: &[&str], json: bool) -> anyhow::Result<()> {
    let mut query = Query::default();
    let mut options = options.iter().copied();
    while let Some(option) = options.next() {
        let mut value = || {
            options
                .next()
                .with_context(|| format!("`{option}` needs a value\n\n{USAGE}"))
        };
        match option {
            "--favorites" => query.favorites_only = true,
            "--game" => query.game = Some(value()?.to_owned()),
            "--tag" => query.tags.push(value()?.to_owned()),
            "--search" => query.search = Some(value()?.to_owned()),
            "--kind" => {
                query.kind = Some(match value()? {
                    "clip" => Kind::Clip,
                    "screenshot" => Kind::Screenshot,
                    other => bail!("unknown kind `{other}`: use clip or screenshot"),
                })
            }
            "--since" => query.since = Some(day_start(value()?, false)?),
            "--until" => query.until = Some(day_start(value()?, true)?),
            "--min" => query.min_duration_ms = Some(millis(value()?)?),
            "--max" => query.max_duration_ms = Some(millis(value()?)?),
            "--limit" => query.limit = Some(value()?.parse().context("`--limit` takes a count")?),
            "--sort" => {
                query.sort = match value()? {
                    "newest" => Sort::Newest,
                    "oldest" => Sort::Oldest,
                    "longest" => Sort::Longest,
                    "shortest" => Sort::Shortest,
                    "game" => Sort::Game,
                    other => bail!(
                        "unknown order `{other}`: use newest, oldest, longest, shortest or game"
                    ),
                }
            }
            _ => bail!("unknown option `{option}`\n\n{USAGE}"),
        }
    }
    let db = spool_core::paths::library_db().context("cannot find the user's local data folder")?;
    if !db.exists() {
        bail!("no library yet: start spoold, which builds it from your clips");
    }
    let clips = Library::open(&db)?.list(&query)?;
    if json {
        let clips: Vec<_> = clips
            .iter()
            .map(|c| serde_json::json!({ "path": c.path, "sidecar": c.sidecar }))
            .collect();
        println!("{}", serde_json::to_string_pretty(&clips)?);
        return Ok(());
    }
    let tz = TimeZone::system();
    for clip in &clips {
        let s = &clip.sidecar;
        println!(
            "{}  {:>8}  {} {}{}  {}",
            s.created_at
                .to_zoned_datetime(tz.clone())
                .strftime("%Y-%m-%d %H:%M"),
            match s.kind {
                Kind::Clip => format!("{:.1} s", s.duration_ms as f64 / 1000.0),
                Kind::Screenshot => "image".into(),
            },
            if s.favorite { '★' } else { ' ' },
            s.game.name,
            match s.tags.as_slice() {
                [] => String::new(),
                tags => format!(" [{}]", tags.join(", ")),
            },
            clip.path.display(),
        );
    }
    println!("{} found", clips.len());
    Ok(())
}

/// The start of the local day `date` (2026-12-31), or of the day after it
/// with `end`, for `--until` to include the whole day.
fn day_start(date: &str, end: bool) -> anyhow::Result<Timestamp> {
    let day: Date = date
        .parse()
        .with_context(|| format!("`{date}` is not a date: write it as 2026-12-31"))?;
    let day = if end { day.tomorrow()? } else { day };
    Ok(day.to_zoned_datetime(TimeZone::system())?.timestamp())
}

/// A number of seconds, in milliseconds.
fn millis(text: &str) -> anyhow::Result<u64> {
    text.parse()
        .map(|s: u64| s.saturating_mul(1000))
        .with_context(|| format!("`{text}` is not a number of seconds"))
}

/// Organizes a clip (LIB-06) without spoold: its sidecar, then the index.
/// An index spoold has not created yet is left alone, for spoold to build
/// it whole from the sidecars.
fn edit(clip: &str, change: impl FnOnce(&mut Sidecar)) -> anyhow::Result<()> {
    let clip = Path::new(clip);
    let db = spool_core::paths::library_db().context("cannot find the user's local data folder")?;
    let sidecar = if db.exists() {
        Library::open(&db)?.edit(clip, change)?
    } else {
        edit_sidecar(clip, change)?
    };
    println!("Favorite: {}", if sidecar.favorite { "yes" } else { "no" });
    match sidecar.tags.as_slice() {
        [] => println!("Tags: none"),
        tags => println!("Tags: {}", tags.join(", ")),
    }
    Ok(())
}

/// Deletes a clip or screenshot of the library (UX-19) like the app does:
/// its file, sidecar, thumbnail and index row. Only an item with a sidecar,
/// never any file, and only once the user confirms; its remote copies stay.
fn delete(clip: &str, yes: bool) -> anyhow::Result<()> {
    let clip = std::path::absolute(clip).with_context(|| format!("`{clip}` is not a path"))?;
    if existing_sidecar_path(&clip).is_none() {
        bail!(
            "{} is not in the Spool library: it has no sidecar",
            clip.display()
        );
    }
    if !yes {
        if !std::io::stdin().is_terminal() {
            bail!("add --yes to delete {} without being asked", clip.display());
        }
        eprint!("Delete {}? It cannot be undone. [y/N] ", clip.display());
        let mut answer = String::new();
        std::io::stdin().read_line(&mut answer)?;
        if !matches!(answer.trim(), "y" | "Y" | "yes") {
            println!("Nothing deleted");
            return Ok(());
        }
    }
    let db = spool_core::paths::library_db().context("cannot find the user's local data folder")?;
    Library::open(&db)?.delete(&clip, spool_core::paths::thumbnails_dir().as_deref())?;
    println!("Deleted: {}", clip.display());
    Ok(())
}

/// Replaces the index with what the sidecars say (LIB-01), as spoold does
/// when it finds the index empty.
fn library_rebuild() -> anyhow::Result<()> {
    let config = storage::load_config()?;
    let folder = config
        .storage
        .folder
        .or_else(spool_core::paths::default_clips_dir)
        .context("cannot find the Videos folder: set storage.folder in config.toml")?;
    let db = spool_core::paths::library_db().context("cannot find the user's local data folder")?;
    let count = Library::open(&db)?.rebuild(&folder)?;
    println!(
        "Library index rebuilt from {}: {count} items",
        folder.display()
    );
    Ok(())
}

/// Forgets the items whose file was deleted outside Spool.
fn library_prune() -> anyhow::Result<()> {
    let db = spool_core::paths::library_db().context("cannot find the user's local data folder")?;
    if !db.exists() {
        bail!("no library yet: start spoold, which builds it from your clips");
    }
    let pruned =
        Library::open(&db)?.prune_missing(spool_core::paths::thumbnails_dir().as_deref())?;
    println!("Forgot {pruned} items whose file is gone");
    Ok(())
}

/// A secret left off the command line, so that it stays out of the shell's
/// history (UX-19): typed at a prompt that does not echo it, or read from
/// standard input when it is piped.
fn secret(name: &str) -> anyhow::Result<String> {
    let value = if std::io::stdin().is_terminal() {
        eprint!("{name}: ");
        #[cfg(target_os = "windows")]
        let typed = spool_platform::read_hidden_line();
        #[cfg(not(target_os = "windows"))]
        let typed: std::io::Result<String> = Err(std::io::Error::other(
            "hidden prompts work on Windows only so far: pipe the secret",
        ));
        eprintln!();
        typed?
    } else {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line)?;
        line.trim_end_matches(['\r', '\n']).to_owned()
    };
    if value.trim().is_empty() {
        bail!("no {} given", name.to_lowercase());
    }
    Ok(value)
}

/// Saves a trim of a clip (EDT-01) without spoold, and indexes it unless
/// spoold has not created the index yet.
fn trim(clip: &str, start: &str, end: &str) -> anyhow::Result<()> {
    let seconds = |text: &str| {
        text.parse()
            .ok()
            .and_then(|s| Duration::try_from_secs_f64(s).ok())
            .with_context(|| format!("`{text}` is not a time in seconds"))
    };
    let (start, end) = (seconds(start)?, seconds(end)?);
    if start >= end {
        bail!("the end must come after the start");
    }
    let db = spool_core::paths::library_db().context("cannot find the user's local data folder")?;
    let library = if db.exists() {
        Some(Library::open(&db)?)
    } else {
        None
    };
    #[cfg(target_os = "windows")]
    let cut = |path: &Path| spool_mux::mp4::trim(Path::new(clip), path, start, end);
    #[cfg(not(target_os = "windows"))]
    let cut = |_: &Path| {
        Err::<(Duration, Duration), _>("trimming needs FFmpeg, built for Windows only so far")
    };
    let trimmed = trim_clip(library.as_ref(), Path::new(clip), cut)?;
    println!(
        "Trim saved: {} ({:.1} s)",
        trimmed.path.display(),
        trimmed.sidecar.duration_ms as f64 / 1000.0
    );
    Ok(())
}

/// Saves an export of a clip (EDT-03, EDT-04) without spoold, and indexes
/// it unless spoold has not created the index yet.
fn export(clip: &str, size: &str) -> anyhow::Result<()> {
    let (suffix, max_bytes) = match size.parse::<spool_export::Preset>() {
        Ok(preset) => (preset.name().replace('-', "_"), preset.max_bytes()),
        Err(e) => {
            let mb: f64 = size.parse().map_err(|_| e)?;
            if !(mb > 0.0 && mb.is_finite()) {
                bail!("`{size}` is not a size in MB");
            }
            (format!("{size}mb"), (mb * 1_000_000.0) as u64)
        }
    };
    let db = spool_core::paths::library_db().context("cannot find the user's local data folder")?;
    let library = if db.exists() {
        Some(Library::open(&db)?)
    } else {
        None
    };
    #[cfg(target_os = "windows")]
    let make = |path: &Path| {
        let adapter = storage::load_config().map_or(0, |c| c.video.adapter);
        spool_export::export(Path::new(clip), path, max_bytes, adapter)
    };
    #[cfg(not(target_os = "windows"))]
    let make = |_: &Path| {
        let _ = max_bytes;
        Err::<Duration, _>("exporting needs FFmpeg and Media Foundation: Windows only so far")
    };
    println!("Exporting {clip} to {:.1} MB…", max_bytes as f64 / 1e6);
    let exported = export_clip(library.as_ref(), Path::new(clip), &suffix, make)?;
    let bytes = std::fs::metadata(&exported.path).map_or(0, |m| m.len());
    println!(
        "Export saved: {} ({:.1} MB)",
        exported.path.display(),
        bytes as f64 / 1e6
    );
    Ok(())
}

/// Re-encodes one clip or all eligible library clips in place to HEVC or AV1
/// on the GPU (LIB-10).
fn compress_cmd(args: &[&str]) -> anyhow::Result<()> {
    use spool_core::config::{CompressionCodec, CompressionQuality};

    let cfg = storage::load_config().unwrap_or_default();
    let mut target: Option<&str> = None;
    let mut all = false;
    let mut codec = cfg.compression.codec;
    let mut quality = cfg.compression.quality;
    let mut after_hours = cfg.compression.after_hours;

    let mut idx = 0;
    while idx < args.len() {
        match args[idx] {
            "--all" => {
                all = true;
                idx += 1;
            }
            "--codec" => {
                let val = args
                    .get(idx + 1)
                    .context("`--codec` requires `hevc` or `av1`")?;
                codec = match val.to_ascii_lowercase().as_str() {
                    "hevc" | "h265" => CompressionCodec::Hevc,
                    "av1" => CompressionCodec::Av1,
                    _ => bail!("unknown codec `{val}`: use `hevc` or `av1`"),
                };
                idx += 2;
            }
            "--quality" => {
                let val = args
                    .get(idx + 1)
                    .context("`--quality` requires `low`, `medium`, `high` or `ultra`")?;
                quality = match val.to_ascii_lowercase().as_str() {
                    "low" => CompressionQuality::Low,
                    "medium" => CompressionQuality::Medium,
                    "high" => CompressionQuality::High,
                    "ultra" => CompressionQuality::Ultra,
                    _ => bail!("unknown quality `{val}`: use `low`, `medium`, `high` or `ultra`"),
                };
                idx += 2;
            }
            "--after-hours" => {
                let val = args
                    .get(idx + 1)
                    .context("`--after-hours` requires a non-negative number of hours")?;
                after_hours = val
                    .parse()
                    .map_err(|_| anyhow::anyhow!("`{val}` is not a valid number of hours"))?;
                idx += 2;
            }
            other if other.starts_with('-') => bail!("unknown option `{other}`"),
            other => {
                if target.replace(other).is_some() {
                    bail!("unexpected argument `{other}`");
                }
                idx += 1;
            }
        }
    }

    if all == target.is_some() {
        bail!(
            "usage: spool compress (<clip> | --all) [--codec hevc|av1] [--quality low|medium|high|ultra] [--after-hours <N>]"
        );
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (codec, quality, after_hours, all, target);
        bail!("compressing clips needs FFmpeg and Media Foundation: Windows only so far");
    }

    #[cfg(target_os = "windows")]
    {
        use spool_export::{CompressOptions, CompressOutcome};

        let db =
            spool_core::paths::library_db().context("cannot find the user's local data folder")?;
        let library = if db.exists() {
            Some(Library::open(&db)?)
        } else {
            None
        };
        let options = CompressOptions {
            codec,
            quality,
            adapter: cfg.video.adapter,
        };

        if all {
            let library = library.context("no library index yet: start spoold first")?;
            let mut rules = cfg.compression.clone();
            rules.codec = codec;
            rules.quality = quality;
            rules.after_hours = after_hours;
            let candidates = library.compression_candidates(&rules, jiff::Timestamp::now())?;
            if candidates.is_empty() {
                println!("No eligible clips to compress.");
                return Ok(());
            }
            println!(
                "Compressing {} clip(s) to {} ({})…",
                candidates.len(),
                codec.as_str(),
                quality.as_str()
            );
            let mut compressed = 0usize;
            let mut total_saved: u64 = 0;
            for clip in &candidates {
                match spool_export::compress(&clip.path, options)? {
                    CompressOutcome::Compressed {
                        old_bytes,
                        new_bytes,
                        codec: actual,
                        hdr,
                    } => {
                        let _ = library.record_compressed(clip, actual.as_str(), hdr);
                        let saved = old_bytes.saturating_sub(new_bytes);
                        let pct = if old_bytes > 0 {
                            (saved as f64 / old_bytes as f64) * 100.0
                        } else {
                            0.0
                        };
                        total_saved = total_saved.saturating_add(saved);
                        compressed += 1;
                        println!(
                            "  {} ({:.1} MB -> {:.1} MB, -{pct:.0}%)",
                            clip.path.display(),
                            old_bytes as f64 / 1e6,
                            new_bytes as f64 / 1e6
                        );
                    }
                    CompressOutcome::NotSmaller { .. } => {
                        println!("  {} (kept original: not smaller)", clip.path.display());
                    }
                }
            }
            println!(
                "Done: compressed {compressed}/{} clip(s), saved {:.1} MB.",
                candidates.len(),
                total_saved as f64 / 1e6
            );
            return Ok(());
        }

        let Some(spec) = target else {
            bail!("missing clip path or ID");
        };
        let path = if Path::new(spec).exists() {
            std::path::PathBuf::from(spec)
        } else if let Some(lib) = library.as_ref() {
            let clips = lib.list(&Query::default())?;
            clips
                .into_iter()
                .find(|c| c.sidecar.id == spec)
                .map(|c| c.path)
                .ok_or_else(|| anyhow::anyhow!("clip `{spec}` not found"))?
        } else {
            bail!("clip `{spec}` not found");
        };

        println!(
            "Compressing {} to {} ({})…",
            path.display(),
            codec.as_str(),
            quality.as_str()
        );
        match spool_export::compress(&path, options)? {
            CompressOutcome::Compressed {
                old_bytes,
                new_bytes,
                codec: actual,
                hdr,
            } => {
                if existing_sidecar_path(&path).is_some() {
                    let sidecar = edit_sidecar(&path, |s| {
                        s.video.codec = actual.as_str().to_owned();
                        s.video.hdr = hdr;
                        s.sha256 = None;
                    })?;
                    if let Some(lib) = library.as_ref() {
                        lib.add(&path, &sidecar)?;
                    }
                }
                let saved = old_bytes.saturating_sub(new_bytes);
                let pct = if old_bytes > 0 {
                    (saved as f64 / old_bytes as f64) * 100.0
                } else {
                    0.0
                };
                println!(
                    "Compressed {} to {}: {:.1} MB -> {:.1} MB (-{pct:.0}%)",
                    path.display(),
                    actual.as_str(),
                    old_bytes as f64 / 1e6,
                    new_bytes as f64 / 1e6
                );
            }
            CompressOutcome::NotSmaller {
                old_bytes,
                new_bytes,
            } => {
                println!(
                    "Kept original {}: re-encoded output ({:.1} MB) was not smaller than original ({:.1} MB)",
                    path.display(),
                    new_bytes as f64 / 1e6,
                    old_bytes as f64 / 1e6
                );
            }
        }
        Ok(())
    }
}

/// Shows where the logs are and opens their folder: they work even when
/// spoold does not start.
fn logs() -> anyhow::Result<()> {
    let dir = spool_core::paths::logs_dir().context("cannot find the user's local data folder")?;
    if !dir.exists() {
        bail!("no logs yet in {}: start spoold first", dir.display());
    }
    println!("{}", dir.display());
    #[cfg(target_os = "windows")]
    spool_platform::open_folder(&dir).with_context(|| format!("cannot open {}", dir.display()))?;
    Ok(())
}

/// Shows where local crash reports and minidumps are kept and opens their
/// folder (PRV-05): nothing is ever sent automatically.
fn crashes() -> anyhow::Result<()> {
    let dir =
        spool_core::paths::crashes_dir().context("cannot find the user's local data folder")?;
    std::fs::create_dir_all(&dir)?;
    println!("{}", dir.display());
    #[cfg(target_os = "windows")]
    spool_platform::open_folder(&dir).with_context(|| format!("cannot open {}", dir.display()))?;
    Ok(())
}

/// Copies a clip to the clipboard as a file (SHR-01).
fn copy(clip: &str) -> anyhow::Result<()> {
    let clip = Path::new(clip);
    if !clip.is_file() {
        bail!("{} is not a file", clip.display());
    }
    #[cfg(target_os = "windows")]
    spool_platform::copy_file(clip)?;
    #[cfg(not(target_os = "windows"))]
    bail!("copying to the clipboard works on Windows only so far");
    #[cfg(target_os = "windows")]
    {
        println!("Copied: {}", clip.display());
        Ok(())
    }
}

/// Probes local GPUs and available encoders and prints recommended capture
/// settings (ENC-09).
fn probe() -> anyhow::Result<()> {
    #[cfg(not(target_os = "windows"))]
    bail!("hardware encoder probing works on Windows only so far");
    #[cfg(target_os = "windows")]
    {
        let report = spool_encode::probe::probe();
        for adapter in &report.adapters {
            let enc = adapter.hardware_encoder.as_deref().unwrap_or("none");
            let codecs = if adapter.supported_codecs.is_empty() {
                String::new()
            } else {
                let list: Vec<&str> = adapter
                    .supported_codecs
                    .iter()
                    .map(|c| c.as_str())
                    .collect();
                format!(", codecs: {}", list.join("/"))
            };
            println!(
                "GPU {}: {} ({} MB, encoder: {}{})",
                adapter.index, adapter.name, adapter.dedicated_mb, enc, codecs
            );
            for d in &adapter.displays {
                let tags = match (d.main, d.hdr) {
                    (true, true) => " (main, HDR)",
                    (true, false) => " (main)",
                    (false, true) => " (HDR)",
                    (false, false) => "",
                };
                let hz = d
                    .refresh_hz
                    .map(|h| format!(" @ {h} Hz"))
                    .unwrap_or_default();
                println!("  {} {}x{}{}{}", d.name, d.width, d.height, hz, tags);
            }
        }
        let rec = &report.recommended;
        println!(
            "Recommended: GPU {} ({}), {}x{} @ {} fps, quality {:?}, {:?}",
            rec.adapter, rec.encoder, rec.width, rec.height, rec.fps, rec.quality, rec.rate_control
        );
        Ok(())
    }
}
