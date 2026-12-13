//! Phase 0, spike 4: WASAPI system audio (loopback) and microphone -> AAC ->
//! replay buffer, on the video's clock.
//!
//! One `capture-audio-*` thread per source (MMCSS "Pro Audio"), event-driven,
//! shared mode, 48 kHz float stereo (WASAPI converts). Every WASAPI packet
//! carries the QPC time of its first sample: the thread places the samples on
//! the common timeline (sample 0 = the origin of the video's pts), inserts
//! silence where the source delivered nothing (loopback sends no packet while
//! nothing plays) and drops samples that would overlap. Samples are encoded to
//! AAC on the same thread and pushed into the track's replay buffer.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Instant;

use anyhow::{Context, Result, anyhow, bail};
use rsmpeg::avcodec::{AVCodec, AVCodecContext, AVCodecParameters};
use rsmpeg::avutil::{AVChannelLayout, AVFrame, ra};
use rsmpeg::error::RsmpegError;
use rsmpeg::ffi;
use spool_buffer::{Packet, ReplayBuffer};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY, AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
    AUDCLNT_STREAMFLAGS_LOOPBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, IAudioCaptureClient,
    IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX, eCapture, eConsole,
    eRender,
};
use windows::Win32::Media::Multimedia::WAVE_FORMAT_IEEE_FLOAT;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, STGM_READ,
};
use windows::Win32::System::Threading::{
    AvSetMmThreadCharacteristicsW, CreateEventW, WaitForSingleObject,
};
use windows::core::w;

const RATE: i64 = 48_000;
const CHANNELS: usize = 2;
/// Gaps and overlaps below this are left alone (WASAPI timestamps jitter).
const TOLERANCE: i64 = RATE / 100; // 10 ms

#[derive(Clone, Copy)]
pub enum Source {
    /// Default render device, loopback.
    System,
    /// Default capture device.
    Microphone,
}

impl Source {
    pub fn name(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Microphone => "microphone",
        }
    }
}

/// What the clip writer needs to mux a track.
pub struct Track {
    /// Friendly name of the WASAPI device.
    pub device: String,
    pub buffer: Arc<Mutex<ReplayBuffer>>,
    pub codecpar: AVCodecParameters,
    pub time_base: ffi::AVRational,
}

#[derive(Default)]
pub struct Stats {
    pub packets: u64,
    pub frames: u64,
    pub silent_packets: u64,
    pub discontinuities: u64,
    /// Silence inserted where the source delivered nothing (samples).
    pub inserted: i64,
    pub insertions: u64,
    /// Samples dropped because they overlapped what was already written.
    pub dropped: i64,
    /// Timeline position minus timestamp of each packet (µs), before
    /// correction: how far the device clock wanders from QPC.
    pub offset_us: Vec<f64>,
    /// CPU time of each wake-up: read, place, encode, push (µs).
    pub wake_us: Vec<f64>,
    pub aac_packets: u64,
    pub aac_bytes: u64,
    pub seconds: f64,
}

pub fn spawn(
    source: Source,
    origin_100ns: i64,
    buffer_secs: u32,
    stop: Arc<AtomicBool>,
) -> Result<(JoinHandle<Result<Stats>>, Track)> {
    let buffer = Arc::new(Mutex::new(ReplayBuffer::new(
        i64::from(buffer_secs) * RATE,
        usize::MAX,
    )));
    let thread_buffer = Arc::clone(&buffer);
    let (ready_tx, ready_rx) = mpsc::channel();
    let handle = std::thread::Builder::new()
        .name(format!("capture-audio-{}", source.name()))
        .spawn(move || {
            let mut capture = match Capture::open(source, origin_100ns, thread_buffer) {
                Ok(capture) => {
                    let mut codecpar = AVCodecParameters::new();
                    codecpar.from_context(&capture.codec);
                    let _ = ready_tx.send(Ok((
                        capture.device.clone(),
                        codecpar,
                        capture.codec.time_base,
                    )));
                    capture
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(anyhow!("{e:#}")));
                    return Err(e);
                }
            };
            capture.run(&stop)
        })?;
    let (device, codecpar, time_base) = ready_rx
        .recv()
        .context("audio thread exited during setup")??;
    Ok((
        handle,
        Track {
            device,
            buffer,
            codecpar,
            time_base,
        },
    ))
}

struct Capture {
    source: Source,
    device: String,
    client: IAudioClient,
    capture: IAudioCaptureClient,
    event: HANDLE,
    origin_100ns: i64,
    codec: AVCodecContext,
    frame: AVFrame,
    /// Planar samples waiting for a full AAC frame.
    pending: [Vec<f32>; CHANNELS],
    /// Timeline position of the next sample to write.
    position: i64,
    buffer: Arc<Mutex<ReplayBuffer>>,
    stats: Stats,
}

impl Capture {
    fn open(source: Source, origin_100ns: i64, buffer: Arc<Mutex<ReplayBuffer>>) -> Result<Self> {
        // SAFETY: COM initialization of this thread; harmless if already done.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        // SAFETY: plain COM calls on valid objects; the format outlives Initialize.
        let (device, client, capture, event) = unsafe {
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let (flow, loopback) = match source {
                Source::System => (eRender, AUDCLNT_STREAMFLAGS_LOOPBACK),
                Source::Microphone => (eCapture, 0),
            };
            let device = devices
                .GetDefaultAudioEndpoint(flow, eConsole)
                .with_context(|| format!("no default {} device", source.name()))?;
            let name = device
                .OpenPropertyStore(STGM_READ)
                .and_then(|store| store.GetValue(&PKEY_Device_FriendlyName))
                .map(|value| value.to_string())
                .unwrap_or_default();
            // Endpoint volume and mute: a muted microphone records zeros.
            let name = match device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) {
                Ok(volume) => format!(
                    "{name}, volume {:.0} %{}",
                    volume.GetMasterVolumeLevelScalar().unwrap_or(-1.0) * 100.0,
                    if volume.GetMute().is_ok_and(|m| m.as_bool()) {
                        ", muted"
                    } else {
                        ""
                    }
                ),
                Err(_) => name,
            };
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            let block = (CHANNELS * size_of::<f32>()) as u16;
            let format = WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_IEEE_FLOAT as u16,
                nChannels: CHANNELS as u16,
                nSamplesPerSec: RATE as u32,
                nAvgBytesPerSec: RATE as u32 * u32::from(block),
                nBlockAlign: block,
                wBitsPerSample: 32,
                cbSize: 0,
            };
            client
                .Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                        | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                        | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY
                        | loopback,
                    // 200 ms of WASAPI buffer: room for a late wake-up.
                    2_000_000,
                    0,
                    &format,
                    None,
                )
                .with_context(|| format!("cannot open the {} stream", source.name()))?;
            let event = CreateEventW(None, false, false, None)?;
            client.SetEventHandle(event)?;
            let capture: IAudioCaptureClient = client.GetService()?;
            (name, client, capture, event)
        };

        let codec_def =
            AVCodec::find_encoder(ffi::AV_CODEC_ID_AAC).context("FFmpeg has no AAC encoder")?;
        let mut codec = AVCodecContext::new(&codec_def);
        codec.set_sample_rate(RATE as i32);
        codec.set_sample_fmt(ffi::AV_SAMPLE_FMT_FLTP);
        codec.set_ch_layout(AVChannelLayout::from_nb_channels(CHANNELS as i32).into_inner());
        codec.set_bit_rate(160_000);
        codec.set_time_base(ra(1, RATE as i32));
        // SAFETY: plain field write on an allocated, not yet opened context.
        unsafe { (*codec.as_mut_ptr()).flags |= ffi::AV_CODEC_FLAG_GLOBAL_HEADER as i32 };
        codec.open(None).context("cannot open the AAC encoder")?;

        let mut frame = AVFrame::new();
        frame.set_nb_samples(codec.frame_size);
        frame.set_format(ffi::AV_SAMPLE_FMT_FLTP);
        frame.set_ch_layout(AVChannelLayout::from_nb_channels(CHANNELS as i32).into_inner());
        frame.set_sample_rate(RATE as i32);
        frame.alloc_buffer()?;

        let capacity = codec.frame_size as usize * 4;
        Ok(Self {
            source,
            device,
            client,
            capture,
            event,
            origin_100ns,
            codec,
            frame,
            pending: [Vec::with_capacity(capacity), Vec::with_capacity(capacity)],
            position: 0,
            buffer,
            stats: Stats {
                offset_us: Vec::with_capacity(1 << 16),
                wake_us: Vec::with_capacity(1 << 16),
                ..Stats::default()
            },
        })
    }

    fn run(&mut self, stop: &AtomicBool) -> Result<Stats> {
        let mut task = 0;
        // SAFETY: registers this thread with MMCSS; the handle lives as long as
        // the thread.
        if unsafe { AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task) }.is_err() {
            eprintln!("{}: MMCSS registration failed", self.source.name());
        }
        let start = Instant::now();
        let mut last_packet = Instant::now();
        // SAFETY: valid client.
        unsafe { self.client.Start()? };
        while !stop.load(Ordering::Relaxed) {
            // SAFETY: valid event handle.
            let signaled = unsafe { WaitForSingleObject(self.event, 20) } == WAIT_OBJECT_0;
            let wake = Instant::now();
            let mut got = false;
            if signaled {
                got = self.read_packets()?;
            }
            if got {
                last_packet = wake;
            } else if last_packet.elapsed().as_millis() > 100 {
                // An idle loopback delivers nothing: write silence up to
                // 50 ms ago, leaving room for packets still in flight.
                let until = (super::qpc_100ns() - self.origin_100ns - 500_000) * RATE / 10_000_000;
                if until > self.position {
                    self.write(None, (until - self.position) as usize)?;
                }
            }
            if got && self.stats.wake_us.len() < self.stats.wake_us.capacity() {
                self.stats.wake_us.push(wake.elapsed().as_secs_f64() * 1e6);
            }
        }
        // SAFETY: valid client and event.
        unsafe {
            self.client.Stop()?;
            let _ = CloseHandle(self.event);
        }
        self.stats.seconds = start.elapsed().as_secs_f64();
        Ok(std::mem::take(&mut self.stats))
    }

    /// Reads every pending WASAPI packet. Returns false if there was none.
    fn read_packets(&mut self) -> Result<bool> {
        let mut got = false;
        loop {
            // SAFETY: valid capture client.
            if unsafe { self.capture.GetNextPacketSize()? } == 0 {
                return Ok(got);
            }
            let (mut data, mut frames, mut flags, mut qpc) = (std::ptr::null_mut(), 0, 0, 0);
            // SAFETY: valid out-pointers; the buffer stays valid until ReleaseBuffer.
            unsafe {
                self.capture
                    .GetBuffer(&mut data, &mut frames, &mut flags, None, Some(&mut qpc))?
            };
            got = true;
            self.stats.packets += 1;
            self.stats.frames += u64::from(frames);
            let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
            self.stats.silent_packets += u64::from(silent);
            if flags & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32 != 0 {
                self.stats.discontinuities += 1;
            }

            // Place the packet on the timeline from its QPC timestamp.
            let expected = (qpc as i64 - self.origin_100ns) * RATE / 10_000_000;
            let gap = expected - self.position;
            if self.stats.offset_us.len() < self.stats.offset_us.capacity()
                && self.stats.packets > 1
            {
                self.stats.offset_us.push(-gap as f64 * 1e6 / RATE as f64);
            }
            let mut skip = 0;
            if gap > TOLERANCE {
                self.stats.inserted += gap;
                self.stats.insertions += 1;
                self.write(None, gap as usize)?;
            } else if gap < -TOLERANCE {
                skip = (-gap).min(i64::from(frames)) as usize;
                self.stats.dropped += skip as i64;
            }
            let frames = frames as usize;
            if skip < frames {
                let samples = if silent || data.is_null() {
                    None
                } else {
                    // SAFETY: WASAPI hands `frames` frames of interleaved f32
                    // stereo (the format we asked for), valid until ReleaseBuffer.
                    Some(unsafe {
                        std::slice::from_raw_parts(data.cast::<f32>(), frames * CHANNELS)
                    })
                };
                self.write(samples.map(|s| &s[skip * CHANNELS..]), frames - skip)?;
            }
            // SAFETY: releases what GetBuffer returned.
            unsafe { self.capture.ReleaseBuffer(frames as u32)? };
        }
    }

    /// Appends `frames` frames (interleaved stereo, or silence) at the current
    /// position and encodes every full AAC frame.
    fn write(&mut self, samples: Option<&[f32]>, frames: usize) -> Result<()> {
        let frame_size = self.codec.frame_size as usize;
        let mut done = 0;
        while done < frames {
            let n = (frames - done).min(frame_size - self.pending[0].len());
            for (c, pending) in self.pending.iter_mut().enumerate() {
                match samples {
                    Some(s) => pending.extend(
                        s[done * CHANNELS..(done + n) * CHANNELS]
                            .iter()
                            .skip(c)
                            .step_by(CHANNELS),
                    ),
                    None => pending.resize(pending.len() + n, 0.0),
                }
            }
            done += n;
            self.position += n as i64;
            if self.pending[0].len() == frame_size {
                self.encode()?;
            }
        }
        Ok(())
    }

    fn encode(&mut self) -> Result<()> {
        let frame_size = self.codec.frame_size as usize;
        self.frame.make_writable()?;
        for (c, pending) in self.pending.iter_mut().enumerate() {
            // SAFETY: the frame holds `frame_size` f32 samples per plane.
            let plane = unsafe {
                std::slice::from_raw_parts_mut(self.frame.data[c].cast::<f32>(), frame_size)
            };
            plane.copy_from_slice(pending);
            pending.clear();
        }
        self.frame.set_pts(self.position - frame_size as i64);
        self.codec.send_frame(Some(&self.frame))?;
        loop {
            match self.codec.receive_packet() {
                Ok(packet) => {
                    if packet.data.is_null() || packet.size <= 0 {
                        continue;
                    }
                    self.stats.aac_packets += 1;
                    self.stats.aac_bytes += packet.size as u64;
                    // SAFETY: `data` points to `size` bytes owned by the packet.
                    let data =
                        unsafe { std::slice::from_raw_parts(packet.data, packet.size as usize) };
                    let packet = Packet {
                        pts: packet.pts,
                        dts: packet.dts,
                        duration: packet.duration.max(frame_size as i64),
                        // Every AAC packet starts a decodable unit.
                        keyframe: true,
                        data: data.into(),
                    };
                    self.buffer
                        .lock()
                        .map_err(|_| anyhow!("buffer poisoned"))?
                        .push(packet);
                }
                Err(RsmpegError::EncoderDrainError | RsmpegError::EncoderFlushedError) => {
                    return Ok(());
                }
                Err(e) => bail!("AAC encoder: {e}"),
            }
        }
    }
}
