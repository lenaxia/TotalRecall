//! The design-document drop folder (BR-1), the built-in `drop_folder` adapter of a daily source (`spec/source-adapter.md`). The
//! owner saves an exported design document (markdown, text or HTML) into one directory: the source's `folder`, else
//! `design_inbox` of `pull_sources.json`, else [`DEFAULT_DIR`]; `tks daily candidates --source <name>` lists the files changed
//! since the source's window and `take --source <name> --key <file name>` turns one into the metadata [`crate::make_doc::make`]
//! takes, as an adapter's documents are. No network code and no agent retypes a body.
//!
//! A file may start with header lines, `Key: value` up to the first line that is not one (`Url`, `Id`, `Title`, `Updated`, `Date`,
//! `From`, `Source`, and `Subject` for `Title`; a blank line after them is dropped). `Url` is the external key (the doc URL; without it the key is
//! `inbox:design/<file name>`), `Id` an earlier source id (the id of the document tool the file was exported from: the file becomes the next revision of that
//! document),
//! `Updated` the last update (ISO; default the file's mtime), whose Pacific day is the document date unless `Date` gives it.

use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use tks_core::SortDyn;

use crate::fetch::FetchError;
use crate::make_doc::{self, Excludes};
use crate::pyjson::{py_str, str_or_empty, truthy};

/// Where the drop folder is when `pull_sources.json` names none.
pub const DEFAULT_DIR: &str = "~/tks-inbox/design";
/// The file kinds the folder takes (lower case).
pub const EXTS: [&str; 5] = ["md", "markdown", "txt", "html", "htm"];
/// The per-document limit of `tks add` (`MAX_DOC_BYTES`): a larger file is listed as dropped `too_large`.
pub const MAX_BYTES: u64 = 1024 * 1024;
/// The header keys a file may start with.
/// `Subject` is `Title` as the store writes it, so a document saved in the store's own header form round-trips.
/// D47: `Automated` (`yes` / `true`: the file holds only automated activity), `To` (direct recipients, `;`-separated), `Assignee`
/// and `Created` (the item's creation time, ISO) are facts the automation rule and the deadline reader use.
pub const HEADER_KEYS: [&str; 12] = [
    "url",
    "id",
    "title",
    "subject",
    "updated",
    "date",
    "from",
    "source",
    "automated",
    "to",
    "assignee",
    "created",
];
/// How much of a file the listing reads for its header.
const HEAD_BYTES: usize = 4096;

type R<T> = Result<T, FetchError>;

fn refused<T>(m: impl Into<String>) -> R<T> {
    Err(FetchError::Refused(m.into()))
}

/// `~` and `~/` expanded with `$HOME`.
fn expand(p: &str) -> PathBuf {
    match (p.strip_prefix('~'), std::env::var_os("HOME")) {
        (Some(rest), Some(h)) if rest.is_empty() || rest.starts_with('/') => {
            PathBuf::from(format!("{}{rest}", h.to_string_lossy()))
        }
        _ => PathBuf::from(p),
    }
}

/// The drop folder of a `pull_sources.json` value and a source's configuration (its `folder` wins).
#[must_use]
pub fn dir_of(src: &Value, spec: &Value) -> PathBuf {
    expand(
        &spec
            .get("folder")
            .filter(|v| truthy(v))
            .or_else(|| src.get("design_inbox").filter(|v| truthy(v)))
            .map_or_else(|| DEFAULT_DIR.to_string(), py_str),
    )
}

/// A key is a plain file name of the folder: `[A-Za-z0-9][A-Za-z0-9._-]{0,119}` with one of [`EXTS`]. Anything else (a path, a
/// dot file, a space) is no key, so `take` never reads outside the folder.
#[must_use]
pub fn valid_key(name: &str) -> bool {
    let ok_chars = name.len() <= 120
        && name.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    ok_chars && ext_of(name).is_some_and(|e| EXTS.contains(&e.as_str()))
}

fn ext_of(name: &str) -> Option<String> {
    let (stem, e) = name.rsplit_once('.')?;
    (!stem.is_empty()).then(|| e.to_ascii_lowercase())
}

fn is_html(name: &str) -> bool {
    matches!(ext_of(name).as_deref(), Some("html" | "htm"))
}

/// The header of a file and the rest of its text: `{key (lower case): value}` of the leading `Key: value` lines.
#[must_use]
pub fn split_header(text: &str) -> (Map<String, Value>, String) {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut head = Map::new();
    let mut rest = text;
    loop {
        let (line, after) = rest.split_once('\n').unwrap_or((rest, ""));
        let line = line.trim_end_matches('\r');
        let Some((k, v)) = line.split_once(':') else { break };
        let k = k.trim().to_ascii_lowercase();
        let v = v.trim();
        if !HEADER_KEYS.contains(&k.as_str()) || v.is_empty() || head.contains_key(&k) {
            break;
        }
        head.insert(k, json!(v));
        rest = after;
        if rest.is_empty() {
            break;
        }
    }
    if !head.is_empty() {
        rest = rest
            .strip_prefix("\r\n")
            .or_else(|| rest.strip_prefix('\n'))
            .unwrap_or(rest);
    }
    (head, rest.to_string())
}

/// The external key and the source id of a file: `Url` (else `inbox:design/<name>`), and `Id` when it gives one.
fn keys_of(name: &str, head: &Map<String, Value>) -> (String, Option<String>) {
    let key = head
        .get("url")
        .map_or_else(|| format!("inbox:design/{name}"), py_str);
    (key, head.get("id").map(py_str))
}

/// The title: `Title`, else the first markdown heading, else the HTML `<title>`, else the file name without its extension.
fn title_of(name: &str, head: &Map<String, Value>, body: &str) -> String {
    if let Some(t) = head.get("title").or_else(|| head.get("subject")) {
        return py_str(t);
    }
    if is_html(name) {
        let low = body.to_ascii_lowercase();
        if let (Some(a), Some(b)) = (low.find("<title>"), low.find("</title>"))
            && a + 7 <= b
            && let Some(t) = body.get(a + 7..b)
            && !t.trim().is_empty()
        {
            return crate::pystr::one_line(t.trim());
        }
    } else if let Some(h) = body
        .lines()
        .map(str::trim)
        .find(|l| l.starts_with('#') && !l.trim_start_matches('#').trim().is_empty())
    {
        return h.trim_start_matches('#').trim().to_string();
    }
    name.rsplit_once('.').map_or(name, |(s, _)| s).to_string()
}

fn secs_of(t: std::time::SystemTime) -> i64 {
    t.duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_secs()).ok())
        .unwrap_or(0)
}

/// One regular file of the folder: `(mtime, max(mtime, ctime), size)`. A symlink or anything that is not a regular file is `None`.
fn stat(p: &Path) -> Option<(i64, i64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::symlink_metadata(p).ok()?;
    if !m.file_type().is_file() {
        return None;
    }
    let mt = m.modified().map_or(0, secs_of);
    // GE-1: under a pinned clock no file changed after it (a copy's ctime is the copy's own time)
    let changed = mt.max(m.ctime());
    Some((
        mt,
        make_doc::fixed_now().map_or(changed, |t| changed.min(t)),
        m.len(),
    ))
}

fn bump(d: &mut Map<String, Value>, why: &str) {
    let n = d.get(why).and_then(Value::as_i64).unwrap_or(0) + 1;
    d.insert(why.into(), json!(n));
}

fn read_head(p: &Path) -> String {
    use std::io::Read as _;
    let mut buf = vec![0u8; HEAD_BYTES];
    let n = std::fs::File::open(p)
        .and_then(|mut f| f.read(&mut buf))
        .unwrap_or(0);
    buf.truncate(n);
    String::from_utf8_lossy(&buf).into_owned()
}

/// `list`: the files of the drop folder whose last change (`max(mtime, ctime)`, so a file copied in with its old mtime is still
/// new) is after `since` (ISO UTC). Drops, counted by reason: `bad_name`, `too_large`, `before_window`, `excluded` (the key, the
/// id or the title matches an exclusion), `known_unchanged` (a known source id whose stored revision is newer than the file's
/// update). `last` is the listing time of a candidate, `updated` the update the document date comes from. A folder that does not
/// exist lists nothing and says so (`folder_missing`), so the source is `ok` until the owner makes it.
pub fn list(
    src: &Value,
    spec: &Value,
    rules: Option<&Excludes>,
    since: &str,
    known: &Value,
    limit: usize,
) -> R<Value> {
    let dir = dir_of(src, spec);
    let source = spec.get("name").map_or_else(|| "design".to_string(), py_str);
    let Some(since_s) = crate::chatkey::secs_of_iso(since) else {
        return refused(format!("since {since:?} is not an ISO time"));
    };
    let mut dropped = Map::new();
    let mut cands = Vec::new();
    let rd = match std::fs::read_dir(&dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(
                json!({"source": source, "folder": dir.to_string_lossy(), "folder_missing": true, "candidates": [], "dropped": {}, "truncated": false}),
            );
        }
        Err(e) => return refused(format!("{}: {e}", dir.display())),
    };
    let mut names: Vec<String> = rd
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.'))
        .collect();
    names.sort_dyn();
    for name in names {
        if !valid_key(&name) {
            bump(&mut dropped, "bad_name");
            continue;
        }
        let p = dir.join(&name);
        let Some((mt, changed, size)) = stat(&p) else {
            bump(&mut dropped, "bad_name");
            continue;
        };
        if size > MAX_BYTES {
            bump(&mut dropped, "too_large");
            continue;
        }
        if changed <= since_s {
            bump(&mut dropped, "before_window");
            continue;
        }
        let (head, body) = split_header(&read_head(&p));
        let (key, id) = keys_of(&name, &head);
        let title = title_of(&name, &head, &body);
        let mut ks = vec![name.clone(), key.clone()];
        ks.extend(id.clone());
        if rules.is_some_and(|r| make_doc::match_excludes(r, &ks, &title, &body).is_some()) {
            bump(&mut dropped, "excluded");
            continue;
        }
        let updated = head.get("updated").map_or_else(|| make_doc::iso_of(mt), py_str);
        let known_entry = [Some(&key), id.as_ref()]
            .into_iter()
            .flatten()
            .find_map(|k| known.get(k).filter(|v| truthy(v)));
        if let Some(m) = known_entry.and_then(|e| e.get("modified")).filter(|v| truthy(v))
            && crate::pystr::head(&updated, 10) < crate::pystr::head(&py_str(m), 10)
        {
            bump(&mut dropped, "known_unchanged");
            continue;
        }
        cands.push(
            json!({"key": name, "last": make_doc::iso_of(changed), "updated": updated, "title": title, "external_key": key, "bytes": size}),
        );
    }
    cands.sort_by_key_dyn(|a| str_or_empty(a.get("last")));
    let mut truncated = false;
    if limit > 0 && cands.len() > limit {
        dropped.insert("over_limit".into(), json!(cands.len() - limit));
        cands.truncate(limit);
        truncated = true;
    }
    Ok(
        json!({"source": source, "folder": dir.to_string_lossy(), "candidates": cands, "dropped": dropped, "truncated": truncated}),
    )
}

/// `fetch` of one drop-folder file: the `design_doc` metadata (`body_text`, or `body_html` for an HTML file, inside it).
/// The source's `header_source` and `name_prefix` (the `Source:` line and file prefix of its documents) and its `add_kind` (D18: the
/// front-matter `kind`) are carried in the metadata.
pub fn meta_for(src: &Value, spec: &Value, name: &str) -> R<Value> {
    if !valid_key(name) {
        return refused(format!(
            "{name:?} is no drop-folder file name ([A-Za-z0-9][A-Za-z0-9._-]*, one of {})",
            EXTS.join(", ")
        ));
    }
    let p = dir_of(src, spec).join(name);
    let Some((mt, _, size)) = stat(&p) else {
        return refused(format!("{} is not a regular file", p.display()));
    };
    if size > MAX_BYTES {
        return refused(format!("{} is larger than {MAX_BYTES} bytes", p.display()));
    }
    let bytes = std::fs::read(&p).map_err(|e| FetchError::Refused(format!("{}: {e}", p.display())))?;
    let text =
        String::from_utf8(bytes).map_err(|_| FetchError::Refused(format!("{} is not UTF-8", p.display())))?;
    let (head, body) = split_header(&text);
    let (key, id) = keys_of(name, &head);
    let updated = head.get("updated").map_or_else(|| make_doc::iso_of(mt), py_str);
    let mut meta = Map::new();
    meta.insert("kind".into(), json!("design_doc"));
    meta.insert("external_key".into(), json!(key));
    if let Some(i) = id {
        meta.insert("id".into(), json!(i));
    }
    meta.insert("subject".into(), json!(title_of(name, &head, &body)));
    meta.insert(
        "from".into(),
        head.get("from")
            .cloned()
            .or_else(|| src.get("owner_login").filter(|v| truthy(v)).cloned())
            .unwrap_or_else(|| json!("unknown")),
    );
    if let Some(s) = head.get("source") {
        meta.insert("source".into(), s.clone());
    }
    for k in ["header_source", "name_prefix", "add_kind"] {
        if let Some(v) = spec.get(k).filter(|v| truthy(v)) {
            meta.insert(k.into(), v.clone());
        }
    }
    if let Some(a) = head.get("automated") {
        let a = py_str(a).trim().to_lowercase();
        meta.insert(
            "automated".into(),
            json!(matches!(a.as_str(), "yes" | "true" | "1")),
        );
    }
    if let Some(t) = head.get("to") {
        let to: Vec<String> = py_str(t)
            .split(';')
            .map(|x| x.trim().to_string())
            .filter(|x| !x.is_empty())
            .collect();
        meta.insert("to".into(), json!(to));
    }
    if let Some(a) = head.get("assignee") {
        meta.insert("assignee".into(), a.clone());
    }
    if let Some(c) = head.get("created") {
        meta.insert("created_at".into(), c.clone());
    }
    meta.insert("updated".into(), json!(updated));
    match head.get("date") {
        Some(d) => meta.insert("date".into(), d.clone()),
        None => meta.insert("received_at".into(), json!(updated)),
    };
    meta.insert(
        if is_html(name) { "body_html" } else { "body_text" }.into(),
        json!(body),
    );
    Ok(Value::Object(meta))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_plain_names() {
        for ok in ["a.md", "Design-2030_v2.html", "x.TXT", "9.markdown"] {
            assert!(valid_key(ok), "{ok}");
        }
        for bad in [
            "",
            ".a.md",
            "../a.md",
            "a/b.md",
            "a b.md",
            "a.pdf",
            "a",
            ".md",
            "-a.md",
            &"a".repeat(120),
        ] {
            assert!(!valid_key(bad), "{bad}");
        }
    }

    #[test]
    fn header_lines_stop_at_the_first_other_line() {
        let (h, rest) =
            split_header("Url: https://x.example/d/1\nTitle: Plan\n\n# Plan\nbody: not a header\n");
        assert_eq!(h.get("url"), Some(&json!("https://x.example/d/1")));
        assert_eq!(h.get("title"), Some(&json!("Plan")));
        assert_eq!(rest, "# Plan\nbody: not a header\n");
        let (h, rest) = split_header("# Plan\nUrl: later\n");
        assert!(h.is_empty());
        assert_eq!(rest, "# Plan\nUrl: later\n");
        let (h, _) = split_header("Note: free text\nUrl: x\n");
        assert!(h.is_empty());
    }
}
