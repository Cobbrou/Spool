//! Synthetic audio source: 1 kHz sine beeps, to test the pipeline without a
//! sound card (`docs/quality.md` §2).
//!
//! The beep sounds for the first [`BEEP_MS`] of every second, silence
//! otherwise, at the instants `spool_capture::synthetic::TestPattern` flashes:
//! the A/V offset of a produced clip is the beep time minus the flash time.
//! Same format as the captured audio: 48 kHz, stereo, `f32`.

pub const SAMPLE_RATE: u32 = 48_000;
pub const CHANNELS: usize = 2;
/// Length of the beep at the start of every second.
pub const BEEP_MS: i64 = 100;
pub const BEEP_HZ: u32 = 1_000;
pub const AMPLITUDE: f32 = 0.5;

const RATE: i64 = SAMPLE_RATE as i64;
const BEEP_SAMPLES: i64 = RATE * BEEP_MS / 1000;
/// 1 kHz divides 48 kHz: the phase, taken from the sample index modulo an
/// exact period, never drifts and every beep starts on a zero crossing.
const PERIOD: i64 = RATE / BEEP_HZ as i64;
const _: () = assert!(RATE % PERIOD == 0 && RATE / PERIOD == BEEP_HZ as i64);

/// Beep generator, produced on demand (the caller paces it if it needs real
/// time). Timestamps are sample indexes, in 1/[`SAMPLE_RATE`].
#[derive(Debug, Default)]
pub struct Beeps {
    next: i64,
}

impl Beeps {
    pub fn new() -> Self {
        Self::default()
    }

    /// Fills `out` with the next samples (one `[left, right]` per sample;
    /// `as_flattened_mut` gives the interleaved buffer) and returns the pts of
    /// the first one.
    pub fn fill(&mut self, out: &mut [[f32; CHANNELS]]) -> i64 {
        let pts = self.next;
        for (n, sample) in (pts..).zip(out.iter_mut()) {
            let value = if n.rem_euclid(RATE) < BEEP_SAMPLES {
                let phase = n.rem_euclid(PERIOD) as f32 / PERIOD as f32;
                AMPLITUDE * (std::f32::consts::TAU * phase).sin()
            } else {
                0.0
            };
            *sample = [value; CHANNELS];
        }
        self.next += out.len() as i64;
        pts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn samples(seconds: usize) -> Vec<[f32; 2]> {
        let mut out = vec![[0.0; 2]; seconds * SAMPLE_RATE as usize];
        assert_eq!(Beeps::new().fill(&mut out), 0);
        out
    }

    #[test]
    fn beeps_for_the_first_100_ms_of_every_second() {
        let out = samples(3);
        for second in out.as_chunks::<{ SAMPLE_RATE as usize }>().0 {
            let (beep, silence) = second.split_at(BEEP_SAMPLES as usize);
            let peak = beep.iter().map(|s| s[0].abs()).fold(0.0, f32::max);
            assert!((peak - AMPLITUDE).abs() < 1e-6, "peak {peak}");
            assert_eq!(beep[0], [0.0, 0.0], "starts on a zero crossing");
            assert!(silence.iter().all(|s| *s == [0.0, 0.0]));
        }
        assert!(out.iter().all(|[l, r]| l == r));
    }

    #[test]
    fn chunk_size_does_not_change_the_signal() {
        let whole = samples(2);
        let mut beeps = Beeps::new();
        let mut chunked = Vec::new();
        for size in [1, 479, 480, 1000, 7, 48_000].iter().cycle() {
            if chunked.len() >= whole.len() {
                break;
            }
            let mut chunk = vec![[0.0; 2]; *size];
            assert_eq!(beeps.fill(&mut chunk), chunked.len() as i64);
            chunked.extend(chunk);
        }
        chunked.truncate(whole.len());
        assert_eq!(chunked, whole);
    }

    #[test]
    fn has_the_beep_frequency() {
        // Rising zero crossings in one beep: one per period.
        let out = samples(1);
        let beep = &out[..BEEP_SAMPLES as usize];
        let rising = beep
            .windows(2)
            .filter(|w| w[0][0] < 0.0 && w[1][0] >= 0.0)
            .count();
        assert_eq!(rising as i64, BEEP_SAMPLES / PERIOD - 1);
    }
}
