# Glossary

| Term | Definition |
|---|---|
| **Replay buffer** / **Instant Replay** | Continuous in-memory recording of the last N seconds; you "save" after the fact. |
| **Clip** | Short video file extracted from the buffer or a recording. Immutable once written. |
| **Sidecar** | `*.spool.json` file next to a clip, holding its metadata. Portable source of truth. |
| **GOP** (*Group of Pictures*) | Sequence of frames starting with a keyframe. Without re-encoding, you can only cut at the start of a GOP. |
| **Keyframe** / **IDR** | Frame encoded independently of others; a valid entry point for playback and cutting. |
| **Mux / remux** | Put encoded streams (video, audio) into a container (MP4, MKV); remuxing = changing container without re-encoding. |
| **Zero-copy** | Frames stay in GPU memory from capture to encoder, never copied to CPU RAM. |
| **WGC** | Windows.Graphics.Capture, Windows 10+'s official screen/window capture API. |
| **DXGI Desktop Duplication** | Older Windows screen capture API, used as a fallback. |
| **NVENC / AMF / QSV** | Hardware video encoders from NVIDIA, AMD and Intel. |
| **VAAPI / Vulkan Video** | Hardware video acceleration APIs on Linux. |
| **WASAPI** | Windows audio API; *loopback* mode captures what a device plays. |
| **Process loopback** | WASAPI capture of a single process's audio (Windows 10 2004+). |
| **PipeWire** | Linux multimedia server (audio + video), used for capture under Wayland. |
| **MMCSS** | Multimedia Class Scheduler Service: Windows thread priorities for multimedia. |
| **HDR / P010** | High dynamic range; P010 is the 10-bit pixel format used for HDR encoding. |
| **Tone-mapping** | Converting an HDR image to SDR while preserving its look as well as possible. |
| **CBR / VBR / CQP** | Rate-control modes: constant bitrate, variable bitrate, constant quantizer. |
| **BYO storage** | *Bring Your Own Storage*: users provide their own storage space. |
| **OpenDAL** | Apache library offering unified access to many storage services. |
| **PKCE** | OAuth 2 extension that secures the authorization flow of public (desktop, mobile) apps. |
| **GSI** | *Game State Integration*: Valve's official API (CS2, Dota 2) that sends game state to a local application. |
| **ADR** | *Architecture Decision Record*: a short document recording an architecture decision and its rationale. |
| **Spike** | Throwaway prototype meant to remove a technical uncertainty. |
