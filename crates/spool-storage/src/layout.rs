//! Remote storage layout and path normalization (`docs/storage.md` §3).
//!
//! Layout:
//! `<root>/<Game>/<YYYY-MM>/<filename>.mp4`
//! `<root>/<Game>/<YYYY-MM>/<filename>.spool.json`
//! `<root>/<Game>/<YYYY-MM>/<filename>.jpg`

use std::path::Path;

use spool_library::Sidecar;

/// Maximum length of a single normalized path segment (safe for S3, Drive,
/// OneDrive, Dropbox, WebDAV, Windows and POSIX).
const MAX_SEGMENT_CHARS: usize = 96;

/// Remote paths belonging to a single clip/screenshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteClipPaths {
    /// e.g. `Spool/Counter-Strike 2/2026-12/2026-12-12_20-04-33.mp4`
    pub media: String,
    /// e.g. `Spool/Counter-Strike 2/2026-12/2026-12-12_20-04-33.spool.json`
    pub sidecar: String,
    /// e.g. `Spool/Counter-Strike 2/2026-12/2026-12-12_20-04-33.jpg`
    pub thumbnail: String,
}

/// Computes normalized remote paths for a clip described by `sidecar` and its
/// local file name (`local_path`).
pub fn remote_paths(root: &str, sidecar: &Sidecar, local_path: &Path) -> RemoteClipPaths {
    let prefix = normalize_prefix(root);
    let game = normalize_segment(&sidecar.game.name, "Desktop");
    let month = sidecar.created_at.strftime("%Y-%m").to_string();

    let raw_stem = local_path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| sidecar.created_at.strftime("%Y-%m-%d_%H-%M-%S").to_string());
    let stem = normalize_segment(&raw_stem, &sidecar.id);
    let ext = sidecar.kind.extension();

    let base = if prefix.is_empty() {
        format!("{game}/{month}/{stem}")
    } else {
        format!("{prefix}/{game}/{month}/{stem}")
    };

    RemoteClipPaths {
        media: format!("{base}.{ext}"),
        sidecar: format!("{base}.spool.json"),
        thumbnail: format!("{base}.jpg"),
    }
}

/// Derives the remote media path corresponding to a remote `.spool.json` path.
pub fn media_path_from_remote_sidecar(sidecar_remote: &str, ext: &str) -> Option<String> {
    let stem = sidecar_remote.strip_suffix(".spool.json")?;
    Some(format!("{stem}.{ext}"))
}

/// Normalizes a root prefix like `"/Spool//clips/"` into `"Spool/clips"`.
pub fn normalize_prefix(root: &str) -> String {
    root.split(['/', '\\'])
        .filter(|s| !s.trim().is_empty() && *s != "." && *s != "..")
        .map(|s| normalize_segment(s, "Spool"))
        .collect::<Vec<_>>()
        .join("/")
}

/// Normalizes a single path segment so it is valid on Windows, POSIX, S3,
/// Google Drive, OneDrive, Dropbox and WebDAV.
pub fn normalize_segment(input: &str, fallback: &str) -> String {
    let mut out = String::with_capacity(input.len().min(MAX_SEGMENT_CHARS));
    for c in input.chars() {
        if out.chars().count() >= MAX_SEGMENT_CHARS {
            break;
        }
        if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
            out.push('_');
        } else {
            out.push(c);
        }
    }
    let trimmed = out.trim().trim_matches(['.', ' ']).to_owned();
    if trimmed.is_empty() {
        return fallback.to_owned();
    }
    let stem = trimmed
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    let is_windows_device = match stem.as_bytes() {
        b"CON" | b"PRN" | b"AUX" | b"NUL" => true,
        [b'C', b'O', b'M', n] | [b'L', b'P', b'T', n] => (b'1'..=b'9').contains(n),
        _ => false,
    };
    if is_windows_device {
        format!("_{trimmed}")
    } else {
        trimmed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use spool_library::{AudioTrack, Game, Kind, SCHEMA, Video};

    fn sample_sidecar(game: &str, kind: Kind) -> Sidecar {
        Sidecar {
            schema: SCHEMA,
            id: "01JF3Z8Q7X5K2M9N4P6R8T0V1W".into(),
            kind,
            created_at: "2026-12-12T20:04:33Z".parse().unwrap(),
            game: Game {
                name: game.into(),
                exe: None,
                steam_app_id: None,
            },
            duration_ms: 30_000,
            video: Video {
                codec: "h264".into(),
                width: 1920,
                height: 1080,
                fps: 60,
                hdr: false,
            },
            audio_tracks: vec![AudioTrack {
                label: "system audio".into(),
                codec: "aac".into(),
            }],
            tags: Vec::new(),
            favorite: false,
            title: None,
            notes: None,
            markers_ms: Vec::new(),
            path: None,
            sha256: None,
        }
    }

    #[test]
    fn builds_normalized_remote_paths() {
        let sidecar = sample_sidecar("Screeps: World?", Kind::Clip);
        let local_path = Path::new("Videos").join("2026-12-12_21-04-33.mp4");
        let paths = remote_paths("/Spool/", &sidecar, &local_path);
        assert_eq!(
            paths.media,
            "Spool/Screeps_ World_/2026-12/2026-12-12_21-04-33.mp4"
        );
        assert_eq!(
            paths.sidecar,
            "Spool/Screeps_ World_/2026-12/2026-12-12_21-04-33.spool.json"
        );
        assert_eq!(
            paths.thumbnail,
            "Spool/Screeps_ World_/2026-12/2026-12-12_21-04-33.jpg"
        );
    }

    #[test]
    fn handles_reserved_names_and_empty_prefix() {
        let sidecar = sample_sidecar("CON", Kind::Screenshot);
        let paths = remote_paths("", &sidecar, Path::new("shot.png"));
        assert_eq!(paths.media, "_CON/2026-12/shot.png");
        assert_eq!(
            media_path_from_remote_sidecar(&paths.sidecar, "png").as_deref(),
            Some("_CON/2026-12/shot.png")
        );
    }
}
