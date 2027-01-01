//! Alias quality (`tks/alias_guard.py`, G-5): a single common word is not an alias without a qualifier, and the flagged,
//! reversible registry event `alias_remove` that takes existing ones out.
//!
//! An alias is SPECIFIC (allowed) when it has two or more words, equals the entity id or name, is an acronym / has a digit / an
//! inner capital / one of `-_@.`, is a capitalised alias of a Person, or is listed in the configuration's `allow`. Otherwise it is
//! UNSPECIFIC when shorter than `min_chars` (3) or when it, or its stem after one ending, is a dictionary word.
//!
//! Configuration `alias_guard.json` in the workspace's configuration directory (D33: `<root>/config`, else `<corpus>/config`): `{"word_files", "extra_words", "allow", "min_chars"}`; default word files
//! `/usr/share/hunspell/en_US.dic`, `/usr/share/dict/words` (whichever exist), always joined with [`BUILTIN_COMMON`].
//!
//! The default word files are HOST files: two machines can judge the same alias differently. A dictionary root ([`pin_dict_root`]
//! in-process, else env [`DICT_ROOT_ENV`]) relocates the DEFAULT files under it (`<root>/usr/share/hunspell/en_US.dic`) while the
//! rule still records the logical path: the conformance runner pins it to the dictionary vendored in `conformance/dict`, so its
//! results do not depend on the host. Configured `word_files` are never relocated.

use crate::apply::{AliasRemoved, apply_alias_remove};
use crate::events::find;
use crate::log::read;
use crate::write::{RevertOpts, append_in, revert};
use crate::{Result, err, fault, py_strip};
use regex::Regex;
use serde_json::{Map, Value, json};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use tks_core::ErrorCode;
use tks_core::SortDyn;
use tks_core::ids::{Part, stable_id};
use tks_core::pyval::{py_json_dumps, py_repr, py_repr_str};
use tks_store::{Store, in_transaction, row_str};
use tks_textnorm::casefold;

/// The default dictionaries (`DEFAULT_WORD_FILES`).
pub const DEFAULT_WORD_FILES: [&str; 2] = ["/usr/share/hunspell/en_US.dic", "/usr/share/dict/words"];
/// The environment variable naming a dictionary root for the default word files (see [`pin_dict_root`]).
pub const DICT_ROOT_ENV: &str = "TKS_DICT_ROOT";
/// The configuration file in the workspace's configuration directory ([`tks_core::config_dir`]).
pub const CONFIG_FILE: &str = "alias_guard.json";
/// The default minimum length of a single plain word.
pub const MIN_CHARS: usize = 3;
/// The most frequent English words that also name things in work documents: the floor when no dictionary file exists.
pub const BUILTIN_COMMON: &str = "a about above access account action add after again against agent all allow also an and any api app apply are area as ask at auto back
base be before best beta big bill board book both bridge build bus but by call can card care case catalog cell change channel chart check
cloud code coin cold common config console core cost could count cover create cut daily dash data date day deal default delta design
desk dev did do doc down draft drive each early east edge end engine entry even event every fast field file fill find fire first fix flag
flow for form forward free from front full gate get give glass go gold good graph green grid group guard hand have head health help here
high hold home hook host hub if in index info input into is it item job join just keep key kind lake last launch layer lead left level
light like limit line link list live load local lock log long look loop low made mail main make map mark market may me mesh might
mine mint mirror mode model monitor more most move must my name need net new next no node north not note now of off office on one only
open or order other our out over owner page pan part pass path pay peak pilot pipe place plan platform plus point pool port post power
press prime pro profile pulse push queue quick rain range rate raw reach read real record red relay report rest review right ring
rise road rock role root rule run safe sale same save say scale scan scope score sea search see seed send serve service set shadow share
shield ship shop show side sign signal simple single site sky slate smart snap so soft some source south space spark spot stack stage
star start state step stock stone store storm stream street summit sun support sync system table take talent target task team test
that the their them then there these they thing this those through tier time to token tool top tower track trade trail train tree true
trust try turn under unit up update use user value vault view vision wall want watch water wave way we web well west what when where
which while white who why will wind window wing with word work world would write yes you your zone";
const SUFFIXES: [&str; 9] = ["'s", "ers", "ing", "es", "ed", "er", "ly", "s", "d"];

fn acronym() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^[A-Z][A-Z0-9&]{1,7}$").unwrap_or_else(|_| unreachable!()))
}

fn inner_cap() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"[a-z][A-Z]").unwrap_or_else(|_| unreachable!()))
}

fn expanduser(p: &str) -> PathBuf {
    if let Some(rest) = p.strip_prefix('~')
        && (rest.is_empty() || rest.starts_with('/'))
        && let Ok(h) = std::env::var("HOME")
    {
        return PathBuf::from(format!("{h}{rest}"));
    }
    PathBuf::from(p)
}

static PINNED_ROOT: OnceLock<PathBuf> = OnceLock::new();

/// Pin the dictionary root of this process (wins over env [`DICT_ROOT_ENV`]); the first pin stays. Call it before the first guard is
/// built: guards are cached per corpus.
pub fn pin_dict_root(root: &Path) {
    let _ = PINNED_ROOT.set(root.to_path_buf());
}

/// The dictionary root in effect: the pinned one, else a non-empty env [`DICT_ROOT_ENV`], else none (the host's files).
#[must_use]
pub fn dict_root() -> Option<PathBuf> {
    PINNED_ROOT.get().cloned().or_else(|| {
        std::env::var_os(DICT_ROOT_ENV)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    })
}

/// Where a word file is read from: a default file under the dictionary root `root` when one is given, else the file itself.
fn resolve_word_file(f: &str, is_default: bool, root: Option<&Path>) -> PathBuf {
    match root {
        Some(root) if is_default => root.join(f.trim_start_matches('/')),
        _ => expanduser(f),
    }
}

/// The file name in messages (`alias_guard.json word_files must be ...`).
const NAME: &str = CONFIG_FILE;

/// The workspace configuration as found (D32, D33): `cfg` with a relative `word_files` entry made relative to the directory that
/// holds the file; `problem` is the refusal of a present file that does not parse or holds a wrong type (then `cfg` is empty: the
/// defaults); `warning` is set when both configuration directories hold the file ([`tks_core::config_dir::locate`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Loaded {
    pub cfg: Map<String, Value>,
    pub path: Option<PathBuf>,
    pub problem: Option<String>,
    pub warning: Option<String>,
}

/// Check a parsed `alias_guard.json` (D32): an object; `word_files` a list of non-empty strings; `extra_words` and `allow` lists of
/// strings; `min_chars` a positive integer. Unknown keys are kept. A refusal names the key, never the value.
///
/// # Errors
/// The first value of the wrong type.
pub fn check_config(v: &Value) -> std::result::Result<Map<String, Value>, String> {
    use tks_core::config_dir::strings;
    let Value::Object(m) = v else {
        return Err(format!("{NAME} must hold an object"));
    };
    if let Some(files) = strings(m, NAME, "word_files")?
        && let Some(i) = files.iter().position(String::is_empty)
    {
        return Err(format!("{NAME} word_files[{i}] must not be empty"));
    }
    strings(m, NAME, "extra_words")?;
    strings(m, NAME, "allow")?;
    if let Some(n) = m.get("min_chars")
        && n.as_u64().is_none_or(|n| n < 1)
    {
        return Err(format!("{NAME} min_chars must be a positive integer"));
    }
    Ok(m.clone())
}

/// Parse and check the text of an `alias_guard.json` ([`check_config`]).
///
/// # Errors
/// Not JSON, or a value of the wrong type.
pub fn parse_config(text: &str) -> std::result::Result<Map<String, Value>, String> {
    let v = tks_core::json::parse_str(text).map_err(|_| format!("{NAME} is not valid JSON"))?;
    check_config(&v)
}

/// The configuration of the workspace with root `root` and corpus `corpus_dir` (D33: `<root>/config` first, then
/// `<corpus>/config`).
#[must_use]
pub fn load(root: Option<&Path>, corpus_dir: Option<&Path>) -> Loaded {
    let Some(at) = tks_core::config_dir::locate(root, corpus_dir, CONFIG_FILE) else {
        return Loaded::default();
    };
    let mut out = Loaded {
        path: Some(at.path.clone()),
        warning: at.warning.clone(),
        ..Loaded::default()
    };
    match tks_core::config_dir::read_text(&at.path, NAME).and_then(|t| parse_config(&t)) {
        Ok(mut cfg) => {
            if let Some(Value::Array(files)) = cfg.get("word_files").cloned() {
                let fixed: Vec<Value> = files
                    .into_iter()
                    .map(|f| match f {
                        Value::String(s) if !expanduser(&s).is_absolute() && !s.starts_with('~') => {
                            json!(at.dir.join(&s).to_string_lossy())
                        }
                        other => other,
                    })
                    .collect();
                cfg.insert("word_files".into(), Value::Array(fixed));
            }
            out.cfg = cfg;
        }
        Err(e) => out.problem = Some(e),
    }
    out
}

/// One entry of a word file line (D32): the line without surrounding whitespace; `None` for a `#` comment line; else the text before
/// the first `/` (a hunspell affix field), TAB (hunspell morphological fields) or space; an empty or all-numeric entry (the count on
/// the first line of a `.dic` file) is none.
#[must_use]
pub fn word_of_line(ln: &str) -> Option<&str> {
    let t = py_strip(ln);
    if t.starts_with('#') {
        return None;
    }
    let w = t.split(['/', '\t', ' ']).next().unwrap_or("");
    (!w.is_empty() && !w.chars().all(char::is_numeric)).then_some(w)
}

fn read_words(path: &str) -> Arc<HashSet<String>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Arc<HashSet<String>>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(c) = cache.lock()
        && let Some(w) = c.get(path)
    {
        return Arc::clone(w);
    }
    let mut words = HashSet::new();
    if let Ok(bytes) = std::fs::read(path) {
        for ln in String::from_utf8_lossy(&bytes).lines() {
            if let Some(w) = word_of_line(ln) {
                words.insert(casefold(w));
            }
        }
    }
    let w = Arc::new(words);
    if let Ok(mut c) = cache.lock() {
        c.insert(path.to_string(), Arc::clone(&w));
    }
    w
}

/// The guard of one workspace configuration.
#[derive(Debug, Clone)]
pub struct Guard {
    words: HashSet<String>,
    allow: HashSet<String>,
    min_chars: usize,
    /// the word files that exist (what a rule records as its `word_sources`)
    pub sources: Vec<String>,
    /// D32: the refusal of the workspace's present but unusable `alias_guard.json` (the guard then has the defaults); an operation
    /// that changes aliases refuses it ([`guard_checked`]), a read reports it once ([`guard_for`])
    pub problem: Option<String>,
}

fn str_list(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(tks_core::pyval::py_str)
        .collect()
}

impl Guard {
    /// The guard of the configuration `cfg` (`Guard(config=...)`).
    #[must_use]
    pub fn from_config(cfg: &Map<String, Value>) -> Self {
        Self::from_config_in(cfg, dict_root().as_deref())
    }

    /// The guard of `cfg` with the default word files read under the dictionary root `root` (`None`: the host's own files).
    #[must_use]
    pub fn from_config_in(cfg: &Map<String, Value>, root: Option<&Path>) -> Self {
        let (files, is_default): (Vec<String>, bool) = match cfg.get("word_files") {
            Some(v) => (str_list(Some(v)), false),
            None => (
                DEFAULT_WORD_FILES.iter().map(|s| (*s).to_string()).collect(),
                true,
            ),
        };
        let mut words: HashSet<String> = BUILTIN_COMMON.split_whitespace().map(str::to_string).collect();
        for f in &files {
            words.extend(
                read_words(&resolve_word_file(f, is_default, root).to_string_lossy())
                    .iter()
                    .cloned(),
            );
        }
        words.extend(str_list(cfg.get("extra_words")).iter().map(|w| casefold(w)));
        let allow = str_list(cfg.get("allow")).iter().map(|w| casefold(w)).collect();
        let min_chars = cfg
            .get("min_chars")
            .and_then(Value::as_u64)
            .filter(|n| *n >= 1)
            .and_then(|n| usize::try_from(n).ok())
            .unwrap_or(MIN_CHARS);
        let sources = files
            .into_iter()
            .filter(|f| resolve_word_file(f, is_default, root).is_file())
            .collect();
        Self {
            words,
            allow,
            min_chars,
            sources,
            problem: None,
        }
    }

    /// Is `w` (or its stem after one ending: s, es, ed, d, ing, er, ers, ly, 's) a dictionary word, any case?
    #[must_use]
    pub fn dictionary_word(&self, w: &str) -> bool {
        let k = casefold(w);
        if self.words.contains(&k) {
            return true;
        }
        SUFFIXES.iter().any(|suf| {
            k.strip_suffix(suf)
                .is_some_and(|stem| stem.chars().count() >= 3 && self.words.contains(stem))
        })
    }

    /// `None` when the alias is specific enough; else the reason (a short rule name and the word).
    #[must_use]
    pub fn check(
        &self,
        alias: &str,
        entity_type: Option<&str>,
        entity_id: Option<&str>,
        name: Option<&str>,
    ) -> Option<String> {
        let a = py_strip(alias);
        if a.is_empty() {
            return Some("empty alias".into());
        }
        let ak = casefold(a);
        if a.split(tks_textnorm::is_py_space)
            .filter(|x| !x.is_empty())
            .count()
            >= 2
            || self.allow.contains(&ak)
        {
            return None;
        }
        if [entity_id, name]
            .iter()
            .flatten()
            .any(|x| !x.is_empty() && casefold(x) == ak)
        {
            return None;
        }
        if acronym().is_match(a)
            || a.chars().any(char::is_numeric)
            || inner_cap().is_match(a)
            || a.chars().any(|c| "-_@.".contains(c))
        {
            return None;
        }
        if entity_type == Some("Person") && a.chars().next().is_some_and(char::is_uppercase) {
            return None;
        }
        if a.chars().count() < self.min_chars {
            return Some(format!(
                "too_short: {} has fewer than {} characters and no qualifier",
                py_repr_str(a),
                self.min_chars
            ));
        }
        if self.dictionary_word(a) {
            return Some(format!(
                "common_word: {} is a single dictionary word; add a qualifier (e.g. '{a} <kind>')",
                py_repr_str(a)
            ));
        }
        None
    }
}

/// The guard of the workspace with root `root` and corpus `corpus_dir` (cached per pair, as `guard_for`); both `None` = the default
/// configuration. D33: `alias_guard.json` is read from `<root>/config`, else `<corpus>/config`; both holding it is a warning. D32: a
/// present file that does not parse or has a wrong type gives the default guard with [`Guard::problem`] set, reported once on
/// stderr, so the reads that use the guard go on; [`guard_checked`] refuses it.
#[must_use]
pub fn guard_for(root: Option<&Path>, corpus_dir: Option<&Path>) -> Arc<Guard> {
    type Key = (Option<PathBuf>, Option<PathBuf>);
    static CACHE: OnceLock<Mutex<HashMap<Key, Arc<Guard>>>> = OnceLock::new();
    let key = (root.map(Path::to_path_buf), corpus_dir.map(Path::to_path_buf));
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(c) = cache.lock()
        && let Some(g) = c.get(&key)
    {
        return Arc::clone(g);
    }
    let l = load(root, corpus_dir);
    if let Some(w) = &l.warning {
        tks_core::config_dir::warn_once(w);
    }
    let mut g = Guard::from_config(&l.cfg);
    if let Some(p) = &l.problem {
        tks_core::config_dir::warn_once(&format!(
            "WARNING: {p} ({}); the alias guard uses its defaults until it is fixed",
            l.path
                .as_deref()
                .map_or_else(String::new, |p| p.display().to_string())
        ));
        g.problem = Some(p.clone());
    }
    let g = Arc::new(g);
    if let Ok(mut c) = cache.lock() {
        c.insert(key, Arc::clone(&g));
    }
    g
}

/// [`guard_for`] for an operation that changes aliases: a present `alias_guard.json` that is unusable is refused (`INVALID_REQUEST`,
/// naming the file and the key), never replaced by the defaults.
///
/// # Errors
/// The workspace's `alias_guard.json` is unusable.
pub fn guard_checked(root: Option<&Path>, corpus_dir: Option<&Path>) -> Result<Arc<Guard>> {
    let g = guard_for(root, corpus_dir);
    match &g.problem {
        Some(p) => Err(err(
            ErrorCode::InvalidRequest,
            format!("config/{p}"),
            json!({"field": CONFIG_FILE}),
        )),
        None => Ok(g),
    }
}

fn entity_name(store: &dyn Store, eid: &str) -> Result<Option<String>> {
    Ok(store
        .query(
            "SELECT name FROM entities WHERE entity_id=? ORDER BY 1",
            &[json!(eid)],
        )?
        .first()
        .and_then(|r| row_str(r, "name").map(str::to_string)))
}

/// The guard's reason for refusing `alias` of `entity_id` in this store (`None` = allowed).
///
/// # Errors
/// A store error, or an unusable `alias_guard.json` ([`guard_checked`]).
pub fn check_alias(
    store: &dyn Store,
    t: Target<'_>,
    alias: &str,
    entity_id: Option<&str>,
) -> Result<Option<String>> {
    let (etype, name) = match entity_id {
        Some(e) => (store.entity_type(e)?, entity_name(store, e)?),
        None => (None, None),
    };
    Ok(guard_checked(t.root, t.corpus_dir)?.check(alias, etype.as_deref(), entity_id, name.as_deref()))
}

/// Where a registry decision is written and who makes it: the log file, the workspace root and the corpus (for the guard
/// configuration, D33).
#[derive(Debug, Clone, Copy)]
pub struct Target<'a> {
    pub log_path: &'a Path,
    pub root: Option<&'a Path>,
    pub corpus_dir: Option<&'a Path>,
}

/// Commitment and staged-fact endpoints bound to `eid` whose written surface is one of `aliases` (casefold) and no longer resolves
/// to it: unbound. Returns `{commitments: [[rec_id, side]], staged: [[fact_id, side]]}` (what `undo` binds back).
pub fn unbind_rows(store: &dyn Store, eid: &str, aliases: &[String]) -> Result<Value> {
    let keys: BTreeSet<String> = aliases.iter().map(|a| casefold(a)).collect();
    let mut out = Map::new();
    out.insert("commitments".into(), json!([]));
    out.insert("staged".into(), json!([]));
    for (table, idcol, sides, key) in [
        ("commitments", "rec_id", ["owner", "subject"], "commitments"),
        ("staged_facts", "fact_id", ["subject", "object"], "staged"),
    ] {
        if !store.has_table(table)? {
            continue;
        }
        let mut hit = Vec::new();
        for side in sides {
            for r in store.query(
                &format!("SELECT {idcol} AS id, {side}_surface AS s FROM {table} WHERE {side}_entity_id=? ORDER BY {idcol}"),
                &[json!(eid)],
            )? {
                let (Some(id), Some(s)) = (row_str(&r, "id"), row_str(&r, "s")) else {
                    continue;
                };
                if !s.is_empty()
                    && keys.contains(&casefold(py_strip(s)))
                    && store.resolve_entity(s)?.as_deref() != Some(eid)
                {
                    store.execute(
                        &format!("UPDATE {table} SET {side}_entity_id=NULL WHERE {idcol}=?"),
                        &[json!(id)],
                    )?;
                    hit.push(json!([id, side]));
                }
            }
        }
        out.insert(key.into(), Value::Array(hit));
    }
    Ok(Value::Object(out))
}

/// [`unbind_rows`], then (SF-1) the confirmed facts whose quote names a removed alias that now resolves to another entity follow it
/// (`facts`, present only when one did).
fn unbind_all(store: &dyn Store, eid: &str, aliases: &[String]) -> Result<Value> {
    let mut unbound = unbind_rows(store, eid, aliases)?;
    let facts = crate::facts::rebind(store, eid, aliases)?;
    if !facts.is_empty() {
        unbound["facts"] = Value::Array(facts);
    }
    Ok(unbound)
}

fn rollback_with<T>(store: &dyn Store, v: T) -> Result<T> {
    store.rollback()?;
    Ok(v)
}

/// `alias_guard.remove`: take `aliases` off `entity_id` as one flagged registry event (applied at once). `dry_run`: everything is
/// computed and rolled back; the answer is `{"dry_run": true, removed, missing, unbound, event}`.
#[allow(clippy::too_many_arguments)]
pub fn remove(
    store: &dyn Store,
    t: Target<'_>,
    entity_id: &str,
    aliases: &[String],
    reason: &str,
    basis: &str,
    dry_run: bool,
) -> Result<Value> {
    if py_strip(reason).is_empty() {
        return Err(err(
            ErrorCode::InvalidRequest,
            "alias_remove: a reason is required",
            json!({"field": "reason"}),
        ));
    }
    if store.entity_type(entity_id)?.is_none() {
        return Err(err(
            ErrorCode::NotFound,
            format!("alias_remove: no entity {}", py_repr_str(entity_id)),
            json!({"entity_id": entity_id}),
        ));
    }
    let have: BTreeSet<String> = store.aliases_of(entity_id)?.into_iter().collect();
    let missing: Vec<Value> = aliases
        .iter()
        .filter(|a| !have.contains(*a))
        .map(|a| json!(a))
        .collect();
    if !missing.is_empty() {
        return Err(err(
            ErrorCode::InvalidRequest,
            format!(
                "alias_remove: {} are not aliases of {} (exact spelling)",
                py_repr(&Value::Array(missing.clone())),
                py_repr_str(entity_id)
            ),
            json!({"missing": missing}),
        ));
    }
    let g = guard_checked(t.root, t.corpus_dir)?;
    let mut reasons = Map::new();
    for a in aliases {
        reasons.insert(a.clone(), json!(check_alias(store, t, a, Some(entity_id))?));
    }
    let rule = json!({"guard": "alias_guard", "reasons": reasons, "word_sources": g.sources});
    let mut sorted = aliases.to_vec();
    sorted.sort_dyn();
    let rid = stable_id(
        "alias_remove",
        &[Part::Str(entity_id), Part::Str(&py_json_dumps(&json!(sorted)))],
        24,
    )
    .map_err(|f| fault(&f))?;
    let mut ev = Map::new();
    for (k, v) in [
        ("status", json!("alias_remove")),
        ("removal_id", json!(rid)),
        ("entity_id", json!(entity_id)),
        ("aliases", json!(aliases)),
        ("reason", json!(py_strip(reason))),
        ("rule", rule),
        ("basis", json!(basis)),
        ("actor", json!(store.actor())),
        ("decided_at", json!(store.now_iso())),
        ("flagged", json!(true)),
    ] {
        ev.insert(k.into(), v);
    }
    store.begin()?;
    let step = (|| -> Result<(AliasRemoved, Value)> {
        let res = apply_alias_remove(store, &ev)?;
        Ok((res, unbind_all(store, entity_id, aliases)?))
    })();
    let (res, unbound) = match step {
        Ok(x) => x,
        Err(e) => {
            let _ = store.rollback();
            return Err(e);
        }
    };
    ev.insert("unbound".into(), unbound.clone());
    let body = json!({"removed": res.removed, "missing": res.missing, "unbound": unbound});
    if dry_run {
        let mut out = Map::new();
        out.insert("dry_run".into(), json!(true));
        for (k, v) in body.as_object().into_iter().flatten() {
            out.insert(k.clone(), v.clone());
        }
        out.insert("event".into(), Value::Object(ev));
        return rollback_with(store, Value::Object(out));
    }
    if let Err(e) = append_in(t.log_path, &[Value::Object(ev.clone())], store) {
        let _ = store.rollback();
        return Err(e);
    }
    store.commit()?;
    let mut out = Map::new();
    out.insert("removal_id".into(), json!(rid));
    out.insert("event".into(), Value::Object(ev));
    for (k, v) in body.as_object().into_iter().flatten() {
        out.insert(k.clone(), v.clone());
    }
    Ok(Value::Object(out))
}

/// `[(raw line, event)]` of the `alias_remove` events of the log, oldest first (live ones only unless `include_reverted`).
pub fn events(log_path: &Path, include_reverted: bool) -> Result<Vec<(String, Map<String, Value>)>> {
    let evs = read(log_path, false)?;
    let sel: Vec<&crate::log::Event> = if include_reverted {
        evs.iter().collect()
    } else {
        crate::events::live(&evs)
    };
    Ok(sel
        .into_iter()
        .filter(|e| e.status() == Some("alias_remove"))
        .map(|e| (e.raw.clone(), e.ev.clone()))
        .collect())
}

/// Restore the aliases and the bindings of one `alias_remove`, append a `revert` of it. `UNDO_BLOCKED` while a later live event
/// wrote one of these aliases again.
pub fn undo(store: &dyn Store, log_path: &Path, removal_id: &str) -> Result<Value> {
    let evs = read(log_path, true)?;
    let rid = json!(removal_id);
    let found = find(&evs, "alias_remove", &[("removal_id", &rid)]);
    let Some(e) = found.last() else {
        return Err(err(
            ErrorCode::NotFound,
            format!("no alias_remove {} in the registry log", py_repr_str(removal_id)),
            json!({"removal_id": removal_id}),
        ));
    };
    let ev = e.ev.clone();
    let event_id = e.event_id.clone();
    let eid = ev
        .get("entity_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    // D3F-8 (Q3-3): a catch-up `rebind-facts --removal` writes no registry line; the facts it moved are not in this event, so an
    // undo of the removal alone would leave them on the entity that took the surface. Its undo file must be undone first.
    let removed: Vec<String> = ev
        .get("aliases")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|a| a.as_str().map(str::to_string))
        .collect();
    let recorded: Vec<Value> = ev
        .get("unbound")
        .and_then(|u| u.get("facts"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let stray = crate::facts::unrecorded_naming(store, &eid, &removed, &recorded)?;
    if !stray.is_empty() {
        return Err(err(
            ErrorCode::UndoBlocked,
            format!(
                "{} confirmed fact(s) this removal did not record name a removed alias on another entity; a catch-up \
                 `tks --workspace DIR rebind-facts --removal {removal_id}` moved them: run its `rebind-facts undo FILE` first",
                stray.len()
            ),
            json!({"facts": stray, "removal_id": removal_id}),
        ));
    }
    let rv = in_transaction(store, || {
        let rv = revert(
            store,
            log_path,
            std::slice::from_ref(&event_id),
            "entities.alias_remove.undo",
            &RevertOpts {
                reason: Some(&format!("undo alias_remove {removal_id}")),
                ..RevertOpts::default()
            },
        )?;
        let ins = store
            .dialect()
            .insert_ignore("entity_aliases", &["entity_id", "alias"]);
        for a in ev.get("aliases").and_then(Value::as_array).into_iter().flatten() {
            store.execute(&ins, &[json!(eid), a.clone()])?;
        }
        let ub = ev.get("unbound").cloned().unwrap_or(Value::Null);
        if let Some(f) = ub.get("facts").and_then(Value::as_array) {
            crate::facts::restore(store, f)?;
        }
        for (key, table, idcol) in [
            ("commitments", "commitments", "rec_id"),
            ("staged", "staged_facts", "fact_id"),
        ] {
            for pair in ub.get(key).and_then(Value::as_array).into_iter().flatten() {
                let (Some(id), Some(side)) = (pair.get(0), pair.get(1).and_then(Value::as_str)) else {
                    continue;
                };
                if !matches!(side, "owner" | "subject" | "object") {
                    continue;
                }
                store.execute(
                    &format!(
                        "UPDATE {table} SET {side}_entity_id=? WHERE {idcol}=? AND {side}_entity_id IS NULL"
                    ),
                    &[json!(eid), id.clone()],
                )?;
            }
        }
        store.execute("DELETE FROM entity_audit WHERE audit_id=?", &[json!(removal_id)])?;
        Ok(rv)
    })?;
    Ok(json!({"removal_id": removal_id, "event_id": event_id,
              "revert_id": rv.as_ref().and_then(|m| m.get("event_id")).cloned().unwrap_or(Value::Null),
              "restored": ev.get("aliases").cloned().unwrap_or_else(|| json!([])), "entity_id": eid}))
}

/// `[(entity_id, type, alias, reason)]` of the existing aliases the guard would refuse (read-only). An unusable `alias_guard.json`
/// is refused ([`guard_checked`]): the listing is the guard's own check.
///
/// # Errors
/// A store error, or an unusable `alias_guard.json`.
pub fn unspecific(
    store: &dyn Store,
    root: Option<&Path>,
    corpus_dir: Option<&Path>,
    entity_id: Option<&str>,
) -> Result<Vec<(String, String, String, String)>> {
    let q = "SELECT a.entity_id, a.alias, e.type_id, e.name FROM entity_aliases a JOIN entities e ON e.entity_id=a.entity_id";
    let rows = match entity_id {
        Some(e) => store.query(
            &format!("{q} WHERE a.entity_id=? ORDER BY a.entity_id, a.alias"),
            &[json!(e)],
        )?,
        None => store.query(&format!("{q} ORDER BY a.entity_id, a.alias"), &[])?,
    };
    let g = guard_checked(root, corpus_dir)?;
    let mut out = Vec::new();
    for r in rows {
        let get = |k: &str| row_str(&r, k).unwrap_or_default().to_string();
        if let Some(why) = g.check(
            &get("alias"),
            row_str(&r, "type_id"),
            row_str(&r, "entity_id"),
            row_str(&r, "name"),
        ) {
            out.push((get("entity_id"), get("type_id"), get("alias"), why));
        }
    }
    Ok(out)
}
