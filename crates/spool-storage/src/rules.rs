//! Upload rule evaluation (STO-10, GAME-03): decides which configured external
//! storage backends a clip should be uploaded to based on `[[storage.rules]]`
//! and optional per-game `upload_to` overrides.

use std::collections::BTreeSet;

use spool_core::config::{Config, SyncRule, SyncRuleCondition};
use spool_library::{Kind, Sidecar};

/// Returns the deduplicated, sorted list of enabled backend IDs that `sidecar`
/// should be uploaded to according to `config`.
pub fn target_backends(config: &Config, sidecar: &Sidecar) -> Vec<String> {
    let enabled_backends: BTreeSet<&str> = config
        .storage
        .backends
        .iter()
        .filter(|b| b.enabled)
        .map(|b| b.id.as_str())
        .collect();

    let mut targets = BTreeSet::new();

    for rule in &config.storage.rules {
        if rule.enabled && rule_matches(rule, sidecar) {
            for id in &rule.upload_to {
                if enabled_backends.contains(id.as_str()) {
                    targets.insert(id.clone());
                }
            }
        }
    }

    // Per-game profile `upload_to` (GAME-03).
    let exe = sidecar.game.exe.as_deref().unwrap_or("");
    if let Some(profile) = config.profile_for(&sidecar.game.name, exe)
        && let Some(upload_to) = &profile.upload_to
    {
        for id in upload_to {
            if enabled_backends.contains(id.as_str()) {
                targets.insert(id.clone());
            }
        }
    }

    targets.into_iter().collect()
}

/// Returns `true` if `sidecar` satisfies every condition in `rule.when`.
pub fn rule_matches(rule: &SyncRule, sidecar: &Sidecar) -> bool {
    condition_matches(&rule.when, sidecar)
}

fn condition_matches(cond: &SyncRuleCondition, sidecar: &Sidecar) -> bool {
    if let Some(fav) = cond.favorite
        && sidecar.favorite != fav
    {
        return false;
    }
    if let Some(game) = &cond.game
        && !sidecar.game.name.eq_ignore_ascii_case(game)
        && sidecar
            .game
            .exe
            .as_deref()
            .is_none_or(|exe| !exe.eq_ignore_ascii_case(game))
    {
        return false;
    }
    if let Some(kind) = &cond.kind {
        let sidecar_kind = match sidecar.kind {
            Kind::Clip => "clip",
            Kind::Screenshot => "screenshot",
        };
        if !sidecar_kind.eq_ignore_ascii_case(kind) {
            return false;
        }
    }
    for required_tag in &cond.tags {
        let has_tag = sidecar
            .tags
            .iter()
            .any(|t| t.eq_ignore_ascii_case(required_tag));
        if !has_tag {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use spool_core::config::{GameProfile, StorageBackendConfig, StorageBackendKind};
    use spool_library::{Game, SCHEMA, Video};

    fn sidecar(game: &str, favorite: bool, tags: &[&str]) -> Sidecar {
        Sidecar {
            schema: SCHEMA,
            id: "01JF3Z8Q7X5K2M9N4P6R8T0V1W".into(),
            kind: Kind::Clip,
            created_at: "2026-12-12T20:04:33Z".parse().unwrap(),
            game: Game {
                name: game.into(),
                exe: Some("cs2.exe".into()),
                steam_app_id: Some(730),
            },
            duration_ms: 30_000,
            video: Video {
                codec: "h264".into(),
                width: 1920,
                height: 1080,
                fps: 60,
                hdr: false,
            },
            audio_tracks: Vec::new(),
            tags: tags.iter().map(|s| (*s).to_owned()).collect(),
            favorite,
            title: None,
            notes: None,
            markers_ms: Vec::new(),
            path: None,
            sha256: None,
        }
    }

    fn backend(id: &str, enabled: bool) -> StorageBackendConfig {
        StorageBackendConfig {
            id: id.into(),
            name: id.into(),
            enabled,
            root: "Spool".into(),
            encrypt: false,
            kind: StorageBackendKind::GDrive { client_id: None },
        }
    }

    #[test]
    fn matches_rules_and_per_game_profiles() {
        let mut cfg = Config::default();
        cfg.storage.backends = vec![
            backend("gdrive", true),
            backend("r2", true),
            backend("disabled", false),
        ];
        cfg.storage.rules = vec![
            SyncRule {
                name: "Favorites".into(),
                enabled: true,
                when: SyncRuleCondition {
                    favorite: Some(true),
                    ..Default::default()
                },
                upload_to: vec!["gdrive".into(), "disabled".into()],
            },
            SyncRule {
                name: "CS2 Aces".into(),
                enabled: true,
                when: SyncRuleCondition {
                    game: Some("counter-strike 2".into()),
                    tags: vec!["ACE".into()],
                    ..Default::default()
                },
                upload_to: vec!["r2".into()],
            },
        ];
        cfg.games.profiles.insert(
            "Valorant".into(),
            GameProfile {
                upload_to: Some(vec!["r2".into()]),
                ..Default::default()
            },
        );

        let fav_ace = sidecar("Counter-Strike 2", true, &["ace", "clutch"]);
        assert_eq!(target_backends(&cfg, &fav_ace), vec!["gdrive", "r2"]);

        let plain_cs2 = sidecar("Counter-Strike 2", false, &[]);
        assert!(target_backends(&cfg, &plain_cs2).is_empty());

        let val = sidecar("Valorant", false, &[]);
        assert_eq!(target_backends(&cfg, &val), vec!["r2"]);
    }
}
