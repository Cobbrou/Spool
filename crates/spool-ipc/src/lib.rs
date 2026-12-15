//! The daemon ↔ CLI/UI protocol (`docs/architecture.md` §6): JSON messages,
//! each prefixed with its length (`u32`, little-endian), over a local socket
//! only the current user can open: a named pipe on Windows, a Unix socket
//! elsewhere.
//!
//! A connection starts with [`Request::Hello`]; the daemon answers with its
//! protocol version, or with an error if it does not speak the client's.
//! Then each request gets one response, in order.

use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use interprocess::local_socket::prelude::*;
use interprocess::local_socket::{ListenerOptions, Name, Stream};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tracing::warn;

pub mod http;

/// Bumped on any change an older peer cannot read.
pub const PROTOCOL: u32 = 7;

/// The largest message either side accepts.
const MAX_MESSAGE: usize = 1 << 20;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Request {
    Hello {
        protocol: u32,
    },
    /// Saves the replay buffer as a clip (BUF-02), or only its last
    /// `duration_secs` (BUF-03), optionally continuing for `after_secs`
    /// after the press (BUF-04), or rewinding `ago_secs` into the past
    /// (BUF-06).
    SaveClip {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        duration_secs: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after_secs: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ago_secs: Option<u32>,
    },
    /// Saves what the capture shows as a PNG (LIB-09).
    SaveScreenshot,
    /// Starts a manual recording into a crash-safe fragmented MP4 (BUF-05).
    StartRecording,
    /// Stops the active manual recording (BUF-05).
    StopRecording,
    /// Marks the current moment in the buffer / active recording (BUF-07).
    Mark,
    /// Toggles or sets microphone mute (AUD-05).
    ToggleMicMute {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        muted: Option<bool>,
    },
    GetStatus,
    /// Checks GitHub for a newer Spool now (UX-14).
    CheckUpdate,
    /// Reloads `config.toml` from disk, re-registering hotkeys and applying
    /// changed settings without restarting the daemon.
    ReloadConfig,
    /// Releases the global hotkeys while `paused`, so that the window can
    /// record a key combination they hold. They come back when asked, or
    /// when the connection that paused them closes.
    PauseHotkeys {
        paused: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Response {
    Hello {
        protocol: u32,
        version: String,
    },
    ClipSaved {
        path: PathBuf,
        duration_ms: u64,
    },
    ScreenshotSaved {
        path: PathBuf,
    },
    RecordingStarted {
        path: PathBuf,
    },
    RecordingStopped {
        path: PathBuf,
        duration_ms: u64,
    },
    /// Current moment was marked (BUF-07).
    Marked,
    /// Microphone mute state changed (AUD-05).
    MicMuted {
        muted: bool,
    },
    Status(Status),
    UpdateAvailable {
        version: String,
        /// The release page, with its notes.
        notes_url: String,
    },
    /// `version`, the daemon's, is the latest.
    UpToDate {
        version: String,
    },
    /// `config.toml` was reloaded and applied.
    ConfigReloaded,
    HotkeysPaused {
        paused: bool,
    },
    /// The request failed; `message` is meant for the user.
    Error {
        message: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub uptime_secs: u64,
    /// Length of the replay buffer, as configured.
    pub buffer_secs: u32,
    /// Video frames dropped because the encoder fell behind.
    pub skipped_frames: u64,
    pub clips_folder: PathBuf,
    /// The game being played (GAME-01).
    #[serde(default)]
    pub game: Option<String>,
    /// Whether a manual recording is active (BUF-05).
    #[serde(default)]
    pub recording: bool,
    /// Video frames encoded again because no new frame was captured in time.
    #[serde(default)]
    pub duplicated_frames: u64,
    /// Packets the current or last manual recording dropped (BUF-11).
    #[serde(default)]
    pub recording_dropped_packets: u64,
    /// Gaps in the captured audio (BUF-11).
    #[serde(default)]
    pub audio_discontinuities: u64,
    /// Pipeline threads that stopped while capture runs (BUF-11).
    #[serde(default)]
    pub stopped_threads: Vec<String>,
}

#[derive(Debug, Error)]
pub enum IpcError {
    #[error("spoold is not running: start Spool first")]
    NotRunning,
    #[error("spoold is already running")]
    AlreadyRunning,
    #[error(
        "spoold speaks protocol {daemon}, this program protocol {PROTOCOL}: restart Spool \
         after an update"
    )]
    Protocol { daemon: u32 },
    #[error("spoold refused the connection: {0}")]
    Refused(String),
    #[error("spoold closed the connection")]
    Closed,
    #[error("a message of {0} bytes is over the {MAX_MESSAGE} bytes limit")]
    TooLarge(usize),
    #[error("malformed message: {0}")]
    Json(#[from] serde_json::Error),
    #[error("connection to spoold: {0}")]
    Io(#[from] io::Error),
}

/// The socket of the current user's daemon.
fn default_id() -> String {
    let user = std::env::var(if cfg!(windows) { "USERNAME" } else { "USER" });
    format!("spool-{}", user.unwrap_or_default())
}

#[cfg(target_os = "windows")]
fn name(id: &str) -> io::Result<Name<'static>> {
    use interprocess::local_socket::GenericNamespaced;
    // Named pipes share one namespace across sessions: hence the user name.
    format!("{id}.pipe").to_ns_name::<GenericNamespaced>()
}

#[cfg(not(target_os = "windows"))]
fn name(id: &str) -> io::Result<Name<'static>> {
    use interprocess::local_socket::GenericFilePath;
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
    dir.join(format!("{id}.sock"))
        .to_fs_name::<GenericFilePath>()
}

/// Only the current user may open the socket.
#[cfg(target_os = "windows")]
fn restrict(options: ListenerOptions<'_>) -> io::Result<ListenerOptions<'_>> {
    use interprocess::os::windows::local_socket::ListenerOptionsExt;
    use interprocess::os::windows::security_descriptor::SecurityDescriptor;
    // Protected DACL, one entry: full access for the owner (who created it).
    let sddl = widestring::U16CString::from_str_truncate("D:P(A;;GA;;;OW)");
    Ok(options.security_descriptor(SecurityDescriptor::deserialize(&sddl)?))
}

#[cfg(not(target_os = "windows"))]
fn restrict(options: ListenerOptions<'_>) -> io::Result<ListenerOptions<'_>> {
    use interprocess::os::unix::local_socket::ListenerOptionsExt;
    // ponytail: a socket left by a crash reads as "already running"; handle
    // it when the daemon runs on Linux (phase 5).
    Ok(options.mode(0o600))
}

/// Maximum concurrent IPC client threads accepted by [`Server::serve`].
const MAX_CLIENTS: usize = 32;

struct ClientSlot(Arc<AtomicUsize>);

impl Drop for ClientSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// The daemon's end: owns the socket, so a second daemon cannot bind.
pub struct Server(LocalSocketListener);

impl Server {
    pub fn bind() -> Result<Self, IpcError> {
        Self::bind_as(&default_id())
    }

    fn bind_as(id: &str) -> Result<Self, IpcError> {
        let options = restrict(ListenerOptions::new().name(name(id)?))?;
        match options.create_sync() {
            Ok(listener) => Ok(Self(listener)),
            // A named pipe already created answers "access denied".
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::AddrInUse | io::ErrorKind::PermissionDenied
                ) =>
            {
                Err(IpcError::AlreadyRunning)
            }
            Err(e) => Err(e.into()),
        }
    }

    /// Answers every client with `handle`, one thread per connection (capped at
    /// [`MAX_CLIENTS`]); never returns. `handle` never sees [`Request::Hello`].
    /// `PauseHotkeys` is reference-counted across concurrent connections.
    pub fn serve(self, handle: impl Fn(Request) -> Response + Send + Sync + 'static) {
        let handle = Arc::new(handle);
        let active = Arc::new(AtomicUsize::new(0));
        let pause_count = Arc::new(AtomicUsize::new(0));
        for stream in self.0.incoming() {
            let stream = match stream {
                Ok(stream) => stream,
                Err(e) => {
                    warn!("IPC: cannot accept a connection: {e}");
                    continue;
                }
            };
            let mut acquired = false;
            let mut cur = active.load(Ordering::Acquire);
            while cur < MAX_CLIENTS {
                match active.compare_exchange_weak(
                    cur,
                    cur + 1,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                ) {
                    Ok(_) => {
                        acquired = true;
                        break;
                    }
                    Err(next) => cur = next,
                }
            }
            if !acquired {
                warn!("IPC: too many concurrent clients ({MAX_CLIENTS}), dropping connection");
                continue;
            }
            let slot = ClientSlot(Arc::clone(&active));
            let handle = Arc::clone(&handle);
            let pause_count = Arc::clone(&pause_count);
            let spawned = thread::Builder::new()
                .name("ipc-client".into())
                .spawn(move || {
                    let _slot = slot;
                    if let Err(e) = answer(stream, &*handle, &pause_count) {
                        warn!("IPC: {e}");
                    }
                });
            if let Err(e) = spawned {
                warn!("IPC: cannot start a client thread: {e}");
            }
        }
    }
}

fn answer(
    stream: Stream,
    handle: &dyn Fn(Request) -> Response,
    pause_count: &AtomicUsize,
) -> Result<(), IpcError> {
    let mut paused = false;
    let result = answer_requests(stream, handle, &mut paused, pause_count);
    // A window closed, or crashed, while it recorded a key combination.
    if paused && pause_count.fetch_sub(1, Ordering::AcqRel) == 1 {
        handle(Request::PauseHotkeys { paused: false });
    }
    result
}

/// `paused`: whether this connection holds a pause reference on hotkeys.
fn answer_requests(
    mut stream: Stream,
    handle: &dyn Fn(Request) -> Response,
    paused: &mut bool,
    pause_count: &AtomicUsize,
) -> Result<(), IpcError> {
    let mut greeted = false;
    while let Some(request) = read(&mut stream)? {
        let response = match request {
            Request::Hello { protocol } if protocol == PROTOCOL => {
                greeted = true;
                Response::Hello {
                    protocol: PROTOCOL,
                    version: env!("CARGO_PKG_VERSION").into(),
                }
            }
            Request::Hello { protocol } => {
                let message = IpcError::Protocol { daemon: PROTOCOL }.to_string();
                write(&mut stream, &Response::Error { message })?;
                return Err(IpcError::Refused(format!(
                    "a client speaks protocol {protocol}"
                )));
            }
            _ if !greeted => Response::Error {
                message: "a connection starts with hello".into(),
            },
            Request::PauseHotkeys { paused: asked } => {
                if asked && !*paused {
                    *paused = true;
                    if pause_count.fetch_add(1, Ordering::AcqRel) == 0 {
                        handle(Request::PauseHotkeys { paused: true })
                    } else {
                        Response::HotkeysPaused { paused: true }
                    }
                } else if !asked && *paused {
                    *paused = false;
                    if pause_count.fetch_sub(1, Ordering::AcqRel) == 1 {
                        handle(Request::PauseHotkeys { paused: false })
                    } else {
                        Response::HotkeysPaused { paused: false }
                    }
                } else {
                    Response::HotkeysPaused { paused: *paused }
                }
            }
            request => handle(request),
        };
        write(&mut stream, &response)?;
    }
    Ok(())
}

/// A connection to the current user's daemon.
pub struct Client {
    stream: Stream,
    /// The daemon's version.
    pub version: String,
}

impl Client {
    pub fn connect() -> Result<Self, IpcError> {
        Self::connect_to(&default_id())
    }

    fn connect_to(id: &str) -> Result<Self, IpcError> {
        let stream = Stream::connect(name(id)?).map_err(|e| match e.kind() {
            io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused => IpcError::NotRunning,
            _ => e.into(),
        })?;
        let mut client = Self {
            stream,
            version: String::new(),
        };
        match client.request(&Request::Hello { protocol: PROTOCOL })? {
            Response::Hello { protocol, .. } if protocol != PROTOCOL => {
                Err(IpcError::Protocol { daemon: protocol })
            }
            Response::Hello { version, .. } => {
                client.version = version;
                Ok(client)
            }
            Response::Error { message } => Err(IpcError::Refused(message)),
            other => Err(IpcError::Refused(format!("unexpected answer {other:?}"))),
        }
    }

    pub fn request(&mut self, request: &Request) -> Result<Response, IpcError> {
        write(&mut self.stream, request)?;
        read(&mut self.stream)?.ok_or(IpcError::Closed)
    }
}

/// The next message, or `None` if the peer closed the connection.
fn read<T: DeserializeOwned>(r: &mut impl Read) -> Result<Option<T>, IpcError> {
    let mut len = [0; 4];
    match r.read_exact(&mut len) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        // A named pipe closed by the client.
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    let len = u32::from_le_bytes(len) as usize;
    if len > MAX_MESSAGE {
        return Err(IpcError::TooLarge(len));
    }
    let mut body = vec![0; len];
    r.read_exact(&mut body)?;
    Ok(Some(serde_json::from_slice(&body)?))
}

fn write(w: &mut impl Write, message: &impl Serialize) -> Result<(), IpcError> {
    let body = serde_json::to_vec(message)?;
    if body.len() > MAX_MESSAGE {
        return Err(IpcError::TooLarge(body.len()));
    }
    // MAX_MESSAGE fits in a u32.
    let mut frame = (body.len() as u32).to_le_bytes().to_vec();
    frame.extend_from_slice(&body);
    w.write_all(&frame)?;
    w.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_id(test: &str) -> String {
        format!("spool-test-{test}-{}", std::process::id())
    }

    #[test]
    fn frames_round_trip_and_oversized_ones_are_refused() {
        let mut buffer = Vec::new();
        let whole = Request::SaveClip {
            duration_secs: None,
            after_secs: None,
            ago_secs: None,
        };
        let short = Request::SaveClip {
            duration_secs: Some(15),
            after_secs: Some(5),
            ago_secs: Some(120),
        };
        write(&mut buffer, &whole).unwrap();
        assert_eq!(&buffer[4..], br#"{"type":"save_clip"}"#);
        write(&mut buffer, &short).unwrap();
        let mut r = &buffer[..];
        assert_eq!(read::<Request>(&mut r).unwrap(), Some(whole));
        assert_eq!(read::<Request>(&mut r).unwrap(), Some(short));
        assert_eq!(read::<Request>(&mut r).unwrap(), None);

        let huge = (MAX_MESSAGE as u32 + 1).to_le_bytes();
        assert!(matches!(
            read::<Request>(&mut &huge[..]),
            Err(IpcError::TooLarge(_))
        ));
    }

    #[test]
    fn a_client_talks_to_the_server() {
        let id = test_id("talk");
        let server = Server::bind_as(&id).unwrap();
        assert!(matches!(
            Server::bind_as(&id),
            Err(IpcError::AlreadyRunning)
        ));
        thread::spawn(move || {
            server.serve(|request| match request {
                Request::GetStatus => Response::Status(Status {
                    uptime_secs: 1,
                    buffer_secs: 30,
                    skipped_frames: 0,
                    clips_folder: "clips".into(),
                    game: None,
                    recording: false,
                    duplicated_frames: 0,
                    recording_dropped_packets: 0,
                    audio_discontinuities: 0,
                    stopped_threads: Vec::new(),
                }),
                _ => Response::Error {
                    message: "no".into(),
                },
            })
        });

        let mut client = Client::connect_to(&id).unwrap();
        assert_eq!(client.version, env!("CARGO_PKG_VERSION"));
        for _ in 0..2 {
            let Response::Status(status) = client.request(&Request::GetStatus).unwrap() else {
                panic!("not a status");
            };
            assert_eq!(status.buffer_secs, 30);
        }
        assert_eq!(
            client
                .request(&Request::SaveClip {
                    duration_secs: None,
                    after_secs: None,
                    ago_secs: None,
                })
                .unwrap(),
            Response::Error {
                message: "no".into()
            }
        );
    }

    #[test]
    fn closing_the_connection_resumes_the_hotkeys() {
        let id = test_id("pause");
        let server = Server::bind_as(&id).unwrap();
        let (seen, requests) = std::sync::mpsc::channel();
        let seen = std::sync::Mutex::new(seen);
        thread::spawn(move || {
            server.serve(move |request| {
                let Request::PauseHotkeys { paused } = request else {
                    unreachable!()
                };
                let _ = seen.lock().unwrap().send(paused);
                Response::HotkeysPaused { paused }
            })
        });

        let mut client = Client::connect_to(&id).unwrap();
        let pause = Request::PauseHotkeys { paused: true };
        assert_eq!(
            client.request(&pause).unwrap(),
            Response::HotkeysPaused { paused: true }
        );
        drop(client);
        assert!(requests.recv().unwrap());
        assert!(!requests.recv().unwrap(), "resumed on close");

        // Resumed by the client itself: nothing more on close.
        let mut client = Client::connect_to(&id).unwrap();
        client.request(&pause).unwrap();
        client
            .request(&Request::PauseHotkeys { paused: false })
            .unwrap();
        drop(client);
        assert!(requests.recv().unwrap());
        assert!(!requests.recv().unwrap());
        let late = requests.recv_timeout(std::time::Duration::from_millis(200));
        assert!(late.is_err(), "{late:?}");
    }

    #[test]
    fn no_daemon_reads_as_not_running() {
        assert!(matches!(
            Client::connect_to(&test_id("none")),
            Err(IpcError::NotRunning)
        ));
    }
}
