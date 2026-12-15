//! GPU device and colour conversion (`docs/architecture.md` §2.1).
//!
//! D3D11 on Windows (SDR BGRA → NV12, HDR FP16 → P010, and HDR → SDR
//! tone-mapping); Linux comes in phase 5.

#[cfg(target_os = "windows")]
pub mod adapters;
#[cfg(target_os = "windows")]
pub mod d3d11;
#[cfg(target_os = "windows")]
pub mod decode;
#[cfg(target_os = "windows")]
pub mod screenshot;
#[cfg(target_os = "windows")]
pub mod thumbnail;
pub mod tonemap;
