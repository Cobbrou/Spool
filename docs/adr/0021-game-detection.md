# ADR-0021 — Game detection: the last known game in the foreground, from the launchers' own lists

- **Status**: Accepted
- **Date**: 2026-12-14

## Context

GAME-01 names the game being played, so that clips land in `<folder>\<game>\` with the game in their sidecar instead of `Desktop`. It is the base of what follows in phase 2: following the game's window (CAP-04), the buffer only while gaming (BUF-08), per-game profiles (GAME-03). [ADR-0009](./0009-technology-stack.md) chose the sources: foreground-window events (`SetWinEventHook`) and process information; the libraries of Steam (`keyvalues-parser`), Epic (JSON manifests), GOG and Battle.net (registry); an open list of our own. No injection, no memory reading ([ADR-0006](./0006-no-injection.md)), and no polling ([performance.md](../performance.md)).

What is left to decide: how an executable is matched to a game, which game a clip belongs to when the user is not in the game at the moment of the hotkey, and where the Windows-only code lives.

## Options considered

1. **Matching.** By **install folder**: any executable under a game's install folder is that game — launchers give the folder, not always the executable, and a game often runs a binary other than the one launched (`FortniteLauncher.exe` starts `FortniteClient-Win64-Shipping.exe`); or by **executable name** — precise, but the launchers do not list the executables, and names collide (`Game.exe`, `javaw.exe`).
2. **Which game.** The **process in the foreground at the hotkey** — wrong after Alt-Tab to a chat to clip what just happened; or the **last known game to take the foreground, while its process runs** — right in that case, and it ends when the game closes.
3. **Where the Windows code lives.** In **`spool-games`, behind `#[cfg(target_os = "windows")]`**, as a backend crate — detection stays in one crate, as the architecture's layout puts it; or in `spool-platform`, which would carry Steam paths and launcher registry keys that are not desktop integration.

## Decision

- `spool-games` builds a `Catalog` of installed games: Steam's libraries (`libraryfolders.vdf`, then each `appmanifest_<id>.acf`: name, app ID, `steamapps\common\<installdir>`), Epic's `.item` manifests (`DisplayName`, `InstallLocation`), GOG's registry entries (`gameName`, `path`) and the uninstall entries published by Blizzard Entertainment for Battle.net (the launcher itself left out). An executable is the game installed in the deepest folder holding it, compared without case; failing that, a short list of executable names of our own covers the games no readable launcher list knows (League of Legends, VALORANT, Minecraft for Windows, Roblox…).
- A `games` thread follows `EVENT_SYSTEM_FOREGROUND` with an out-of-context `SetWinEventHook` on its own message loop. For the foreground window's process it opens a handle with `PROCESS_QUERY_LIMITED_INFORMATION` only, reads the executable's path and, for a game, keeps the handle to know when it ends. The game being played is the last game to take the foreground, while its process runs. An unknown process reads the launchers again, at most once a minute (under 0.1 s for 85 games here), so a game installed while Spool runs is found when it starts.
- Clips and screenshots go to `<folder>\<game name>\`, the name made a valid folder name (no `<>:"/\|?*`, no device name); their sidecar's `game` has the name, the executable and, from Steam, `steam_app_id`. Without a game, `Desktop` as before. `spool status` shows the game.
- `spool-games` is a backend crate: its Windows code lives behind `#[cfg(target_os = "windows")]`, the catalog and the launchers' file parsers are portable and tested on Linux.

## Consequences

- Install folders count every executable in them as the game: a game's own launcher or crash reporter in the foreground names clips after the game, which is right; a non-game app installed by Steam (Blender, Wallpaper Engine) is taken for a game. Adding and excluding programs by hand is GAME-02 and GAME-05.
- Games outside these launchers and the list (Xbox app, EA app, Ubisoft Connect, itch.io, standalone) are not detected yet: their clips stay in `Desktop`. The list grows with reports: a debug log names each unknown process that takes the foreground.
- Detection runs whatever is captured: `capture.window` still picks the captured window. Following the detected game's window is CAP-04.
- A process handle with the least access there is, held while the game runs: anti-cheats allow it, and it reads nothing of the game. Should one refuse it, that game is simply not detected.
