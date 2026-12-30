//! A load generator for any `POST /v1/<op>` server (the Rust one or the Python reference): N client threads send the requests of a JSON file in
//! a loop for a number of seconds and report throughput and latency percentiles as one JSON line.
//!
//! ```text
//! cargo run --release -p tks-http --example loadgen -- --url http://127.0.0.1:7437 --requests reqs.json --clients 8 --seconds 5 [--warmup 1] [--mode keepalive|close] [--token T]
//! ```
//!
//! `reqs.json` is `[{"op": "facts.ask", "request": {...}}, ...]`; client `c` starts at request `c` and walks the list. `keepalive` reuses one
//! connection per client; `close` opens one per request (`Connection: close`). Every answer must be 200, else it counts as an error.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::single_match_else,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]

use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

fn arg(name: &str) -> Option<String> {
    let a: Vec<String> = std::env::args().collect();
    a.iter()
        .position(|x| x == name)
        .and_then(|i| a.get(i + 1))
        .cloned()
}

struct Conn {
    s: TcpStream,
    buf: Vec<u8>,
}

fn connect(addr: &str) -> std::io::Result<Conn> {
    let s = TcpStream::connect(addr)?;
    s.set_nodelay(true)?;
    s.set_read_timeout(Some(Duration::from_secs(120)))?;
    Ok(Conn { s, buf: Vec::new() })
}

/// One request; returns (status, connection may be reused).
fn exchange(
    c: &mut Conn,
    addr: &str,
    op: &str,
    body: &[u8],
    token: Option<&str>,
    close: bool,
) -> std::io::Result<(u16, bool)> {
    let mut head = format!(
        "POST /v1/{op} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n",
        body.len()
    );
    if let Some(t) = token {
        head.push_str("Authorization: Bearer ");
        head.push_str(t);
        head.push_str("\r\n");
    }
    if close {
        head.push_str("Connection: close\r\n");
    }
    head.push_str("\r\n");
    let mut out = head.into_bytes();
    out.extend_from_slice(body);
    c.s.write_all(&out)?;
    let mut chunk = [0u8; 16384];
    loop {
        if let Some(p) = c.buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let head_text = String::from_utf8_lossy(&c.buf[..p]).to_ascii_lowercase();
            let status: u16 = head_text
                .split_whitespace()
                .nth(1)
                .and_then(|x| x.parse().ok())
                .unwrap_or(0);
            let len: usize = head_text
                .lines()
                .find_map(|l| l.strip_prefix("content-length:"))
                .and_then(|v| v.trim().parse().ok())
                .unwrap_or(0);
            let total = p + 4 + len;
            while c.buf.len() < total {
                let n = c.s.read(&mut chunk)?;
                if n == 0 {
                    return Ok((status, false));
                }
                c.buf.extend_from_slice(&chunk[..n]);
            }
            c.buf.drain(..total);
            return Ok((status, !head_text.contains("connection: close")));
        }
        let n = c.s.read(&mut chunk)?;
        if n == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        c.buf.extend_from_slice(&chunk[..n]);
    }
}

fn main() {
    let url = arg("--url").expect("--url");
    let addr = url
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .to_string();
    let reqs: Vec<Value> = serde_json::from_str(
        &std::fs::read_to_string(arg("--requests").expect("--requests")).expect("read requests"),
    )
    .expect("json");
    let clients: usize = arg("--clients").map_or(1, |v| v.parse().expect("--clients"));
    let seconds: f64 = arg("--seconds").map_or(5.0, |v| v.parse().expect("--seconds"));
    let warmup: f64 = arg("--warmup").map_or(1.0, |v| v.parse().expect("--warmup"));
    let close = arg("--mode").is_some_and(|m| m == "close");
    let token = arg("--token");
    let prepared: Arc<Vec<(String, Vec<u8>)>> = Arc::new(
        reqs.iter()
            .map(|r| {
                (
                    r["op"].as_str().expect("op").to_string(),
                    serde_json::to_vec(&r["request"]).expect("request"),
                )
            })
            .collect(),
    );
    let stop = Arc::new(AtomicBool::new(false));
    let measuring = Arc::new(AtomicBool::new(false));
    let barrier = Arc::new(Barrier::new(clients + 1));
    let handles: Vec<_> = (0..clients)
        .map(|c| {
            let (prepared, stop, measuring, barrier, addr, token) = (
                prepared.clone(),
                stop.clone(),
                measuring.clone(),
                barrier.clone(),
                addr.clone(),
                token.clone(),
            );
            std::thread::spawn(move || {
                let mut lat: Vec<u32> = Vec::new();
                let mut errors = 0u64;
                let mut conn = connect(&addr).ok();
                barrier.wait();
                let mut i = c;
                while !stop.load(Ordering::Relaxed) {
                    let (op, body) = &prepared[i % prepared.len()];
                    i += 1;
                    if conn.is_none() {
                        conn = connect(&addr).ok();
                    }
                    let Some(cn) = conn.as_mut() else {
                        errors += 1;
                        std::thread::sleep(Duration::from_millis(10));
                        continue;
                    };
                    let t = Instant::now();
                    match exchange(cn, &addr, op, body, token.as_deref(), close) {
                        Ok((status, reuse)) => {
                            if measuring.load(Ordering::Relaxed) {
                                lat.push(u32::try_from(t.elapsed().as_micros()).unwrap_or(u32::MAX));
                                if status != 200 {
                                    errors += 1;
                                }
                            }
                            if !reuse || close {
                                conn = None;
                            }
                        }
                        Err(_) => {
                            errors += 1;
                            conn = None;
                        }
                    }
                }
                (lat, errors)
            })
        })
        .collect();
    barrier.wait();
    std::thread::sleep(Duration::from_secs_f64(warmup));
    measuring.store(true, Ordering::Relaxed);
    let t0 = Instant::now();
    std::thread::sleep(Duration::from_secs_f64(seconds));
    measuring.store(false, Ordering::Relaxed);
    let elapsed = t0.elapsed().as_secs_f64();
    stop.store(true, Ordering::Relaxed);
    let mut all: Vec<u32> = Vec::new();
    let mut errors = 0u64;
    for h in handles {
        let (l, e) = h.join().expect("client thread");
        all.extend(l);
        errors += e;
    }
    all.sort_unstable();
    let pct = |p: f64| -> f64 {
        if all.is_empty() {
            return 0.0;
        }
        let idx = ((all.len() as f64 - 1.0) * p).round() as usize;
        f64::from(all[idx]) / 1000.0
    };
    let n = all.len();
    println!(
        "{}",
        json!({"requests": n, "errors": errors, "seconds": (elapsed * 100.0).round() / 100.0, "rps": ((n as f64 / elapsed) * 10.0).round() / 10.0,
               "p50_ms": (pct(0.5) * 100.0).round() / 100.0, "p99_ms": (pct(0.99) * 100.0).round() / 100.0, "max_ms": f64::from(all.last().copied().unwrap_or(0)) / 1000.0,
               "clients": clients, "mode": if close { "close" } else { "keepalive" }})
    );
}
