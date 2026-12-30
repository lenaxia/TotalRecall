//! The input rules of `tks/http_server.py` as plain functions (`parse_strict_json`, `host_is_loopback`, `is_loopback`,
//! `is_json_media_type`), shared by the server and the conformance adapters.

use serde::de::{Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};

/// `serde_json`'s recursion limit (128) admits 127 nested arrays or objects; the reference counts the same.
pub const MAX_JSON_DEPTH: usize = 127;

/// Nesting deeper than [`MAX_JSON_DEPTH`], counted on the brackets outside strings.
fn too_deep(text: &str) -> bool {
    let (mut depth, mut in_str, mut esc) = (0usize, false, false);
    for c in text.chars() {
        if in_str {
            if esc {
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '"' {
                in_str = false;
            }
            continue;
        }
        match c {
            '"' => in_str = true,
            '[' | '{' => {
                depth += 1;
                if depth > MAX_JSON_DEPTH {
                    return true;
                }
            }
            ']' | '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    false
}

/// Why a request body is refused by [`parse_strict_json`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StrictJsonError {
    /// Not strict JSON (`JSON_PARSE`, 422).
    Parse,
    /// An object names the same key twice (`INVALID_REQUEST`, 400; DECISIONS QF-1). The reference kept the last value.
    DuplicateKey(String),
}

/// A request body as strict RFC 8259 JSON: whitespace only is `{}`; not UTF-8, a BOM, `NaN` / `Infinity`, a number beyond the float
/// range, an unpaired surrogate escape, trailing text and nesting deeper than 127 are [`StrictJsonError::Parse`]; an object with a
/// repeated key is [`StrictJsonError::DuplicateKey`] (QF-1).
///
/// # Errors
/// As above.
pub fn parse_strict_json(raw: &[u8]) -> Result<Value, StrictJsonError> {
    if raw
        .iter()
        .all(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c))
    {
        return Ok(Value::Object(Map::new()));
    }
    let text = std::str::from_utf8(raw).map_err(|_| StrictJsonError::Parse)?;
    if too_deep(text) {
        return Err(StrictJsonError::Parse);
    }
    let mut de = serde_json::Deserializer::from_str(text);
    let v = match NoDup::deserialize(&mut de).and_then(|v| de.end().map(|()| v.0)) {
        Ok(v) => v,
        Err(e) => {
            let m = e.to_string();
            return Err(m.strip_prefix(DUP_MARK).map_or(StrictJsonError::Parse, |rest| {
                StrictJsonError::DuplicateKey(
                    rest.rsplit_once(" at line ").map_or(rest, |(k, _)| k).to_string(),
                )
            }));
        }
    };
    if finite(&v) {
        Ok(v)
    } else {
        Err(StrictJsonError::Parse)
    }
}

const DUP_MARK: &str = "duplicate key: ";

/// A JSON value whose objects refuse a repeated key.
struct NoDup(Value);

impl<'de> Deserialize<'de> for NoDup {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(NoDupVisitor).map(NoDup)
    }
}

struct NoDupVisitor;

impl<'de> Visitor<'de> for NoDupVisitor {
    type Value = Value;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a JSON value")
    }
    fn visit_bool<E>(self, v: bool) -> Result<Value, E> {
        Ok(Value::Bool(v))
    }
    fn visit_i64<E>(self, v: i64) -> Result<Value, E> {
        Ok(Value::from(v))
    }
    fn visit_u64<E>(self, v: u64) -> Result<Value, E> {
        Ok(Value::from(v))
    }
    fn visit_f64<E>(self, v: f64) -> Result<Value, E> {
        Ok(serde_json::Number::from_f64(v).map_or(Value::Null, Value::Number))
    }
    fn visit_str<E>(self, v: &str) -> Result<Value, E> {
        Ok(Value::String(v.to_string()))
    }
    fn visit_string<E>(self, v: String) -> Result<Value, E> {
        Ok(Value::String(v))
    }
    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut out = Vec::new();
        while let Some(NoDup(v)) = seq.next_element()? {
            out.push(v);
        }
        Ok(Value::Array(out))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut out = Map::new();
        while let Some(k) = map.next_key::<String>()? {
            let NoDup(v) = map.next_value()?;
            if out.contains_key(&k) {
                return Err(serde::de::Error::custom(format!("{DUP_MARK}{k}")));
            }
            out.insert(k, v);
        }
        Ok(Value::Object(out))
    }
}

fn finite(v: &Value) -> bool {
    match v {
        Value::Number(n) => n.as_f64().is_some_and(f64::is_finite),
        Value::Array(a) => a.iter().all(finite),
        Value::Object(o) => o.values().all(finite),
        _ => true,
    }
}

/// Is a `Host` header a loopback name (`localhost`, `127.0.0.1:7437`, `[::1]:7437`)?
#[must_use]
pub fn host_is_loopback(host: &str) -> bool {
    let name = if let Some(rest) = host.strip_prefix('[') {
        rest.split(']').next().unwrap_or_default()
    } else {
        host.rsplit_once(':').map_or(host, |(n, _)| n)
    };
    name.eq_ignore_ascii_case("localhost")
        || name
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.to_canonical().is_loopback())
}

/// `http_server.is_loopback(host)`: a bind address (no port, no brackets) that is loopback.
#[must_use]
pub fn is_loopback(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "::1" | "localhost")
        || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// `application/json`, `application/json; charset=utf-8`, `application/problem+json`.
#[must_use]
pub fn is_json_media_type(value: &str) -> bool {
    let essence = value
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    essence == "application/json" || (essence.starts_with("application/") && essence.ends_with("+json"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn strict_json() {
        assert_eq!(parse_strict_json(b"  "), Ok(json!({})));
        assert_eq!(
            parse_strict_json(b"{\"a\": 1, \"a\": 2}"),
            Err(StrictJsonError::DuplicateKey("a".into()))
        );
        assert_eq!(
            parse_strict_json(b"{\"x\": [{\"b\": 1, \"b\": 2}]}"),
            Err(StrictJsonError::DuplicateKey("b".into()))
        );
        assert_eq!(
            parse_strict_json(b"{\"a\": {\"a\": 1}}"),
            Ok(json!({"a": {"a": 1}}))
        );
        for bad in [
            &b"{\"a\": NaN}"[..],
            b"{\"a\": 1e400}",
            b"\xef\xbb\xbf{}",
            b"\"\\ud800\"",
            b"{\"a\": 1} x",
            b"\x7b\x22\xa2\x22",
        ] {
            assert_eq!(parse_strict_json(bad), Err(StrictJsonError::Parse), "{bad:?}");
        }
        assert!(parse_strict_json(format!("{}{}", "[".repeat(127), "]".repeat(127)).as_bytes()).is_ok());
        assert!(parse_strict_json(format!("{}{}", "[".repeat(128), "]".repeat(128)).as_bytes()).is_err());
    }
}
