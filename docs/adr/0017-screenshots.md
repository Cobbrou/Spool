# ADR-0017 — Screenshots: PNG through WIC, read back on demand, in the clip library

- **Status**: Accepted
- **Date**: 2026-12-14

## Context

LIB-09 takes screenshots with a hotkey and puts them in the library, next to the clips. Three choices follow. The image: the frames never leave GPU memory ([performance.md](../performance.md) §2.1), and the replay buffer holds H.264 scaled to the clip's size, so a full-quality screenshot needs one frame read back to the CPU. The format and its encoder: Spool's FFmpeg is built with `--disable-everything` ([ADR-0015](./0015-own-minimal-ffmpeg-build.md)), without a PNG or JPEG encoder or zlib. The library: sidecars and the index describe MP4 clips ([ADR-0016](./0016-clip-sidecars-and-index.md)).

## Options considered

1. **Decode the replay buffer**: no new GPU → CPU copy, but the image is compressed and scaled, and the newest frame needs its whole GOP decoded.
2. **Read the captured texture back on the `encode-video` thread**, the one that owns it: full size and quality. Mapping it there would stall encoding (measured: 6 ms at 1080p, 21 ms at 4K, over a 16.7 ms frame at 60 fps).
3. **Copy it on the `encode-video` thread, map it on the caller's**: the copy is queued on the GPU; the caller polls the map without waiting inside it, so the context's lock (`SetMultithreadProtected`) is never held during the wait.
4. Encoders: **FFmpeg** (rebuild with `png` and zlib), the **`png` crate** (a new dependency), or the **Windows Imaging Component** (WIC), part of Windows and reached through the `windows` crate already used.
5. Library: **a separate store for images**, or **the clip sidecar with a `kind`**.

## Decision

Option 3, PNG written by WIC, and the clip sidecar with `"kind": "screenshot"`.

- The `encode-video` thread checks a request channel each tick (`try_recv`: no allocation, no wait) and answers with a staging copy of the captured texture: 0.12 ms at 1080p, 0.17 ms at 4K. The caller (spoold's controller thread) maps it, copies the rows (7 ms at 1080p, 24 ms at 4K) and writes the PNG (22 ms, 77 ms) atomically: `.part`, flushed, renamed.
- The image is at the captured size, not the clip's, without alpha (24-bit BGR: a window capture's alpha is meaningless).
- A screenshot is `<YYYY-MM-DD_HH-MM-SS>.png` in the clips folder, with a sidecar of schema 1: `kind` (`clip` when absent), `duration_ms` 0, `video.codec` `png` with the image's size and `fps` 0, no audio track. A name taken by a file or a sidecar (a clip of the same second) gets `_2`, `_3`…
- Tags, favorites, sorting, filtering (`kind`) and retention treat screenshots like clips.

## Consequences

- No new dependency, no FFmpeg rebuild; the PNG code is Windows-only, in `spool-gpu`: Linux and macOS need their own encoder (or the `png` crate) when they arrive.
- The `encode-video` thread does one more atomic check a tick, and 0.2 ms of work per screenshot: no measurable FPS cost. If a screenshot ever drops a frame, the counters show it as a skip.
- An older Spool reads a screenshot's sidecar, ignores `kind`, looks for `<name>.mp4`, finds none and leaves it out of its index: no error.
- PNG files are large (about 0.5 MB for a desktop at 1080p, several MB for a game at 4K); a JPEG option, or HDR (JPEG XR, AVIF), would be a new choice here.
- The IPC protocol goes to 3 (`SaveScreenshot`, `ScreenshotSaved`).
