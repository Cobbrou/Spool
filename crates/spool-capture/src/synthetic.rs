//! Synthetic video source: an animated NV12 test pattern, to test the
//! pipeline without a GPU or a game (`docs/quality.md` §2).
//!
//! Every frame scrolls a luma ramp and a chroma gradient, so the encoder sees
//! motion and colour. For the first [`FLASH_MS`] of every second the whole
//! frame is white: `spool_audio::synthetic::Beeps` beeps at the same instants,
//! so the A/V offset of a produced clip is the beep time minus the flash time.

use thiserror::Error;

/// Length of the white flash at the start of every second.
pub const FLASH_MS: i64 = 100;

/// Pixels the pattern scrolls per frame.
const SPEED: i64 = 4;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum PatternError {
    #[error(
        "invalid test pattern size {width}x{height}: width and height must be even and non-zero (NV12 halves the chroma)"
    )]
    Size { width: u32, height: u32 },
    #[error("invalid test pattern frame rate: it must be at least 1 fps")]
    Fps,
}

/// Animated test pattern: NV12, BT.709 limited range, constant frame rate,
/// generated on demand (the caller paces it if it needs real time).
#[derive(Debug)]
pub struct TestPattern {
    width: usize,
    height: usize,
    fps: i64,
    next: i64,
}

impl TestPattern {
    pub fn new(width: u32, height: u32, fps: u32) -> Result<Self, PatternError> {
        if width == 0 || height == 0 || !width.is_multiple_of(2) || !height.is_multiple_of(2) {
            return Err(PatternError::Size { width, height });
        }
        if fps == 0 {
            return Err(PatternError::Fps);
        }
        Ok(Self {
            width: width as usize,
            height: height as usize,
            fps: fps.into(),
            next: 0,
        })
    }

    /// Bytes of one frame: the Y plane, then the interleaved UV plane.
    pub fn frame_len(&self) -> usize {
        self.width * self.height * 3 / 2
    }

    /// Whether the frame at `pts` (in 1/fps) is a white flash.
    pub fn is_flash(&self, pts: i64) -> bool {
        pts.rem_euclid(self.fps) * 1000 < FLASH_MS * self.fps
    }

    /// Draws the next frame into `nv12`, resized to [`Self::frame_len`] (no
    /// allocation once it has that size), and returns its pts in 1/fps.
    pub fn next_frame(&mut self, nv12: &mut Vec<u8>) -> i64 {
        let pts = self.next;
        self.next += 1;
        nv12.resize(self.frame_len(), 0);
        let (luma, chroma) = nv12.split_at_mut(self.width * self.height);
        if self.is_flash(pts) {
            luma.fill(235);
            chroma.fill(128);
            return pts;
        }
        // Luma 16..=235 scrolling right to left; U varies down the frame
        // (16..=239), V scrolls with the luma (16..=239).
        let luma_shift = (pts * SPEED).rem_euclid(220) as usize;
        let chroma_shift = (pts * SPEED).rem_euclid(224) as usize;
        for line in luma.chunks_exact_mut(self.width) {
            for (x, px) in line.iter_mut().enumerate() {
                *px = 16 + ((x + luma_shift) % 220) as u8;
            }
        }
        let rows = self.height / 2;
        for (row, line) in chroma.chunks_exact_mut(self.width).enumerate() {
            let u = 16 + (row * 224 / rows) as u8;
            for (c, pair) in line.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                *pair = [u, 16 + ((2 * c + chroma_shift) % 224) as u8];
            }
        }
        pts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_sizes_nv12_cannot_hold() {
        for (w, h) in [(0, 2), (2, 0), (3, 2), (2, 5)] {
            assert_eq!(
                TestPattern::new(w, h, 60).unwrap_err(),
                PatternError::Size {
                    width: w,
                    height: h
                }
            );
        }
        assert_eq!(TestPattern::new(2, 2, 0).unwrap_err(), PatternError::Fps);
    }

    #[test]
    fn frames_follow_each_other_at_a_constant_rate() {
        let mut pattern = TestPattern::new(64, 36, 60).unwrap();
        let mut frame = Vec::new();
        for expected in 0..130 {
            assert_eq!(pattern.next_frame(&mut frame), expected);
            assert_eq!(frame.len(), 64 * 36 * 3 / 2);
        }
    }

    #[test]
    fn flashes_for_the_first_100_ms_of_every_second() {
        for (fps, flash_frames) in [(60, 6), (30, 3), (144, 15)] {
            let mut pattern = TestPattern::new(64, 36, fps).unwrap();
            let mut frame = Vec::new();
            for _ in 0..2 * fps {
                let pts = pattern.next_frame(&mut frame);
                let in_second = pts % i64::from(fps);
                let white = frame[..64 * 36].iter().all(|&y| y == 235)
                    && frame[64 * 36..].iter().all(|&c| c == 128);
                assert_eq!(white, in_second < flash_frames, "{fps} fps, pts {pts}");
            }
        }
    }

    #[test]
    fn moves_between_frames_within_limited_range() {
        let mut pattern = TestPattern::new(64, 36, 60).unwrap();
        let mut previous = Vec::new();
        let mut frame = Vec::new();
        for _ in 0..7 {
            pattern.next_frame(&mut previous);
        }
        for _ in 7..60 {
            pattern.next_frame(&mut frame);
            assert_ne!(frame, previous);
            let (luma, chroma) = frame.split_at(64 * 36);
            assert!(luma.iter().all(|y| (16..=235).contains(y)));
            assert!(chroma.iter().all(|c| (16..=240).contains(c)));
            std::mem::swap(&mut frame, &mut previous);
        }
    }
}
