# Open questions

Decisions still to be made. Every settled question becomes an ADR (see [adr/](./adr/README.md)) and moves to the "Resolved" section.

## Open

| # | Question | Options | Current recommendation | Blocks |
|---|---|---|---|---|
| Q9 | **Name and trademark** | "Spool" · something else | Check availability (trademark, domain, crates.io, winget) | Public `v0.1` |
| Q11 | **Funding code signing and the OAuth apps** | Donations · sponsors · nothing at first | Unsigned winget/Scoop distribution at first, signing before `v1.0` | Phase 4 |
| Q13 | **Opt-in diagnostics** | None ever · anonymous opt-in (crashes, hardware) | None for now; revisit after the public beta, opt-in only | Phase 2 |
| Q17 | **FPS budget on hybrid laptops whose display is driven by the integrated GPU** | Same < 2 % budget · a separate, documented budget for this setup · recommend the dedicated-GPU (MUX) mode where the laptop has one | Budgets apply to the reference setup (display on the dedicated GPU); document the hybrid cost (~6–8 % at 60 captured frames/s, from uncore contention Spool cannot remove, [bench-game](../tools/bench-game/README.md#findings)) and recommend MUX mode in the user guide | Public `v0.1` |

## Resolved

| # | Question | Decision | Record |
|---|---|---|---|
| Q1 | Project license | GPL-3.0-or-later | [ADR-0007](./adr/0007-gpl-3-license.md) |
| Q2 | Priority platform | Windows first; portable crates and Linux CI from the start | [ADR-0008](./adr/0008-windows-first.md) |
| Q3 | UI framework | Tauri 2 | [ADR-0003](./adr/0003-tauri-ui.md) |
| Q4 | Web frontend | Svelte 5 + TypeScript + Vite | [ADR-0009](./adr/0009-technology-stack.md) |
| Q5 | FFmpeg or native SDKs | FFmpeg first | [ADR-0004](./adr/0004-ffmpeg-first-encoding.md) |
| Q6 | Default audio codec | AAC in MP4, Opus optional | [ADR-0009](./adr/0009-technology-stack.md) |
| Q7 | `panic` strategy in the daemon | `unwind` | [ADR-0009](./adr/0009-technology-stack.md) |
| Q8 | Known-games database | Installed launcher libraries (Steam, Epic, GOG, Battle.net) + our own open list | [ADR-0009](./adr/0009-technology-stack.md) |
| Q10 | Telemetry | None (see Q13 for opt-in diagnostics later) | [ADR-0009](./adr/0009-technology-stack.md) |
| Q12 | Language | Everything in English: code, comments, commits, documentation; UI translated (EN + FR) | [ADR-0009](./adr/0009-technology-stack.md) |
| Q14 | Versioning and release process | SemVer tags following the roadmap phases, GitHub Releases created by a tag-driven workflow, notes from Conventional Commits (git-cliff) | [ADR-0010](./adr/0010-versioning-and-releases.md) |
| Q15 | Update checks and privacy | GitHub Releases manifest; automatic check opt-in, manual check always available; signed in-app install from the UI | [ADR-0011](./adr/0011-update-delivery.md) |
| Q16 | GPU for capture and encoding on hybrid (laptop) systems | The GPU that renders the game (dedicated GPU); the integrated GPU encoder is only a fallback | [ADR-0012](./adr/0012-capture-and-encode-on-the-game-gpu.md) |
