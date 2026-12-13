<script lang="ts">
  // Spike 5: plays a local clip through the webview's <video> and measures
  // startup, playback smoothness and seek latency. With no clip on the
  // command line, it only shows the window (idle memory baseline).
  import { convertFileSrc, invoke } from '@tauri-apps/api/core';
  import { onMount, tick } from 'svelte';

  type Config = { clip: string | null; seconds: number };

  let src = $state<string | null>(null);
  let status = $state('No clip: pass a path on the command line.');
  let video = $state<HTMLVideoElement>();

  const SEEKS = 20;
  const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
  const percentile = (xs: number[], p: number) => {
    const s = [...xs].sort((a, b) => a - b);
    return s.length ? s[Math.min(s.length - 1, Math.floor((p / 100) * s.length))] : NaN;
  };
  const round = (x: number) => Math.round(x * 10) / 10;

  // Resolves at the next presented frame, or after `timeout` ms with NaN.
  const nextFrame = (v: HTMLVideoElement, t0: number, timeout = 2000) =>
    new Promise<number>((resolve) => {
      const timer = setTimeout(() => resolve(NaN), timeout);
      v.requestVideoFrameCallback((now) => {
        clearTimeout(timer);
        resolve(now - t0);
      });
    });

  async function measure(clip: string, seconds: number): Promise<object> {
    const t0 = performance.now();
    src = convertFileSrc(clip);
    status = clip;
    await tick();
    const v = video;
    if (!v) throw new Error('no video element');
    const failed = new Promise<never>((_, reject) =>
      v.addEventListener('error', () => reject(new Error(`media error ${v.error?.code}: ${v.error?.message}`)), {
        once: true,
      }),
    );
    await Promise.race([v.play(), failed]);
    const firstFrameMs = await Promise.race([nextFrame(v, t0, 10000), failed]);

    // Playback: frames presented (the callback can coalesce several) and the
    // gaps between screen updates, which snap to the display's refresh grid.
    const gaps: number[] = [];
    let first: { now: number; frames: number } | null = null;
    let last = { now: NaN, frames: 0 };
    let playing = true;
    const onFrame = (now: number, meta: VideoFrameCallbackMetadata) => {
      if (!playing) return;
      if (first) gaps.push(now - last.now);
      else first = { now, frames: meta.presentedFrames };
      last = { now, frames: meta.presentedFrames };
      v.requestVideoFrameCallback(onFrame);
    };
    v.requestVideoFrameCallback(onFrame);
    const q0 = v.getVideoPlaybackQuality();
    const p0 = performance.now();
    await Promise.race([sleep(seconds * 1000), failed]);
    playing = false;
    const elapsed = (performance.now() - p0) / 1000;
    const q1 = v.getVideoPlaybackQuality();
    v.pause();

    // Scrubbing: random seeks, time to `seeked` and to the frame on screen.
    const seeked: number[] = [];
    const shown: number[] = [];
    for (let i = 0; i < SEEKS; i++) {
      const target = Math.random() * v.duration;
      const s0 = performance.now();
      const done = new Promise((r) => v.addEventListener('seeked', r, { once: true }));
      const frame = nextFrame(v, s0);
      v.currentTime = target;
      await Promise.race([done, failed]);
      seeked.push(performance.now() - s0);
      shown.push(await frame);
    }

    return {
      clip,
      width: v.videoWidth,
      height: v.videoHeight,
      duration_s: round(v.duration),
      first_frame_ms: round(firstFrameMs),
      played_s: round(elapsed),
      presented_fps: first ? round(((last.frames - first.frames) * 1000) / (last.now - first.now)) : NaN,
      frame_gap_p50_ms: round(percentile(gaps, 50)),
      frame_gap_p99_ms: round(percentile(gaps, 99)),
      frame_gap_max_ms: round(Math.max(...gaps)),
      decoded_frames: q1.totalVideoFrames - q0.totalVideoFrames,
      dropped_frames: q1.droppedVideoFrames - q0.droppedVideoFrames,
      seeked_p50_ms: round(percentile(seeked, 50)),
      seeked_p99_ms: round(percentile(seeked, 99)),
      seek_shown_p50_ms: round(percentile(shown, 50)),
      seek_shown_p99_ms: round(percentile(shown, 99)),
    };
  }

  onMount(async () => {
    requestAnimationFrame(() => invoke('ready'));
    const cfg = await invoke<Config>('config');
    if (!cfg.clip) return;
    let report: object;
    try {
      report = await measure(cfg.clip, cfg.seconds);
    } catch (e) {
      report = { clip: cfg.clip, error: String(e) };
    }
    const probe = document.createElement('video');
    report = {
      ...report,
      can_play: {
        h264: probe.canPlayType('video/mp4; codecs="avc1.640033"'),
        hevc: probe.canPlayType('video/mp4; codecs="hvc1.1.6.L153.B0"'),
        av1: probe.canPlayType('video/mp4; codecs="av01.0.12M.08"'),
      },
    };
    await invoke('report', { report });
  });
</script>

<main>
  <p>{status}</p>
  {#if src}
    <!-- svelte-ignore a11y_media_has_caption -->
    <video bind:this={video} {src} muted loop controls></video>
  {/if}
</main>

<style>
  :global(body) {
    margin: 0;
    background: #111;
    color: #ddd;
    font-family: system-ui, sans-serif;
  }
  main {
    display: flex;
    flex-direction: column;
    height: 100vh;
  }
  p {
    margin: 0.5rem;
    font-size: 0.8rem;
  }
  video {
    flex: 1;
    min-height: 0;
    width: 100%;
    background: #000;
  }
</style>
