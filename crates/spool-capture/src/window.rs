//! Finds a game's window by its executable's name (CAP-02).

use std::path::Path;

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTOPRIMARY, MONITORINFO,
    MONITORINFOEXW, MonitorFromWindow,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GetWindow, GetWindowThreadProcessId, IsWindowVisible,
};
use windows::core::{BOOL, PWSTR};

/// The first visible, unowned top-level window of a process whose executable
/// is named `exe` (e.g. `"eldenring.exe"`, case ignored), if one runs.
// ponytail: the first match; a game whose launcher has the same executable
// name needs a title filter too.
pub fn find_window(exe: &str) -> Option<HWND> {
    struct Search {
        exe: String,
        found: Option<HWND>,
    }
    extern "system" fn visit(hwnd: HWND, search: LPARAM) -> BOOL {
        // SAFETY: the pointer find_window passes, alive during EnumWindows.
        let search = unsafe { &mut *(search.0 as *mut Search) };
        // SAFETY: plain queries on a window handle EnumWindows gave.
        let candidate =
            unsafe { IsWindowVisible(hwnd).as_bool() && GetWindow(hwnd, GW_OWNER).is_err() };
        if candidate && executable(hwnd).is_some_and(|name| name.to_lowercase() == search.exe) {
            search.found = Some(hwnd);
            return false.into();
        }
        true.into()
    }
    let mut search = Search {
        exe: exe.to_lowercase(),
        found: None,
    };
    // SAFETY: `visit` only uses the pointer during the call. Stopping early
    // makes EnumWindows return an error: the result is in `search`.
    let _ = unsafe { EnumWindows(Some(visit), LPARAM(&raw mut search as isize)) };
    search.found
}

/// File name of the executable that owns `hwnd`.
fn executable(hwnd: HWND) -> Option<String> {
    let mut pid = 0;
    // SAFETY: valid out-pointer; a stale handle gives pid 0.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    // SAFETY: limited information is granted even for elevated processes.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut path = [0u16; 1024];
    let mut len = path.len() as u32;
    // SAFETY: the buffer holds `len` characters; the handle is closed once.
    let queried = unsafe {
        let queried = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(process);
        queried
    };
    queried.ok()?;
    let path = String::from_utf16_lossy(&path[..len as usize]);
    Some(Path::new(&path).file_name()?.to_string_lossy().into_owned())
}

/// Finds a monitor by its Win32 device name (e.g. `\\.\DISPLAY2` or `DISPLAY2`),
/// matched without case (CAP-09).
pub fn find_monitor(device_name: &str) -> Option<HMONITOR> {
    struct Search<'a> {
        wanted: &'a str,
        found: Option<HMONITOR>,
    }

    unsafe extern "system" fn visit(
        monitor: HMONITOR,
        _: HDC,
        _: *mut RECT,
        param: LPARAM,
    ) -> windows::core::BOOL {
        // SAFETY: `param` is `&mut Search` from `find_monitor`, alive for the
        // duration of `EnumDisplayMonitors`.
        let search = unsafe { &mut *(param.0 as *mut Search<'_>) };
        let mut info = MONITORINFOEXW {
            monitorInfo: MONITORINFO {
                cbSize: size_of::<MONITORINFOEXW>() as u32,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: `info` has `cbSize` set to `size_of::<MONITORINFOEXW>()`.
        if unsafe { GetMonitorInfoW(monitor, (&raw mut info).cast()).as_bool() } {
            let len = info
                .szDevice
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(info.szDevice.len());
            let name = String::from_utf16_lossy(&info.szDevice[..len]);
            let short = name.strip_prefix(r"\\.\").unwrap_or(&name);
            let wanted_short = search.wanted.strip_prefix(r"\\.\").unwrap_or(search.wanted);
            if name.eq_ignore_ascii_case(search.wanted) || short.eq_ignore_ascii_case(wanted_short)
            {
                search.found = Some(monitor);
                return false.into();
            }
        }
        true.into()
    }

    let mut search = Search {
        wanted: device_name.trim(),
        found: None,
    };
    if search.wanted.is_empty() {
        return None;
    }
    // SAFETY: `visit` only dereferences `search` during this synchronous call.
    let _ =
        unsafe { EnumDisplayMonitors(None, None, Some(visit), LPARAM((&raw mut search) as isize)) };
    search.found
}

/// Returns the monitor showing the top-level window of `exe`, if found (CAP-09).
pub fn monitor_of_window(exe: &str) -> Option<HMONITOR> {
    let hwnd = find_window(exe)?;
    // SAFETY: `hwnd` was just returned by `find_window`; `DEFAULTTOPRIMARY`
    // ensures a valid monitor handle even if the window just moved.
    Some(unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY) })
}

/// Returns the Win32 device name (e.g. `\\.\DISPLAY2`) of the monitor showing
/// the top-level window of `exe`, if found (CAP-09).
pub fn monitor_name_of_window(exe: &str) -> Option<String> {
    let monitor = monitor_of_window(exe)?;
    let mut info = MONITORINFOEXW {
        monitorInfo: MONITORINFO {
            cbSize: size_of::<MONITORINFOEXW>() as u32,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: `info` has `cbSize` set to `size_of::<MONITORINFOEXW>()`.
    if !unsafe { GetMonitorInfoW(monitor, (&raw mut info).cast()).as_bool() } {
        return None;
    }
    let len = info
        .szDevice
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(info.szDevice.len());
    Some(String::from_utf16_lossy(&info.szDevice[..len]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_nothing_for_a_process_that_does_not_run() {
        assert!(find_window("no-such-game-3f2a.exe").is_none());
    }

    #[test]
    #[ignore = "needs a desktop session with Explorer"]
    fn finds_the_taskbar_of_explorer() {
        assert!(find_window("EXPLORER.EXE").is_some());
    }
}
