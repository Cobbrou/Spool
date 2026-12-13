//! Clips remuxed into an MP4 without re-encoding, from phase 0 spikes 3 and 4
//! (`tools/spike-wgc`).
//!
//! The packets come straight from the replay buffers: one track per buffer,
//! each cut by the caller at the same instant, its `origin`, which becomes 0
//! in the clip. The file is written under a temporary name, `fsync`ed, then
//! renamed (atomic writes, CLAUDE.md), with the `moov` atom first
//! (`+faststart`) so players can start before the end is downloaded.

use std::ffi::CString;
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};

use rsmpeg::avcodec::{AVCodecParameters, AVPacket};
use rsmpeg::avformat::AVFormatContextOutput;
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
    let result = mux(path, &part, tracks).and_then(|()| {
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

fn mux(path: &Path, part: &Path, tracks: &[Track<'_>]) -> Result<(), MuxError> {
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
        stream.set_codecpar(track.parameters.clone());
        stream.set_time_base(track.time_base);
    }
    output
        .write_header(&mut Some(AVDictionary::new(c"movflags", c"+faststart", 0)))
        .map_err(ffmpeg)?;
    // The muxer may change the stream time bases in write_header.
    let stream_time_bases: Vec<_> = output.streams().iter().map(|s| s.time_base).collect();

    // Feed the muxer in time order across tracks.
    let mut order: Vec<(f64, usize, &Packet)> = tracks
        .iter()
        .enumerate()
        .flat_map(|(index, track)| {
            let seconds = f64::from(track.time_base.num) / f64::from(track.time_base.den);
            track
                .packets
                .iter()
                .map(move |p| ((p.dts - track.origin) as f64 * seconds, index, p))
        })
        .collect();
    order.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut packet = AVPacket::new();
    for (_, index, p) in order {
        let track = &tracks[index];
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
    output.write_trailer().map_err(ffmpeg)
}

#[cfg(test)]
mod tests {
    use rsmpeg::avcodec::{AVCodec, AVCodecContext};
    use rsmpeg::avformat::AVFormatContextInput;
    use rsmpeg::avutil::{AVChannelLayout, AVFrame, ra};
    use spool_audio::synthetic::{Beeps, CHANNELS, SAMPLE_RATE};
    use spool_buffer::ReplayBuffer;
    use spool_capture::synthetic::TestPattern;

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

    /// The beeps through FFmpeg's AAC encoder, on the same timeline.
    fn audio() -> Encoded {
        let rate = SAMPLE_RATE as i32;
        let layout = || AVChannelLayout::from_nb_channels(CHANNELS as i32).into_inner();
        let mut codec = AVCodecContext::new(&AVCodec::find_encoder(ffi::AV_CODEC_ID_AAC).unwrap());
        codec.set_sample_rate(rate);
        codec.set_sample_fmt(ffi::AV_SAMPLE_FMT_FLTP);
        codec.set_ch_layout(layout());
        codec.set_bit_rate(160_000);
        codec.set_time_base(ra(1, rate));
        // SAFETY: plain field write on a context not yet opened.
        unsafe { (*codec.as_mut_ptr()).flags |= ffi::AV_CODEC_FLAG_GLOBAL_HEADER as i32 };
        codec.open(None).unwrap();

        let size = codec.frame_size as usize;
        let mut frame = AVFrame::new();
        frame.set_nb_samples(codec.frame_size);
        frame.set_format(ffi::AV_SAMPLE_FMT_FLTP);
        frame.set_ch_layout(layout());
        frame.set_sample_rate(rate);
        frame.alloc_buffer().unwrap();
        let mut beeps = Beeps::new();
        let mut samples = vec![[0.0; CHANNELS]; size];
        let mut buffer = ReplayBuffer::new(i64::MAX, usize::MAX);
        loop {
            let pts = beeps.fill(&mut samples);
            if pts >= i64::from(rate * SECONDS) {
                break;
            }
            for channel in 0..CHANNELS {
                // SAFETY: planar float frame of `size` samples per channel.
                let plane = unsafe {
                    std::slice::from_raw_parts_mut(frame.data[channel].cast::<f32>(), size)
                };
                for (out, sample) in plane.iter_mut().zip(&samples) {
                    *out = sample[channel];
                }
            }
            frame.set_pts(pts);
            codec.send_frame(Some(&frame)).unwrap();
            drain(&mut codec, &mut buffer);
        }
        finish(codec, buffer)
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
}
