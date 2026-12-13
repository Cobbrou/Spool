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

WGC only delivers a frame when the captured content changes: run a game, a video or a GPU demo on the captured monitor. To measure the FPS impact on a game, [`measure.ps1`](./measure.ps1) runs PresentMon with and without the spike and prints the average FPS and 1 % lows ([performance.md](../../docs/performance.md#3-measurement-methodology)).

The latency is "frame `SystemRelativeTime` → callback". On static content WGC re-delivers an old frame, so the latency max then measures how long the screen stayed still. In game the p50 can be slightly negative: `SystemRelativeTime` is the composition target time, not the game's present. Read it as a relative figure between adapters.

The callback CPU total (sum of callback durations) is the reliable CPU figure; `GetProcessTimes` is charged at clock-tick granularity and misses short bursts.

## Results

Machine: laptop, RTX 4060 Laptop (driver 32.0.16.1714) + Iris Xe (31.0.101.5186), 16 logical cores, Windows 11 build 26300, 1080p display driven by the Iris Xe. Release build.

### Capture cost

| Date | Adapter | Source | Content | Capture FPS | Callback CPU p50 / p99 (µs) | Latency p50 / p99 (µs) | Callback CPU total |
|---|---|---|---|---|---|---|---|
| 2026-12-13 | 0 — Iris Xe | Monitor | Idle desktop, 10 s | 15.2 | 383 / 3466 | 676 / 8162 | 0.029 % |
| 2026-12-13 | 1 — RTX 4060 | Monitor | Idle desktop, 10 s | 14.3 | 426 / 991 | 7793 / 14451 | — |
| 2026-12-13 | 2 — Basic Render | Monitor | Idle desktop, 10 s | 15.4 | 182 / 396 | 15270 / 21653 | — |
| 2026-12-13 | 0 — Iris Xe | Window (The Sims 4, 1920×1032 client) | In game, 3 × 24 s | 55.7–56.3 | 338–365 / 931–1150 | ≈ 0 / 3778–3915 | 0.13–0.14 % |
| 2026-12-13 | 1 — RTX 4060 | Window (The Sims 4) | In game, 3 × 24 s | 55.1–55.5 | 217–245 / 765–810 | 2562–2624 / 7391–7718 | 0.09 % |

### Game FPS impact (PresentMon 2.6.1)

The Sims 4, windowed (PresentMon: *Hardware Composed: Independent Flip*), uncapped. 3 runs of 20 s per configuration, alternated; the spike captures the game window. 1 % low = average FPS of the worst 1 % of frames.

| Configuration | Average FPS | 1 % low FPS | GPU busy per frame |
|---|---|---|---|
| Without the spike (runs 2–3; run 1 was a warm-up outlier, 1 % low 121.8) | 183.6 | 140.3 | 1.74 ms |
| Spike on the Iris Xe | 183.0 (−0.3 %) | 139.6 (−0.5 %) | 1.71 ms |
| Spike on the RTX 4060 | 183.6 (0 %) | 138.7 (−1.1 %) | 1.61 ms |

The differences are within run-to-run noise: **capture alone costs no measurable FPS** on this game, well under the 2 % budget.

## Findings

- **No CPU readback is needed**: the frame arrives as an `ID3D11Texture2D` and is copied GPU-to-GPU; the callback costs ~0.2–0.4 ms of CPU per frame (p50), about 1 ms at p99 in game, 0.1 % of the CPU in total at 56 fps.
- **Capture does not cost game FPS** (The Sims 4, ~183 FPS): differences stay below 0.5 % on average and around 1 % on the 1 % lows, within noise.
- **Hybrid GPUs (laptops)**: the device should live on the adapter that drives the captured monitor. On another adapter WGC copies each frame across GPUs: latency +2.6 ms in game on the RTX, +7 ms on the desktop. The pipeline must pick the adapter from the monitor (`IDXGIAdapter::EnumOutputs`), and encoding on a different GPU (NVENC while the display is on the iGPU) needs its own measurement in spike 2 ([performance.md §4](../../docs/performance.md#4-known-pitfalls)).
- **Frame rate**: WGC delivers frames when the content changes, capped by the composition rate (~56 fps here while the game ran at 183 FPS), with an irregular interval (p50 20.8 ms, p99 27.8 ms). The constant-frame-rate encoder input (architecture §2.1) must duplicate or drop frames itself.

## Limits

- The Sims 4 is light on the GPU (~1.7 ms GPU busy per frame): a GPU-bound game, where capture and copy compete with the game for the GPU, still has to be measured, together with spike 2 (encoding).
- One machine only (laptop, hybrid GPUs); desktop GPUs from the three vendors come with the phase 1 hardware matrix.
