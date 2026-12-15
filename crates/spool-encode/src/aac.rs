//! AAC audio encoder (FFmpeg's native `aac`), from phase 0 spike 4
//! (`tools/spike-wgc`).
//!
//! Takes 48 kHz stereo `f32` samples, interleaved as WASAPI and the synthetic
//! beeps give them, gapless from the track's origin: a packet's pts is the
//! index of its first sample (FFmpeg starts at -1024, the encoder's priming).
//! Samples are deinterleaved straight into the frame being filled; the frame
//! and the packet are allocated once and reused.

use rsmpeg::avcodec::{AVCodec, AVCodecContext, AVCodecParameters, AVPacket};
use rsmpeg::avutil::{AVChannelLayout, AVFrame, ra};
use rsmpeg::ffi;

use crate::ffmpeg::{EncodeError, EncodedPacket, drain};

pub const SAMPLE_RATE: u32 = 48_000;
pub const CHANNELS: usize = 2;

pub struct AacEncoder {
    codec: AVCodecContext,
    parameters: AVCodecParameters,
    frame: AVFrame,
    packet: AVPacket,
    /// Samples per channel in one AAC frame (1024).
    frame_size: usize,
    /// Samples of `frame` filled so far.
    filled: usize,
    /// Timeline index of the first sample of `frame`.
    pts: i64,
}

impl AacEncoder {
    /// `bitrate` in bits per second.
    pub fn new(bitrate: i64) -> Result<Self, EncodeError> {
        let encoder =
            AVCodec::find_encoder(ffi::AV_CODEC_ID_AAC).ok_or(EncodeError::Missing("aac"))?;
        let layout = || AVChannelLayout::from_nb_channels(CHANNELS as i32).into_inner();
        let mut codec = AVCodecContext::new(&encoder);
        codec.set_sample_rate(SAMPLE_RATE as i32);
        codec.set_sample_fmt(ffi::AV_SAMPLE_FMT_FLTP);
        codec.set_ch_layout(layout());
        codec.set_bit_rate(bitrate);
        codec.set_time_base(ra(1, SAMPLE_RATE as i32));
        // SAFETY: plain field write on a context not yet opened. The
        // AudioSpecificConfig goes to the stream parameters, as MP4 wants.
        unsafe { (*codec.as_mut_ptr()).flags |= ffi::AV_CODEC_FLAG_GLOBAL_HEADER as i32 };
        codec.open(None)?;
        let frame_size = match usize::try_from(codec.frame_size) {
            Ok(size) if size > 0 => size,
            _ => {
                return Err(EncodeError::Call {
                    call: "avcodec_open2",
                    code: codec.frame_size,
                });
            }
        };
        let mut parameters = AVCodecParameters::new();
        parameters.from_context(&codec);

        let mut frame = AVFrame::new();
        frame.set_nb_samples(codec.frame_size);
        frame.set_format(ffi::AV_SAMPLE_FMT_FLTP);
        frame.set_ch_layout(layout());
        frame.set_sample_rate(SAMPLE_RATE as i32);
        frame.alloc_buffer()?;
        Ok(Self {
            codec,
            parameters,
            frame,
            packet: AVPacket::new(),
            frame_size,
            filled: 0,
            pts: 0,
        })
    }

    /// Stream parameters (codec, AudioSpecificConfig) for the muxer.
    pub fn parameters(&self) -> &AVCodecParameters {
        &self.parameters
    }

    /// Time base of the packets: one sample, 1/48000.
    pub fn time_base(&self) -> ffi::AVRational {
        self.codec.time_base
    }

    /// Appends `samples` (one `[left, right]` each) to the timeline and hands
    /// the packets ready so far to `out`, in decoding order.
    pub fn encode(
        &mut self,
        samples: &[[f32; CHANNELS]],
        out: &mut dyn FnMut(EncodedPacket<'_>),
    ) -> Result<(), EncodeError> {
        self.push(Some(samples), samples.len(), out)
    }

    /// Appends `count` samples of silence, like [`Self::encode`].
    pub fn encode_silence(
        &mut self,
        count: usize,
        out: &mut dyn FnMut(EncodedPacket<'_>),
    ) -> Result<(), EncodeError> {
        self.push(None, count, out)
    }

    /// Pads the frame being filled with silence and hands `out` every packet
    /// the encoder still holds. The encoder takes nothing after this.
    pub fn finish(&mut self, out: &mut dyn FnMut(EncodedPacket<'_>)) -> Result<(), EncodeError> {
        if self.filled > 0 {
            self.push(None, self.frame_size - self.filled, out)?;
        }
        self.codec.send_frame(None)?;
        drain(&mut self.codec, &mut self.packet, out)
    }

    fn push(
        &mut self,
        samples: Option<&[[f32; CHANNELS]]>,
        count: usize,
        out: &mut dyn FnMut(EncodedPacket<'_>),
    ) -> Result<(), EncodeError> {
        let mut done = 0;
        while done < count {
            if self.filled == 0 {
                // A no-op once the encoder has released the previous frame's
                // buffer, which `aac` does in send_frame: no allocation.
                self.frame.make_writable()?;
            }
            let n = (count - done).min(self.frame_size - self.filled);
            for channel in 0..CHANNELS {
                // SAFETY: a writable planar float frame of `frame_size`
                // samples per channel.
                let plane = unsafe {
                    std::slice::from_raw_parts_mut(
                        self.frame.data[channel].cast::<f32>(),
                        self.frame_size,
                    )
                };
                let plane = &mut plane[self.filled..self.filled + n];
                match samples {
                    Some(samples) => {
                        for (out, sample) in plane.iter_mut().zip(&samples[done..done + n]) {
                            *out = sample[channel];
                        }
                    }
                    None => plane.fill(0.0),
                }
            }
            done += n;
            self.filled += n;
            if self.filled == self.frame_size {
                self.frame.set_pts(self.pts);
                self.pts += self.frame_size as i64;
                self.filled = 0;
                self.codec.send_frame(Some(&self.frame))?;
                drain(&mut self.codec, &mut self.packet, out)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Packets = Vec<(i64, bool, Vec<u8>)>;

    /// A ramp, so that every sample differs.
    fn signal(count: usize) -> Vec<[f32; CHANNELS]> {
        (0..count)
            .map(|i| {
                let v = (i % 4800) as f32 / 4800.0 - 0.5;
                [v, -v]
            })
            .collect()
    }

    fn encode(chunks: &[&[[f32; CHANNELS]]], silence_first: usize) -> Packets {
        let mut encoder = AacEncoder::new(160_000).unwrap();
        let mut packets = Vec::new();
        let mut collect = |p: EncodedPacket<'_>| packets.push((p.pts, p.keyframe, p.data.to_vec()));
        encoder.encode_silence(silence_first, &mut collect).unwrap();
        for chunk in chunks {
            encoder.encode(chunk, &mut collect).unwrap();
        }
        packets
    }

    #[test]
    fn encodes_a_gapless_stream_whatever_the_chunks() {
        let samples = signal(SAMPLE_RATE as usize);
        let whole = encode(&[&samples], 0);
        let mut chunks = Vec::new();
        let mut rest = samples.as_slice();
        for size in [1, 479, 1024, 1025, 7, 3000].iter().cycle() {
            if rest.is_empty() {
                break;
            }
            let (chunk, tail) = rest.split_at((*size).min(rest.len()));
            chunks.push(chunk);
            rest = tail;
        }
        assert_eq!(encode(&chunks, 0), whole);

        // 46 full frames in, the encoder keeps one back.
        assert_eq!(whole.len(), SAMPLE_RATE as usize / 1024 - 1);
        for (i, (pts, keyframe, data)) in whole.iter().enumerate() {
            assert_eq!(*pts, (i as i64 - 1) * 1024, "priming, then one frame each");
            assert!(*keyframe && !data.is_empty());
        }
    }

    #[test]
    fn silence_takes_its_place_on_the_timeline() {
        let samples = signal(SAMPLE_RATE as usize);
        let delayed = encode(&[&samples], 10 * 1024);
        let pts: Vec<i64> = delayed.iter().map(|p| p.0).collect();
        // 56 full frames in (10 of silence), one kept back.
        let expected: Vec<i64> = (-1..54).map(|i| i * 1024).collect();
        assert_eq!(pts, expected);
    }

    #[test]
    fn has_stream_parameters_for_mp4() {
        let encoder = AacEncoder::new(160_000).unwrap();
        let parameters = encoder.parameters();
        assert_eq!(parameters.codec_id, ffi::AV_CODEC_ID_AAC);
        assert!(parameters.extradata_size > 0, "AudioSpecificConfig");
        let time_base = encoder.time_base();
        assert_eq!((time_base.num, time_base.den), (1, 48_000));
    }
}
