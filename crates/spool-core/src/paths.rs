//! Where Spool keeps its files (`docs/architecture.md` §7.1, STO-01).

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use directories::{BaseDirs, UserDirs};
use jiff::ZonedDateTime;

const APP: &str = if cfg!(target_os = "windows") {
    "Spool"
} else {
    "spool"
};

/// `%APPDATA%\Spool\config.toml`, `~/.config/spool/config.toml`.
pub fn config_file() -> Option<PathBuf> {
    BaseDirs::new().map(|d| d.config_dir().join(APP).join("config.toml"))
}

/// `%LOCALAPPDATA%\Spool\logs`, `~/.local/state/spool/logs`.
pub fn logs_dir() -> Option<PathBuf> {
    BaseDirs::new().map(|d| {
        let base = d.state_dir().unwrap_or(d.data_local_dir());
        base.join(APP).join("logs")
    })
}

/// `%LOCALAPPDATA%\Spool\library.db`, `~/.local/share/spool/library.db`:
/// the clip index, which the sidecars rebuild if it is lost.
pub fn library_db() -> Option<PathBuf> {
    BaseDirs::new().map(|d| d.data_local_dir().join(APP).join("library.db"))
}

/// `%LOCALAPPDATA%\Spool\sync.db`, `~/.local/share/spool/sync.db`:
/// the persistent external-storage upload queue and verified remote copies
/// (STO-08).
pub fn sync_db() -> Option<PathBuf> {
    BaseDirs::new().map(|d| d.data_local_dir().join(APP).join("sync.db"))
}

/// `%LOCALAPPDATA%\Spool\sidecars`, `~/.local/share/spool/sidecars`:
/// per-clip JSON sidecars kept out of the user's video folder (ADR-0022).
pub fn sidecars_dir() -> Option<PathBuf> {
    static SIDECARS_DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    SIDECARS_DIR
        .get_or_init(|| BaseDirs::new().map(|d| d.data_local_dir().join(APP).join("sidecars")))
        .clone()
}

/// `%LOCALAPPDATA%\Spool\cache\thumbnails`, `~/.cache/spool/thumbnails`:
/// one JPEG per clip (LIB-03), made again when lost.
pub fn thumbnails_dir() -> Option<PathBuf> {
    cache_root().map(|c| c.join("thumbnails"))
}

/// `%LOCALAPPDATA%\Spool\cache\games`, `~/.cache/spool/games`:
/// local game icons and cover art overrides (GAME-04).
pub fn games_cache_dir() -> Option<PathBuf> {
    cache_root().map(|c| c.join("games"))
}

/// `%LOCALAPPDATA%\Spool\cache\buffer`, `~/.cache/spool/buffer`:
/// rolling segment files for the disk-backed replay buffer (BUF-06).
pub fn buffer_dir() -> Option<PathBuf> {
    cache_root().map(|c| c.join("buffer"))
}

/// `%LOCALAPPDATA%\Spool\crashes`, `~/.local/state/spool/crashes`:
/// local crash reports and minidumps kept on disk until the user shares them
/// (PRV-05).
pub fn crashes_dir() -> Option<PathBuf> {
    BaseDirs::new().map(|d| {
        let base = d.state_dir().unwrap_or(d.data_local_dir());
        base.join(APP).join("crashes")
    })
}

fn cache_root() -> Option<PathBuf> {
    BaseDirs::new().map(|d| {
        // Windows has no cache folder of its own: `cache_dir` is LocalAppData.
        if cfg!(target_os = "windows") {
            d.data_local_dir().join(APP).join("cache")
        } else {
            d.cache_dir().join(APP)
        }
    })
}

/// The user's home folder, which [`redact_home`] keeps out of the logs.
pub fn home_dir() -> Option<PathBuf> {
    BaseDirs::new().map(|d| d.home_dir().to_owned())
}

/// What [`redact_home`] writes instead of the home folder.
pub const HOME: &str = if cfg!(target_os = "windows") {
    "%USERPROFILE%"
} else {
    "~"
};

/// `text` with every occurrence of `home` replaced by [`HOME`], so logs
/// handed over in a bug report do not carry the user's account name. Case is
/// ignored (Windows paths), the `\\` form that `{:?}` writes is caught too,
/// and `C:\Users\tom` leaves `C:\Users\tomas` alone.
pub fn redact_home<'a>(text: &'a str, home: &str) -> Cow<'a, str> {
    let mut text = Cow::Borrowed(text);
    if home.is_empty() {
        return text;
    }
    for pattern in [home.replace('\\', "\\\\"), home.to_owned()] {
        if let Some(replaced) = replace_ignoring_case(&text, &pattern) {
            text = Cow::Owned(replaced);
        }
    }
    text
}

fn replace_ignoring_case(text: &str, pattern: &str) -> Option<String> {
    // ASCII lowercasing keeps byte offsets: they index `text` too.
    let (lower, pattern) = (text.to_ascii_lowercase(), pattern.to_ascii_lowercase());
    let mut out = String::new();
    let mut last = 0;
    for (at, _) in lower.match_indices(&pattern) {
        let end = at + pattern.len();
        let name_goes_on = lower[end..]
            .chars()
            .next()
            .is_some_and(|c| c.is_alphanumeric() || "._-".contains(c));
        if name_goes_on {
            continue;
        }
        out.push_str(&text[last..at]);
        out.push_str(HOME);
        last = end;
    }
    if last == 0 {
        return None;
    }
    out.push_str(&text[last..]);
    Some(out)
}

/// The default clips folder: `Videos\Spool`.
pub fn default_clips_dir() -> Option<PathBuf> {
    UserDirs::new()?.video_dir().map(|d| d.join("Spool"))
}

/// `<folder>/<game>/<YYYY-MM>/<YYYY-MM-DD_HH-MM-SS>.<extension>` (STO-01):
/// `mp4` for a clip, `png` for a screenshot (LIB-09); `<game>` is the
/// game's name as a valid folder name ([`folder_name`]). A name already
/// taken by a file or by a sidecar (a clip and a screenshot of the same
/// second) is never reused: it then ends in `_2`, `_3`…
pub fn clip_path(folder: &Path, game: &str, at: &ZonedDateTime, extension: &str) -> PathBuf {
    let dir = folder
        .join(folder_name(game))
        .join(at.strftime("%Y-%m").to_string());
    let stem = at.strftime("%Y-%m-%d_%H-%M-%S").to_string();
    let mut path = dir.join(format!("{stem}.{extension}"));
    let mut n = 1;
    // `spool-library` names the sidecar `<name>.spool.json`.
    while path.exists() || path.with_extension("spool.json").exists() {
        n += 1;
        path = dir.join(format!("{stem}_{n}.{extension}"));
    }
    path
}

/// `game` as a folder name every system accepts: without `<>:"/\|?*` or
/// control characters, leading or trailing spaces, trailing dots, nor a
/// Windows device name (`CON`, `COM1`…); `Game` if nothing is left.
pub fn folder_name(game: &str) -> String {
    let name: String = game
        .chars()
        .filter(|c| !c.is_control() && !r#"<>:"/\|?*"#.contains(*c))
        .collect();
    let name = name.trim().trim_end_matches(['.', ' ']);
    // `CON.txt` is the console too.
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    let device = match stem.as_bytes() {
        b"CON" | b"PRN" | b"AUX" | b"NUL" => true,
        [b'C', b'O', b'M', n] | [b'L', b'P', b'T', n] => (b'1'..=b'9').contains(n),
        _ => false,
    };
    match name {
        "" => "Game".into(),
        name if device => format!("_{name}"),
        name => name.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_names_are_valid() {
        assert_eq!(folder_name("Screeps: World"), "Screeps World");
        assert_eq!(folder_name("The Sims™ 4"), "The Sims™ 4");
        assert_eq!(folder_name(" a/b\\c?. "), "abc");
        assert_eq!(folder_name(".."), "Game");
        assert_eq!(folder_name(""), "Game");
        assert_eq!(folder_name("con"), "_con");
        assert_eq!(folder_name("LPT1.x"), "_LPT1.x");
        assert_eq!(folder_name("COM0"), "COM0");
        assert_eq!(folder_name("Console"), "Console");
    }

    #[test]
    fn redacts_the_home_folder() {
        let home = r"C:\Users\Tom";
        assert_eq!(
            redact_home(r"clip saved: c:\users\tom\Videos\a.mp4, C:\Users\Tom", home),
            format!(r"clip saved: {HOME}\Videos\a.mp4, {HOME}")
        );
        assert_eq!(
            redact_home(r#"folder: Some("C:\\Users\\Tom\\Clips")"#, home),
            format!(r#"folder: Some("{HOME}\\Clips")"#)
        );
        // Another account whose name starts the same, and nothing to redact.
        assert_eq!(redact_home(r"C:\Users\Tomas\x", home), r"C:\Users\Tomas\x");
        assert!(matches!(redact_home("no path", home), Cow::Borrowed(_)));
        assert_eq!(redact_home("C:\\x", ""), "C:\\x");
    }

    #[test]
    fn clip_path_never_reuses_a_name() {
        let folder = std::env::temp_dir().join(format!("spool-paths-{}", std::process::id()));
        let at: ZonedDateTime = "2026-12-12T21:04:33+01:00[Europe/Paris]".parse().unwrap();
        let first = clip_path(&folder, "Desktop", &at, "mp4");
        assert_eq!(
            first,
            folder.join("Desktop/2026-12/2026-12-12_21-04-33.mp4")
        );
        std::fs::create_dir_all(first.parent().unwrap()).unwrap();
        std::fs::write(&first, b"").unwrap();
        let second = clip_path(&folder, "Desktop", &at, "mp4");
        assert_eq!(second, first.with_file_name("2026-12-12_21-04-33_2.mp4"));
        // A screenshot of the same second: its sidecar would be the clip's.
        std::fs::write(first.with_extension("spool.json"), b"").unwrap();
        std::fs::remove_file(&first).unwrap();
        let shot = clip_path(&folder, "Desktop", &at, "png");
        assert_eq!(shot, first.with_file_name("2026-12-12_21-04-33_2.png"));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
