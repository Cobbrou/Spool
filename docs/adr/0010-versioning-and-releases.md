# ADR-0010 — Versioning and release automation

- **Status**: Accepted
- **Date**: 2026-12-12

## Context

The [roadmap](../roadmap.md) already maps phases to versions (`v0.1` = phase 1 … `v1.0` = phase 4 … `v2.0` = phase 8). We need to decide:

- when a release is made, and how its version number is chosen;
- how a release is produced (notes, artifacts, source code for the GPL);
- where releases are published, since the application's update check needs one stable source ([ADR-0011](./0011-update-delivery.md)).

Constraints: no Spool servers (releases must live on infrastructure we do not run), a phase is only finished when its exit criteria are met (a human decision), and commits already follow Conventional Commits.

## Options considered

1. **Fully automatic releases on every push** (semantic-release style) — zero effort, but one release per `feat`/`fix` commit is far too noisy, ignores phase exit criteria and would push half-finished phases to users.
2. **Release pull requests** (release-please) — a bot keeps a pull request with the next version and changelog; merging it releases. Good tooling, but the version is computed from commit types, which does not match phase-based versions, and it assumes a pull-request workflow while maintainers push to `main`.
3. **Tag-driven releases** — a maintainer decides when to release and pushes a SemVer tag; a GitHub Actions workflow validates it, generates the notes from the commits and publishes a GitHub Release with its artifacts.

## Decision

**Option 3: tag-driven releases, published as GitHub Releases, with notes generated from Conventional Commits by git-cliff.**

### Version numbers ([SemVer](https://semver.org/))

| Release kind | Tag | When | Published as |
|---|---|---|---|
| Phase release | `v0.1.0`, `v0.2.0`, … `v1.0.0`, … `v2.0.0` | A roadmap phase's exit criteria are met; the version is the one in the roadmap table | Latest release (stable channel) |
| Pre-release | `vX.Y.0-alpha.N`, `-beta.N`, `-rc.N` | A big feature or milestone of the next version is ready to be tried before the phase ends (e.g. the phase 2 public beta = `v0.2.0-beta.1`), or a release candidate | Pre-release (beta channel only) |
| Patch release | `vX.Y.Z` | Bug fixes and small improvements to the current version | Latest release (stable channel) |

- Phases 5, 6 and 7 can be reordered ([roadmap](../roadmap.md)): after `v1.0`, minor versions are assigned in the order phases actually ship, and the roadmap table is updated accordingly.
- After `v1.0.0`, a user-visible feature shipped outside a phase is a minor release; breaking changes to user-facing formats (configuration, sidecars, IPC, CLI) require a major release.
- The version lives in one place, `[workspace.package] version` in the root `Cargo.toml`; `tauri.conf.json` and `package.json` mirror it. The release workflow refuses a tag that does not match.

### Process

1. A maintainer bumps the version, regenerates `CHANGELOG.md` with `git cliff`, commits `chore(release): vX.Y.Z` and pushes a signed, annotated tag (checklist in [CONTRIBUTING.md](../../CONTRIBUTING.md#9-versioning-and-releases)).
2. The [`release.yml`](../../.github/workflows/release.yml) workflow:
   - checks the tag format (`vX.Y.Z` or `vX.Y.Z-(alpha|beta|rc).N`), that it points to `main` or a `release/X.Y` branch, and that it matches the workspace version;
   - generates the release notes with git-cliff ([`cliff.toml`](../../cliff.toml)): a stable release covers everything since the previous stable release, a pre-release everything since the previous tag;
   - from phase 1 on, builds and attaches the artifacts (Windows NSIS installer, updater signatures, `latest.json` update manifest, `SHA256SUMS`);
   - publishes the GitHub Release (marked as pre-release when the tag has a suffix).
3. GitHub's automatic source archives satisfy the GPL obligation to provide the corresponding source of each release.

Until `v0.1.0`, every tag comes from `main`. Afterwards, a patch release is tagged from `main` when `main` contains nothing unreleasable; otherwise a `release/X.Y` branch is created from the last tag at that moment and fixes are cherry-picked onto it.

## Consequences

- Releases are deliberate and match the roadmap; nothing reaches users before a maintainer tags it.
- Release notes are only as good as the commit titles, which is why [CONTRIBUTING.md](../../CONTRIBUTING.md#5-commit-messages) defines strict commit rules, checked by a hook and in CI.
- GitHub Releases become the single distribution source: installers, update manifests ([ADR-0011](./0011-update-delivery.md)) and, later, winget/Scoop manifests point to them. Moving away from GitHub would require a new ADR.
- `git-cliff` is a release tool only (not a dependency of Spool's binaries).
- The build part of the workflow is added in phase 1, together with the Windows installer.
