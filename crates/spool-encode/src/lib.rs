//! Encoders (`docs/architecture.md` §2.1, §2.2). For now the FFmpeg hardware
//! video encoders on D3D11 (ENC-01 to ENC-03, ENC-05) and the AAC audio
//! encoder; the software video fallback (ENC-04) and the `VideoEncoder` trait
//! come with a second backend.

#[cfg(target_os = "windows")]
pub mod aac;
#[cfg(target_os = "windows")]
pub mod ffmpeg;
