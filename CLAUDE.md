# CLAUDE.md

Guide for Claude (and any AI assistant) working on this repository.

## The project in brief

**Spool** is a game capture and clipping application written in **Rust**, an alternative to Medal, ShadowPlay, AMD ReLive, Xbox Game Bar and Outplayed. Its pillars:

1. **Performance**: zero-copy GPU pipeline, minimal daemon, FPS impact < 2 %.
2. **Local-first + "Bring Your Own Storage"**: local disk, Google Drive, S3/R2, WebDAV, OneDrive, Dropbox, SFTP. No Spool servers.
3. **Respect for users**: no account, no ads, no telemetry, open formats, GPL-3.0-or-later.
4. **Anti-cheat safety**: no injection, no memory reading.
5. **Windows first**, then Linux, then macOS.

## Current state

**Phase 4 — Advanced capture & quality** (phase 0 closed on 2026-12-13; phase 2 `v0.2.0`–`v0.2.2` released; phase 3 closed on 2026-12-15; phase 1 reference-setup benchmarks and endurance run in parallel). The Cargo workspace holds `spool-core` (TOML configuration with quality presets, file locations, external storage backends and sync rules), `spool-buffer` (replay buffer), `spool-capture` (`VideoSource` backends: Windows.Graphics.Capture of the main monitor or of a game window found by executable name, at a rate matched to the display's refresh, DXGI Desktop Duplication fallback; a synthetic test pattern), `spool-gpu` (D3D11 device, BGRA → NV12 conversion, the adapters and the displays they drive, screenshots read back and written as PNG by WIC, clip thumbnails decoded on the GPU by Media Foundation and written as JPEG, every frame of a clip decoded on the GPU for exports), `spool-encode` (FFmpeg H.264 encoder: NVENC, AMF, QSV, x264 fallback, in CBR, VBR or CQP; AAC audio encoder), `spool-mux` (atomic MP4 clip writing, crash-safe fragmented MP4 manual recordings, lossless trims cut on keyframes), `spool-library` (sidecars in local appdata [ADR-0022](./docs/adr/0022-appdata-sidecars.md), SQLite index `library.db` rebuilt from them, sorted and filtered, screenshots as library items, `[retention.local]` rules [ADR-0016](./docs/adr/0016-clip-sidecars-and-index.md), thumbnails [ADR-0018](./docs/adr/0018-thumbnails.md), lossless trims [ADR-0020](./docs/adr/0020-lossless-trim.md)), `spool-storage` (phase 3: `StorageBackend` trait over Apache OpenDAL [ADR-0005](./docs/adr/0005-opendal-storage.md) for S3/R2, WebDAV, Google Drive, OneDrive, Dropbox and SFTP, OAuth 2 PKCE loopback flow, persistent SQLite sync queue, sync rules, bandwidth throttling and pause-while-gaming, share links, Discord webhook posts), `spool-export` (target-size exports with Discord presets, re-encoded on the GPU [ADR-0023](./docs/adr/0023-export-decoding.md)), `spool-audio` (WASAPI system audio and microphone on the shared timeline, synthetic sine source), `spool-pipeline` (capture → encode → replay buffer threads on one clock, clip saving, screenshots), `spool-platform` (global hotkeys, tray icon, Win32 message loop, "clip saved" and "screenshot saved" sound and toast, start at login, OS keychain secret store, update menu and toasts, Fluent strings from `locales/`, a one-line system description, opening a folder, a file copied to the clipboard), `spool-ipc` (length-prefixed JSON over a per-user named pipe, hello handshake, `SaveClip` / `SaveScreenshot` / `StartRecording` / `StopRecording` / `GetStatus` / `CheckUpdate` / `ReloadConfig`), `spool-update` (update check against the latest GitHub Release's `latest.json`), `spool-games` (games installed by Steam, Epic, GOG and Battle.net plus a short list of our own, user-added games, exclusion list, and foreground game detection [ADR-0021](./docs/adr/0021-game-detection.md)), the `apps/spoold` daemon, the `apps/spool-cli` `spool` binary, and the `apps/spool-app` Tauri 2 + Svelte 5 desktop app. Scope, deliverables and exit criteria: [docs/roadmap.md](./docs/roadmap.md#phase-4--advanced-capture--quality-v10).

Before any task, read at least:
- [docs/roadmap.md](./docs/roadmap.md) — which phase we are in and what is in scope;
- [docs/architecture.md](./docs/architecture.md) — crate layout, pipeline and technology stack;
- the [ADRs](./docs/adr/README.md) — decisions already made (do not contradict them without proposing a new ADR).

## Documentation map

| File | Content |
|---|---|
| `docs/vision.md` | Problem, value proposition, principles, non-goals |
| `docs/brainstorm.md` | Ideas, technical leads, risks |
| `docs/competitive-analysis.md` | Feature matrix vs competitors |
| `docs/features.md` | Feature catalog with IDs (`CAP-01`, `BUF-02`…), priority, phase |
| `docs/roadmap.md` | Phases 0 → 8, deliverables, exit criteria |
| `docs/architecture.md` | Processes, pipeline, threads, crates, IPC, data, stack |
| `docs/storage.md` | Backends, sync, retention, sharing |
| `docs/performance.md` | Budgets, strategies, measurement methodology |
| `docs/quality.md` | Definition of Done, tests, CI, robustness, distribution |
| `docs/open-questions.md` | Remaining decisions and resolved ones |
| `docs/adr/` | Architecture Decision Records |
| `docs/glossary.md` | Technical vocabulary |
| `CONTRIBUTING.md` | Contribution workflow, commit message rules, release process |
| `cliff.toml`, `.github/workflows/release.yml` | Release notes generation and tag-driven GitHub Releases ([ADR-0010](./docs/adr/0010-versioning-and-releases.md)) |

## Target code layout

```
crates/   spool-core, spool-capture, spool-audio, spool-gpu, spool-encode,
          spool-buffer, spool-mux, spool-pipeline, spool-games, spool-library,
          spool-storage, spool-export, spool-ipc, spool-platform, spool-update
apps/     spoold (daemon), spool-cli (`spool` binary), spool-app (Tauri + Svelte)
locales/  Fluent translation files (en, fr)
tools/    dev tools (benchmarks, test pattern)
tests/    end-to-end integration tests
```

Dependency rules (see `docs/architecture.md` §4):
- `spool-core` depends on no other Spool crate.
- OS-specific code lives **only** in backend crates (`spool-capture`, `spool-audio`, `spool-gpu`, `spool-games`, `spool-platform`), behind `#[cfg(target_os = "...")]`.
- Binaries in `apps/` only do wiring; logic lives in crates.

## Technology stack

Settled in [ADR-0009](./docs/adr/0009-technology-stack.md). Key points: Rust 2024, `windows` crate (WGC, D3D11, WASAPI), FFmpeg via `rsmpeg` (dynamic, GPL build), `tokio` for I/O only, `crossbeam-channel` / `rtrb` in the critical path, `rusqlite`, Apache OpenDAL, `interprocess` + JSON IPC, `tracing`, `thiserror` / `anyhow`, Tauri 2 + Svelte 5 + TypeScript. Do not introduce an alternative to a listed crate without a new ADR.

## Commands

```bash
cargo build --workspace
cargo nextest run --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
cargo deny check                       # licenses (GPL-3.0 compatible) + advisories
cargo bench -p <crate>                 # criterion benchmarks
# apps/spool-app (outside the workspace): pnpm test && pnpm build, then cargo fmt --check and cargo clippy --all-targets -- -D warnings in its src-tauri/
```

Every change must pass `fmt`, `clippy -D warnings` and the tests before it is considered done.

## Git workflow

- Work **directly on `main`** for now. Do not create branches.
- Claude may **commit automatically**, without asking first, once a change is complete and passes the checks above. Pushing still requires explicit approval.
- Commit messages in **English**, following Conventional Commits (`feat(buffer): …`, `fix(capture): …`, `docs: …`), referencing feature IDs (`BUF-02`) when relevant. Full rules (types, scopes, title, body, footers) in [CONTRIBUTING.md](./CONTRIBUTING.md#5-commit-messages), checked by `tools/git-hooks/commit-msg`.
- Releases are created by pushing a version tag (`vX.Y.Z`, pre-releases `vX.Y.Z-beta.N`), never by hand on GitHub ([ADR-0010](./docs/adr/0010-versioning-and-releases.md)).
- Commits are signed only by the project creator, using the git identity configured in the repository. **Never** add AI attribution of any kind: no `Co-Authored-By` trailers for an AI, no session links, no "Generated with" lines — in commits, PR descriptions or code.

## Code conventions

- **Rust stable, edition 2024.** MSRV = latest stable − 2, set in the workspace `Cargo.toml`.
- **Language**: everything in **English** — code, identifiers, comments, logs, commits and documentation. User-facing UI strings go through Fluent (`locales/en`, `locales/fr`).
- **License**: every crate declares `license = "GPL-3.0-or-later"`; only GPL-3.0-compatible dependencies (enforced by `cargo deny`).
- **Errors**: `thiserror` in library crates, `anyhow` only in binaries. Error messages must be actionable for users.
- **No `unwrap()` / `expect()`** outside tests, unless the invariant is proven and commented.
- **`unsafe`**: only in FFI modules; every block preceded by a `// SAFETY:` comment explaining why it is sound.
- **Logs**: `tracing` (never `println!` in library code). No per-frame logs at `info` level.
- **Async**: `tokio` for I/O (IPC, network, sync). **Never** async, blocking calls or allocations in the capture → encode → buffer critical path: dedicated threads + bounded channels.
- **Abstractions**: new backends go behind the existing traits (`VideoSource`, `AudioSource`, `VideoEncoder`, `StorageBackend`) rather than platform `if`s.
- **File writes** (clips, sidecars, config): always atomic (temporary file + `fsync` + rename).
- **Tests**: use the synthetic sources (video test pattern, audio sine) to test the pipeline without a GPU or a game.

## Design system & UI rules (`spool-app`: Svelte 5 + Tauri 2)

### Art direction
A native Windows desktop utility: sober, dense, fast and technical (in the spirit of Linear, Raycast, LosslessCut). No "SaaS dashboard" look, no Tailwind `slate` / `blue-500` palette.

### Color tokens
CSS variables in `:root`, neutral grays only. These are the dark theme's; the light theme (UX-09) defines the same tokens with its own values, so components only ever use the tokens, never a raw color.

| Token | Value | Use |
|---|---|---|
| `--bg-canvas` | `#09090B` | Main background |
| `--bg-surface` | `#111113` | Sidebar, top bar, inspector panel |
| `--bg-elevated` | `#18181B` (hover `#1F1F23`) | Cards, dropdowns, inputs |
| `--border-subtle` | `rgba(255, 255, 255, 0.08)` (focus/active `0.16`) | Borders, separators |
| `--text-primary` | `#FAFAFA` | Body text |
| `--text-secondary` | `#A1A1AA` | Secondary text |
| `--text-muted` | `#71717A` | Hints and placeholders only: under 4.5:1 on `--bg-canvas`, never for text the user needs |
| `--accent` | `#F97316` (hover `#EA580C`) | Selection, timeline, key actions; text on it is `--bg-canvas`, not white (white fails contrast) |
| `--status-live` | `#10B981` | Buffer running, sync OK |
| `--status-danger` | `#EF4444` | Deletion, errors |

### Typography
- UI: `Inter`, `Geist` or `system-ui, sans-serif`; `13px` body, `11px` uppercase labels with `letter-spacing: 0.06em`.
- Technical values (durations, resolution, FPS, memory, hotkeys, timecodes): `JetBrains Mono`, `Consolas`, `monospace`, with `font-variant-numeric: tabular-nums`.
- Fonts are bundled with the app (OFL), never loaded from a CDN: the UI makes no network calls.

### Svelte 5, Tauri 2 and pnpm conventions
- **Svelte 5 runes only**: `$state`, `$derived`, `$effect`, `$props` and snippets (`{#snippet}`). Never the legacy syntax (`export let`, `$:`, `createEventDispatcher`).
- **Package manager**: `pnpm` only, never `npm` or `yarn`.
- **Icons**: `@lucide/svelte` (Lucide's Svelte 5 package), `16px`, `strokeWidth={1.5}` by default. No emoji or Unicode symbols as icons (`★`, `📁`…). An icon-only button has an `aria-label`.
- **No native `<select>`**: a `Dropdown.svelte` component styled on `--bg-elevated`, keyboard- and screen-reader-accessible like the control it replaces (UX-13): `listbox` / `option` roles, arrow keys, Enter, Escape, type-ahead, focus returned to the trigger.
- **Title bar**: the window uses `decorations: false`, a `data-tauri-drag-region` bar and controls through `getCurrentWindow()` from `@tauri-apps/api/window`. Declare the permissions it needs in `src-tauri/capabilities/default.json`: `core:window:allow-start-dragging`, `core:window:allow-minimize`, `core:window:allow-toggle-maximize`, `core:window:allow-close`, `core:window:allow-is-maximized`.
- **Display quality**: no truncated text; plurals through Fluent's plural selectors in both languages (`1 clip` / `2 clips`, `1 élément` / `2 éléments`); no heavy drop shadows or flashy gradients.

## Non-negotiable rules

1. **Never inject code into a third-party process or read a game's memory** ([ADR-0006](./docs/adr/0006-no-injection.md)). Game integrations only use official APIs (e.g. Valve's Game State Integration, Riot's Live Client Data API).
2. **Never lose a clip**: no local deletion of a clip without a verified remote copy (unless the user explicitly asks).
3. **Performance budgets** ([docs/performance.md](./docs/performance.md)): any change to the critical path comes with a measurement. No per-frame allocation, no GPU → CPU copies of frames.
4. **No secrets in the repository or in `config.toml`**: OAuth tokens go in the OS keychain (`keyring`).
5. **No telemetry.** Nothing leaves the machine unless the user explicitly acts.

## Keeping documentation up to date

- Adding, moving or finishing a feature → update `docs/features.md` and check/adjust `docs/roadmap.md`.
- Making a structural decision (major crate, file format, protocol, platform) → create an ADR from `docs/adr/template.md`, add it to the index, and move the question to "Resolved" in `docs/open-questions.md`.
- Never edit an accepted ADR's decision: write a new one that supersedes it.
- Keep README, roadmap and features consistent (same phase numbers, same IDs).

## How to approach a task

1. Identify the phase and feature IDs involved; if the task falls outside the current phase's scope, say so.
2. Check related ADRs and open questions.
3. For strong technical uncertainty (GPU APIs, encoder, codec), propose a throwaway spike in `tools/` or an example first, measure, then integrate.
4. Write tests together with the code.
5. Update the documentation in the same change.
