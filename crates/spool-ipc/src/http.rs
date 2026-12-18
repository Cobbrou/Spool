//! Local HTTP/1.1 JSON API for Stream Deck, macros and scripts (UX-11).
//!
//! Always binds strictly to `127.0.0.1` (never exposed to the LAN), rejects
//! browser `Origin` headers (CSRF guard), and optionally enforces a Bearer
//! token stored in the OS keychain (`PRV-03`). Uses only `std::net` so the
//! daemon stays lightweight and dependency-free.

use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};
use thiserror::Error;
use tracing::{info, warn};

use crate::{Request, Response};

/// Maximum accepted HTTP request size (headers + body).
const MAX_REQUEST_BYTES: usize = 16 * 1024;
/// Maximum simultaneous in-flight local API connections.
const MAX_CONCURRENT_REQUESTS: usize = 32;
/// Per-connection read/write timeout so a stalled client cannot hang a thread.
const IO_TIMEOUT: Duration = Duration::from_secs(2);
/// Version of the JSON API contract (`/v1/...`).
pub const API_VERSION: u32 = 1;

#[derive(Debug, Error)]
pub enum ApiError {
    #[error("cannot bind local API on 127.0.0.1:{port}: {source}")]
    Bind { port: u16, source: io::Error },
    #[error("cannot spawn local API thread: {0}")]
    Spawn(io::Error),
}

/// Running loopback HTTP JSON API server (UX-11). Dropping it stops the
/// listener and joins the accept thread cleanly.
pub struct LocalApiServer {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl LocalApiServer {
    /// Starts the local API on `127.0.0.1:<port>`, forwarding requests to
    /// `handler`. Pass `port = 0` in tests to let the OS pick a free port.
    pub fn start<F>(port: u16, token: Option<String>, handler: F) -> Result<Self, ApiError>
    where
        F: Fn(Request) -> Response + Send + Sync + 'static,
    {
        let bind_addr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port));
        let listener =
            TcpListener::bind(bind_addr).map_err(|source| ApiError::Bind { port, source })?;
        let addr = listener
            .local_addr()
            .map_err(|source| ApiError::Bind { port, source })?;
        let stop = Arc::new(AtomicBool::new(false));
        let stop_loop = Arc::clone(&stop);
        let handler = Arc::new(handler);
        let token = token.map(Arc::<str>::from);
        let active = Arc::new(AtomicUsize::new(0));

        info!("local API listening on http://{addr}/v1");
        let thread = thread::Builder::new()
            .name("local-api".into())
            .spawn(move || {
                for incoming in listener.incoming() {
                    if stop_loop.load(Ordering::Acquire) {
                        break;
                    }
                    let Ok(mut stream) = incoming else {
                        continue;
                    };
                    if active.fetch_add(1, Ordering::AcqRel) >= MAX_CONCURRENT_REQUESTS {
                        active.fetch_sub(1, Ordering::AcqRel);
                        write_json(
                            &mut stream,
                            "503 Service Unavailable",
                            &json!({ "ok": false, "error": "too many concurrent requests" }),
                        );
                        continue;
                    }
                    let handler = Arc::clone(&handler);
                    let token = token.clone();
                    let active_req = Arc::clone(&active);
                    let spawn =
                        thread::Builder::new()
                            .name("local-api-req".into())
                            .spawn(move || {
                                struct Guard(Arc<AtomicUsize>);
                                impl Drop for Guard {
                                    fn drop(&mut self) {
                                        self.0.fetch_sub(1, Ordering::AcqRel);
                                    }
                                }
                                let _guard = Guard(active_req);
                                handle_connection(stream, token.as_deref(), &*handler);
                            });
                    if spawn.is_err() {
                        active.fetch_sub(1, Ordering::AcqRel);
                    }
                }
            })
            .map_err(ApiError::Spawn)?;

        Ok(Self {
            addr,
            stop,
            thread: Some(thread),
        })
    }

    /// Actual bound loopback address (`127.0.0.1:<port>`).
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }
}

impl Drop for LocalApiServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // Wake the blocking `listener.incoming()` call immediately.
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

#[derive(Deserialize, Default)]
struct ClipBody {
    duration_secs: Option<u32>,
    after_secs: Option<u32>,
    ago_secs: Option<u32>,
}

#[derive(Deserialize, Default)]
struct MicMuteBody {
    muted: Option<bool>,
}

struct ParsedRequest {
    method: String,
    path: String,
    host: Option<String>,
    has_origin: bool,
    authorization: Option<String>,
    body: Vec<u8>,
}

fn is_loopback_host(host: &str) -> bool {
    let bare = if let Some(rest) = host.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        host.split(':').next().unwrap_or("")
    };
    bare.eq_ignore_ascii_case("localhost") || bare == "127.0.0.1" || bare == "::1"
}

fn handle_connection<F>(mut stream: TcpStream, token: Option<&str>, handler: &F)
where
    F: Fn(Request) -> Response,
{
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));

    let req = match read_request(&mut stream) {
        Ok(req) => req,
        Err((status, message)) => {
            write_json(
                &mut stream,
                status,
                &json!({ "ok": false, "error": message }),
            );
            return;
        }
    };

    // CSRF and DNS-rebinding guards: reject browser cross-origin `Origin`
    // headers and any non-loopback `Host` header.
    if req.has_origin {
        write_json(
            &mut stream,
            "403 Forbidden",
            &json!({ "ok": false, "error": "cross-origin requests are not allowed" }),
        );
        return;
    }
    if let Some(host) = req.host.as_deref()
        && !is_loopback_host(host)
    {
        write_json(
            &mut stream,
            "403 Forbidden",
            &json!({ "ok": false, "error": "invalid Host header" }),
        );
        return;
    }

    if let Some(expected) = token {
        let provided = req
            .authorization
            .as_deref()
            .and_then(|h| h.strip_prefix("Bearer "));
        if !provided.is_some_and(|p| constant_time_eq(p.as_bytes(), expected.as_bytes())) {
            write_json(
                &mut stream,
                "401 Unauthorized",
                &json!({ "ok": false, "error": "missing or invalid bearer token" }),
            );
            return;
        }
    }

    let (status, payload) = route(req, handler);
    write_json(&mut stream, status, &payload);
}

fn route<F>(req: ParsedRequest, handler: &F) -> (&'static str, Value)
where
    F: Fn(Request) -> Response,
{
    let path = req.path.split('?').next().unwrap_or(&req.path);
    match (req.method.as_str(), path) {
        ("GET", "/v1/health") => (
            "200 OK",
            json!({
                "ok": true,
                "api_version": API_VERSION,
                "version": env!("CARGO_PKG_VERSION"),
            }),
        ),
        ("GET", "/v1/status") => response_to_json(handler(Request::GetStatus)),
        ("POST", "/v1/clip") => match parse_optional_json::<ClipBody>(&req.body) {
            Ok(body) => response_to_json(handler(Request::SaveClip {
                duration_secs: body.duration_secs,
                after_secs: body.after_secs,
                ago_secs: body.ago_secs,
            })),
            Err(e) => ("400 Bad Request", json!({ "ok": false, "error": e })),
        },
        ("POST", "/v1/screenshot") => response_to_json(handler(Request::SaveScreenshot)),
        ("POST", "/v1/recording/start") => response_to_json(handler(Request::StartRecording)),
        ("POST", "/v1/recording/stop") => response_to_json(handler(Request::StopRecording)),
        ("POST", "/v1/recording/toggle") => match handler(Request::GetStatus) {
            Response::Status(s) if s.recording => response_to_json(handler(Request::StopRecording)),
            Response::Status(_) => response_to_json(handler(Request::StartRecording)),
            other => response_to_json(other),
        },
        ("POST", "/v1/mark") => response_to_json(handler(Request::Mark)),
        ("POST", "/v1/mic/mute") => match parse_optional_json::<MicMuteBody>(&req.body) {
            Ok(body) => response_to_json(handler(Request::ToggleMicMute { muted: body.muted })),
            Err(e) => ("400 Bad Request", json!({ "ok": false, "error": e })),
        },
        ("POST", "/v1/reload") => response_to_json(handler(Request::ReloadConfig)),
        (
            _,
            "/v1/health"
            | "/v1/status"
            | "/v1/clip"
            | "/v1/screenshot"
            | "/v1/recording/start"
            | "/v1/recording/stop"
            | "/v1/recording/toggle"
            | "/v1/mark"
            | "/v1/mic/mute"
            | "/v1/reload",
        ) => (
            "405 Method Not Allowed",
            json!({ "ok": false, "error": "method not allowed" }),
        ),
        _ => (
            "404 Not Found",
            json!({ "ok": false, "error": "not found" }),
        ),
    }
}

fn response_to_json(response: Response) -> (&'static str, Value) {
    match response {
        Response::Status(status) => ("200 OK", json!({ "ok": true, "status": status })),
        Response::ClipSaved { path, duration_ms } => (
            "200 OK",
            json!({ "ok": true, "path": path, "duration_ms": duration_ms }),
        ),
        Response::ScreenshotSaved { path } => ("200 OK", json!({ "ok": true, "path": path })),
        Response::RecordingStarted { path } => ("200 OK", json!({ "ok": true, "path": path })),
        Response::RecordingStopped { path, duration_ms } => (
            "200 OK",
            json!({ "ok": true, "path": path, "duration_ms": duration_ms }),
        ),
        Response::Marked => ("200 OK", json!({ "ok": true })),
        Response::MicMuted { muted } => ("200 OK", json!({ "ok": true, "muted": muted })),
        Response::ConfigReloaded => ("200 OK", json!({ "ok": true })),
        Response::Error { message } => {
            ("400 Bad Request", json!({ "ok": false, "error": message }))
        }
        other => ("200 OK", json!({ "ok": true, "response": other })),
    }
}

fn parse_optional_json<T: for<'de> Deserialize<'de> + Default>(bytes: &[u8]) -> Result<T, String> {
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(T::default());
    }
    serde_json::from_slice(bytes).map_err(|e| format!("invalid JSON body: {e}"))
}

fn read_request(stream: &mut TcpStream) -> Result<ParsedRequest, (&'static str, &'static str)> {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    let header_end = loop {
        if let Some(pos) = find_header_end(&buf) {
            break pos;
        }
        if buf.len() >= MAX_REQUEST_BYTES {
            return Err(("413 Payload Too Large", "request too large"));
        }
        let n = stream
            .read(&mut chunk)
            .map_err(|_| ("400 Bad Request", "failed to read request"))?;
        if n == 0 {
            return Err(("400 Bad Request", "incomplete request"));
        }
        buf.extend_from_slice(&chunk[..n]);
    };

    let header_text = std::str::from_utf8(&buf[..header_end])
        .map_err(|_| ("400 Bad Request", "invalid UTF-8 in headers"))?;
    let mut lines = header_text.split("\r\n");
    let request_line = lines
        .next()
        .ok_or(("400 Bad Request", "missing request line"))?;
    let mut parts = request_line.split_whitespace();
    let method = parts
        .next()
        .ok_or(("400 Bad Request", "missing method"))?
        .to_owned();
    let path = parts
        .next()
        .ok_or(("400 Bad Request", "missing path"))?
        .to_owned();

    let mut content_length: usize = 0;
    let mut host = None;
    let mut has_origin = false;
    let mut authorization = None;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        if name.eq_ignore_ascii_case("content-length") {
            content_length = value
                .parse()
                .map_err(|_| ("400 Bad Request", "invalid content-length"))?;
        } else if name.eq_ignore_ascii_case("host") && !value.is_empty() {
            host = Some(value.to_owned());
        } else if name.eq_ignore_ascii_case("origin") && !value.is_empty() {
            has_origin = true;
        } else if name.eq_ignore_ascii_case("authorization") {
            authorization = Some(value.to_owned());
        }
    }

    let body_start = header_end + 4;
    if content_length > MAX_REQUEST_BYTES.saturating_sub(body_start) {
        return Err(("413 Payload Too Large", "request body too large"));
    }
    while buf.len() < body_start + content_length {
        let n = stream
            .read(&mut chunk)
            .map_err(|_| ("400 Bad Request", "failed to read body"))?;
        if n == 0 {
            return Err(("400 Bad Request", "truncated request body"));
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let body = buf[body_start..body_start + content_length].to_vec();

    Ok(ParsedRequest {
        method,
        path,
        host,
        has_origin,
        authorization,
        body,
    })
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn write_json(stream: &mut TcpStream, status: &str, value: &Value) {
    let body = match serde_json::to_vec(value) {
        Ok(b) => b,
        Err(e) => {
            warn!("local API serialization error: {e}");
            return;
        }
    };
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.write_all(&body);
    let _ = stream.flush();
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::Status;

    fn send(addr: SocketAddr, raw: &str) -> (String, Value) {
        let mut stream = TcpStream::connect(addr).unwrap();
        stream.write_all(raw.as_bytes()).unwrap();
        stream.flush().unwrap();
        let mut out = String::new();
        stream.read_to_string(&mut out).unwrap();
        let (head, body) = out.split_once("\r\n\r\n").unwrap();
        let status = head.lines().next().unwrap().to_owned();
        let json: Value = serde_json::from_str(body).unwrap();
        (status, json)
    }

    fn mock_handler(req: Request) -> Response {
        match req {
            Request::GetStatus => Response::Status(Status {
                uptime_secs: 42,
                buffer_secs: 30,
                skipped_frames: 0,
                clips_folder: PathBuf::from("C:/Clips"),
                game: Some("CS2".into()),
                recording: false,
                duplicated_frames: 0,
                recording_dropped_packets: 0,
                audio_discontinuities: 0,
                stopped_threads: Vec::new(),
            }),
            Request::SaveClip {
                duration_secs,
                after_secs,
                ..
            } => Response::ClipSaved {
                path: PathBuf::from("C:/Clips/clip.mp4"),
                duration_ms: u64::from(duration_secs.unwrap_or(30) + after_secs.unwrap_or(0))
                    * 1000,
            },
            Request::Mark => Response::Marked,
            Request::ToggleMicMute { muted } => Response::MicMuted {
                muted: muted.unwrap_or(true),
            },
            Request::StartRecording => Response::RecordingStarted {
                path: PathBuf::from("C:/Clips/rec.mp4"),
            },
            _ => Response::Error {
                message: "unsupported".into(),
            },
        }
    }

    #[test]
    fn serves_endpoints_and_guards_csrf_and_bearer_auth() {
        let server = LocalApiServer::start(0, Some("secret-token".into()), mock_handler).unwrap();
        let addr = server.addr();

        // Missing auth -> 401.
        let (status, body) = send(addr, "GET /v1/health HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert_eq!(status, "HTTP/1.1 401 Unauthorized");
        assert_eq!(body["ok"], false);

        // Cross-origin Origin header -> 403 even with valid token.
        let (status, _) = send(
            addr,
            "GET /v1/health HTTP/1.1\r\nHost: localhost\r\nOrigin: https://evil.example\r\nAuthorization: Bearer secret-token\r\n\r\n",
        );
        assert_eq!(status, "HTTP/1.1 403 Forbidden");

        // Valid status request -> 200.
        let (status, body) = send(
            addr,
            "GET /v1/status HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer secret-token\r\n\r\n",
        );
        assert_eq!(status, "HTTP/1.1 200 OK");
        assert_eq!(body["ok"], true);
        assert_eq!(body["status"]["game"], "CS2");

        // POST /v1/clip with JSON body.
        let clip_body = r#"{"duration_secs":15}"#;
        let (status, body) = send(
            addr,
            &format!(
                "POST /v1/clip HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer secret-token\r\nContent-Length: {}\r\n\r\n{clip_body}",
                clip_body.len()
            ),
        );
        assert_eq!(status, "HTTP/1.1 200 OK");
        assert_eq!(body["duration_ms"], 15_000);

        // POST /v1/mark & POST /v1/mic/mute & POST /v1/recording/toggle.
        let (status, body) = send(
            addr,
            "POST /v1/mark HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer secret-token\r\n\r\n",
        );
        assert_eq!(status, "HTTP/1.1 200 OK");
        assert_eq!(body["ok"], true);

        let (status, body) = send(
            addr,
            "POST /v1/mic/mute HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer secret-token\r\n\r\n",
        );
        assert_eq!(status, "HTTP/1.1 200 OK");
        assert_eq!(body["muted"], true);

        let (status, body) = send(
            addr,
            "POST /v1/recording/toggle HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer secret-token\r\n\r\n",
        );
        assert_eq!(status, "HTTP/1.1 200 OK");
        assert_eq!(body["path"], "C:/Clips/rec.mp4");

        // Wrong HTTP method -> 405; unknown route -> 404.
        let (status, _) = send(
            addr,
            "GET /v1/clip HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer secret-token\r\n\r\n",
        );
        assert_eq!(status, "HTTP/1.1 405 Method Not Allowed");
        let (status, _) = send(
            addr,
            "GET /v1/nope HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer secret-token\r\n\r\n",
        );
        assert_eq!(status, "HTTP/1.1 404 Not Found");

        // DNS rebinding Host header -> 403 even with valid token.
        let (status, _) = send(
            addr,
            "GET /v1/health HTTP/1.1\r\nHost: evil.example\r\nAuthorization: Bearer secret-token\r\n\r\n",
        );
        assert_eq!(status, "HTTP/1.1 403 Forbidden");

        // Overflowing Content-Length -> 413 (must not wrap usize).
        let (status, _) = send(
            addr,
            &format!(
                "POST /v1/clip HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer secret-token\r\nContent-Length: {}\r\n\r\n",
                usize::MAX
            ),
        );
        assert_eq!(status, "HTTP/1.1 413 Payload Too Large");

        drop(server);
    }
}
