# Product vision

> **Spool** — *the reel that never stops turning.*
> Capture your best gaming moments, keep **your** files, wherever **you** choose.

## 1. The problem

Today's clipping tools (Medal, Outplayed, ShadowPlay, ReLive, Xbox Game Bar, Steam…) all force at least one of these trade-offs:

| Trade-off | Examples |
|---|---|
| **Your clips live on someone else's servers** | Proprietary cloud, mandatory account, quotas, terms of service that change. Plays.tv (shut down in 2019) and Gfycat (shut down in 2023) took millions of clips with them. |
| **Heavy and intrusive** | Electron/CEF clients using hundreds of MB of RAM, injected overlays, ads, watermarks, premium upsells. |
| **Locked to one GPU vendor** | ShadowPlay = NVIDIA only, ReLive = AMD only. |
| **Too basic** | Xbox Game Bar / Steam: few settings, no smart export, no external storage. |
| **Too complex** | OBS: excellent, but built for streaming, not for "one key, one clip, share". |
| **Windows only** | Almost the whole market, except Steam, OBS and GPU Screen Recorder. |

## 2. What Spool offers

A **game capture and clipping** application that is:

1. **Ultra-lightweight**: written in Rust, *zero-copy* GPU pipeline, near-imperceptible FPS impact, background daemon of a few dozen MB.
2. **Local-first**: everything works offline, without an account, with no telemetry.
3. **"Bring Your Own Storage"**: clips go to your disk, your Google Drive, your OneDrive, your S3/R2 bucket, your Nextcloud… Spool runs no storage servers.
4. **Hardware-agnostic**: NVIDIA, AMD, Intel, with a software fallback.
5. **Anti-cheat safe**: no injection into game processes, no memory reading.
6. **Complete**: replay buffer, recording, library, editor, optimized export (Discord, TikTok, YouTube), auto-clipping on game events.
7. **Free software and extensible**: GPL-3.0, game integrations and storage backends as plugins.

## 3. Target users

| Persona | Main need | What Spool gives them |
|---|---|---|
| **Competitive player** (CS2, Valorant, LoL, Apex…) | Clip an ace without losing FPS | Minimal overhead, instant hotkey, event-based auto-clip |
| **Casual player** | "Keep this moment" and send it to friends | "Discord-ready" export, one-click share link |
| **Content creator** | Feed TikTok / Shorts / YouTube | 9:16 crop, multi-clip montage, export presets, multi-track audio |
| **Privacy-conscious player** | Not depend on a third-party service | Local-first, BYO storage, no account |
| **Linux / Steam Deck player** | A real ShadowPlay alternative | Linux support (PipeWire, VAAPI, NVENC) in a dedicated phase |

## 4. Guiding principles

These principles settle disputes when a decision is unclear.

1. **Performance is a feature.** Any feature that breaks the performance budget (see [performance.md](./performance.md)) must be optional or redesigned.
2. **Never lose a clip.** A saved clip is written atomically, verifiably, and can be restored from remote storage.
3. **Users own their data.** Open formats (MP4/MKV, human-readable JSON metadata), no dependency on any Spool service to play back clips.
4. **Zero friction by default.** Install → play → press a key → clip. Advanced settings exist but are never required.
5. **Respect anti-cheats.** No injection, no DirectX hooks, no memory reading. Only official OS APIs and public game APIs.
6. **Modularity.** Every building block (capture, encoding, storage, integrations) sits behind a Rust trait and can be replaced.
7. **Technical honesty.** Measure before claiming: every performance promise is backed by a reproducible benchmark.

## 5. Non-goals (deliberate)

| Non-goal | Reason |
|---|---|
| Built-in social network (feed, likes, followers) | Expensive to run, not our added value. We share to existing networks. |
| Hosting users' clips | Contradicts "BYO storage". A *self-hostable* share server is planned (phase 8). |
| Live streaming (Twitch/YouTube Live) | OBS does it very well. Maybe later, not a priority. |
| Performance overlay (FPS counter, temperatures) | Off-topic, other tools do it. |
| Anti-cheat bypass, game memory reading | Ban risk for users, contradicts principle 5. |
| Monetization through ads or watermarks | Contradicts the value proposition. |

## 6. Success metrics

- **FPS impact** < 2 % in replay buffer mode (1080p60, mid-range GPU).
- **Save time** for a 60 s clip < 1 s (no re-encoding).
- **Daemon RAM** < 80 MB excluding the video buffer.
- **Zero lost clips** in endurance tests (24 h of buffering + random saves).
- **Time from install to first clip** < 2 minutes.
