//! The daemon on Windows: the controller thread owns the pipeline and runs
//! every request; the main thread runs the tray icon and the hotkey, the
//! `ipc` thread the requests of `spool` and, later, the UI.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, anyhow};
use jiff::ZonedDateTime;
use spool_core::config::{self, Config};
use spool_core::paths;
use spool_ipc::{Request, Response, Server, Status};
use spool_pipeline::{AudioSource, Pipeline, PipelineError, RateControl, Target, VideoSettings};
use spool_platform::Notifier;
use tracing::{error, info, warn};

/// The `<game>` folder of every clip. ponytail: fixed until game detection
/// (GAM-*) names the game being played.
const GAME: &str = "Desktop";

/// What the controller thread is asked to do.
enum Command {
    /// Run a request; send the response if someone waits for it.
    Request(Request, Option<Sender<Response>>),
    Quit,
}

pub fn run() -> anyhow::Result<()> {
    let path = paths::config_file().context("cannot find the user's configuration folder")?;
    let config = Config::load(&path)?;
    info!("configuration: {}", path.display());
    let folder = match &config.storage.folder {
        Some(folder) => folder.clone(),
        None => paths::default_clips_dir().with_context(|| {
            format!(
                "cannot find the Videos folder: set storage.folder in {}",
                path.display()
            )
        })?,
    };
    // First: a second spoold stops here, before it captures anything.
    let server = Server::bind()?;
    autostart(config.startup.at_login);
    let pipeline = pipeline_config(&config);
    let buffer_secs = config.buffer.length_secs;
    let feedback = config.feedback.clone();

    let (commands, inbox) = mpsc::channel();
    let (started, start) = mpsc::sync_channel(1);
    let controller = thread::Builder::new()
        .name("controller".into())
        .spawn(move || {
            let notifier = Notifier::new(feedback.sound, feedback.notification);
            control(&pipeline, &folder, buffer_secs, &notifier, &inbox, &started);
        })?;
    start
        .recv()
        .map_err(|_| anyhow!("the controller thread stopped unexpectedly"))??;

    let ipc = commands.clone();
    thread::Builder::new()
        .name("ipc".into())
        .spawn(move || server.serve(move |request| ask(&ipc, request)))?;

    let hotkey = commands.clone();
    let result = spool_platform::run(&config.hotkeys.save_clip, move || {
        let _ = hotkey.send(Command::Request(Request::SaveClip, None));
    });
    let _ = commands.send(Command::Quit);
    controller
        .join()
        .map_err(|_| anyhow!("the controller thread panicked"))?;
    Ok(result?)
}

/// Matches the start at login to the configuration (UX-07), on this very
/// executable: an installed or moved spoold registers its own path.
fn autostart(on: bool) {
    // A debug build has a console window: never at login.
    if cfg!(debug_assertions) {
        return;
    }
    let result = std::env::current_exe()
        .map_err(anyhow::Error::from)
        .and_then(|exe| Ok(spool_platform::set_autostart(&exe, on)?));
    if let Err(e) = result {
        warn!("cannot change the start at login: {e}");
    }
}

/// Runs `request` on the controller thread and waits for its response.
fn ask(commands: &Sender<Command>, request: Request) -> Response {
    let (reply, response) = mpsc::channel();
    let _ = commands.send(Command::Request(request, Some(reply)));
    response.recv().unwrap_or_else(|_| Response::Error {
        message: "spoold is stopping".into(),
    })
}

fn pipeline_config(config: &Config) -> spool_pipeline::Config {
    let (video, audio) = (&config.video, &config.audio);
    let sources = [
        (audio.system, AudioSource::System),
        (audio.microphone, AudioSource::Microphone),
    ];
    spool_pipeline::Config {
        // ponytail: the whole screen until window capture (CAP-02) has a way
        // to pick the game's window.
        target: Target::PrimaryMonitor,
        adapter: video.adapter,
        video: VideoSettings {
            width: video.width,
            height: video.height,
            fps: video.fps,
            rate: match video.rate_control {
                config::RateControl::Cbr => RateControl::Cbr(i64::from(video.target_kbps()) * 1000),
                config::RateControl::Vbr => RateControl::Vbr(i64::from(video.target_kbps()) * 1000),
                config::RateControl::Cqp => RateControl::Cqp(video.target_qp()),
            },
        },
        min_update_interval: video
            .min_update_interval_ms
            .map(|ms| Duration::from_millis(ms.into())),
        audio: sources
            .into_iter()
            .filter_map(|(on, source)| on.then_some(source))
            .collect(),
        audio_bitrate: i64::from(audio.bitrate_kbps) * 1000,
        buffer: Duration::from_secs(config.buffer.length_secs.into()),
        max_buffer_bytes: (config.buffer.max_memory_mb as usize).saturating_mul(1 << 20),
    }
}

/// The `controller` thread: starts the pipeline, reports how it went, then
/// runs the requests one at a time until [`Command::Quit`].
fn control(
    config: &spool_pipeline::Config,
    folder: &Path,
    buffer_secs: u32,
    notifier: &Notifier,
    inbox: &Receiver<Command>,
    started: &SyncSender<Result<(), PipelineError>>,
) {
    let pipeline = match Pipeline::start(config) {
        Ok(pipeline) => pipeline,
        Err(e) => {
            let _ = started.send(Err(e));
            return;
        }
    };
    let _ = started.send(Ok(()));
    let since = Instant::now();
    info!("replay buffer on: {buffer_secs} s");
    for command in inbox {
        let Command::Request(request, reply) = command else {
            break;
        };
        let response = match request {
            Request::SaveClip => {
                match save(&pipeline, folder, Duration::from_secs(buffer_secs.into())) {
                    Ok((path, length)) => {
                        info!(
                            "clip saved: {} ({:.1} s)",
                            path.display(),
                            length.as_secs_f64()
                        );
                        notifier.clip_saved(&path, length);
                        Response::ClipSaved {
                            path,
                            duration_ms: u64::try_from(length.as_millis()).unwrap_or(u64::MAX),
                        }
                    }
                    Err(e) => {
                        let message = format!("cannot save the clip: {e}");
                        error!("{message}");
                        notifier.clip_failed(&e.to_string());
                        Response::Error { message }
                    }
                }
            }
            Request::GetStatus => Response::Status(Status {
                uptime_secs: since.elapsed().as_secs(),
                buffer_secs,
                skipped_frames: pipeline.skipped_frames(),
                clips_folder: folder.to_owned(),
            }),
            // Answered by the IPC server itself.
            Request::Hello { .. } => Response::Error {
                message: "unexpected hello".into(),
            },
        };
        if let Some(reply) = reply {
            let _ = reply.send(response);
        }
    }
    let skipped = pipeline.skipped_frames();
    if skipped > 0 {
        warn!("{skipped} video frames skipped: the encoder fell behind");
    }
    if let Err(e) = pipeline.stop() {
        warn!("the pipeline stopped on an error: {e}");
    }
}

fn save(
    pipeline: &Pipeline,
    folder: &Path,
    length: Duration,
) -> anyhow::Result<(PathBuf, Duration)> {
    let path = paths::clip_path(folder, GAME, &ZonedDateTime::now());
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| anyhow!("cannot create {}: {e}", dir.display()))?;
    }
    let length = pipeline.save(&path, length)?;
    Ok((path, length))
}
