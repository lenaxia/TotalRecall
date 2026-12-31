//! D21 / D22: the document properties `tks agent add` and `tks agent ingest` both derive from a file, in one place, so the same
//! file stores the same document through either command (docs/document-format.md section 2).
//!
//! - date: argument > front matter `date` > the header block's `Date:` / `Sent:` / `Created:` / `Meeting date:` (ISO date in it,
//!   else an RFC 2822 date) > the file name (`YYYY-MM-DD` or `YYYYMMDD`, digit-bounded) > the file's mtime (UTC) > today (local
//!   day, a pasted text). Labels: `argument`, `front_matter`, `header`, `file_name`, `file_mtime`, `today` (WSC-11, WSC-12, WSC-18).
//! - title: argument > front matter `title` > the header block's `Subject:` > a first non-empty line starting with `#`, each cut
//!   to 200 characters (WSC-18, WSC-19).
//! - flags: the merged set is checked (WSC-13); `possible_hr` is accepted and dropped in both (HR-0).
//! - fidelity: a front-matter fidelity is checked in both (WSC-14).
//! - external key: a key over 512 characters taken from the path becomes `sha256:<64 hex>` of it; one given in the front matter
//!   (or as an argument) over 512 characters is refused (WSC-27).

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::LazyLock;
use tks_pull::pyjson::{py_str, truthy};
use tks_pull::pyrx::Regex;
use tks_pull::pystr;

use crate::add::{header_block, rfc2822_day};
use crate::pipeline::{DOC_FLAGS, FIDELITIES, utc_day};

/// The longest external key `documents.put` accepts, in characters.
pub const MAX_KEY_CHARS: usize = 512;

static ISO: LazyLock<Regex> = LazyLock::new(|| Regex::constant(r"(?<!\d)(\d{4})-(\d{2})-(\d{2})(?!\d)", 0));
static COMPACT_DATE: LazyLock<Regex> =
    LazyLock::new(|| Regex::constant(r"(?<!\d)(\d{4})(\d{2})(\d{2})(?!\d)", 0));
static YMD: LazyLock<Regex> = LazyLock::new(|| Regex::constant(r"\d{4}-\d{2}-\d{2}", 0));

fn chars(s: &str) -> Vec<char> {
    s.chars().collect()
}

/// A date given as an argument or in the front matter must be `YYYY-MM-DD`.
fn checked(v: &str, what: &str) -> Result<String, String> {
    if YMD.full(v) {
        Ok(v.to_string())
    } else {
        Err(format!("{what} {v:?} must be YYYY-MM-DD"))
    }
}

/// The date in a file name: `YYYY-MM-DD`, else `YYYYMMDD`, digit-bounded (WSC-12).
#[must_use]
pub fn file_name_date(path: &Path) -> Option<String> {
    let name = chars(
        &path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default(),
    );
    let m = ISO.search(&name).or_else(|| COMPACT_DATE.search(&name))?;
    let g = |i| m.text(&name, i).unwrap_or_default();
    Some(format!("{}-{}-{}", g(1), g(2), g(3)))
}

fn mtime_secs(p: &Path) -> i64 {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0))
}

/// The header block's date: the first of `date`, `sent`, `created`, `meeting date` that holds an ISO date or an RFC 2822 date.
fn header_date(body: &str) -> Option<String> {
    let hb = header_block(body);
    ["date", "sent", "created", "meeting date"].iter().find_map(|k| {
        let v = py_str(hb.get(*k)?);
        let vc = chars(&v);
        ISO.search(&vc)
            .map(|m| vc[m.start()..m.end()].iter().collect())
            .or_else(|| rfc2822_day(&v))
    })
}

/// `(date, date_source)` of a document (module doc). `explicit` is the `--date` argument, `path` the file (`None` for a pasted
/// text), `body` the text after the front matter.
pub fn doc_date(
    body: &str,
    front: &Map<String, Value>,
    explicit: Option<&str>,
    path: Option<&Path>,
) -> Result<(String, &'static str), String> {
    if let Some(d) = explicit.filter(|d| !d.is_empty()) {
        return Ok((checked(d, "--date")?, "argument"));
    }
    if let Some(d) = front.get("date").filter(|v| truthy(v)).map(py_str) {
        return Ok((checked(&d, "front matter date")?, "front_matter"));
    }
    if let Some(d) = header_date(body) {
        return Ok((d, "header"));
    }
    if let Some(p) = path {
        if let Some(d) = file_name_date(p) {
            return Ok((d, "file_name"));
        }
        return Ok((utc_day(mtime_secs(p)), "file_mtime"));
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    // DY-2: the user's local day, the day a pulled document of this moment is dated (`make_doc.local_date`)
    Ok((tks_pull::tz::local_day(i64::try_from(now).unwrap_or(0)), "today"))
}

/// The title a body gives: its header block's `Subject:`, else a first non-empty line (of the first 10) starting with `#`; cut
/// to 200 characters.
#[must_use]
pub fn guess_title(body: &str) -> Option<String> {
    if let Some(s) = header_block(body)
        .get("subject")
        .map(py_str)
        .filter(|s| !s.is_empty())
    {
        return Some(pystr::head(&s, 200));
    }
    let first = pystr::splitlines(body)
        .into_iter()
        .take(10)
        .map(|l| pystr::strip(l).to_string())
        .find(|l| !l.is_empty())
        .unwrap_or_default();
    if first.starts_with('#') {
        let t = pystr::head(pystr::strip(first.trim_start_matches('#')), 200);
        return (!t.is_empty()).then_some(t);
    }
    None
}

/// The title of a document (module doc).
#[must_use]
pub fn doc_title(body: &str, front: &Map<String, Value>, explicit: Option<&str>) -> Option<String> {
    explicit
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .or_else(|| front.get("title").filter(|v| truthy(v)).map(py_str))
        .or_else(|| guess_title(body))
}

/// The front matter's flags.
#[must_use]
pub fn front_flags(front: &Map<String, Value>) -> Vec<String> {
    front
        .get("flags")
        .and_then(Value::as_array)
        .map(|a| a.iter().map(py_str).collect())
        .unwrap_or_default()
}

/// Check a merged flag set (WSC-13) and drop `possible_hr` (HR-0: accepted, no effect).
pub fn check_flags(mut fl: BTreeSet<String>) -> Result<BTreeSet<String>, String> {
    let bad: Vec<&str> = fl
        .iter()
        .map(String::as_str)
        .filter(|f| !DOC_FLAGS.contains(f))
        .collect();
    if !bad.is_empty() {
        return Err(format!(
            "unknown document flag(s) {} (allowed: {})",
            bad.join(", "),
            DOC_FLAGS.join(", ")
        ));
    }
    fl.remove("possible_hr");
    Ok(fl)
}

/// The front matter's fidelity, checked (WSC-14); `None` when not given.
pub fn front_fidelity(front: &Map<String, Value>) -> Result<Option<String>, String> {
    match front.get("fidelity").filter(|v| truthy(v)).map(py_str) {
        Some(f) if !FIDELITIES.contains(&f.as_str()) => Err(format!(
            "front matter fidelity {f:?} is not one of {}",
            FIDELITIES.join(", ")
        )),
        other => Ok(other),
    }
}

/// A key given by a person (argument or front matter): at most 512 characters.
pub fn check_key(k: &str, what: &str) -> Result<String, String> {
    if k.chars().count() > MAX_KEY_CHARS {
        Err(format!(
            "{what} is {} characters, over the {MAX_KEY_CHARS} a document key may have",
            k.chars().count()
        ))
    } else {
        Ok(k.to_string())
    }
}

/// A key derived from a path (WSC-27): the path itself, or `sha256:<64 hex>` of it when it is over 512 characters.
#[must_use]
pub fn path_key(k: &str) -> String {
    if k.chars().count() > MAX_KEY_CHARS {
        let mut h = Sha256::new();
        h.update(k.as_bytes());
        format!("sha256:{}", tks_pull::make_doc::hex_encode(&h.finalize()))
    } else {
        k.to_string()
    }
}
