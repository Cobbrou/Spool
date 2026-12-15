//! Automatic retention (LIB-07): deletes the local clips that are too old,
//! or the oldest while the clips take too much space, as `[retention.local]`
//! asks. Off unless a limit is set, and with `only_if_synced` (the default)
//! a clip without a verified remote copy is never deleted
//! (`docs/storage.md` §5).

use std::collections::HashSet;
use std::fs;
use std::io;

use jiff::Timestamp;
use spool_core::config::LocalRetention;
use tracing::{info, warn};

use crate::LibraryError;
use crate::index::{Clip, Library, Query, Sort};
use crate::sidecar::{legacy_sidecar_path, sidecar_path};

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

impl Library {
    /// Deletes the clips `rules` sends away (clip, sidecar, then index row)
    /// and returns them. A clip that cannot be deleted (open in a player) is
    /// logged and kept, for the next run.
    pub fn apply_retention(
        &self,
        rules: &LocalRetention,
        now: Timestamp,
    ) -> Result<Vec<Clip>, LibraryError> {
        self.apply_retention_with_synced(rules, now, &HashSet::new())
    }

    /// Like [`Self::apply_retention`], but uses `synced_ids` (clip IDs with a
    /// verified remote copy in external storage) to honor `rules.only_if_synced`
    /// (`LIB-07`, `STO-08`).
    pub fn apply_retention_with_synced(
        &self,
        rules: &LocalRetention,
        now: Timestamp,
        synced_ids: &HashSet<String>,
    ) -> Result<Vec<Clip>, LibraryError> {
        if rules.delete_after_days.is_none() && rules.max_size_gb.is_none() {
            return Ok(Vec::new());
        }
        let clips = self.list(&Query {
            sort: Sort::Oldest,
            ..Query::default()
        })?;
        // A clip deleted by hand takes no space. Skip per-file stat syscalls
        // when only age-based retention (`delete_after_days`) is configured.
        let sizes: Vec<u64> = if rules.max_size_gb.is_some() {
            clips
                .iter()
                .map(|clip| fs::metadata(&clip.path).map_or(0, |m| m.len()))
                .collect()
        } else {
            vec![0; clips.len()]
        };
        let (due, left) = due(&clips, &sizes, rules, now);
        let (to_delete, kept_unsynced): (Vec<usize>, usize) = if rules.only_if_synced {
            let mut eligible = Vec::new();
            let mut skipped = 0usize;
            for i in due {
                if synced_ids.contains(&clips[i].sidecar.id) {
                    eligible.push(i);
                } else {
                    skipped += 1;
                }
            }
            (eligible, skipped)
        } else {
            (due, 0)
        };
        if kept_unsynced > 0 {
            info!(
                "retention: {kept_unsynced} clips kept, they exist only on this PC (retention.local.only_if_synced)"
            );
        }
        if to_delete.is_empty() {
            return Ok(Vec::new());
        }
        if let Some(max) = max_bytes(rules)
            && left > max
        {
            warn!(
                "the clips take {:.1} GB, over retention.local.max_size_gb = {}: the rest are favorites or the newest clip",
                left as f64 / GB as f64,
                max / GB
            );
        }
        let mut deleted = Vec::new();
        for i in to_delete {
            let clip = &clips[i];
            match delete(clip).and_then(|()| self.remove(&clip.sidecar.id)) {
                Ok(()) => {
                    info!("retention: deleted {}", clip.path.display());
                    deleted.push(clip.clone());
                }
                Err(e) => warn!("retention: cannot delete {}: {e}", clip.path.display()),
            }
        }
        Ok(deleted)
    }
}

const GB: u64 = 1 << 30;

fn max_bytes(rules: &LocalRetention) -> Option<u64> {
    rules.max_size_gb.map(|gb| u64::from(gb.get()) * GB)
}

/// Which of `clips` (oldest first, `sizes` in bytes) `rules` deletes, and
/// how many bytes the others take.
fn due(clips: &[Clip], sizes: &[u64], rules: &LocalRetention, now: Timestamp) -> (Vec<usize>, u64) {
    let before = rules
        .delete_after_days
        .map(|days| now.as_millisecond() - i64::from(days.get()) * DAY_MS);
    let max = max_bytes(rules);
    let mut left: u64 = sizes.iter().sum();
    let mut due = Vec::new();
    for (i, clip) in clips.iter().enumerate() {
        if rules.keep_favorites && clip.sidecar.favorite {
            continue;
        }
        let old = before.is_some_and(|before| clip.sidecar.created_at.as_millisecond() < before);
        // The newest clip stays, even alone over the limit: it was just saved.
        let over = max.is_some_and(|max| left > max) && i + 1 < clips.len();
        if old || over {
            due.push(i);
            left -= sizes[i];
        }
    }
    (due, left)
}

/// The clip, then its sidecar: a sidecar left alone is skipped by a rebuild.
fn delete(clip: &Clip) -> Result<(), LibraryError> {
    for path in [
        clip.path.clone(),
        sidecar_path(&clip.path),
        legacy_sidecar_path(&clip.path),
    ] {
        match fs::remove_file(&path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                return Err(LibraryError::Write { path, source: e });
            }
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;
    use std::path::PathBuf;

    use super::*;
    use crate::sidecar::tests::sample;

    /// Clips of 1 GB saved on these days of December, oldest first; `*`
    /// marks a favorite.
    fn clips(days: &[&str]) -> (Vec<Clip>, Vec<u64>) {
        let clips = days
            .iter()
            .map(|day| {
                let mut sidecar = sample(day);
                sidecar.favorite = day.ends_with('*');
                let day = day.trim_end_matches('*');
                sidecar.created_at = format!("2026-12-{day:0>2}T12:00:00Z").parse().unwrap();
                Clip {
                    path: PathBuf::from(format!("{day}.mp4")),
                    sidecar,
                }
            })
            .collect::<Vec<_>>();
        let sizes = vec![GB; clips.len()];
        (clips, sizes)
    }

    fn rules(days: Option<u32>, gb: Option<u32>) -> LocalRetention {
        LocalRetention {
            delete_after_days: days.and_then(NonZeroU32::new),
            max_size_gb: gb.and_then(NonZeroU32::new),
            ..LocalRetention::default()
        }
    }

    #[test]
    fn deletes_old_clips_then_the_oldest_over_the_quota() {
        let now: Timestamp = "2026-12-31T12:00:00Z".parse().unwrap();
        let (clips, sizes) = clips(&["1", "2*", "20", "25", "30"]);
        // Older than 10 days: the 1st and the 20th (the 2nd is a favorite).
        assert_eq!(
            due(&clips, &sizes, &rules(Some(10), None), now),
            (vec![0, 2], 3 * GB)
        );
        // 5 GB down to 2: the oldest non-favorites go, the favorite stays.
        assert_eq!(
            due(&clips, &sizes, &rules(None, Some(2)), now),
            (vec![0, 2, 3], 2 * GB)
        );
        let all = LocalRetention {
            keep_favorites: false,
            ..rules(None, Some(2))
        };
        assert_eq!(due(&clips, &sizes, &all, now), (vec![0, 1, 2], 2 * GB));
        // Exactly the 30 days: kept.
        assert_eq!(
            due(&clips, &sizes, &rules(Some(30), None), now).0,
            Vec::<usize>::new()
        );
        assert_eq!(
            due(&clips, &sizes, &rules(None, None), now).0,
            Vec::<usize>::new()
        );
    }

    #[test]
    fn keeps_the_newest_clip_and_favorites_over_the_quota() {
        let now: Timestamp = "2026-12-31T12:00:00Z".parse().unwrap();
        let (clips, mut sizes) = clips(&["1*", "2"]);
        sizes[1] = 3 * GB;
        assert_eq!(
            due(&clips, &sizes, &rules(None, Some(1)), now),
            (vec![], 4 * GB)
        );
    }

    #[test]
    fn deletes_files_and_rows_only_when_not_synced_is_allowed() {
        let dir = std::env::temp_dir().join(format!("spool-retention-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let library = Library::open(&dir.join("library.db")).unwrap();
        for (id, day) in [("A", "01"), ("B", "30")] {
            let clip = dir.join(format!("{id}.mp4"));
            let mut sidecar = sample(id);
            sidecar.created_at = format!("2026-12-{day}T12:00:00Z").parse().unwrap();
            sidecar.write(&clip).unwrap();
            fs::write(&clip, b"clip").unwrap();
            library.add(&clip, &sidecar).unwrap();
        }
        let now = "2026-12-31T12:00:00Z".parse().unwrap();
        let mut rules = rules(Some(10), None);

        assert!(library.apply_retention(&rules, now).unwrap().is_empty());
        assert!(dir.join("A.mp4").exists(), "only_if_synced keeps it");

        rules.only_if_synced = false;
        let deleted = library.apply_retention(&rules, now).unwrap();
        assert_eq!(deleted.len(), 1);
        assert_eq!(deleted[0].sidecar.id, "A");
        assert!(!dir.join("A.mp4").exists());
        assert!(!dir.join("A.spool.json").exists());
        assert!(dir.join("B.mp4").exists());
        assert_eq!(library.count().unwrap(), 1);
        drop(library);
        fs::remove_dir_all(&dir).unwrap();
    }
}
