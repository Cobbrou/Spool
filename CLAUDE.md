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
# apps/spool-app (outside the workspace): pnpm lint && pnpm test && pnpm build, then cargo fmt --check and cargo clippy --all-targets -- -D warnings in its src-tauri/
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

## Design system & UI rules (`spool-app`: Svelte 5 + Tauri 2 + Tailwind CSS v4)

Settled in [ADR-0025](./docs/adr/0025-ui-design-system.md). We stay on **Svelte 5** (zero React overhead) while combining **shadcn/ui** component encapsulation, **Fluid Functionalism** purposeful motion, **craft-first UI engineering** (OKLCH, concentric geometry, optical alignment, tabular typography), and automated lint enforcement (**`@shadcn/lint`** + **`systomic`**).

### Art direction
A native Windows desktop utility: sober, dense, fast, tactile and technical (in the spirit of Linear, Raycast, LosslessCut). Zero "AI slop" or generic SaaS dashboard styling: no Tailwind default palettes (`slate-*`, `blue-*`, `zinc-*`), no flashy gradients, no heavy drop shadows, no decorative animations.

### OKLCH semantic color tokens (`src/styles/theme.css`)
All colors are authored in **OKLCH** for perceptual uniformity and mapped into Tailwind CSS v4 `@theme inline`. Dark and light themes (`UX-09`, `:root[data-theme="dark" | "light"]`) define the exact same semantic tokens; components **only** consume semantic utilities (`bg-canvas`, `bg-surface`, `bg-elevated`, `text-foreground`, `text-muted-foreground`, `border-subtle`, `bg-accent`, `text-accent-foreground`, etc.), never raw hex/rgb/oklch values or default Tailwind color scales.

| Semantic token | Tailwind utility | Role |
|---|---|---|
| `--bg-canvas` | `bg-canvas` | Main window canvas (`oklch(0.141 0.004 285.8)` dark / `oklch(0.992 0.001 286)` light) |
| `--bg-surface` | `bg-surface` | Sidebar, title bar, inspector chrome |
| `--bg-elevated` / `--bg-elevated-hover` | `bg-elevated` / `hover:bg-elevated-hover` | Cards, inputs, popovers, controls |
| `--bg-media` / `--media-scrim` / `--text-on-media` | `bg-media`, `bg-media-scrim`, `text-on-media` | Video stage, badges and controls over thumbnails (constant across themes) |
| `--border-subtle` / `--border-strong` | `border-subtle` / `border-strong` | 1px hairlines, dividers, focus/hover edges |
| `--text-primary` / `--text-secondary` / `--text-muted` | `text-foreground` / `text-secondary` / `text-muted` | Primary copy, metadata, hints/placeholders only (`text-muted` is never used for essential text) |
| `--accent` / `--accent-hover` / `--accent-soft` / `--accent-text` | `bg-accent`, `text-accent`, `bg-accent-soft`, `text-accent-foreground` | Selection, timeline, primary actions (`#F97316` equivalent in OKLCH); foreground on accent is dark (`--accent-text`), never white |
| `--status-live` / `--status-live-soft` | `text-status-live` / `bg-status-live-soft` | Buffer active, sync OK |
| `--status-danger` / `--status-danger-soft` | `text-status-danger` / `bg-status-danger-soft` | Recording, deletion, errors |

### Surface, geometry & typography craft
- **Concentric border radii**: nested elements obey `outerRadius = innerRadius + padding` (e.g. `rounded-lg` 8px container with `p-1` 4px wraps `rounded-sm` 4px items).
- **Crisp elevation**: prefer 1px hairline borders (`border-subtle` / `border-strong`) and subtle top inner-highlight in dark mode over heavy blurred shadows.
- **Typography**:
  - UI: bundled `Geist Variable` (`@fontsource-variable/geist`, OFL) with `system-ui` fallback; `13px` body (`leading-[1.45]`, `-0.011em` tracking), `12px` dense controls, `11px` uppercase section labels (`tracking-[0.06em] font-semibold`), `text-wrap: balance` on headings, `text-wrap: pretty` on body copy, `-webkit-font-smoothing: antialiased`.
  - Metrics (counts, dates, file sizes, resolution, FPS): `Geist Variable` with `tabular-nums` — **not** monospace, to avoid a noisy terminal/vibe-coded look.
  - Monospace (`Geist Mono Variable`, `@fontsource-variable/geist-mono`, OFL, `tabular-nums`): reserved strictly for timecodes (`00:32`, trim ranges), keyboard shortcuts (`Alt+F10`, `/`, `I`, `O`), file paths, and encryption keys.
  - Fonts are bundled locally (OFL), never loaded from a CDN.
- **Icons**: `@lucide/svelte`, `16px` default (`14px` in compact toolbars/pills), `strokeWidth={1.5}` via `setLucideProps`. No emoji or Unicode symbols as icons. Every icon-only button has an `aria-label`.

### Fluid Functionalism motion rules
- **Motion is information, not decoration**: transitions explain spatial origin, state transitions, and intent.
- **Proximity & spatial continuity**: navigation groups and segmented controls use smooth sliding highlights/indicators (`ease-out-expo` `cubic-bezier(0.22, 1, 0.36, 1)`) so focus/selection travels rather than teleporting.
- **Tactile feedback**: interactive buttons apply subtle press compression (`active:scale-[0.985]`); popovers, modals and toasts enter/exit with crisp `140ms–200ms` opacity + micro-translate/scale transitions.
- **Bounded & accessible**: no bouncy overshoot on utility controls; interactive transitions stay `<= 240ms`; `@media (prefers-reduced-motion: reduce)` collapses all transitions and animations.

### Component architecture, Svelte 5 & lint contracts
- **Encapsulated primitives (`src/components/ui/`)**: `Button`, `Badge`, `Input`, `Kbd`, `Switch`, `Card`, `Separator`, `Dialog`, `SectionHeader`, plus accessible composite controls (`Dropdown`, `ContextMenu`, `TagInput`, `Toast`). Feature views compose primitives and pass only layout classes (`flex`, `grid`, `gap-*`, `w-*`, `min-w-0`); internal styling lives inside `src/components/ui/`.
- **Automated lint gate (`pnpm lint`)**:
  - ESLint (`svelte-eslint-parser` + `@shadcn/lint`) enforces `shadcn/no-raw-colors`, `shadcn/no-arbitrary-values`, `shadcn/no-inline-styles`, `shadcn/no-unknown-classes`, and `shadcn/no-restyle` (disabled inside `src/components/ui/`).
  - Oxlint + `systomic` checks TypeScript modules (`src/**/*.ts`).
- **Svelte 5 runes only**: `$state`, `$derived`, `$effect`, `$props` and snippets (`{#snippet}`). Never legacy syntax (`export let`, `$:`, `createEventDispatcher`).
- **Package manager**: `pnpm` only, never `npm` or `yarn`.
- **No native `<select>`**: use `Dropdown.svelte` (`listbox` / `option` roles, arrow keys, Enter, Escape, type-ahead, focus returned to trigger — `UX-13`).
- **Title bar**: `decorations: false`, `data-tauri-drag-region` on non-interactive chrome, window controls via `getCurrentWindow()` from `@tauri-apps/api/window` with permissions in `src-tauri/capabilities/default.json`.
- **Display quality & i18n**: no truncated critical text; plurals via Fluent (`locales/en`, `locales/fr`); actionable error states and clear empty states.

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
