# bench-game — what capture costs a game, without the game

Phase 1 tool for the capture-cost item of the [roadmap](../../docs/roadmap.md#phase-1--mvp-instant-replay-v01): bring the FPS impact of 60 fps capture under 2 %.

`bench-game` stands in for a game:
- a borderless window covering the main monitor;
- a flip-model swap chain with tearing allowed, like a game in independent flip, presented as fast as it can;
- per frame, a **fixed amount** of CPU work (a walk through a random chain in memory, with a little arithmetic at each step) and of GPU work (copies between two 4096² textures);
- a new colour every frame, so a capture always sees new content.

It times its own frames, so measuring needs neither a game nor PresentMon (which needs administrator rights). It prints the average FPS and 1 % lows, the CPU time per frame, the time spent in `Present`, the share of the CPU work's wall time the thread actually ran (`ran_pct`, from `QueryThreadCycleTime`), and the logical processors it ran on.

[`measure.ps1`](./measure.ps1) alternates rounds: the game alone, then while the real pipeline ([`examples/capture.rs`](../../crates/spool-pipeline/examples/capture.rs): WGC → NV12 → H.264 → replay buffer, no audio) captures its window with each given configuration. The pipeline also reports how many of its frames were duplicates: a tick with no new captured frame repeats the last one, which a clip shows as a stutter.

## Usage

```powershell
cargo build --release -p bench-game -p spool-pipeline --example capture
.\tools\bench-game\measure.ps1 -Configs '--adapter 1', '--adapter 1 --interval-ms 16' [-Runs 3] [-Seconds 15] [-Game '--cpu-work 52000 --chain-kb 65536']
```

The game covers the screen for each round: leave the machine alone, on mains power. Game flags: `--cpu-work` (steps per frame), `--chain-kb` (size of the memory walked), `--gpu-copies`, `--adapter`, `--affinity` (hex mask). Pipeline flags: `--adapter`, `--backend auto|wgc|dxgi`, `--interval-ms`, `--fps`, `--kbps`, `--window` (unset: the main monitor).

**A fixed amount of work matters.** The first version spun for a fixed time per frame: capture then cost it 0.4 %, because a timed loop ends on time however slowly it runs. With a fixed amount of work, the bench shows the same cost as the phase 0 game.

## Results

Machine: the phase 0 laptop: Core i5-12500H (4 P-cores with SMT and 8 E-cores, 16 logical processors), RTX 4060 Laptop + Iris Xe, 1080p display at 144 Hz **driven by the Iris Xe**, Windows 11 26H2, on mains power. Release builds, 2026-12-13/14.

By default the game does 52,000 steps through a 64 MB chain (~5.9 ms of CPU) and 4 texture copies per frame. That gives ~166 FPS alone, CPU-bound, close to the phase 0 scene of The Sims 4 (~150 FPS, ~6.5 ms of CPU per frame). The pipeline encodes 1080p60 at 20 Mb/s CBR with NVENC on the RTX unless stated. Rounds of 12–15 s; every figure is the average of 2 or 3 rounds against the game alone in the same series.

### Where the cost goes

| Configuration | Game FPS | Change | Game CPU per frame |
|---|---|---|---|
| Game alone | 167.8 | — | 5.91 ms |
| `spike-wgc`, capture only, ~51 frames/s | 156.0 | −7.0 % | 6.34 ms |
| `spike-wgc`, capture + NVENC, ~51 frames/s | 155.8 | −7.1 % | 6.34 ms |

Encoding costs nothing measurable: the whole cost is the WGC capture session. The game does the same work more slowly. Its CPU time per frame grows by ~0.43 ms, but nothing takes the processor from it:
- `ran_pct` stays at 97.9 % with and without capture;
- the game stays on the P-cores (logical processors 0–7) either way;
- pinned to one P-core, it still loses ~5 %.

What slows down depends on what the work touches:

| Game CPU work (capture only, ~50 frames/s) | Change |
|---|---|
| In L1 (16 KB chain) | −1.5 % |
| Mostly in L2 / L3 (1 MB chain; pipeline) | −6.2 % |
| In memory (64 MB chain) | −7.0 % |

The capture slows the **uncore**: L3, ring and memory controller, which the cores share with the integrated GPU. The work of a capture (DWM copying the window into the capture's frame pool) runs on the Iris Xe here, because it drives the display. Most likely that work contends with the game for the uncore. The core clock itself barely moves: L1-bound work loses 1.5 %, and phase 0 measured a ~2 % drop of the average clock.

### Capture rate

`spike-wgc` capture only, by update interval and by the GPU of our device (game alone: 165.9 FPS):

| Interval | Captured frames/s | Device on the RTX | Device on the Iris Xe |
|---|---|---|---|
| 100 ms | ~9 | −1.7 % | −1.3 % |
| 16 ms (WGC default) | ~50–53 | −6.1 % | −5.4 % |
| 13 ms | ~69–71 | −7.4 % | −6.2 % |

The cost grows with the captured frame rate, though less than proportionally. It is ~0.1 % of FPS per captured frame/s. At 144 Hz, WGC rounds the interval up to whole refreshes: 16 ms gives mostly one frame every 3 refreshes (48/s; ~50 measured), 13 ms every 2 (72/s; ~70 measured).

### The pipeline

| Configuration | Game FPS change | Duplicated frames |
|---|---|---|
| WGC window, NVENC, interval matched to the display (12.15 ms: 72 frames/s) | −7.8 % | 0 of 840 |
| WGC window, NVENC, 16 ms (former default) | −6.2 % | ~100 of 840 (12 %) |
| WGC window, QSV on the Iris Xe, matched interval | −9.0 % | 0 |
| WGC monitor, QSV on the Iris Xe | −10.6 % | 12 % |
| DXGI Desktop Duplication, QSV on the Iris Xe | −17 % | ~0 |

Duplicates are counted after the game has started rendering. Until then its window is static, so every tick repeats a frame.

## Findings

- **On a hybrid laptop whose display is driven by the integrated GPU, capture costs ~6–8 % of a CPU-bound game's FPS at the rate a 60 fps clip needs, and Spool cannot remove it.** The cost is not Spool's CPU or GPU work:
  - it is the same with or without encoding;
  - it is the same on either GPU;
  - it is the same in our process as in the spike.

  It comes from the work Windows does for each captured frame, which contends with the game for the shared uncore. The only lever Spool has is the number of frames it captures.
- **The capture rate is now matched to the display** ([`wgc::update_interval`](../../crates/spool-capture/src/wgc.rs)): `refresh / fps` refreshes per frame. That means 72 frames/s at 144 Hz, and 60/s at 60, 120 or 240 Hz. On a 144 Hz display, a 60 fps clip then has every frame (0 duplicates instead of 12 %), for ~1.5 points of FPS more than WGC's default. A display whose refresh rate is a multiple of 60 captures exactly 60.
- **ADR-0012 holds**: QSV on the integrated GPU (−9.0 %) and DXGI Desktop Duplication (−17 %, integrated GPU only) both cost more than WGC + NVENC on the dedicated GPU (−7.1 to −7.8 %).
- **The < 2 % budget is for the reference setup** ([performance.md](../../docs/performance.md#1-budgets)): a desktop whose display is plugged into the dedicated GPU. There, DWM and the capture's copies run on that GPU and its own memory, away from the CPU's uncore. It has not been measured yet: this laptop has neither a MUX switch nor an external display on the RTX. Run this bench on such a machine.
