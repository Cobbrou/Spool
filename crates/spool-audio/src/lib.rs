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
#[cfg(target_os = "windows")]
pub mod process_loopback;
pub mod synthetic;
pub mod timeline;
#[cfg(target_os = "windows")]
pub mod wasapi;

/// Copies `input` into `output`, multiplying each sample by `gain` and
/// clamping to `[-1.0, 1.0]` (AUD-06). Reuses `output`'s allocation so
/// steady-state capture does not allocate.
pub fn scale_stereo(input: &[[f32; CHANNELS]], gain: f32, output: &mut Vec<[f32; CHANNELS]>) {
    output.clear();
    output.extend(
        input
            .iter()
            .map(|&[l, r]| [(l * gain).clamp(-1.0, 1.0), (r * gain).clamp(-1.0, 1.0)]),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales_and_clamps_stereo_samples_without_reallocating() {
        let input = [[0.5, -0.25], [0.8, -0.9]];
        let mut out = Vec::with_capacity(8);
        let ptr = out.as_ptr();

        scale_stereo(&input, 0.5, &mut out);
        assert_eq!(out, [[0.25, -0.125], [0.4, -0.45]]);
        assert_eq!(out.as_ptr(), ptr);

        // Gain > 1.0 boosts and clamps to full scale [-1.0, 1.0].
        scale_stereo(&input, 2.0, &mut out);
        assert_eq!(out, [[1.0, -0.5], [1.0, -1.0]]);
        assert_eq!(out.as_ptr(), ptr);
    }
}
