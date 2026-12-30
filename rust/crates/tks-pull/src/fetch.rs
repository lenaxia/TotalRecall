//! The pull side of a source: the errors and exit codes every source shares, `pull_sources.json` and its generic defaults, the
//! exclusion and drop rules, the metadata file a fetched item becomes, and the built-in fetch of the drop folder
//! ([`crate::inbox`]). A source the base does not read itself is an adapter ([`crate::adapter`]): an external command that lists
//! candidates and fetches documents in the versioned JSON-lines protocol of `spec/source-adapter.md`.

use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use tks_core::SortDyn;

use crate::make_doc::{self, Excludes, write_private};
use crate::mcp;
use crate::pyjson::{py_str, str_or_empty, truthy};
use crate::pyrx::Regex;

pub const DEFAULT_SKIP_SENDERS: [&str; 11] = [
    "no-?reply",
    "do-?not-?reply",
    "notif",
    "alarm",
    "calendar",
    "newsletter",
    "digest",
    "mailer-daemon",
    "automat",
    r"\bbot\b",
    r"\brobot\b",
];
pub const EXIT_OK: u8 = 0;
pub const EXIT_REFUSED: u8 = 2;
pub const EXIT_EXCLUDED: u8 = 4;
pub const EXIT_NOT_ADDRESSED: u8 = 6;
pub const EXIT_AUTOMATED: u8 = 7;

/// Why a fetch did not produce a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchError {
    Refused(String),
    Excluded(String),
    NotAddressed(String),
    /// the item holds no message of a person (a Slack conversation of bots and channel events)
    Automated(String),
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(m) | Self::Excluded(m) | Self::NotAddressed(m) | Self::Automated(m) => {
                f.write_str(m)
            }
        }
    }
}

impl std::error::Error for FetchError {}

type R<T> = Result<T, FetchError>;

fn refused<T>(m: impl Into<String>) -> R<T> {
    Err(FetchError::Refused(m.into()))
}

/// `load_sources`: `pull_sources.json` of the config directory with its generic defaults (`skip_sender_patterns`,
/// `owner_addresses`, `sources`). A missing file is the empty configuration: only the built-in drop folder.
pub fn load_sources(config_dir: &Path) -> R<Value> {
    let p = config_dir.join("pull_sources.json");
    let mut d: Value = if p.exists() {
        let text = std::fs::read_to_string(&p).map_err(|e| FetchError::Refused(e.to_string()))?;
        tks_core::json::parse_str(&text).map_err(|e| FetchError::Refused(format!("{}: {e}", p.display())))?
    } else {
        json!({})
    };
    let Value::Object(m) = &mut d else {
        return refused("pull_sources.json must hold an object");
    };
    let defaults = [
        ("skip_sender_patterns", json!(DEFAULT_SKIP_SENDERS)),
        ("owner_addresses", json!([])),
    ];
    for (k, v) in defaults {
        m.entry(k).or_insert(v);
    }
    Ok(d)
}

/// The JSON a tool answered (the untrusted-content boundary unwrapped).
pub fn tool_json(policy: &mcp::Policy, server: &str, tool: &str, args: &Value) -> R<Value> {
    let res = mcp::call(policy, server, tool, args)
        .map_err(|e| FetchError::Refused(format!("{server} {tool}: {e}")))?;
    let text = mcp::unwrap(&mcp::text_of(&res));
    if res.get("isError").is_some_and(truthy) {
        return refused(format!("{server} {tool}: the tool reported an error"));
    }
    tks_core::json::parse_str(&text).or_else(|_| refused(format!("{server} {tool}: the answer is not JSON")))
}

/// The JSON one call of a reused [`mcp::Reader`] answered (the untrusted-content boundary unwrapped).
pub fn reader_json(reader: &std::cell::RefCell<mcp::Reader>, tool: &str, args: &Value) -> R<Value> {
    reader_json_with(reader, tool, args, &RATE_LIMIT_WAITS)
}

/// The waits before the retries of a call the server refused for its rate limit (SL-2): Slack answers "rate limiting" under load
/// and asks to try again in a moment.
pub const RATE_LIMIT_WAITS: [u64; 3] = [5, 20, 60];

fn rate_limited(e: &mcp::McpError) -> bool {
    let m = e.to_string().to_lowercase();
    m.contains("rate limit") || m.contains("ratelimit") || m.contains("too many requests")
}

/// [`reader_json`] with its own retry waits (seconds).
pub fn reader_json_with(
    reader: &std::cell::RefCell<mcp::Reader>,
    tool: &str,
    args: &Value,
    waits: &[u64],
) -> R<Value> {
    let mut tries = waits.iter();
    let res = loop {
        match reader.borrow_mut().call(tool, args) {
            Err(e) if rate_limited(&e) => match tries.next() {
                Some(w) => std::thread::sleep(std::time::Duration::from_secs(*w)),
                None => break Err(e),
            },
            r => break r,
        }
    }
    .map_err(|e| FetchError::Refused(format!("{tool}: {e}")))?;
    let text = mcp::unwrap(&mcp::text_of(&res));
    if res.get("isError").is_some_and(truthy) {
        return refused(format!("{tool}: the tool reported an error"));
    }
    tks_core::json::parse_str(&text).or_else(|_| refused(format!("{tool}: the answer is not JSON")))
}

/// `iso_from_epoch`: seconds or milliseconds -> ISO UTC; a string as itself.
#[must_use]
pub fn iso_from_epoch(x: Option<&Value>) -> Value {
    match x {
        None | Some(Value::Null) => Value::Null,
        Some(Value::String(s)) if s.is_empty() => Value::Null,
        Some(Value::Number(n)) => {
            let mut v = n.as_f64().unwrap_or(0.0);
            if v > 1e11 {
                v /= 1000.0;
            }
            #[allow(clippy::cast_possible_truncation)]
            let secs = v.floor() as i64;
            json!(make_doc::iso_of(secs))
        }
        Some(v) => json!(py_str(v)),
    }
}

pub fn excluded(rules: Option<&Excludes>, keys: &[String], subject: &str) -> bool {
    let keys: Vec<String> = keys.iter().filter(|k| !k.is_empty()).cloned().collect();
    rules.is_some_and(|r| make_doc::match_excludes(r, &keys, subject, "").is_some())
}

/// A drop rule of `pull_sources.json` (LV-4): `skip_mail_rules` items `{"sender": RX, "subject": RX}` drop a mail thread whose every
/// sender matches `sender` and whose subject matches `subject` (counted as `automated_sender`); `skip_ticket_rules` items
/// `{"title": RX}` drop a ticket whose title matches (counted as `automation_only`). Python regular expressions, case-sensitive,
/// `re.search` semantics: anchor them. Both keys are optional; the reference reads neither.
#[allow(missing_debug_implementations)]
pub struct DropRule {
    pub sender: Option<Regex>,
    pub text: Regex,
}

pub fn drop_rules(src: &Value, key: &str, text_key: &str) -> R<Vec<DropRule>> {
    let rx = |v: &Value| {
        Regex::new(&py_str(v), 0).map_err(|e| FetchError::Refused(format!("pull_sources.json {key}: {e}")))
    };
    src.get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|r| {
            let text = r.get(text_key).ok_or_else(|| {
                FetchError::Refused(format!(
                    "pull_sources.json {key}: every rule needs \"{text_key}\""
                ))
            })?;
            Ok(DropRule {
                sender: r.get("sender").map(rx).transpose()?,
                text: rx(text)?,
            })
        })
        .collect()
}

pub fn rule_drops(rules: &[DropRule], senders: &[String], text: &str) -> bool {
    rules.iter().any(|r| {
        r.text.is_match(text)
            && r.sender
                .as_ref()
                .is_none_or(|s| !senders.is_empty() && senders.iter().all(|x| s.is_match(x)))
    })
}

pub fn known_unchanged(known: &Value, key: &str, last: Option<&Value>) -> bool {
    let Some(e) = known.get(key).filter(|v| truthy(v)) else {
        return false;
    };
    let Some(last) = last.filter(|v| truthy(v)) else {
        return false;
    };
    let Some(m) = e.get("modified").filter(|v| truthy(v)) else {
        return false;
    };
    crate::pystr::head(&py_str(last), 10) < crate::pystr::head(&py_str(m), 10)
}

pub fn bump(d: &mut Map<String, Value>, why: &str) {
    let n = d.get(why).and_then(Value::as_i64).unwrap_or(0) + 1;
    d.insert(why.into(), json!(n));
}

pub fn sort_by_last(c: &mut [Value]) {
    c.sort_by_key_dyn(|a| str_or_empty(a.get("last")));
}

pub fn truncate(cands: &mut Vec<Value>, dropped: &mut Map<String, Value>, limit: usize) {
    if limit > 0 && cands.len() > limit {
        dropped.insert("over_limit".into(), json!(cands.len() - limit));
        cands.truncate(limit);
    }
}

/// A tool call: `(server, tool, arguments) -> answer JSON` ([`tool_json`], or a test double).
pub type ToolCall<'a> = &'a dyn Fn(&str, &str, &Value) -> R<Value>;

/// `write_meta`: `<name>.json` (+ `<name>.html` with a body) in `out_dir`; the name defaults to the key's last 24 letters and
/// digits. -> `{meta, body_html, kind, external_key}` (paths).
pub fn write_meta(
    meta: &Value,
    body: Option<&str>,
    key: &str,
    out_dir: &Path,
    name: Option<&str>,
) -> R<Value> {
    std::fs::create_dir_all(out_dir).map_err(|e| FetchError::Refused(e.to_string()))?;
    let stem = name.map_or_else(
        || {
            let alnum: String = key.chars().filter(char::is_ascii_alphanumeric).collect();
            let tail: String = alnum
                .chars()
                .rev()
                .take(24)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            if tail.is_empty() { "item".to_string() } else { tail }
        },
        str::to_string,
    );
    let mp: PathBuf = out_dir.join(format!("{stem}.json"));
    let opts = tks_core::pyjson::Dumps::default().ascii(false);
    write_private(&mp, &opts.dumps(meta)).map_err(|e| FetchError::Refused(e.to_string()))?;
    let bp = match body {
        Some(b) => {
            let p = out_dir.join(format!("{stem}.html"));
            write_private(&p, b).map_err(|e| FetchError::Refused(e.to_string()))?;
            Some(p)
        }
        None => None,
    };
    Ok(
        json!({"meta": mp.to_string_lossy(), "body_html": bp.map(|p| p.to_string_lossy().to_string()), "kind": meta["kind"], "external_key": meta["external_key"]}),
    )
}

/// `fetch` of the built-in drop folder ([`crate::inbox`], kind `design_doc`): write `<name>.json`. `src` is `pull_sources.json`,
/// `spec` the source's configuration (its `folder`, `header_source`, `name_prefix`).
pub fn fetch_drop_folder(
    src: &Value,
    spec: &Value,
    key: &str,
    out_dir: &Path,
    config_dir: &Path,
    name: Option<&str>,
) -> R<Value> {
    let rules = make_doc::load_config(config_dir).map_err(|e| FetchError::Refused(e.to_string()))?;
    if excluded(Some(&rules), &[key.to_string()], "") {
        return Err(FetchError::Excluded("the key matches an exclusion".into()));
    }
    let meta = crate::inbox::meta_for(src, spec, key)?;
    let mut keys = vec![str_or_empty(meta.get("external_key"))];
    keys.extend(meta.get("id").map(py_str));
    if excluded(Some(&rules), &keys, &str_or_empty(meta.get("subject"))) {
        return Err(FetchError::Excluded("the document matches an exclusion".into()));
    }
    write_meta(&meta, None, key, out_dir, name)
}
