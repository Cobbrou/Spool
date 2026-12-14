//! Video sources: the [`VideoSource`] backends, Windows.Graphics.Capture
//! (monitor or game window) and DXGI Desktop Duplication (monitor), and a
//! synthetic test pattern.

#[cfg(target_os = "windows")]
pub mod dxgi;
#[cfg(target_os = "windows")]
mod source;
pub mod synthetic;
#[cfg(target_os = "windows")]
pub mod wgc;
#[cfg(target_os = "windows")]
mod window;

#[cfg(target_os = "windows")]
pub use source::{Backend, CaptureError, Frame, Target, VideoSource, open};
#[cfg(target_os = "windows")]
pub use window::{find_monitor, find_window, monitor_name_of_window, monitor_of_window};
