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
use windows::Win32::Graphics::Gdi::{
    DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW, GetMonitorInfoW,
    MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MONITORINFOEXW, MonitorFromPoint, MonitorFromWindow,
};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::core::{IInspectable, Interface, PCWSTR, factory};

use crate::source::{CaptureError, Frame, Target, VideoSource, copy_into, map_windows_error};

/// Buffers of the WGC frame pool. Phase 0: 4 buffers change nothing.
const POOL_BUFFERS: i32 = 2;
const SDR_FORMAT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;
const HDR_FORMAT: DirectXPixelFormat = DirectXPixelFormat::R16G16B16A16Float;

/// A running WGC capture session.
pub struct WgcSource {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    rt_device: IDirect3DDevice,
    item: GraphicsCaptureItem,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    format: DirectXPixelFormat,
    pool_size: SizeInt32,
    closed_token: i64,
    arrived_token: i64,
    closed: Arc<AtomicBool>,
    /// Woken by FrameArrived and by Closed; one pending signal is enough.
    arrived: Receiver<()>,
    frame: Option<Frame>,
}

impl WgcSource {
    /// Starts capturing `target` on `device`. `min_update_interval` lowers or
    /// raises WGC's frame rate ceiling (default 16 ms, snapped to the refresh
    /// grid); every captured frame costs the game FPS (phase 0), so it should
    /// follow the encoding rate. Ignored before Windows 11 24H2. `cursor`
    /// controls whether the mouse pointer is included in the capture (CAP-08).
    /// `hdr` captures linear scRGB FP16 (`R16G16B16A16Float`, CAP-06) instead
    /// of 8-bit SDR BGRA.
    pub fn new(
        device: &ID3D11Device,
        target: Target,
        min_update_interval: Option<Duration>,
        cursor: bool,
        hdr: bool,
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
            // SAFETY: CreateForMonitor validates the monitor handle.
            Target::Monitor(hmon) => unsafe { interop.CreateForMonitor(hmon)? },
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

        let format = if hdr { HDR_FORMAT } else { SDR_FORMAT };
        let pool_size = item.Size()?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &rt_device,
            format,
            POOL_BUFFERS,
            pool_size,
        )?;
        let arrived_token = pool.FrameArrived(&TypedEventHandler::<
            Direct3D11CaptureFramePool,
            IInspectable,
        >::new(move |_, _| {
            wake(&signal);
            Ok(())
        }))?;
        let session = pool.CreateCaptureSession(&item)?;
        // Windows 10 2004+ (cursor, CAP-08) and Windows 11 (border): older
        // builds keep the cursor and the yellow border.
        if let Err(e) = session.SetIsCursorCaptureEnabled(cursor) {
            tracing::warn!("cursor capture option ignored by Windows: {e}");
        }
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
            format,
            pool_size,
            closed_token,
            arrived_token,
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
            Err(e) => Err(map_windows_error(e)),
        }
    }

    /// Copies `frame` into our texture and closes `frame`. Returns `false` if
    /// the frame was dropped because the window is minimized (`0×0`) or resized
    /// (in which case `frame` is closed before the pool is recreated at the new
    /// size).
    fn copy(&mut self, frame: Direct3D11CaptureFrame) -> Result<bool, CaptureError> {
        let size = frame.ContentSize()?;
        if size.Width <= 0 || size.Height <= 0 {
            frame.Close()?;
            return Ok(false);
        }
        if size != self.pool_size {
            frame.Close()?;
            self.pool
                .Recreate(&self.rt_device, self.format, POOL_BUFFERS, size)
                .map_err(map_windows_error)?;
            self.pool_size = size;
            return Ok(false);
        }
        let copied = (|| -> Result<(), CaptureError> {
            let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
            // SAFETY: the surface of a D3D11 frame pool is an ID3D11Texture2D.
            let surface: ID3D11Texture2D = unsafe { access.GetInterface()? };
            let time = frame.SystemRelativeTime()?.duration;
            copy_into(&self.device, &self.context, &mut self.frame, &surface, time)?;
            Ok(())
        })();
        frame.Close()?;
        copied?;
        Ok(true)
    }
}

impl VideoSource for WgcSource {
    fn next_frame(&mut self, timeout: Duration) -> Result<Option<&Frame>, CaptureError> {
        let deadline = (!timeout.is_zero()).then(|| Instant::now() + timeout);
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
            if let Some(frame) = newest
                && self.copy(frame)?
            {
                return Ok(self.frame.as_ref());
            }
            let Some(deadline) = deadline else {
                return Ok(None);
            };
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
        let _ = self.pool.RemoveFrameArrived(self.arrived_token);
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

/// The update interval at which WGC captures at least `fps` frames a second,
/// and no more than needed, on a display refreshing `refresh_hz` times a
/// second. WGC captures on refreshes and rounds the interval up to whole
/// refreshes: at 144 Hz its default 16 ms gives mostly one frame every 3
/// refreshes (~50 frames/s measured), and a 60 fps clip then repeats about
/// one frame in eight. This asks for `refresh_hz / fps` refreshes a frame,
/// a quarter of a refresh early: 72 frames/s at 144 Hz, 60 at 60, 120 or
/// 240 Hz. Every captured frame costs the game FPS (`tools/bench-game`),
/// hence no more than needed.
pub fn update_interval(refresh_hz: u32, fps: u32) -> Duration {
    let refresh = Duration::from_secs(1) / refresh_hz.max(1);
    refresh * (refresh_hz / fps.max(1)).max(1) - refresh / 4
}

/// Device name (e.g. `\\.\DISPLAY1`) of the monitor showing `target`, if
/// Windows reports one.
pub fn monitor_name(target: Target) -> Option<String> {
    // SAFETY: both calls return a monitor whatever the input (the primary one
    // by default); a stale window handle gives the primary monitor.
    let monitor = unsafe {
        match target {
            Target::Window(hwnd) => MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY),
            Target::Monitor(hmon) => hmon,
            Target::PrimaryMonitor => {
                MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY)
            }
        }
    };
    let mut info = MONITORINFOEXW {
        monitorInfo: MONITORINFO {
            cbSize: size_of::<MONITORINFOEXW>() as u32,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: `info` is a MONITORINFOEXW whose cbSize says so.
    let ok = unsafe { GetMonitorInfoW(monitor, (&raw mut info).cast()).as_bool() };
    if !ok {
        return None;
    }
    let len = info
        .szDevice
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(info.szDevice.len());
    Some(String::from_utf16_lossy(&info.szDevice[..len]))
}

/// Refresh rate of the monitor that shows `target`, if Windows reports one.
pub fn refresh_rate(target: Target) -> Option<u32> {
    // SAFETY: both calls return a monitor whatever the input (the primary one
    // by default); a stale window handle gives the primary monitor.
    let monitor = unsafe {
        match target {
            Target::Window(hwnd) => MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY),
            Target::Monitor(hmon) => hmon,
            Target::PrimaryMonitor => {
                MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY)
            }
        }
    };
    let mut info = MONITORINFOEXW {
        monitorInfo: MONITORINFO {
            cbSize: size_of::<MONITORINFOEXW>() as u32,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut mode = DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    // SAFETY: `info` is a MONITORINFOEXW whose cbSize says so; szDevice is a
    // NUL-terminated device name; `mode` has its dmSize set.
    let found = unsafe {
        GetMonitorInfoW(monitor, (&raw mut info).cast()).as_bool()
            && EnumDisplaySettingsW(
                PCWSTR(info.szDevice.as_ptr()),
                ENUM_CURRENT_SETTINGS,
                &mut mode,
            )
            .as_bool()
    };
    // 0 and 1 stand for the hardware default: unknown.
    (found && mode.dmDisplayFrequency > 1).then_some(mode.dmDisplayFrequency)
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
    fn update_interval_captures_whole_refreshes() {
        let ms = |refresh, fps| update_interval(refresh, fps).as_secs_f64() * 1000.0;
        // 2 refreshes of 6.94 ms at 144 Hz: 72 frames/s.
        assert!((ms(144, 60) - 12.15).abs() < 0.01, "{}", ms(144, 60));
        // One refresh at 60 Hz, 2 at 120 Hz, 4 at 240 Hz: 60 frames/s.
        for refresh in [60, 120, 240] {
            assert!(
                (ms(refresh, 60) - (1000.0 / 60.0 - 1000.0 / 4.0 / refresh as f64)).abs() < 0.01
            );
        }
        // 2 refreshes at 165 Hz (82.5 frames/s), 4 at 144 Hz for 30 fps.
        assert!((ms(165, 60) - 1000.0 * 1.75 / 165.0).abs() < 0.01);
        assert!((ms(144, 30) - 1000.0 * 3.75 / 144.0).abs() < 0.01);
        // A display slower than the clip: every refresh.
        assert!((ms(59, 60) - 1000.0 * 0.75 / 59.0).abs() < 0.01);
        // High frame rates (CAP-05): 120, 144 and 240 fps.
        // 240 Hz for 120 fps -> every 2 refreshes; 240 Hz for 240 fps -> every refresh.
        assert!((ms(240, 120) - 1000.0 * 1.75 / 240.0).abs() < 0.01);
        assert!((ms(240, 240) - 1000.0 * 0.75 / 240.0).abs() < 0.01);
        assert!((ms(144, 144) - 1000.0 * 0.75 / 144.0).abs() < 0.01);
        assert!((ms(360, 120) - 1000.0 * 2.75 / 360.0).abs() < 0.01);
    }

    #[test]
    #[ignore = "needs a desktop session"]
    fn reads_the_refresh_rate() {
        let hz = refresh_rate(Target::PrimaryMonitor).unwrap();
        assert!((24..=1000).contains(&hz), "{hz}");
    }

    #[test]
    #[ignore = "needs a GPU and an interactive desktop session"]
    fn captures_the_primary_monitor() {
        let device = spool_gpu::d3d11::create_device(0).unwrap();
        let mut source =
            WgcSource::new(&device, Target::PrimaryMonitor, None, false, false).unwrap();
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
