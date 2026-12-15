# Local and external storage

Spool follows a **"Bring Your Own Storage"** model: clips go wherever the user decides. Spool runs no storage servers.

## 1. Principles

1. **Local first**: a clip is always written to the local disk first. Upload is an asynchronous step, never blocking.
2. **Immutable clips**: a video file is never modified after being written (a trim or export creates a *new* clip). Sync therefore has no content conflicts to resolve, only metadata.
3. **Sidecar = source of truth**: every clip has a `*.spool.json` uploaded alongside it. A library can be rebuilt from any backend, on any PC.
4. **The game comes first**: no upload during a match (by default), or with throttled bandwidth.
5. **Readable without Spool**: a user opening their Google Drive sees ordinary MP4 files, organized by game and month.

## 2. Planned backends

| Backend | Use case | Auth | Share link | Phase |
|---|---|---|---|---|
| **Local** (disk, mounted NAS, SMB) | Default | — | ❌ (copy the file) | P1 |
| **Google Drive** | Mainstream, 15 GB free | OAuth 2 PKCE, `drive.file` scope | ✅ "anyone with the link" | P3 |
| **S3-compatible** (AWS S3, Cloudflare R2, Backblaze B2, MinIO, Wasabi) | Advanced, efficient sharing | Access key | ✅ public or presigned URL | P3 |
| **WebDAV / Nextcloud** | Self-hosted | Credentials / app password | ⚠️ depends on server (Nextcloud sharing API) | P3 |
| **OneDrive** | Microsoft users | OAuth 2 PKCE | ✅ | P3 |
| **Dropbox** | — | OAuth 2 PKCE | ✅ | P3 |
| **SFTP** | NAS, personal server | SSH key | ❌ | P3 |

The implementation builds on **Apache OpenDAL**, which covers most of these services behind a single API (see [ADR-0005](./adr/0005-opendal-storage.md)). Features outside the abstraction (share links, quota) are implemented per backend.

The window's **Settings → Storage** adds a backend (its secrets go straight to the OS keychain, OAuth backends sign in through the browser), tests it, removes it, sets a per-backend quick upload mode (every new clip, favorites only, or nothing), and manages multi-destination and conditional sync rules (by game, tags, item kind, or favorites, targeting one or more backends). It writes the same `[[storage.backends]]` and `[[storage.rules]]` as `config.toml`. `spool storage` and `spool sync` do the same from a terminal.

### 2.1 Google Drive in detail

- **`drive.file` scope**: Spool only sees files it created itself. Google classifies it as a *non-sensitive* scope, which avoids the heavy security review required for full `drive` scopes, and it reassures users.
- **Desktop OAuth**: *Authorization Code + PKCE* flow with a redirect to `http://127.0.0.1:<port>` (loopback). A desktop app's "client secret" is not confidential: security relies on PKCE. Google's token endpoint still requires it: release builds carry Spool's client ID and secret, injected by the release workflow from Actions secrets, never committed.
- **Token refresh**: the access token lasts one hour. The backend refreshes it with the refresh token when it has expired, before each call, and saves the new tokens in the OS keychain (OneDrive also rotates its refresh token).
- **Custom client ID**: advanced users can provide their own Google Cloud project (useful if the app hits quota limits): `client_id` in `config.toml`, its secret in the OS keychain with `spool storage set-client-secret <id> <secret>`.
- **Resumable upload** in chunks (multiples of 256 KiB, e.g. 8 MiB), resuming after network loss or reboot.
- **Sharing**: an `anyone` / `reader` permission created on demand, revocable from Spool.
- **Quota**: read available space, warn before it fills up (the 15 GB free tier is shared with Gmail and Photos).
- **Known limitation**: a Drive link does not show an inline video player in Discord. For native embeds, prefer an S3/R2 backend (direct `.mp4` link) or the future `spool-share`.

### 2.2 Cloudflare R2 / S3 in detail

- Ideal for **sharing**: a direct link to an `.mp4` embeds as a player in Discord, X, etc.
- R2 has **no egress fees**, making it cheap for widely shared clips.
- Two modes: private bucket + presigned URL (expires) or public bucket/domain (permanent).

## 3. Remote layout

Identical to the local layout, under a configurable prefix:

```
<root>/Spool/
└── <Game>/
    └── <YYYY-MM>/
        ├── <timestamp>_<game>.mp4
        ├── <timestamp>_<game>.spool.json
        └── <timestamp>_<game>.jpg
```

File names are normalized (forbidden characters replaced, bounded length) to be valid on every backend and file system.

## 4. Sync engine

```mermaid
stateDiagram-v2
    [*] --> Local: clip saved
    Local --> Queued: an upload rule matches
    Queued --> Uploading: conditions OK (not in game, network available)
    Uploading --> Queued: network failure (retry with backoff)
    Uploading --> Synced: upload + verification OK
    Synced --> RemoteOnly: local retention expired
    RemoteOnly --> Synced: on-demand re-download
    Uploading --> Failed: permanent failure (quota, auth)
    Failed --> Queued: user action
```

- **Persistent queue** in SQLite: survives daemon and PC restarts.
- **Retry** with exponential backoff and jitter; transient errors (network, 5xx, 429, a local file locked for a moment) are distinguished from permanent ones (full quota, revoked token, local file gone).
- **Verification**: size comparison and, when the backend allows it, hash comparison (Drive MD5, S3 ETag) with the local hash.
- **Bandwidth**: configurable limit, and *automatic pause* while a game is in the foreground.
- **Concurrency**: configurable number of parallel uploads (default: 1, to avoid saturating the uplink).
- **Multiple destinations** (P4): a clip can be replicated to several backends.

## 5. Rules and retention

Example rules (global or per game):

```toml
[[storage.rules]]
name = "Favorites to Drive"
when = { favorite = true }
upload_to = ["gdrive-personal"]

[[storage.rules]]
name = "All CS2 to the NAS"
when = { game = "Counter-Strike 2" }
upload_to = ["nas-webdav"]

[retention.local]
delete_after_days = 30        # non-favorite clips
keep_favorites = true
only_if_synced = true         # never delete a clip that exists nowhere else
max_size_gb = 100             # local disk quota
```

Safeguard: **a clip is never deleted locally unless it has a verified remote copy**, except on explicit user action. Every limit is off by default, and `only_if_synced = false` is that explicit action: until phase 3 uploads clips, retention (LIB-07) deletes nothing without it. Retention deletes a clip and its sidecar for good, not to the Recycle Bin, which would not free the space; age goes first, then the oldest clips over `max_size_gb`, which never deletes the newest clip. It runs when spoold starts and after each saved clip.

## 6. Encryption (optional, P4 — STO-11)

- Enabled per backend via `encrypt = true` on `[[storage.backends]]` (or the lock toggle in **Settings → Storage**).
- Client-side streaming `age` encryption before upload (`EncryptedBackend` in `spool-storage`): clips, `.spool.json` sidecars and thumbnails are stored remotely with a `.age` suffix so they can also be decrypted outside Spool with `age -d -i recovery.txt`.
- Key stored in the OS keychain (`encryption:age`); newly generated keys use hybrid post-quantum `age` (`AGE-SECRET-KEY-PQ-1…`), while import also accepts classic X25519 keys (`AGE-SECRET-KEY-1…`). Managed via `spool storage key status | generate | export | import | delete` or **Settings → Storage**.
- Incompatible with public share links (by design): intended for private backups; `share_link` refuses encrypted backends.

## 7. Multi-PC

Two PCs configured on the same backend see the same clips: the remote library is scanned (via sidecars) and clips missing locally appear as "remote only", downloadable on demand.
