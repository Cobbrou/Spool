//! The clip library: a JSON sidecar next to each clip, its portable source
//! of truth (LIB-02), and the SQLite index of every clip (LIB-01), a cache
//! that the sidecars rebuild and that sorts and filters them (LIB-05), and
//! the thumbnails of the clips (LIB-03) and the trims cut from them (EDT-01)
//! (`docs/architecture.md` §7.3,
//! [ADR-0016](../../docs/adr/0016-clip-sidecars-and-index.md)).

mod compression;
mod index;
mod retention;
mod sidecar;
mod thumbnails;
mod trim;

use std::io;
use std::path::PathBuf;

use thiserror::Error;

pub use compression::{already_compressed_for, eligible_for_compression, record_compressed_path};
pub use index::{Clip, Library, Query, Sort};
pub use sidecar::{
    AudioTrack, Game, Kind, SCHEMA, Sidecar, Video, edit_sidecar, existing_sidecar_path, new_id,
    sidecar_path,
};
pub use thumbnails::{THUMBNAIL_WIDTH, thumbnail_path};
pub use trim::{export_clip, trim_clip};

#[derive(Debug, Error)]
pub enum LibraryError {
    #[error("cannot read {path}: {source}")]
    Read { path: PathBuf, source: io::Error },
    #[error("cannot write {path}: {source}")]
    Write { path: PathBuf, source: io::Error },
    #[error("{path} is not a Spool sidecar: {source}")]
    Parse {
        path: PathBuf,
        source: serde_json::Error,
    },
    #[error(
        "{clip} has no Spool sidecar next to it: Spool saved it before writing sidecars (v0.1.0-alpha.1 or earlier), or it is not a Spool clip"
    )]
    NoSidecar { clip: PathBuf },
    #[error("{path} comes from a newer Spool (sidecar schema {schema}): update Spool to read it")]
    Schema { path: PathBuf, schema: u32 },
    #[error("cannot encode a sidecar: {0}")]
    Encode(#[from] serde_json::Error),
    #[error("cannot open the library index {path}: {source}")]
    Open {
        path: PathBuf,
        source: rusqlite::Error,
    },
    #[error(
        "cannot update the library index {path}: {source}; delete it and Spool rebuilds it from the clips"
    )]
    Migrate {
        path: PathBuf,
        source: rusqlite_migration::Error,
    },
    #[error("library index: {0}")]
    Index(#[from] rusqlite::Error),
    #[error("no random source to name the clip: {0}")]
    Random(getrandom::Error),
    #[error("cannot {action} {clip}: {message}")]
    Derive {
        action: &'static str,
        clip: PathBuf,
        message: String,
    },
}

impl LibraryError {
    /// Whether SQLite found the index corrupt, or not a database at all
    /// (LIB-11): an index to set aside and rebuild, not to report.
    pub(crate) fn is_corrupt(&self) -> bool {
        let source = match self {
            Self::Open { source, .. } | Self::Index(source) => source,
            Self::Migrate {
                source: rusqlite_migration::Error::RusqliteError { err, .. },
                ..
            } => err,
            _ => return false,
        };
        matches!(
            source.sqlite_error_code(),
            Some(rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase)
        )
    }
}
