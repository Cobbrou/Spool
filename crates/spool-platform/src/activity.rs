//! System activity & auto-pause checks (BUF-09): workstation lock screen,
//! minimized game window, and keyboard/mouse inactivity. Pure Win32 queries
//! with zero injection or hooks (ADR-0006).

use std::mem::size_of;
use std::path::Path;
use std::time::Duration;

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM};
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, DESKTOP_ACCESS_FLAGS, DESKTOP_CONTROL_FLAGS, OpenInputDesktop,
};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
};
use windows::core::{BOOL, PWSTR};

/// `DESKTOP_SWITCHDESKTOP` access right for `OpenInputDesktop`.
const DESKTOP_SWITCHDESKTOP: u32 = 0x0100;

/// Configuration for [`evaluate_auto_pause`] (BUF-09).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AutoPausePolicy {
    pub on_lock: bool,
    pub when_minimized: bool,
    pub after_idle: Option<Duration>,
}

impl AutoPausePolicy {
    /// Whether any automatic pause rule is enabled.
    pub const fn any_enabled(self) -> bool {
        self.on_lock || self.when_minimized || self.after_idle.is_some()
    }
}

/// Why capture was automatically paused (BUF-09).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoPauseReason {
    Locked,
    Minimized,
    Idle,
}

impl AutoPauseReason {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Locked => "workstation locked",
            Self::Minimized => "game window minimized",
            Self::Idle => "user inactive",
        }
    }
}

/// Evaluates whether capture should be paused given the current system state.
/// When `recording` is `true` (active manual recording), minimized and
/// inactivity pauses are suppressed so a user's manual recording is not
/// silently interrupted.
pub fn evaluate_auto_pause(
    policy: AutoPausePolicy,
    locked: bool,
    game_minimized: bool,
    idle: Option<Duration>,
    recording: bool,
) -> Option<AutoPauseReason> {
    if policy.on_lock && locked {
        return Some(AutoPauseReason::Locked);
    }
    if recording {
        return None;
    }
    if policy.when_minimized && game_minimized {
        return Some(AutoPauseReason::Minimized);
    }
    if let (Some(limit), Some(elapsed)) = (policy.after_idle, idle)
        && elapsed >= limit
    {
        return Some(AutoPauseReason::Idle);
    }
    None
}

/// Returns `true` when the interactive workstation is locked (e.g. Win+L or
/// secure UAC desktop): `OpenInputDesktop` fails on the `Winlogon` desktop.
pub fn is_workstation_locked() -> bool {
    // SAFETY: `OpenInputDesktop` queries the active input desktop without side
    // effects; on success the returned `HDESK` is closed immediately.
    unsafe {
        match OpenInputDesktop(
            DESKTOP_CONTROL_FLAGS(0),
            false,
            DESKTOP_ACCESS_FLAGS(DESKTOP_SWITCHDESKTOP),
        ) {
            Ok(desk) => {
                let _ = CloseDesktop(desk);
                false
            }
            Err(_) => true,
        }
    }
}

/// Time elapsed since the last keyboard or mouse input event in this session.
pub fn idle_duration() -> Option<Duration> {
    let mut info = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: `info.cbSize` is set to `size_of::<LASTINPUTINFO>()` as required;
    // `GetTickCount` has no preconditions.
    let ok = unsafe { GetLastInputInfo(&mut info).as_bool() };
    if !ok {
        return None;
    }
    // SAFETY: plain tick-counter read.
    let now = unsafe { GetTickCount() };
    let elapsed_ms = now.wrapping_sub(info.dwTime);
    Some(Duration::from_millis(u64::from(elapsed_ms)))
}

/// Returns `true` if `exe` (executable file name, case-insensitive) has at
/// least one visible top-level window and every one of them is minimized.
pub fn is_process_minimized(exe: &str) -> bool {
    if exe.is_empty() {
        return false;
    }
    struct Search<'a> {
        exe: &'a str,
        found_visible: bool,
        any_not_minimized: bool,
    }

    unsafe extern "system" fn callback(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: `lparam` points to the stack-allocated `Search` alive for the
        // duration of `EnumWindows`.
        let search = unsafe { &mut *(lparam.0 as *mut Search<'_>) };
        // SAFETY: plain window-visibility query on an enumerated handle.
        if !unsafe { IsWindowVisible(hwnd).as_bool() } {
            return BOOL(1);
        }
        let mut pid = 0u32;
        // SAFETY: valid out-pointer.
        unsafe {
            let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
        if pid == 0 || !process_matches_exe(pid, search.exe) {
            return BOOL(1);
        }
        search.found_visible = true;
        // SAFETY: plain minimized-state query on an enumerated handle.
        if !unsafe { IsIconic(hwnd).as_bool() } {
            search.any_not_minimized = true;
            // Found a non-minimized window: stop enumerating.
            return BOOL(0);
        }
        BOOL(1)
    }

    let mut search = Search {
        exe,
        found_visible: false,
        any_not_minimized: false,
    };
    // SAFETY: `callback` only dereferences `search` during this synchronous call.
    unsafe {
        let _ = EnumWindows(Some(callback), LPARAM((&raw mut search) as isize));
    }
    search.found_visible && !search.any_not_minimized
}

fn process_matches_exe(pid: u32, exe: &str) -> bool {
    // SAFETY: `OpenProcess` with `PROCESS_QUERY_LIMITED_INFORMATION` is read-only
    // and closed before returning.
    let Ok(handle) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return false;
    };
    let mut buf = [0u16; 260];
    let mut len = buf.len() as u32;
    // SAFETY: `buf` is writable for `len` UTF-16 code units.
    let ok = unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok()
    };
    // SAFETY: `handle` was returned by `OpenProcess`.
    unsafe {
        let _ = CloseHandle(handle);
    }
    if !ok {
        return false;
    }
    let path = String::from_utf16_lossy(&buf[..len as usize]);
    Path::new(&path)
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case(exe))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_auto_pause_rules_and_recording_precedence() {
        let policy = AutoPausePolicy {
            on_lock: true,
            when_minimized: true,
            after_idle: Some(Duration::from_secs(300)),
        };
        assert_eq!(
            evaluate_auto_pause(policy, false, false, Some(Duration::from_secs(10)), false),
            None
        );
        assert_eq!(
            evaluate_auto_pause(policy, true, false, None, false),
            Some(AutoPauseReason::Locked)
        );
        assert_eq!(
            evaluate_auto_pause(policy, false, true, None, false),
            Some(AutoPauseReason::Minimized)
        );
        assert_eq!(
            evaluate_auto_pause(policy, false, false, Some(Duration::from_secs(300)), false),
            Some(AutoPauseReason::Idle)
        );
        // Active manual recording suppresses minimized & idle pause, but still pauses on lock.
        assert_eq!(
            evaluate_auto_pause(policy, false, true, Some(Duration::from_secs(600)), true),
            None
        );
        assert_eq!(
            evaluate_auto_pause(policy, true, true, Some(Duration::from_secs(600)), true),
            Some(AutoPauseReason::Locked)
        );
        // Disabled policy never pauses.
        assert_eq!(
            evaluate_auto_pause(
                AutoPausePolicy::default(),
                true,
                true,
                Some(Duration::from_secs(9999)),
                false
            ),
            None
        );
    }

    #[test]
    fn empty_exe_is_never_considered_minimized() {
        assert!(!is_process_minimized(""));
        assert!(!is_process_minimized("nonexistent-spool-game-12345.exe"));
    }
}
