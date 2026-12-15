# Technical architecture

> Status: **accepted.** Structural choices are recorded in the [ADRs](./adr/README.md); the riskiest ones were validated by the phase 0 spikes ([`tools/`](../tools/)).

## 1. Overview

Spool consists of **three executables** sharing a set of Rust libraries (crates):

| Executable | Role | Lifetime | Target footprint |
|---|---|---|---|
| `spoold` (daemon) | Capture, encoding, replay buffer, hotkeys, game detection, sync, update check | Always running (started at login) | < 80 MB RAM excluding buffer |
| `spool-app` (UI) | Library, player, editor, settings | Launched on demand, can be closed | Unconstrained (no impact on games when closed) |
| `spool` (CLI) | Command-line control of the daemon, scripting, debugging | One-shot | — |

Why split them? See [ADR-0002](./adr/0002-daemon-ui-split.md). In short: the UI (webview, editor) is inherently heavier; keeping it out of the process that runs during matches protects the performance budget, and a UI crash never interrupts capture.

```mermaid
flowchart LR
    subgraph Daemon["spoold (daemon)"]
        HK[Hotkeys] --> CTRL[Controller]
        GD[Game detection] --> CTRL
        CTRL --> PIPE[Capture/encode pipeline]
        PIPE --> RB[(Replay buffer)]
        RB --> MUX[Muxer]
        MUX --> LIBW[Library writer]
        LIBW --> SYNC[Sync engine]
        CTRL --> TRAY[Tray icon]
    end
    subgraph UI["spool-app (Tauri)"]
        LIB[Library] --- ED[Editor]
        LIB --- SET[Settings]
    end
    CLI[spool CLI]
    UI <-- IPC --> CTRL
    CLI <-- IPC --> CTRL
    LIBW --> DB[(SQLite + JSON sidecars)]
    UI --> DB
    SYNC --> ST[(Storage: local, Drive, S3, WebDAV…)]
```

## 2. Capture pipeline

### 2.1 Video path (Windows, nominal case)

```mermaid
flowchart LR
    A[Windows.Graphics.Capture<br/>D3D11 texture BGRA / FP16] --> B[GPU color conversion<br/>BGRA→NV12 / FP16→P010<br/>+ scaling]
    B --> C[Hardware encoder<br/>NVENC / AMF / QSV]
    C --> D[Encoded packets<br/>H.264 / HEVC / AV1]
    D --> E[(Ring buffer<br/>keyframe-indexed)]
```

Rules:
- **Zero-copy**: the captured texture never leaves GPU memory. The one exception is a screenshot (LIB-09): one frame copied to a staging texture on request, read and written as a PNG off the `encode-video` thread ([ADR-0017](./adr/0017-screenshots.md)). Thumbnails (LIB-03) do not touch the capture: they decode saved clips ([ADR-0018](./adr/0018-thumbnails.md)). Conversion is done by `ID3D11VideoProcessor` (SDR) or a compute shader (HDR, tone-mapping), and the encoder reads the surface directly.
- **A single encoding session** for the buffer; manual recording and the buffer share the same encoded stream when settings match.
- **Constant frame rate**: we encode at a fixed FPS (duplicating the last frame if the game presents no new one), which simplifies muxing and A/V sync. VFR option to be studied.
- **Timestamps**: every source (video, audio) is stamped on the same monotonic clock (QPC on Windows).
- **Source**: the game window through WGC (CAP-02), named by its executable in `config.toml` and looked for every second while it is not captured (nothing is encoded meanwhile); otherwise the main monitor through WGC, or DXGI Desktop Duplication where WGC is unavailable (CAP-03). Both copy the frame GPU-to-GPU into a texture they own.

### 2.2 Audio path

```mermaid
flowchart LR
    A1[WASAPI loopback / process loopback] --> R[Resampling<br/>+ drift correction]
    A2[WASAPI microphone] --> R
    R --> E[AAC / Opus encoder<br/>one track per source]
    E --> RB[(Ring buffer)]
```

- Each audio source is a distinct **track** in the buffer. A clip saved with several sources gets their mix as its first audio track, made when it is saved ([ADR-0024](./adr/0024-mix-track.md)).
- Audio threads register with MMCSS ("Pro Audio") to avoid dropouts.

### 2.3 Replay buffer

Structure: a ring buffer of **encoded packets** per track, plus an index of video keyframes.

```
time   ─────────────────────────────────────────────────────►
video  [K]p p p p[K]p p p p[K]p p p p[K]p p p p[K]p p p
audio  a a a a a a a a a a a a a a a a a a a a a a a a a
                           ▲                              ▲
                  keyframe ≤ (now − 30 s)                now
                           └──────── saved clip ──────────┘
```

- **Bounded by duration AND bytes**: the oldest GOPs are evicted whole (never a partial GOP at the head).
- Short keyframe interval (1–2 s) for precise cuts without re-encoding.
- **Saving**: copy packet references (not data) under a short lock → remux in a dedicated thread → write to a temporary file → `fsync` → atomic rename → library update. The capture pipeline is never blocked.
- **Memory**: block allocation (arena / slab) to avoid fragmentation over multi-hour sessions.

Buffer memory estimate (video only; audio is negligible, ~1.2 MB/min per track at 160 kb/s):

| Setting | Bitrate | 30 s | 2 min | 5 min |
|---|---|---|---|---|
| 1080p60 H.264 | 20 Mb/s | 75 MB | 300 MB | 750 MB |
| 1440p60 HEVC | 30 Mb/s | 113 MB | 450 MB | 1.1 GB |
| 4K60 AV1 | 50 Mb/s | 188 MB | 750 MB | 1.9 GB |

Beyond a few minutes we switch to the **disk-backed buffer** (BUF-06): segments of a few seconds written continuously (MKV / fragmented MP4), deleted FIFO. Example: 30 min at 20 Mb/s ≈ 4.5 GB.

### 2.4 Muxing and output formats

| Use | Container | Reason |
|---|---|---|
| Saved clip (default) | MP4 with `moov` first (*faststart*) | Universal playback, web streaming, Discord |
| Long recording in progress | Fragmented MP4 or MKV | Crash-resistant (file readable even if cut off) |
| Opus tracks / advanced multi-track | MKV | More flexible than MP4 |

Default codec: **H.264 + AAC** (maximum compatibility, including playback in Discord and browsers). HEVC/AV1 are offered as options, with a playback-compatibility warning.

## 3. Threading model

The critical path uses **no** async runtime: dedicated threads communicate through bounded *lock-free* channels. `tokio` is reserved for I/O (IPC, network, cloud sync).

| Thread | Role | Priority |
|---|---|---|
| `capture-video` | Receives WGC frames, triggers GPU conversion | High (MMCSS "Capture") |
| `encode-video` | Submits to the encoder, collects packets | High |
| `capture-audio-*` | One per audio source | MMCSS "Pro Audio" |
| `encode-audio` | Encodes audio tracks | Normal |
| `buffer` | Owns the ring buffer, handles eviction | Normal |
| `mux-writer` | Writes clips to disk | Low (I/O) |
| `controller` | Owns the pipeline, runs saves and status requests one at a time, plays the "clip saved" sound and shows its toast | Normal |
| `ipc`, `ipc-client` | Accepts local connections, one blocking thread per client (until the event stream needs `tokio`) | Normal |
| `updates` | Checks for a newer Spool when asked, and daily if the user opted in (a blocking `reqwest` request: nothing else needs `tokio` yet) | Normal |
| `thumbnails` | Makes the missing clip thumbnails (LIB-03) at start and after each clip: Media Foundation decodes on the GPU, WIC writes a JPEG | Normal |
| `games` | Follows the foreground window and names the game being played (GAME-01, [ADR-0021](./adr/0021-game-detection.md)): a `SetWinEventHook` on its own message loop | Normal |
| `discord-rpc` | Opt-in Discord Rich Presence (SHR-08): publishes detected game, buffer/recording state and session clip count over the local Discord client IPC only (sleeps when disabled) | Low |
| `tokio` runtime | Sync | Normal / low |

Principles:
- **No allocation in the hot loop**: pre-allocated, recycled buffers (pools).
- **Explicit back-pressure**: if the encoder falls behind, frames are dropped (exposed counter) rather than accumulating latency.
- **No lock held across a GPU or I/O operation.**

## 4. Cargo workspace layout

```
spool/
├── Cargo.toml                 # workspace, profiles, shared lints
├── crates/
│   ├── spool-core/            # shared types, config, errors, clock, IDs
│   ├── spool-capture/         # VideoSource trait + backends (wgc, dxgi, pipewire…)
│   ├── spool-audio/           # AudioSource trait + backends (wasapi, pipewire…)
│   ├── spool-gpu/             # GPU color conversion / scaling (D3D11, Vulkan), screenshots, thumbnails, decoding for exports
│   ├── spool-encode/          # VideoEncoder/AudioEncoder traits + backends (ffmpeg, native)
│   ├── spool-buffer/          # replay buffer (RAM and disk), keyframe index
│   ├── spool-mux/             # MP4/MKV writing, remux, lossless trim
│   ├── spool-pipeline/        # wires capture → encode → buffer, clock, A/V sync
│   ├── spool-games/           # game detection, games database, profiles, integrations
│   ├── spool-library/         # SQLite index, sidecars, thumbnails, retention
│   ├── spool-storage/         # backends (OpenDAL), sync engine, rules
│   ├── spool-export/          # target-size export (ADR-0023), presets, (later) editor
│   ├── spool-ipc/             # daemon ↔ UI/CLI protocol (types + transport)
│   ├── spool-update/          # update check: release manifest, versions, channels, install policy
│   └── spool-platform/        # hotkeys, tray, notifications, autostart, keychain
├── apps/
│   ├── spoold/                # daemon binary
│   ├── spool-cli/             # `spool` binary
│   └── spool-app/             # Tauri application (src-tauri + Svelte frontend), outside the Cargo workspace: Tauri needs the built frontend
├── assets/logo/               # the logo: PNG sizes and spool.ico, the icon of every executable, the tray and the installer
├── locales/                   # Fluent translation files (en, fr), shared by daemon and UI
├── tools/                     # dev tools: benchmarks, test-pattern generator, probes
├── tests/                     # end-to-end integration tests
└── docs/
```

Dependency rules:
- `spool-core` depends on no other Spool crate.
- "Domain" crates (`buffer`, `mux`, `library`, `storage`) **do not know** about the platform: OS-specific code is confined to backends (`capture`, `audio`, `gpu`, `games`, `platform`) behind `#[cfg(target_os = "...")]`.
- Binaries (`apps/*`) only contain wiring; logic lives in (testable) crates.

## 5. Main abstractions (sketch)

```rust
/// Video source (settled in phase 1): a running capture, started by its
/// constructor, stopped when dropped. Pull model: the encode thread asks for
/// the newest frame, a GPU texture the source owns, on every tick.
pub trait VideoSource {
    fn next_frame(&mut self, timeout: Duration) -> Result<Option<&Frame>, CaptureError>;
}

/// Video encoder: consumes GPU frames, produces encoded packets.
pub trait VideoEncoder: Send {
    fn capabilities(&self) -> EncoderCaps;
    fn encode(&mut self, frame: &GpuFrame) -> Result<(), EncodeError>;
    fn drain(&mut self, out: &mut Vec<EncodedPacket>) -> Result<(), EncodeError>;
    fn request_keyframe(&mut self);
}

/// Storage backend (implemented on top of OpenDAL).
pub trait StorageBackend: Send + Sync {
    fn id(&self) -> &StorageId;
    async fn upload(&self, clip: &ClipFile, progress: ProgressSink) -> Result<RemoteRef, StorageError>;
    async fn download(&self, remote: &RemoteRef, dest: &Path) -> Result<(), StorageError>;
    async fn delete(&self, remote: &RemoteRef) -> Result<(), StorageError>;
    async fn list(&self, prefix: &str) -> Result<Vec<RemoteEntry>, StorageError>;
    async fn share_link(&self, remote: &RemoteRef) -> Result<Option<Url>, StorageError>;
    async fn quota(&self) -> Result<Option<Quota>, StorageError>;
}
```

These signatures are indicative; they are settled in phase 1, when the spikes' code moves into the crates.

## 6. Daemon ↔ UI / CLI IPC

- **Transport**: named pipe on Windows (`\\.\pipe\spool-<user>.pipe`, DACL granting access to its owner only, remote clients rejected, first instance only: a second daemon cannot bind), Unix socket on Linux/macOS (`$XDG_RUNTIME_DIR/spool-<user>.sock`, mode 0600), via the `interprocess` crate.
- **Protocol**: versioned JSON messages (readable, debuggable), each prefixed with its length (`u32` little-endian, 1 MiB at most); schema shared in `spool-ipc`. Request/response plus an event stream (clip saved, upload progress, game detected…).
- **Versioning**: every connection starts with `Hello { protocol }`; the daemon answers with its protocol and version, or an error, and each side refuses a protocol it does not speak.

Implemented (protocol 7): `SaveClip { duration_secs }` (the whole buffer when absent, BUF-03), `SaveScreenshot`, `StartRecording`, `StopRecording`, `GetStatus`, `CheckUpdate`, `ReloadConfig` (`spool clip [<seconds>]`, `spool screenshot`, `spool record start|stop`, `spool status`, `spool update check`), and `PauseHotkeys { paused }`: the window releases the global hotkeys while a hotkey field records keys, so pressing the current hotkey records it; they come back when it asks or when its connection closes. Planned: `AddMarker`, `SubscribeEvents`.

## 7. Data and files

### 7.1 Locations (`directories` crate)

| Data | Windows | Linux |
|---|---|---|
| Configuration | `%APPDATA%\Spool\config.toml` | `~/.config/spool/config.toml` |
| Database | `%LOCALAPPDATA%\Spool\library.db` | `~/.local/share/spool/library.db` |
| Clips (default) | `%USERPROFILE%\Videos\Spool\` | `~/Videos/Spool/` |
| Logs | `%LOCALAPPDATA%\Spool\logs\` | `~/.local/state/spool/logs/` |
| Cache (thumbnails, `<clip id>.jpg`) | `%LOCALAPPDATA%\Spool\cache\thumbnails\` | `~/.cache/spool/thumbnails/` |

### 7.2 Clip layout

```
Spool/
└── Counter-Strike 2/
    └── 2026-12/
        ├── 2026-12-12_21-04-33_cs2.mp4
        └── 2026-12-12_21-04-33_cs2.spool.json
```

### 7.3 JSON sidecar (portable source of truth)

`<clip>.spool.json`, written by `spool-library` next to each clip ([ADR-0016](./adr/0016-clip-sidecars-and-index.md)):

```json
{
  "schema": 1,
  "id": "01JF3Z8Q7X5K2M9N4P6R8T0V1W",
  "created_at": "2026-12-12T20:04:33.512Z",
  "game": { "name": "Counter-Strike 2", "exe": "cs2.exe", "steam_app_id": 730 },
  "duration_ms": 30000,
  "video": { "codec": "h264", "width": 1920, "height": 1080, "fps": 60 },
  "audio_tracks": [
    { "label": "mix", "codec": "aac" },
    { "label": "system audio", "codec": "aac" },
    { "label": "microphone", "codec": "aac" }
  ],
  "tags": ["ace"],
  "favorite": true
}
```

`id` is a ULID, `created_at` is UTC, and `audio_tracks` follows the clip's track order: a clip saved with several sources starts with their `mix` ([ADR-0024](./adr/0024-mix-track.md)). `kind` is `clip` (the default, absent from older sidecars) or `screenshot` (LIB-09). `game` is the game being played when the clip was saved ([ADR-0021](./adr/0021-game-detection.md)), `steam_app_id` when Steam installed it, or `Desktop` without a game. Fields arrive with their feature, without a new schema: `sha256` with phase 3 sync, `markers` with game events, `hdr` with HDR capture.

The SQLite database (`library.db`) is a **cache/index**: one row per clip, plus the whole sidecar. The daemon rebuilds it from the sidecars whenever it is empty (LIB-01). An index SQLite reports corrupt or not a database, when opened or by the `PRAGMA quick_check` the daemon runs at start, is renamed `library.db.corrupt` and replaced by an empty one, which the daemon then rebuilds (LIB-11); rebuilding from remote storage is LIB-08. Tags and favorites (LIB-06) change the sidecar first, then the index: `spool tag`, `untag`, `favorite` and `unfavorite` do it without the daemon, and only touch an index the daemon has created. Several processes write the index, each waiting up to 5 s for another's write. `Library::list` sorts and filters it (LIB-05) with SQL, comparing game names and tags case-insensitively through a `fold()` function registered on each connection; `spool list` prints the result. Screenshots (LIB-09) are PNG files with the same sidecar, `"kind": "screenshot"` ([ADR-0017](./adr/0017-screenshots.md)). Retention (LIB-07) deletes clips through the index: the clip, its sidecar, then its row. `spool-app` reads the index too, and never writes it: it lists the clips and plays them in its webview (LIB-04, [ADR-0019](./adr/0019-player.md)). Thumbnails (LIB-03) are not next to the clip but in the local cache, one JPEG per clip ID, made and pruned against the index by `Library::update_thumbnails` ([ADR-0018](./adr/0018-thumbnails.md)); a clip that fails to decode is not tried again until its file's modification time changes or the daemon restarts (LIB-11).

### 7.4 Configuration

TOML, commented, validated on load with explicit errors; hot reload through IPC (`ReloadConfig`). Per-game profiles override the global configuration.

## 8. Technology stack

Decided in [ADR-0009](./adr/0009-technology-stack.md). Summary:

| Area | Choice | Notes |
|---|---|---|
| Language | Rust stable, edition 2024 | [ADR-0001](./adr/0001-rust.md); MSRV = latest stable − 2 |
| License | GPL-3.0-or-later | [ADR-0007](./adr/0007-gpl-3-license.md) |
| Target platform | Windows 10 2004+ / 11 first | [ADR-0008](./adr/0008-windows-first.md) |
| Windows APIs | `windows` (Microsoft's official crate) | `windows-sys` for thin low-level calls |
| Video capture | Windows.Graphics.Capture, DXGI Desktop Duplication fallback | [ADR-0006](./adr/0006-no-injection.md) |
| GPU conversion | `ID3D11VideoProcessor` (SDR), HLSL compute shaders (HDR / tone-mapping) | — |
| Encoding & muxing | FFmpeg 7+ (libavcodec/libavformat) via `rsmpeg`, dynamically linked, GPL build with x264 for software fallback | [ADR-0004](./adr/0004-ffmpeg-first-encoding.md) |
| Thumbnails | Media Foundation source reader (DXVA decoding) + WIC JPEG, through `windows`; FFmpeg on Linux/macOS later | [ADR-0018](./adr/0018-thumbnails.md) |
| Audio capture | WASAPI directly through `windows` (loopback, process loopback, microphone) | — |
| Resampling | `rubato` | — |
| Audio codecs | AAC (FFmpeg native encoder) by default, Opus (libopus) optional | — |
| Real-time channels | `crossbeam-channel`, `rtrb` (SPSC, audio) | — |
| Async runtime | `tokio` (outside the critical path) | — |
| IPC | `interprocess` (named pipes / Unix sockets) + `serde_json`, length-prefixed | — |
| Database | SQLite via `rusqlite` (bundled, WAL) + `rusqlite_migration` | — |
| External storage | Apache OpenDAL | [ADR-0005](./adr/0005-opendal-storage.md) |
| HTTP | `reqwest` with `rustls` | — |
| OAuth | `oauth2` (PKCE + loopback redirect) | — |
| Secrets | `keyring` | — |
| Hotkeys / tray | `global-hotkey`, `tray-icon` + `muda` | — |
| Gamepad | `gilrs` | P4 |
| Notifications | Windows toast notifications via `windows` (WinRT) | — |
| Configuration | `serde` + `toml`, paths via `directories` | — |
| Time | `jiff` | — |
| IDs | `ulid` (chronologically sortable) | — |
| Logs / tracing | `tracing`, `tracing-subscriber`, `tracing-appender`; `tracing-tracy` behind a feature | — |
| Errors | `thiserror` (libraries), `anyhow` (binaries) | — |
| i18n | Fluent (`fluent-bundle` in Rust, `@fluent/bundle` in the UI), shared `locales/` | — |
| UI shell | Tauri 2 | [ADR-0003](./adr/0003-tauri-ui.md) |
| UI frontend | Svelte 5 + TypeScript + Vite, pnpm | — |
| Game libraries | Steam `libraryfolders.vdf` / ACF (`keyvalues-parser`), Epic manifests (JSON), GOG / Battle.net registry | — |
| Tests | `cargo-nextest`, `proptest`, `insta`, `criterion`, `wiremock`, `cargo-fuzz`, `cargo-llvm-cov`; Vitest for the frontend | — |
| Supply chain | `cargo-deny`, `cargo-audit` | — |
| CI | GitHub Actions (`windows-latest` primary, `ubuntu-latest` for portable crates) | — |
| Packaging | Tauri bundler (NSIS installer, daemon shipped as a sidecar), Tauri updater (signed), winget; until `spool-app` exists, a hand-written NSIS script (`tools/installer.nsi`) | [ADR-0014](./adr/0014-phase-1-nsis-installer.md) |
| Releases & updates | GitHub Releases from version tags, notes by git-cliff; `spool-update` (`semver`) checks, `tauri-plugin-updater` installs | [ADR-0010](./adr/0010-versioning-and-releases.md), [ADR-0011](./adr/0011-update-delivery.md) |
| Plugins (P8) | WASM components via `wasmtime` | — |
| Local AI (P7) | `ort` (ONNX Runtime) | — |
| Linux (P5) | `pipewire`, `ashpd` (portals), VAAPI / NVENC via FFmpeg | — |

## 9. Security

- The daemon listens on **no network port**; IPC is local and restricted to the user.
- OAuth tokens live in the system keychain, never in `config.toml`.
- No injection into third-party processes, no memory reading ([ADR-0006](./adr/0006-no-injection.md)).
- Game integrations only use official, local APIs (e.g. Game State Integration, Live Client Data API).
- Signed updates; signature verified before installation. The update check is opt-in and only downloads a public manifest from GitHub Releases ([ADR-0011](./adr/0011-update-delivery.md)).
- `unsafe` limited to FFI modules, every block justified by a `// SAFETY:` comment.
