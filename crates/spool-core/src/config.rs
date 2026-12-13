//! `config.toml` (`docs/architecture.md` §7.4): read at startup, written
//! with every default and its documentation when missing.

use std::fs::{self, OpenOptions};
use std::io;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use thiserror::Error;

/// The documented default configuration, written on first run.
pub const TEMPLATE: &str = include_str!("../default-config.toml");

/// Length of the replay buffer, in seconds (BUF-01).
const BUFFER_LENGTH: RangeInclusive<u32> = 15..=600;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("cannot read {path}: {source}")]
    Read { path: PathBuf, source: io::Error },
    #[error("cannot write the default configuration to {path}: {source}")]
    Write { path: PathBuf, source: io::Error },
    #[error("{path} is invalid: {source}")]
    Parse {
        path: PathBuf,
        source: Box<toml::de::Error>,
    },
    #[error(
        "{path}: buffer.length_secs is {value}, it must be between {} and {}",
        BUFFER_LENGTH.start(),
        BUFFER_LENGTH.end()
    )]
    BufferLength { path: PathBuf, value: u32 },
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub hotkeys: Hotkeys,
    pub buffer: Buffer,
    pub video: Video,
    pub audio: Audio,
    pub storage: Storage,
    pub feedback: Feedback,
    pub startup: Startup,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Hotkeys {
    pub save_clip: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Buffer {
    pub length_secs: u32,
    pub max_memory_mb: u32,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Video {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub adapter: u32,
    pub min_update_interval_ms: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Audio {
    pub system: bool,
    pub microphone: bool,
    pub bitrate_kbps: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Storage {
    /// `None`: [`crate::paths::default_clips_dir`].
    pub folder: Option<PathBuf>,
}

/// "Clip saved" feedback (UX-03).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Feedback {
    pub sound: bool,
    pub notification: bool,
}

/// Start with the system (UX-07).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Startup {
    pub at_login: bool,
}

// The defaults below are the values of TEMPLATE (checked by a test).

impl Default for Startup {
    fn default() -> Self {
        Self { at_login: true }
    }
}

impl Default for Hotkeys {
    fn default() -> Self {
        Self {
            save_clip: "Alt+F10".into(),
        }
    }
}

impl Default for Buffer {
    fn default() -> Self {
        Self {
            length_secs: 30,
            max_memory_mb: 512,
        }
    }
}

impl Default for Video {
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
            fps: 60,
            bitrate_kbps: 20_000,
            adapter: 0,
            min_update_interval_ms: None,
        }
    }
}

impl Default for Audio {
    fn default() -> Self {
        Self {
            system: true,
            microphone: false,
            bitrate_kbps: 160,
        }
    }
}

impl Default for Feedback {
    fn default() -> Self {
        Self {
            sound: true,
            notification: true,
        }
    }
}

impl Config {
    /// Reads the configuration at `path`; writes [`TEMPLATE`] there first if
    /// there is none.
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                write_atomic(path, TEMPLATE).map_err(|source| ConfigError::Write {
                    path: path.to_owned(),
                    source,
                })?;
                TEMPLATE.to_owned()
            }
            Err(source) => {
                return Err(ConfigError::Read {
                    path: path.to_owned(),
                    source,
                });
            }
        };
        Self::parse(path, &text)
    }

    fn parse(path: &Path, text: &str) -> Result<Self, ConfigError> {
        let config: Self = toml::from_str(text).map_err(|source| ConfigError::Parse {
            path: path.to_owned(),
            source: Box::new(source),
        })?;
        let length = config.buffer.length_secs;
        if !BUFFER_LENGTH.contains(&length) {
            return Err(ConfigError::BufferLength {
                path: path.to_owned(),
                value: length,
            });
        }
        Ok(config)
    }
}

/// Temporary file, `fsync`, rename: `path` is either absent or complete.
fn write_atomic(path: &Path, contents: &str) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut part = path.as_os_str().to_owned();
    part.push(".part");
    fs::write(&part, contents)?;
    OpenOptions::new().write(true).open(&part)?.sync_all()?;
    fs::rename(&part, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Result<Config, ConfigError> {
        Config::parse(Path::new("config.toml"), text)
    }

    #[test]
    fn the_template_holds_the_defaults() {
        assert_eq!(parse(TEMPLATE).unwrap(), Config::default());
    }

    #[test]
    fn missing_keys_take_their_default() {
        let config = parse("[buffer]\nlength_secs = 60").unwrap();
        assert_eq!(config.buffer.length_secs, 60);
        assert_eq!(config.buffer.max_memory_mb, 512);
        assert_eq!(config.video, Video::default());
    }

    #[test]
    fn rejects_typos_and_out_of_range_values() {
        let typo = parse("[buffer]\nlenght_secs = 60").unwrap_err().to_string();
        assert!(typo.contains("lenght_secs"), "{typo}");
        assert!(matches!(
            parse("[buffer]\nlength_secs = 5"),
            Err(ConfigError::BufferLength { value: 5, .. })
        ));
    }

    #[test]
    fn writes_the_template_when_missing() {
        let dir = std::env::temp_dir().join(format!("spool-config-{}", std::process::id()));
        let path = dir.join("Spool").join("config.toml");
        assert_eq!(Config::load(&path).unwrap(), Config::default());
        assert_eq!(fs::read_to_string(&path).unwrap(), TEMPLATE);
        fs::remove_dir_all(&dir).unwrap();
    }
}
