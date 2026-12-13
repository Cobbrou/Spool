# Spike 1 — Windows.Graphics.Capture → D3D11 texture

Phase 0 throwaway prototype ([roadmap](../../docs/roadmap.md#phase-0--foundations)). Question: what does WGC capture cost per frame, and does it keep frames on the GPU?

What it does:

1. creates a D3D11 device on a chosen DXGI adapter;
2. captures the primary monitor (or a window) through a free-threaded `Direct3D11CaptureFramePool`, cursor and yellow border disabled;
3. on every frame, copies the captured texture **GPU-to-GPU** into a texture it owns (what the pipeline will hand to the color converter / encoder) — no CPU readback;
4. reports the CPU time of the frame callback, the capture latency (frame `SystemRelativeTime` → callback, both on QPC), the frame pacing and the CPU usage of the whole process.

## Usage

```bash
cargo run -p spike-wgc --release -- [--seconds 10] [--adapter 0] [--window "exact window title"]
```

WGC only delivers a frame when the captured content changes: run a game, a video or a GPU demo on the captured monitor. To measure the FPS impact on a game, run PresentMon with and without the spike ([performance.md](../../docs/performance.md#3-measurement-methodology)).

The latency is "frame present → callback". On static content WGC re-delivers an old frame, so the latency max then measures how long the screen stayed still: only read it with continuously changing content.

The callback CPU total (sum of callback durations) is the reliable CPU figure; `GetProcessTimes` is charged at clock-tick granularity and misses short bursts.

## Results

One row per run (release build, `--seconds 10`).

| Date | Machine | Adapter | Source | Content | FPS | Callback CPU p50 / p99 (µs) | Latency p50 (µs) | Callback CPU total | Game FPS impact |
|---|---|---|---|---|---|---|---|---|---|
| 2026-12-13 | Laptop, RTX 4060 Laptop (32.0.16.1714) + Iris Xe (31.0.101.5186), Windows 11 26300, 1080p display on the Iris Xe | 0 — Iris Xe | Monitor | Idle desktop | 15.2 | 383 / 3466 | 676 | 0.029 % (46 ms) | — |
| 2026-12-13 | same | 1 — RTX 4060 | Monitor | Idle desktop | 14.3 | 426 / 991 | 7793 | — | — |
| 2026-12-13 | same | 2 — Basic Render | Monitor | Idle desktop | 15.4 | 182 / 396 | 15270 | — | — |

## Findings so far

- **No CPU readback is needed**: the frame arrives as an `ID3D11Texture2D` and is copied GPU-to-GPU; the callback costs ~0.3–0.4 ms of CPU per frame (p50), a few ms at p99.
- **Hybrid GPUs (laptops)**: the device must live on the adapter that drives the captured monitor. On another adapter, WGC copies each frame across GPUs: latency rises from ~0.7 ms to ~7.8 ms (RTX) or ~15 ms (software). The pipeline must pick the adapter from the monitor (`IDXGIAdapter::EnumOutputs`), and encoding on a different GPU (NVENC while the display is on the iGPU) needs its own measurement ([performance.md §4](../../docs/performance.md#4-known-pitfalls)).
- WGC delivers frames at the rate the content changes, not at a fixed rate: the constant-frame-rate encoder input (architecture §2.1) must duplicate frames itself.

## Still to measure (needs a game)

Run a game at 1080p60 (borderless) on the monitor, then:

```bash
cargo run -p spike-wgc --release -- --seconds 60 --adapter 0
```

and compare the game's FPS and 1 % lows with PresentMon, with and without the spike (3 runs each). Repeat with `--window "<game window title>"`.
