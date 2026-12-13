//! Video encoders (`docs/architecture.md` §2.1). For now the FFmpeg hardware
//! encoders on D3D11 (ENC-01 to ENC-03, ENC-05); the software fallback
//! (ENC-04) and the `VideoEncoder` trait come with a second backend.

#[cfg(target_os = "windows")]
pub mod ffmpeg;
