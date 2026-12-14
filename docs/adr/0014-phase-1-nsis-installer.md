# ADR-0014 — A hand-written NSIS installer until the Tauri application exists

- **Status**: Accepted
- **Date**: 2026-12-14

## Context

Phase 1 ships `spoold` and `spool` with an installer attached to the GitHub Release, along with its updater signature and the `latest.json` manifest that the update check reads ([ADR-0010](./0010-versioning-and-releases.md), [ADR-0011](./0011-update-delivery.md)). The technology stack ([ADR-0009](./0009-technology-stack.md), [architecture §8](../architecture.md)) packages Spool with the Tauri bundler, which ships the daemon as a sidecar of `spool-app`. That application only arrives in phase 2, so phase 1 has nothing for the bundler to bundle.

## Options considered

1. **Create `spool-app` now, empty, just for its bundler**: this is the target tooling from day one, but it brings a Tauri and Svelte project, Node and pnpm into the release build in order to ship two console binaries. It is a phase 2 scope, started early to package an application that does not exist yet.
2. **MSI (WiX)**: Windows' native format, but not the NSIS installer that ADR-0010 and ADR-0011 promise, and a second installer format to migrate from in phase 2.
3. **A hand-written NSIS script**: the same format and the same per-user install mode as the Tauri bundler's NSIS target, in one short file and with no new runtime dependency.

## Decision

**Option 3.** [`tools/installer.nsi`](../../tools/installer.nsi) installs Spool for the current user, with no administrator rights, in `%LOCALAPPDATA%\Programs\Spool`. It installs `spoold.exe`, `spool.exe`, the FFmpeg DLLs they load and the license texts. It adds the folder to the user's `PATH`, creates a Start menu shortcut and registers an uninstaller under `HKCU\…\Uninstall\Spool`. Uninstalling also removes the start-at-login entry and keeps the configuration, the logs and the clips. The release workflow builds the installer with `makensis`. It signs the installer with `tauri signer` (Tauri's minisign format, pinned `@tauri-apps/cli`) and writes `latest.json` in the Tauri updater format. The phase 2 updater can therefore read the same release assets.

The Tauri bundler replaces this script when `spool-app` lands (phase 2).

## Consequences

- No Node, Tauri or frontend project in phase 1; the release job needs only Rust, FFmpeg, NSIS and, for signing, `npx`.
- The updater key pair exists from `v0.1.0` on: the private key and its password are the `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` Actions secrets, and the public key goes in `tauri.conf.json` in phase 2. The release workflow fails without them.
- Phase 2 must upgrade a phase 1 install in place. The Tauri NSIS installer must keep the same uninstall key (`Spool`) and the same per-user mode, so that it finds and replaces this install. It installs to `%LOCALAPPDATA%\Programs\Spool` or moves the install there. The phase 1 uninstaller accepts `/S` for that.
- The installer stops a running daemon with `taskkill /F`; a clip being saved at that exact moment is lost. An IPC "quit" command removes that once it exists.
- The installer is unsigned (code signing is phase 4, ADR-0011): SmartScreen warns on first run.
