//! Trims (EDT-01) and exports (EDT-03): a new clip next to the one it is
//! made from, with a sidecar of its own, made from that clip's
//! ([ADR-0020](../../docs/adr/0020-lossless-trim.md)).

use std::fmt::Display;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use jiff::Timestamp;

use crate::LibraryError;
use crate::index::{Clip, Library};
use crate::sidecar::{Kind, Sidecar, existing_sidecar_path, new_id, remove_sidecars, sidecar_path};

/// Makes a trim of `clip`: `cut(trim)` writes the part kept to the free
/// path `trim`, `<name>_trim.mp4` next to it, and returns the keyframe-aligned
/// `(start, end)` range actually written. The trim gets the clip's sidecar
/// (game, tags, favorite, markers shifted into the kept range) with its own
/// ID, date and length, then enters the index if there is one. `clip` is kept.
pub fn trim_clip<E: Display>(
    library: Option<&Library>,
    clip: &Path,
    cut: impl FnOnce(&Path) -> Result<(Duration, Duration), E>,
) -> Result<Clip, LibraryError> {
    derive_clip(library, clip, "trim", "trim", |path| {
        cut(path).map(|(from, to)| (to.saturating_sub(from), Some(from)))
    })
}

/// Makes an export of `clip` the same way: `make(export)` writes it to
/// `<name>_<suffix>.mp4` next to it, such as `_discord`.
pub fn export_clip<E: Display>(
    library: Option<&Library>,
    clip: &Path,
    suffix: &str,
    make: impl FnOnce(&Path) -> Result<Duration, E>,
) -> Result<Clip, LibraryError> {
    derive_clip(library, clip, "export", suffix, |path| {
        make(path).map(|length| (length, None))
    })
}

fn derive_clip<E: Display>(
    library: Option<&Library>,
    clip: &Path,
    action: &'static str,
    suffix: &str,
    make: impl FnOnce(&Path) -> Result<(Duration, Option<Duration>), E>,
) -> Result<Clip, LibraryError> {
    // The index holds absolute paths, as spoold writes them.
    let clip = std::path::absolute(clip).map_err(|source| LibraryError::Read {
        path: clip.to_owned(),
        source,
    })?;
    let Some(sidecar_file) = existing_sidecar_path(&clip) else {
        return Err(LibraryError::NoSidecar { clip });
    };
    let mut sidecar = Sidecar::read(&sidecar_file)?;
    let failed = |message: String| LibraryError::Derive {
        action,
        clip: clip.clone(),
        message,
    };
    if sidecar.kind != Kind::Clip {
        return Err(failed(format!("a screenshot has no video to {action}")));
    }
    let path = free_path(&clip, suffix);
    let (length, trim_start) = match make(&path) {
        Ok(result) => result,
        Err(e) => {
            let _ = fs::remove_file(&path);
            return Err(failed(e.to_string()));
        }
    };
    let now = Timestamp::now();
    let duration_ms = u64::try_from(length.as_millis()).unwrap_or(u64::MAX);
    sidecar.id = new_id(now)?;
    sidecar.created_at = now;
    sidecar.duration_ms = duration_ms;
    sidecar.path = Some(path.clone());
    sidecar.sha256 = None;
    if action == "export" {
        // Exports re-encode to SDR H.264 (with HDR → SDR tone-mapping, CAP-07).
        sidecar.video.codec = "h264".into();
        sidecar.video.hdr = false;
    }
    // BUF-07: keep markers that fall inside the trimmed range, shifted to the
    // new clip's start.
    if let Some(start) = trim_start {
        let start_ms = u64::try_from(start.as_millis()).unwrap_or(u64::MAX);
        let end_ms = start_ms.saturating_add(duration_ms);
        sidecar.markers_ms = sidecar
            .markers_ms
            .into_iter()
            .filter(|&m| (start_ms..=end_ms).contains(&m))
            .map(|m| m - start_ms)
            .collect();
    }
    let recorded = sidecar
        .write(&path)
        .and_then(|_| library.map_or(Ok(()), |library| library.add(&path, &sidecar)));
    if let Err(e) = recorded {
        // A trim or export without its sidecar would be outside the library:
        // the clip it comes from is still there to make it again.
        remove_sidecars(&path);
        let _ = fs::remove_file(&path);
        return Err(e);
    }
    Ok(Clip { path, sidecar })
}

/// `<name>_<suffix>.mp4` next to `clip`, or `_<suffix>_2`, `_<suffix>_3`…
/// if taken by a file or a sidecar.
fn free_path(clip: &Path, suffix: &str) -> PathBuf {
    let stem = clip.file_stem().unwrap_or_default().to_string_lossy();
    let mut path = clip.with_file_name(format!("{stem}_{suffix}.mp4"));
    let mut n = 1;
    while path.exists() || sidecar_path(&path).exists() {
        n += 1;
        path = clip.with_file_name(format!("{stem}_{suffix}_{n}.mp4"));
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Query;
    use crate::sidecar::tests::sample;

    #[test]
    fn records_a_trim_beside_its_clip() {
        let dir = std::env::temp_dir().join(format!("spool-trim-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let clip = dir.join("a.mp4");
        fs::write(&clip, b"clip").unwrap();
        let mut original = sample("A");
        original.tags = vec!["ace".into()];
        original.favorite = true;
        original.sha256 = Some("deadbeef".into());
        original.markers_ms = vec![500, 1000, 1800, 2500, 3000];
        original.write(&clip).unwrap();
        let library = Library::open(&dir.join("library.db")).unwrap();

        let cut = |path: &Path| {
            fs::write(path, b"trim")
                .map(|()| (Duration::from_millis(1000), Duration::from_millis(2500)))
        };
        let export_make =
            |path: &Path| fs::write(path, b"export").map(|()| Duration::from_millis(1500));
        let first = trim_clip(Some(&library), &clip, cut).unwrap();
        assert_eq!(first.path, dir.join("a_trim.mp4"));
        assert_ne!(first.sidecar.id, "A");
        assert_eq!(first.sidecar.duration_ms, 1500);
        assert_eq!(first.sidecar.sha256, None);
        assert_eq!(first.sidecar.markers_ms, vec![0, 800, 1500]);
        assert_eq!(
            (first.sidecar.tags.as_slice(), first.sidecar.favorite),
            (&["ace".to_owned()][..], true)
        );
        assert_eq!(
            Sidecar::read(&sidecar_path(&first.path)).unwrap(),
            first.sidecar
        );
        assert_eq!(library.list(&Query::default()).unwrap(), [first]);

        let second = trim_clip(None, &clip, cut).unwrap();
        assert_eq!(second.path, dir.join("a_trim_2.mp4"));
        let export = export_clip(None, &clip, "discord", export_make).unwrap();
        assert_eq!(export.path, dir.join("a_discord.mp4"));
        assert_eq!(export.sidecar.markers_ms, vec![500, 1000, 1800, 2500, 3000]);

        // A failed cut leaves no sidecar; a screenshot is refused.
        let error = trim_clip(None, &clip, |_| Err("no frame")).unwrap_err();
        assert!(error.to_string().contains("no frame"), "{error}");
        assert!(!dir.join("a_trim_3.spool.json").exists());
        let mut shot = sample("B");
        shot.kind = Kind::Screenshot;
        shot.write(&dir.join("b.png")).unwrap();
        assert!(trim_clip(None, &dir.join("b.png"), cut).is_err());
        assert!(matches!(
            trim_clip(None, &dir.join("missing.mp4"), cut),
            Err(LibraryError::NoSidecar { .. })
        ));

        drop(library);
        fs::remove_dir_all(&dir).unwrap();
    }
}
