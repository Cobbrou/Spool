# ADR-0007 — GPL-3.0-or-later license

- **Status**: Accepted
- **Date**: 2026-12-12

## Context

Spool is meant to be free software that users can trust: no hidden telemetry, no lock-in. We want to prevent a closed-source fork from taking the work and turning it into exactly the kind of product Spool is an alternative to.

## Options considered

1. **MIT / Apache-2.0** — maximum adoption, but allows closed forks.
2. **MPL-2.0** — file-level copyleft; weaker protection.
3. **GPL-3.0** — strong copyleft: every distributed derivative must stay free; compatible with FFmpeg's GPL build, x264 (GPL-2.0-or-later) and Apache-2.0 / MIT dependencies.

## Decision

The project is licensed under **GPL-3.0-or-later**. The full text is in [`LICENSE`](../../LICENSE). Every crate declares `license = "GPL-3.0-or-later"`.

## Consequences

- Derivatives that are distributed must publish their source under the GPL.
- We can use the GPL build of FFmpeg (x264 for software H.264) without extra constraints.
- `cargo deny` only allows GPL-3.0-compatible licenses (MIT, Apache-2.0, BSD, ISC, Zlib, MPL-2.0, LGPL, GPL-2.0-or-later, GPL-3.0…); GPL-2.0-only code is not allowed, because it is incompatible with GPL-3.0.
- Every release ships license notices for bundled components and makes the corresponding source available.
- A future plugin SDK will need a clear statement on plugin licensing (WASM plugins communicating through a defined interface) — to be addressed in phase 8.
