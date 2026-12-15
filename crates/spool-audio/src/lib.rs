//! Audio sources (`docs/architecture.md` §2.2): WASAPI system audio and
//! microphone (AUD-01, AUD-02), the timeline that keeps them in step with the
//! video, a synthetic sine source, and the decoding of a clip's tracks into
//! samples for its mix track (ADR-0024). The `AudioSource` trait (§5) is
//! settled once there is a second backend.

/// Format of every audio track: 48 kHz, stereo, `f32`.
pub const SAMPLE_RATE: u32 = 48_000;
pub const CHANNELS: usize = 2;

#[cfg(target_os = "windows")]
pub mod decode;
pub mod synthetic;
pub mod timeline;
#[cfg(target_os = "windows")]
pub mod wasapi;
