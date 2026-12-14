//! Wires capture → encode → replay buffers and saves clips from them (BUF-01,
//! BUF-02, `docs/architecture.md` §2 and §3).
//!
//! Every track shares one origin on the QPC clock: video pts `n` is the
//! instant `origin + n / fps`, audio sample `n` the instant `origin + n /
//! 48000`. A clip cuts the video on a keyframe and the audio tracks over the
//! same span, so the tracks stay in sync without any other bookkeeping.

use std::ops::Range;

use spool_buffer::{Packet, ReplayBuffer};

#[cfg(target_os = "windows")]
mod replay;
#[cfg(target_os = "windows")]
pub use replay::*;
#[cfg(target_os = "windows")]
pub use spool_capture::monitor_name_of_window;

/// A time base, `(num, den)`: one tick is `num / den` seconds.
pub type TimeBase = (i32, i32);

/// 100 ns units: the time base of QPC timestamps.
pub const HNS: TimeBase = (1, 10_000_000);

/// `value` from time base `from` to time base `to`, rounded down.
pub fn rescale(value: i64, from: TimeBase, to: TimeBase) -> i64 {
    let num = i128::from(value) * i128::from(from.0) * i128::from(to.1);
    num.div_euclid(i128::from(from.1) * i128::from(to.0)) as i64
}

/// The packets of an audio track whose first sample falls in `span` (in the
/// track's time base): the audio of a clip whose video covers `span`. Every
/// audio packet is a keyframe, so the clip starts with any of them.
pub fn audio_clip(buffer: &ReplayBuffer, span: Range<i64>) -> Vec<Packet> {
    let mut packets = buffer.since(span.start);
    packets.retain(|p| span.contains(&p.pts));
    packets
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rescales_rounding_down() {
        assert_eq!(rescale(30, (1, 60), (1, 48_000)), 24_000);
        assert_eq!(rescale(1, (1, 60), HNS), 166_666);
        assert_eq!(rescale(-1, (1, 60), HNS), -166_667);
        assert_eq!(rescale(166_667, HNS, (1, 60)), 1);
        assert_eq!(rescale(166_666, HNS, (1, 60)), 0);
    }

    #[test]
    fn audio_clip_keeps_the_packets_starting_in_the_span() {
        let mut buffer = ReplayBuffer::new(i64::MAX, usize::MAX);
        // AAC: 1024-sample packets, the first one at -1024 (priming).
        for i in -1..50 {
            buffer.push(Packet {
                pts: i * 1024,
                dts: i * 1024,
                duration: 1024,
                keyframe: true,
                data: vec![0; 10].into(),
            });
        }
        let pts: Vec<i64> = audio_clip(&buffer, 10_000..20_480)
            .iter()
            .map(|p| p.pts)
            .collect();
        let expected: Vec<i64> = (10..20).map(|i| i * 1024).collect();
        assert_eq!(pts, expected);
        assert!(audio_clip(&buffer, 60_000..70_000).is_empty());
    }
}
