//! The running pipeline on Windows: one `encode-video` thread (capture → NV12 →
//! hardware encoder, at a constant frame rate) and one `capture-audio-*`
//! thread per audio source (WASAPI → AAC), each pushing its packets into its
//! own replay buffer. [`Pipeline::save`] cuts the buffers under short locks
//! and remuxes the clip on the calling thread.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rsmpeg::avcodec::AVCodecParameters;
use rsmpeg::ffi::AVRational;
use spool_audio::decode::mix_tracks;
#[cfg(test)]
use spool_audio::decode::read_tracks;
use spool_audio::process_loopback::{
    ProcessLoopback, ProcessLoopbackMode, find_process_id_by_name,
};
use spool_audio::wasapi::{AudioError, Endpoint, Samples, WasapiSource, qpc_100ns};
use spool_buffer::disk::{DiskBuffer, DiskBufferConfig};
use spool_buffer::{Packet, ReplayBuffer};
use spool_capture::{CaptureError, Target, find_window, open, wgc};
use spool_encode::aac::AacEncoder;
use spool_encode::ffmpeg::{EncodeError, EncodedPacket, VideoEncoder};
use spool_gpu::d3d11::{GpuError, create_device};
use spool_gpu::screenshot::{Snapshot, snapshot};
use spool_mux::mp4::{self, FragmentedWriter, MuxError, StreamSpec};
use thiserror::Error;
use tracing::{info, warn};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW,
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateWaitableTimerExW, GetCurrentThread, INFINITE,
    SetThreadPriority, SetWaitableTimer, THREAD_MODE_BACKGROUND_BEGIN, THREAD_MODE_BACKGROUND_END,
    THREAD_PRIORITY_BELOW_NORMAL, TIMER_ALL_ACCESS, WaitForSingleObject,
};
use windows::core::{HSTRING, PCWSTR, w};

pub use spool_audio::process_loopback::{
    ProcessLoopback as AudioProcessLoopback, ProcessLoopbackMode as AudioProcessLoopbackMode,
};
pub use spool_audio::wasapi::Endpoint as AudioSource;
pub use spool_capture::Backend as CaptureBackend;
pub use spool_encode::ffmpeg::{ColorPipeline, RateControl, Settings as VideoSettings, VideoCodec};

/// Whether this system supports window capture (Windows.Graphics.Capture,
/// Windows 10 1903+).
pub fn supports_window_capture() -> bool {
    wgc::is_supported()
}

use crate::{HNS, TimeBase, audio_clip, rescale};

/// How long an audio thread waits for WASAPI before checking the stop flag.
const AUDIO_WAIT: Duration = Duration::from_millis(20);
/// Delay between attempts to reopen a lost audio device.
const AUDIO_RETRY: Duration = Duration::from_secs(1);
/// How often to look for the game window while it is not captured.
const WINDOW_SEARCH: Duration = Duration::from_secs(1);
/// How often to re-check `pause` while capture is paused for an excluded app.
const PAUSE_POLL: Duration = Duration::from_millis(50);
/// Bounded packet queue between the encode threads and `record-mux` (BUF-05).
const RECORDER_QUEUE: usize = 512;
/// Free space a clip needs on top of its packets: the MP4 index and the
/// mixed audio track (BUF-10).
const CLIP_HEADROOM: u64 = 64 << 20;
/// Free space a manual recording needs to start: its size is unknown, so a
/// few minutes at a high bitrate (BUF-10).
const RECORDING_HEADROOM: u64 = 1 << 30;

#[derive(Debug, Error)]
pub enum PipelineError {
    #[error(transparent)]
    Gpu(#[from] GpuError),
    #[error(transparent)]
    Capture(#[from] CaptureError),
    #[error(transparent)]
    Encode(#[from] EncodeError),
    #[error(transparent)]
    Audio(#[from] AudioError),
    #[error(transparent)]
    Mux(#[from] MuxError),
    #[error("nothing to save yet: the replay buffer is still empty")]
    Empty,
    #[error("nothing to capture yet: the game is not running, or the capture has just started")]
    NothingCaptured,
    #[error("a recording is already in progress")]
    AlreadyRecording,
    #[error("no recording is in progress")]
    NotRecording,
    #[error(
        "not enough disk space in {dir}: {needed} MB needed, {free} MB free. Free up space or choose another clips folder"
    )]
    DiskFull {
        dir: PathBuf,
        needed: u64,
        free: u64,
    },
    #[error("cannot start the {name} thread: {source}")]
    Spawn {
        name: String,
        source: std::io::Error,
    },
    #[error("the {0} thread stopped unexpectedly")]
    Thread(String),
    #[error("disk replay buffer failed: {0}")]
    DiskBuffer(#[from] std::io::Error),
}

/// One audio track to capture: endpoint type, optional WASAPI device ID,
/// optional per-application process loopback (AUD-04), optional sidecar label
/// (AUD-03) and linear gain (AUD-06).
#[derive(Clone, Debug, PartialEq)]
pub struct AudioInput {
    pub endpoint: AudioSource,
    /// WASAPI endpoint ID; `None` uses Windows' default console device.
    pub device_id: Option<String>,
    /// Optional WASAPI Process Loopback filter (AUD-04).
    pub process_loopback: Option<ProcessLoopback>,
    /// Optional sidecar track label override (e.g. `"game audio"`, `"voice chat"`).
    pub label: Option<String>,
    /// Linear gain applied to this track's samples (`1.0` = 100%, `0.0`..=`2.0`).
    pub volume: f32,
}

impl AudioInput {
    /// Human-readable label stored in the clip sidecar.
    pub fn track_label(&self) -> &str {
        self.label
            .as_deref()
            .unwrap_or_else(|| self.endpoint.name())
    }
}

/// Disk-backed rolling replay buffer options (BUF-06).
#[derive(Clone, Debug)]
pub struct DiskBufferOptions {
    /// Directory where per-session rolling segment files are stored.
    pub dir: PathBuf,
    /// Maximum total bytes kept on disk across all segments.
    pub max_bytes: u64,
    /// Target duration of each rolling segment file.
    pub segment_duration: Duration,
}

#[derive(Clone, Debug)]
pub struct Config {
    /// Executable name of the game whose window is captured (CAP-02); `None`:
    /// the configured monitor (or primary monitor).
    pub window: Option<String>,
    /// Monitor device name (e.g. `\\.\DISPLAY2`) when capturing a monitor
    /// (CAP-09); `None`: the primary monitor.
    pub monitor: Option<String>,
    pub backend: CaptureBackend,
    /// Include the mouse cursor in the capture (CAP-08).
    pub cursor: bool,
    /// DXGI adapter index: the GPU that captures and encodes.
    pub adapter: u32,
    pub video: VideoSettings,
    /// Lower bound between two captured frames, passed to WGC (Windows 11
    /// 24H2+); `None` matches it to the refresh rate of the captured display
    /// and the frame rate ([`wgc::update_interval`]).
    pub min_update_interval: Option<Duration>,
    /// One AAC track per source, in this order.
    pub audio: Vec<AudioInput>,
    /// AAC bitrate of each audio track, in bits per second.
    pub audio_bitrate: i64,
    /// Length of the replay buffer (BUF-01).
    pub buffer: Duration,
    /// Memory cap of the video buffer: it wins over `buffer`.
    pub max_buffer_bytes: usize,
    /// When `Some`, store the replay buffer in rolling segment files on disk
    /// instead of RAM (BUF-06: 30 min → 2 h rewind).
    pub disk_buffer: Option<DiskBufferOptions>,
    /// When `true` on monitor capture, neither capture nor encode frames
    /// (GAME-05: excluded application in the foreground).
    pub pause: Option<Arc<AtomicBool>>,
    /// When `true` (on monitor or window capture), neither capture nor encode
    /// frames (BUF-09: lock screen, minimized game, inactivity).
    pub auto_pause: Option<Arc<AtomicBool>>,
    /// When `true`, the microphone track records silence (AUD-05).
    pub mic_muted: Option<Arc<AtomicBool>>,
}

/// Where encode threads push replay-buffer packets (in-RAM or rolling disk).
#[derive(Clone)]
enum PacketSink {
    Ram(Arc<Mutex<ReplayBuffer>>),
    Disk(Arc<DiskBuffer>),
}

/// One track: its encoder's stream parameters and its in-RAM replay buffer
/// (when not using a disk-backed buffer).
struct Track {
    parameters: AVCodecParameters,
    time_base: AVRational,
    buffer: Option<Arc<Mutex<ReplayBuffer>>>,
}

impl Track {
    fn time_base(&self) -> TimeBase {
        (self.time_base.num, self.time_base.den)
    }
}

/// Stream parameters a thread hands back once its encoder is open.
struct Opened {
    parameters: AVCodecParameters,
    time_base: AVRational,
}

/// Non-blocking tap that forwards encoded packets to the manual recorder
/// thread while a recording is active (BUF-05).
struct RecorderTap {
    active: AtomicBool,
    dropped: AtomicU64,
    sender: Mutex<Option<SyncSender<(usize, Packet)>>>,
}

impl RecorderTap {
    fn new() -> Self {
        Self {
            active: AtomicBool::new(false),
            dropped: AtomicU64::new(0),
            sender: Mutex::new(None),
        }
    }

    fn send_encoded(&self, stream: usize, p: &EncodedPacket<'_>) {
        if !self.active.load(Ordering::Relaxed) {
            return;
        }
        if let Some(tx) = lock(&self.sender).as_ref() {
            let packet = Packet {
                pts: p.pts,
                dts: p.dts,
                duration: p.duration,
                keyframe: p.keyframe,
                data: p.data.into(),
            };
            if let Err(mpsc::TrySendError::Full(_)) = tx.try_send((stream, packet)) {
                self.dropped.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

/// The running capture → encode → buffer pipeline. Dropping it stops it.
pub struct Pipeline {
    stop: Arc<AtomicBool>,
    skipped: Arc<AtomicU64>,
    duplicated: Arc<AtomicU64>,
    encoded: Arc<AtomicU64>,
    /// Gaps in the captured audio, every track together (BUF-11).
    audio_gaps: Arc<AtomicU64>,
    video: Option<Track>,
    audio: Vec<Track>,
    /// Shared disk-backed rolling buffer when `Config::disk_buffer` is set (BUF-06).
    disk_buffer: Option<Arc<DiskBuffer>>,
    threads: Vec<(String, JoinHandle<Result<(), PipelineError>>)>,
    /// Screenshot requests to the `encode-video` thread (LIB-09).
    shots: Sender<ShotReply>,
    /// Manual recording tap and muxing thread (BUF-05).
    tap: Arc<RecorderTap>,
    recording: Option<RecordingHandle>,
    /// AAC bitrate of the audio tracks, the mix track's too.
    audio_bitrate: i64,
    /// The shared clock's sample 0, in 100 ns QPC units.
    origin: i64,
    /// Moments marked with [`Pipeline::mark`] still in the buffer, in 100 ns
    /// since `origin` (BUF-07).
    markers: Mutex<Vec<i64>>,
    /// Moments marked while a manual recording is active, in 100 ns since
    /// `origin` (BUF-07): kept for the whole recording, not capped to the
    /// replay buffer's length.
    recording_markers: Mutex<Vec<i64>>,
}

/// Where the `encode-video` thread answers a screenshot request.
type ShotReply = SyncSender<Result<Snapshot, PipelineError>>;

/// Result of the `record-mux` thread: duration and first video keyframe's
/// timestamp in 100 ns QPC units since pipeline origin.
type RecordingHandle = JoinHandle<Result<(Duration, Option<i64>), MuxError>>;

impl Pipeline {
    /// Starts every thread and returns once all encoders are open, or with
    /// the first error (the threads already started are stopped).
    pub fn start(config: &Config) -> Result<Self, PipelineError> {
        let origin = qpc_100ns();
        let (shots, shot_requests) = mpsc::channel();
        let tap = Arc::new(RecorderTap::new());
        let mut pipeline = Self {
            stop: Arc::new(AtomicBool::new(false)),
            skipped: Arc::new(AtomicU64::new(0)),
            duplicated: Arc::new(AtomicU64::new(0)),
            encoded: Arc::new(AtomicU64::new(0)),
            audio_gaps: Arc::new(AtomicU64::new(0)),
            video: None,
            audio: Vec::new(),
            disk_buffer: None,
            threads: Vec::new(),
            shots,
            tap,
            recording: None,
            audio_bitrate: config.audio_bitrate,
            origin,
            markers: Mutex::new(Vec::new()),
            recording_markers: Mutex::new(Vec::new()),
        };

        let ticks = rescale(millis(config.buffer), (1, 1000), (1, fps(&config.video)));
        let disk = if let Some(opts) = &config.disk_buffer {
            DiskBuffer::cleanup_stale_sessions(&opts.dir);
            let segment_ticks = rescale(
                millis(opts.segment_duration),
                (1, 1000),
                (1, fps(&config.video)),
            );
            let disk = Arc::new(DiskBuffer::open(DiskBufferConfig {
                dir: opts.dir.clone(),
                max_ticks: ticks,
                segment_ticks,
                max_bytes: opts.max_bytes,
                audio_tracks: config.audio.len(),
            })?);
            info!(
                "buffer: disk-backed rolling segments in {} (up to {} s, {} MB)",
                opts.dir.display(),
                config.buffer.as_secs(),
                opts.max_bytes >> 20
            );
            Some(disk)
        } else {
            None
        };
        pipeline.disk_buffer = disk.clone();

        let (video_ram, video_sink) = match &disk {
            Some(d) => (None, PacketSink::Disk(Arc::clone(d))),
            None => {
                let buf = Arc::new(Mutex::new(ReplayBuffer::new(
                    ticks,
                    config.max_buffer_bytes,
                )));
                (Some(Arc::clone(&buf)), PacketSink::Ram(buf))
            }
        };
        let opened = pipeline.spawn("encode-video".into(), {
            let config = config.clone();
            let stop = Arc::clone(&pipeline.stop);
            let tap = Arc::clone(&pipeline.tap);
            let counters = Counters {
                skipped: Arc::clone(&pipeline.skipped),
                duplicated: Arc::clone(&pipeline.duplicated),
                encoded: Arc::clone(&pipeline.encoded),
            };
            move |ready| {
                run_video(
                    &config,
                    origin,
                    &video_sink,
                    &tap,
                    &stop,
                    &counters,
                    &shot_requests,
                    ready,
                )
            }
        })?;
        pipeline.video = Some(Track {
            parameters: opened.parameters,
            time_base: opened.time_base,
            buffer: video_ram,
        });

        for (index, input) in config.audio.iter().enumerate() {
            let endpoint = input.endpoint;
            let device_id = input.device_id.clone();
            let process_loopback = input.process_loopback.clone();
            let volume = input.volume;
            let samples = rescale(millis(config.buffer), (1, 1000), (1, 48_000));
            let (audio_ram, audio_sink) = match &disk {
                Some(d) => (None, PacketSink::Disk(Arc::clone(d))),
                None => {
                    // ponytail: no byte cap, 160 kb/s is ~1.2 MB a minute.
                    let buf = Arc::new(Mutex::new(ReplayBuffer::new(samples, usize::MAX)));
                    (Some(Arc::clone(&buf)), PacketSink::Ram(buf))
                }
            };
            let name = format!("capture-audio-{}", input.track_label().replace(' ', "-"));
            let stream_index = index + 1;
            let opened = pipeline.spawn(name, {
                let (stop, tap, gaps) = (
                    Arc::clone(&pipeline.stop),
                    Arc::clone(&pipeline.tap),
                    Arc::clone(&pipeline.audio_gaps),
                );
                // Only the microphone obeys the mute hotkey (AUD-05).
                let muted = config
                    .mic_muted
                    .clone()
                    .filter(|_| endpoint == AudioSource::Microphone);
                let bitrate = config.audio_bitrate;
                move |ready| {
                    run_audio(
                        endpoint,
                        device_id.as_deref(),
                        process_loopback.as_ref(),
                        volume,
                        origin,
                        bitrate,
                        &audio_sink,
                        &tap,
                        stream_index,
                        &stop,
                        &gaps,
                        muted.as_deref(),
                        ready,
                    )
                }
            })?;
            pipeline.audio.push(Track {
                parameters: opened.parameters,
                time_base: opened.time_base,
                buffer: audio_ram,
            });
        }
        Ok(pipeline)
    }

    /// Starts streaming encoded packets to a crash-safe fragmented MP4 at
    /// `path` (BUF-05). Returns once the file header is written.
    pub fn start_recording(&mut self, path: &Path) -> Result<(), PipelineError> {
        if self.recording.is_some() {
            return Err(PipelineError::AlreadyRecording);
        }
        ensure_space(path, RECORDING_HEADROOM)?;
        let video = self.video.as_ref().ok_or(PipelineError::Empty)?;
        let mut streams = Vec::with_capacity(1 + self.audio.len());
        let mut time_bases = Vec::with_capacity(1 + self.audio.len());
        streams.push(StreamSpec {
            parameters: video.parameters.clone(),
            time_base: video.time_base,
        });
        time_bases.push(video.time_base());
        for track in &self.audio {
            streams.push(StreamSpec {
                parameters: track.parameters.clone(),
                time_base: track.time_base,
            });
            time_bases.push(track.time_base());
        }
        let writer = FragmentedWriter::open(path, &streams)?;
        let (tx, rx) = mpsc::sync_channel(RECORDER_QUEUE);
        let handle = thread::Builder::new()
            .name("record-mux".into())
            .spawn(move || run_recorder(writer, time_bases, rx))
            .map_err(|source| PipelineError::Spawn {
                name: "record-mux".into(),
                source,
            })?;
        *lock(&self.tap.sender) = Some(tx);
        lock(&self.recording_markers).clear();
        self.tap.dropped.store(0, Ordering::Relaxed);
        self.tap.active.store(true, Ordering::Relaxed);
        self.recording = Some(handle);
        Ok(())
    }

    /// Stops the active manual recording, finishes the fragmented MP4 and
    /// returns its duration and the moments marked in it (BUF-05, BUF-07).
    pub fn stop_recording(&mut self) -> Result<(Duration, Vec<Duration>), PipelineError> {
        let handle = self.recording.take().ok_or(PipelineError::NotRecording)?;
        self.tap.active.store(false, Ordering::Relaxed);
        *lock(&self.tap.sender) = None;
        // Kept until the next recording starts, for the status (BUF-11).
        let dropped = self.tap.dropped.load(Ordering::Relaxed);
        if dropped > 0 {
            warn!("manual recording dropped {dropped} packets (disk could not keep up)");
        }
        let (duration, origin_hns) = handle
            .join()
            .map_err(|_| PipelineError::Thread("record-mux".into()))??;
        let recorded = std::mem::take(&mut *lock(&self.recording_markers));
        let markers = match origin_hns {
            Some(start) => {
                let end = start
                    .saturating_add(i64::try_from(duration.as_nanos() / 100).unwrap_or(i64::MAX));
                markers_in(&recorded, start..end)
            }
            None => Vec::new(),
        };
        Ok((duration, markers))
    }

    /// Whether a manual recording is currently in progress.
    pub fn is_recording(&self) -> bool {
        self.recording.is_some()
    }

    /// Saves the last `length` of every track to the MP4 at `path` (BUF-02),
    /// on the calling thread; the capture threads are only held for the time
    /// it takes to copy packet references. Returns the clip's length, which
    /// starts on the keyframe at or before the requested start, or on the
    /// oldest one if the buffer is shorter, and the moments marked in it
    /// (BUF-07), from its start.
    pub fn save(
        &self,
        path: &Path,
        length: Duration,
    ) -> Result<(Duration, Vec<Duration>), PipelineError> {
        self.save_range(path, Duration::ZERO, length)
    }

    /// Saves `length` of every track ending `ago` before the newest buffered
    /// frame (BUF-06 Steam-style rewind). Works on both RAM and disk-backed
    /// replay buffers.
    pub fn save_range(
        &self,
        path: &Path,
        ago: Duration,
        length: Duration,
    ) -> Result<(Duration, Vec<Duration>), PipelineError> {
        let video = self.video.as_ref().ok_or(PipelineError::Empty)?;
        let vtb = video.time_base();
        let ago_ticks = rescale(millis(ago), (1, 1000), vtb);
        let length_ticks = rescale(millis(length), (1, 1000), vtb);

        let (packets, audio): (Vec<Packet>, Vec<(Vec<Packet>, i64)>) =
            if let Some(disk) = &self.disk_buffer {
                let mut origins = Vec::with_capacity(self.audio.len());
                let clip = disk.read_range(ago_ticks, length_ticks, |v_start, v_end| {
                    self.audio
                        .iter()
                        .map(|track| {
                            let tb = track.time_base();
                            let a_start = rescale(v_start, vtb, tb);
                            let a_end = rescale(v_end, vtb, tb);
                            origins.push(a_start);
                            (a_start, a_end)
                        })
                        .collect()
                })?;
                let audio = clip.audio.into_iter().zip(origins).collect();
                (clip.video, audio)
            } else {
                let vbuf = video.buffer.as_ref().ok_or(PipelineError::Empty)?;
                let packets = lock(vbuf).clip_range(ago_ticks, length_ticks);
                let (Some(first), Some(last)) = (packets.first(), packets.last()) else {
                    return Err(PipelineError::Empty);
                };
                let span = first.pts..last.dts + last.duration;
                let audio = self
                    .audio
                    .iter()
                    .map(|track| {
                        let tb = track.time_base();
                        let span = rescale(span.start, vtb, tb)..rescale(span.end, vtb, tb);
                        let pkts = track
                            .buffer
                            .as_ref()
                            .map(|b| audio_clip(&lock(b), span.clone()))
                            .unwrap_or_default();
                        (pkts, span.start)
                    })
                    .collect();
                (packets, audio)
            };

        let (Some(first), Some(last)) = (packets.first(), packets.last()) else {
            return Err(PipelineError::Empty);
        };
        let span = first.pts..last.dts + last.duration;
        let markers = markers_in(
            &lock(&self.markers),
            rescale(span.start, vtb, HNS)..rescale(span.end, vtb, HNS),
        );
        let bytes = |packets: &[Packet]| packets.iter().map(|p| p.data.len() as u64).sum::<u64>();
        let needed = bytes(&packets) + audio.iter().map(|(p, _)| bytes(p)).sum::<u64>();
        ensure_space(path, needed + CLIP_HEADROOM)?;

        // Lower CPU and disk I/O priority while mixing/muxing so clip saves do
        // not contend with the running game or capture threads (after releasing
        // the buffer locks to avoid priority inversion).
        let _bg = BackgroundPriorityGuard::enter();

        let sources: Vec<mp4::Track<'_>> = self
            .audio
            .iter()
            .zip(&audio)
            .map(|(track, (packets, origin))| mp4::Track {
                parameters: &track.parameters,
                time_base: track.time_base,
                packets,
                origin: *origin,
            })
            .collect();
        // ADR-0024: with several sources, players play the mix, first.
        let mixed = match sources.as_slice() {
            [first, _, ..] => Some((mix(path, &sources, self.audio_bitrate)?, first)),
            _ => None,
        };
        let mut tracks = vec![mp4::Track {
            parameters: &video.parameters,
            time_base: video.time_base,
            packets: &packets,
            origin: first.dts,
        }];
        if let Some((packets, first)) = &mixed {
            tracks.push(mp4::Track { packets, ..**first });
        }
        tracks.extend(sources.iter().map(|t| mp4::Track { ..*t }));
        mp4::write(path, &tracks)?;
        let length = rescale(span.end - span.start, vtb, HNS);
        Ok((Duration::from_nanos(length.max(0) as u64 * 100), markers))
    }

    /// Marks this moment (BUF-07): a clip saved while it is still in the
    /// buffer lists it, and an active manual recording keeps every mark placed
    /// during it. Markers older than the buffer are forgotten from the buffer.
    pub fn mark(&self) {
        let now = qpc_100ns() - self.origin;
        let (kept, _) = self.video_buffer();
        let oldest = now - i64::try_from(kept.as_nanos() / 100).unwrap_or(i64::MAX);
        let mut markers = lock(&self.markers);
        markers.retain(|&m| m >= oldest);
        markers.push(now);
        if self.tap.active.load(Ordering::Relaxed) {
            lock(&self.recording_markers).push(now);
        }
    }

    /// Saves the frame being encoded to the PNG at `path` (LIB-09), at the
    /// size it was captured, and returns that size. The `encode-video` thread
    /// only queues a GPU copy; reading it and the PNG run on the calling thread.
    pub fn screenshot(&self, path: &Path) -> Result<(u32, u32), PipelineError> {
        let stopped = || PipelineError::Thread("encode-video".into());
        let (reply, answer) = mpsc::sync_channel(1);
        self.shots.send(reply).map_err(|_| stopped())?;
        let image = answer.recv().map_err(|_| stopped())??.read()?;
        image.save_png(path)?;
        Ok((image.width, image.height))
    }

    /// Video frames dropped because the encode thread fell behind.
    pub fn skipped_frames(&self) -> u64 {
        self.skipped.load(Ordering::Relaxed)
    }

    /// Video frames encoded again because capture brought no new one in time:
    /// the clip shows them as stutters.
    pub fn duplicated_frames(&self) -> u64 {
        self.duplicated.load(Ordering::Relaxed)
    }

    /// Video frames handed to the encoder, duplicates included.
    pub fn encoded_frames(&self) -> u64 {
        self.encoded.load(Ordering::Relaxed)
    }

    /// The video codec actually opened by the encoder (may differ from the
    /// requested codec if HEVC/AV1 fell back to H.264 on this GPU).
    pub fn video_codec(&self) -> VideoCodec {
        match self.video.as_ref().map(|v| v.parameters.codec_id) {
            Some(rsmpeg::ffi::AV_CODEC_ID_HEVC) => VideoCodec::Hevc,
            Some(rsmpeg::ffi::AV_CODEC_ID_AV1) => VideoCodec::Av1,
            _ => VideoCodec::H264,
        }
    }

    /// True when the active encoder is outputting 10-bit HDR (BT.2020 PQ, CAP-06).
    pub fn video_is_hdr(&self) -> bool {
        self.video
            .as_ref()
            .is_some_and(|v| v.parameters.color_trc == rsmpeg::ffi::AVCOL_TRC_SMPTE2084)
    }

    /// Packets the current or last manual recording dropped because the
    /// disk could not keep up (BUF-11).
    pub fn recording_dropped_packets(&self) -> u64 {
        self.tap.dropped.load(Ordering::Relaxed)
    }

    /// Gaps in the captured audio, every track together: discontinuities,
    /// holes filled with silence, lost devices (BUF-11).
    pub fn audio_discontinuities(&self) -> u64 {
        self.audio_gaps.load(Ordering::Relaxed)
    }

    /// The names of the pipeline threads that stopped while the pipeline
    /// runs: their track no longer records (BUF-11).
    pub fn stopped_threads(&self) -> Vec<String> {
        let recorder = self
            .recording
            .as_ref()
            .filter(|handle| handle.is_finished())
            .map(|_| "record-mux".to_owned());
        self.threads
            .iter()
            .filter(|(_, handle)| handle.is_finished())
            .map(|(name, _)| name.clone())
            .chain(recorder)
            .collect()
    }

    /// Length and size in bytes of the video in the replay buffer (RAM or disk).
    pub fn video_buffer(&self) -> (Duration, usize) {
        let Some(video) = &self.video else {
            return (Duration::ZERO, 0);
        };
        if let Some(disk) = &self.disk_buffer {
            let length = rescale(disk.duration(), video.time_base(), HNS);
            return (
                Duration::from_nanos(length.max(0) as u64 * 100),
                usize::try_from(disk.bytes()).unwrap_or(usize::MAX),
            );
        }
        let Some(buf) = &video.buffer else {
            return (Duration::ZERO, 0);
        };
        let buffer = lock(buf);
        let length = rescale(buffer.duration(), video.time_base(), HNS);
        (
            Duration::from_nanos(length.max(0) as u64 * 100),
            buffer.bytes(),
        )
    }

    /// Stops every thread; returns the first error one of them stopped on.
    pub fn stop(mut self) -> Result<(), PipelineError> {
        self.shutdown()
    }

    fn shutdown(&mut self) -> Result<(), PipelineError> {
        if self.recording.is_some()
            && let Err(e) = self.stop_recording()
        {
            warn!("manual recording stopped with an error: {e}");
        }
        self.stop.store(true, Ordering::Relaxed);
        let mut first = Ok(());
        for (name, handle) in self.threads.drain(..) {
            let result = handle.join().unwrap_or(Err(PipelineError::Thread(name)));
            if first.is_ok() {
                first = result;
            }
        }
        first
    }

    /// Starts `run` on a thread called `name` and waits for it to send its
    /// stream parameters; if it stops first, returns its error.
    fn spawn(
        &mut self,
        name: String,
        run: impl FnOnce(&Sender<Opened>) -> Result<(), PipelineError> + Send + 'static,
    ) -> Result<Opened, PipelineError> {
        let (ready, opened) = mpsc::channel();
        let handle = thread::Builder::new()
            .name(name.clone())
            .spawn(move || run(&ready))
            .map_err(|source| PipelineError::Spawn {
                name: name.clone(),
                source,
            })?;
        match opened.recv() {
            Ok(opened) => {
                self.threads.push((name, handle));
                Ok(opened)
            }
            Err(_) => match handle.join() {
                Ok(Err(e)) => Err(e),
                _ => Err(PipelineError::Thread(name)),
            },
        }
    }
}

impl Drop for Pipeline {
    fn drop(&mut self) {
        if let Err(e) = self.shutdown() {
            warn!("pipeline stopped on an error: {e}");
        }
    }
}

/// The mix track of a clip ([ADR-0024](../../docs/adr/0024-mix-track.md)):
/// the audio `tracks`, sharing one origin, written to an audio-only MP4 next
/// to `path`, decoded by Media Foundation, summed and encoded again on their
/// timeline.
fn mix(path: &Path, tracks: &[mp4::Track<'_>], bitrate: i64) -> Result<Vec<Packet>, PipelineError> {
    let origin = tracks.first().map_or(0, |t| t.origin);
    let mut temp = path.as_os_str().to_owned();
    temp.push(".mix.mp4");
    let temp = PathBuf::from(temp);
    let sum = mp4::write_scratch(&temp, tracks)
        .map_err(PipelineError::from)
        .and_then(|()| mix_tracks(&temp).map_err(|e| AudioError::from(e).into()));
    let _ = std::fs::remove_file(&temp);
    let sum = sum?;

    let length = sum.len();
    let mut packets = Vec::new();
    // Neither the encoder's priming nor the padding of its last frame.
    let span = 0..length as i64;
    let mut keep = |p: EncodedPacket<'_>| {
        if span.contains(&p.pts) {
            packets.push(Packet {
                pts: p.pts + origin,
                dts: p.dts + origin,
                duration: p.duration,
                keyframe: p.keyframe,
                data: p.data.into(),
            });
        }
    };
    let mut encoder = AacEncoder::new(bitrate)?;
    encoder.encode(&sum, &mut keep)?;
    encoder.finish(&mut keep)?;
    Ok(packets)
}

/// What the `encode-video` thread reports.
struct Counters {
    skipped: Arc<AtomicU64>,
    duplicated: Arc<AtomicU64>,
    encoded: Arc<AtomicU64>,
}

/// The `encode-video` thread: owns the device's immediate context, so the
/// capture copy, the NV12 conversion and the encoder all run here.
#[allow(clippy::too_many_arguments)]
fn run_video(
    config: &Config,
    origin: i64,
    buffer: &PacketSink,
    tap: &RecorderTap,
    stop: &AtomicBool,
    counters: &Counters,
    shots: &Receiver<ShotReply>,
    ready: &Sender<Opened>,
) -> Result<(), PipelineError> {
    let mut device = create_device(config.adapter)?;
    // WGC's capture rate: as set, or matched to the display and the frame rate.
    let interval = |target| {
        config.min_update_interval.or_else(|| {
            let hz = wgc::refresh_rate(target)?;
            let interval = wgc::update_interval(hz, config.video.fps);
            info!("capture: a frame every {interval:?} or more, on a {hz} Hz display");
            Some(interval)
        })
    };
    // CAP-06: only capture/encode HDR FP16 → P010 when HDR is requested,
    // WGC is used, and the target display actually has HDR active in Windows.
    let resolve_monitor_target = || {
        config
            .monitor
            .as_deref()
            .and_then(|name| {
                let found = spool_capture::find_monitor(name);
                if found.is_none() {
                    warn!("monitor \"{name}\" not found: falling back to the primary monitor");
                }
                found.map(Target::Monitor)
            })
            .unwrap_or(Target::PrimaryMonitor)
    };
    let hdr_capture =
        if config.video.color == ColorPipeline::Hdr && config.backend != CaptureBackend::Dxgi {
            let display_hdr = match &config.window {
                None => {
                    let target = resolve_monitor_target();
                    let name = wgc::monitor_name(target);
                    spool_gpu::adapters::display_is_hdr(name.as_deref())
                }
                Some(_) => spool_gpu::adapters::adapters()
                    .ok()
                    .is_some_and(|list| list.iter().flat_map(|a| &a.displays).any(|d| d.hdr)),
            };
            if !display_hdr {
                info!("HDR capture requested, but the display is in SDR mode; capturing SDR");
            }
            display_hdr
        } else {
            false
        };
    let effective_video = VideoSettings {
        color: if hdr_capture {
            ColorPipeline::Hdr
        } else {
            ColorPipeline::Sdr
        },
        ..config.video
    };
    let open_initial_source =
        |device: &_| -> Result<Option<Box<dyn spool_capture::VideoSource>>, PipelineError> {
            match &config.window {
                None => {
                    let target = resolve_monitor_target();
                    Ok(Some(open(
                        device,
                        target,
                        config.backend,
                        interval(target),
                        config.cursor,
                        hdr_capture,
                    )?))
                }
                // Opened once the game runs: fail now if it never could be.
                Some(_) if config.backend == CaptureBackend::Dxgi => {
                    Err(CaptureError::DxgiWindow.into())
                }
                Some(_) if !wgc::is_supported() => Err(CaptureError::Unsupported.into()),
                Some(_) => Ok(None),
            }
        };
    let mut source = open_initial_source(&device)?;
    let mut encoder = VideoEncoder::new(&device, &effective_video)?;
    let s = &effective_video;
    info!(
        "video: {} {}x{} at {} fps, {:?}{}",
        encoder.name(),
        s.width,
        s.height,
        s.fps,
        s.rate,
        if encoder.is_hdr() {
            ", HDR 10-bit PQ"
        } else {
            ""
        }
    );
    let _ = ready.send(Opened {
        parameters: encoder.parameters().clone(),
        time_base: encoder.time_base(),
    });

    // Register `encode-video` with MMCSS "Capture" and use a high-resolution
    // waitable timer so frame pacing is not quantized to the 15.625 ms tick.
    let _mmcss = MmcssGuard::register(w!("Capture"));
    let timer = HighResTimer::new();

    // Constant frame rate: tick `pts` is due at origin + pts / fps. A late
    // tick skips to the latest one due (explicit back-pressure, §3); a tick
    // with no new frame encodes the last one again.
    let tb = (1, fps(s));
    let elapsed = || qpc_100ns() - origin;
    let mut pts = rescale(elapsed(), HNS, tb) + 1;
    let mut texture = None;
    let mut searched: Option<Instant> = None;
    // A window that could not be captured: not tried again.
    let mut refused = None;
    let mut paused = false;
    while !stop.load(Ordering::Relaxed) {
        let excluded_pause = config.window.is_none()
            && config
                .pause
                .as_ref()
                .is_some_and(|flag| flag.load(Ordering::Relaxed));
        let auto_paused = config
            .auto_pause
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed));
        if excluded_pause || auto_paused {
            paused = true;
            texture = None;
            if let Ok(reply) = shots.try_recv() {
                let _ = reply.send(Err(PipelineError::NothingCaptured));
            }
            thread::sleep(PAUSE_POLL);
            continue;
        }
        if paused {
            paused = false;
            pts = rescale(elapsed(), HNS, tb) + 1;
        }
        let wait = rescale(pts, tb, HNS) - elapsed();
        if wait > 0 {
            if let Some(timer) = &timer {
                timer.sleep_100ns(wait);
            } else {
                thread::sleep(Duration::from_nanos(wait as u64 * 100));
            }
        }
        let due = rescale(elapsed(), HNS, tb);
        if due > pts {
            counters
                .skipped
                .fetch_add((due - pts) as u64, Ordering::Relaxed);
            pts = due;
        }
        // CAP-02: the game window is looked for while it is not captured,
        // that is while nothing is encoded.
        if let (None, Some(exe)) = (&source, &config.window)
            && searched.is_none_or(|at| at.elapsed() >= WINDOW_SEARCH)
        {
            searched = Some(Instant::now());
            if let Some(hwnd) = find_window(exe).filter(|&hwnd| Some(hwnd) != refused) {
                let target = Target::Window(hwnd);
                match open(
                    &device,
                    target,
                    config.backend,
                    interval(target),
                    config.cursor,
                    hdr_capture,
                ) {
                    Ok(opened) => {
                        info!("capturing the window of {exe}");
                        source = Some(opened);
                    }
                    Err(e) => {
                        warn!("cannot capture the window of {exe}: {e}");
                        refused = Some(hwnd);
                    }
                }
            }
        }
        let mut device_lost = false;
        match source.as_mut().map(|s| s.next_frame(Duration::ZERO)) {
            Some(Ok(Some(frame))) => texture = Some(frame.texture.clone()),
            Some(Ok(None)) if texture.is_some() => {
                counters.duplicated.fetch_add(1, Ordering::Relaxed);
            }
            Some(Err(CaptureError::Closed)) if config.window.is_some() => {
                info!("the game window closed: waiting for it to come back");
                (source, texture) = (None, None);
            }
            Some(Err(CaptureError::DeviceLost)) => {
                device_lost = true;
            }
            Some(Err(e)) => {
                // SAFETY: plain getter on a valid D3D11 device.
                if unsafe { device.GetDeviceRemovedReason() }.is_err() {
                    device_lost = true;
                } else {
                    return Err(e.into());
                }
            }
            Some(Ok(None)) | None => {}
        }
        // LIB-09: no allocation nor wait while nobody asks.
        if let Ok(reply) = shots.try_recv() {
            let shot = match &texture {
                Some(texture) if !device_lost => {
                    snapshot(&device, texture).map_err(PipelineError::from)
                }
                _ => Err(PipelineError::NothingCaptured),
            };
            let _ = reply.send(shot);
        }
        // Nothing captured yet: WGC sends the first frame right after start.
        if !device_lost && let Some(tex) = &texture {
            match encoder.encode(tex, pts, &mut |p| push(buffer, tap, 0, &p)) {
                Ok(()) => {
                    counters.encoded.fetch_add(1, Ordering::Relaxed);
                }
                Err(e) => {
                    // SAFETY: plain getter on a valid D3D11 device.
                    if unsafe { device.GetDeviceRemovedReason() }.is_err() {
                        device_lost = true;
                    } else {
                        return Err(e.into());
                    }
                }
            }
        }
        if device_lost {
            warn!("GPU device removed or reset: recreating D3D11 device, capture and encoder");
            drop(source.take());
            (texture, refused) = (None, None);
            loop {
                if stop.load(Ordering::Relaxed) {
                    return Ok(());
                }
                match create_device(config.adapter)
                    .map_err(PipelineError::from)
                    .and_then(|d| {
                        let enc = VideoEncoder::new(&d, &effective_video)?;
                        let src = open_initial_source(&d)?;
                        Ok((d, enc, src))
                    }) {
                    Ok((new_device, new_encoder, new_source)) => {
                        device = new_device;
                        encoder = new_encoder;
                        source = new_source;
                        pts = rescale(elapsed(), HNS, tb) + 1;
                        info!("GPU device recovered: capture and encoder restarted");
                        break;
                    }
                    Err(e) => {
                        warn!("GPU device recovery failed, retrying: {e}");
                        thread::sleep(AUDIO_RETRY);
                    }
                }
            }
            continue;
        }
        pts += 1;
    }
    Ok(())
}

/// A `capture-audio-*` thread: WASAPI (MMCSS "Pro Audio") → AAC → buffer.
fn open_audio_source(
    endpoint: Endpoint,
    device_id: Option<&str>,
    process_loopback: Option<&ProcessLoopback>,
    origin: i64,
) -> Result<Option<WasapiSource>, AudioError> {
    if let Some(target) = process_loopback {
        if let Some(pid) = find_process_id_by_name(&target.exe) {
            let verb = match target.mode {
                ProcessLoopbackMode::Include => "only",
                ProcessLoopbackMode::Exclude => "excluding",
            };
            let label = format!("{verb} {} (pid {pid})", target.exe);
            match WasapiSource::open_process_loopback(endpoint, pid, target.mode, label, origin) {
                Ok(source) => return Ok(Some(source)),
                Err(e) => {
                    warn!(
                        "{}: process loopback for {} failed ({e})",
                        endpoint.name(),
                        target.exe
                    );
                    if endpoint == Endpoint::Voice {
                        return Ok(None);
                    }
                }
            }
        } else {
            if endpoint == Endpoint::Voice {
                return Ok(None);
            }
            info!(
                "{}: {} is not running, capturing all system audio",
                endpoint.name(),
                target.exe
            );
        }
    }
    WasapiSource::open_device(endpoint, device_id, origin).map(Some)
}

/// A lost device (unplugged headset, new default device) or a voice-chat app
/// that has not started yet is reopened; the timeline goes on where it stopped,
/// the outage filled with silence.
#[allow(clippy::too_many_arguments)]
fn run_audio(
    endpoint: Endpoint,
    device_id: Option<&str>,
    process_loopback: Option<&ProcessLoopback>,
    volume: f32,
    origin: i64,
    bitrate: i64,
    buffer: &PacketSink,
    tap: &RecorderTap,
    stream_index: usize,
    stop: &AtomicBool,
    gaps: &AtomicU64,
    muted: Option<&AtomicBool>,
    ready: &Sender<Opened>,
) -> Result<(), PipelineError> {
    let mut encoder = AacEncoder::new(bitrate)?;
    let mut source = open_audio_source(endpoint, device_id, process_loopback, origin)?;
    if let Some(source) = &source {
        info!("{}: {}", endpoint.name(), source.name());
    } else if let Some(target) = process_loopback {
        info!(
            "{}: waiting for {} to start (recording silence until then)",
            endpoint.name(),
            target.exe
        );
    }
    let _ = ready.send(Opened {
        parameters: encoder.parameters().clone(),
        time_base: encoder.time_base(),
    });

    let tb = encoder.time_base();
    let tb = (tb.num, tb.den);
    // Samples handed to the encoder: the timeline's position.
    let mut written: i64 = 0;
    // Reusable scratch buffer for per-track gain (AUD-06): zero steady-state allocations.
    let mut scaled: Vec<[f32; spool_audio::CHANNELS]> = Vec::new();
    let unity = (volume - 1.0).abs() < 1e-6;
    while !stop.load(Ordering::Relaxed) {
        let Some(current) = &mut source else {
            // Keep the timeline advancing with silence while waiting for a
            // voice-chat app or disconnected device to come back.
            let target_samples = rescale((qpc_100ns() - origin).max(0), HNS, tb);
            let missing = target_samples.saturating_sub(written);
            if missing > 0 {
                let count = usize::try_from(missing).unwrap_or(0);
                if count > 0 {
                    let out = &mut |p: EncodedPacket<'_>| push(buffer, tap, stream_index, &p);
                    encoder.encode_silence(count, out)?;
                    written += count as i64;
                }
            }
            // Sample `written` is due at this instant: a new timeline from
            // there continues the old one.
            match open_audio_source(
                endpoint,
                device_id,
                process_loopback,
                origin + rescale(written, tb, HNS),
            ) {
                Ok(Some(reopened)) => {
                    info!("{}: reopened on {}", endpoint.name(), reopened.name());
                    source = Some(reopened);
                }
                Ok(None) => {
                    thread::sleep(AUDIO_RETRY);
                }
                Err(e) => {
                    warn!("{}: {e}", endpoint.name());
                    thread::sleep(AUDIO_RETRY);
                }
            }
            continue;
        };
        let mut encoded = Ok(());
        let read = current.read(AUDIO_WAIT, &mut |samples| {
            if encoded.is_err() {
                return;
            }
            let out = &mut |p: EncodedPacket<'_>| push(buffer, tap, stream_index, &p);
            encoded = match samples {
                Samples::Data(data) => {
                    written += data.len() as i64;
                    if muted.is_some_and(|m| m.load(Ordering::Relaxed)) || volume <= 0.0 {
                        encoder.encode_silence(data.len(), out)
                    } else if unity {
                        encoder.encode(data, out)
                    } else {
                        spool_audio::scale_stereo(data, volume, &mut scaled);
                        encoder.encode(&scaled, out)
                    }
                }
                Samples::Silence(count) => {
                    written += count as i64;
                    encoder.encode_silence(count, out)
                }
            };
        });
        encoded?;
        let found = current.take_discontinuities();
        if found > 0 {
            gaps.fetch_add(found, Ordering::Relaxed);
        }
        match read {
            Err(e @ AudioError::Invalidated(_)) => {
                // The outage until it reopens is a gap too.
                gaps.fetch_add(1, Ordering::Relaxed);
                warn!("{e}: reopening the audio device");
                // Dropped before the next one opens: one MMCSS registration.
                source = None;
            }
            read => read?,
        }
    }
    Ok(())
}

fn push(buffer: &PacketSink, tap: &RecorderTap, stream_index: usize, p: &EncodedPacket<'_>) {
    tap.send_encoded(stream_index, p);
    match buffer {
        PacketSink::Ram(ram) => lock(ram).push_slice(p.pts, p.dts, p.duration, p.keyframe, p.data),
        PacketSink::Disk(disk) => disk.push_slice(
            stream_index as u16,
            p.pts,
            p.dts,
            p.duration,
            p.keyframe,
            p.data,
        ),
    }
}

/// The `record-mux` thread: waits for the first video keyframe to anchor
/// every track's origin on the shared clock, then writes packets straight to
/// the fragmented MP4 (BUF-05).
fn run_recorder(
    mut writer: FragmentedWriter,
    time_bases: Vec<TimeBase>,
    rx: Receiver<(usize, Packet)>,
) -> Result<(Duration, Option<i64>), MuxError> {
    let _bg = BackgroundPriorityGuard::enter();
    let mut origins: Option<Vec<i64>> = None;
    let mut origin_hns: Option<i64> = None;
    let mut pending_audio: VecDeque<(usize, Packet)> = VecDeque::with_capacity(128);
    for (stream, packet) in rx {
        if let Some(origins) = &origins {
            if packet.pts >= origins[stream] {
                writer.write_packet(stream, &packet, origins[stream])?;
            }
        } else if stream == 0 && packet.keyframe {
            let video_origin = packet.pts;
            let video_tb = time_bases[0];
            origin_hns = Some(rescale(video_origin, video_tb, HNS));
            let anchored: Vec<i64> = time_bases
                .iter()
                .enumerate()
                .map(|(i, &tb)| {
                    if i == 0 {
                        video_origin
                    } else {
                        rescale(video_origin, video_tb, tb)
                    }
                })
                .collect();
            writer.write_packet(0, &packet, anchored[0])?;
            for (s, ap) in pending_audio.drain(..) {
                if ap.pts >= anchored[s] {
                    writer.write_packet(s, &ap, anchored[s])?;
                }
            }
            origins = Some(anchored);
        } else if stream > 0 {
            if pending_audio.len() == 128 {
                pending_audio.pop_front();
            }
            pending_audio.push_back((stream, packet));
        }
    }
    Ok((writer.finish()?, origin_hns))
}

/// RAII guard for MMCSS thread registration (`AvSetMmThreadCharacteristicsW`).
struct MmcssGuard(HANDLE);

impl MmcssGuard {
    fn register(task: PCWSTR) -> Option<Self> {
        let mut index = 0u32;
        // SAFETY: `task` is a static null-terminated UTF-16 string and `index`
        // is a valid out-pointer; the returned handle is reverted on drop.
        let handle = unsafe { AvSetMmThreadCharacteristicsW(task, &mut index) }.ok()?;
        if handle.is_invalid() {
            return None;
        }
        Some(Self(handle))
    }
}

impl Drop for MmcssGuard {
    fn drop(&mut self) {
        // SAFETY: `self.0` was returned by `AvSetMmThreadCharacteristicsW` on this thread.
        unsafe {
            let _ = AvRevertMmThreadCharacteristics(self.0);
        }
    }
}

/// High-resolution waitable timer (`CREATE_WAITABLE_TIMER_HIGH_RESOLUTION`)
/// for sub-millisecond frame pacing without raising the global timer tick.
struct HighResTimer(HANDLE);

impl HighResTimer {
    fn new() -> Option<Self> {
        // SAFETY: null security attributes and name are valid; handle is closed on drop.
        let handle = unsafe {
            CreateWaitableTimerExW(
                None,
                None,
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS.0,
            )
        }
        .ok()?;
        if handle.is_invalid() {
            return None;
        }
        Some(Self(handle))
    }

    /// Sleeps for `wait_100ns` (positive 100 ns units).
    fn sleep_100ns(&self, wait_100ns: i64) {
        let due = -wait_100ns;
        // SAFETY: `self.0` is a valid waitable timer handle and `due` is a valid
        // relative interval in 100 ns units.
        unsafe {
            if SetWaitableTimer(self.0, &due, 0, None, None, false).is_ok() {
                let _ = WaitForSingleObject(self.0, INFINITE);
            } else {
                thread::sleep(Duration::from_nanos(wait_100ns as u64 * 100));
            }
        }
    }
}

impl Drop for HighResTimer {
    fn drop(&mut self) {
        // SAFETY: `self.0` is owned exclusively by this struct and closed once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// Lowers thread CPU & disk I/O priority for background muxing/saving work.
struct BackgroundPriorityGuard {
    background_mode: bool,
}

impl BackgroundPriorityGuard {
    fn enter() -> Self {
        // SAFETY: `GetCurrentThread` returns a valid pseudo-handle for this thread.
        // `THREAD_MODE_BACKGROUND_BEGIN` lowers both CPU and I/O priority; if
        // unavailable, fall back to `THREAD_PRIORITY_BELOW_NORMAL`.
        unsafe {
            let thread = GetCurrentThread();
            if SetThreadPriority(thread, THREAD_MODE_BACKGROUND_BEGIN).is_ok() {
                return Self {
                    background_mode: true,
                };
            }
            let _ = SetThreadPriority(thread, THREAD_PRIORITY_BELOW_NORMAL);
            Self {
                background_mode: false,
            }
        }
    }
}

impl Drop for BackgroundPriorityGuard {
    fn drop(&mut self) {
        if self.background_mode {
            // SAFETY: balances `THREAD_MODE_BACKGROUND_BEGIN` on the same thread.
            unsafe {
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_END);
            }
        }
    }
}

/// A poisoned buffer is still usable: a push either happened or not.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn millis(duration: Duration) -> i64 {
    i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
}

/// `fps` as FFmpeg's int; H264Encoder::new rejects what does not fit first.
fn fps(settings: &VideoSettings) -> i32 {
    i32::try_from(settings.fps).unwrap_or(i32::MAX)
}

/// The `markers` (100 ns on the shared clock) within `span`, from its start.
/// One up to a second past its end, marked as the encoder had yet to deliver
/// the last frames, lands on its end.
fn markers_in(markers: &[i64], span: std::ops::Range<i64>) -> Vec<Duration> {
    markers
        .iter()
        .filter(|&&m| m >= span.start && m < span.end + i64::from(HNS.1))
        .map(|&m| Duration::from_nanos((m.min(span.end) - span.start) as u64 * 100))
        .collect()
}

/// Fails with [`PipelineError::DiskFull`] when the volume holding `path` has
/// less than `needed` bytes free for this user (BUF-10), rather than writing
/// a truncated file. A volume that cannot be queried passes: the write
/// reports its own error.
fn ensure_space(path: &Path, needed: u64) -> Result<(), PipelineError> {
    let dir = path.parent().unwrap_or(path);
    let mut free = 0;
    // SAFETY: `free` outlives the call; the name is a NUL-terminated HSTRING.
    match unsafe { GetDiskFreeSpaceExW(&HSTRING::from(dir), Some(&mut free), None, None) } {
        Ok(()) if free < needed => Err(PipelineError::DiskFull {
            dir: dir.to_path_buf(),
            needed: needed.div_ceil(1 << 20),
            free: free >> 20,
        }),
        Ok(()) => Ok(()),
        Err(e) => {
            warn!(dir = %dir.display(), "cannot read the free disk space: {e}");
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::CString;

    use rsmpeg::avformat::AVFormatContextInput;
    use rsmpeg::ffi;

    use super::*;

    #[test]
    fn keeps_the_markers_within_the_clip() {
        // 1 s = 10_000_000 units of 100 ns.
        let s = 10_000_000;
        assert_eq!(
            markers_in(&[s, 3 * s, 5 * s, 7 * s], 2 * s..5 * s),
            [Duration::from_secs(1), Duration::from_secs(3)]
        );
    }

    #[test]
    fn refuses_to_write_past_the_free_disk_space() {
        let path = std::env::temp_dir().join("clip.mp4");
        ensure_space(&path, 0).unwrap();
        assert!(matches!(
            ensure_space(&path, u64::MAX),
            Err(PipelineError::DiskFull { needed, .. }) if needed == u64::MAX.div_ceil(1 << 20)
        ));
        // A volume that cannot be queried passes.
        ensure_space(Path::new(r"Q:\no such volume\clip.mp4"), u64::MAX).unwrap();
    }

    /// 30 s of a ramp, encoded: every sample differs.
    fn ramp(sign: f32) -> (AVCodecParameters, Vec<Packet>) {
        let samples: Vec<[f32; 2]> = (0..48_000 * 30)
            .map(|i| {
                let v = sign * ((i % 4800) as f32 / 4800.0 - 0.5);
                [v, -v]
            })
            .collect();
        let mut encoder = AacEncoder::new(160_000).unwrap();
        let mut packets = Vec::new();
        let mut keep = |p: EncodedPacket<'_>| {
            packets.push(Packet {
                pts: p.pts,
                dts: p.dts,
                duration: p.duration,
                keyframe: p.keyframe,
                data: p.data.into(),
            });
        };
        encoder.encode(&samples, &mut keep).unwrap();
        encoder.finish(&mut keep).unwrap();
        (encoder.parameters().clone(), packets)
    }

    #[test]
    fn mixes_the_audio_tracks_on_their_timeline() {
        let dir = std::env::temp_dir().join(format!("spool-mix-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let clip = dir.join("clip.mp4");
        let ((parameters, up), (_, down)) = (ramp(1.0), ramp(-1.0));
        let time_base = AVRational {
            num: 1,
            den: 48_000,
        };
        // As a clip cuts them: from a packet on, the priming left out.
        let track = |packets: &'static [Packet]| mp4::Track {
            parameters: &parameters,
            time_base,
            packets,
            origin: packets[0].pts,
        };
        let (up, down): (&'static [Packet], &'static [Packet]) =
            (up[5..].to_vec().leak(), down[5..].to_vec().leak());
        // Root mean square of a mix, decoded.
        let rms = |tracks: &[mp4::Track<'_>]| {
            let start = Instant::now();
            let packets = mix(&clip, tracks, 160_000).unwrap();
            println!("mix of 30 s: {:?}", start.elapsed());
            let pts: Vec<i64> = packets.iter().map(|p| p.pts).collect();
            let expected: Vec<i64> = up.iter().map(|p| p.pts).collect();
            assert_eq!(pts, expected, "the tracks' timeline, packet for packet");
            let out = dir.join("mix.mp4");
            let origin = up[0].pts;
            mp4::write(
                &out,
                &[mp4::Track {
                    packets: &packets,
                    origin,
                    ..tracks[0]
                }],
            )
            .unwrap();
            let decoded = read_tracks(&out).unwrap().remove(0);
            let sum: f64 = decoded
                .iter()
                .flatten()
                .map(|v| f64::from(*v).powi(2))
                .sum();
            (sum / (decoded.len() * 2) as f64).sqrt()
        };
        let both = rms(&[track(up), track(up)]);
        let opposite = rms(&[track(up), track(down)]);
        assert!(both > 0.5, "{both}");
        // A signal and its opposite cancel out: the tracks are aligned.
        assert!(opposite < both * 0.05, "{opposite} against {both}");
        assert!(!clip.with_extension("mp4.mix.mp4").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    #[ignore = "needs a GPU with a hardware encoder, an audio output and a desktop session"]
    fn saves_a_clip_of_the_primary_monitor() {
        record(None, CaptureBackend::Auto);
    }

    /// Explorer stands in for a game: its taskbar is a visible top-level window.
    #[test]
    #[ignore = "needs a GPU with a hardware encoder, an audio output and a desktop session"]
    fn saves_a_clip_of_a_window() {
        record(Some("explorer.exe".into()), CaptureBackend::Auto);
    }

    #[test]
    #[ignore = "needs the GPU of the main monitor as adapter 0, with a hardware encoder, an audio output and a desktop session"]
    fn saves_a_clip_through_desktop_duplication() {
        record(None, CaptureBackend::Dxgi);
    }

    /// Captures with `window` and `backend` and the system audio for 3 s,
    /// saves the last 2 s and reads the clip back.
    fn record(window: Option<String>, backend: CaptureBackend) {
        let config = Config {
            window,
            monitor: None,
            backend,
            cursor: false,
            adapter: 0,
            video: VideoSettings {
                width: 1280,
                height: 720,
                fps: 60,
                codec: VideoCodec::H264,
                rate: RateControl::Vbr(8_000_000),
                color: ColorPipeline::Sdr,
            },
            min_update_interval: None,
            audio: vec![AudioInput {
                endpoint: AudioSource::System,
                device_id: None,
                process_loopback: None,
                label: None,
                volume: 1.0,
            }],
            audio_bitrate: 160_000,
            buffer: Duration::from_secs(10),
            max_buffer_bytes: 64 << 20,
            disk_buffer: None,
            pause: None,
            auto_pause: None,
            mic_muted: None,
        };
        let pipeline = Pipeline::start(&config).unwrap();
        thread::sleep(Duration::from_secs(3));
        let dir =
            std::env::temp_dir().join(format!("spool-pipeline-{}-{backend:?}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("clip.mp4");
        pipeline.mark();
        let (length, markers) = pipeline.save(&path, Duration::from_secs(2)).unwrap();
        // BUF-07: marked at the end of the clip.
        assert_eq!(markers.len(), 1, "{markers:?}");
        // LIB-09, at the captured size.
        let (width, height) = pipeline.screenshot(&dir.join("shot.png")).unwrap();
        assert!(width > 0 && height > 0);
        assert!(std::fs::metadata(dir.join("shot.png")).unwrap().len() > 0);
        let (buffered, bytes) = pipeline.video_buffer();
        assert!(
            bytes > 0 && buffered >= Duration::from_secs(2),
            "{buffered:?}"
        );
        assert!(
            pipeline.skipped_frames() < 10,
            "{}",
            pipeline.skipped_frames()
        );
        // BUF-11: every thread still runs.
        assert_eq!(pipeline.stopped_threads(), Vec::<String>::new());
        pipeline.stop().unwrap();
        // Cut on the keyframe (1 s GOP) at or before 2 s back.
        assert!((2.0..3.1).contains(&length.as_secs_f64()), "{length:?}");

        // LIB-03: the thumbnail of the clip's middle, 720p scaled to 480 wide.
        let thumbnailer = spool_gpu::thumbnail::Thumbnailer::new(0).unwrap();
        let thumbnail = dir.join("clip.jpg");
        let start = std::time::Instant::now();
        let size = thumbnailer.save(&path, length / 2, 480, &thumbnail);
        println!("thumbnail: {:?}", start.elapsed());
        assert_eq!(size.unwrap(), (480, 270));
        assert!(std::fs::metadata(&thumbnail).unwrap().len() > 0);

        let mut input =
            AVFormatContextInput::open(&CString::new(path.to_str().unwrap()).unwrap()).unwrap();
        assert_eq!(input.streams().len(), 2);
        let first = std::iter::from_fn(|| input.read_packet().unwrap())
            .find(|p| p.stream_index == 0)
            .unwrap();
        assert_eq!(first.pts, 0);
        assert!(first.flags & ffi::AV_PKT_FLAG_KEY as i32 != 0);
        drop(input);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
