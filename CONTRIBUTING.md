# Contributing to Spool

Thank you for your interest in Spool! This guide explains how to contribute and the rules every change has to follow, commit messages included.

> **Project status: phase 4 — advanced capture & quality (`v0.4.1`, towards `v1.0`).** Phases 0, 2 and 3 are done; phase 1's reference-setup benchmarks and endurance runs continue in parallel. Bug reports, hardware feedback (especially AMD AMF / Intel QSV / HDR), translations and pull requests are all welcome.

## Table of contents

1. [Ground rules](#1-ground-rules)
2. [Ways to contribute](#2-ways-to-contribute)
3. [Development setup](#3-development-setup)
4. [Workflow](#4-workflow)
5. [Commit messages](#5-commit-messages)
6. [Pull requests](#6-pull-requests)
7. [Code rules](#7-code-rules)
8. [Documentation rules](#8-documentation-rules)
9. [Versioning and releases](#9-versioning-and-releases)
10. [License](#10-license)

---

## 1. Ground rules

- **Be respectful and constructive.** Critique ideas and code, never people.
- **Everything is written in English**: code, identifiers, comments, logs, commits, issues, pull requests and documentation. User-facing UI strings go through Fluent and are translated (`locales/en`, `locales/fr`).
- **The non-negotiable rules** from [CLAUDE.md](./CLAUDE.md#non-negotiable-rules) apply to every contribution:
  1. never inject code into a game or read its memory ([ADR-0006](./docs/adr/0006-no-injection.md));
  2. never lose a clip;
  3. respect the [performance budgets](./docs/performance.md);
  4. no secrets in the repository or in `config.toml`;
  5. no telemetry: nothing leaves the machine unless the user explicitly acts.
- **Decisions already made are recorded in the [ADRs](./docs/adr/README.md).** To change one, propose a new ADR that supersedes it; do not silently work around it.

## 2. Ways to contribute

| You want to… | Do this |
|---|---|
| Report a bug | Open an issue with: Spool version, OS version, GPU and driver, steps to reproduce, expected vs actual behavior, and the diagnostic bundle if possible. **Remove any personal data first.** |
| Suggest a feature | Check [features.md](./docs/features.md) first: it may already be planned. Open an issue describing the problem it solves, not only the solution. |
| Discuss the design | Comment on an open question or propose an ADR (copy [`docs/adr/template.md`](./docs/adr/template.md)). |
| Write code | Pick an issue or a feature ID from the current phase of the [roadmap](./docs/roadmap.md), say in the issue that you are working on it, then follow this guide. |
| Translate | Edit the Fluent files in `locales/` (`locales/en`, `locales/fr`) or add a new locale. |

Work outside the current roadmap phase is welcome as discussion, but code for a later phase will usually wait until that phase starts.

Security issues must **not** be reported in a public issue: use GitHub's private vulnerability reporting ("Security" tab → "Report a vulnerability").

## 3. Development setup

Prerequisites (from phase 0 onwards):

- Rust stable (edition 2024) with `rustfmt` and `clippy`, MSVC toolchain (`x86_64-pc-windows-msvc`) on Windows;
- Visual Studio Build Tools with the "Desktop development with C++" workload (MSVC linker and Windows SDK);
- Windows 10 2004+ or Windows 11 for the capture backends (portable crates also build on Linux);
- FFmpeg (GPL, shared build) and libclang for the bindings, needed to build the workspace on Windows: `tools/fetch-ffmpeg.ps1` downloads the pinned versions into `.ffmpeg/` (Spool's own FFmpeg build, [ADR-0015](./docs/adr/0015-own-minimal-ffmpeg-build.md): changing it means editing `tools/build-ffmpeg.sh`, running the `ffmpeg.yml` workflow and pinning the new archives), and a Cargo runner (`tools/ffmpeg-runner.cmd`) puts its DLLs on `PATH` for `cargo run` and the tests;
- Node.js + pnpm for the UI (`apps/spool-app`);
- tools: `cargo-nextest`, `cargo-deny`.

Enable the repository's Git hooks once after cloning; they check your commit messages locally (see [§5](#5-commit-messages)):

```bash
git config core.hooksPath tools/git-hooks
```

Commands every change must pass:

```bash
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo nextest run --workspace
cargo deny check
```

## 4. Workflow

- **During the design phase, maintainers work directly on `main`.** There are no long-lived feature branches.
- **External contributors** fork the repository, create a short-lived branch in their fork (`fix/wgc-resize`, `docs/storage-retention`…) and open a pull request against `main`.
- Keep changes **small and focused**: one feature, one fix or one refactoring per pull request. A large feature is split into a series of reviewable steps.
- Rebase on `main` rather than merging `main` into your branch. Pull requests are merged with **squash** or **rebase**, so the history of `main` stays linear and every commit on it follows the rules below.

## 5. Commit messages

Spool follows [Conventional Commits 1.0](https://www.conventionalcommits.org/en/v1.0.0/). Commit messages are not just history: **the release notes and the changelog are generated from them** (see [§9](#9-versioning-and-releases)), so a good commit title is what users will read.

### 5.1 Structure

```
<type>(<scope>)<!>: <title>
<blank line>
<body>
<blank line>
<footers>
```

Only the first line (the **header**) is mandatory.

### 5.2 Type

| Type | Use it for | In release notes |
|---|---|---|
| `feat` | A new user-visible feature or capability | Features |
| `fix` | A bug fix | Bug fixes |
| `perf` | A performance improvement (with the measurement in the body) | Performance |
| `refactor` | A code change that neither fixes a bug nor adds a feature | — |
| `docs` | Documentation only (`docs/`, README, comments-only changes) | — |
| `test` | Adding or fixing tests only | — |
| `build` | Build system, Cargo workspace, dependencies, packaging | — |
| `ci` | CI and release workflows | — |
| `style` | Formatting only, no code change | — |
| `chore` | Maintenance that fits nowhere else (release commits, repository housekeeping) | — |
| `revert` | Reverting a previous commit | Reverts |

### 5.3 Scope

The scope is optional but strongly recommended. It names the part of the project the change affects, in lowercase:

| Scope | Area |
|---|---|
| `core`, `capture`, `audio`, `gpu`, `encode`, `buffer`, `mux`, `pipeline`, `games`, `library`, `storage`, `export`, `ipc`, `platform`, `update` | The matching `spool-*` crate (without the `spool-` prefix) |
| `daemon`, `cli`, `app` | `apps/spoold`, `apps/spool-cli`, `apps/spool-app` |
| `i18n` | `locales/` |
| `tools`, `tests` | `tools/`, `tests/` |
| `adr`, `roadmap`, `features` | A specific documentation area (with type `docs`) |
| `deps` | Dependency updates (with type `build`) |
| `release` | Release commits (with type `chore`) |

If a change really spans several areas, either split it or use a comma-separated list (`fix(capture,gpu): …`). No scope is fine for repository-wide changes (`docs: fix broken links`).

### 5.4 Title

- **Imperative mood, present tense**: "add", not "added" or "adds". The title completes the sentence *"If applied, this commit will…"*.
- **Lowercase first letter** (except proper nouns and acronyms: `WGC`, `NVENC`, `Google Drive`).
- **No period** at the end.
- **72 characters maximum** for the whole header, type and scope included (aim for 50).
- **Describe the effect, not the activity**: `fix(buffer): keep the last GOP when evicting packets`, not `fix(buffer): fix bug` or `update buffer.rs`.
- No issue numbers, emojis or feature IDs in the title: they go in the footers.

### 5.5 Breaking changes

A change that breaks compatibility (configuration format, IPC protocol, sidecar schema, CLI flags, public crate API) is marked with a `!` after the type/scope **and** a `BREAKING CHANGE:` footer explaining what breaks and how to migrate:

```
feat(ipc)!: replace SaveClip duration with a time range

BREAKING CHANGE: `SaveClip { duration }` becomes `SaveClip { from, to }`.
Clients must bump to IPC protocol version 2.
```

### 5.6 Body

- Separated from the title by a blank line; wrap lines at **72 characters** (long URLs may overflow).
- Explain **why** the change is needed and **what** it does at a high level; the diff already shows *how*.
- Mention trade-offs, alternatives you rejected and anything a reviewer should look at closely.
- For `perf` commits and any change to the critical path (capture → encode → buffer → mux), **include the measurement**: setup, before, after.

### 5.7 Footers

One per line, at the end of the message, in `Key: value` form:

| Footer | Example | Purpose |
|---|---|---|
| `Refs:` | `Refs: BUF-02, ADR-0004` | Feature IDs from [features.md](./docs/features.md) and related ADRs |
| `Closes:` / `Fixes:` | `Closes: #42` | Closes an issue when merged |
| `BREAKING CHANGE:` | see above | Breaking change description |
| `Signed-off-by:` | `Signed-off-by: Jane Doe <jane@example.com>` | Optional ([Developer Certificate of Origin](https://developercertificate.org/)) |

Commits carry **their human author's own identity only**. Do not add attribution trailers or "generated with" lines for AI tools: the person who commits is responsible for the change.

### 5.8 Examples

```
feat(buffer): save the last N seconds without re-encoding

Copy packet references under a short lock and remux them in the
mux-writer thread, so the capture pipeline is never blocked while a
clip is written.

Measured on the reference setup (RTX 3070, 1440p60, 60 s buffer):
save time 0.31 s, no dropped frame during the save.

Refs: BUF-02
```

```
fix(capture): recreate the frame pool when the game window is resized

Closes: #87
```

```
docs(adr): add ADR-0012 for the plugin ABI
```

```
chore(release): v0.1.0
```

### 5.9 Automatic check

`tools/git-hooks/commit-msg` checks the header format (type, scope syntax, length, no trailing period) and the blank line after it. Enable it with `git config core.hooksPath tools/git-hooks`. The same script runs in CI on every pull request and every push to `main`.

Merge commits, `fixup!` / `squash!` commits and Git's default `Revert "…"` messages are accepted by the hook so that interactive rebases keep working, but they must not reach `main`.

## 6. Pull requests

- **Title**: same rules as a commit header (`feat(storage): add WebDAV backend`). With a squash merge it becomes the commit title on `main`.
- **Description**: fill in the [pull request template](./.github/pull_request_template.md): what and why, feature IDs, how it was tested, performance impact, documentation updated.
- A pull request is **ready for review** only when it meets the [Definition of Done](./docs/quality.md#1-definition-of-done): `fmt`, `clippy -D warnings` and tests pass, tests are written, docs are updated, strings are translatable.
- Changes to the critical path (capture, encoding, buffer, mux) need a benchmark result in the description.
- Answer review comments with a fix or an explanation; the reviewer resolves the thread.
- Do not mix unrelated reformatting with a functional change.

## 7. Code rules

The full list is in [CLAUDE.md](./CLAUDE.md#code-conventions) and [docs/quality.md](./docs/quality.md). In short:

- Rust stable, edition 2024; every crate declares `license = "GPL-3.0-or-later"`.
- `thiserror` in libraries, `anyhow` only in binaries; error messages are actionable for users.
- No `unwrap()` / `expect()` outside tests unless the invariant is proven and commented.
- `unsafe` only in FFI modules, each block preceded by a `// SAFETY:` comment.
- `tracing` for logs (never `println!` in libraries), no per-frame logs at `info` level.
- No async, blocking calls or allocations in the capture → encode → buffer critical path.
- OS-specific code only in backend crates, behind `#[cfg(target_os = "...")]` and the existing traits.
- Atomic file writes (temporary file + `fsync` + rename).
- New dependencies must be GPL-3.0-compatible (`cargo deny check`); an alternative to a crate listed in [ADR-0009](./docs/adr/0009-technology-stack.md) requires a new ADR.

## 8. Documentation rules

- Adding, moving or finishing a feature → update [features.md](./docs/features.md) and [roadmap.md](./docs/roadmap.md) **in the same change**.
- A structural decision (major crate, file format, protocol, platform) → a new ADR, added to the [index](./docs/adr/README.md), with the matching question moved to "Resolved" in [open-questions.md](./docs/open-questions.md).
- An accepted ADR is never rewritten: write a new one that supersedes it.

## 9. Versioning and releases

The full policy is in [ADR-0010](./docs/adr/0010-versioning-and-releases.md). Summary:

- Spool uses [Semantic Versioning](https://semver.org/). Versions follow the roadmap: the end of each phase is a release (`v0.1.0` = phase 1, …, `v1.0.0` = phase 4).
- **Pre-releases** (`v0.2.0-beta.1`, `v1.0.0-rc.1`) ship big features or milestones before a phase is over; only the beta update channel receives them.
- **Patch releases** (`v0.1.1`) ship fixes for the current version.
- A release is created by **pushing a version tag**; the [release workflow](./.github/workflows/release.yml) checks it, generates the release notes from the commit messages with [git-cliff](https://git-cliff.org/) ([`cliff.toml`](./cliff.toml)) and publishes the GitHub Release. The application's update check reads these GitHub Releases ([ADR-0011](./docs/adr/0011-update-delivery.md)).

Once, before the first release: create the updater signing key ([ADR-0011](./docs/adr/0011-update-delivery.md)), save its two files and its password offline, and store the private key and the password as the `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` Actions secrets. The release workflow refuses to run without them:

```bash
npx @tauri-apps/cli@2 signer generate -w spool-updater.key
gh secret set TAURI_SIGNING_PRIVATE_KEY < spool-updater.key
gh secret set TAURI_SIGNING_PRIVATE_KEY_PASSWORD
```

Spool's OAuth clients for Google Drive, OneDrive and Dropbox (STO-03, STO-06) are built into release builds from Actions secrets, never from the repository: `SPOOL_GDRIVE_CLIENT_ID` and `SPOOL_GDRIVE_CLIENT_SECRET` (a Google Cloud "Desktop app" client with the `drive.file` scope), `SPOOL_ONEDRIVE_CLIENT_ID` and `SPOOL_DROPBOX_CLIENT_ID` (public PKCE clients, no secret). A release without one of them still builds: its users set their own `client_id` for that backend in `config.toml`, and its secret with `spool storage set-client-secret`.

```bash
gh secret set SPOOL_GDRIVE_CLIENT_ID
gh secret set SPOOL_GDRIVE_CLIENT_SECRET
```

To build the installer locally (NSIS 3 installed), see the header of [`tools/installer.nsi`](./tools/installer.nsi).

Release checklist (maintainers):

1. Check the phase exit criteria in the [roadmap](./docs/roadmap.md) (phase releases) or that `main` contains nothing unreleasable (other releases).
2. Bump the version in the workspace `Cargo.toml` (`[workspace.package] version`), and in `tauri.conf.json` / `package.json` once they exist.
3. Write the tag message in a file: a short summary of the release and its known limitations. It opens the release notes and the changelog entry. Update the changelog with it: `git cliff --tag v0.1.0 --with-tag-message "$(cat tag-message.txt)" -o CHANGELOG.md` (on Windows, run the `git-cliff.exe` binary rather than an `npx` or `.cmd` shim, which cuts the message at its first line).
4. Commit: `chore(release): v0.1.0`.
5. Create an annotated, signed tag and push it:
   ```bash
   git tag -s v0.1.0 -F tag-message.txt
   git push origin main v0.1.0
   ```
6. Watch the "Release" workflow; check the published release notes and assets (installer, `.sig`, `latest.json`, `SHA256SUMS`).

## 10. License

Spool is licensed under the [GNU General Public License v3.0 or later](./LICENSE). By contributing, you agree that your contributions are licensed under the same terms (GPL-3.0-or-later) and that you have the right to submit them.
