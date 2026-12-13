//! In-RAM replay buffer of encoded packets, indexed by keyframe (BUF-01).
//!
//! Holds the most recent packets of one track, bounded by duration and by
//! bytes. The oldest GOPs are evicted whole, so the buffer always starts on a
//! keyframe, and a clip is cut on a keyframe without re-encoding (BUF-02).
//! See `docs/architecture.md` §2.3.
//!
//! Timestamps and durations are in the track's time base ("ticks").

use std::collections::VecDeque;
use std::sync::Arc;

/// One encoded packet.
#[derive(Clone, Debug)]
pub struct Packet {
    pub pts: i64,
    pub dts: i64,
    pub duration: i64,
    pub keyframe: bool,
    /// Shared: a saved clip takes references to the data, not copies.
    pub data: Arc<[u8]>,
}

/// Ring buffer of encoded packets.
#[derive(Debug)]
pub struct ReplayBuffer {
    packets: VecDeque<Packet>,
    /// Absolute index of `packets[0]` since the buffer was created.
    first_index: u64,
    /// Absolute indexes of the keyframes in `packets`, oldest first.
    keyframes: VecDeque<u64>,
    bytes: usize,
    max_ticks: i64,
    max_bytes: usize,
}

impl ReplayBuffer {
    /// Keeps at least `max_ticks` of packets (one GOP more at most), unless
    /// that exceeds `max_bytes`: the byte limit wins.
    pub fn new(max_ticks: i64, max_bytes: usize) -> Self {
        Self {
            packets: VecDeque::new(),
            first_index: 0,
            keyframes: VecDeque::new(),
            bytes: 0,
            max_ticks,
            max_bytes,
        }
    }

    /// Appends a packet (in decoding order) and evicts the GOPs that fell out
    /// of the limits. Packets before the first keyframe are dropped: they
    /// cannot be decoded.
    pub fn push(&mut self, packet: Packet) {
        if packet.keyframe {
            self.keyframes
                .push_back(self.first_index + self.packets.len() as u64);
        } else if self.keyframes.is_empty() {
            return;
        }
        self.bytes += packet.data.len();
        self.packets.push_back(packet);
        self.evict();
    }

    /// Packets covering the last `ticks`, starting on the latest keyframe at
    /// or before that point (or on the oldest one if the buffer is shorter).
    /// Copies references only: meant to be called under a short lock, the
    /// remux happening elsewhere.
    pub fn clip(&self, ticks: i64) -> Vec<Packet> {
        self.since(self.end() - ticks)
    }

    /// Packets from the latest keyframe at or before `dts` (or from the
    /// oldest one if the buffer starts later), to align a track on another.
    pub fn since(&self, dts: i64) -> Vec<Packet> {
        let after = self
            .keyframes
            .partition_point(|&i| self.packet(i).dts <= dts);
        let Some(&first) = self.keyframes.get(after.saturating_sub(1)) else {
            return Vec::new();
        };
        self.packets.range(self.offset(first)..).cloned().collect()
    }

    /// Bytes of packet data held.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// Ticks covered, from the first packet to the end of the last one.
    pub fn duration(&self) -> i64 {
        self.packets.front().map_or(0, |p| self.end() - p.dts)
    }

    fn end(&self) -> i64 {
        self.packets.back().map_or(0, |p| p.dts + p.duration)
    }

    fn offset(&self, index: u64) -> usize {
        (index - self.first_index) as usize
    }

    fn packet(&self, index: u64) -> &Packet {
        &self.packets[self.offset(index)]
    }

    fn evict(&mut self) {
        while let Some(&next) = self.keyframes.get(1) {
            // The oldest GOP goes if the rest still covers the duration, or
            // if the buffer is over its byte limit.
            let rest = self.end() - self.packet(next).dts;
            if rest < self.max_ticks && self.bytes <= self.max_bytes {
                return;
            }
            let count = self.offset(next);
            for packet in self.packets.drain(..count) {
                self.bytes -= packet.data.len();
            }
            self.first_index = next;
            self.keyframes.pop_front();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOP: i64 = 60;

    /// 1-tick packets of `size` bytes, a keyframe every `GOP` packets.
    fn fill(buffer: &mut ReplayBuffer, count: i64, size: usize) {
        for t in 0..count {
            buffer.push(Packet {
                pts: t,
                dts: t,
                duration: 1,
                keyframe: t % GOP == 0,
                data: vec![0; size].into(),
            });
        }
    }

    #[test]
    fn evicts_whole_gops_and_keeps_the_duration() {
        let mut buffer = ReplayBuffer::new(3 * GOP, usize::MAX);
        fill(&mut buffer, 10 * GOP + 30, 10);
        assert!(buffer.packets[0].keyframe);
        assert_eq!(buffer.duration(), 3 * GOP + 30);
        assert_eq!(buffer.bytes(), (3 * GOP + 30) as usize * 10);
    }

    #[test]
    fn byte_limit_wins_over_duration() {
        let mut buffer = ReplayBuffer::new(10 * GOP, 2 * GOP as usize * 10);
        fill(&mut buffer, 10 * GOP, 10);
        assert!(buffer.packets[0].keyframe);
        assert_eq!(buffer.duration(), 2 * GOP);
        assert!(buffer.bytes() <= 2 * GOP as usize * 10);
    }

    #[test]
    fn clip_starts_on_the_keyframe_before_the_cut() {
        let mut buffer = ReplayBuffer::new(5 * GOP, usize::MAX);
        fill(&mut buffer, 10 * GOP, 10);
        // End 600, cut at 510: the clip starts on the keyframe at 480.
        let clip = buffer.clip(GOP + GOP / 2);
        assert_eq!(clip.len(), 2 * GOP as usize);
        assert!(clip[0].keyframe);
        assert_eq!(clip[0].dts, 8 * GOP);
        assert!(Arc::ptr_eq(
            &clip[0].data,
            &buffer.packets[3 * GOP as usize].data
        ));
    }

    #[test]
    fn clip_longer_than_the_buffer_starts_on_the_oldest_keyframe() {
        let mut buffer = ReplayBuffer::new(3 * GOP, usize::MAX);
        fill(&mut buffer, 10 * GOP, 10);
        let clip = buffer.clip(100 * GOP);
        assert_eq!(clip.len(), buffer.packets.len());
        assert!(clip[0].keyframe);
    }

    #[test]
    fn since_starts_on_the_keyframe_at_or_before_the_point() {
        let mut buffer = ReplayBuffer::new(5 * GOP, usize::MAX);
        fill(&mut buffer, 10 * GOP, 10);
        assert_eq!(buffer.since(8 * GOP).first().map(|p| p.dts), Some(8 * GOP));
        assert_eq!(
            buffer.since(8 * GOP - 1).first().map(|p| p.dts),
            Some(7 * GOP)
        );
        assert_eq!(buffer.since(0).first().map(|p| p.dts), Some(5 * GOP));
    }

    #[test]
    fn drops_packets_before_the_first_keyframe() {
        let mut buffer = ReplayBuffer::new(3 * GOP, usize::MAX);
        let packet = |dts, keyframe| Packet {
            pts: dts,
            dts,
            duration: 1,
            keyframe,
            data: vec![0; 10].into(),
        };
        buffer.push(packet(0, false));
        assert!(buffer.clip(GOP).is_empty());
        buffer.push(packet(1, true));
        buffer.push(packet(2, false));
        assert_eq!(buffer.clip(GOP).len(), 2);
    }
}
