//! Deferred compression helpers (LIB-10): selects clips eligible for
//! background HEVC/AV1 re-encoding and updates their sidecar + index after
//! in-place compression.

use std::path::Path;

use jiff::Timestamp;
use spool_core::config::{Compression, CompressionCodec};

use crate::LibraryError;
use crate::index::{Clip, Library, Query, Sort};
use crate::sidecar::{Kind, Sidecar, edit_sidecar, existing_sidecar_path};

const HOUR_MS: i64 = 60 * 60 * 1000;

/// Returns whether a clip's codec is already at or beyond the target codec.
pub fn already_compressed_for(current_codec: &str, target: CompressionCodec) -> bool {
    let normalized = current_codec.trim().to_ascii_lowercase();
    match target {
        CompressionCodec::Hevc => {
            matches!(normalized.as_str(), "hevc" | "h265" | "h.265" | "av1")
        }
        CompressionCodec::Av1 => normalized == "av1",
    }
}

/// Returns the indices of `clips` eligible for deferred compression under
/// `rules` at time `now` (LIB-10).
pub fn eligible_for_compression(clips: &[Clip], rules: &Compression, now: Timestamp) -> Vec<usize> {
    let cutoff_ms = (rules.after_hours > 0)
        .then(|| now.as_millisecond() - i64::from(rules.after_hours) * HOUR_MS);
    clips
        .iter()
        .enumerate()
        .filter(|(_, clip)| {
            if clip.sidecar.kind != Kind::Clip {
                return false;
            }
            if already_compressed_for(&clip.sidecar.video.codec, rules.codec) {
                return false;
            }
            if rules.skip_favorites && clip.sidecar.favorite {
                return false;
            }
            if let Some(cutoff) = cutoff_ms
                && clip.sidecar.created_at.as_millisecond() > cutoff
            {
                return false;
            }
            true
        })
        .map(|(i, _)| i)
        .collect()
}

impl Library {
    /// Lists clips eligible for deferred compression under `rules` at `now`,
    /// oldest first (LIB-10).
    pub fn compression_candidates(
        &self,
        rules: &Compression,
        now: Timestamp,
    ) -> Result<Vec<Clip>, LibraryError> {
        let clips = self.list(&Query {
            sort: Sort::Oldest,
            ..Query::default()
        })?;
        let indices = eligible_for_compression(&clips, rules, now);
        Ok(indices.into_iter().map(|i| clips[i].clone()).collect())
    }

    /// Updates a clip's sidecar and index row after in-place compression
    /// (LIB-10), preserving any concurrent metadata edits (tags, title,
    /// notes, favorite) and clearing the cached `sha256`.
    pub fn record_compressed(
        &self,
        clip: &Clip,
        codec: &str,
        hdr: bool,
    ) -> Result<Sidecar, LibraryError> {
        record_compressed_path(Some(self), &clip.path, codec, hdr)?.ok_or_else(|| {
            LibraryError::Read {
                path: clip.path.clone(),
                source: std::io::Error::new(std::io::ErrorKind::NotFound, "clip sidecar missing"),
            }
        })
    }
}

/// Updates `path`'s sidecar (when one exists) and optional index row after
/// in-place compression (LIB-10), returning the updated sidecar if present.
pub fn record_compressed_path(
    library: Option<&Library>,
    path: &Path,
    codec: &str,
    hdr: bool,
) -> Result<Option<Sidecar>, LibraryError> {
    if existing_sidecar_path(path).is_none() {
        return Ok(None);
    }
    let sidecar = edit_sidecar(path, |sidecar| {
        sidecar.video.codec = codec.to_owned();
        sidecar.video.hdr = hdr;
        sidecar.sha256 = None;
    })?;
    if let Some(lib) = library {
        lib.add(path, &sidecar)?;
    }
    Ok(Some(sidecar))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::sidecar::tests::sample;

    fn make_clip(id: &str, codec: &str, kind: Kind, favorite: bool, created: &str) -> Clip {
        let mut sidecar = sample(id);
        sidecar.kind = kind;
        sidecar.favorite = favorite;
        sidecar.video.codec = codec.into();
        sidecar.created_at = created.parse().unwrap();
        Clip {
            path: PathBuf::from(format!("{id}.mp4")),
            sidecar,
        }
    }

    #[test]
    fn selects_only_eligible_clips_for_hevc_and_av1() {
        let now: Timestamp = "2026-12-31T12:00:00Z".parse().unwrap();
        let clips = vec![
            // 0: H.264, 48h old — eligible for both HEVC and AV1.
            make_clip(
                "old-h264",
                "h264",
                Kind::Clip,
                false,
                "2026-12-29T12:00:00Z",
            ),
            // 1: H.264, 2h old — too recent for 24h threshold.
            make_clip(
                "new-h264",
                "h264",
                Kind::Clip,
                false,
                "2026-12-31T10:00:00Z",
            ),
            // 2: H.264 favorite, 48h old.
            make_clip("fav-h264", "h264", Kind::Clip, true, "2026-12-29T12:00:00Z"),
            // 3: Already HEVC, 48h old — skipped for HEVC, eligible for AV1.
            make_clip(
                "old-hevc",
                "hevc",
                Kind::Clip,
                false,
                "2026-12-29T12:00:00Z",
            ),
            // 4: Already AV1, 48h old — never downgraded to HEVC, skipped for AV1.
            make_clip("old-av1", "av1", Kind::Clip, false, "2026-12-29T12:00:00Z"),
            // 5: Screenshot — always skipped.
            make_clip(
                "shot",
                "png",
                Kind::Screenshot,
                false,
                "2026-12-29T12:00:00Z",
            ),
        ];

        let hevc_rules = Compression {
            enabled: true,
            codec: CompressionCodec::Hevc,
            after_hours: 24,
            skip_favorites: false,
            ..Compression::default()
        };
        assert_eq!(
            eligible_for_compression(&clips, &hevc_rules, now),
            vec![0, 2]
        );

        let skip_favs = Compression {
            skip_favorites: true,
            ..hevc_rules.clone()
        };
        assert_eq!(eligible_for_compression(&clips, &skip_favs, now), vec![0]);

        let immediate = Compression {
            after_hours: 0,
            ..hevc_rules
        };
        assert_eq!(
            eligible_for_compression(&clips, &immediate, now),
            vec![0, 1, 2]
        );

        let av1_rules = Compression {
            enabled: true,
            codec: CompressionCodec::Av1,
            after_hours: 24,
            skip_favorites: true,
            ..Compression::default()
        };
        assert_eq!(
            eligible_for_compression(&clips, &av1_rules, now),
            vec![0, 3]
        );
    }

    #[test]
    fn record_compressed_updates_codec_and_clears_sha256() {
        let dir = std::env::temp_dir().join(format!("spool-compress-lib-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let library = Library::open(&dir.join("library.db")).unwrap();
        let clip_path = dir.join("clip.mp4");
        std::fs::write(&clip_path, b"clip").unwrap();
        let mut sidecar = sample("C1");
        sidecar.video.codec = "h264".into();
        sidecar.sha256 = Some("deadbeef".into());
        sidecar.tags = vec!["ace".into()];
        sidecar.write(&clip_path).unwrap();
        library.add(&clip_path, &sidecar).unwrap();

        let clip = Clip {
            path: clip_path.clone(),
            sidecar,
        };
        let updated = library.record_compressed(&clip, "hevc", false).unwrap();
        assert_eq!(updated.video.codec, "hevc");
        assert!(!updated.video.hdr);
        assert!(updated.sha256.is_none());
        assert_eq!(updated.tags, vec!["ace"]);

        let listed = library.list(&Query::default()).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].sidecar.video.codec, "hevc");
        assert!(listed[0].sidecar.sha256.is_none());

        drop(library);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
