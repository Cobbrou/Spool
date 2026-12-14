//! `spool`, the command line of the daemon (UX-10): sends one request to
//! `spoold` and prints its answer, or organizes a clip of the library
//! itself (LIB-06).

use std::path::Path;
use std::process::ExitCode;

use anyhow::{Context, bail};
use spool_ipc::{Client, Request, Response};
use spool_library::{Library, Sidecar, edit_sidecar};

const USAGE: &str = "\
Usage: spool <command>

Commands:
  clip      Save the replay buffer as a clip
  status    Show what spoold is doing
  logs      Open the folder of spoold's logs, to attach to a bug report
  favorite <clip>
            Mark a clip as a favorite
  unfavorite <clip>
            Remove a clip from the favorites
  tag <clip> <tag>...
            Add tags to a clip
  untag <clip> <tag>...
            Remove tags from a clip
  update check
            Ask GitHub whether a newer Spool is out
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
    let request = match args {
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
        ["favorite", clip] => return edit(clip, |s| s.favorite = true),
        ["unfavorite", clip] => return edit(clip, |s| s.favorite = false),
        ["tag", clip, tags @ ..] if !tags.is_empty() => {
            return edit(clip, |s| s.add_tags(tags.iter().copied()));
        }
        ["untag", clip, tags @ ..] if !tags.is_empty() => {
            return edit(clip, |s| s.remove_tags(tags.iter().copied()));
        }
        ["clip"] => Request::SaveClip,
        ["status"] => Request::GetStatus,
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
            println!("Clips: {}", status.clips_folder.display());
        }
        Response::UpdateAvailable { version, notes_url } => {
            println!("Spool {version} is available: {notes_url}");
        }
        Response::UpToDate { version } => println!("Spool {version} is up to date"),
        Response::Error { message } => bail!("{message}"),
        Response::Hello { .. } => bail!("spoold answered out of turn"),
    }
    Ok(())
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
