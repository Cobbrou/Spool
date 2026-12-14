# spool-app

The Spool window (Tauri 2 + Svelte 5, [ADR-0003](../../docs/adr/0003-tauri-ui.md)): the clip library with its thumbnails (LIB-03), the player (LIB-04, [ADR-0019](../../docs/adr/0019-player.md)) lossless trims (EDT-01, [ADR-0020](../../docs/adr/0020-lossless-trim.md)) and copies to the clipboard (SHR-01). It reads the index and the thumbnails that `spoold` keeps and plays the clips in the webview; the only files it writes are trims, with their sidecar and index row. Settings and the first-run wizard come next (phase 2).

It sits outside the Cargo workspace: Tauri needs the built frontend (`dist/`) to compile. CI checks it in its own job. Trims link FFmpeg through `spool-mux`: run `tools\fetch-ffmpeg.ps1` once, as for the workspace.

Needs Node.js and pnpm (`corepack enable pnpm`):

```powershell
cd apps\spool-app
pnpm install
pnpm test                 # Vitest: formatting, every locale has every message
pnpm tauri dev            # the window, reloaded on each change
pnpm tauri build --debug  # src-tauri\target\debug\spool-app.exe (no installer yet): copy .ffmpeg\bin\*.dll next to it
```

The strings are in [`locales/<lang>/app.ftl`](../../locales/).
