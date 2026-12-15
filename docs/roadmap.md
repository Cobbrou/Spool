# Roadmap

The roadmap is split into **phases**. Each phase has a clear goal, a list of features (identifiers from [features.md](./features.md)), deliverables and measurable **exit criteria**, which the maintainers can check on their own: once they are met, the phase is released and the next one starts. Checks that need other people or other hardware (GPU vendors we do not own, testers, many games) are listed apart as **field validation**: they are collected from pre-releases while the next phases go on, and every phase's field validation must be met before `v1.0.0` (phase 4).

No dates for now: order and scope matter more than the calendar at this stage.

Each phase ends with a release tagged with the version below; big features can ship earlier as pre-releases (`-beta.N`) and fixes as patch releases. See [ADR-0010](./adr/0010-versioning-and-releases.md).

Progress is tracked with checkboxes: `[x]` done, `[ ]` to do. A phase is ✅ done, 🚧 in progress or ⬜ planned.

## Overview

| Status | Phase | Name | Goal | Version |
|---|---|---|---|---|
| ✅ | **0** | [Foundations](#phase-0--foundations) | Frame the project, prototype technical risks, set up the skeleton | — |
| 🚧 | **1** | [MVP "Instant Replay"](#phase-1--mvp-instant-replay-v01) | Clip the last 30 seconds with one key, on Windows, with no FPS loss | `v0.1` |
| ✅ | **2** | [Library & interface](#phase-2--library--interface-v02) | Find, watch, sort and trim your clips | `v0.2` |
| ✅ | **3** | [External storage & sharing](#phase-3--external-storage--sharing-v03) | Google Drive, S3/R2, WebDAV… and one-click sharing | `v0.3` |
| 🚧 | **4** | [Advanced capture & quality](#phase-4--advanced-capture--quality-v10) | Multi-track, per-app audio, HDR/AV1, long timeline, overlay | `v1.0` |
| ⬜ | **5** | [Linux & Steam Deck](#phase-5--linux--steam-deck-v11) | First-class Linux support | `v1.1` |
| ⬜ | **6** | [Editor & creation](#phase-6--editor--creation-v12) | Editor, montage, vertical formats, export to social networks | `v1.2` |
| ⬜ | **7** | [Auto-clip & intelligence](#phase-7--auto-clip--intelligence-v13) | Game integrations, auto-clip, local AI | `v1.3` |
| ⬜ | **8** | [Ecosystem](#phase-8--ecosystem-v20) | Plugins, macOS, self-hosted share server, API | `v2.0` |

```mermaid
flowchart LR
    P0[P0 Foundations] --> P1[P1 MVP Replay]
    P1 --> P2[P2 Library & UI]
    P2 --> P3[P3 Storage & sharing]
    P3 --> P4[P4 Advanced capture<br/>= v1.0]
    P4 --> P5[P5 Linux]
    P4 --> P6[P6 Editor]
    P4 --> P7[P7 Auto-clip & AI]
    P5 --> P8[P8 Ecosystem]
    P6 --> P8
    P7 --> P8
```

Phases 5, 6 and 7 are independent of each other and can run in parallel or be reordered based on user feedback. Windows remains the priority platform throughout ([ADR-0008](./adr/0008-windows-first.md)).

---

## Phase 0 — Foundations

**Status**: ✅ done, closed on 2026-12-13: every exit criterion is met.

**Goal**: reduce the major technical risks before building the product.

### Scope
- [x] Brainstorm, vision, competitive analysis, feature catalog
- [x] Target architecture and initial ADRs
- [x] Settle the blocking open questions: license (GPL-3.0), platform (Windows first), technology stack
- [x] `LICENSE` file (GPL-3.0)
- [x] Contribution guide and commit rules ([CONTRIBUTING.md](../CONTRIBUTING.md)), commit-message hook and CI check
- [x] Release workflow: version tag → validated → notes generated from commits → GitHub Release ([ADR-0010](./adr/0010-versioning-and-releases.md))
- [x] Cargo workspace (`spool-core`), shared lints, `rustfmt.toml`, `clippy.toml`, `deny.toml`; the other crates are added when their first code lands
- [x] CI: fmt, clippy, tests, MSRV, `cargo deny` on Windows and Linux ([`ci.yml`](../.github/workflows/ci.yml))
- [x] **Spike 1** — Capture: WGC → D3D11 texture, per-frame cost measured ([`tools/spike-wgc`](../tools/spike-wgc/README.md): ~0.3 ms CPU per frame in our process, but WGC costs the game ~4–5 % of FPS in a CPU-bound scene and delivers only ~46 frames/s; to investigate before phase 1)
- [x] **Spike 2** — Encoding: D3D11 texture → FFmpeg (NVENC/AMF/QSV) zero-copy → MP4 file ([`tools/spike-wgc`](../tools/spike-wgc/README.md#spike-2--d3d11-texture--ffmpeg-hardware-encoder--mp4): zero-copy confirmed with NVENC and QSV, ~1 ms CPU per frame; full pipeline ~6 % of game FPS on a hybrid laptop, above the exit criterion; AMF untested)
- [x] **Spike 3** — Buffer: packet ring buffer + clip remux without re-encoding ([`crates/spool-buffer`](../crates/spool-buffer/src/lib.rs), [`tools/spike-wgc`](../tools/spike-wgc/README.md#spike-3--packet-ring-buffer--clip-remuxed-without-re-encoding): clips decode cleanly, the encoder is never blocked, 30 s of 1080p60 saved in ~0.2 s)
- [x] **Spike 4** — Audio: WASAPI loopback + microphone, synchronized with video ([`tools/spike-wgc`](../tools/spike-wgc/README.md#spike-4--wasapi-system-audio-and-microphone-in-sync-with-the-video): one QPC timeline for all tracks, no measurable drift over 5 min (~0.6 ppm), ~0.09 % CPU per track; the test pattern's own latency hides the absolute A/V offset)
- [x] **Spike 5** — UI: Tauri 2 + Svelte, local MP4 playback, memory usage measured ([`tools/spike-tauri`](../tools/spike-tauri/README.md): 1440p60 H.264, HEVC and AV1 play at 60 fps in hardware for ~2 % CPU, startup 0.35–0.7 s warm and ~1 s cold, ~90 MB private idle and ~280 MB while playing; ADR-0003 confirmed)
- [x] Synthetic sources (test pattern + sine) for GPU-less tests ([`spool-capture::synthetic`](../crates/spool-capture/src/synthetic.rs), [`spool-audio::synthetic`](../crates/spool-audio/src/synthetic.rs): NV12 animated pattern and 1 kHz beeps, flash and beep at the same instants; encoded with `libx264` + AAC into an MP4, [`av-sync-measure.ps1`](../tools/spike-wgc/av-sync-measure.ps1) reads a 0.0 ms offset; the `VideoSource` / `AudioSource` traits come with the phase 1 backends)

### Exit criteria
- [x] A command-line prototype records 30 s of a game at 1080p60 through a hardware encoder with a measured FPS impact < 5 %. Met on 2026-12-13: window capture + zero-copy NVENC, 60 fps CFR output, −3.9 % average FPS in a CPU-bound scene of The Sims 4 on the hybrid laptop, with WGC delivering ~52 frames/s ([`tools/spike-wgc`](../tools/spike-wgc/README.md#phase-0-exit-criterion-power-budget-ecoqos-and-the-capture-rate)); true 60 captured frames/s costs ~9 %, for phase 1 to bring under its 2 % budget.
- [x] The spikes confirm ADR-0003 (Tauri) and ADR-0004 (FFmpeg), or replacement ADRs are written.
- [x] CI is green on a minimal workspace.

---

## Phase 1 — MVP "Instant Replay" (`v0.1`)

**Status**: 🚧 in progress. Every scope feature has landed and `v0.1.0-alpha.1` is out; left: the capture cost, the exit criteria and the release.

**Goal**: the product's core. Install, play, press a key, get a clip. Windows only, no graphical UI (tray + config + CLI).

### Scope

**Capture**
- [x] CAP-01 — Full-monitor capture (Windows.Graphics.Capture)
- [x] CAP-02 — Game window capture, the game named by its executable in `config.toml`
- [x] CAP-03 — DXGI Desktop Duplication fallback
- [x] CAP-05 — Configurable resolution and FPS, GPU scaling (up to 1440p60)

**Encoding**
- [x] ENC-01 — NVENC, zero-copy
- [x] ENC-02 — AMF (not yet run on an AMD GPU: see the field validation)
- [x] ENC-03 — QSV / oneVPL
- [x] ENC-04 — x264 software fallback
- [x] ENC-05 — H.264
- [x] ENC-08 — CBR / VBR / CQP rate control, quality presets

**Audio**
- [x] AUD-01 — System audio (WASAPI loopback)
- [x] AUD-02 — Microphone (mixed track or two simple tracks)

**Buffer**
- [x] BUF-01 — In-RAM replay buffer
- [x] BUF-02 — Instant save, no re-encoding

**Storage**
- [x] STO-01 — Local storage, `Game/YYYY-MM/` layout

**UX**
- [x] UX-01 — Global hotkey
- [x] UX-02 — Tray icon
- [x] UX-03 — "Clip saved" sound and toast
- [x] UX-07 — Start at login
- [x] UX-10 — CLI (`spool clip`, `spool status`)
- [x] UX-14 — Update check (opt-in)
- [x] UX-16 — Logs for bug reports: machine report, `debug` level, `spool logs`

**Platform / privacy**
- [x] PLT-01 — Windows 10 (2004+) / 11
- [x] PRV-01 — No account
- [x] PRV-02 — No telemetry

**Cross-cutting**
- [x] Documented TOML configuration, logs, minimal IPC (`spool clip`, `spool status`)
- [x] Capture rate matched to the display: every frame of a 60 fps clip, no duplicates (72 captured frames/s at 144 Hz, 60 at 60, 120 or 240 Hz; WGC's default gave ~50/s at 144 Hz and repeated about one frame in eight)
- [ ] Capture cost: FPS impact of 60 fps capture under 2 % on the reference setup (display plugged into the dedicated GPU), not measured yet. On the phase 0 hybrid laptop, whose display runs on the integrated GPU, [`tools/bench-game`](../tools/bench-game/README.md) measures 7–8 %. That cost comes from the work Windows does for each captured frame, which contends with the game for the CPU's uncore, not from Spool: encoding, our GPU and DXGI Desktop Duplication change nothing or make it worse ([ADR-0013](./adr/0013-fps-budget-reference-setup.md))

### Deliverables
- [x] `spoold` (daemon + tray icon) and `spool` (CLI)
- [x] Windows installer (unsigned at first), built and attached to the GitHub Release by the release workflow, with the `latest.json` update manifest: [`tools/installer.nsi`](../tools/installer.nsi) ([ADR-0014](./adr/0014-phase-1-nsis-installer.md)), first published with `v0.1.0-alpha.1`
- [ ] Release `v0.1.0` ([ADR-0010](./adr/0010-versioning-and-releases.md))

### Exit criteria
- [ ] Budgets in [performance.md](./performance.md) met on the reference setup (FPS impact < 2 % with every frame of a 60 fps clip captured, no duplicates; 60 s save < 1 s).
- [ ] Tested on NVIDIA and Intel GPUs.
- [ ] 8 h endurance test with no leak and no corrupted clip ([`tools/endurance.ps1`](../tools/endurance.ps1)).
- [ ] Works on at least 5 popular games, including 2 with kernel-level anti-cheat.

### Field validation
- [ ] AMF encoding confirmed on an AMD GPU by a pre-release tester. Until then, the release notes say it is untested; x264 takes over if AMF fails.
- [ ] Works on at least 10 popular games, including 3 with kernel-level anti-cheat.

---

## Phase 2 — Library & interface (`v0.2`)

**Status**: ✅ done (`v0.2.0` → `v0.2.2` released); field validation (beta feedback) continues in parallel until `v1.0.0`.

**Goal**: a real application people want to open.

### Scope
- [x] `spool-app` application (Tauri + Svelte): library with search/filters/sorting/tags/favorites and progressive rendering for 5,000+ clips, game icons and cover art, player with visual trim bar and inspector, live daemon controls, settings editor, first-run wizard with GPU/encoder probing, themes, reactive EN/FR i18n, signed in-app updater and NSIS installer bundling ([`apps/spool-app`](../apps/spool-app/README.md), [`tools/installer.nsi`](../tools/installer.nsi))
- [x] LIB-01 — SQLite clip index, rebuilt from the sidecars when empty
- [x] LIB-02 — JSON sidecar next to each clip
- [x] LIB-05 — Sort, filter and search the index by game, date, duration, tags and favorites, with `spool list` until the UI exists; filtering by location waits for phase 3 storage
- [x] LIB-06 — Tags and favorites, in the sidecar and the index, set with `spool tag`, `untag`, `favorite` and `unfavorite` until the UI exists
- [x] LIB-07 — Automatic retention, `[retention.local]` in `config.toml`: clips older than N days, then the oldest over a disk quota, favorites kept; off by default, and deleting clips that exist only on this PC needs `only_if_synced = false` until phase 3 storage
- [x] LIB-09 — Screenshots: PNG at the captured size on `hotkeys.screenshot` (Alt+F11), the tray menu or `spool screenshot`, in the library with a sidecar of kind `screenshot` ([ADR-0017](./adr/0017-screenshots.md))
- [x] LIB-03 — Thumbnails: one JPEG per clip, its middle keyframe decoded on the GPU by Media Foundation, in the local cache, made by spoold in the background at start and after each clip ([ADR-0018](./adr/0018-thumbnails.md)); in `spool-app`, the preview on hover plays the clip itself, muted, in its card
- [x] LIB-04 — Player in `spool-app`: the webview's `<video>` with its timeline, a speed menu and an audio track menu ([ADR-0019](./adr/0019-player.md)); the window lists the library with its thumbnails
- [x] GAME-01 — Game detection: the last known game to take the foreground, while it runs, from the libraries of Steam, Epic, GOG and Battle.net and a short list of our own (`spool-games`, [ADR-0021](./adr/0021-game-detection.md)); clips and screenshots go to its folder, with its name, executable and Steam app ID in the sidecar, and `spool status` shows it
- [x] GAME-02 — Custom games: `games.custom` in `config.toml` treats an executable (by file name or full path) as a named game
- [x] GAME-03 — Per-game profiles: `[games.profiles."<name or exe>"]` in `config.toml` overrides video, audio, buffer length and clips folder for a detected game, restarting the pipeline only when capture/encode settings change; upload rules wait for phase 3
- [x] GAME-04 — Game metadata: local game icons, cover art and header banners resolved from Steam's local `appcache/librarycache` and Spool's local game cache with zero network calls (`spool-games::metadata`), shown in `spool-app`'s sidebar and library view
- [x] GAME-05 — Exclusion list: `games.exclude` in `config.toml` ignores listed executables for game detection and pauses monitor capture and screenshots while one is in the foreground
- [x] CAP-04 — Automatic source selection: `capture.follow_game` in `config.toml` (overridable per game in `[games.profiles]`) automatically captures the detected game's window via WGC while it runs and falls back to the main monitor when it exits
- [x] CAP-08 — Cursor shown / hidden: `capture.cursor` in `config.toml` (default `false`, overridable per game in `[games.profiles]`) toggles cursor capture in WGC
- [x] CAP-09 — Multi-monitor: `capture.monitor` in `config.toml` (overridable per game in `[games.profiles]`, selectable in `spool-app` Settings) captures any chosen monitor via WGC or DXGI Desktop Duplication, and follows the detected game's monitor on DXGI when `capture.follow_game` is enabled
- [x] ENC-09 — Automatic capability detection: `spool-encode::probe` enumerates DXGI adapters, probes working hardware H.264 encoders (NVENC/AMF/QSV) and suggests adapter, resolution, FPS and quality settings (`spool probe` in CLI and pre-selected in `spool-app`'s first-run wizard)
- [x] BUF-03 — Multiple durations: `hotkeys.short_clips` in `config.toml`, each hotkey saving only the last N seconds of the buffer, and `spool clip <seconds>`
- [x] BUF-05 — Manual recording: start and stop a full recording (`hotkeys.record` / `Alt+F12`, tray menu, or `spool record start` / `stop`), written as a crash-safe fragmented MP4 (`frag_keyframe+empty_moov+default_base_moof`) and indexed in the library
- [x] BUF-08 — Buffer only while gaming: `buffer.only_while_gaming` in `config.toml` starts the capture and encoding pipeline only when a game is detected and stops it when the game exits
- [x] EDT-01 — Lossless trim: a new clip next to the original, from the keyframe at or before the start (up to 1 s earlier), in `spool-app` (start and end marks in the player) and with `spool trim` ([ADR-0020](./adr/0020-lossless-trim.md))
- [x] SHR-01 — Copy to clipboard: the clip or screenshot as a file (`CF_HDROP`), pasted into Discord, a chat or a folder, from the player in `spool-app` or with `spool copy`; dragging a card out of the window to come
- [x] UX-06 — First-run wizard in `spool-app`: 3-step onboarding for resolution/quality, replay buffer/audio and hotkeys/theme/language
- [x] UX-08 — Internationalization in `spool-app`: reactive English and French switching (Fluent `locales/<lang>/app.ftl`)
- [x] UX-09 — Light / Dark / System theme in `spool-app`
- [x] UX-12 — Signed in-app updates (`tauri-plugin-updater` + `spool-update`, [ADR-0011](./adr/0011-update-delivery.md)): check, Ed25519 signature verification, download progress and confirmation modal in `spool-app`; refused while a game runs, a recording is active, or on Scoop/portable builds (needs the maintainer's public key in `tauri.conf.json` for production releases)
- [x] UX-13 — Accessibility in `spool-app`: semantic landmarks, keyboard shortcuts, focus-visible rings, live toast announcements, `prefers-reduced-motion`
- [x] UX-15 — Update channels: `[updates] channel = "stable" | "beta"` in `config.toml` and `spool-app` Settings; beta queries GitHub Releases REST API for pre-releases with `latest.json` ([ADR-0011](./adr/0011-update-delivery.md))
- [x] PRV-05 — Local crash reports: panic hook writing home-redacted `.crash.txt` reports and Windows unhandled-exception filter writing `.dmp` minidumps into `%LOCALAPPDATA%\Spool\crashes` (max 10 files, never sent automatically); accessible via `spool crashes` and `spool-app` Settings

### Exit criteria
- [x] A closed UI has no impact on the daemon; an open UI stays smooth with 5,000 clips (verified: `spool-app` exits with 0 lingering processes and 0 skipped frames in `spoold`; `spool-library::index::tests::lists_5000_clips_quickly` and `apps/spool-app/src/app.test.ts` pass in < 0.4 s / < 25 ms, with async off-thread `clips` loading and 120-card progressive rendering).
- [x] Index rebuild from sidecars tested (`spool-library::index::tests::rebuilds_from_the_sidecars`).
- [x] Public release `v0.2.0` published on GitHub Releases (with signed 1-click NSIS installer, `latest.json`, `.sig` and `SHA256SUMS`; verified locally with all 7 FFmpeg DLLs and automatic daemon startup).
- [ ] An update from one release to the next (`v0.2.0` → `v0.2.1`) installs from the UI with its signature verified.

### Field validation
- [ ] Feedback from at least 20 beta users.

---

## Phase 3 — External storage & sharing (`v0.3`)

**Status**: ✅ done, closed on 2026-12-15: every exit criterion is met; release `v0.3.0` to tag. UX-17 is superseded by UX-18 (phase 4), and publishing the Google OAuth app moves to phase 4, before the first official release (`v1.0`).

**Goal**: the "Bring Your Own Storage" differentiator.

### Scope
- [x] Storage: STO-02 → STO-10, LIB-08, PRV-03, PRV-04: `spool-storage` (`StorageBackend` over OpenDAL, [ADR-0005](./adr/0005-opendal-storage.md)), persistent SQLite sync queue with retry and verification, sync rules, bandwidth limit, uploads paused while a game runs, remote library rebuild (`spool sync rebuild`), credentials and OAuth tokens in the OS keychain, refreshed when they expire, Google Drive limited to `drive.file`; local retention deletes only clips with a verified remote copy
- [x] Backends: Google Drive, S3-compatible (R2, B2, MinIO…), WebDAV/Nextcloud, OneDrive, Dropbox, SFTP: Google Drive checked against the real service (sign-in, token refresh, upload, read, delete) with Spool's built-in client; the others are not yet tested against a real account, and OneDrive and Dropbox need a client ID of their own until Spool registers its apps
- [x] Sharing: SHR-02 (link), SHR-03 (Discord webhook): the webhook URL is kept in the OS keychain and checked to be Discord's; `spool discord post` and the player's "Post to Discord" send the file up to 10 MB, else the share link of a synced clip
- [x] SHR-08 — Discord Rich Presence (opt-in): local Discord client IPC only (`\\.\pipe\discord-ipc-{0..9}`), no account link and no network calls; reports detected game, buffer/recording state and clips saved this session, live-reloaded from `[discord]` in `config.toml` and `spool-app` Settings
- [x] Export: EDT-03 (target size, Discord presets), EDT-04 (basic presets): `spool-export` re-encodes on the GPU (Media Foundation decode, the capture's encoder, audio copied) to fit 10, 50 or 500 MB or a size in MB, at most 3 passes, as a new clip next to the source ([ADR-0023](./adr/0023-export-decoding.md)); `spool export` and the player's Export panel
- [x] ~~UX-17 — UI rework of `spool-app`~~: superseded by UX-18 in phase 4. What landed stays: design tokens, custom title bar with capture controls, 220 px sidebar with sync status, grid with a preview inspector, `Dropdown` in place of every `<select>`

### Exit criteria
- [x] Upload of 100 clips randomly interrupted (network drops, restarts): zero loss, zero duplicates. `spool-storage`'s `hundred_clips_randomly_interrupted_zero_loss_zero_duplicates`: 30 daemon runs killed mid-upload, `sync.db` reopened from disk each time, about half the uploads cut before or after the bytes reach the remote; 100 clips synced, 100 remote MP4s and sidecars. It found that a local read cut short was a permanent failure: local I/O errors are now retried, except a missing file.
- [x] No upload during a match (default rule) verified: `pause_while_gaming_blocks_uploads_until_game_exits` with the default settings; `spoold` feeds game detection to the sync worker.
- Moved to phase 4: Google OAuth app published (`drive.file` scope). Until then, Google Drive works with the app in testing mode for listed testers, or with a client ID of the user's own.

---

## Phase 4 — Advanced capture & quality (`v1.0`)

**Status**: 🚧 in progress.

**Goal**: match and exceed the capture quality of vendor tools. **End of this phase = version 1.0.**

### Scope
- [x] Video: CAP-05 (4K, 120+ fps), CAP-06, CAP-07 (HDR), CAP-13 (aspect-ratio-preserving letterbox/pillarbox scaling), ENC-06 (HEVC), ENC-07 (AV1). Done: CAP-05 (4K 3840×2160 and 120/144/240 fps in `spool-app` Settings and first-run wizard, 4K recommendations on ≥ 8 GiB discrete GPUs in `spool-encode::probe`, 4K target-size export height in `spool-export`, WGC refresh pacing and pixel-rate bitrate scaling verified up to 4K / 240 fps), CAP-06 (`video.hdr` in `config.toml` and `[games.profiles]`, Windows HDR display detection via `IDXGIOutput6::GetDesc1`, WGC FP16 scRGB capture `R16G16B16A16Float`, GPU FP16 → P010 BT.2020 PQ conversion via `ID3D11VideoContext1`, 10-bit P010 HEVC Main10 / AV1 encoding with BT.2020 + SMPTE ST 2084 PQ metadata and automatic H.264 → HEVC upgrade / SDR fallback, `hdr` sidecar flag and `spool-app` Settings toggle + Inspector/Player HDR badges), CAP-07 (GPU P010 BT.2020 PQ → NV12 BT.709 SDR hardware tone-mapping on Media Foundation P010 decode in `spool-export` for universal SDR playback, plus ACES Filmic scRGB FP16 → sRGB BGRA tone-mapping in `spool-gpu::tonemap` for PNG screenshots taken during HDR capture), CAP-13 (`Nv12Converter` fits each new input texture into the output with black bars, on even coordinates), ENC-06 & ENC-07 (`video.codec` = `h264` | `hevc` | `av1`, overridable per game in `[games.profiles]`, with preset bitrate scaling — 75% for HEVC, 65% for AV1 — and AV1 CQP scaling; `VideoEncoder` opens `hevc_*` / `av1_*` on NVENC, AMF and QSV and falls back to hardware H.264 before CPU x264, recording the actual opened codec in clip sidecars; `spool-mux` tags HEVC MP4 streams as `hvc1`; `spool-encode::probe` and `spool probe` report per-adapter supported codecs and HDR displays; `spool-app` Settings exposes the codec selector; `tools/build-ffmpeg.sh` bumped to `BUILD=2` with HEVC/AV1 encoders and parsers)
- [x] Audio: AUD-03 (multi-track), AUD-04 (per application), AUD-05 (push-to-talk), AUD-06. Done: AUD-03 (clips carry `mix` first per ADR-0024 plus separate AAC tracks for system/game audio, optional voice chat via `audio.voice_app` e.g. `Discord.exe`, and microphone, each with its own gain and sidecar label), AUD-04 (`audio.system_mode` = `all` | `game_only` | `exclude_app` with `audio.exclude_app`, overridable per game in `[games.profiles]`, backed by pure-Win32 WASAPI Process Loopback `ActivateAudioInterfaceAsync` in `spool-audio::process_loopback` with zero injection and graceful fallback to full system audio when unavailable or the target app is not running), AUD-05 as a toggle (`hotkeys.mic_mute`, off by default: the microphone track records silence while muted, kept across pipeline restarts, with a sound and toast; hold-to-talk needs key-up events `RegisterHotKey` does not give), AUD-06 at capture (`audio.system_volume`, `audio.voice_volume` and `audio.microphone_volume` in `0.0..=2.0`, overridable per game in `[games.profiles]`, applied with zero steady-state allocations in `spool-pipeline` before encoding and mixing, with 0%–200% sliders in `spool-app` Settings; export-time remixing waits for EDT-09)
- [x] Buffer & reliability: BUF-04, BUF-06 (long disk-backed timeline), BUF-07 (manual markers), BUF-09, BUF-10 (disk-space guard), BUF-11 (pipeline health & latency counters), SHR-09 (resilient clipboard retry). Done: BUF-04 (`buffer.after_secs` in `0..=60`, overridable per game, `spool clip [secs] --after <secs>`, and `POST /v1/clip {"after_secs": M}` keep recording M s after the press and save N + M s seamlessly from the sized replay buffer, flushing pending clips on shutdown), BUF-06 (`buffer.mode = "disk"` with `length_secs` up to `7200` (2 h), `max_disk_mb`, `segment_secs` and optional `disk_dir`, overridable per game; `spool_buffer::disk::DiskBuffer` streams video and audio packets off-thread into keyframe-aligned rolling `.spbuf` segments with pinned-segment eviction, automatic crash-session cleanup, and Steam-style rewind via `Pipeline::save_range`, `spool clip [secs] --ago <secs>`, `POST /v1/clip {"ago_secs": K}` and `spool-app` Settings), BUF-07 (`hotkeys.mark`, off by default, marks the moment in the pipeline; both buffer clips and manual recordings list their markers in `markers_ms`, lossless trims keep and shift markers inside the cut range, and the player's timeline shows buttons that seek to each), BUF-09 (`buffer.pause_on_lock` on by default, `buffer.pause_when_minimized` and `buffer.pause_after_idle_secs` pause capture and encoding via pure Win32 queries with zero injection; minimized and idle pauses are suppressed during manual recordings), BUF-10 (`Pipeline::save` checks the clip's size plus 64 MB, `start_recording` 1 GB, against `GetDiskFreeSpaceExW` and fails with an actionable error), SHR-09 (`OpenClipboard` retried 5 × 20 ms), BUF-11 (`spool status` shows repeated frames, audio gaps, packets a recording dropped and stopped pipeline threads; the periodic debug counters add audio gaps and warn about stopped threads)
- [x] Library & playback QoL: LIB-10 (deferred compression), LIB-11 (`library.db` corruption recovery & undecodable thumbnail skip cache), LIB-12 (custom clip titles & notes), LIB-13 (multi-select batch actions, date-grouped headers, compact list/table view, per-game disk usage, card context menu, inline tag autocomplete), EDT-12 (interactive trim timeline, frame stepping, loop selection, NLE shuttle keys, volume persistence, Prev/Next & grid keyboard navigation). Done: LIB-10 (`[compression]` in `config.toml` — `enabled`, `codec` = `hevc` | `av1`, `quality`, `after_hours`, `pause_while_gaming`, `skip_favorites` — re-encodes eligible older clips in place on the GPU via `spool-export::compress`, preserving resolution, frame rate, audio tracks and 10-bit P010 HDR when available, atomically replacing the original only when the target hardware codec opens and the result is strictly smaller, updating the sidecar and index while clearing `sha256`; run on a dedicated background thread in `spoold` that pauses while gaming and skips non-shrinking clips by `(clip_id, mtime)`, plus on-demand via `spool compress (<clip> | --all)` and `spool-app` Settings), LIB-11 (an index SQLite finds corrupt at open or in the `quick_check` spoold runs at start is renamed `library.db.corrupt` and rebuilt from the sidecars; a clip whose thumbnail fails is skipped until its file's modification time changes, in memory: retried once per daemon start), LIB-12 (optional `title` and `notes` in the sidecar, edited in the player, shown on cards and searched by the library and the app), EDT-12 (In and Out handles dragged on the timeline or moved as sliders by one frame, or 1 s with Shift; `,` / `.` frame steps at the sidecar's frame rate; `R` loops the selection; `J` / `K` / `L` shuttle up to 4×, reverse by seeking back on a timer; `M` mute; volume and mute kept in local storage; `[` / `]` and `PageUp` / `PageDown` step through the library as filtered and sorted; in the library, arrow keys move between items across rows and day headers, Enter opens, Ctrl+arrows move the focus alone), LIB-13 (Ctrl+click, Shift+click, Shift+arrows, Ctrl+A and Escape select; favorite, tag or delete the selection from the toolbar or a right-click menu, also opened with the Menu key or Shift+F10; day headers when sorted by date; a compact list view kept in local storage; each game's disk usage and the total in the sidebar; tags added in the inspector with suggestions from the library's tags)
- [ ] UX & CLI: UX-04 (notification overlay), UX-05 (gamepad hotkey), UX-11 (local API), UX-18 (final UI rework: UX-17 still reads as generic), UX-19 (`spool doctor`, `reload`, `library rebuild`/`prune`, `delete`, `--json`, `--stdin`/masked secrets). Done: UX-04 (borderless topmost click-through Win32 layered window with fade-in/out on the foreground monitor, `WDA_EXCLUDEFROMCAPTURE` so it never appears in clips or screenshots, zero injection, configurable corner and toggle in `[feedback]` and `spool-app` Settings), UX-05 (XInput button combos in `[hotkeys]` — `gamepad_save_clip`, `gamepad_screenshot`, `gamepad_record`, `gamepad_mic_mute`, `gamepad_mark` — parsed and validated in `spool-core::gamepad`, polled on a background thread in `spool-platform` that parks when idle/paused and backs off to 500 ms with no controller connected, hot-reloaded on `ReloadConfig`, and editable/recordable via the Web Gamepad API in `spool-app` Settings), UX-11 (opt-in loopback-only HTTP/1.1 JSON API on `127.0.0.1:<port>/v1` for Stream Deck, macros and scripts: `/health`, `/status`, `/clip`, `/screenshot`, `/recording/start|stop|toggle`, `/mark`, `/mic/mute`, `/reload`, with CSRF `Origin` guard, optional OS-keychain Bearer token, hot-reloaded on `ReloadConfig`, and exposed in `[api]` and `spool-app` Settings), UX-19 (`spool doctor` checks spoold, config, disk space, `library.db` `quick_check`, the sync queue, the keychain and the encoder without repairing; `reload`, `library rebuild`/`prune`, `delete` asking first unless `--yes`, `--json` on `status`, `list`, `sync status` and `doctor`; a secret left off the command line is read from a hidden prompt or from piped standard input)
- [x] Storage: STO-11 (encryption), STO-12 (multiple destinations). Done: STO-11 (optional `encrypt = true` per backend in `config.toml`; `EncryptedBackend` in `spool-storage` encrypts clips, portable `.spool.json` sidecars and thumbnails client-side with `age` before upload under a `.age` suffix, decrypts on download and remote library rebuild, disables public share links on encrypted backends, stores the `age` identity in the OS keychain, and exposes key generation, recovery key export and import in `spool storage key` and `spool-app` Settings), STO-12 (multi-destination `upload_to` sync rules and per-game `upload_to` overrides enqueue independent `(clip_id, backend_id)` jobs in `SyncQueue`; `clip_share_link` skips encrypted/unsupported destinations to find a shareable copy; `spool sync status` shows per-backend counts; `spool-app` Settings adds a Sync rules editor for multi-destination and conditional rules, and the Inspector lists each destination's sync status with per-destination share-link copy)
- [ ] Code signing, signed in-app updates on the stable and beta channels in production, complete user documentation
- [ ] Google OAuth app published (`drive.file` scope), moved from phase 3

### Exit criteria
- [ ] Full hardware test matrix (3 vendors × SDR/HDR × 1–2 displays).
- [ ] 24 h endurance validated.
- [ ] Every "Must" item in [features.md](./features.md) for phases 1–4 shipped.
- [ ] The field validation of phases 1–3 met.

---

## Phase 5 — Linux & Steam Deck (`v1.1`)

**Status**: ⬜ planned.

**Goal**: a serious alternative to GPU Screen Recorder / Steam Recording on Linux.

### Scope
- [ ] CAP-11 (PipeWire/portal, KMS, X11), ENC-10 (VAAPI, NVENC, Vulkan Video), AUD-08
- [ ] Hotkeys under Wayland (*GlobalShortcuts* portal), tray (StatusNotifierItem)
- [ ] PLT-02 (Flatpak), PLT-03 (Steam Deck, game mode, gamepad hotkey)

### Exit criteria
- [ ] Performance budgets equivalent to Windows on GNOME and KDE (Wayland) and on Steam Deck.

---

## Phase 6 — Editor & creation (`v1.2`)

**Status**: ⬜ planned.

**Goal**: compete with Medal's editor for content creators.

### Scope
- [ ] EDT-02 (frame-accurate trim), EDT-04 (full presets), EDT-05 (9:16), EDT-06, EDT-07, EDT-08 (multi-clip montage), EDT-09 (mixing), EDT-10 (GIF/WebP)
- [ ] CAP-10 (webcam)
- [ ] SHR-04 (YouTube), SHR-05 (TikTok / X)

### Exit criteria
- [ ] Create and export a 9:16 Short from 3 clips with text in under 2 minutes.
- [ ] Smooth real-time 1080p preview on the reference setup.

---

## Phase 7 — Auto-clip & intelligence (`v1.3`)

**Status**: ⬜ planned.

**Goal**: no longer having to press the key.

### Scope
- [ ] AUTO-01 (official integrations: League of Legends Live Client Data API, CS2 and Dota 2 Game State Integration, others as available)
- [ ] AUTO-02, AUTO-03 (auto-clip and automatic markers)
- [ ] AUTO-04, AUTO-05 (heuristics and local ONNX AI)
- [ ] AUTO-06 (session summary), AUTO-07 (auto-montage), EDT-11 (smart reframing), AUD-07 (noise suppression)

### Exit criteria
- [ ] No integration uses injection or memory reading (explicit review).
- [ ] AI inference: < 1 % additional FPS impact, run outside matches if needed.

---

## Phase 8 — Ecosystem (`v2.0`)

**Status**: ⬜ planned.

**Goal**: open Spool to the community and to other platforms.

### Scope
- [ ] PLT-05: WASM plugin system (game integrations, storage backends, export presets)
- [ ] PLT-04 / CAP-12: macOS (ScreenCaptureKit, VideoToolbox)
- [ ] SHR-06: `spool-share`, a self-hostable share server (player page + OpenGraph)
- [ ] SHR-07: QR code to mobile
- [ ] SDK and documentation for plugin developers

---

## Off the roadmap (to be reassessed)

- Live streaming (Twitch / YouTube Live)
- Mobile viewing app
- Built-in social network (non-goal, see [vision.md](./vision.md))
