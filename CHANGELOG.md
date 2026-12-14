# Changelog

All notable changes to Spool are documented in this file. It is generated
from commit messages by [git-cliff](https://git-cliff.org/); versions follow
[Semantic Versioning](https://semver.org/) and the [roadmap](docs/roadmap.md).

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


