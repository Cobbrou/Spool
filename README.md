# Spool

**Capture your best gaming moments. Keep your files.**

Spool is a game capture and clipping tool written in **Rust**, designed as a lightweight, free (GPL-3.0) and privacy-respecting alternative to Medal, ShadowPlay, AMD ReLive, Xbox Game Bar and Outplayed.

> 🚧 **Status: phase 4 — advanced capture & quality, towards `v1.0`.** Phases 0, 2 and 3 are done: a daemon, `spoold`, keeps a replay buffer and saves clips on a hotkey, the `spool-app` window manages the library, and clips sync to your own storage (Google Drive, S3/R2, WebDAV, OneDrive, Dropbox, SFTP). Phase 1's reference-setup benchmarks and endurance run continue in parallel. See the [roadmap](./docs/roadmap.md).

---

## Why Spool?

- ⚡ **Near-zero FPS impact**: *zero-copy* GPU pipeline (capture → hardware encoding without going through the CPU), minimal Rust daemon.
- 🎞️ **Replay buffer**: press a key and the last 30 seconds (or 2 min, or 10…) are saved, without re-encoding, in under a second.
- 💾 **Your clips, your storage**: local disk, Google Drive, OneDrive, Dropbox, S3 / Cloudflare R2 / Backblaze B2, Nextcloud / WebDAV, SFTP. No Spool servers.
- 🔓 **No account, no ads, no watermark, no telemetry.**
- 🎮 **Every GPU**: NVIDIA (NVENC), AMD (AMF), Intel (QSV), with a software fallback.
- 🛡️ **Anti-cheat safe**: no injection, no memory reading — official APIs only.
- 📦 **Open formats**: standard MP4 files plus a small JSON file per clip; your clips stay playable even without Spool.
- 🪟 **Windows first**, then Linux / Steam Deck, then macOS.

## Planned features

| Area | Highlights | Phase |
|---|---|---|
| Capture | Replay buffer, manual recording, window/monitor, up to 4K / 120+ fps, HDR | 1 → 4 |
| Encoding | H.264, HEVC, AV1 — NVENC / AMF / QSV / software | 1 → 4 |
| Audio | System + mic, separate tracks, per-app audio (game without Discord), push-to-talk | 1 → 4 |
| Library | Sort by game, search, tags, favorites, thumbnails, automatic retention | 2 |
| Storage & sharing | Cloud backend of your choice, robust sync, share links, Discord webhook and Rich Presence, "under 10 MB for Discord" export | 3 |
| Timeline | Long background recording with markers (Steam-style) | 4 |
| Editor | Trim, multi-clip montage, 9:16 crop, text, export to TikTok / Shorts / YouTube | 6 |
| Auto-clip | Official integrations (CS2, Dota 2, LoL…), local AI highlight detection | 7 |
| Ecosystem | WASM plugins, macOS, self-hostable share server | 8 |

The full list (110+ features) is in [docs/features.md](./docs/features.md), and the comparison with other applications in [docs/competitive-analysis.md](./docs/competitive-analysis.md).

## Architecture at a glance

```mermaid
flowchart LR
    subgraph spoold["spoold — always-on daemon (< 80 MB)"]
        CAP[GPU capture<br/>WGC / PipeWire] --> CONV[GPU conversion<br/>NV12 / P010]
        CONV --> ENC[Hardware encoder<br/>NVENC / AMF / QSV]
        AUD[Audio<br/>WASAPI / PipeWire] --> AENC[Audio encoder]
        ENC --> RB[(Replay buffer<br/>packets in RAM)]
        AENC --> RB
        RB -->|hotkey| MUX[MP4 mux<br/>no re-encoding]
        MUX --> LIB[(Library)]
        LIB --> SYNC[Sync<br/>Drive / S3 / WebDAV…]
    end
    APP[spool-app<br/>Tauri + Svelte UI] <-->|local IPC| spoold
    CLI[spool<br/>CLI] <-->|local IPC| spoold
```

**Stack**: Rust 2024 · `windows` crate (WGC, D3D11, WASAPI) · FFmpeg via `rsmpeg` · tokio · SQLite (`rusqlite`) · Apache OpenDAL · Tauri 2 + Svelte 5. Details in [docs/architecture.md](./docs/architecture.md) and [ADR-0009](./docs/adr/0009-technology-stack.md).

## Roadmap

| Phase | Content | Version |
|---|---|---|
| 0 | Foundations: docs, ADRs, technical spikes (done) | — |
| 1 | MVP "Instant Replay" on Windows | `v0.1` |
| 2 | Library & interface (done) | `v0.2` |
| 3 | External storage & sharing (done) | `v0.3` |
| 4 | Advanced capture & quality | **`v1.0`** |
| 5 | Linux & Steam Deck | `v1.1` |
| 6 | Editor & creation | `v1.2` |
| 7 | Auto-clip & intelligence | `v1.3` |
| 8 | Ecosystem (plugins, macOS, self-hosted sharing) | `v2.0` |

Each phase ends with a [GitHub Release](https://github.com/Cobbrou/Spool/releases); big features can ship earlier as beta pre-releases. Spool can check GitHub Releases for new versions (opt-in) and install them, signature verified.

Details, deliverables and exit criteria: [docs/roadmap.md](./docs/roadmap.md).

## Documentation

Everything is in [`docs/`](./docs/README.md): vision, brainstorm, competitive analysis, features, architecture, storage, performance, quality, architecture decision records (ADRs), open questions and glossary.

## Development

Commands:

```bash
cargo build --workspace
cargo nextest run --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
cargo deny check
```

Prerequisites: Rust stable (edition 2024), Windows 10 2004+ or Windows 11, the FFmpeg shared libraries (`tools/fetch-ffmpeg.ps1` fetches them into `.ffmpeg/`); later Node.js + pnpm for the UI.

Run the daemon with `cargo run -p spoold`: it writes a documented `%APPDATA%\Spool\config.toml` on first run, logs to `%LOCALAPPDATA%\Spool\logs\`, and saves the last 30 s to `Videos\Spool\` on **Alt+F10** or from its tray icon, with a sound and a notification. Release builds of `spoold` start at login (`startup.at_login`). With the daemon running, `cargo run -p spool-cli -- clip` saves a clip, `-- status` shows its state, `-- logs` opens the logs folder (set `level = "debug"` under `[logs]` in the configuration to reproduce a problem before attaching the log to a bug report) and `-- update check` asks GitHub for a newer version (also in the tray menu, which can turn on a daily check: off by default).

## Contributing

The project is in its design phase: feedback on the documentation, the roadmap and the [open questions](./docs/open-questions.md) is the most useful contribution today. Workflow, commit rules and the release process are described in [CONTRIBUTING.md](./CONTRIBUTING.md).

## License

Spool is free software, licensed under the [GNU General Public License v3.0 or later](./LICENSE).
