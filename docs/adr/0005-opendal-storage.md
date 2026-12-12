# ADR-0005 — Apache OpenDAL for external storage

- **Status**: Accepted
- **Date**: 2026-12-12

## Context

Spool must support many storage services (Google Drive, S3 and compatibles, WebDAV, OneDrive, Dropbox, SFTP…) with robust uploads. Writing and maintaining each client by hand is expensive.

## Options considered

1. **Hand-written clients** for each service — full control; huge maintenance surface.
2. **rclone as a subprocess** — very complete; external Go dependency, less clean integration and distribution.
3. **Apache OpenDAL** — Rust crate, unified API, supports most targeted services, active Apache Foundation project.

## Decision

OpenDAL behind our `StorageBackend` trait. Features outside OpenDAL's scope (share links, quota, interactive OAuth) are implemented per backend in `spool-storage`.

## Consequences

- Adding backends already covered by OpenDAL is nearly free.
- Each backend must be checked for: resumable uploads, large files, error and rate-limit handling.
- If an OpenDAL backend is insufficient (e.g. Drive resumable upload), we write a dedicated implementation behind the same trait.
