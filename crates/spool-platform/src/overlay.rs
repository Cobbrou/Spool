//! In-game notification overlay (UX-04): a borderless, topmost, click-through
//! Win32 layered window with zero injection (ADR-0006), excluded from capture
//! (`WDA_EXCLUDEFROMCAPTURE`) so it never appears in clips or screenshots.
//!
//! Runs on a dedicated low-overhead UI thread that sleeps in `GetMessageW`
//! when hidden and only ticks a 16 ms fade timer while a toast is visible.

use std::collections::VecDeque;
use std::mem::size_of;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use spool_core::config::OverlayPosition;
use tracing::warn;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateCompatibleBitmap,
    CreateCompatibleDC, CreateFontW, CreateRoundRectRgn, CreateSolidBrush, DEFAULT_CHARSET,
    DEFAULT_PITCH, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DeleteDC,
    DeleteObject, DrawTextW, EndPaint, FF_SWISS, FW_NORMAL, FW_SEMIBOLD, FillRect, GetMonitorInfoW,
    HFONT, InvalidateRect, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromWindow,
    OUT_DEFAULT_PRECIS, PAINTSTRUCT, SRCCOPY, SelectObject, SetBkMode, SetTextColor, SetWindowRgn,
    TRANSPARENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA,
    GetForegroundWindow, GetMessageW, GetWindowLongPtrW, HWND_TOPMOST, KillTimer, LWA_ALPHA, MSG,
    PostMessageW, PostQuitMessage, RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
    SWP_NOOWNERZORDER, SWP_NOSIZE, SetLayeredWindowAttributes, SetTimer, SetWindowDisplayAffinity,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage, WDA_EXCLUDEFROMCAPTURE, WM_APP,
    WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_NCHITTEST, WM_PAINT, WM_TIMER, WNDCLASSW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{PCWSTR, w};

/// Window class name for the notification overlay.
const CLASS_NAME: PCWSTR = w!("SpoolNotificationOverlay");

/// Custom message posted when a new toast is queued for display.
const WM_APP_SHOW: u32 = WM_APP + 1;
/// Win32 timer ID driving fade-in / hold / fade-out.
const TIMER_FADE: usize = 1;
const TIMER_INTERVAL_MS: u32 = 16;

/// Overlay dimensions and layout (logical pixels).
const OVERLAY_WIDTH: i32 = 304;
const OVERLAY_HEIGHT: i32 = 58;
const OVERLAY_MARGIN: i32 = 20;
const CORNER_RADIUS: i32 = 16;
const ACCENT_BAR_WIDTH: i32 = 3;

/// Animation timings (milliseconds).
const FADE_IN_MS: u64 = 150;
const HOLD_MS: u64 = 2_600;
const FADE_OUT_MS: u64 = 300;
const MAX_ALPHA: u8 = 238;

/// Win32 `HTTRANSPARENT`: let all mouse hit-tests pass straight through.
const HT_TRANSPARENT: isize = -1;

/// Design-system colors in Win32 `COLORREF` (`0x00BBGGRR`).
const BG_SURFACE: COLORREF = rgb(0x11, 0x11, 0x13);
const BORDER_COLOR: COLORREF = rgb(0x27, 0x27, 0x2A);
const TEXT_PRIMARY: COLORREF = rgb(0xFA, 0xFA, 0xFA);
const TEXT_SECONDARY: COLORREF = rgb(0xA1, 0xA1, 0xAA);
const ACCENT_ORANGE: COLORREF = rgb(0xF9, 0x73, 0x16);
const STATUS_LIVE: COLORREF = rgb(0x10, 0xB9, 0x81);
const STATUS_DANGER: COLORREF = rgb(0xEF, 0x44, 0x44);

const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF((r as u32) | ((g as u32) << 8) | ((b as u32) << 16))
}

/// Visual accent tone for an overlay notification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// Default Spool orange (`#F97316`): clip saved, screenshot, marker.
    Accent,
    /// Green (`#10B981`): recording started/stopped, mic unmuted.
    Live,
    /// Red (`#EF4444`): failure, mic muted.
    Danger,
}

impl Tone {
    const fn color(self) -> COLORREF {
        match self {
            Self::Accent => ACCENT_ORANGE,
            Self::Live => STATUS_LIVE,
            Self::Danger => STATUS_DANGER,
        }
    }
}

struct ToastPayload {
    title: String,
    body: String,
    tone: Tone,
}

/// Handle to the borderless topmost notification overlay thread (UX-04).
/// Dropping it closes the hidden window and joins the thread.
pub struct Overlay {
    queue: Arc<Mutex<VecDeque<ToastPayload>>>,
    hwnd: Arc<AtomicIsize>,
    thread: Option<JoinHandle<()>>,
}

impl Overlay {
    /// Spawns the overlay UI thread with its hidden Win32 window.
    pub fn new(position: OverlayPosition) -> Self {
        let queue = Arc::new(Mutex::new(VecDeque::new()));
        let hwnd = Arc::new(AtomicIsize::new(0));
        let (q_clone, h_clone) = (Arc::clone(&queue), Arc::clone(&hwnd));
        let thread = thread::Builder::new()
            .name("spool-overlay".into())
            .spawn(move || run_window(position, q_clone, h_clone))
            .ok();
        Self {
            queue,
            hwnd,
            thread,
        }
    }

    /// Shows a notification in the overlay without blocking the caller.
    pub fn show(&self, title: &str, body: &str, tone: Tone) {
        {
            let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
            // Keep only the latest toast if several arrive back-to-back.
            q.clear();
            q.push_back(ToastPayload {
                title: title.to_owned(),
                body: body.to_owned(),
                tone,
            });
        }
        let raw = self.hwnd.load(Ordering::Acquire);
        if raw != 0 {
            let hwnd = HWND(raw as *mut _);
            // SAFETY: `hwnd` was created on the overlay thread and is cleared
            // before `DestroyWindow`; `PostMessageW` safely ignores stale handles.
            let _ = unsafe { PostMessageW(Some(hwnd), WM_APP_SHOW, WPARAM(0), LPARAM(0)) };
        }
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        let raw = self.hwnd.swap(0, Ordering::AcqRel);
        if raw != 0 {
            let hwnd = HWND(raw as *mut _);
            // SAFETY: `PostMessageW` with `WM_CLOSE` asks the overlay thread to
            // destroy its window and exit its message loop cleanly.
            let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

struct WindowState {
    position: OverlayPosition,
    queue: Arc<Mutex<VecDeque<ToastPayload>>>,
    title: String,
    body: String,
    tone: Tone,
    shown_at: Option<Instant>,
    visible: bool,
    title_font: HFONT,
    body_font: HFONT,
}

impl WindowState {
    fn new(position: OverlayPosition, queue: Arc<Mutex<VecDeque<ToastPayload>>>) -> Self {
        Self {
            position,
            queue,
            title: String::new(),
            body: String::new(),
            tone: Tone::Accent,
            shown_at: None,
            visible: false,
            title_font: create_font(-14, FW_SEMIBOLD.0 as i32),
            body_font: create_font(-12, FW_NORMAL.0 as i32),
        }
    }
}

impl Drop for WindowState {
    fn drop(&mut self) {
        // SAFETY: fonts were created by `CreateFontW` and are no longer selected
        // into any DC once the window is destroyed.
        unsafe {
            if !self.title_font.is_invalid() {
                let _ = DeleteObject(self.title_font.into());
            }
            if !self.body_font.is_invalid() {
                let _ = DeleteObject(self.body_font.into());
            }
        }
    }
}

fn create_font(height: i32, weight: i32) -> HFONT {
    // SAFETY: `w!("Segoe UI")` is a valid static NUL-terminated UTF-16 string.
    unsafe {
        CreateFontW(
            height,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
            w!("Segoe UI"),
        )
    }
}

fn run_window(
    position: OverlayPosition,
    queue: Arc<Mutex<VecDeque<ToastPayload>>>,
    shared_hwnd: Arc<AtomicIsize>,
) {
    let wc = WNDCLASSW {
        lpfnWndProc: Some(wnd_proc),
        lpszClassName: CLASS_NAME,
        ..Default::default()
    };
    // SAFETY: registering a process-wide window class is idempotent; a second
    // registration simply returns 0 and the existing class stays valid.
    unsafe {
        let _ = RegisterClassW(&wc);
    }

    let ex_style =
        WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;

    // SAFETY: valid class name, popup layered window with no parent; handle is
    // owned by this thread until `DestroyWindow`.
    let hwnd = match unsafe {
        CreateWindowExW(
            ex_style,
            CLASS_NAME,
            w!("Spool Overlay"),
            WS_POPUP,
            0,
            0,
            OVERLAY_WIDTH,
            OVERLAY_HEIGHT,
            None,
            None,
            None,
            None,
        )
    } {
        Ok(hwnd) => hwnd,
        Err(e) => {
            warn!("cannot create notification overlay window: {e}");
            return;
        }
    };

    // Exclude from WGC/DXGI capture (Windows 10 2004+) so the overlay never
    // shows up in clips or screenshots.
    // SAFETY: `hwnd` is a valid top-level window owned by this thread.
    unsafe {
        let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
        let rgn = CreateRoundRectRgn(
            0,
            0,
            OVERLAY_WIDTH + 1,
            OVERLAY_HEIGHT + 1,
            CORNER_RADIUS,
            CORNER_RADIUS,
        );
        if !rgn.is_invalid() {
            // SetWindowRgn takes ownership of `rgn` when it succeeds.
            if SetWindowRgn(hwnd, Some(rgn), false) == 0 {
                let _ = DeleteObject(rgn.into());
            }
        }
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 0, LWA_ALPHA);
    }

    let state = Box::new(WindowState::new(position, Arc::clone(&queue)));
    let state_ptr = Box::into_raw(state);
    // SAFETY: `state_ptr` lives until after the message loop exits below.
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);
    }

    shared_hwnd.store(hwnd.0 as isize, Ordering::Release);

    // If a toast arrived while the window was still starting, show it now.
    let has_pending = !queue.lock().unwrap_or_else(|e| e.into_inner()).is_empty();
    if has_pending {
        // SAFETY: `hwnd` is valid on this thread.
        let _ = unsafe { PostMessageW(Some(hwnd), WM_APP_SHOW, WPARAM(0), LPARAM(0)) };
    }

    let mut msg = MSG::default();
    // SAFETY: standard Win32 message loop for this thread's window.
    // `GetMessageW` returns > 0 for normal messages, 0 for `WM_QUIT`, and -1 on error.
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        // Clear pointer before freeing `WindowState`.
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        drop(Box::from_raw(state_ptr));
    }
    shared_hwnd.store(0, Ordering::Release);
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: `GWLP_USERDATA` is either 0 or the `WindowState` pointer stored
    // in `run_window`, which outlives every message dispatched to `hwnd`.
    let state = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WindowState };

    match msg {
        WM_NCHITTEST => LRESULT(HT_TRANSPARENT),
        WM_ERASEBKGND => LRESULT(1),
        WM_APP_SHOW => {
            // Mutate `WindowState` in a short inner block and drop the `&mut`
            // reference *before* invoking Win32 window calls (`SetWindowPos`,
            // `ShowWindow`) that may synchronously re-enter `wnd_proc`.
            let show_action = {
                // SAFETY: `state` is owned exclusively by this UI thread until
                // after `GetMessageW` exits, and no Win32 call happens while
                // the `&mut WindowState` borrow is live.
                unsafe { state.as_mut() }.and_then(|s| {
                    let payload = s
                        .queue
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .pop_back()?;
                    s.title = payload.title;
                    s.body = payload.body;
                    s.tone = payload.tone;
                    s.shown_at = Some(Instant::now());
                    let was_visible = s.visible;
                    s.visible = true;
                    Some((s.position, was_visible))
                })
            };
            if let Some((position, was_visible)) = show_action {
                position_window(hwnd, position);
                // SAFETY: valid window on this thread.
                unsafe {
                    let initial_alpha = if was_visible { MAX_ALPHA } else { 1 };
                    let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), initial_alpha, LWA_ALPHA);
                    if !was_visible {
                        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                    }
                    let _ = InvalidateRect(Some(hwnd), None, false);
                    SetTimer(Some(hwnd), TIMER_FADE, TIMER_INTERVAL_MS, None);
                }
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_FADE => {
            // Drop `&mut WindowState` before `ShowWindow` / `KillTimer` so
            // synchronous re-entry into `wnd_proc` cannot alias `&mut`.
            let timer_action = {
                // SAFETY: `state` is owned exclusively by this UI thread until
                // after `GetMessageW` exits, and no Win32 call happens while
                // the `&mut WindowState` borrow is live.
                unsafe { state.as_mut() }.map(|s| {
                    let elapsed_ms = s
                        .shown_at
                        .map_or(u64::MAX, |t| t.elapsed().as_millis() as u64);
                    let next_alpha = alpha_at(elapsed_ms);
                    if next_alpha.is_none() {
                        s.visible = false;
                        s.shown_at = None;
                    }
                    next_alpha
                })
            };
            if let Some(next_alpha) = timer_action {
                match next_alpha {
                    Some(alpha) => {
                        // SAFETY: valid layered window on this thread.
                        unsafe {
                            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), alpha, LWA_ALPHA);
                        }
                    }
                    None => {
                        // SAFETY: valid window on this thread.
                        unsafe {
                            let _ = KillTimer(Some(hwnd), TIMER_FADE);
                            let _ = ShowWindow(hwnd, SW_HIDE);
                        }
                    }
                }
            }
            LRESULT(0)
        }
        WM_PAINT => {
            // SAFETY: `state` is owned exclusively by this UI thread until
            // after `GetMessageW` exits.
            if let Some(state) = unsafe { state.as_ref() } {
                paint_overlay(hwnd, state);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            // SAFETY: valid window on this thread.
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_FADE);
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            // SAFETY: ends `run_window`'s `GetMessageW` loop.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        // SAFETY: standard fallback for unhandled messages.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn position_window(hwnd: HWND, position: OverlayPosition) {
    // Anchor on the monitor containing the active foreground window (the game).
    // SAFETY: `GetForegroundWindow` and `MonitorFromWindow` handle null/stale
    // handles by returning the primary monitor.
    let monitor_rect = unsafe {
        let fg = GetForegroundWindow();
        let monitor = MonitorFromWindow(fg, MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info).as_bool() {
            info.rcMonitor
        } else {
            RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            }
        }
    };
    let (x, y) = overlay_origin(
        monitor_rect,
        OVERLAY_WIDTH,
        OVERLAY_HEIGHT,
        OVERLAY_MARGIN,
        position,
    );
    // SAFETY: valid topmost window on this thread; `SWP_NOACTIVATE` ensures
    // focus is never stolen from a full-screen or borderless game.
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        );
    }
}

fn paint_overlay(hwnd: HWND, state: &WindowState) {
    let mut ps = PAINTSTRUCT::default();
    // SAFETY: standard `BeginPaint` / double-buffered GDI draw / `EndPaint`
    // sequence; every created GDI object is deselected and deleted before return.
    unsafe {
        let hdc = BeginPaint(hwnd, &mut ps);
        if hdc.is_invalid() {
            return;
        }
        let mem_dc = CreateCompatibleDC(Some(hdc));
        let mem_bmp = CreateCompatibleBitmap(hdc, OVERLAY_WIDTH, OVERLAY_HEIGHT);
        let old_bmp = SelectObject(mem_dc, mem_bmp.into());

        // Outer border + dark surface background.
        let border_brush = CreateSolidBrush(BORDER_COLOR);
        let full = RECT {
            left: 0,
            top: 0,
            right: OVERLAY_WIDTH,
            bottom: OVERLAY_HEIGHT,
        };
        FillRect(mem_dc, &full, border_brush);
        let _ = DeleteObject(border_brush.into());

        let bg_brush = CreateSolidBrush(BG_SURFACE);
        let inner = RECT {
            left: 1,
            top: 1,
            right: OVERLAY_WIDTH - 1,
            bottom: OVERLAY_HEIGHT - 1,
        };
        FillRect(mem_dc, &inner, bg_brush);
        let _ = DeleteObject(bg_brush.into());

        // Left accent stripe.
        let accent_brush = CreateSolidBrush(state.tone.color());
        let bar = RECT {
            left: 1,
            top: 1,
            right: 1 + ACCENT_BAR_WIDTH,
            bottom: OVERLAY_HEIGHT - 1,
        };
        FillRect(mem_dc, &bar, accent_brush);
        let _ = DeleteObject(accent_brush.into());

        SetBkMode(mem_dc, TRANSPARENT);
        let has_body = !state.body.is_empty();
        let text_left = 14;
        let text_right = OVERLAY_WIDTH - 14;

        let old_font = SelectObject(mem_dc, state.title_font.into());
        // Skip DrawTextW when empty: an empty Vec<u16> has a dangling aligned
        // pointer (0x2), which Win32 DrawTextW dereferences even with length 0.
        if !state.title.is_empty() {
            let mut title_utf16: Vec<u16> = state.title.encode_utf16().collect();
            let mut title_rect = if has_body {
                RECT {
                    left: text_left,
                    top: 10,
                    right: text_right,
                    bottom: 30,
                }
            } else {
                RECT {
                    left: text_left,
                    top: 0,
                    right: text_right,
                    bottom: OVERLAY_HEIGHT,
                }
            };
            SetTextColor(mem_dc, TEXT_PRIMARY);
            DrawTextW(
                mem_dc,
                &mut title_utf16,
                &mut title_rect,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
        }

        if has_body {
            let mut body_utf16: Vec<u16> = state.body.encode_utf16().collect();
            let mut body_rect = RECT {
                left: text_left,
                top: 31,
                right: text_right,
                bottom: 49,
            };
            SelectObject(mem_dc, state.body_font.into());
            SetTextColor(mem_dc, TEXT_SECONDARY);
            DrawTextW(
                mem_dc,
                &mut body_utf16,
                &mut body_rect,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
        }

        SelectObject(mem_dc, old_font);
        let _ = BitBlt(
            hdc,
            0,
            0,
            OVERLAY_WIDTH,
            OVERLAY_HEIGHT,
            Some(mem_dc),
            0,
            0,
            SRCCOPY,
        );

        SelectObject(mem_dc, old_bmp);
        let _ = DeleteObject(mem_bmp.into());
        let _ = DeleteDC(mem_dc);
        let _ = EndPaint(hwnd, &ps);
    }
}

/// Computes the top-left `(x, y)` of the overlay inside `monitor` for `position`.
fn overlay_origin(
    monitor: RECT,
    width: i32,
    height: i32,
    margin: i32,
    position: OverlayPosition,
) -> (i32, i32) {
    match position {
        OverlayPosition::TopRight => (monitor.right - width - margin, monitor.top + margin),
        OverlayPosition::TopLeft => (monitor.left + margin, monitor.top + margin),
        OverlayPosition::BottomRight => (
            monitor.right - width - margin,
            monitor.bottom - height - margin,
        ),
        OverlayPosition::BottomLeft => (monitor.left + margin, monitor.bottom - height - margin),
    }
}

/// Computes the window alpha (`1..=MAX_ALPHA`) at `elapsed_ms`, or `None` once
/// the fade-out has finished and the overlay should hide.
fn alpha_at(elapsed_ms: u64) -> Option<u8> {
    let total_hold = FADE_IN_MS + HOLD_MS;
    let total = total_hold + FADE_OUT_MS;
    if elapsed_ms < FADE_IN_MS {
        let a = (elapsed_ms * u64::from(MAX_ALPHA) / FADE_IN_MS).clamp(1, u64::from(MAX_ALPHA));
        Some(a as u8)
    } else if elapsed_ms < total_hold {
        Some(MAX_ALPHA)
    } else if elapsed_ms < total {
        let remaining = total - elapsed_ms;
        let a = (remaining * u64::from(MAX_ALPHA) / FADE_OUT_MS).clamp(1, u64::from(MAX_ALPHA));
        Some(a as u8)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_overlay_in_all_four_corners_including_secondary_monitors() {
        // Secondary monitor to the left of the primary display (negative X).
        let monitor = RECT {
            left: -2560,
            top: 0,
            right: 0,
            bottom: 1440,
        };
        assert_eq!(
            overlay_origin(monitor, 300, 60, 20, OverlayPosition::TopRight),
            (-320, 20)
        );
        assert_eq!(
            overlay_origin(monitor, 300, 60, 20, OverlayPosition::TopLeft),
            (-2540, 20)
        );
        assert_eq!(
            overlay_origin(monitor, 300, 60, 20, OverlayPosition::BottomRight),
            (-320, 1360)
        );
        assert_eq!(
            overlay_origin(monitor, 300, 60, 20, OverlayPosition::BottomLeft),
            (-2540, 1360)
        );
    }

    #[test]
    fn fade_curve_ramps_in_holds_and_fades_out() {
        assert_eq!(alpha_at(0), Some(1));
        assert!(alpha_at(FADE_IN_MS / 2).unwrap() > 1);
        assert_eq!(alpha_at(FADE_IN_MS), Some(MAX_ALPHA));
        assert_eq!(alpha_at(FADE_IN_MS + HOLD_MS - 1), Some(MAX_ALPHA));
        let fading = alpha_at(FADE_IN_MS + HOLD_MS + FADE_OUT_MS / 2).unwrap();
        assert!(fading > 1 && fading < MAX_ALPHA);
        assert_eq!(alpha_at(FADE_IN_MS + HOLD_MS + FADE_OUT_MS), None);
    }

    #[test]
    fn paint_with_empty_title_does_not_crash() {
        let overlay = Overlay::new(OverlayPosition::TopRight);
        let deadline = Instant::now() + std::time::Duration::from_secs(2);
        let raw = loop {
            let h = overlay.hwnd.load(Ordering::Acquire);
            if h != 0 || Instant::now() >= deadline {
                break h;
            }
            thread::sleep(std::time::Duration::from_millis(5));
        };
        assert_ne!(raw, 0, "overlay window failed to initialize");
        let hwnd = HWND(raw as *mut _);
        // Force a WM_PAINT before any toast is shown (title and body are empty).
        // SAFETY: `hwnd` is a valid overlay window alive until `overlay` drops.
        unsafe {
            let _ = InvalidateRect(Some(hwnd), None, false);
            let _ = PostMessageW(Some(hwnd), WM_PAINT, WPARAM(0), LPARAM(0));
        }
        // Give the overlay thread time to process WM_PAINT; dropping joins it.
        thread::sleep(std::time::Duration::from_millis(50));
    }
}
