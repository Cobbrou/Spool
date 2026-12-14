//! The games installed by Steam and Epic, from their own files. A file that
//! cannot be read or parsed is skipped: one broken manifest must not hide
//! the other games.

use std::fs;
use std::path::{Path, PathBuf};

use keyvalues_parser::{Obj, Value};
use serde::Deserialize;
use tracing::debug;

use crate::Installed;

/// The games of every Steam library, from `steam`, the Steam folder:
/// `steamapps/libraryfolders.vdf` lists the libraries, each game has an
/// `appmanifest_<id>.acf` in its library's `steamapps`.
pub fn steam_games(steam: &Path) -> Vec<Installed> {
    let folders = steam.join("steamapps").join("libraryfolders.vdf");
    let mut libraries = fs::read_to_string(&folders)
        .map(|text| library_folders(&text))
        .unwrap_or_default();
    if libraries.is_empty() {
        libraries.push(steam.to_owned());
    }
    libraries
        .iter()
        .flat_map(|library| {
            let apps = library.join("steamapps");
            files(&apps, |name| {
                name.starts_with("appmanifest_") && name.ends_with(".acf")
            })
            .filter_map(move |path| {
                let text = fs::read_to_string(&path).ok()?;
                let (id, name, dir) = app_manifest(&text).or_else(|| {
                    debug!("unreadable Steam manifest {}", path.display());
                    None
                })?;
                Some(Installed {
                    name,
                    dir: apps.join("common").join(dir),
                    steam_app_id: Some(id),
                })
            })
        })
        .collect()
}

/// The games of the Epic Games Launcher, from its `Manifests` folder: one
/// JSON `.item` file per game.
pub fn epic_games(manifests: &Path) -> Vec<Installed> {
    files(manifests, |name| name.ends_with(".item"))
        .filter_map(|path| {
            let text = fs::read_to_string(&path).ok()?;
            let item: EpicItem = serde_json::from_str(&text)
                .inspect_err(|e| debug!("unreadable Epic manifest {}: {e}", path.display()))
                .ok()?;
            Some(Installed {
                name: item.display_name,
                dir: item.install_location.into(),
                steam_app_id: None,
            })
        })
        .collect()
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct EpicItem {
    display_name: String,
    install_location: String,
}

/// The files of `dir` whose name passes `keep`; none if it cannot be read.
fn files<F: Fn(&str) -> bool>(dir: &Path, keep: F) -> impl Iterator<Item = PathBuf> + use<F> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(move |entry| entry.file_name().to_str().is_some_and(&keep))
        .map(|entry| entry.path())
}

/// The `path` of each library in `libraryfolders.vdf`.
fn library_folders(text: &str) -> Vec<PathBuf> {
    let Ok(vdf) = keyvalues_parser::parse(text) else {
        return Vec::new();
    };
    let Some(libraries) = vdf.value.get_obj() else {
        return Vec::new();
    };
    libraries
        .values()
        .flatten()
        .filter_map(|library| string(library.get_obj()?, "path"))
        .map(PathBuf::from)
        .collect()
}

/// The app ID, name and install folder of an `appmanifest_<id>.acf`.
fn app_manifest(text: &str) -> Option<(u32, String, String)> {
    let vdf = keyvalues_parser::parse(text).ok()?;
    let app = vdf.value.get_obj()?;
    let id = string(app, "appid")?.parse().ok()?;
    Some((
        id,
        string(app, "name")?.into(),
        string(app, "installdir")?.into(),
    ))
}

fn string<'a>(obj: &'a Obj<'_>, key: &str) -> Option<&'a str> {
    obj.get(key)?.first().and_then(Value::get_str)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_steam_libraries() {
        let text = r#""libraryfolders"
{
	"0"
	{
		"path"		"C:\\Program Files (x86)\\Steam"
		"label"		""
		"apps"
		{
			"228980"		"595530994"
		}
	}
	"1"
	{
		"path"		"D:\\SteamLibrary"
	}
}"#;
        assert_eq!(
            library_folders(text),
            [
                PathBuf::from(r"C:\Program Files (x86)\Steam"),
                PathBuf::from(r"D:\SteamLibrary")
            ]
        );
        assert!(library_folders("not vdf {").is_empty());
    }

    #[test]
    fn reads_a_steam_manifest() {
        let text = r#""AppState"
{
	"appid"		"1029780"
	"universe"		"1"
	"LauncherPath"		"C:\\Program Files (x86)\\Steam\\steam.exe"
	"name"		"Going Medieval"
	"installdir"		"Going Medieval"
}"#;
        assert_eq!(
            app_manifest(text),
            Some((1_029_780, "Going Medieval".into(), "Going Medieval".into()))
        );
        assert_eq!(app_manifest(r#""AppState" { "name" "x" }"#), None);
    }

    #[test]
    fn reads_the_games_of_a_steam_folder_and_of_epic() {
        let root = std::env::temp_dir().join(format!("spool-games-{}", std::process::id()));
        let apps = root.join("Steam").join("steamapps");
        fs::create_dir_all(&apps).unwrap();
        // No libraryfolders.vdf: the Steam folder is the only library.
        fs::write(
            apps.join("appmanifest_10.acf"),
            r#""AppState" { "appid" "10" "name" "Counter-Strike" "installdir" "Half-Life" }"#,
        )
        .unwrap();
        fs::write(apps.join("appmanifest_20.acf"), "broken").unwrap();
        assert_eq!(
            steam_games(&root.join("Steam")),
            [Installed {
                name: "Counter-Strike".into(),
                dir: apps.join("common").join("Half-Life"),
                steam_app_id: Some(10),
            }]
        );

        let manifests = root.join("Manifests");
        fs::create_dir_all(&manifests).unwrap();
        fs::write(
            manifests.join("ABC.item"),
            r#"{"FormatVersion": 0, "DisplayName": "Fortnite",
                "InstallLocation": "C:\\Program Files\\Epic Games\\Fortnite",
                "LaunchExecutable": "FortniteGame/Binaries/Win64/FortniteLauncher.exe"}"#,
        )
        .unwrap();
        fs::write(manifests.join("broken.item"), "{").unwrap();
        assert_eq!(
            epic_games(&manifests),
            [Installed {
                name: "Fortnite".into(),
                dir: r"C:\Program Files\Epic Games\Fortnite".into(),
                steam_app_id: None,
            }]
        );
        assert!(epic_games(&root.join("none")).is_empty());
        fs::remove_dir_all(&root).unwrap();
    }
}
