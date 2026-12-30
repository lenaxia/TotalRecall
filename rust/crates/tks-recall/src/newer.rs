//! NS-1 (blind audit #10, cross-document class "superseded state"): the newer state of a named object in ANOTHER document.
//!
//! A ticket keeps the state its last comment wrote (`the stage is blocked`, `resolves once revision N is deployed`) long after the
//! object moved on, and the newer state is in a different document (a later triage thread, a status report) that names the object
//! the same way but repeats no word of the question. `later` (RC-2) only looks at the rows the searches found, and XL-1 links only by
//! an id few documents hold, so the old row was answered as the current state.
//!
//! This step reads the subjects of the first page's state rows (a blocker that is blocked; a `status` fact). A subject names an object when its surface reads as code ([`named_object`]: one token that is CamelCase, mixes
//! letters and digits, or joins three parts with `-` `_` `:` `/`) or the registry types its entity a Service or a Project. Such a
//! subject brings the commitment rows of OTHER documents on the same subject (the same surface, case-insensitive, or the same entity),
//! stated after the open row and not after `as_of`, that say about it what the open row says: at least [`SHARED_MIN`] content-word
//! stems in common beyond the subject's own words. The newest such document gives
//! at most [`ROWS_PER_ROW`] rows, shown with the open row as `later` rows marked `relation: newer` (`newer state:` in the text,
//! `[newer state in <doc> <date>]` on the row). A row already on the first page is not repeated. Only the store's structure is read
//! (subjects, entity types, dates, document ids): no word list of any question or corpus.
//!
//! ns1-guard (read of every NS-1 pair, 2026-12-25): NS-2, a row is LATER than the open row only when what it reports happened after
//! it: an event whose own date (`due`) is not after the open row's day is no candidate, nor is a row whose every `on`/`in` date lies
//! before that day or that tells what set a state off (English month names and the stems `trigger`/`caus`, no corpus word). NS-3, a
//! row is about the open row's ISSUE, not only its object, when it shares one of the open row's codes (stage, target, region, id
//! tokens) or, when the open row names none, a word that is not the store's common vocabulary (computed from the store: the share
//! of commitment rows holding it, [`GENERIC_WORD_PERMILLE`] / [`GENERIC_CODE_PERMILLE`]); a done row, a blocker or a row naming
//! its own code that is not about the issue is dropped. NS-4, a remaining row that is not about the issue is labelled `later on
//! <object>:` (`relation: later_on`), not `newer state:`.

use super::{Run, content_words, row_key, s, stem, toks};
use regex::Regex;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use tks_core::ErrorCode;
use tks_core::SortDyn;
use tks_sdk::{Tks, TksError};
use tks_store::Store as _;

/// The read source of the newer states (not an operation of the dispatcher).
pub const NEWER_OP: &str = "recall.newer";
/// The `relation` of a newer-state row.
pub(crate) const RELATION: &str = "newer";
/// At most this many open rows of the first page are looked up ...
const ROWS_MAX: usize = 12;
/// ... at most this many distinct subjects ...
const SUBJECTS_MAX: usize = 4;
/// ... and each open row shows at most this many newer rows.
const ROWS_PER_ROW: usize = 2;
/// Candidate rows read per subject, newest first.
const CANDIDATES: usize = 80;
/// A newer row shares at least this many content-word keys with the open row (its subject's own words not counted).
const SHARED_MIN: usize = 1;
/// pipe-join PJ-2: a done row closes a blocker of the same item when they share at least this many uncommon whole stems.
const CLOSE_MIN: usize = 3;
/// NS-3: a word key held by at least this share of the store's commitment rows (per mille) is the store's common vocabulary, not a
/// mark of one issue ...
const GENERIC_WORD_PERMILLE: u64 = 50;
/// ... and a code (a stage, target, region or id token) held by this share is common too ...
const GENERIC_CODE_PERMILLE: u64 = 20;
/// ... in a store of at least this many commitment rows (a small store has no common vocabulary).
const GENERIC_STORE_MIN: u64 = 2000;
/// The `relation` of a later row on the blocked row's object that is not shown to be a state of the blocked issue (NS-4).
pub(crate) const LATER_ON: &str = "later_on";

/// The entity types whose entities are named objects.
const OBJECT_TYPES: [&str; 2] = ["Service", "Project"];

/// Does `subject` name an object as code does: one token (no space) of at least 6 characters that is CamelCase (a lower-case letter
/// followed by an upper-case one, 8 characters or more), mixes letters and digits, or has at least two of `-` `_` `:` `/`?
#[must_use]
pub fn named_object(subject: &str) -> bool {
    let t = subject.trim();
    if t.chars().count() < 6 || t.chars().any(char::is_whitespace) {
        return false;
    }
    let letters = t.chars().any(char::is_alphabetic);
    let digits = t.chars().any(|c| c.is_ascii_digit());
    let camel = t.chars().count() >= 8
        && t.chars()
            .zip(t.chars().skip(1))
            .any(|(a, b)| a.is_lowercase() && b.is_uppercase());
    let seps = t.chars().filter(|c| matches!(c, '-' | '_' | ':' | '/')).count();
    letters && (camel || digits || seps >= 2)
}

fn store_err(e: impl std::fmt::Display) -> TksError {
    TksError::new(ErrorCode::Internal, format!("{NEWER_OP}: {e}"))
}

fn g(r: &Map<String, Value>, k: &str) -> String {
    r.get(k).and_then(Value::as_str).unwrap_or("").to_string()
}

/// The newer-state candidates of the open rows `ids` (commitment or fact ids, at most [`ROWS_MAX`]); `until`: no row stated after
/// that day. `{rows: [{id, subject, candidates: [row, ...]}]}`, newest first, each candidate in the shape of a search row (`kind:
/// commitment`). Only rows whose subject names an object (see the module doc) are answered.
///
/// # Errors
/// `INVALID_REQUEST` without ids; a store error as `INTERNAL`.
pub fn newer(tks: &Tks, req: &Value) -> Result<Value, TksError> {
    let ids: Vec<String> = req
        .get("ids")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|x| !x.is_empty())
        .take(ROWS_MAX)
        .map(str::to_string)
        .collect();
    if ids.is_empty() {
        return Err(TksError::new(
            ErrorCode::InvalidRequest,
            format!("{NEWER_OP}: ids are required"),
        ));
    }
    // NS-5: `policies.recall.newer_state` off answers no rows (the page is the one without NS-1)
    if !tks.with_dispatcher(|x| x.tks.ws.policies.newer_state)? {
        return Ok(json!({"rows": []}));
    }
    let until = req.get("until").and_then(Value::as_str).unwrap_or("9999-12-31");
    let until = until.get(..10).unwrap_or(until).to_string();
    let marks: Vec<String> = (0..ids.len()).map(|i| format!("?{}", i + 1)).collect();
    let params: Vec<Value> = ids.iter().map(|i| json!(i)).collect();
    // the open rows: (subject surface, entity id, entity type, document, day), commitments and status facts
    let sql = format!(
        "SELECT c.rec_id AS id, coalesce(c.subject_surface, '') AS surface, coalesce(c.subject_entity_id, '') AS entity, \
         coalesce(e.type_id, '') AS etype, c.source_doc AS doc, coalesce(c.stated_at, substr(c.observed_at, 1, 10)) AS day \
         FROM commitments c LEFT JOIN entities e ON e.entity_id = c.subject_entity_id WHERE c.rec_id IN ({m}) \
         UNION ALL SELECT f.fact_id AS id, '' AS surface, f.subject AS entity, coalesce(e.type_id, '') AS etype, \
         coalesce(f.doc_id, f.source_doc) AS doc, coalesce(f.valid_from, substr(f.observed_at, 1, 10)) AS day FROM facts f \
         LEFT JOIN entities e ON e.entity_id = f.subject WHERE f.predicate = 'status' AND f.fact_id IN ({m})",
        m = marks.join(", ")
    );
    let open = tks
        .with_dispatcher(|d| d.tks.store.query(&sql, &params))?
        .map_err(store_err)?;
    let by_id: HashMap<String, &Map<String, Value>> = open.iter().map(|r| (g(r, "id"), r)).collect();
    let mut subjects: Vec<(String, String)> = Vec::new();
    let mut cache: HashMap<(String, String, String, String), Vec<Value>> = HashMap::new();
    let mut out = Vec::new();
    // pipe-join PJ-1: rows that name an object themselves take the subject slots first; a row that names one only through the
    // join (a short name, a bare id) comes after them, so it never takes a slot from one
    for (pass, id) in [0, 1].into_iter().flat_map(|p| ids.iter().map(move |i| (p, i))) {
        let Some(r) = by_id.get(id) else {
            continue;
        };
        let (surface, mut entity, etype, doc, day) = (
            g(r, "surface"),
            g(r, "entity"),
            g(r, "etype"),
            g(r, "doc"),
            g(r, "day"),
        );
        let mut typed = OBJECT_TYPES.contains(&etype.as_str());
        let own = typed || named_object(&surface);
        if own != (pass == 0) {
            continue;
        }
        if !typed {
            entity.clear();
            // pipe-join PJ-1: a surface the registry or the store joins to one Service / Project entity (an alias, a short name,
            // an id rows state next to its name) is that entity
            if let Some(e) = super::join::entity_of(tks, &surface, &OBJECT_TYPES)? {
                entity = e;
                typed = true;
            }
        }
        if !(typed || named_object(&surface)) {
            continue;
        }
        let surface = if named_object(&surface) {
            surface.to_lowercase()
        } else {
            String::new()
        };
        let key = (surface.clone(), entity.clone());
        if !subjects.contains(&key) {
            if subjects.len() >= SUBJECTS_MAX {
                continue;
            }
            subjects.push(key);
        }
        let doc = doc.trim_end_matches(".md").to_string();
        let ck = (surface.clone(), entity.clone(), doc.clone(), day.clone());
        if !cache.contains_key(&ck) {
            let rows = cached_candidates(tks, &surface, &entity, &doc, &day, &until)?;
            cache.insert(ck.clone(), rows);
        }
        if !cache[&ck].is_empty() {
            out.push(
                json!({"id": id, "subject": if surface.is_empty() { entity } else { surface }, "day": day,
                            "candidates": cache[&ck]}),
            );
        }
    }
    if out.is_empty() {
        return Ok(json!({"rows": out}));
    }
    with_generic(tks, req, &out)
}

/// NS-3: the answer `{rows, generic, generic_codes}`: which of the candidates' word and code keys (and the open rows' words the read
/// side sent) are the store's common vocabulary.
fn with_generic(tks: &Tks, req: &Value, out: &[Value]) -> Result<Value, TksError> {
    let mut keys: HashSet<String> = req
        .get("words")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    for r in out {
        for c in r["candidates"].as_array().into_iter().flatten() {
            keys.extend(row_keys(&format!("{} {}", s(c, "text"), s(c, "quote"))));
        }
    }
    let df = store_df(tks)?;
    let (words, codes) = generic(&df, &keys);
    Ok(json!({"rows": out, "generic": words, "generic_codes": codes}))
}

/// The store's commitment rows and, per word key and code key ([`row_keys`]), how many rows hold it.
struct Df {
    rows: u64,
    keys: HashMap<String, u64>,
}

static DF_CACHE: super::token_cache::Slot<Df> = Mutex::new(None);

/// [`Df`] of the store, read once per process and read token (as `recall.about` reads its titles).
fn store_df(tks: &Tks) -> Result<Arc<Df>, TksError> {
    super::token_cache::per_token(&DF_CACHE, tks, || store_df_read(tks))
}

fn store_df_read(tks: &Tks) -> Result<Df, TksError> {
    let rows = tks
        .with_dispatcher(|d| {
            d.tks.store.query(
                "SELECT coalesce(text, '') AS text, coalesce(quote, '') AS quote FROM commitments",
                &[],
            )
        })?
        .map_err(store_err)?;
    let mut keys: HashMap<String, u64> = HashMap::new();
    for r in &rows {
        for k in row_keys(&format!("{} {}", g(r, "text"), g(r, "quote"))) {
            *keys.entry(k).or_default() += 1;
        }
    }
    Ok(Df {
        rows: rows.len() as u64,
        keys,
    })
}

/// The keys of `keys` that are common vocabulary: words held by [`GENERIC_WORD_PERMILLE`] of the rows, codes by
/// [`GENERIC_CODE_PERMILLE`] (none in a store of fewer than [`GENERIC_STORE_MIN`] rows), sorted.
fn generic(df: &Df, keys: &HashSet<String>) -> (Vec<String>, Vec<String>) {
    let held = |k: &String, permille: u64| {
        let n = df.keys.get(k).copied().unwrap_or(0);
        df.rows >= GENERIC_STORE_MIN && n * 1000 >= df.rows * permille
    };
    let mut words: Vec<String> = keys
        .iter()
        .filter(|k| held(k, GENERIC_WORD_PERMILLE))
        .cloned()
        .collect();
    let mut codes: Vec<String> = keys
        .iter()
        .filter(|k| held(k, GENERIC_CODE_PERMILLE))
        .cloned()
        .collect();
    words.sort_dyn();
    codes.sort_dyn();
    (words, codes)
}

/// The comparison keys of a text: its content-word keys ([`key6`]) and the keys of its codes ([`codes`]).
pub(crate) fn row_keys(t: &str) -> HashSet<String> {
    content_words(t)
        .iter()
        .map(|w| key6(w))
        .chain(codes(t, "").iter().map(|c| key6(c)))
        .collect()
}

/// debt7-fix COST-R: [`candidates`] by `(store, read token, subject, entity, document, day, until)`: the store's rows change only with
/// the read token, so a later call with the same arguments (the same question again, a second page) reads no row; the cache is emptied
/// when the token moves and holds at most [`CAND_CACHE_MAX`] entries.
type CandCache = Option<(String, HashMap<String, Arc<Vec<Value>>>)>;
static CAND_CACHE: Mutex<CandCache> = Mutex::new(None);
const CAND_CACHE_MAX: usize = 512;

fn cached_candidates(
    tks: &Tks,
    surface: &str,
    entity: &str,
    doc: &str,
    day: &str,
    until: &str,
) -> Result<Vec<Value>, TksError> {
    let token = super::token_cache::store_token(tks)?;
    let key = format!("{surface}\u{1}{entity}\u{1}{doc}\u{1}{day}\u{1}{until}");
    if !token.ends_with('|')
        && let Some(v) = CAND_CACHE.lock().ok().and_then(|g| {
            g.as_ref()
                .filter(|(t, _)| *t == token)
                .and_then(|(_, m)| m.get(&key).cloned())
        })
    {
        return Ok((*v).clone());
    }
    // pipe-join PJ-1: every surface the subject is written as (its aliases, its ids)
    let names = super::join::surfaces(tks, surface, entity)?;
    let rows = candidates(tks, &names, entity, doc, day, until)?;
    if !token.ends_with('|')
        && let Ok(mut g) = CAND_CACHE.lock()
    {
        if g.as_ref()
            .is_none_or(|(t, m)| *t != token || m.len() >= CAND_CACHE_MAX)
        {
            *g = Some((token, HashMap::new()));
        }
        if let Some((_, m)) = g.as_mut() {
            m.insert(key, Arc::new(rows.clone()));
        }
    }
    Ok(rows)
}

/// The commitment rows (blocker, event, milestone) of other documents than `doc` on the subject (`surface`, lower case, or `entity`),
/// stated after `day` and not after `until`, newest first, at most [`CANDIDATES`], as search rows marked `relation: newer`. An event
/// whose own date (`due`) is not after `day` happened before the open row, so it is not a candidate (NS-2).
fn candidates(
    tks: &Tks,
    surfaces: &[String],
    entity: &str,
    doc: &str,
    day: &str,
    until: &str,
) -> Result<Vec<Value>, TksError> {
    let q = format!(
        "SELECT c.rec_id, c.kind, c.text, c.quote, c.status, c.source_doc, c.due, c.owner_surface, c.flags, \
         coalesce(c.subject_surface, '') AS subject, r.anchor_date, coalesce(c.stated_at, substr(c.observed_at, 1, 10)) AS day \
         FROM commitments c JOIN documents d ON d.doc_id = c.source_doc JOIN document_revisions r ON r.doc_id = d.doc_id \
         AND r.revision = d.current_revision WHERE (lower(c.subject_surface) IN ({names}) OR (?2 <> '' AND \
         c.subject_entity_id = ?2)) AND c.kind IN ('blocker', 'event', 'milestone') AND c.source_doc <> ?3 AND coalesce(c.stated_at, substr(c.observed_at, 1, 10)) > ?4 \
         AND coalesce(c.stated_at, substr(c.observed_at, 1, 10)) <= ?5 AND r.anchor_date <= ?5 \
         AND (c.kind <> 'event' OR coalesce(c.due, '') = '' OR substr(c.due, 1, 10) > ?4) ORDER BY day DESC, \
         c.source_doc DESC, c.rec_id LIMIT {CANDIDATES}",
        names = if surfaces.is_empty() {
            "NULL".to_string()
        } else {
            (0..surfaces.len())
                .map(|i| format!("?{}", i + 6))
                .collect::<Vec<_>>()
                .join(", ")
        }
    );
    let mut params = vec![json!(""), json!(entity), json!(doc), json!(day), json!(until)];
    params.extend(surfaces.iter().map(|x| json!(x)));
    let rows = tks
        .with_dispatcher(|d| d.tks.store.query(&q, &params))?
        .map_err(store_err)?;
    let rows: Vec<Value> = rows
        .iter()
        .map(|c| {
            let flags: Value = serde_json::from_str(&g(c, "flags")).unwrap_or_else(|_| json!([]));
            json!({"kind": "commitment", "id": g(c, "rec_id"), "doc_id": g(c, "source_doc"), "doc_date": g(c, "anchor_date"),
                   "date": g(c, "day"), "text": g(c, "text"), "quote": g(c, "quote"),
                   "status": c.get("status").cloned().unwrap_or(Value::Null), "record_kind": g(c, "kind"),
                   "due": c.get("due").cloned().unwrap_or(Value::Null), "subject": g(c, "subject"),
                   "owner_surface": c.get("owner_surface").cloned().unwrap_or(Value::Null),
                   "flags": if flags.is_array() { flags } else { json!([]) }, "relation": RELATION})
        })
        .collect();
    Ok(rows)
}

/// The content-word stems of a row (its text and quote).
fn stems(r: &Value) -> HashSet<String> {
    content_words(&format!("{} {}", s(r, "text"), s(r, "quote")))
        .iter()
        .map(|w| key6(w))
        .collect()
}

/// A word's comparison key: the first six characters of its stem (`promoted` and `promotions` meet).
fn key6(w: &str) -> String {
    stem(w).chars().take(6).collect()
}

/// The store's common vocabulary for one open row's candidates (from [`NEWER_OP`]'s answer): word keys and code keys.
#[derive(Debug, Default, Clone)]
pub struct Generic {
    /// word keys ([`key6`]) held by [`GENERIC_WORD_PERMILLE`] of the store's rows
    pub words: HashSet<String>,
    /// code keys held by [`GENERIC_CODE_PERMILLE`] of the store's rows
    pub codes: HashSet<String>,
}

fn time_rx() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(
            &format!(
                r"^(\d{{1,2}}[:.]?\d{{2}}(:\d{{2}})?z?|\d+(z|h|m|s|ms|k|gb|mb|x|th|st|nd|rd)|\d{{4}}-\d{{2}}-\d{{2}}.*|\d{{1,2}}/\d{{1,2}}(/\d{{2,4}})?|v\d|q\d|p\d+|\d+-\d+.*|{m}-?\d{{1,2}}(st|nd|rd|th)?|\d{{1,2}}-{m})$",
                m = tks_dates::MONTH_RX
            ),
        )
        .unwrap_or_else(|_| unreachable!())
    })
}

/// NS-3: the codes of a text, the tokens that name a stage, a target, a region or an id: a token of letters and digits (4 characters
/// or more: `west-9`, `wave-2`, `t2443527936`), a number of 6 digits or more, a 3-letter part of a hyphenated token (`prod-ord` gives
/// `ord`), and a word of 3 capitals (`ORD`), lower-cased. Times, dates, sizes, links and the subject's own words are not codes.
#[must_use]
pub fn codes(t: &str, subject: &str) -> HashSet<String> {
    let subj = subject.to_lowercase();
    let own = |w: &str| !subj.is_empty() && subj.contains(w);
    let mut out = HashSet::new();
    for w in toks(t) {
        if (w.contains('.') && w.contains('/')) || w.contains(".com") || time_rx().is_match(&w) {
            continue;
        }
        let letters = w.chars().any(char::is_alphabetic);
        let digits = w.chars().any(|c| c.is_ascii_digit());
        let mixed = letters && digits && w.chars().count() >= 4;
        let number = !letters && w.len() >= 6 && w.chars().all(|c| c.is_ascii_digit());
        if (mixed || number) && !own(&w) {
            out.insert(w.clone());
        }
        if w.contains('-') {
            for p in w.split('-') {
                if p.len() == 3 && p.chars().all(|c| c.is_ascii_alphabetic()) && !own(p) {
                    out.insert(p.to_string());
                }
            }
        }
    }
    for p in t.split(|c: char| !c.is_ascii_alphanumeric()) {
        if p.len() == 3 && p.chars().all(|c| c.is_ascii_uppercase()) {
            let l = p.to_lowercase();
            if !own(&l) {
                out.insert(l);
            }
        }
    }
    out
}

/// debt9-fix PJ2-CODES: NS-3's [`codes`] of a text with the family each belongs to: a number of 6+ digits is an id (`#`); a token of
/// letters and digits belongs to its letters before the first digit (`west-9` and `west-4` to `west`, `t2443527936` to `v`); a
/// 3-letter part of a hyphenated token to that token with the part masked (`gate-kxa` and `gate-kxb` to `gate-*`); a word of 3
/// capitals to `ABC`. Codes of two families never meet (a review `rv-55120931` is no id of the item).
#[must_use]
pub fn code_families(t: &str, subject: &str) -> Vec<(String, String)> {
    let all = codes(t, subject);
    let mut out = Vec::new();
    for w in toks(t) {
        let letters = w.chars().any(char::is_alphabetic);
        if all.contains(&w) {
            let fam = if letters {
                w.chars()
                    .take_while(|c| !c.is_ascii_digit())
                    .collect::<String>()
                    .trim_matches(|c: char| !c.is_alphanumeric())
                    .to_string()
            } else {
                "#".to_string()
            };
            out.push((fam, w.clone()));
        }
        if w.contains('-') {
            let parts: Vec<&str> = w.split('-').collect();
            for (i, p) in parts.iter().enumerate() {
                if all.contains(*p) && p.len() == 3 && p.chars().all(|c| c.is_ascii_alphabetic()) {
                    let mut m: Vec<&str> = parts.clone();
                    m[i] = "*";
                    out.push((m.join("-"), (*p).to_string()));
                }
            }
        }
    }
    for p in t.split(|c: char| !c.is_ascii_alphanumeric()) {
        let l = p.to_lowercase();
        if p.len() == 3 && p.chars().all(|c| c.is_ascii_uppercase()) && all.contains(&l) {
            out.push(("ABC".to_string(), l));
        }
    }
    out
}

/// debt7-fix MON-2: the month of a month name, tks-dates' (`month_of`, the one month table; MON / D7F-3 moved `status_line`'s there).
fn month_of(m: &str) -> Option<u32> {
    u32::try_from(tks_dates::month_of(&m.to_lowercase()))
        .ok()
        .filter(|n| (1..=12).contains(n))
}

fn date_rx() -> &'static [Regex; 4] {
    static R: OnceLock<[Regex; 4]> = OnceLock::new();
    R.get_or_init(|| {
        let r = |p: &str| Regex::new(p).unwrap_or_else(|_| unreachable!());
        [
            r(r"(?i)\b(?:on|in)\s+(?:the\s+)?(20\d\d)-(\d\d)-(\d\d)\b"),
            r(r"(?i)\b(?:on|in)\s+(?:the\s+)?(\d{1,2})(?:\s*[-\x{2013}]\s*(\d{1,2}))?/(20\d\d)\b"),
            r(&format!(
                r"(?i)\b(?:on|in)\s+(?:the\s+)?({m})[ -](\d{{1,2}})(?:st|nd|rd|th)?\b(?:,?\s*(20\d\d))?",
                m = tks_dates::MONTH_RX
            )),
            r(&format!(
                r"(?i)\b(?:on|in)\s+(?:the\s+)?(\d{{1,2}})(?:st|nd|rd|th)?\s+({m})\.?,?\s*(20\d\d)?",
                m = tks_dates::MONTH_RX
            )),
        ]
    })
}

/// NS-2: does the row recount the past? Every date it says something happened ON or IN (`deployed on 2030-03-02`, `blocked in 4 -
/// 5/2030`, `on Mar-02`, `on 2 March`) lies before `day`, the open row's day. A row that names no such date does not (`since <date>`,
/// `last run <date>` and `the <date> rollback` are reference points, not the row's own date). debt7-fix NS-YR: a year-less date is
/// read against `own`, the row's OWN stated day, as its nearest past occurrence ([`tks_dates::stated::past_year`]: on or before
/// `own`, at most half a year back; else `own`'s year, a coming date), not with the open row's year: `failed on Dec-30` written on
/// 2031-01-04 is 2030-12-30. ns-resid NSYR-2: when `own` does not parse, the row's ISO and `M - M/YYYY` dates are still read (they
/// carry their year) and a year-less date is read against the latest ISO date the row carries, or not at all.
#[must_use]
pub fn recounts_past(t: &str, day: &str, own: &str) -> bool {
    if day.get(..4).is_none_or(|y| y.len() < 4) {
        return false;
    }
    let [iso, my, md, dm] = date_rx();
    let mut last: Vec<String> = Vec::new();
    for c in iso.captures_iter(t) {
        last.push(format!("{}-{}-{}", &c[1], &c[2], &c[3]));
    }
    for c in my.captures_iter(t) {
        let a: u32 = c[1].parse().unwrap_or(0);
        let b: u32 = c.get(2).map_or(a, |m| m.as_str().parse().unwrap_or(0));
        if (1..=12).contains(&a) && (1..=12).contains(&b) {
            last.push(format!("{}-{b:02}-31", &c[3]));
        }
    }
    // ns-resid NSYR-2: a year-less date is read against the row's own day; when that does not parse, against the latest ISO date the
    // row carries; with neither it is not read (the row's other dates still are)
    let anchor = chrono::NaiveDate::parse_from_str(own.get(..10).unwrap_or(""), "%Y-%m-%d")
        .ok()
        .or_else(|| {
            iso_any()
                .find_iter(t)
                .filter_map(|m| chrono::NaiveDate::parse_from_str(m.as_str(), "%Y-%m-%d").ok())
                .max()
        });
    let year_of = |m: u32, d: u32| {
        anchor.map(|a| tks_dates::stated::past_year(m, d, a).unwrap_or_else(|| chrono::Datelike::year(&a)))
    };
    for c in md.captures_iter(t) {
        let d: u32 = c[2].parse().unwrap_or(0);
        if let (Some(m), true) = (month_of(&c[1]), (1..=31).contains(&d)) {
            let y = c
                .get(3)
                .map(|y| y.as_str().to_string())
                .or_else(|| year_of(m, d).map(|y| y.to_string()));
            if let Some(y) = y {
                last.push(format!("{y}-{m:02}-{d:02}"));
            }
        }
    }
    for c in dm.captures_iter(t) {
        let d: u32 = c[1].parse().unwrap_or(0);
        if let (Some(m), true) = (month_of(&c[2]), (1..=31).contains(&d)) {
            let y = c
                .get(3)
                .map(|y| y.as_str().to_string())
                .or_else(|| year_of(m, d).map(|y| y.to_string()));
            if let Some(y) = y {
                last.push(format!("{y}-{m:02}-{d:02}"));
            }
        }
    }
    !last.is_empty() && last.iter().all(|x| x.as_str() < day)
}

/// Any ISO date (`2030-03-02`) in a text: NSYR-2's anchor for a year-less date when the row's own day does not parse.
fn iso_any() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"\b20\d\d-\d\d-\d\d\b").unwrap_or_else(|_| unreachable!()))
}

/// NS-2: does the row tell what set something off (`was triggered by`, `triggering`, `caused`)? Such a row recounts how a state
/// came about, so it is not a later state of it.
#[must_use]
pub fn names_cause(t: &str) -> bool {
    toks(t)
        .iter()
        .any(|w| matches!(stem(w).as_str(), "trigger" | "caus"))
}

/// ns-resid NS-7: is the word key ([`key6`]) a time-reference word of the cues (`relative`: `last`, `today`; `now`: `current`,
/// `latest`; `history`: `previously`, `past`; the weekdays)? Two rows that share only such a word say WHEN something happened, not
/// WHAT: it shows no issue.
fn time_word(k: &str) -> bool {
    static T: OnceLock<HashSet<String>> = OnceLock::new();
    T.get_or_init(|| {
        let c = super::cues();
        c.relative
            .iter()
            .chain(&c.now)
            .chain(&c.history)
            .chain(&c.weekdays)
            .map(|w| key6(w))
            .collect()
    })
    .contains(k)
}

/// ns-resid NS-6: does the row tell about an EARLIER action (`the earlier log dive found ...`, `an earlier attempt failed`)? A row that
/// names an earlier event with a determiner and `earlier` recounts what happened before, so it is not a later state, unless it also
/// says what holds now (a `now` word of the cues: `the earlier failure is now resolved`). `no earlier than`, `earlier than planned`
/// and the adverb (`earlier this week`) are not this form.
#[must_use]
pub fn recounts_earlier(t: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    let rx = R.get_or_init(|| {
        Regex::new(r"(?i)\b(?:the|an|that|this|its|their|our|his|her)\s+earlier\b(\s+than\b)?")
            .unwrap_or_else(|_| unreachable!())
    });
    rx.captures_iter(t).any(|c| c.get(1).is_none()) && !toks(t).iter().any(|w| super::cues().now.contains(w))
}

/// The newer rows of one open row among its candidates: the newest document's rows that share [`SHARED_MIN`] stems with it (its
/// subject's own words not counted), at most [`ROWS_PER_ROW`], those that show the open row's issue first, then most shared first.
/// NS-2 (not later): a row that recounts the past ([`recounts_past`] against `day`, the open row's day; its year-less dates read
/// against its own `date`), tells what set a state off ([`names_cause`]) or tells about an earlier action ([`recounts_earlier`],
/// NS-6) is not one. NS-3 (the same issue): a row SHOWS the open row's issue when it shares one of the open row's codes
/// ([`codes`], the store's common ones not counted) or, when the open row names no code, a word that is not common ([`Generic`]) and
/// not a time-reference word ([`time_word`], NS-7). A
/// row that does not show it is about something else, and is not one, when it is a done row and the open row names a code, when it
/// names a code of its own, or when it is a blocker. NS-4 (label): any other row that does not show it is kept as a later row on the
/// object (`relation: later_on`, with `object`), not as a newer state: it does not say the open row's issue changed.
#[must_use]
pub fn pick(
    open: &Value,
    subject: &str,
    day: &str,
    candidates: &[Value],
    on_page: &[&str],
    generic: &Generic,
) -> Vec<Value> {
    let subj: HashSet<String> = content_words(&subject.replace(['-', '_', ':', '/'], " "))
        .iter()
        .map(|w| key6(w))
        .chain(std::iter::once(key6(&subject.to_lowercase())))
        .collect();
    let mine: HashSet<String> = stems(open).difference(&subj).cloned().collect();
    let text = |r: &Value| format!("{} {}", s(r, "text"), s(r, "quote"));
    let open_codes: HashSet<String> = codes(&text(open), subject)
        .into_iter()
        .filter(|c| !generic.codes.contains(&key6(c)))
        .collect();
    let scored: Vec<(bool, usize, &Value)> = candidates
        .iter()
        .filter(|c| {
            !recounts_past(&text(c), day, s(c, "date"))
                && !names_cause(&text(c))
                && !recounts_earlier(&text(c))
        })
        .filter_map(|c| {
            let shared: Vec<String> = stems(c)
                .difference(&subj)
                .filter(|w| mine.contains(*w))
                .cloned()
                .collect();
            if shared.len() < SHARED_MIN {
                return None;
            }
            // debt7-fix COST-R: the candidate's codes once
            let theirs = codes(&text(c), subject);
            let shows = if open_codes.is_empty() {
                shared.iter().any(|w| !generic.words.contains(w) && !time_word(w))
            } else {
                !open_codes.is_disjoint(&theirs)
            };
            // a row that does not show the issue is about something else when it is a done row and the open row names a code, when
            // it names a code of its own (another stage, target or id), or when it is a blocker (another blocker on the object)
            if !shows {
                let done = s(c, "status") == "done";
                let own = theirs.iter().any(|x| !generic.codes.contains(&key6(x)));
                if (done && !open_codes.is_empty()) || own || s(c, "record_kind") == "blocker" {
                    return None;
                }
            }
            Some((shows, shared.len(), c))
        })
        .collect();
    // the newest document that says it (candidates come newest first): an older one is superseded too
    let Some(best) = scored.first().map(|(_, _, c)| s(c, "doc_id").to_string()) else {
        return Vec::new();
    };
    // a row of the page is not repeated (when the newest state is on the page, nothing older is shown instead)
    let mut rows: Vec<(bool, usize, &Value)> = scored
        .into_iter()
        .filter(|(_, _, c)| s(c, "doc_id") == best && !on_page.contains(&s(c, "id")))
        .collect();
    // pipe-join PJ-2: a blocker that a done row of its own document closes (stated not before it, sharing CLOSE_MIN of its
    // uncommon words; the one sharing most) is no newer state: the done row is, in its place
    let fine = |c: &&Value| {
        !recounts_past(&text(c), day, s(c, "date")) && !names_cause(&text(c)) && !recounts_earlier(&text(c))
    };
    let mut i = 0;
    while i < rows.len() {
        let r = rows[i].2;
        let closer = (s(r, "record_kind") == "blocker" && s(r, "status") == "blocked")
            .then(|| {
                candidates
                    .iter()
                    .filter(fine)
                    .filter(|d| s(d, "doc_id") == s(r, "doc_id"))
                    .filter_map(|d| Some((closes(d, r, subject, &subj, generic)?, d)))
                    .max_by(|a, b| a.0.cmp(&b.0).then_with(|| s(b.1, "id").cmp(s(a.1, "id"))))
                    .map(|(_, d)| d)
            })
            .flatten();
        match closer {
            Some(d) => {
                let (shows, n, _) = rows.remove(i);
                if !on_page.contains(&s(d, "id")) && !rows.iter().any(|x| s(x.2, "id") == s(d, "id")) {
                    rows.insert(i, (shows, n, d));
                    i += 1;
                }
            }
            None => i += 1,
        }
    }
    rows.sort_by_key_dyn(|r| (std::cmp::Reverse(r.0), std::cmp::Reverse(r.1)));
    rows.into_iter()
        .take(ROWS_PER_ROW)
        .map(|(shows, _, c)| {
            let mut v = c.clone();
            if !shows {
                v["relation"] = json!(LATER_ON);
                v["object"] = json!(subject);
            }
            v
        })
        .collect()
}

/// pipe-join PJ-2: the cue words of a row that reports a state CLEARED (`lifted`, `resolved`, `passed`, `re-enabled`) and of one
/// that negates or keeps it (`not`, `never`, `still`), from data/cues.json (`cleared`, `negation`; generic English).
fn clear_cues() -> &'static (HashSet<String>, HashSet<String>) {
    static C: OnceLock<(HashSet<String>, HashSet<String>)> = OnceLock::new();
    C.get_or_init(|| {
        let v: Value = tks_core::json::parse_str(crate::CUES_JSON).unwrap_or(Value::Null);
        let set = |k: &str| -> HashSet<String> {
            v.get(k)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        };
        (set("cleared"), set("negation"))
    })
}

/// pipe-join PJ-2: does `done` close the blocked `blocker` of the same item? It is a done row stated on or after the blocker's
/// day, it says the state cleared (a `cleared` cue, no `negation` cue and no `n't`), and it shares at least [`CLOSE_MIN`] of
/// the blocker's words, whole stems (two ids that share a prefix are two ids), not the subject's own words, the store's common
/// vocabulary or time-reference words; when both name codes (NS-3's [`codes`]: a stage, a target, a region or an id; the store's
/// common codes and the subject's own words not counted) they share one (debt9-fix PJ2-CODES: `gate-kxa` and `gate-kxb`, `west-9`
/// and `west-4`, two ids are two items). The answer is how many words it shares.
#[must_use]
pub(crate) fn closes(
    done: &Value,
    blocker: &Value,
    subject: &str,
    subj: &HashSet<String>,
    generic: &Generic,
) -> Option<usize> {
    if s(done, "status") != "done"
        || s(done, "id") == s(blocker, "id")
        || s(done, "date") < s(blocker, "date")
    {
        return None;
    }
    let t = format!("{} {}", s(done, "text"), s(done, "quote"));
    let words = toks(&t);
    let (cleared, negation) = clear_cues();
    // `re-enabled` / `re-opened` read as their verb
    if !words
        .iter()
        .any(|w| cleared.contains(w) || w.strip_prefix("re-").is_some_and(|v| cleared.contains(v)))
        || words.iter().any(|w| negation.contains(w))
        || t.to_lowercase().contains("n't")
    {
        return None;
    }
    let whole = |r: &Value| -> HashSet<String> {
        content_words(&format!("{} {}", s(r, "text"), s(r, "quote")))
            .iter()
            .filter(|w| {
                let k = key6(w);
                !subj.contains(&k) && !generic.words.contains(&k) && !time_word(&k)
            })
            .map(|w| stem(w))
            .collect()
    };
    // two rows that each name codes of one family (NS-3's codes, grouped by [`code_families`]) and share none of them are about two
    // items: two ids, two stages of one prefix, two regions of one name
    let fams = |r: &Value| -> HashMap<String, HashSet<String>> {
        let mut m: HashMap<String, HashSet<String>> = HashMap::new();
        for (f, c) in code_families(&format!("{} {}", s(r, "text"), s(r, "quote")), subject) {
            if !generic.codes.contains(&key6(&c)) {
                m.entry(f).or_default().insert(c);
            }
        }
        m
    };
    let (a, b) = (fams(blocker), fams(done));
    if a.iter().any(|(f, x)| b.get(f).is_some_and(|y| x.is_disjoint(y))) {
        return None;
    }
    let n = whole(blocker).intersection(&whole(done)).count();
    (n >= CLOSE_MIN).then_some(n)
}

/// The newer-state rows of the first page's open rows (the first `first_rows` of `picked` that have no `later` yet), by row key.
pub(crate) fn rows(
    run: &mut Run<'_>,
    picked: &[&Value],
    first_rows: usize,
    has_later: &HashSet<String>,
    as_of: Option<&str>,
) -> HashMap<String, Vec<Value>> {
    let first = &picked[..first_rows.min(picked.len())];
    let on_page: Vec<&str> = first.iter().map(|r| s(r, "id")).collect();
    let open: Vec<&Value> = first
        .iter()
        .copied()
        .filter(|r| {
            let state = (s(r, "kind") == "commitment"
                && s(r, "record_kind") == "blocker"
                && s(r, "status") == "blocked")
                || (s(r, "kind") == "fact" && s(r, "predicate") == "status");
            state && !has_later.contains(&row_key(r))
        })
        .take(ROWS_MAX)
        .collect();
    if open.is_empty() {
        return HashMap::new();
    }
    let words: HashSet<String> = open
        .iter()
        .flat_map(|r| row_keys(&format!("{} {}", s(r, "text"), s(r, "quote"))))
        .collect();
    let mut words: Vec<String> = words.into_iter().collect();
    words.sort_dyn();
    let mut req = json!({"ids": open.iter().map(|r| s(r, "id")).collect::<Vec<_>>(), "words": words});
    if let Some(d) = as_of {
        req["until"] = json!(d);
    }
    let r = run.call(NEWER_OP, req);
    let set = |k: &str| -> HashSet<String> {
        r.get(k)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect()
    };
    let generic = Generic {
        words: set("generic"),
        codes: set("generic_codes"),
    };
    let mut out: HashMap<String, Vec<Value>> = HashMap::new();
    for x in r.get("rows").and_then(Value::as_array).into_iter().flatten() {
        let Some(row) = open.iter().find(|o| s(o, "id") == s(x, "id")) else {
            continue;
        };
        let cands: Vec<Value> = x
            .get("candidates")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let v = pick(row, s(x, "subject"), s(x, "day"), &cands, &on_page, &generic);
        if !v.is_empty() {
            out.insert(row_key(row), v);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::named_object;

    #[test]
    fn class_newer_state_named_object() {
        for yes in [
            "OrbitLedgerIngestService",
            "Pipeline:8812094",
            "qb-west-9-ledger-sync",
            "gamma-kx-dataplane",
            "QuillFeed2",
            "deploy/ledger/main",
        ] {
            assert!(named_object(yes), "{yes}");
        }
        for no in [
            "First Reply SLA",
            "auto-tidy",
            "follow-up",
            "Ledger",
            "the ledger service",
            "iPad",
            "12345",
            "",
        ] {
            assert!(!named_object(no), "{no}");
        }
    }
}
