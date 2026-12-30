//! Shared helpers of the integration tests: a raw HTTP/1.1 client, a scripted backend, a running server.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::many_single_char_names,
    clippy::too_many_lines,
    dead_code
)]

use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;
use tks_core::ErrorCode;
use tks_http::{Config, Server, ShutdownHandle};
use tks_sdk::{Api, TksError};

pub struct Resp {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Resp {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|e| {
            panic!(
                "body is not JSON ({e}): {:?}",
                String::from_utf8_lossy(&self.body)
            )
        })
    }
}

/// A connection that remembers bytes read past the end of a response (pipelining).
pub struct Conn {
    pub s: TcpStream,
    pub buf: Vec<u8>,
}

impl std::ops::Deref for Conn {
    type Target = TcpStream;
    fn deref(&self) -> &TcpStream {
        &self.s
    }
}

impl std::ops::DerefMut for Conn {
    fn deref_mut(&mut self) -> &mut TcpStream {
        &mut self.s
    }
}

/// Read one response from the connection (by Content-Length).
pub fn read_response(c: &mut Conn) -> Option<Resp> {
    let Conn { s, buf } = c;
    let mut chunk = [0u8; 8192];
    loop {
        let mut headers = [httparse_empty(); 32];
        let mut resp = httparse::Response::new(&mut headers);
        if let Ok(httparse::Status::Complete(n)) = resp.parse(buf) {
            let status = resp.code.unwrap();
            let hs: Vec<(String, String)> = resp
                .headers
                .iter()
                .map(|h| (h.name.to_string(), String::from_utf8_lossy(h.value).into_owned()))
                .collect();
            let len: usize = hs
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
                .and_then(|(_, v)| v.parse().ok())
                .unwrap_or(0);
            let mut body = buf[n..].to_vec();
            while body.len() < len {
                let r = s.read(&mut chunk).unwrap_or(0);
                if r == 0 {
                    break;
                }
                body.extend_from_slice(&chunk[..r]);
            }
            let extra = body.split_off(len);
            buf.clear();
            buf.extend_from_slice(&extra);
            return Some(Resp {
                status,
                headers: hs,
                body,
            });
        }
        match s.read(&mut chunk) {
            Ok(0) | Err(_) => return None,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
}

fn httparse_empty() -> httparse::Header<'static> {
    httparse::EMPTY_HEADER
}

pub fn connect(addr: SocketAddr) -> Conn {
    let s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    Conn { s, buf: Vec::new() }
}

/// One request on a fresh connection.
pub fn raw(addr: SocketAddr, bytes: &[u8]) -> Resp {
    let mut s = connect(addr);
    s.write_all(bytes).unwrap();
    read_response(&mut s).expect("a response")
}

pub fn post(addr: SocketAddr, path: &str, body: &str, extra: &[(&str, &str)]) -> Resp {
    post_bytes(addr, path, body.as_bytes(), extra)
}

pub fn post_bytes(addr: SocketAddr, path: &str, body: &[u8], extra: &[(&str, &str)]) -> Resp {
    let mut head = format!("POST {path} HTTP/1.1\r\nContent-Length: {}\r\n", body.len());
    if !extra.iter().any(|(k, _)| k.eq_ignore_ascii_case("host")) {
        head.push_str("Host: 127.0.0.1\r\n");
    }
    if !extra.iter().any(|(k, _)| k.eq_ignore_ascii_case("content-type")) {
        head.push_str("Content-Type: application/json\r\n");
    }
    for (k, v) in extra {
        head.push_str(k);
        head.push_str(": ");
        head.push_str(v);
        head.push_str("\r\n");
    }
    head.push_str("Connection: close\r\n\r\n");
    let mut all = head.into_bytes();
    all.extend_from_slice(body);
    raw(addr, &all)
}

/// The `ms` of every `slow.sleep` call that has started (tests wait for theirs instead of guessing with a sleep).
pub static SLOW_STARTED: std::sync::Mutex<Vec<u64>> = std::sync::Mutex::new(Vec::new());

/// Wait (at most 10 s) until a `slow.sleep` call with this `ms` has started on the owner thread.
pub fn wait_slow_started(ms: u64) {
    let until = std::time::Instant::now() + Duration::from_secs(10);
    while std::time::Instant::now() < until {
        if SLOW_STARTED.lock().is_ok_and(|v| v.contains(&ms)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("slow.sleep {ms} never started");
}

/// A backend with scripted behaviour: `echo.say` returns its request, `err.code` fails with `code`, `slow.sleep` sleeps `ms`,
/// `big.make` returns a string of `n` bytes, `boom.panic` panics, `count.calls` returns the number of calls so far.
#[derive(Default)]
pub struct Script {
    pub calls: AtomicUsize,
}

impl Api for Script {
    fn call(&self, op: &str, req: &Value) -> Result<Value, TksError> {
        let n = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
        match op {
            "echo.say" => Ok(json!({"echo": req, "n": n})),
            "err.code" => {
                let code = req["code"].as_str().unwrap_or("INTERNAL");
                let mut e = TksError::new(
                    ErrorCode::parse(code).unwrap_or(ErrorCode::Internal),
                    "scripted failure",
                );
                e.retry_after_seconds = req["retry_after"].as_i64();
                Err(e)
            }
            "slow.sleep" => {
                if let Ok(mut v) = SLOW_STARTED.lock() {
                    v.push(req["ms"].as_u64().unwrap_or(0));
                }
                std::thread::sleep(Duration::from_millis(req["ms"].as_u64().unwrap_or(0)));
                Ok(json!({"slept": req["ms"], "n": n}))
            }
            "big.make" => {
                Ok(json!({"s": "x".repeat(usize::try_from(req["n"].as_u64().unwrap_or(0)).unwrap())}))
            }
            "boom.panic" => panic!("SECRET inside a scripted panic"),
            "count.calls" => Ok(json!({"n": n})),
            other => Err(TksError::new(
                ErrorCode::Unsupported,
                format!("operation {other:?} is not implemented by this server"),
            )),
        }
    }
}

pub struct Running {
    pub addr: SocketAddr,
    pub handle: ShutdownHandle,
    pub thread: Option<JoinHandle<usize>>,
}

impl Running {
    pub fn stop(mut self) -> usize {
        self.handle.shutdown();
        self.thread.take().map_or(0, |t| t.join().unwrap())
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.handle.shutdown();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

pub fn start(cfg: Config, api: Arc<dyn Api>) -> Running {
    let server = Server::bind(cfg, api).expect("bind");
    let addr = server.local_addr();
    let handle = server.shutdown_handle();
    let thread = std::thread::spawn(move || server.run());
    Running {
        addr,
        handle,
        thread: Some(thread),
    }
}

pub fn loopback_config() -> Config {
    Config {
        bind: "127.0.0.1:0".parse().unwrap(),
        grace: Duration::from_secs(5),
        ..Config::default()
    }
}
