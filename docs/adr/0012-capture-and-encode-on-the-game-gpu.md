# ADR-0012 — Capture and encode on the GPU that renders the game

- **Status**: Accepted
- **Date**: 2026-12-13

## Context

The pipeline needs one D3D11 device for capture, colour conversion and encoding (zero-copy, [architecture §2.1](../architecture.md#21-video-path-windows-nominal-case)). On a desktop the monitor is plugged into the graphics card that renders the game, so there is only one sensible GPU. Gaming laptops are a large share of the target users, and most of them are hybrid: the game renders on the dedicated GPU while the display is driven by the integrated GPU (Optimus without a MUX switch). There the choice matters:

- a device on the integrated GPU (the display GPU) gets captured frames without a cross-GPU copy, but encodes with the integrated encoder (QSV);
- a device on the dedicated GPU gets the better encoder (NVENC / AMF) but WGC copies each frame from the integrated GPU.

Measured with the phase 0 spikes ([`tools/spike-wgc`](../../tools/spike-wgc/README.md)) on a laptop with an RTX 4060 Laptop GPU and an Iris Xe, The Sims 4 in a CPU-bound scene (142 FPS without capture), window capture, 1080p60 H.264 20 Mb/s:

| Device | Encoder | Captured frames/s | Game FPS |
|---|---|---|---|
| RTX 4060 | NVENC | 47 | −5.7 % |
| RTX 4060 | NVENC | 90 | −9.2 % |
| Iris Xe | QSV | 98 | −14.6 % |
| Iris Xe | none (capture only) | 46 | −4.2 % |
| RTX 4060 | none (capture only) | 46 | −5.1 % |

The cross-GPU copy costs about 1 % of FPS; encoding on the integrated GPU costs far more, because on a laptop the integrated GPU shares the power budget and the memory bandwidth of the CPU the game is limited by.

## Options considered

1. **Device on the GPU that drives the captured display** — lowest capture latency and no cross-GPU copy; on hybrid laptops it means QSV, the costliest option measured, and lower encoding quality.
2. **Device on the GPU that renders the game** (the dedicated GPU when there is one) — same as a desktop; on hybrid laptops WGC adds a cross-GPU copy (+2.6 ms of latency, ~1 % of FPS).
3. **Capture on the display GPU, copy to the dedicated GPU ourselves** — two devices, a shared-texture copy we would maintain, for a gain within the measurement noise.

## Decision

**Option 2.** Spool captures, converts and encodes on the GPU that renders the game: the high-performance adapter (`DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE`), which is the only GPU on most desktops. The integrated GPU and its encoder are a fallback only, when the dedicated GPU has no usable hardware encoder.

## Consequences

- One code path for desktops and laptops; the best encoder is used.
- Hybrid laptops pay the cross-GPU copy done by WGC (~1 % of FPS, +2.6 ms of latency). A laptop in "discrete GPU" (MUX) mode behaves like a desktop.
- The adapter choice must be overridable in the configuration (multi-GPU desktops, unusual setups).
- To revisit if a measurement on another machine shows the integrated encoder cheaper than the cross-GPU copy, or if the dedicated GPU's encoder is unavailable on a significant share of setups.
