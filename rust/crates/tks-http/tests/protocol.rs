//! Protocol behaviour of the server over a scripted backend: statuses, the error table, limits, auth, framing, timeouts, shutdown.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::many_single_char_names,
    clippy::too_many_lines,
    dead_code
)]

mod support;

use serde_json::{Value, json};
use std::io::{Read, Write};
use std::sync::Arc;
use std::time::{Duration, Instant};
use support::{Script, connect, loopback_config, post, post_bytes, raw, read_response, start};
use tks_http::{Config, MAX_REQUEST_BYTES, Owner, Server, StartError};
use tks_sdk::Api;

fn script() -> Arc<dyn Api> {
    Arc::new(Script::default())
}

const ENVELOPE_KEYS: [&str; 7] = [
    "code",
    "message",
    "retryable",
    "retry_after_seconds",
    "issues",
    "docs",
    "details",
];

#[test]
fn a_roundtrip_has_the_headers_of_the_contract() {
    let s = start(loopback_config(), script());
    let r = post(s.addr, "/v1/echo.say", r#"{"a":1,"é":"ü"}"#, &[]);
    assert_eq!(r.status, 200);
    assert_eq!(r.json()["echo"], json!({"a": 1, "é": "ü"}));
    assert_eq!(r.header("Cache-Control"), Some("no-store"));
    assert_eq!(r.header("Content-Type"), Some("application/json; charset=utf-8"));
    assert!(r.header("Access-Control-Allow-Origin").is_none(), "no CORS");
    assert!(r.header("Date").is_some_and(|d| d.ends_with(" GMT")));
    assert_eq!(
        r.header("Content-Length").map(|v| v.parse::<usize>().unwrap()),
        Some(r.body.len())
    );
    // an empty body is {} and the response keeps key order
    let r = post(s.addr, "/v1/echo.say", "", &[]);
    assert_eq!(r.json()["echo"], json!({}));
    let r = post(s.addr, "/v1/echo.say", " \t\r\n", &[]);
    assert_eq!(r.json()["echo"], json!({}));
    let r = post(s.addr, "/v1/echo.say", r#"{"z":1,"a":2,"m":3}"#, &[]);
    assert_eq!(
        String::from_utf8_lossy(&r.body),
        r#"{"echo":{"z":1,"a":2,"m":3},"n":4}"#
    );
}

#[test]
fn every_code_of_the_registry_maps_to_its_status() {
    let registry: Value = serde_json::from_str(include_str!("../../../../spec/errors.json")).unwrap();
    let s = start(loopback_config(), script());
    let mut checked = 0;
    for e in registry["errors"].as_array().unwrap() {
        let code = e["code"].as_str().unwrap();
        if tks_core::ErrorCode::parse(code).is_none() {
            continue; // an issue code that is not an operation error in this build
        }
        let r = post(s.addr, "/v1/err.code", &json!({"code": code}).to_string(), &[]);
        let env = r.json();
        // D26: an issue-only code (registry status 200) is never sent as a successful envelope: 422
        let want = e["http_status"].as_u64().unwrap();
        assert_eq!(u64::from(r.status), if want < 400 { 422 } else { want }, "{code}");
        assert_eq!(env["code"], json!(code));
        assert_eq!(env["retryable"], e["retryable"], "{code}");
        let keys: Vec<&str> = env.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ENVELOPE_KEYS, "{code}");
        checked += 1;
    }
    assert!(checked >= 60, "checked {checked}");
    // Retry-After rides along
    let r = post(
        s.addr,
        "/v1/err.code",
        r#"{"code":"RATE_LIMITED","retry_after":7}"#,
        &[],
    );
    assert_eq!((r.status, r.header("Retry-After")), (429, Some("7")));
    assert_eq!(r.json()["retry_after_seconds"], json!(7));
}

#[test]
fn the_codes_of_the_status_table_exist_in_the_registry_exactly() {
    // the build's table (tks-core) and spec/errors.json have the same codes, statuses and retry flags
    let registry: Value = serde_json::from_str(include_str!("../../../../spec/errors.json")).unwrap();
    for e in registry["errors"].as_array().unwrap() {
        let code = e["code"].as_str().unwrap();
        if let Some(c) = tks_core::ErrorCode::parse(code) {
            assert_eq!(
                u64::from(c.http_status()),
                e["http_status"].as_u64().unwrap(),
                "{code}"
            );
            assert_eq!(c.retryable(), e["retryable"].as_bool().unwrap(), "{code}");
        }
    }
}

#[test]
fn bad_bodies_are_reported_as_the_spec_says() {
    let s = start(loopback_config(), script());
    for body in [
        "{not json",
        "[1,2",
        "'single'",
        "{\"a\":NaN}",
        "{\"a\":1,}",
        "\u{feff}{}",
    ] {
        let r = post(s.addr, "/v1/echo.say", body, &[]);
        assert_eq!(
            (r.status, r.json()["code"].clone()),
            (422, json!("JSON_PARSE")),
            "{body:?}"
        );
    }
    let r = post_bytes(s.addr, "/v1/echo.say", b"{\"a\":\"\xff\xfe\"}", &[]);
    assert_eq!((r.status, r.json()["code"].clone()), (422, json!("JSON_PARSE")));
    // valid JSON that is not an object reaches the backend (the dispatcher rejects it there)
    let r = post(s.addr, "/v1/echo.say", "[1,2]", &[]);
    assert_eq!((r.status, r.json()["echo"].clone()), (200, json!([1, 2])));
    // wrong content type, with and without a body
    for ct in [
        "text/plain",
        "application/x-www-form-urlencoded",
        "multipart/form-data; boundary=x",
    ] {
        let r = post(s.addr, "/v1/echo.say", "{}", &[("Content-Type", ct)]);
        assert_eq!(
            (r.status, r.json()["code"].clone()),
            (400, json!("INVALID_REQUEST")),
            "{ct}"
        );
    }
    for ct in [
        "application/json",
        "application/json; charset=utf-8",
        "application/vnd.tks+json",
    ] {
        assert_eq!(
            post(s.addr, "/v1/echo.say", "{}", &[("Content-Type", ct)]).status,
            200,
            "{ct}"
        );
    }
    // no Content-Type at all is fine
    let r = raw(
        s.addr,
        b"POST /v1/echo.say HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
    );
    assert_eq!(r.status, 200);
}

#[test]
fn routing_and_methods() {
    let s = start(loopback_config(), script());
    let r = post(s.addr, "/v1/no.such_op", "{}", &[]);
    assert_eq!((r.status, r.json()["code"].clone()), (501, json!("UNSUPPORTED")));
    let r = post(s.addr, "/other/path", "{}", &[]);
    assert_eq!((r.status, r.json()["code"].clone()), (404, json!("NOT_FOUND")));
    let r = post(s.addr, "/v1/echo.say?x=1", "{}", &[]);
    assert_eq!(r.status, 200, "a query string is ignored");
    for method in ["GET", "PUT", "DELETE", "PATCH", "OPTIONS", "HEAD"] {
        let req = format!("{method} /v1/echo.say HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
        let r = raw(s.addr, req.as_bytes());
        assert_eq!(r.status, 400, "{method}");
        if method != "HEAD" {
            assert_eq!(r.json()["code"], json!("INVALID_REQUEST"));
        }
    }
    let r = raw(
        s.addr,
        b"GET /healthz HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
    );
    assert_eq!((r.status, r.json()), (200, json!({"ok": true})));
}

#[test]
fn the_body_limit_is_two_mebibytes() {
    let s = start(loopback_config(), script());
    // exactly at the limit: a body of 2 MiB that is JSON
    let filler = "a".repeat(MAX_REQUEST_BYTES - 10);
    let body = format!("{{\"k\":\"{filler}\"}}");
    assert!(body.len() <= MAX_REQUEST_BYTES);
    // the response is the echo (over 2 MiB but under 4 MiB)
    assert_eq!(post(s.addr, "/v1/echo.say", &body, &[]).status, 200);
    // one byte over, and far over: TOO_LARGE, and the server is still fine afterwards
    for n in [MAX_REQUEST_BYTES + 1, 5 * 1024 * 1024] {
        let r = post_bytes(s.addr, "/v1/echo.say", &vec![b' '; n], &[]);
        assert_eq!(
            (r.status, r.json()["code"].clone()),
            (413, json!("TOO_LARGE")),
            "{n}"
        );
    }
    assert_eq!(post(s.addr, "/v1/echo.say", "{}", &[]).status, 200);
    // a response over 4 MiB is TOO_LARGE as well
    let r = post(s.addr, "/v1/big.make", r#"{"n":4300000}"#, &[]);
    assert_eq!((r.status, r.json()["code"].clone()), (413, json!("TOO_LARGE")));
    assert_eq!(post(s.addr, "/v1/big.make", r#"{"n":1000000}"#, &[]).status, 200);
}

#[test]
fn bearer_token() {
    let cfg = Config {
        token: Some("s3cret-token".into()),
        ..loopback_config()
    };
    let s = start(cfg, script());
    let missing = post(s.addr, "/v1/echo.say", "{}", &[]);
    assert_eq!(
        (missing.status, missing.json()["code"].clone()),
        (401, json!("UNAUTHENTICATED"))
    );
    for bad in [
        "Bearer wrong",
        "Bearer s3cret-token-x",
        "Bearer s3cret-toke",
        "bearer s3cret-token",
        "Basic czNjcmV0LXRva2Vu",
        "Bearer",
        "s3cret-token",
    ] {
        let r = post(s.addr, "/v1/echo.say", "{}", &[("Authorization", bad)]);
        assert_eq!(r.status, 401, "{bad}");
        let text = String::from_utf8_lossy(&r.body).into_owned();
        assert!(!text.contains("s3cret"), "the token must not appear in an answer");
    }
    assert_eq!(
        post(
            s.addr,
            "/v1/echo.say",
            "{}",
            &[("Authorization", "Bearer s3cret-token")]
        )
        .status,
        200
    );
    assert_eq!(
        post(
            s.addr,
            "/v1/echo.say",
            "{}",
            &[("Authorization", "Bearer   s3cret-token  ")]
        )
        .status,
        200
    );
    // the health check stays open, and an unauthenticated call never reaches the backend
    let r = raw(
        s.addr,
        b"GET /healthz HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
    );
    assert_eq!(r.status, 200);
    let r = post(
        s.addr,
        "/v1/count.calls",
        "{}",
        &[("Authorization", "Bearer s3cret-token")],
    );
    assert_eq!(
        r.json()["n"],
        json!(3),
        "only the two authorised echo calls and this one ran"
    );
}

#[test]
fn refuses_to_start_beyond_loopback_without_the_flag_and_a_token() {
    let mk = |bind: &str, allow: bool, token: Option<&str>| Config {
        bind: bind.parse().unwrap(),
        allow_non_loopback: allow,
        token: token.map(str::to_string),
        ..Config::default()
    };
    for bind in ["0.0.0.0:0", "192.0.2.1:0", "[::]:0"] {
        let e = Server::bind(mk(bind, false, None), script()).unwrap_err();
        assert!(matches!(e, StartError::NonLoopbackNotAllowed(_)), "{bind}: {e}");
        assert!(e.to_string().contains("loopback"));
        let e = Server::bind(mk(bind, false, Some("t")), script()).unwrap_err();
        assert!(matches!(e, StartError::NonLoopbackNotAllowed(_)), "{bind}: {e}");
        let e = Server::bind(mk(bind, true, None), script()).unwrap_err();
        assert!(matches!(e, StartError::NonLoopbackNeedsToken(_)), "{bind}: {e}");
        assert!(e.to_string().contains("bearer token"));
        let e = Server::bind(mk(bind, true, Some("")), script()).unwrap_err();
        assert!(
            matches!(e, StartError::NonLoopbackNeedsToken(_)),
            "empty token is no token: {e}"
        );
    }
    // loopback needs neither; the flag plus a token allows a wildcard bind
    assert!(Server::bind(mk("127.0.0.1:0", false, None), script()).is_ok());
    assert!(
        Server::bind(mk("[::1]:0", false, None), script()).is_ok()
            || std::net::TcpListener::bind("[::1]:0").is_err()
    );
    let s = Server::bind(mk("0.0.0.0:0", true, Some("tok")), script()).unwrap();
    let h = s.shutdown_handle();
    let a = s.local_addr();
    let t = std::thread::spawn(move || s.run());
    let r = post(
        format!("127.0.0.1:{}", a.port()).parse().unwrap(),
        "/v1/echo.say",
        "{}",
        &[("Authorization", "Bearer tok")],
    );
    assert_eq!(r.status, 200);
    h.shutdown();
    t.join().unwrap();
}

#[test]
fn a_foreign_host_header_is_refused_without_a_token() {
    let s = start(loopback_config(), script());
    let r = post(s.addr, "/v1/echo.say", "{}", &[("Host", "evil.example:7437")]);
    assert_eq!((r.status, r.json()["code"].clone()), (403, json!("FORBIDDEN")));
    assert_eq!(
        post(s.addr, "/v1/echo.say", "{}", &[("Host", "localhost:7437")]).status,
        200
    );
    let s = start(
        Config {
            token: Some("t".into()),
            ..loopback_config()
        },
        script(),
    );
    let r = post(
        s.addr,
        "/v1/echo.say",
        "{}",
        &[("Host", "proxy.example"), ("Authorization", "Bearer t")],
    );
    assert_eq!(r.status, 200, "with a token the Host header does not matter");
}

#[test]
fn rate_limit_per_minute() {
    let s = start(
        Config {
            rate_limit_per_minute: 3,
            ..loopback_config()
        },
        script(),
    );
    let codes: Vec<u16> = (0..5)
        .map(|_| post(s.addr, "/v1/echo.say", "{}", &[]).status)
        .collect();
    assert_eq!(codes, [200, 200, 200, 429, 429]);
    let r = post(s.addr, "/v1/echo.say", "{}", &[]);
    assert_eq!(
        (r.json()["code"].clone(), r.header("Retry-After")),
        (json!("RATE_LIMITED"), Some("5"))
    );
    assert_eq!(r.json()["retryable"], json!(true));
}

#[test]
fn framing_keep_alive_pipelining_and_continue() {
    let s = start(loopback_config(), script());
    // two requests on one connection, then a third in one write (pipelined)
    let mut c = connect(s.addr);
    let one = b"POST /v1/echo.say HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: 7\r\n\r\n{\"a\":1}";
    c.write_all(one).unwrap();
    assert_eq!(read_response(&mut c).unwrap().json()["echo"], json!({"a": 1}));
    c.write_all(one).unwrap();
    assert_eq!(read_response(&mut c).unwrap().json()["n"], json!(2));
    let mut two = one.to_vec();
    two.extend_from_slice(one);
    c.write_all(&two).unwrap();
    assert_eq!(read_response(&mut c).unwrap().json()["n"], json!(3));
    assert_eq!(read_response(&mut c).unwrap().json()["n"], json!(4));
    // a body split over several writes
    let mut c = connect(s.addr);
    c.write_all(b"POST /v1/echo.say HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 7\r\n\r\n{\"a")
        .unwrap();
    std::thread::sleep(Duration::from_millis(80));
    c.write_all(b"\":1}").unwrap();
    assert_eq!(read_response(&mut c).unwrap().status, 200);
    // Expect: 100-continue
    let mut c = connect(s.addr);
    c.write_all(
        b"POST /v1/echo.say HTTP/1.1\r\nHost: 127.0.0.1\r\nExpect: 100-continue\r\nContent-Length: 2\r\n\r\n",
    )
    .unwrap();
    let mut buf = [0u8; 64];
    let n = c.read(&mut buf).unwrap();
    assert!(buf[..n].starts_with(b"HTTP/1.1 100 Continue\r\n"));
    c.write_all(b"{}").unwrap();
    assert_eq!(read_response(&mut c).unwrap().status, 200);
    // HTTP/1.0 and Connection: close end the connection
    let mut c = connect(s.addr);
    c.write_all(b"POST /v1/echo.say HTTP/1.0\r\nContent-Length: 2\r\n\r\n{}")
        .unwrap();
    assert_eq!(read_response(&mut c).unwrap().status, 200);
    let mut rest = Vec::new();
    c.read_to_end(&mut rest).unwrap();
    assert_eq!(rest, Vec::<u8>::new());
}

#[test]
fn malformed_framing_is_refused_and_the_server_goes_on() {
    let s = start(loopback_config(), script());
    let cases: [(&str, &[u8]); 6] = [
        ("chunked", b"POST /v1/echo.say HTTP/1.1\r\nHost: 127.0.0.1\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n{}\r\n0\r\n\r\n"),
        ("negative length", b"POST /v1/echo.say HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: -5\r\n\r\n{}"),
        ("word length", b"POST /v1/echo.say HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: abc\r\n\r\n{}"),
        ("two lengths", b"POST /v1/echo.say HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 2\r\nContent-Length: 3\r\n\r\n{}"),
        ("garbage", b"\x16\x03\x01\x02\x00\x01\x00\x01\xfc\x03\x03\r\n\r\n"),
        ("bad version", b"POST /v1/echo.say HTTP/9.9\r\nHost: 127.0.0.1\r\n\r\n"),
    ];
    for (name, bytes) in cases {
        let r = raw(s.addr, bytes);
        assert_eq!(r.status, 400, "{name}");
        assert_eq!(r.json()["code"], json!("INVALID_REQUEST"), "{name}");
        assert_eq!(r.header("Connection"), Some("close"), "{name}");
    }
    // a head larger than 32 KiB
    let mut big = b"POST /v1/echo.say HTTP/1.1\r\nHost: 127.0.0.1\r\nX-Pad: ".to_vec();
    big.extend(std::iter::repeat_n(b'a', 40_000));
    big.extend_from_slice(b"\r\n\r\n");
    assert_eq!(raw(s.addr, &big).status, 400);
    assert_eq!(post(s.addr, "/v1/echo.say", "{}", &[]).status, 200);
}

#[test]
fn a_slow_client_is_cut_off() {
    let cfg = Config {
        read_timeout: Duration::from_millis(400),
        idle_timeout: Duration::from_millis(500),
        ..loopback_config()
    };
    let s = start(cfg, script());
    // a head that never ends
    let mut c = connect(s.addr);
    c.write_all(b"POST /v1/echo.say HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Le")
        .unwrap();
    let t = Instant::now();
    let r = read_response(&mut c).expect("an answer to the stalled head");
    assert_eq!(r.status, 400);
    assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
    // a body that stops halfway
    let mut c = connect(s.addr);
    c.write_all(b"POST /v1/echo.say HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 100\r\n\r\n{\"a\":")
        .unwrap();
    let r = read_response(&mut c).expect("an answer to the stalled body");
    assert_eq!(
        (r.status, r.json()["code"].clone()),
        (400, json!("INVALID_REQUEST"))
    );
    // a drip feed does not extend the deadline
    let mut c = connect(s.addr);
    let t = Instant::now();
    for b in b"POST /v1/echo.say HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 2\r\n\r\n{}" {
        if c.write_all(&[*b]).is_err() {
            break;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    let r = read_response(&mut c);
    assert!(t.elapsed() < Duration::from_secs(5));
    assert!(
        r.is_none_or(|r| r.status == 400),
        "a request that takes longer than the read timeout is refused"
    );
    // an idle keep-alive connection is closed by the server
    let mut c = connect(s.addr);
    c.write_all(b"POST /v1/echo.say HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 2\r\n\r\n{}")
        .unwrap();
    assert_eq!(read_response(&mut c).unwrap().status, 200);
    let mut rest = [0u8; 8];
    assert_eq!(c.read(&mut rest).unwrap_or(0), 0, "closed after the idle timeout");
    // and the server serves on
    assert_eq!(post(s.addr, "/v1/echo.say", "{}", &[]).status, 200);
}

#[test]
fn too_many_connections_are_turned_away() {
    let s = start(
        Config {
            max_connections: 2,
            ..loopback_config()
        },
        script(),
    );
    let _a = connect(s.addr);
    let _b = connect(s.addr);
    std::thread::sleep(Duration::from_millis(100));
    let r = post(s.addr, "/v1/echo.say", "{}", &[]);
    assert_eq!((r.status, r.json()["code"].clone()), (429, json!("RATE_LIMITED")));
}

#[test]
fn shutdown_lets_a_running_request_finish() {
    let s = start(loopback_config(), script());
    let addr = s.addr;
    let t = std::thread::spawn(move || post(addr, "/v1/slow.sleep", r#"{"ms":600}"#, &[]));
    support::wait_slow_started(600);
    let started = Instant::now();
    let left = s.stop();
    let r = t.join().unwrap();
    assert_eq!((r.status, r.json()["slept"].clone()), (200, json!(600)));
    assert_eq!(left, 0);
    assert!(
        started.elapsed() >= Duration::from_millis(200),
        "waited for the running request"
    );
    assert!(std::net::TcpStream::connect(addr).is_err() || post_after_stop(addr));
}

/// After a shutdown the listener is closed; a connect may still succeed once on some systems but nothing answers.
fn post_after_stop(addr: std::net::SocketAddr) -> bool {
    let Ok(s) = std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(300)) else {
        return true;
    };
    s.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
    let mut c = support::Conn { s, buf: Vec::new() };
    let _ = c.write_all(b"GET /healthz HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
    read_response(&mut c).is_none()
}

#[test]
fn owner_thread_deadline_panic_and_order() {
    // a panic in a call is INTERNAL, leaks nothing, and the thread goes on
    let owner = Arc::new(Owner::spawn(|| Ok(Script::default()), Some(Duration::from_millis(300))).unwrap());
    let s = start(loopback_config(), owner.clone());
    let r = post(s.addr, "/v1/boom.panic", "{}", &[]);
    assert_eq!((r.status, r.json()["code"].clone()), (500, json!("INTERNAL")));
    assert!(!String::from_utf8_lossy(&r.body).contains("SECRET"));
    assert_eq!(post(s.addr, "/v1/count.calls", "{}", &[]).json()["n"], json!(2));
    // a call that outlives the deadline gets a retryable INTERNAL; the next call waits behind it and is skipped when it also times out
    let slow = std::thread::spawn({
        let addr = s.addr;
        move || post(addr, "/v1/slow.sleep", r#"{"ms":900}"#, &[])
    });
    support::wait_slow_started(900); // the queued call must reach the owner AFTER the slow one, whatever the load of the host
    let queued = post(s.addr, "/v1/count.calls", "{}", &[]);
    assert_eq!(queued.status, 500, "timed out while queued behind the slow call");
    let slow = slow.join().unwrap();
    assert_eq!(
        (slow.status, slow.json()["retryable"].clone()),
        (500, json!(true))
    );
    std::thread::sleep(Duration::from_millis(700));
    // the abandoned queued call never ran: calls so far = boom, count, slow, and this one
    assert_eq!(post(s.addr, "/v1/count.calls", "{}", &[]).json()["n"], json!(4));
    drop(s);
    owner.close();
    let after = Owner::spawn(
        || {
            Err::<Script, _>(tks_sdk::TksError::new(
                tks_core::ErrorCode::NotFound,
                "no workspace",
            ))
        },
        None,
    );
    assert_eq!(after.unwrap_err().code, "NOT_FOUND");
}

#[test]
fn many_clients_get_every_answer() {
    let s = start(loopback_config(), script());
    let addr = s.addr;
    let handles: Vec<_> = (0..8)
        .map(|t| {
            std::thread::spawn(move || {
                let mut c = connect(addr);
                for i in 0..200 {
                    let body = format!(r#"{{"t":{t},"i":{i}}}"#);
                    let req = format!(
                        "POST /v1/echo.say HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\n\r\n{body}",
                        body.len()
                    );
                    c.write_all(req.as_bytes()).unwrap();
                    let r = read_response(&mut c).unwrap();
                    let v: Value = r.json();
                    assert_eq!(
                        v["echo"],
                        json!({"t": t, "i": i}),
                        "answers stay with their request"
                    );
                }
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
    assert_eq!(
        post(s.addr, "/v1/count.calls", "{}", &[]).json()["n"],
        json!(1601)
    );
}
