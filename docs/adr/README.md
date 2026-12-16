# Architecture Decision Records (ADR)

Every structural decision is recorded in a short ADR: context, decision, consequences. An ADR is never rewritten once accepted; if it changes, a new ADR **supersedes** it (status "Superseded by ADR-XXXX").

## Statuses

`Proposed` → `Accepted` → (`Superseded` | `Abandoned`)

## Index

| # | Title | Status |
|---|---|---|
| [0001](./0001-rust.md) | Rust as the main language | Accepted |
| [0002](./0002-daemon-ui-split.md) | Split the capture daemon and the interface | Accepted |
| [0003](./0003-tauri-ui.md) | Tauri 2 for the interface | Accepted |
| [0004](./0004-ffmpeg-first-encoding.md) | Encode through FFmpeg first, native SDKs later | Accepted |
| [0005](./0005-opendal-storage.md) | Apache OpenDAL for external storage | Accepted |
| [0006](./0006-no-injection.md) | No injection into, or memory reading of, games | Accepted |
| [0007](./0007-gpl-3-license.md) | GPL-3.0-or-later license | Accepted |
| [0008](./0008-windows-first.md) | Windows as the priority platform | Accepted |
| [0009](./0009-technology-stack.md) | Technology stack | Accepted |
| [0010](./0010-versioning-and-releases.md) | Versioning and release automation | Accepted |
| [0011](./0011-update-delivery.md) | Update checks and in-app updates through GitHub Releases | Accepted |
| [0012](./0012-capture-and-encode-on-the-game-gpu.md) | Capture and encode on the GPU that renders the game | Accepted |
| [0013](./0013-fps-budget-reference-setup.md) | The FPS budget applies to the reference setup | Accepted |
| [0014](./0014-phase-1-nsis-installer.md) | A hand-written NSIS installer until the Tauri application exists | Accepted |
| [0015](./0015-own-minimal-ffmpeg-build.md) | Build our own minimal FFmpeg | Accepted |
| [0016](./0016-clip-sidecars-and-index.md) | Clip sidecars as the source of truth, SQLite as their index | Accepted |
| [0017](./0017-screenshots.md) | Screenshots: PNG through WIC, read back on demand, in the clip library | Accepted |
| [0018](./0018-thumbnails.md) | Thumbnails: Media Foundation on Windows, a JPEG per clip in the local cache | Accepted |
| [0019](./0019-player.md) | The player: the webview's `<video>`, audio tracks through Chromium's AudioVideoTracks | Accepted |
| [0020](./0020-lossless-trim.md) | Lossless trim: a new clip cut on the keyframe before the start, written by the window | Accepted |
| [0021](./0021-game-detection.md) | Game detection: the last known game in the foreground, from the launchers' own lists | Accepted |
| [0022](./0022-appdata-sidecars.md) | Store local clip sidecars in local app data | Accepted |
| [0023](./0023-export-decoding.md) | Exports: Media Foundation decodes, the capture's encoder re-encodes | Accepted |
| [0024](./0024-mix-track.md) | Clips with several audio sources carry their mix, first | Accepted |
| [0025](./0025-ui-design-system.md) | UI design system: Tailwind v4, OKLCH tokens, encapsulated primitives and automated lint contracts | Accepted |

## Writing an ADR

Copy [`template.md`](./template.md) to `NNNN-short-title.md` (next number), fill it in, and add it to the index above.
