//! `tks_agent/add.py`: one command to put a document into the workspace, everything inferred (kind, fidelity, date, id, key), then
//! `tasks.plan` + `tasks.status` for it. No model is called; the result prints the model steps the document still needs.

use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use tks_pull::pyjson::{py_str, str_or_empty, truthy};
use tks_pull::pyrx::{I, Regex};
use tks_pull::pystr;

use crate::client::{L1, detail};
use crate::pipeline::{
    DOC_FLAGS, FrontWarning, MAX_DOC_BYTES, PResult, PipeError, dumps_sorted, read_front_matter, sha_hex,
    utc_day,
};
use crate::transports::ConfigError;

/// `(kind, prefix, fidelity)`.
pub const KINDS: [(&str, &str, &str); 7] = [
    ("meeting", "ms", "STT_SUMMARY"),
    ("transcript", "tr", "RAW_TRANSCRIPT"),
    ("mail", "em", "RAW_TRANSCRIPT"),
    ("ticket", "tk", "RAW_TRANSCRIPT"),
    ("design", "dd", "DESIGN_DOC"),
    ("note", "nt", "STT_SUMMARY"),
    ("slack", "sl", "RAW_TRANSCRIPT"),
];
/// The source-kind names of `pull_sources.json` and the adapter spec (`spec/source-adapter.md`), accepted by `--kind` as aliases
/// of the add kind they map to (docs/document-format.md section 3).
pub const KIND_ALIASES: [(&str, &str); 3] = [
    ("email", "mail"),
    ("meeting_summary", "meeting"),
    ("design_doc", "design"),
];

/// The add kind `--kind K` names: an add kind itself, or a source-kind alias of one; `None` for anything else.
#[must_use]
pub fn add_kind(k: &str) -> Option<&'static str> {
    KINDS
        .iter()
        .map(|x| x.0)
        .find(|x| *x == k)
        .or_else(|| KIND_ALIASES.iter().find(|x| x.0 == k).map(|x| x.1))
}

/// The `--kind` refusal: every add kind and every source-kind alias.
#[must_use]
pub fn kind_error() -> String {
    format!(
        "--kind must be one of {} (or a source kind: {})",
        KINDS.iter().map(|k| k.0).collect::<Vec<_>>().join(", "),
        KIND_ALIASES
            .iter()
            .map(|(a, k)| format!("{a} = {k}"))
            .collect::<Vec<_>>()
            .join(", ")
    )
}
static ISO: LazyLock<Regex> = LazyLock::new(|| Regex::constant(r"(?<!\d)(\d{4})-(\d{2})-(\d{2})(?!\d)", 0));
static COMPACT_DATE: LazyLock<Regex> =
    LazyLock::new(|| Regex::constant(r"(?<!\d)(\d{4})(\d{2})(\d{2})(?!\d)", 0));
static MEETING_WORDS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::constant(
        r"\b(meeting|sync|standup|stand-up|1:1|one-on-one|retro|retrospective|minutes|kickoff|review)\b",
        I,
    )
});
static HEADER_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::constant(r"^([A-Za-z][A-Za-z0-9_-]{0,30}):[ \t]*(.*)$", 0));
static TURN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::constant(
        r"^\s*(\[?\d{1,2}:\d{2}(:\d{2})?\]?\s*)?[A-Z][\w .'-]{1,40}:\s+\S",
        0,
    )
});
static DATE_HEADER: LazyLock<Regex> =
    LazyLock::new(|| Regex::constant(r"(?i)^(date|sent|created|meeting date)\s*:\s*(.+)$", 0));
static SUBJECT: LazyLock<Regex> = LazyLock::new(|| Regex::constant(r"(?i)^subject\s*:\s*(.+)$", 0));
static SEP: LazyLock<Regex> = LazyLock::new(|| Regex::constant(r"[\s_-]+", 0));

const KIND_WORDS: [(&str, &str); 29] = [
    ("ticket", "ticket"),
    ("issue", "ticket"),
    ("bug", "ticket"),
    ("incident", "ticket"),
    ("case", "ticket"),
    ("task", "ticket"),
    ("mail", "mail"),
    ("email", "mail"),
    ("e mail", "mail"),
    ("message", "mail"),
    ("meeting", "meeting"),
    ("meeting summary", "meeting"),
    ("meeting notes", "meeting"),
    ("minutes", "meeting"),
    ("sync", "meeting"),
    ("transcript", "transcript"),
    ("call transcript", "transcript"),
    ("meeting transcript", "transcript"),
    ("design", "design"),
    ("design doc", "design"),
    ("design document", "design"),
    ("doc", "design"),
    ("document", "design"),
    ("spec", "design"),
    ("one pager", "design"),
    ("note", "note"),
    ("notes", "note"),
    ("slack", "slack"),
    ("", ""),
];

fn kind_word(v: &str) -> Option<&'static str> {
    KIND_WORDS
        .iter()
        .find(|(k, _)| !k.is_empty() && *k == v)
        .map(|(_, x)| *x)
}

fn chars(s: &str) -> Vec<char> {
    s.chars().collect()
}

/// `header_block(text)`: the leading run of `Key: value` lines (keys casefolded).
#[must_use]
pub fn header_block(text: &str) -> Map<String, Value> {
    let mut out = Map::new();
    for ln in text.replace("\r\n", "\n").split('\n').take(40) {
        let t = chars(pystr::strip(ln));
        let Some(m) = HEADER_LINE.match_at(&t, 0) else {
            break;
        };
        let k = tks_textnorm_casefold(&m.text(&t, 1).unwrap_or_default());
        let v = pystr::strip(&m.text(&t, 2).unwrap_or_default()).to_string();
        out.entry(k).or_insert(json!(v));
    }
    out
}

fn tks_textnorm_casefold(s: &str) -> String {
    tks_textnorm::casefold(s)
}

/// `declared_kind(text, front)` -> (kind, source).
#[must_use]
pub fn declared_kind(text: &str, front: &Map<String, Value>) -> (Option<&'static str>, Option<&'static str>) {
    let hb = header_block(text);
    for (src, val) in [
        ("front_matter", front.get("kind")),
        ("header", hb.get("kind")),
        ("header", hb.get("source")),
    ] {
        let Some(val) = val.filter(|v| truthy(v)) else {
            continue;
        };
        let v = SEP.sub(&tks_textnorm::casefold(&py_str(val)), " ");
        let v = pystr::strip(&v).to_string();
        let first = if v.is_empty() {
            ""
        } else {
            v.split(' ').next().unwrap_or("")
        };
        if let Some(k) = kind_word(&v).or_else(|| kind_word(first)) {
            return (Some(k), Some(src));
        }
    }
    (None, None)
}

fn head(text: &str, n: usize) -> Vec<String> {
    pystr::splitlines(text)
        .into_iter()
        .take(n)
        .map(|l| pystr::strip(l).to_string())
        .collect()
}

/// `guess_kind(text, title)`.
#[must_use]
pub fn guess_kind(text: &str, title: Option<&str>) -> &'static str {
    let h = head(text, 25);
    let keys: BTreeSet<String> = h
        .iter()
        .filter(|l| l.contains(':'))
        .map(|l| pystr::strip(l.split(':').next().unwrap_or("")).to_lowercase())
        .collect();
    if keys.contains("from") && keys.contains("subject") {
        return "mail";
    }
    let any = |ks: &[&str]| ks.iter().any(|k| keys.contains(*k));
    if any(&["ticket", "issue", "ticket id", "issue id"])
        && any(&["status", "severity", "priority", "assignee"])
    {
        return "ticket";
    }
    let lines: Vec<&str> = pystr::splitlines(text).into_iter().take(200).collect();
    let turns = lines
        .iter()
        .filter(|l| TURN.match_at(&chars(l), 0).is_some())
        .count();
    let nonblank = lines.iter().filter(|l| !pystr::strip(l).is_empty()).count();
    #[allow(clippy::cast_precision_loss)]
    if turns >= 8 && turns as f64 >= nonblank as f64 * 0.5 {
        return "transcript";
    }
    let first = title.map_or_else(
        || {
            h.iter()
                .find(|l| !l.is_empty())
                .map(|l| pystr::strip(l.trim_start_matches(['#', ' '])).to_string())
                .unwrap_or_default()
        },
        str::to_string,
    );
    if MEETING_WORDS.is_match(&first) || keys.contains("attendees") || keys.contains("participants") {
        return "meeting";
    }
    if pystr::clen(text) > 8000
        && pystr::splitlines(text)
            .iter()
            .filter(|l| l.starts_with('#'))
            .count()
            >= 5
    {
        return "design";
    }
    "note"
}

/// `parsedate_to_datetime(v)` -> `YYYY-MM-DD` for the RFC 2822 shapes mail carries (`[Day, ]DD Mon YYYY HH:MM[:SS] zone`).
fn rfc2822_day(v: &str) -> Option<String> {
    let mut toks: Vec<&str> = v.split_whitespace().collect();
    if toks.first().is_some_and(|t| {
        t.ends_with(',')
            || ["mon", "tue", "wed", "thu", "fri", "sat", "sun"].contains(&t.to_lowercase().as_str())
    }) {
        toks.remove(0);
    }
    if toks.len() < 3 {
        return None;
    }
    let months = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let (mut d, mut mon, mut y) = (toks[0], toks[1], toks[2]);
    if months.iter().any(|m| d.to_lowercase().starts_with(m)) {
        std::mem::swap(&mut d, &mut mon);
    }
    let m = months.iter().position(|x| mon.to_lowercase().starts_with(x))? + 1;
    let d: i64 = d.trim_end_matches(',').parse().ok()?;
    let mut yv: i64 = y.trim_end_matches(',').parse().ok().or_else(|| {
        y = toks.get(3).copied()?;
        y.parse().ok()
    })?;
    if yv < 100 {
        yv += if yv > 68 { 1900 } else { 2000 };
    }
    if !(1..=12).contains(&i64::try_from(m).unwrap_or(0))
        || d < 1
        || d > tks_pull::tz::month_days(yv, i64::try_from(m).unwrap_or(1))
    {
        return None;
    }
    Some(format!("{yv:04}-{m:02}-{d:02}"))
}

/// `guess_date(text, front, path)` -> (date, source).
pub fn guess_date(
    text: &str,
    front: &Map<String, Value>,
    path: Option<&Path>,
) -> Result<(String, &'static str), ConfigError> {
    if let Some(d) = front.get("date").filter(|v| truthy(v)).map(py_str) {
        if ISO.fullmatch(&chars(&d)).is_none() {
            return Err(ConfigError(format!("front matter date {d:?} must be YYYY-MM-DD")));
        }
        return Ok((d, "front_matter"));
    }
    for ln in head(text, 40) {
        let lc = chars(&ln);
        if let Some(m) = DATE_HEADER.match_at(&lc, 0) {
            let v = pystr::strip(&m.text(&lc, 2).unwrap_or_default()).to_string();
            let vc = chars(&v);
            if let Some(iso) = ISO.search(&vc) {
                return Ok((vc[iso.start()..iso.end()].iter().collect(), "header"));
            }
            if let Some(d) = rfc2822_day(&v) {
                return Ok((d, "header"));
            }
        }
    }
    for ln in head(text, 10) {
        let lc = chars(&ln);
        if let Some(iso) = ISO.search(&lc) {
            return Ok((lc[iso.start()..iso.end()].iter().collect(), "text"));
        }
    }
    if let Some(p) = path {
        let name = chars(
            &p.file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default(),
        );
        if let Some(m) = ISO.search(&name).or_else(|| COMPACT_DATE.search(&name)) {
            let g = |i| m.text(&name, i).unwrap_or_default();
            return Ok((format!("{}-{}-{}", g(1), g(2), g(3)), "file_name"));
        }
        let secs = std::fs::metadata(p)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        return Ok((utc_day(i64::try_from(secs).unwrap_or(0)), "file_mtime"));
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    // DY-2: the user's local day, the day a pulled document of this moment is dated (`make_doc.local_date`)
    Ok((tks_pull::tz::local_day(i64::try_from(now).unwrap_or(0)), "today"))
}

/// `guess_title(text)`: a `Subject:` header, else a leading markdown heading.
#[must_use]
pub fn guess_title(text: &str) -> Option<String> {
    for ln in head(text, 15) {
        let lc = chars(&ln);
        if let Some(m) = SUBJECT.match_at(&lc, 0) {
            return Some(pystr::head(
                pystr::strip(&m.text(&lc, 1).unwrap_or_default()),
                200,
            ));
        }
    }
    let first = head(text, 10)
        .into_iter()
        .find(|l| !l.is_empty())
        .unwrap_or_default();
    if first.starts_with('#') {
        let t = pystr::strip(first.trim_start_matches('#')).to_string();
        let t = pystr::head(&t, 200);
        return (!t.is_empty()).then_some(t);
    }
    None
}

fn free_id(client: &L1, prefix: &str, date: &str) -> PResult<String> {
    let base = format!("{prefix}-{}", date.replace('-', ""));
    for n in 1..1000 {
        let cand = format!("{base}-{n:02}");
        match client.call("documents.get", &json!({"doc_id": cand})) {
            Ok(_) => {}
            Err(e) if e.code == "NOT_FOUND" => return Ok(cand),
            Err(e) => return Err(e.into()),
        }
    }
    Err(ConfigError(format!("no free document id for {base}-NN")).into())
}

/// What `add` was given.
#[derive(Debug, Clone, Default)]
pub struct AddArgs {
    pub source: String,
    pub stdin_text: Option<String>,
    pub kind: Option<String>,
    pub date: Option<String>,
    pub title: Option<String>,
    pub flags: Vec<String>,
    pub external_key: Option<String>,
    /// SEC-2: the workspace config directory whose `excludes.toml` `[secrets]` are redacted too (the built-in shapes always are)
    pub config_dir: Option<PathBuf>,
}

/// `add(client, source, ...)`.
#[allow(clippy::too_many_lines)]
pub fn add(client: &L1, a: &AddArgs) -> PResult<Value> {
    let mut path: Option<PathBuf> = None;
    let raw = if a.source == "-" {
        a.stdin_text.clone().unwrap_or_default()
    } else {
        let p = crate::config::expand_user(&a.source);
        if !p.is_file() {
            return Err(ConfigError(format!("{}: no such file", a.source)).into());
        }
        if std::fs::metadata(&p).map_or(0, |m| m.len()) > MAX_DOC_BYTES {
            return Err(ConfigError(format!("{}: larger than 1 MiB", a.source)).into());
        }
        let bytes = std::fs::read(&p).map_err(|e| ConfigError(format!("{}: {e}", a.source)))?;
        let t = String::from_utf8(bytes).map_err(|_| ConfigError(format!("{}: not UTF-8 text", a.source)))?;
        path = Some(p);
        t
    };
    // WSC-5/6/7: a BOM or CRLF does not hide the front matter; a line it does not read is reported (`warnings`), never dropped
    // silently
    let fm = read_front_matter(&raw);
    let front_warnings: Vec<String> = fm.warnings.iter().map(FrontWarning::message).collect();
    let (front, text) = (fm.meta, fm.body);
    // SEC-1 / SEC-2: meeting-bridge credentials and known secret shapes never reach the workspace: each value becomes `[REDACTED]`
    // here (so the title, the key and the idempotency key never see it) and again in Level 1 `documents.put`
    let rules = tks_pull::redact::SecretRules::for_config_dir(a.config_dir.as_deref());
    let (text, hidden) = tks_pull::redact::redact_for_store(&text, &rules);
    if pystr::strip(&text).is_empty() {
        return Err(ConfigError("the document is empty".into()).into());
    }
    let arg_kind = match a.kind.as_deref() {
        Some(k) => Some(add_kind(k).ok_or_else(|| ConfigError(kind_error()))?.to_string()),
        None => None,
    };
    let mut fl: BTreeSet<String> = a.flags.iter().cloned().collect();
    fl.extend(
        front
            .get("flags")
            .and_then(Value::as_array)
            .map(|x| x.iter().map(py_str).collect::<Vec<_>>())
            .unwrap_or_default(),
    );
    let bad: Vec<&String> = fl.iter().filter(|f| !DOC_FLAGS.contains(&f.as_str())).collect();
    if !bad.is_empty() {
        return Err(ConfigError(format!(
            "unknown document flag(s) {} (allowed: {})",
            bad.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", "),
            DOC_FLAGS.join(", ")
        ))
        .into());
    }
    // HR-0: `--flag possible_hr` still parses and is a no-op (the screen and its withholding are removed)
    fl.remove("possible_hr");
    let title = a
        .title
        .clone()
        .filter(|t| !t.is_empty())
        .or_else(|| front.get("title").filter(|v| truthy(v)).map(py_str))
        .or_else(|| guess_title(&text))
        .map(|t| tks_pull::redact::redact_for_store(&t, &rules).0);
    let (mut kind, mut ksrc): (Option<String>, Option<&str>) =
        (arg_kind.clone(), arg_kind.as_ref().map(|_| "argument"));
    if kind.is_none() {
        let (k, s) = declared_kind(&text, &front);
        kind = k.map(str::to_string);
        ksrc = s;
    }
    let kind = kind.unwrap_or_else(|| {
        ksrc = Some("inferred");
        guess_kind(&text, title.as_deref()).to_string()
    });
    let &(_, prefix, kfid) = KINDS.iter().find(|x| x.0 == kind).unwrap_or(&KINDS[5]);
    let fidelity = front
        .get("fidelity")
        .filter(|v| truthy(v))
        .map_or_else(|| kfid.to_string(), py_str);
    let (date, dsrc) = match &a.date {
        Some(d) if !d.is_empty() => {
            if ISO.fullmatch(&chars(d)).is_none() {
                return Err(ConfigError(format!("--date {d:?} must be YYYY-MM-DD")).into());
            }
            (d.clone(), "argument")
        }
        _ => guess_date(&text, &front, path.as_deref())?,
    };
    let ek = a
        .external_key
        .clone()
        .filter(|k| !k.is_empty())
        .or_else(|| front.get("external_key").filter(|v| truthy(v)).map(py_str))
        .unwrap_or_else(|| match &path {
            Some(p) => std::fs::canonicalize(p)
                .unwrap_or_else(|_| p.clone())
                .to_string_lossy()
                .to_string(),
            None => format!("paste:{}", sha_hex(&text, 32)),
        });
    let mut args = Map::new();
    args.insert("external_key".into(), json!(ek));
    args.insert("text".into(), json!(text));
    args.insert("date".into(), json!(date));
    args.insert("fidelity".into(), json!(fidelity));
    if !fl.is_empty() {
        args.insert("flags".into(), json!(fl.iter().collect::<Vec<_>>()));
    }
    if let Some(t) = &title {
        args.insert("title".into(), json!(t));
    }
    let put = |doc_id: &str, current: i64| {
        let mut req = args.clone();
        req.insert("doc_id".into(), json!(doc_id));
        let k = format!(
            "add-{}",
            sha_hex(&dumps_sorted(&json!([Value::Object(req.clone()), current])), 40)
        );
        req.insert("idempotency_key".into(), json!(k));
        client.call("documents.put", &Value::Object(req))
    };
    let r = match put(&free_id(client, prefix, &date)?, 0) {
        Ok(r) => r,
        Err(e) => {
            let known = detail(&e, "doc_id").filter(|v| truthy(v)).map(py_str);
            let Some(known) = known.filter(|_| e.code == "DOCUMENT_KEY_CONFLICT") else {
                return Err(PipeError::L1(e));
            };
            let cur = client
                .call("documents.get", &json!({"doc_id": known}))?
                .get("document")
                .and_then(|d| d.get("revision"))
                .and_then(Value::as_i64)
                .filter(|x| *x != 0)
                .unwrap_or(1);
            put(&known, cur)?
        }
    };
    let doc = r.get("document").cloned().unwrap_or_else(|| json!({}));
    let did = str_or_empty(doc.get("doc_id"));
    let key = format!("{did}{}", sha_hex(&text, 12));
    let tail: String = key
        .chars()
        .rev()
        .take(12)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let replayed = r
        .get("receipt")
        .and_then(|x| x.get("replayed"))
        .is_some_and(truthy);
    let created = r.get("created").is_some_and(truthy) && !replayed;
    let revised = r.get("revision_changed").is_some_and(truthy) && !created && !replayed;
    client.call(
        "tasks.plan",
        &json!({"doc_ids": [did], "idempotency_key": format!("add-plan-{did}-{tail}")}),
    )?;
    let st = client
        .call("tasks.status", &json!({"doc_id": did}))?
        .get("documents")
        .and_then(Value::as_array)
        .and_then(|a| {
            a.iter()
                .find(|d| d.get("doc_id").and_then(Value::as_str) == Some(did.as_str()))
                .cloned()
        })
        .unwrap_or_else(|| json!({}));
    let mut res = json!({"doc_id": did, "created": created, "revised": revised, "unchanged": !created && !revised, "kind": kind, "kind_source": ksrc,
              "fidelity": fidelity, "date": date, "date_source": dsrc, "title": title, "flags": fl.iter().collect::<Vec<_>>(), "status": st,
              "revision": doc.get("revision").cloned().unwrap_or(Value::Null)});
    if hidden > 0 {
        // SEC-2: how many values became `[REDACTED]` (the count only, never a value)
        res["secrets_redacted"] = json!(hidden);
    }
    if !front_warnings.is_empty() {
        res["warnings"] = json!(front_warnings);
    }
    Ok(res)
}

fn n(v: &Value, k: &str) -> i64 {
    v.get(k).and_then(Value::as_i64).unwrap_or(0)
}

/// `steps_remaining(st)` -> (steps known to be left, relations steps that may follow).
#[must_use]
pub fn steps_remaining(st: &Value) -> (i64, i64) {
    let c = n(st, "chunks_total");
    let stage = st.get("stage").and_then(Value::as_str);
    let cat = i64::from(stage.is_none() || matches!(stage, Some("unplanned" | "categorize" | "pass1")));
    let left = cat
        + (c - n(st, "extract_done")).max(0)
        + (c - n(st, "review_done")).max(0)
        + (n(st, "relations_total") - n(st, "relations_done")).max(0);
    let maybe = if cat != 0 && n(st, "relations_total") == 0 {
        c
    } else {
        0
    };
    (left, maybe)
}

/// `format_result(res, config_hint)`.
#[must_use]
pub fn format_result(res: &Value, config_hint: &str) -> String {
    let st = res.get("status").cloned().unwrap_or_else(|| json!({}));
    let what = if res["created"].as_bool() == Some(true) {
        "added".to_string()
    } else if res["revised"].as_bool() == Some(true) {
        format!(
            "revised (revision {})",
            res.get("revision").map_or_else(|| "None".into(), py_str)
        )
    } else {
        "already there, unchanged".into()
    };
    let mut first = format!(
        "{what}: {}  {} (from {}) / {}  date {} (from {})",
        str_or_empty(res.get("doc_id")),
        str_or_empty(res.get("kind")),
        res.get("kind_source")
            .filter(|v| truthy(v))
            .map_or_else(|| "inferred".into(), py_str),
        str_or_empty(res.get("fidelity")),
        str_or_empty(res.get("date")),
        str_or_empty(res.get("date_source"))
    );
    if let Some(f) = res["flags"].as_array().filter(|a| !a.is_empty()) {
        first.push_str(&format!(
            "  flags {}",
            f.iter().map(py_str).collect::<Vec<_>>().join(",")
        ));
    }
    if let Some(t) = res.get("title").filter(|v| truthy(v)) {
        first.push_str(&format!("  \"{}\"", py_str(t)));
    }
    let mut lines = vec![first];
    if let Some(k) = res.get("secrets_redacted").and_then(Value::as_i64) {
        lines.push(format!(
            "secrets: {k} value(s) matching a known secret shape stored as [REDACTED]"
        ));
    }
    let (left, maybe) = steps_remaining(&st);
    let st_truthy = st.as_object().is_some_and(|m| !m.is_empty());
    if st_truthy && n(&st, "chunks_total") != 0 && left == 0 {
        lines.push(
            "model steps: none left; `run` reconciles it (only this document is reconciled and applied)"
                .into(),
        );
    } else {
        let c = n(&st, "chunks_total");
        let kinds = format!(
            "categorize, extract{}",
            if c != 0 && n(&st, "review_done") < c {
                ", review"
            } else {
                ""
            }
        );
        let total = st.get("chunks_total").map_or_else(|| "?".to_string(), py_str);
        lines.push(format!(
            "model steps: {left} left ({total} chunk(s): {kinds}){}; `add` calls no model",
            if maybe != 0 {
                format!(" + up to {maybe} relations step(s)")
            } else {
                String::new()
            }
        ));
    }
    let did = str_or_empty(res.get("doc_id"));
    lines.push(format!(
        "next: tks agent {config_hint} next --as <answerer id> --docs {did}    (prints the prompts; `answer` takes the answers; then `run --docs {did}`: docs/sop/drain.md procedure C)"
    ));
    lines.join("\n")
}
