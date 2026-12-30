//! HTTP/1.1 plumbing: status lines, the date header, request heads.

use std::time::{SystemTime, UNIX_EPOCH};

/// The reason phrase of the statuses this server sends (the codes of `spec/errors.json` plus 100 and 200).
pub(crate) fn reason(status: u16) -> &'static str {
    match status {
        100 => "Continue",
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        413 => "Payload Too Large",
        422 => "Unprocessable Content",
        423 => "Locked",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        503 => "Service Unavailable",
        _ => "Status",
    }
}

/// `Sun, 06 Nov 1994 08:49:37 GMT` for the current second.
pub(crate) fn http_date() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    fmt_date(secs)
}

pub(crate) fn fmt_date(secs: u64) -> String {
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let days = secs / 86_400;
    let rem = secs % 86_400;
    // civil from days (Howard Hinnant)
    let z = i64::try_from(days).unwrap_or(0) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{}, {:02} {} {:04} {:02}:{:02}:{:02} GMT",
        DAYS[usize::try_from(days % 7).unwrap_or(0)],
        d,
        MONTHS[usize::try_from(m - 1).unwrap_or(0)],
        y,
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// How the request announces its body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BodyLen {
    /// no header (a body of zero bytes) or a valid `Content-Length`
    Len(usize),
    /// a `Content-Length` that is not a non-negative integer
    Bad,
    /// `Transfer-Encoding` is present (chunked bodies are not read)
    Chunked,
}

/// The parts of a request head the server looks at.
#[derive(Debug)]
pub(crate) struct Head {
    pub method: String,
    pub path: String,
    pub body: BodyLen,
    pub content_type: Option<String>,
    pub host: Option<String>,
    pub authorization: Option<Vec<u8>>,
    pub expect_continue: bool,
    pub close: bool,
    pub len: usize,
}

pub(crate) enum Parsed {
    Complete(Head),
    Partial,
    Invalid,
}

pub(crate) fn parse_head(buf: &[u8]) -> Parsed {
    let mut headers = [httparse::EMPTY_HEADER; 64];
    let mut req = httparse::Request::new(&mut headers);
    match req.parse(buf) {
        Ok(httparse::Status::Complete(len)) => {
            let http10 = req.version == Some(0);
            let mut head = Head {
                method: req.method.unwrap_or_default().to_string(),
                path: req.path.unwrap_or_default().to_string(),
                body: BodyLen::Len(0),
                content_type: None,
                host: None,
                authorization: None,
                expect_continue: false,
                close: http10,
                len,
            };
            let mut saw_cl = false;
            for h in req.headers.iter() {
                let n = h.name.to_ascii_lowercase();
                match n.as_str() {
                    "content-length" => {
                        let ok = !h.value.is_empty()
                            && h.value.len() <= 12
                            && h.value.iter().all(u8::is_ascii_digit);
                        let v: Option<usize> = ok
                            .then(|| std::str::from_utf8(h.value).ok().and_then(|s| s.parse().ok()))
                            .flatten();
                        match (v, saw_cl, head.body) {
                            (Some(n), false, _) => head.body = BodyLen::Len(n),
                            (Some(n), true, BodyLen::Len(m)) if n == m => {}
                            _ => head.body = BodyLen::Bad,
                        }
                        saw_cl = true;
                    }
                    "transfer-encoding" => head.body = BodyLen::Chunked,
                    "content-type" if head.content_type.is_none() => {
                        head.content_type = Some(String::from_utf8_lossy(h.value).into_owned());
                    }
                    "host" if head.host.is_none() => {
                        head.host = Some(String::from_utf8_lossy(h.value).trim().to_string());
                    }
                    "authorization" if head.authorization.is_none() => {
                        head.authorization = Some(h.value.to_vec());
                    }
                    "expect" => {
                        head.expect_continue = String::from_utf8_lossy(h.value)
                            .trim()
                            .eq_ignore_ascii_case("100-continue");
                    }
                    "connection" => {
                        let v = String::from_utf8_lossy(h.value).to_ascii_lowercase();
                        if v.contains("close") {
                            head.close = true;
                        } else if v.contains("keep-alive") {
                            head.close = false;
                        }
                    }
                    _ => {}
                }
            }
            Parsed::Complete(head)
        }
        Ok(httparse::Status::Partial) => Parsed::Partial,
        Err(_) => Parsed::Invalid,
    }
}

pub(crate) use crate::rules::{host_is_loopback, is_json_media_type};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_matches_the_rfc_example() {
        assert_eq!(fmt_date(784_111_777), "Sun, 06 Nov 1994 08:49:37 GMT");
        assert_eq!(fmt_date(0), "Thu, 01 Jan 1970 00:00:00 GMT");
        assert_eq!(fmt_date(951_782_400), "Tue, 29 Feb 2000 00:00:00 GMT");
    }

    #[test]
    fn heads_are_read() {
        let raw = b"POST /v1/a.b HTTP/1.1\r\nHost: x\r\ncontent-length: 5\r\nContent-Type: application/json\r\nAuthorization: Bearer t\r\n\r\nhello";
        let Parsed::Complete(h) = parse_head(raw) else {
            panic!("complete")
        };
        assert_eq!(
            (h.method.as_str(), h.path.as_str(), h.body),
            ("POST", "/v1/a.b", BodyLen::Len(5))
        );
        assert_eq!(h.authorization.as_deref(), Some(&b"Bearer t"[..]));
        assert_eq!(h.len, raw.len() - 5);
        assert!(!h.close);
        let Parsed::Complete(h) = parse_head(b"POST / HTTP/1.1\r\nContent-Length: -3\r\n\r\n") else {
            panic!()
        };
        assert_eq!(h.body, BodyLen::Bad);
        let Parsed::Complete(h) =
            parse_head(b"POST / HTTP/1.1\r\nContent-Length: 3\r\nContent-Length: 4\r\n\r\n")
        else {
            panic!()
        };
        assert_eq!(h.body, BodyLen::Bad);
        let Parsed::Complete(h) = parse_head(b"POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n") else {
            panic!()
        };
        assert_eq!(h.body, BodyLen::Chunked);
        assert!(matches!(parse_head(b"POST / HTTP/1.1\r\nHost"), Parsed::Partial));
        assert!(matches!(parse_head(b"\x00\x01\r\n\r\n"), Parsed::Invalid));
    }

    #[test]
    fn loopback_hosts() {
        for ok in [
            "localhost",
            "LOCALHOST:7437",
            "127.0.0.1",
            "127.0.0.1:80",
            "[::1]:7437",
            "[::1]",
            "127.1.2.3:9",
        ] {
            assert!(host_is_loopback(ok), "{ok}");
        }
        for bad in [
            "evil.example",
            "evil.example:80",
            "10.0.0.1:7437",
            "localhost.evil.example",
            "[2001:db8::1]:80",
            "",
        ] {
            assert!(!host_is_loopback(bad), "{bad}");
        }
    }

    #[test]
    fn json_media_types() {
        assert!(is_json_media_type("application/json"));
        assert!(is_json_media_type("Application/JSON; charset=utf-8"));
        assert!(is_json_media_type("application/problem+json"));
        assert!(!is_json_media_type("text/plain"));
        assert!(!is_json_media_type("application/x-www-form-urlencoded"));
    }
}
