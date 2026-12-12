# ADR-0011 — Update checks and in-app updates through GitHub Releases

- **Status**: Accepted
- **Date**: 2026-12-12

## Context

Users must learn about new versions (bug fixes, anti-cheat compatibility, driver changes) and install them easily, otherwise most installations stay on old, buggy versions. [ADR-0009](./0009-technology-stack.md) already chose the Tauri updater with signed updates; this ADR decides where updates come from, who checks, when, and how this fits with the "no telemetry, nothing leaves the machine unless the user acts" rule (PRV-02).

Constraints:
- no Spool servers: releases are GitHub Releases ([ADR-0010](./0010-versioning-and-releases.md));
- `spoold` runs all the time and owns the tray; `spool-app` is opened on demand ([ADR-0002](./0002-daemon-ui-split.md)), so a check done only by the UI would rarely run;
- an update restarts the daemon and clears the replay buffer: it must never happen during a match or while a clip is being written;
- an update check is a network request to a third party (GitHub sees the IP address).

## Options considered

1. **No check, users watch GitHub releases** — perfectly private, but most users never update.
2. **Automatic check enabled by default** — what every competitor does, but it sends a request without the user having chosen it, which contradicts PRV-02.
3. **Opt-in automatic check + manual check, from GitHub Releases** — the user chooses once (first-run wizard or settings) whether Spool may check every day; "Check for updates" is always available as an explicit action.

Source of the update information:
- (a) GitHub REST API (`/releases`) — rich data, but rate-limited (60 requests per hour per IP, unauthenticated);
- (b) a static `latest.json` manifest attached to each release (the Tauri updater format), downloaded from `https://github.com/Cobbrou/Spool/releases/latest/download/latest.json` — no API limit, no authentication, signed artifacts.

## Decision

**Option 3 with source (b)**: updates are delivered through GitHub Releases, the automatic check is **opt-in**, and a manual check is always available.

### Who does what

| Step | Component | Phase |
|---|---|---|
| Check (download the manifest, compare versions with `semver`) | `spool-update` crate, run by `spoold` on its `tokio` runtime (never in the critical path) | P1 |
| Notify ("Spool vX.Y.Z is available", link to the release notes) | `spoold`: tray item + system notification; IPC event `UpdateAvailable` for the UI and the CLI; `spool update check` command | P1 |
| Download, verify the signature, install | `spool-app` with `tauri-plugin-updater` (Ed25519 signature checked before anything runs) | P2 |
| Stable / beta channels | `spool-update` (beta reads pre-releases through the REST API, see below) | P2 |
| Code-signed installer + updates in production | release workflow | P4 |

### Rules

- **Opt-in**: `[updates] check_automatically = false` by default. The first-run wizard (UX-06) asks the question with neither answer preselected; the setting can be changed at any time. In phase 1 (no wizard) the tray menu offers "Check for updates" and "Check automatically".
- **Frequency**: at daemon start (after a short delay) and then every 24 h, only when the automatic check is enabled; a manual check runs immediately.
- **What is sent**: one HTTPS `GET` for a public file, with no identifier, cookie or custom header beyond a generic `User-Agent`. GitHub sees the IP address, as for any download; this is stated next to the setting and in the privacy documentation.
- **Channels**: *stable* follows `releases/latest/download/latest.json` (GitHub never returns a pre-release as "latest"). *Beta* lists recent releases through the REST API (one request per check, far below the rate limit), takes the highest version including pre-releases, and uses that release's `latest.json`.
- **Never during play**: no notification while a game is in the foreground (it is queued until the game ends), and installation is refused while a game is running, a recording is active, a clip is being saved or an upload is in progress. Installing always asks for confirmation because it restarts the daemon and clears the replay buffer.
- **Integrity**: the manifest only says that a version exists; nothing is installed unless the Tauri updater has verified the artifact's signature against the public key built into the application. Downgrades are ignored.
- **Packaged installs**: when Spool was installed by a package manager that owns updates (Scoop, Flatpak in phase 5) or runs as a portable build, the check only notifies and points to the package manager; in-app installation is disabled. The installer records the install source.
- **Failures** (offline, GitHub unavailable, invalid manifest) are logged at `debug`/`warn` and never shown as errors during a check the user did not trigger.

### Release side

The release workflow ([ADR-0010](./0010-versioning-and-releases.md)) attaches to every release, from phase 1 on (the phase 1 check already reads it): the NSIS installer, its `.sig` updater signature and the `latest.json` manifest in the Tauri updater format. The updater private key (and its password) are GitHub Actions secrets; the public key is in `tauri.conf.json`. Losing the private key means users must reinstall manually once, so it is backed up offline.

## Consequences

- Users who opt in get timely updates; users who do not are never contacted, consistent with PRV-02.
- A new `spool-update` crate (pure logic: manifest parsing, version comparison, channel selection, "is it safe to install" policy based on daemon state), testable with `wiremock`; new dependencies `semver` and `tauri-plugin-updater`.
- The daemon gains one small periodic HTTPS request; it still listens on no port.
- GitHub is a single point of distribution; switching hosts means changing the manifest URL in a release and keeping the old URL alive for one version.
- Expect fewer users on the latest version than with a default-on check; revisit after the public beta if this becomes a support problem (it would need a new ADR).
