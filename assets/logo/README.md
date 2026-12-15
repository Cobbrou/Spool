# Logo

The Spool logo, in PNG at 16, 32, 64, 128, 256 and 512 px.

`spool.ico` packs the 16–256 px images. It is the icon of `spool-app.exe`
(through `tauri.conf.json`), of `spoold.exe` and `spool.exe` (embedded by
`apps/spoold/build.rs`, the tray loads it from there) and of the installer
(`tools/installer.nsi`). The installer also ships the 256 px image as
`spool.png`, the icon of Spool's notifications. The app's sidebar shows the
64 px image.

After changing the PNG files, run `.\tools\make-icon.ps1` to rebuild
`spool.ico`.
