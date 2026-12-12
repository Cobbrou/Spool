# Competitive analysis

Goal: list the features of existing applications so that Spool is a **credible alternative**, and identify what none of them does well.

> ⚠️ Knowledge as of late 2026. These products change quickly: cells marked `?` need verification, and the whole matrix must be reviewed before each major milestone.

## 1. Landscape

| Application | Vendor | Platforms | Model | Strengths | Weaknesses |
|---|---|---|---|---|---|
| **Medal** | Medal B.V. | Windows (+ mobile viewer) | Freemium (Premium) | Very simple social clipping, auto-clip, full editor, instant sharing | Mandatory account, proprietary cloud, heavy client, upsells |
| **NVIDIA App (formerly ShadowPlay / GeForce Experience)** | NVIDIA | Windows | Free | Very low overhead (NVENC), Instant Replay, Highlights, AV1/HDR | NVIDIA only, few management/sharing tools |
| **AMD Adrenalin (ReLive / Record & Stream)** | AMD | Windows | Free | Instant Replay, Instant GIF, AV1 on RDNA3+ | AMD only, dense UX |
| **Xbox Game Bar** | Microsoft | Windows | Free, built-in | Preinstalled, "record the last 30 seconds", game-audio capture | Limited settings, average quality, little management |
| **Steam Game Recording** | Valve | Windows, Linux, Steam Deck | Free | Background recording with timeline, event markers (game API), share to phone | Steam games only, little export/editing |
| **OBS Studio** | Community | Windows, macOS, Linux | Free software (GPL) | Total flexibility, replay buffer, multi-track, plugins | Built for streaming, heavy setup for simple clipping |
| **Outplayed** | Overwolf | Windows | Free (ads) | Per-game event auto-capture, timeline with markers | Ads, Overwolf dependency |
| **GPU Screen Recorder** | dec05eba | Linux | Free software (GPL) | Very low overhead, replay buffer, NVENC/VAAPI zero-copy | Linux only, little library management |
| **SteelSeries Moments** | SteelSeries | Windows | Free | Auto-clip, simple editor | SteelSeries GG ecosystem |
| **Allstar** | Allstar | Web + client | Freemium | Clips rendered *server-side* from demo files (CS2, LoL, Dota 2) | Supported games only, proprietary cloud |
| **Powder / Eklipse** | — | Web/Desktop | Freemium | AI highlight detection, TikTok export | Cloud processing, not a real-time capture tool |

### Lessons from the past
- **Plays.tv** (shut down late 2019): users had to rush to download their clips before deletion.
- **Gfycat** (shut down in 2023): years of shared clips turned into dead links.

➡️ **Spool's core argument**: a clip must outlive the tool that created it. Hence open formats, JSON sidecars, and user-chosen storage.

## 2. Feature matrix

Legend: ✅ yes · ⚠️ partial / limited · ❌ no · `?` to verify · `Pn` = planned phase in Spool (see [roadmap](./roadmap.md))

### 2.1 Capture & encoding

| Feature | Medal | NVIDIA App | AMD | Xbox GB | Steam | OBS | Outplayed | GSR (Linux) | **Spool** |
|---|---|---|---|---|---|---|---|---|---|
| Replay buffer ("clip the last X seconds") | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | **P1** |
| Manual recording (full session) | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | **P2** |
| Long background recording + timeline | ⚠️ | ❌ | ❌ | ❌ | ✅ | ❌ | ⚠️ | ❌ | **P4** |
| Hardware encoding NVIDIA / AMD / Intel | ✅ | NVIDIA only | AMD only | ✅ | ✅ | ✅ | ✅ | ✅ | **P1** |
| H.264 / HEVC | ✅ | ✅ | ✅ | ⚠️ | ✅ | ✅ | ✅ | ✅ | **P1** (H.264), **P4** (HEVC) |
| AV1 | ? | ✅ | ✅ | ❌ | ? | ✅ | ? | ✅ | **P4** |
| HDR capture | ? | ✅ | ✅ | ✅ | ? | ✅ | ? | ⚠️ | **P4** |
| Up to 4K / 120 fps and beyond | ⚠️ (Premium) | ✅ | ✅ | ⚠️ | ⚠️ | ✅ | ⚠️ | ✅ | **P4** |
| Window / monitor / target-game capture | ✅ | ✅ | ✅ | ⚠️ | ⚠️ | ✅ | ✅ | ✅ | **P1** |
| Screenshots | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | **P2** |
| GPU-vendor independent | ✅ | ❌ | ❌ | ✅ | ✅ | ✅ | ✅ | ✅ | **P1** |
| Webcam overlay | ? | ⚠️ | ✅ | ❌ | ❌ | ✅ | ❌ | ❌ | **P6** |

### 2.2 Audio

| Feature | Medal | NVIDIA App | AMD | Xbox GB | Steam | OBS | Outplayed | GSR | **Spool** |
|---|---|---|---|---|---|---|---|---|---|
| System audio + microphone | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | **P1** |
| Separate audio tracks (game / mic / voice) | ? | ✅ | ✅ | ❌ | ❌ | ✅ | ? | ✅ | **P4** |
| Per-application audio (game only, exclude Discord…) | ? | ❌ | ❌ | ✅ | ✅ | ✅ | ? | ✅ | **P4** |
| Microphone push-to-talk | ✅ | ✅ | ✅ | ❌ | ❌ | ✅ | ? | ❌ | **P4** |
| Microphone noise suppression | ? | ⚠️ | ⚠️ | ❌ | ❌ | ✅ | ? | ❌ | **P7** |

### 2.3 Automation & intelligence

| Feature | Medal | NVIDIA App | AMD | Xbox GB | Steam | OBS | Outplayed | GSR | **Spool** |
|---|---|---|---|---|---|---|---|---|---|
| Automatic game detection | ✅ | ✅ | ✅ | ✅ | ✅ | ⚠️ | ✅ | ❌ | **P2** |
| Per-game profiles / settings | ✅ | ⚠️ | ⚠️ | ❌ | ❌ | ⚠️ | ✅ | ❌ | **P2** |
| Auto-clip on game events (kill, win…) | ✅ | ✅ (supported games) | ❌ | ❌ | ⚠️ (markers) | ❌ | ✅ | ❌ | **P7** |
| Timeline markers | ⚠️ | ❌ | ❌ | ❌ | ✅ | ⚠️ | ✅ | ❌ | **P4** (manual), **P7** (auto) |
| AI highlight detection | ✅ | ❌ | ❌ | ❌ | ❌ | ❌ | ? | ❌ | **P7** |
| Auto-montage | ⚠️ | ❌ | ❌ | ❌ | ❌ | ❌ | ⚠️ | ❌ | **P7** |
| Plugins / extensions | ❌ | ❌ | ❌ | ⚠️ (widgets) | ❌ | ✅ | ⚠️ (Overwolf) | ❌ | **P8** |

### 2.4 Library & editing

| Feature | Medal | NVIDIA App | AMD | Xbox GB | Steam | OBS | Outplayed | GSR | **Spool** |
|---|---|---|---|---|---|---|---|---|---|
| Library / gallery | ✅ | ⚠️ | ✅ | ✅ | ✅ | ❌ | ✅ | ❌ | **P2** |
| Sort by game, date, tags, favorites | ✅ | ⚠️ | ⚠️ | ⚠️ | ⚠️ | ❌ | ✅ | ❌ | **P2** |
| Search | ✅ | ❌ | ❌ | ⚠️ | ❌ | ❌ | ⚠️ | ❌ | **P2** |
| Trim | ✅ | ⚠️ | ✅ | ✅ | ✅ | ❌ | ✅ | ❌ | **P2** (lossless), **P6** (frame-accurate) |
| Editor (text, effects, zoom, speed) | ✅ | ❌ | ⚠️ | ❌ | ❌ | ❌ | ⚠️ | ❌ | **P6** |
| Multi-clip montage | ✅ | ❌ | ❌ | ❌ | ❌ | ❌ | ✅ | ❌ | **P6** |
| Vertical 9:16 crop | ✅ | ❌ | ❌ | ❌ | ❌ | ❌ | ? | ❌ | **P6** |
| GIF export | ✅ | ❌ | ✅ | ❌ | ❌ | ❌ | ? | ❌ | **P6** |
| Automatic cleanup / retention | ✅ | ❌ | ❌ | ❌ | ✅ | ❌ | ✅ | ❌ | **P2** |

### 2.5 Storage & sharing

| Feature | Medal | NVIDIA App | AMD | Xbox GB | Steam | OBS | Outplayed | GSR | **Spool** |
|---|---|---|---|---|---|---|---|---|---|
| Local storage | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | **P1** |
| Proprietary cloud | ✅ | ❌ | ❌ | ✅ | ⚠️ | ❌ | ✅ | ❌ | ❌ (non-goal) |
| **User-chosen external storage** (Drive, S3, WebDAV…) | ❌ | ❌ | ❌ | ⚠️ (OneDrive) | ❌ | ❌ | ❌ | ❌ | **P3** |
| One-click share link | ✅ | ❌ | ⚠️ | ✅ | ✅ | ❌ | ✅ | ❌ | **P3** |
| Target-size export (Discord ≤ 10 MB…) | ? | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | **P3** |
| Direct share to YouTube / TikTok / X | ✅ | ⚠️ | ⚠️ | ⚠️ | ❌ | ❌ | ✅ | ❌ | **P6** |
| Discord webhook | ✅ | ❌ | ❌ | ❌ | ❌ | ❌ | ? | ❌ | **P3** |
| Copy clip to clipboard | ✅ | ❌ | ❌ | ❌ | ❌ | ❌ | ? | ❌ | **P2** |
| Built-in social network | ✅ | ❌ | ❌ | ✅ | ⚠️ | ❌ | ⚠️ | ❌ | ❌ (non-goal) |

### 2.6 Experience & platform

| Feature | Medal | NVIDIA App | AMD | Xbox GB | Steam | OBS | Outplayed | GSR | **Spool** |
|---|---|---|---|---|---|---|---|---|---|
| Configurable global hotkeys | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | **P1** |
| Gamepad hotkey | ? | ❌ | ❌ | ✅ | ✅ (Deck) | ❌ | ? | ❌ | **P4** |
| In-game "clip saved" notification | ✅ | ✅ | ✅ | ✅ | ✅ | ❌ | ✅ | ⚠️ | **P1** (sound/toast), **P4** (overlay) |
| No account required | ❌ | ✅ | ✅ | ⚠️ | ❌ | ✅ | ⚠️ | ✅ | **P1** |
| No ads, no watermark | ⚠️ | ✅ | ✅ | ✅ | ✅ | ✅ | ❌ | ✅ | **P1** |
| Free / open-source software | ❌ | ❌ | ❌ | ❌ | ❌ | ✅ | ❌ | ✅ | **P0** (GPL-3.0) |
| Windows | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ❌ | **P1** |
| Linux | ❌ | ❌ | ❌ | ❌ | ✅ | ✅ | ❌ | ✅ | **P5** |
| macOS | ❌ | ❌ | ❌ | ❌ | ? | ✅ | ❌ | ❌ | **P8** |
| Scriptable CLI / local API | ❌ | ❌ | ❌ | ❌ | ❌ | ⚠️ (WebSocket) | ❌ | ✅ | **P1** (CLI), **P4** (API) |

## 3. Summary: where Spool sits

```
                  Lightweight / efficient
                           ▲
     GPU Screen Recorder   │   NVIDIA App
                           │        ★ Spool (target)
       Xbox Game Bar       │
 Simple ◄──────────────────┼──────────────────► Complete
                           │
              Steam        │   OBS        Medal
                           │       Outplayed
                           ▼
                    Heavy / intrusive
```

**What we take from the best of each:**
- from **ShadowPlay / GSR**: minimal overhead and the zero-copy GPU pipeline;
- from **Medal**: the smooth "one key → clip → share" flow, the editor, export to social networks;
- from **Steam**: the timeline with markers and background recording;
- from **Outplayed**: event-based auto-capture and per-game profiles;
- from **OBS**: multi-track audio, per-application capture, openness (plugins, free software);
- from **Xbox Game Bar**: zero-effort setup and zero required configuration.

**What we add:** user-chosen storage, clip portability (sidecars), target-size export, cross-platform support, and no account / ads / telemetry whatsoever.
