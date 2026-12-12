# ADR-0004 — Encode through FFmpeg first, native SDKs later

- **Status**: Accepted (spike 2 in phase 0 confirms zero-copy)
- **Date**: 2026-12-12

## Context

We need hardware encoding on NVIDIA, AMD and Intel (and later VAAPI/Vulkan on Linux), zero-copy from GPU textures, then muxing to MP4/MKV.

## Options considered

1. **Native SDKs** (NVENC SDK, AMF, oneVPL) — maximum control; three integrations (plus Linux) to write and maintain.
2. **Media Foundation** — native Windows, generic; quality and control vary by driver, not portable.
3. **FFmpeg (libavcodec/libavformat)** — covers every hardware encoder, handles D3D11/Vulkan/VAAPI `hwframes` zero-copy, plus muxing and decoding (thumbnails, export); a large C dependency.

## Decision

FFmpeg first, through the `rsmpeg` bindings, **dynamically linked**. Since the project is GPL-3.0 (ADR-0007), we ship a GPL build of FFmpeg including x264 as the software H.264 fallback, plus SVT-AV1 and libopus. Encoders sit behind the `VideoEncoder` trait so native backends can be added later if a benchmark shows a significant gain.

## Consequences

- Much faster time to market; one code path for every vendor.
- FFmpeg DLLs must be shipped, with their license notices and corresponding source.
- FFmpeg upgrades must be tested against the hardware matrix.
