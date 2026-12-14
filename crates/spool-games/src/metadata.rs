//! Local game artwork lookup (GAME-04): finds cover art, headers and icons
//! from Steam's local `appcache/librarycache` and Spool's local game cache
//! folder, with zero network calls (PRV-02).

use std::path::{Path, PathBuf};

/// Local artwork paths found for a game.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GameArtwork {
    /// Square/small icon for sidebar lists.
    pub icon: Option<PathBuf>,
    /// Portrait cover art (e.g. Steam 600×900).
    pub cover: Option<PathBuf>,
    /// Landscape banner/header (e.g. Steam 460×215 or hero).
    pub header: Option<PathBuf>,
}

impl GameArtwork {
    pub fn is_empty(&self) -> bool {
        self.icon.is_none() && self.cover.is_none() && self.header.is_none()
    }

    /// Fills any missing slot in `self` from `fallback`.
    pub fn or(self, fallback: Self) -> Self {
        Self {
            icon: self.icon.or(fallback.icon),
            cover: self.cover.or(fallback.cover),
            header: self.header.or(fallback.header),
        }
    }
}

/// Looks up Steam's local `appcache/librarycache` artwork for `app_id`.
/// Supports both Steam's newer per-app subfolder layout (`<id>/library_600x900.jpg`)
/// and its classic flat layout (`<id>_library_600x900.jpg`).
pub fn find_steam_artwork(steam_dir: &Path, app_id: u32) -> GameArtwork {
    let cache = steam_dir.join("appcache").join("librarycache");
    let sub = cache.join(app_id.to_string());

    let first_existing = |candidates: &[PathBuf]| candidates.iter().find(|p| p.is_file()).cloned();

    let cover = first_existing(&[
        sub.join("library_600x900.jpg"),
        sub.join("library_600x900_2x.jpg"),
        sub.join("library_capsule.jpg"),
        cache.join(format!("{app_id}_library_600x900.jpg")),
        cache.join(format!("{app_id}_library_600x900_2x.jpg")),
    ]);

    let header = first_existing(&[
        sub.join("library_hero.jpg"),
        sub.join("header.jpg"),
        cache.join(format!("{app_id}_library_hero.jpg")),
        cache.join(format!("{app_id}_header.jpg")),
    ]);

    let icon = first_existing(&[
        sub.join("icon.jpg"),
        sub.join("icon.png"),
        cache.join(format!("{app_id}_icon.jpg")),
        cache.join(format!("{app_id}_icon.png")),
    ])
    .or_else(|| {
        // Classic Steam also places hash-named icons inside `<id>/` or `<id>_icon.jpg`;
        // fall back to header or cover if no dedicated icon exists.
        header.clone().or_else(|| cover.clone())
    });

    GameArtwork {
        icon,
        cover,
        header,
    }
}

/// Looks up user-supplied or cached artwork in `<cache_dir>/<sanitized_name>/`.
pub fn find_custom_artwork(cache_dir: &Path, game_name: &str) -> GameArtwork {
    let folder = sanitize_folder(game_name);
    if folder.is_empty() {
        return GameArtwork::default();
    }
    let dir = cache_dir.join(folder);
    let pick = |stems: &[&str], exts: &[&str]| {
        for stem in stems {
            for ext in exts {
                let p = dir.join(format!("{stem}.{ext}"));
                if p.is_file() {
                    return Some(p);
                }
            }
        }
        None
    };

    GameArtwork {
        icon: pick(&["icon"], &["png", "jpg", "jpeg", "webp", "ico"]),
        cover: pick(&["cover", "poster"], &["jpg", "jpeg", "png", "webp"]),
        header: pick(
            &["header", "banner", "hero"],
            &["jpg", "jpeg", "png", "webp"],
        ),
    }
}

/// Resolves local artwork for a game: custom cache overrides first, then Steam's
/// local library cache when `steam_app_id` and `steam_dir` are available.
pub fn resolve_artwork(
    game_name: &str,
    steam_app_id: Option<u32>,
    steam_dir: Option<&Path>,
    custom_cache_dir: Option<&Path>,
) -> GameArtwork {
    let custom = custom_cache_dir
        .map(|dir| find_custom_artwork(dir, game_name))
        .unwrap_or_default();
    let steam = match (steam_dir, steam_app_id) {
        (Some(dir), Some(id)) => find_steam_artwork(dir, id),
        _ => GameArtwork::default(),
    };
    custom.or(steam)
}

fn sanitize_folder(name: &str) -> String {
    name.trim()
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect::<String>()
        .trim_end_matches(['.', ' '])
        .to_owned()
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    fn temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("spool-meta-{label}-{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn finds_modern_and_classic_steam_artwork() {
        let steam = temp_dir("steam");
        let cache = steam.join("appcache").join("librarycache");
        let modern = cache.join("1245620");
        fs::create_dir_all(&modern).unwrap();
        fs::write(modern.join("library_600x900.jpg"), b"cover").unwrap();
        fs::write(modern.join("header.jpg"), b"header").unwrap();

        let art = find_steam_artwork(&steam, 1245620);
        assert_eq!(art.cover, Some(modern.join("library_600x900.jpg")));
        assert_eq!(art.header, Some(modern.join("header.jpg")));
        assert_eq!(art.icon, Some(modern.join("header.jpg")));

        // Classic flat layout.
        fs::write(cache.join("730_library_600x900.jpg"), b"cs2").unwrap();
        fs::write(cache.join("730_icon.jpg"), b"icon").unwrap();
        let cs = find_steam_artwork(&steam, 730);
        assert_eq!(cs.cover, Some(cache.join("730_library_600x900.jpg")));
        assert_eq!(cs.icon, Some(cache.join("730_icon.jpg")));

        let _ = fs::remove_dir_all(&steam);
    }

    #[test]
    fn custom_artwork_overrides_steam() {
        let steam = temp_dir("steam-ovr");
        let custom = temp_dir("custom-ovr");
        let cache = steam.join("appcache").join("librarycache");
        fs::create_dir_all(&cache).unwrap();
        fs::write(cache.join("730_library_600x900.jpg"), b"steam").unwrap();
        fs::write(cache.join("730_header.jpg"), b"steam-header").unwrap();

        let game_dir = custom.join("Counter-Strike 2");
        fs::create_dir_all(&game_dir).unwrap();
        fs::write(game_dir.join("cover.png"), b"custom").unwrap();

        let art = resolve_artwork("Counter-Strike 2", Some(730), Some(&steam), Some(&custom));
        assert_eq!(art.cover, Some(game_dir.join("cover.png")));
        assert_eq!(art.header, Some(cache.join("730_header.jpg")));

        let _ = fs::remove_dir_all(&steam);
        let _ = fs::remove_dir_all(&custom);
    }
}
