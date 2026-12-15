//! The tray icon and the global hotkey, on a Win32 message loop.

use std::path::Path;
use std::str::FromStr;
use std::sync::mpsc::{self, Receiver, Sender};

use fluent_bundle::FluentArgs;
use global_hotkey::hotkey::{HotKey, HotKeyParseError};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use thiserror::Error;
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{BadIcon, Icon, TrayIconBuilder, TrayIconEvent};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::{
    GetCurrentThreadId, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EnumWindows, GetMessageW,
    GetWindowThreadProcessId, HWND_MESSAGE, MSG, PostMessageW, PostThreadMessageW, RegisterClassW,
    TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_CLOSE, WNDCLASSW,
};
use windows::core::{BOOL, PWSTR, w};

use crate::i18n::Strings;

/// Application-defined Win32 message posted to wake [`run`]'s message loop
/// when a [`PlatformCommand`] is queued.
const WM_RELOAD: u32 = WM_APP + 1;

/// Application-defined Win32 message posted by [`crate::gamepad::GamepadListener`]
/// when a gamepad hotkey triggers.
const WM_GAMEPAD: u32 = WM_APP + 2;

#[derive(Debug, Error)]
pub enum PlatformError {
    #[error("the hotkey \"{hotkey}\" is not valid: {source}")]
    Hotkey {
        hotkey: String,
        source: HotKeyParseError,
    },
    #[error(
        "cannot register the hotkey \"{hotkey}\": another application (or another Spool) may \
         use it; pick another one in the configuration ({source})"
    )]
    Register {
        hotkey: String,
        source: global_hotkey::Error,
    },
    #[error("cannot set up global hotkeys: {0}")]
    Hotkeys(#[from] global_hotkey::Error),
    #[error("cannot create the tray menu: {0}")]
    Menu(#[from] tray_icon::menu::Error),
    #[error("cannot create the tray icon: {0}")]
    Tray(#[from] tray_icon::Error),
    #[error("cannot create the tray icon: {0}")]
    Icon(#[from] BadIcon),
    #[error("the tray and hotkey loop has stopped")]
    Stopped,
}

/// Hotkeys to register with Windows (UX-01, UX-05, BUF-03, BUF-05, LIB-09).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HotkeyBindings {
    pub save_clip: String,
    pub screenshot: String,
    pub record: String,
    /// AUD-05; empty: none.
    pub mic_mute: String,
    /// BUF-07; empty: none.
    pub mark: String,
    pub short_clips: Vec<(String, u32)>,
    /// UX-05 XInput gamepad button combos; empty: none.
    pub gamepad_save_clip: String,
    pub gamepad_screenshot: String,
    pub gamepad_record: String,
    pub gamepad_mic_mute: String,
    pub gamepad_mark: String,
}

enum PlatformCommand {
    Reload {
        hotkeys: Box<HotkeyBindings>,
        check_automatically: bool,
        reply: Sender<Result<(), PlatformError>>,
    },
    Pause(bool),
}

/// Handle to push live updates (such as reloaded hotkeys) to the message loop
/// running in [`run`].
#[derive(Clone)]
pub struct PlatformHandle {
    thread_id: u32,
    /// Hidden message-only `HWND` owned by the message-loop thread so
    /// `PostMessageW` is never dropped while a modal tray menu is open.
    hwnd: isize,
    sender: Sender<PlatformCommand>,
}

/// Receiving end passed to [`run`] on the thread that created the channel.
pub struct PlatformInbox {
    receiver: Receiver<PlatformCommand>,
    hwnd: isize,
}

impl Drop for PlatformInbox {
    fn drop(&mut self) {
        if self.hwnd != 0 {
            // SAFETY: `hwnd` is a message-only window created by `channel()` on
            // this thread and destroyed once when the message loop ends.
            unsafe {
                let _ = DestroyWindow(HWND(self.hwnd as _));
            }
        }
    }
}

unsafe extern "system" fn wake_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: forwards all messages to the default window procedure.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn create_message_window() -> isize {
    let class_name = w!("SpoolPlatformWake");
    let wc = WNDCLASSW {
        lpfnWndProc: Some(wake_wnd_proc),
        lpszClassName: class_name,
        ..Default::default()
    };
    // SAFETY: `wc` has a valid `DefWindowProcW`-forwarding proc and static class name;
    // re-registering an existing class harmlessly returns 0.
    unsafe {
        let _ = RegisterClassW(&wc);
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class_name,
            w!(""),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        )
        .map(|h| h.0 as isize)
        .unwrap_or(0)
    }
}

/// Creates a handle/inbox pair bound to the calling thread (which must be the
/// thread that calls [`run`]).
pub fn channel() -> (PlatformHandle, PlatformInbox) {
    // SAFETY: `GetCurrentThreadId` has no preconditions and always succeeds.
    let thread_id = unsafe { GetCurrentThreadId() };
    let hwnd = create_message_window();
    let (sender, receiver) = mpsc::channel();
    (
        PlatformHandle {
            thread_id,
            hwnd,
            sender,
        },
        PlatformInbox { receiver, hwnd },
    )
}

impl PlatformHandle {
    /// Replaces the registered global hotkeys and updates the tray menu labels
    /// on the message-loop thread, waiting for the outcome.
    pub fn reload(
        &self,
        hotkeys: HotkeyBindings,
        check_automatically: bool,
    ) -> Result<(), PlatformError> {
        let (reply, response) = mpsc::channel();
        self.send(PlatformCommand::Reload {
            hotkeys: Box::new(hotkeys),
            check_automatically,
            reply,
        })?;
        response.recv().map_err(|_| PlatformError::Stopped)?
    }

    /// Releases the global hotkeys while `paused` (the window records a key
    /// combination they hold), then registers them again.
    pub fn pause_hotkeys(&self, paused: bool) -> Result<(), PlatformError> {
        self.send(PlatformCommand::Pause(paused))
    }

    fn send(&self, command: PlatformCommand) -> Result<(), PlatformError> {
        self.sender
            .send(command)
            .map_err(|_| PlatformError::Stopped)?;
        // SAFETY: prefer `PostMessageW` to the hidden message-only `HWND` so
        // commands are never dropped while a modal tray menu loop is active;
        // fall back to `PostThreadMessageW` only if window creation failed.
        unsafe {
            if self.hwnd != 0 {
                let _ = PostMessageW(Some(HWND(self.hwnd as _)), WM_RELOAD, WPARAM(0), LPARAM(0));
            } else {
                let _ = PostThreadMessageW(self.thread_id, WM_RELOAD, WPARAM(0), LPARAM(0));
            }
        }
        Ok(())
    }
}

/// What the user asked for, from the hotkey or the tray menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// The whole buffer, or only its last seconds (BUF-03).
    SaveClip(Option<u32>),
    /// LIB-09.
    Screenshot,
    /// Starts or stops a manual recording (BUF-05).
    ToggleRecording,
    /// Mutes or unmutes the microphone (AUD-05).
    ToggleMicMute,
    /// Marks this moment (BUF-07).
    Mark,
    CheckUpdate,
    /// The new state of "Check for updates automatically".
    CheckAutomatically(bool),
}

type ShortClipHotkeys = Vec<(HotKey, String, u32)>;

struct RegisteredHotkeys {
    save_clip: HotKey,
    screenshot: Option<HotKey>,
    record: Option<HotKey>,
    mic_mute: Option<HotKey>,
    mark: Option<HotKey>,
    short_clips: ShortClipHotkeys,
}

impl RegisteredHotkeys {
    fn register(
        manager: &GlobalHotKeyManager,
        bindings: &HotkeyBindings,
    ) -> Result<Self, PlatformError> {
        let save_clip =
            HotKey::from_str(&bindings.save_clip).map_err(|source| PlatformError::Hotkey {
                hotkey: bindings.save_clip.clone(),
                source,
            })?;
        manager
            .register(save_clip)
            .map_err(|source| PlatformError::Register {
                hotkey: bindings.save_clip.clone(),
                source,
            })?;
        let (screenshot, record, mic_mute, mark, short_clips) =
            register_optional(manager, bindings);
        log_registered(bindings, &short_clips);
        Ok(Self {
            save_clip,
            screenshot,
            record,
            mic_mute,
            mark,
            short_clips,
        })
    }

    fn unregister_all(&self, manager: &GlobalHotKeyManager) {
        let mut keys = Vec::with_capacity(3 + self.short_clips.len());
        keys.push(self.save_clip);
        if let Some(shot) = self.screenshot {
            keys.push(shot);
        }
        if let Some(rec) = self.record {
            keys.push(rec);
        }
        if let Some(mic) = self.mic_mute {
            keys.push(mic);
        }
        if let Some(mark) = self.mark {
            keys.push(mark);
        }
        keys.extend(self.short_clips.iter().map(|(key, _, _)| *key));
        for key in keys {
            if let Err(e) = manager.unregister(key) {
                tracing::warn!("cannot unregister hotkey {key:?}: {e}");
            }
        }
    }

    /// Registers every hotkey again, after [`Self::unregister_all`]; a key
    /// another program took in between is logged.
    fn register_all(&self, manager: &GlobalHotKeyManager) {
        let keys = [
            Some(self.save_clip),
            self.screenshot,
            self.record,
            self.mic_mute,
            self.mark,
        ]
        .into_iter()
        .flatten()
        .chain(self.short_clips.iter().map(|(key, _, _)| *key));
        for key in keys {
            if let Err(e) = manager.register(key) {
                tracing::warn!("cannot register hotkey {key:?} again: {e}");
            }
        }
    }

    fn reload(
        &mut self,
        manager: &GlobalHotKeyManager,
        bindings: &HotkeyBindings,
    ) -> Result<(), PlatformError> {
        // Parse the required hotkey before unregistering anything so an
        // invalid binding leaves the existing hotkeys untouched.
        let new_save =
            HotKey::from_str(&bindings.save_clip).map_err(|source| PlatformError::Hotkey {
                hotkey: bindings.save_clip.clone(),
                source,
            })?;
        self.unregister_all(manager);
        if let Err(source) = manager.register(new_save) {
            // Best-effort restore of the previous hotkeys so the user is not
            // left without working bindings.
            self.register_all(manager);
            return Err(PlatformError::Register {
                hotkey: bindings.save_clip.clone(),
                source,
            });
        }
        let (screenshot, record, mic_mute, mark, short_clips) =
            register_optional(manager, bindings);
        log_registered(bindings, &short_clips);
        *self = Self {
            save_clip: new_save,
            screenshot,
            record,
            mic_mute,
            mark,
            short_clips,
        };
        Ok(())
    }

    fn action_for(&self, id: u32) -> Option<Action> {
        if id == self.save_clip.id() {
            Some(Action::SaveClip(None))
        } else if self.screenshot.is_some_and(|shot| id == shot.id()) {
            Some(Action::Screenshot)
        } else if self.record.is_some_and(|rec| id == rec.id()) {
            Some(Action::ToggleRecording)
        } else if self.mic_mute.is_some_and(|mic| id == mic.id()) {
            Some(Action::ToggleMicMute)
        } else if self.mark.is_some_and(|mark| id == mark.id()) {
            Some(Action::Mark)
        } else {
            self.short_clips
                .iter()
                .find(|(key, _, _)| id == key.id())
                .map(|(_, _, secs)| Action::SaveClip(Some(*secs)))
        }
    }
}

fn register_optional(
    manager: &GlobalHotKeyManager,
    bindings: &HotkeyBindings,
) -> (
    Option<HotKey>,
    Option<HotKey>,
    Option<HotKey>,
    Option<HotKey>,
    ShortClipHotkeys,
) {
    // Not worth failing over, unlike the clip hotkey.
    let optional = |keys: &str| {
        HotKey::from_str(keys)
            .map_err(|source| PlatformError::Hotkey {
                hotkey: keys.to_owned(),
                source,
            })
            .and_then(|key| {
                manager
                    .register(key)
                    .map(|()| key)
                    .map_err(|source| PlatformError::Register {
                        hotkey: keys.to_owned(),
                        source,
                    })
            })
            .inspect_err(|e| tracing::warn!("{e}"))
            .ok()
    };
    let shot = optional(&bindings.screenshot);
    let rec = optional(&bindings.record);
    // Off unless set: no key taken by default.
    let unset_or = |keys: &str| (!keys.is_empty()).then(|| optional(keys)).flatten();
    let mic = unset_or(&bindings.mic_mute);
    let mark = unset_or(&bindings.mark);
    let shorts = bindings
        .short_clips
        .iter()
        .filter_map(|(keys, secs)| Some((optional(keys)?, keys.clone(), *secs)))
        .collect();
    (shot, rec, mic, mark, shorts)
}

fn log_registered(bindings: &HotkeyBindings, shorts: &[(HotKey, String, u32)]) {
    tracing::info!(
        "ready: {} saves a clip, {} takes a screenshot, {} toggles recording",
        bindings.save_clip,
        bindings.screenshot,
        bindings.record
    );
    if !bindings.mic_mute.is_empty() {
        tracing::info!("{} mutes the microphone", bindings.mic_mute);
    }
    if !bindings.mark.is_empty() {
        tracing::info!("{} marks the moment", bindings.mark);
    }
    for (_, keys, secs) in shorts {
        tracing::info!("{keys} saves the last {secs} s");
    }
}

/// Shows the tray icon and registers `bindings` (save clip, screenshot, record
/// and short clips), then runs the message loop on the calling thread until
/// the user picks "Quit". `inbox` receives live reload requests from
/// [`PlatformHandle::reload`]. `on_action` runs on this thread for each hotkey
/// press and each menu pick: it must return quickly.
/// `check_automatically` is the initial state of its menu item. A screenshot,
/// record or short clip hotkey that cannot be registered is logged: the
/// others still work.
pub fn run(
    bindings: &HotkeyBindings,
    check_automatically: bool,
    inbox: PlatformInbox,
    mut on_action: impl FnMut(Action),
) -> Result<(), PlatformError> {
    let manager = GlobalHotKeyManager::new()?;
    let mut registered = RegisteredHotkeys::register(&manager, bindings)?;

    let strings = Strings::system();
    let mut args = FluentArgs::new();
    args.set("hotkey", bindings.save_clip.as_str());
    let save = MenuItem::new(strings.get("tray-save-clip", Some(&args)), true, None);
    args.set("hotkey", bindings.screenshot.as_str());
    let take = MenuItem::new(strings.get("tray-screenshot", Some(&args)), true, None);
    args.set("hotkey", bindings.record.as_str());
    let toggle_rec = MenuItem::new(strings.get("tray-record", Some(&args)), true, None);
    let check = MenuItem::new(strings.get("tray-check-update", None), true, None);
    let auto = CheckMenuItem::new(
        strings.get("tray-check-automatically", None),
        true,
        check_automatically,
        None,
    );
    let quit = MenuItem::new(strings.get("tray-quit", None), true, None);
    let menu = Menu::with_items(&[
        &save,
        &take,
        &toggle_rec,
        &PredefinedMenuItem::separator(),
        &check,
        &auto,
        &PredefinedMenuItem::separator(),
        &quit,
    ])?;
    let _tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip(strings.get("tray-tooltip", None))
        .with_icon(icon()?)
        .build()?;

    // SAFETY: `GetCurrentThreadId` has no preconditions and always succeeds.
    let wake_thread_id = unsafe { GetCurrentThreadId() };
    let gamepad =
        crate::gamepad::GamepadListener::start(bindings, inbox.hwnd, wake_thread_id, WM_GAMEPAD);

    // Whether the hotkeys are released for the window (PlatformHandle::pause_hotkeys).
    let mut paused = false;
    let mut apply_reloads = |registered: &mut RegisteredHotkeys| {
        for command in inbox.receiver.try_iter() {
            match command {
                PlatformCommand::Pause(pause) if pause != paused => {
                    paused = pause;
                    if pause {
                        registered.unregister_all(&manager);
                    } else {
                        registered.register_all(&manager);
                    }
                    gamepad.set_paused(pause);
                    tracing::info!("hotkeys {}", if pause { "paused" } else { "resumed" });
                }
                PlatformCommand::Pause(_) => {}
                PlatformCommand::Reload {
                    hotkeys,
                    check_automatically,
                    reply,
                } => {
                    if std::mem::take(&mut paused) {
                        registered.register_all(&manager);
                        gamepad.set_paused(false);
                    }
                    let outcome = registered.reload(&manager, &hotkeys);
                    if outcome.is_ok() {
                        gamepad.reload(&hotkeys);
                        let mut args = FluentArgs::new();
                        args.set("hotkey", hotkeys.save_clip.as_str());
                        save.set_text(strings.get("tray-save-clip", Some(&args)));
                        args.set("hotkey", hotkeys.screenshot.as_str());
                        take.set_text(strings.get("tray-screenshot", Some(&args)));
                        args.set("hotkey", hotkeys.record.as_str());
                        toggle_rec.set_text(strings.get("tray-record", Some(&args)));
                        auto.set_checked(check_automatically);
                    }
                    let _ = reply.send(outcome);
                }
            }
        }
    };

    // Apply any reload queued before the message loop started.
    apply_reloads(&mut registered);

    // The hotkey and the menu send their events to channels while a message
    // is dispatched; they are read after each one. Their event handlers are
    // not used: they can be set only once per process.
    let mut msg = MSG::default();
    // SAFETY: `msg` is a valid MSG for the call; 0 means WM_QUIT, -1 an error.
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
        // SAFETY: `msg` was just filled by GetMessageW.
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        apply_reloads(&mut registered);
        for event in GlobalHotKeyEvent::receiver().try_iter() {
            if event.state != HotKeyState::Pressed {
                continue;
            }
            if let Some(action) = registered.action_for(event.id) {
                on_action(action);
            }
        }
        for action in gamepad.try_iter() {
            on_action(action);
        }
        for event in MenuEvent::receiver().try_iter() {
            if event.id == *save.id() {
                on_action(Action::SaveClip(None));
            } else if event.id == *take.id() {
                on_action(Action::Screenshot);
            } else if event.id == *toggle_rec.id() {
                on_action(Action::ToggleRecording);
            } else if event.id == *check.id() {
                on_action(Action::CheckUpdate);
            } else if event.id == *auto.id() {
                // The menu has toggled it already.
                on_action(Action::CheckAutomatically(auto.is_checked()));
            } else if event.id == *quit.id() {
                return Ok(());
            }
        }
        // Unused (clicks, mouse moves), but queued without bound.
        while TrayIconEvent::receiver().try_recv().is_ok() {}
    }
    Ok(())
}

/// Posts `WM_CLOSE` to every top-level window belonging to a process whose
/// executable file name matches `exe_name` (case-insensitive), so quitting
/// Spool from the system tray also closes the `spool-app` window cleanly.
pub fn close_process_windows(exe_name: &str) {
    struct Target<'a> {
        exe_name: &'a str,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: `lparam` points to `Target` on the stack of
        // `close_process_windows` for the entire duration of `EnumWindows`.
        let target = unsafe { &*(lparam.0 as *const Target<'_>) };
        let mut pid = 0u32;
        // SAFETY: `hwnd` is a window handle provided by `EnumWindows` and
        // `pid` is a valid out-pointer.
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
        if pid != 0 && process_matches_exe(pid, target.exe_name) {
            // SAFETY: posting `WM_CLOSE` with zero parameters is safe for any
            // top-level window; failures (e.g. already closed) are ignored.
            unsafe {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        BOOL(1)
    }

    let target = Target { exe_name };
    let lparam = LPARAM((&raw const target) as isize);
    // SAFETY: `enum_proc` is a valid `WNDENUMPROC` and `target` outlives the
    // synchronous `EnumWindows` call.
    unsafe {
        let _ = EnumWindows(Some(enum_proc), lparam);
    }
}

fn process_matches_exe(pid: u32, exe_name: &str) -> bool {
    // SAFETY: `OpenProcess` with `PROCESS_QUERY_LIMITED_INFORMATION` only
    // queries basic metadata and is closed immediately before returning.
    let Ok(handle) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return false;
    };
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: `handle` is valid and `buf` has space for `len` UTF-16 code
    // units; on success `len` holds the number of written units excluding NUL.
    let ok = unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok()
    };
    // SAFETY: `handle` was returned by `OpenProcess` above and is closed once.
    unsafe {
        let _ = CloseHandle(handle);
    }
    if !ok {
        return false;
    }
    let path = String::from_utf16_lossy(&buf[..len as usize]);
    path_matches_exe(&path, exe_name)
}

fn path_matches_exe(image_path: &str, exe_name: &str) -> bool {
    Path::new(image_path)
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case(exe_name))
}

/// Spool's logo, at the tray's size for the screen's DPI: icon resource 1 of
/// the running executable, which `apps/spoold/build.rs` embeds from
/// `assets/logo/spool.ico`.
fn icon() -> Result<Icon, BadIcon> {
    Icon::from_resource(1, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reload_unregisters_removed_short_clip_hotkey() {
        let manager = GlobalHotKeyManager::new().unwrap();
        let initial = HotkeyBindings {
            save_clip: "Ctrl+Alt+Shift+F20".into(),
            screenshot: "Ctrl+Alt+Shift+F21".into(),
            record: "Ctrl+Alt+Shift+F22".into(),
            mic_mute: "Ctrl+Alt+Shift+F19".into(),
            mark: "Ctrl+Alt+Shift+F18".into(),
            short_clips: vec![("Ctrl+Alt+Shift+F23".into(), 10)],
            ..Default::default()
        };
        let mut registered = RegisteredHotkeys::register(&manager, &initial).unwrap();
        let mic = registered.mic_mute.unwrap();
        assert_eq!(registered.action_for(mic.id()), Some(Action::ToggleMicMute));
        let mark = registered.mark.unwrap();
        assert_eq!(registered.action_for(mark.id()), Some(Action::Mark));
        let short_key = registered.short_clips[0].0;
        assert_eq!(
            registered.action_for(short_key.id()),
            Some(Action::SaveClip(Some(10)))
        );

        let updated = HotkeyBindings {
            short_clips: Vec::new(),
            ..initial.clone()
        };
        registered.reload(&manager, &updated).unwrap();
        assert!(registered.short_clips.is_empty());
        assert_eq!(registered.action_for(short_key.id()), None);

        // The removed hotkey is truly unregistered from Windows, so it can be
        // registered again without colliding.
        manager.register(short_key).unwrap();
        manager.unregister(short_key).unwrap();

        registered.unregister_all(&manager);
    }

    #[test]
    fn reload_keeps_previous_hotkeys_when_new_save_clip_is_invalid() {
        let manager = GlobalHotKeyManager::new().unwrap();
        let initial = HotkeyBindings {
            save_clip: "Ctrl+Alt+Shift+F20".into(),
            screenshot: "Ctrl+Alt+Shift+F21".into(),
            record: "Ctrl+Alt+Shift+F22".into(),
            mic_mute: String::new(),
            mark: String::new(),
            short_clips: vec![("Ctrl+Alt+Shift+F23".into(), 15)],
            ..Default::default()
        };
        let mut registered = RegisteredHotkeys::register(&manager, &initial).unwrap();
        let old_save = registered.save_clip;
        let old_short = registered.short_clips[0].0;

        let invalid = HotkeyBindings {
            save_clip: "NotAKey".into(),
            ..initial
        };
        assert!(matches!(
            registered.reload(&manager, &invalid),
            Err(PlatformError::Hotkey { .. })
        ));
        assert_eq!(registered.save_clip, old_save);
        assert_eq!(
            registered.action_for(old_short.id()),
            Some(Action::SaveClip(Some(15)))
        );

        registered.unregister_all(&manager);
    }

    #[test]
    fn matches_process_executable_name_ignoring_case() {
        assert!(path_matches_exe(
            r"C:\Users\alice\AppData\Local\Programs\Spool\spool-app.exe",
            "spool-app.exe"
        ));
        assert!(path_matches_exe(r"D:\Spool\SPOOL-APP.EXE", "spool-app.exe"));
        assert!(!path_matches_exe(r"C:\Spool\spoold.exe", "spool-app.exe"));
        assert!(!path_matches_exe("", "spool-app.exe"));
    }
}
