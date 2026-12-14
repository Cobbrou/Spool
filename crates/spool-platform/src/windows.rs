//! The tray icon and the global hotkey, on a Win32 message loop.

use std::str::FromStr;

use fluent_bundle::FluentArgs;
use global_hotkey::hotkey::{HotKey, HotKeyParseError};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use thiserror::Error;
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{BadIcon, Icon, TrayIconBuilder, TrayIconEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, MSG, TranslateMessage,
};

use crate::i18n::Strings;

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
    CheckUpdate,
    /// The new state of "Check for updates automatically".
    CheckAutomatically(bool),
}

/// Shows the tray icon and registers `hotkey` (save a clip), `screenshot`,
/// `record` (toggle manual recording) and `short_clips` (keys, seconds: save
/// the end of the buffer), then runs the message loop on the calling thread
/// until the user picks "Quit". `on_action` runs on this thread for each
/// hotkey press and each menu pick: it must return quickly.
/// `check_automatically` is the initial state of its menu item. A screenshot,
/// record or short clip hotkey that cannot be registered is logged: the
/// others still work.
pub fn run(
    hotkey: &str,
    screenshot: &str,
    record: &str,
    short_clips: &[(&str, u32)],
    check_automatically: bool,
    mut on_action: impl FnMut(Action),
) -> Result<(), PlatformError> {
    let parsed = HotKey::from_str(hotkey).map_err(|source| PlatformError::Hotkey {
        hotkey: hotkey.to_owned(),
        source,
    })?;
    let manager = GlobalHotKeyManager::new()?;
    manager
        .register(parsed)
        .map_err(|source| PlatformError::Register {
            hotkey: hotkey.to_owned(),
            source,
        })?;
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
    let shot = optional(screenshot);
    let rec = optional(record);
    let shorts: Vec<(HotKey, &str, u32)> = short_clips
        .iter()
        .filter_map(|&(keys, secs)| Some((optional(keys)?, keys, secs)))
        .collect();

    let strings = Strings::system();
    let mut args = FluentArgs::new();
    args.set("hotkey", hotkey);
    let save = MenuItem::new(strings.get("tray-save-clip", Some(&args)), true, None);
    args.set("hotkey", screenshot);
    let take = MenuItem::new(strings.get("tray-screenshot", Some(&args)), true, None);
    args.set("hotkey", record);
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
    tracing::info!(
        "ready: {hotkey} saves a clip, {screenshot} takes a screenshot, {record} toggles recording"
    );
    for (_, keys, secs) in &shorts {
        tracing::info!("{keys} saves the last {secs} s");
    }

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
        for event in GlobalHotKeyEvent::receiver().try_iter() {
            if event.state != HotKeyState::Pressed {
                continue;
            }
            if event.id == parsed.id() {
                on_action(Action::SaveClip(None));
            } else if shot.is_some_and(|shot| event.id == shot.id()) {
                on_action(Action::Screenshot);
            } else if rec.is_some_and(|rec| event.id == rec.id()) {
                on_action(Action::ToggleRecording);
            } else if let Some(&(_, _, secs)) =
                shorts.iter().find(|(key, _, _)| event.id == key.id())
            {
                on_action(Action::SaveClip(Some(secs)));
            }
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

/// A red disc. ponytail: drawn here until Spool has a logo.
fn icon() -> Result<Icon, BadIcon> {
    const SIZE: u32 = 32;
    let center = (SIZE - 1) as f32 / 2.0;
    let rgba = (0..SIZE * SIZE)
        .flat_map(|i| {
            let x = (i % SIZE) as f32 - center;
            let y = (i / SIZE) as f32 - center;
            let alpha = if x * x + y * y <= 14.0 * 14.0 { 255 } else { 0 };
            [0xe5, 0x48, 0x4d, alpha]
        })
        .collect();
    Icon::from_rgba(rgba, SIZE, SIZE)
}
