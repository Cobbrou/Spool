//! Per-clip `.spool.json` sidecars (LIB-02, ADR-0022): what Spool knows about
//! a clip, stored in local app data (`%LOCALAPPDATA%\Spool\sidecars`) so the
//! user's video folder holds only video and screenshot files. Readers ignore
//! fields they do not know, so new fields only need a default; anything else
//! bumps [`SCHEMA`].

use std::fs;
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use spool_core::config::write_atomic;
use spool_core::paths;

use crate::LibraryError;

/// The sidecar format this Spool writes, and the newest it reads.
pub const SCHEMA: u32 = 1;

const EXTENSION: &str = "spool.json";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sidecar {
    pub schema: u32,
    /// A ULID ([`new_id`]): the clip's identity on every PC and backend.
    pub id: String,
    /// A clip, or a screenshot (LIB-09): `duration_ms` 0, `video.codec`
    /// `png`, no audio track. Absent from sidecars older than screenshots.
    #[serde(default)]
    pub kind: Kind,
    pub created_at: Timestamp,
    pub game: Game,
    pub duration_ms: u64,
    pub video: Video,
    /// One per audio track of the clip, in its order.
    pub audio_tracks: Vec<AudioTrack>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub favorite: bool,
    /// A title the user gave the clip (LIB-12); `None`: named after its game
    /// and date.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Free-form notes the user wrote about the clip (LIB-12).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    /// Moments marked with the marker hotkey (BUF-07), in milliseconds from
    /// the clip's start.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers_ms: Vec<u64>,
    /// Absolute path to the media file this sidecar describes (ADR-0022),
    /// allowing `Library::rebuild` to locate clips from appdata sidecars.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
    /// Lowercase hex SHA-256 of the media file, computed for external storage
    /// upload verification (phase 3, STO-08).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Clip,
    Screenshot,
}

impl Kind {
    /// The extension of its file.
    pub fn extension(self) -> &'static str {
        match self {
            Kind::Clip => "mp4",
            Kind::Screenshot => "png",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Game {
    pub name: String,
    /// The executable, when the game is known by one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exe: Option<String>,
    /// When Steam installed it (GAME-01).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steam_app_id: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Video {
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    /// True when the clip was captured and encoded in 10-bit HDR (BT.2020 PQ,
    /// CAP-06). Absent in older and SDR sidecars.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hdr: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AudioTrack {
    /// What the track holds: `system audio`, `microphone`.
    pub label: String,
    pub codec: String,
}

/// Legacy adjacent sidecar path (`<folder>/<name>.spool.json`, ADR-0016),
/// still read for backwards compatibility and cleaned up on edit/delete.
pub fn legacy_sidecar_path(clip: &Path) -> PathBuf {
    clip.with_extension(EXTENSION)
}

/// Stable FNV-1a 64-bit hash used to map a clip's absolute path to a unique
/// file name in [`paths::sidecars_dir`].
fn path_hash(clip: &Path) -> u64 {
    let abs = std::path::absolute(clip).unwrap_or_else(|_| clip.to_owned());
    let key = abs.to_string_lossy();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in key.bytes() {
        let normalized = if cfg!(target_os = "windows") {
            byte.to_ascii_lowercase()
        } else {
            byte
        };
        hash ^= u64::from(normalized);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Sidecar path for `clip` in `%LOCALAPPDATA%\Spool\sidecars` (ADR-0022),
/// falling back to the legacy adjacent path only if the data dir is unavailable.
pub fn sidecar_path(clip: &Path) -> PathBuf {
    let Some(dir) = paths::sidecars_dir() else {
        return legacy_sidecar_path(clip);
    };
    let stem = clip.file_stem().and_then(|s| s.to_str()).unwrap_or("clip");
    let safe_stem: String = stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(48)
        .collect();
    dir.join(format!("{:016x}-{safe_stem}.{EXTENSION}", path_hash(clip)))
}

/// Returns the existing sidecar path for `clip`, checking appdata first and
/// falling back to the legacy adjacent `.spool.json`.
pub fn existing_sidecar_path(clip: &Path) -> Option<PathBuf> {
    let primary = sidecar_path(clip);
    if primary.exists() {
        return Some(primary);
    }
    let legacy = legacy_sidecar_path(clip);
    if legacy.exists() {
        return Some(legacy);
    }
    None
}

/// Removes both the appdata sidecar and any legacy adjacent `.spool.json`.
pub(crate) fn remove_sidecars(clip: &Path) {
    let _ = fs::remove_file(sidecar_path(clip));
    let _ = fs::remove_file(legacy_sidecar_path(clip));
}

/// The file a sidecar of this kind describes: `<name>.spool.json` →
/// `<name>.mp4` or `<name>.png`; `None` if `sidecar` is not one.
pub(crate) fn media_path(sidecar: &Path, kind: Kind) -> Option<PathBuf> {
    let name = sidecar.file_name()?.to_str()?;
    let stem = name.strip_suffix(&format!(".{EXTENSION}"))?;
    Some(sidecar.with_file_name(format!("{stem}.{}", kind.extension())))
}

impl Sidecar {
    /// Serializes a portable sidecar suitable for uploading to external storage:
    /// omits the machine-local `path` field.
    pub fn to_portable_json(&self) -> Result<String, LibraryError> {
        let mut portable = self.clone();
        portable.path = None;
        Ok(serde_json::to_string_pretty(&portable)?)
    }

    /// Writes the sidecar of `clip`, atomically, in `%LOCALAPPDATA%\Spool\sidecars`,
    /// and returns its path.
    pub fn write(&self, clip: &Path) -> Result<PathBuf, LibraryError> {
        let path = sidecar_path(clip);
        let mut stored = self.clone();
        stored.path = Some(std::path::absolute(clip).unwrap_or_else(|_| clip.to_owned()));
        let json = serde_json::to_string_pretty(&stored)?;
        write_atomic(&path, &json).map_err(|source| LibraryError::Write {
            path: path.clone(),
            source,
        })?;
        Ok(path)
    }

    pub fn read(path: &Path) -> Result<Self, LibraryError> {
        let text = fs::read_to_string(path).map_err(|source| LibraryError::Read {
            path: path.to_owned(),
            source,
        })?;
        let parse = |source| LibraryError::Parse {
            path: path.to_owned(),
            source,
        };
        // Parse in a single pass on the normal path; only fall back to probing
        // the `schema` field if parsing fails so newer schemas still report
        // `LibraryError::Schema` instead of a generic parse error.
        #[derive(Deserialize)]
        struct Schema {
            schema: u32,
        }
        match serde_json::from_str::<Self>(&text) {
            Ok(sidecar) if sidecar.schema > SCHEMA => Err(LibraryError::Schema {
                path: path.to_owned(),
                schema: sidecar.schema,
            }),
            Ok(sidecar) => Ok(sidecar),
            Err(err) => {
                if let Ok(Schema { schema }) = serde_json::from_str(&text)
                    && schema > SCHEMA
                {
                    return Err(LibraryError::Schema {
                        path: path.to_owned(),
                        schema,
                    });
                }
                Err(parse(err))
            }
        }
    }

    /// Adds the tags it lacks (LIB-06), trimmed, blank ones skipped. Case
    /// is ignored: `Ace` is already there if `ace` is.
    pub fn add_tags<'a>(&mut self, tags: impl IntoIterator<Item = &'a str>) {
        for tag in tags.into_iter().map(str::trim) {
            if !tag.is_empty() && !self.tags.iter().any(|t| same_tag(t, tag)) {
                self.tags.push(tag.to_owned());
            }
        }
    }

    /// Removes these tags, case ignored.
    pub fn remove_tags<'a>(&mut self, tags: impl IntoIterator<Item = &'a str> + Clone) {
        self.tags
            .retain(|t| !tags.clone().into_iter().any(|tag| same_tag(t, tag)));
    }
}

/// Applies `change` to the sidecar of `clip` and writes it back, leaving
/// the index alone: [`Library::edit`](crate::Library::edit) updates both.
/// Transparently migrates a legacy adjacent `.spool.json` into appdata.
pub fn edit_sidecar(
    clip: &Path,
    change: impl FnOnce(&mut Sidecar),
) -> Result<Sidecar, LibraryError> {
    let primary = sidecar_path(clip);
    let legacy = legacy_sidecar_path(clip);
    let (source_path, migrated) = if primary.exists() {
        (primary, false)
    } else if legacy.exists() {
        (legacy.clone(), true)
    } else {
        return Err(LibraryError::NoSidecar {
            clip: clip.to_owned(),
        });
    };
    let mut sidecar = Sidecar::read(&source_path)?;
    change(&mut sidecar);
    sidecar.path = Some(std::path::absolute(clip).unwrap_or_else(|_| clip.to_owned()));
    sidecar.write(clip)?;
    if migrated {
        let _ = fs::remove_file(legacy);
    }
    Ok(sidecar)
}

fn same_tag(a: &str, b: &str) -> bool {
    fold(a) == fold(b)
}

/// How tags and game names compare: trimmed, case ignored.
pub(crate) fn fold(text: &str) -> String {
    text.trim().to_lowercase()
}

/// A new ULID: 48 bits of milliseconds since 1970, then 80 random bits, in
/// Crockford's base 32. Two IDs of different milliseconds sort by time.
pub fn new_id(at: Timestamp) -> Result<String, LibraryError> {
    const DIGITS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    let mut random = [0u8; 10];
    getrandom::fill(&mut random).map_err(LibraryError::Random)?;
    let ms = u128::try_from(at.as_millisecond()).unwrap_or(0) & ((1 << 48) - 1);
    let value = random.iter().fold(ms, |v, &b| v << 8 | u128::from(b));
    // 26 digits of 5 bits: the first holds the top 3 of the 128.
    Ok((0..26)
        .map(|i| char::from(DIGITS[(value >> (125 - 5 * i)) as usize & 31]))
        .collect())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn sample(id: &str) -> Sidecar {
        Sidecar {
            schema: SCHEMA,
            id: id.into(),
            kind: Kind::Clip,
            created_at: "2026-12-12T20:04:33Z".parse().unwrap(),
            game: Game {
                name: "Desktop".into(),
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

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("spool-sidecar-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn round_trips_in_appdata_without_touching_video_folder() {
        let dir = temp("round-trip");
        let clip = dir.join("2026-12-12_21-04-33.mp4");
        let path = sample("A").write(&clip).unwrap();
        assert!(!legacy_sidecar_path(&clip).exists());
        assert!(path.exists());
        assert_eq!(
            media_path(&legacy_sidecar_path(&clip), Kind::Clip),
            Some(clip.clone())
        );
        assert_eq!(
            media_path(&legacy_sidecar_path(&clip), Kind::Screenshot),
            Some(dir.join("2026-12-12_21-04-33.png"))
        );
        let mut expected = sample("A");
        expected.path = Some(std::path::absolute(&clip).unwrap());
        assert_eq!(Sidecar::read(&path).unwrap(), expected);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn reads_older_and_refuses_newer_schemas() {
        let dir = temp("schema");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.spool.json");
        // Unknown fields from a later version of schema 1, missing defaults.
        let mut json = serde_json::to_value(sample("A")).unwrap();
        json["markers"] = serde_json::json!([]);
        json.as_object_mut().unwrap().remove("tags");
        json.as_object_mut().unwrap().remove("kind");
        fs::write(&path, json.to_string()).unwrap();
        assert_eq!(Sidecar::read(&path).unwrap(), sample("A"));

        fs::write(&path, r#"{"schema": 2, "id": 7}"#).unwrap();
        assert!(matches!(
            Sidecar::read(&path),
            Err(LibraryError::Schema { schema: 2, .. })
        ));
        fs::write(&path, "{}").unwrap();
        assert!(matches!(
            Sidecar::read(&path),
            Err(LibraryError::Parse { .. })
        ));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn tags_ignore_case_blanks_and_repeats() {
        let mut sidecar = sample("A");
        sidecar.add_tags([" ace", "Clutch", "", "ACE", "clutch "]);
        assert_eq!(sidecar.tags, ["ace", "Clutch"]);
        sidecar.add_tags(["Été"]);
        sidecar.remove_tags(["CLUTCH", "été", "missing"]);
        assert_eq!(sidecar.tags, ["ace"]);
    }

    #[test]
    fn ids_are_ulids_sorted_by_time() {
        let at = |s: &str| s.parse::<Timestamp>().unwrap();
        let first = new_id(at("2026-12-12T20:04:33Z")).unwrap();
        let second = new_id(at("2026-12-12T20:04:33.001Z")).unwrap();
        assert_eq!(first.len(), 26);
        assert!(first < second);
        assert_ne!(first, new_id(at("2026-12-12T20:04:33Z")).unwrap());
        // 1 ms after 1970: the time digits are 0…01.
        assert!(
            new_id(at("1970-01-01T00:00:00.001Z"))
                .unwrap()
                .starts_with("0000000001")
        );
    }
}
