//! The daemon on Windows: the controller thread owns the pipeline and runs
//! every request; the main thread runs the tray icon and the hotkey, the
//! `ipc` thread the requests of `spool` and, later, the UI; the `updates`
//! thread checks for a newer Spool (UX-14), the `thumbnails` thread makes
//! the clips' thumbnails (LIB-03), the `games` thread follows the game
//! being played (GAME-01).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, anyhow};
use jiff::{Timestamp, ZonedDateTime};
use spool_core::config::{self, Config, LocalRetention};
use spool_core::paths;
use spool_games::{Detector, Rules};
use spool_gpu::adapters::adapters;
use spool_gpu::thumbnail::Thumbnailer;
use spool_ipc::{Request, Response, Server, Status};
use spool_library::{
    AudioTrack, Game, Kind, Library, SCHEMA, Sidecar, THUMBNAIL_WIDTH, Video, new_id,
};
use spool_pipeline::{
    AudioSource, CaptureBackend, Pipeline, PipelineError, RateControl, VideoSettings,
};
use spool_platform::{Action, Notifier};
use tracing::{Level, debug, error, info, warn};

/// The game of what is saved while no game is played.
const NO_GAME: &str = "Desktop";

/// What the controller thread is asked to do.
enum Command {
    /// Run a request; send the response if someone waits for it.
    Request(Request, Option<Sender<Response>>),
    /// The detected game started, changed or ended (BUF-08).
    GameChanged,
    Quit,
}

/// What the `updates` thread is asked to do.
enum UpdateCommand {
    /// Check now: answer `Some` (IPC), or show the outcome (tray menu).
    Check(Option<Sender<Response>>),
    /// "Check for updates automatically" was switched.
    Automatically(bool),
}

/// The first automatic check waits for the session to settle; then daily
/// (ADR-0011).
const FIRST_CHECK: Duration = Duration::from_secs(60);
const CHECK_EVERY: Duration = Duration::from_secs(24 * 3600);

/// How often the debug logs give the pipeline's frame counters.
const COUNTERS_EVERY: Duration = Duration::from_secs(10);
/// How often to check whether the running game has exited when
/// `buffer.only_while_gaming` is on (BUF-08).
const GAME_POLL: Duration = Duration::from_secs(2);

pub fn run(config: Config, path: PathBuf) -> anyhow::Result<()> {
    report(&config, &path);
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
    let rules = game_rules(&config);
    let buffer_secs = config.buffer.length_secs;
    let only_while_gaming = config.buffer.only_while_gaming;
    let feedback = config.feedback.clone();
    let retention = config.retention.local.clone();

    let (commands, inbox) = mpsc::channel();
    let (started, start) = mpsc::sync_channel(1);
    let game_wake = commands.clone();
    let controller = thread::Builder::new()
        .name("controller".into())
        .spawn(move || {
            let notifier = Notifier::new(feedback.sound, feedback.notification);
            control(
                pipeline,
                rules,
                &folder,
                buffer_secs,
                only_while_gaming,
                &retention,
                &notifier,
                &inbox,
                game_wake,
                &started,
            );
        })?;
    start
        .recv()
        .map_err(|_| anyhow!("the controller thread stopped unexpectedly"))??;

    let auto = config.updates.check_automatically;
    let (updates, update_inbox) = mpsc::channel();
    thread::Builder::new()
        .name("updates".into())
        .spawn(move || check_updates(&update_inbox, auto))?;

    let (ipc, ipc_updates) = (commands.clone(), updates.clone());
    thread::Builder::new().name("ipc".into()).spawn(move || {
        server.serve(move |request| match request {
            Request::CheckUpdate => {
                let (reply, response) = mpsc::channel();
                let _ = ipc_updates.send(UpdateCommand::Check(Some(reply)));
                response.recv().unwrap_or_else(|_| stopping())
            }
            request => ask(&ipc, request),
        })
    })?;

    let tray = commands.clone();
    let short_clips: Vec<(&str, u32)> = config
        .hotkeys
        .short_clips
        .iter()
        .map(|short| (short.keys.as_str(), short.secs))
        .collect();
    let result = spool_platform::run(
        &config.hotkeys.save_clip,
        &config.hotkeys.screenshot,
        &short_clips,
        auto,
        move |action| match action {
            Action::SaveClip(duration_secs) => {
                let request = Request::SaveClip { duration_secs };
                let _ = tray.send(Command::Request(request, None));
            }
            Action::Screenshot => {
                let _ = tray.send(Command::Request(Request::SaveScreenshot, None));
            }
            Action::CheckUpdate => {
                let _ = updates.send(UpdateCommand::Check(None));
            }
            Action::CheckAutomatically(on) => {
                if let Err(e) = Config::set_check_automatically(&path, on) {
                    warn!("{e}");
                }
                let _ = updates.send(UpdateCommand::Automatically(on));
            }
        },
    );
    let _ = commands.send(Command::Quit);
    controller
        .join()
        .map_err(|_| anyhow!("the controller thread panicked"))?;
    Ok(result?)
}

/// What a bug report needs first: the machine, its GPUs and displays, and
/// the configuration (no secrets in it, CLAUDE.md rule 4).
fn report(config: &Config, path: &Path) {
    info!("{}", spool_platform::system());
    match adapters() {
        Ok(adapters) => adapters.iter().for_each(|adapter| info!("{adapter}")),
        Err(e) => warn!("cannot list the GPUs: {e}"),
    }
    info!("configuration {}: {config:?}", path.display());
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
    response.recv().unwrap_or_else(|_| stopping())
}

fn stopping() -> Response {
    Response::Error {
        message: "spoold is stopping".into(),
    }
}

fn pipeline_config(config: &Config) -> spool_pipeline::Config {
    let (video, audio) = (&config.video, &config.audio);
    let sources = [
        (audio.system, AudioSource::System),
        (audio.microphone, AudioSource::Microphone),
    ];
    spool_pipeline::Config {
        window: config.capture.window.clone(),
        backend: match config.capture.backend {
            config::CaptureBackend::Auto => CaptureBackend::Auto,
            config::CaptureBackend::Wgc => CaptureBackend::Wgc,
            config::CaptureBackend::Dxgi => CaptureBackend::Dxgi,
        },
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
        pause: None,
    }
}

fn game_rules(config: &Config) -> Rules {
    Rules {
        custom: config
            .games
            .custom
            .iter()
            .map(|game| (game.exe.clone(), game.name.clone()))
            .collect(),
        exclude: config.games.exclude.clone(),
    }
}

/// The `controller` thread: starts the pipeline (or waits for a game when
/// `only_while_gaming` is on), reports how it went, then runs the requests
/// one at a time until [`Command::Quit`].
#[allow(clippy::too_many_arguments)]
fn control(
    mut config: spool_pipeline::Config,
    rules: Rules,
    folder: &Path,
    buffer_secs: u32,
    only_while_gaming: bool,
    retention: &LocalRetention,
    notifier: &Notifier,
    inbox: &Receiver<Command>,
    game_wake: Sender<Command>,
    started: &SyncSender<Result<(), PipelineError>>,
) {
    let games = Detector::start_notifying(rules, move || {
        let _ = game_wake.send(Command::GameChanged);
    })
    .inspect_err(|e| warn!("no game detection: {e}"))
    .ok();
    config.pause = games.as_ref().map(Detector::excluded);
    let config = &config;
    let only_while_gaming = only_while_gaming && games.is_some();
    let mut pipeline = if only_while_gaming {
        None
    } else {
        match Pipeline::start(config) {
            Ok(pipeline) => Some(pipeline),
            Err(e) => {
                let _ = started.send(Err(e));
                return;
            }
        }
    };
    let _ = started.send(Ok(()));
    let since = Instant::now();
    let mut failed_game = None;
    let mut last = [0; 3];
    if only_while_gaming {
        sync_pipeline(
            &mut pipeline,
            &mut failed_game,
            games.as_ref(),
            config,
            buffer_secs,
            &mut last,
        );
        if pipeline.is_none() {
            info!("replay buffer waiting for a game (buffer.only_while_gaming is on)");
        }
    } else {
        info!("replay buffer on: {buffer_secs} s");
    }
    let library = open_library(folder);
    retain(library.as_ref(), retention);
    // Rings the `thumbnails` thread; it stops once this is dropped.
    let (thumbnails, wake) = mpsc::sync_channel(1);
    let adapter = config.adapter;
    if library.is_some()
        && let Err(e) = thread::Builder::new()
            .name("thumbnails".into())
            .spawn(move || make_thumbnails(adapter, &wake))
    {
        warn!("no thumbnails: {e}");
    }
    let counters = tracing::enabled!(Level::DEBUG);
    let mut next_counters = Instant::now() + COUNTERS_EVERY;
    loop {
        let timeout = loop_timeout(
            counters,
            only_while_gaming,
            pipeline.is_some(),
            next_counters,
        );
        let command = match timeout {
            Some(wait) => inbox.recv_timeout(wait),
            None => inbox.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        let command = match command {
            Ok(command) => command,
            Err(RecvTimeoutError::Timeout) => {
                if only_while_gaming {
                    sync_pipeline(
                        &mut pipeline,
                        &mut failed_game,
                        games.as_ref(),
                        config,
                        buffer_secs,
                        &mut last,
                    );
                }
                if counters && Instant::now() >= next_counters {
                    next_counters = Instant::now() + COUNTERS_EVERY;
                    if let Some(p) = &pipeline {
                        last = log_counters(p, last);
                    }
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => break,
        };
        let request = match command {
            Command::GameChanged => {
                if only_while_gaming {
                    sync_pipeline(
                        &mut pipeline,
                        &mut failed_game,
                        games.as_ref(),
                        config,
                        buffer_secs,
                        &mut last,
                    );
                }
                continue;
            }
            Command::Quit => break,
            Command::Request(request, reply) => (request, reply),
        };
        let (request, reply) = request;
        let response = match request {
            Request::SaveClip { duration_secs } => {
                // BUF-03: past the buffer's length, the whole buffer.
                let secs = duration_secs.map_or(buffer_secs, |secs| secs.clamp(1, buffer_secs));
                let game = playing(games.as_ref(), config);
                let result = match &pipeline {
                    Some(pipeline) => {
                        save(pipeline, folder, &game, Duration::from_secs(secs.into()))
                    }
                    None => Err(anyhow!("no game is running")),
                };
                match result {
                    Ok((path, at, length)) => {
                        info!(
                            "clip saved: {} ({:.1} s)",
                            path.display(),
                            length.as_secs_f64()
                        );
                        record(library.as_ref(), &path, at, |id| {
                            clip_sidecar(id, config, at, length, game)
                        });
                        notifier.clip_saved(&path, length);
                        retain(library.as_ref(), retention);
                        // Full: a pass is already due, which sees this clip.
                        let _ = thumbnails.try_send(());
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
            Request::SaveScreenshot => {
                let game = playing(games.as_ref(), config);
                let result = match &pipeline {
                    Some(pipeline) => screenshot(pipeline, folder, &game),
                    None => Err(anyhow!("no game is running")),
                };
                match result {
                    Ok((path, at, size)) => {
                        info!(
                            "screenshot saved: {} ({}x{})",
                            path.display(),
                            size.0,
                            size.1
                        );
                        record(library.as_ref(), &path, at, |id| {
                            screenshot_sidecar(id, at, size, game)
                        });
                        notifier.screenshot_saved(&path);
                        retain(library.as_ref(), retention);
                        Response::ScreenshotSaved { path }
                    }
                    Err(e) => {
                        let message = format!("cannot take the screenshot: {e}");
                        error!("{message}");
                        notifier.screenshot_failed(&e.to_string());
                        Response::Error { message }
                    }
                }
            }
            Request::GetStatus => Response::Status(Status {
                uptime_secs: since.elapsed().as_secs(),
                buffer_secs,
                skipped_frames: pipeline.as_ref().map_or(0, Pipeline::skipped_frames),
                clips_folder: folder.to_owned(),
                game: games
                    .as_ref()
                    .and_then(Detector::current)
                    .map(|game| game.name),
            }),
            // Answered by the IPC server and the `updates` thread.
            Request::Hello { .. } | Request::CheckUpdate => Response::Error {
                message: "unexpected request".into(),
            },
        };
        if let Some(reply) = reply {
            let _ = reply.send(response);
        }
    }
    if let Some(pipeline) = pipeline {
        stop_pipeline(pipeline);
    }
}

fn stop_pipeline(pipeline: Pipeline) {
    let skipped = pipeline.skipped_frames();
    if skipped > 0 {
        warn!("{skipped} video frames skipped: the encoder fell behind");
    }
    let (duplicated, encoded) = (pipeline.duplicated_frames(), pipeline.encoded_frames());
    info!("{duplicated} of {encoded} video frames were repeated: no new captured frame in time");
    if let Err(e) = pipeline.stop() {
        warn!("the pipeline stopped on an error: {e}");
    }
}

fn loop_timeout(
    counters: bool,
    only_while_gaming: bool,
    running: bool,
    next_counters: Instant,
) -> Option<Duration> {
    if !running {
        return None;
    }
    let counters_wait = counters.then(|| next_counters.saturating_duration_since(Instant::now()));
    let game_wait = only_while_gaming.then_some(GAME_POLL);
    match (counters_wait, game_wait) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// Starts the pipeline when a game is detected and stops it when the game
/// exits (`buffer.only_while_gaming`, BUF-08).
fn sync_pipeline(
    pipeline: &mut Option<Pipeline>,
    failed_game: &mut Option<String>,
    games: Option<&Detector>,
    config: &spool_pipeline::Config,
    buffer_secs: u32,
    last: &mut [u64; 3],
) {
    let current = games.and_then(Detector::current);
    match (current, pipeline.is_some()) {
        (Some(game), false) => {
            if failed_game.as_deref() == Some(game.exe.as_str()) {
                return;
            }
            match Pipeline::start(config) {
                Ok(started) => {
                    info!("replay buffer on ({}): {buffer_secs} s", game.name);
                    *pipeline = Some(started);
                    *failed_game = None;
                    *last = [0; 3];
                }
                Err(e) => {
                    error!("cannot start the replay buffer for {}: {e}", game.name);
                    *failed_game = Some(game.exe);
                }
            }
        }
        (None, true) => {
            info!("replay buffer off: no game running");
            if let Some(running) = pipeline.take() {
                stop_pipeline(running);
            }
            *failed_game = None;
            *last = [0; 3];
        }
        (None, false) => *failed_game = None,
        (Some(_), true) => {}
    }
}

/// Logs the frame counters since `last` (what it returns) and the video
/// buffer: a capture that falls short of the frame rate shows as
/// duplicates, an encoder that falls behind as skips.
fn log_counters(pipeline: &Pipeline, last: [u64; 3]) -> [u64; 3] {
    let now = [
        pipeline.encoded_frames(),
        pipeline.duplicated_frames(),
        pipeline.skipped_frames(),
    ];
    let (length, bytes) = pipeline.video_buffer();
    debug!(
        "last {} s: {} video frames encoded, {} repeated, {} skipped; video buffer {:.1} s, {:.1} MB",
        COUNTERS_EVERY.as_secs(),
        now[0] - last[0],
        now[1] - last[1],
        now[2] - last[2],
        length.as_secs_f64(),
        bytes as f64 / f64::from(1 << 20),
    );
    now
}

fn save(
    pipeline: &Pipeline,
    folder: &Path,
    game: &Game,
    length: Duration,
) -> anyhow::Result<(PathBuf, Timestamp, Duration)> {
    let now = ZonedDateTime::now();
    let path = new_file(folder, game, &now, "mp4")?;
    let length = pipeline.save(&path, length)?;
    Ok((path, now.timestamp(), length))
}

/// Saves what the capture shows as a PNG (LIB-09); returns its size.
fn screenshot(
    pipeline: &Pipeline,
    folder: &Path,
    game: &Game,
) -> anyhow::Result<(PathBuf, Timestamp, (u32, u32))> {
    let now = ZonedDateTime::now();
    let path = new_file(folder, game, &now, "png")?;
    let size = pipeline.screenshot(&path)?;
    Ok((path, now.timestamp(), size))
}

/// The game being played (GAME-01), else [`NO_GAME`] with the configured
/// window's executable, if any.
fn playing(games: Option<&Detector>, config: &spool_pipeline::Config) -> Game {
    match games.and_then(Detector::current) {
        Some(game) => Game {
            name: game.name,
            exe: Some(game.exe),
            steam_app_id: game.steam_app_id,
        },
        None => Game {
            name: NO_GAME.into(),
            exe: config.window.clone(),
            steam_app_id: None,
        },
    }
}

/// A free path for a new clip or screenshot in its game's folder, created.
fn new_file(
    folder: &Path,
    game: &Game,
    at: &ZonedDateTime,
    extension: &str,
) -> anyhow::Result<PathBuf> {
    let path = paths::clip_path(folder, &game.name, at, extension);
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| anyhow!("cannot create {}: {e}", dir.display()))?;
    }
    Ok(path)
}

/// The clip index (LIB-01), rebuilt from the sidecars when empty: new, or
/// deleted to repair it. Without it clips are still saved, with their sidecar.
fn open_library(folder: &Path) -> Option<Library> {
    let Some(path) = paths::library_db() else {
        warn!("cannot find the local application data folder: clips are not indexed");
        return None;
    };
    let mut library = match Library::open(&path) {
        Ok(library) => library,
        Err(e) => {
            warn!("{e}: clips are not indexed");
            return None;
        }
    };
    if library.count().is_ok_and(|count| count == 0) {
        match library.rebuild(folder) {
            Ok(count) => info!("library index rebuilt: {count} clips"),
            Err(e) => warn!("cannot rebuild the library index: {e}"),
        }
    }
    Some(library)
}

/// Applies `[retention.local]` (LIB-07): at start, then after each clip.
fn retain(library: Option<&Library>, rules: &LocalRetention) {
    if let Some(library) = library
        && let Err(e) = library.apply_retention(rules, Timestamp::now())
    {
        warn!("retention: {e}");
    }
}

/// The `thumbnails` thread (LIB-03): makes the clips' missing thumbnails at
/// start, then each time `wake` rings, until the controller stops. Its own
/// index connection, its own decoder: the controller never waits for it.
// ponytail: normal priority; the decoding runs on the GPU. Lower it if a
// pass ever shows in the FPS measurements.
fn make_thumbnails(adapter: u32, wake: &Receiver<()>) {
    let (Some(db), Some(dir)) = (paths::library_db(), paths::thumbnails_dir()) else {
        warn!("cannot find the local application data folder: no thumbnails");
        return;
    };
    let library = match Library::open(&db) {
        Ok(library) => library,
        Err(e) => {
            warn!("{e}: no thumbnails");
            return;
        }
    };
    let thumbnailer = match Thumbnailer::new(adapter) {
        Ok(thumbnailer) => thumbnailer,
        Err(e) => {
            warn!("cannot decode clips: {e}; no thumbnails");
            return;
        }
    };
    loop {
        let made = library.update_thumbnails(&dir, |clip, path| {
            // The middle of the clip: past the run-up to what was clipped.
            let middle = Duration::from_millis(clip.sidecar.duration_ms / 2);
            thumbnailer
                .save(&clip.path, middle, THUMBNAIL_WIDTH, path)
                .map(drop)
        });
        match made {
            Ok(0) => {}
            Ok(made) => debug!("{made} thumbnails made"),
            Err(e) => warn!("thumbnails: {e}"),
        }
        if wake.recv().is_err() {
            break;
        }
    }
}

/// Writes the sidecar of a saved clip or screenshot (LIB-02), made by
/// `sidecar` from a new ID, and indexes it. The file is already safe: a
/// failure here is logged, not reported as a failed save.
fn record(
    library: Option<&Library>,
    file: &Path,
    at: Timestamp,
    sidecar: impl FnOnce(String) -> Sidecar,
) {
    let result = new_id(at).and_then(|id| {
        let sidecar = sidecar(id);
        sidecar.write(file)?;
        library.map_or(Ok(()), |library| library.add(file, &sidecar))
    });
    if let Err(e) = result {
        warn!("{}: {e}", file.display());
    }
}

fn clip_sidecar(
    id: String,
    config: &spool_pipeline::Config,
    at: Timestamp,
    length: Duration,
    game: Game,
) -> Sidecar {
    Sidecar {
        schema: SCHEMA,
        id,
        kind: Kind::Clip,
        created_at: at,
        game,
        duration_ms: u64::try_from(length.as_millis()).unwrap_or(u64::MAX),
        video: Video {
            codec: "h264".into(),
            width: config.video.width,
            height: config.video.height,
            fps: config.video.fps,
        },
        audio_tracks: config
            .audio
            .iter()
            .map(|source| AudioTrack {
                label: source.name().into(),
                codec: "aac".into(),
            })
            .collect(),
        tags: Vec::new(),
        favorite: false,
    }
}

/// A screenshot is one frame: no duration, no audio.
fn screenshot_sidecar(
    id: String,
    at: Timestamp,
    (width, height): (u32, u32),
    game: Game,
) -> Sidecar {
    Sidecar {
        schema: SCHEMA,
        id,
        kind: Kind::Screenshot,
        created_at: at,
        game,
        duration_ms: 0,
        video: Video {
            codec: "png".into(),
            width,
            height,
            fps: 0,
        },
        audio_tracks: Vec::new(),
        tags: Vec::new(),
        favorite: false,
    }
}

/// The `updates` thread (UX-14, ADR-0011): checks when asked and, if `auto`,
/// [`FIRST_CHECK`] after start then every [`CHECK_EVERY`]. An automatic
/// check fails quietly (logged) and notifies each new version once.
// ponytail: notifies even during a game, where Windows holds the toast in
// the notification center; wait for the game's end with game detection.
fn check_updates(inbox: &Receiver<UpdateCommand>, mut auto: bool) {
    let notifier = Notifier::new(false, false);
    let current = env!("CARGO_PKG_VERSION");
    let mut next = Instant::now() + FIRST_CHECK;
    let mut notified = None;
    loop {
        let command = if auto {
            inbox.recv_timeout(next.saturating_duration_since(Instant::now()))
        } else {
            inbox.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        match command {
            Ok(UpdateCommand::Automatically(on)) => {
                info!("automatic update check: {}", if on { "on" } else { "off" });
                auto = on;
                next = Instant::now() + FIRST_CHECK;
            }
            Ok(UpdateCommand::Check(reply)) => {
                let response = match spool_update::check(current) {
                    Ok(Some(update)) => Response::UpdateAvailable {
                        version: update.version.to_string(),
                        notes_url: update.notes_url,
                    },
                    Ok(None) => Response::UpToDate {
                        version: current.into(),
                    },
                    Err(e) => Response::Error {
                        message: format!("cannot check for updates: {e}"),
                    },
                };
                info!("update check: {response:?}");
                match (reply, &response) {
                    (Some(reply), _) => {
                        let _ = reply.send(response);
                    }
                    (None, Response::UpdateAvailable { version, notes_url }) => {
                        notifier.update_available(version, notes_url);
                    }
                    (None, Response::UpToDate { version }) => notifier.up_to_date(version),
                    (None, Response::Error { message }) => notifier.update_failed(message),
                    (None, _) => {}
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                next = Instant::now() + CHECK_EVERY;
                match spool_update::check(current) {
                    Ok(Some(update)) if notified.as_ref() != Some(&update.version) => {
                        info!("Spool {} is available", update.version);
                        notifier.update_available(&update.version.to_string(), &update.notes_url);
                        notified = Some(update.version);
                    }
                    Ok(_) => {}
                    Err(e) => warn!("automatic update check: {e}"),
                }
            }
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}
