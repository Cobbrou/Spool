# ADR-0024 — Clips with several audio sources carry their mix, first

- **Status**: Accepted
- **Date**: 2026-12-15

## Context

A clip has one AAC track per source, system audio then microphone (AUD-01, AUD-02). Every player plays one audio track: the first. The window's player can switch tracks ([ADR-0019](./0019-player.md)) but plays one at a time, and Discord, browsers or Windows' own player only ever play the first one. With the microphone on, users watching or sharing a clip do not hear their own voice. ADR-0019 left the mix "if users ask": they ask.

Our minimal FFmpeg ([ADR-0015](./0015-own-minimal-ffmpeg-build.md)) has no AAC decoder.

## Options considered

1. **Play the microphone beside the video in the window** (a second `<audio>` kept in sync): no change to files, but only the window hears it, never a shared clip.
2. **Mix at capture**, a third encoder fed by both audio threads: the mix is ready when a clip is saved, but it puts a new thread and its synchronisation in the critical path, and a microphone lost for good would hold the mix back.
3. **Mix when a clip is saved**: the audio tracks of the clip are decoded, summed and encoded again into one more track. Off the critical path; the decoder is Media Foundation's AAC decoder, as exports decode video with Media Foundation ([ADR-0023](./0023-export-decoding.md)), or FFmpeg's after a rebuild of our FFmpeg.

## Decision

**Option 3, with Media Foundation.** When a saved clip has two audio tracks or more, `spool-pipeline` writes them to a small audio-only MP4 next to the clip, decodes it with `spool-audio::decode` (Media Foundation), sums the tracks sample by sample (clamped to full scale), encodes the sum with the capture's AAC encoder at the tracks' bitrate and writes the clip with the mix as its first audio track: video, mix, system audio, microphone. The sidecar labels it `mix`, so the window's track menu names it and still offers each source alone.

## Consequences

- Every player, Discord included, plays system audio and microphone together; the separate tracks stay for editing (AUD-03).
- Saving takes longer: about 0.9 s more for 30 s of audio (Release build, 160 kb/s), most of it FFmpeg's AAC encoder; a 10-minute buffer adds about 20 s to its save. The save runs on the daemon's command thread, not in the capture threads. FFmpeg's `aac_coder=fast` would halve it, at the mix's quality.
- Manual recordings (BUF-05) are written live and keep one track per source, without a mix.
- No change to the FFmpeg build. Mixing stays Windows-only, like the capture.
- Plain summing can clip when both sources are loud at once; per-track volume (AUD-06) will set the gains of the mix.
