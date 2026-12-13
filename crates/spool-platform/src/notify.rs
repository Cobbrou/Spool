//! "Clip saved" feedback (UX-03): a sound and a toast notification.
//!
//! The toast is silent: Spool plays its own sound, because Windows hides
//! toasts during a full-screen game (do not disturb) but not sounds.

use std::path::Path;
use std::time::Duration;

use fluent_bundle::FluentArgs;
use tracing::warn;
use windows::Data::Xml::Dom::XmlDocument;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC, SND_NODEFAULT};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW};
use windows::core::{HSTRING, PCWSTR, w};

use crate::i18n::Strings;

/// The AppUserModelID toasts are shown under: Windows names it with the
/// `DisplayName` registered by [`register`].
const AUMID: &str = "Spool";

pub struct Notifier {
    strings: Strings,
    sound: bool,
    toast: bool,
}

impl Notifier {
    /// `sound` and `toast` switch each kind of feedback on.
    pub fn new(sound: bool, toast: bool) -> Self {
        if toast {
            register();
        }
        Self {
            strings: Strings::system(),
            sound,
            toast,
        }
    }

    pub fn clip_saved(&self, path: &Path, length: Duration) {
        let mut args = FluentArgs::new();
        args.set("seconds", length.as_secs_f64().round());
        let title = self.strings.get("clip-saved", Some(&args));
        let file = path.file_name().unwrap_or(path.as_os_str());
        self.notify(w!("Notification.Default"), &title, &file.to_string_lossy());
    }

    pub fn clip_failed(&self, error: &str) {
        let title = self.strings.get("clip-failed", None);
        self.notify(w!("SystemHand"), &title, error);
    }

    fn notify(&self, sound: PCWSTR, title: &str, body: &str) {
        if self.sound {
            // SAFETY: `sound` is a static NUL-terminated alias; SND_ASYNC
            // returns at once. FALSE (no such sound) is not an error.
            let _ = unsafe { PlaySoundW(sound, None, SND_ALIAS | SND_ASYNC | SND_NODEFAULT) };
        }
        if self.toast
            && let Err(e) = show(title, body)
        {
            warn!("cannot show the notification: {e}");
        }
    }
}

/// Registers [`AUMID`] for the user, so an unpackaged app can show toasts.
/// ponytail: rewritten at each start until the installer writes it (and
/// removes it on uninstall).
fn register() {
    let key = HSTRING::from(format!(r"Software\Classes\AppUserModelId\{AUMID}"));
    let name: Vec<u16> = "Spool\0".encode_utf16().collect();
    // SAFETY: valid NUL-terminated strings; `name` outlives the call and
    // its byte length is given.
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &key,
            w!("DisplayName"),
            REG_SZ.0,
            Some(name.as_ptr().cast()),
            u32::try_from(name.len() * 2).unwrap_or(0),
        )
    };
    if status.is_err() {
        warn!("cannot register Spool's notifications: {status:?}");
    }
}

fn show(title: &str, body: &str) -> windows::core::Result<()> {
    let xml = XmlDocument::new()?;
    xml.LoadXml(&HSTRING::from(toast_xml(title, body)))?;
    let toast = ToastNotification::CreateToastNotification(&xml)?;
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(AUMID))?.Show(&toast)
}

fn toast_xml(title: &str, body: &str) -> String {
    format!(
        "<toast><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text>\
         </binding></visual><audio silent=\"true\"/></toast>",
        escape(title),
        escape(body)
    )
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_toast_escapes_its_text() {
        let xml = toast_xml("Clip <1>", r"C:\R&D\clip.mp4");
        assert!(xml.contains("<text>Clip &lt;1&gt;</text>"), "{xml}");
        assert!(xml.contains(r"<text>C:\R&amp;D\clip.mp4</text>"), "{xml}");
        // Windows parses it.
        XmlDocument::new()
            .unwrap()
            .LoadXml(&HSTRING::from(xml))
            .unwrap();
    }

    #[test]
    #[ignore = "shows a notification and plays sounds on the desktop"]
    fn windows_takes_the_toast_and_has_the_sounds() {
        register();
        show("Spool test", "windows_takes_the_toast_and_has_the_sounds").unwrap();
        let aumid = HSTRING::from(AUMID);
        let history = ToastNotificationManager::History().unwrap();
        // Windows drops the toasts of an unregistered app without an error.
        assert!(history.GetHistoryWithId(&aumid).unwrap().Size().unwrap() > 0);
        history.ClearWithId(&aumid).unwrap();
        for sound in [w!("Notification.Default"), w!("SystemHand")] {
            // SAFETY: static alias; synchronous play.
            let found = unsafe { PlaySoundW(sound, None, SND_ALIAS | SND_NODEFAULT) };
            assert!(found.as_bool());
        }
    }
}
