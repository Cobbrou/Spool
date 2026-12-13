//! Phase 0, spikes 3 and 4: clips saved from the replay buffers without
//! re-encoding.
//!
//! The `mux-writer` thread periodically takes the video packets of the last N
//! seconds (references only, under a short lock), then the audio packets of
//! the same time span from each audio track, remuxes them into an MP4
//! (`+faststart`) under a temporary name, `fsync`s it and renames it
//! (architecture §2.3). All tracks share the same timeline (QPC origin), so
//! cutting them at the same instant keeps them in sync.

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

use super::audio;

pub struct Settings {
    /// Clip length, in ticks of `time_base`.
    pub clip_ticks: i64,
    pub every: Duration,
    /// Clips are written to `<prefix>-<n>.mp4`.
    pub prefix: String,
    pub codecpar: AVCodecParameters,
    pub time_base: ffi::AVRational,
    pub audio: Vec<audio::Track>,
}

pub struct Save {
    pub path: String,
    /// Time the buffers stayed locked to take the clip's packets (all tracks).
    pub lock_us: f64,
    pub packets: usize,
    pub bytes: usize,
    /// Media duration of the video track.
    pub seconds: f64,
    /// Remux + fsync + rename.
    pub write_ms: f64,
}

/// The packets of one track in a clip; `origin` (in `time_base`) becomes 0.
struct Stream<'a> {
    codecpar: &'a AVCodecParameters,
    time_base: ffi::AVRational,
    packets: Vec<Packet>,
    origin: i64,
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

                let (video, mut lock_us) = {
                    let buffer = buffer.lock().map_err(|_| anyhow!("buffer poisoned"))?;
                    let start = Instant::now();
                    let clip = buffer.clip(settings.clip_ticks);
                    (clip, start.elapsed().as_secs_f64() * 1e6)
                };
                let (Some(first), Some(last)) = (video.first(), video.last()) else {
                    continue;
                };
                let vtb = settings.time_base;
                let (start, end) = (first.pts, last.dts + last.duration);
                let seconds = (end - first.dts) as f64 * f64::from(vtb.num) / f64::from(vtb.den);
                let mut streams = vec![Stream {
                    codecpar: &settings.codecpar,
                    time_base: vtb,
                    origin: first.dts,
                    packets: video,
                }];
                for track in &settings.audio {
                    let (from, to) = (
                        rescale(start, vtb, track.time_base),
                        rescale(end, vtb, track.time_base),
                    );
                    let packets = {
                        let buffer = track
                            .buffer
                            .lock()
                            .map_err(|_| anyhow!("buffer poisoned"))?;
                        let t = Instant::now();
                        let packets = buffer.since(from);
                        lock_us += t.elapsed().as_secs_f64() * 1e6;
                        packets
                    };
                    streams.push(Stream {
                        codecpar: &track.codecpar,
                        time_base: track.time_base,
                        origin: from,
                        packets: packets
                            .into_iter()
                            .filter(|p| p.pts >= from && p.pts < to)
                            .collect(),
                    });
                }

                let path = format!("{}-{}.mp4", settings.prefix, saves.len() + 1);
                let t = Instant::now();
                write(&streams, &path)?;
                let all = streams.iter().flat_map(|s| &s.packets);
                saves.push(Save {
                    path,
                    lock_us,
                    packets: all.clone().count(),
                    bytes: all.map(|p| p.data.len()).sum(),
                    seconds,
                    write_ms: t.elapsed().as_secs_f64() * 1e3,
                });
            }
            Ok(saves)
        })?)
}

/// `value` from time base `from` to time base `to`, rounded down.
fn rescale(value: i64, from: ffi::AVRational, to: ffi::AVRational) -> i64 {
    let num = i128::from(value) * i128::from(from.num) * i128::from(to.den);
    let den = i128::from(from.den) * i128::from(to.num);
    num.div_euclid(den) as i64
}

/// Remuxes the streams into `path`: temporary file, fsync, rename.
fn write(streams: &[Stream<'_>], path: &str) -> Result<()> {
    let tmp = format!("{path}.part.mp4");
    {
        let mut output = AVFormatContextOutput::create(&CString::new(tmp.as_str())?)
            .with_context(|| format!("cannot create {tmp}"))?;
        for s in streams {
            let mut stream = output.new_stream();
            stream.set_codecpar(s.codecpar.clone());
            stream.set_time_base(s.time_base);
        }
        output.write_header(&mut Some(AVDictionary::new(c"movflags", c"+faststart", 0)))?;
        let stream_time_bases: Vec<_> = output.streams().iter().map(|s| s.time_base).collect();

        // Feed the muxer in time order across tracks.
        let mut order: Vec<(f64, usize, &Packet)> = streams
            .iter()
            .enumerate()
            .flat_map(|(i, s)| {
                let tb = f64::from(s.time_base.num) / f64::from(s.time_base.den);
                s.packets
                    .iter()
                    .map(move |p| ((p.dts - s.origin) as f64 * tb, i, p))
            })
            .collect();
        order.sort_by(|a, b| a.0.total_cmp(&b.0));

        let mut packet = AVPacket::new();
        for (_, i, p) in order {
            let s = &streams[i];
            packet.set_pts(p.pts - s.origin);
            packet.set_dts(p.dts - s.origin);
            packet.set_duration(p.duration);
            packet.set_flags(if p.keyframe {
                ffi::AV_PKT_FLAG_KEY as i32
            } else {
                0
            });
            packet.set_stream_index(i as i32);
            packet.rescale_ts(s.time_base, stream_time_bases[i]);
            // SAFETY: the packet borrows the clip's data for the duration of
            // av_interleaved_write_frame, which copies non-refcounted data
            // (`buf` is null here) and never frees it. The pointer is cleared
            // before the packet is reused or freed.
            let written = unsafe {
                let raw = packet.as_mut_ptr();
                (*raw).data = p.data.as_ptr().cast_mut();
                (*raw).size = p.data.len() as i32;
                let written = output.interleaved_write_frame(&mut packet);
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
