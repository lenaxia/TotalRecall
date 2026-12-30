//! Port of the pure parts of `tks/stated_by.py` (decision D62): who wrote the sentence a record's quote sits in, and when.
//!
//! `stated_by` is a fact about the text (the surface the header of the correspondence block writes for the author of the sentence),
//! never used to fill `owner`. [`decide`] is the rule for one record's span, [`apply_fixes`] the patch step of the sidecar
//! `passes/<doc>/stated_by.json` (the file itself is the passes layer's, not this crate's).

use crate::fix_key;
use crate::infer::INFER_MIN_BLOCK_CONFIDENCE;
use serde_json::{Map, Value, json};
use tks_chunker::correspondence::{Block, author_at, block_at};
use tks_core::Fault;
use tks_textnorm::is_py_space;

/// `passes_config.STATED_MIN_BLOCK_CONFIDENCE` (the same test as the owner inference).
pub const STATED_MIN_BLOCK_CONFIDENCE: f64 = INFER_MIN_BLOCK_CONFIDENCE;
/// `passes_config.STATED_SKIP_CATEGORIES` (meeting summaries: no author of a sentence).
pub const STATED_SKIP_CATEGORIES: [&str; 1] = ["meeting_notes"];
/// `passes_config.STATED_RULE`
pub const STATED_RULE: &str = "correspondence_block_header:author_of_own_text";
/// `passes_config.STATED_BASIS_VERSION`
pub const STATED_BASIS_VERSION: i64 = 1;
/// `stated_by.KEYS`
pub const KEYS: [&str; 2] = ["stated_by", "stated_at"];
/// `>` lines: no header of their own; every other quoted block's header names its writer (CF-2).
pub const UNNAMED_QUOTE_STYLES: [&str; 1] = ["quote"];
pub const SINGLE_STYLE: &str = "single_message";

/// The decision for ONE record: `span` is where its quote sits in the document (code points). `{"set": bool, "reason": str, ...}`.
/// `reason` is `stated` or the first rule that said no: `no_span`, `no_block`, `quoted`, `system_author`, `low_confidence`,
/// `no_author`. On `stated` also `stated_by`, `stated_at`, `header`, `style`, `confidence`.
#[must_use]
pub fn decide(span: Option<(usize, usize)>, blocks: &[Block]) -> Value {
    let no = |reason: &str| json!({"set": false, "reason": reason});
    let Some((start, end)) = span else {
        return no("no_span");
    };
    let Some(a) = author_at(blocks, start, Some(end)) else {
        return no("no_block");
    };
    let (mut author, mut block_date, mut confidence, mut style, mut kind, mut header) = (
        a.author.clone(),
        a.block_date.clone(),
        a.confidence,
        a.style,
        a.author_kind,
        a.header.clone(),
    );
    if a.quoted {
        let b = block_at(blocks, start, Some(end.max(start + 1)));
        let own: Vec<(usize, usize)> = match b {
            Some(b) if !b.own.is_empty() => b.own.clone(),
            Some(b) => vec![(b.body_start, b.end)],
            None => Vec::new(),
        };
        let inside = b.is_some_and(|b| {
            !own.is_empty()
                && own.iter().any(|(s, t)| *s <= start && end <= *t)
                && !blocks.iter().any(|k| {
                    !std::ptr::eq(k, b)
                        && b.start <= k.start
                        && k.start < b.end
                        && k.start <= start
                        && start < k.end
                })
        });
        let Some(b) = b.filter(|b| {
            b.quoted
                && inside
                && !UNNAMED_QUOTE_STYLES.contains(&b.style)
                && b.author.as_ref().is_some_and(|x| !x.is_empty())
        }) else {
            return no("quoted");
        };
        // a quoted older message with its OWN header (`From:` / `On <date>, <name> wrote:`): its writer is the header's author (CF-2)
        author.clone_from(&b.author);
        block_date.clone_from(&b.block_date);
        confidence = b.confidence;
        style = b.style;
        kind = b.author_kind;
        header.clone_from(&b.header);
    }
    if kind != "person" {
        return no("system_author");
    }
    if confidence < STATED_MIN_BLOCK_CONFIDENCE {
        return no("low_confidence");
    }
    let (Some(author), Some(date)) = (
        author.filter(|s| !s.is_empty()),
        block_date.filter(|s| !s.is_empty()),
    ) else {
        return no("no_author");
    };
    json!({"set": true, "reason": "stated", "stated_by": author, "stated_at": date, "header": header,
           "style": style, "confidence": confidence})
}

/// `shapes.problem(item, "record") is None`.
#[must_use]
pub fn record_readable(item: &Value) -> bool {
    crate::shapes::problem(item, "record").is_none()
}

/// What [`apply_fixes`] did: records that got a writer, fixes that matched no record (or were malformed).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub stated: usize,
    pub unmatched: usize,
}

impl Counts {
    #[must_use]
    pub fn to_value(self) -> Value {
        json!({"stated": self.stated, "unmatched": self.unmatched})
    }
}

fn nonblank_str(v: Option<&Value>) -> Option<&str> {
    v.and_then(Value::as_str)
        .filter(|s| !s.trim_matches(is_py_space).is_empty())
}

/// Apply `fixes` to `records` in place. `owner` is never touched. A fix is `{key, kind: "stated_by", stated_by, stated_at, basis?}`
/// with `key` = `owner_fix.fix_key` of the record; a malformed fix or one whose key matches no readable record is `unmatched`.
///
/// # Errors
/// A truthy `provenance` that is not an object (the reference's `TypeError` of `{**provenance}`).
pub fn apply_fixes(records: &mut [Value], fixes: &[Value]) -> Result<Counts, Fault> {
    let mut counts = Counts::default();
    if fixes.is_empty() {
        return Ok(counts);
    }
    let mut keys: Vec<Option<String>> = Vec::with_capacity(records.len());
    for r in records.iter() {
        keys.push(if record_readable(r) {
            Some(fix_key(r)?)
        } else {
            None
        });
    }
    for f in fixes {
        let Some(fm) = f.as_object() else {
            counts.unmatched += 1;
            continue;
        };
        let (Some(key), Some(by), Some(at)) = (
            fm.get("key").and_then(Value::as_str),
            nonblank_str(fm.get("stated_by")),
            nonblank_str(fm.get("stated_at")),
        ) else {
            counts.unmatched += 1;
            continue;
        };
        if fm.get("kind").and_then(Value::as_str) != Some("stated_by") {
            counts.unmatched += 1;
            continue;
        }
        let targets: Vec<usize> = keys
            .iter()
            .enumerate()
            .filter(|(_, k)| k.as_deref() == Some(key))
            .map(|(i, _)| i)
            .collect();
        if targets.is_empty() {
            counts.unmatched += 1;
            continue;
        }
        for i in targets {
            let Some(r) = records[i].as_object_mut() else {
                continue;
            };
            r.insert("stated_by".into(), Value::String(by.to_string()));
            r.insert("stated_at".into(), Value::String(at.to_string()));
            if let Some(basis) = fm.get("basis").and_then(Value::as_object) {
                let mut prov: Map<String, Value> = match r.get("provenance") {
                    None | Some(Value::Null | Value::Bool(false)) => Map::new(),
                    Some(Value::Object(o)) => o.clone(),
                    Some(Value::String(s)) if s.is_empty() => Map::new(),
                    Some(Value::Array(a)) if a.is_empty() => Map::new(),
                    Some(Value::Number(n)) if n.as_f64() == Some(0.0) => Map::new(),
                    Some(_) => {
                        return Err(Fault::invalid_type(
                            "'provenance' object is not a mapping".to_string(),
                        ));
                    }
                };
                for (k, v) in basis {
                    prov.insert(k.clone(), v.clone());
                }
                r.insert("provenance".into(), Value::Object(prov));
            }
            counts.stated += 1;
        }
    }
    Ok(counts)
}

/// `layouts._clean_author`: e-mail addresses in angle brackets removed, quotes / stars / punctuation trimmed, spaces collapsed.
fn clean_author(a: &str) -> String {
    static RX: std::sync::OnceLock<[tks_dates::pyre::Regex; 3]> = std::sync::OnceLock::new();
    let rx = RX.get_or_init(|| {
        let c = |p: &str| {
            tks_dates::pyre::Regex::new_py(p, false).unwrap_or_else(|_| tks_dates::pyre::Regex::never())
        };
        [
            c(r"\s*[<(][^<>()\n]*@[^<>()\n]*[>)]"),
            c(r#"^[\s"'*_]+|[\s"'*_:,]+$"#),
            c(r"\s+"),
        ]
    });
    let sub = |re: &tks_dates::pyre::Regex, s: &str, rep: &str| -> String {
        let t: Vec<char> = s.chars().collect();
        let mut out = String::new();
        let mut pos = 0;
        for m in re.find_all(&t) {
            out.extend(&t[pos..m.start()]);
            out.push_str(rep);
            pos = m.end();
        }
        out.extend(&t[pos..]);
        out
    };
    let a = sub(&rx[0], a, "");
    let a = sub(&rx[1], &a, "");
    sub(&rx[2], &a, " ")
}

/// A document with no correspondence block whose leading header names a writer and a date (`From:` + `Date:`, the header of one
/// message, in a mail `Source:`) is ONE block: its writer wrote the whole body (CF-2). `None`: no such header, a machine author, no
/// date. `text` as the analysed text; offsets are code points.
#[must_use]
pub fn single_message_block(text: &str, meta: &Value) -> Option<Block> {
    static KV: std::sync::OnceLock<tks_dates::pyre::Regex> = std::sync::OnceLock::new();
    let kv = KV.get_or_init(|| {
        tks_dates::pyre::Regex::new_py(r"^\s*([A-Za-z][A-Za-z-]{0,20})\s*:\s*(.*)$", false)
            .unwrap_or_else(|_| tks_dates::pyre::Regex::never())
    });
    let mut hdr: Map<String, Value> = Map::new();
    let mut end = 0usize;
    for ln in text.split('\n').take(20) {
        end += ln.chars().count() + 1;
        if ln.trim_matches(is_py_space).is_empty() {
            break;
        }
        let t: Vec<char> = ln.chars().collect();
        if let Some(m) = kv.match_start(&t) {
            let k = m.text(&t, 1).unwrap_or_default().to_lowercase();
            let v = m.text(&t, 2).unwrap_or_default();
            hdr.entry(k).or_insert_with(|| json!(v.trim_matches(is_py_space)));
        }
    }
    let h = |k: &str| hdr.get(k).and_then(Value::as_str).unwrap_or("");
    let source = tks_textnorm::casefold(h("source").trim_matches(is_py_space));
    if tks_textnorm::kind::source_kind(Some(&source)) != Some(tks_textnorm::kind::SourceKind::Mail) {
        return None; // a page store's or a tool's `From:` names whoever saved the page, not the writer of every sentence
    }
    let author = clean_author(h("from"));
    let date_s: String = (if h("date").is_empty() {
        h("sent")
    } else {
        h("date")
    })
    .chars()
    .take(10)
    .collect();
    let day = tks_dates::parse_date_value(&json!(date_s))
        .or_else(|| meta.get("date").and_then(tks_dates::parse_date_value));
    let system = author.contains(':') || author.contains('/');
    if author.is_empty() || day.is_none() || system || h("from").is_empty() {
        return None;
    }
    let n = text.chars().count();
    Some(Block {
        start: 0,
        header_end: end,
        body_start: end,
        end: n,
        author: Some(author),
        block_date: day.map(|d| d.to_string()),
        timestamp: None,
        style: SINGLE_STYLE,
        label: None,
        confidence: STATED_MIN_BLOCK_CONFIDENCE,
        quoted: false,
        author_kind: "person",
        parent: None,
        header: format!("From: {}", h("from")),
        own: vec![(end, n)],
    })
}
