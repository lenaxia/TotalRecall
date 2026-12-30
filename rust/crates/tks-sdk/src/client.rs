//! The HTTP client: `POST <url>/v1/<group>.<verb>` over HTTP/1.1 keep-alive connections (loopback and plain `http://` only).
//!
//! No TLS: a remote server is reached through a tunnel or a reverse proxy that terminates TLS (docs: `rust/README.md`, security
//! notes). The bearer token is sent as `Authorization: Bearer`, never in a URL, and never appears in an error message. A failure below the
//! contract (connection refused, timeout, a body that is not JSON) is a [`TRANSPORT`](crate::error::TRANSPORT) error: the caller retries with
//! the SAME idempotency key. The client itself retries once, and only when a reused keep-alive connection turned out to be closed
//! before any byte of the answer arrived (nothing could have run).

use crate::api::Api;
use crate::error::TksError;
use serde_json::Value;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Mutex;
use std::time::Duration;
use tks_core::ErrorCode;

const MAX_RESPONSE: usize = 8 * 1024 * 1024;

/// A Level-1 server reached over HTTP. Cheap to share: `&Client` is `Sync`, each concurrent call uses its own connection.
#[derive(Debug)]
pub struct Client {
    authority: String,
    token: Option<String>,
    timeout: Duration,
    pool: Mutex<Vec<TcpStream>>,
}

impl Client {
    /// `url` like `http://127.0.0.1:8765` (a trailing slash is fine). `https://` is refused (no TLS here).
    pub fn new(url: &str) -> Result<Self, TksError> {
        let rest = url.strip_prefix("http://").ok_or_else(|| {
            TksError::new(
                ErrorCode::InvalidRequest,
                "only http:// URLs are supported (no TLS in this client): use a loopback address or a tunnel",
            )
        })?;
        let authority = rest.trim_end_matches('/');
        if authority.is_empty() || authority.contains('/') || !authority.contains(':') {
            return Err(TksError::new(
                ErrorCode::InvalidRequest,
                "the URL must look like http://HOST:PORT",
            ));
        }
        Ok(Self {
            authority: authority.to_string(),
            token: None,
            timeout: Duration::from_secs(120),
            pool: Mutex::new(Vec::new()),
        })
    }

    /// Send `Authorization: Bearer <token>` with every call.
    #[must_use]
    pub fn with_token(mut self, token: impl Into<String>) -> Self {
        self.token = Some(token.into()).filter(|t| !t.is_empty());
        self
    }

    /// Connect, read and write timeout of one call (default 120 s).
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    fn connect(&self) -> Result<TcpStream, TksError> {
        let addrs = self
            .authority
            .to_socket_addrs()
            .map_err(|e| TksError::transport(format!("cannot resolve the server address: {}", e.kind())))?;
        let mut last = None;
        for a in addrs {
            match TcpStream::connect_timeout(&a, self.timeout) {
                Ok(s) => {
                    let _ = s.set_nodelay(true);
                    let _ = s.set_read_timeout(Some(self.timeout));
                    let _ = s.set_write_timeout(Some(self.timeout));
                    return Ok(s);
                }
                Err(e) => last = Some(e.kind()),
            }
        }
        Err(TksError::transport(format!(
            "cannot connect to the Level-1 server: {}",
            last.map_or_else(|| "no address".to_string(), |k| k.to_string())
        )))
    }

    fn take(&self) -> (Option<TcpStream>, bool) {
        match self.pool.lock().ok().and_then(|mut p| p.pop()) {
            Some(s) => (Some(s), true),
            None => (None, false),
        }
    }

    fn give_back(&self, s: TcpStream) {
        if let Ok(mut p) = self.pool.lock()
            && p.len() < 16
        {
            p.push(s);
        }
    }
}

/// What came back: status, body, and whether the connection may be reused.
struct Reply {
    status: u16,
    body: Vec<u8>,
    keep: bool,
}

/// `Err(true)`: the connection was closed before any byte of the answer (safe to retry on a new one).
fn exchange(s: &mut TcpStream, head: &[u8], body: &[u8]) -> Result<Reply, (TksError, bool)> {
    let io = |e: &std::io::Error| TksError::transport(format!("talking to the Level-1 server: {}", e.kind()));
    s.write_all(head).map_err(|e| (io(&e), true))?;
    s.write_all(body).map_err(|e| (io(&e), true))?;
    let mut buf: Vec<u8> = Vec::with_capacity(4096);
    let mut chunk = [0u8; 8192];
    loop {
        let mut headers = [httparse::EMPTY_HEADER; 32];
        let mut resp = httparse::Response::new(&mut headers);
        match resp.parse(&buf) {
            Ok(httparse::Status::Complete(n)) => {
                let status = resp.code.unwrap_or(500);
                let mut len = 0usize;
                let mut keep = resp.version == Some(1);
                for h in resp.headers.iter() {
                    if h.name.eq_ignore_ascii_case("content-length") {
                        len = std::str::from_utf8(h.value)
                            .ok()
                            .and_then(|v| v.trim().parse().ok())
                            .unwrap_or(0);
                    } else if h.name.eq_ignore_ascii_case("connection") {
                        keep = !String::from_utf8_lossy(h.value)
                            .to_ascii_lowercase()
                            .contains("close");
                    } else if h.name.eq_ignore_ascii_case("transfer-encoding") {
                        return Err((
                            TksError::transport(
                                "the server sent a chunked body, which this client does not read",
                            ),
                            false,
                        ));
                    }
                }
                if len > MAX_RESPONSE {
                    return Err((TksError::transport("the answer is larger than 8 MiB"), false));
                }
                let mut body: Vec<u8> = buf[n..].to_vec();
                while body.len() < len {
                    let r = s.read(&mut chunk).map_err(|e| (io(&e), false))?;
                    if r == 0 {
                        return Err((
                            TksError::transport("the connection closed in the middle of the answer"),
                            false,
                        ));
                    }
                    body.extend_from_slice(&chunk[..r]);
                }
                body.truncate(len);
                return Ok(Reply { status, body, keep });
            }
            Ok(httparse::Status::Partial) => {}
            Err(_) => {
                return Err((
                    TksError::transport("the server answered with something that is not HTTP"),
                    false,
                ));
            }
        }
        let r = s.read(&mut chunk).map_err(|e| (io(&e), buf.is_empty()))?;
        if r == 0 {
            return Err((
                TksError::transport("the connection closed before the answer"),
                buf.is_empty(),
            ));
        }
        buf.extend_from_slice(&chunk[..r]);
    }
}

impl Api for Client {
    fn call(&self, operation: &str, request: &Value) -> Result<Value, TksError> {
        if operation.is_empty()
            || !operation
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_')
        {
            return Err(TksError::new(
                ErrorCode::InvalidRequest,
                "an operation name is <group>.<verb>",
            ));
        }
        let body = if request.is_null() {
            b"{}".to_vec()
        } else {
            serde_json::to_vec(request).map_err(|e| {
                TksError::new(
                    ErrorCode::InvalidRequest,
                    format!("the request does not serialise: {e}"),
                )
            })?
        };
        let mut head = format!(
            "POST /v1/{operation} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nAccept: application/json\r\nContent-Length: {}\r\n",
            self.authority,
            body.len()
        );
        if let Some(t) = &self.token {
            head.push_str("Authorization: Bearer ");
            head.push_str(t);
            head.push_str("\r\n");
        }
        head.push_str("\r\n");
        let (pooled, reused) = self.take();
        let mut stream = match pooled {
            Some(s) => s,
            None => self.connect()?,
        };
        let reply = match exchange(&mut stream, head.as_bytes(), &body) {
            Ok(r) => r,
            Err((_, true)) if reused => {
                // a stale keep-alive connection: nothing reached the server's handler
                stream = self.connect()?;
                exchange(&mut stream, head.as_bytes(), &body).map_err(|(e, _)| e)?
            }
            Err((e, _)) => return Err(e),
        };
        if reply.keep {
            self.give_back(stream);
        }
        let payload: Value = tks_core::json::parse_slice(&reply.body).map_err(|_| {
            let mut e = TksError::transport(format!(
                "the server answered {} with a body that is not JSON",
                reply.status
            ));
            e.retryable = reply.status >= 500;
            e.http_status = Some(reply.status);
            e
        })?;
        if reply.status >= 400 {
            if payload.get("code").is_some() {
                return Err(TksError::from_envelope(&payload, Some(reply.status)));
            }
            let mut e = TksError::new(ErrorCode::Internal, format!("HTTP {}", reply.status));
            e.retryable = reply.status >= 500;
            e.http_status = Some(reply.status);
            return Err(e);
        }
        Ok(payload)
    }
}
