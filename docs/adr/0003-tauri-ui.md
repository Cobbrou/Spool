# ADR-0003 — Tauri 2 for the interface

- **Status**: Accepted (spike 5 in phase 0 confirms the measurements)
- **Date**: 2026-12-12

## Context

The UI must display a library of thousands of clips, play videos (H.264, HEVC, AV1) with smooth scrubbing and, later, provide an editor with a timeline. It does not run during matches (ADR-0002), so the memory constraint is looser than for the daemon.

## Options considered

1. **Tauri 2** — Rust backend, web frontend; system webview (WebView2 on Windows) with hardware video playback through `<video>`, rich UI ecosystem, built-in bundler/updater. Downsides: depends on the system webview, mixes languages.
2. **Slint** — native declarative UI, lightweight; video playback must be built by hand.
3. **egui** — immediate mode, simple; not suited to a polished consumer UI, video must be built by hand.
4. **iced** — Elm-like, native; limited video ecosystem.

## Decision

Tauri 2 with a Svelte 5 + TypeScript frontend (see ADR-0009). Spike 5 must confirm smooth playback of 1440p60 HEVC/AV1 clips, acceptable memory usage and startup < 1 s.

## Consequences

- Video playback and the editor benefit from the webview's media engine.
- Playable codecs depend on the webview (HEVC may require a system extension on Windows): provide a transcoded preview or a native fallback player.
- If the spike fails, Slint is the preferred alternative (new ADR).
