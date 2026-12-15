//! Exports (EDT-03, EDT-04): a clip re-encoded to fit a size, such as
//! Discord's upload limit, as a new file ([ADR-0023](../../docs/adr/0023-export-decoding.md)).
//!
//! The video is decoded by Media Foundation and re-encoded by the capture's
//! encoder, on the GPU, at the bitrate the size leaves once the audio,
//! copied as it is, has its share. Should the file still come out too large,
//! the video is encoded again at a bitrate lowered in proportion.

use std::fmt;
use std::str::FromStr;
use std::time::Duration;

use spool_core::config::{CompressionCodec, CompressionQuality, VideoCodec};
use thiserror::Error;

/// Basic export presets (EDT-04): Discord's upload limits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    /// 10 MB, without Nitro.
    Discord,
    /// 50 MB, with Nitro Basic.
    DiscordNitroBasic,
    /// 500 MB, with Nitro.
    DiscordNitro,
}

impl Preset {
    pub const ALL: [Self; 3] = [Self::Discord, Self::DiscordNitroBasic, Self::DiscordNitro];

    pub fn name(self) -> &'static str {
        match self {
            Self::Discord => "discord",
            Self::DiscordNitroBasic => "discord-nitro-basic",
            Self::DiscordNitro => "discord-nitro",
        }
    }

    /// The largest file the preset allows, in bytes. Decimal megabytes:
    /// a little under the mebibytes Discord may count in.
    pub fn max_bytes(self) -> u64 {
        match self {
            Self::Discord => 10_000_000,
            Self::DiscordNitroBasic => 50_000_000,
            Self::DiscordNitro => 500_000_000,
        }
    }
}

impl fmt::Display for Preset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl FromStr for Preset {
    type Err = ExportError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|p| p.name() == s)
            .ok_or_else(|| ExportError::Preset(s.to_owned()))
    }
}

#[derive(Debug, Error)]
pub enum ExportError {
    #[error("unknown export preset `{0}`: use discord, discord-nitro-basic or discord-nitro")]
    Preset(String),
    #[error(
        "this clip is too long to fit in {max_mb} MB: trim it to {longest_secs} s or less first, or choose a larger size"
    )]
    TooLong { max_mb: u64, longest_secs: u64 },
    #[error(
        "the export is still larger than {max_mb} MB after {PASSES} passes: trim the clip or choose a larger size"
    )]
    Oversized { max_mb: u64 },
    #[error("cannot read or write {path:?}: {source}")]
    Io {
        path: std::path::PathBuf,
        source: std::io::Error,
    },
    #[error(
        "{codec} hardware encoding is not available on this GPU: choose another codec or update the graphics driver",
        codec = .0.as_str()
    )]
    CodecUnavailable(VideoCodec),
    #[error("the clip produced no video frames when re-encoded")]
    EmptyVideo,
    #[cfg(target_os = "windows")]
    #[error(transparent)]
    Mux(#[from] spool_mux::mp4::MuxError),
    #[cfg(target_os = "windows")]
    #[error(transparent)]
    Gpu(#[from] spool_gpu::d3d11::GpuError),
    #[cfg(target_os = "windows")]
    #[error(transparent)]
    Encode(#[from] spool_encode::ffmpeg::EncodeError),
}

/// Encodings at most: the first, then corrected ones.
pub const PASSES: u32 = 3;
/// Share of the size the streams get: the rest is left for the MP4's
/// index and for the encoder overshooting its average.
const HEADROOM: f64 = 0.95;
/// Below this, in bits per second, the video is not worth watching.
const MIN_VIDEO_BITRATE: f64 = 200_000.0;
/// Bits per pixel and frame under which a smaller size looks better.
// ponytail: one rule of thumb for every game and encoder; tune per codec
// (HEVC, AV1) when they come (ENC-06, ENC-07).
const MIN_BITS_PER_PIXEL: f64 = 0.04;
/// Sizes tried, tallest first, when the source's is too large for the
/// bitrate. The last one is kept whatever the bitrate.
const HEIGHTS: [u32; 6] = [2160, 1440, 1080, 720, 480, 360];

/// The video bitrate, in bits per second, that fits a clip of `length`
/// whose audio takes `audio_bytes` into `max_bytes`: at most the source
/// video's own (`source_bytes` in all), which more would not improve.
pub fn video_bitrate(
    max_bytes: u64,
    length: Duration,
    audio_bytes: u64,
    source_bytes: u64,
) -> Result<i64, ExportError> {
    let seconds = length.as_secs_f64().max(0.001);
    let bits = |bytes: u64| bytes as f64 * 8.0;
    let budget = (bits(max_bytes) * HEADROOM - bits(audio_bytes)) / seconds;
    let source = bits(source_bytes.saturating_sub(audio_bytes)) / seconds;
    if budget < MIN_VIDEO_BITRATE {
        let audio_rate = bits(audio_bytes) / seconds;
        let longest = bits(max_bytes) * HEADROOM / (MIN_VIDEO_BITRATE + audio_rate);
        return Err(ExportError::TooLong {
            max_mb: max_bytes / 1_000_000,
            longest_secs: longest as u64,
        });
    }
    Ok(budget.min(source).max(MIN_VIDEO_BITRATE) as i64)
}

/// The bitrate for another pass, after one at `bitrate` wrote `written`
/// bytes (including fixed `audio_bytes`) where `max_bytes` was wanted.
pub fn corrected(bitrate: i64, max_bytes: u64, written: u64, audio_bytes: u64) -> i64 {
    let target_video = max_bytes.saturating_sub(audio_bytes);
    let written_video = written.saturating_sub(audio_bytes).max(1);
    let ratio = target_video as f64 / written_video as f64;
    let next = (bitrate as f64 * ratio * HEADROOM).round();
    next.max(MIN_VIDEO_BITRATE) as i64
}

/// The frame size for `bitrate`: the source's `width` × `height`, or the
/// tallest of [`HEIGHTS`] below it that keeps enough bits per pixel, with
/// the source's aspect ratio and even sides.
pub fn frame_size(width: u32, height: u32, fps: u32, bitrate: i64) -> (u32, u32) {
    let even = |n: f64| ((n / 2.0).round() as u32).max(1) * 2;
    let size = |h: u32| {
        let h = f64::from(h);
        (
            even(h * f64::from(width) / f64::from(height.max(1))),
            even(h),
        )
    };
    let enough = |(w, h): (u32, u32)| {
        bitrate as f64 / (f64::from(w) * f64::from(h) * f64::from(fps.max(1))) >= MIN_BITS_PER_PIXEL
    };
    std::iter::once(height)
        .chain(HEIGHTS.into_iter().filter(|&h| h < height))
        .map(size)
        .find(|&s| enough(s))
        .unwrap_or_else(|| size(height.min(HEIGHTS[HEIGHTS.len() - 1])))
}

/// Options for deferred in-place compression (LIB-10).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CompressOptions {
    pub codec: CompressionCodec,
    pub quality: CompressionQuality,
    /// DXGI adapter index of the GPU that decodes and re-encodes.
    pub adapter: u32,
}

/// Outcome of compressing a clip (LIB-10).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompressOutcome {
    /// The clip was re-encoded and atomically replaced in place.
    Compressed {
        old_bytes: u64,
        new_bytes: u64,
        codec: VideoCodec,
        hdr: bool,
    },
    /// The re-encoded output was not smaller than the original; original kept.
    NotSmaller { old_bytes: u64, new_bytes: u64 },
}

/// Maximum fraction of the source video bitrate targeted by deferred
/// compression, so already-low-bitrate clips are not inflated.
const COMPRESS_SOURCE_CAP: f64 = 0.85;

/// Target video bitrate, in bits per second, for deferred compression (LIB-10):
/// the quality preset's bitrate for `codec`, capped at 85% of the source
/// video's own bitrate and floored at [`MIN_VIDEO_BITRATE`].
#[allow(clippy::too_many_arguments)]
pub fn compression_bitrate(
    width: u32,
    height: u32,
    fps: u32,
    codec: CompressionCodec,
    quality: CompressionQuality,
    source_bytes: u64,
    audio_bytes: u64,
    length: Duration,
) -> i64 {
    let preset_bps = f64::from(quality.target_kbps(width, height, fps, codec)) * 1000.0;
    let seconds = length.as_secs_f64().max(0.001);
    let source_video_bps = source_bytes.saturating_sub(audio_bytes) as f64 * 8.0 / seconds;
    let capped = if source_video_bps > 0.0 {
        preset_bps.min(source_video_bps * COMPRESS_SOURCE_CAP)
    } else {
        preset_bps
    };
    capped.max(MIN_VIDEO_BITRATE).round() as i64
}

#[cfg(target_os = "windows")]
mod encode;
#[cfg(target_os = "windows")]
pub use encode::{compress, export};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_presets() {
        for preset in Preset::ALL {
            assert_eq!(preset.name().parse::<Preset>().unwrap(), preset);
        }
        assert!("youtube".parse::<Preset>().is_err());
        assert_eq!(Preset::Discord.max_bytes(), 10_000_000);
    }

    #[test]
    fn leaves_the_audio_its_share() {
        let thirty = Duration::from_secs(30);
        // 10 MB in 30 s with 160 kb/s of audio: about 2.37 Mb/s of video.
        let audio = 160_000 / 8 * 30;
        let bitrate = video_bitrate(10_000_000, thirty, audio, 200_000_000).unwrap();
        assert_eq!(bitrate, 2_373_333);
        // Never more than the source's own video.
        let small = video_bitrate(500_000_000, thirty, audio, 9_000_000).unwrap();
        assert_eq!(small, (9_000_000 - audio) as i64 * 8 / 30);
    }

    #[test]
    fn refuses_a_clip_too_long_for_the_size() {
        let hour = Duration::from_secs(3600);
        let error = video_bitrate(10_000_000, hour, 0, u64::MAX).unwrap_err();
        assert!(
            matches!(
                error,
                ExportError::TooLong {
                    max_mb: 10,
                    longest_secs: 380
                }
            ),
            "{error}"
        );
    }

    #[test]
    fn lowers_the_bitrate_in_proportion() {
        assert_eq!(corrected(2_000_000, 10_000_000, 12_500_000, 0), 1_520_000);
        // Fixed audio bytes are subtracted from both target and written sizes.
        assert_eq!(
            corrected(2_000_000, 10_000_000, 12_000_000, 2_000_000),
            1_520_000
        );
        // Never drops below MIN_VIDEO_BITRATE even if audio fills the budget.
        assert_eq!(
            corrected(2_000_000, 10_000_000, 50_000_000, 10_000_000),
            MIN_VIDEO_BITRATE as i64
        );
    }

    #[test]
    fn scales_down_when_bits_run_short() {
        // Plenty: the source's size, including 4K (CAP-05).
        assert_eq!(frame_size(1920, 1080, 60, 50_000_000), (1920, 1080));
        assert_eq!(frame_size(3840, 2160, 60, 50_000_000), (3840, 2160));
        // 4K constrained to 10 Mb/s steps down to 1440p.
        assert_eq!(frame_size(3840, 2160, 60, 10_000_000), (2560, 1440));
        // 2.4 Mb/s at 60 fps: 720p keeps 0.043 bits per pixel.
        assert_eq!(frame_size(1920, 1080, 60, 2_400_000), (1280, 720));
        assert_eq!(frame_size(2560, 1440, 60, 2_400_000), (1280, 720));
        // Ultrawide keeps its aspect ratio, with even sides.
        assert_eq!(frame_size(3440, 1440, 60, 3_000_000), (1720, 720));
        // Never below 360p, never above the source.
        assert_eq!(frame_size(1920, 1080, 60, 200_000), (640, 360));
        assert_eq!(frame_size(320, 180, 30, 200_000), (320, 180));
    }

    #[test]
    fn compression_bitrate_uses_preset_and_caps_below_source() {
        let thirty = Duration::from_secs(30);
        let audio = 160_000 / 8 * 30;
        // High-bitrate 1080p60 source (30 Mb/s ≈ 113 MB in 30 s): medium HEVC preset wins (~9.3 Mb/s).
        let hevc = compression_bitrate(
            1920,
            1080,
            60,
            CompressionCodec::Hevc,
            CompressionQuality::Medium,
            113_000_000,
            audio,
            thirty,
        );
        let av1 = compression_bitrate(
            1920,
            1080,
            60,
            CompressionCodec::Av1,
            CompressionQuality::Medium,
            113_000_000,
            audio,
            thirty,
        );
        assert!(
            av1 < hevc && hevc < 10_000_000 && av1 > 7_500_000,
            "{av1} {hevc}"
        );

        // Already-small source (4 Mb/s video ≈ 15.6 MB in 30 s): capped at 85% (~3.4 Mb/s).
        let low_source = 15_000_000 + audio;
        let capped = compression_bitrate(
            1920,
            1080,
            60,
            CompressionCodec::Hevc,
            CompressionQuality::Ultra,
            low_source,
            audio,
            thirty,
        );
        assert_eq!(capped, 3_400_000);
    }
}
