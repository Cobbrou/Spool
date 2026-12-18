//! `library.db` (LIB-01): one row per clip, for the library to sort and
//! filter thousands of clips without reading their sidecars. A cache: the
//! sidecars hold the truth and [`Library::rebuild`] restores it from them.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use jiff::Timestamp;
use rusqlite::functions::FunctionFlags;
use rusqlite::{Connection, params};
use rusqlite_migration::{M, Migrations};
use tracing::warn;

use crate::LibraryError;
use crate::sidecar::{
    Kind, Sidecar, edit_sidecar, fold, legacy_sidecar_path, media_path, remove_sidecars,
    sidecar_path,
};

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

/// Which clips [`Library::list`] returns, and in what order (LIB-05). The
/// default lists every clip, newest first.
#[derive(Clone, Debug, Default)]
pub struct Query {
    /// The game's name, case ignored.
    pub game: Option<String>,
    /// Tags the clip must all have, case ignored.
    pub tags: Vec<String>,
    pub favorites_only: bool,
    /// Clips saved at or after this time.
    pub since: Option<Timestamp>,
    /// Clips saved before this time.
    pub until: Option<Timestamp>,
    pub min_duration_ms: Option<u64>,
    pub max_duration_ms: Option<u64>,
    /// Text found in the game's name or in a tag, case ignored.
    pub search: Option<String>,
    /// Clips or screenshots only (LIB-09).
    pub kind: Option<Kind>,
    pub sort: Sort,
    pub limit: Option<usize>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Newest,
    Oldest,
    Longest,
    Shortest,
    /// By game name, then newest first.
    Game,
}

/// A clip of the library: where it is and its sidecar.
#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub path: PathBuf,
    pub sidecar: Sidecar,
}

impl Library {
    /// Opens the index at `path`, creating or migrating it. An index SQLite
    /// finds corrupt on the way (LIB-11) is set aside as `library.db.corrupt`
    /// and a new, empty one takes its place: the caller rebuilds it from the
    /// sidecars, as it does a new index.
    pub fn open(path: &Path) -> Result<Self, LibraryError> {
        match Self::connect(path) {
            Err(e) if e.is_corrupt() => {
                warn!("{e}: setting it aside, the index is rebuilt from the sidecars");
                set_aside(path)?;
                Self::connect(path)
            }
            result => result,
        }
    }

    /// [`Library::open`], then `PRAGMA quick_check` over every page: corruption
    /// that the schema reads at open do not reach. It reads the whole index,
    /// so spoold runs it once, at start, not every opening.
    // ponytail: corruption that appears while spoold runs is caught at its
    // next start; recover on SQLITE_CORRUPT from any query if it turns up.
    pub fn open_checked(path: &Path) -> Result<Self, LibraryError> {
        let library = Self::open(path)?;
        match library.quick_check() {
            Ok(None) => return Ok(library),
            Ok(Some(report)) => warn!("library index {} is corrupt: {report}", path.display()),
            Err(e) if e.is_corrupt() => warn!("{e}"),
            Err(e) => return Err(e),
        }
        warn!("setting it aside, the index is rebuilt from the sidecars");
        // Windows cannot rename a file that is still open.
        drop(library);
        set_aside(path)?;
        Self::connect(path)
    }

    /// `PRAGMA quick_check` over every page, without repairing: `None` when
    /// the index is sound, else SQLite's first finding (`spool doctor`).
    pub fn quick_check(&self) -> Result<Option<String>, LibraryError> {
        let report: String = self
            .db
            .query_row("PRAGMA quick_check(1)", [], |row| row.get(0))?;
        Ok((report != "ok").then_some(report))
    }

    fn connect(path: &Path) -> Result<Self, LibraryError> {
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
        // SQLite's own lower() only knows ASCII: `Été` must match `été`.
        db.create_scalar_function(
            "fold",
            1,
            FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
            |ctx| Ok(ctx.get::<Option<String>>(0)?.map(|text| fold(&text))),
        )
        .map_err(open)?;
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

    /// The clips that match `query`, sorted (LIB-05).
    pub fn list(&self, query: &Query) -> Result<Vec<Clip>, LibraryError> {
        let order = match query.sort {
            Sort::Newest => "created_at DESC",
            Sort::Oldest => "created_at ASC",
            Sort::Longest => "duration_ms DESC, created_at DESC",
            Sort::Shortest => "duration_ms ASC, created_at DESC",
            Sort::Game => "fold(game), created_at DESC",
        };
        // A filter left to NULL lets every clip through.
        let sql = format!(
            "SELECT path, sidecar FROM clips WHERE
                (?1 IS NULL OR fold(game) = fold(?1))
                AND (?2 IS NULL OR NOT EXISTS (SELECT 1 FROM json_each(?2) AS wanted WHERE NOT EXISTS (
                    SELECT 1 FROM json_each(sidecar, '$.tags') AS tag
                    WHERE fold(tag.value) = fold(wanted.value))))
                AND (NOT ?3 OR favorite)
                AND (?4 IS NULL OR created_at >= ?4)
                AND (?5 IS NULL OR created_at < ?5)
                AND (?6 IS NULL OR duration_ms >= ?6)
                AND (?7 IS NULL OR duration_ms <= ?7)
                AND (?8 IS NULL OR instr(fold(game), fold(?8)) OR EXISTS (
                    SELECT 1 FROM json_each(sidecar, '$.tags') AS tag
                    WHERE instr(fold(tag.value), fold(?8)))
                    OR instr(fold(coalesce(json_extract(sidecar, '$.title'), '')), fold(?8))
                    OR instr(fold(coalesce(json_extract(sidecar, '$.notes'), '')), fold(?8)))
                AND (?10 IS NULL OR coalesce(json_extract(sidecar, '$.kind'), 'clip') = ?10)
             ORDER BY {order} LIMIT ?9"
        );
        let tags_json = (!query.tags.is_empty())
            .then(|| serde_json::to_string(&query.tags))
            .transpose()?;
        let ms = |d: Option<u64>| d.map(|d| i64::try_from(d).unwrap_or(i64::MAX));
        let mut statement = self.db.prepare(&sql)?;
        let rows = statement.query_map(
            params![
                query.game,
                tags_json,
                query.favorites_only,
                query.since.map(Timestamp::as_millisecond),
                query.until.map(Timestamp::as_millisecond),
                ms(query.min_duration_ms),
                ms(query.max_duration_ms),
                query.search,
                // A negative limit is none.
                query
                    .limit
                    .map_or(-1, |n| i64::try_from(n).unwrap_or(i64::MAX)),
                query.kind.map(|kind| match kind {
                    Kind::Clip => "clip",
                    Kind::Screenshot => "screenshot",
                }),
            ],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )?;
        rows.map(|row| {
            let (path, json) = row?;
            let path = PathBuf::from(path);
            let sidecar = serde_json::from_str(&json).map_err(|source| LibraryError::Parse {
                path: sidecar_path(&path),
                source,
            })?;
            Ok(Clip { path, sidecar })
        })
        .collect()
    }

    /// Forgets the clip with this ID; its files are the caller's.
    pub(crate) fn remove(&self, id: &str) -> Result<(), LibraryError> {
        self.db.execute("DELETE FROM clips WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Deletes `clip` from disk (media file, sidecar, optional thumbnail) and
    /// removes its row from the index. Refuses to delete files that are not
    /// present in the index; returns whether a row existed and was deleted.
    pub fn delete(&self, clip: &Path, thumbnails: Option<&Path>) -> Result<bool, LibraryError> {
        let abs = std::path::absolute(clip).unwrap_or_else(|_| clip.to_owned());
        let path_str = abs.to_string_lossy();
        let Some(clip_id): Option<String> = self
            .db
            .query_row(
                "SELECT id FROM clips WHERE path = ?1",
                [path_str.as_ref()],
                |row| row.get(0),
            )
            .ok()
        else {
            return Ok(false);
        };
        let remove_if_present = |p: &Path| -> Result<(), LibraryError> {
            match fs::remove_file(p) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(source) => Err(LibraryError::Write {
                    path: p.to_owned(),
                    source,
                }),
            }
        };
        remove_if_present(&abs)?;
        remove_if_present(&sidecar_path(&abs))?;
        remove_if_present(&legacy_sidecar_path(&abs))?;
        if let Some(dir) = thumbnails {
            let _ = remove_if_present(&crate::thumbnail_path(dir, &clip_id));
        }
        let deleted = self
            .db
            .execute("DELETE FROM clips WHERE path = ?1", [path_str.as_ref()])?;
        Ok(deleted > 0)
    }

    /// Returns whether `clip` is currently present in the index.
    pub fn contains_path(&self, clip: &Path) -> Result<bool, LibraryError> {
        let abs = std::path::absolute(clip).unwrap_or_else(|_| clip.to_owned());
        let path_str = abs.to_string_lossy();
        let exists: bool = self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM clips WHERE path = ?1)",
            [path_str.as_ref()],
            |row| row.get(0),
        )?;
        Ok(exists)
    }

    /// Removes rows whose media file no longer exists on disk (e.g. deleted
    /// outside Spool in Windows Explorer), along with their orphaned sidecars
    /// and thumbnails. Returns how many stale entries were pruned.
    pub fn prune_missing(&self, thumbnails: Option<&Path>) -> Result<usize, LibraryError> {
        let mut stmt = self.db.prepare("SELECT id, path FROM clips")?;
        let missing: Vec<(String, PathBuf)> = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    PathBuf::from(row.get::<_, String>(1)?),
                ))
            })?
            .filter_map(Result::ok)
            .filter(|(_, path)| !path.exists())
            .collect();
        drop(stmt);

        if missing.is_empty() {
            return Ok(0);
        }

        let tx = self.db.unchecked_transaction()?;
        {
            let mut del = tx.prepare("DELETE FROM clips WHERE id = ?1")?;
            for (id, path) in &missing {
                remove_sidecars(path);
                if let Some(dir) = thumbnails {
                    let _ = fs::remove_file(crate::thumbnail_path(dir, id));
                }
                del.execute([id])?;
            }
        }
        tx.commit()?;
        Ok(missing.len())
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

    /// Replaces the index with the clips under `folder` that have a sidecar
    /// (in `%LOCALAPPDATA%\Spool\sidecars` or legacy adjacent `.spool.json`),
    /// and returns how many. An unreadable sidecar is logged and skipped.
    pub fn rebuild(&mut self, folder: &Path) -> Result<usize, LibraryError> {
        let abs_folder = std::path::absolute(folder).unwrap_or_else(|_| folder.to_owned());
        let mut legacy_sidecars = Vec::new();
        match find_sidecars(&abs_folder, &mut legacy_sidecars) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                return Err(LibraryError::Read {
                    path: folder.to_owned(),
                    source: e,
                });
            }
            _ => {}
        }
        let mut appdata_sidecars = Vec::new();
        if let Some(dir) = spool_core::paths::sidecars_dir() {
            let _ = find_sidecars(&dir, &mut appdata_sidecars);
        }

        let db = self.db.transaction()?;
        db.execute("DELETE FROM clips", [])?;
        let mut seen = std::collections::HashSet::new();
        let mut count = 0;

        // First: appdata sidecars (ADR-0022) whose recorded clip lives under `folder`.
        for path in appdata_sidecars {
            let sidecar = match Sidecar::read(&path) {
                Ok(sidecar) => sidecar,
                Err(e) => {
                    warn!("{e}: not in the library");
                    continue;
                }
            };
            let Some(clip) = sidecar.path.as_ref() else {
                continue;
            };
            if clip.starts_with(&abs_folder) && clip.exists() && seen.insert(clip.clone()) {
                insert(&db, clip, &sidecar)?;
                count += 1;
            }
        }

        // Second: legacy adjacent sidecars still inside `folder` (ADR-0016).
        for path in legacy_sidecars {
            let sidecar = match Sidecar::read(&path) {
                Ok(sidecar) => sidecar,
                Err(e) => {
                    warn!("{e}: not in the library");
                    continue;
                }
            };
            if let Some(clip) = media_path(&path, sidecar.kind).filter(|clip| clip.exists())
                && seen.insert(clip.clone())
            {
                insert(&db, &clip, &sidecar)?;
                count += 1;
            }
        }
        db.commit()?;
        Ok(count)
    }
}

/// Renames a corrupt index and its WAL files to `library.db.corrupt*`, kept
/// for a bug report and replaced by the next one set aside.
fn set_aside(path: &Path) -> Result<(), LibraryError> {
    for suffix in ["", "-wal", "-shm"] {
        let mut from = path.as_os_str().to_owned();
        from.push(suffix);
        let mut to = path.as_os_str().to_owned();
        to.push(".corrupt");
        to.push(suffix);
        match fs::rename(&from, &to) {
            Err(source) if source.kind() != io::ErrorKind::NotFound => {
                return Err(LibraryError::Write {
                    path: from.into(),
                    source,
                });
            }
            _ => {}
        }
    }
    Ok(())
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
        } else if media_path(&path, Kind::Clip).is_some() {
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
        let gone = clips.join("gone.mp4");
        for (clip, id) in [(&a, "A"), (&b, "B"), (&gone, "C")] {
            sample(id).write(clip).unwrap();
        }
        fs::create_dir_all(a.parent().unwrap()).unwrap();
        fs::create_dir_all(b.parent().unwrap()).unwrap();
        fs::write(&a, b"").unwrap();
        fs::write(&b, b"").unwrap();
        // A screenshot (LIB-09): its sidecar leads to a PNG.
        let mut shot = sample("D");
        shot.kind = Kind::Screenshot;
        let png = clips.join("Desktop/2026-12/d.png");
        shot.write(&png).unwrap();
        fs::write(&png, b"").unwrap();
        library.add(&a, &sample("A")).unwrap();
        library.add(&a, &sample("A")).unwrap();
        assert_eq!(library.count().unwrap(), 1);

        assert_eq!(library.rebuild(&clips).unwrap(), 3);
        assert_eq!(library.count().unwrap(), 3);

        // Reopened, migrations already applied: the rows are still there.
        drop(library);
        let library = Library::open(&dir.join("library.db")).unwrap();
        assert_eq!(library.count().unwrap(), 3);
        drop(library);
        for clip in [&a, &b, &gone, &png] {
            remove_sidecars(clip);
        }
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

    #[test]
    fn lists_sorted_and_filtered() {
        let dir = std::env::temp_dir().join(format!("spool-list-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let library = Library::open(&dir.join("library.db")).unwrap();
        // ID, game, day of December, seconds, tags, favorite.
        let clips = [
            ("A", "Desktop", 10, 30, &["ace"][..], false),
            (
                "B",
                "Counter-Strike 2",
                11,
                60,
                &["Ace", "Clutch"][..],
                true,
            ),
            ("C", "Été Racing", 12, 15, &[][..], false),
        ];
        for (id, game, day, secs, tags, favorite) in clips {
            let mut sidecar = sample(id);
            sidecar.game.name = game.into();
            sidecar.created_at = format!("2026-12-{day}T20:00:00Z").parse().unwrap();
            sidecar.duration_ms = secs * 1000;
            sidecar.add_tags(tags.iter().copied());
            sidecar.favorite = favorite;
            if id == "C" {
                sidecar.kind = Kind::Screenshot;
            }
            // LIB-12: searched like the game and tags.
            if id == "A" {
                sidecar.title = Some("Triple kill".into());
                sidecar.notes = Some("Smoke from the bridge".into());
            }
            library
                .add(&dir.join(format!("{id}.mp4")), &sidecar)
                .unwrap();
        }
        let ids = |query: Query| -> String {
            let clips = library.list(&query).unwrap();
            clips.iter().map(|c| c.sidecar.id.as_str()).collect()
        };

        assert_eq!(ids(Query::default()), "CBA");
        assert_eq!(
            library.list(&Query::default()).unwrap()[2].path,
            dir.join("A.mp4")
        );
        let sorted = |sort| {
            ids(Query {
                sort,
                ..Query::default()
            })
        };
        assert_eq!(sorted(Sort::Oldest), "ABC");
        assert_eq!(sorted(Sort::Longest), "BAC");
        assert_eq!(sorted(Sort::Shortest), "CAB");
        assert_eq!(sorted(Sort::Game), "BAC");

        let game = |game: &str| Some(game.to_owned());
        assert_eq!(
            ids(Query {
                game: game("desktop"),
                ..Query::default()
            }),
            "A"
        );
        assert_eq!(
            ids(Query {
                game: game("ÉTÉ racing"),
                ..Query::default()
            }),
            "C"
        );
        let tags = |tags: &[&str]| tags.iter().map(|&t| t.to_owned()).collect();
        assert_eq!(
            ids(Query {
                tags: tags(&["ACE"]),
                ..Query::default()
            }),
            "BA"
        );
        assert_eq!(
            ids(Query {
                tags: tags(&["ace", "clutch"]),
                ..Query::default()
            }),
            "B"
        );
        assert_eq!(
            ids(Query {
                favorites_only: true,
                ..Query::default()
            }),
            "B"
        );
        let at = |day: u8| Some(format!("2026-12-{day}T00:00:00Z").parse().unwrap());
        assert_eq!(
            ids(Query {
                since: at(11),
                ..Query::default()
            }),
            "CB"
        );
        assert_eq!(
            ids(Query {
                until: at(12),
                ..Query::default()
            }),
            "BA"
        );
        assert_eq!(
            ids(Query {
                min_duration_ms: Some(30_000),
                ..Query::default()
            }),
            "BA"
        );
        assert_eq!(
            ids(Query {
                max_duration_ms: Some(30_000),
                ..Query::default()
            }),
            "CA"
        );
        let search = |text: &str| Query {
            search: Some(text.to_owned()),
            ..Query::default()
        };
        assert_eq!(ids(search("été")), "C");
        assert_eq!(ids(search("lutc")), "B");
        assert_eq!(ids(search("nothing")), "");
        assert_eq!(ids(search("TRIPLE")), "A");
        assert_eq!(ids(search("bridge")), "A");
        let kind = |kind| Query {
            kind: Some(kind),
            ..Query::default()
        };
        assert_eq!(ids(kind(Kind::Screenshot)), "C");
        assert_eq!(ids(kind(Kind::Clip)), "BA");
        assert_eq!(
            ids(Query {
                limit: Some(2),
                ..Query::default()
            }),
            "CB"
        );
        drop(library);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn sets_a_corrupt_index_aside() {
        let dir = std::env::temp_dir().join(format!("spool-corrupt-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let db = dir.join("library.db");
        let corrupt = dir.join("library.db.corrupt");

        // Not a database at all: found at open.
        fs::write(&db, vec![b'x'; 8192]).unwrap();
        let library = Library::open(&db).unwrap();
        assert_eq!(library.count().unwrap(), 0);
        assert_eq!(fs::read(&corrupt).unwrap(), vec![b'x'; 8192]);
        drop(library);

        // A table page overwritten: only `quick_check` reads it.
        let library = Library::open(&db).unwrap();
        for i in 0..200 {
            let id = format!("C{i:03}");
            library
                .add(&dir.join(format!("{id}.mp4")), &sample(&id))
                .unwrap();
        }
        drop(library);
        let mut bytes = fs::read(&db).unwrap();
        let page = 4096;
        assert!(bytes.len() > 3 * page);
        bytes[2 * page..3 * page].fill(0xA5);
        fs::write(&db, bytes).unwrap();
        let report = Library::open(&db).unwrap().quick_check();
        assert!(!matches!(report, Ok(None)), "quick_check reports it");
        assert_eq!(
            fs::read(&corrupt).unwrap()[0],
            b'x',
            "neither open nor quick_check sets it aside"
        );
        let library = Library::open_checked(&db).unwrap();
        assert_eq!(library.count().unwrap(), 0);
        assert!(
            fs::read(&corrupt).unwrap()[2 * page..3 * page]
                .iter()
                .all(|&b| b == 0xA5)
        );

        // A sound index is kept.
        library.add(&dir.join("a.mp4"), &sample("A")).unwrap();
        drop(library);
        assert_eq!(Library::open_checked(&db).unwrap().count().unwrap(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn lists_5000_clips_quickly() {
        let dir = std::env::temp_dir().join(format!("spool-5000-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut library = Library::open(&dir.join("library.db")).unwrap();
        let games = [
            "Valorant",
            "Counter-Strike 2",
            "Elden Ring",
            "Hades II",
            "Apex Legends",
        ];
        let tags = ["clutch", "ace", "funny", "boss", "win"];

        // Bulk-insert 5,000 clips in one transaction (Phase 2 exit criterion).
        let tx = library.db.transaction().unwrap();
        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO clips (id, path, created_at, game, duration_ms, favorite, sidecar)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                )
                .unwrap();
            let base_ms: i64 = 1_765_000_000_000;
            for i in 0..5_000u64 {
                let mut s = sample(&format!("CLIP{i:05}"));
                s.game.name = games[(i as usize) % games.len()].to_owned();
                s.created_at = Timestamp::from_millisecond(base_ms + (i as i64) * 60_000).unwrap();
                s.duration_ms = 10_000 + (i % 120) * 1_000;
                s.favorite = i % 10 == 0;
                s.tags = vec![
                    tags[(i as usize) % tags.len()].to_owned(),
                    tags[((i as usize) + 2) % tags.len()].to_owned(),
                ];
                let json = serde_json::to_string(&s).unwrap();
                let path = format!("C:\\Clips\\{}\\clip-{i:05}.mp4", s.game.name);
                stmt.execute(params![
                    s.id,
                    path,
                    s.created_at.as_millisecond(),
                    s.game.name,
                    s.duration_ms as i64,
                    i64::from(s.favorite),
                    json,
                ])
                .unwrap();
            }
        }
        tx.commit().unwrap();

        let start = std::time::Instant::now();
        let all = library.list(&Query::default()).unwrap();
        let list_elapsed = start.elapsed();
        assert_eq!(all.len(), 5_000);
        // Must stay smooth even in unoptimized debug builds.
        assert!(
            list_elapsed < Duration::from_secs(2),
            "listing 5,000 clips took {list_elapsed:?}"
        );

        let filter_start = std::time::Instant::now();
        let filtered = library
            .list(&Query {
                game: Some("Valorant".to_owned()),
                tags: vec!["clutch".to_owned()],
                favorites_only: true,
                sort: Sort::Longest,
                ..Query::default()
            })
            .unwrap();
        let filter_elapsed = filter_start.elapsed();
        assert!(!filtered.is_empty());
        assert!(
            filter_elapsed < Duration::from_secs(1),
            "filtering 5,000 clips took {filter_elapsed:?}"
        );

        drop(library);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn deletes_clip_sidecar_thumbnail_and_row() {
        let dir = std::env::temp_dir().join(format!("spool-delete-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let thumbs = dir.join("thumbs");
        fs::create_dir_all(&thumbs).unwrap();
        let library = Library::open(&dir.join("library.db")).unwrap();
        let clip = dir.join("clip.mp4");
        fs::write(&clip, b"video").unwrap();
        let sidecar = sample("DEL1");
        let sidecar_file = sidecar.write(&clip).unwrap();
        let thumb = crate::thumbnail_path(&thumbs, &sidecar.id);
        fs::write(&thumb, b"jpg").unwrap();
        library.add(&clip, &sidecar).unwrap();
        assert_eq!(library.count().unwrap(), 1);

        assert!(library.delete(&clip, Some(&thumbs)).unwrap());
        assert_eq!(library.count().unwrap(), 0);
        assert!(!clip.exists());
        assert!(!sidecar_file.exists());
        assert!(!thumb.exists());

        // Unindexed files on disk must never be deleted by `Library::delete`.
        let unrelated = dir.join("unrelated.txt");
        fs::write(&unrelated, b"keep").unwrap();
        assert!(!library.delete(&unrelated, Some(&thumbs)).unwrap());
        assert!(unrelated.exists());

        drop(library);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn prunes_clips_deleted_externally() {
        let dir = std::env::temp_dir().join(format!("spool-prune-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let thumbs = dir.join("thumbs");
        fs::create_dir_all(&thumbs).unwrap();
        let library = Library::open(&dir.join("library.db")).unwrap();

        let kept = dir.join("kept.mp4");
        let gone = dir.join("gone.mp4");
        fs::write(&kept, b"video").unwrap();
        fs::write(&gone, b"video").unwrap();
        let s_kept = sample("KEEP1");
        let s_gone = sample("GONE1");
        s_kept.write(&kept).unwrap();
        let gone_sidecar = s_gone.write(&gone).unwrap();
        let kept_thumb = crate::thumbnail_path(&thumbs, &s_kept.id);
        let gone_thumb = crate::thumbnail_path(&thumbs, &s_gone.id);
        fs::write(&kept_thumb, b"jpg").unwrap();
        fs::write(&gone_thumb, b"jpg").unwrap();
        library.add(&kept, &s_kept).unwrap();
        library.add(&gone, &s_gone).unwrap();

        // User deletes `gone.mp4` in Explorer outside Spool.
        fs::remove_file(&gone).unwrap();

        assert_eq!(library.prune_missing(Some(&thumbs)).unwrap(), 1);
        assert_eq!(library.count().unwrap(), 1);
        assert!(!gone_sidecar.exists());
        assert!(!gone_thumb.exists());
        assert!(kept_thumb.exists());

        drop(library);
        fs::remove_dir_all(&dir).unwrap();
    }
}
