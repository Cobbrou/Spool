//! Game detection (GAME-01, ADR-0021): which installed program is a game,
//! from the libraries of Steam, Epic, GOG and Battle.net and from a short
//! list of our own, and which game the user plays: the last one to take the
//! foreground, while it runs. Nothing but the foreground window's process
//! path is read from another process (ADR-0006).

mod launchers;
pub mod metadata;
#[cfg(target_os = "windows")]
mod windows;

use std::path::{Path, PathBuf};

pub use launchers::{epic_games, steam_games};
pub use metadata::{GameArtwork, find_custom_artwork, find_steam_artwork, resolve_artwork};
#[cfg(target_os = "windows")]
pub use windows::{Detector, installed_games, steam_dir};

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

/// User rules for game detection and privacy (GAME-02, GAME-05).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rules {
    /// Executables treated as games by hand: `(exe, display name)`, where
    /// `exe` is a file name (`MyGame.exe`) or a full path.
    pub custom: Vec<(String, String)>,
    /// Executable file names (or full paths) never detected as games and
    /// never captured while in the foreground.
    pub exclude: Vec<String>,
}

/// Matches an executable by file name or by full path, without case.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Matcher {
    Name(String),
    Path(PathBuf),
}

impl Matcher {
    fn parse(entry: &str) -> Option<Self> {
        let trimmed = entry.trim();
        if trimmed.is_empty() {
            return None;
        }
        if trimmed.contains('/') || trimmed.contains('\\') {
            Some(Self::Path(lowercase(Path::new(trimmed))))
        } else {
            Some(Self::Name(trimmed.to_lowercase()))
        }
    }

    fn matches(&self, path_lower: &Path, file_lower: &str) -> bool {
        match self {
            Self::Name(name) => name == file_lower,
            Self::Path(path) => path == path_lower,
        }
    }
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

/// What is a game: exclusions first, then user-added games, then the
/// installed games, then [`KNOWN`].
#[derive(Debug, Default)]
pub struct Catalog {
    /// Lowercase folders, for a case-insensitive match.
    installed: Vec<Installed>,
    custom: Vec<(Matcher, String)>,
    exclude: Vec<Matcher>,
}

impl Catalog {
    pub fn new(installed: Vec<Installed>) -> Self {
        Self::with_rules(installed, &Rules::default())
    }

    pub fn with_rules(installed: Vec<Installed>, rules: &Rules) -> Self {
        let installed = installed
            .into_iter()
            .map(|game| Installed {
                dir: lowercase(&game.dir),
                ..game
            })
            .collect();
        let custom = rules
            .custom
            .iter()
            .filter_map(|(exe, name)| {
                let name = name.trim();
                (!name.is_empty()).then(|| Matcher::parse(exe).map(|m| (m, name.to_owned())))?
            })
            .collect();
        let exclude = rules
            .exclude
            .iter()
            .filter_map(|exe| Matcher::parse(exe))
            .collect();
        Self {
            installed,
            custom,
            exclude,
        }
    }

    pub fn len(&self) -> usize {
        self.installed.len()
    }

    pub fn is_empty(&self) -> bool {
        self.installed.is_empty()
    }

    /// Whether `exe`, a full path, is on the user's exclusion list (GAME-05).
    pub fn is_excluded(&self, exe: &Path) -> bool {
        let Some(file) = exe.file_name() else {
            return false;
        };
        let file_lower = file.to_string_lossy().to_lowercase();
        let path_lower = lowercase(exe);
        self.exclude
            .iter()
            .any(|matcher| matcher.matches(&path_lower, &file_lower))
    }

    /// The game whose executable is `exe`, a full path: `None` if excluded,
    /// else a user-added game, else the one installed in the deepest folder
    /// holding it, else a known executable.
    pub fn find(&self, exe: &Path) -> Option<Game> {
        let file = exe.file_name()?.to_string_lossy().into_owned();
        let lower = file.to_lowercase();
        let path = lowercase(exe);
        if self
            .exclude
            .iter()
            .any(|matcher| matcher.matches(&path, &lower))
        {
            return None;
        }
        if let Some((_, name)) = self
            .custom
            .iter()
            .find(|(matcher, _)| matcher.matches(&path, &lower))
        {
            return Some(Game {
                name: name.clone(),
                exe: file,
                steam_app_id: None,
            });
        }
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

    #[test]
    fn applies_custom_games_and_exclusions() {
        let rules = Rules {
            custom: vec![
                ("MyGame.exe".into(), "My Game".into()),
                ("D:/Indie/Game.exe".into(), "Indie Game".into()),
            ],
            exclude: vec!["blender.exe".into(), "keepassxc.exe".into()],
        };
        let catalog = Catalog::with_rules(
            vec![installed(
                "Blender",
                "C:/Program Files (x86)/Steam/steamapps/common/Blender",
                Some(365_670),
            )],
            &rules,
        );
        // Excluded wins over Steam and is flagged as excluded.
        let blender =
            Path::new("C:/Program Files (x86)/Steam/steamapps/common/Blender/blender.exe");
        assert!(catalog.is_excluded(blender));
        assert_eq!(catalog.find(blender), None);
        assert!(catalog.is_excluded(Path::new("C:/Program Files/KeePassXC/KeePassXC.exe")));
        assert!(!catalog.is_excluded(Path::new("C:/Windows/explorer.exe")));

        // Custom by file name (case-insensitive).
        assert_eq!(
            catalog.find(Path::new("E:/Games/mygame.exe")),
            Some(Game {
                name: "My Game".into(),
                exe: "mygame.exe".into(),
                steam_app_id: None,
            })
        );
        // Custom by full path only matches that path.
        assert_eq!(
            catalog.find(Path::new("d:/indie/game.exe")).unwrap().name,
            "Indie Game"
        );
        assert_eq!(catalog.find(Path::new("E:/Other/Game.exe")), None);
    }
}
