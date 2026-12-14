# Performance: budgets and strategies

> Performance is a feature. Every target below must be **measured** by a reproducible benchmark before it is claimed as met.

## 1. Budgets

Reference setup ([ADR-0013](./adr/0013-fps-budget-reference-setup.md)): Windows 11, mid-range GPU (RTX 4060 / RX 7600 / Arc A750 class) driving the display, 6-core CPU, 1080p60, H.264 20 Mb/s, 2 min buffer, system audio + microphone.

| Metric | Target | Acceptable limit | Measured with |
|---|---|---|---|
| Impact on the game's average FPS | < 2 % | < 4 % | PresentMon, with/without Spool |
| Impact on 1 % lows | < 3 % | < 5 % | PresentMon |
| Daemon CPU (buffer active) | < 2 % (all cores) | < 4 % | ETW / performance counters |
| Daemon CPU (idle, no game) | ≈ 0 % | < 0.2 % | same |
| Daemon RAM excluding buffer | < 80 MB | < 150 MB | Private working set |
| Extra VRAM | < 150 MB | < 300 MB | DXGI / vendor tools |
| Frames dropped by the pipeline | 0 | < 0.1 % | Internal counter |
| Save time for a 60 s clip | < 1 s | < 2 s | Hotkey → file renamed |
| Hotkey → notification latency | < 300 ms | < 500 ms | Internal trace |
| Daemon startup | < 300 ms | < 1 s | Internal trace |
| A/V desync | < 20 ms | < 40 ms | Flash + beep test pattern |
| A/V drift over 4 h | < 20 ms | < 40 ms | Endurance test |
| Installer size | < 40 MB | < 80 MB | — |

## 2. Strategies

### 2.1 GPU critical path
- **End-to-end zero-copy**: capture → conversion → encoding, with no transfer to CPU RAM. Screenshots (LIB-09) copy one frame each, on request: the `encode-video` thread only queues a GPU copy to a staging texture (0.12 ms at 1080p, 0.17 ms at 4K); the caller maps it and writes the PNG ([ADR-0017](./adr/0017-screenshots.md)). Thumbnails (LIB-03) never touch captured frames: after a clip is saved, a background thread decodes one keyframe of it on the GPU (Media Foundation, DXVA) and reads back a 480-pixel image, 55 ms per clip ([ADR-0018](./adr/0018-thumbnails.md)). The other exception is the x264 fallback (ENC-04), used only when the GPU has no hardware encoder or it fails to open: each NV12 frame is downloaded through one reused staging texture, then x264 encodes it on 4 threads (`superfast`, no B-frames). Measured at 1080p60 on a 16-thread laptop CPU, with a detailed picture panning 16 px a frame: 159 frames/s, 2.6 times real time (1 thread: 67, auto with 24 threads: 208). The cost in game FPS is not measured yet: spoold logs a warning when it falls back.
- Color conversion and scaling in **a single** GPU pass.
- Hardware encoder configured for low latency, without costly B-frames if they cost FPS (measured per vendor).
- Pre-allocated texture pool; no GPU resource creation per frame.

### 2.2 CPU and memory
- No async runtime in the critical path; dedicated threads and bounded *lock-free* channels.
- **Zero allocations per frame**: recycled buffers, arenas for the ring buffer.
- The buffer stores **compressed packets**, never raw frames.
- Clip saving **without re-encoding** (packet remux).
- Thread priorities through MMCSS; I/O threads at low priority.
- The daemon embeds **no webview**; the UI is a separate process.

### 2.3 Staying quiet outside games
- "Buffer only while gaming" mode (BUF-08): pipeline stopped outside games.
- Game detection through system events (foreground window change, process creation) rather than aggressive polling.
- Cloud uploads paused during matches.

### 2.4 Disk
- Clips written from a low-priority thread, in large blocks.
- `fsync` + atomic rename for safety, without blocking capture.
- Disk-backed buffer (BUF-06): pre-allocated, reused segments to limit fragmentation and SSD wear.

### 2.5 Compilation
Release profile:

```toml
[profile.release]
lto = "fat"
codegen-units = 1
opt-level = 3
debug = "line-tables-only"   # symbols for crash reports
strip = "none"               # separate symbols (PDB) published apart

[profile.profiling]
inherits = "release"
debug = true
```

- No `target-cpu=native` for distributed builds (portability); possibly x86-64-v3 variants later.
- `panic = "unwind"` in the daemon so a panicking thread can be isolated and an emergency buffer save attempted ([ADR-0009](./adr/0009-technology-stack.md)).
- Allocator: system default; `mimalloc` to be evaluated by benchmark.

## 3. Measurement methodology

- **Micro-benchmarks** with `criterion` (mux, ring buffer, IPC serialization, sidecar conversion).
- **Macro-benchmarks**, automated: a reference game or GPU demo (reproducible scene), PresentMon with and without Spool, at least 3 runs. Without a game or administrator rights, [`tools/bench-game`](../tools/bench-game/README.md) stands in for a CPU-bound game and times its own frames; its CPU work is a fixed amount, since a timed busy loop hides slowdowns.
- **Profiling**: `tracing` + Tracy (`tracing-tracy`), Superluminal / WPA on Windows, `perf` on Linux.
- **Endurance tests**: buffer running 24 h with random saves, monitoring RAM (leaks), A/V drift and dropped frames.
- **Regression tracking**: benchmark results are published with every release; a regression > 5 % blocks the release.

## 4. Known pitfalls

- **NVENC session limit** on consumer GPUs: a single session for Spool, shared between buffer and recording.
- **Exclusive fullscreen**: increasingly rare (DX12 *flip model*), but can prevent the overlay and some captures; document it and recommend borderless windowed mode when needed.
- **Hybrid GPUs (laptops)**: capture and encoding run on the GPU that renders the game (the dedicated one: NVENC / AMF), as on a desktop ([ADR-0012](./adr/0012-capture-and-encode-on-the-game-gpu.md)). When the display is driven by the integrated GPU (Optimus without a MUX switch), WGC copies each frame to our device on the dedicated GPU: ~1 % of FPS and +2.6 ms of latency, whereas encoding on the integrated GPU (QSV) cost 14.6 % of FPS in a CPU-bound game. The integrated GPU encoder is only a fallback.
- **Capture on an integrated-GPU display slows the game's uncore**: on such a laptop, a 60 fps capture costs a CPU-bound game ~6–8 % of its FPS whatever Spool does. The game runs as much but slower: work in L1 loses 1.5 %, work in L3 or memory 6–7 %. The work Windows does for each captured frame contends with it for the L3, ring and memory controller it shares with the integrated GPU. Neither encoding nor our device's GPU changes it; only the captured frame rate does ([bench-game](../tools/bench-game/README.md#findings), [ADR-0013](./adr/0013-fps-budget-reference-setup.md)). The budgets in §1 are for the reference setup, a display on the dedicated GPU.
- **WGC update rate**: WGC rounds `MinUpdateInterval` up to whole refreshes, so its default (16 ms) gives mostly one frame every 3 refreshes (20.8 ms, ~50 frames/s measured) on a 144 Hz display, and a 60 fps clip repeats about one frame in eight. Each captured frame costs the game FPS, so Spool sets the interval from the refresh rate and the frame rate: `refresh / fps` refreshes per frame, e.g. 72 frames/s at 144 Hz, exactly 60 at 60, 120 or 240 Hz ([`wgc::update_interval`](../crates/spool-capture/src/wgc.rs)). `min_update_interval_ms` overrides it.
- **Not a power-budget effect**: while its window is captured, the game itself spends more CPU time per frame, but the CPU clock barely moves (~2 %), and running the capture process under EcoQoS (efficiency cores) changes nothing ([spike-wgc](../tools/spike-wgc/README.md#phase-0-exit-criterion-power-budget-ecoqos-and-the-capture-rate)).
- **Independent flip**: a game in independent flip bypasses DWM, so monitor capture sees almost none of its frames (15 fps measured); capture the game window.
- **Variable refresh rates (VRR, 144/240 Hz)**: capture at the target rate, not the display's.
- **HDR**: poor handling produces washed-out clips; test on real HDR displays.
