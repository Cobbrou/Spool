# ADR-0016 — Clip sidecars as the source of truth, SQLite as their index

- **Status**: Accepted
- **Date**: 2026-12-14

## Context

Phase 2 builds the library (LIB-01 → LIB-07): sorting, filtering and tagging thousands of clips, on a UI that must stay smooth with 5,000 of them. Phase 3 then syncs clips to backends that Spool does not control, and two PCs must see the same library ([storage.md](../storage.md)). What Spool knows about a clip (game, date, tracks, tags, favorite) therefore has to live somewhere that travels with the clip, yet be queryable fast.

## Options considered

1. **SQLite only**: fast queries, but the metadata is lost with the database and never reaches a backend; another PC sees bare MP4 files.
2. **Metadata inside the MP4** (`udta` atoms): travels with the clip, but every tag change rewrites a file of tens of MB, and a scan reads every clip.
3. **A JSON sidecar next to each clip, indexed by SQLite**: the sidecar travels with the clip and is cheap to rewrite; the index answers queries and can be thrown away.

## Decision

Option 3. Every clip `<name>.mp4` gets a `<name>.spool.json` sidecar, written atomically right after the clip ([architecture §7.3](../architecture.md#73-json-sidecar-portable-source-of-truth)). The sidecar is the source of truth. `library.db` (SQLite, WAL, `rusqlite_migration`) is a cache: one row per clip with the columns the library sorts and filters on, plus the whole sidecar. The daemon rebuilds it from the sidecars whenever it is empty, so deleting it repairs it.

- **Identity**: a ULID, generated when the clip is saved: unique across PCs, and sorted by time.
- **Format**: `schema` is 1. Readers ignore unknown fields and fields gain defaults, so adding one keeps the schema; anything else bumps it, and a reader refuses a schema newer than its own with a message asking to update Spool. Times are RFC 3339 in UTC.
- **Fields added with their feature**: `sha256` with phase 3 (a remote copy is verified against it before any local deletion), `markers` with game events, `hdr` with HDR capture, `steam_app_id` with game detection.

## Consequences

- A clip moved or deleted by hand leaves the index stale until the next rebuild; the rebuild skips a sidecar whose clip is gone. Watching the folder or reconciling at start comes with the library UI if it proves needed.
- A sidecar that fails to be written is logged; the clip itself is already saved (CLAUDE.md rule 2).
- Changing a sidecar field's meaning is a breaking change to a user-facing format ([ADR-0010](./0010-versioning-and-releases.md)).
