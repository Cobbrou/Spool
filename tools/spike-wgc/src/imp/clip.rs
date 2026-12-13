//! Phase 0, spike 3: clips saved from the replay buffer without re-encoding.
//!
//! The `mux-writer` thread periodically takes the packets of the last N
//! seconds from the buffer (references only, under a short lock), remuxes them
//! into an MP4 (`+faststart`) under a temporary name, `fsync`s it and renames
//! it (architecture §2.3).

use std::ffi::CString;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use rsmpeg::avcodec::{AVCodecParameters, AVPacket};
use rsmpeg::avformat::AVFormatContextOutput;
use rsmpeg::avutil::AVDictionary;
use rsmpeg::ffi;
use spool_buffer::{Packet, ReplayBuffer};

pub struct Settings {
    /// Clip length, in ticks of `time_base`.
    pub clip_ticks: i64,
    pub every: Duration,
    /// Clips are written to `<prefix>-<n>.mp4`.
    pub prefix: String,
    pub codecpar: AVCodecParameters,
    pub time_base: ffi::AVRational,
}

pub struct Save {
    pub path: String,
    /// Time the buffer stayed locked to take the clip's packets.
    pub lock_us: f64,
    pub packets: usize,
    pub bytes: usize,
    /// Media duration of the clip.
    pub seconds: f64,
    /// Remux + fsync + rename.
    pub write_ms: f64,
}

pub fn spawn(
    buffer: Arc<Mutex<ReplayBuffer>>,
    stop: Arc<AtomicBool>,
    settings: Settings,
) -> Result<JoinHandle<Result<Vec<Save>>>> {
    Ok(std::thread::Builder::new()
        .name("mux-writer".into())
        .spawn(move || {
            let mut saves = Vec::new();
            let mut next = Instant::now() + settings.every;
            while !stop.load(Ordering::Relaxed) {
                let now = Instant::now();
                if now < next {
                    std::thread::sleep((next - now).min(Duration::from_millis(50)));
                    continue;
                }
                next += settings.every;

                let (clip, lock_us) = {
                    let buffer = buffer.lock().map_err(|_| anyhow!("buffer poisoned"))?;
                    let start = Instant::now();
                    let clip = buffer.clip(settings.clip_ticks);
                    (clip, start.elapsed().as_secs_f64() * 1e6)
                };
                let (Some(first), Some(last)) = (clip.first(), clip.last()) else {
                    continue;
                };
                let tb = settings.time_base;
                let seconds = (last.dts + last.duration - first.dts) as f64 * f64::from(tb.num)
                    / f64::from(tb.den);
                let path = format!("{}-{}.mp4", settings.prefix, saves.len() + 1);
                let start = Instant::now();
                write(&clip, &settings, &path)?;
                saves.push(Save {
                    path,
                    lock_us,
                    packets: clip.len(),
                    bytes: clip.iter().map(|p| p.data.len()).sum(),
                    seconds,
                    write_ms: start.elapsed().as_secs_f64() * 1e3,
                });
            }
            Ok(saves)
        })?)
}

/// Remuxes the packets into `path`: temporary file, fsync, rename.
fn write(clip: &[Packet], settings: &Settings, path: &str) -> Result<()> {
    let tmp = format!("{path}.part.mp4");
    {
        let mut output = AVFormatContextOutput::create(&CString::new(tmp.as_str())?)
            .with_context(|| format!("cannot create {tmp}"))?;
        {
            let mut stream = output.new_stream();
            stream.set_codecpar(settings.codecpar.clone());
            stream.set_time_base(settings.time_base);
        }
        output.write_header(&mut Some(AVDictionary::new(c"movflags", c"+faststart", 0)))?;
        let stream_time_base = output.streams()[0].time_base;

        // The clip starts at 0.
        let origin = clip.first().map_or(0, |p| p.dts);
        let mut packet = AVPacket::new();
        for p in clip {
            packet.set_pts(p.pts - origin);
            packet.set_dts(p.dts - origin);
            packet.set_duration(p.duration);
            packet.set_flags(if p.keyframe {
                ffi::AV_PKT_FLAG_KEY as i32
            } else {
                0
            });
            packet.set_stream_index(0);
            packet.rescale_ts(settings.time_base, stream_time_base);
            // SAFETY: the packet borrows the clip's data for the duration of
            // av_write_frame, which neither frees nor keeps non-refcounted data
            // (it references `buf`, null here). The pointer is cleared before
            // the packet is reused or freed.
            let written = unsafe {
                let raw = packet.as_mut_ptr();
                (*raw).data = p.data.as_ptr().cast_mut();
                (*raw).size = p.data.len() as i32;
                let written = output.write_frame(&mut packet);
                (*raw).data = std::ptr::null_mut();
                (*raw).size = 0;
                written
            };
            written?;
        }
        output.write_trailer()?;
    }
    std::fs::OpenOptions::new()
        .write(true)
        .open(&tmp)?
        .sync_all()
        .with_context(|| format!("cannot fsync {tmp}"))?;
    std::fs::rename(&tmp, path).with_context(|| format!("cannot rename {tmp} to {path}"))?;
    Ok(())
}
