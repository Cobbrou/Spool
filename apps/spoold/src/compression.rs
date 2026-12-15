//! Background deferred compression worker for `spoold` (LIB-10).
//!
//! Runs on a dedicated background OS thread, completely isolated from the
//! real-time capture → encode → buffer threads. Re-encodes eligible older clips
//! to HEVC or AV1 on the GPU when idle, pausing while a game is running.

use std::collections::HashMap;
use std::fs;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime};

use jiff::Timestamp;
use spool_core::config::{Compression, Config};
use spool_core::paths;
use spool_export::{CompressOptions, CompressOutcome, ExportError, compress};
use spool_library::Library;
use tracing::{debug, info, warn};

/// How often the worker scans the library for newly eligible clips.
const SCAN_EVERY: Duration = Duration::from_secs(15 * 60);
/// Short initial grace period after daemon startup before the first scan.
const STARTUP_DELAY: Duration = Duration::from_secs(5);

struct State {
    in_game: bool,
    shutdown: bool,
    wake_generation: u64,
}

/// Running background deferred-compression worker owned by the `spoold`
/// controller thread.
pub struct CompressionWorker {
    state: Arc<(Mutex<State>, Condvar)>,
    thread: Option<JoinHandle<()>>,
}

impl CompressionWorker {
    /// Starts the background compression worker when `[compression].enabled`
    /// is true; returns `None` otherwise.
    pub fn start(config: &Config, initially_in_game: bool) -> Option<Self> {
        if !config.compression.enabled {
            return None;
        }
        let rules = config.compression.clone();
        let adapter = config.video.adapter;
        let state = Arc::new((
            Mutex::new(State {
                in_game: initially_in_game,
                shutdown: false,
                wake_generation: 0,
            }),
            Condvar::new(),
        ));
        let worker_state = state.clone();
        let thread = match thread::Builder::new()
            .name("compression".into())
            .spawn(move || run_loop(rules, adapter, &worker_state))
        {
            Ok(handle) => Some(handle),
            Err(e) => {
                warn!("compression: cannot spawn background thread: {e}");
                return None;
            }
        };
        info!(
            codec = config.compression.codec.as_str(),
            quality = config.compression.quality.as_str(),
            after_hours = config.compression.after_hours,
            "compression: background worker started"
        );
        Some(Self { state, thread })
    }

    /// Updates whether a game is currently running. Leaving a game wakes the
    /// worker so clips queued while gaming start compressing promptly.
    pub fn set_in_game(&self, in_game: bool) {
        let (lock, cvar) = &*self.state;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        let was_in_game = guard.in_game;
        guard.in_game = in_game;
        if was_in_game && !in_game {
            guard.wake_generation = guard.wake_generation.wrapping_add(1);
            cvar.notify_one();
        }
    }

    /// Wakes the worker after a new clip or recording is saved.
    pub fn notify(&self) {
        let (lock, cvar) = &*self.state;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        guard.wake_generation = guard.wake_generation.wrapping_add(1);
        cvar.notify_one();
    }
}

impl Drop for CompressionWorker {
    fn drop(&mut self) {
        {
            let (lock, cvar) = &*self.state;
            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            guard.shutdown = true;
            cvar.notify_one();
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

fn should_stop(state: &(Mutex<State>, Condvar), pause_while_gaming: bool) -> (bool, bool) {
    let guard = state.0.lock().unwrap_or_else(|e| e.into_inner());
    (guard.shutdown, pause_while_gaming && guard.in_game)
}

fn wait_for(state: &(Mutex<State>, Condvar), timeout: Duration, last_gen: &mut u64) -> bool {
    let (lock, cvar) = state;
    let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    if guard.shutdown {
        return true;
    }
    if guard.wake_generation != *last_gen {
        *last_gen = guard.wake_generation;
        return false;
    }
    let (next, _) = cvar
        .wait_timeout(guard, timeout)
        .unwrap_or_else(|e| e.into_inner());
    guard = next;
    *last_gen = guard.wake_generation;
    guard.shutdown
}

fn run_loop(rules: Compression, adapter: u32, state: &(Mutex<State>, Condvar)) {
    let Some(db_path) = paths::library_db() else {
        warn!("compression: cannot find local app data folder; disabled");
        return;
    };
    let mut last_gen = 0;
    if wait_for(state, STARTUP_DELAY, &mut last_gen) {
        return;
    }

    let mut skipped: HashMap<String, SystemTime> = HashMap::new();
    let options = CompressOptions {
        codec: rules.codec,
        quality: rules.quality,
        adapter,
    };

    loop {
        let (shutdown, paused) = should_stop(state, rules.pause_while_gaming);
        if shutdown {
            return;
        }
        if !paused {
            match Library::open(&db_path) {
                Ok(library) => {
                    if run_pass(&library, &rules, options, state, &mut skipped) {
                        // Target hardware codec unavailable on this GPU: stay
                        // idle until config reload or shutdown.
                        loop {
                            if wait_for(state, SCAN_EVERY, &mut last_gen) {
                                return;
                            }
                        }
                    }
                }
                Err(e) => warn!("compression: cannot open library: {e}"),
            }
        }
        if wait_for(state, SCAN_EVERY, &mut last_gen) {
            return;
        }
    }
}

/// Runs one pass over eligible clips. Returns `true` if the target hardware
/// codec is unavailable on this GPU and no further passes should run.
fn run_pass(
    library: &Library,
    rules: &Compression,
    options: CompressOptions,
    state: &(Mutex<State>, Condvar),
    skipped: &mut HashMap<String, SystemTime>,
) -> bool {
    let candidates = match library.compression_candidates(rules, Timestamp::now()) {
        Ok(list) => list,
        Err(e) => {
            warn!("compression: cannot list clips: {e}");
            return false;
        }
    };
    if candidates.is_empty() {
        return false;
    }
    debug!(
        count = candidates.len(),
        codec = rules.codec.as_str(),
        "compression: scanning eligible clips"
    );

    for clip in candidates {
        let (shutdown, paused) = should_stop(state, rules.pause_while_gaming);
        if shutdown || paused {
            debug!("compression: pausing pass (shutdown={shutdown}, paused={paused})");
            return false;
        }
        let Ok(meta) = fs::metadata(&clip.path) else {
            continue;
        };
        let mtime = meta.modified().ok();
        if let (Some(prev), Some(curr)) = (skipped.get(&clip.sidecar.id), mtime)
            && *prev == curr
        {
            continue;
        }

        match compress(&clip.path, options) {
            Ok(CompressOutcome::Compressed {
                old_bytes,
                new_bytes,
                codec,
                hdr,
            }) => {
                skipped.remove(&clip.sidecar.id);
                let saved = old_bytes.saturating_sub(new_bytes);
                let pct = if old_bytes > 0 {
                    (saved as f64 / old_bytes as f64) * 100.0
                } else {
                    0.0
                };
                if let Err(e) = library.record_compressed(&clip, codec.as_str(), hdr) {
                    warn!(
                        "compression: re-encoded {} but could not update sidecar: {e}",
                        clip.path.display()
                    );
                } else {
                    info!(
                        clip = %clip.path.display(),
                        codec = codec.as_str(),
                        saved_mb = format_args!("{:.1}", saved as f64 / 1_000_000.0),
                        saved_pct = format_args!("{pct:.0}%"),
                        "compression: compressed clip"
                    );
                }
            }
            Ok(CompressOutcome::NotSmaller {
                old_bytes,
                new_bytes,
            }) => {
                debug!(
                    clip = %clip.path.display(),
                    old_bytes,
                    new_bytes,
                    "compression: output not smaller, keeping original"
                );
                if let Some(curr) = mtime {
                    skipped.insert(clip.sidecar.id.clone(), curr);
                }
            }
            Err(ExportError::CodecUnavailable(codec)) => {
                warn!(
                    "compression: {} hardware encoding is unavailable on this GPU; disabling background compression until config reload",
                    codec.as_str()
                );
                return true;
            }
            Err(e) => {
                warn!("compression: failed for {}: {e}", clip.path.display());
                if let Some(curr) = mtime {
                    skipped.insert(clip.sidecar.id.clone(), curr);
                }
            }
        }
    }
    false
}
