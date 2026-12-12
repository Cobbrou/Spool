# ADR-0002 — Split the capture daemon and the interface

- **Status**: Accepted
- **Date**: 2026-12-12

## Context

The capture pipeline runs during matches; the UI (library, player, editor) is used occasionally and is inherently heavier (webview, video decoding, thumbnails).

## Options considered

1. **Single process** — simpler (no IPC); but the UI weighs on memory permanently and a UI crash stops capture.
2. **Separate daemon + UI** — the daemon stays minimal; the UI is opened and closed on demand; requires a versioned IPC protocol.

## Decision

Two processes: `spoold` (capture, buffer, hotkeys, sync, tray) and `spool-app` (UI), plus the `spool` CLI. They communicate over a named pipe / Unix socket, with the protocol defined in `spool-ipc`.

## Consequences

- Minimal footprint during matches; a UI crash never affects capture.
- The CLI and future integrations (Stream Deck) use the same API as the UI.
- Cost: an IPC protocol to design, version and test; two binaries to ship and update together.
