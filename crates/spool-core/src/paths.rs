//! Where Spool keeps its files (`docs/architecture.md` §7.1, STO-01).

use std::path::{Path, PathBuf};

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

/// The default clips folder: `Videos\Spool`.
pub fn default_clips_dir() -> Option<PathBuf> {
    UserDirs::new()?.video_dir().map(|d| d.join("Spool"))
}

/// `<folder>/<game>/<YYYY-MM>/<YYYY-MM-DD_HH-MM-SS>.mp4` (STO-01). A clip
/// already there is never replaced: the name then ends in `_2`, `_3`…
pub fn clip_path(folder: &Path, game: &str, at: &ZonedDateTime) -> PathBuf {
    let dir = folder.join(game).join(at.strftime("%Y-%m").to_string());
    let stem = at.strftime("%Y-%m-%d_%H-%M-%S").to_string();
    let mut path = dir.join(format!("{stem}.mp4"));
    let mut n = 1;
    while path.exists() {
        n += 1;
        path = dir.join(format!("{stem}_{n}.mp4"));
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_path_never_reuses_a_name() {
        let folder = std::env::temp_dir().join(format!("spool-paths-{}", std::process::id()));
        let at: ZonedDateTime = "2026-12-12T21:04:33+01:00[Europe/Paris]".parse().unwrap();
        let first = clip_path(&folder, "Desktop", &at);
        assert_eq!(
            first,
            folder.join("Desktop/2026-12/2026-12-12_21-04-33.mp4")
        );
        std::fs::create_dir_all(first.parent().unwrap()).unwrap();
        std::fs::write(&first, b"").unwrap();
        let second = clip_path(&folder, "Desktop", &at);
        assert_eq!(second, first.with_file_name("2026-12-12_21-04-33_2.mp4"));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
