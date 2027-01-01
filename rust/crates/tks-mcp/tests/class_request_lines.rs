#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // a test fails by panicking

//! D28 (WP16): the MCP server answers every request line. A line that does not parse is -32700, a JSON value that is not an object
//! (a batch array included) is -32600 with id null, an object without a string `method` is -32600, a line over the 2 MiB input limit
//! is `TOO_LARGE` and the next line is still served; a notification and a blank line get no answer. The recall text block is cut by
//! bytes against its byte budget, at a character boundary.

use serde_json::{Value, json};
use std::io::{BufRead, Read};
use std::sync::Arc;
use tks_mcp::{McpServer, Session};
use tks_sdk::{Api, TksError};

/// The input limit, written out so that this test also builds against a tree without `tks_mcp::MAX_LINE_BYTES`.
const LIMIT: usize = 2 * 1024 * 1024;
/// `tks_recall::PAGE_BYTES`, the recall text block's byte budget.
const RECALL_BUDGET: usize = 12_000;

struct Nothing;

impl Api for Nothing {
    fn call(&self, _op: &str, _req: &Value) -> Result<Value, TksError> {
        Err(TksError::new(tks_core::ErrorCode::NotFound, "nothing here"))
    }
}

fn server() -> McpServer {
    McpServer::new(Arc::new(Nothing), "daily").unwrap()
}

/// What one line must get: no answer, or an answer with this id and this JSON-RPC result / error code.
#[derive(Clone, Debug, PartialEq)]
enum Want {
    Nothing,
    Ok(Value),
    Err(Value, i64),
}

/// A reader of one huge line (`n` bytes of `x`, then a newline) followed by `tail`, made as it is read (never held whole).
struct HugeLine {
    left: usize,
    tail: std::io::Cursor<Vec<u8>>,
    chunk: Vec<u8>,
    pos: usize,
}

impl HugeLine {
    fn new(n: usize, tail: &str) -> Self {
        Self {
            left: n,
            tail: std::io::Cursor::new(format!("\n{tail}").into_bytes()),
            chunk: vec![b'x'; 64 * 1024],
            pos: 0,
        }
    }
}

impl Read for HugeLine {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let n = {
            let b = self.fill_buf()?;
            let n = b.len().min(out.len());
            out[..n].copy_from_slice(&b[..n]);
            n
        };
        self.consume(n);
        Ok(n)
    }
}

impl BufRead for HugeLine {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        if self.left > 0 {
            let n = self.left.min(self.chunk.len() - self.pos);
            return Ok(&self.chunk[self.pos..self.pos + n]);
        }
        self.tail.fill_buf()
    }
    fn consume(&mut self, n: usize) {
        if self.left > 0 {
            self.left -= n;
            self.pos = (self.pos + n) % self.chunk.len();
        } else {
            self.tail.consume(n);
        }
    }
}

fn answers_of(out: &[u8]) -> Vec<Value> {
    String::from_utf8(out.to_vec())
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

/// The answers `serve` writes for `input`; a `serve` that stops with an error is a finding (its answers so far are kept).
fn serve(s: &McpServer, input: impl BufRead, name: &str, findings: &mut Vec<String>) -> Vec<Value> {
    let mut out = Vec::new();
    if let Err(e) = s.serve(input, &mut out) {
        findings.push(format!("{name}: serve stopped: {e}"));
    }
    answers_of(&out)
}

fn check(name: &str, got: &[Value], want: &[Want], findings: &mut Vec<String>) {
    let want: Vec<&Want> = want.iter().filter(|w| **w != Want::Nothing).collect();
    if got.len() != want.len() {
        findings.push(format!(
            "{name}: {} answers, want {}: {got:?}",
            got.len(),
            want.len()
        ));
        return;
    }
    for (g, w) in got.iter().zip(want) {
        let ok = match w {
            Want::Ok(id) => g["id"] == *id && g.get("result").is_some(),
            Want::Err(id, code) => {
                g["id"] == *id
                    && g["error"]["code"] == json!(code)
                    && g["error"]["message"]
                        .as_str()
                        .is_some_and(|m| !m.is_empty() && !m.contains("None"))
            }
            Want::Nothing => unreachable!(),
        };
        if !ok {
            findings.push(format!("{name}: got {g}, want {w:?}"));
        }
    }
}

fn ping(id: &Value) -> String {
    json!({"jsonrpc": "2.0", "id": id, "method": "ping"}).to_string()
}

/// A `ping` padded (in `params`) to exactly `n` bytes.
fn padded_ping(id: u64, n: usize) -> String {
    let head = format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"ping","params":{{"pad":""#);
    let tail = r#""}}"#;
    format!("{head}{}{tail}", "x".repeat(n - head.len() - tail.len()))
}

#[test]
#[allow(clippy::too_many_lines)] // one table of line variants, then the recall cut: a class test reads best in one piece
fn class_mcp_answers_every_request_line() {
    let s = server();
    let null = Value::Null;
    let mut findings = Vec::new();
    // (name, the line's bytes, what it gets); each is followed by a ping with the next id, which must be answered
    let lines: Vec<(&str, Vec<u8>, Want)> = vec![
        (
            "truncated object",
            br#"{"jsonrpc": "2.0", "id": 1, "method": "ping""#.to_vec(),
            Want::Err(null.clone(), -32700),
        ),
        (
            "prose",
            b"please list the tools".to_vec(),
            Want::Err(null.clone(), -32700),
        ),
        (
            "single quotes",
            b"{'jsonrpc': '2.0', 'id': 2, 'method': 'ping'}".to_vec(),
            Want::Err(null.clone(), -32700),
        ),
        (
            "trailing text",
            br#"{"jsonrpc": "2.0", "id": 3, "method": "ping"} and more"#.to_vec(),
            Want::Err(null.clone(), -32700),
        ),
        (
            "not UTF-8",
            b"{\"id\": 4, \"method\": \"p\xffng\"}".to_vec(),
            Want::Err(null.clone(), -32700),
        ),
        ("a number", b"2031".to_vec(), Want::Err(null.clone(), -32600)),
        (
            "a negative fraction",
            b"-0.25".to_vec(),
            Want::Err(null.clone(), -32600),
        ),
        (
            "a string",
            br#""tools/list""#.to_vec(),
            Want::Err(null.clone(), -32600),
        ),
        ("true", b"true".to_vec(), Want::Err(null.clone(), -32600)),
        ("null", b"null".to_vec(), Want::Err(null.clone(), -32600)),
        ("empty batch", b"[]".to_vec(), Want::Err(null.clone(), -32600)),
        (
            "batch of two",
            format!("[{}, {}]", ping(&json!(5)), ping(&json!(6))).into_bytes(),
            Want::Err(null.clone(), -32600),
        ),
        (
            "no method, numeric id",
            br#"{"jsonrpc": "2.0", "id": 7}"#.to_vec(),
            Want::Err(json!(7), -32600),
        ),
        (
            "no method, string id",
            br#"{"id": "q-8", "params": {}}"#.to_vec(),
            Want::Err(json!("q-8"), -32600),
        ),
        ("empty object", b"{}".to_vec(), Want::Err(null.clone(), -32600)),
        (
            "method a number",
            br#"{"jsonrpc": "2.0", "id": 9, "method": 5}"#.to_vec(),
            Want::Err(json!(9), -32600),
        ),
        (
            "method null",
            br#"{"jsonrpc": "2.0", "id": 10, "method": null}"#.to_vec(),
            Want::Err(json!(10), -32600),
        ),
        // near misses: these are answered as before, or not at all
        (
            "notification",
            br#"{"jsonrpc": "2.0", "method": "notifications/initialized"}"#.to_vec(),
            Want::Nothing,
        ),
        (
            "cancel notification",
            br#"{"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": 3}}"#
                .to_vec(),
            Want::Nothing,
        ),
        ("blank line", Vec::new(), Want::Nothing),
        ("spaces", b"   \t ".to_vec(), Want::Nothing),
        (
            "unknown method",
            br#"{"jsonrpc": "2.0", "id": 11, "method": "resources/list"}"#.to_vec(),
            Want::Err(json!(11), -32601),
        ),
        (
            "CRLF request",
            format!("{}\r", ping(&json!(12))).into_bytes(),
            Want::Ok(json!(12)),
        ),
        (
            "a request at the limit",
            padded_ping(13, LIMIT).into_bytes(),
            Want::Ok(json!(13)),
        ),
        (
            "one byte over the limit",
            padded_ping(14, LIMIT + 1).into_bytes(),
            Want::Err(null.clone(), -32000),
        ),
        (
            "far over the limit",
            vec![b'{'; 3 * LIMIT],
            Want::Err(null.clone(), -32000),
        ),
    ];
    let mut input = Vec::new();
    let mut want = Vec::new();
    for (n, (_name, line, w)) in lines.iter().enumerate() {
        input.extend_from_slice(line);
        input.push(b'\n');
        want.push(w.clone());
        let id = json!(format!("after-{n}"));
        input.extend_from_slice(ping(&id).as_bytes());
        input.push(b'\n');
        want.push(Want::Ok(id));
    }
    // the last line has no newline and is still answered
    input.extend_from_slice(ping(&json!("last")).as_bytes());
    want.push(Want::Ok(json!("last")));
    let got = serve(&s, input.as_slice(), "all lines", &mut findings);
    check("all lines", &got, &want, &mut findings);
    // each line alone, so a finding names the line
    for (name, line, w) in &lines {
        let mut one = line.clone();
        one.push(b'\n');
        one.extend_from_slice(ping(&json!("next")).as_bytes());
        let got = serve(&s, one.as_slice(), name, &mut findings);
        check(name, &got, &[w.clone(), Want::Ok(json!("next"))], &mut findings);
    }
    // the TOO_LARGE answer names its limit
    let a = serve(
        &s,
        format!("{}\n", padded_ping(15, LIMIT + 7)).as_bytes(),
        "TOO_LARGE",
        &mut findings,
    );
    if a.first().is_none_or(|a| {
        a["error"]["data"]["code"] != "TOO_LARGE"
            || !a["error"]["message"]
                .as_str()
                .unwrap_or_default()
                .starts_with("TOO_LARGE: ")
            || !a["error"]["message"]
                .as_str()
                .unwrap_or_default()
                .contains(&LIMIT.to_string())
    }) {
        findings.push(format!("TOO_LARGE answer: {a:?}"));
    }
    // a line of 40 MiB made as it is read: refused, and the next request is served
    let huge = HugeLine::new(20 * LIMIT, &format!("{}\n", ping(&json!("after-huge"))));
    let got = serve(&s, huge, "streamed 40 MiB line", &mut findings);
    check(
        "streamed 40 MiB line",
        &got,
        &[Want::Err(Value::Null, -32000), Want::Ok(json!("after-huge"))],
        &mut findings,
    );
    // handle(): an object without a string method is -32600 with its id, never an unknown-method text
    for (msg, id) in [
        (json!({"jsonrpc": "2.0", "id": 21}), json!(21)),
        (json!({"id": "r-22", "method": ["ping"]}), json!("r-22")),
        (json!({"jsonrpc": "2.0", "id": 23, "result": {}}), json!(23)),
        (json!({}), Value::Null),
    ] {
        let r = s.handle(&msg, &Session::default());
        if r.as_ref()
            .is_none_or(|r| r["id"] != id || r["error"]["code"] != json!(-32600))
        {
            findings.push(format!("handle({msg}) = {r:?}"));
        }
    }
    // the recall text block: cut by bytes at a character boundary, whatever the width of the characters at the cut
    let sess = Session::default();
    for (unit, lead) in [
        ("é", 0),
        ("é", 1),
        ("€", 0),
        ("€", 1),
        ("€", 2),
        ("𝄞", 0),
        ("𝄞", 1),
        ("𝄞", 3),
        ("a", 0),
    ] {
        for count in [4_000, 7_000, 11_000] {
            let question = format!("{}{}", "k".repeat(lead), unit.repeat(count));
            let result = json!({"question": question, "answer": [], "groups": [], "page": {"rows": 0}});
            let full = tks_recall::render(&result);
            let r = s.tool_result(tks_recall::OPERATION, result, &sess);
            let text = r["content"][0]["text"].as_str().unwrap();
            let name = format!("recall text of {count} x {unit:?} after {lead}");
            if full.len() <= RECALL_BUDGET {
                // near miss: a text within the budget is sent whole
                if text != full {
                    findings.push(format!("{name}: a text of {} bytes was cut", full.len()));
                }
                continue;
            }
            let body = text.strip_suffix('\u{2026}');
            if text.len() > RECALL_BUDGET
                || body.is_none_or(|b| !full.starts_with(b) || b.len() + 3 + unit.len() <= RECALL_BUDGET)
            {
                findings.push(format!(
                    "{name}: {} bytes of {} sent (budget {RECALL_BUDGET}), ends {:?}",
                    text.len(),
                    full.len(),
                    text.chars().rev().take(2).collect::<String>()
                ));
            }
        }
    }
    assert!(
        findings.is_empty(),
        "{} findings:\n{}",
        findings.len(),
        findings.join("\n")
    );
}
