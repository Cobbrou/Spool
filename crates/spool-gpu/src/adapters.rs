//! The graphics adapters and the displays each one drives, for the startup
//! report in the logs: which GPU renders, which drives the display (hybrid
//! laptops, ADR-0012 and ADR-0013), at what refresh rate, with what driver.

use std::fmt;

use windows::Win32::Graphics::Dxgi::Common::DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_OUTPUT_DESC, IDXGIDevice, IDXGIFactory1,
    IDXGIOutput6,
};
use windows::Win32::Graphics::Gdi::{DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW};
use windows::core::{Interface, PCWSTR};

use crate::d3d11::GpuError;

/// A DXGI adapter, at its index in the enumeration order (the `adapter`
/// setting).
#[derive(Clone, Debug)]
pub struct Adapter {
    pub index: u32,
    pub name: String,
    /// User-mode driver version, `a.b.c.d`, when the driver reports one.
    pub driver: Option<String>,
    pub dedicated_mb: usize,
    pub software: bool,
    pub displays: Vec<Display>,
}

/// A display an adapter drives.
#[derive(Clone, Debug)]
pub struct Display {
    pub name: String,
    pub width: i32,
    pub height: i32,
    /// `None` when Windows reports the hardware default.
    pub refresh_hz: Option<u32>,
    /// Holds the desktop's origin: the main display.
    pub main: bool,
    /// True when Windows reports HDR (BT.2020 PQ) active on this display (CAP-06).
    pub hdr: bool,
}

/// Every adapter, in DXGI enumeration order.
pub fn adapters() -> Result<Vec<Adapter>, GpuError> {
    // SAFETY: plain DXGI factory creation.
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1()? };
    let mut adapters = Vec::new();
    // SAFETY: enumeration ends with an error past the last adapter.
    while let Ok(adapter) = unsafe { factory.EnumAdapters1(adapters.len() as u32) } {
        // SAFETY: valid adapter; plain getters.
        let desc = unsafe { adapter.GetDesc1()? };
        // SAFETY: the IID outlives the call.
        let driver = unsafe { adapter.CheckInterfaceSupport(&IDXGIDevice::IID) }
            .ok()
            .map(|v| {
                let part = |shift: u32| (v >> shift) & 0xffff;
                format!("{}.{}.{}.{}", part(48), part(32), part(16), part(0))
            });
        let mut displays = Vec::new();
        // SAFETY: enumeration ends with an error past the last output.
        while let Ok(output) = unsafe { adapter.EnumOutputs(displays.len() as u32) } {
            // SAFETY: valid output; plain getter.
            let desc: DXGI_OUTPUT_DESC = unsafe { output.GetDesc()? };
            let hdr = output
                .cast::<IDXGIOutput6>()
                .ok()
                // SAFETY: valid IDXGIOutput6; plain getter.
                .and_then(|out6| unsafe { out6.GetDesc1().ok() })
                .is_some_and(|d| d.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020);
            let rect = desc.DesktopCoordinates;
            displays.push(Display {
                name: text(&desc.DeviceName),
                width: rect.right - rect.left,
                height: rect.bottom - rect.top,
                refresh_hz: refresh_hz(&desc.DeviceName),
                main: rect.left == 0 && rect.top == 0,
                hdr,
            });
        }
        adapters.push(Adapter {
            index: adapters.len() as u32,
            name: text(&desc.Description),
            driver,
            dedicated_mb: desc.DedicatedVideoMemory >> 20,
            software: desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0,
            displays,
        });
    }
    Ok(adapters)
}

/// Returns whether the display named `device_name` (or the main display when
/// `None`) currently has Windows HDR (BT.2020 PQ) enabled (CAP-06).
pub fn display_is_hdr(device_name: Option<&str>) -> bool {
    let Ok(list) = adapters() else {
        return false;
    };
    list.iter()
        .flat_map(|a| &a.displays)
        .find(|d| match device_name {
            Some(name) => d.name.eq_ignore_ascii_case(name),
            None => d.main,
        })
        .is_some_and(|d| d.hdr)
}

fn refresh_hz(device: &[u16; 32]) -> Option<u32> {
    let mut mode = DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    // SAFETY: `device` is the NUL-terminated name DXGI gave; `mode` has its
    // dmSize set.
    let found = unsafe {
        EnumDisplaySettingsW(PCWSTR(device.as_ptr()), ENUM_CURRENT_SETTINGS, &mut mode).as_bool()
    };
    // 0 and 1 stand for the hardware default: unknown.
    (found && mode.dmDisplayFrequency > 1).then_some(mode.dmDisplayFrequency)
}

/// A NUL-terminated UTF-16 buffer as text.
fn text(wide: &[u16]) -> String {
    let len = wide.iter().position(|&c| c == 0).unwrap_or(wide.len());
    String::from_utf16_lossy(&wide[..len])
}

/// One line: `GPU 1: NVIDIA GeForce RTX 4060 Laptop GPU, driver 32.0.15.6094,
/// 7957 MB, drives \\.\DISPLAY1 1920x1080 at 144 Hz (main)`.
impl fmt::Display for Adapter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "GPU {}: {}", self.index, self.name)?;
        if let Some(driver) = &self.driver {
            write!(f, ", driver {driver}")?;
        }
        write!(f, ", {} MB", self.dedicated_mb)?;
        if self.software {
            write!(f, ", software")?;
        }
        if self.displays.is_empty() {
            return write!(f, ", drives no display");
        }
        write!(f, ", drives")?;
        for (i, d) in self.displays.iter().enumerate() {
            let sep = if i == 0 { "" } else { "," };
            write!(f, "{sep} {} {}x{}", d.name, d.width, d.height)?;
            match d.refresh_hz {
                Some(hz) => write!(f, " at {hz} Hz")?,
                None => write!(f, " at an unknown rate")?,
            }
            match (d.main, d.hdr) {
                (true, true) => write!(f, " (main, HDR)")?,
                (true, false) => write!(f, " (main)")?,
                (false, true) => write!(f, " (HDR)")?,
                (false, false) => {}
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_the_adapters() {
        // Windows always has one, the Microsoft Basic Render Driver at worst.
        let adapters = adapters().unwrap();
        assert!(!adapters.is_empty());
        for (i, adapter) in adapters.iter().enumerate() {
            assert_eq!(adapter.index as usize, i);
            assert!(!adapter.name.is_empty());
            assert!(adapter.to_string().starts_with(&format!("GPU {i}: ")));
        }
    }

    #[test]
    fn formats_one_line() {
        let adapter = Adapter {
            index: 1,
            name: "GPU".into(),
            driver: Some("1.2.3.4".into()),
            dedicated_mb: 8192,
            software: false,
            displays: vec![Display {
                name: r"\\.\DISPLAY1".into(),
                width: 1920,
                height: 1080,
                refresh_hz: Some(144),
                main: true,
                hdr: false,
            }],
        };
        assert_eq!(
            adapter.to_string(),
            r"GPU 1: GPU, driver 1.2.3.4, 8192 MB, drives \\.\DISPLAY1 1920x1080 at 144 Hz (main)"
        );
    }
}
