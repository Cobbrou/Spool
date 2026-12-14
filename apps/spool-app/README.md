# spool-app

The Spool window (Tauri 2 + Svelte 5, [ADR-0003](../../docs/adr/0003-tauri-ui.md)): the clip library with its thumbnails (LIB-03) and the player (LIB-04, [ADR-0019](../../docs/adr/0019-player.md)). It reads the index and the thumbnails that `spoold` keeps, and plays the clips in the webview; it writes nothing. Settings and the first-run wizard come next (phase 2).

It sits outside the Cargo workspace: Tauri needs the built frontend (`dist/`) to compile. CI checks it in its own job.

Needs Node.js and pnpm (`corepack enable pnpm`):

```powershell
cd apps\spool-app
pnpm install
pnpm test                 # Vitest: formatting, every locale has every message
pnpm tauri dev            # the window, reloaded on each change
pnpm tauri build --debug  # src-tauri\target\debug\spool-app.exe (no installer yet)
```

The strings are in [`locales/<lang>/app.ftl`](../../locales/).
