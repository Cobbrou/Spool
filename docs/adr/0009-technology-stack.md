# ADR-0009 — Technology stack

- **Status**: Accepted
- **Date**: 2026-12-12

## Context

Phase 0 needs a settled stack so the workspace and spikes can start. Choices favor performance, maturity, active maintenance and GPL-3.0 compatibility.

## Decision

| Area | Choice |
|---|---|
| Language / toolchain | Rust stable, edition 2024; MSRV = latest stable − 2; `rustfmt` + `clippy` with shared workspace lints |
| Windows APIs | `windows` crate (Microsoft), `windows-sys` for thin calls |
| Capture | Windows.Graphics.Capture, DXGI Desktop Duplication fallback |
| GPU conversion | `ID3D11VideoProcessor` for SDR, HLSL compute shaders for HDR / tone-mapping |
| Encoding & muxing | FFmpeg 7+ via `rsmpeg`, dynamically linked, GPL build (x264, SVT-AV1, libopus) |
| Audio | WASAPI directly (loopback, process loopback, mic); `rubato` for resampling; AAC by default, Opus optional |
| Real-time plumbing | Dedicated threads, `crossbeam-channel`, `rtrb` |
| Async / I/O | `tokio` (never in the critical path) |
| IPC | `interprocess` (named pipes / Unix sockets), length-prefixed `serde_json` messages |
| Database | SQLite via `rusqlite` (bundled, WAL) + `rusqlite_migration` |
| Storage | Apache OpenDAL; `reqwest` (rustls); `oauth2` (PKCE, loopback); `keyring` |
| Platform integration | `global-hotkey`, `tray-icon` + `muda`, WinRT toast notifications, `gilrs` (gamepad, P4) |
| Config / paths / time / IDs | `serde` + `toml`, `directories`, `jiff`, `ulid` |
| Observability | `tracing`, `tracing-subscriber`, `tracing-appender`, `tracing-tracy` (feature) |
| Errors | `thiserror` in libraries, `anyhow` in binaries |
| i18n | Fluent: `fluent-bundle` (Rust) and `@fluent/bundle` (UI), shared `locales/` (en, fr) |
| UI | Tauri 2 + Svelte 5 + TypeScript + Vite, pnpm; scoped Svelte styles with CSS variables (no CSS framework) |
| Game detection | Foreground-window events (`SetWinEventHook`) + process info; Steam (`keyvalues-parser`), Epic (JSON manifests), GOG / Battle.net (registry); our own open list of known executables |
| Testing | `cargo-nextest`, `proptest`, `insta`, `criterion`, `wiremock`, `cargo-fuzz`, `cargo-llvm-cov`, Vitest |
| Supply chain | `cargo-deny`, `cargo-audit` |
| CI | GitHub Actions: `windows-latest` (all crates), `ubuntu-latest` (portable crates) |
| Packaging | Tauri bundler (NSIS), daemon shipped as a Tauri sidecar, Tauri updater with signed updates, winget |
| Later phases | `wasmtime` (plugins, P8), `ort` (ONNX, P7), `pipewire` + `ashpd` (Linux, P5) |

Other decisions recorded here:
- **Panic strategy**: `panic = "unwind"` so a failing thread can be isolated and an emergency buffer save attempted.
- **Telemetry**: none. Any future diagnostics are opt-in only (open question Q13).
- **Language**: code, comments, logs, commits and documentation in English; UI translated (English + French at launch).

## Consequences

- The phase 0 workspace and spikes can start immediately.
- Each choice remains replaceable behind the traits described in [architecture.md](../architecture.md); replacing a major one requires a new ADR.
- The FFmpeg build (with x264, SVT-AV1, libopus, hardware encoders) must be reproducible: a build script or pinned prebuilt binaries in phase 0.
