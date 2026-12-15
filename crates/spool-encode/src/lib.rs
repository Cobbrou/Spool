//! Encoders (`docs/architecture.md` §2.1, §2.2). FFmpeg video encoders on
//! D3D11 (H.264, HEVC, AV1 via NVENC, AMF, QSV — ENC-01..ENC-03, ENC-05..ENC-07;
//! x264 fallback on CPU — ENC-04) and the AAC audio encoder. The `VideoEncoder`
//! trait comes with a backend other than FFmpeg.

#[cfg(target_os = "windows")]
pub mod aac;
#[cfg(target_os = "windows")]
pub mod ffmpeg;
pub mod probe;
