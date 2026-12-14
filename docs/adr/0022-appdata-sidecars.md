# ADR-0022 — Store local clip sidecars in local app data

- **Status**: Accepted
- **Date**: 2026-12-15
- **Supersedes**: Local placement in [ADR-0016](./0016-clip-sidecars-and-index.md)

## Context

[ADR-0016](./0016-clip-sidecars-and-index.md) placed a `<name>.spool.json` file next to every `<name>.mp4` clip inside the user's video folder (`Videos\Spool`). In day-to-day use, users browsing their clips folder in Windows Explorer see twice as many files, half of them JSON metadata files they do not want mixed with their videos.

We still want JSON sidecars as the durable source of truth (so `library.db` remains a rebuildable cache, and phase 3 cloud sync can still upload sidecars alongside clips to remote backends).

## Decision

Store local `.spool.json` sidecars in Spool's local application data folder (`%LOCALAPPDATA%\Spool\sidecars` on Windows, `~/.local/share/spool/sidecars` on Linux), keeping the user's video folder strictly limited to media files (`.mp4`, `.png`).

- Each sidecar file name is derived deterministically from a 64-bit FNV-1a hash of the clip's normalized absolute path plus its sanitized file stem (`<hash>-<stem>.spool.json`), avoiding collisions across game subfolders.
- The sidecar JSON gains an optional `path` field (backwards-compatible with schema `1`) pointing to its media file so `Library::rebuild` can reconstruct `library.db` from `%LOCALAPPDATA%\Spool\sidecars`.
- Legacy adjacent `<clip>.spool.json` files from earlier versions are still read by `Library::rebuild` and `edit_sidecar` (which transparently migrates them on edit) and cleaned up on deletion.

## Consequences

- The user's `Videos\Spool` folder contains only `.mp4` and `.png` files.
- `library.db` can still be deleted and rebuilt cleanly from the sidecars.
- Moving a clip folder manually outside Spool breaks the `path` reference in appdata sidecars; `prune_missing` cleans up deleted clips automatically.
