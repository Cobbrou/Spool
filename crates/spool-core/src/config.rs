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

/// Length of the in-RAM replay buffer, in seconds (BUF-01).
const BUFFER_LENGTH: RangeInclusive<u32> = 15..=600;

/// Length of the disk-backed replay buffer, in seconds (BUF-06: up to 2 hours).
const BUFFER_LENGTH_DISK: RangeInclusive<u32> = 15..=7200;

/// Duration of each rolling disk segment, in seconds (BUF-06).
const BUFFER_SEGMENT_SECS: RangeInclusive<u32> = 5..=120;

/// Minimum disk quota for the disk-backed replay buffer, in MB (BUF-06).
const BUFFER_MIN_DISK_MB: u32 = 256;

/// Extra seconds kept after pressing Save Clip (BUF-04: "before + after").
const BUFFER_AFTER: RangeInclusive<u32> = 0..=60;

/// Linear gain range for per-track audio volume (AUD-06): 0% (mute) to 200% (+6 dB).
const AUDIO_VOLUME: RangeInclusive<f32> = 0.0..=2.0;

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
    #[error("{path}: buffer.length_secs is {value}, it must be between {min} and {max}")]
    BufferLength {
        path: PathBuf,
        value: u32,
        min: u32,
        max: u32,
    },
    #[error(
        "{path}: buffer.segment_secs is {value}, it must be between {} and {}",
        BUFFER_SEGMENT_SECS.start(),
        BUFFER_SEGMENT_SECS.end()
    )]
    BufferSegmentSecs { path: PathBuf, value: u32 },
    #[error("{path}: buffer.max_disk_mb is {value}, it must be at least {BUFFER_MIN_DISK_MB}")]
    BufferMaxDiskMb { path: PathBuf, value: u32 },
    #[error(
        "{path}: buffer.after_secs is {value}, it must be between {} and {}",
        BUFFER_AFTER.start(),
        BUFFER_AFTER.end()
    )]
    BufferAfter { path: PathBuf, value: u32 },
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
    #[error(
        "{path}: storage backend id \"{id}\" is invalid (use ASCII letters, digits, `-` or `_`)"
    )]
    InvalidStorageBackend { path: PathBuf, id: String },
    #[error("{path}: duplicate storage backend id \"{id}\"")]
    DuplicateStorageBackend { path: PathBuf, id: String },
    #[error("{path}: storage rule \"{rule}\" references unknown backend \"{backend}\"")]
    UnknownStorageBackend {
        path: PathBuf,
        rule: String,
        backend: String,
    },
    #[error(
        "{path}: discord.application_id \"{id}\" is invalid (expected a numeric Discord application ID)"
    )]
    InvalidDiscordApplicationId { path: PathBuf, id: String },
    #[error(
        "{path}: {field} is {value}, it must be between {} and {}",
        AUDIO_VOLUME.start(),
        AUDIO_VOLUME.end()
    )]
    InvalidVolume {
        path: PathBuf,
        field: &'static str,
        value: f32,
    },
    #[error("{path}: api.port is {value}, it must be between 1024 and 65535")]
    InvalidApiPort { path: PathBuf, value: u16 },
    #[error("{path}: {field} \"{value}\" is invalid: {source}")]
    InvalidGamepadHotkey {
        path: PathBuf,
        field: &'static str,
        value: String,
        source: crate::gamepad::GamepadComboError,
    },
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
    pub compression: Compression,
    pub feedback: Feedback,
    pub discord: Discord,
    pub api: Api,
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
    /// Mutes or unmutes the microphone track (AUD-05); empty: none.
    pub mic_mute: String,
    /// Marks this moment in the buffer (BUF-07); empty: none.
    pub mark: String,
    /// More hotkeys, each saving only the end of the buffer (BUF-03).
    pub short_clips: Vec<ShortClip>,
    /// Gamepad button combo for Save Clip (UX-05, XInput); empty: none.
    pub gamepad_save_clip: String,
    /// Gamepad button combo for Screenshot (UX-05, XInput); empty: none.
    pub gamepad_screenshot: String,
    /// Gamepad button combo for Manual Recording (UX-05, XInput); empty: none.
    pub gamepad_record: String,
    /// Gamepad button combo for Microphone Mute (UX-05, XInput); empty: none.
    pub gamepad_mic_mute: String,
    /// Gamepad button combo for Mark Moment (UX-05, XInput); empty: none.
    pub gamepad_mark: String,
}

/// A hotkey that saves the last `secs` seconds of the buffer (BUF-03).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShortClip {
    pub keys: String,
    pub secs: u32,
}

/// Where replay buffer packets are stored (BUF-01 RAM vs BUF-06 rolling disk).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BufferMode {
    #[default]
    Ram,
    Disk,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Buffer {
    /// Storage mode: `"ram"` (15–600 s) or `"disk"` (rolling segments, 15–7200 s, BUF-06).
    pub mode: BufferMode,
    pub length_secs: u32,
    /// Extra seconds to keep recording after pressing Save Clip (BUF-04:
    /// "before + after", `0..=60`; `0` saves immediately).
    pub after_secs: u32,
    pub max_memory_mb: u32,
    /// Disk space cap of the rolling disk buffer, in MB (BUF-06, min 256).
    pub max_disk_mb: u32,
    /// Rolling segment duration for `mode = "disk"`, in seconds (`5..=120`, BUF-06).
    pub segment_secs: u32,
    /// Custom folder for rolling disk segments (BUF-06); `None` uses
    /// [`crate::paths::buffer_dir`].
    pub disk_dir: Option<PathBuf>,
    /// Only run the capture and encoding pipeline while a game is detected
    /// (BUF-08).
    pub only_while_gaming: bool,
    /// Automatically pause capture while the workstation is locked (BUF-09).
    pub pause_on_lock: bool,
    /// Automatically pause capture while the detected game window is minimized
    /// (BUF-09).
    pub pause_when_minimized: bool,
    /// Automatically pause capture after this many seconds without keyboard or
    /// mouse input (BUF-09); `None` disables inactivity pause.
    pub pause_after_idle_secs: Option<NonZeroU32>,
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
    pub codec: Option<VideoCodec>,
    pub hdr: Option<bool>,
    pub quality: Option<Quality>,
    pub rate_control: Option<RateControl>,
    pub bitrate_kbps: Option<u32>,
    pub qp: Option<u8>,
    pub buffer_mode: Option<BufferMode>,
    pub buffer_length_secs: Option<u32>,
    pub buffer_after_secs: Option<u32>,
    pub audio_system: Option<bool>,
    pub audio_system_mode: Option<SystemAudioMode>,
    pub audio_exclude_app: Option<String>,
    pub audio_system_volume: Option<f32>,
    pub audio_microphone: Option<bool>,
    pub audio_microphone_volume: Option<f32>,
    pub audio_voice_app: Option<String>,
    pub audio_voice_volume: Option<f32>,
    pub audio_bitrate_kbps: Option<u32>,
    pub folder: Option<PathBuf>,
    pub monitor: Option<String>,
    pub follow_game: Option<bool>,
    pub cursor: Option<bool>,
    /// Backend IDs to upload clips from this game to (GAME-03, STO-10).
    pub upload_to: Option<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Video {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    /// Video codec (ENC-05..ENC-07): `"h264"`, `"hevc"`, or `"av1"`.
    pub codec: VideoCodec,
    /// Capture and encode in 10-bit HDR (BT.2020 PQ) when the captured display
    /// is in HDR mode (CAP-06).
    pub hdr: bool,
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

/// Video codec (ENC-05 H.264, ENC-06 HEVC, ENC-07 AV1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VideoCodec {
    #[default]
    H264,
    Hevc,
    Av1,
}

impl VideoCodec {
    /// Canonical lowercase name used in `config.toml` and clip sidecars.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::H264 => "h264",
            Self::Hevc => "hevc",
            Self::Av1 => "av1",
        }
    }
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
    /// times the pixels per second (scaled for HEVC/AV1 compression efficiency),
    /// or `bitrate_kbps` when custom.
    pub fn target_kbps(&self) -> u32 {
        // Bits per 100 pixels for H.264: 1080p60 gets about 6, 12, 20 and 30 Mb/s.
        let per_100_pixels: u64 = match self.quality {
            Quality::Low => 5,
            Quality::Medium => 10,
            Quality::High => 16,
            Quality::Ultra => 24,
            Quality::Custom => return self.bitrate_kbps,
        };
        // HEVC and AV1 reach comparable visual quality at lower bitrates
        // (ENC-06: ~25% smaller, ENC-07: ~35% smaller).
        let codec_pct: u64 = match self.codec {
            VideoCodec::H264 => 100,
            VideoCodec::Hevc => 75,
            VideoCodec::Av1 => 65,
        };
        let pixels = u64::from(self.width) * u64::from(self.height) * u64::from(self.fps);
        u32::try_from(pixels * per_100_pixels * codec_pct / 10_000_000).unwrap_or(u32::MAX)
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

/// How system audio is captured (AUD-01, AUD-04).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SystemAudioMode {
    /// Capture all desktop audio on the selected/default output device.
    #[default]
    All,
    /// Capture only the detected/captured game's process tree via WASAPI
    /// Process Loopback (`INCLUDE_TARGET_PROCESS_TREE`), falling back to all
    /// system audio when no game is running.
    GameOnly,
    /// Capture all system audio except `audio.exclude_app` via WASAPI Process
    /// Loopback (`EXCLUDE_TARGET_PROCESS_TREE`), falling back to all system
    /// audio when that application is not running.
    ExcludeApp,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Audio {
    pub system: bool,
    /// Per-application audio mode (AUD-04): `"all"`, `"game_only"`, or
    /// `"exclude_app"`.
    pub system_mode: SystemAudioMode,
    /// Executable name excluded when `system_mode = "exclude_app"` (AUD-04),
    /// e.g. `"Discord.exe"`.
    pub exclude_app: Option<String>,
    /// WASAPI endpoint ID of the output device to capture; `None` uses Windows'
    /// default output device.
    pub system_device: Option<String>,
    /// Linear gain for the system audio track (AUD-06): `1.0` = 100%, `0.0`..=`2.0`.
    pub system_volume: f32,
    pub microphone: bool,
    /// WASAPI endpoint ID of the input device to capture; `None` uses Windows'
    /// default input device.
    pub microphone_device: Option<String>,
    /// Linear gain for the microphone track (AUD-06): `1.0` = 100%, `0.0`..=`2.0`.
    pub microphone_volume: f32,
    /// Optional executable name captured on its own separate AAC track via
    /// WASAPI Process Loopback (AUD-03, AUD-04), e.g. `"Discord.exe"`.
    pub voice_app: Option<String>,
    /// Linear gain for the separate voice-chat track (AUD-03, AUD-06):
    /// `1.0` = 100%, `0.0`..=`2.0`.
    pub voice_volume: f32,
    pub bitrate_kbps: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Storage {
    /// `None`: [`crate::paths::default_clips_dir`].
    pub folder: Option<PathBuf>,
    /// Sync engine settings (STO-08, STO-09).
    pub sync: SyncSettings,
    /// Configured external storage backends (STO-02..STO-07). Secrets (OAuth
    /// tokens, access keys, passwords) are never stored here; they live in the
    /// OS keychain (PRV-03), keyed by each backend's `id`.
    pub backends: Vec<StorageBackendConfig>,
    /// Automatic upload rules (STO-10).
    pub rules: Vec<SyncRule>,
}

/// Sync engine settings (STO-08, STO-09).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SyncSettings {
    /// Pause uploads while a game is in the foreground (STO-09).
    pub pause_while_gaming: bool,
    /// Maximum number of concurrent uploads (default: 1).
    pub max_concurrent_uploads: NonZeroU32,
    /// Optional upload bandwidth cap in kilobits per second (`None` = unlimited).
    pub bandwidth_limit_kbps: Option<NonZeroU32>,
}

impl Default for SyncSettings {
    fn default() -> Self {
        Self {
            pause_while_gaming: true,
            max_concurrent_uploads: NonZeroU32::MIN,
            bandwidth_limit_kbps: None,
        }
    }
}

/// Configuration of a single external storage backend (STO-02..STO-07).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StorageBackendConfig {
    /// Unique identifier referenced by rules and the OS keychain (e.g. `"r2-main"`).
    pub id: String,
    /// Human-readable display name.
    pub name: String,
    /// Whether uploads to this backend are enabled.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Remote root folder prefix (default: `"Spool"`).
    #[serde(default = "default_remote_root")]
    pub root: String,
    /// Encrypt clips, sidecars and thumbnails client-side with `age` before
    /// uploading (STO-11). Incompatible with public share links.
    #[serde(default)]
    pub encrypt: bool,
    /// Backend-specific non-secret configuration.
    #[serde(flatten)]
    pub kind: StorageBackendKind,
}

fn default_true() -> bool {
    true
}

fn default_remote_root() -> String {
    "Spool".into()
}

fn default_s3_region() -> String {
    "auto".into()
}

/// Non-secret parameters for each supported storage backend (STO-03..STO-07).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum StorageBackendKind {
    /// S3-compatible object storage: AWS S3, Cloudflare R2, Backblaze B2,
    /// MinIO, Wasabi (STO-04). Access key ID and secret access key live in the
    /// OS keychain.
    S3 {
        /// Custom S3 endpoint URL (required for R2, B2, MinIO, Wasabi).
        #[serde(default)]
        endpoint: Option<String>,
        /// Region name (default `"auto"` for R2).
        #[serde(default = "default_s3_region")]
        region: String,
        /// Bucket name.
        bucket: String,
        /// Optional public base URL for direct share links (e.g. `https://clips.example.com`).
        #[serde(default)]
        public_url: Option<String>,
        /// Presigned URL lifetime in seconds when `public_url` is unset (default: 7 days).
        #[serde(default)]
        presign_expiry_secs: Option<u64>,
        /// Force path-style addressing (`endpoint/bucket/key`, needed for MinIO).
        #[serde(default)]
        force_path_style: bool,
    },
    /// WebDAV / Nextcloud server (STO-05). Password lives in the OS keychain.
    WebDav {
        /// Base WebDAV endpoint URL.
        endpoint: String,
        /// Username (optional if anonymous).
        #[serde(default)]
        username: Option<String>,
    },
    /// Google Drive (STO-03, PRV-04). OAuth tokens live in the OS keychain.
    GDrive {
        /// Optional custom Google Cloud OAuth client ID.
        #[serde(default)]
        client_id: Option<String>,
    },
    /// Microsoft OneDrive (STO-06). OAuth tokens live in the OS keychain.
    OneDrive {
        /// Optional custom Azure/Entra OAuth client ID.
        #[serde(default)]
        client_id: Option<String>,
    },
    /// Dropbox (STO-06). OAuth tokens live in the OS keychain.
    Dropbox {
        /// Optional custom Dropbox OAuth client ID.
        #[serde(default)]
        client_id: Option<String>,
    },
    /// SFTP server / NAS (STO-07). Key passphrase or password lives in the OS keychain.
    Sftp {
        /// `host` or `host:port`.
        endpoint: String,
        /// SSH username.
        user: String,
        /// Optional path to the SSH private key file.
        #[serde(default)]
        key_path: Option<PathBuf>,
    },
    /// Local filesystem / mounted NAS folder (also useful for tests).
    Local {
        /// Destination directory path.
        path: PathBuf,
    },
}

/// Automatic upload rule (STO-10).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SyncRule {
    /// Human-readable rule name.
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Conditions that must all match for this rule to apply.
    #[serde(default)]
    pub when: SyncRuleCondition,
    /// Target backend IDs from `storage.backends`.
    pub upload_to: Vec<String>,
}

/// Filter conditions for a [`SyncRule`] (STO-10). All set fields are AND-ed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SyncRuleCondition {
    /// Match only favorites (`true`) or non-favorites (`false`).
    pub favorite: Option<bool>,
    /// Match clips from a specific game (case-insensitive).
    pub game: Option<String>,
    /// Match clips having ALL of these tags (case-insensitive).
    pub tags: Vec<String>,
    /// Match `"clip"` or `"screenshot"` (case-insensitive).
    pub kind: Option<String>,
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

/// Target codec for deferred background compression (LIB-10).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CompressionCodec {
    #[default]
    Hevc,
    Av1,
}

impl CompressionCodec {
    /// Canonical lowercase name used in `config.toml`, CLI flags and sidecars.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Hevc => "hevc",
            Self::Av1 => "av1",
        }
    }

    /// Equivalent [`VideoCodec`] passed to the encoder.
    pub const fn to_video_codec(self) -> VideoCodec {
        match self {
            Self::Hevc => VideoCodec::Hevc,
            Self::Av1 => VideoCodec::Av1,
        }
    }
}

impl std::str::FromStr for CompressionCodec {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "hevc" | "h265" => Ok(Self::Hevc),
            "av1" => Ok(Self::Av1),
            other => Err(format!("unknown codec `{other}`: use `hevc` or `av1`")),
        }
    }
}

/// Quality preset for deferred background compression (LIB-10).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CompressionQuality {
    Low,
    #[default]
    Medium,
    High,
    Ultra,
}

impl CompressionQuality {
    /// Canonical lowercase name used in `config.toml` and CLI flags.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Ultra => "ultra",
        }
    }

    /// Target VBR bitrate in kb/s for a clip of `width × height` at `fps`
    /// encoded with `codec` (matching [`Video::target_kbps`]).
    pub fn target_kbps(self, width: u32, height: u32, fps: u32, codec: CompressionCodec) -> u32 {
        let per_100_pixels: u64 = match self {
            Self::Low => 5,
            Self::Medium => 10,
            Self::High => 16,
            Self::Ultra => 24,
        };
        let codec_pct: u64 = match codec {
            CompressionCodec::Hevc => 75,
            CompressionCodec::Av1 => 65,
        };
        let pixels = u64::from(width) * u64::from(height) * u64::from(fps.max(1));
        u32::try_from(pixels * per_100_pixels * codec_pct / 10_000_000).unwrap_or(u32::MAX)
    }
}

impl std::str::FromStr for CompressionQuality {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "low" => Ok(Self::Low),
            "medium" => Ok(Self::Medium),
            "high" => Ok(Self::High),
            "ultra" => Ok(Self::Ultra),
            other => Err(format!(
                "unknown quality `{other}`: use `low`, `medium`, `high` or `ultra`"
            )),
        }
    }
}

/// Deferred background compression (LIB-10): re-encodes older clips to HEVC or
/// AV1 on the GPU when idle to save disk space. Off by default.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Compression {
    /// Enable automatic background re-encoding in `spoold`.
    pub enabled: bool,
    /// Target codec: `"hevc"` (default) or `"av1"`.
    pub codec: CompressionCodec,
    /// Quality preset: `"low"`, `"medium"`, `"high"` or `"ultra"`.
    pub quality: CompressionQuality,
    /// Minimum age of a clip before background compression picks it up, in hours
    /// (`0` = eligible immediately).
    pub after_hours: u32,
    /// Pause background compression while a game is running.
    pub pause_while_gaming: bool,
    /// Skip favorite clips when compressing automatically.
    pub skip_favorites: bool,
}

/// "Clip saved" feedback (UX-03, UX-04).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Feedback {
    pub sound: bool,
    pub notification: bool,
    /// Borderless topmost in-game notification overlay (UX-04, no injection).
    pub overlay: bool,
    /// Corner of the active monitor where the overlay appears (UX-04).
    pub overlay_position: OverlayPosition,
}

/// Screen corner for the in-game notification overlay (UX-04).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OverlayPosition {
    #[default]
    TopRight,
    TopLeft,
    BottomRight,
    BottomLeft,
}

/// Discord Rich Presence (SHR-08): opt-in local Discord client IPC only, no
/// account link and no network calls from Spool.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Discord {
    /// Publish Spool's status to the local Discord client. Off by default.
    pub rich_presence: bool,
    /// Include the detected game name in the status.
    pub show_game: bool,
    /// Include how many clips have been saved in this session.
    pub show_clip_count: bool,
    /// Optional Discord application ID override. Unset uses `SPOOL_DISCORD_APP_ID`
    /// when provided.
    pub application_id: Option<String>,
}

/// Local HTTP JSON API for Stream Deck, macros and scripts (UX-11).
/// Always binds to `127.0.0.1` only; off by default.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Api {
    pub enabled: bool,
    /// Loopback TCP port (`1024..=65535`).
    pub port: u16,
    /// When `true`, every request must carry `Authorization: Bearer <token>`
    /// matching the token stored in the OS keychain (`PRV-03`).
    pub require_token: bool,
}

impl Default for Api {
    fn default() -> Self {
        Self {
            enabled: false,
            port: 18421,
            require_token: false,
        }
    }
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
            mic_mute: String::new(),
            mark: String::new(),
            short_clips: Vec::new(),
            gamepad_save_clip: String::new(),
            gamepad_screenshot: String::new(),
            gamepad_record: String::new(),
            gamepad_mic_mute: String::new(),
            gamepad_mark: String::new(),
        }
    }
}

impl Default for Buffer {
    fn default() -> Self {
        Self {
            mode: BufferMode::Ram,
            length_secs: 30,
            after_secs: 0,
            max_memory_mb: 512,
            max_disk_mb: 4096,
            segment_secs: 30,
            disk_dir: None,
            only_while_gaming: false,
            pause_on_lock: true,
            pause_when_minimized: false,
            pause_after_idle_secs: None,
        }
    }
}

impl Default for Video {
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
            fps: 60,
            codec: VideoCodec::H264,
            hdr: false,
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
            system_mode: SystemAudioMode::All,
            exclude_app: None,
            system_device: None,
            system_volume: 1.0,
            microphone: false,
            microphone_device: None,
            microphone_volume: 1.0,
            voice_app: None,
            voice_volume: 1.0,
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

impl Default for Compression {
    fn default() -> Self {
        Self {
            enabled: false,
            codec: CompressionCodec::Hevc,
            quality: CompressionQuality::Medium,
            after_hours: 24,
            pause_while_gaming: true,
            skip_favorites: false,
        }
    }
}

impl Default for Feedback {
    fn default() -> Self {
        Self {
            sound: true,
            notification: true,
            overlay: true,
            overlay_position: OverlayPosition::TopRight,
        }
    }
}

impl Default for Discord {
    fn default() -> Self {
        Self {
            rich_presence: false,
            show_game: true,
            show_clip_count: true,
            application_id: None,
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
            if let Some(codec) = profile.codec {
                config.video.codec = codec;
            }
            if let Some(hdr) = profile.hdr {
                config.video.hdr = hdr;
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
            if let Some(mode) = profile.buffer_mode {
                config.buffer.mode = mode;
            }
            if let Some(length_secs) = profile.buffer_length_secs {
                config.buffer.length_secs = length_secs;
            }
            if let Some(after_secs) = profile.buffer_after_secs {
                config.buffer.after_secs = after_secs;
            }
            if let Some(system) = profile.audio_system {
                config.audio.system = system;
            }
            if let Some(mode) = profile.audio_system_mode {
                config.audio.system_mode = mode;
            }
            if let Some(exclude) = &profile.audio_exclude_app {
                config.audio.exclude_app = Some(exclude.clone());
            }
            if let Some(volume) = profile.audio_system_volume {
                config.audio.system_volume = volume;
            }
            if let Some(microphone) = profile.audio_microphone {
                config.audio.microphone = microphone;
            }
            if let Some(volume) = profile.audio_microphone_volume {
                config.audio.microphone_volume = volume;
            }
            if let Some(voice_app) = &profile.audio_voice_app {
                config.audio.voice_app = Some(voice_app.clone());
            }
            if let Some(volume) = profile.audio_voice_volume {
                config.audio.voice_volume = volume;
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
        let range = match self.buffer.mode {
            BufferMode::Ram => BUFFER_LENGTH,
            BufferMode::Disk => BUFFER_LENGTH_DISK,
        };
        if !range.contains(&length) {
            return Err(ConfigError::BufferLength {
                path: path.to_owned(),
                value: length,
                min: *range.start(),
                max: *range.end(),
            });
        }
        if !BUFFER_SEGMENT_SECS.contains(&self.buffer.segment_secs) {
            return Err(ConfigError::BufferSegmentSecs {
                path: path.to_owned(),
                value: self.buffer.segment_secs,
            });
        }
        if self.buffer.max_disk_mb < BUFFER_MIN_DISK_MB {
            return Err(ConfigError::BufferMaxDiskMb {
                path: path.to_owned(),
                value: self.buffer.max_disk_mb,
            });
        }
        if !BUFFER_AFTER.contains(&self.buffer.after_secs) {
            return Err(ConfigError::BufferAfter {
                path: path.to_owned(),
                value: self.buffer.after_secs,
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
        let check_volume = |field: &'static str, value: f32| -> Result<(), ConfigError> {
            if !value.is_finite() || !AUDIO_VOLUME.contains(&value) {
                return Err(ConfigError::InvalidVolume {
                    path: path.to_owned(),
                    field,
                    value,
                });
            }
            if self.api.port < 1024 {
                return Err(ConfigError::InvalidApiPort {
                    path: path.to_owned(),
                    value: self.api.port,
                });
            }
            Ok(())
        };
        check_volume("audio.system_volume", self.audio.system_volume)?;
        check_volume("audio.microphone_volume", self.audio.microphone_volume)?;
        check_volume("audio.voice_volume", self.audio.voice_volume)?;
        for profile in self.games.profiles.values() {
            if let Some(length) = profile.buffer_length_secs {
                let mode = profile.buffer_mode.unwrap_or(self.buffer.mode);
                let range = match mode {
                    BufferMode::Ram => BUFFER_LENGTH,
                    BufferMode::Disk => BUFFER_LENGTH_DISK,
                };
                if !range.contains(&length) {
                    return Err(ConfigError::BufferLength {
                        path: path.to_owned(),
                        value: length,
                        min: *range.start(),
                        max: *range.end(),
                    });
                }
            }
            if let Some(after) = profile.buffer_after_secs
                && !BUFFER_AFTER.contains(&after)
            {
                return Err(ConfigError::BufferAfter {
                    path: path.to_owned(),
                    value: after,
                });
            }
            if let Some(volume) = profile.audio_system_volume {
                check_volume("games.profiles.audio_system_volume", volume)?;
            }
            if let Some(volume) = profile.audio_microphone_volume {
                check_volume("games.profiles.audio_microphone_volume", volume)?;
            }
            if let Some(volume) = profile.audio_voice_volume {
                check_volume("games.profiles.audio_voice_volume", volume)?;
            }
        }
        let mut backend_ids = std::collections::HashSet::new();
        for backend in &self.storage.backends {
            let valid = !backend.id.is_empty()
                && backend
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
            if !valid {
                return Err(ConfigError::InvalidStorageBackend {
                    path: path.to_owned(),
                    id: backend.id.clone(),
                });
            }
            if !backend_ids.insert(backend.id.as_str()) {
                return Err(ConfigError::DuplicateStorageBackend {
                    path: path.to_owned(),
                    id: backend.id.clone(),
                });
            }
        }
        for rule in &self.storage.rules {
            for target in &rule.upload_to {
                if !backend_ids.contains(target.as_str()) {
                    return Err(ConfigError::UnknownStorageBackend {
                        path: path.to_owned(),
                        rule: rule.name.clone(),
                        backend: target.clone(),
                    });
                }
            }
        }
        if let Some(id) = &self.discord.application_id {
            let trimmed = id.trim();
            if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
                return Err(ConfigError::InvalidDiscordApplicationId {
                    path: path.to_owned(),
                    id: id.clone(),
                });
            }
        }
        if self.api.port < 1024 {
            return Err(ConfigError::InvalidApiPort {
                path: path.to_owned(),
                value: self.api.port,
            });
        }
        for (field, value) in [
            ("hotkeys.gamepad_save_clip", &self.hotkeys.gamepad_save_clip),
            (
                "hotkeys.gamepad_screenshot",
                &self.hotkeys.gamepad_screenshot,
            ),
            ("hotkeys.gamepad_record", &self.hotkeys.gamepad_record),
            ("hotkeys.gamepad_mic_mute", &self.hotkeys.gamepad_mic_mute),
            ("hotkeys.gamepad_mark", &self.hotkeys.gamepad_mark),
        ] {
            if !value.trim().is_empty() {
                value
                    .parse::<crate::gamepad::GamepadCombo>()
                    .map_err(|source| ConfigError::InvalidGamepadHotkey {
                        path: path.to_owned(),
                        field,
                        value: value.clone(),
                        source,
                    })?;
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
    use std::sync::atomic::{AtomicU64, Ordering};

    static PART_SEQ: AtomicU64 = AtomicU64::new(0);

    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let seq = PART_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut part = path.as_os_str().to_owned();
    part.push(format!(".{}.{seq}.part", std::process::id()));
    let write_res = (|| {
        fs::write(&part, contents)?;
        OpenOptions::new().write(true).open(&part)?.sync_all()?;
        fs::rename(&part, path)
    })();
    if write_res.is_err() {
        let _ = fs::remove_file(&part);
    }
    write_res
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
        // 4K60 and high-FPS presets (CAP-05).
        let high_4k60 = Video {
            width: 3840,
            height: 2160,
            fps: 60,
            ..video.clone()
        };
        assert_eq!(high_4k60.target_kbps(), 79_626);
        let high_1080p120 = Video {
            fps: 120,
            ..video.clone()
        };
        assert_eq!(high_1080p120.target_kbps(), 39_813);
        let high_1080p240 = Video {
            fps: 240,
            ..video.clone()
        };
        assert_eq!(high_1080p240.target_kbps(), 79_626);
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
        assert!(matches!(
            parse("[audio]\nsystem_volume = -0.1"),
            Err(ConfigError::InvalidVolume {
                field: "audio.system_volume",
                ..
            })
        ));
        assert!(matches!(
            parse("[audio]\nmicrophone_volume = 2.5"),
            Err(ConfigError::InvalidVolume {
                field: "audio.microphone_volume",
                ..
            })
        ));
        assert!(matches!(
            parse("[games.profiles.\"CS2\"]\naudio_microphone_volume = 3.0"),
            Err(ConfigError::InvalidVolume {
                field: "games.profiles.audio_microphone_volume",
                ..
            })
        ));
        let vol_cfg = parse(
            "[audio]\nsystem_volume = 0.8\nmicrophone_volume = 1.25\n\
             [games.profiles.\"CS2\"]\naudio_system_volume = 0.6\naudio_microphone_volume = 1.5",
        )
        .unwrap();
        assert_eq!(vol_cfg.audio.system_volume, 0.8);
        assert_eq!(vol_cfg.audio.microphone_volume, 1.25);
        let cs2 = vol_cfg.for_game("CS2", "cs2.exe");
        assert_eq!(cs2.audio.system_volume, 0.6);
        assert_eq!(cs2.audio.microphone_volume, 1.5);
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

    #[test]
    fn parses_and_validates_external_storage() {
        let toml = r#"
[storage.sync]
pause_while_gaming = true
max_concurrent_uploads = 2
bandwidth_limit_kbps = 25000

[[storage.backends]]
id = "r2-main"
name = "Cloudflare R2"
type = "s3"
endpoint = "https://acc.r2.cloudflarestorage.com"
region = "auto"
bucket = "clips"
public_url = "https://clips.example.com"

[[storage.backends]]
id = "gdrive-me"
name = "Google Drive"
type = "gdrive"
encrypt = true

[[storage.rules]]
name = "Favorites to R2"
when = { favorite = true, tags = ["ace"] }
upload_to = ["r2-main"]
"#;
        let cfg = parse(toml).unwrap();
        assert_eq!(cfg.storage.sync.max_concurrent_uploads.get(), 2);
        assert_eq!(
            cfg.storage.sync.bandwidth_limit_kbps.map(|v| v.get()),
            Some(25_000)
        );
        assert_eq!(cfg.storage.backends.len(), 2);
        assert_eq!(cfg.storage.backends[0].root, "Spool");
        assert!(!cfg.storage.backends[0].encrypt);
        assert!(cfg.storage.backends[1].encrypt);
        assert_eq!(cfg.storage.rules.len(), 1);

        let dup = r#"
[[storage.backends]]
id = "r2"
name = "A"
type = "gdrive"

[[storage.backends]]
id = "r2"
name = "B"
type = "dropbox"
"#;
        assert!(matches!(
            parse(dup),
            Err(ConfigError::DuplicateStorageBackend { id, .. }) if id == "r2"
        ));

        let unknown = r#"
[[storage.rules]]
name = "Bad"
upload_to = ["missing"]
"#;
        assert!(matches!(
            parse(unknown),
            Err(ConfigError::UnknownStorageBackend { backend, .. }) if backend == "missing"
        ));

        let invalid_id = r#"
[[storage.backends]]
id = "bad id!"
name = "Bad"
type = "gdrive"
"#;
        assert!(matches!(
            parse(invalid_id),
            Err(ConfigError::InvalidStorageBackend { .. })
        ));
    }

    #[test]
    fn parses_and_validates_discord_rich_presence() {
        let cfg = parse(
            "[discord]\n\
             rich_presence = true\n\
             show_game = false\n\
             show_clip_count = true\n\
             application_id = \"123456789012345678\"",
        )
        .unwrap();
        assert!(cfg.discord.rich_presence);
        assert!(!cfg.discord.show_game);
        assert!(cfg.discord.show_clip_count);
        assert_eq!(
            cfg.discord.application_id.as_deref(),
            Some("123456789012345678")
        );

        assert!(matches!(
            parse("[discord]\napplication_id = \"not-a-snowflake\""),
            Err(ConfigError::InvalidDiscordApplicationId { .. })
        ));
        assert!(matches!(
            parse("[discord]\napplication_id = \"\""),
            Err(ConfigError::InvalidDiscordApplicationId { .. })
        ));
    }

    #[test]
    fn parses_and_validates_gamepad_hotkeys() {
        let cfg = parse(
            "[hotkeys]\n\
             gamepad_save_clip = \"LB+RB+Back\"\n\
             gamepad_screenshot = \"LB+RB+Y\"\n\
             gamepad_record = \"LS+RS\"\n\
             gamepad_mic_mute = \"LB+DPadDown\"\n\
             gamepad_mark = \"LB+DPadUp\"",
        )
        .unwrap();
        assert_eq!(cfg.hotkeys.gamepad_save_clip, "LB+RB+Back");
        assert_eq!(cfg.hotkeys.gamepad_screenshot, "LB+RB+Y");
        assert_eq!(cfg.hotkeys.gamepad_record, "LS+RS");
        assert_eq!(cfg.hotkeys.gamepad_mic_mute, "LB+DPadDown");
        assert_eq!(cfg.hotkeys.gamepad_mark, "LB+DPadUp");

        assert!(matches!(
            parse("[hotkeys]\ngamepad_save_clip = \"LB+Bogus\""),
            Err(ConfigError::InvalidGamepadHotkey {
                field: "hotkeys.gamepad_save_clip",
                ..
            })
        ));
        assert!(matches!(
            parse("[hotkeys]\ngamepad_mark = \"LB+L1\""),
            Err(ConfigError::InvalidGamepadHotkey {
                field: "hotkeys.gamepad_mark",
                ..
            })
        ));
    }

    #[test]
    fn parses_and_validates_per_app_and_voice_audio() {
        let cfg = parse(
            "[audio]\n\
             system_mode = \"exclude_app\"\n\
             exclude_app = \"Discord.exe\"\n\
             voice_app = \"Discord.exe\"\n\
             voice_volume = 1.25",
        )
        .unwrap();
        assert_eq!(cfg.audio.system_mode, SystemAudioMode::ExcludeApp);
        assert_eq!(cfg.audio.exclude_app.as_deref(), Some("Discord.exe"));
        assert_eq!(cfg.audio.voice_app.as_deref(), Some("Discord.exe"));
        assert!((cfg.audio.voice_volume - 1.25).abs() < 1e-6);

        let game_only = parse("[audio]\nsystem_mode = \"game_only\"").unwrap();
        assert_eq!(game_only.audio.system_mode, SystemAudioMode::GameOnly);

        assert!(matches!(
            parse("[audio]\nvoice_volume = 2.5"),
            Err(ConfigError::InvalidVolume {
                field: "audio.voice_volume",
                ..
            })
        ));
    }

    #[test]
    fn video_codec_defaults_overrides_and_scales_preset_bitrates() {
        let base = Config::default();
        assert_eq!(base.video.codec, VideoCodec::H264);
        let h264_kbps = base.video.target_kbps();

        let hevc = parse("[video]\ncodec = \"hevc\"").unwrap();
        assert_eq!(hevc.video.codec, VideoCodec::Hevc);
        assert!(hevc.video.target_kbps().abs_diff(h264_kbps * 75 / 100) <= 1);

        let av1 = parse("[video]\ncodec = \"av1\"").unwrap();
        assert_eq!(av1.video.codec, VideoCodec::Av1);
        assert!(av1.video.target_kbps().abs_diff(h264_kbps * 65 / 100) <= 1);

        // Custom bitrate is never scaled down by codec.
        let custom =
            parse("[video]\ncodec = \"av1\"\nquality = \"custom\"\nbitrate_kbps = 15000").unwrap();
        assert_eq!(custom.video.target_kbps(), 15_000);

        // Per-game profile can override codec (GAME-03, ENC-06, ENC-07).
        let with_profile = parse(
            "[games.profiles.\"Valorant\"]\n\
             codec = \"hevc\"\n\
             hdr = true",
        )
        .unwrap();
        let effective = with_profile.for_game("Valorant", "VALORANT.exe");
        assert_eq!(effective.video.codec, VideoCodec::Hevc);
        assert!(effective.video.hdr);

        // Global HDR flag defaults to false and parses when set (CAP-06).
        assert!(!base.video.hdr);
        let hdr = parse("[video]\nhdr = true").unwrap();
        assert!(hdr.video.hdr);
    }

    #[test]
    fn disk_buffer_mode_allows_long_durations_and_validates_limits() {
        let base = Config::default();
        assert_eq!(base.buffer.mode, BufferMode::Ram);
        // 3600 s is rejected in RAM mode (> 600 s).
        assert!(matches!(
            parse("[buffer]\nlength_secs = 3600"),
            Err(ConfigError::BufferLength {
                value: 3600,
                max: 600,
                ..
            })
        ));
        // Accepted up to 7200 s (2 h) in Disk mode (BUF-06).
        let disk = parse(
            "[buffer]\nmode = \"disk\"\nlength_secs = 7200\nmax_disk_mb = 8192\nsegment_secs = 30",
        )
        .unwrap();
        assert_eq!(disk.buffer.mode, BufferMode::Disk);
        assert_eq!(disk.buffer.length_secs, 7200);
        assert_eq!(disk.buffer.max_disk_mb, 8192);
        // Rejected above 7200 s even in Disk mode.
        assert!(matches!(
            parse("[buffer]\nmode = \"disk\"\nlength_secs = 7201"),
            Err(ConfigError::BufferLength {
                value: 7201,
                max: 7200,
                ..
            })
        ));
        assert!(matches!(
            parse("[buffer]\nsegment_secs = 2"),
            Err(ConfigError::BufferSegmentSecs { value: 2, .. })
        ));
        assert!(matches!(
            parse("[buffer]\nmax_disk_mb = 64"),
            Err(ConfigError::BufferMaxDiskMb { value: 64, .. })
        ));
        // Per-game profile can opt into disk mode with a 1-hour buffer.
        let profile = parse(
            "[games.profiles.\"Elden Ring\"]\n\
             buffer_mode = \"disk\"\n\
             buffer_length_secs = 3600",
        )
        .unwrap();
        let eff = profile.for_game("Elden Ring", "eldenring.exe");
        assert_eq!(eff.buffer.mode, BufferMode::Disk);
        assert_eq!(eff.buffer.length_secs, 3600);
    }

    #[test]
    fn compression_defaults_and_bitrate_scaling() {
        let base = Config::default();
        assert!(!base.compression.enabled);
        assert_eq!(base.compression.codec, CompressionCodec::Hevc);
        assert_eq!(base.compression.quality, CompressionQuality::Medium);
        assert_eq!(base.compression.after_hours, 24);
        assert!(base.compression.pause_while_gaming);
        assert!(!base.compression.skip_favorites);

        let custom = parse(
            "[compression]\n\
             enabled = true\n\
             codec = \"av1\"\n\
             quality = \"high\"\n\
             after_hours = 0\n\
             pause_while_gaming = false\n\
             skip_favorites = true",
        )
        .unwrap();
        assert!(custom.compression.enabled);
        assert_eq!(custom.compression.codec, CompressionCodec::Av1);
        assert_eq!(custom.compression.quality, CompressionQuality::High);
        assert_eq!(custom.compression.after_hours, 0);
        assert!(!custom.compression.pause_while_gaming);
        assert!(custom.compression.skip_favorites);

        // 1080p60 medium: HEVC is 75% of H.264 (~9.3 Mb/s), AV1 is 65% (~8.1 Mb/s).
        let hevc = CompressionQuality::Medium.target_kbps(1920, 1080, 60, CompressionCodec::Hevc);
        let av1 = CompressionQuality::Medium.target_kbps(1920, 1080, 60, CompressionCodec::Av1);
        assert!(av1 < hevc && hevc < 12_500 && av1 > 7_000, "{av1} {hevc}");
    }
}
