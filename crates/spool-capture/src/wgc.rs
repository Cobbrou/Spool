//! Windows.Graphics.Capture backend (CAP-01 monitor, CAP-02 window), from
//! phase 0 spike 1 (`tools/spike-wgc`).
//!
//! Pull model: the thread that encodes calls [`WgcSource::next_frame`] on
//! every tick. It takes the newest frame WGC delivered, copies it GPU-to-GPU
//! into a texture the source owns (the frame pool buffer goes straight back to
//! WGC) and returns it. No CPU readback, no allocation once the texture exists,
//! and the copy runs on the caller's thread, so the immediate context is only
//! ever used from that thread.
//!
//! WGC only delivers a frame when the captured content changes; a
//! constant-frame-rate encoder reuses the last texture in between.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::time::{Duration, Instant};

use thiserror::Error;
use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{HMODULE, HWND, POINT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11CreateDevice,
    ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIDevice, IDXGIFactory1};
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::core::{IInspectable, Interface, factory};

/// Buffers of the WGC frame pool. Phase 0: 4 buffers change nothing.
const POOL_BUFFERS: i32 = 2;
const FORMAT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;

#[derive(Debug, Error)]
pub enum CaptureError {
    #[error(
        "screen capture is not supported on this system: Spool needs Windows 10 version 2004 or later"
    )]
    Unsupported,
    #[error("no graphics adapter at index {0}: check the `adapter` setting")]
    NoAdapter(u32),
    #[error("the captured window or monitor was closed")]
    Closed,
    #[error("screen capture failed: {0}")]
    Windows(#[from] windows::core::Error),
}

/// What to capture.
#[derive(Clone, Copy, Debug)]
pub enum Target {
    PrimaryMonitor,
    /// A game in independent flip bypasses the compositor: monitor capture
    /// misses it, window capture does not (phase 0, spike 2).
    Window(HWND),
}

/// The newest captured frame.
#[derive(Debug)]
pub struct Frame {
    /// BGRA texture owned by the source, bindable as a video processor input
    /// (render target + shader resource). Overwritten by the next
    /// [`WgcSource::next_frame`] that finds a new frame; recreated (a new
    /// pointer) when the captured size changes.
    pub texture: ID3D11Texture2D,
    pub width: u32,
    pub height: u32,
    /// Composition time of the frame, in 100 ns units of QPC: the clock of
    /// WASAPI timestamps too.
    pub time_100ns: i64,
}

/// A D3D11 device on the adapter at `adapter` (DXGI enumeration order), with
/// the video support the encoder's NV12 conversion needs. Capture and encode
/// share it (ADR-0012: the GPU that renders the game).
pub fn create_device(adapter: u32) -> Result<ID3D11Device, CaptureError> {
    // SAFETY: plain DXGI factory creation and adapter enumeration.
    let adapter_ref = unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
        factory
            .EnumAdapters1(adapter)
            .map_err(|_| CaptureError::NoAdapter(adapter))?
    };
    let mut device = None;
    // SAFETY: the adapter is valid; the out-pointer lives for the call.
    unsafe {
        D3D11CreateDevice(
            &adapter_ref,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )?;
    }
    // A successful D3D11CreateDevice with a device out-pointer sets it.
    device.ok_or_else(|| windows::core::Error::empty().into())
}

/// A running WGC capture session.
pub struct WgcSource {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    rt_device: IDirect3DDevice,
    item: GraphicsCaptureItem,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    pool_size: SizeInt32,
    closed_token: i64,
    closed: Arc<AtomicBool>,
    /// Woken by FrameArrived and by Closed; one pending signal is enough.
    arrived: Receiver<()>,
    frame: Option<Frame>,
}

impl WgcSource {
    /// Starts capturing `target` on `device`. `min_update_interval` lowers or
    /// raises WGC's frame rate ceiling (default 16 ms, snapped to the refresh
    /// grid); every captured frame costs the game FPS (phase 0), so it should
    /// follow the encoding rate. Ignored before Windows 11 24H2.
    pub fn new(
        device: &ID3D11Device,
        target: Target,
        min_update_interval: Option<Duration>,
    ) -> Result<Self, CaptureError> {
        // SAFETY: no preconditions. Fails harmlessly (S_FALSE or
        // RPC_E_CHANGED_MODE) if this thread is already initialized.
        let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
        if !GraphicsCaptureSession::IsSupported().unwrap_or(false) {
            return Err(CaptureError::Unsupported);
        }

        // SAFETY: wraps our DXGI device into a WinRT IDirect3DDevice.
        let rt_device: IDirect3DDevice =
            unsafe { CreateDirect3D11DeviceFromDXGIDevice(&device.cast::<IDXGIDevice>()?)? }
                .cast()?;
        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        let item: GraphicsCaptureItem = match target {
            // SAFETY: CreateForWindow validates the handle and fails on a bad one.
            Target::Window(hwnd) => unsafe { interop.CreateForWindow(hwnd)? },
            // SAFETY: MonitorFromPoint with DEFAULTTOPRIMARY always returns a monitor.
            Target::PrimaryMonitor => unsafe {
                interop.CreateForMonitor(MonitorFromPoint(
                    POINT { x: 0, y: 0 },
                    MONITOR_DEFAULTTOPRIMARY,
                ))?
            },
        };

        let (signal, arrived) = sync_channel(1);
        let closed = Arc::new(AtomicBool::new(false));
        let closed_token = item.Closed(
            &TypedEventHandler::<GraphicsCaptureItem, IInspectable>::new({
                let (closed, signal) = (Arc::clone(&closed), signal.clone());
                move |_, _| {
                    closed.store(true, Ordering::Release);
                    wake(&signal);
                    Ok(())
                }
            }),
        )?;

        let pool_size = item.Size()?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &rt_device,
            FORMAT,
            POOL_BUFFERS,
            pool_size,
        )?;
        pool.FrameArrived(
            &TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(move |_, _| {
                wake(&signal);
                Ok(())
            }),
        )?;
        let session = pool.CreateCaptureSession(&item)?;
        // Windows 11 only: older builds keep the cursor and the yellow border.
        let _ = session.SetIsCursorCaptureEnabled(false);
        let _ = session.SetIsBorderRequired(false);
        if let Some(interval) = min_update_interval {
            let duration = i64::try_from(interval.as_nanos() / 100).unwrap_or(i64::MAX);
            if let Err(e) = session.SetMinUpdateInterval(TimeSpan { duration }) {
                tracing::warn!("capture rate left to Windows (needs Windows 11 24H2): {e}");
            }
        }
        session.StartCapture()?;

        Ok(Self {
            // SAFETY: plain getter on a valid device.
            context: unsafe { device.GetImmediateContext()? },
            device: device.clone(),
            rt_device,
            item,
            pool,
            session,
            pool_size,
            closed_token,
            closed,
            arrived,
            frame: None,
        })
    }

    /// The newest frame captured since the last call, waiting up to `timeout`
    /// for one; `None` if none came. Older pending frames are dropped.
    pub fn next_frame(&mut self, timeout: Duration) -> Result<Option<&Frame>, CaptureError> {
        let deadline = Instant::now() + timeout;
        loop {
            if self.closed.load(Ordering::Acquire) {
                return Err(CaptureError::Closed);
            }
            let mut newest = None;
            while let Some(frame) = self.try_next()? {
                if let Some(older) = newest.replace(frame) {
                    older.Close()?;
                }
            }
            if let Some(frame) = newest {
                let copied = self.copy(&frame);
                frame.Close()?;
                if copied? {
                    return Ok(self.frame.as_ref());
                }
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() || self.arrived.recv_timeout(left).is_err() {
                return Ok(None);
            }
        }
    }

    fn try_next(&self) -> Result<Option<Direct3D11CaptureFrame>, CaptureError> {
        match self.pool.TryGetNextFrame() {
            Ok(frame) => Ok(Some(frame)),
            // An empty pool returns null, which windows-rs maps to an error
            // with a success code.
            Err(e) if e.code().is_ok() => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Copies `frame` into our texture; false if it was dropped because the
    /// captured size changed (the pool is recreated at the new size).
    fn copy(&mut self, frame: &Direct3D11CaptureFrame) -> Result<bool, CaptureError> {
        let size = frame.ContentSize()?;
        if size != self.pool_size {
            self.pool
                .Recreate(&self.rt_device, FORMAT, POOL_BUFFERS, size)?;
            self.pool_size = size;
            return Ok(false);
        }
        let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
        // SAFETY: the surface of a D3D11 frame pool is an ID3D11Texture2D.
        let surface: ID3D11Texture2D = unsafe { access.GetInterface()? };
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: valid texture and out-pointer.
        unsafe { surface.GetDesc(&mut desc) };

        let reuse =
            matches!(&self.frame, Some(f) if (f.width, f.height) == (desc.Width, desc.Height));
        if !reuse {
            let own = D3D11_TEXTURE2D_DESC {
                BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                MiscFlags: 0,
                CPUAccessFlags: 0,
                ..desc
            };
            let mut texture = None;
            // SAFETY: valid descriptor and out-pointer.
            unsafe {
                self.device
                    .CreateTexture2D(&own, None, Some(&mut texture))?
            };
            self.frame = texture.map(|texture| Frame {
                texture,
                width: desc.Width,
                height: desc.Height,
                time_100ns: 0,
            });
        }
        let Some(own) = &mut self.frame else {
            return Err(windows::core::Error::empty().into());
        };
        // SAFETY: same size and format, both on our device: a GPU-to-GPU copy.
        unsafe { self.context.CopyResource(&own.texture, &surface) };
        own.time_100ns = frame.SystemRelativeTime()?.duration;
        Ok(true)
    }
}

impl Drop for WgcSource {
    fn drop(&mut self) {
        let _ = self.item.RemoveClosed(self.closed_token);
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

fn wake(signal: &SyncSender<()>) {
    // Full: a wake-up is already pending. Disconnected: the source is gone.
    let _ = signal.try_send(());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "needs a GPU and an interactive desktop session"]
    fn captures_the_primary_monitor() {
        let device = create_device(0).unwrap();
        let mut source = WgcSource::new(&device, Target::PrimaryMonitor, None).unwrap();
        // WGC delivers the current content right after the start.
        let frame = source.next_frame(Duration::from_secs(2)).unwrap().unwrap();
        assert!(frame.width > 0 && frame.height > 0);
        assert!(frame.time_100ns > 0);
        let texture = frame.texture.clone();
        // An unchanged desktop delivers little or nothing more: the zero
        // timeout returns at once, and our texture stays the same.
        let start = Instant::now();
        let again = source.next_frame(Duration::ZERO).unwrap();
        assert!(start.elapsed() < Duration::from_millis(50));
        if let Some(frame) = again {
            assert_eq!(frame.texture, texture);
        }
    }

    #[test]
    fn rejects_a_missing_adapter() {
        assert!(matches!(
            create_device(u32::MAX),
            Err(CaptureError::NoAdapter(u32::MAX))
        ));
    }
}
