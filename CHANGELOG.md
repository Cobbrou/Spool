# Changelog

All notable changes to Spool are documented in this file. It is generated
from commit messages by [git-cliff](https://git-cliff.org/); versions follow
[Semantic Versioning](https://semver.org/) and the [roadmap](docs/roadmap.md).

## [0.5.0] — 2026-12-18

Reworked the desktop UI design system with Tailwind CSS v4, OKLCH semantic tokens, bundled Geist Variable fonts and refined typography (UX-18), reduced daemon RAM footprint, fixed locked-executable replacement in the Windows installer on update, fixed immediate config persistence when adding a storage backend, and shipped a full security, soundness and maintainability audit (library/Tauri path validation, thumbnail path traversal sanitization, local HTTP API overflow/thread-cap/Host hardening, overlay re-entrancy fix, buffer-reload fix, secret Debug redaction, HTTPS update enforcement, and workspace/Tauri/CLI modularization).

## [0.4.1] — 2026-12-15

Patch release fixing a crash (`STATUS_ACCESS_VIOLATION` in `DrawTextW`) in `spoold` when Windows repaints the hidden notification overlay window before any toast is displayed (UX-04).

## [0.4.0] — 2026-12-15

Phase 4 milestone release — advanced capture, encoding, audio, storage and library power features: 4K/240 fps capture, HEVC and AV1 hardware encoding, 10-bit HDR capture with GPU SDR tone-mapping for exports and screenshots, aspect-ratio letterboxing; per-app WASAPI Process Loopback audio (`game_only`, `exclude_app`, dedicated voice track), per-track volume gain and mic-mute hotkey; disk-backed rolling replay buffer (up to 2 hours) with rewind (`--ago`), before+after clip saving, moment markers, automatic capture pause (lock/minimized/idle), disk-space guard and pipeline health counters; deferred background HEVC/AV1 compression, self-healing `library.db` and thumbnail skip cache, custom clip titles and notes, multi-select batch actions, date headers, compact list view, per-game disk usage and NLE player controls; client-side `age` encryption and multi-destination sync rules; borderless in-game notification overlay (zero injection), XInput gamepad hotkeys, loopback HTTP JSON API, and `spool doctor` / `compress` / `library` CLI commands.

Known limitations: final UI rework (UX-18), code signing, Google OAuth app publication, full 3-vendor hardware test matrix and 24 h endurance validation remain before `v1.0.0`.

## [0.3.1] — 2026-12-15

Patch release from the full `0.3.0` performance, reliability and security audit: ring-slab replay buffer, high-resolution frame pacing and MMCSS for `encode-video`, streaming trims and downloads, k-way MP4 merge, fat LTO release builds, D3D11 device-lost recovery, OAuth loopback and Windows Credential Manager chunking for large tokens, `only_if_synced` retention quota and thumbnail cleanup fixes, UWP game detection, zero-alloc minidump handler, and UI/accessibility/i18n fixes (including share-link copy in Player & Inspector).

## [0.3.0] — 2026-12-15

Phase 3: external storage and sharing. Clips sync to your own storage (Google Drive, S3-compatible such as R2, B2 or MinIO, WebDAV/Nextcloud, OneDrive, Dropbox, SFTP) through a persistent queue that survives restarts and network drops, pauses while a game runs and verifies every upload; local retention only deletes clips with a verified remote copy. Clips can be shared by link or posted to a Discord webhook, exported to a target size (Discord 10, 50 or 500 MB presets) re-encoded on the GPU, and Discord Rich Presence is available as an opt-in. The window gets a new native desktop layout.

Known limitations: only Google Drive has been checked against the real service; the Google OAuth app is not published yet, so sign-in works for listed testers or with your own client ID. OneDrive and Dropbox need a client ID of your own. AMF encoding is still untested on an AMD GPU.

## [0.2.2] — 2026-12-15

Patch release adding interactive keybind recording, audio device selection, detected games in Settings, clip deletion & external-delete pruning, AppData sidecar storage, live hotkey/config reload over IPC, and closing the Spool window when quitting from the system tray.

## [0.2.1] — 2026-12-14

Patch release with faster cached release builds (`Swatinem/rust-cache` + thin LTO), validating signed in-app updates (`v0.2.0` → `v0.2.1`) from the Spool UI.

## [0.2.0] — 2026-12-14

Phase 2 release (Library & interface): ships the `spool-app` desktop window alongside `spoold` and `spool` in a 1-click Windows installer, with the clip library, built-in player, lossless trims, game detection, per-game profiles, multi-monitor capture, hardware encoder probing, signed in-app updates, and local crash reports.

Known limitations:
- AMD GPUs (AMF encoding) are untested; Spool falls back to x264 if AMF fails.
- The installer is not code-signed yet: Windows SmartScreen warns on first run.
- External storage backends and sharing links arrive in phase 3.

### Features

- **library**: Write a sidecar for each clip and index it in SQLite (LIB-01, LIB-02, ADR-0016)
- **library**: Tag clips and mark favorites (LIB-06)
- **library**: Sort, filter and search the clips (LIB-05)
- **library**: Delete old clips by retention rules (LIB-07)
- **library**: [**breaking**] Take screenshots into the library (LIB-09, ADR-0017)
- **library**: Make a thumbnail of each clip (LIB-03, ADR-0018)
- **app**: Play clips in the library window (LIB-04, ADR-0019)
- **app,cli**: Trim clips without re-encoding (EDT-01, ADR-0020)
- **app,cli**: Copy a clip to the clipboard as a file (SHR-01)
- **daemon,cli**: [**breaking**] Save clips of several lengths, one hotkey each (BUF-03)
- **games,daemon**: Detect the game being played (GAME-01, ADR-0021)
- **games,daemon**: Add custom games and exclusion list (GAME-02, GAME-05)
- **daemon,games**: Run replay buffer only while gaming (BUF-08)
- **core,daemon**: Add per-game profiles (GAME-03)
- **mux,pipeline,daemon,cli**: [**breaking**] Add crash-safe manual recording (BUF-05)
- **core,pipeline,daemon**: Follow the detected game automatically (CAP-04)
- **capture,core,pipeline,daemon**: Make cursor capture configurable (CAP-08)
- **app,update,core**: Add full UI, first-run wizard, themes, EN/FR i18n and signed in-app updater (UX-06, UX-08, UX-09, UX-12, UX-13)
- **update,core,daemon,app**: Add stable and beta update channels (UX-15, ADR-0011)
- **encode,cli,app**: Probe hardware encoders and suggest settings (ENC-09)
- **capture,core,pipeline,daemon,app**: Add multi-monitor capture (CAP-09)
- **games,core,app**: Add local game icons and cover art (GAME-04)
- **platform,daemon,cli,app**: Add local crash reports and minidumps (PRV-05)
- **app,library**: Add updater public key, quiet NSIS relaunch and 5,000-clip library optimizations (UX-12, LIB-01)

## [0.1.0-alpha.1] — 2026-12-14

First alpha of phase 1 (Instant Replay): Windows only, no window, a tray icon, a hotkey and the `spool` command line. Install it, play, press Alt+F10, get a clip.

Known limitations:
- AMD GPUs (AMF encoding) are untested; Spool falls back to x264 if AMF fails.
- The installer is not code-signed yet: Windows SmartScreen warns on first run.
- The FPS cost of capture is not yet measured on the reference setup.

### Features

- **tools**: Add the WGC capture spike (CAP-01, CAP-02)
- **tools**: Encode captured frames with FFmpeg without CPU copies (ENC-01, ENC-03, ENC-05, ENC-08, ADR-0004)
- **tools**: Tune the WGC update interval and capture source (CAP-01, CAP-02, ENC-01, ENC-03)
- **buffer**: Add the spool-buffer crate skeleton
- **buffer**: Keep encoded packets in a keyframe-indexed ring buffer (BUF-01, BUF-02)
- **tools**: Save clips from the replay buffer in the WGC spike (BUF-01, BUF-02)
- **buffer**: Take a track's packets from a given timestamp (BUF-02, AUD-01)
- **tools**: Record WASAPI audio with the video in the spike (AUD-01, AUD-02, BUF-02)
- **tools**: Play local clips in a Tauri 2 + Svelte window (LIB-04)
- **capture,audio**: Add synthetic video and audio test sources
- **tools**: Run the WGC spike under EcoQoS and log the CPU clock
- **capture**: Add the Windows.Graphics.Capture backend (CAP-01, CAP-02)
- **gpu**: Add the BGRA to NV12 converter (CAP-05, ENC-01)
- **encode**: Add the FFmpeg hardware H.264 encoder
- **mux**: Write clips as MP4 without re-encoding (BUF-02)
- **encode**: Add the AAC audio encoder
- **audio**: Add the WASAPI capture backend (AUD-01, AUD-02)
- **pipeline**: Wire capture, encoding and buffers (BUF-01, BUF-02)
- **daemon**: Add spoold, clips on a hotkey or the tray (UX-01, UX-02)
- **ipc,cli**: Add the daemon IPC and the spool command (UX-10)
- **platform**: Sound and toast when a clip is saved (UX-03)
- **platform**: Start spoold at login (UX-07)
- **encode**: CBR, VBR and CQP rate control, quality presets (ENC-08)
- **encode**: Fall back to x264 without a hardware encoder (ENC-04)
- **update**: [**breaking**] Check GitHub Releases for a newer Spool (UX-14)
- **capture**: Game window capture and DXGI fallback (CAP-02, CAP-03)
- **capture,pipeline**: Match the capture rate to the display refresh (CAP-02, CAP-05, ADR-0012)
- **daemon,cli**: Add debug logs to attach to bug reports (UX-16)
- Ship a per-user Windows installer with each release

### Bug fixes

- **tools**: Parse every ffprobe line in the A/V sync measure
- **tools**: Drop a stray Wait-Job line in the FPS measure script

### Documentation

- Add initial project documentation
- Add contribution guide, release policy and update delivery (UX-12, UX-14, UX-15, ADR-0010, ADR-0011)
- Plan Discord Rich Presence and allow automatic commits (SHR-08)
- **tools**: Record the in-game WGC capture measurements (CAP-01, CAP-02)
- Capture and encode on the GPU that renders the game (ENC-01, ENC-02, ENC-03)
- **tools**: Record the in-game cost of capture and encoding (CAP-01, CAP-02, ENC-01)
- **adr**: Add ADR-0012 to capture and encode on the game GPU (ENC-01, ENC-02, ENC-03)
- **tools**: Measure WGC at a 13 ms update interval (CAP-02)
- **tools**: Fix the measured WGC rate at 13 ms
- **tools**: Meet the phase 0 FPS criterion, rule out the power budget
- Close phase 0 and start phase 1
- Track roadmap progress with checkboxes
- **adr**: Apply the FPS budget to the reference setup (ADR-0013)
- **roadmap**: Keep checks that need testers out of the exit criteria

### Build

- Set up the Cargo workspace and CI
- **tools**: Build our own minimal FFmpeg
- **tools**: Switch to our own FFmpeg build and ship its source


