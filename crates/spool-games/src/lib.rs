//! Game detection (GAME-01, ADR-0021): which installed program is a game,
//! from the libraries of Steam, Epic, GOG and Battle.net and from a short
//! list of our own, and which game the user plays: the last one to take the
//! foreground, while it runs. Nothing but the foreground window's process
//! path is read from another process (ADR-0006).

mod launchers;
#[cfg(target_os = "windows")]
mod windows;

use std::path::{Path, PathBuf};

pub use launchers::{epic_games, steam_games};
#[cfg(target_os = "windows")]
pub use windows::{Detector, installed_games};

/// A detected game.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Game {
    pub name: String,
    /// The file name of its executable, e.g. `eldenring.exe`.
    pub exe: String,
    pub steam_app_id: Option<u32>,
}

/// A game installed by a launcher: every executable under `dir` is it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub name: String,
    pub dir: PathBuf,
    pub steam_app_id: Option<u32>,
}

/// Games known by their executable's file name (lowercase), found by no
/// launcher library: their own launchers keep no list Spool can read.
const KNOWN: &[(&str, &str)] = &[
    ("league of legends.exe", "League of Legends"),
    ("valorant-win64-shipping.exe", "VALORANT"),
    ("minecraft.windows.exe", "Minecraft"),
    ("robloxplayerbeta.exe", "Roblox"),
    ("osu!.exe", "osu!"),
    ("genshinimpact.exe", "Genshin Impact"),
    ("starrail.exe", "Honkai: Star Rail"),
    ("zenlesszonezero.exe", "Zenless Zone Zero"),
];

/// What is a game: the installed games, then [`KNOWN`].
#[derive(Debug, Default)]
pub struct Catalog {
    /// Lowercase folders, for a case-insensitive match.
    installed: Vec<Installed>,
}

impl Catalog {
    pub fn new(installed: Vec<Installed>) -> Self {
        let installed = installed
            .into_iter()
            .map(|game| Installed {
                dir: lowercase(&game.dir),
                ..game
            })
            .collect();
        Self { installed }
    }

    pub fn len(&self) -> usize {
        self.installed.len()
    }

    pub fn is_empty(&self) -> bool {
        self.installed.is_empty()
    }

    /// The game whose executable is `exe`, a full path: the one installed in
    /// the deepest folder holding it, else a known executable.
    pub fn find(&self, exe: &Path) -> Option<Game> {
        let file = exe.file_name()?.to_string_lossy().into_owned();
        let path = lowercase(exe);
        let installed = self
            .installed
            .iter()
            .filter(|game| path.starts_with(&game.dir))
            .max_by_key(|game| game.dir.components().count());
        if let Some(game) = installed {
            return Some(Game {
                name: game.name.clone(),
                exe: file,
                steam_app_id: game.steam_app_id,
            });
        }
        let lower = file.to_lowercase();
        let &(_, name) = KNOWN.iter().find(|(known, _)| *known == lower)?;
        Some(Game {
            name: name.into(),
            exe: file,
            steam_app_id: None,
        })
    }
}

/// `path` in lowercase: `Path::starts_with` compares components, mixed `/`
/// and `\` included, but with case.
fn lowercase(path: &Path) -> PathBuf {
    path.to_string_lossy().to_lowercase().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn installed(name: &str, dir: &str, steam_app_id: Option<u32>) -> Installed {
        Installed {
            name: name.into(),
            dir: dir.into(),
            steam_app_id,
        }
    }

    #[test]
    fn finds_the_game_of_an_executable() {
        let catalog = Catalog::new(vec![
            installed("Common", "C:/Games", None),
            installed(
                "ELDEN RING",
                "c:/program files (x86)/steam/steamapps/common/ELDEN RING",
                Some(1_245_620),
            ),
        ]);
        let elden_ring = Some(Game {
            name: "ELDEN RING".into(),
            exe: "eldenring.exe".into(),
            steam_app_id: Some(1_245_620),
        });
        assert_eq!(
            catalog.find(Path::new(
                "C:/Program Files (x86)/Steam/steamapps/common/ELDEN RING/Game/eldenring.exe"
            )),
            elden_ring
        );
        // As Windows gives it, with the registry's `/` in the catalog.
        #[cfg(target_os = "windows")]
        assert_eq!(
            catalog.find(Path::new(
                r"C:\Program Files (x86)\Steam\steamapps\common\ELDEN RING\Game\eldenring.exe"
            )),
            elden_ring
        );
        // The deepest folder wins; a sibling folder is not inside.
        assert_eq!(
            catalog.find(Path::new("C:/Games/x.exe")).unwrap().name,
            "Common"
        );
        assert_eq!(catalog.find(Path::new("C:/GamesTwo/x.exe")), None);
        assert_eq!(
            catalog
                .find(Path::new(
                    "C:/Riot Games/League of Legends/Game/League of Legends.exe"
                ))
                .unwrap()
                .name,
            "League of Legends"
        );
        assert_eq!(catalog.find(Path::new("C:/Windows/explorer.exe")), None);
    }
}
