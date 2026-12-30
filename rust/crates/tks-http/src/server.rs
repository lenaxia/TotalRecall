//! The server: accept loop, one thread per connection (bounded), the request pipeline of `tks/http_server.py`.

use crate::wire::{
    BodyLen, Head, Parsed, host_is_loopback, http_date, is_json_media_type, parse_head, reason,
};
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::fmt::Write as _;
use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use subtle::ConstantTimeEq;
use tks_core::ErrorCode;
use tks_sdk::{Api, TksError};

/// Request body limit (`docs/INTERFACE.md` section 6).
pub const MAX_REQUEST_BYTES: usize = 2 * 1024 * 1024;
/// Response limit.
pub const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
const MAX_HEAD_BYTES: usize = 32 * 1024;
const DRAIN_LIMIT: usize = 16 * 1024 * 1024;
const POLL: Duration = Duration::from_millis(200);

/// Server settings. [`Config::default`] is the safe configuration: loopback, no token, the limits of the spec.
#[derive(Debug, Clone)]
pub struct Config {
    /// address to bind (default `127.0.0.1:8765`; port 0 picks a free one)
    pub bind: SocketAddr,
    /// bearer token; required on any non-loopback bind
    pub token: Option<String>,
    /// allow a bind beyond loopback (needs a token as well) and peers that are not loopback
    pub allow_non_loopback: bool,
    /// requests per minute per client address; 0 = no limit
    pub rate_limit_per_minute: u32,
    /// one line per request on stderr: method, path (no query), status, milliseconds. Never a body, a header or a token.
    pub log_requests: bool,
    /// request body limit in bytes
    pub max_request_bytes: usize,
    /// response limit in bytes
    pub max_response_bytes: usize,
    /// time allowed to receive one request (head and body) once its first byte arrived
    pub read_timeout: Duration,
    /// time a keep-alive connection may stay silent between two requests
    pub idle_timeout: Duration,
    /// connections served at the same time; more are answered `RATE_LIMITED` and closed
    pub max_connections: usize,
    /// how long a shutdown waits for requests in flight
    pub grace: Duration,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            bind: SocketAddr::from((Ipv4Addr::LOCALHOST, 8765)),
            token: None,
            allow_non_loopback: false,
            rate_limit_per_minute: 0,
            log_requests: false,
            max_request_bytes: MAX_REQUEST_BYTES,
            max_response_bytes: MAX_RESPONSE_BYTES,
            read_timeout: Duration::from_secs(10),
            idle_timeout: Duration::from_secs(60),
            max_connections: 256,
            grace: Duration::from_secs(10),
        }
    }
}

/// Why the server did not start.
#[derive(Debug)]
pub enum StartError {
    /// the address is not loopback and `allow_non_loopback` is off
    NonLoopbackNotAllowed(String),
    /// the address is not loopback and there is no token: there is no unauthenticated mode beyond loopback
    NonLoopbackNeedsToken(String),
    /// the socket could not be bound
    Bind(std::io::Error),
}

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NonLoopbackNotAllowed(h) => write!(
                f,
                "refusing to bind {h}: only loopback addresses are allowed without --allow-non-loopback"
            ),
            Self::NonLoopbackNeedsToken(_) => write!(
                f,
                "refusing to bind a non-loopback address without a bearer token (there is no unauthenticated mode on a non-loopback address)"
            ),
            Self::Bind(e) => write!(f, "cannot bind: {e}"),
        }
    }
}

impl std::error::Error for StartError {}

/// `127.0.0.0/8`, `::1` and the IPv4-mapped forms of them.
#[must_use]
pub fn is_loopback(ip: IpAddr) -> bool {
    ip.to_canonical().is_loopback()
}

struct Shared {
    shutdown: AtomicBool,
    active: AtomicUsize,
    rate: Mutex<HashMap<IpAddr, VecDeque<Instant>>>,
    wake: SocketAddr,
}

/// Stops a running server from another thread (a signal handler, a test).
#[derive(Clone)]
pub struct ShutdownHandle(Arc<Shared>);

impl std::fmt::Debug for ShutdownHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ShutdownHandle")
    }
}

impl ShutdownHandle {
    /// Stop accepting; requests in flight finish (up to the grace period). Idempotent.
    pub fn shutdown(&self) {
        if !self.0.shutdown.swap(true, Ordering::SeqCst) {
            // wake the blocking accept
            let _ = TcpStream::connect_timeout(&self.0.wake, Duration::from_millis(500));
        }
    }

    /// Has a shutdown been asked for?
    #[must_use]
    pub fn is_shutting_down(&self) -> bool {
        self.0.shutdown.load(Ordering::SeqCst)
    }
}

/// A bound server. [`Server::run`] serves until the shutdown handle fires.
pub struct Server {
    listener: TcpListener,
    cfg: Arc<Config>,
    api: Arc<dyn Api>,
    shared: Arc<Shared>,
}

impl std::fmt::Debug for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Server")
            .field("addr", &self.listener.local_addr().ok())
            .finish_non_exhaustive()
    }
}

impl Server {
    /// Check the safety rules and bind. The rules of the reference: beyond loopback needs `allow_non_loopback` AND a token.
    pub fn bind(mut cfg: Config, api: Arc<dyn Api>) -> Result<Self, StartError> {
        cfg.token = cfg.token.filter(|t| !t.is_empty());
        let ip = cfg.bind.ip();
        if !is_loopback(ip) {
            if !cfg.allow_non_loopback {
                return Err(StartError::NonLoopbackNotAllowed(ip.to_string()));
            }
            if cfg.token.is_none() {
                return Err(StartError::NonLoopbackNeedsToken(ip.to_string()));
            }
        }
        let listener = TcpListener::bind(cfg.bind).map_err(StartError::Bind)?;
        let local = listener.local_addr().map_err(StartError::Bind)?;
        let wake_ip = match local.ip() {
            IpAddr::V4(a) if a.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
            IpAddr::V6(a) if a.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
            other => other,
        };
        Ok(Self {
            listener,
            cfg: Arc::new(cfg),
            api,
            shared: Arc::new(Shared {
                shutdown: AtomicBool::new(false),
                active: AtomicUsize::new(0),
                rate: Mutex::new(HashMap::new()),
                wake: SocketAddr::new(wake_ip, local.port()),
            }),
        })
    }

    /// The bound address (with the real port when 0 was asked for).
    #[must_use]
    pub fn local_addr(&self) -> SocketAddr {
        self.listener.local_addr().unwrap_or(self.cfg.bind)
    }

    /// `http://host:port` of the bound address.
    #[must_use]
    pub fn url(&self) -> String {
        let a = self.local_addr();
        match a.ip() {
            IpAddr::V4(ip) => format!("http://{ip}:{}", a.port()),
            IpAddr::V6(ip) => format!("http://[{ip}]:{}", a.port()),
        }
    }

    #[must_use]
    pub fn shutdown_handle(&self) -> ShutdownHandle {
        ShutdownHandle(Arc::clone(&self.shared))
    }

    /// Serve until shut down, then wait (up to the grace period) for requests in flight. Returns the number of connections still
    /// open when the grace period ended (0 on a clean stop).
    pub fn run(self) -> usize {
        for conn in self.listener.incoming() {
            if self.shared.shutdown.load(Ordering::SeqCst) {
                break;
            }
            let Ok(stream) = conn else { continue };
            if self.shared.active.load(Ordering::SeqCst) >= self.cfg.max_connections {
                busy(stream);
                continue;
            }
            self.shared.active.fetch_add(1, Ordering::SeqCst);
            let (cfg, api, shared) = (
                Arc::clone(&self.cfg),
                Arc::clone(&self.api),
                Arc::clone(&self.shared),
            );
            let spawned = std::thread::Builder::new().name("tks-http-conn".into()).spawn({
                let shared = Arc::clone(&shared);
                move || {
                    let mut c = Conn::new(stream, &cfg, api.as_ref(), &shared);
                    c.serve();
                    shared.active.fetch_sub(1, Ordering::SeqCst);
                }
            });
            if spawned.is_err() {
                self.shared.active.fetch_sub(1, Ordering::SeqCst);
            }
        }
        let deadline = Instant::now() + self.cfg.grace;
        while self.shared.active.load(Ordering::SeqCst) > 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        self.shared.active.load(Ordering::SeqCst)
    }
}

fn busy(mut stream: TcpStream) {
    let body = envelope_bytes(&TksError::new(
        ErrorCode::RateLimited,
        "too many open connections",
    ));
    let head = format!(
        "HTTP/1.1 429 Too Many Requests\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nRetry-After: 1\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(&body);
}

fn envelope_bytes(e: &TksError) -> Vec<u8> {
    tks_core::pyjson::dumps_compact(&e.envelope(), true).into_bytes()
}

struct Reply {
    status: u16,
    body: Vec<u8>,
    retry_after: Option<i64>,
}

impl Reply {
    fn ok(v: &Value) -> Self {
        Self {
            status: 200,
            body: tks_core::pyjson::dumps_compact(v, true).into_bytes(),
            retry_after: None,
        }
    }

    fn err(e: &TksError) -> Self {
        Self {
            status: e.status(),
            body: envelope_bytes(e),
            retry_after: e.retry_after_seconds.filter(|s| *s > 0),
        }
    }

    fn fail(code: ErrorCode, message: &str) -> Self {
        Self::err(&TksError::new(code, message))
    }
}

enum Wait {
    Ready,
    Closed,
}

enum ReadErr {
    Timeout,
    Closed,
}

struct Conn<'a> {
    stream: TcpStream,
    peer: IpAddr,
    buf: Vec<u8>,
    cfg: &'a Config,
    api: &'a dyn Api,
    shared: &'a Shared,
}

impl<'a> Conn<'a> {
    fn new(stream: TcpStream, cfg: &'a Config, api: &'a dyn Api, shared: &'a Shared) -> Self {
        let peer = stream
            .peer_addr()
            .map_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED), |a| a.ip());
        let _ = stream.set_nodelay(true);
        let _ = stream.set_write_timeout(Some(cfg.read_timeout.max(Duration::from_secs(5))));
        Self {
            stream,
            peer,
            buf: Vec::with_capacity(4096),
            cfg,
            api,
            shared,
        }
    }

    fn shutting_down(&self) -> bool {
        self.shared.shutdown.load(Ordering::SeqCst)
    }

    /// Wait for the first byte of the next request (keep-alive idle time); stops on shutdown, idle timeout or close.
    fn wait_first_byte(&mut self) -> Wait {
        if !self.buf.is_empty() {
            return Wait::Ready;
        }
        let idle_deadline = Instant::now() + self.cfg.idle_timeout;
        let mut chunk = [0u8; 8192];
        loop {
            if self.shutting_down() || Instant::now() >= idle_deadline {
                return Wait::Closed;
            }
            let _ = self.stream.set_read_timeout(Some(POLL));
            match self.stream.read(&mut chunk) {
                Ok(0) => return Wait::Closed,
                Ok(n) => {
                    self.buf.extend_from_slice(&chunk[..n]);
                    return Wait::Ready;
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                    ) => {}
                Err(_) => return Wait::Closed,
            }
        }
    }

    fn read_more(&mut self, deadline: Instant) -> Result<usize, ReadErr> {
        let now = Instant::now();
        if now >= deadline {
            return Err(ReadErr::Timeout);
        }
        let _ = self
            .stream
            .set_read_timeout(Some((deadline - now).max(Duration::from_millis(1))));
        let mut chunk = [0u8; 16384];
        loop {
            match self.stream.read(&mut chunk) {
                Ok(0) => return Err(ReadErr::Closed),
                Ok(n) => {
                    self.buf.extend_from_slice(&chunk[..n]);
                    return Ok(n);
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    return Err(ReadErr::Timeout);
                }
                Err(_) => return Err(ReadErr::Closed),
            }
        }
    }

    fn read_head(&mut self, deadline: Instant) -> Result<Option<Head>, ReadErr> {
        loop {
            match parse_head(&self.buf) {
                Parsed::Complete(h) if h.len > MAX_HEAD_BYTES => return Ok(None),
                Parsed::Complete(h) => {
                    self.buf.drain(..h.len);
                    return Ok(Some(h));
                }
                Parsed::Invalid => return Ok(None),
                Parsed::Partial => {
                    if self.buf.len() > MAX_HEAD_BYTES {
                        return Ok(None);
                    }
                    self.read_more(deadline)?;
                }
            }
        }
    }

    fn read_body(&mut self, n: usize, deadline: Instant) -> Result<Vec<u8>, ReadErr> {
        while self.buf.len() < n {
            self.read_more(deadline)?;
        }
        Ok(self.buf.drain(..n).collect())
    }

    /// Read and drop `n` bytes (at most [`DRAIN_LIMIT`]) so a client that is still sending can read the answer.
    fn discard(&mut self, n: usize, deadline: Instant) {
        let mut left = n.min(DRAIN_LIMIT);
        let take = left.min(self.buf.len());
        self.buf.drain(..take);
        left -= take;
        while left > 0 {
            match self.read_more(deadline) {
                Ok(_) => {
                    let take = left.min(self.buf.len());
                    self.buf.drain(..take);
                    left -= take;
                }
                Err(_) => break,
            }
        }
        self.buf.clear();
    }

    fn send(&mut self, r: &Reply, close: bool) -> bool {
        let mut head = format!(
            "HTTP/1.1 {} {}\r\nServer: tks\r\nDate: {}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\n",
            r.status,
            reason(r.status),
            http_date(),
            r.body.len()
        );
        if let Some(s) = r.retry_after {
            let _ = write!(head, "Retry-After: {s}\r\n");
        }
        if close {
            head.push_str("Connection: close\r\n");
        }
        head.push_str("\r\n");
        let mut out = head.into_bytes();
        out.extend_from_slice(&r.body);
        self.stream.write_all(&out).is_ok()
    }

    fn serve(&mut self) {
        loop {
            if matches!(self.wait_first_byte(), Wait::Closed) {
                return;
            }
            let deadline = Instant::now() + self.cfg.read_timeout;
            let head = match self.read_head(deadline) {
                Ok(Some(h)) => h,
                Ok(None) => {
                    let r = Reply::fail(
                        ErrorCode::InvalidRequest,
                        "the request head is malformed or larger than 32 KiB",
                    );
                    self.send(&r, true);
                    return;
                }
                Err(ReadErr::Timeout) => {
                    let r = Reply::fail(ErrorCode::InvalidRequest, "the request was not received in time");
                    self.send(&r, true);
                    return;
                }
                Err(ReadErr::Closed) => return,
            };
            let started = Instant::now();
            let (keep, status) = self.handle(&head, deadline);
            if self.cfg.log_requests {
                let path = head.path.split('?').next().unwrap_or_default();
                eprintln!(
                    "[tks.http] {} {} -> {} {}ms",
                    head.method,
                    path,
                    status,
                    started.elapsed().as_millis()
                );
            }
            if !keep {
                return;
            }
        }
    }

    fn authorized(&self, head: &Head) -> bool {
        let Some(token) = self.cfg.token.as_deref().filter(|t| !t.is_empty()) else {
            return true;
        };
        let Some(got) = head.authorization.as_deref() else {
            return false;
        };
        let Some(rest) = got.strip_prefix(b"Bearer ") else {
            return false;
        };
        let rest = rest.trim_ascii();
        rest.ct_eq(token.as_bytes()).into()
    }

    fn rate_ok(&self) -> bool {
        let limit = self.cfg.rate_limit_per_minute;
        if limit == 0 {
            return true;
        }
        let now = Instant::now();
        let Ok(mut map) = self.shared.rate.lock() else {
            return true;
        };
        let q = map.entry(self.peer).or_default();
        while q
            .front()
            .is_some_and(|t| now.duration_since(*t) >= Duration::from_secs(60))
        {
            q.pop_front();
        }
        if q.len() >= limit as usize {
            return false;
        }
        q.push_back(now);
        true
    }

    /// The checks that come before the body, in the order of the reference. `(is the health check, the refusal if any)`.
    fn precheck(&self, head: &Head, path: &str) -> (bool, Option<Reply>) {
        let mut gate: Option<Reply> = None;
        let mut health = false;
        if head.method == "GET" && path == "/healthz" {
            health = true;
        } else if head.method != "POST" {
            gate = Some(Reply::fail(
                ErrorCode::InvalidRequest,
                "every operation is POST /v1/<group>.<verb>",
            ));
        } else if !self.cfg.allow_non_loopback && !is_loopback(self.peer) {
            gate = Some(Reply::fail(
                ErrorCode::Unauthenticated,
                "this server only answers loopback peers",
            ));
        } else if !self.authorized(head) {
            gate = Some(Reply::fail(
                ErrorCode::Unauthenticated,
                "a bearer token is required",
            ));
        } else if self.cfg.token.is_none() && head.host.as_deref().is_some_and(|h| !host_is_loopback(h)) {
            gate = Some(Reply::fail(
                ErrorCode::Forbidden,
                "the Host header is not a loopback name; a server without a token answers loopback hosts only (DNS rebinding protection)",
            ));
        } else if !self.rate_ok() {
            let mut e = TksError::new(ErrorCode::RateLimited, "too many requests");
            e.retry_after_seconds = Some(5);
            gate = Some(Reply::err(&e));
        } else if !path.starts_with("/v1/") {
            gate = Some(Reply::fail(
                ErrorCode::NotFound,
                "unknown path; operations live under /v1/<group>.<verb>",
            ));
        }
        (health, gate)
    }

    /// One request. Returns (keep the connection, status sent).
    fn handle(&mut self, head: &Head, deadline: Instant) -> (bool, u16) {
        let path = head.path.split('?').next().unwrap_or_default().to_string();
        let mut close = head.close || self.shutting_down();
        // 1. the checks before the body, in the order of the reference
        let (health, mut gate) = self.precheck(head, &path);
        // 2. the body
        let mut body: Vec<u8> = Vec::new();
        match head.body {
            BodyLen::Chunked => {
                gate.get_or_insert_with(|| {
                    Reply::fail(
                        ErrorCode::InvalidRequest,
                        "chunked request bodies are not supported; send a Content-Length",
                    )
                });
                close = true;
            }
            BodyLen::Bad => {
                gate.get_or_insert_with(|| {
                    Reply::fail(ErrorCode::InvalidRequest, "a Content-Length header is required")
                });
                close = true;
            }
            BodyLen::Len(n) if n > self.cfg.max_request_bytes => {
                gate.get_or_insert_with(|| {
                    Reply::fail(
                        ErrorCode::TooLarge,
                        &format!(
                            "the request body is limited to {} MiB",
                            self.cfg.max_request_bytes / (1024 * 1024)
                        ),
                    )
                });
                self.discard(n, deadline);
                close = true;
            }
            BodyLen::Len(0) => {}
            BodyLen::Len(n) => {
                if head.expect_continue && gate.is_none() {
                    let _ = self.stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n");
                }
                match self.read_body(n, deadline) {
                    Ok(b) => body = b,
                    Err(ReadErr::Timeout) => {
                        let r = Reply::fail(
                            ErrorCode::InvalidRequest,
                            "the request body was not received in time",
                        );
                        self.send(&r, true);
                        return (false, r.status);
                    }
                    Err(ReadErr::Closed) => return (false, 0),
                }
            }
        }
        let reply = if health {
            Reply::ok(&json!({"ok": true}))
        } else if let Some(g) = gate {
            g
        } else {
            self.dispatch(head, &path, &body)
        };
        let reply = if reply.body.len() > self.cfg.max_response_bytes {
            Reply::fail(
                ErrorCode::TooLarge,
                "the response exceeds 4 MiB; narrow the request (limit, doc_id)",
            )
        } else {
            reply
        };
        let sent = self.send(&reply, close);
        (sent && !close, reply.status)
    }

    fn dispatch(&self, head: &Head, path: &str, body: &[u8]) -> Reply {
        if !body.is_empty()
            && let Some(ct) = head.content_type.as_deref()
            && !is_json_media_type(ct)
        {
            return Reply::fail(
                ErrorCode::InvalidRequest,
                "the Content-Type must be application/json",
            );
        }
        let operation = &path[4..];
        let args = match crate::rules::parse_strict_json(body) {
            Ok(a) => a,
            Err(crate::rules::StrictJsonError::Parse) => {
                return Reply::fail(ErrorCode::JsonParse, "the request body is not valid UTF-8 JSON");
            }
            Err(crate::rules::StrictJsonError::DuplicateKey(k)) => {
                let mut e = TksError::new(
                    ErrorCode::InvalidRequest,
                    format!("the request body names the key {k:?} twice"),
                );
                e.details = Some(serde_json::json!({"path": k}));
                return Reply::err(&e);
            }
        };
        match self.api.call(operation, &args) {
            Ok(v) => Reply::ok(&v),
            Err(e) => Reply::err(&e),
        }
    }
}
