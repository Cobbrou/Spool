# spool-app

The Spool window (Tauri 2 + Svelte 5, [ADR-0003](../../docs/adr/0003-tauri-ui.md)):

- **Library** (LIB-01..06, LIB-09): sidebar navigation by media type, favorites, games and tags; instant search (`/`), sorting, hover video previews, and inline favorite toggles.
- **Player & Inspector** (LIB-04, [ADR-0019](../../docs/adr/0019-player.md), EDT-01, [ADR-0020](../../docs/adr/0020-lossless-trim.md), SHR-01): hardware-decoded `<video>` playback, keyboard shortcuts (`Space`, `←/→`, `I/O`, `F`, `Esc`), visual lossless trim bar, playback speed and audio track selectors, inline tag editor, copy to clipboard and open in folder.
- **Settings & First-Run Wizard** (UX-06): tabbed editor for `config.toml` (general, capture & video, audio & buffer, hotkeys & short clips, custom games & exclusions, storage & retention) and a 3-step onboarding wizard on first launch.
- **Signed In-App Updates** (UX-12, [ADR-0011](../../docs/adr/0011-update-delivery.md)): manual check and opt-in daily check, Ed25519 signature verification through `tauri-plugin-updater`, confirmation modal with download progress, and install-safety guards (blocked while a game runs, a recording is active, or on Scoop/portable builds).
- **Live Daemon Controls**: connects to `spoold` over IPC when running to show live status, detected game and quick capture actions (Save clip, Screenshot, Record).
- **Themes, i18n & Accessibility** (UX-08, UX-09, UX-13): System / Dark / Light themes, reactive English & French switching via Fluent (`locales/<lang>/app.ftl`), keyboard navigation and `prefers-reduced-motion` support.

It sits outside the Cargo workspace: Tauri needs the built frontend (`dist/`) to compile. CI checks it in its own job. Trims link FFmpeg through `spool-mux`: run `tools\fetch-ffmpeg.ps1` once, as for the workspace.

Needs Node.js and pnpm (`corepack enable pnpm`):

```powershell
cd apps\spool-app
pnpm install
pnpm test                 # Vitest: formatting, filter/sort logic, EN/FR locale parity
pnpm tauri dev            # the window, reloaded on each change
pnpm tauri build --debug  # src-tauri\target\debug\spool-app.exe (no installer yet): copy .ffmpeg\bin\*.dll next to it
```

The strings are in [`locales/<lang>/app.ftl`](../../locales/).
