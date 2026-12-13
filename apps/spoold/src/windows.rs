//! The daemon on Windows: the controller thread owns the pipeline and saves
//! clips; the main thread runs the tray icon and the hotkey.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::thread;
use std::time::Duration;

use anyhow::{Context, anyhow};
use jiff::ZonedDateTime;
use spool_core::config::Config;
use spool_core::paths;
use spool_pipeline::{AudioSource, Pipeline, PipelineError, Target, VideoSettings};
use tracing::{error, info, warn};

/// The `<game>` folder of every clip. ponytail: fixed until game detection
/// (GAM-*) names the game being played.
const GAME: &str = "Desktop";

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
    let length = Duration::from_secs(config.buffer.length_secs.into());
    let pipeline = pipeline_config(&config);

    let (saves, requests) = mpsc::channel();
    let (started, start) = mpsc::sync_channel(1);
    let controller = thread::Builder::new()
        .name("controller".into())
        .spawn(move || control(&pipeline, &folder, length, &requests, &started))?;
    start
        .recv()
        .map_err(|_| anyhow!("the controller thread stopped unexpectedly"))??;

    // `saves` moves into the closure: once the loop is over, it is dropped
    // and the controller stops the pipeline.
    let result = spool_platform::run(&config.hotkeys.save_clip, move || {
        let _ = saves.send(());
    });
    controller
        .join()
        .map_err(|_| anyhow!("the controller thread panicked"))?;
    Ok(result?)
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
            bitrate: i64::from(video.bitrate_kbps) * 1000,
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
/// saves a clip per request until the requests stop.
fn control(
    config: &spool_pipeline::Config,
    folder: &Path,
    length: Duration,
    requests: &Receiver<()>,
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
    info!("replay buffer on: {} s", length.as_secs());
    while requests.recv().is_ok() {
        match save(&pipeline, folder, length) {
            Ok((path, length)) => info!(
                "clip saved: {} ({:.1} s)",
                path.display(),
                length.as_secs_f64()
            ),
            Err(e) => error!("cannot save the clip: {e}"),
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
