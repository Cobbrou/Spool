//! What the GPU video sources share: the [`VideoSource`] trait, the frame
//! they hand out, their errors, and [`open`], which picks the backend.

use std::time::Duration;

use thiserror::Error;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_TEXTURE2D_DESC, ID3D11Device,
    ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
use windows::Win32::Graphics::Dxgi::{DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET};
use windows::Win32::Graphics::Gdi::HMONITOR;

use crate::dxgi::DxgiSource;
use crate::wgc::WgcSource;

#[derive(Debug, Error)]
pub enum CaptureError {
    #[error(
        "screen capture is not supported on this system: Spool needs Windows 10 version 2004 or later"
    )]
    Unsupported,
    #[error("the captured window or monitor was closed")]
    Closed,
    #[error("the GPU device was removed or reset")]
    DeviceLost,
    #[error(
        "DXGI Desktop Duplication cannot capture the main monitor from this GPU: set `adapter` to the GPU the monitor is plugged into (usually 0 on a laptop)"
    )]
    NoOutput,
    #[error(
        "DXGI Desktop Duplication only captures whole monitors: unset capture `window` or set capture `backend` to \"auto\""
    )]
    DxgiWindow,
    #[error("screen capture failed: {0}")]
    Windows(#[from] windows::core::Error),
}

/// What to capture.
#[derive(Clone, Copy, Debug)]
pub enum Target {
    PrimaryMonitor,
    /// A specific monitor handle (CAP-09).
    Monitor(HMONITOR),
    /// A game in independent flip bypasses the compositor: monitor capture
    /// misses it, window capture does not (phase 0, spike 2).
    Window(HWND),
}

// SAFETY: a window handle is an opaque identifier, usable from any thread;
// CreateForWindow validates it, so a stale one fails cleanly.
unsafe impl Send for Target {}

/// How to capture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Backend {
    /// Windows.Graphics.Capture; DXGI Desktop Duplication for a monitor when
    /// WGC is unavailable.
    #[default]
    Auto,
    Wgc,
    /// Monitors only.
    Dxgi,
}

/// The newest captured frame.
#[derive(Debug)]
pub struct Frame {
    /// Captured texture owned by the source (`B8G8R8A8_UNORM` in SDR or
    /// `R16G16B16A16_FLOAT` in HDR), bindable as a video processor input
    /// (render target + shader resource). Overwritten by the next
    /// [`VideoSource::next_frame`] that finds a new frame; recreated (a new
    /// pointer) when the captured size or format changes.
    pub texture: ID3D11Texture2D,
    pub format: DXGI_FORMAT,
    pub width: u32,
    pub height: u32,
    /// Capture time of the frame, in 100 ns units of QPC: the clock of
    /// WASAPI timestamps too.
    pub time_100ns: i64,
}

/// A running capture on the D3D11 device it was opened on. Its frames are
/// copied with the device's immediate context: call it from one thread.
pub trait VideoSource {
    /// The newest frame captured since the last call, waiting up to `timeout`
    /// for one; `None` if none came. Older pending frames are dropped.
    fn next_frame(&mut self, timeout: Duration) -> Result<Option<&Frame>, CaptureError>;
}

/// Starts capturing `target` with `backend` on `device`.
/// `min_update_interval`: see [`WgcSource::new`] (DXGI ignores it).
/// `cursor`: include the mouse cursor (CAP-08; DXGI does not draw it).
/// `hdr`: capture linear scRGB FP16 via WGC (CAP-06; DXGI falls back to SDR).
pub fn open(
    device: &ID3D11Device,
    target: Target,
    backend: Backend,
    min_update_interval: Option<Duration>,
    cursor: bool,
    hdr: bool,
) -> Result<Box<dyn VideoSource>, CaptureError> {
    let wgc = || {
        let source = WgcSource::new(device, target, min_update_interval, cursor, hdr)?;
        if hdr {
            tracing::info!("capture: Windows.Graphics.Capture (HDR FP16)");
        } else {
            tracing::info!("capture: Windows.Graphics.Capture");
        }
        Ok::<_, CaptureError>(source)
    };
    let dxgi = |monitor: Option<HMONITOR>| {
        if cursor {
            tracing::warn!("DXGI Desktop Duplication does not capture the mouse cursor");
        }
        if hdr {
            tracing::warn!("DXGI Desktop Duplication does not capture HDR FP16; capturing SDR");
        }
        let source = DxgiSource::new(device, monitor)?;
        tracing::info!("capture: DXGI Desktop Duplication");
        Ok::<_, CaptureError>(source)
    };
    Ok(match (backend, target) {
        (Backend::Dxgi, Target::Window(_)) => return Err(CaptureError::DxgiWindow),
        (Backend::Dxgi, Target::PrimaryMonitor) => Box::new(dxgi(None)?),
        (Backend::Dxgi, Target::Monitor(hmon)) => Box::new(dxgi(Some(hmon))?),
        (Backend::Wgc, _) | (Backend::Auto, Target::Window(_)) => Box::new(wgc()?),
        // CAP-03 / CAP-09.
        (Backend::Auto, Target::PrimaryMonitor) => match wgc() {
            Ok(source) => Box::new(source),
            Err(e) => {
                tracing::warn!(
                    "Windows.Graphics.Capture unavailable ({e}): falling back to DXGI Desktop Duplication"
                );
                Box::new(dxgi(None)?)
            }
        },
        (Backend::Auto, Target::Monitor(hmon)) => match wgc() {
            Ok(source) => Box::new(source),
            Err(e) => {
                tracing::warn!(
                    "Windows.Graphics.Capture unavailable ({e}): falling back to DXGI Desktop Duplication"
                );
                Box::new(dxgi(Some(hmon))?)
            }
        },
    })
}

/// Copies `surface` into the texture of `frame`, created on `device` at the
/// first call and again when the size changes. GPU-to-GPU, no allocation
/// otherwise.
pub(crate) fn copy_into(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    frame: &mut Option<Frame>,
    surface: &ID3D11Texture2D,
    time_100ns: i64,
) -> Result<(), CaptureError> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: valid texture and out-pointer.
    unsafe { surface.GetDesc(&mut desc) };

    let reuse = matches!(
        frame,
        Some(f) if (f.width, f.height, f.format) == (desc.Width, desc.Height, desc.Format)
    );
    if !reuse {
        let own = D3D11_TEXTURE2D_DESC {
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            MiscFlags: 0,
            CPUAccessFlags: 0,
            ..desc
        };
        let mut texture = None;
        // SAFETY: valid descriptor and out-pointer.
        unsafe { device.CreateTexture2D(&own, None, Some(&mut texture))? };
        *frame = texture.map(|texture| Frame {
            texture,
            format: desc.Format,
            width: desc.Width,
            height: desc.Height,
            time_100ns: 0,
        });
    }
    let Some(own) = frame else {
        return Err(windows::core::Error::empty().into());
    };
    // SAFETY: same size and format, both on our device: a GPU-to-GPU copy.
    unsafe { context.CopyResource(&own.texture, surface) };
    own.time_100ns = time_100ns;
    Ok(())
}

/// Maps DXGI device-removed/reset errors to [`CaptureError::DeviceLost`].
pub(crate) fn map_windows_error(e: windows::core::Error) -> CaptureError {
    let code = e.code();
    if code == DXGI_ERROR_DEVICE_REMOVED || code == DXGI_ERROR_DEVICE_RESET {
        CaptureError::DeviceLost
    } else {
        CaptureError::Windows(e)
    }
}
