//! Rolling disk-backed replay buffer of encoded packets (BUF-06).
//!
//! Stores video (track 0) and audio (tracks 1..N) packets in compact binary
//! segment files on disk (`seg-0000000000.spbuf`). Every segment starts on a
//! video keyframe, so old segments can be evicted by unlinking one file and
//! any time range (up to 2 hours) can be read back without re-encoding.
//!
//! All disk I/O runs on a dedicated `buffer-disk` background thread fed by a
//! bounded channel: the capture/encode critical path never blocks on disk I/O.

use std::collections::{HashSet, VecDeque};
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::Packet;

/// Bounded packet queue between encode threads and `buffer-disk`.
const QUEUE_CAP: usize = 1024;
/// On-disk packet record header size in bytes:
/// `track (u16) + flags (u16) + pts (i64) + dts (i64) + duration (i64) + len (u32)`.
const HEADER_LEN: usize = 32;
/// `flags` bit 0: packet is a keyframe.
const FLAG_KEYFRAME: u16 = 1;
/// Prefix for per-session temporary directories inside `config.dir`.
const SESSION_PREFIX: &str = "session-";

/// Configuration for [`DiskBuffer`].
#[derive(Clone, Debug)]
pub struct DiskBufferConfig {
    /// Base directory where a per-session folder of rolling segments is created.
    pub dir: PathBuf,
    /// Maximum replay duration kept, in video ticks (`time_base`).
    pub max_ticks: i64,
    /// Target duration of each rolling segment, in video ticks.
    pub segment_ticks: i64,
    /// Maximum total bytes kept on disk across all segments; wins over `max_ticks`.
    pub max_bytes: u64,
    /// Number of audio tracks (tracks `1..=audio_tracks`).
    pub audio_tracks: usize,
}

/// Video and audio packets extracted from a [`DiskBuffer`] range.
#[derive(Debug)]
pub struct DiskClip {
    pub video: Vec<Packet>,
    pub audio: Vec<Vec<Packet>>,
}

#[derive(Clone, Debug)]
struct SegmentMeta {
    seq: u64,
    path: PathBuf,
    start_dts: i64,
    end_dts: i64,
    bytes: u64,
}

struct SnapshotData {
    segments: Vec<SegmentMeta>,
    pinned_seqs: Vec<u64>,
}

enum Command {
    Packet {
        track: u16,
        pts: i64,
        dts: i64,
        duration: i64,
        keyframe: bool,
        data: Vec<u8>,
    },
    Snapshot(SyncSender<SnapshotData>),
    Stop,
}

/// Rolling disk-backed replay buffer (BUF-06).
///
/// Dropping it flushes and stops the background writer thread and removes its
/// temporary session directory.
pub struct DiskBuffer {
    tx: SyncSender<Command>,
    session_dir: PathBuf,
    audio_tracks: usize,
    duration_ticks: Arc<AtomicI64>,
    total_bytes: Arc<AtomicU64>,
    dropped: Arc<AtomicU64>,
    pinned: Arc<Mutex<HashSet<u64>>>,
    thread: Option<JoinHandle<()>>,
}

impl DiskBuffer {
    /// Starts a new rolling disk buffer inside `config.dir`.
    pub fn open(config: DiskBufferConfig) -> io::Result<Self> {
        fs::create_dir_all(&config.dir)?;
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let session_dir = config
            .dir
            .join(format!("{SESSION_PREFIX}{}-{nanos}", std::process::id()));
        fs::create_dir_all(&session_dir)?;

        let (tx, rx) = mpsc::sync_channel(QUEUE_CAP);
        let duration_ticks = Arc::new(AtomicI64::new(0));
        let total_bytes = Arc::new(AtomicU64::new(0));
        let dropped = Arc::new(AtomicU64::new(0));
        let pinned = Arc::new(Mutex::new(HashSet::new()));

        let writer_state = WriterState {
            session_dir: session_dir.clone(),
            max_ticks: config.max_ticks.max(1),
            segment_ticks: config.segment_ticks.max(1),
            max_bytes: config.max_bytes.max(1),
            closed: VecDeque::new(),
            deferred_deletes: Vec::new(),
            active: None,
            next_seq: 0,
            duration_ticks: Arc::clone(&duration_ticks),
            total_bytes: Arc::clone(&total_bytes),
            pinned: Arc::clone(&pinned),
        };
        let thread = thread::Builder::new()
            .name("buffer-disk".into())
            .spawn(move || writer_state.run(rx))?;

        Ok(Self {
            tx,
            session_dir,
            audio_tracks: config.audio_tracks,
            duration_ticks,
            total_bytes,
            dropped,
            pinned,
            thread: Some(thread),
        })
    }

    /// Removes orphaned `session-*` directories left behind by a previous
    /// crash inside `dir`. Best-effort; ignores missing directories and locked
    /// files belonging to another running instance.
    pub fn cleanup_stale_sessions(dir: &Path) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        let own_prefix = format!("{SESSION_PREFIX}{}-", std::process::id());
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if name.starts_with(SESSION_PREFIX) && !name.starts_with(&own_prefix) && path.is_dir() {
                let _ = fs::remove_dir_all(&path);
            }
        }
    }

    /// Non-blocking append of an encoded packet to track `track` (`0` = video,
    /// `1..=audio_tracks` = audio). Never blocks the caller; if the writer
    /// queue is full, increments [`Self::dropped_packets`].
    pub fn push_slice(
        &self,
        track: u16,
        pts: i64,
        dts: i64,
        duration: i64,
        keyframe: bool,
        data: &[u8],
    ) {
        let cmd = Command::Packet {
            track,
            pts,
            dts,
            duration,
            keyframe,
            data: data.to_vec(),
        };
        if self.tx.try_send(cmd).is_err() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Video ticks currently covered on disk.
    pub fn duration(&self) -> i64 {
        self.duration_ticks.load(Ordering::Relaxed)
    }

    /// Total bytes currently held on disk across all rolling segments.
    pub fn bytes(&self) -> u64 {
        self.total_bytes.load(Ordering::Relaxed)
    }

    /// Packets dropped because the disk writer queue was full.
    pub fn dropped_packets(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    /// Reads video and audio packets covering `length_ticks` ending `ago_ticks`
    /// before the newest video packet in the buffer (BUF-06 rewind).
    ///
    /// `audio_spans` receives the actual keyframe-aligned video span
    /// `(start_dts, end_dts)` in video ticks and returns `(start, end)` in each
    /// audio track's own time base.
    pub fn read_range(
        &self,
        ago_ticks: i64,
        length_ticks: i64,
        audio_spans: impl FnOnce(i64, i64) -> Vec<(i64, i64)>,
    ) -> io::Result<DiskClip> {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        self.tx
            .send(Command::Snapshot(reply_tx))
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "disk buffer writer stopped"))?;
        let snap = reply_rx
            .recv()
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "disk buffer writer stopped"))?;
        let _guard = PinGuard {
            pinned: Arc::clone(&self.pinned),
            seqs: snap.pinned_seqs,
        };

        let Some(last_seg) = snap.segments.last() else {
            return Ok(DiskClip {
                video: Vec::new(),
                audio: vec![Vec::new(); self.audio_tracks],
            });
        };
        let cut_end = last_seg.end_dts.saturating_sub(ago_ticks.max(0));
        let cut_start = cut_end.saturating_sub(length_ticks.max(0));

        // Find the first segment that may contain the keyframe at or before
        // `cut_start`, and the last segment that may contain `cut_end`.
        let first_idx = snap
            .segments
            .partition_point(|s| s.start_dts <= cut_start)
            .saturating_sub(1);
        let last_idx = snap
            .segments
            .partition_point(|s| s.start_dts < cut_end)
            .min(snap.segments.len())
            .saturating_sub(1)
            .max(first_idx);

        // Read one preceding segment for audio if available so audio packets
        // written just before a video keyframe rotation are never missed.
        let read_from = first_idx.saturating_sub(1);

        let mut raw_video = Vec::new();
        let mut raw_audio: Vec<Vec<Packet>> = vec![Vec::new(); self.audio_tracks];
        for (idx, seg) in snap
            .segments
            .iter()
            .enumerate()
            .take(last_idx + 1)
            .skip(read_from)
        {
            read_segment(&seg.path, idx >= first_idx, &mut raw_video, &mut raw_audio)?;
        }

        // Align video to the latest keyframe <= cut_start, up to dts < cut_end.
        let kf_idx = raw_video
            .iter()
            .enumerate()
            .filter(|(_, p)| p.keyframe && p.dts <= cut_start)
            .map(|(i, _)| i)
            .next_back()
            .or_else(|| raw_video.iter().position(|p| p.keyframe));
        let Some(kf_idx) = kf_idx else {
            return Ok(DiskClip {
                video: Vec::new(),
                audio: vec![Vec::new(); self.audio_tracks],
            });
        };
        let mut video: Vec<Packet> = raw_video
            .into_iter()
            .skip(kf_idx)
            .take_while(|p| p.dts < cut_end)
            .collect();
        if video.is_empty() {
            return Ok(DiskClip {
                video: Vec::new(),
                audio: vec![Vec::new(); self.audio_tracks],
            });
        }
        // Ensure the first packet is always a keyframe.
        if !video[0].keyframe {
            video.clear();
            return Ok(DiskClip {
                video,
                audio: vec![Vec::new(); self.audio_tracks],
            });
        }

        let span_start = video[0].dts;
        let span_end = video.last().map_or(span_start, |p| p.dts + p.duration);
        let spans = audio_spans(span_start, span_end);
        for (track_packets, &(a_start, a_end)) in raw_audio.iter_mut().zip(&spans) {
            track_packets.retain(|p| p.pts >= a_start && p.pts < a_end);
        }

        Ok(DiskClip {
            video,
            audio: raw_audio,
        })
    }
}

impl Drop for DiskBuffer {
    fn drop(&mut self) {
        let _ = self.tx.send(Command::Stop);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
        let _ = fs::remove_dir_all(&self.session_dir);
    }
}

struct PinGuard {
    pinned: Arc<Mutex<HashSet<u64>>>,
    seqs: Vec<u64>,
}

impl Drop for PinGuard {
    fn drop(&mut self) {
        if let Ok(mut set) = self.pinned.lock() {
            for seq in &self.seqs {
                set.remove(seq);
            }
        }
    }
}

struct ActiveSegment {
    meta: SegmentMeta,
    writer: BufWriter<File>,
}

struct WriterState {
    session_dir: PathBuf,
    max_ticks: i64,
    segment_ticks: i64,
    max_bytes: u64,
    closed: VecDeque<SegmentMeta>,
    deferred_deletes: Vec<(u64, PathBuf)>,
    active: Option<ActiveSegment>,
    next_seq: u64,
    duration_ticks: Arc<AtomicI64>,
    total_bytes: Arc<AtomicU64>,
    pinned: Arc<Mutex<HashSet<u64>>>,
}

impl WriterState {
    fn run(mut self, rx: mpsc::Receiver<Command>) {
        for cmd in rx {
            match cmd {
                Command::Packet {
                    track,
                    pts,
                    dts,
                    duration,
                    keyframe,
                    data,
                } => self.write_packet(track, pts, dts, duration, keyframe, &data),
                Command::Snapshot(reply) => {
                    let snap = self.snapshot();
                    let _ = reply.send(snap);
                }
                Command::Stop => break,
            }
        }
        if let Some(mut active) = self.active.take() {
            let _ = active.writer.flush();
        }
    }

    fn write_packet(
        &mut self,
        track: u16,
        pts: i64,
        dts: i64,
        duration: i64,
        keyframe: bool,
        data: &[u8],
    ) {
        if track == 0 {
            if self.active.is_none() {
                if !keyframe {
                    // Drop video packets before the first keyframe.
                    return;
                }
                if self.open_segment(dts).is_err() {
                    return;
                }
            } else if keyframe
                && let Some(active) = &self.active
                && dts.saturating_sub(active.meta.start_dts) >= self.segment_ticks
            {
                self.rotate(dts);
            }
        } else if self.active.is_none() {
            // Wait until video has started the first segment.
            return;
        }

        let Some(active) = self.active.as_mut() else {
            return;
        };
        let Ok(len) = u32::try_from(data.len()) else {
            return;
        };
        let mut header = [0u8; HEADER_LEN];
        let flags = if keyframe { FLAG_KEYFRAME } else { 0 };
        header[0..2].copy_from_slice(&track.to_le_bytes());
        header[2..4].copy_from_slice(&flags.to_le_bytes());
        header[4..12].copy_from_slice(&pts.to_le_bytes());
        header[12..20].copy_from_slice(&dts.to_le_bytes());
        header[20..28].copy_from_slice(&duration.to_le_bytes());
        header[28..32].copy_from_slice(&len.to_le_bytes());

        if active.writer.write_all(&header).is_err() || active.writer.write_all(data).is_err() {
            return;
        }
        let written = (HEADER_LEN + data.len()) as u64;
        active.meta.bytes = active.meta.bytes.saturating_add(written);
        if track == 0 {
            let end = dts.saturating_add(duration);
            if end > active.meta.end_dts {
                active.meta.end_dts = end;
            }
        }
        self.update_stats();
    }

    fn open_segment(&mut self, start_dts: i64) -> io::Result<()> {
        let seq = self.next_seq;
        self.next_seq += 1;
        let path = self.session_dir.join(format!("seg-{seq:010}.spbuf"));
        let file = File::create(&path)?;
        self.active = Some(ActiveSegment {
            meta: SegmentMeta {
                seq,
                path,
                start_dts,
                end_dts: start_dts,
                bytes: 0,
            },
            writer: BufWriter::with_capacity(64 * 1024, file),
        });
        Ok(())
    }

    fn rotate(&mut self, next_start_dts: i64) {
        if let Some(mut active) = self.active.take() {
            let _ = active.writer.flush();
            self.closed.push_back(active.meta);
        }
        let _ = self.open_segment(next_start_dts);
        self.evict();
        self.update_stats();
    }

    fn evict(&mut self) {
        let pinned = self.pinned.lock().map(|s| s.clone()).unwrap_or_default();

        // Retry any deletions that were deferred because a reader pinned them.
        self.deferred_deletes.retain(|(seq, path)| {
            if pinned.contains(seq) {
                true
            } else {
                let _ = fs::remove_file(path);
                false
            }
        });

        let latest_end = self
            .active
            .as_ref()
            .map(|a| a.meta.end_dts)
            .or_else(|| self.closed.back().map(|s| s.end_dts))
            .unwrap_or(0);

        // Keep at least one closed segment when possible so short clips right
        // after a rotation still have history, unless the byte cap requires
        // evicting it.
        while self.closed.len() > 1 {
            let total_bytes = self.compute_bytes();
            let rest_ticks = self
                .closed
                .get(1)
                .map(|next| latest_end.saturating_sub(next.start_dts))
                .unwrap_or(0);
            if rest_ticks < self.max_ticks && total_bytes <= self.max_bytes {
                break;
            }
            let Some(old) = self.closed.pop_front() else {
                break;
            };
            if pinned.contains(&old.seq) {
                self.deferred_deletes.push((old.seq, old.path));
            } else {
                let _ = fs::remove_file(&old.path);
            }
        }
        // If a single closed segment still exceeds max_bytes, evict it too.
        if self.closed.len() == 1
            && self.compute_bytes() > self.max_bytes
            && let Some(old) = self.closed.pop_front()
        {
            if pinned.contains(&old.seq) {
                self.deferred_deletes.push((old.seq, old.path));
            } else {
                let _ = fs::remove_file(&old.path);
            }
        }
    }

    fn snapshot(&mut self) -> SnapshotData {
        if let Some(active) = self.active.as_mut() {
            let _ = active.writer.flush();
        }
        let mut segments: Vec<SegmentMeta> = self.closed.iter().cloned().collect();
        if let Some(active) = &self.active
            && active.meta.bytes > 0
        {
            segments.push(active.meta.clone());
        }
        let pinned_seqs: Vec<u64> = segments.iter().map(|s| s.seq).collect();
        if let Ok(mut set) = self.pinned.lock() {
            for &seq in &pinned_seqs {
                set.insert(seq);
            }
        }
        SnapshotData {
            segments,
            pinned_seqs,
        }
    }

    fn compute_bytes(&self) -> u64 {
        let closed: u64 = self.closed.iter().map(|s| s.bytes).sum();
        let active = self.active.as_ref().map_or(0, |a| a.meta.bytes);
        closed.saturating_add(active)
    }

    fn update_stats(&self) {
        let first_start = self
            .closed
            .front()
            .map(|s| s.start_dts)
            .or_else(|| self.active.as_ref().map(|a| a.meta.start_dts));
        let last_end = self
            .active
            .as_ref()
            .map(|a| a.meta.end_dts)
            .or_else(|| self.closed.back().map(|s| s.end_dts));
        let dur = match (first_start, last_end) {
            (Some(s), Some(e)) => e.saturating_sub(s).max(0),
            _ => 0,
        };
        self.duration_ticks.store(dur, Ordering::Relaxed);
        self.total_bytes
            .store(self.compute_bytes(), Ordering::Relaxed);
    }
}

fn read_segment(
    path: &Path,
    keep_video: bool,
    video: &mut Vec<Packet>,
    audio: &mut [Vec<Packet>],
) -> io::Result<()> {
    let file = File::open(path)?;
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let mut header = [0u8; HEADER_LEN];
    loop {
        match reader.read_exact(&mut header) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(e),
        }
        let track = u16::from_le_bytes([header[0], header[1]]);
        let flags = u16::from_le_bytes([header[2], header[3]]);
        let pts = i64::from_le_bytes(header[4..12].try_into().unwrap_or([0; 8]));
        let dts = i64::from_le_bytes(header[12..20].try_into().unwrap_or([0; 8]));
        let duration = i64::from_le_bytes(header[20..28].try_into().unwrap_or([0; 8]));
        let len = u32::from_le_bytes(header[28..32].try_into().unwrap_or([0; 4])) as usize;

        let mut data = vec![0u8; len];
        match reader.read_exact(&mut data) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(e),
        }
        let pkt = Packet {
            pts,
            dts,
            duration,
            keyframe: flags & FLAG_KEYFRAME != 0,
            data: Arc::from(data),
        };
        if track == 0 {
            if keep_video {
                video.push(pkt);
            }
        } else if let Some(dest) = audio.get_mut((track - 1) as usize) {
            dest.push(pkt);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("spool-diskbuf-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn rolls_segments_evicts_old_ones_and_reads_rewind_ranges() {
        let dir = temp_dir("rewind");
        let buf = DiskBuffer::open(DiskBufferConfig {
            dir: dir.clone(),
            // Keep 40 ticks max, 10 ticks per segment (GOP = 5 ticks).
            max_ticks: 40,
            segment_ticks: 10,
            max_bytes: u64::MAX,
            audio_tracks: 1,
        })
        .unwrap();

        // Push 100 video ticks (0..100, keyframe every 5 ticks) and 1 audio
        // packet per video tick (scaled ×10).
        for t in 0..100i64 {
            let payload = vec![(t % 251) as u8; 64];
            buf.push_slice(0, t, t, 1, t % 5 == 0, &payload);
            buf.push_slice(1, t * 10, t * 10, 10, true, &[(t % 251) as u8; 16]);
        }

        // Read the last 20 ticks (80..100).
        let recent = buf
            .read_range(0, 20, |s, e| vec![(s * 10, e * 10)])
            .unwrap();
        assert_eq!(recent.video.first().map(|p| p.dts), Some(80));
        assert_eq!(recent.video.last().map(|p| p.dts), Some(99));
        assert!(recent.video[0].keyframe);
        assert_eq!(recent.audio[0].first().map(|p| p.pts), Some(800));
        assert_eq!(recent.audio[0].last().map(|p| p.pts), Some(990));

        // Steam-style rewind: 15 ticks ending 20 ticks ago -> [65..80),
        // aligned to keyframe at 65.
        let rewound = buf
            .read_range(20, 15, |s, e| vec![(s * 10, e * 10)])
            .unwrap();
        assert_eq!(rewound.video.first().map(|p| p.dts), Some(65));
        assert_eq!(rewound.video.last().map(|p| p.dts), Some(79));
        assert!(rewound.video[0].keyframe);
        assert_eq!(rewound.audio[0].first().map(|p| p.pts), Some(650));
        assert_eq!(rewound.audio[0].last().map(|p| p.pts), Some(790));

        // Old segments were evicted: duration stays bounded near max_ticks + segment_ticks.
        assert!(buf.duration() <= 60, "duration was {}", buf.duration());

        let session = buf.session_dir.clone();
        drop(buf);
        assert!(!session.exists(), "session directory cleaned up on drop");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn enforces_max_bytes_cap() {
        let dir = temp_dir("cap");
        let buf = DiskBuffer::open(DiskBufferConfig {
            dir: dir.clone(),
            max_ticks: 10_000,
            segment_ticks: 10,
            // ~2 segments worth of 1 KiB packets.
            max_bytes: 25 * 1024,
            audio_tracks: 0,
        })
        .unwrap();

        let payload = vec![0xAB; 1024];
        for t in 0..100i64 {
            buf.push_slice(0, t, t, 1, t % 10 == 0, &payload);
        }
        // Trigger a snapshot so the writer catches up.
        // 100 packets (~105 KiB) were pushed; eviction keeps at most
        // max_bytes + one active segment (~36 KiB).
        let clip = buf.read_range(0, 10, |_, _| Vec::new()).unwrap();
        assert!(!clip.video.is_empty());
        assert!(buf.bytes() <= 37 * 1024, "bytes = {}", buf.bytes());

        drop(buf);
        let _ = fs::remove_dir_all(&dir);
    }
}
