//! DXGI Desktop Duplication backend (CAP-03): the main monitor, where
//! Windows.Graphics.Capture is unavailable, or on demand to compare costs.
//!
//! Same pull model as WGC: [`VideoSource::next_frame`] takes the newest
//! desktop image, copies it GPU-to-GPU into a texture the source owns and
//! hands it back to DXGI at once. The device must be on the GPU the monitor
//! is plugged into. The cursor is not drawn; a rotated monitor comes out
//! sideways.

use std::time::{Duration, Instant};

use windows::Win32::Foundation::{E_ACCESSDENIED, POINT};
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D};
use windows::Win32::Graphics::Dxgi::{
    DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO, IDXGIDevice,
    IDXGIOutput1, IDXGIOutputDuplication,
};
use windows::Win32::Graphics::Gdi::{HMONITOR, MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
use windows::Win32::System::Performance::QueryPerformanceFrequency;
use windows::core::Interface;

use crate::source::{CaptureError, Frame, VideoSource, copy_into, map_windows_error};

/// A running Desktop Duplication of the main monitor.
pub struct DxgiSource {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    output: IDXGIOutput1,
    /// `None` once DXGI took it back (mode change, full-screen switch, secure
    /// desktop): reopened by the next call that can.
    duplication: Option<IDXGIOutputDuplication>,
    /// QPC ticks per second.
    frequency: i64,
    frame: Option<Frame>,
}

impl DxgiSource {
    pub fn new(device: &ID3D11Device, monitor: Option<HMONITOR>) -> Result<Self, CaptureError> {
        // SAFETY: plain getters on a valid device; MonitorFromPoint with
        // DEFAULTTOPRIMARY always returns a monitor.
        let (adapter, target_monitor) = unsafe {
            (
                device.cast::<IDXGIDevice>()?.GetAdapter()?,
                monitor.unwrap_or_else(|| {
                    MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY)
                }),
            )
        };
        // SAFETY: EnumOutputs fails past the last output; GetDesc is a getter.
        let output = (0..)
            .map_while(|i| unsafe { adapter.EnumOutputs(i) }.ok())
            .find(|output| unsafe { output.GetDesc() }.is_ok_and(|d| d.Monitor == target_monitor))
            .ok_or(CaptureError::NoOutput)?
            .cast::<IDXGIOutput1>()?;
        let mut frequency = 0;
        // SAFETY: valid out-pointers; the device is on the output's adapter.
        let (duplication, context) = unsafe {
            QueryPerformanceFrequency(&mut frequency)?;
            (
                output.DuplicateOutput(device)?,
                device.GetImmediateContext()?,
            )
        };
        Ok(Self {
            device: device.clone(),
            context,
            output,
            duplication: Some(duplication),
            frequency,
            frame: None,
        })
    }
}

impl VideoSource for DxgiSource {
    fn next_frame(&mut self, timeout: Duration) -> Result<Option<&Frame>, CaptureError> {
        let deadline = Instant::now() + timeout;
        loop {
            let duplication = match &self.duplication {
                Some(duplication) => duplication,
                // SAFETY: the device is on the output's adapter. Fails while
                // the secure desktop shows or a mode change is under way.
                None => match unsafe { self.output.DuplicateOutput(&self.device) } {
                    Ok(duplication) => self.duplication.insert(duplication),
                    Err(e) if e.code() == E_ACCESSDENIED || e.code() == DXGI_ERROR_ACCESS_LOST => {
                        return Ok(None);
                    }
                    Err(e) => return Err(map_windows_error(e)),
                },
            };
            let left = deadline.saturating_duration_since(Instant::now());
            let left = u32::try_from(left.as_millis()).unwrap_or(u32::MAX);
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut resource = None;
            // SAFETY: valid out-pointers; the previous frame was released.
            match unsafe { duplication.AcquireNextFrame(left, &mut info, &mut resource) } {
                Ok(()) => {}
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(None),
                Err(e) if e.code() == DXGI_ERROR_ACCESS_LOST => {
                    tracing::debug!("desktop duplication lost: reopening it");
                    self.duplication = None;
                    return Ok(None);
                }
                Err(e) => return Err(map_windows_error(e)),
            }
            // LastPresentTime 0: only the cursor moved.
            let copied = match resource {
                Some(resource) if info.LastPresentTime != 0 => resource
                    .cast::<ID3D11Texture2D>()
                    .map_err(CaptureError::from)
                    .and_then(|surface| {
                        let time = i128::from(info.LastPresentTime) * 10_000_000
                            / i128::from(self.frequency);
                        let time = i64::try_from(time).unwrap_or(i64::MAX);
                        copy_into(&self.device, &self.context, &mut self.frame, &surface, time)
                    })
                    .map(|()| true),
                _ => Ok(false),
            };
            // SAFETY: the frame acquired above, copied and no longer used.
            match unsafe { duplication.ReleaseFrame() } {
                Ok(()) => {}
                Err(e) if e.code() == DXGI_ERROR_ACCESS_LOST => {
                    tracing::debug!("desktop duplication lost on release: reopening it");
                    self.duplication = None;
                    return Ok(None);
                }
                Err(e) => return Err(map_windows_error(e)),
            }
            if copied? {
                return Ok(self.frame.as_ref());
            }
            if Instant::now() >= deadline {
                return Ok(None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "needs the GPU of the main monitor as adapter 0 and a desktop session"]
    fn duplicates_the_primary_monitor() {
        let device = spool_gpu::d3d11::create_device(0).unwrap();
        let mut source = DxgiSource::new(&device, None).unwrap();
        // The first acquired frame is the whole current desktop.
        let frame = source.next_frame(Duration::from_secs(2)).unwrap().unwrap();
        assert!(frame.width > 0 && frame.height > 0);
        assert!(frame.time_100ns > 0);
        let start = Instant::now();
        source.next_frame(Duration::ZERO).unwrap();
        assert!(start.elapsed() < Duration::from_millis(50));
    }
}
