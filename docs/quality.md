# Product quality

Goal: software you can rely on during an important match. One missed clip or a stuttering game is enough to lose a user's trust.

## 1. Definition of Done

A feature is done when:

- [ ] the code passes `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and the tests;
- [ ] it is covered by tests (unit and, if it touches the pipeline, integration);
- [ ] it does not break the budgets in [performance.md](./performance.md) (with a benchmark if it touches the critical path);
- [ ] errors are handled and reported to the user in an understandable way;
- [ ] documentation is up to date (docs, `features.md`, roadmap, ADR if the decision is structural);
- [ ] user-facing strings are translatable (Fluent, EN + FR).

## 2. Testing strategy

| Level | What | Tools |
|---|---|---|
| Unit | Pure logic: ring buffer, keyframe index, retention rules, config parsing, sidecars | `cargo nextest` |
| Property | Buffer invariants (never a partial GOP, bounds respected), normalized file names | `proptest` |
| Integration | Full pipeline with **synthetic sources** (animated test pattern, sine audio) → validated MP4 file | tests in `tests/`, `ffprobe` |
| Golden files | Structure of produced containers (tracks, durations, timestamps) | snapshots (`insta`) |
| A/V sync | "Flash + beep" pattern: automatic measurement of the offset in the produced file | tool in `tools/` |
| Storage | Backends tested against emulators: MinIO (S3), local WebDAV server; Drive via HTTP mocks | `wiremock`, containers |
| Fuzzing | IPC deserialization, config, sidecars, game-integration parsing | `cargo-fuzz` |
| Endurance | 24 h of buffering with random saves (RAM, drift, dropped frames) | dedicated nightly runner |
| Hardware | NVIDIA / AMD / Intel matrix, SDR/HDR displays, multi-monitor | guided manual tests, physical runners eventually |
| Anti-cheat | Check on protected games (EAC, BattlEye, Vanguard) before each release | manual checklist |
| Frontend | Svelte components and stores | Vitest |

Synthetic sources (test `VideoSource` / `AudioSource`) let the whole pipeline be tested in CI **without a GPU or a game**. Tests that need a GPU and a desktop session (real capture, hardware encoders) are marked `#[ignore]` with the reason, and run locally with `cargo nextest run --workspace --run-ignored all`.

## 3. Continuous integration

- **Platform**: GitHub Actions; Windows (primary) and Linux (portable crates from phase 0, everything from phase 5).
- **Steps**: format → clippy → tests → release build → micro-benchmarks (on `main`) → dependency audit.
- **Dependency security**: `cargo deny` (licenses, advisories, duplicates) and `cargo audit`.
- **Licenses**: `cargo deny` only allows licenses compatible with GPL-3.0-or-later ([ADR-0007](./adr/0007-gpl-3-license.md)).
- **MSRV** checked in CI.
- **Coverage** reported with `cargo-llvm-cov` (informative, no hard threshold).

## 4. Robustness

- **No `unwrap()` / `expect()`** outside tests and proven-impossible cases (justified by a comment).
- **Isolated panics**: a panic in a non-critical thread (upload, thumbnails) must not kill capture; tasks are supervised and restarted.
- **Atomic writes** (temporary file + `fsync` + rename) for clips, sidecars and configuration.
- **Startup recovery**: orphan temporary files detected, interrupted recordings repaired (remux of the fragmented MP4/MKV).
- **Graceful degradation**: hardware encoder unavailable → software fallback with a warning; audio device unplugged → automatic switch to the new default device.

## 5. Observability

- Structured `tracing` logs, daily rotation (7 days kept), level set in `config.toml` (UX-16). Each start logs the machine, its GPUs, the display each one drives and the configuration; at `debug` level the daemon adds the pipeline's frame counters (encoded, repeated, skipped) and the video buffer every 10 s. The home folder is written `%USERPROFILE%`, so logs can be attached to a bug report as they are; `spool logs` opens their folder.
- "Diagnostics" page in the UI: active encoder, captured FPS, dropped frames, buffer size, upload state.
- Export of a **diagnostic bundle** (logs + anonymized config + hardware info) for bug reports.
- Crash reports (minidumps) kept locally; sent only on user action.

## 6. Distribution

- Windows: NSIS installer, per user, no administrator rights (Tauri bundler; in phase 1 the hand-written `tools/installer.nsi`, [ADR-0014](./adr/0014-phase-1-nsis-installer.md)), published on `winget` and Scoop.
- **Code signing** for the binaries and the installer (otherwise SmartScreen warnings).
- **Releases**: GitHub Releases created by a tag-driven workflow, release notes generated from commit messages ([ADR-0010](./adr/0010-versioning-and-releases.md)).
- **Signed** in-app updates from GitHub Releases, stable + beta channels; the automatic check is opt-in ([ADR-0011](./adr/0011-update-delivery.md)).
- Linux (phase 5): Flatpak first, then AppImage / distribution packages.
- **SemVer** versioning following the roadmap phases; `CHANGELOG.md` generated from Conventional Commits by git-cliff.
- GPL-3.0 obligations: source code available for every release, license notices for bundled components (FFmpeg, x264…).

## 7. Contribution conventions

The complete rules (workflow, commit message format, pull requests, releases) are in [CONTRIBUTING.md](../CONTRIBUTING.md). In short:

- Work happens directly on `main` for now (no feature branches during the design phase).
- Commits follow **Conventional Commits** (`feat(buffer): …`, `fix(capture): …`), in English, checked by `tools/git-hooks/commit-msg` and in CI.
- Commits carry the creator's own git identity only, with no AI attribution trailers.
- Reference feature identifiers (`BUF-02`) and related ADRs where relevant.
- Any change to the critical path (capture, encoding, buffer, mux) gets careful review and a benchmark.
