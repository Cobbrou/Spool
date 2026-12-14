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

**Phase 1 — MVP "Instant Replay"** (phase 0 closed on 2026-12-13). The Cargo workspace holds `spool-core` (TOML configuration with quality presets, file locations), `spool-buffer` (replay buffer), `spool-capture` (`VideoSource` backends: Windows.Graphics.Capture of the main monitor or of a game window found by executable name, at a rate matched to the display's refresh, DXGI Desktop Duplication fallback; a synthetic test pattern), `spool-gpu` (D3D11 device, BGRA → NV12 conversion, the adapters and the displays they drive, screenshots read back and written as PNG by WIC, clip thumbnails decoded on the GPU by Media Foundation and written as JPEG), `spool-encode` (FFmpeg H.264 encoder: NVENC, AMF, QSV, x264 fallback, in CBR, VBR or CQP; AAC audio encoder), `spool-mux` (atomic MP4 clip writing, crash-safe fragmented MP4 manual recordings, lossless trims cut on keyframes), `spool-library` (phase 2, started early: a `.spool.json` sidecar next to each clip with its tags and favorite flag, and the SQLite index `library.db` rebuilt from them, sorted and filtered, screenshots as library items, and the `[retention.local]` rules that delete old clips, [ADR-0016](./docs/adr/0016-clip-sidecars-and-index.md); the thumbnails in the local cache, made and pruned against the index, [ADR-0018](./docs/adr/0018-thumbnails.md); trims as new clips with a sidecar of their own, [ADR-0020](./docs/adr/0020-lossless-trim.md)), `spool-audio` (WASAPI system audio and microphone on the shared timeline, synthetic sine source), `spool-pipeline` (capture → encode → replay buffer threads on one clock, clip saving, screenshots), `spool-platform` (global hotkeys, tray icon, Win32 message loop, "clip saved" and "screenshot saved" sound and toast, start at login, update menu and toasts, Fluent strings from `locales/`, a one-line system description, opening a folder, a file copied to the clipboard), `spool-ipc` (length-prefixed JSON over a per-user named pipe, hello handshake, `SaveClip` / `SaveScreenshot` / `StartRecording` / `StopRecording` / `GetStatus` / `CheckUpdate`), `spool-update` (update check against the latest GitHub Release's `latest.json`), `spool-games` (phase 2: the games installed by Steam, Epic, GOG and Battle.net plus a short list of our own, user-added games and an exclusion list that also pauses monitor capture while an excluded app is in the foreground, and the game being played, the last known one to take the foreground while it runs, [ADR-0021](./docs/adr/0021-game-detection.md)), the `apps/spoold` daemon (controller thread owning the pipeline, started only while a game runs when `buffer.only_while_gaming` is on, automatically following the detected game's window via WGC when `capture.follow_game` is on, applying per-game profiles from `[games.profiles]` as games start and exit, clips and screenshots on hotkey, short clip hotkeys, tray or IPC, in the folder of the game being played, opt-in daily update check, retention at start and after each clip, the missing thumbnails on a background thread at start and after each clip, daily logs opening with a machine report, home folder redacted, level from `[logs]`, frame counters every 10 s at `debug`), the `apps/spool-cli` `spool` binary (`clip`, `screenshot`, `record start|stop`, `status`, `logs`, `update check`, `version`, `tag` / `untag` / `favorite` / `unfavorite`, which edit a clip's sidecar and index without the daemon, `list`, which sorts and filters the index, `trim`, which saves part of a clip as a new one, and `copy`, which puts a clip on the clipboard as a file), the `apps/spool-app` window (Tauri 2 + Svelte 5, outside the Cargo workspace: the library with its thumbnails and hover preview, the player with speed and audio track menus, trims from start and end marks, the only files it writes, and a copy button that puts the clip on the clipboard, [ADR-0019](./docs/adr/0019-player.md), [ADR-0020](./docs/adr/0020-lossless-trim.md)) and the `tools/spike-wgc` prototype (phase 0 spikes 1–4: WGC capture, zero-copy encoding, replay buffer, WASAPI audio), whose code moves into the crates during phase 1, with CI (`.github/workflows/ci.yml`); `tools/bench-game` (a stand-in game timing its own frames, with `measure.ps1` and the `spool-pipeline` `capture` example, to measure the FPS cost of capture without PresentMon); `tools/endurance.ps1` (the 8 h endurance test: spoold's memory over time, clips saved at random and checked); `tools/installer.nsi` (the phase 1 NSIS installer, built and signed by `.github/workflows/release.yml`, [ADR-0014](./docs/adr/0014-phase-1-nsis-installer.md)); `tools/spike-tauri` (spike 5, Tauri + Svelte) lives outside the workspace. The other crates of the target layout are created when their first code lands. Scope, deliverables and exit criteria: [docs/roadmap.md](./docs/roadmap.md#phase-1--mvp-instant-replay-v01); measurements to build on: [tools/spike-wgc/README.md](./tools/spike-wgc/README.md).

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
