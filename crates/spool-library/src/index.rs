//! `library.db` (LIB-01): one row per clip, for the library to sort and
//! filter thousands of clips without reading their sidecars. A cache: the
//! sidecars hold the truth and [`Library::rebuild`] restores it from them.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, params};
use rusqlite_migration::{M, Migrations};
use tracing::warn;

use crate::LibraryError;
use crate::sidecar::{Sidecar, clip_path, edit_sidecar};

/// Append only: an applied migration never changes.
const MIGRATIONS: &[&str] = &["CREATE TABLE clips (
        id TEXT PRIMARY KEY,
        path TEXT NOT NULL UNIQUE,
        created_at INTEGER NOT NULL, -- Unix milliseconds
        game TEXT NOT NULL,
        duration_ms INTEGER NOT NULL,
        favorite INTEGER NOT NULL,
        sidecar TEXT NOT NULL        -- the whole sidecar, as JSON
    );
    CREATE INDEX clips_by_date ON clips (created_at);"];

pub struct Library {
    db: Connection,
}

impl Library {
    /// Opens the index at `path`, creating or migrating it.
    pub fn open(path: &Path) -> Result<Self, LibraryError> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(|source| LibraryError::Write {
                path: dir.to_owned(),
                source,
            })?;
        }
        let open = |source| LibraryError::Open {
            path: path.to_owned(),
            source,
        };
        let mut db = Connection::open(path).map_err(open)?;
        db.pragma_update(None, "journal_mode", "WAL")
            .map_err(open)?;
        // spoold and `spool` (later the UI) write it at the same time.
        db.busy_timeout(Duration::from_secs(5)).map_err(open)?;
        Migrations::new(MIGRATIONS.iter().map(|sql| M::up(sql)).collect())
            .to_latest(&mut db)
            .map_err(|source| LibraryError::Migrate {
                path: path.to_owned(),
                source,
            })?;
        Ok(Self { db })
    }

    pub fn count(&self) -> Result<i64, LibraryError> {
        Ok(self
            .db
            .query_row("SELECT COUNT(*) FROM clips", [], |row| row.get(0))?)
    }

    /// Indexes the clip at `clip`, or updates it (same ID or same path).
    pub fn add(&self, clip: &Path, sidecar: &Sidecar) -> Result<(), LibraryError> {
        insert(&self.db, clip, sidecar)
    }

    /// Applies `change` to the sidecar of `clip` (tags, favorite: LIB-06),
    /// writes it back, then updates the index. Returns the new sidecar.
    pub fn edit(
        &self,
        clip: &Path,
        change: impl FnOnce(&mut Sidecar),
    ) -> Result<Sidecar, LibraryError> {
        // The index holds absolute paths, as spoold writes them.
        let clip = std::path::absolute(clip).map_err(|source| LibraryError::Read {
            path: clip.to_owned(),
            source,
        })?;
        let sidecar = edit_sidecar(&clip, change)?;
        self.add(&clip, &sidecar)?;
        Ok(sidecar)
    }

    /// Replaces the index with the clips under `folder` that have a sidecar,
    /// and returns how many. An unreadable sidecar is logged and skipped.
    pub fn rebuild(&mut self, folder: &Path) -> Result<usize, LibraryError> {
        let mut sidecars = Vec::new();
        match find_sidecars(folder, &mut sidecars) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                return Err(LibraryError::Read {
                    path: folder.to_owned(),
                    source: e,
                });
            }
            _ => {}
        }
        let db = self.db.transaction()?;
        db.execute("DELETE FROM clips", [])?;
        let mut count = 0;
        for path in sidecars {
            // The sidecar of a clip deleted by hand describes nothing.
            let Some(clip) = clip_path(&path).filter(|clip| clip.exists()) else {
                continue;
            };
            match Sidecar::read(&path) {
                Ok(sidecar) => {
                    insert(&db, &clip, &sidecar)?;
                    count += 1;
                }
                Err(e) => warn!("{e}: not in the library"),
            }
        }
        db.commit()?;
        Ok(count)
    }
}

fn insert(db: &Connection, clip: &Path, sidecar: &Sidecar) -> Result<(), LibraryError> {
    db.execute(
        "INSERT OR REPLACE INTO clips (id, path, created_at, game, duration_ms, favorite, sidecar)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            sidecar.id,
            clip.to_string_lossy(),
            sidecar.created_at.as_millisecond(),
            sidecar.game.name,
            i64::try_from(sidecar.duration_ms).unwrap_or(i64::MAX),
            sidecar.favorite,
            serde_json::to_string(sidecar)?,
        ],
    )?;
    Ok(())
}

/// Every `*.spool.json` under `dir`, at any depth.
fn find_sidecars(dir: &Path, found: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            find_sidecars(&path, found)?;
        } else if clip_path(&path).is_some() {
            found.push(path);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidecar::sidecar_path;
    use crate::sidecar::tests::sample;

    #[test]
    fn rebuilds_from_the_sidecars() {
        let dir = std::env::temp_dir().join(format!("spool-index-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let clips = dir.join("clips");
        let mut library = Library::open(&dir.join("library.db")).unwrap();
        assert_eq!(library.rebuild(&clips).unwrap(), 0, "no clips folder yet");

        // Two clips, one saved twice (same ID), one sidecar whose clip is gone.
        let a = clips.join("Desktop/2026-12/a.mp4");
        let b = clips.join("Game/2026-11/b.mp4");
        for (clip, id) in [(&a, "A"), (&b, "B"), (&clips.join("gone.mp4"), "C")] {
            sample(id).write(clip).unwrap();
        }
        fs::write(&a, b"").unwrap();
        fs::write(&b, b"").unwrap();
        library.add(&a, &sample("A")).unwrap();
        library.add(&a, &sample("A")).unwrap();
        assert_eq!(library.count().unwrap(), 1);

        assert_eq!(library.rebuild(&clips).unwrap(), 2);
        assert_eq!(library.count().unwrap(), 2);

        // Reopened, migrations already applied: the rows are still there.
        drop(library);
        let library = Library::open(&dir.join("library.db")).unwrap();
        assert_eq!(library.count().unwrap(), 2);
        drop(library);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn edits_reach_the_sidecar_and_the_index() {
        let dir = std::env::temp_dir().join(format!("spool-edit-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let library = Library::open(&dir.join("library.db")).unwrap();
        let clip = dir.join("a.mp4");
        assert!(matches!(
            library.edit(&clip, |s| s.favorite = true),
            Err(LibraryError::NoSidecar { .. })
        ));

        sample("A").write(&clip).unwrap();
        let edited = library
            .edit(&clip, |s| {
                s.favorite = true;
                s.add_tags(["ace"]);
            })
            .unwrap();
        assert_eq!(Sidecar::read(&sidecar_path(&clip)).unwrap(), edited);
        let row: (bool, String) = library
            .db
            .query_row(
                "SELECT favorite, json_extract(sidecar, '$.tags') FROM clips WHERE id = 'A'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(row, (true, r#"["ace"]"#.to_owned()));
        drop(library);
        fs::remove_dir_all(&dir).unwrap();
    }
}
