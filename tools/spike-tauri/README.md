# Spike 5 — Tauri 2 + Svelte 5, local MP4 playback, memory measured

Phase 0 throwaway prototype ([roadmap](../../docs/roadmap.md#phase-0--foundations)). Question: does a Tauri 2 window play our clips (1440p60 H.264, HEVC, AV1) smoothly through the webview's `<video>`, how much memory does it take, and does it start in under 1 s ([ADR-0003](../../docs/adr/0003-tauri-ui.md))?

What it does:

1. a Tauri 2 window ([`src-tauri/src/main.rs`](./src-tauri/src/main.rs)) with a Svelte 5 + TypeScript page ([`src/App.svelte`](./src/App.svelte)), built by Vite;
2. the clip given on the command line is served to the page through Tauri's asset protocol (`convertFileSrc`), its scope limited to that one file at run time;
3. the page plays it muted for N seconds, then seeks 20 times at random, and reports: first frame delay, frames presented per second (`requestVideoFrameCallback`), gaps between screen updates, decoded / dropped frames (`getVideoPlaybackQuality`), seek time (to `seeked` and to the frame on screen), and which codecs the webview claims to play;
4. [`measure.ps1`](./measure.ps1) starts it, times the startup (process start → page painted), and samples the private working set and CPU of the whole process tree: `spike-tauri.exe` and its WebView2 processes.

It sits outside the Cargo workspace (its `Cargo.toml` declares its own): Tauri needs the built frontend to compile, and webkit2gtk on the Linux CI.

## Usage

Needs Node.js and pnpm (`corepack enable pnpm`), and FFmpeg in `.ffmpeg/` for the test clips ([`tools/fetch-ffmpeg.ps1`](../fetch-ffmpeg.ps1)).

```powershell
cd tools\spike-tauri
pnpm install
pnpm tauri build                 # src-tauri\target\release\spike-tauri.exe (no installer)
.\gen-clips.ps1                  # clips\1440p60-{h264,hevc,av1}.mp4, 30 s, NVENC
.\measure.ps1 -Clips (Get-ChildItem clips\*.mp4 | % FullName) -Seconds 20 -Runs 3
.\src-tauri\target\release\spike-tauri.exe path\to\clip.mp4   # play a clip by hand
```

## Results

Machine: same laptop as spikes 1–4 (RTX 4060 Laptop + Iris Xe, 16 logical cores, Windows 11 build 26300, 1080p 144 Hz display driven by the Iris Xe), WebView2 158.0.4370.61, Microsoft HEVC and AV1 video extensions installed. Release build, 1280×800 window.

Test clips: 2560×1440, 60 fps, 30 s, NVENC, 2 s GOP, no B-frames, `testsrc2` + noise to hold the bitrate: H.264 40 Mb/s, HEVC 30 Mb/s, AV1 25 Mb/s. Each played 20 s, 3 runs per codec.

### Startup and memory

| Date | State | Startup (process start → page painted) | Processes | Private working set |
|---|---|---|---|---|
| 2026-12-13 | Idle, no clip (3 runs) | 956 ms (cold), 686, 675 ms | 7 | 86–90 MB |
| 2026-12-13 | Playing a 1440p60 clip (9 runs) | 357–654 ms | 7 | 271–292 MB average, 384–412 MB peak |

### Playback

| Date | Codec | Presented FPS | Dropped frames (of ~1 200) | Screen update gap p50 / p99 / max (ms) | First frame (ms) | Seek → frame shown p50 / p99 (ms) | CPU (whole machine) |
|---|---|---|---|---|---|---|---|
| 2026-12-13 | H.264 | 60.0 | 0, 1, 2 | 20.8 / 27.9 / 28–57 | 90–106 | 99–122 / 273–433 | 1.7–2.9 % |
| 2026-12-13 | HEVC | 60.0 | 0, 0, 0 | 20.8 / 28.0 / 28–42 | 114–160 | 67–92 / 129–140 | 1.5–3.1 % |
| 2026-12-13 | AV1 | 60.0, 60.0, 59.1 | 0, 1, 17 | 20.8 / 27.8 / 28–35 | 96–132 | 92–117 / 184–289 | 0.8–3.1 % |

The webview answers `probably` for all three codecs. The GPU "Video Decode" engine of the Iris Xe runs at 12–16 % during playback and the RTX stays asleep: decoding is in hardware, on the GPU that drives the display.

The gaps between screen updates are those of 60 fps on a 144 Hz display (2 or 3 refreshes: 13.9 or 20.8 ms, p99 27.8 ms = 4 refreshes), not stutter: every frame is presented.

## Findings

- **Playback is smooth for all three codecs at 1440p60**: 60 frames presented per second, 0–2 dropped frames out of 1 200 except one AV1 run (17, 1.4 %), in hardware for ~2 % of the CPU. HEVC and AV1 play natively here, but through the Microsoft extensions: a machine without them falls back as ADR-0003 foresees.
- **Startup is under 1 s**: ~0.35–0.7 s warm, ~1 s on the very first (cold) launch.
- **Memory**: ~90 MB private idle, ~280 MB while playing a 1440p clip (peak ~400 MB), across 7 processes, most of it in WebView2. No budget for the UI yet: it does not run during matches ([ADR-0002](../../docs/adr/0002-daemon-ui-split.md)), so this is acceptable, but the window should release the webview (or close) when hidden in the tray.
- **The asset protocol serves the clip straight from disk**: Tauri answers the webview's Range requests, so the first frame shows ~0.1 s after load on a 144 MB clip; the scope can be granted per file at run time.
- **Seeking a 2 s GOP takes ~0.1 s, up to ~0.4 s**: fine for a player (LIB-04), not for frame-accurate scrubbing in the editor, which will need thumbnails (LIB-03) or keyframe-only seeks while dragging.

ADR-0003 (Tauri 2) is confirmed.

## Limits

- One machine; the webview decodes on the Iris Xe. A desktop GPU, AMD, and a machine without the HEVC / AV1 extensions are still to check.
- Synthetic clips; GPU memory used by the webview was not measured.
- No library view yet: a grid of thousands of thumbnails (LIB-03, LIB-05) comes with phase 2.
