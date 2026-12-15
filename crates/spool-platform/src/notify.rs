//! "Clip saved" and "screenshot saved" feedback (UX-03, LIB-09): a sound and
//! a toast notification; and the toasts of the update check (UX-14), silent,
//! shown whatever the feedback settings: the user asked for the check, or
//! turned it on.
//!
//! The toast is silent: Spool plays its own sound, because Windows hides
//! toasts during a full-screen game (do not disturb) but not sounds.

use std::path::Path;
use std::time::Duration;

use fluent_bundle::FluentArgs;
use spool_core::config::OverlayPosition;
use tracing::warn;
use windows::Data::Xml::Dom::XmlDocument;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC, SND_NODEFAULT};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW};
use windows::core::{HSTRING, PCWSTR, w};

use crate::i18n::Strings;
use crate::overlay::{Overlay, Tone};

/// The AppUserModelID toasts are shown under: Windows names it with the
/// `DisplayName` registered by [`register`].
const AUMID: &str = "Spool";

pub struct Notifier {
    strings: Strings,
    sound: bool,
    toast: bool,
    overlay: Option<Overlay>,
}

impl Notifier {
    /// `sound`, `toast` and `overlay` switch each kind of clip feedback on
    /// (UX-03, UX-04).
    pub fn new(sound: bool, toast: bool, overlay: bool, overlay_position: OverlayPosition) -> Self {
        register();
        Self {
            strings: Strings::system(),
            sound,
            toast,
            overlay: overlay.then(|| Overlay::new(overlay_position)),
        }
    }

    pub fn clip_saved(&self, path: &Path, length: Duration) {
        let mut args = FluentArgs::new();
        args.set("seconds", length.as_secs_f64().round());
        let title = self.strings.get("clip-saved", Some(&args));
        let file = path.file_name().unwrap_or(path.as_os_str());
        self.notify(
            w!("Notification.Default"),
            &title,
            &file.to_string_lossy(),
            Tone::Accent,
        );
    }

    pub fn clip_failed(&self, error: &str) {
        let title = self.strings.get("clip-failed", None);
        self.notify(w!("SystemHand"), &title, error, Tone::Danger);
    }

    pub fn screenshot_saved(&self, path: &Path) {
        let title = self.strings.get("screenshot-saved", None);
        let file = path.file_name().unwrap_or(path.as_os_str());
        self.notify(
            w!("Notification.Default"),
            &title,
            &file.to_string_lossy(),
            Tone::Accent,
        );
    }

    pub fn screenshot_failed(&self, error: &str) {
        let title = self.strings.get("screenshot-failed", None);
        self.notify(w!("SystemHand"), &title, error, Tone::Danger);
    }

    pub fn recording_started(&self, path: &Path) {
        let title = self.strings.get("recording-started", None);
        let file = path.file_name().unwrap_or(path.as_os_str());
        self.notify(
            w!("Notification.Default"),
            &title,
            &file.to_string_lossy(),
            Tone::Live,
        );
    }

    pub fn recording_stopped(&self, path: &Path, length: Duration) {
        let mut args = FluentArgs::new();
        args.set("seconds", length.as_secs_f64().round());
        let title = self.strings.get("recording-stopped", Some(&args));
        let file = path.file_name().unwrap_or(path.as_os_str());
        self.notify(
            w!("Notification.Default"),
            &title,
            &file.to_string_lossy(),
            Tone::Live,
        );
    }

    pub fn recording_failed(&self, error: &str) {
        let title = self.strings.get("recording-failed", None);
        self.notify(w!("SystemHand"), &title, error, Tone::Danger);
    }

    /// The mute hotkey was pressed (AUD-05).
    pub fn mic_muted(&self, muted: bool) {
        let id = if muted { "mic-muted" } else { "mic-unmuted" };
        let title = self.strings.get(id, None);
        let tone = if muted { Tone::Danger } else { Tone::Live };
        self.notify(w!("Notification.Default"), &title, "", tone);
    }

    /// The marker hotkey was pressed (BUF-07).
    pub fn marked(&self) {
        let title = self.strings.get("moment-marked", None);
        self.notify(w!("Notification.Default"), &title, "", Tone::Accent);
    }

    /// Clicking the toast opens `notes_url` in the browser.
    pub fn update_available(&self, version: &str, notes_url: &str) {
        let title = self
            .strings
            .get("update-available", Some(&version_arg(version)));
        let body = self.strings.get("update-available-body", None);
        toast(&title, &body, Some(notes_url));
    }

    pub fn up_to_date(&self, version: &str) {
        let title = self.strings.get("update-none", Some(&version_arg(version)));
        toast(&title, "", None);
    }

    pub fn update_failed(&self, error: &str) {
        toast(&self.strings.get("update-failed", None), error, None);
    }

    fn notify(&self, sound: PCWSTR, title: &str, body: &str, tone: Tone) {
        if self.sound {
            // SAFETY: `sound` is a static NUL-terminated alias; SND_ASYNC
            // returns at once. FALSE (no such sound) is not an error.
            let _ = unsafe { PlaySoundW(sound, None, SND_ALIAS | SND_ASYNC | SND_NODEFAULT) };
        }
        if let Some(overlay) = &self.overlay {
            overlay.show(title, body, tone);
        }
        if self.toast {
            toast(title, body, None);
        }
    }
}

/// Registers [`AUMID`] for the user, so an unpackaged app can show toasts.
/// The installer writes it too, with the logo as `IconUri`, and removes it on
/// uninstall; written again at each start for builds run outside an install.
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

fn version_arg(version: &str) -> FluentArgs<'_> {
    let mut args = FluentArgs::new();
    args.set("version", version);
    args
}

fn toast(title: &str, body: &str, link: Option<&str>) {
    if let Err(e) = show(title, body, link) {
        warn!("cannot show the notification: {e}");
    }
}

fn show(title: &str, body: &str, link: Option<&str>) -> windows::core::Result<()> {
    let xml = XmlDocument::new()?;
    xml.LoadXml(&HSTRING::from(toast_xml(title, body, link)))?;
    let toast = ToastNotification::CreateToastNotification(&xml)?;
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(AUMID))?.Show(&toast)
}

/// `link`: a URL Windows opens when the toast is clicked (protocol
/// activation, which needs no COM server).
fn toast_xml(title: &str, body: &str, link: Option<&str>) -> String {
    let launch = link.map_or_else(String::new, |url| {
        format!(" activationType=\"protocol\" launch=\"{}\"", escape(url))
    });
    format!(
        "<toast{launch}><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text>\
         </binding></visual><audio silent=\"true\"/></toast>",
        escape(title),
        escape(body)
    )
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_toast_escapes_its_text() {
        let xml = toast_xml("Clip <1>", r"C:\R&D\clip.mp4", None);
        assert!(xml.contains("<text>Clip &lt;1&gt;</text>"), "{xml}");
        assert!(xml.contains(r"<text>C:\R&amp;D\clip.mp4</text>"), "{xml}");
        let link = toast_xml("Spool", "", Some("https://x/?a=1&b=\"2\""));
        assert!(
            link.starts_with(
                "<toast activationType=\"protocol\" launch=\"https://x/?a=1&amp;b=&quot;2&quot;\">"
            ),
            "{link}"
        );
        // Windows parses them.
        for xml in [xml, link] {
            XmlDocument::new()
                .unwrap()
                .LoadXml(&HSTRING::from(xml))
                .unwrap();
        }
    }

    #[test]
    #[ignore = "shows a notification and plays sounds on the desktop"]
    fn windows_takes_the_toast_and_has_the_sounds() {
        register();
        show(
            "Spool test",
            "windows_takes_the_toast_and_has_the_sounds",
            Some("https://github.com/Cobbrou/Spool/releases"),
        )
        .unwrap();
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
