//! The daemon on Windows: the controller thread owns the pipeline and runs
//! every request; the main thread runs the tray icon and the hotkey, the
//! `ipc` thread the requests of `spool` and, later, the UI; the `updates`
//! thread checks for a newer Spool (UX-14), the `thumbnails` thread makes
//! the clips' thumbnails (LIB-03), the `games` thread follows the game
//! being played (GAME-01).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Arc, LazyLock, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, anyhow};
use jiff::{Timestamp, ZonedDateTime};
use spool_core::config::{self, Config, LocalRetention};
use spool_core::paths;
use spool_games::{Detector, Rules};
use spool_gpu::adapters::adapters;
use spool_gpu::thumbnail::Thumbnailer;
use spool_ipc::http::LocalApiServer;
use spool_ipc::{Request, Response, Server, Status};
use spool_library::{
    AudioTrack, Game, Kind, Library, SCHEMA, Sidecar, THUMBNAIL_WIDTH, Video, new_id,
};
use spool_pipeline::{
    AudioInput, AudioProcessLoopback, AudioProcessLoopbackMode, AudioSource, CaptureBackend,
    ColorPipeline, DiskBufferOptions, Pipeline, PipelineError, RateControl, VideoSettings,
};
use spool_platform::{
    Action, AutoPausePolicy, AutoPauseReason, CaptureMode, DiscordPresence, HotkeyBindings,
    Notifier, PresenceConfig, PresenceState, evaluate_auto_pause, idle_duration,
    is_process_minimized, is_workstation_locked,
};
use tracing::{Level, debug, error, info, warn};

use crate::compression::CompressionWorker;
use crate::sync::SyncWorker;

/// The game of what is saved while no game is played.
const NO_GAME: &str = "Desktop";

/// What the controller thread is asked to do.
enum Command {
    /// Run a request; send the response if someone waits for it.
    Request(Request, Option<Sender<Response>>),
    /// Hotkey or tray menu toggled manual recording (BUF-05).
    ToggleRecording,
    /// The hotkey muted or unmuted the microphone (AUD-05).
    ToggleMicMute,
    /// The hotkey marked this moment (BUF-07).
    Mark,
    /// The detected game started, changed or ended (BUF-08).
    GameChanged,
    /// Apply a reloaded `config.toml` without restarting the daemon.
    Reload {
        config: Box<Config>,
        folder: PathBuf,
        reply: Sender<Response>,
    },
    Quit,
}

/// An in-progress manual recording (BUF-05).
struct ActiveRecording {
    path: PathBuf,
    at: Timestamp,
    game: Game,
}

/// What the `updates` thread is asked to do.
enum UpdateCommand {
    /// Check now: answer `Some` (IPC), or show the outcome (tray menu).
    Check(Option<Sender<Response>>),
    /// "Check for updates automatically" was switched.
    Automatically(bool),
    /// Both update settings were reloaded from `config.toml`.
    Configure {
        automatically: bool,
        channel: spool_update::Channel,
    },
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
    let folder = resolve_clips_folder(&config, &path)?;
    // First: a second spoold stops here, before it captures anything.
    let server = Server::bind()?;
    autostart(config.startup.at_login);
    let controller_config = config.clone();
    let (commands, inbox) = mpsc::channel();
    let (started, start) = mpsc::sync_channel(1);
    let game_wake = commands.clone();
    let controller = thread::Builder::new()
        .name("controller".into())
        .spawn(move || {
            control(controller_config, folder, &inbox, game_wake, &started);
        })?;
    start
        .recv()
        .map_err(|_| anyhow!("the controller thread stopped unexpectedly"))??;

    let auto = config.updates.check_automatically;
    let channel = to_update_channel(config.updates.channel);
    let (updates, update_inbox) = mpsc::channel();
    thread::Builder::new()
        .name("updates".into())
        .spawn(move || check_updates(&update_inbox, auto, channel))?;

    let (platform_handle, platform_inbox) = spool_platform::channel();
    let api_slot: ApiSlot = Arc::new(Mutex::new(ApiManager::default()));
    let (ipc, ipc_updates, ipc_path, ipc_api) = (
        commands.clone(),
        updates.clone(),
        path.clone(),
        Arc::clone(&api_slot),
    );
    let dispatch: ApiDispatch = Arc::new(move |request| match request {
        Request::CheckUpdate => {
            let (reply, response) = mpsc::channel();
            let _ = ipc_updates.send(UpdateCommand::Check(Some(reply)));
            response.recv().unwrap_or_else(|_| stopping())
        }
        Request::ReloadConfig => {
            reload_config(&ipc_path, &platform_handle, &ipc_updates, &ipc, &ipc_api)
        }
        Request::PauseHotkeys { paused } => match platform_handle.pause_hotkeys(paused) {
            Ok(()) => Response::HotkeysPaused { paused },
            Err(e) => Response::Error {
                message: e.to_string(),
            },
        },
        request => ask(&ipc, request),
    });
    api_slot.lock().unwrap_or_else(|e| e.into_inner()).dispatch = Some(Arc::clone(&dispatch));
    sync_local_api(&api_slot, &config.api);
    let ipc_dispatch = Arc::clone(&dispatch);
    thread::Builder::new()
        .name("ipc".into())
        .spawn(move || server.serve(move |request| ipc_dispatch(request)))?;

    let tray = commands.clone();
    let bindings = hotkey_bindings(&config);
    let result = spool_platform::run(
        &bindings,
        auto,
        platform_inbox,
        move |action| match action {
            Action::SaveClip(duration_secs) => {
                let request = Request::SaveClip {
                    duration_secs,
                    after_secs: None,
                    ago_secs: None,
                };
                let _ = tray.send(Command::Request(request, None));
            }
            Action::Screenshot => {
                let _ = tray.send(Command::Request(Request::SaveScreenshot, None));
            }
            Action::ToggleRecording => {
                let _ = tray.send(Command::ToggleRecording);
            }
            Action::ToggleMicMute => {
                let _ = tray.send(Command::ToggleMicMute);
            }
            Action::Mark => {
                let _ = tray.send(Command::Mark);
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
    // Stop the local HTTP API before exiting so the port is freed immediately.
    if let Ok(mut guard) = api_slot.lock() {
        guard.active = None;
        guard.dispatch = None;
    }
    spool_platform::close_process_windows("spool-app.exe");
    controller
        .join()
        .map_err(|_| anyhow!("the controller thread panicked"))?;
    Ok(result?)
}

fn resolve_clips_folder(config: &Config, path: &Path) -> anyhow::Result<PathBuf> {
    match &config.storage.folder {
        Some(folder) => Ok(folder.clone()),
        None => paths::default_clips_dir().with_context(|| {
            format!(
                "cannot find the Videos folder: set storage.folder in {}",
                path.display()
            )
        }),
    }
}

fn hotkey_bindings(config: &Config) -> HotkeyBindings {
    HotkeyBindings {
        save_clip: config.hotkeys.save_clip.clone(),
        screenshot: config.hotkeys.screenshot.clone(),
        record: config.hotkeys.record.clone(),
        mic_mute: config.hotkeys.mic_mute.clone(),
        mark: config.hotkeys.mark.clone(),
        short_clips: config
            .hotkeys
            .short_clips
            .iter()
            .map(|short| (short.keys.clone(), short.secs))
            .collect(),
        gamepad_save_clip: config.hotkeys.gamepad_save_clip.clone(),
        gamepad_screenshot: config.hotkeys.gamepad_screenshot.clone(),
        gamepad_record: config.hotkeys.gamepad_record.clone(),
        gamepad_mic_mute: config.hotkeys.gamepad_mic_mute.clone(),
        gamepad_mark: config.hotkeys.gamepad_mark.clone(),
    }
}

/// Keychain entry name for the optional local API Bearer token (UX-11, PRV-03).
const LOCAL_API_TOKEN_KEY: &str = "local-api-token";

type ApiDispatch = Arc<dyn Fn(Request) -> Response + Send + Sync>;

#[derive(Default)]
struct ApiManager {
    dispatch: Option<ApiDispatch>,
    active: Option<(config::Api, LocalApiServer)>,
}

type ApiSlot = Arc<Mutex<ApiManager>>;

fn sync_local_api(slot: &ApiSlot, api: &config::Api) {
    let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((current, _)) = guard.active.as_ref()
        && current == api
    {
        return;
    }
    // Drop any previous server first so the port is released before rebinding.
    guard.active = None;
    if !api.enabled {
        return;
    }
    let Some(dispatch) = guard.dispatch.as_ref().map(Arc::clone) else {
        return;
    };
    let token = if api.require_token {
        match spool_platform::OsKeychain::new(spool_platform::KEYCHAIN_SERVICE)
            .get(LOCAL_API_TOKEN_KEY)
        {
            Ok(Some(t)) if !t.trim().is_empty() => Some(t),
            Ok(_) => {
                warn!(
                    "local API requires a bearer token (api.require_token = true), \
                     but no `{LOCAL_API_TOKEN_KEY}` secret is stored in the OS keychain: \
                     not starting the local API"
                );
                return;
            }
            Err(e) => {
                warn!("cannot read local API token from OS keychain: {e}");
                return;
            }
        }
    } else {
        None
    };
    match LocalApiServer::start(api.port, token, move |req| dispatch(req)) {
        Ok(server) => guard.active = Some((api.clone(), server)),
        Err(e) => warn!("{e}"),
    }
}

fn reload_config(
    path: &Path,
    platform: &spool_platform::PlatformHandle,
    updates: &Sender<UpdateCommand>,
    commands: &Sender<Command>,
    api_slot: &ApiSlot,
) -> Response {
    let config = match Config::load(path) {
        Ok(config) => config,
        Err(e) => {
            return Response::Error {
                message: e.to_string(),
            };
        }
    };
    let folder = match resolve_clips_folder(&config, path) {
        Ok(folder) => folder,
        Err(e) => {
            return Response::Error {
                message: e.to_string(),
            };
        }
    };
    if let Err(e) = platform.reload(hotkey_bindings(&config), config.updates.check_automatically) {
        return Response::Error {
            message: e.to_string(),
        };
    }
    autostart(config.startup.at_login);
    let _ = updates.send(UpdateCommand::Configure {
        automatically: config.updates.check_automatically,
        channel: to_update_channel(config.updates.channel),
    });
    let api_cfg = config.api.clone();
    let (reply, response) = mpsc::channel();
    let _ = commands.send(Command::Reload {
        config: Box::new(config),
        folder,
        reply,
    });
    let res = response.recv().unwrap_or_else(|_| stopping());
    if matches!(res, Response::ConfigReloaded) {
        sync_local_api(api_slot, &api_cfg);
    }
    res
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

/// Whether the mute hotkey muted the microphone (AUD-05): shared by every
/// pipeline the daemon starts, so a restart for a new game keeps it.
static MIC_MUTED: LazyLock<Arc<AtomicBool>> = LazyLock::new(Arc::default);

/// Whether automatic pause (BUF-09: lock screen, minimized game, inactivity)
/// is currently holding the pipeline paused.
static AUTO_PAUSED: LazyLock<Arc<AtomicBool>> = LazyLock::new(Arc::default);

const BYTES_PER_MIB: u64 = 1 << 20;
const MAX_AFTER_SECS: u32 = 60;

fn pipeline_config(
    config: &Config,
    pause: Option<Arc<AtomicBool>>,
    active_game_exe: Option<&str>,
) -> spool_pipeline::Config {
    let (video, audio) = (&config.video, &config.audio);
    let mut audio_inputs = Vec::new();
    if audio.system {
        let (process_loopback, label) = match audio.system_mode {
            config::SystemAudioMode::All => (None, None),
            config::SystemAudioMode::GameOnly => {
                let target = active_game_exe
                    .or(config.capture.window.as_deref())
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                match target {
                    Some(exe) => (
                        Some(AudioProcessLoopback {
                            exe: exe.to_owned(),
                            mode: AudioProcessLoopbackMode::Include,
                        }),
                        Some("game audio".to_owned()),
                    ),
                    None => (None, None),
                }
            }
            config::SystemAudioMode::ExcludeApp => {
                let target = audio
                    .exclude_app
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                match target {
                    Some(exe) => (
                        Some(AudioProcessLoopback {
                            exe: exe.to_owned(),
                            mode: AudioProcessLoopbackMode::Exclude,
                        }),
                        None,
                    ),
                    None => (None, None),
                }
            }
        };
        audio_inputs.push(AudioInput {
            endpoint: AudioSource::System,
            device_id: audio.system_device.clone(),
            process_loopback,
            label,
            volume: audio.system_volume,
        });
    }
    if let Some(voice_exe) = audio
        .voice_app
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        audio_inputs.push(AudioInput {
            endpoint: AudioSource::Voice,
            device_id: None,
            process_loopback: Some(AudioProcessLoopback {
                exe: voice_exe.to_owned(),
                mode: AudioProcessLoopbackMode::Include,
            }),
            label: Some("voice chat".to_owned()),
            volume: audio.voice_volume,
        });
    }
    if audio.microphone {
        audio_inputs.push(AudioInput {
            endpoint: AudioSource::Microphone,
            device_id: audio.microphone_device.clone(),
            process_loopback: None,
            label: None,
            volume: audio.microphone_volume,
        });
    }
    spool_pipeline::Config {
        window: config.capture.window.clone(),
        monitor: config.capture.monitor.clone(),
        backend: match config.capture.backend {
            config::CaptureBackend::Auto => CaptureBackend::Auto,
            config::CaptureBackend::Wgc => CaptureBackend::Wgc,
            config::CaptureBackend::Dxgi => CaptureBackend::Dxgi,
        },
        cursor: config.capture.cursor,
        adapter: video.adapter,
        video: VideoSettings {
            width: video.width,
            height: video.height,
            fps: video.fps,
            codec: video.codec,
            rate: match video.rate_control {
                config::RateControl::Cbr => RateControl::Cbr(i64::from(video.target_kbps()) * 1000),
                config::RateControl::Vbr => RateControl::Vbr(i64::from(video.target_kbps()) * 1000),
                config::RateControl::Cqp => RateControl::Cqp(video.target_qp()),
            },
            color: if video.hdr {
                ColorPipeline::Hdr
            } else {
                ColorPipeline::Sdr
            },
        },
        min_update_interval: video
            .min_update_interval_ms
            .map(|ms| Duration::from_millis(ms.into())),
        audio: audio_inputs,
        audio_bitrate: i64::from(audio.bitrate_kbps) * 1000,
        // Reserve room for `after_secs` so a "before + after" clip (BUF-04)
        // never evicts the "before" window while waiting for the "after" tail.
        buffer: Duration::from_secs(
            u64::from(config.buffer.length_secs) + u64::from(config.buffer.after_secs),
        ),
        max_buffer_bytes: (config.buffer.max_memory_mb as usize)
            .saturating_mul(BYTES_PER_MIB as usize),
        disk_buffer: (config.buffer.mode == config::BufferMode::Disk).then(|| {
            let dir = config
                .buffer
                .disk_dir
                .clone()
                .or_else(paths::buffer_dir)
                .unwrap_or_else(|| std::env::temp_dir().join("spool-buffer"));
            DiskBufferOptions {
                dir,
                max_bytes: u64::from(config.buffer.max_disk_mb).saturating_mul(BYTES_PER_MIB),
                segment_duration: Duration::from_secs(u64::from(config.buffer.segment_secs)),
            }
        }),
        pause,
        auto_pause: Some(Arc::clone(&AUTO_PAUSED)),
        mic_muted: Some(Arc::clone(&MIC_MUTED)),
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

/// The configuration currently applied to the pipeline and clip storage
/// (either the global one or a per-game profile, GAME-03 / CAP-04).
struct Active {
    config: Config,
    pipeline: spool_pipeline::Config,
    folder: PathBuf,
    /// Display name of the game whose profile is active, if any.
    profile_game: Option<String>,
    /// Display name of the game whose window is automatically captured
    /// (CAP-04), if any.
    followed_game: Option<String>,
}

fn wants_follow_game(config: &Config) -> bool {
    config.capture.follow_game
        || config
            .games
            .profiles
            .values()
            .any(|profile| profile.follow_game == Some(true))
}

fn same_pipeline_settings(a: &Config, b: &Config) -> bool {
    a.video == b.video && a.audio == b.audio && a.buffer == b.buffer && a.capture == b.capture
}

fn can_follow_game(config: &Config, has_games: bool) -> bool {
    if !wants_follow_game(config) {
        false
    } else if config.capture.window.is_some() {
        info!("capture.follow_game is ignored because capture.window is set");
        false
    } else if config.capture.backend == config::CaptureBackend::Dxgi {
        warn!("capture.follow_game is ignored because capture.backend is dxgi (monitor only)");
        false
    } else if !spool_pipeline::supports_window_capture() {
        warn!("capture.follow_game requires Windows.Graphics.Capture; using monitor capture");
        false
    } else {
        has_games
    }
}

/// The `controller` thread: starts the pipeline (or waits for a game when
/// `only_while_gaming` is on), applies per-game profiles as games start and
/// exit, and runs requests one at a time until [`Command::Quit`].
fn control(
    mut base_config: Config,
    mut base_folder: PathBuf,
    inbox: &Receiver<Command>,
    game_wake: Sender<Command>,
    started: &SyncSender<Result<(), PipelineError>>,
) {
    let mut notifier = Notifier::new(
        base_config.feedback.sound,
        base_config.feedback.notification,
        base_config.feedback.overlay,
        base_config.feedback.overlay_position,
    );
    let mut current_rules = game_rules(&base_config);
    let wake_for_games = game_wake.clone();
    let mut games = Detector::start_notifying(current_rules.clone(), move || {
        let _ = wake_for_games.send(Command::GameChanged);
    })
    .inspect_err(|e| warn!("no game detection: {e}"))
    .ok();
    let mut pause = games.as_ref().map(Detector::excluded);
    let mut only_while_gaming = base_config.buffer.only_while_gaming && games.is_some();
    let mut can_follow = can_follow_game(&base_config, games.is_some());
    let mut reacts_to_games =
        only_while_gaming || !base_config.games.profiles.is_empty() || can_follow;

    let mut active = Active {
        pipeline: pipeline_config(&base_config, pause.clone(), None),
        folder: base_folder.clone(),
        config: base_config.clone(),
        profile_game: None,
        followed_game: None,
    };
    let mut pipeline = if only_while_gaming {
        None
    } else {
        match Pipeline::start(&active.pipeline) {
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
    let mut last = [0; 4];
    if only_while_gaming {
        sync_pipeline(SyncPipelineCtx {
            base_config: &base_config,
            base_folder: &base_folder,
            pause: &pause,
            only_while_gaming,
            can_follow,
            active: &mut active,
            pipeline: &mut pipeline,
            failed_game: &mut failed_game,
            games: games.as_ref(),
            last: &mut last,
        });
        if pipeline.is_none() {
            info!("replay buffer waiting for a game (buffer.only_while_gaming is on)");
        }
    } else {
        info!("replay buffer on: {} s", active.config.buffer.length_secs);
        // A game may already be in the foreground at startup.
        if reacts_to_games {
            sync_pipeline(SyncPipelineCtx {
                base_config: &base_config,
                base_folder: &base_folder,
                pause: &pause,
                only_while_gaming,
                can_follow,
                active: &mut active,
                pipeline: &mut pipeline,
                failed_game: &mut failed_game,
                games: games.as_ref(),
                last: &mut last,
            });
        }
    }
    let library = open_library(&base_folder);
    let presence = DiscordPresence::start(PresenceConfig::from_config(&base_config.discord));
    let mut clips_saved_session: u32 = 0;
    let initially_in_game = games.as_ref().and_then(Detector::current).is_some();
    let mut sync = SyncWorker::start(&base_config, initially_in_game);
    let mut compression = CompressionWorker::start(&base_config, initially_in_game);
    retain(
        library.as_ref(),
        &base_config.retention.local,
        sync.as_ref(),
    );
    // Rings the `thumbnails` thread; it stops once this is dropped.
    let (thumbnails, wake) = mpsc::sync_channel(1);
    let adapter = base_config.video.adapter;
    if library.is_some()
        && let Err(e) = thread::Builder::new()
            .name("thumbnails".into())
            .spawn(move || make_thumbnails(adapter, &wake))
    {
        warn!("no thumbnails: {e}");
    }
    let counters = tracing::enabled!(Level::DEBUG);
    let mut next_counters = Instant::now() + COUNTERS_EVERY;
    let mut recording: Option<ActiveRecording> = None;
    let mut reload_pending = false;
    let mut auto_pause_reason: Option<AutoPauseReason> = None;
    let mut pending_clips: Vec<PendingClip> = Vec::new();
    update_presence(
        &presence,
        games.as_ref(),
        &pipeline,
        &recording,
        active.config.buffer.length_secs,
        clips_saved_session,
    );
    loop {
        // Flush any "before + after" clips (BUF-04) whose tail has finished.
        let now = Instant::now();
        let mut i = 0;
        while i < pending_clips.len() {
            if pending_clips[i].due <= now {
                let pending = pending_clips.remove(i);
                let total = Duration::from_secs(
                    u64::from(pending.before_secs) + u64::from(pending.after_secs),
                );
                let res = execute_save_clip(
                    SaveClipCtx {
                        pipeline: &pipeline,
                        active: &active,
                        base_config: &base_config,
                        library: library.as_ref(),
                        sync: sync.as_ref(),
                        compression: compression.as_ref(),
                        notifier: &notifier,
                        thumbnails: &thumbnails,
                        clips_saved_session: &mut clips_saved_session,
                        presence: &presence,
                        games: games.as_ref(),
                        recording: &recording,
                    },
                    pending.game,
                    Duration::ZERO,
                    total,
                );
                if let Some(reply) = pending.reply {
                    let _ = reply.send(res);
                }
            } else {
                i += 1;
            }
        }
        let game_active = games.as_ref().and_then(Detector::current).is_some();
        let poll_auto_pause = pipeline.is_some() && auto_pause_policy(&base_config).any_enabled();
        let poll_game = (only_while_gaming && pipeline.is_some())
            || active.profile_game.is_some()
            || active.followed_game.is_some()
            || (base_config.discord.rich_presence && game_active);
        let timeout = loop_timeout(
            counters && pipeline.is_some(),
            poll_game || poll_auto_pause,
            next_counters,
        );
        let timeout = next_pending_timeout(timeout, &pending_clips);
        let command = match timeout {
            Some(wait) => inbox.recv_timeout(wait),
            None => inbox.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        let command = match command {
            Ok(command) => command,
            Err(RecvTimeoutError::Timeout) => {
                let in_game = games.as_ref().and_then(Detector::current).is_some();
                if let Some(worker) = &sync {
                    worker.set_in_game(in_game);
                }
                if let Some(worker) = &compression {
                    worker.set_in_game(in_game);
                }
                if poll_game && recording.is_none() {
                    sync_pipeline(SyncPipelineCtx {
                        base_config: &base_config,
                        base_folder: &base_folder,
                        pause: &pause,
                        only_while_gaming,
                        can_follow,
                        active: &mut active,
                        pipeline: &mut pipeline,
                        failed_game: &mut failed_game,
                        games: games.as_ref(),
                        last: &mut last,
                    });
                }
                update_auto_pause(
                    &base_config,
                    games.as_ref(),
                    recording.is_some(),
                    &mut auto_pause_reason,
                );
                update_presence(
                    &presence,
                    games.as_ref(),
                    &pipeline,
                    &recording,
                    active.config.buffer.length_secs,
                    clips_saved_session,
                );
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
        let (request, reply) = match command {
            Command::GameChanged => {
                let in_game = games.as_ref().and_then(Detector::current).is_some();
                if let Some(worker) = &sync {
                    worker.set_in_game(in_game);
                }
                if let Some(worker) = &compression {
                    worker.set_in_game(in_game);
                }
                // Keep the pipeline untouched while a manual recording runs so
                // it is never interrupted mid-recording.
                if recording.is_none() && reacts_to_games {
                    sync_pipeline(SyncPipelineCtx {
                        base_config: &base_config,
                        base_folder: &base_folder,
                        pause: &pause,
                        only_while_gaming,
                        can_follow,
                        active: &mut active,
                        pipeline: &mut pipeline,
                        failed_game: &mut failed_game,
                        games: games.as_ref(),
                        last: &mut last,
                    });
                }
                update_presence(
                    &presence,
                    games.as_ref(),
                    &pipeline,
                    &recording,
                    active.config.buffer.length_secs,
                    clips_saved_session,
                );
                update_auto_pause(
                    &base_config,
                    games.as_ref(),
                    recording.is_some(),
                    &mut auto_pause_reason,
                );
                continue;
            }
            Command::Reload {
                config,
                folder,
                reply,
            } => {
                info!("configuration reloaded");
                notifier = Notifier::new(
                    config.feedback.sound,
                    config.feedback.notification,
                    config.feedback.overlay,
                    config.feedback.overlay_position,
                );
                let new_rules = game_rules(&config);
                let mut pause_changed = false;
                if new_rules != current_rules {
                    let wake = game_wake.clone();
                    games = Detector::start_notifying(new_rules.clone(), move || {
                        let _ = wake.send(Command::GameChanged);
                    })
                    .inspect_err(|e| warn!("no game detection: {e}"))
                    .ok();
                    pause = games.as_ref().map(Detector::excluded);
                    current_rules = new_rules;
                    pause_changed = true;
                }
                let storage_changed = base_config.storage != config.storage;
                let compression_changed = base_config.compression != config.compression
                    || base_config.video.adapter != config.video.adapter;
                base_config = *config;
                base_folder = folder;
                only_while_gaming = base_config.buffer.only_while_gaming && games.is_some();
                can_follow = can_follow_game(&base_config, games.is_some());
                reacts_to_games =
                    only_while_gaming || !base_config.games.profiles.is_empty() || can_follow;
                let in_game = games.as_ref().and_then(Detector::current).is_some();
                if storage_changed {
                    // Stop the old worker before starting the new one so
                    // `recover_interrupted()` never races with an active upload.
                    drop(sync.take());
                    sync = SyncWorker::start(&base_config, in_game);
                }
                if compression_changed {
                    drop(compression.take());
                    compression = CompressionWorker::start(&base_config, in_game);
                }
                presence.configure(PresenceConfig::from_config(&base_config.discord));
                retain(
                    library.as_ref(),
                    &base_config.retention.local,
                    sync.as_ref(),
                );
                if recording.is_none() {
                    if pause_changed && let Some(running) = pipeline.take() {
                        stop_pipeline(running);
                    }
                    sync_pipeline(SyncPipelineCtx {
                        base_config: &base_config,
                        base_folder: &base_folder,
                        pause: &pause,
                        only_while_gaming,
                        can_follow,
                        active: &mut active,
                        pipeline: &mut pipeline,
                        failed_game: &mut failed_game,
                        games: games.as_ref(),
                        last: &mut last,
                    });
                    reload_pending = false;
                } else {
                    reload_pending = true;
                }
                update_presence(
                    &presence,
                    games.as_ref(),
                    &pipeline,
                    &recording,
                    active.config.buffer.length_secs,
                    clips_saved_session,
                );
                update_auto_pause(
                    &base_config,
                    games.as_ref(),
                    recording.is_some(),
                    &mut auto_pause_reason,
                );
                let _ = reply.send(Response::ConfigReloaded);
                continue;
            }
            Command::Mark => {
                if let Some(pipeline) = &pipeline {
                    pipeline.mark();
                    info!("moment marked");
                    notifier.marked();
                }
                continue;
            }
            Command::ToggleMicMute => {
                // fetch_xor returns the old state: muted is its opposite.
                let muted = !MIC_MUTED.fetch_xor(true, Ordering::Relaxed);
                info!("microphone {}", if muted { "muted" } else { "on" });
                notifier.mic_muted(muted);
                continue;
            }
            Command::ToggleRecording => {
                let request = if recording.is_some() {
                    Request::StopRecording
                } else {
                    Request::StartRecording
                };
                (request, None)
            }
            Command::Quit => break,
            Command::Request(request, reply) => (request, reply),
        };
        let buffer_secs = active.config.buffer.length_secs;
        let response = match request {
            Request::SaveClip {
                duration_secs,
                after_secs,
                ago_secs,
            } => {
                // BUF-03: past the buffer's length, the whole buffer.
                let secs = duration_secs.map_or(buffer_secs, |secs| secs.clamp(1, buffer_secs));
                let ago = ago_secs.unwrap_or(0).min(buffer_secs);
                let after = if ago > 0 {
                    0
                } else {
                    after_secs
                        .unwrap_or(active.config.buffer.after_secs)
                        .min(MAX_AFTER_SECS)
                };
                let game = playing(games.as_ref(), &active.pipeline);
                if after > 0 && pipeline.is_some() {
                    info!(
                        "before + after clip scheduled: {secs} s before + {after} s after (BUF-04)"
                    );
                    let now = Instant::now();
                    pending_clips.push(PendingClip {
                        due: now + Duration::from_secs(after.into()),
                        triggered_at: now,
                        before_secs: secs,
                        after_secs: after,
                        game,
                        reply,
                    });
                    continue;
                }
                execute_save_clip(
                    SaveClipCtx {
                        pipeline: &pipeline,
                        active: &active,
                        base_config: &base_config,
                        library: library.as_ref(),
                        sync: sync.as_ref(),
                        compression: compression.as_ref(),
                        notifier: &notifier,
                        thumbnails: &thumbnails,
                        clips_saved_session: &mut clips_saved_session,
                        presence: &presence,
                        games: games.as_ref(),
                        recording: &recording,
                    },
                    game,
                    Duration::from_secs(ago.into()),
                    Duration::from_secs(secs.into()),
                )
            }
            Request::SaveScreenshot => {
                let game = playing(games.as_ref(), &active.pipeline);
                let result = match &pipeline {
                    Some(pipeline) => screenshot(pipeline, &active.folder, &game),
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
                        if let Some((sidecar, sidecar_path)) =
                            record(library.as_ref(), &path, at, |id| {
                                screenshot_sidecar(id, at, size, game)
                            })
                            && let Some(worker) = &sync
                        {
                            worker.enqueue_clip(&base_config, &sidecar, &path, &sidecar_path);
                        }
                        notifier.screenshot_saved(&path);
                        retain(
                            library.as_ref(),
                            &base_config.retention.local,
                            sync.as_ref(),
                        );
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
            Request::StartRecording => {
                let result = if recording.is_some() {
                    Err(anyhow!("a recording is already in progress"))
                } else if let Some(pipeline) = &mut pipeline {
                    let game = playing(games.as_ref(), &active.pipeline);
                    let now = ZonedDateTime::now();
                    let path = paths::clip_path(&active.folder, &game.name, &now, "mp4");
                    pipeline
                        .start_recording(&path)
                        .map_err(anyhow::Error::from)
                        .map(|()| {
                            let rec = ActiveRecording {
                                path: path.clone(),
                                at: now.timestamp(),
                                game,
                            };
                            recording = Some(rec);
                            path
                        })
                } else {
                    Err(anyhow!("no game is running"))
                };
                match result {
                    Ok(path) => {
                        info!("manual recording started: {}", path.display());
                        notifier.recording_started(&path);
                        update_presence(
                            &presence,
                            games.as_ref(),
                            &pipeline,
                            &recording,
                            active.config.buffer.length_secs,
                            clips_saved_session,
                        );
                        Response::RecordingStarted { path }
                    }
                    Err(e) => {
                        let message = format!("cannot start recording: {e}");
                        error!("{message}");
                        notifier.recording_failed(&e.to_string());
                        Response::Error { message }
                    }
                }
            }
            Request::StopRecording => {
                let result = match (recording.take(), &mut pipeline) {
                    (Some(rec), Some(pipeline)) => match pipeline.stop_recording() {
                        Ok((length, markers)) => Ok((rec, length, markers)),
                        Err(e) => Err(anyhow::Error::from(e)),
                    },
                    (Some(_), None) => Err(anyhow!("the pipeline is not running")),
                    (None, _) => Err(anyhow!("no recording is in progress")),
                };
                match result {
                    Ok((rec, length, markers)) => {
                        info!(
                            "manual recording saved: {} ({:.1} s)",
                            rec.path.display(),
                            length.as_secs_f64()
                        );
                        let actual_video = pipeline
                            .as_ref()
                            .map_or((active.pipeline.video.codec, false), |p| {
                                (p.video_codec(), p.video_is_hdr())
                            });
                        if let Some((sidecar, sidecar_path)) =
                            record(library.as_ref(), &rec.path, rec.at, |id| {
                                let mut sidecar = clip_sidecar(
                                    id,
                                    &active.pipeline,
                                    actual_video,
                                    rec.at,
                                    length,
                                    rec.game,
                                    false,
                                );
                                sidecar.markers_ms = markers
                                    .iter()
                                    .map(|m| u64::try_from(m.as_millis()).unwrap_or(u64::MAX))
                                    .collect();
                                sidecar
                            })
                            && let Some(worker) = &sync
                        {
                            worker.enqueue_clip(&base_config, &sidecar, &rec.path, &sidecar_path);
                        }
                        notifier.recording_stopped(&rec.path, length);
                        retain(
                            library.as_ref(),
                            &base_config.retention.local,
                            sync.as_ref(),
                        );
                        let _ = thumbnails.try_send(());
                        if let Some(worker) = &compression {
                            worker.notify();
                        }
                        clips_saved_session = clips_saved_session.saturating_add(1);
                        update_presence(
                            &presence,
                            games.as_ref(),
                            &pipeline,
                            &recording,
                            active.config.buffer.length_secs,
                            clips_saved_session,
                        );
                        Response::RecordingStopped {
                            path: rec.path,
                            duration_ms: u64::try_from(length.as_millis()).unwrap_or(u64::MAX),
                        }
                    }
                    Err(e) => {
                        let message = format!("cannot stop recording: {e}");
                        error!("{message}");
                        notifier.recording_failed(&e.to_string());
                        Response::Error { message }
                    }
                }
            }
            Request::Mark => {
                if let Some(pipeline) = &pipeline {
                    pipeline.mark();
                    notifier.marked();
                    Response::Marked
                } else {
                    Response::Error {
                        message: "the pipeline is not running".into(),
                    }
                }
            }
            Request::ToggleMicMute { muted } => {
                let next = match muted {
                    Some(v) => {
                        MIC_MUTED.store(v, Ordering::Relaxed);
                        v
                    }
                    None => !MIC_MUTED.fetch_xor(true, Ordering::Relaxed),
                };
                info!(
                    "microphone {} via API",
                    if next { "muted" } else { "unmuted" }
                );
                notifier.mic_muted(next);
                Response::MicMuted { muted: next }
            }
            Request::GetStatus => Response::Status(Status {
                uptime_secs: since.elapsed().as_secs(),
                buffer_secs,
                skipped_frames: pipeline.as_ref().map_or(0, Pipeline::skipped_frames),
                clips_folder: active.folder.clone(),
                game: games
                    .as_ref()
                    .and_then(Detector::current)
                    .map(|game| game.name),
                recording: recording.is_some(),
                duplicated_frames: pipeline.as_ref().map_or(0, Pipeline::duplicated_frames),
                recording_dropped_packets: pipeline
                    .as_ref()
                    .map_or(0, Pipeline::recording_dropped_packets),
                audio_discontinuities: pipeline.as_ref().map_or(0, Pipeline::audio_discontinuities),
                stopped_threads: pipeline
                    .as_ref()
                    .map_or_else(Vec::new, Pipeline::stopped_threads),
            }),
            // Answered by the IPC server and the `updates` thread.
            Request::Hello { .. }
            | Request::CheckUpdate
            | Request::ReloadConfig
            | Request::PauseHotkeys { .. } => Response::Error {
                message: "unexpected request".into(),
            },
        };
        let apply_deferred = matches!(response, Response::RecordingStopped { .. });
        if let Some(reply) = reply {
            let _ = reply.send(response);
        }
        if apply_deferred && recording.is_none() && (reacts_to_games || reload_pending) {
            reload_pending = false;
            sync_pipeline(SyncPipelineCtx {
                base_config: &base_config,
                base_folder: &base_folder,
                pause: &pause,
                only_while_gaming,
                can_follow,
                active: &mut active,
                pipeline: &mut pipeline,
                failed_game: &mut failed_game,
                games: games.as_ref(),
                last: &mut last,
            });
            update_presence(
                &presence,
                games.as_ref(),
                &pipeline,
                &recording,
                active.config.buffer.length_secs,
                clips_saved_session,
            );
        }
    }
    // Flush any pending "before + after" clips before stopping the pipeline so
    // no requested clip is ever lost on shutdown.
    for pending in pending_clips.drain(..) {
        let total =
            Duration::from_secs(u64::from(pending.before_secs)) + pending.triggered_at.elapsed();
        let res = execute_save_clip(
            SaveClipCtx {
                pipeline: &pipeline,
                active: &active,
                base_config: &base_config,
                library: library.as_ref(),
                sync: sync.as_ref(),
                compression: compression.as_ref(),
                notifier: &notifier,
                thumbnails: &thumbnails,
                clips_saved_session: &mut clips_saved_session,
                presence: &presence,
                games: games.as_ref(),
                recording: &recording,
            },
            pending.game,
            Duration::ZERO,
            total,
        );
        if let Some(reply) = pending.reply {
            let _ = reply.send(res);
        }
    }
    if let (Some(rec), Some(pipeline)) = (recording.take(), &mut pipeline) {
        match pipeline.stop_recording() {
            Ok((length, markers)) => {
                info!(
                    "manual recording saved on shutdown: {} ({:.1} s)",
                    rec.path.display(),
                    length.as_secs_f64()
                );
                let actual_video = (pipeline.video_codec(), pipeline.video_is_hdr());
                if let Some((sidecar, sidecar_path)) =
                    record(library.as_ref(), &rec.path, rec.at, |id| {
                        let mut sidecar = clip_sidecar(
                            id,
                            &active.pipeline,
                            actual_video,
                            rec.at,
                            length,
                            rec.game,
                            false,
                        );
                        sidecar.markers_ms = markers
                            .iter()
                            .map(|m| u64::try_from(m.as_millis()).unwrap_or(u64::MAX))
                            .collect();
                        sidecar
                    })
                    && let Some(worker) = &sync
                {
                    worker.enqueue_clip(&base_config, &sidecar, &rec.path, &sidecar_path);
                }
            }
            Err(e) => warn!("cannot finish recording on shutdown: {e}"),
        }
    }
    if let Some(pipeline) = pipeline {
        stop_pipeline(pipeline);
    }
}

/// A "before + after" clip waiting for its trailing seconds to be captured
/// before saving from the replay buffer (BUF-04).
struct PendingClip {
    due: Instant,
    triggered_at: Instant,
    before_secs: u32,
    after_secs: u32,
    game: Game,
    reply: Option<Sender<Response>>,
}

fn next_pending_timeout(base: Option<Duration>, pending: &[PendingClip]) -> Option<Duration> {
    let earliest = pending.iter().map(|p| p.due).min()?;
    let wait = earliest.saturating_duration_since(Instant::now());
    Some(match base {
        Some(b) => b.min(wait),
        None => wait,
    })
}

struct SaveClipCtx<'a> {
    pipeline: &'a Option<Pipeline>,
    active: &'a Active,
    base_config: &'a Config,
    library: Option<&'a Library>,
    sync: Option<&'a SyncWorker>,
    compression: Option<&'a CompressionWorker>,
    notifier: &'a Notifier,
    thumbnails: &'a SyncSender<()>,
    clips_saved_session: &'a mut u32,
    presence: &'a DiscordPresence,
    games: Option<&'a Detector>,
    recording: &'a Option<ActiveRecording>,
}

fn execute_save_clip(
    ctx: SaveClipCtx<'_>,
    game: Game,
    ago: Duration,
    length: Duration,
) -> Response {
    let SaveClipCtx {
        pipeline,
        active,
        base_config,
        library,
        sync,
        compression,
        notifier,
        thumbnails,
        clips_saved_session,
        presence,
        games,
        recording,
    } = ctx;
    let result = match pipeline {
        Some(pipeline) => save(pipeline, &active.folder, &game, ago, length),
        None => Err(anyhow!("no game is running")),
    };
    match result {
        Ok((path, at, length, markers)) => {
            info!(
                "clip saved: {} ({:.1} s)",
                path.display(),
                length.as_secs_f64()
            );
            let actual_video = pipeline
                .as_ref()
                .map_or((active.pipeline.video.codec, false), |p| {
                    (p.video_codec(), p.video_is_hdr())
                });
            if let Some((sidecar, sidecar_path)) = record(library, &path, at, |id| {
                let mut sidecar =
                    clip_sidecar(id, &active.pipeline, actual_video, at, length, game, true);
                sidecar.markers_ms = markers
                    .iter()
                    .map(|m| u64::try_from(m.as_millis()).unwrap_or(u64::MAX))
                    .collect();
                sidecar
            }) && let Some(worker) = sync
            {
                worker.enqueue_clip(base_config, &sidecar, &path, &sidecar_path);
            }
            notifier.clip_saved(&path, length);
            retain(library, &base_config.retention.local, sync);
            // Full: a pass is already due, which sees this clip.
            let _ = thumbnails.try_send(());
            if let Some(worker) = compression {
                worker.notify();
            }
            *clips_saved_session = clips_saved_session.saturating_add(1);
            update_presence(
                presence,
                games,
                pipeline,
                recording,
                active.config.buffer.length_secs,
                *clips_saved_session,
            );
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

fn auto_pause_policy(config: &Config) -> AutoPausePolicy {
    AutoPausePolicy {
        on_lock: config.buffer.pause_on_lock,
        when_minimized: config.buffer.pause_when_minimized,
        after_idle: config
            .buffer
            .pause_after_idle_secs
            .map(|s| Duration::from_secs(u64::from(s.get()))),
    }
}

fn update_auto_pause(
    config: &Config,
    games: Option<&Detector>,
    recording: bool,
    current_reason: &mut Option<AutoPauseReason>,
) {
    let policy = auto_pause_policy(config);
    let reason = if !policy.any_enabled() {
        None
    } else {
        let locked = policy.on_lock && is_workstation_locked();
        let game_minimized = policy.when_minimized
            && games
                .and_then(Detector::current)
                .is_some_and(|game| is_process_minimized(&game.exe));
        let idle = policy.after_idle.and_then(|_| idle_duration());
        evaluate_auto_pause(policy, locked, game_minimized, idle, recording)
    };
    AUTO_PAUSED.store(reason.is_some(), Ordering::Relaxed);
    if reason != *current_reason {
        match reason {
            Some(r) => info!("replay buffer paused automatically ({})", r.label()),
            None => info!("replay buffer resumed after automatic pause"),
        }
        *current_reason = reason;
    }
}

fn update_presence(
    presence: &DiscordPresence,
    games: Option<&Detector>,
    pipeline: &Option<Pipeline>,
    recording: &Option<ActiveRecording>,
    buffer_secs: u32,
    clips_saved: u32,
) {
    let mode = if recording.is_some() {
        CaptureMode::Recording
    } else if pipeline.is_some() {
        CaptureMode::Buffering
    } else {
        CaptureMode::Idle
    };
    let game = games.and_then(Detector::current).map(|g| g.name);
    presence.update(PresenceState {
        game,
        mode,
        buffer_secs,
        clips_saved,
    });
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

fn loop_timeout(counters: bool, poll_game: bool, next_counters: Instant) -> Option<Duration> {
    let counters_wait = counters.then(|| next_counters.saturating_duration_since(Instant::now()));
    let game_wait = poll_game.then_some(GAME_POLL);
    match (counters_wait, game_wait) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

struct SyncPipelineCtx<'a> {
    base_config: &'a Config,
    base_folder: &'a Path,
    pause: &'a Option<Arc<AtomicBool>>,
    only_while_gaming: bool,
    can_follow: bool,
    active: &'a mut Active,
    pipeline: &'a mut Option<Pipeline>,
    failed_game: &'a mut Option<String>,
    games: Option<&'a Detector>,
    last: &'a mut [u64; 4],
}

/// Keeps the running pipeline and active settings in sync with the detected
/// game: starts/stops the pipeline for `buffer.only_while_gaming` (BUF-08),
/// applies or restores per-game profiles (GAME-03), and switches the capture
/// source when `capture.follow_game` is on (CAP-04).
fn sync_pipeline(ctx: SyncPipelineCtx<'_>) {
    let SyncPipelineCtx {
        base_config,
        base_folder,
        pause,
        only_while_gaming,
        can_follow,
        active,
        pipeline,
        failed_game,
        games,
        last,
    } = ctx;
    let current = games.and_then(Detector::current);
    let (mut desired_config, desired_profile) = match &current {
        Some(game) => {
            let has_profile = base_config.profile_for(&game.name, &game.exe).is_some();
            (
                base_config.for_game(&game.name, &game.exe),
                has_profile.then(|| game.name.clone()),
            )
        }
        None => (base_config.clone(), None),
    };
    if !can_follow && base_config.capture.window.is_none() {
        desired_config.capture.window = None;
    }
    // CAP-09: when following the game on monitor capture (e.g. DXGI backend),
    // follow the monitor showing the game window unless a monitor is pinned.
    if desired_config.capture.follow_game
        && desired_config.capture.window.is_none()
        && desired_config.capture.monitor.is_none()
        && let Some(game) = &current
    {
        desired_config.capture.monitor = spool_pipeline::monitor_name_of_window(&game.exe);
    }
    let desired_followed = current
        .as_ref()
        .filter(|_| base_config.capture.window.is_none() && desired_config.capture.window.is_some())
        .map(|game| game.name.clone());
    let desired_folder = desired_config
        .storage
        .folder
        .clone()
        .unwrap_or_else(|| base_folder.to_path_buf());
    let should_run = !only_while_gaming || current.is_some();

    let active_game_exe = current.as_ref().map(|game| game.exe.as_str());
    let desired_pipeline = pipeline_config(&desired_config, pause.clone(), active_game_exe);

    if !should_run {
        if let Some(running) = pipeline.take() {
            info!("replay buffer off: no game running");
            stop_pipeline(running);
            *last = [0; 4];
        }
        *failed_game = None;
        active.pipeline = desired_pipeline;
        active.config = desired_config;
        active.folder = desired_folder;
        active.profile_game = None;
        active.followed_game = None;
        return;
    }

    if pipeline.is_none() {
        if current
            .as_ref()
            .is_some_and(|game| failed_game.as_deref() == Some(game.exe.as_str()))
        {
            return;
        }
        match Pipeline::start(&desired_pipeline) {
            Ok(started) => {
                let secs = desired_config.buffer.length_secs;
                match &current {
                    Some(game) => info!("replay buffer on ({}): {secs} s", game.name),
                    None => info!("replay buffer on: {secs} s"),
                }
                *pipeline = Some(started);
                *failed_game = None;
                *last = [0; 4];
                active.config = desired_config;
                active.pipeline = desired_pipeline;
                active.folder = desired_folder;
                active.profile_game = desired_profile;
                active.followed_game = desired_followed;
            }
            Err(e) => {
                match &current {
                    Some(game) => error!("cannot start the replay buffer for {}: {e}", game.name),
                    None => error!("cannot start the replay buffer: {e}"),
                }
                *failed_game = current.map(|game| game.exe);
            }
        }
        return;
    }

    if !same_pipeline_settings(&active.config, &desired_config)
        || active.pipeline.audio != desired_pipeline.audio
    {
        match (&desired_followed, &desired_profile) {
            (Some(game), Some(_)) => {
                info!("following {game} with its profile: restarting replay buffer");
            }
            (Some(game), None) => {
                info!("following {game}: switching capture to its window");
            }
            (None, Some(name)) => {
                info!("applying profile for {name}: restarting replay buffer");
            }
            (None, None) if active.followed_game.is_some() => {
                info!("game ended: switching capture back to the monitor");
            }
            (None, None) => {
                info!("restoring default profile: restarting replay buffer");
            }
        }
        if let Some(running) = pipeline.take() {
            stop_pipeline(running);
        }
        match Pipeline::start(&desired_pipeline) {
            Ok(started) => {
                *pipeline = Some(started);
                *failed_game = None;
                *last = [0; 4];
                active.config = desired_config;
                active.pipeline = desired_pipeline;
                active.folder = desired_folder;
                active.profile_game = desired_profile;
                active.followed_game = desired_followed;
            }
            Err(e) => {
                error!("cannot restart the replay buffer: {e}");
                *failed_game = current.map(|game| game.exe);
            }
        }
    } else if active.folder != desired_folder
        || active.profile_game != desired_profile
        || active.followed_game != desired_followed
    {
        if let Some(name) = &desired_profile
            && active.folder != desired_folder
        {
            info!(
                "applying profile for {name}: clips folder {}",
                desired_folder.display()
            );
        }
        active.config = desired_config;
        active.folder = desired_folder;
        active.profile_game = desired_profile;
        active.followed_game = desired_followed;
    }
}

/// Logs the frame counters since `last` (what it returns) and the video
/// buffer: a capture that falls short of the frame rate shows as
/// duplicates, an encoder that falls behind as skips.
fn log_counters(pipeline: &Pipeline, last: [u64; 4]) -> [u64; 4] {
    let now = [
        pipeline.encoded_frames(),
        pipeline.duplicated_frames(),
        pipeline.skipped_frames(),
        pipeline.audio_discontinuities(),
    ];
    let (length, bytes) = pipeline.video_buffer();
    debug!(
        "last {} s: {} video frames encoded, {} repeated, {} skipped, {} audio gaps; video buffer {:.1} s, {:.1} MB",
        COUNTERS_EVERY.as_secs(),
        now[0] - last[0],
        now[1] - last[1],
        now[2] - last[2],
        now[3] - last[3],
        length.as_secs_f64(),
        bytes as f64 / f64::from(1 << 20),
    );
    let stopped = pipeline.stopped_threads();
    if !stopped.is_empty() {
        warn!("pipeline threads stopped: {}", stopped.join(", "));
    }
    now
}

fn save(
    pipeline: &Pipeline,
    folder: &Path,
    game: &Game,
    ago: Duration,
    length: Duration,
) -> anyhow::Result<(PathBuf, Timestamp, Duration, Vec<Duration>)> {
    let now = ZonedDateTime::now();
    let path = new_file(folder, game, &now, "mp4")?;
    let (length, markers) = pipeline.save_range(&path, ago, length)?;
    Ok((path, now.timestamp(), length, markers))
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

/// The clip index (LIB-01), checked at start and rebuilt from the sidecars
/// when empty: new, deleted to repair it, or set aside as corrupt (LIB-11).
/// Without it clips are still saved, with their sidecar.
fn open_library(folder: &Path) -> Option<Library> {
    let Some(path) = paths::library_db() else {
        warn!("cannot find the local application data folder: clips are not indexed");
        return None;
    };
    let mut library = match Library::open_checked(&path) {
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

/// Applies `[retention.local]` (LIB-07) on a background thread so file
/// metadata scans and deletions never stall the controller loop.
fn retain(library: Option<&Library>, rules: &LocalRetention, sync: Option<&SyncWorker>) {
    static RUNNING: AtomicBool = AtomicBool::new(false);
    if library.is_none() || (rules.delete_after_days.is_none() && rules.max_size_gb.is_none()) {
        return;
    }
    let Some(db) = paths::library_db() else {
        return;
    };
    if RUNNING.swap(true, Ordering::AcqRel) {
        return;
    }
    let rules = rules.clone();
    let queue = sync.map(SyncWorker::queue);
    let spawned = thread::Builder::new()
        .name("retention".into())
        .spawn(move || {
            struct Guard;
            impl Drop for Guard {
                fn drop(&mut self) {
                    RUNNING.store(false, Ordering::Release);
                }
            }
            let _guard = Guard;
            let library = match Library::open(&db) {
                Ok(lib) => lib,
                Err(e) => {
                    warn!("retention: cannot open library: {e}");
                    return;
                }
            };
            let synced_ids = queue
                .as_ref()
                .and_then(|q| q.synced_clip_ids().ok())
                .unwrap_or_default();
            match library.apply_retention_with_synced(&rules, Timestamp::now(), &synced_ids) {
                Ok(deleted) => {
                    if let Some(q) = queue {
                        for clip in deleted {
                            if synced_ids.contains(&clip.sidecar.id)
                                && let Err(e) = q.mark_remote_only(&clip.sidecar.id)
                            {
                                warn!(
                                    clip_id = %clip.sidecar.id,
                                    "sync: failed to mark clip remote_only: {e}"
                                );
                            }
                        }
                    }
                }
                Err(e) => warn!("retention: {e}"),
            }
        });
    if spawned.is_err() {
        RUNNING.store(false, Ordering::Release);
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
    // Release the idle D3D11 device and Media Foundation session after a short
    // quiet window so thumbnailing does not hold driver RAM between clips.
    const THUMBNAILER_IDLE: Duration = Duration::from_secs(30);
    let mut thumbnailer: Option<Thumbnailer> = None;
    // Clips that would not decode, by ID, with their file's modification time.
    let mut failed = HashMap::new();
    loop {
        let made = library.update_thumbnails(&dir, &mut failed, |clip, path| {
            let thumbnailer = match &mut thumbnailer {
                Some(t) => t,
                None => thumbnailer.insert(Thumbnailer::new(adapter)?),
            };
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
        if thumbnailer.is_some() {
            match wake.recv_timeout(THUMBNAILER_IDLE) {
                Ok(()) => continue,
                Err(RecvTimeoutError::Timeout) => {
                    thumbnailer = None;
                    debug!("released idle thumbnailer");
                }
                Err(RecvTimeoutError::Disconnected) => break,
            }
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
) -> Option<(Sidecar, PathBuf)> {
    let result = new_id(at).and_then(|id| {
        let sidecar = sidecar(id);
        let sidecar_path = sidecar.write(file)?;
        if let Some(library) = library {
            library.add(file, &sidecar)?;
        }
        Ok((sidecar, sidecar_path))
    });
    match result {
        Ok(written) => Some(written),
        Err(e) => {
            warn!("{}: {e}", file.display());
            None
        }
    }
}

/// `mixed`: a clip saved from the replay buffer, whose several audio sources
/// come after their mix (ADR-0024); a recording has no mix.
fn clip_sidecar(
    id: String,
    config: &spool_pipeline::Config,
    (codec, hdr): (spool_pipeline::VideoCodec, bool),
    at: Timestamp,
    length: Duration,
    game: Game,
    mixed: bool,
) -> Sidecar {
    let mix = (mixed && config.audio.len() > 1).then_some("mix");
    Sidecar {
        schema: SCHEMA,
        id,
        kind: Kind::Clip,
        created_at: at,
        game,
        duration_ms: u64::try_from(length.as_millis()).unwrap_or(u64::MAX),
        video: Video {
            codec: codec.as_str().into(),
            width: config.video.width,
            height: config.video.height,
            fps: config.video.fps,
            hdr,
        },
        audio_tracks: mix
            .into_iter()
            .chain(config.audio.iter().map(|source| source.track_label()))
            .map(|label| AudioTrack {
                label: label.into(),
                codec: "aac".into(),
            })
            .collect(),
        tags: Vec::new(),
        favorite: false,
        title: None,
        notes: None,
        markers_ms: Vec::new(),
        path: None,
        sha256: None,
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
            hdr: false,
        },
        audio_tracks: Vec::new(),
        tags: Vec::new(),
        favorite: false,
        title: None,
        notes: None,
        markers_ms: Vec::new(),
        path: None,
        sha256: None,
    }
}

fn to_update_channel(channel: spool_core::config::UpdateChannel) -> spool_update::Channel {
    match channel {
        spool_core::config::UpdateChannel::Stable => spool_update::Channel::Stable,
        spool_core::config::UpdateChannel::Beta => spool_update::Channel::Beta,
    }
}

/// The `updates` thread (UX-14, UX-15, ADR-0011): checks when asked and, if
/// `auto`, [`FIRST_CHECK`] after start then every [`CHECK_EVERY`]. An automatic
/// check fails quietly (logged) and notifies each new version once.
// ponytail: notifies even during a game, where Windows holds the toast in
// the notification center; wait for the game's end with game detection.
fn check_updates(
    inbox: &Receiver<UpdateCommand>,
    mut auto: bool,
    mut channel: spool_update::Channel,
) {
    let notifier = Notifier::new(false, false, false, config::OverlayPosition::TopRight);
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
            Ok(UpdateCommand::Configure {
                automatically,
                channel: new_channel,
            }) => {
                if auto != automatically {
                    info!(
                        "automatic update check: {}",
                        if automatically { "on" } else { "off" }
                    );
                    auto = automatically;
                    next = Instant::now() + FIRST_CHECK;
                }
                if channel != new_channel {
                    channel = new_channel;
                    notified = None;
                }
            }
            Ok(UpdateCommand::Check(reply)) => {
                let response = match spool_update::check_channel(current, channel) {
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
                match spool_update::check_channel(current, channel) {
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
