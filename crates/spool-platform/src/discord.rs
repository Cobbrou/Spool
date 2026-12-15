//! Discord Rich Presence (SHR-08): opt-in status published exclusively over
//! the local Discord client IPC (`\\.\pipe\discord-ipc-{0..9}` on Windows,
//! `$XDG_RUNTIME_DIR/discord-ipc-{0..9}` on Unix). No account link and no
//! network calls from Spool.

use std::io::{self, Read, Write};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::{Value, json};
use spool_core::config::Discord;
use thiserror::Error;
use tracing::{debug, info, warn};

/// Environment variable providing a fallback Discord Application ID.
pub const APP_ID_ENV: &str = "SPOOL_DISCORD_APP_ID";

/// How long to wait before trying to reconnect when Discord is not running.
const RECONNECT_EVERY: Duration = Duration::from_secs(15);

/// Maximum IPC frame payload size we accept from Discord (1 MiB).
const MAX_FRAME_LEN: usize = 1024 * 1024;

/// Discord's maximum byte length for `details` and `state` strings.
const MAX_TEXT_BYTES: usize = 128;

/// Capture/buffer mode reported in Discord Rich Presence.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CaptureMode {
    /// Pipeline is idle (for example `buffer.only_while_gaming` with no game running).
    #[default]
    Idle,
    /// Replay buffer is active.
    Buffering,
    /// Manual recording is in progress.
    Recording,
}

/// Snapshot of Spool's state reflected in Discord Rich Presence.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PresenceState {
    /// Display name of the currently detected game, if any.
    pub game: Option<String>,
    /// Current capture mode.
    pub mode: CaptureMode,
    /// Replay buffer length in seconds.
    pub buffer_secs: u32,
    /// Number of clips saved during this daemon session.
    pub clips_saved: u32,
}

/// Runtime settings for the Discord Rich Presence worker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresenceConfig {
    pub enabled: bool,
    pub show_game: bool,
    pub show_clip_count: bool,
    pub application_id: Option<String>,
}

impl PresenceConfig {
    pub fn from_config(config: &Discord) -> Self {
        Self {
            enabled: config.rich_presence,
            show_game: config.show_game,
            show_clip_count: config.show_clip_count,
            application_id: config.application_id.clone(),
        }
    }
}

/// Background Discord Rich Presence worker. Dropping it clears the Discord
/// activity and closes the local IPC connection.
pub struct DiscordPresence {
    tx: Sender<Command>,
    worker: Option<JoinHandle<()>>,
}

enum Command {
    Configure(PresenceConfig),
    Update(PresenceState),
    Shutdown,
}

impl DiscordPresence {
    /// Starts the background `discord-rpc` thread. When `config.enabled` is
    /// `false`, the thread sleeps without touching any IPC pipe until enabled.
    pub fn start(config: PresenceConfig) -> Self {
        let (tx, rx) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("discord-rpc".into())
            .spawn(move || run_worker(config, &rx))
            .inspect_err(|e| warn!("cannot start Discord Rich Presence thread: {e}"))
            .ok();
        Self { tx, worker }
    }

    /// Applies updated Discord settings live (for example after `ReloadConfig`).
    pub fn configure(&self, config: PresenceConfig) {
        let _ = self.tx.send(Command::Configure(config));
    }

    /// Publishes a new presence state (coalesced asynchronously on the worker thread).
    pub fn update(&self, state: PresenceState) {
        let _ = self.tx.send(Command::Update(state));
    }
}

impl Drop for DiscordPresence {
    fn drop(&mut self) {
        let _ = self.tx.send(Command::Shutdown);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Resolves the Discord Application ID from (1) explicit config override,
/// (2) runtime `SPOOL_DISCORD_APP_ID`, or (3) compile-time `SPOOL_DISCORD_APP_ID`.
pub fn resolve_application_id(override_id: Option<&str>) -> Option<String> {
    if let Some(id) = override_id.and_then(valid_snowflake) {
        return Some(id.to_owned());
    }
    if let Ok(env_id) = std::env::var(APP_ID_ENV)
        && let Some(id) = valid_snowflake(&env_id)
    {
        return Some(id.to_owned());
    }
    option_env!("SPOOL_DISCORD_APP_ID")
        .and_then(valid_snowflake)
        .map(str::to_owned)
}

fn valid_snowflake(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    (!trimmed.is_empty() && trimmed.bytes().all(|b| b.is_ascii_digit())).then_some(trimmed)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Activity {
    pub details: String,
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timestamps: Option<Timestamps>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assets: Option<Assets>,
    /// Shown to the other users who look at the profile, not to its owner.
    pub buttons: Vec<Button>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Button {
    pub label: String,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Timestamps {
    pub start: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Assets {
    pub large_image: String,
    pub large_text: String,
}

/// Formats a [`PresenceState`] into a Discord [`Activity`] payload.
pub(crate) fn build_activity(
    state: &PresenceState,
    config: &PresenceConfig,
    started_at: u64,
) -> Activity {
    let game = config
        .show_game
        .then_some(state.game.as_deref())
        .flatten()
        .map(str::trim)
        .filter(|name| !name.is_empty());

    let clips_suffix = if config.show_clip_count && state.clips_saved > 0 {
        Some(format_clip_count(state.clips_saved))
    } else {
        None
    };

    let (details, status) = match state.mode {
        CaptureMode::Recording => {
            let details = match game {
                Some(name) => format!("Recording {name}"),
                None => "Recording".into(),
            };
            let status = match clips_suffix {
                Some(clips) => format!("Manual recording · {clips}"),
                None => "Manual recording".into(),
            };
            (details, status)
        }
        CaptureMode::Buffering => {
            let details = match game {
                Some(name) => format!("Playing {name}"),
                None => "Ready to clip".into(),
            };
            let base = if state.buffer_secs > 0 {
                format!("Clipping the last {} s", state.buffer_secs)
            } else {
                "Ready to clip".into()
            };
            let status = match clips_suffix {
                Some(clips) => format!("{base} · {clips}"),
                None => base,
            };
            (details, status)
        }
        CaptureMode::Idle => {
            let details = "Waiting for a game".into();
            let status = match clips_suffix {
                Some(clips) => format!("Standby · {clips}"),
                None => "Standby".into(),
            };
            (details, status)
        }
    };

    Activity {
        details: truncate_utf8(&details, MAX_TEXT_BYTES),
        state: truncate_utf8(&status, MAX_TEXT_BYTES),
        timestamps: Some(Timestamps { start: started_at }),
        assets: Some(Assets {
            large_image: "spool".into(),
            large_text: "Spool".into(),
        }),
        buttons: vec![Button {
            label: "Spool on GitHub".into(),
            url: env!("CARGO_PKG_REPOSITORY").into(),
        }],
    }
}

fn format_clip_count(count: u32) -> String {
    if count == 1 {
        "1 clip saved".into()
    } else {
        format!("{count} clips saved")
    }
}

fn truncate_utf8(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    const ELLIPSIS: &str = "…";
    let limit = max_bytes.saturating_sub(ELLIPSIS.len());
    let mut end = 0;
    for (idx, ch) in text.char_indices() {
        let next = idx + ch.len_utf8();
        if next > limit {
            break;
        }
        end = next;
    }
    let mut out = String::with_capacity(end + ELLIPSIS.len());
    out.push_str(&text[..end]);
    out.push_str(ELLIPSIS);
    out
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn run_worker(mut config: PresenceConfig, rx: &Receiver<Command>) {
    let pid = std::process::id();
    let mut state = PresenceState::default();
    let mut has_state = false;
    let mut started_at = unix_now();
    let mut client: Option<DiscordIpc<LocalPipe>> = None;
    let mut active_app_id: Option<String> = None;
    let mut next_connect = Instant::now();
    let mut dirty = false;
    let mut warned_missing_id = false;

    loop {
        if !config.enabled {
            disconnect(&mut client, pid);
            active_app_id = None;
            dirty = false;
            warned_missing_id = false;
        } else {
            let resolved_id = resolve_application_id(config.application_id.as_deref());
            match resolved_id {
                None => {
                    disconnect(&mut client, pid);
                    active_app_id = None;
                    if !warned_missing_id {
                        warn!(
                            "Discord Rich Presence is enabled but no application ID is set; \
                             set [discord] application_id in config.toml or {APP_ID_ENV}"
                        );
                        warned_missing_id = true;
                    }
                }
                Some(app_id) => {
                    warned_missing_id = false;
                    if active_app_id.as_deref() != Some(app_id.as_str()) {
                        disconnect(&mut client, pid);
                        active_app_id = Some(app_id.clone());
                        next_connect = Instant::now();
                        dirty = has_state;
                    }
                    if client.is_none() && Instant::now() >= next_connect {
                        match connect_and_handshake(&app_id) {
                            Ok(ipc) => {
                                info!("connected to local Discord client for Rich Presence");
                                client = Some(ipc);
                                dirty = has_state;
                            }
                            Err(e) => {
                                debug!("Discord Rich Presence IPC unavailable: {e}");
                                next_connect = Instant::now() + RECONNECT_EVERY;
                            }
                        }
                    }
                    if dirty
                        && has_state
                        && let Some(ipc) = &mut client
                    {
                        let activity = build_activity(&state, &config, started_at);
                        match ipc.set_activity(pid, Some(&activity)) {
                            Ok(()) => dirty = false,
                            Err(e) => {
                                debug!("Discord Rich Presence update failed: {e}");
                                client = None;
                                next_connect = Instant::now() + RECONNECT_EVERY;
                            }
                        }
                    }
                }
            }
        }

        let wait = if config.enabled && client.is_none() && active_app_id.is_some() {
            Some(next_connect.saturating_duration_since(Instant::now()))
        } else {
            None
        };

        let first = match wait {
            Some(timeout) => match rx.recv_timeout(timeout) {
                Ok(cmd) => Some(cmd),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            },
            None => match rx.recv() {
                Ok(cmd) => Some(cmd),
                Err(_) => break,
            },
        };

        let mut shutdown = false;
        let mut apply = |cmd: Command| match cmd {
            Command::Configure(new_config) => {
                if new_config != config {
                    config = new_config;
                    dirty = true;
                    next_connect = Instant::now();
                }
            }
            Command::Update(new_state) => {
                if !has_state || new_state != state {
                    let reset_timer =
                        !has_state || new_state.game != state.game || new_state.mode != state.mode;
                    if reset_timer {
                        started_at = unix_now();
                    }
                    state = new_state;
                    has_state = true;
                    dirty = true;
                }
            }
            Command::Shutdown => {
                shutdown = true;
            }
        };

        if let Some(cmd) = first {
            apply(cmd);
        }
        while let Ok(cmd) = rx.try_recv() {
            apply(cmd);
        }
        if shutdown {
            break;
        }
    }

    disconnect(&mut client, pid);
}

fn disconnect(client: &mut Option<DiscordIpc<LocalPipe>>, pid: u32) {
    if let Some(ipc) = client.take() {
        ipc.close(pid);
    }
}

fn connect_and_handshake(client_id: &str) -> Result<DiscordIpc<LocalPipe>, IpcError> {
    let pipe = connect_local_pipe()?;
    let mut ipc = DiscordIpc::new(pipe);
    ipc.handshake(client_id)?;
    Ok(ipc)
}

#[derive(Debug, Error)]
pub(crate) enum IpcError {
    #[error("no local Discord IPC socket found")]
    NotFound,
    #[error("IPC I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("invalid JSON payload: {0}")]
    Json(#[from] serde_json::Error),
    #[error("unexpected Discord IPC opcode {0}")]
    InvalidOpcode(u32),
    #[error("Discord IPC frame too large ({0} bytes)")]
    FrameTooLarge(usize),
    #[error("Discord IPC closed the connection: {0}")]
    Closed(String),
    #[error("Discord IPC rejected the request: {0}")]
    Rejected(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(crate) enum Opcode {
    Handshake = 0,
    Frame = 1,
    Close = 2,
    Ping = 3,
    Pong = 4,
}

impl TryFrom<u32> for Opcode {
    type Error = IpcError;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::Handshake),
            1 => Ok(Self::Frame),
            2 => Ok(Self::Close),
            3 => Ok(Self::Ping),
            4 => Ok(Self::Pong),
            other => Err(IpcError::InvalidOpcode(other)),
        }
    }
}

pub(crate) fn write_frame<W: Write>(
    writer: &mut W,
    opcode: Opcode,
    payload: &[u8],
) -> Result<(), IpcError> {
    let len = u32::try_from(payload.len()).map_err(|_| IpcError::FrameTooLarge(payload.len()))?;
    let mut header = [0u8; 8];
    header[0..4].copy_from_slice(&(opcode as u32).to_le_bytes());
    header[4..8].copy_from_slice(&len.to_le_bytes());
    writer.write_all(&header)?;
    writer.write_all(payload)?;
    writer.flush()?;
    Ok(())
}

pub(crate) fn read_frame<R: Read>(reader: &mut R) -> Result<(Opcode, Vec<u8>), IpcError> {
    let mut header = [0u8; 8];
    reader.read_exact(&mut header)?;
    let raw_op = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
    let len = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
    if len > MAX_FRAME_LEN {
        return Err(IpcError::FrameTooLarge(len));
    }
    let opcode = Opcode::try_from(raw_op)?;
    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload)?;
    Ok((opcode, payload))
}

pub(crate) struct DiscordIpc<S> {
    stream: S,
    nonce: u64,
}

impl<S: Read + Write> DiscordIpc<S> {
    pub(crate) fn new(stream: S) -> Self {
        Self { stream, nonce: 0 }
    }

    pub(crate) fn handshake(&mut self, client_id: &str) -> Result<(), IpcError> {
        let payload = serde_json::to_vec(&json!({
            "v": 1,
            "client_id": client_id,
        }))?;
        write_frame(&mut self.stream, Opcode::Handshake, &payload)?;
        let reply = self.read_reply()?;
        let evt = reply.get("evt").and_then(Value::as_str);
        if evt == Some("ERROR") {
            return Err(IpcError::Rejected(error_message(&reply)));
        }
        Ok(())
    }

    pub(crate) fn set_activity(
        &mut self,
        pid: u32,
        activity: Option<&Activity>,
    ) -> Result<(), IpcError> {
        self.nonce = self.nonce.wrapping_add(1);
        let nonce = format!("spool-{}", self.nonce);
        let payload = serde_json::to_vec(&json!({
            "cmd": "SET_ACTIVITY",
            "args": {
                "pid": pid,
                "activity": activity,
            },
            "nonce": nonce,
        }))?;
        write_frame(&mut self.stream, Opcode::Frame, &payload)?;
        let reply = self.read_reply()?;
        if reply.get("evt").and_then(Value::as_str) == Some("ERROR") {
            return Err(IpcError::Rejected(error_message(&reply)));
        }
        Ok(())
    }

    pub(crate) fn close(mut self, pid: u32) {
        let _ = self.set_activity(pid, None);
        let _ = write_frame(&mut self.stream, Opcode::Close, b"{}");
    }

    fn read_reply(&mut self) -> Result<Value, IpcError> {
        loop {
            let (opcode, payload) = read_frame(&mut self.stream)?;
            match opcode {
                Opcode::Frame => return Ok(serde_json::from_slice(&payload)?),
                Opcode::Ping => {
                    write_frame(&mut self.stream, Opcode::Pong, &payload)?;
                }
                Opcode::Pong => {}
                Opcode::Close => {
                    let msg = String::from_utf8_lossy(&payload).into_owned();
                    return Err(IpcError::Closed(msg));
                }
                Opcode::Handshake => return Err(IpcError::InvalidOpcode(Opcode::Handshake as u32)),
            }
        }
    }
}

fn error_message(reply: &Value) -> String {
    reply
        .get("data")
        .and_then(|d| d.get("message"))
        .and_then(Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| reply.to_string())
}

const PIPE_IO_TIMEOUT: Duration = Duration::from_secs(3);

#[cfg(target_os = "windows")]
struct LocalPipe(std::fs::File);

#[cfg(target_os = "windows")]
impl Read for LocalPipe {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        use std::os::windows::io::AsRawHandle;

        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::System::Pipes::PeekNamedPipe;

        let handle = HANDLE(self.0.as_raw_handle());
        let deadline = Instant::now() + PIPE_IO_TIMEOUT;
        loop {
            let mut avail = 0u32;
            // SAFETY: `handle` is an open named-pipe file handle owned by `self.0`.
            let ok = unsafe { PeekNamedPipe(handle, None, 0, None, Some(&mut avail), None) };
            match ok {
                Ok(()) if avail > 0 => return self.0.read(buf),
                Ok(()) => {
                    if Instant::now() >= deadline {
                        return Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            "Discord IPC read timed out",
                        ));
                    }
                    thread::sleep(Duration::from_millis(25));
                }
                Err(e) => {
                    return Err(io::Error::from_raw_os_error(e.code().0));
                }
            }
        }
    }
}

#[cfg(target_os = "windows")]
impl Write for LocalPipe {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

#[cfg(target_os = "windows")]
fn connect_local_pipe() -> Result<LocalPipe, IpcError> {
    use std::fs::OpenOptions;

    for idx in 0..10 {
        let path = format!(r"\\.\pipe\discord-ipc-{idx}");
        if let Ok(pipe) = OpenOptions::new().read(true).write(true).open(&path) {
            return Ok(LocalPipe(pipe));
        }
    }
    Err(IpcError::NotFound)
}

#[cfg(unix)]
type LocalPipe = std::os::unix::net::UnixStream;

#[cfg(unix)]
fn connect_local_pipe() -> Result<LocalPipe, IpcError> {
    use std::os::unix::net::UnixStream;
    use std::path::PathBuf;

    let mut dirs = Vec::new();
    for var in ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"] {
        if let Ok(val) = std::env::var(var)
            && !val.is_empty()
        {
            dirs.push(PathBuf::from(val));
        }
    }
    dirs.push(PathBuf::from("/tmp"));

    for dir in dirs {
        for idx in 0..10 {
            let path = dir.join(format!("discord-ipc-{idx}"));
            if let Ok(stream) = UnixStream::connect(&path) {
                let _ = stream.set_read_timeout(Some(PIPE_IO_TIMEOUT));
                let _ = stream.set_write_timeout(Some(PIPE_IO_TIMEOUT));
                return Ok(stream);
            }
        }
    }
    Err(IpcError::NotFound)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    struct MockStream {
        read: Cursor<Vec<u8>>,
        written: Vec<u8>,
    }

    impl MockStream {
        fn with_responses(frames: &[(Opcode, Value)]) -> Self {
            let mut buf = Vec::new();
            for (op, value) in frames {
                let bytes = serde_json::to_vec(value).unwrap();
                write_frame(&mut buf, *op, &bytes).unwrap();
            }
            Self {
                read: Cursor::new(buf),
                written: Vec::new(),
            }
        }

        fn sent_frames(&self) -> Vec<(Opcode, Value)> {
            let mut cursor = Cursor::new(&self.written);
            let mut frames = Vec::new();
            while (cursor.position() as usize) < self.written.len() {
                let (op, payload) = read_frame(&mut cursor).unwrap();
                let value: Value = serde_json::from_slice(&payload).unwrap();
                frames.push((op, value));
            }
            frames
        }
    }

    impl Read for MockStream {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.read.read(buf)
        }
    }

    impl Write for MockStream {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.written.extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn handshake_and_set_activity_round_trip() {
        let mock = MockStream::with_responses(&[
            (Opcode::Frame, json!({ "cmd": "DISPATCH", "evt": "READY" })),
            (Opcode::Ping, json!({ "ping": 1 })),
            (Opcode::Frame, json!({ "cmd": "SET_ACTIVITY", "evt": null })),
            (Opcode::Frame, json!({ "cmd": "SET_ACTIVITY", "evt": null })),
        ]);
        let mut ipc = DiscordIpc::new(mock);
        ipc.handshake("123456789012345678").unwrap();

        let cfg = PresenceConfig {
            enabled: true,
            show_game: true,
            show_clip_count: true,
            application_id: Some("123456789012345678".into()),
        };
        let state = PresenceState {
            game: Some("Elden Ring".into()),
            mode: CaptureMode::Buffering,
            buffer_secs: 30,
            clips_saved: 2,
        };
        let activity = build_activity(&state, &cfg, 1_700_000_000);
        ipc.set_activity(4242, Some(&activity)).unwrap();
        ipc.set_activity(4242, None).unwrap();

        let sent = ipc.stream.sent_frames();
        assert_eq!(sent.len(), 4);
        assert_eq!(sent[0].0, Opcode::Handshake);
        assert_eq!(sent[0].1["v"], 1);
        assert_eq!(sent[0].1["client_id"], "123456789012345678");

        assert_eq!(sent[1].0, Opcode::Frame);
        assert_eq!(sent[1].1["cmd"], "SET_ACTIVITY");
        assert_eq!(sent[1].1["args"]["pid"], 4242);
        assert_eq!(
            sent[1].1["args"]["activity"]["details"],
            "Playing Elden Ring"
        );
        assert_eq!(
            sent[1].1["args"]["activity"]["state"],
            "Clipping the last 30 s · 2 clips saved"
        );
        assert_eq!(
            sent[1].1["args"]["activity"]["buttons"][0]["url"],
            "https://github.com/Cobbrou/Spool"
        );
        assert_eq!(
            sent[1].1["args"]["activity"]["timestamps"]["start"],
            1_700_000_000
        );

        // Interleaved Ping was answered with Pong.
        assert_eq!(sent[2].0, Opcode::Pong);
        assert_eq!(sent[2].1["ping"], 1);

        // Clear activity sent `activity: null`.
        assert_eq!(sent[3].0, Opcode::Frame);
        assert!(sent[3].1["args"]["activity"].is_null());
    }

    #[test]
    fn handshake_error_is_reported() {
        let mock = MockStream::with_responses(&[(
            Opcode::Frame,
            json!({ "evt": "ERROR", "data": { "message": "Invalid Client ID" } }),
        )]);
        let mut ipc = DiscordIpc::new(mock);
        let err = ipc.handshake("000").unwrap_err();
        assert!(matches!(err, IpcError::Rejected(msg) if msg.contains("Invalid Client ID")));
    }

    #[test]
    fn build_activity_respects_privacy_toggles_and_modes() {
        let base_cfg = PresenceConfig {
            enabled: true,
            show_game: true,
            show_clip_count: true,
            application_id: None,
        };

        let recording = build_activity(
            &PresenceState {
                game: Some("Valorant".into()),
                mode: CaptureMode::Recording,
                buffer_secs: 60,
                clips_saved: 1,
            },
            &base_cfg,
            100,
        );
        assert_eq!(recording.details, "Recording Valorant");
        assert_eq!(recording.state, "Manual recording · 1 clip saved");

        let private_cfg = PresenceConfig {
            show_game: false,
            show_clip_count: false,
            ..base_cfg.clone()
        };
        let hidden = build_activity(
            &PresenceState {
                game: Some("Valorant".into()),
                mode: CaptureMode::Buffering,
                buffer_secs: 30,
                clips_saved: 5,
            },
            &private_cfg,
            100,
        );
        assert_eq!(hidden.details, "Ready to clip");
        assert_eq!(hidden.state, "Clipping the last 30 s");

        let idle = build_activity(
            &PresenceState {
                game: None,
                mode: CaptureMode::Idle,
                buffer_secs: 30,
                clips_saved: 0,
            },
            &base_cfg,
            100,
        );
        assert_eq!(idle.details, "Waiting for a game");
        assert_eq!(idle.state, "Standby");
    }

    #[test]
    fn truncates_long_utf8_names_safely() {
        let long_game = "é".repeat(100);
        let cfg = PresenceConfig {
            enabled: true,
            show_game: true,
            show_clip_count: false,
            application_id: None,
        };
        let activity = build_activity(
            &PresenceState {
                game: Some(long_game),
                mode: CaptureMode::Buffering,
                buffer_secs: 30,
                clips_saved: 0,
            },
            &cfg,
            1,
        );
        assert!(activity.details.len() <= MAX_TEXT_BYTES);
        assert!(activity.details.ends_with('…'));
    }

    #[test]
    fn disabled_worker_starts_and_drops_cleanly() {
        let presence = DiscordPresence::start(PresenceConfig {
            enabled: false,
            show_game: true,
            show_clip_count: true,
            application_id: None,
        });
        presence.update(PresenceState {
            game: Some("Test".into()),
            mode: CaptureMode::Buffering,
            buffer_secs: 30,
            clips_saved: 1,
        });
        drop(presence);
    }
}
