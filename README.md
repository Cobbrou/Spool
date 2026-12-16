<div align="center">

<img src="./assets/logo/spool-ring-write-head-128px.png" alt="Spool logo" width="96" height="96" />

# Spool

**Capture your best gaming moments. Keep your files.**

A lightweight, open-source game capture and instant-replay suite written in **Rust** — built as a fast, private, zero-bloat alternative to Medal, ShadowPlay, AMD ReLive, Xbox Game Bar and Outplayed.

[![Release](https://img.shields.io/github/v/release/Cobbrou/Spool?style=flat-square&color=F97316)](https://github.com/Cobbrou/Spool/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/Cobbrou/Spool/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/Cobbrou/Spool/actions/workflows/ci.yml)
[![License: GPL-3.0](https://img.shields.io/badge/license-GPL--3.0--or--later-blue?style=flat-square)](./LICENSE)
[![Platform: Windows](https://img.shields.io/badge/platform-Windows%2010%2F11-0078D6?style=flat-square)](#installation)
[![Rust 2024](https://img.shields.io/badge/rust-2024%20edition-DEA584?style=flat-square)](./Cargo.toml)

[Download](#-installation) · [Features](#-features) · [Architecture](#-architecture) · [Roadmap](#-roadmap) · [Build from source](#-building-from-source) · [Docs](./docs/README.md)

</div>

---

## Why Spool?

- **Minimal footprint, zero Electron bloat**: `spoold` is a single native Rust daemon with no embedded browser, zero background telemetry and near-zero idle overhead. The desktop app (`spool-app`) runs in a separate process only when you open it.
- **Zero-copy GPU pipeline**: Windows.Graphics.Capture → single-pass D3D11 color conversion → hardware encoding (**NVENC**, **AMF**, **QSV**, with x264 fallback) without copying frames through CPU RAM.
- **Instant replay without re-encoding**: press a key and the last 30 seconds (or up to 2 hours with the rolling disk buffer) are remuxed directly into an MP4 in under a second.
- **Bring Your Own Storage**: keep everything local, or sync automatically to **Google Drive**, **OneDrive**, **Dropbox**, **S3 / Cloudflare R2 / Backblaze B2**, **Nextcloud / WebDAV**, or **SFTP**. No Spool servers, ever.
- **Zero account, zero ads, zero watermarks, zero telemetry**: nothing leaves your machine unless you explicitly configure a storage backend or click share.
- **Anti-cheat safe by design**: official OS capture and audio APIs only — never injects into games or reads process memory ([ADR-0006](./docs/adr/0006-no-injection.md)).
- **Open, future-proof files**: standard MP4 clips with plain JSON sidecars. Your library stays playable and organized even without Spool.

---

## 📦 Installation

Download the latest Windows installer (`Spool_<version>_x64-setup.exe`) from [**GitHub Releases**](https://github.com/Cobbrou/Spool/releases/latest).

**Requirements**: Windows 10 (2004+) or Windows 11, 64-bit, with a Direct3D 11 GPU (NVIDIA, AMD or Intel).

### Quick start

1. Launch **Spool** — `spoold` starts in the system tray and creates `%APPDATA%\Spool\config.toml`.
2. Open **Spool** from the tray icon to run the 3-step onboarding wizard (capture source, quality, hotkeys and storage).
3. Play and clip with the default hotkeys:
   - **`Alt+F10`** — Save instant replay clip (saved to `Videos\Spool\<Game>\<YYYY-MM>\`)
   - **`Alt+F11`** — Save PNG screenshot
   - **`Alt+F12`** — Start / stop manual crash-safe recording

Spool supports signed in-app updates (Ed25519 verified, opt-in daily check or manual check from the tray and UI).

---

## ✨ Features

> **Current status**: `v0.4.1` — **Phase 4 (Advanced capture & quality)** in progress towards `v1.0`. Phases 0, 2 and 3 are complete; Phase 1's reference-setup benchmarks and endurance runs continue in parallel.

### Available today

| Area | Capabilities |
|---|---|
| **Capture & Buffers** | Monitor or automatic game-window capture (WGC + DXGI fallback), up to 4K / 120+ fps, in-RAM chunked ring buffer (15 s–10 min), rolling disk buffer (up to 2 h), manual fragmented MP4 recording, before+after clips, timeline markers, auto-pause (idle / lock / minimized / only while gaming), PNG screenshots |
| **Video Encoding** | Hardware **H.264**, **HEVC (H.265)** and **AV1** via NVENC, AMF and QSV (plus x264 software fallback), **10-bit HDR** (BT.2020 PQ) and HDR→SDR tone-mapping, CBR / VBR / CQP rate control, per-game profiles |
| **Audio** | Multi-track WASAPI capture (system audio, microphone, separate voice-app track), per-application process loopback (game-only or exclude Discord/browser), per-track gain, mic mute hotkey, auto-generated mix track |
| **Desktop App (`spool-app`)** | Native Tauri 2 + Svelte 5 library with instant search, game/tag/favorite filters, GPU-decoded thumbnails, hardware-decoded player, **lossless keyframe trim**, target-size **Discord export** (e.g. under 10 MB), dark/light themes, English & French UI |
| **Storage & Sharing** | Local retention policies, automatic background sync to **Google Drive, OneDrive, Dropbox, S3/R2/B2, WebDAV, SFTP** (paused while gaming, bandwidth cap), OAuth PKCE + OS keychain secrets, share links, Discord webhooks & Rich Presence |
| **Automation & UX** | Borderless topmost status overlay (no injection, excluded from capture), XInput gamepad hotkeys, `spool` CLI (`clip`, `status`, `logs`, `update`, `probe`…), opt-in local HTTP JSON API on `127.0.0.1` for Stream Deck & scripts |

The complete 110+ feature catalog lives in [docs/features.md](./docs/features.md), and the detailed comparison with Medal, ShadowPlay, Steam, OBS and Outplayed is in [docs/competitive-analysis.md](./docs/competitive-analysis.md).

---

## 🏗️ Architecture

Spool splits the always-on capture engine from the user interface so background resource usage stays minimal ([ADR-0002](./docs/adr/0002-daemon-ui-split.md)):

```mermaid
flowchart LR
    subgraph spoold["spoold — always-on native Rust daemon"]
        CAP[GPU capture<br/>WGC / DXGI] --> CONV[D3D11 conversion<br/>NV12 / P010]
        CONV --> ENC[Hardware encoder<br/>NVENC / AMF / QSV]
        AUD[WASAPI audio<br/>System / Mic / App] --> AENC[AAC encoder]
        ENC --> RB[(Replay buffer<br/>RAM or rolling disk)]
        AENC --> RB
        RB -->|hotkey| MUX[Lossless MP4 mux]
        MUX --> LIB[(SQLite index<br/>+ JSON sidecars)]
        LIB --> SYNC[OpenDAL sync<br/>Drive / S3 / WebDAV…]
    end
    APP[spool-app<br/>Tauri 2 + Svelte 5 UI] <-->|Named pipe IPC| spoold
    CLI[spool<br/>CLI] <-->|Named pipe IPC| spoold
    API[Stream Deck / scripts] <-->|Local HTTP API| spoold
```

**Tech stack**: Rust 2024 · `windows` crate (WGC, D3D11, WASAPI, Media Foundation) · FFmpeg via `rsmpeg` (custom minimal GPL build) · `tokio` (I/O only) · SQLite (`rusqlite`) · Apache OpenDAL · Tauri 2 + Svelte 5 + TypeScript. See [docs/architecture.md](./docs/architecture.md) and [ADR-0009](./docs/adr/0009-technology-stack.md).

---

## 🗺️ Roadmap

| Status | Phase | Scope | Target |
| :---: | :---: |---|---|
| ✅ | **0** | Foundations: docs, ADRs, CI, technical spikes | — |
| 🚧 | **1** | MVP "Instant Replay" on Windows *(features landed; reference benchmarks & endurance in progress)* | `v0.1` |
| ✅ | **2** | Library, player, lossless trim & Tauri/Svelte UI | `v0.2` |
| ✅ | **3** | External storage (OpenDAL), cloud sync & Discord sharing | `v0.3` |
| 🚧 | **4** | Advanced capture & quality (HDR, HEVC/AV1, per-app audio, disk buffer, overlay) | **`v1.0`** |
| ⬜ | **5** | Linux & Steam Deck (PipeWire, VA-API, NVENC) | `v1.1` |
| ⬜ | **6** | Multi-clip editor, 9:16 vertical crop, social exports | `v1.2` |
| ⬜ | **7** | Official game integrations (GSI / Live Client) & local AI auto-clip | `v1.3` |
| ⬜ | **8** | Ecosystem: WASM plugins, macOS, self-hosted share server | `v2.0` |

Full deliverables and measurable exit criteria are tracked in [docs/roadmap.md](./docs/roadmap.md).

---

## 🛠️ Building from source

### Prerequisites

- **Rust** stable (edition 2024, MSRV 1.98) with `rustfmt` and `clippy`
- **Visual Studio Build Tools** (Desktop development with C++ / Windows SDK) on Windows
- **FFmpeg shared libraries & libclang**: fetched automatically into `.ffmpeg/` via `tools/fetch-ffmpeg.ps1`
- **Node.js + pnpm** (`corepack enable pnpm`) for the desktop UI (`apps/spool-app`)
- Optional dev tools: `cargo-nextest`, `cargo-deny`

### Rust workspace (`spoold`, `spool` CLI & core crates)

```powershell
# 1. Fetch the pinned FFmpeg build once
.\tools\fetch-ffmpeg.ps1

# 2. Build, test and lint
cargo build --workspace
cargo nextest run --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
cargo deny check

# 3. Run the daemon and CLI
cargo run -p spoold
cargo run -p spool-cli -- status
cargo run -p spool-cli -- clip
```

### Desktop UI (`apps/spool-app`)

```powershell
cd apps\spool-app
pnpm install
pnpm test
pnpm tauri dev
```

---

## 📚 Documentation

All design documents, benchmarks and architecture decision records live in [`docs/`](./docs/README.md):

- [Vision](./docs/vision.md) · [Features](./docs/features.md) · [Roadmap](./docs/roadmap.md) · [Competitive analysis](./docs/competitive-analysis.md)
- [Architecture](./docs/architecture.md) · [Storage](./docs/storage.md) · [Performance budgets](./docs/performance.md) · [Quality](./docs/quality.md)
- [Architecture Decision Records (ADRs)](./docs/adr/README.md) · [Open questions](./docs/open-questions.md) · [Glossary](./docs/glossary.md)

---

## 🤝 Contributing

Bug reports, hardware feedback (especially AMD AMF / Intel QSV / HDR setups), translations (`locales/en`, `locales/fr`) and pull requests are all welcome.

Please read [CONTRIBUTING.md](./CONTRIBUTING.md) for the development setup, commit message rules (Conventional Commits enforced via `tools/git-hooks/commit-msg`), and non-negotiable project principles.

---

## 📄 License

Spool is free software, licensed under the [GNU General Public License v3.0 or later](./LICENSE).
