# ADR-0006 — No injection into, or memory reading of, games

- **Status**: Accepted
- **Date**: 2026-12-12

## Context

Some tools capture games by injecting a DLL that hooks DirectX/Vulkan ("game capture hook"), or detect events by reading game memory. Kernel-level anti-cheats (Vanguard, Easy Anti-Cheat, BattlEye…) may block these techniques or, worse, penalize the player.

## Decision

Spool **never** injects code into a third-party process and **never** reads a game's memory.
- Capture: official APIs only (Windows.Graphics.Capture, DXGI Desktop Duplication, PipeWire, ScreenCaptureKit).
- Overlay: a transparent topmost window, no injection.
- Auto-clip: public, documented game APIs (Game State Integration, Live Client Data API…), and analysis of the image/sound already captured.

## Consequences

- No ban risk caused by Spool: a strong argument for competitive players.
- The overlay does not show in exclusive fullscreen (now a rare case); the limitation is documented.
- Some games without a public API will not get event-based auto-clipping; local AI (phase 7) partly compensates.
- Any PR that breaks this rule is rejected.
