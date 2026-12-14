# ADR-0015 — Build our own minimal FFmpeg

- **Status**: Accepted
- **Date**: 2026-12-14

## Context

Spool links FFmpeg dynamically and ships its DLLs ([ADR-0004](./0004-ffmpeg-first-encoding.md)). Until now `tools/fetch-ffmpeg.ps1` downloaded a BtbN "gpl-shared" autobuild, which raises two problems once installers are published ([ADR-0014](./0014-phase-1-nsis-installer.md)):

- **GPL obligations**: distributing those DLLs means providing their complete corresponding source. A BtbN build statically contains about sixty libraries, each at a pinned commit (x264, x265, libvpx, dav1d, aom, rav1e with its Rust crates, Vulkan, libplacebo…). Spool would have to collect and republish the source of every one of them, for every FFmpeg update.
- **Availability**: BtbN deletes its autobuilds after a while. The pinned archive would then disappear, breaking CI and the release workflow.

Spool only calls a small part of FFmpeg: the H.264 encoders (NVENC, AMF, QSV, x264), the AAC encoder, the MP4 muxer, and the D3D11 and QSV hardware contexts.

## Options considered

1. **Keep BtbN, mirror its binary and every source it is built from**: no build to maintain, but a few hundred MB of sources to collect from about sixty upstreams at each update, with no simple way to prove the list is complete. The DLLs stay around 100 MB, mostly code Spool never runs.
2. **FFmpeg from a package manager (vcpkg, MSYS2)**: built with their own feature sets and dependencies. The source obligation stays as wide, and the build follows their release cycle rather than ours.
3. **Our own minimal build**: a script that builds FFmpeg with only what Spool uses, from pinned source archives, and publishes the result and those archives.

## Decision

**Option 3.** [`tools/build-ffmpeg.sh`](../../tools/build-ffmpeg.sh) builds shared FFmpeg libraries in MSYS2 (UCRT64, GCC) from five pinned, checksummed archives:
- FFmpeg (`--enable-gpl`, GPL-2.0-or-later);
- x264 (GPL-2.0-or-later);
- the libvpl dispatcher for QSV (MIT);
- the NVENC and AMF headers (MIT).

`--disable-everything` turns everything off. The build then enables only the encoders, muxer, protocol and hardware contexts listed above, plus the MP4 demuxer and the H.264 and AAC parsers that the tests use to read clips back. libgcc, libstdc++ and winpthreads are linked statically, so the DLLs only depend on Windows and the UCRT.

The [`ffmpeg.yml`](../../.github/workflows/ffmpeg.yml) workflow, run by hand, builds and publishes two files as an `ffmpeg-<version>-spool<N>` pre-release of this repository:
- the DLLs, import libraries, headers and licenses, which `tools/fetch-ffmpeg.ps1` downloads for development, CI and releases;
- a `-source.tar` archive with the five source archives and the build script, which every Spool release attaches as the corresponding source of the FFmpeg it ships.

A feature that needs more of FFmpeg (decoding for thumbnails, HEVC, AV1, Opus…) adds it to the script, and its source to the archive, in the same change.

## Consequences

- The installer ships about 4 MB of FFmpeg instead of about 100 MB, and the corresponding source of every Spool release is complete and attached to it.
- No more dependency on third-party autobuilds: the build only needs the five upstream archives once, then lives in this repository's releases.
- Maintenance moves to us: updating FFmpeg means bumping the versions and checksums in the script, running the workflow, then pinning the new archives in `fetch-ffmpeg.ps1`. Each update is tested against the hardware matrix, as ADR-0004 requires.
- The FFmpeg pre-releases share the Releases page with Spool's. They are marked as pre-releases, so GitHub never serves them as the latest release that the update check reads (ADR-0011). Their tags (`ffmpeg-…`) are not versions: the phase 2 beta channel, which lists pre-releases, must only consider `v` tags.
- NVENC uses the oldest headers that FFmpeg 8.1 accepts (12.1), which keeps NVIDIA drivers from 531.61 on supported.
