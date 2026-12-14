//! Encoders (`docs/architecture.md` §2.1, §2.2). For now the FFmpeg H.264
//! encoder on D3D11: hardware (ENC-01 to ENC-03, ENC-05), else x264 on the
//! CPU (ENC-04); and the AAC audio encoder. The `VideoEncoder` trait comes
//! with a backend other than FFmpeg.

#[cfg(target_os = "windows")]
pub mod aac;
#[cfg(target_os = "windows")]
pub mod ffmpeg;
pub mod probe;
