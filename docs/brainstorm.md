# Brainstorm

Raw design notes: ideas, differentiators, technical leads, risks. This document is deliberately broad; whatever is retained moves to [features.md](./features.md), [architecture.md](./architecture.md) and the [roadmap](./roadmap.md).

---

## 1. Why Rust?

- **Predictable performance**: no GC, no pauses, fine control over allocations. Essential for a process that runs constantly while the user plays.
- **Minimal memory footprint**: a Rust capture daemon fits in a few dozen MB, where Electron/CEF clients use hundreds.
- **Memory safety**: a daemon crash = lost clips. The type system and ownership drastically reduce that class of bugs.
- **First-class FFI**: direct access to Windows APIs (Microsoft's official `windows` crate), FFmpeg, NVENC/AMF/oneVPL, PipeWire, Vulkan.
- **Fearless concurrency**: multi-threaded pipeline (capture → conversion → encoding → buffer → mux → upload) without data races.
- **A mature ecosystem** for what we need: `tokio`, `serde`, `tracing`, `rusqlite`, `opendal`, `tauri`, `windows`, `ash`…

## 2. Possible differentiators

### Retained (product core)
- **BYO storage**: Google Drive, OneDrive, Dropbox, S3/R2/B2, WebDAV/Nextcloud, SFTP. *No major competitor does this.*
- **One JSON sidecar per clip** (`clip.mp4` + `clip.spool.json`): the library can be rebuilt from any storage → full portability, multi-PC.
- **Target-size export**: "give me a file under 10 MB for Discord" → automatic two-pass encode at the right bitrate.
- **Per-application audio capture**: record the game without Discord, or Discord on a separate track.
- **Daemon separate from the UI**: the (heavier) interface only runs when needed; the daemon stays minimal.
- **Free software (GPL-3.0) + plugins** for game integrations and storage backends.
- **No account, no ads, no watermark.**

### To explore
- **Disk-backed "rewind" timeline** (Steam-style): long buffer (30 min – 2 h) on disk in segments, with markers; scroll back in time and cut afterwards.
- **Manual markers**: one key to "mark" a moment without saving right away; review markers at the end of the session.
- **Session summary**: at the end of a match, "3 marked moments, 2 auto-clips — review them?".
- **Gamepad clipping**: a button combo (useful on Steam Deck / controller games).
- **"Pretty" share link**: self-hostable `spool-share` server (a simple player page + OpenGraph tags for Discord/X embeds).
- **Cloudflare R2 as the recommended sharing backend**: no egress fees, direct `.mp4` links that embed natively in Discord.
- **Optional end-to-end encryption** (via `age`) for private cloud backups.
- **"No game = no capture" mode**: the buffer only runs when a game is detected → zero cost on the desktop.
- **Deferred compression**: clips are saved at high bitrate, then re-encoded (AV1/HEVC) in the background when the PC is idle to save space.
- **Deduplication**: content hashing to avoid duplicates during sync.
- **Local AI highlight detection** (ONNX): audio peaks, kill-feed OCR, "Victory/Defeat" screens.
- **Auto-montage**: "make me a 60 s video with this week's best moments".
- **Smart 9:16 reframing**: track the point of interest (crosshair, character) for vertical formats.
- **Scriptable CLI**: `spool clip --last 30s --tag ace`, usable from Stream Deck, AutoHotkey, scripts.
- **Local API** for Stream Deck / macro pads.
- **Instant GIF / animated WebP** for short reactions.
- **Webcam picture-in-picture** for creators.
- **Per-game settings** (profiles): bitrate, FPS, buffer length, audio tracks, destination folder.

### Rejected (for now)
- Built-in social network → see non-goals in [vision.md](./vision.md).
- DirectX/Vulkan injection ("game hook" capture) → anti-cheat risk. We use Windows.Graphics.Capture.
- Reading game memory for auto-clipping → ban risk.

## 3. Key technical leads

### Video capture
- **Windows**: `Windows.Graphics.Capture` (WGC) — official API, anti-cheat compatible, window or monitor capture, D3D11 texture straight on the GPU. Fallback: DXGI Desktop Duplication.
- **Linux**: PipeWire via `xdg-desktop-portal` (Wayland, DMA-BUF zero-copy), KMS grab (like GPU Screen Recorder), X11 as fallback.
- **macOS** (far future): ScreenCaptureKit.

### Zero-copy pipeline
Capture (BGRA/RGBA or FP16 HDR GPU texture) → GPU color conversion (NV12 / P010) → hardware encoder reading the texture directly. **No raw frame ever goes through CPU RAM.** This is *the* number one performance factor.

### Encoding
- Hardware: NVENC (NVIDIA), AMF (AMD), QSV/oneVPL (Intel), VAAPI and Vulkan Video (Linux), Media Foundation (generic Windows fallback).
- Software (fallback): x264 / SVT-AV1.
- Pragmatic approach: **FFmpeg (libav\*) first**, through Rust bindings — it already handles D3D11 `hwframes` → NVENC/AMF/QSV zero-copy. Native backends later if a benchmark justifies it. See [ADR-0004](./adr/0004-ffmpeg-first-encoding.md).

### Replay buffer
- Store **encoded packets** (not raw frames) in a RAM ring buffer, indexed by keyframe.
- Saving = find the keyframe ≤ requested start, then **remux without re-encoding** → near-instant.
- Disk-backed buffer option (rolling segments) for long durations.

### Audio
- Windows: WASAPI loopback (system), **process loopback** (Windows 10 2004+) to capture a specific application, WASAPI capture for the microphone.
- Linux: PipeWire (per-application nodes).
- Encoding: AAC (MP4, maximum compatibility) by default, Opus optional (MKV/WebM).
- A/V sync on a common clock (QPC on Windows, `CLOCK_MONOTONIC` on Linux) with drift correction.

### Interface
- UI-less capture daemon (tray icon) + UI application launched on demand.
- UI: **Tauri 2 + Svelte 5** (native video playback through the webview's `<video>`, rich editor). See [ADR-0003](./adr/0003-tauri-ui.md).

### Storage
- **Apache OpenDAL**: one abstraction for local, S3, GCS, Azure, Google Drive, OneDrive, Dropbox, WebDAV, SFTP… See [ADR-0005](./adr/0005-opendal-storage.md).
- Local SQLite index + JSON sidecars.

## 4. Identified risks

| Risk | Impact | Mitigation |
|---|---|---|
| Complexity of multi-GPU zero-copy capture | High | Start with FFmpeg + WGC + D3D11, spike in phase 0 |
| Anti-cheats blocking capture | High | Official APIs only (WGC), regular tests on EAC/BattlEye/Vanguard games |
| Exclusive fullscreen not capturable / overlay impossible | Medium | Most modern games use the *flip model* / borderless; document the limitation |
| NVENC session limit on consumer GPUs | Medium | A single session for the buffer, reused for recording |
| Google / Microsoft OAuth verification | Medium | `drive.file` scope (non-sensitive); document the process; allow a custom client ID |
| Windows code signing (SmartScreen) | Medium | Certificate budget, or winget/Scoop distribution at first |
| Licensing (FFmpeg, vendor SDKs) | Low | Project is GPL-3.0 ([ADR-0007](./adr/0007-gpl-3-license.md)); FFmpeg (GPL build) and SDK headers are compatible; checked by `cargo deny` |
| Scope creep | High | Strict phased roadmap, minimal MVP (replay buffer + hotkey) |
| A/V drift on long sessions | Medium | Single clock, automated endurance tests |
| Poor HDR handling (washed-out clips) | Low | FP16 capture + tone-mapping for SDR export |

## 5. Naming (for the record)

**Spool** is retained: a reel of film turning continuously, like the replay buffer. Short, easy to pronounce in English and French, evokes recording. The daemon binary is `spoold`, the CLI `spool`.
