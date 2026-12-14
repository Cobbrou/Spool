# ADR-0018 — Thumbnails: Media Foundation on Windows, a JPEG per clip in the local cache

- **Status**: Accepted
- **Date**: 2026-12-14

## Context

LIB-03 shows a thumbnail for each clip in the library, generated in the background with hardware decoding, and a preview when the pointer rests on a clip. The library must stay smooth with 5,000 clips (phase 2 exit criteria), so the UI cannot decode clips to draw its grid: the images have to exist beforehand. Three choices follow.

- **The decoder.** Spool's FFmpeg is built with `--disable-everything` and has no decoder ([ADR-0015](./0015-own-minimal-ffmpeg-build.md)). ADR-0004 expected FFmpeg to decode for thumbnails, but adding the H.264 decoder and its D3D11VA hardware acceleration means a new FFmpeg build published by the `ffmpeg.yml` workflow, larger DLLs, and their source in the archive.
- **The frame.** Decoding a clip, or taking the captured frame at save time as screenshots do ([ADR-0017](./0017-screenshots.md)). The latter shows the end of the clip only, and nothing for clips that are already there or come from another PC.
- **The place.** Next to the clip (`<clip>.jpg`, `docs/architecture.md` §7.2 until now) or in the local cache (`%LOCALAPPDATA%\Spool\cache\`, §7.1).

## Options considered

1. **FFmpeg rebuilt with the H.264 decoder, D3D11VA and the MJPEG encoder**: portable to Linux and macOS, but a new FFmpeg release to publish and pin for one image per clip.
2. **Media Foundation's source reader** (`IMFSourceReader`), part of Windows: reads the MP4, decodes H.264 with DXVA when given a D3D11 device, converts to RGB and scales in its video processor, all on the GPU. JPEG through WIC, which already writes screenshots. Windows only.
3. **The captured frame, at save time**: no decoding at all, but the wrong moment and no thumbnail for any clip Spool did not just save.
4. Place: **next to the clip** (travels with it to remote storage, but shows in the user's folder and must be deleted with it) or **in the local cache** (made again when missing, by each PC).

## Decision

Option 2, a JPEG per clip in the local cache.

- `spool-gpu` (`thumbnail::Thumbnailer`) opens one D3D11 device and a DXGI device manager per thread, then for each clip a source reader on the first video stream, RGB32 at most 480 pixels wide with the clip's aspect ratio. It seeks to the middle of the clip (`duration_ms / 2` from the sidecar), lands on the keyframe at or before it (1 s GOP) and writes that frame as a JPEG (WIC's default quality, 0.9) atomically: `.part`, flushed, renamed. Measured on 720p and 1080p clips (debug build): under 20 KB, 55 ms per clip, 150 to 200 ms for a thread's first one; the frames come in DXGI buffers, so decoded on the GPU.
- The thumbnail of a clip is `<id>.jpg` in `%LOCALAPPDATA%\Spool\cache\thumbnails\` (`~/.cache/spool/thumbnails/` later).
- `spool-library` (`Library::update_thumbnails`) decides what to do: a thumbnail for each clip of the index that has none, newest first, and every other file of the folder deleted (a clip removed by retention or by hand, a `.part` left by a crash). Screenshots get none: the UI shows the PNG.
- `spoold` runs it on its own `thumbnails` thread, with its own index connection: once at start (after the index is rebuilt), then after each saved clip. The controller only rings it (`try_send` on a channel of one), so a clip save never waits for a thumbnail.
- The preview on hover needs nothing generated: the UI plays the clip itself, muted, in the webview, which decodes H.264 on the GPU too. It arrives with `spool-app`.

## Consequences

- No new dependency, no FFmpeg rebuild; ADR-0004's plan to decode thumbnails through FFmpeg is set aside on Windows. Linux and macOS need their own decoder when they arrive: FFmpeg with VAAPI or VideoToolbox (option 1), behind the same `make(clip, thumbnail)` closure, so `spool-library` does not change.
- One more decoder session on the GPU, a fraction of a second after each clip, on the video decode engine rather than the 3D engine the game uses. Not measured against the FPS budget yet; if it ever shows, the thread's priority can drop or the pass can wait for the end of the match.
- The thumbnails do not travel with the clips: a second PC, or a lost cache, makes them again from the clips, the first time spoold starts.
- A clip that never decodes is tried again, and logged, on each pass. A panic in the thread stops thumbnails until spoold restarts, without touching capture (`docs/quality.md` §robustness asks for a restart: added if it ever happens).
- `docs/performance.md`'s rule against GPU → CPU copies covers captured frames: a thumbnail reads back one decoded 480-pixel image per clip, off the critical path.
