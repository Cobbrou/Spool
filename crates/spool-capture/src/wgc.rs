//! Windows.Graphics.Capture backend (CAP-01 monitor, CAP-02 window), from
//! phase 0 spike 1 (`tools/spike-wgc`).
//!
//! Pull model: the thread that encodes calls [`VideoSource::next_frame`] on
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

use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::core::{IInspectable, Interface, factory};

use crate::source::{CaptureError, Frame, Target, VideoSource, copy_into};

/// Buffers of the WGC frame pool. Phase 0: 4 buffers change nothing.
const POOL_BUFFERS: i32 = 2;
const FORMAT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;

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
        if !is_supported() {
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
        let time = frame.SystemRelativeTime()?.duration;
        copy_into(&self.device, &self.context, &mut self.frame, &surface, time)?;
        Ok(true)
    }
}

impl VideoSource for WgcSource {
    fn next_frame(&mut self, timeout: Duration) -> Result<Option<&Frame>, CaptureError> {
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
}

impl Drop for WgcSource {
    fn drop(&mut self) {
        let _ = self.item.RemoveClosed(self.closed_token);
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

/// Whether this Windows has Windows.Graphics.Capture.
pub fn is_supported() -> bool {
    GraphicsCaptureSession::IsSupported().unwrap_or(false)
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
        let device = spool_gpu::d3d11::create_device(0).unwrap();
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
}
