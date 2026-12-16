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

pub mod disk;

/// One encoded packet.
#[derive(Clone, Debug)]
pub struct Packet {
    pub pts: i64,
    pub dts: i64,
    pub duration: i64,
    pub keyframe: bool,
    /// Shared payload bytes for muxing/recording.
    pub data: Arc<[u8]>,
}

/// Metadata for a packet stored inside [`ReplayBuffer`]'s circular byte arena.
#[derive(Clone, Copy, Debug)]
struct Slot {
    pts: i64,
    dts: i64,
    duration: i64,
    keyframe: bool,
    /// Monotonic logical byte offset into [`ByteRing`].
    byte_pos: u64,
    len: usize,
}

/// Fixed chunk size for [`ByteRing`] (512 KiB). Small enough to avoid
/// power-of-two memory bloat while keeping chunk metadata negligible.
const CHUNK_SIZE: usize = 512 * 1024;
/// Minimum recycled chunks kept in the free-list so steady-state GOP evictions
/// never trigger heap allocations.
const MIN_SPARE_CHUNKS: usize = 4;
/// Upper bound on recycled chunks so memory from temporary VBR spikes is
/// returned to the allocator once the buffer settles.
const MAX_SPARE_CHUNKS: usize = 32;

/// Chunked circular byte arena that stores packet payloads without per-packet
/// heap allocations once warmed up, while growing linearly and releasing
/// excess chunks after bitrate spikes.
#[derive(Debug)]
struct ByteRing {
    chunks: VecDeque<Box<[u8]>>,
    spare: Vec<Box<[u8]>>,
    head: usize,
    len: usize,
    head_pos: u64,
}

impl ByteRing {
    fn new() -> Self {
        Self {
            chunks: VecDeque::new(),
            spare: Vec::new(),
            head: 0,
            len: 0,
            head_pos: 0,
        }
    }

    #[cfg(test)]
    fn capacity(&self) -> usize {
        (self.chunks.len() + self.spare.len()) * CHUNK_SIZE
    }

    fn len(&self) -> usize {
        self.len
    }

    fn max_spare_chunks(&self) -> usize {
        (self.chunks.len() / 16).clamp(MIN_SPARE_CHUNKS, MAX_SPARE_CHUNKS)
    }

    fn ensure_spare(&mut self, additional: usize) {
        let needed = self
            .head
            .saturating_add(self.len)
            .saturating_add(additional);
        let needed_chunks = needed.div_ceil(CHUNK_SIZE);
        while self.chunks.len() < needed_chunks {
            let chunk = self
                .spare
                .pop()
                .unwrap_or_else(|| vec![0u8; CHUNK_SIZE].into_boxed_slice());
            self.chunks.push_back(chunk);
        }
    }

    fn push(&mut self, data: &[u8]) -> u64 {
        let pos = self.head_pos + self.len as u64;
        if data.is_empty() {
            return pos;
        }
        self.ensure_spare(data.len());
        let mut abs = self.head + self.len;
        let mut remaining = data;
        while !remaining.is_empty() {
            let chunk_idx = abs / CHUNK_SIZE;
            let offset = abs % CHUNK_SIZE;
            let take = (CHUNK_SIZE - offset).min(remaining.len());
            self.chunks[chunk_idx][offset..offset + take].copy_from_slice(&remaining[..take]);
            remaining = &remaining[take..];
            abs += take;
        }
        self.len += data.len();
        pos
    }

    fn discard_front(&mut self, bytes: usize) {
        if bytes == 0 {
            return;
        }
        debug_assert!(bytes <= self.len);
        self.len -= bytes;
        self.head_pos += bytes as u64;
        if self.len == 0 {
            self.head = 0;
            while let Some(chunk) = self.chunks.pop_front() {
                if self.spare.len() < MIN_SPARE_CHUNKS {
                    self.spare.push(chunk);
                }
            }
            self.spare.truncate(MIN_SPARE_CHUNKS);
            return;
        }
        self.head += bytes;
        while self.head >= CHUNK_SIZE {
            self.head -= CHUNK_SIZE;
            if let Some(chunk) = self.chunks.pop_front()
                && self.spare.len() < self.max_spare_chunks()
            {
                self.spare.push(chunk);
            }
        }
        let limit = self.max_spare_chunks();
        if self.spare.len() > limit {
            self.spare.truncate(limit);
        }
    }

    fn read_arc(&self, byte_pos: u64, len: usize) -> Arc<[u8]> {
        if len == 0 {
            return Arc::from([]);
        }
        let rel = (byte_pos - self.head_pos) as usize;
        let abs = self.head + rel;
        let mut chunk_idx = abs / CHUNK_SIZE;
        let mut offset = abs % CHUNK_SIZE;
        if offset + len <= CHUNK_SIZE {
            return Arc::from(&self.chunks[chunk_idx][offset..offset + len]);
        }
        let mut out = Vec::with_capacity(len);
        let mut left = len;
        while left > 0 {
            let take = (CHUNK_SIZE - offset).min(left);
            out.extend_from_slice(&self.chunks[chunk_idx][offset..offset + take]);
            chunk_idx += 1;
            offset = 0;
            left -= take;
        }
        Arc::from(out)
    }
}

/// Ring buffer of encoded packets backed by a circular byte arena.
#[derive(Debug)]
pub struct ReplayBuffer {
    packets: VecDeque<Slot>,
    arena: ByteRing,
    /// Absolute index of `packets[0]` since the buffer was created.
    first_index: u64,
    /// Absolute indexes of the keyframes in `packets`, oldest first.
    keyframes: VecDeque<u64>,
    max_ticks: i64,
    max_bytes: usize,
}

impl ReplayBuffer {
    /// Keeps at least `max_ticks` of packets (one GOP more at most), unless
    /// that exceeds `max_bytes`: the byte limit wins.
    pub fn new(max_ticks: i64, max_bytes: usize) -> Self {
        Self {
            packets: VecDeque::new(),
            arena: ByteRing::new(),
            first_index: 0,
            keyframes: VecDeque::new(),
            max_ticks,
            max_bytes,
        }
    }

    /// Appends a packet (in decoding order) and evicts the GOPs that fell out
    /// of the limits. Packets before the first keyframe are dropped: they
    /// cannot be decoded.
    pub fn push(&mut self, packet: Packet) {
        self.push_slice(
            packet.pts,
            packet.dts,
            packet.duration,
            packet.keyframe,
            &packet.data,
        );
    }

    /// Appends an encoded packet directly from a borrowed byte slice without
    /// per-packet heap allocation once the ring arena has warmed up.
    pub fn push_slice(&mut self, pts: i64, dts: i64, duration: i64, keyframe: bool, data: &[u8]) {
        if keyframe {
            self.keyframes
                .push_back(self.first_index + self.packets.len() as u64);
        } else if self.keyframes.is_empty() {
            return;
        }
        let byte_pos = self.arena.push(data);
        self.packets.push_back(Slot {
            pts,
            dts,
            duration,
            keyframe,
            byte_pos,
            len: data.len(),
        });
        self.evict();
    }

    /// Packets covering the last `ticks`, starting on the latest keyframe at
    /// or before that point (or on the oldest one if the buffer is shorter).
    pub fn clip(&self, ticks: i64) -> Vec<Packet> {
        self.since(self.end().saturating_sub(ticks))
    }

    /// Packets covering `length_ticks` ending `ago_ticks` before the newest
    /// packet (BUF-06 rewind), starting on the latest keyframe at or before
    /// the range start.
    pub fn clip_range(&self, ago_ticks: i64, length_ticks: i64) -> Vec<Packet> {
        if ago_ticks <= 0 {
            return self.clip(length_ticks);
        }
        let end = self.end().saturating_sub(ago_ticks);
        let start = end.saturating_sub(length_ticks.max(0));
        let after = self
            .keyframes
            .partition_point(|&i| self.slot(i).dts <= start);
        let Some(&first) = self.keyframes.get(after.saturating_sub(1)) else {
            return Vec::new();
        };
        self.packets
            .range(self.offset(first)..)
            .take_while(|s| s.dts < end)
            .map(|s| Packet {
                pts: s.pts,
                dts: s.dts,
                duration: s.duration,
                keyframe: s.keyframe,
                data: self.arena.read_arc(s.byte_pos, s.len),
            })
            .collect()
    }

    /// Packets from the latest keyframe at or before `dts` (or from the
    /// oldest one if the buffer starts later), to align a track on another.
    pub fn since(&self, dts: i64) -> Vec<Packet> {
        let after = self.keyframes.partition_point(|&i| self.slot(i).dts <= dts);
        let Some(&first) = self.keyframes.get(after.saturating_sub(1)) else {
            return Vec::new();
        };
        self.packets
            .range(self.offset(first)..)
            .map(|s| Packet {
                pts: s.pts,
                dts: s.dts,
                duration: s.duration,
                keyframe: s.keyframe,
                data: self.arena.read_arc(s.byte_pos, s.len),
            })
            .collect()
    }

    /// Bytes of packet data held.
    pub fn bytes(&self) -> usize {
        self.arena.len()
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

    fn slot(&self, index: u64) -> &Slot {
        &self.packets[self.offset(index)]
    }

    fn evict(&mut self) {
        while let Some(&next) = self.keyframes.get(1) {
            // The oldest GOP goes if the rest still covers the duration, or
            // if the buffer is over its byte limit.
            let rest = self.end() - self.slot(next).dts;
            if rest < self.max_ticks && self.arena.len() <= self.max_bytes {
                return;
            }
            let count = self.offset(next);
            let mut evicted_bytes = 0usize;
            for slot in self.packets.drain(..count) {
                evicted_bytes += slot.len;
            }
            self.arena.discard_front(evicted_bytes);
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
        let mut payload = vec![0u8; size];
        for t in 0..count {
            payload.fill((t % 251) as u8);
            buffer.push_slice(t, t, 1, t % GOP == 0, &payload);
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
        assert_eq!(&*clip[0].data, &vec![((8 * GOP) % 251) as u8; 10][..]);
    }

    #[test]
    fn steady_state_reuses_ring_arena_across_wraparound() {
        let mut buffer = ReplayBuffer::new(2 * GOP, usize::MAX);
        // Warm up past one chunk (512 KiB) with 1 KiB packets so chunk
        // recycling is active.
        fill(&mut buffer, 10 * GOP, 1024);
        let steady_cap = buffer.arena.capacity();
        // Push many more GOPs across several chunk boundaries.
        let mut payload = vec![0u8; 1024];
        for t in (10 * GOP)..(40 * GOP) {
            payload.fill((t % 251) as u8);
            buffer.push_slice(t, t, 1, t % GOP == 0, &payload);
        }
        assert_eq!(buffer.arena.capacity(), steady_cap);
        let clip = buffer.clip(2 * GOP);
        assert!(!clip.is_empty());
        for p in &clip {
            assert_eq!(p.data.len(), 1024);
            assert!(p.data.iter().all(|&b| b == (p.dts % 251) as u8));
        }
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

    #[test]
    fn clip_range_rewinds_and_aligns_to_keyframe() {
        let mut buffer = ReplayBuffer::new(10 * GOP, usize::MAX);
        fill(&mut buffer, 10 * GOP, 10);
        // End is 600. 2*GOP (120) ending 3*GOP (180) ago -> [300..420).
        let clip = buffer.clip_range(3 * GOP, 2 * GOP);
        assert_eq!(clip.first().map(|p| p.dts), Some(5 * GOP));
        assert_eq!(clip.last().map(|p| p.dts), Some(7 * GOP - 1));
        assert!(clip[0].keyframe);
    }

    #[test]
    fn releases_excess_chunks_after_bitrate_spike() {
        let mut buffer = ReplayBuffer::new(2 * GOP, usize::MAX);
        // Spike: 3 GOPs of 64 KiB packets (~11.25 MiB total).
        let big = vec![0xABu8; 64 * 1024];
        for t in 0..(3 * GOP) {
            buffer.push_slice(t, t, 1, t % GOP == 0, &big);
        }
        let peak_cap = buffer.arena.capacity();
        assert!(peak_cap >= 16 * CHUNK_SIZE);

        // Settle back to small packets so the spike GOPs are evicted.
        let small = vec![0xCDu8; 1024];
        for t in (3 * GOP)..(7 * GOP) {
            buffer.push_slice(t, t, 1, t % GOP == 0, &small);
        }
        assert!(buffer.arena.capacity() < peak_cap / 2);
    }

    #[test]
    fn handles_packets_spanning_multiple_chunks() {
        let mut buffer = ReplayBuffer::new(2 * GOP, usize::MAX);
        let len = CHUNK_SIZE + 12_345;
        let payload: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
        buffer.push_slice(0, 0, 1, true, &payload);
        let clip = buffer.clip(GOP);
        assert_eq!(clip.len(), 1);
        assert_eq!(&*clip[0].data, &payload[..]);
    }
}
