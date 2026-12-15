# ADR-0023 — Exports: Media Foundation decodes, the capture's encoder re-encodes

- **Status**: Accepted
- **Date**: 2026-12-15

## Context

Exports (EDT-03, EDT-04) re-encode a clip to fit a size, such as Discord's 10 MB upload limit. Spool encodes but never decoded video until now: thumbnails already decode one frame with Media Foundation ([ADR-0018](./0018-thumbnails.md)), and our minimal FFmpeg ([ADR-0015](./0015-own-minimal-ffmpeg-build.md)) has no H.264 decoder and no scaler. Hardware H.264 encoders have no real two-pass mode.

## Options considered

1. **Add FFmpeg's H.264 decoder, `d3d11va` hwaccel and `swscale` to our build**: one library for everything, but a rebuild and a new FFmpeg release to publish, and frames scaled on the CPU unless a GPU filter is added too.
2. **Media Foundation's source reader**: decodes on the GPU (DXVA) and converts and scales there with its video processor, as thumbnails do. Its BGRA textures go to the capture's own `H264Encoder` on the same D3D11 device: the frames never leave the GPU. Windows only, like the rest of the capture.
3. **Media Foundation for the whole transcode (sink writer)**: no FFmpeg at all, but another encoder path to maintain beside ADR-0004's.

## Decision

**Option 2.** `spool-gpu::decode::FrameReader` reads a clip's frames as BGRA D3D11 textures of the size asked for; `spool-export` encodes them with `spool-encode`'s `H264Encoder` in VBR at the bitrate the size leaves once the audio, copied unchanged by `spool-mux`, has its share, at a lower resolution when the bitrate is too low for the source's. When the file still comes out too large, the video is encoded again at a bitrate lowered in proportion, three passes at most. An export is a new clip next to its source, `<name>_discord.mp4`, with a sidecar made from the source's, like a trim ([ADR-0020](./0020-lossless-trim.md)).

## Consequences

- No change to the FFmpeg build; an export of a 1080p60 clip runs in a few seconds on the GPU.
- Exports stay Windows-only until Linux gets a decoder (phase 5: VAAPI).
- The encoder's VBR may undershoot on static scenes: an export can come out well under its size. It never goes over it: a file still too large after three passes is removed and reported.
- The bits-per-pixel rule that picks the resolution is a rule of thumb for H.264; HEVC and AV1 (ENC-06, ENC-07) will need their own.
