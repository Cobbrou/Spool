//! Clips remuxed into an MP4 without re-encoding, from phase 0 spikes 3 and 4
//! (`tools/spike-wgc`).
//!
//! The packets come straight from the replay buffers: one track per buffer,
//! each cut by the caller at the same instant, its `origin`, which becomes 0
//! in the clip. The file is written under a temporary name, `fsync`ed, then
//! renamed (atomic writes, CLAUDE.md), with the `moov` atom first
//! (`+faststart`) so players can start before the end is downloaded.
//!
//! [`trim`] cuts a saved clip the same way (EDT-01): the packets it keeps,
//! read back from the file, go through [`write`] unchanged.

use std::ffi::CString;
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use rsmpeg::avcodec::{AVCodecParameters, AVPacket};
use rsmpeg::avformat::{AVFormatContextInput, AVFormatContextOutput};
use rsmpeg::avutil::AVDictionary;
use rsmpeg::error::RsmpegError;
use rsmpeg::ffi;
use spool_buffer::Packet;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum MuxError {
    #[error("the clip path {0:?} is not valid Unicode: choose another clips folder")]
    Path(PathBuf),
    #[error("cannot write the clip {path:?}: {source}")]
    Ffmpeg { path: PathBuf, source: RsmpegError },
    #[error(
        "cannot write the clip {path:?}: {source} (check the free space and the permissions of the clips folder)"
    )]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("cannot write the clip {0:?}: an encoded packet is larger than 2 GiB")]
    Oversized(PathBuf),
    #[error("cannot read the clip {path:?}: {source}")]
    Read { path: PathBuf, source: RsmpegError },
    #[error("{0:?} has no video to keep: choose a start and an end inside the clip")]
    Empty(PathBuf),
}

/// One stream of the clip.
#[derive(Clone, Copy, Debug)]
pub struct Track<'a> {
    /// Stream parameters from the encoder (codec, SPS/PPS or AAC config).
    pub parameters: &'a AVCodecParameters,
    pub time_base: ffi::AVRational,
    /// In decoding order; for video, starting on a keyframe.
    pub packets: &'a [Packet],
    /// The clip's start in `time_base`: the same instant on every track.
    pub origin: i64,
}

/// Writes `tracks` into the MP4 at `path`, replacing any file there. On
/// error, nothing is left at `path` or under the temporary name.
pub fn write(path: &Path, tracks: &[Track<'_>]) -> Result<(), MuxError> {
    let mut part = path.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let io = |source| MuxError::Io {
        path: path.to_owned(),
        source,
    };
    let result = mux(path, &part, tracks, true).and_then(|()| {
        OpenOptions::new()
            .write(true)
            .open(&part)
            .and_then(|file| file.sync_all())
            .map_err(io)?;
        fs::rename(&part, path).map_err(io)
    });
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result
}

/// Writes `tracks` into a temporary MP4 at `path` without `+faststart`
/// rewriting or `fsync`: for scratch files that are read back immediately and
/// deleted (such as the mix-track input).
pub fn write_scratch(path: &Path, tracks: &[Track<'_>]) -> Result<(), MuxError> {
    let result = mux(path, path, tracks, false);
    if result.is_err() {
        let _ = fs::remove_file(path);
    }
    result
}

/// Writes the part of the clip at `clip` from `start` to `end` into a new
/// clip at `path` (EDT-01), without re-encoding: the video starts on the
/// keyframe at or before `start`, up to one GOP earlier (1 s with Spool's
/// encoders), and the other tracks at the same instant. Returns the range
/// actually kept, in the clip's time. `clip` is left as it is.
///
/// Streams packets straight to the output muxer once the starting keyframe is
/// fixed, buffering at most one GOP before `start` in RAM.
pub fn trim(
    clip: &Path,
    path: &Path,
    start: Duration,
    end: Duration,
) -> Result<(Duration, Duration), MuxError> {
    if start >= end {
        return Err(MuxError::Empty(clip.to_owned()));
    }
    let read = |source| MuxError::Read {
        path: clip.to_owned(),
        source,
    };
    let name = clip
        .to_str()
        .and_then(|s| CString::new(s).ok())
        .ok_or_else(|| MuxError::Path(clip.to_owned()))?;
    let mut input = AVFormatContextInput::open(&name).map_err(read)?;
    let streams: Vec<(AVCodecParameters, ffi::AVRational)> = input
        .streams()
        .iter()
        .map(|s| (AVCodecParameters::clone(&s.codecpar()), s.time_base))
        .collect();
    let video = streams
        .iter()
        .position(|(p, _)| p.codec_type == ffi::AVMEDIA_TYPE_VIDEO)
        .ok_or_else(|| MuxError::Empty(clip.to_owned()))?;
    let video_tb = streams[video].1;
    let start_ticks = ticks(start, video_tb);
    let end_ticks: Vec<i64> = streams.iter().map(|&(_, tb)| ticks(end, tb)).collect();

    // Phase 1: buffer at most one GOP until we pass `start_ticks` on video
    // (after which no later keyframe <= start_ticks can appear).
    let mut pre: Vec<Vec<Packet>> = vec![Vec::new(); streams.len()];
    let mut origin = None;
    let mut first_streamed: Option<AVPacket> = None;
    while let Some(p) = input.read_packet().map_err(read)? {
        let index = p.stream_index as usize;
        let Some(&(_, _)) = streams.get(index) else {
            continue;
        };
        if p.pts == ffi::AV_NOPTS_VALUE || p.pts >= end_ticks[index] {
            continue;
        }
        let keyframe = p.flags & ffi::AV_PKT_FLAG_KEY as i32 != 0;
        if index == video {
            if keyframe && (origin.is_none() || p.pts <= start_ticks) {
                pre[video].clear();
                origin = Some(p.pts);
                let kf_start = at(p.pts, video_tb);
                for (i, (_, tb)) in streams.iter().enumerate() {
                    if i != video {
                        let o = ticks(kf_start, *tb);
                        pre[i].retain(|pkt| pkt.pts >= o);
                    }
                }
                pre[video].push(owned(&p));
            } else if origin.is_some() {
                if p.pts > start_ticks {
                    first_streamed = Some(p);
                    break;
                }
                pre[video].push(owned(&p));
            }
        } else if origin.is_none_or(|o| p.pts >= ticks(at(o, video_tb), streams[index].1)) {
            pre[index].push(owned(&p));
        }
    }
    let origin = origin.ok_or_else(|| MuxError::Empty(clip.to_owned()))?;
    let kept_start = at(origin, video_tb);
    let origins: Vec<i64> = streams
        .iter()
        .enumerate()
        .map(|(i, (_, tb))| {
            if i == video {
                origin
            } else {
                ticks(kept_start, *tb)
            }
        })
        .collect();
    for (i, buf) in pre.iter_mut().enumerate() {
        if i != video {
            let o = origins[i];
            buf.retain(|p| p.pts >= o);
        }
    }

    let mut part = path.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let io = |source| MuxError::Io {
        path: path.to_owned(),
        source,
    };
    let ffmpeg = |source| MuxError::Ffmpeg {
        path: path.to_owned(),
        source,
    };

    let result = (|| -> Result<Duration, MuxError> {
        let out_name = part
            .to_str()
            .and_then(|s| CString::new(s).ok())
            .ok_or_else(|| MuxError::Path(path.to_owned()))?;
        let mut output = AVFormatContextOutput::builder()
            .format_name(c"mp4")
            .filename(&out_name)
            .build()
            .map_err(ffmpeg)?;
        for (parameters, time_base) in &streams {
            let mut stream = output.new_stream();
            stream.set_codecpar(mp4_codecpar(parameters));
            stream.set_time_base(*time_base);
        }
        let mut opts = Some(AVDictionary::new(c"movflags", c"+faststart", 0));
        output.write_header(&mut opts).map_err(ffmpeg)?;
        let stream_time_bases: Vec<_> = output.streams().iter().map(|s| s.time_base).collect();

        // Flush the buffered initial GOP in exact time order.
        let pre_tracks: Vec<Track<'_>> = streams
            .iter()
            .zip(&pre)
            .enumerate()
            .map(|(i, ((parameters, time_base), packets))| Track {
                parameters,
                time_base: *time_base,
                packets,
                origin: origins[i],
            })
            .collect();
        write_merged_tracks(path, &mut output, &stream_time_bases, &pre_tracks)?;
        let mut last_video_end = pre[video].last().map_or(origin, |p| p.pts + p.duration);
        drop(pre_tracks);
        drop(pre);

        // Phase 2: stream remaining packets directly from input to output.
        let mut past_end = vec![false; streams.len()];
        let mut write_av = |mut p: AVPacket| -> Result<bool, MuxError> {
            let index = p.stream_index as usize;
            let Some(&(_, in_tb)) = streams.get(index) else {
                return Ok(false);
            };
            if p.pts == ffi::AV_NOPTS_VALUE {
                return Ok(false);
            }
            if p.pts >= end_ticks[index] {
                past_end[index] = true;
                return Ok(past_end.iter().all(|&b| b));
            }
            if p.pts < origins[index] {
                return Ok(false);
            }
            if index == video {
                last_video_end = last_video_end.max(p.pts + p.duration);
            }
            let dts = if p.dts == ffi::AV_NOPTS_VALUE {
                p.pts
            } else {
                p.dts
            };
            p.set_pts(p.pts - origins[index]);
            p.set_dts(dts - origins[index]);
            // SAFETY: clearing byte position before remuxing into a new container.
            unsafe {
                (*p.as_mut_ptr()).pos = -1;
            }
            p.rescale_ts(in_tb, stream_time_bases[index]);
            output.interleaved_write_frame(&mut p).map_err(ffmpeg)?;
            Ok(false)
        };

        let mut done = false;
        if let Some(p) = first_streamed {
            done = write_av(p)?;
        }
        while !done {
            let Some(p) = input.read_packet().map_err(read)? else {
                break;
            };
            done = write_av(p)?;
        }
        output.write_trailer().map_err(ffmpeg)?;
        drop(output);
        OpenOptions::new()
            .write(true)
            .open(&part)
            .and_then(|file| file.sync_all())
            .map_err(io)?;
        fs::rename(&part, path).map_err(io)?;
        Ok(at(last_video_end, video_tb))
    })();

    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    Ok((kept_start, result?))
}

/// One stream read back from a clip, packets and all.
pub struct Stream {
    pub parameters: AVCodecParameters,
    pub time_base: ffi::AVRational,
    pub packets: Vec<Packet>,
}

/// Every stream of the clip at `clip` but its video, and the video's
/// length (EDT-03): what an export keeps as it is beside the video it
/// re-encodes.
pub fn read_audio(clip: &Path) -> Result<(Vec<Stream>, Duration), MuxError> {
    let read = |source| MuxError::Read {
        path: clip.to_owned(),
        source,
    };
    let name = clip
        .to_str()
        .and_then(|s| CString::new(s).ok())
        .ok_or_else(|| MuxError::Path(clip.to_owned()))?;
    let mut input = AVFormatContextInput::open(&name).map_err(read)?;
    let mut streams: Vec<Option<Stream>> = input
        .streams()
        .iter()
        .map(|s| {
            let parameters = AVCodecParameters::clone(&s.codecpar());
            (parameters.codec_type != ffi::AVMEDIA_TYPE_VIDEO).then(|| Stream {
                parameters,
                time_base: s.time_base,
                packets: Vec::new(),
            })
        })
        .collect();
    let video = streams
        .iter()
        .position(Option::is_none)
        .ok_or_else(|| MuxError::Empty(clip.to_owned()))?;
    let video_tb = input.streams()[video].time_base;
    let mut end = 0;
    while let Some(p) = input.read_packet().map_err(read)? {
        let index = p.stream_index as usize;
        if index == video {
            end = end.max(p.pts + p.duration);
            continue;
        }
        let Some(Some(stream)) = streams.get_mut(index) else {
            continue;
        };
        stream.packets.push(owned(&p));
    }
    Ok((streams.into_iter().flatten().collect(), at(end, video_tb)))
}

/// A packet read by av_read_frame, copied out of FFmpeg.
fn owned(p: &AVPacket) -> Packet {
    let data: Arc<[u8]> = if p.data.is_null() {
        Arc::new([])
    } else {
        // SAFETY: a packet read by av_read_frame owns `size` bytes at `data`.
        unsafe { std::slice::from_raw_parts(p.data, p.size as usize) }.into()
    };
    Packet {
        pts: p.pts,
        dts: p.dts,
        duration: p.duration,
        keyframe: p.flags & ffi::AV_PKT_FLAG_KEY as i32 != 0,
        data,
    }
}

/// `at` in units of `time_base`, rounded down.
fn ticks(at: Duration, time_base: ffi::AVRational) -> i64 {
    let ticks = at.as_micros() as i128 * i128::from(time_base.den)
        / (1_000_000 * i128::from(time_base.num));
    i64::try_from(ticks).unwrap_or(i64::MAX)
}

/// `ticks` units of `time_base` as a duration; 0 before the start.
fn at(ticks: i64, time_base: ffi::AVRational) -> Duration {
    let micros =
        i128::from(ticks) * 1_000_000 * i128::from(time_base.num) / i128::from(time_base.den);
    Duration::from_micros(u64::try_from(micros).unwrap_or(0))
}

fn mux(path: &Path, part: &Path, tracks: &[Track<'_>], faststart: bool) -> Result<(), MuxError> {
    let ffmpeg = |source| MuxError::Ffmpeg {
        path: path.to_owned(),
        source,
    };
    let name = part
        .to_str()
        .and_then(|s| CString::new(s).ok())
        .ok_or_else(|| MuxError::Path(path.to_owned()))?;
    // The format is named: FFmpeg would guess it from the ".part" extension.
    let mut output = AVFormatContextOutput::builder()
        .format_name(c"mp4")
        .filename(&name)
        .build()
        .map_err(ffmpeg)?;
    for track in tracks {
        let mut stream = output.new_stream();
        stream.set_codecpar(mp4_codecpar(track.parameters));
        stream.set_time_base(track.time_base);
    }
    let mut opts = faststart.then(|| AVDictionary::new(c"movflags", c"+faststart", 0));
    output.write_header(&mut opts).map_err(ffmpeg)?;
    // The muxer may change the stream time bases in write_header.
    let stream_time_bases: Vec<_> = output.streams().iter().map(|s| s.time_base).collect();

    // Feed the muxer in time order across tracks using an O(N) k-way merge
    // with exact rational comparison (each track is already monotonic in dts).
    write_merged_tracks(path, &mut output, &stream_time_bases, tracks)?;
    output.write_trailer().map_err(ffmpeg)
}

/// Clones `parameters` for an MP4 stream, tagging HEVC streams as `hvc1`
/// (instead of `hev1`) for compatibility with Windows Media Foundation,
/// browsers and QuickTime (ENC-06).
fn mp4_codecpar(parameters: &AVCodecParameters) -> AVCodecParameters {
    let mut cloned = parameters.clone();
    if cloned.codec_id == ffi::AV_CODEC_ID_HEVC {
        // SAFETY: `cloned` owns a valid, uniquely borrowed `AVCodecParameters`.
        unsafe {
            (*cloned.as_mut_ptr()).codec_tag = u32::from_le_bytes(*b"hvc1");
        }
    }
    cloned
}

/// Exact rational comparison: `a_dts * a_tb < b_dts * b_tb`.
fn packet_earlier(a_dts: i64, a_tb: ffi::AVRational, b_dts: i64, b_tb: ffi::AVRational) -> bool {
    let lhs = i128::from(a_dts) * i128::from(a_tb.num) * i128::from(b_tb.den);
    let rhs = i128::from(b_dts) * i128::from(b_tb.num) * i128::from(a_tb.den);
    lhs < rhs
}

/// Interleaves `tracks` (each monotonic in `dts`) into `output` in O(N) time
/// without allocating a merged packet vector.
fn write_merged_tracks(
    path: &Path,
    output: &mut AVFormatContextOutput,
    stream_time_bases: &[ffi::AVRational],
    tracks: &[Track<'_>],
) -> Result<(), MuxError> {
    let ffmpeg = |source| MuxError::Ffmpeg {
        path: path.to_owned(),
        source,
    };
    let mut cursors = vec![0usize; tracks.len()];
    let mut packet = AVPacket::new();
    loop {
        let mut best: Option<(usize, i64, ffi::AVRational)> = None;
        for (index, track) in tracks.iter().enumerate() {
            let Some(p) = track.packets.get(cursors[index]) else {
                continue;
            };
            let rel_dts = p.dts - track.origin;
            let earlier = match best {
                None => true,
                Some((_, best_dts, best_tb)) => {
                    packet_earlier(rel_dts, track.time_base, best_dts, best_tb)
                }
            };
            if earlier {
                best = Some((index, rel_dts, track.time_base));
            }
        }
        let Some((index, _, _)) = best else {
            break;
        };
        let track = &tracks[index];
        let p = &track.packets[cursors[index]];
        cursors[index] += 1;
        let size = i32::try_from(p.data.len()).map_err(|_| MuxError::Oversized(path.to_owned()))?;
        packet.set_pts(p.pts - track.origin);
        packet.set_dts(p.dts - track.origin);
        packet.set_duration(p.duration);
        packet.set_flags(if p.keyframe {
            ffi::AV_PKT_FLAG_KEY as i32
        } else {
            0
        });
        // The index fits: one stream was created per track.
        packet.set_stream_index(index as i32);
        packet.rescale_ts(track.time_base, stream_time_bases[index]);
        // SAFETY: the packet borrows the buffer's data for the duration of
        // av_interleaved_write_frame, which copies non-refcounted data (`buf`
        // is null) and never frees it. The pointer is cleared before the
        // packet is reused or freed.
        let written = unsafe {
            let raw = packet.as_mut_ptr();
            (*raw).data = p.data.as_ptr().cast_mut();
            (*raw).size = size;
            let written = output.interleaved_write_frame(&mut packet);
            (*raw).data = std::ptr::null_mut();
            (*raw).size = 0;
            written
        };
        written.map_err(ffmpeg)?;
    }
    Ok(())
}

/// One stream of a fragmented recording ([`FragmentedWriter`], BUF-05).
#[derive(Clone, Debug)]
pub struct StreamSpec {
    pub parameters: AVCodecParameters,
    pub time_base: ffi::AVRational,
}

/// Writes a crash-safe fragmented MP4 (`frag_keyframe+empty_moov+default_base_moof`,
/// BUF-05) packet by packet. Every GOP flushed on a keyframe is playable even
/// if the process crashes before [`Self::finish`].
pub struct FragmentedWriter {
    path: PathBuf,
    output: AVFormatContextOutput,
    in_time_bases: Vec<ffi::AVRational>,
    out_time_bases: Vec<ffi::AVRational>,
    video_first: Option<i64>,
    video_last_end: Option<i64>,
    packet: AVPacket,
}

impl FragmentedWriter {
    /// Opens `path` and writes the empty `moov` header immediately so I/O
    /// errors fail up front.
    pub fn open(path: &Path, streams: &[StreamSpec]) -> Result<Self, MuxError> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(|source| MuxError::Io {
                path: path.to_owned(),
                source,
            })?;
        }
        let ffmpeg = |source| MuxError::Ffmpeg {
            path: path.to_owned(),
            source,
        };
        let name = path
            .to_str()
            .and_then(|s| CString::new(s).ok())
            .ok_or_else(|| MuxError::Path(path.to_owned()))?;
        let mut output = AVFormatContextOutput::builder()
            .format_name(c"mp4")
            .filename(&name)
            .build()
            .map_err(ffmpeg)?;
        for spec in streams {
            let mut stream = output.new_stream();
            stream.set_codecpar(mp4_codecpar(&spec.parameters));
            stream.set_time_base(spec.time_base);
        }
        let mut options = Some(AVDictionary::new(
            c"movflags",
            c"frag_keyframe+empty_moov+default_base_moof",
            0,
        ));
        output.write_header(&mut options).map_err(ffmpeg)?;
        let in_time_bases = streams.iter().map(|s| s.time_base).collect();
        let out_time_bases = output.streams().iter().map(|s| s.time_base).collect();
        Ok(Self {
            path: path.to_owned(),
            output,
            in_time_bases,
            out_time_bases,
            video_first: None,
            video_last_end: None,
            packet: AVPacket::new(),
        })
    }

    /// Writes one packet of `stream_index`, rebased from `origin` (in the
    /// stream's input time base). Stream 0 is video.
    pub fn write_packet(
        &mut self,
        stream_index: usize,
        p: &Packet,
        origin: i64,
    ) -> Result<(), MuxError> {
        let size =
            i32::try_from(p.data.len()).map_err(|_| MuxError::Oversized(self.path.clone()))?;
        let pts = p.pts - origin;
        let dts = p.dts - origin;
        let flush = stream_index == 0 && p.keyframe && self.video_first.is_some();
        if stream_index == 0 {
            self.video_first.get_or_insert(pts);
            self.video_last_end = Some(pts + p.duration.max(1));
        }
        self.packet.set_pts(pts);
        self.packet.set_dts(dts);
        self.packet.set_duration(p.duration);
        self.packet.set_flags(if p.keyframe {
            ffi::AV_PKT_FLAG_KEY as i32
        } else {
            0
        });
        self.packet.set_stream_index(stream_index as i32);
        self.packet.rescale_ts(
            self.in_time_bases[stream_index],
            self.out_time_bases[stream_index],
        );
        // SAFETY: the packet borrows `p.data` only for the duration of
        // `interleaved_write_frame`, which copies non-refcounted data (`buf`
        // is null) and never frees it. Both fields are cleared before return.
        let written = unsafe {
            let raw = self.packet.as_mut_ptr();
            (*raw).data = p.data.as_ptr().cast_mut();
            (*raw).size = size;
            let written = self.output.interleaved_write_frame(&mut self.packet);
            (*raw).data = std::ptr::null_mut();
            (*raw).size = 0;
            if written.is_ok() && flush {
                let pb = (*self.output.as_mut_ptr()).pb;
                if !pb.is_null() {
                    ffi::avio_flush(pb);
                }
            }
            written
        };
        written.map_err(|source| MuxError::Ffmpeg {
            path: self.path.clone(),
            source,
        })
    }

    /// Writes the final fragment and trailer, `fsync`s the file, and returns
    /// the recorded video duration. Removes the file if no video was written.
    pub fn finish(mut self) -> Result<Duration, MuxError> {
        let (Some(first), Some(last_end)) = (self.video_first, self.video_last_end) else {
            drop(self.output);
            let _ = fs::remove_file(&self.path);
            return Err(MuxError::Empty(self.path));
        };
        self.output
            .write_trailer()
            .map_err(|source| MuxError::Ffmpeg {
                path: self.path.clone(),
                source,
            })?;
        drop(self.output);
        OpenOptions::new()
            .write(true)
            .open(&self.path)
            .and_then(|file| file.sync_all())
            .map_err(|source| MuxError::Io {
                path: self.path.clone(),
                source,
            })?;
        Ok(at(last_end - first, self.in_time_bases[0]))
    }
}

#[cfg(test)]
mod tests {
    use rsmpeg::avcodec::{AVCodec, AVCodecContext};
    use rsmpeg::avformat::AVFormatContextInput;
    use rsmpeg::avutil::{AVFrame, ra};
    use spool_audio::synthetic::{Beeps, CHANNELS, SAMPLE_RATE};
    use spool_buffer::ReplayBuffer;
    use spool_capture::synthetic::TestPattern;
    use spool_encode::aac::AacEncoder;

    use super::*;

    const FPS: i32 = 30;
    const SECONDS: i32 = 3;

    struct Encoded {
        parameters: AVCodecParameters,
        time_base: ffi::AVRational,
        buffer: ReplayBuffer,
    }

    fn drain(codec: &mut AVCodecContext, buffer: &mut ReplayBuffer) {
        loop {
            match codec.receive_packet() {
                Ok(p) => buffer.push(Packet {
                    pts: p.pts,
                    dts: p.dts,
                    duration: p.duration.max(1),
                    keyframe: p.flags & ffi::AV_PKT_FLAG_KEY as i32 != 0,
                    // SAFETY: `data` points to `size` bytes owned by the packet.
                    data: unsafe { std::slice::from_raw_parts(p.data, p.size as usize) }.into(),
                }),
                Err(RsmpegError::EncoderDrainError | RsmpegError::EncoderFlushedError) => return,
                Err(e) => panic!("{e}"),
            }
        }
    }

    fn finish(mut codec: AVCodecContext, mut buffer: ReplayBuffer) -> Encoded {
        codec.send_frame(None).unwrap();
        drain(&mut codec, &mut buffer);
        let mut parameters = AVCodecParameters::new();
        parameters.from_context(&codec);
        Encoded {
            parameters,
            time_base: codec.time_base,
            buffer,
        }
    }

    /// The test pattern through x264 (in FFmpeg's GPL build): 1 s GOP.
    fn video() -> Encoded {
        let (width, height) = (320, 180);
        let mut codec = AVCodecContext::new(&AVCodec::find_encoder_by_name(c"libx264").unwrap());
        codec.set_width(width);
        codec.set_height(height);
        codec.set_pix_fmt(ffi::AV_PIX_FMT_NV12);
        codec.set_time_base(ra(1, FPS));
        codec.set_framerate(ra(FPS, 1));
        codec.set_gop_size(FPS);
        codec.set_max_b_frames(0);
        // SAFETY: plain field write on a context not yet opened.
        unsafe { (*codec.as_mut_ptr()).flags |= ffi::AV_CODEC_FLAG_GLOBAL_HEADER as i32 };
        codec
            .open(Some(AVDictionary::new(c"preset", c"ultrafast", 0).set(
                c"tune",
                c"zerolatency",
                0,
            )))
            .unwrap();

        let mut pattern = TestPattern::new(width as u32, height as u32, FPS as u32).unwrap();
        let mut nv12 = Vec::new();
        let mut buffer = ReplayBuffer::new(i64::MAX, usize::MAX);
        let mut frame = AVFrame::new();
        frame.set_format(ffi::AV_PIX_FMT_NV12);
        frame.set_width(width);
        frame.set_height(height);
        frame.alloc_buffer().unwrap();
        for _ in 0..FPS * SECONDS {
            let pts = pattern.next_frame(&mut nv12);
            let (w, h) = (width as usize, height as usize);
            // SAFETY: an allocated NV12 frame: a Y plane of h rows and a UV
            // plane of h / 2 rows, each row `linesize` bytes long, ≥ w.
            unsafe {
                for (plane, rows, from) in [(0, h, 0), (1, h / 2, w * h)] {
                    for row in 0..rows {
                        let dst = frame.data[plane].add(row * frame.linesize[plane] as usize);
                        std::ptr::copy_nonoverlapping(nv12[from + row * w..].as_ptr(), dst, w);
                    }
                }
            }
            frame.set_pts(pts);
            codec.send_frame(Some(&frame)).unwrap();
            drain(&mut codec, &mut buffer);
        }
        finish(codec, buffer)
    }

    /// The beeps through the AAC encoder, on the same timeline.
    fn audio() -> Encoded {
        let mut encoder = AacEncoder::new(160_000).unwrap();
        let mut beeps = Beeps::new();
        let mut samples = vec![[0.0; CHANNELS]; 1000];
        let mut buffer = ReplayBuffer::new(i64::MAX, usize::MAX);
        // One frame past the end: the encoder keeps one back.
        while beeps.fill(&mut samples) < i64::from(SAMPLE_RATE as i32 * SECONDS) + 1024 {
            encoder
                .encode(&samples, &mut |p| {
                    buffer.push(Packet {
                        pts: p.pts,
                        dts: p.dts,
                        duration: p.duration,
                        keyframe: p.keyframe,
                        data: p.data.into(),
                    })
                })
                .unwrap();
        }
        Encoded {
            parameters: encoder.parameters().clone(),
            time_base: encoder.time_base(),
            buffer,
        }
    }

    fn rescale(value: i64, from: ffi::AVRational, to: ffi::AVRational) -> i64 {
        (i128::from(value) * i128::from(from.num) * i128::from(to.den)
            / (i128::from(from.den) * i128::from(to.num))) as i64
    }

    /// Saves the last 1.5 s as the pipeline will: the video cut on the
    /// keyframe before, the audio cut at the same instant.
    #[test]
    fn remuxes_a_clip_cut_from_the_buffers() {
        let (video, audio) = (video(), audio());
        let clip = video.buffer.clip(i64::from(FPS) * 3 / 2);
        let (first, last) = (&clip[0], &clip[clip.len() - 1]);
        assert_eq!(first.dts, i64::from(FPS), "cut on the keyframe at 1 s");
        let start = rescale(first.pts, video.time_base, audio.time_base);
        let end = rescale(last.dts + last.duration, video.time_base, audio.time_base);
        let sound: Vec<_> = audio
            .buffer
            .since(start)
            .into_iter()
            .filter(|p| p.pts >= start && p.pts < end)
            .collect();

        let dir = std::env::temp_dir().join(format!("spool-mux-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("clip é.mp4");
        let tracks = [
            Track {
                parameters: &video.parameters,
                time_base: video.time_base,
                packets: &clip,
                origin: first.dts,
            },
            Track {
                parameters: &audio.parameters,
                time_base: audio.time_base,
                packets: &sound,
                origin: start,
            },
        ];
        write(&path, &tracks).unwrap();
        // Overwrites an existing clip.
        write(&path, &tracks).unwrap();
        let names: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["clip é.mp4"], "no temporary file left");

        let mut input =
            AVFormatContextInput::open(&CString::new(path.to_str().unwrap()).unwrap()).unwrap();
        let time_bases: Vec<_> = input.streams().iter().map(|s| s.time_base).collect();
        assert_eq!(time_bases.len(), 2);
        let mut video_packets = Vec::new();
        let mut audio_start = None;
        let mut audio_end = 0.0;
        while let Some(p) = input.read_packet().unwrap() {
            let tb = time_bases[p.stream_index as usize];
            let at = |t: i64| t as f64 * f64::from(tb.num) / f64::from(tb.den);
            if p.stream_index == 0 {
                video_packets.push((at(p.pts), p.flags & ffi::AV_PKT_FLAG_KEY as i32 != 0));
            } else {
                audio_start.get_or_insert(at(p.pts));
                audio_end = at(p.pts + p.duration);
            }
        }
        assert_eq!(video_packets.len(), clip.len());
        assert_eq!(video_packets[0], (0.0, true), "starts on a keyframe at 0");
        let video_end = clip.len() as f64 / f64::from(FPS);
        let audio_start = audio_start.unwrap();
        // AAC frames are 1024 samples (21 ms): both ends within one frame.
        assert!(audio_start.abs() < 0.022, "audio starts at {audio_start}");
        assert!(
            (audio_end - video_end).abs() < 0.022,
            "audio ends at {audio_end}"
        );

        drop(input);
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Cuts 1.5 s → 2.5 s of a 3 s clip: kept from the keyframe at 1 s.
    #[test]
    fn trims_on_the_keyframe_before_the_start() {
        let (video, audio) = (video(), audio());
        let frames = video.buffer.clip(i64::MAX);
        let sound = audio.buffer.since(0);
        let dir = std::env::temp_dir().join(format!("spool-mux-trim-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (clip, trimmed) = (dir.join("clip.mp4"), dir.join("clip_trim.mp4"));
        let tracks = [
            Track {
                parameters: &video.parameters,
                time_base: video.time_base,
                packets: &frames,
                origin: 0,
            },
            Track {
                parameters: &audio.parameters,
                time_base: audio.time_base,
                packets: &sound,
                origin: 0,
            },
        ];
        write(&clip, &tracks).unwrap();
        let size = fs::metadata(&clip).unwrap().len();

        // What an export keeps beside the video: every audio packet.
        let (streams, length) = read_audio(&clip).unwrap();
        assert_eq!(length, Duration::from_secs(SECONDS as u64));
        assert_eq!(streams.len(), 1);
        assert_eq!(streams[0].packets.len(), sound.len());
        assert_eq!(streams[0].parameters.codec_id, audio.parameters.codec_id);

        let ms = Duration::from_millis;
        let kept = trim(&clip, &trimmed, ms(1500), ms(2500)).unwrap();
        assert_eq!(kept, (ms(1000), ms(2500)));
        assert_eq!(fs::metadata(&clip).unwrap().len(), size, "clip untouched");

        let mut input =
            AVFormatContextInput::open(&CString::new(trimmed.to_str().unwrap()).unwrap()).unwrap();
        let time_bases: Vec<_> = input.streams().iter().map(|s| s.time_base).collect();
        let mut video_packets = Vec::new();
        let (mut audio_start, mut audio_end) = (None, 0.0);
        while let Some(p) = input.read_packet().unwrap() {
            let tb = time_bases[p.stream_index as usize];
            let at = |t: i64| t as f64 * f64::from(tb.num) / f64::from(tb.den);
            if p.stream_index == 0 {
                video_packets.push((at(p.pts), p.flags & ffi::AV_PKT_FLAG_KEY as i32 != 0));
            } else {
                audio_start.get_or_insert(at(p.pts));
                audio_end = at(p.pts + p.duration);
            }
        }
        assert_eq!(video_packets.len(), 45, "1.5 s at 30 fps");
        assert_eq!(video_packets[0], (0.0, true));
        let audio_start = audio_start.unwrap();
        assert!(audio_start.abs() < 0.022, "audio starts at {audio_start}");
        assert!((audio_end - 1.5).abs() < 0.022, "audio ends at {audio_end}");
        drop(input);

        assert!(matches!(
            trim(&clip, &trimmed, ms(5000), ms(0)),
            Err(MuxError::Empty(_))
        ));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn leaves_nothing_behind_on_error() {
        let video = video();
        let clip = video.buffer.clip(i64::from(FPS));
        let dir = std::env::temp_dir().join(format!("spool-mux-missing-{}", std::process::id()));
        let path = dir.join("clip.mp4");
        let error = write(
            &path,
            &[Track {
                parameters: &video.parameters,
                time_base: video.time_base,
                packets: &clip,
                origin: clip[0].dts,
            }],
        )
        .unwrap_err();
        assert!(matches!(error, MuxError::Ffmpeg { .. }), "{error}");
        assert!(!dir.exists());
    }

    #[test]
    fn fragmented_recording_is_playable_with_and_without_trailer() {
        let (video, audio) = (video(), audio());
        let video_packets = video.buffer.clip(i64::from(FPS * SECONDS));
        let audio_packets = audio.buffer.since(0);
        let dir = std::env::temp_dir().join(format!("spool-mux-frag-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let streams = [
            StreamSpec {
                parameters: video.parameters.clone(),
                time_base: video.time_base,
            },
            StreamSpec {
                parameters: audio.parameters.clone(),
                time_base: audio.time_base,
            },
        ];

        // Clean finish: full duration and all packets readable.
        let clean = dir.join("clean.mp4");
        let mut writer = FragmentedWriter::open(&clean, &streams).unwrap();
        for p in &video_packets {
            writer.write_packet(0, p, 0).unwrap();
        }
        for p in &audio_packets {
            if p.pts >= 0 {
                writer.write_packet(1, p, 0).unwrap();
            }
        }
        let duration = writer.finish().unwrap();
        assert_eq!(duration, Duration::from_secs(SECONDS as u64));
        let mut input =
            AVFormatContextInput::open(&CString::new(clean.to_str().unwrap()).unwrap()).unwrap();
        let mut video_count = 0;
        let mut audio_count = 0;
        while let Some(p) = input.read_packet().unwrap() {
            if p.stream_index == 0 {
                video_count += 1;
            } else {
                audio_count += 1;
            }
        }
        drop(input);
        assert_eq!(video_count, video_packets.len());
        assert!(audio_count > 0);

        // Crash simulation: write interleaved video + audio for 3 GOPs, then
        // drop the writer without calling finish().
        let crashed = dir.join("crashed.mp4");
        let mut writer = FragmentedWriter::open(&crashed, &streams).unwrap();
        let mut audio_iter = audio_packets.iter().filter(|p| p.pts >= 0).peekable();
        for vp in &video_packets {
            let v_audio_pts = rescale(vp.pts, video.time_base, audio.time_base);
            while let Some(ap) = audio_iter.next_if(|ap| ap.pts <= v_audio_pts) {
                writer.write_packet(1, ap, 0).unwrap();
            }
            writer.write_packet(0, vp, 0).unwrap();
        }
        drop(writer);
        let mut input =
            AVFormatContextInput::open(&CString::new(crashed.to_str().unwrap()).unwrap()).unwrap();
        let mut recovered = 0;
        while let Some(p) = input.read_packet().unwrap() {
            if p.stream_index == 0 {
                recovered += 1;
            }
        }
        drop(input);
        // At least the first two 1-second GOPs were flushed on keyframes before the drop.
        assert!(
            recovered >= (FPS * 2) as usize,
            "recovered {recovered} frames"
        );

        fs::remove_dir_all(&dir).unwrap();
    }
}
