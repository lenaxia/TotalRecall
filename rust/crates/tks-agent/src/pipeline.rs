//! `tks_agent/pipeline.py`: ingest -> plan -> drain -> reconcile -> apply -> report, as calls to Level 1; the dry-run estimate; the
//! review pack, its terminal loop and its apply. Resumable by construction: Level 1 holds the state; `state.json` only remembers which
//! documents were reconciled and the external key of each path. The report holds ids, counts and sizes, no text.

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::io::{BufRead, Write};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use tks_core::SortDyn;
use tks_pull::make_doc::hex_encode;
use tks_pull::pyjson::{py_str, str_or_empty, truthy};
use tks_pull::pyrx::Regex;
use tks_sdk::TksError;

use crate::client::L1;
use crate::drain::{Drain, DrainOptions, DrainResult, FlagCache};
use crate::runlog::ProgressLog;
use crate::transports::{ConfigError, ModelTransport};

pub const MAX_DOC_BYTES: u64 = 1024 * 1024;
/// WSC-2: the suffixes a directory walk keeps (`""` = no suffix), each once.
const TEXT_SUFFIXES: [&str; 11] = [
    ".md",
    ".txt",
    ".text",
    ".markdown",
    ".eml",
    ".log",
    ".csv",
    ".html",
    ".htm",
    ".json",
    "",
];
const FRONT_KEYS: [&str; 6] = ["date", "fidelity", "title", "flags", "external_key", "kind"];
pub const FIDELITIES: [&str; 4] = ["DESIGN_DOC", "RAW_TRANSCRIPT", "STT_SUMMARY", "DERIVED"];
pub const DOC_FLAGS: [&str; 4] = ["possible_hr", "sensitive", "draft", "generated"];
static FRONT_LINE: LazyLock<Regex> = LazyLock::new(|| Regex::constant(r"([A-Za-z_]+):\s*(.*)", 0));
/// WSC-6: any other `key: value` line (digits, `-` in the key) is an unknown key to report, not prose.
static FRONT_OTHER_KEY: LazyLock<Regex> =
    LazyLock::new(|| Regex::constant(r"\s*([A-Za-z_][A-Za-z0-9_-]*)\s*:.*", 0));
/// WSC-10: one item of a YAML block list under `flags:`.
static FLAG_ITEM: LazyLock<Regex> = LazyLock::new(|| Regex::constant(r"\s*-\s+(.*)", 0));
pub const SHOW_HELD: &str = "show held";

/// A failure of a pipeline step: a configuration the user must fix, or a Level-1 error.
#[derive(Debug, Clone)]
pub enum PipeError {
    Config(ConfigError),
    L1(TksError),
    /// an exception the reference does not catch (exit 1): the last line of its traceback, e.g.
    /// `FileNotFoundError: [Errno 2] No such file or directory: '<path>'`
    Uncaught(String),
}

impl From<ConfigError> for PipeError {
    fn from(e: ConfigError) -> Self {
        Self::Config(e)
    }
}

impl From<TksError> for PipeError {
    fn from(e: TksError) -> Self {
        Self::L1(e)
    }
}

pub type PResult<T> = Result<T, PipeError>;

/// `write_json_atomic(path, obj)`: `indent=1, sort_keys=True`, 0600, parent 0700.
pub fn write_json_atomic(path: &Path, obj: &Value) -> std::io::Result<()> {
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p)?;
        let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700));
    }
    tks_pull::make_doc::write_private(
        path,
        &tks_core::pyjson::Dumps::default()
            .indent(1)
            .sorted(true)
            .dumps(obj),
    )
}

/// `read_json(path, default)`.
#[must_use]
pub fn read_json(path: &Path, default: Value) -> Value {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| tks_core::json::parse_str(&t).ok())
        .unwrap_or(default)
}

/// `json.dumps(x, sort_keys=True)`.
#[must_use]
pub fn dumps_sorted(x: &Value) -> String {
    tks_core::pyjson::Dumps::default().sorted(true).dumps(x)
}

/// `hashlib.sha256(s).hexdigest()[:n]`.
#[must_use]
pub fn sha_hex(s: &str, n: usize) -> String {
    hex_encode(&Sha256::digest(s.as_bytes()))[..n].to_string()
}

/// One front-matter line that was not read (WSC-6): its 1-based line number in the file (the opening `---` is line 1), the key it
/// names (`None` when the line is not `key: value` at all) and the line as written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrontWarning {
    pub line: usize,
    pub key: Option<String>,
    pub text: String,
}

impl FrontWarning {
    /// The one-line warning: names the line number, the key and the line.
    #[must_use]
    pub fn message(&self) -> String {
        match &self.key {
            Some(k) => {
                let hint = if FRONT_KEYS.contains(&k.to_lowercase().as_str()) {
                    format!("keys are lower case: did you mean `{}`?", k.to_lowercase())
                } else {
                    format!("the keys are {}", FRONT_KEYS.join(", "))
                };
                format!(
                    "front matter line {}: unknown key `{k}` ignored (`{}`); {hint}",
                    self.line, self.text
                )
            }
            None => format!(
                "front matter line {}: `{}` is not `key: value`, so the block was not read and stays in the document text",
                self.line, self.text
            ),
        }
    }
}

/// What [`read_front_matter`] found: the map, the text without the block, and the lines it did not read.
#[derive(Debug, Clone, Default)]
pub struct FrontMatter {
    pub meta: Map<String, Value>,
    pub body: String,
    pub warnings: Vec<FrontWarning>,
}

/// `parse_front_matter(text)` -> (meta, text without it); the warnings are dropped (see [`read_front_matter`]).
#[must_use]
pub fn parse_front_matter(text: &str) -> (Map<String, Value>, String) {
    let fm = read_front_matter(text);
    (fm.meta, fm.body)
}

/// Read the front matter of `text` (docs/document-format.md section 1).
///
/// WSC-7: a leading UTF-8 BOM does not hide it; WSC-5: CRLF and lone CR line ends are read as LF (the body after a block read
/// this way is returned with LF line ends, as `documents.put` stores it anyway). WSC-4: an empty block (`---` on the line after
/// the opening one) is front matter; WSC-8: so is a block whose closing `---` ends the text without a newline. WSC-9: a value in
/// one matching pair of quotes loses that pair only ([`unquote`]); WSC-10: so does each item of `flags`, written inline or as a
/// YAML block list. WSC-6: a line naming a key other than the six (an upper-case
/// `Date:` included) is skipped with a warning naming its line and key, and the rest of the block is still read. A line that is
/// not `key: value` at all means the block is not front matter (a `---` rule over prose): the text is returned unchanged, with
/// one warning when the block also held a known key (it was meant as front matter). A block with no known key at all (only
/// unknown `Key: value` lines, say a pasted mail header between two rules) is not front matter either and is kept silently. A text
/// without a block is returned as is.
#[must_use]
pub fn read_front_matter(text: &str) -> FrontMatter {
    let unchanged = || FrontMatter {
        meta: Map::new(),
        body: text.to_string(),
        warnings: Vec::new(),
    };
    let t = text.strip_prefix('\u{feff}').unwrap_or(text);
    // WSC-5: a block opened by `---` and any line end (LF, CRLF or a lone CR) is read with every line end as LF; the body is
    // returned that way too (`documents.put` stores it so anyway)
    if !(t.starts_with("---\n") || t.starts_with("---\r")) {
        return unchanged();
    }
    let norm = t.replace("\r\n", "\n").replace('\r', "\n");
    let rest = &norm[4..];
    // WSC-4: an empty block `---` right after the opening line; WSC-8: a closing `---` at the very end of the text
    let (block, body) = if let Some(b) = rest.strip_prefix("---\n") {
        ("", b)
    } else if rest == "---" {
        ("", "")
    } else if let Some(end) = rest.find("\n---\n") {
        (&rest[..end], &rest[end + 5..])
    } else if let Some(b) = rest.strip_suffix("\n---") {
        (b, "")
    } else {
        return unchanged();
    };
    let mut meta = Map::new();
    let mut warnings = Vec::new();
    let mut known = false;
    let mut not_kv: Option<FrontWarning> = None;
    // WSC-10: `flags:` with no value may be followed by a YAML block list (`  - draft`)
    let mut in_flags_list = false;
    for (i, line) in block.split('\n').enumerate() {
        if tks_pull::pystr::strip(line).is_empty() {
            continue;
        }
        let lc: Vec<char> = line.chars().collect();
        if in_flags_list && let Some(item) = FLAG_ITEM.fullmatch(&lc) {
            let item = item.text(&lc, 1).unwrap_or_default();
            let item = unquote(tks_pull::pystr::strip(&item));
            if !item.is_empty()
                && let Some(Value::Array(a)) = meta.get_mut("flags")
            {
                a.push(json!(item));
            }
            continue;
        }
        in_flags_list = false;
        let Some(m) = FRONT_LINE.fullmatch(&lc) else {
            if let Some(o) = FRONT_OTHER_KEY.fullmatch(&lc) {
                warnings.push(FrontWarning {
                    line: i + 2,
                    key: o.text(&lc, 1),
                    text: line.to_string(),
                });
                continue;
            }
            not_kv.get_or_insert(FrontWarning {
                line: i + 2,
                key: None,
                text: line.to_string(),
            });
            continue;
        };
        let k = m.text(&lc, 1).unwrap_or_default();
        if !FRONT_KEYS.contains(&k.as_str()) {
            warnings.push(FrontWarning {
                line: i + 2,
                key: Some(k),
                text: line.to_string(),
            });
            continue;
        }
        known = true;
        let v = m.text(&lc, 2).unwrap_or_default();
        let v = tks_pull::pystr::strip(&v);
        if k == "flags" {
            in_flags_list = v.is_empty();
            meta.insert(
                k,
                Value::Array(flag_items(v).into_iter().map(Value::String).collect()),
            );
        } else {
            // WSC-9: one matching pair of quotes is removed, not every quote at either end
            meta.insert(k, json!(unquote(v)));
        }
    }
    if let Some(w) = not_kv {
        let mut out = unchanged();
        if known {
            out.warnings.push(w);
        }
        return out;
    }
    if !known && !warnings.is_empty() {
        // only unknown keys (say a pasted `From:` / `Subject:` header between two rules): not front matter, the text is kept
        return unchanged();
    }
    FrontMatter {
        meta,
        body: body.to_string(),
        warnings,
    }
}

/// WSC-9: a value written in one matching pair of quotes loses that pair (YAML: `''` inside single quotes is one `'`, `\"` and
/// `\\` inside double quotes are `"` and `\`); any other value is kept as written (`'Q3' plan`, `Plan "B"`, a lone `"`).
#[must_use]
pub fn unquote(v: &str) -> String {
    let mut cs = v.chars();
    match (cs.next(), cs.next_back()) {
        (Some('\''), Some('\'')) => cs.as_str().replace("''", "'"),
        (Some('"'), Some('"')) => {
            let mut out = String::new();
            let mut it = cs.as_str().chars();
            while let Some(c) = it.next() {
                match (c, it.clone().next()) {
                    ('\\', Some(n @ ('"' | '\\'))) => {
                        out.push(n);
                        it.next();
                    }
                    _ => out.push(c),
                }
            }
            out
        }
        _ => v.to_string(),
    }
}

/// WSC-10: the items of a `flags:` value: `a, b`, `[a, b]`, `["a", 'b']` or one quoted list `"a, b"`; each item stripped and
/// unquoted, empty items dropped.
fn flag_items(v: &str) -> Vec<String> {
    let inner = v
        .strip_prefix('[')
        .and_then(|x| x.strip_suffix(']'))
        .map_or(v, tks_pull::pystr::strip);
    let whole = unquote(inner);
    let q = inner.chars().next();
    let inner = if whole != inner && q.is_some_and(|q| !whole.contains(q)) {
        whole
    } else {
        inner.to_string()
    };
    inner
        .split(',')
        .map(|x| unquote(tks_pull::pystr::strip(x)))
        .filter(|x| !x.is_empty())
        .collect()
}

/// `YYYY-MM-DD` of a Unix time in UTC.
#[must_use]
pub fn utc_day(secs: i64) -> String {
    tks_pull::make_doc::iso_of(secs)[..10].to_string()
}

/// `doc_date(path, front, explicit)` -> (date, source): the shared rule of `add` and `ingest` ([`crate::doc_args::doc_date`]),
/// for a file whose body has no header block.
pub fn doc_date(
    path: &Path,
    front: &Map<String, Value>,
    explicit: Option<&str>,
) -> Result<(String, &'static str), String> {
    crate::doc_args::doc_date("", front, explicit, Some(path))
}

fn suffix_of(p: &Path) -> String {
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    // pathlib suffix: the part from the last dot, unless the name starts with it or ends with it
    match name.rfind('.') {
        Some(i) if i > 0 && i + 1 < name.len() => name[i..].to_lowercase(),
        _ => String::new(),
    }
}

/// One entry the walk or ingest did not store (D22): the path, the `skipped` counter it is counted under, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skip {
    pub path: PathBuf,
    pub reason: &'static str,
    pub detail: String,
}

impl Skip {
    fn new(path: &Path, reason: &'static str, detail: impl Into<String>) -> Self {
        Self {
            path: path.to_path_buf(),
            reason,
            detail: detail.into(),
        }
    }

    /// `{path, reason, detail}`.
    #[must_use]
    pub fn to_json(&self) -> Value {
        json!({"path": self.path.to_string_lossy(), "reason": self.reason, "detail": self.detail})
    }
}

/// The walk of one directory named on the command line (D22). A directory is entered once, by `(device, inode)`: reached again
/// through a link it is a skip (`symlink_loop` when it is the directory itself or one above it, `duplicate_dir` when it was
/// walked under another path), so a link cycle ends. Hidden entries (a name starting with `.`) are skipped whole, a file of
/// another suffix is `suffix`, a dangling link `missing`, an entry that cannot be read `unreadable`, anything that is neither a
/// file nor a directory `not_a_file`; each is reported.
struct Walk<'a> {
    seen: std::collections::HashMap<(u64, u64), PathBuf>,
    files: Vec<PathBuf>,
    skips: &'a mut Vec<Skip>,
}

impl Walk<'_> {
    fn dir(&mut self, dir: &Path, stack: &mut Vec<(u64, u64)>) {
        let rd = match std::fs::read_dir(dir) {
            Ok(rd) => rd,
            Err(e) => {
                self.skips
                    .push(Skip::new(dir, "unreadable", e.kind().to_string()));
                return;
            }
        };
        let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        entries.sort_dyn();
        for p in entries {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            if name.starts_with('.') {
                self.skips.push(Skip::new(&p, "hidden", "a name starting with ."));
                continue;
            }
            let meta = match std::fs::metadata(&p) {
                Ok(m) => m,
                Err(e) => {
                    let link = std::fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_symlink());
                    if link && e.raw_os_error() == Some(40) {
                        // ELOOP: a link that resolves to itself
                        self.skips
                            .push(Skip::new(&p, "symlink_loop", "a link that resolves to itself"));
                    } else if link {
                        self.skips.push(Skip::new(&p, "missing", "a link to nothing"));
                    } else {
                        self.skips.push(Skip::new(&p, "unreadable", e.kind().to_string()));
                    }
                    continue;
                }
            };
            if meta.is_dir() {
                use std::os::unix::fs::MetadataExt as _;
                let id = (meta.dev(), meta.ino());
                if stack.contains(&id) {
                    self.skips.push(Skip::new(
                        &p,
                        "symlink_loop",
                        "a link back to this directory or one above it",
                    ));
                } else if let Some(first) = self.seen.get(&id) {
                    self.skips.push(Skip::new(
                        &p,
                        "duplicate_dir",
                        format!("the same directory as {}", first.display()),
                    ));
                } else {
                    self.seen.insert(id, p.clone());
                    stack.push(id);
                    self.dir(&p, stack);
                    stack.pop();
                }
            } else if meta.is_file() {
                if TEXT_SUFFIXES.contains(&suffix_of(&p).as_str()) {
                    self.files.push(p);
                } else {
                    self.skips.push(Skip::new(
                        &p,
                        "suffix",
                        format!("suffix {:?} is not read", suffix_of(&p)),
                    ));
                }
            } else {
                self.skips
                    .push(Skip::new(&p, "not_a_file", "neither a file nor a directory"));
            }
        }
    }
}

/// `expand_paths(paths)`: files as given; directories walked ([`expand_paths_report`]), sorted.
#[must_use]
pub fn expand_paths(paths: &[String]) -> Vec<PathBuf> {
    expand_paths_report(paths).0
}

/// `expand_paths` and every entry the walk skipped, with its reason (D22, WSC-28). A path named on the command line is taken
/// whatever its suffix or name; a directory is walked recursively (text suffixes, no hidden parts, each directory once), its
/// files sorted.
#[must_use]
pub fn expand_paths_report(paths: &[String]) -> (Vec<PathBuf>, Vec<Skip>) {
    let mut out = Vec::new();
    let mut skips = Vec::new();
    for p in paths {
        let p = crate::config::expand_user(p);
        if p.is_dir() {
            use std::os::unix::fs::MetadataExt as _;
            let mut w = Walk {
                seen: std::collections::HashMap::new(),
                files: Vec::new(),
                skips: &mut skips,
            };
            let mut stack = Vec::new();
            if let Ok(m) = std::fs::metadata(&p) {
                w.seen.insert((m.dev(), m.ino()), p.clone());
                stack.push((m.dev(), m.ino()));
            }
            w.dir(&p, &mut stack);
            let mut keep = w.files;
            keep.sort_dyn();
            out.extend(keep);
        } else {
            out.push(p);
        }
    }
    (out, skips)
}

pub fn select_status(client: &L1, doc_ids: Option<&[String]>) -> Result<Vec<Value>, TksError> {
    let docs = |r: &Value| {
        r.get("documents")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let Some(ids) = doc_ids.filter(|d| !d.is_empty()) else {
        return Ok(docs(&client.call("tasks.status", &json!({}))?));
    };
    let mut uniq: Vec<String> = Vec::new();
    for d in ids {
        if !uniq.contains(d) {
            uniq.push(d.clone());
        }
    }
    match client.call("tasks.status", &json!({"doc_ids": uniq})) {
        Ok(r) => return Ok(docs(&r)),
        Err(e) if e.code != "NOT_FOUND" => return Err(e),
        Err(_) => {}
    }
    let mut out = Vec::new();
    for did in &uniq {
        match client.call("tasks.status", &json!({"doc_id": did})) {
            Ok(r) => out.extend(
                docs(&r)
                    .into_iter()
                    .filter(|d| d.get("doc_id").and_then(Value::as_str) == Some(did)),
            ),
            Err(e) if e.code != "NOT_FOUND" => return Err(e),
            Err(_) => {}
        }
    }
    Ok(out)
}

fn i(v: &Value, k: &str) -> i64 {
    v.get(k).and_then(Value::as_i64).unwrap_or(0)
}

/// The pipeline.
pub struct Pipeline<'a> {
    pub client: &'a L1,
    pub state_dir: PathBuf,
    pub defaults: Map<String, Value>,
    pub log: &'a ProgressLog,
    /// rows-a4 (item 8): the workspace root and the run directory when the post-passes run around the reconcile (an in-process client;
    /// `tks agent run` without `--no-postpass`); `None`: the reconcile alone, as before
    pub postpass: Option<(PathBuf, PathBuf)>,
    /// SEC-2: the secret shapes `ingest` redacts before `documents.put` (the built-ins; `cli` adds the workspace's `[secrets]`)
    pub secret_rules: tks_pull::redact::SecretRules,
}

impl std::fmt::Debug for Pipeline<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pipeline")
            .field("state_dir", &self.state_dir)
            .finish_non_exhaustive()
    }
}

/// `_iso(t)`.
#[must_use]
pub fn iso_now() -> String {
    tks_pull::make_doc::utc_now_iso()
}

impl<'a> Pipeline<'a> {
    #[must_use]
    pub fn new(
        client: &'a L1,
        state_dir: PathBuf,
        defaults: &Map<String, Value>,
        log: &'a ProgressLog,
    ) -> Self {
        let mut d = Map::new();
        d.insert("fidelity".into(), json!("STT_SUMMARY"));
        d.insert("flags".into(), json!([]));
        d.extend(defaults.clone());
        Self {
            client,
            state_dir,
            defaults: d,
            log,
            postpass: None,
            secret_rules: tks_pull::redact::SecretRules::builtin(),
        }
    }

    fn state_path(&self) -> PathBuf {
        self.state_dir.join("state.json")
    }

    #[must_use]
    pub fn load_state(&self) -> Value {
        let mut s = read_json(&self.state_path(), json!({}));
        if !s.is_object() {
            s = json!({});
        }
        if let Value::Object(m) = &mut s {
            m.entry("documents").or_insert(json!({}));
        }
        s
    }

    /// Save `s`, loaded as `base`: a read-modify-write under `state.json.lock` that keeps a concurrent writer's changes (DY-1).
    pub fn save_state(&self, base: &Value, s: &Value) -> std::io::Result<()> {
        crate::statefile::save_merged(
            &self.state_path(),
            base,
            s,
            |_| self.load_state(),
            write_json_atomic,
        )
        .map(drop)
    }

    /// `ingest(paths, fidelity, date, flags, key_root)`.
    #[allow(clippy::too_many_lines)]
    pub fn ingest(
        &self,
        paths: &[String],
        fidelity: Option<&str>,
        date: Option<&str>,
        flags: &[String],
        key_root: Option<&Path>,
    ) -> PResult<Value> {
        let fid = fidelity.map_or_else(|| py_str(&self.defaults["fidelity"]), str::to_string);
        if !FIDELITIES.contains(&fid.as_str()) {
            return Err(ConfigError(format!("fidelity must be one of {}", FIDELITIES.join(", "))).into());
        }
        let mut base: BTreeSet<String> = self
            .defaults
            .get("flags")
            .and_then(Value::as_array)
            .map(|a| a.iter().map(py_str).collect())
            .unwrap_or_default();
        base.extend(flags.iter().cloned());
        let bad: Vec<&String> = base.iter().filter(|f| !DOC_FLAGS.contains(&f.as_str())).collect();
        if !bad.is_empty() {
            return Err(ConfigError(format!(
                "unknown document flag(s) {} (allowed: {})",
                bad.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", "),
                DOC_FLAGS.join(", ")
            ))
            .into());
        }
        if let Some(d) = date.filter(|d| !d.is_empty()) {
            // a bad `--date` is the user's to fix before any file is read (it was found only at the first file)
            crate::doc_args::doc_date("", &Map::new(), Some(d), None).map_err(ConfigError)?;
        }
        let mut res = json!({"files": 0, "created": 0, "existing": 0, "revised": 0,
                             "skipped": {"changed": 0, "not_text": 0, "too_large": 0, "missing": 0, "other": 0},
                             "chunks": {"new": 0, "changed": 0, "unchanged": 0, "removed": 0}, "date_from_mtime": 0, "doc_ids": [], "items": []});
        let bump = |res: &mut Value, path: &[&str], by: i64| {
            let mut v = res;
            for p in path {
                v = &mut v[*p];
            }
            *v = json!(v.as_i64().unwrap_or(0) + by);
        };
        let mut state = self.load_state();
        let loaded = state.clone();
        let mut doc_of_key: Map<String, Value> = Map::new();
        if let Some(docs) = state.get("documents").and_then(Value::as_object) {
            for (k, v) in docs {
                if let Some(ek) = v.get("external_key").filter(|x| truthy(x)) {
                    doc_of_key.insert(py_str(ek), json!(k));
                }
            }
        }
        // D22: every entry not stored is counted under `skipped.<reason>` and listed in `skips` (path, reason, detail); a counter
        // other than the five is present only when it counts something
        let mut skips: Vec<Skip> = Vec::new();
        let (files, walk_skips) = expand_paths_report(paths);
        for sk in walk_skips {
            bump(&mut res, &["skipped", sk.reason], 1);
            skips.push(sk);
        }
        let mut skip = |res: &mut Value, f: &Path, reason: &'static str, detail: String| {
            bump(res, &["skipped", reason], 1);
            self.log.event(
                "warning",
                &[
                    ("what", json!(format!("file skipped: {reason}"))),
                    ("detail", json!(detail)),
                    ("file_index", res["files"].clone()),
                ],
            );
            skips.push(Skip::new(f, reason, detail));
        };
        for f in files {
            bump(&mut res, &["files"], 1);
            if !f.is_file() {
                skip(&mut res, &f, "missing", "no such file".into());
                continue;
            }
            if std::fs::metadata(&f).map_or(0, |m| m.len()) > MAX_DOC_BYTES {
                skip(&mut res, &f, "too_large", "document over 1 MiB skipped".into());
                continue;
            }
            let bytes = match std::fs::read(&f) {
                Ok(b) => b,
                Err(e) => {
                    skip(&mut res, &f, "unreadable", e.kind().to_string());
                    continue;
                }
            };
            let Ok(raw) = String::from_utf8(bytes) else {
                skip(&mut res, &f, "not_text", "not valid UTF-8".into());
                continue;
            };
            // WSC-5/6/7: BOM and CRLF are read; each front-matter line that is not read is a warning naming its line and key
            let fm = read_front_matter(&raw);
            let front_warnings: Vec<String> = fm.warnings.iter().map(FrontWarning::message).collect();
            for w in &front_warnings {
                self.log.event(
                    "warning",
                    &[("what", json!(w)), ("file_index", res["files"].clone())],
                );
            }
            let (front, text) = (fm.meta, fm.body);
            // SEC-2: each known secret shape (and a meeting-bridge credential) becomes `[REDACTED]` before the text is sent
            let (text, hidden) = tks_pull::redact::redact_for_store(&text, &self.secret_rules);
            if hidden > 0 {
                // the count only, never a value
                bump(
                    &mut res,
                    &["secrets_redacted"],
                    i64::try_from(hidden).unwrap_or(i64::MAX),
                );
            }
            if tks_pull::pystr::strip(&text).is_empty() {
                skip(&mut res, &f, "not_text", "no text after the front matter".into());
                continue;
            }
            // D21: the same date, flags, fidelity, title and key rules as `add` (`doc_args`); a front-matter value either refuses is
            // this file's skip (`bad_front_matter`), not the end of the whole run
            let mut fl = base.clone();
            fl.extend(crate::doc_args::front_flags(&front));
            let checked = crate::doc_args::doc_date(&text, &front, date, Some(&f)).and_then(|d| {
                let fl = crate::doc_args::check_flags(fl)?;
                let ff = crate::doc_args::front_fidelity(&front)?;
                let ek = match front.get("external_key").filter(|v| truthy(v)) {
                    Some(k) => Some(crate::doc_args::check_key(
                        &py_str(k),
                        "front matter external_key",
                    )?),
                    None => None,
                };
                Ok((d, fl, ff, ek))
            });
            let ((d, src), fl, front_fid, front_key) = match checked {
                Ok(x) => x,
                Err(e) => {
                    skip(&mut res, &f, "bad_front_matter", e);
                    continue;
                }
            };
            let abs = std::fs::canonicalize(&f).unwrap_or_else(|_| f.clone());
            let ek = match front_key {
                Some(k) => k,
                None => crate::doc_args::path_key(&match key_root {
                    Some(kr) => {
                        let kr = std::fs::canonicalize(kr).unwrap_or_else(|_| kr.to_path_buf());
                        abs.strip_prefix(&kr)
                            .map_err(|_| {
                                ConfigError(format!(
                                    "{} is not in the subpath of {}",
                                    abs.display(),
                                    kr.display()
                                ))
                            })?
                            .to_string_lossy()
                            .to_string()
                    }
                    None => abs.to_string_lossy().to_string(),
                }),
            };
            let mut args = Map::new();
            args.insert("external_key".into(), json!(ek));
            args.insert("text".into(), json!(text));
            args.insert("date".into(), json!(d));
            args.insert("fidelity".into(), json!(front_fid.unwrap_or_else(|| fid.clone())));
            if !fl.is_empty() {
                args.insert("flags".into(), json!(fl.iter().collect::<Vec<_>>()));
            }
            if let Some(t) = crate::doc_args::doc_title(&text, &front, None) {
                args.insert(
                    "title".into(),
                    json!(tks_pull::redact::redact_for_store(&t, &self.secret_rules).0),
                );
            }
            let mut cur = 0i64;
            if let Some(did) = doc_of_key.get(&ek) {
                cur = self
                    .client
                    .call("documents.get", &json!({"doc_id": did}))
                    .ok()
                    .and_then(|r| {
                        r.get("document")
                            .and_then(|d| d.get("revision"))
                            .and_then(Value::as_i64)
                    })
                    .unwrap_or(0);
            }
            let ident = if cur != 0 {
                json!([Value::Object(args.clone()), cur])
            } else {
                Value::Object(args.clone())
            };
            args.insert(
                "idempotency_key".into(),
                json!(format!("ing-{}", sha_hex(&dumps_sorted(&ident), 40))),
            );
            let r = match self.client.call("documents.put", &Value::Object(args)) {
                Ok(r) => r,
                Err(e) if e.code == "TOO_LARGE" => {
                    skip(&mut res, &f, "too_large", format!("documents.put: {}", e.code));
                    continue;
                }
                Err(e) => {
                    skip(&mut res, &f, "other", format!("documents.put failed: {}", e.code));
                    continue;
                }
            };
            let doc = r.get("document").cloned().unwrap_or_else(|| json!({}));
            let replayed = r
                .get("receipt")
                .and_then(|x| x.get("replayed"))
                .is_some_and(truthy);
            let new = r.get("created").is_some_and(truthy) && !replayed;
            let rd = r.get("revision_diff").cloned().unwrap_or(Value::Null);
            let revised = truthy(&rd)
                && !rd.get("unchanged").is_some_and(truthy)
                && r.get("revision_changed").is_some_and(truthy)
                && !replayed;
            if revised {
                bump(&mut res, &["revised"], 1);
                for k in ["new", "changed", "unchanged", "removed"] {
                    bump(
                        &mut res,
                        &["chunks", k],
                        rd.get("chunks")
                            .and_then(|c| c.get(k))
                            .and_then(Value::as_i64)
                            .unwrap_or(0),
                    );
                }
            } else {
                bump(&mut res, &[if new { "created" } else { "existing" }], 1);
            }
            bump(&mut res, &["date_from_mtime"], i64::from(src == "file_mtime"));
            let did = str_or_empty(doc.get("doc_id"));
            if let Some(a) = res["doc_ids"].as_array_mut() {
                a.push(json!(did));
            }
            let mut item = json!({"doc_id": did, "created": new, "date": d, "date_source": src, "flags": fl.iter().collect::<Vec<_>>()});
            if !front_warnings.is_empty() {
                item["warnings"] = json!(front_warnings);
            }
            if revised {
                item["revision"] = rd.get("revision").cloned().unwrap_or(Value::Null);
                item["chunks"] = rd.get("chunks").cloned().unwrap_or(Value::Null);
            }
            if let Some(a) = res["items"].as_array_mut() {
                a.push(item);
            }
            if let Some(docs) = state["documents"].as_object_mut() {
                let e = docs.entry(did.clone()).or_insert_with(|| json!({}));
                e["external_key"] = json!(ek);
            }
            doc_of_key.insert(ek, json!(did));
            self.log
                .event("ingest", &[("doc", json!(did)), ("created", json!(new))]);
        }
        drop(skip);
        if !skips.is_empty() {
            res["skips"] = Value::Array(skips.iter().map(Skip::to_json).collect());
        }
        self.save_state(&loaded, &state)
            .map_err(|e| ConfigError(format!("{}: {e}", self.state_path().display())))?;
        Ok(res)
    }

    pub fn status(&self) -> Result<Value, TksError> {
        let st = self.client.call("tasks.status", &json!({}))?;
        Ok(
            json!({"documents": st.get("documents").cloned().unwrap_or_else(|| json!([])), "attention": st.get("attention").cloned().unwrap_or_else(|| json!([]))}),
        )
    }

    /// Reviewed, and its relations steps answered when it has them.
    #[must_use]
    pub fn is_complete(d: &Value) -> bool {
        i(d, "chunks_total") > 0
            && i(d, "review_done") >= i(d, "chunks_total")
            && i(d, "relations_done") >= i(d, "relations_total")
    }

    pub fn select(&self, doc_ids: Option<&[String]>) -> Result<Vec<Value>, TksError> {
        select_status(self.client, doc_ids)
    }

    /// The dry run: plan, read the prompts, no transport.
    pub fn estimate(
        &self,
        opts: &DrainOptions,
        transport_local: Option<bool>,
        doc_ids: Option<&[String]>,
    ) -> Result<Value, TksError> {
        let flags = FlagCache::new(self.client);
        let mut plan_args = Map::new();
        plan_args.insert(
            "idempotency_key".into(),
            json!(format!("{}-plan-dry", opts.run_id)),
        );
        if let Some(d) = doc_ids.filter(|d| !d.is_empty()) {
            plan_args.insert("doc_ids".into(), json!(d));
        }
        let planned = self.client.call("tasks.plan", &Value::Object(plan_args))?;
        let mut by_doc: Map<String, Value> = Map::new();
        for wid in planned
            .get("work_item_ids")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
        {
            let w = self
                .client
                .call("tasks.get", &json!({"work_item_id": wid, "include_prompt": true}))?
                .get("work_item")
                .cloned()
                .unwrap_or_else(|| json!({}));
            by_doc.insert(str_or_empty(w.get("doc_id")), w);
        }
        let (mut steps_total, mut first_chars, mut est_total) = (0i64, 0i64, 0i64);
        let (mut withheld, mut items) = (Vec::new(), Vec::new());
        for d in self.select(doc_ids)? {
            let did = str_or_empty(d.get("doc_id"));
            let w = by_doc.get(&did).cloned().unwrap_or_else(|| json!({}));
            let pr = w.get("prompt").cloned().unwrap_or_else(|| json!({}));
            let chunks = i(&d, "chunks_total");
            let categorized = d.get("stage").and_then(Value::as_str) != Some("unplanned")
                || w.get("kind").and_then(Value::as_str) != Some("categorize_document");
            let mut remaining = i64::from(!categorized)
                + (chunks - i(&d, "extract_done")).max(0)
                + (chunks - i(&d, "review_done")).max(0)
                + (i(&d, "relations_total") - i(&d, "relations_done")).max(0);
            if chunks == 0 && !categorized {
                remaining = 1;
            }
            let mut item = json!({"doc_id": did, "stage": d.get("stage").cloned().unwrap_or(Value::Null), "chunks_total": chunks, "steps_remaining": remaining,
                                  "next_step": w.get("kind").cloned().unwrap_or(Value::Null), "next_prompt_chars": pr.get("chars").cloned().unwrap_or(Value::Null),
                                  "next_prompt_est_tokens": pr.get("estimated_tokens").cloned().unwrap_or(Value::Null)});
            let rev = d.get("revision").and_then(Value::as_i64).unwrap_or(1);
            let fl: Vec<String> = flags
                .of(&did)?
                .into_iter()
                .filter(|f| opts.blocked_flags.contains(f))
                .collect();
            if !fl.is_empty() {
                withheld.push(did.clone());
            }
            item["blocked_flags"] = json!(fl);
            if rev >= 2 {
                let ru = d.get("reuse").cloned().unwrap_or_else(|| json!({}));
                let rel_on = i(&d, "relations_total") > 0;
                let full = 1 + 2 * chunks + if rel_on { chunks } else { 0 };
                item["revision"] = json!(rev);
                item["chunks_reused"] = json!(i(&ru, "unchanged"));
                item["chunks_changed"] = json!(i(&ru, "changed"));
                item["chunks_new"] = json!(i(&ru, "new"));
                item["chunks_removed"] = json!(i(&ru, "removed"));
                item["steps_full_rerun"] = json!(full);
                if rel_on && chunks > i(&d, "relations_total") {
                    item["relations_missing_reused"] = json!(chunks - i(&d, "relations_total"));
                }
            }
            steps_total += remaining;
            first_chars += i(&pr, "chars");
            est_total += remaining * i(&pr, "chars");
            items.push(item);
        }
        withheld.sort_dyn();
        Ok(
            json!({"dry_run": true, "transport_calls": 0, "documents": items, "steps_estimated": steps_total, "first_prompt_chars": first_chars,
                  "prompt_chars_rough_total": est_total, "withheld_if_transport_not_local": withheld, "transport_local": transport_local,
                  "note": "steps = categorize + extract per chunk + review per chunk (+ relations per chunk once the document is categorized); later prompts depend on earlier answers, so the total is a rough figure (first-step prompt size x steps)"}),
        )
    }

    /// The run: plan, drain, reconcile, apply, report.
    pub fn run(
        &self,
        opts: &mut DrainOptions,
        transport: &dyn ModelTransport,
        doc_ids: Option<&[String]>,
        ingest: Option<&Value>,
        do_reconcile: bool,
        drain: Option<&Drain<'_>>,
    ) -> PResult<Value> {
        let t0 = crate::runlog::now_secs();
        let mut report = Map::new();
        report.insert("run_id".into(), json!(opts.run_id));
        report.insert("started_at".into(), json!(iso_now()));
        report.insert("dry_run".into(), json!(false));
        report.insert("client".into(), json!(self.client.kind));
        report.insert("transport".into(), json!(transport.name()));
        report.insert("transport_local".into(), json!(transport.local()));
        report.insert("allow_hr".into(), json!(false)); // HR-0: the key stays in the report; nothing opens a gate any more
        if let Some(ing) = ingest.and_then(Value::as_object) {
            report.insert(
                "ingest".into(),
                Value::Object(
                    ing.iter()
                        .filter(|(k, _)| *k != "items" && *k != "doc_ids")
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect(),
                ),
            );
        }
        self.log.event("phase", &[("phase", json!("plan"))]);
        let mut plan_args = Map::new();
        plan_args.insert("idempotency_key".into(), json!(format!("{}-plan", opts.run_id)));
        if let Some(d) = doc_ids.filter(|d| !d.is_empty()) {
            plan_args.insert("doc_ids".into(), json!(d));
        }
        let plan = self.client.call("tasks.plan", &Value::Object(plan_args))?;
        report.insert("plan".into(), json!({"created": plan.get("created").cloned().unwrap_or(Value::Null), "existing": plan.get("existing").cloned().unwrap_or(Value::Null),
                                            "by_kind": plan.get("by_kind").cloned().unwrap_or(Value::Null)}));
        self.log.event("phase", &[("phase", json!("drain"))]);
        if let Some(d) = doc_ids.filter(|d| !d.is_empty())
            && opts.doc_ids.as_ref().is_none_or(Vec::is_empty)
        {
            opts.doc_ids = Some(d.to_vec());
        }
        let dres = match drain {
            Some(d) => d.run(),
            None => Drain::new(self.client, transport, opts.clone(), self.log).run(),
        };
        report.insert("drain".into(), dres.to_dict());
        self.log.event("phase", &[("phase", json!("reconcile"))]);
        report.insert(
            "reconcile".into(),
            if do_reconcile {
                self.reconcile(doc_ids)?
            } else {
                Value::Null
            },
        );
        self.log.event("phase", &[("phase", json!("apply"))]);
        let summary = self.apply_summary(doc_ids, &dres)?;
        if let Value::Object(s) = summary {
            report.extend(s);
        }
        report.insert("finished_at".into(), json!(iso_now()));
        report.insert(
            "wall_seconds".into(),
            json!(((crate::runlog::now_secs() - t0) * 1000.0).round() / 1000.0),
        );
        let outcome = Self::outcome(&report);
        report.insert("outcome".into(), json!(outcome));
        let rep = Value::Object(report);
        let io = |e: std::io::Error| ConfigError(format!("{}: {e}", self.state_dir.display()));
        write_json_atomic(
            &self
                .state_dir
                .join("reports")
                .join(format!("{}.json", opts.run_id)),
            &rep,
        )
        .map_err(io)?;
        write_json_atomic(&self.state_dir.join("reports").join("latest.json"), &rep).map_err(io)?;
        Ok(rep)
    }

    fn reconcile(&self, doc_ids: Option<&[String]>) -> PResult<Value> {
        let mut state = self.load_state();
        let loaded = state.clone();
        let mut ready: Vec<String> = Vec::new();
        let mut sig: Map<String, Value> = Map::new();
        for dd in self.select(doc_ids)? {
            if Self::is_complete(&dd) && i(&dd, "needs_attention") == 0 {
                let did = str_or_empty(dd.get("doc_id"));
                let rec = state["documents"].get(&did).cloned().unwrap_or_else(|| json!({}));
                let rev = dd.get("revision").and_then(Value::as_i64).unwrap_or(1);
                if rec.get("reconciled_review_done") != dd.get("review_done")
                    || rec
                        .get("reconciled_revision")
                        .and_then(Value::as_i64)
                        .unwrap_or(1)
                        != rev
                {
                    ready.push(did.clone());
                    let mut s = json!([dd.get("review_done").cloned().unwrap_or(Value::Null), rev]);
                    // RP-2: a redone document's reconcile is a new request (its own idempotency key), not a replay of the last one
                    if let (Some(at), Some(a)) = (rec.get("redo"), s.as_array_mut()) {
                        a.push(at.clone());
                    }
                    sig.insert(did, s);
                }
            }
        }
        let mut tot = json!({"documents_reconciled": 0, "facts_stored": 0, "facts_staged": 0, "records_stored": 0, "records_merged": 0, "derived_facts": 0,
                             "clarifications_opened": 0, "issue_codes": {}, "complete": true});
        let sums: [&str; 7] = [
            "documents_reconciled",
            "facts_stored",
            "facts_staged",
            "records_stored",
            "records_merged",
            "derived_facts",
            "clarifications_opened",
        ];
        // rows-a4 (item 8): every path that reconciles a document runs the post-passes the daily finish runs (RX-6): their sidecars
        // (`stated_by.json` gives each record the day of the message it sits in) before the reconcile, the fix rules after the apply.
        // A document reconciled any other way (`tks agent run --docs`, a catch-up, a drain's own reconcile) kept the document's day on
        // every record of a multi-day thread.
        let side = match (&self.postpass, ready.is_empty()) {
            (Some((ws, dir)), false) => Some(crate::postpass::sidecars(ws, &ready, dir)),
            _ => None,
        };
        for chunk in ready.chunks(200) {
            let mut part: Vec<String> = chunk.to_vec();
            part.sort_dyn();
            let any_rev = part.iter().any(|x| sig[x][1].as_i64().unwrap_or(1) > 1);
            let any_redo = part.iter().any(|x| sig[x].get(2).is_some());
            let ident = if any_redo {
                Value::Array(
                    part.iter()
                        .map(|x| {
                            json!([
                                x,
                                sig[x][0],
                                sig[x][1],
                                sig[x].get(2).cloned().unwrap_or(Value::Null)
                            ])
                        })
                        .collect(),
                )
            } else if any_rev {
                Value::Array(part.iter().map(|x| json!([x, sig[x][0], sig[x][1]])).collect())
            } else {
                json!(part)
            };
            let key = format!("rec-{}", sha_hex(&tks_core::pyjson::dumps(&ident), 40));
            let r = self.client.call(
                "tasks.reconcile",
                &json!({"doc_ids": part, "idempotency_key": key}),
            )?;
            for k in sums {
                tot[k] = json!(i(&tot, k) + r.get(k).and_then(Value::as_i64).unwrap_or(0));
            }
            for iss in r
                .get("issues")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
            {
                let c = iss.get("code").map_or_else(|| "ISSUE".to_string(), py_str);
                let n = tot["issue_codes"].get(&c).and_then(Value::as_i64).unwrap_or(0) + 1;
                tot["issue_codes"][c.as_str()] = json!(n);
            }
            tot["complete"] =
                json!(tot["complete"].as_bool().unwrap_or(true) && r.get("complete").is_none_or(truthy));
        }
        let by_id: Map<String, Value> = if ready.is_empty() {
            Map::new()
        } else {
            self.select(Some(&ready))?
                .into_iter()
                .map(|x| (str_or_empty(x.get("doc_id")), x))
                .collect()
        };
        for did in &ready {
            let b = by_id.get(did).cloned().unwrap_or_else(|| json!({}));
            if let Some(docs) = state["documents"].as_object_mut() {
                let e = docs.entry(did.clone()).or_insert_with(|| json!({}));
                e["reconciled_review_done"] = b.get("review_done").cloned().unwrap_or(Value::Null);
                if let Some(m) = e.as_object_mut() {
                    m.shift_remove("redo");
                }
                if b.get("revision").and_then(Value::as_i64).unwrap_or(1) > 1 {
                    e["reconciled_revision"] = b["revision"].clone();
                }
            }
        }
        self.save_state(&loaded, &state)
            .map_err(|e| ConfigError(format!("{}: {e}", self.state_path().display())))?;
        if let (Some(side), Some((ws, dir))) = (side, &self.postpass) {
            // RP-2: the superseded rows of a redone document go before the fix rules compare rows
            let pr = crate::postpass::prune_pending(ws, &ready, dir);
            let mut pp = json!({"sidecars": side});
            if !pr.is_null() {
                pp["prune"] = pr;
            }
            pp["fixes"] = crate::postpass::fixes(ws, &ready, dir);
            tot["postpass"] = pp;
        }
        tot["documents_ready"] = json!(ready.len());
        Ok(tot)
    }

    fn apply_summary(&self, doc_ids: Option<&[String]>, dres: &DrainResult) -> PResult<Value> {
        let docs = self.select(doc_ids)?;
        let complete = docs.iter().filter(|x| Self::is_complete(x)).count();
        let attention = docs.iter().filter(|x| i(x, "needs_attention") > 0).count();
        let stats = self
            .client
            .call("workspace.stats", &json!({}))
            .unwrap_or_else(|_| json!({}));
        Ok(
            json!({"docs": {"selected": docs.len(), "complete": complete, "incomplete": docs.len() - complete, "with_needs_attention": attention,
                           "withheld_hr": dres.restricted_docs.len(), "withheld_outside_selection": dres.flagged_outside},
                  "clarifications": {"groups": null, "pending_items": stats.get("pending").cloned().unwrap_or(Value::Null)},
                  "stats": stats}),
        )
    }

    fn outcome(report: &Map<String, Value>) -> &'static str {
        let d = &report["docs"];
        let stopped = report["drain"]["stopped_because"].as_str().unwrap_or("");
        if matches!(
            stopped,
            "max_steps"
                | "max_chars"
                | "max_tokens"
                | "max_wall"
                | "stop_requested"
                | "worker_error"
                | "client_error"
        ) {
            return "partial";
        }
        if i(d, "incomplete") != 0 || i(d, "with_needs_attention") != 0 || i(d, "withheld_hr") != 0 {
            return "partial";
        }
        "ok"
    }

    /// `review_pack(n, out_dir, kind, min_docs)`: `clarifications.pack` written as `pack.json`, `pack.index.json` and `pack.md`;
    /// `min_docs` > 1 focuses it (SG-5) and the answer carries the row counts `focus` and `open`.
    pub fn review_pack(&self, n: i64, out_dir: &Path, kind: &str, min_docs: i64) -> PResult<Value> {
        let r = self
            .client
            .call("clarifications.pack", &pack_args(n, kind, min_docs))?;
        let qs = r.get("questions").cloned().unwrap_or_else(|| json!([]));
        let io = |e: std::io::Error| ConfigError(format!("{}: {e}", out_dir.display()));
        write_json_atomic(&out_dir.join("pack.json"), &qs).map_err(io)?;
        write_json_atomic(
            &out_dir.join("pack.index.json"),
            r.get("index").unwrap_or(&Value::Null),
        )
        .map_err(io)?;
        let md = out_dir.join("pack.md");
        std::fs::write(&md, render_pack(qs.as_array().map_or(&[][..], Vec::as_slice))).map_err(io)?;
        let _ = std::fs::set_permissions(&md, std::fs::Permissions::from_mode(0o600));
        let mut res = json!({"questions": qs.as_array().map_or(0, Vec::len), "pack": out_dir.join("pack.json").to_string_lossy(),
                  "index": out_dir.join("pack.index.json").to_string_lossy(), "markdown": md.to_string_lossy()});
        for k in ["focus", "open"] {
            if let Some(v) = r.get(k) {
                res[k] = v.clone();
            }
        }
        Ok(res)
    }

    /// The daily review on a terminal: one key per question, then one `apply_pack`.
    pub fn review_tty(
        &self,
        n: i64,
        out: &mut dyn Write,
        inp: &mut dyn BufRead,
        dry_run: bool,
        tty: bool,
        min_docs: i64,
    ) -> PResult<i32> {
        let r = self
            .client
            .call("clarifications.pack", &pack_args(n, "all", min_docs))?;
        let qs = r
            .get("questions")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut answers: Vec<Value> = Vec::new();
        for (ix, q) in qs.iter().enumerate() {
            let _ = writeln!(
                out,
                "\n[{}/{}] {} payoff {}\n{}",
                ix + 1,
                qs.len(),
                str_or_empty(q.get("kind")),
                py_str_or_blank(q.get("payoff")),
                str_or_empty(q.get("text"))
            );
            if let Some(quote) = q.get("quote").filter(|v| truthy(v)) {
                let _ = writeln!(out, "  quote: \"{}\"", py_str(quote));
            }
            let keys = q
                .get("keys")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let shown: Vec<String> = keys
                .iter()
                .map(|(k, v)| {
                    format!(
                        "[{k}] {}",
                        if v.as_str() == Some("other") {
                            "edit".to_string()
                        } else {
                            py_str(v)
                        }
                    )
                })
                .collect();
            let _ = writeln!(out, "  {}  [q] stop", shown.join("  "));
            let _ = out.flush();
            let mut k;
            loop {
                k = getkey(inp, tty);
                if k == "q" {
                    break;
                }
                if keys.get(&k).and_then(Value::as_str) == Some(SHOW_HELD) {
                    let _ = writeln!(out, "{}", render_held(q));
                    continue;
                }
                if keys.contains_key(&k) {
                    break;
                }
            }
            if k == "q" {
                break;
            }
            let v = py_str(&keys[&k]);
            if v == "other" {
                let _ = write!(out, "  corrected text: ");
                let _ = out.flush();
                let mut line = String::new();
                let _ = inp.read_line(&mut line);
                answers.push(json!({"id": q.get("id").cloned().unwrap_or(Value::Null), "other": tks_pull::pystr::strip(&line)}));
            } else if v != "Skip" {
                answers.push(json!({"id": q.get("id").cloned().unwrap_or(Value::Null), "choice": v}));
            }
        }
        answers.retain(|a| a.get("choice").is_some_and(truthy) || a.get("other").is_some_and(truthy));
        if answers.is_empty() {
            let _ = writeln!(out, "nothing to apply");
            return Ok(0);
        }
        let index = r.get("index").cloned().unwrap_or(Value::Null);
        let key = format!("tty-{}", sha_hex(&dumps_sorted(&json!([index, answers])), 40));
        let res = already_applied(self.client.call(
            "clarifications.apply_pack",
            &json!({"index": index, "answers": answers, "dry_run": dry_run, "idempotency_key": key}),
        )?);
        let errors = res.get("errors").and_then(Value::as_array).map_or(0, Vec::len);
        let _ = writeln!(
            out,
            "{} {} answer(s){}, {errors} error(s); undo: tks_ws.py api_cli registry events / clarify undo",
            if dry_run { "would apply" } else { "applied" },
            py_str(res.get("applied").unwrap_or(&Value::Null)),
            res.get("already_applied")
                .map_or_else(String::new, |n| format!(", already applied {}", py_str(n)))
        );
        Ok(if errors == 0 { 0 } else { 3 })
    }

    /// `review_apply(index_path, answers_path, dry_run)`.
    pub fn review_apply(&self, index_path: &Path, answers_path: &Path, dry_run: bool) -> PResult<Value> {
        let read = |p: &Path| -> PResult<Value> {
            let t = std::fs::read_to_string(p).map_err(|e| ConfigError(format!("{}: {e}", p.display())))?;
            tks_core::json::parse_str(&t).map_err(|e| ConfigError(format!("{}: {e}", p.display())).into())
        };
        let index = read(index_path)?;
        let raw = read(answers_path)?;
        let pack_file = index_path.with_file_name("pack.json");
        let mut qs: Map<String, Value> = Map::new();
        if pack_file.exists() {
            for q in read(&pack_file)?.as_array().cloned().unwrap_or_default() {
                qs.insert(str_or_empty(q.get("id")), q);
            }
        }
        let mut answers = Vec::new();
        for e in index.as_array().cloned().unwrap_or_default() {
            let id = str_or_empty(e.get("id"));
            let mut ans = Map::new();
            ans.insert("id".into(), e.get("id").cloned().unwrap_or(Value::Null));
            let mut v = raw.get(&id).cloned();
            let keys = qs
                .get(&id)
                .and_then(|q| q.get("keys"))
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            if let Some(Value::String(s)) = &v {
                let t = tks_pull::pystr::strip(s).to_lowercase();
                if tks_pull::pystr::clen(tks_pull::pystr::strip(s)) == 1 && keys.contains_key(&t) {
                    let mapped = keys[&t].clone();
                    v = if mapped.as_str() == Some("other") {
                        None
                    } else {
                        Some(mapped)
                    };
                }
            }
            if let Some(x) = v.filter(truthy) {
                ans.insert("choice".into(), x);
            }
            if let Some(o) = raw
                .get(format!("{id}_other"))
                .filter(|o| !tks_pull::pystr::strip(&str_or_empty(Some(o))).is_empty())
            {
                ans.insert("other".into(), o.clone());
            }
            if ans.len() > 1 {
                answers.push(Value::Object(ans));
            }
        }
        let key = format!("pack-{}", sha_hex(&dumps_sorted(&json!([index, answers])), 40));
        Ok(already_applied(self.client.call(
            "clarifications.apply_pack",
            &json!({"index": index, "answers": answers, "dry_run": dry_run, "idempotency_key": key}),
        )?))
    }
}

/// agent-ux AU-1: the same answers applied again are an idempotent replay (the same key, the same request): Level 1 changes nothing
/// and hands back the FIRST run's tally with `receipt.replayed`. Report what this call changed: 0 applied, 0 facts promoted, 0 owners
/// bound, and the first run's applied count as `already_applied`. The first run's errors stay listed (those answers are still not
/// applied; a replay does not retry them). A result that is not a replay is returned as it is.
#[must_use]
pub fn already_applied(mut res: Value) -> Value {
    let replayed = res
        .get("receipt")
        .and_then(|r| r.get("replayed"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if let (true, Some(m)) = (replayed, res.as_object_mut()) {
        let n = m.get("applied").cloned().unwrap_or_else(|| json!(0));
        m.insert("already_applied".into(), n);
        for k in ["applied", "facts_promoted", "owners_bound"] {
            m.insert(k.into(), json!(0));
        }
    }
    res
}

fn py_str_or_blank(v: Option<&Value>) -> String {
    v.map_or_else(String::new, py_str)
}

/// The facts accepting question `q` would leave staged.
#[must_use]
pub fn render_held(q: &Value) -> String {
    let rows = q
        .get("held_facts")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let held = q
        .get("effect")
        .and_then(|e| e.get("held"))
        .and_then(Value::as_i64)
        .unwrap_or_else(|| i64::try_from(rows.len()).unwrap_or(0));
    let mut out = vec![format!("  held if you accept ({held}):")];
    for h in &rows {
        let g = |k: &str| h.get(k).map_or_else(|| "None".to_string(), py_str);
        out.push(format!(
            "    - {} {} {}: {}",
            g("subject"),
            g("predicate"),
            g("object"),
            g("reason")
        ));
        if let Some(qt) = h.get("quote").filter(|v| truthy(v)) {
            out.push(format!("      \"{}\"", py_str(qt)));
        }
    }
    let more = held - i64::try_from(rows.len()).unwrap_or(0);
    if more > 0 {
        out.push(format!(
            "    ... and {more} more (`tks --workspace <ws> extract staged --all` lists every held fact)"
        ));
    }
    out.join("\n")
}

/// `pack.md`.
#[must_use]
pub fn render_pack(questions: &[Value]) -> String {
    let mut out = vec![
        "# Review".to_string(),
        String::new(),
        "Answer each question with one key in answers.json, e.g. {\"q0\": \"a\", \"q1\": \"r\", \"q2\": \"e\", \"q2_other\": \"...\"}.".to_string(),
        String::new(),
    ];
    for q in questions {
        out.push(format!(
            "## {}  ({}, payoff {})",
            str_or_empty(q.get("id")),
            q.get("kind")
                .filter(|v| truthy(v))
                .map_or_else(|| "entity".into(), py_str),
            q.get("payoff")
                .filter(|v| truthy(v))
                .map_or_else(|| "-".into(), py_str)
        ));
        out.push(str_or_empty(q.get("text")));
        if let Some(qt) = q.get("quote").filter(|v| truthy(v)) {
            out.push(format!("> {}", py_str(qt)));
        }
        let keys = q
            .get("keys")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let shown: Vec<String> = keys
            .iter()
            .map(|(k, v)| {
                format!(
                    "`{k}` {}",
                    if v.as_str() == Some("other") {
                        "edit (free text in <id>_other)".to_string()
                    } else {
                        py_str(v)
                    }
                )
            })
            .collect();
        if shown.is_empty() {
            let ch: Vec<String> = q
                .get("choices")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(py_str).collect())
                .unwrap_or_default();
            out.push(format!("choices: {}", ch.join(" | ")));
        } else {
            out.push(shown.join("  "));
        }
        out.push(String::new());
    }
    out.join("\n")
}

/// One key: a raw-mode byte on a terminal, else a line's first character (`q` on end of input).
fn getkey(inp: &mut dyn BufRead, tty: bool) -> String {
    if tty {
        let raw = std::process::Command::new("stty")
            .args(["-icanon", "-echo", "min", "1"])
            .stdin(std::process::Stdio::inherit())
            .status()
            .is_ok_and(|s| s.success());
        let mut b = [0u8; 4];
        let got = std::io::Read::read(&mut std::io::stdin(), &mut b[..1]).unwrap_or(0);
        if raw {
            let _ = std::process::Command::new("stty")
                .args(["icanon", "echo"])
                .stdin(std::process::Stdio::inherit())
                .status();
        }
        return if got == 0 {
            "q".into()
        } else {
            String::from_utf8_lossy(&b[..1]).to_lowercase()
        };
    }
    let mut ln = String::new();
    let _ = inp.read_line(&mut ln);
    let s = tks_pull::pystr::strip(&ln);
    if s.is_empty() {
        "q".into()
    } else {
        s.chars()
            .next()
            .map(|c| c.to_lowercase().collect())
            .unwrap_or_default()
    }
}

/// The `clarifications.pack` request: `min_docs` only when it focuses the review (SG-5), so an unfocused request is as before.
fn pack_args(n: i64, kind: &str, min_docs: i64) -> Value {
    let mut a = json!({"limit": n, "kind": kind});
    if min_docs > 1 {
        a["min_docs"] = json!(min_docs);
    }
    a
}
