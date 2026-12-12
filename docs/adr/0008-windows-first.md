# ADR-0008 — Windows as the priority platform

- **Status**: Accepted
- **Date**: 2026-12-12

## Context

The large majority of PC players and of the competitors' users are on Windows. Linux (and the Steam Deck) is a growing, under-served market; macOS is marginal for gaming.

## Decision

Windows 10 (2004+) and Windows 11 are the priority platform for phases 1 to 4 (up to `v1.0`). Linux comes in phase 5, macOS in phase 8.

To keep the door open:
- domain crates (`buffer`, `mux`, `library`, `storage`, `ipc`…) stay platform-independent and are built and tested on Linux in CI from phase 0;
- OS-specific code lives only in backend crates behind `#[cfg(target_os = "...")]`.

## Consequences

- Faster path to a useful product for most users.
- The capture/encoding backends are Windows-only at first (WGC, D3D11, WASAPI).
- Porting to Linux is a matter of new backends, not a rewrite.
