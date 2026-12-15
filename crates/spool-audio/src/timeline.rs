//! Places timestamped audio packets on a gapless timeline, from phase 0
//! spike 4 (`tools/spike-wgc`).
//!
//! Sample 0 is the origin shared with the video track. A source stamps each
//! packet with the clock time of its first sample (QPC for WASAPI); the
//! timeline compares that with the samples written so far: a gap (the source
//! delivered nothing, as an idle loopback does) is filled with silence, an
//! overlap is dropped. Within [`TOLERANCE`] timestamps only jitter and are
//! left alone. Phase 0 measured the WASAPI clock within ~0.6 ppm of QPC, so
//! no resampling is needed to follow it.

use crate::SAMPLE_RATE;

/// Gaps and overlaps up to this are left alone: 10 ms.
pub const TOLERANCE: i64 = SAMPLE_RATE as i64 / 100;

/// Maximum silence inserted for a single timestamp jump (10 seconds), guarding
/// against bogus driver timestamps or long system suspend/resume gaps.
pub const MAX_SILENCE: usize = SAMPLE_RATE as usize * 10;

/// How to write a packet: `silence` samples first, then the packet without
/// its first `skip` samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    pub silence: usize,
    pub skip: usize,
}

#[derive(Debug)]
pub struct Timeline {
    origin_100ns: i64,
    /// Samples written so far: the timeline index of the next one.
    position: i64,
}

impl Timeline {
    /// `origin_100ns`: the instant of sample 0, in 100 ns units of the
    /// sources' clock.
    pub fn new(origin_100ns: i64) -> Self {
        Self {
            origin_100ns,
            position: 0,
        }
    }

    /// Samples written so far.
    pub fn position(&self) -> i64 {
        self.position
    }

    /// Places a packet of `count` samples whose first one was taken at
    /// `time_100ns`.
    pub fn place(&mut self, time_100ns: i64, count: usize) -> Placement {
        let gap = self.index(time_100ns) - self.position;
        let placement = if gap > TOLERANCE {
            Placement {
                silence: (gap as usize).min(MAX_SILENCE),
                skip: 0,
            }
        } else if gap < -TOLERANCE {
            Placement {
                silence: 0,
                skip: (-gap).min(count as i64) as usize,
            }
        } else {
            Placement {
                silence: 0,
                skip: 0,
            }
        };
        self.position += (placement.silence + count - placement.skip) as i64;
        placement
    }

    /// Advances the timeline contiguously by `count` samples when the driver
    /// reports an unreliable timestamp (`AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR`).
    pub fn advance_contiguous(&mut self, count: usize) {
        self.position += count as i64;
    }

    /// Silence to write for the timeline to reach `time_100ns`, while the
    /// source delivers nothing.
    pub fn silence_until(&mut self, time_100ns: i64) -> usize {
        let gap = ((self.index(time_100ns) - self.position).max(0) as usize).min(MAX_SILENCE);
        self.position += gap as i64;
        gap
    }

    fn index(&self, time_100ns: i64) -> i64 {
        (i128::from(time_100ns - self.origin_100ns) * i128::from(SAMPLE_RATE) / 10_000_000) as i64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 100 ns units of the instant of sample `index`; exact when `index` is
    /// a multiple of 3 (one sample is 625/3 units).
    fn at(index: i64) -> i64 {
        ORIGIN + index * 10_000_000 / i64::from(SAMPLE_RATE)
    }

    const ORIGIN: i64 = 1_000_000_000;
    const NONE: Placement = Placement {
        silence: 0,
        skip: 0,
    };

    #[test]
    fn contiguous_packets_pass_through_despite_jitter() {
        let mut timeline = Timeline::new(ORIGIN);
        assert_eq!(timeline.place(at(0), 480), NONE);
        assert_eq!(timeline.place(at(480 + TOLERANCE), 480), NONE);
        assert_eq!(timeline.place(at(960 - TOLERANCE), 480), NONE);
        assert_eq!(timeline.position(), 1440);
    }

    #[test]
    fn fills_gaps_with_silence() {
        let mut timeline = Timeline::new(ORIGIN);
        // The source starts after the origin.
        let start = Placement {
            silence: 4800,
            skip: 0,
        };
        assert_eq!(timeline.place(at(4800), 480), start);
        assert_eq!(
            timeline.place(at(6000), 480),
            Placement {
                silence: 720,
                skip: 0
            }
        );
        assert_eq!(timeline.position(), 6480);
    }

    #[test]
    fn drops_overlaps() {
        let mut timeline = Timeline::new(ORIGIN);
        timeline.place(at(0), 4800);
        assert_eq!(
            timeline.place(at(3900), 1000),
            Placement {
                silence: 0,
                skip: 900
            }
        );
        // Wholly in the past, before the origin too.
        assert_eq!(
            timeline.place(at(-10_000), 480),
            Placement {
                silence: 0,
                skip: 480
            }
        );
        assert_eq!(timeline.position(), 4900);
    }

    #[test]
    fn idle_sources_are_filled_up_to_now() {
        let mut timeline = Timeline::new(ORIGIN);
        assert_eq!(timeline.silence_until(at(2400)), 2400);
        assert_eq!(timeline.silence_until(at(2000)), 0);
        assert_eq!(timeline.place(at(2400), 480), NONE);
        assert_eq!(timeline.position(), 2880);
    }

    #[test]
    fn caps_silence_on_huge_timestamp_jumps() {
        let mut timeline = Timeline::new(ORIGIN);
        let huge = at(i64::from(SAMPLE_RATE) * 3600);
        let p = timeline.place(huge, 480);
        assert_eq!(p.silence, MAX_SILENCE);
        assert_eq!(p.skip, 0);
        assert_eq!(timeline.position(), MAX_SILENCE as i64 + 480);
    }
}
