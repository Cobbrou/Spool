//! The daemon's UI strings, from `locales/` (Fluent), in the user's language.

use fluent_bundle::{FluentArgs, FluentBundle, FluentResource};
use unic_langid::LanguageIdentifier;
use windows::Win32::Globalization::GetUserDefaultUILanguage;

const EN: &str = include_str!("../../../locales/en/spoold.ftl");
const FR: &str = include_str!("../../../locales/fr/spoold.ftl");

/// `LANG_FRENCH`, the primary language of a Windows `LANGID`.
const LANG_FRENCH: u16 = 0x0c;

pub struct Strings(FluentBundle<FluentResource>);

impl Strings {
    /// The Windows display language if Spool has it, English otherwise.
    pub fn system() -> Self {
        // SAFETY: no arguments, no preconditions.
        let lang = unsafe { GetUserDefaultUILanguage() };
        Self::new(if lang & 0x3ff == LANG_FRENCH {
            "fr"
        } else {
            "en"
        })
    }

    fn new(lang: &str) -> Self {
        let source = if lang == "fr" { FR } else { EN };
        // A test checks both files parse without error.
        let resource = FluentResource::try_new(source.to_owned()).unwrap_or_else(|(r, _)| r);
        let id: LanguageIdentifier = lang.parse().unwrap_or_default();
        let mut bundle = FluentBundle::new(vec![id]);
        // Tray menus show the isolation marks as boxes.
        bundle.set_use_isolating(false);
        let _ = bundle.add_resource(resource);
        Self(bundle)
    }

    /// The message `id`, or `id` itself if it is missing.
    pub fn get(&self, id: &str, args: Option<&FluentArgs<'_>>) -> String {
        let Some(pattern) = self.0.get_message(id).and_then(|m| m.value()) else {
            return id.to_owned();
        };
        self.0
            .format_pattern(pattern, args, &mut Vec::new())
            .into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_locale_has_every_message() {
        for (lang, source) in [("en", EN), ("fr", FR)] {
            assert!(FluentResource::try_new(source.to_owned()).is_ok(), "{lang}");
            let strings = Strings::new(lang);
            let mut args = FluentArgs::new();
            args.set("hotkey", "Alt+F10");
            args.set("seconds", 30);
            args.set("version", "1.2.3");
            let ids = [
                "tray-tooltip",
                "tray-save-clip",
                "tray-quit",
                "clip-saved",
                "clip-failed",
                "tray-screenshot",
                "screenshot-saved",
                "screenshot-failed",
                "tray-check-update",
                "tray-check-automatically",
                "update-available",
                "update-available-body",
                "update-none",
                "update-failed",
            ];
            for id in ids {
                let text = strings.get(id, Some(&args));
                assert_ne!(text, id, "{lang}: {id}");
                assert!(!text.contains("{"), "{lang}: {text}");
            }
        }
    }
}
