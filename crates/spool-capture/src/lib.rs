//! Video sources: the Windows.Graphics.Capture backend and a synthetic test
//! pattern. DXGI Desktop Duplication (CAP-03) comes next; the `VideoSource`
//! trait (`docs/architecture.md` §5) is settled once it has two GPU backends.

pub mod synthetic;
#[cfg(target_os = "windows")]
pub mod wgc;
