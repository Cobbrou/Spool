//! Thumbnails (LIB-03): one JPEG per clip, `<id>.jpg` in the local cache
//! (`paths::thumbnails_dir`), made in the background by a decoder the caller
//! hands in (`spool-gpu` on Windows) and deleted once its clip leaves the
//! index ([ADR-0018](../../docs/adr/0018-thumbnails.md)).

use std::collections::{HashMap, HashSet};
use std::fmt::Display;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use tracing::{debug, warn};

use crate::LibraryError;
use crate::index::{Clip, Library, Query};
use crate::sidecar::Kind;

/// The width of a thumbnail, in pixels; its height keeps the clip's aspect.
pub const THUMBNAIL_WIDTH: u32 = 480;

/// Where the thumbnail of the clip `id` is, in `dir`.
///
/// Sanitizes `id` so a crafted or untrusted sidecar ID cannot escape `dir` via
/// path separators or `..` components.
pub fn thumbnail_path(dir: &Path, id: &str) -> PathBuf {
    let safe_id: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let stem = if safe_id.is_empty() { "_" } else { &safe_id };
    dir.join(format!("{stem}.jpg"))
}

impl Library {
    /// Brings the thumbnails in `dir` in line with the index: `make(clip,
    /// thumbnail)` writes each one missing, newest clip first, and every
    /// other file in `dir` (a deleted clip's thumbnail, a `.part` left by a
    /// crash) is deleted. Screenshots get none: they are images already.
    /// Returns how many thumbnails were made. A clip `make` fails on is
    /// logged and noted in `failed` with the time its file was modified
    /// (LIB-11): it is tried again only once that file changes, so a clip
    /// that never decodes is not decoded, and logged, on every call.
    pub fn update_thumbnails<E: Display>(
        &self,
        dir: &Path,
        failed: &mut HashMap<String, SystemTime>,
        mut make: impl FnMut(&Clip, &Path) -> Result<(), E>,
    ) -> Result<usize, LibraryError> {
        fs::create_dir_all(dir).map_err(|source| LibraryError::Write {
            path: dir.to_owned(),
            source,
        })?;
        let clips = self.list(&Query::default())?;
        let wanted: HashSet<PathBuf> = clips
            .iter()
            .filter(|clip| clip.sidecar.kind == Kind::Clip)
            .map(|clip| thumbnail_path(dir, &clip.sidecar.id))
            .collect();
        let entries = fs::read_dir(dir).map_err(|source| LibraryError::Read {
            path: dir.to_owned(),
            source,
        })?;
        for path in entries.flatten().map(|entry| entry.path()) {
            if !wanted.contains(&path)
                && let Err(e) = fs::remove_file(&path)
            {
                debug!("cannot delete {}: {e}", path.display());
            }
        }
        let mut made = 0;
        for clip in clips.iter().filter(|clip| clip.sidecar.kind == Kind::Clip) {
            let thumbnail = thumbnail_path(dir, &clip.sidecar.id);
            let modified = fs::metadata(&clip.path).and_then(|m| m.modified()).ok();
            if thumbnail.exists()
                || modified.is_some() && failed.get(&clip.sidecar.id) == modified.as_ref()
            {
                continue;
            }
            match make(clip, &thumbnail) {
                Ok(()) => made += 1,
                Err(e) => {
                    warn!("no thumbnail for {}: {e}", clip.path.display());
                    if let Some(modified) = modified {
                        failed.insert(clip.sidecar.id.clone(), modified);
                    }
                }
            }
        }
        Ok(made)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidecar::tests::sample;

    fn files(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn makes_the_missing_thumbnails_and_deletes_the_others() {
        let dir = std::env::temp_dir().join(format!("spool-thumbnails-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let thumbnails = dir.join("thumbnails");
        let library = Library::open(&dir.join("library.db")).unwrap();
        for (id, kind) in [
            ("a", Kind::Clip),
            ("b", Kind::Clip),
            ("c", Kind::Screenshot),
        ] {
            let mut sidecar = sample(id);
            sidecar.kind = kind;
            let clip = dir.join(format!("{id}.{}", kind.extension()));
            fs::write(&clip, b"").unwrap();
            library.add(&clip, &sidecar).unwrap();
        }
        fs::create_dir_all(&thumbnails).unwrap();
        let mut failed = HashMap::new();
        // `a` has one already; a deleted clip's, and a crash's leftover.
        for name in ["a.jpg", "gone.jpg", "x.jpg.part"] {
            fs::write(thumbnails.join(name), b"").unwrap();
        }

        let mut asked = Vec::new();
        let made = library.update_thumbnails(&thumbnails, &mut failed, |clip, path| {
            asked.push(clip.sidecar.id.clone());
            fs::write(path, b"").map_err(|e| e.to_string())
        });
        assert_eq!((made.unwrap(), asked), (1, vec!["b".to_owned()]));
        assert_eq!(files(&thumbnails), ["a.jpg", "b.jpg"]);

        // A failure is logged, not returned, and tried again only once the
        // clip's file changes (LIB-11).
        fs::remove_file(thumbnails.join("b.jpg")).unwrap();
        let mut tries = 0;
        let mut update = |failed: &mut HashMap<_, _>| {
            let made = library.update_thumbnails(&thumbnails, failed, |_, _| {
                tries += 1;
                Err("corrupt")
            });
            assert_eq!(made.unwrap(), 0);
        };
        update(&mut failed);
        update(&mut failed);
        fs::File::options()
            .write(true)
            .open(dir.join("b.mp4"))
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH)
            .unwrap();
        update(&mut failed);
        assert_eq!(tries, 2);
        drop(library);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn thumbnail_path_neutralizes_path_traversal() {
        let dir = Path::new("thumbs");
        let safe = thumbnail_path(dir, "../../etc/passwd");
        assert_eq!(safe.parent(), Some(dir));
        assert!(!safe.to_string_lossy().contains(".."));
        assert_eq!(
            thumbnail_path(dir, "01JABC_123-x"),
            dir.join("01JABC_123-x.jpg")
        );
    }
}
