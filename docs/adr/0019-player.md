# ADR-0019 — The player: the webview's `<video>`, audio tracks through Chromium's AudioVideoTracks

- **Status**: Accepted
- **Date**: 2026-12-14

## Context

LIB-04 plays clips in the library: playback, scrubbing, speed and the choice of an audio track. Spike 5 showed WebView2's `<video>` playing our clips smoothly, decoded on the GPU ([ADR-0003](./0003-tauri-ui.md)). A clip has one AAC track per source, system audio then microphone (AUD-01, AUD-02). Chromium plays the first audio track of a file and, by default, exposes no `audioTracks` list to choose another.

The window also needs the clips themselves: `spool-app` does not exist yet, and the daemon's IPC has no request that lists clips.

## Options considered

1. **`<video>` with `--enable-blink-features=AudioVideoTracks`** passed to WebView2: `HTMLMediaElement.audioTracks` appears, one entry per track, and enabling one disables the others. Checked in Edge 159 (the engine of WebView2) with a two-track clip of spoold: two tracks listed, switching accepted. A Blink flag, not a web standard Chromium ships: it could go away.
2. **Remux each audio track to its own file** on demand, or **decode the audio in Rust** and play it beside a muted video: works without a flag, but a temporary copy of the clip or a second player kept in sync by hand.
3. **A native player** (Media Foundation) in the window: track selection built in, but the video outside the webview, against ADR-0003.
4. Data: **read `library.db`** through `spool-library` from the window's Rust side, as `spool list` does, or **ask the daemon** over IPC.

## Decision

Option 1, and the window reads the index itself.

- The page plays the clip from disk through Tauri's asset protocol, its scope widened at run time to the folders of the listed clips and to the thumbnails folder. Native controls give playback, the timeline (scrubbing) and volume; a speed menu (0.25× to 2×) and, for a clip with several tracks, an audio track menu sit above it. The track menu names tracks from the sidecar's labels, translated.
- WebView2 starts with `--enable-blink-features=AudioVideoTracks` (with Tauri's default `--disable-features` kept).
- `spool-app` opens `library.db` read-only in practice: it lists, it never writes. No index yet means an empty library. New clips appear when the window comes back to the front.

## Consequences

- One track at a time: hearing system audio and microphone together needs a mix, by a remux (option 2) or at save time; added if users ask.
- If a WebView2 update drops the flag, `audioTracks` disappears: the menu then does nothing and the first track plays, the system audio. Option 2 is the fallback.
- The window works without the daemon. When the IPC gains its event stream (`SubscribeEvents`), new clips can show without a focus change.
- The asset protocol may read every folder that holds a listed clip: the library's own folders, chosen by the user.
