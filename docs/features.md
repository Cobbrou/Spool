# Feature catalog

Exhaustive list of planned features, each with a stable identifier, a priority and a target phase.

- **Priority (MoSCoW)**: `M` Must · `S` Should · `C` Could · `W` Won't (for now)
- **Phase**: see [roadmap.md](./roadmap.md)
- **Inspired by**: reference application(s) (see [competitive-analysis.md](./competitive-analysis.md))

Identifiers (`CAP-01`, `BUF-02`…) are reused in issues, PRs and commits.

---

## CAP — Video capture

| ID | Feature | Description | Inspired by | Prio | Phase |
|---|---|---|---|---|---|
| CAP-01 | Full-monitor capture | Capture a monitor via Windows.Graphics.Capture | All | M | P1 |
| CAP-02 | Window / target-game capture | Capture only the game window (ignores notifications and other windows); phase 1: the game is named by its executable in `config.toml` | OBS, Medal | M | P1 |
| CAP-03 | DXGI Desktop Duplication fallback | When WGC is unavailable (old Windows builds, edge cases) | OBS | S | P1 |
| CAP-04 | Automatic source selection | Follows the detected foreground game | Medal, Outplayed | S | P2 |
| CAP-05 | Configurable resolution and FPS | 720p → 4K, 30 → 240 fps, GPU scaling | All | M | P1 (≤1440p60) / P4 (4K, 120+) |
| CAP-06 | HDR capture | FP16 / scRGB capture, 10-bit encoding (P010), HDR metadata | NVIDIA, OBS | S | P4 |
| CAP-07 | HDR → SDR tone-mapping | Export clips that look right everywhere | — | S | P4 |
| CAP-08 | Cursor shown / hidden | Option to include the cursor | OBS | C | P2 |
| CAP-09 | Multi-monitor | Monitor choice, follow the game's monitor | All | S | P2 |
| CAP-10 | Webcam overlay | Configurable picture-in-picture | AMD, OBS | C | P6 |
| CAP-11 | Linux capture | PipeWire / portal, KMS, X11 | GSR, OBS | M | P5 |
| CAP-12 | macOS capture | ScreenCaptureKit | OBS | C | P8 |
| CAP-13 | Aspect-ratio-preserving scaling | Letterbox/pillarbox in `Nv12Converter` (`VideoProcessorSetStreamDestRect`) when source and target aspect ratios differ | OBS | S | P4 |

## ENC — Encoding

| ID | Feature | Description | Inspired by | Prio | Phase |
|---|---|---|---|---|---|
| ENC-01 | NVENC hardware encoding | Zero-copy from D3D11 texture | NVIDIA | M | P1 |
| ENC-02 | AMF hardware encoding | Same for AMD | AMD | M | P1 |
| ENC-03 | QSV / oneVPL hardware encoding | Same for Intel (iGPU and Arc) | OBS | M | P1 |
| ENC-04 | Software fallback | When no hardware encoder exists: x264 (H.264) or SVT-AV1 | OBS | S | P1 |
| ENC-05 | H.264 | Default codec (maximum compatibility) | All | M | P1 |
| ENC-06 | HEVC | Better quality/size | NVIDIA, AMD | S | P4 |
| ENC-07 | AV1 | Best quality/size, recent GPUs | NVIDIA, AMD, OBS | S | P4 |
| ENC-08 | Rate control | CBR / VBR / CQP, quality presets "Low / Medium / High / Ultra / Custom" | All | M | P1 |
| ENC-09 | Automatic capability detection | Probe available encoders and suggest the best settings | Medal | S | P2 |
| ENC-10 | VAAPI / Vulkan Video encoding | Linux | GSR | M | P5 |

## AUD — Audio

| ID | Feature | Description | Inspired by | Prio | Phase |
|---|---|---|---|---|---|
| AUD-01 | System audio (loopback) | WASAPI loopback of the default device | All | M | P1 |
| AUD-02 | Microphone | Capture of the selected microphone; a clip's first audio track mixes it with system audio (ADR-0024) | All | M | P1 |
| AUD-03 | Separate tracks | Game / mic / voice chat on distinct tracks | NVIDIA, OBS | S | P4 |
| AUD-04 | Per-application audio | Process loopback: game only, exclude Discord, etc. | Xbox GB, OBS, Steam | S | P4 |
| AUD-05 | Push-to-talk / mic mute | Hotkey to mute or enable the microphone | Medal, NVIDIA | S | P4 |
| AUD-06 | Per-track volume | Gain per source, at capture and on export | OBS | S | P4 |
| AUD-07 | Mic noise suppression | Local noise removal (RNNoise-like) | OBS | C | P7 |
| AUD-08 | Linux audio | PipeWire, per-application nodes | GSR | M | P5 |

## BUF — Replay buffer & recording

| ID | Feature | Description | Inspired by | Prio | Phase |
|---|---|---|---|---|---|
| BUF-01 | In-RAM replay buffer | Ring buffer of encoded packets, configurable length (15 s → 10 min) | All | M | P1 |
| BUF-02 | Instant save | Hotkey → clip of the last N seconds, no re-encoding | All | M | P1 |
| BUF-03 | Multiple durations | One hotkey for "30 s", another for "2 min" | Medal | S | P2 |
| BUF-04 | "Before + after" clip | Save N s before and keep recording M s after the key press | Medal | C | P4 |
| BUF-05 | Manual recording | Start/stop a full recording, crash-safe writing (fragmented MP4/MKV) | All | S | P2 |
| BUF-06 | Long disk-backed buffer | Rolling segments (30 min → 2 h), Steam-style "rewind" | Steam | S | P4 |
| BUF-07 | Manual markers | "Mark this moment" hotkey without saving | Steam, Outplayed | S | P4 |
| BUF-08 | Buffer only while gaming | The pipeline only runs when a game is detected | — | S | P2 |
| BUF-09 | Automatic pause | Pause on lock screen, minimized game, inactivity | — | C | P4 |
| BUF-10 | Disk-space guard | Check free space (`GetDiskFreeSpaceExW`) before saving clips or starting manual recordings to warn/abort cleanly instead of writing truncated MP4s | OBS | S | P4 |
| BUF-11 | Pipeline health & latency counters | Atomic counters for `RecorderTap` drops, audio discontinuities and thread health exposed in `spool status` and debug logs | OBS | C | P4 |

## GAME — Game detection & profiles

| ID | Feature | Description | Inspired by | Prio | Phase |
|---|---|---|---|---|---|
| GAME-01 | Game detection | Foreground process + known-games database + Steam/Epic/GOG/Battle.net libraries | Medal, NVIDIA | M | P2 |
| GAME-02 | Add a game manually | "Treat this executable as a game" | Medal | M | P2 |
| GAME-03 | Per-game profiles | Bitrate, FPS, buffer length, audio tracks, folder, upload rules | Outplayed | S | P2 |
| GAME-04 | Game metadata | Name, icon, cover art for the library | Medal, Steam | S | P2 |
| GAME-05 | Exclusion list | Never capture certain applications (banking, password manager) | — | S | P2 |

## AUTO — Automation & intelligence

| ID | Feature | Description | Inspired by | Prio | Phase |
|---|---|---|---|---|---|
| AUTO-01 | Official game integrations | Public APIs: League of Legends Live Client Data API, CS2 / Dota 2 Game State Integration… | Medal, Outplayed | S | P7 |
| AUTO-02 | Event-based auto-clip | Rules like "on kill / multi-kill / win → clip X s" | Medal, Outplayed, NVIDIA Highlights | S | P7 |
| AUTO-03 | Automatic markers | Events shown on the timeline | Steam, Outplayed | S | P7 |
| AUTO-04 | Local heuristic detection | Audio peaks, scene changes | — | C | P7 |
| AUTO-05 | Local AI detection | ONNX models (kill-feed OCR, victory screens) | Medal, Powder | C | P7 |
| AUTO-06 | Session summary | "4 moments this match — review them?" | — | C | P7 |
| AUTO-07 | Auto-montage | Automatic compilation of best moments | Medal, Outplayed | C | P7 |

## LIB — Library

| ID | Feature | Description | Inspired by | Prio | Phase |
|---|---|---|---|---|---|
| LIB-01 | Clip index | Local SQLite database (game, date, duration, tags, location(s), sync state) | All | M | P2 |
| LIB-02 | JSON sidecar | `clip.spool.json` next to each clip, portable source of truth | — | M | P2 |
| LIB-03 | Thumbnails & hover preview | Generated in the background with hardware decoding | Medal | M | P2 |
| LIB-04 | Built-in player | Playback, scrubbing, speed, audio-track selection | All | M | P2 |
| LIB-05 | Sort, filters, search | By game, date, duration, tags, favorites, location (once clips have remote copies, phase 3) | Medal | M | P2 |
| LIB-06 | Tags & favorites | Manual organization | Medal | S | P2 |
| LIB-07 | Automatic retention | "Delete non-favorite clips older than 30 days", local disk quota | Outplayed, Steam | S | P2 |
| LIB-08 | Library rebuild | Re-index from a folder or remote storage via sidecars | — | S | P3 |
| LIB-09 | Screenshots | Image capture with a hotkey, integrated into the library | All | S | P2 |
| LIB-10 | Deferred compression | Background AV1/HEVC re-encode to save space | — | C | P4 |
| LIB-11 | Library self-healing & thumbnail skip cache | On `SQLITE_CORRUPT`, rename `library.db` to `.corrupt` and rebuild from sidecars automatically; track undecodable thumbnails by `(clip_id, mtime)` to avoid repeated failures | — | S | P4 |
| LIB-12 | Custom clip titles & notes | Inline custom titles and notes stored in the sidecar JSON | Medal | C | P4 |
| LIB-13 | Library power views & batch actions | Multi-select (`Shift+Click`, `Ctrl+Click`, `Ctrl+A`) for bulk delete/favorite/tag, date-grouped headers, compact list/table view, per-game disk usage breakdown in sidebar, right-click card context menu, inline tag editing with autocomplete in Inspector | Medal, Outplayed | S | P4 |

## EDT — Editing & export

| ID | Feature | Description | Inspired by | Prio | Phase |
|---|---|---|---|---|---|
| EDT-01 | Lossless trim | Cut on keyframes, no re-encoding | All | M | P2 |
| EDT-02 | Frame-accurate trim ("smart render") | Re-encode only the first GOP | — | S | P6 |
| EDT-03 | Target-size export | Re-encode on the GPU to stay under X MB (Discord presets), a second pass at a corrected bitrate when needed | — | M | P3 |
| EDT-04 | Export presets | Discord, YouTube, Shorts/TikTok, X, "Original"; phase 3: Discord (10 MB), Nitro Basic (50 MB), Nitro (500 MB) | Medal | S | P3 (basic) / P6 |
| EDT-05 | 9:16 crop | Vertical format, animatable frame position | Medal | S | P6 |
| EDT-06 | Text, titles, stickers | Simple overlays | Medal | C | P6 |
| EDT-07 | Speed, slow motion, zoom | Basic effects | Medal | C | P6 |
| EDT-08 | Multi-clip montage | Timeline, simple transitions | Medal, Outplayed | S | P6 |
| EDT-09 | Audio mixing | Per-track volume, mute, background music | Medal | S | P6 |
| EDT-10 | GIF / animated WebP export | Short reaction clips | AMD, Medal | C | P6 |
| EDT-11 | Smart 9:16 reframing | Automatic point-of-interest tracking | — | C | P7 |
| EDT-12 | Interactive trim timeline & NLE playback | Clickable/draggable In/Out handles, frame-by-frame stepping (`,` / `.`), loop-selection playback, `M`/`J`/`K`/`L` shuttle keys, persisted volume/mute, Prev/Next clip stepping (`[`/`]` or `PageUp`/`PageDown`) and grid keyboard navigation | LosslessCut, Medal | S | P4 |

## STO — Storage

| ID | Feature | Description | Inspired by | Prio | Phase |
|---|---|---|---|---|---|
| STO-01 | Local storage | Configurable folder, `Game/YYYY-MM/` layout | All | M | P1 |
| STO-02 | Storage abstraction | `StorageBackend` trait (via OpenDAL); backends added, signed in, tested and given an upload rule from the window's settings | — | M | P3 |
| STO-03 | Google Drive | OAuth PKCE, `drive.file` scope, resumable upload | — | M | P3 |
| STO-04 | S3-compatible | AWS S3, Cloudflare R2, Backblaze B2, MinIO, Wasabi | — | M | P3 |
| STO-05 | WebDAV / Nextcloud | Self-hosted | — | S | P3 |
| STO-06 | OneDrive / Dropbox | OAuth | Xbox GB (OneDrive) | S | P3 |
| STO-07 | SFTP | Personal server / NAS | — | C | P3 |
| STO-08 | Sync engine | Persistent upload queue, resume, retry, bandwidth limit | — | M | P3 |
| STO-09 | Pause while gaming | No upload during a match (or throttled bandwidth) | — | M | P3 |
| STO-10 | Sync rules | "Upload favorites", "delete locally 7 days after upload", per game | — | S | P3 |
| STO-11 | Client-side encryption | Optional `age` encryption before upload | — | C | P4 |
| STO-12 | Multiple destinations | One clip on several backends (e.g. NAS + Drive) | — | C | P4 |

## SHR — Sharing

| ID | Feature | Description | Inspired by | Prio | Phase |
|---|---|---|---|---|---|
| SHR-01 | Copy file to clipboard | Direct drag-and-drop into Discord | Medal | M | P2 |
| SHR-02 | Share link | Public link via the backend (Drive "anyone with the link", presigned or public S3 URL) | Medal | M | P3 |
| SHR-03 | Discord webhook | Post a clip / link to a channel | Medal | S | P3 |
| SHR-04 | YouTube upload | YouTube Data API | Medal, GeForce Experience | C | P6 |
| SHR-05 | TikTok / X sharing | Via their APIs where available, otherwise export + open the site | Medal | C | P6 |
| SHR-06 | Self-hosted share server | `spool-share`: player page + OpenGraph for embeds | — | C | P8 |
| SHR-07 | QR code to mobile | Get a clip on your phone | Steam | C | P8 |
| SHR-08 | Discord Rich Presence | Opt-in Discord status (detected game, buffer/recording state, clips saved this session, a button to Spool's GitHub repository) through the local Discord client IPC only: no account link, no network call from Spool | Medal | C | P3 |
| SHR-09 | Resilient clipboard copy | Retry loop (5 × 20 ms) on transient `OpenClipboard` contention | — | C | P4 |

## UX — User experience

| ID | Feature | Description | Inspired by | Prio | Phase |
|---|---|---|---|---|---|
| UX-01 | Global hotkeys | Configurable, conflict detection | All | M | P1 |
| UX-02 | Tray icon | Status (buffer on/off), quick actions | All | M | P1 |
| UX-03 | "Clip saved" feedback | Sound + system notification | All | M | P1 |
| UX-04 | In-game notification overlay | Transparent topmost window (borderless), no injection | Medal, NVIDIA | S | P4 |
| UX-05 | Gamepad hotkey | Button combo (XInput / Windows.Gaming.Input) | Xbox GB, Steam | S | P4 |
| UX-06 | First-run wizard | GPU detection, quality choice, folder, hotkeys | Medal | S | P2 |
| UX-07 | Start with the system | Daemon launched at login, unobtrusive | All | M | P1 |
| UX-08 | Internationalization | English + French at minimum (Fluent) | — | S | P2 |
| UX-09 | Light/dark theme | — | — | C | P2 |
| UX-10 | CLI | `spool clip`, `spool status`, `spool record start` | GSR | S | P1 |
| UX-11 | Local API | For Stream Deck, macros, scripts | OBS (WebSocket) | C | P4 |
| UX-12 | Signed in-app updates | Download, verify the signature and install a new version from the UI; refused while a game runs, a recording is active or a clip/upload is in progress ([ADR-0011](./adr/0011-update-delivery.md)) | All | S | P2 |
| UX-13 | Accessibility | Keyboard navigation, screen-reader support in the UI | — | S | P2 |
| UX-14 | Update check | Checks GitHub Releases for a newer version: manual (tray, `spool update check`) or automatic every 24 h if the user opted in; notification with a link to the release notes, never during a game ([ADR-0011](./adr/0011-update-delivery.md)) | All | S | P1 |
| UX-15 | Update channels | Stable (releases) or beta (pre-releases too) | Discord, OBS | C | P2 |
| UX-16 | Logs for bug reports | Daily logs opening with the machine, its GPUs, the display each one drives and the configuration; a `debug` level (`[logs] level` in `config.toml`) adds the capture's frame counters every 10 s; the home folder shows as `%USERPROFILE%`; `spool logs` opens the folder. Nothing is sent: the user attaches the file to a bug report | OBS | S | P1 |
| UX-17 | UI rework | `spool-app` redesigned as one consistent interface: navigation, library, player and settings, with storage, sync, sharing and exports built in; superseded by UX-18 | — | S | P3 |
| UX-18 | Final UI rework for 1.0 | A second pass on `spool-app` before 1.0: the UX-17 layout still reads as generic, so its look and interactions are redesigned to the quality of a hand-made desktop tool | — | S | P4 |
| UX-19 | CLI ergonomics & diagnostics | `spool doctor` (daemon, config, GPU/encoder, disk space, SQLite `quick_check`, sync DB, keychain), `spool reload`, `spool library rebuild`/`prune`, `spool delete <clip>`, `--json` output on read commands, secret input via `--stdin` or masked prompt | — | S | P4 |

## PLT — Platforms & ecosystem

| ID | Feature | Description | Inspired by | Prio | Phase |
|---|---|---|---|---|---|
| PLT-01 | Windows 10 (2004+) / 11 | Primary platform | — | M | P1 |
| PLT-02 | Linux (Wayland + X11) | Major distributions, Flatpak | GSR, Steam | M | P5 |
| PLT-03 | Steam Deck | Game mode, gamepad hotkey | Steam | S | P5 |
| PLT-04 | macOS | ScreenCaptureKit, VideoToolbox | OBS | C | P8 |
| PLT-05 | Plugin system | WASM plugins (game integrations, backends) | OBS | C | P8 |

## PRV — Privacy & security

| ID | Feature | Description | Prio | Phase |
|---|---|---|---|---|
| PRV-01 | No account required | — | M | P1 |
| PRV-02 | No telemetry | Nothing is sent anywhere unless the user explicitly acts | M | P1 |
| PRV-03 | Secrets in the OS keychain | OAuth tokens in Credential Manager / Secret Service | M | P3 |
| PRV-04 | Minimal OAuth scopes | `drive.file` only for Google Drive | M | P3 |
| PRV-05 | Local crash reports | Minidumps kept locally, sent only on user action | S | P2 |
