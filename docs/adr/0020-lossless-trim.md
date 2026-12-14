# ADR-0020 — Lossless trim: a new clip cut on the keyframe before the start, written by the window

- **Status**: Accepted
- **Date**: 2026-12-14

## Context

EDT-01 keeps the part of a clip that matters, without re-encoding: a 30 s replay often holds 8 s worth sharing. Clips are immutable ([storage.md](../storage.md): a trim creates a *new* clip), and no clip is ever lost. Spool's encoders make no B-frames and a keyframe every second (`spool-encode`), so a cut on keyframes lands at most 1 s before the chosen start. Frame-accurate cuts, which re-encode the first GOP, are EDT-02 (phase 6).

The window ([ADR-0019](./0019-player.md)) reads the index and never writes it; `spool tag` already edits sidecars and the index without the daemon.

## Options considered

1. **Where the cut runs.** In the window's process, through `spool-mux` (FFmpeg) — the window works without the daemon, but links FFmpeg; or **in spoold, over IPC** — FFmpeg stays in one process, but the window needs the daemon running and spoold's controller, which owns the pipeline, would wait on file work.
2. **The result.** A **new clip next to the original**, with a sidecar of its own — nothing is lost, and both are in the library; or **replace the original** — saves disk, against the immutability of clips and the "never lose a clip" rule.
3. **The start.** The **keyframe at or before** the chosen start — up to 1 s more than asked, nothing missing; or the keyframe after — exact or late, the start of the action may be missing.

## Decision

- `spool_mux::mp4::trim` reads the clip's packets back and writes those of the range through the same atomic writer as saved clips: the video from the keyframe at or before the start, every other track from the same instant, all up to the end. It returns the range actually kept.
- `spool_library::trim_clip` names the trim `<name>_trim.mp4` next to the clip (`_trim_2`… if taken), gives it the clip's sidecar — game, tags, favorite — with a new ID, the current date and its own length, and indexes it if the index exists. The original is kept untouched.
- The window cuts in its own process, as `spool trim <clip> <start> <end>` does: it now writes trims, their sidecars and their index rows, and nothing else.

## Consequences

- `spool-app` links FFmpeg: its CI job fetches it, and its future installer ships the DLLs that spoold already ships.
- A trim's start can be up to 1 s early; the window says so. EDT-02 removes the gap.
- A trim has no thumbnail until spoold's next pass (its start, or the next clip); its card shows a blank, and the preview on hover plays it. The IPC's event stream (`SubscribeEvents`) can wake that pass when it lands.
- A trim held in memory before writing: ≈ 375 MB for a minute at 50 Mb/s. Fine for replay clips; long manual recordings (BUF-05) need the packets streamed to the muxer instead.
- The cut follows presentation order, right for Spool's clips (no B-frames); a file from another encoder with B-frames could lose frames at the end.
