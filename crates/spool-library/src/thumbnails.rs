//! Thumbnails (LIB-03): one JPEG per clip, `<id>.jpg` in the local cache
//! (`paths::thumbnails_dir`), made in the background by a decoder the caller
//! hands in (`spool-gpu` on Windows) and deleted once its clip leaves the
//! index ([ADR-0018](../../docs/adr/0018-thumbnails.md)).

use std::collections::HashSet;
use std::fmt::Display;
use std::fs;
use std::path::{Path, PathBuf};

use tracing::{debug, warn};

use crate::LibraryError;
use crate::index::{Clip, Library, Query};
use crate::sidecar::Kind;

/// The width of a thumbnail, in pixels; its height keeps the clip's aspect.
pub const THUMBNAIL_WIDTH: u32 = 480;

/// Where the thumbnail of the clip `id` is, in `dir`.
pub fn thumbnail_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.jpg"))
}

impl Library {
    /// Brings the thumbnails in `dir` in line with the index: `make(clip,
    /// thumbnail)` writes each one missing, newest clip first, and every
    /// other file in `dir` (a deleted clip's thumbnail, a `.part` left by a
    /// crash) is deleted. Screenshots get none: they are images already.
    /// Returns how many thumbnails were made. A clip `make` fails on is
    /// logged and tried again next time.
    // ponytail: a clip that never decodes is tried, and logged, on every
    // call; remember failures if such clips turn up.
    pub fn update_thumbnails<E: Display>(
        &self,
        dir: &Path,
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
            if thumbnail.exists() {
                continue;
            }
            match make(clip, &thumbnail) {
                Ok(()) => made += 1,
                Err(e) => warn!("no thumbnail for {}: {e}", clip.path.display()),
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
            library.add(&clip, &sidecar).unwrap();
        }
        fs::create_dir_all(&thumbnails).unwrap();
        // `a` has one already; a deleted clip's, and a crash's leftover.
        for name in ["a.jpg", "gone.jpg", "x.jpg.part"] {
            fs::write(thumbnails.join(name), b"").unwrap();
        }

        let mut asked = Vec::new();
        let made = library.update_thumbnails(&thumbnails, |clip, path| {
            asked.push(clip.sidecar.id.clone());
            fs::write(path, b"").map_err(|e| e.to_string())
        });
        assert_eq!((made.unwrap(), asked), (1, vec!["b".to_owned()]));
        assert_eq!(files(&thumbnails), ["a.jpg", "b.jpg"]);

        // A failure is logged, not returned, and tried again next time.
        fs::remove_file(thumbnails.join("b.jpg")).unwrap();
        let mut tries = 0;
        for _ in 0..2 {
            let made = library.update_thumbnails(&thumbnails, |_, _| {
                tries += 1;
                Err("corrupt")
            });
            assert_eq!(made.unwrap(), 0);
        }
        assert_eq!(tries, 2);
        drop(library);
        fs::remove_dir_all(&dir).unwrap();
    }
}
