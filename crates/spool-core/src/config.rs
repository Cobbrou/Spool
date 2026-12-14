//! `config.toml` (`docs/architecture.md` §7.4): read at startup, written
//! with every default and its documentation when missing.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io;
use std::num::NonZeroU32;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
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
    #[error(
        "{path}: the short clip on \"{keys}\" is {secs} s long, it must be between 1 s and \
         buffer.length_secs ({length} s)"
    )]
    ShortClip {
        path: PathBuf,
        keys: String,
        secs: u32,
        length: u32,
    },
    #[error("{path}: games.custom entries need a non-empty `exe` and `name`")]
    CustomGame { path: PathBuf },
    #[error("cannot change {path}: {source}")]
    Edit {
        path: PathBuf,
        source: Box<dyn std::error::Error + Send + Sync>,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub hotkeys: Hotkeys,
    pub buffer: Buffer,
    pub capture: Capture,
    pub games: Games,
    pub video: Video,
    pub audio: Audio,
    pub storage: Storage,
    pub retention: Retention,
    pub feedback: Feedback,
    pub startup: Startup,
    pub updates: Updates,
    pub logs: Logs,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Hotkeys {
    pub save_clip: String,
    /// LIB-09.
    pub screenshot: String,
    /// Starts or stops a manual recording (BUF-05).
    pub record: String,
    /// More hotkeys, each saving only the end of the buffer (BUF-03).
    pub short_clips: Vec<ShortClip>,
}

/// A hotkey that saves the last `secs` seconds of the buffer (BUF-03).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShortClip {
    pub keys: String,
    pub secs: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Buffer {
    pub length_secs: u32,
    pub max_memory_mb: u32,
    /// Only run the capture and encoding pipeline while a game is detected
    /// (BUF-08).
    pub only_while_gaming: bool,
}

/// What and how to capture (CAP-01, CAP-02, CAP-03, CAP-04, CAP-08, CAP-09).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Capture {
    /// Executable name of the game whose window is captured; `None`: the
    /// configured monitor (or the detected game's window when `follow_game` is on).
    pub window: Option<String>,
    /// Monitor device name (e.g. `\\.\DISPLAY2`) to capture when capturing a
    /// monitor (CAP-09); `None` captures the primary monitor.
    pub monitor: Option<String>,
    /// Automatically capture the detected game's window via WGC while it runs,
    /// falling back to the monitor when no game runs (CAP-04). When `backend`
    /// is `dxgi`, follows the detected game's monitor instead (CAP-09).
    pub follow_game: bool,
    /// Include the mouse cursor in clips and screenshots (CAP-08). Supported
    /// by Windows.Graphics.Capture; DXGI Desktop Duplication does not draw it.
    pub cursor: bool,
    pub backend: CaptureBackend,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CaptureBackend {
    #[default]
    Auto,
    Wgc,
    Dxgi,
}

/// User rules for game detection, profiles and privacy (GAME-02, GAME-03,
/// GAME-05).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Games {
    /// Executables treated as games even when no launcher lists them (GAME-02).
    pub custom: Vec<CustomGame>,
    /// Executables never detected as games and never captured while in the
    /// foreground (GAME-05).
    pub exclude: Vec<String>,
    /// Per-game overrides keyed by game name or executable name, matched
    /// without case (GAME-03).
    pub profiles: BTreeMap<String, GameProfile>,
}

/// A game added by hand (GAME-02).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustomGame {
    /// Executable file name (e.g. `MyGame.exe`) or full path.
    pub exe: String,
    /// Display name used for the clip folder and library.
    pub name: String,
}

/// Per-game overrides for capture, buffer, audio and storage (GAME-03).
/// Any `None` field keeps the global value.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GameProfile {
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<u32>,
    pub quality: Option<Quality>,
    pub rate_control: Option<RateControl>,
    pub bitrate_kbps: Option<u32>,
    pub qp: Option<u8>,
    pub buffer_length_secs: Option<u32>,
    pub audio_system: Option<bool>,
    pub audio_microphone: Option<bool>,
    pub audio_bitrate_kbps: Option<u32>,
    pub folder: Option<PathBuf>,
    pub monitor: Option<String>,
    pub follow_game: Option<bool>,
    pub cursor: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Video {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub quality: Quality,
    pub rate_control: RateControl,
    /// `Quality::Custom` only.
    pub bitrate_kbps: u32,
    /// `Quality::Custom` only.
    pub qp: u8,
    pub adapter: u32,
    /// `None`: matched to the display's refresh rate and `fps`.
    pub min_update_interval_ms: Option<u32>,
}

/// Quality preset (ENC-08).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Quality {
    Low,
    Medium,
    High,
    Ultra,
    Custom,
}

/// Rate control mode (ENC-08).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RateControl {
    Cbr,
    Vbr,
    Cqp,
}

impl Video {
    /// Average bitrate of CBR and VBR, in kb/s: the preset's bits per pixel
    /// times the pixels per second, or `bitrate_kbps` when custom.
    pub fn target_kbps(&self) -> u32 {
        // Bits per 100 pixels: 1080p60 gets about 6, 12, 20 and 30 Mb/s.
        let per_100_pixels: u64 = match self.quality {
            Quality::Low => 5,
            Quality::Medium => 10,
            Quality::High => 16,
            Quality::Ultra => 24,
            Quality::Custom => return self.bitrate_kbps,
        };
        let pixels = u64::from(self.width) * u64::from(self.height) * u64::from(self.fps);
        u32::try_from(pixels * per_100_pixels / 100_000).unwrap_or(u32::MAX)
    }

    /// Quantizer of CQP: the preset's, or `qp` when custom.
    pub fn target_qp(&self) -> u8 {
        match self.quality {
            Quality::Low => 30,
            Quality::Medium => 26,
            Quality::High => 22,
            Quality::Ultra => 18,
            Quality::Custom => self.qp,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Audio {
    pub system: bool,
    /// WASAPI endpoint ID of the output device to capture; `None` uses Windows'
    /// default output device.
    pub system_device: Option<String>,
    pub microphone: bool,
    /// WASAPI endpoint ID of the input device to capture; `None` uses Windows'
    /// default input device.
    pub microphone_device: Option<String>,
    pub bitrate_kbps: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Storage {
    /// `None`: [`crate::paths::default_clips_dir`].
    pub folder: Option<PathBuf>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Retention {
    pub local: LocalRetention,
}

/// Automatic deletion of local clips (LIB-07): off unless a limit is set.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LocalRetention {
    /// Deletes clips older than this.
    pub delete_after_days: Option<NonZeroU32>,
    /// Deletes the oldest clips while all of them take more than this.
    pub max_size_gb: Option<NonZeroU32>,
    pub keep_favorites: bool,
    /// Only deletes a clip that has a verified remote copy.
    pub only_if_synced: bool,
}

/// "Clip saved" feedback (UX-03).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Feedback {
    pub sound: bool,
    pub notification: bool,
}

/// Start with the system (UX-07).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Startup {
    pub at_login: bool,
}

/// Update check (UX-14, UX-15, ADR-0011): opt-in.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Updates {
    pub check_automatically: bool,
    pub channel: UpdateChannel,
}

/// Update release channel (UX-15, ADR-0011).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateChannel {
    /// Stable GitHub Releases only.
    #[default]
    Stable,
    /// Stable releases and pre-releases (`-beta.N`, `-rc.N`, etc.).
    Beta,
}

/// What spoold writes to its logs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Logs {
    pub level: LogLevel,
}

/// `Debug` adds the pipeline's frame counters every 10 s: the mode to
/// reproduce a problem in before sending the logs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Error,
    Warn,
    #[default]
    Info,
    Debug,
    Trace,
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
            screenshot: "Alt+F11".into(),
            record: "Alt+F12".into(),
            short_clips: Vec::new(),
        }
    }
}

impl Default for Buffer {
    fn default() -> Self {
        Self {
            length_secs: 30,
            max_memory_mb: 512,
            only_while_gaming: false,
        }
    }
}

impl Default for Video {
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
            fps: 60,
            quality: Quality::High,
            rate_control: RateControl::Vbr,
            bitrate_kbps: 20_000,
            qp: 22,
            adapter: 0,
            min_update_interval_ms: None,
        }
    }
}

impl Default for Audio {
    fn default() -> Self {
        Self {
            system: true,
            system_device: None,
            microphone: false,
            microphone_device: None,
            bitrate_kbps: 160,
        }
    }
}

impl Default for LocalRetention {
    fn default() -> Self {
        Self {
            delete_after_days: None,
            max_size_gb: None,
            keep_favorites: true,
            only_if_synced: true,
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
    /// Looks up the profile matching a detected game, checking the executable
    /// name first and then the display name, without case (GAME-03).
    pub fn profile_for(&self, name: &str, exe: &str) -> Option<&GameProfile> {
        let find = |target: &str| {
            self.games
                .profiles
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(target))
                .map(|(_, profile)| profile)
        };
        find(exe).or_else(|| find(name))
    }

    /// Returns a copy of `self` with any matching per-game profile (GAME-03)
    /// and automatic source selection (CAP-04) applied.
    pub fn for_game(&self, name: &str, exe: &str) -> Self {
        let mut config = self.clone();
        if let Some(profile) = self.profile_for(name, exe) {
            if let Some(width) = profile.width {
                config.video.width = width;
            }
            if let Some(height) = profile.height {
                config.video.height = height;
            }
            if let Some(fps) = profile.fps {
                config.video.fps = fps;
            }
            if let Some(quality) = profile.quality {
                config.video.quality = quality;
            }
            if let Some(rate_control) = profile.rate_control {
                config.video.rate_control = rate_control;
            }
            if let Some(bitrate_kbps) = profile.bitrate_kbps {
                config.video.bitrate_kbps = bitrate_kbps;
            }
            if let Some(qp) = profile.qp {
                config.video.qp = qp;
            }
            if let Some(length_secs) = profile.buffer_length_secs {
                config.buffer.length_secs = length_secs;
            }
            if let Some(system) = profile.audio_system {
                config.audio.system = system;
            }
            if let Some(microphone) = profile.audio_microphone {
                config.audio.microphone = microphone;
            }
            if let Some(bitrate_kbps) = profile.audio_bitrate_kbps {
                config.audio.bitrate_kbps = bitrate_kbps;
            }
            if let Some(folder) = &profile.folder {
                config.storage.folder = Some(folder.clone());
            }
            if let Some(monitor) = &profile.monitor {
                config.capture.monitor = Some(monitor.clone());
            }
            if let Some(follow_game) = profile.follow_game {
                config.capture.follow_game = follow_game;
            }
            if let Some(cursor) = profile.cursor {
                config.capture.cursor = cursor;
            }
        }
        if config.capture.follow_game
            && config.capture.window.is_none()
            && config.capture.backend != CaptureBackend::Dxgi
            && !exe.is_empty()
        {
            config.capture.window = Some(exe.to_owned());
        }
        config
    }

    /// Sets `updates.check_automatically` in the file at `path`, keeping its
    /// comments and every other value as written.
    pub fn set_check_automatically(path: &Path, on: bool) -> Result<(), ConfigError> {
        let edit = |source: Box<dyn std::error::Error + Send + Sync>| ConfigError::Edit {
            path: path.to_owned(),
            source,
        };
        let text = fs::read_to_string(path).map_err(|e| edit(e.into()))?;
        let mut document: toml_edit::DocumentMut = text.parse().map_err(|e| edit(Box::new(e)))?;
        // A [updates] section at the end, not an inline table at the top.
        if !document.contains_key("updates") {
            document["updates"] = toml_edit::table();
        }
        document["updates"]["check_automatically"] = toml_edit::value(on);
        write_atomic(path, &document.to_string()).map_err(|e| edit(e.into()))
    }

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

    /// Validates and writes `self` to `path` atomically.
    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        self.validate(path)?;
        let text = toml::to_string_pretty(self).map_err(|e| ConfigError::Edit {
            path: path.to_owned(),
            source: Box::new(e),
        })?;
        write_atomic(path, &text).map_err(|source| ConfigError::Write {
            path: path.to_owned(),
            source,
        })
    }

    fn validate(&self, path: &Path) -> Result<(), ConfigError> {
        let length = self.buffer.length_secs;
        if !BUFFER_LENGTH.contains(&length) {
            return Err(ConfigError::BufferLength {
                path: path.to_owned(),
                value: length,
            });
        }
        if let Some(short) = self
            .hotkeys
            .short_clips
            .iter()
            .find(|short| !(1..=length).contains(&short.secs))
        {
            return Err(ConfigError::ShortClip {
                path: path.to_owned(),
                keys: short.keys.clone(),
                secs: short.secs,
                length,
            });
        }
        if self
            .games
            .custom
            .iter()
            .any(|game| game.exe.trim().is_empty() || game.name.trim().is_empty())
        {
            return Err(ConfigError::CustomGame {
                path: path.to_owned(),
            });
        }
        for profile in self.games.profiles.values() {
            if let Some(length) = profile.buffer_length_secs
                && !BUFFER_LENGTH.contains(&length)
            {
                return Err(ConfigError::BufferLength {
                    path: path.to_owned(),
                    value: length,
                });
            }
        }
        Ok(())
    }

    fn parse(path: &Path, text: &str) -> Result<Self, ConfigError> {
        let config: Self = toml::from_str(text).map_err(|source| ConfigError::Parse {
            path: path.to_owned(),
            source: Box::new(source),
        })?;
        config.validate(path)?;
        Ok(config)
    }
}

/// Temporary file, `fsync`, rename: `path` is either absent or complete.
/// Every Spool file but the clips goes through it (the sidecars too).
pub fn write_atomic(path: &Path, contents: &str) -> io::Result<()> {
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
    fn reads_the_log_level() {
        let config = parse("[logs]\nlevel = \"debug\"").unwrap();
        assert_eq!(config.logs.level, LogLevel::Debug);
        assert!(parse("[logs]\nlevel = \"loud\"").is_err());
    }

    #[test]
    fn missing_keys_take_their_default() {
        let config = parse("[buffer]\nlength_secs = 60").unwrap();
        assert_eq!(config.buffer.length_secs, 60);
        assert_eq!(config.buffer.max_memory_mb, 512);
        assert_eq!(config.video, Video::default());
    }

    #[test]
    fn presets_scale_with_the_pixel_rate() {
        let video = Video::default();
        assert_eq!(video.target_kbps(), 19_906);
        let ultra_720p30 = Video {
            width: 1280,
            height: 720,
            fps: 30,
            quality: Quality::Ultra,
            ..video.clone()
        };
        assert_eq!(ultra_720p30.target_kbps(), 6635);
        let custom = Video {
            quality: Quality::Custom,
            bitrate_kbps: 7000,
            qp: 40,
            ..video
        };
        assert_eq!((custom.target_kbps(), custom.target_qp()), (7000, 40));
    }

    #[test]
    fn rejects_typos_and_out_of_range_values() {
        let typo = parse("[buffer]\nlenght_secs = 60").unwrap_err().to_string();
        assert!(typo.contains("lenght_secs"), "{typo}");
        assert!(matches!(
            parse("[buffer]\nlength_secs = 5"),
            Err(ConfigError::BufferLength { value: 5, .. })
        ));
        // 0 days would delete a clip as soon as it is saved.
        let zero = parse("[retention.local]\ndelete_after_days = 0")
            .unwrap_err()
            .to_string();
        assert!(zero.contains("nonzero"), "{zero}");
    }

    #[test]
    fn short_clips_fit_in_the_buffer() {
        let config = parse(
            "[hotkeys]\nshort_clips = [{ keys = \"Alt+F9\", secs = 15 }]\n\
             [buffer]\nlength_secs = 120",
        )
        .unwrap();
        let short = ShortClip {
            keys: "Alt+F9".into(),
            secs: 15,
        };
        assert_eq!(config.hotkeys.short_clips, [short]);
        for secs in [0, 31] {
            let text = format!("[hotkeys]\nshort_clips = [{{ keys = \"Alt+F9\", secs = {secs} }}]");
            assert!(matches!(
                parse(&text),
                Err(ConfigError::ShortClip { length: 30, .. })
            ));
        }
    }

    #[test]
    fn custom_games_and_exclusions() {
        let config = parse(
            "[games]\n\
             custom = [{ exe = \"MyGame.exe\", name = \"My Game\" }]\n\
             exclude = [\"blender.exe\", \"keepassxc.exe\"]",
        )
        .unwrap();
        assert_eq!(
            config.games.custom,
            [CustomGame {
                exe: "MyGame.exe".into(),
                name: "My Game".into(),
            }]
        );
        assert_eq!(config.games.exclude, ["blender.exe", "keepassxc.exe"]);
        assert!(matches!(
            parse("[games]\ncustom = [{ exe = \"\", name = \"My Game\" }]"),
            Err(ConfigError::CustomGame { .. })
        ));
        assert!(matches!(
            parse("[games]\ncustom = [{ exe = \"MyGame.exe\", name = \"  \" }]"),
            Err(ConfigError::CustomGame { .. })
        ));
    }

    #[test]
    fn per_game_profiles_override_the_global_config() {
        let config = parse(
            "[video]\n\
             fps = 60\n\
             quality = \"medium\"\n\
             [buffer]\n\
             length_secs = 30\n\
             [games.profiles.\"ELDEN RING\"]\n\
             quality = \"ultra\"\n\
             buffer_length_secs = 120\n\
             audio_microphone = true\n\
             folder = \"D:/Clips/EldenRing\"\n\
             [games.profiles.\"valorant-win64-shipping.exe\"]\n\
             fps = 30\n\
             audio_system = false",
        )
        .unwrap();

        let elden = config.for_game("elden ring", "eldenring.exe");
        assert_eq!(elden.video.quality, Quality::Ultra);
        assert_eq!(elden.video.fps, 60);
        assert_eq!(elden.buffer.length_secs, 120);
        assert!(elden.audio.microphone);
        assert!(elden.audio.system);
        assert_eq!(
            elden.storage.folder,
            Some(PathBuf::from("D:/Clips/EldenRing"))
        );

        let val = config.for_game("VALORANT", "VALORANT-Win64-Shipping.exe");
        assert_eq!(val.video.fps, 30);
        assert_eq!(val.video.quality, Quality::Medium);
        assert!(!val.audio.system);

        // Unmatched game keeps the global configuration.
        assert_eq!(config.for_game("Other", "other.exe"), config);

        // Out-of-range buffer length in a profile is rejected.
        assert!(matches!(
            parse("[games.profiles.Test]\nbuffer_length_secs = 5"),
            Err(ConfigError::BufferLength { value: 5, .. })
        ));
    }

    #[test]
    fn follow_game_selects_the_detected_game_window() {
        let auto = parse(
            "[capture]\n\
             follow_game = true\n\
             [games.profiles.\"ELDEN RING\"]\n\
             follow_game = false",
        )
        .unwrap();
        assert_eq!(
            auto.for_game("Counter-Strike 2", "cs2.exe").capture.window,
            Some("cs2.exe".into())
        );
        // Per-game profile can opt out of window capture for one game.
        assert_eq!(
            auto.for_game("ELDEN RING", "eldenring.exe").capture.window,
            None
        );
        assert_eq!(auto.for_game("Empty", "").capture.window, None);

        // Explicit capture.window always wins over follow_game.
        let pinned = parse(
            "[capture]\n\
             window = \"pinned.exe\"\n\
             follow_game = true",
        )
        .unwrap();
        assert_eq!(
            pinned
                .for_game("Counter-Strike 2", "cs2.exe")
                .capture
                .window,
            Some("pinned.exe".into())
        );

        // DXGI only captures the monitor: follow_game is ignored.
        let dxgi = parse(
            "[capture]\n\
             backend = \"dxgi\"\n\
             follow_game = true",
        )
        .unwrap();
        assert_eq!(
            dxgi.for_game("Counter-Strike 2", "cs2.exe").capture.window,
            None
        );

        // Per-game profile can opt in to follow_game when globally off.
        let opt_in = parse(
            "[games.profiles.VALORANT]\n\
             follow_game = true",
        )
        .unwrap();
        assert_eq!(
            opt_in
                .for_game("VALORANT", "VALORANT-Win64-Shipping.exe")
                .capture
                .window,
            Some("VALORANT-Win64-Shipping.exe".into())
        );
        assert_eq!(
            opt_in
                .for_game("Counter-Strike 2", "cs2.exe")
                .capture
                .window,
            None
        );
    }

    #[test]
    fn cursor_option_defaults_to_hidden_and_can_be_overridden_per_game() {
        assert!(!Config::default().capture.cursor);
        let config = parse(
            "[capture]\n\
             cursor = true\n\
             [games.profiles.VALORANT]\n\
             cursor = false",
        )
        .unwrap();
        assert!(config.capture.cursor);
        assert!(
            config
                .for_game("League of Legends", "League of Legends.exe")
                .capture
                .cursor
        );
        assert!(
            !config
                .for_game("VALORANT", "VALORANT-Win64-Shipping.exe")
                .capture
                .cursor
        );
    }

    #[test]
    fn the_update_switch_keeps_the_rest_of_the_file() {
        let dir = std::env::temp_dir().join(format!("spool-updates-{}", std::process::id()));
        let path = dir.join("config.toml");
        fs::create_dir_all(&dir).unwrap();
        // An older file, without [updates].
        let old = "# mine\n[buffer]\nlength_secs = 60 # one minute\n";
        fs::write(&path, old).unwrap();
        Config::set_check_automatically(&path, true).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.starts_with(old), "{text}");
        let config = parse(&text).unwrap();
        assert!(config.updates.check_automatically);
        assert_eq!(config.buffer.length_secs, 60);

        fs::write(&path, TEMPLATE).unwrap();
        Config::set_check_automatically(&path, true).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(
            text,
            TEMPLATE.replace("check_automatically = false", "check_automatically = true")
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn writes_the_template_when_missing() {
        let dir = std::env::temp_dir().join(format!("spool-config-{}", std::process::id()));
        let path = dir.join("Spool").join("config.toml");
        assert_eq!(Config::load(&path).unwrap(), Config::default());
        assert_eq!(fs::read_to_string(&path).unwrap(), TEMPLATE);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn save_round_trips_and_validates() {
        let dir = std::env::temp_dir().join(format!("spool-save-{}", std::process::id()));
        let path = dir.join("config.toml");
        let mut config = Config::default();
        config.buffer.length_secs = 90;
        config.buffer.only_while_gaming = true;
        config.capture.follow_game = true;
        config.capture.cursor = true;
        config.video.quality = Quality::Ultra;
        config.games.exclude.push("KeePassXC.exe".into());
        config.save(&path).unwrap();
        assert_eq!(Config::load(&path).unwrap(), config);

        config.buffer.length_secs = 5;
        assert!(matches!(
            config.save(&path),
            Err(ConfigError::BufferLength { value: 5, .. })
        ));
        fs::remove_dir_all(&dir).unwrap();
    }
}
