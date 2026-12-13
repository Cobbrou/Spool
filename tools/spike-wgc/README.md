# Spikes 1 to 4 — WGC capture → D3D11 texture → hardware encoder → replay buffer, with WASAPI audio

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
- **Hybrid GPUs (laptops)**: a device on the adapter that drives the monitor has the lowest latency; on another adapter WGC copies each frame across GPUs: latency +2.6 ms in game on the RTX, +7 ms on the desktop, with no measurable FPS loss. Decision: capture and encode on the GPU that renders the game (the dedicated one), as on a desktop where the monitor is plugged into it; the integrated GPU (QSV) is only a fallback ([performance.md §4](../../docs/performance.md#4-known-pitfalls)).
- **Frame rate**: WGC delivers frames when the content changes, capped by the composition rate (~56 fps here while the game ran at 183 FPS), with an irregular interval (p50 20.8 ms, p99 27.8 ms). The constant-frame-rate encoder input (architecture §2.1) must duplicate or drop frames itself.

## Limits

- The Sims 4 is light on the GPU (~1.7 ms GPU busy per frame): a GPU-bound game, where capture and copy compete with the game for the GPU, still has to be measured, together with spike 2 (encoding).
- One machine only (laptop, hybrid GPUs); desktop GPUs from the three vendors come with the phase 1 hardware matrix.

---

# Spike 2 — D3D11 texture → FFmpeg hardware encoder → MP4

Question: can the captured texture reach NVENC / QSV / AMF through FFmpeg without ever leaving the GPU, at a constant frame rate, and at what cost? Code: [`src/imp/encode.rs`](./src/imp/encode.rs), behind the `encode` feature.

What it adds to spike 1:

1. an FFmpeg `D3D11VA` device context that **wraps the capture device** (no second device, no copy between devices) and an NV12 frame pool on it;
2. an `encode-video` thread ticking at a **constant frame rate**: each tick converts the latest captured texture (duplicated when no new frame arrived) BGRA → NV12 BT.709 limited range with `ID3D11VideoProcessor`, straight into a pool surface;
3. the surface goes to the encoder as is (`h264_nvenc`, `h264_amf`: D3D11 frames) or mapped without copy into a derived QSV frame pool (`h264_qsv`);
4. CBR, 1 s GOP, no B-frames; packets muxed into an MP4 with `+faststart`.

## Usage

```powershell
.\tools\fetch-ffmpeg.ps1                      # once: pinned FFmpeg + libclang into .ffmpeg\
cargo build -p spike-wgc --release --features encode
$env:PATH = "$PWD\.ffmpeg\bin;$env:PATH"
.\target\release\spike-wgc.exe --adapter 1 --encode h264_nvenc --output nvenc.mp4 [--fps 60] [--bitrate 20]
.\target\release\spike-wgc.exe --adapter 0 --encode h264_qsv --output qsv.mp4
```

The encoder must run on the adapter of the D3D11 device: NVENC needs the NVIDIA adapter, QSV the Intel one.

## Results

Same machine as spike 1. 1080p60, 20 Mb/s CBR, 5 s of the desktop (monitor capture).

| Date | Adapter | Encoder | Ticks/s | Skipped ticks | Tick CPU p50 / p99 (µs) | Tick CPU total | Output |
|---|---|---|---|---|---|---|---|
| 2026-12-13 | 1 — RTX 4060 | `h264_nvenc` | 60.2 | 0 | 962 / 1755 | 0.34 % | H.264 Main, 60 fps CFR, 18.9 Mb/s, 1 keyframe/s, BT.709 tv range |
| 2026-12-13 | 0 — Iris Xe | `h264_qsv` | 60.2 | 0 | 929 / 1703 | 0.35 % | H.264 High, 60 fps CFR, 19.2 Mb/s, 1 keyframe/s, BT.709 tv range |

The tick CPU covers conversion, submission, packet retrieval and the MP4 write (file I/O on the same thread, unlike the target pipeline). Both files were checked with `ffprobe` and by extracting a frame: correct colours, no green or washed-out picture.

## Findings so far

- **Zero-copy works** with FFmpeg 8.1 on both vendors present: the frame goes capture → our texture → NV12 surface → encoder without any CPU copy. NVENC takes D3D11 frames directly; QSV through `av_hwframe_map` onto a derived QSV pool (no copy either).
- The D3D11 device needs `D3D11_CREATE_DEVICE_VIDEO_SUPPORT` (NV12 surfaces, video processor).
- **NV12 texture arrays bound as render targets fail** (`E_INVALIDARG`, NVIDIA and Intel): FFmpeg's pool must be dynamic (`initial_pool_size = 0`), one texture per surface, reused after warm-up.
- The CFR tick loop held 60.2 ticks/s with no skipped tick.
- `hwcontext_d3d11va.h` is not in rusty_ffmpeg's bindings: the two structs are declared by hand.
- Tooling: rsmpeg 0.18 pins bindgen 0.71, which generates opaque `AVFormatContext` with libclang ≥ 22; `fetch-ffmpeg.ps1` therefore pins libclang 18. To revisit when rsmpeg moves to a newer bindgen.
- rsmpeg allocates an `AVPacket` per `receive_packet`: the real pipeline must reuse packets (no per-frame allocation, performance.md §2.2).


## In-game results (PresentMon 2.6.1)

The Sims 4, windowed, 1920×1032, a busier and CPU-bound scene than spike 1 (~7 ms of CPU and ~4 ms of GPU per frame), display at 144 Hz driven by the Iris Xe, laptop on mains power. Window capture, 1080p60 20 Mb/s CBR. Rounds of 20 s alternated; the first round of each series is left out (the game was still partly in *Composed: Flip* mode, 67–80 % of its frames). The game stayed in *Hardware Composed: Independent Flip* in every other run, with and without capture.

| Configuration | Rounds | Average FPS | 1 % low FPS | Game GPU busy / frame | Game CPU busy / frame |
|---|---|---|---|---|---|
| Without capture | 3 | 142.4 | 122.2 | 4.07 ms | 6.94 ms |
| Capture only, device on the Iris Xe | 3 | 136.4 (−4.2 %) | 112.3 (−8 %) | 4.09 ms | 7.24 ms |
| Capture only, device on the RTX 4060 | 3 | 135.1 (−5.1 %) | 112.7 (−8 %) | 4.46 ms | 7.32 ms |
| Without capture (other series) | 3 | 137.5 | 105.4 (*) | 4.06 ms | 7.18 ms |
| Capture only, RTX 4060 (same series) | 3 | 130.5 (−5.1 %) | 109.4 | 4.49 ms | 7.58 ms |
| Capture + `h264_nvenc`, RTX 4060 (same series) | 3 | 128.8 (−6.3 %) | 103.5 | 4.50 ms | 7.68 ms |

(*) one round of that baseline had 1 % lows of 83.2 (115.9 and 117.2 in the others): 1 % lows are noisier than averages.

Encoder side, in game: 60.0 ticks/s, no skipped tick, tick CPU p50 ~0.75 ms / p99 ~1.6–2.3 ms, 19.7 Mb/s, 1 keyframe/s.

## In-game findings

- **The full pipeline costs ~6 % of average FPS in this scene**: above the phase 0 exit criterion (< 5 %) and well above the phase 1 budget (< 2 %).
- **Most of it is WGC itself (~4–5 %)**, whatever GPU our device is on: while its window is captured, the game spends ~0.3 ms more CPU per frame. The cross-GPU copy adds ~1 % (+0.4 ms of GPU per game frame on the RTX), encoding ~1 %.
- **WGC delivers only ~46 frames/s** (≈ 20.8 ms between frames) of a game running at 135 FPS on a 144 Hz display: a "60 fps" clip then holds duplicated frames.
- Spike 1's first run (lighter scene, 183 FPS, GPU busy 1.7 ms) showed no measurable cost: the cost shows up when the game is CPU-bound.

## Capture rate, monitor capture and the GPU choice

Same scene, NVENC on the RTX 4060 unless stated, 3 rounds of 20 s (baseline: last 2 rounds, the first one was partly in *Composed: Flip*).

| Configuration | Captured frames/s | Average FPS | 1 % low FPS | Game GPU busy | Game CPU busy |
|---|---|---|---|---|---|
| Without capture | — | 142.1 | 122.0 | 4.07 ms | 6.95 ms |
| NVENC, default `MinUpdateInterval` (16 ms) | 46.6 | 134.0 (−5.7 %) | 112.1 | 4.47 ms | 7.38 ms |
| NVENC, `MinUpdateInterval` 13 ms (other series, baseline 142.2 FPS) | 64.9 | 131.7 (−7.4 %) | 108.3 | 4.65 ms | 7.51 ms |
| NVENC, `MinUpdateInterval` 8 ms | 89.5 | 129.0 (−9.2 %) | 106.8 | 4.89 ms | 7.66 ms |
| QSV on the Iris Xe, `MinUpdateInterval` 8 ms | 97.6 | 121.3 (−14.6 %) | 94.2 | 4.12 ms | 8.12 ms |

Without PresentMon, capture only on the RTX, 6 s each: default interval → 45 frames/s (one every 20.8 ms); 1 ms → 116 frames/s; a 4-buffer pool changes nothing; **monitor capture → 15 frames/s**, with or without a shorter interval.

- **The ~46 frames/s ceiling is WGC's default `MinUpdateInterval` (16 ms)**, which snaps to the 144 Hz refresh grid: the next frame comes 3 refreshes later (20.8 ms). Lowering it lifts the ceiling.
- **Every captured frame costs the game** (~5.7 % at 47 frames/s, 7.4 % at 65, 9.2 % at 90): the interval must follow the encoding rate and the refresh rate (e.g. 13 ms on a 144 Hz display: 65 frames/s measured, enough for 60 fps), never "as fast as possible".
- **Monitor capture misses games in independent flip** (they bypass DWM): window capture is required.
- **QSV on the integrated GPU is the costliest option** (−14.6 %, game CPU +1.2 ms per frame): on a laptop the iGPU shares the CPU's power budget and memory bandwidth. Hence [ADR-0012](../../docs/adr/0012-capture-and-encode-on-the-game-gpu.md): capture and encode on the GPU that renders the game.

## Phase 0 exit criterion: power budget, EcoQoS and the capture rate

Hypothesis tested: on a laptop the CPU, the integrated GPU and the encoders share one power budget, so our work lowers the clocks the game runs at. [`measure.ps1`](./measure.ps1) now also samples the effective CPU clock (all cores) and reports the game's CPU and GPU busy time per frame; `--eco` puts the spike process under EcoQoS (efficiency cores, low clocks).

Same game, another busy scene (~150 FPS without capture), window capture 1920×1032, NVENC 1080p60 20 Mb/s on the RTX 4060 unless stated, 2026-12-13. Two series of 3 rounds of 20 s, each against its own baseline; all runs in *Hardware Composed: Independent Flip*, the encoder at 60.0 ticks/s with no skipped tick.

| Configuration | Captured frames/s | Average FPS | 1 % low FPS | Game CPU busy | Game GPU busy | CPU clock |
|---|---|---|---|---|---|---|
| Series A — without capture | — | 152.7 | 116.3 | 6.46 ms | 4.43 ms | 3288 MHz |
| NVENC, `MinUpdateInterval` 13 ms | 68.8 | 139.5 (−8.7 %) | 113.8 | 7.08 ms | 5.00 ms | 3210 MHz |
| NVENC, 13 ms, `--eco` | 68.4 | 138.8 (−9.1 %) | 109.9 | 7.12 ms | 5.00 ms | 3143 MHz |
| Series B — without capture | — | 150.6 | 109.4 (*) | 6.55 ms | 4.45 ms | 3172 MHz |
| Capture only on the RTX 4060, 13 ms | 69.1 | 140.7 (−6.6 %) | 110.2 | 7.02 ms | 4.94 ms | 3204 MHz |
| Capture only on the Iris Xe, 13 ms | 71.6 | 143.9 (−4.5 %) | 114.1 | 6.86 ms | 4.58 ms | 3242 MHz |
| **NVENC, default interval** | 52.3 | **144.7 (−3.9 %)** | 115.6 | 6.82 ms | 4.80 ms | 3166 MHz |

(*) one baseline round had 1 % lows of 81.3 (120.8 and 126.0 in the others).

- **The phase 0 exit criterion is met**: the full prototype (window capture, zero-copy NVENC, 60 fps CFR output) costs 3.9 % of average FPS with WGC's default update interval. But WGC then delivers ~52 frames/s, so about one frame in eight of the 60 fps clip is a duplicate.
- **Power budget rejected**: the CPU clock drops by ~2 % while the game loses ~9 %; **EcoQoS changes nothing** (−9.1 % vs −8.7 %).
- **The cost follows the captured frames/s**, as in spike 2: ~0.5–0.6 ms more game CPU time per game frame at ~70 captured frames/s. On a 144 Hz display the interval snaps to the refresh grid: 13 ms gives ~70 frames/s (2 refreshes), more than the 60 fps we encode, and the default gives ~52.
- Across these runs, the cross-GPU copy costs ~2 % (capture only: −6.6 % on the RTX, −4.5 % on the Iris Xe) and NVENC ~2 % (−8.7 % vs −6.6 %), close to the round-to-round noise (baselines 147.8–154.8 FPS).

## To investigate next

1. The same measurements in "discrete GPU" (MUX) mode, where the RTX drives the display like on a desktop: is the per-frame WGC cost a hybrid-laptop artefact?
2. Phase 1 budget (< 2 %) with true 60 fps clips: the per-captured-frame cost of WGC must come down, or the capture rate must match the encoding rate exactly (e.g. a 120 Hz display gives 60 frames/s at 2 refreshes).
3. DXGI Desktop Duplication (CAP-03) on the same scene.
4. A GPU-bound game.

---

# Spike 3 — Packet ring buffer → clip remuxed without re-encoding

Question: can the encoded packets stay in a RAM ring buffer and be saved as a clip of the last N seconds, cut on a keyframe, without re-encoding and without disturbing the encoder?

- The buffer is real code: [`crates/spool-buffer`](../../crates/spool-buffer/src/lib.rs) (BUF-01), unit-tested. Packets in decoding order, shared data (`Arc<[u8]>`), keyframe index; bounded by duration and bytes, the oldest GOP evicted whole; a clip starts on the latest keyframe at or before "now − N" and copies references only.
- The spike wiring ([`src/imp/clip.rs`](./src/imp/clip.rs), `--buffer`): the `encode-video` thread pushes each packet into the buffer instead of a file; a `mux-writer` thread periodically takes a clip under the buffer lock, then remuxes it into an MP4 (`+faststart`) under a temporary name, `fsync`s and renames it.

## Usage

```powershell
.\target\release\spike-wgc.exe --adapter 1 --encode h264_nvenc --seconds 50 --buffer 30 --clip 30 --save-every 15 --output clip.mp4
```

Writes `clip-1.mp4`, `clip-2.mp4`… every `--save-every` seconds.

## Results

Same machine, monitor capture of the desktop, 1080p60, 20 Mb/s CBR, 1 s GOP, clips on the internal NVMe SSD.

| Date | Encoder | Buffer | Clip | Held in RAM | Push p50 / p99 / max (µs) | Clip lock (µs) | Remux + fsync + rename |
|---|---|---|---|---|---|---|---|
| 2026-12-13 | `h264_nvenc` | 30 s | 30 s every 15 s | 30.6 s, 76.4 MB | 0.6 / 3.3 / 52 | 55–209 | 108 ms (14.5 s, 36 MB), 180 ms (29.5 s, 74 MB), 219 ms (30.5 s, 76 MB) |
| 2026-12-13 | `h264_qsv` | 10 s | 10 s every 10 s | 10.0 s, 25.2 MB | 0.6 / 14 / 174 | 54–108 | 84 ms (9.9 s, 24 MB), 88 ms (10.9 s, 27 MB) |

Encoder side: 60.0 ticks/s, no skipped tick during the saves. Every clip was checked with `ffprobe` and fully decoded by `ffmpeg -f null`: no error, first frame a keyframe at 0, 60 fps CFR, H.264 BT.709 tv range.

## Findings

- **No re-encoding needed**: packets taken from the buffer and remuxed give clips that decode cleanly. The SPS/PPS come from the stream parameters, so the encoder must run with `AV_CODEC_FLAG_GLOBAL_HEADER`.
- **The encoder is never blocked**: taking a 30 s clip (1 800 packets) holds the lock ~0.05–0.2 ms; the remux runs on its own thread; pushing a packet costs < 1 µs at p50.
- **Saving 30 s of 1080p60 takes ~0.2 s** to disk, `fsync` included: fast enough for an instant-replay hotkey (BUF-02).
- **Memory matches the estimate** of [architecture §2.3](../../docs/architecture.md#23-replay-buffer): 76 MB for 30 s at 20 Mb/s.
- **Clips run up to one GOP long**: cutting on the keyframe before "now − N" gives 30.5 s for 30 s. Fine with a 1 s GOP; an MP4 edit list could hide the extra start without re-encoding.
- `av_write_frame` takes the buffer's data as is (non-refcounted packet, no copy); the packets are already in order, so no interleaving is needed for a single track.
- Still one allocation and copy per packet when it enters the buffer (rsmpeg allocates an `AVPacket` per packet as well): to remove in the pipeline with refcounted FFmpeg buffers or a slab (performance.md §2.2).

## Limits

- Video only: audio tracks and their interleaving come with spike 4.
- Desktop content: the buffer and the remux do not depend on the content at a constant bitrate, but the save time was not measured while a game loads the SSD.

---

# Spike 4 — WASAPI system audio and microphone, in sync with the video

Question: can system audio (loopback) and the microphone be captured, encoded and saved in the same clip as the video, on the same clock, without drift?

Code: [`src/imp/audio.rs`](./src/imp/audio.rs), clip muxing in [`src/imp/clip.rs`](./src/imp/clip.rs), flags `--system-audio` and `--mic` (with `--buffer`).

- One `capture-audio-*` thread per source, registered with MMCSS "Pro Audio": WASAPI shared mode, event-driven, `AUTOCONVERTPCM` to 48 kHz float stereo (WASAPI converts the device format: no resampler of our own).
- **One timeline for every track**: the origin is a QPC time taken before the threads start. The video encoder ticks on that grid (pts × period = QPC time of the tick); each WASAPI packet carries the QPC time of its first sample, which places its samples on the audio timeline. Gaps over 10 ms are filled with silence (an idle loopback delivers nothing), overlaps over 10 ms are dropped.
- AAC (FFmpeg `aac`, 160 kb/s) on the capture thread, one replay buffer per track ([`ReplayBuffer::since`](../../crates/spool-buffer/src/lib.rs) cuts the audio at the video's first keyframe).
- Clips: one MP4 with the video and one AAC stream per source, packets fed to the muxer in time order.

## Usage

```powershell
# A window that flashes white and beeps once per second, for 60 s:
Start-Process powershell '-File tools\spike-wgc\av-sync.ps1 -Seconds 60'
.\target\release\spike-wgc.exe --adapter 1 --window spool-av-sync --encode h264_nvenc --seconds 35 --buffer 30 --clip 20 --save-every 15 --system-audio --mic --output av.mp4
.\tools\spike-wgc\av-sync-measure.ps1 av-2.mp4   # beep time - flash time, per audio stream
```

## Results

Same machine; system audio on the Realtek speakers, microphone on the Intel Smart Sound array. Video: window capture of the [`av-sync.ps1`](./av-sync.ps1) pattern, NVENC at 60 fps, 20 Mb/s (the window is 642×392).

| Date | Run | WASAPI packets/s | Offset vs QPC, first → last 10 % of the run | Timeline corrections | Wake-up CPU p50 / p99 | CPU total per track |
|---|---|---|---|---|---|---|
| 2026-12-13 | 35 s, system | 100.0 | 0 → 18 µs | 1 insertion (start), 0 dropped | 17 / 3537 µs | 0.09 % |
| 2026-12-13 | 35 s, microphone | 100.0 | 23 → 51 µs | 1 insertion (start), 0 dropped | 16 / 629 µs | 0.09 % |
| 2026-12-13 | 300 s, system | 100.0 | 12 → 196 µs | 1 insertion (start), 0 dropped | 17 / 3446 µs | 0.09 % |
| 2026-12-13 | 300 s, microphone | 100.0 | 30 → 208 µs | 1 insertion (start), 0 dropped | 15 / 635 µs | 0.08 % |

"Offset vs QPC" is the position of each packet on our sample-counted timeline minus its QPC timestamp: its change over the run is the drift between the device clock and QPC.

Clips (2 of 35 s, 3 of 300 s; 30 s each in the long run): all decoded by `ffmpeg -f null` without error, audio streams starting within 15 ms of the video. A/V offset measured by `av-sync-measure.ps1` on the system audio stream (beep start − flash start, 30 pairs per clip):

| Clip | Mean | Min | Max |
|---|---|---|---|
| 35 s run, clip 1 | 94.7 ms | 79.3 | 112.7 |
| 35 s run, clip 2 | 84.6 ms | 62.3 | 102.3 |
| 300 s run, clip at 95 s | 90.7 ms | 66.3 | 126.3 |
| 300 s run, clip at 190 s | 66.6 ms | 48.3 | 88.3 |
| 300 s run, clip at 285 s | 103.0 ms | 76.3 | 119.7 |

## Findings

- **No measurable drift**: WASAPI's sample clock stays within ~0.2 ms of QPC over 5 min (~0.6 ppm, i.e. ~9 ms over 4 h, under the 20 ms budget of [performance.md](../../docs/performance.md)). The 10 ms gap/overlap correction never triggered after the start, so no resampling-based drift correction is needed at this scale; the endurance test (24 h) will tell.
- **The idle loopback must be filled**: a render device with no stream delivers no packet; the timeline-based silence keeps the audio track continuous and aligned.
- **The pattern's A/V offset (67–103 ms) is the test pattern's own latency**, not the pipeline's: it changes from clip to clip, not along the run (the audio clock does not drift), and `SoundPlayer` (winmm) starts each beep with a variable delay. The jitter within a clip (±20–30 ms) adds the video quantization (one 16.7 ms tick plus up to one capture interval). A calibrated source (a game or a video with known sync) is needed for the absolute figure.
- **Cost**: ~0.09 % of the CPU per track; a wake-up costs ~16 µs, up to 3.5 ms when it encodes a burst of AAC frames.
- `AV_CODEC_FLAG_GLOBAL_HEADER` is needed for AAC as for H.264 (MP4 `esds`). Every AAC packet is a cut point; the first packet of a cut clip decodes without its predecessor's overlap (one 21 ms frame, inaudible here).
- Showing the endpoint's name, volume and mute state helps diagnose a silent track (the product should warn about a muted microphone).

## Limits

- **The microphone delivered digital silence** (−91 dB) on this laptop, through our code and through `ffmpeg -f dshow` alike, while Windows reports it unmuted at 76 %: a hardware or driver mute. Its timing was measured, its content and the acoustic path were not.
- Both sources at 48 kHz stereo: a mono microphone track, per-application capture (AUD-04) and device changes (headset plugged in during a session) are left for phase 1.
- Still one allocation and copy per AAC packet into the buffer, as for video.
