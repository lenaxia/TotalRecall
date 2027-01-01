//! `due_resolve` (D65 to D68, `tks/due_resolve.py`): a day for a due phrase the extractor left null, resolved against the anchor of the
//! place the phrase was written (the date of the correspondence block, the meeting date, the document date), and the flag
//! `due_period` for a period phrase (`next week`, `end of month`, `Q3`, `sprint 4`), which never gets a day.
//!
//! Everything here is pure: [`find_phrases`], [`choose`], [`anchor_for`], [`decide`], [`apply_fixes`], [`info_from_resolve`],
//! [`effective_due`], [`guard_violations`] and the document step [`analyse_doc`] (the caller supplies the text, the manifest data,
//! whether the document is a meeting summary and the span of a record's quote). Reading and writing the sidecar
//! `passes/<doc>/due_resolve.json` is the engine's. The pattern sources are generated from the reference (`due_data.rs`,
//! `rust/tools/gen_due_data.py`) and run on the Python-`re` compatible engine of `tks-dates` with the PLAIN `re.I` folding
//! (`Regex::new_py`): the reference compiles them with `re.compile(..., re.I)`.

use crate::due_data as data;
use crate::fix::{fix_key, unreadable_record};
use serde_json::{Map, Value, json};
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;
use tks_chunker::correspondence::{Block, author_at, block_at, correspondence_blocks};
use tks_core::Fault;
use tks_core::pyval::{clip_chars, py_str};
use tks_dates::pyre::Regex;
use tks_dates::{
    Resolution, doc_anchor, is_iso_date_str, parse_date_value, parse_partial, resolve, resolve_field,
    resolve_relative, resolve_week_of,
};
use tks_ontology::truthy;
use tks_textnorm::{collapse_ws, is_py_space};

pub use data::{BASES, INFER_MIN_BLOCK_CONFIDENCE, PERIOD_FLAG, RESOLVE_FLAG, RULE, RULE_VERSION};

/// A day-level phrase or a period phrase.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Day,
    Period,
}

impl Kind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Day => "day",
            Kind::Period => "period",
        }
    }
}

/// One due phrase found in a text (`find_phrases`): code point offsets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Phrase {
    pub start: usize,
    pub end: usize,
    pub phrase: String,
    pub kind: Kind,
    pub shape: &'static str,
}

impl Phrase {
    #[must_use]
    pub fn to_value(&self) -> Value {
        json!({"start": self.start, "end": self.end, "phrase": self.phrase, "kind": self.kind.as_str(), "shape": self.shape})
    }
}

struct Rx {
    sent_end: Regex,
    or_day: Regex,
    end_of_period: Regex,
    wd: Regex,
    forward: Regex,
    deadline_head: Regex,
    tonight: Regex,
    day: Vec<(&'static str, Regex)>,
    period: Vec<(&'static str, Regex)>,
    wd_only: Regex,
    no_possessive: Regex,
    eod_start: Regex,
    cue_sub: Regex,
    target_sub: Regex,
}

/// C-02 (size-window): a year-less day written after a target or estimate label (`ECD 12/14`, `ETA: Jan 5`, `target date 3/1`). The
/// reference finds a day only after a due cue (`by`, `before`, `due`, ...), so such a record kept a null due. Rust only, a
/// post-parity fix (DECISIONS SW-5).
pub const SHAPE_TARGET: &str = "absolute_target";

/// The label before the day (the shared list, `tks_dates::labels`), then punctuation and joiners (`ETA is`, `ECD moved to`).
fn target_cue() -> String {
    format!(
        r"(?:{})[\s:*_`\-–]*(?:(?:{})\s+)*",
        tks_dates::labels::TARGET_LABEL,
        tks_dates::labels::TARGET_JOINER
    )
}

/// The target shape: [`target_cue`] and the day part of the reference's `absolute` shape (its pattern after the due cue).
fn target_pattern() -> String {
    let abs = data::DAY_SHAPES
        .iter()
        .find(|(n, _)| *n == "absolute")
        .map_or("", |(_, p)| *p);
    let day = abs.strip_prefix(&format!(r"\b{}\s+", data::CUE)).unwrap_or(abs);
    format!(r"\b{}\s*{day}", target_cue())
}

fn rx() -> &'static Rx {
    static CELL: OnceLock<Rx> = OnceLock::new();
    CELL.get_or_init(|| {
        let c = |p: &str| Regex::new_py(p, true).unwrap_or_else(|_| Regex::never());
        Rx {
            sent_end: Regex::new_py(data::SENT_END, false).unwrap_or_else(|_| Regex::never()),
            or_day: c(data::OR_DAY),
            end_of_period: c(data::END_OF_PERIOD),
            wd: c(data::WD),
            forward: c(r"\b(?:next|coming|upcoming|following)\b"),
            deadline_head: c(&format!(r"^(?:{}\s+|{}\b)", data::CUE, data::EOD)),
            tonight: c(r"\b(?:tonight|this (?:morning|afternoon|evening)|later today|end of today)\b"),
            day: data::DAY_SHAPES
                .iter()
                .map(|(n, p)| (*n, c(p)))
                .chain(std::iter::once((SHAPE_TARGET, c(&target_pattern()))))
                .collect(),
            period: data::PERIOD_SHAPES.iter().map(|(n, p)| (*n, c(p))).collect(),
            wd_only: c(data::WD_ONLY),
            no_possessive: c(data::NO_POSSESSIVE),
            eod_start: c(&format!(r"^{}\b", data::EOD)),
            cue_sub: c(&format!(r"^{}\s+(?:{}\.?,?\s+)?", data::CUE, data::WD_ANY)),
            target_sub: c(&format!(r"^{}\s*(?:{}\.?,?\s+)?", target_cue(), data::WD_ANY)),
        }
    })
}

/// True when every pattern of this module compiles (a unit test asserts it).
#[must_use]
pub fn patterns_compile() -> bool {
    let c = |p: &str| Regex::new_py(p, true).is_ok();
    data::DAY_SHAPES.iter().all(|(_, p)| c(p))
        && data::PERIOD_SHAPES.iter().all(|(_, p)| c(p))
        && c(data::WD_ONLY)
        && c(data::NO_POSSESSIVE)
        && c(&format!(r"^{}\b", data::EOD))
        && c(&format!(r"^{}\s+(?:{}\.?,?\s+)?", data::CUE, data::WD_ANY))
        && Regex::new_py(data::SENT_END, false).is_ok()
        && c(data::OR_DAY)
        && c(data::END_OF_PERIOD)
        && c(data::WD)
        && c(&format!(r"^(?:{}\s+|{}\b)", data::CUE, data::EOD))
}

use tks_core::SortDyn;
use tks_textnorm::py_strip as strip;

/// `re.findall(r"[A-Za-z]+", s)`.
fn ascii_words(s: &[char]) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for c in s {
        if c.is_ascii_alphabetic() {
            cur.push(*c);
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn chars_between(t: &[char], a: usize, b: usize) -> &[char] {
    &t[a.min(t.len())..b.min(t.len())]
}

/// Every due phrase in `text`, in order of position (longest first at one position, no overlaps). A bare weekday inside running text
/// needs a cue word in front of it (`by`, `on`, `before`, `this`, ...) and must not be a possessive; `relaxed` (a `due_raw` field,
/// whose whole content is a due phrase) drops that test. A text that is not a string, or is blank, has none.
#[must_use]
pub fn find_phrases(text: &Value, relaxed: bool) -> Vec<Phrase> {
    let Some(text) = text.as_str() else {
        return Vec::new();
    };
    if strip(text).is_empty() {
        return Vec::new();
    }
    let r = rx();
    if relaxed {
        let stripped = strip(text);
        let sc: Vec<char> = stripped.chars().collect();
        if r.wd_only.search(&sc).is_some() {
            return vec![Phrase {
                start: 0,
                end: sc.len(),
                phrase: stripped.to_string(),
                kind: Kind::Day,
                shape: "weekday",
            }];
        }
    }
    let t: Vec<char> = text.chars().collect();
    let mut found: Vec<Phrase> = Vec::new();
    for (kind, shapes) in [(Kind::Day, &r.day), (Kind::Period, &r.period)] {
        for (shape, rg) in shapes {
            for m in rg.find_all(&t) {
                let (s, e) = (m.start(), m.end());
                let phrase: String = t[s..e].iter().collect();
                let poss = || {
                    let tail = chars_between(&t, e, e + 3);
                    r.no_possessive.match_start(tail).is_some()
                };
                if *shape == "weekday" && !relaxed {
                    let lower = phrase.to_lowercase();
                    let first = lower.split(is_py_space).find(|w| !w.is_empty()).unwrap_or("");
                    let before = ascii_words(chars_between(&t, s.saturating_sub(24), s));
                    let cue = matches!(first, "this" | "next" | "coming" | "upcoming" | "the")
                        || {
                            let pc: Vec<char> = phrase.chars().collect();
                            r.eod_start.match_start(&pc).is_some()
                        }
                        || before
                            .last()
                            .is_some_and(|w| data::WEEKDAY_CUES.contains(&w.to_lowercase().as_str()));
                    if !cue || poss() {
                        continue;
                    }
                }
                if (matches!(*shape, "today" | "tomorrow") || kind == Kind::Period) && poss() {
                    continue; // `next week's dates`, `today's numbers`: a modifier, not a due
                }
                found.push(Phrase {
                    start: s,
                    end: e,
                    phrase,
                    kind,
                    shape,
                });
            }
        }
    }
    // RX-1: a day that depends on another day (`the Friday after the holiday week`): the calendar's shapes, longest at a position
    for (s, e, shape) in tks_dates::anchored::calendar().find(&t) {
        found.push(Phrase {
            start: s,
            end: e,
            phrase: t[s..e].iter().collect(),
            kind: Kind::Day,
            shape,
        });
    }
    found.sort_by_key_dyn(|f| (f.start, Reverse(f.end - f.start)));
    let mut out = Vec::new();
    let mut last = 0usize;
    let mut first = true;
    for f in found {
        if first || f.start >= last {
            last = f.end;
            first = false;
            out.push(f);
        }
    }
    out
}

/// `due_resolve.choose`: the phrase of a record: where it was found and the text it was found in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chosen {
    pub phrase: Phrase,
    /// `due_raw` or `quote`
    pub source: &'static str,
    pub text: String,
}

fn rec_get<'a>(rec: &'a Value, key: &str) -> Option<&'a Value> {
    rec.get(key)
}

fn rec_str<'a>(rec: &'a Value, key: &str) -> Option<&'a str> {
    rec_get(rec, key).and_then(Value::as_str)
}

fn is_cue_word(w: &str) -> bool {
    matches!(
        w.to_lowercase().as_str(),
        "by" | "before" | "until" | "till" | "due" | "deadline"
    )
}

/// The phrase that decides a record: a day-level phrase in `due_raw`, else in the quote, else a period phrase (`due_raw` first). A
/// phrase that carries a due cue (`by`, `before`, ...) wins over an earlier one without.
pub fn choose(rec: &Value) -> Result<Option<Chosen>, Fault> {
    let mut cands: Vec<Chosen> = Vec::new();
    for (source, key, relaxed) in [("due_raw", "due_raw", true), ("quote", "quote", false)] {
        let Some(v) = rec_get(rec, key) else { continue };
        for f in find_phrases(v, relaxed) {
            if source == "due_raw"
                && (f.shape == "absolute"
                    || f.shape == SHAPE_TARGET
                    || (f.kind == Kind::Period && {
                        let s = v.as_str().unwrap_or("");
                        parse_partial(s, None)?.is_some()
                    }))
            {
                continue; // an absolute / quarter `due_raw` is the validator's own business (`dates.resolve_field`)
            }
            cands.push(Chosen {
                text: v.as_str().unwrap_or("").to_string(),
                phrase: f,
                source,
            });
        }
    }
    let cued = |c: &Chosen| {
        let t: Vec<char> = c.text.chars().collect();
        let pre = ascii_words(chars_between(
            &t,
            c.phrase.start.saturating_sub(14),
            c.phrase.start,
        ));
        pre.last().is_some_and(|w| is_cue_word(w))
    };
    // RX-1: a bound (`after the holidays`) is a due only when a cue word introduces it (`until after ...`); otherwise any other day
    // or period phrase of the record comes first, and the bound is the last resort
    let bound = |c: &Chosen| c.phrase.shape == tks_dates::anchored::SHAPE_BOUND;
    let late: Vec<Chosen> = cands.iter().filter(|c| bound(c) && !cued(c)).cloned().collect();
    cands.retain(|c| !bound(c) || cued(c));
    cands.extend(late.iter().map(|c| {
        let mut c = c.clone();
        c.phrase.kind = Kind::Period; // sorts after the day pool; marked back below
        c
    }));
    for kind in [Kind::Day, Kind::Period] {
        let mut pool: Vec<&Chosen> = cands.iter().filter(|c| c.phrase.kind == kind).collect();
        if kind == Kind::Period && pool.iter().any(|c| !bound(c)) {
            pool.retain(|c| !bound(c));
        }
        if pool.is_empty() {
            continue;
        }
        pool.sort_by_key_dyn(|c| {
            (
                u8::from(c.source != "due_raw"),
                u8::from(!cued(c)),
                c.phrase.start,
            )
        });
        return Ok(pool.first().map(|c| {
            let mut c = (*c).clone();
            if bound(&c) {
                c.phrase.kind = Kind::Day;
            }
            c
        }));
    }
    Ok(None)
}

/// `due_resolve.anchor_for`: where the phrase was written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Anchor {
    pub date: String,
    pub basis: &'static str,
    pub header: Option<String>,
    pub style: Option<String>,
}

/// Where the phrase was written: a meeting summary -> the meeting date; a quote inside a block of a person (confidence at least
/// `INFER_MIN_BLOCK_CONFIDENCE`) -> the block's date; inside quoted text -> the date of the nearest enclosing header that has one;
/// otherwise the document date.
pub fn anchor_for(
    span: Option<(usize, usize)>,
    blocks: &[Block],
    is_meeting: bool,
    meta: &Value,
) -> Result<Option<Anchor>, Fault> {
    anchor_for_text(span, blocks, is_meeting, meta, "")
}

/// [`anchor_for`] with the document text (rule version 2, CF-4): a document whose only date is when the page was saved or imported
/// (`dates.modified_date_only`) gives no document anchor.
pub fn anchor_for_text(
    span: Option<(usize, usize)>,
    blocks: &[Block],
    is_meeting: bool,
    meta: &Value,
    text: &str,
) -> Result<Option<Anchor>, Fault> {
    let plain = |date: String, basis| Anchor {
        date,
        basis,
        header: None,
        style: None,
    };
    if is_meeting {
        return Ok(doc_anchor(meta).map(|(d, _)| plain(d.to_string(), "relative_to_meeting")));
    }
    if let (Some((s, e)), false) = (span, blocks.is_empty())
        && let Some(a) = author_at(blocks, s, Some(e))
    {
        if let Some(bd) = a.block_date.as_ref().filter(|d| !d.is_empty())
            && a.confidence >= INFER_MIN_BLOCK_CONFIDENCE
            && a.author_kind == "person"
        {
            return Ok(Some(Anchor {
                date: bd.clone(),
                basis: "relative_to_block",
                header: Some(a.header.clone()),
                style: Some(a.style.to_string()),
            }));
        }
        if a.quoted {
            let mut b = block_at(blocks, s, Some(e));
            while let Some(x) = b {
                if x.block_date.as_ref().is_some_and(|d| !d.is_empty()) {
                    break;
                }
                let Some(p) = x.parent else { break };
                b = blocks.get(p);
            }
            if let Some(x) = b
                && let Some(bd) = x.block_date.as_ref().filter(|d| !d.is_empty())
                && x.author_kind == "person"
                && x.confidence >= INFER_MIN_BLOCK_CONFIDENCE
            {
                return Ok(Some(Anchor {
                    date: bd.clone(),
                    basis: "relative_to_block",
                    header: Some(x.header.clone()),
                    style: Some(x.style.to_string()),
                }));
            }
        }
    }
    // a meta that is not an object is "no metadata", as in `dates.doc_anchor` (row 42, D90)
    let empty = Value::Object(serde_json::Map::new());
    let meta = if meta.is_object() { meta } else { &empty };
    if tks_dates::modified_date_only(meta, text) {
        return Ok(None); // the document date is only when the page was saved or imported (CF-4)
    }
    let null = Value::Null;
    if let Some(d) = parse_date_value(meta.get("date").unwrap_or(&null)) {
        return Ok(Some(plain(d.to_string(), "relative_to_doc")));
    }
    Ok(doc_anchor(meta).map(|(d, _)| plain(d.to_string(), "relative_to_doc")))
}

/// A resolved day phrase: `resolve_phrase`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DayResolution {
    pub iso: String,
    pub rule: String,
    pub confidence: String,
    pub direction: String,
    /// the second day of `A or B` (rule version 2)
    pub end: Option<String>,
}

fn rule_of(res: &Resolution) -> String {
    // `basis.split(";")[0].split(":", 1)[1]`
    let head = res.basis.split(';').next().unwrap_or("");
    head.split_once(':').map_or(String::new(), |(_, r)| r.to_string())
}

fn direction_of(d: &str) -> String {
    if d == "past" || d == "future" {
        d.to_string()
    } else {
        "future".to_string()
    }
}

/// A found day phrase against `anchor`: not resolvable (the phrase falls before the anchor, a bad date, a year-less absolute date whose
/// direction stays unknown) is `None`.
pub fn resolve_phrase(f: &Phrase, anchor: &str, rec: Option<&Value>) -> Result<Option<DayResolution>, Fault> {
    let anchor_v = Value::String(anchor.to_string());
    let r: Option<Resolution> = match f.shape {
        "week_of" => resolve_week_of(&Value::String(f.phrase.clone()), &anchor_v)?,
        "absolute" => {
            let Some(a) = parse_date_value(&anchor_v) else {
                return Ok(None);
            };
            let pc: Vec<char> = f.phrase.chars().collect();
            let body: String = match rx().cue_sub.search(&pc) {
                Some(m) => pc[m.end()..].iter().collect(),
                None => f.phrase.clone(),
            };
            let empty = Value::Null;
            let rec = rec.filter(|r| r.is_object()).unwrap_or(&empty);
            let qd = rec_str(rec, "date_direction").filter(|d| matches!(*d, "past" | "future"));
            let quote = rec_str(rec, "quote").map(collapse_ws).unwrap_or_default();
            let meta = json!({"date": a.to_string(), "file": "due_resolve"});
            let q = if quote.is_empty() {
                f.phrase.as_str()
            } else {
                quote.as_str()
            };
            let r0 = resolve(&body, &meta, "", q, qd)?;
            let r0 = r0.filter(|r0| {
                !(r0.end.is_some()
                    || (r0.direction != "past"
                        && r0.direction != "future"
                        && !r0.basis.contains("explicit-year"))
                    || r0.confidence == "low")
            });
            r0.map(|r0| Resolution {
                iso: r0.iso,
                confidence: r0.confidence,
                basis: format!("relative:absolute;anchor={a}"),
                direction: r0.direction,
                direction_source: r0.direction_source,
                end: None,
                period: None,
            })
        }
        SHAPE_TARGET => resolve_target(f, &anchor_v, rec)?,
        _ => {
            let r = resolve_relative(&Value::String(f.phrase.clone()), &anchor_v)?;
            if r.as_ref().is_some_and(|x| x.end.is_some()) {
                return Ok(None); // a span (`next week` through the relative rules) is never a day here
            }
            r
        }
    };
    Ok(r.map(|r| DayResolution {
        rule: rule_of(&r),
        direction: direction_of(&r.direction),
        iso: r.iso,
        confidence: r.confidence,
        end: None,
    }))
}

/// C-02: the day after a target label, resolved like any year-less date (`tks_dates::resolve`) against `anchor`: the direction the
/// record states, else the nearest reading. A label is no deadline cue, so the confidence is at most `medium`; a `low` reading (far
/// from the anchor) is kept as `low`, a span is not a day.
fn resolve_target(f: &Phrase, anchor_v: &Value, rec: Option<&Value>) -> Result<Option<Resolution>, Fault> {
    let Some(a) = parse_date_value(anchor_v) else {
        return Ok(None);
    };
    let pc: Vec<char> = f.phrase.chars().collect();
    let body: String = match rx().target_sub.search(&pc) {
        Some(m) => pc[m.end()..].iter().collect(),
        None => f.phrase.clone(),
    };
    let empty = Value::Null;
    let rec = rec.filter(|r| r.is_object()).unwrap_or(&empty);
    let qd = rec_str(rec, "date_direction").filter(|d| matches!(*d, "past" | "future"));
    let quote = rec_str(rec, "quote").map(collapse_ws).unwrap_or_default();
    let meta = json!({"date": a.to_string(), "file": "due_resolve"});
    let q = if quote.is_empty() {
        f.phrase.as_str()
    } else {
        quote.as_str()
    };
    let Some(r0) = resolve(&body, &meta, "", q, qd)?.filter(|r0| r0.end.is_none()) else {
        return Ok(None);
    };
    Ok(Some(Resolution {
        iso: r0.iso,
        confidence: if r0.confidence == "low" { "low" } else { "medium" }.into(),
        basis: format!("relative:{SHAPE_TARGET};anchor={a}"),
        direction: r0.direction,
        direction_source: r0.direction_source,
        end: None,
        period: None,
    }))
}

/// `period_label`: the phrase as a slug (`next-week`), at most 40 characters.
#[must_use]
pub fn period_label(phrase: &str) -> String {
    let low = collapse_ws(phrase).to_lowercase();
    let mut slug = String::new();
    let mut sep = false;
    for c in low.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if sep {
                slug.push('-');
            }
            sep = false;
            slug.push(c);
        } else {
            sep = true;
        }
    }
    // a leading separator run becomes `-` in Python before `strip("-")`, and a trailing one the same: both are removed
    let slug = clip_chars(slug.trim_matches('-'), 40);
    if slug.is_empty() {
        "period".to_string()
    } else {
        slug
    }
}

/// `info_from_resolve`: the validator's view of a record's `due_resolve` -> `(iso, due_basis info, flag)`, or `None` when it does not
/// apply (not an object, wrong basis, `due` already something else). Day: `due` equals `dr.iso`; period: `due` is null.
#[must_use]
pub fn info_from_resolve(dr: &Value, due: &Value) -> Option<(Option<String>, Value, &'static str)> {
    let m = dr.as_object()?;
    let basis = m
        .get("basis")
        .and_then(Value::as_str)
        .filter(|b| data::BASES.contains(b))?;
    let anchor = m
        .get("anchor")
        .and_then(Value::as_str)
        .filter(|a| is_iso_date_str(a))?;
    let rule = m.get("rule").and_then(Value::as_str)?;
    let raw = m
        .get("phrase")
        .and_then(Value::as_str)
        .filter(|p| !strip(p).is_empty());
    let confidence = m
        .get("confidence")
        .and_then(Value::as_str)
        .filter(|c| matches!(*c, "high" | "medium" | "low"))
        .unwrap_or("medium");
    let direction = m
        .get("direction")
        .and_then(Value::as_str)
        .filter(|d| matches!(*d, "past" | "future"))
        .unwrap_or("future");
    let mut base = Map::new();
    base.insert("confidence".into(), json!(confidence));
    base.insert("basis".into(), json!(basis));
    base.insert("relative_rule".into(), json!(clip_chars(rule, 40)));
    base.insert("anchor".into(), json!(anchor));
    base.insert("direction".into(), json!(direction));
    base.insert("direction_source".into(), json!("none"));
    base.insert("raw".into(), raw.map_or(Value::Null, |r| json!(r)));
    let iso_ok = |k: &str| m.get(k).and_then(Value::as_str).filter(|i| is_iso_date_str(i));
    if m.get("period") == Some(&Value::Bool(true)) {
        let label = match m.get("period_label") {
            Some(v) if truthy(v) => py_str(v),
            _ => "period".to_string(),
        };
        if let (Some(iso), Some(end)) = (iso_ok("iso"), iso_ok("end")) {
            // a relative period with its span (rule version 2)
            if !due.is_null() && due.as_str() != Some(iso) {
                return None;
            }
            if confidence == "high" {
                base.insert("confidence".into(), json!("medium"));
            }
            base.insert("iso".into(), json!(iso));
            base.insert("end".into(), json!(end));
            base.insert("period".into(), json!(clip_chars(&label, 40)));
            base.insert("precision".into(), json!("period"));
            return Some((Some(iso.to_string()), Value::Object(base), data::PERIOD_FLAG));
        }
        if !due.is_null() {
            return None;
        }
        base.insert("iso".into(), Value::Null);
        base.insert("end".into(), Value::Null);
        base.insert("period".into(), json!(clip_chars(&label, 40)));
        base.insert("precision".into(), json!("period"));
        return Some((None, Value::Object(base), data::PERIOD_FLAG));
    }
    let iso = m
        .get("iso")
        .and_then(Value::as_str)
        .filter(|i| is_iso_date_str(i))?;
    if due.as_str() != Some(iso) {
        return None;
    }
    let end = iso_ok("end").filter(|e| *e > iso);
    base.insert("iso".into(), json!(iso));
    base.insert("end".into(), end.map_or(Value::Null, |e| json!(e)));
    base.insert("precision".into(), json!("day"));
    Some((Some(iso.to_string()), Value::Object(base), data::RESOLVE_FLAG))
}

/// The due `commitments.validate_record` would store for `rec` (`None`: none): `due` / `due_raw` / `date_direction` through
/// `dates.resolve_field`, then the post-pass basis ([`info_from_resolve`]). A record whose stored `due` is null can still have one
/// (`due_raw` `Oct 7`, direction `past`). Never fails: an unreadable `due_raw` counts as "has one".
#[must_use]
pub fn effective_due(rec: &Value, meta: &Value, text: &str) -> Option<String> {
    let due = rec_str(rec, "due");
    let raw = rec_str(rec, "due_raw").map(collapse_ws);
    let qd = rec_str(rec, "date_direction");
    let anchor = rec_str(rec, "due_anchor")
        .and_then(|a| parse_date_value(&Value::String(a.to_string())))
        .map_or(Value::Null, |d| Value::String(d.to_string()));
    let quote = rec_str(rec, "quote").map(collapse_ws).unwrap_or_default();
    let raw_v = match raw.as_deref() {
        Some(r) if !r.is_empty() => Value::String(r.to_string()),
        _ => Value::Null,
    };
    let due_v = due.map_or(Value::Null, |d| Value::String(d.to_string()));
    let Ok((mut iso, _info)) = resolve_field(&due_v, &raw_v, meta, text, &quote, qd, &anchor) else {
        return match due {
            Some(d) if !d.is_empty() => Some(d.to_string()),
            _ if raw.as_deref().is_some_and(|r| !r.is_empty()) => Some("?".to_string()),
            _ => None,
        };
    };
    if let Some(dr) = rec.get("due_resolve").filter(|v| !v.is_null()) {
        let cur = iso
            .as_deref()
            .map_or(Value::Null, |i| Value::String(i.to_string()));
        if let Some((got, _, _)) = info_from_resolve(dr, &cur) {
            iso = got;
        }
    }
    iso
}

/// The tense and deadline context of a found phrase (rule version 2, CF-4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhraseContext {
    pub past: bool,
    pub future: bool,
    pub deadline: bool,
}

/// `re.findall(r"[a-z']+", x.lower())`.
fn lower_words(t: &[char]) -> Vec<String> {
    let low: String = t.iter().collect::<String>().to_lowercase();
    let mut out = Vec::new();
    let mut cur = String::new();
    for c in low.chars() {
        if c.is_ascii_lowercase() || c == '\'' {
            cur.push(c);
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// `_sentence(text, start, end)`: (words before the phrase, words after it) inside its sentence, lower case.
fn sentence(t: &[char], start: usize, end: usize) -> (Vec<String>, Vec<String>) {
    let re = &rx().sent_end;
    let start = start.min(t.len());
    let end = end.min(t.len());
    let a = re
        .find_all(&t[..start])
        .last()
        .map_or(0, tks_dates::pyre::Caps::end);
    let b = re.search_from(t, end).map_or(t.len(), |m| m.start());
    (lower_words(&t[a..start]), lower_words(&t[end..b.max(end)]))
}

/// `phrase_context(f, quote)`: `past` a past cue in its sentence or a past auxiliary with no future cue; `deadline` a deadline cue right
/// before it. A phrase found in `due_raw` is looked up in the quote for its context.
#[must_use]
pub fn phrase_context(found: &Chosen, quote: Option<&str>) -> PhraseContext {
    let pats = rx();
    let probe: Vec<char> = if found.source == "due_raw" {
        found.text.chars().collect()
    } else {
        found.phrase.phrase.chars().collect()
    };
    let forward = pats.forward.search(&probe).is_some();
    let mut text: Vec<char> = found.text.chars().collect();
    let (mut start, mut end) = (found.phrase.start, found.phrase.end);
    if found.source == "due_raw"
        && let Some(q) = quote
    {
        let ql: Vec<char> = q.to_lowercase().chars().collect();
        let needle: Vec<char> = tks_chunker::norm_ws(&found.phrase.phrase)
            .to_lowercase()
            .chars()
            .collect();
        let Some(i) = find_chars(&ql, &needle) else {
            return PhraseContext {
                past: false,
                future: false,
                deadline: true,
            }; // the extractor wrote the phrase as a due
        };
        text = q.chars().collect();
        start = i;
        end = i + found.phrase.phrase.chars().count();
    }
    let (before, after) = sentence(&text, start, end);
    let lead: Vec<&String> = before
        .iter()
        .filter(|w| !matches!(w.as_str(), "the" | "a" | "an" | "this" | "that"))
        .collect();
    let near = lead[lead.len().saturating_sub(3)..]
        .iter()
        .map(|w| w.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let pc: Vec<char> = found.phrase.phrase.chars().collect();
    let deadline = data::DEADLINE_CUES.iter().any(|c| {
        near.ends_with(c)
            && (near.len() == c.len() || near[..near.len() - c.len()].ends_with(char::is_whitespace))
    }) || pats.deadline_head.match_start(&pc).is_some();
    let words: Vec<&String> = before.iter().chain(after.iter()).collect();
    let future = words.iter().any(|w| data::FUTURE_CUES.contains(&w.as_str()));
    let mut past = words.iter().any(|w| data::PAST_CUES.contains(&w.as_str()))
        || (words.iter().any(|w| data::PAST_AUX.contains(&w.as_str())) && !future);
    if forward
        || before[before.len().saturating_sub(2)..]
            .iter()
            .any(|w| matches!(w.as_str(), "next" | "coming" | "upcoming" | "following"))
    {
        past = false; // `next Friday` is never a past day
    }
    PhraseContext {
        past: past && !deadline,
        future,
        deadline,
    }
}

fn find_chars(hay: &[char], needle: &[char]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    if needle.len() > hay.len() {
        return None;
    }
    (0..=hay.len() - needle.len()).find(|&i| hay[i..i + needle.len()] == *needle)
}

/// `_end_of_period`: `end of (this / next) year` -> Dec 31; `end of the quarter`, `EOQ` -> the quarter's last day. `None` otherwise.
pub fn end_of_period(phrase: &str, anchor: &str) -> Result<Option<String>, Fault> {
    use chrono::Datelike;
    let pats = rx();
    let pc: Vec<char> = tks_chunker::norm_ws(phrase).chars().collect();
    let Some(caps) = pats.end_of_period.match_start(&pc) else {
        return Ok(None);
    };
    let Some(day) = parse_date_value(&Value::String(anchor.to_string())) else {
        return Ok(None);
    };
    let w = pats
        .end_of_period
        .named(&pc, &caps, "w")
        .unwrap_or_default()
        .to_lowercase();
    let nxt = i64::from(matches!(w.as_str(), "next" | "coming" | "the coming"));
    let abbr = pats
        .end_of_period
        .named(&pc, &caps, "abbr")
        .unwrap_or_default()
        .to_lowercase();
    let unit = pats
        .end_of_period
        .named(&pc, &caps, "u")
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| {
            if abbr == "eoq" {
                "quarter".into()
            } else {
                "year".into()
            }
        })
        .to_lowercase();
    let year = i64::from(day.year());
    if unit == "year" {
        return Ok(Some(format!("{}-12-31", year + nxt)));
    }
    let q = (i64::from(day.month()) - 1) / 3 + nxt;
    let (y, q) = (year + q.div_euclid(4), q.rem_euclid(4));
    Ok(Some(tks_dates::month_end(y, 3 * q + 3)?.to_string()))
}

/// `_past_weekday`: the latest such weekday BEFORE the anchor (`On Friday, the build broke` written on a Monday: the Friday before).
#[must_use]
pub fn past_weekday(phrase: &str, anchor: &str) -> Option<String> {
    use chrono::Datelike;
    let pc: Vec<char> = phrase.chars().collect();
    let m = rx().wd.search(&pc)?;
    let a = parse_date_value(&Value::String(anchor.to_string()))?;
    let name: String = pc[m.start()..m.end()].iter().collect::<String>().to_lowercase();
    let wd = [
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
        "sunday",
    ]
    .iter()
    .position(|d| *d == name)?;
    let wd = i64::try_from(wd).ok()?;
    let back = (i64::from(a.weekday().num_days_from_monday()) - wd - 1).rem_euclid(7) + 1;
    Some((a - chrono::Duration::days(back)).to_string())
}

fn base_map(f: &Chosen, an: &Anchor) -> Map<String, Value> {
    let mut base = Map::new();
    base.insert("phrase".into(), json!(collapse_ws(&f.phrase.phrase)));
    base.insert("source".into(), json!(f.source));
    base.insert("basis".into(), json!(an.basis));
    base.insert("anchor".into(), json!(an.date));
    if let Some(h) = an.header.as_ref().filter(|h| !h.is_empty()) {
        base.insert("header".into(), json!(h));
    }
    if let Some(s) = an.style.as_ref().filter(|s| !s.is_empty()) {
        base.insert("style".into(), json!(s));
    }
    base
}

fn verdict(resolve: bool, reason: &str, extra: Map<String, Value>) -> Value {
    let mut m = extra;
    m.insert("resolve".into(), json!(resolve));
    m.insert("reason".into(), json!(reason));
    Value::Object(m)
}

/// The decision for ONE record -> `{"resolve": bool, "reason": str, ...}`. reason: `resolved`, `period`, or the first rule that said
/// no: `due_present`, `no_phrase`, `due_from_raw`, `no_anchor`, `unresolved`. On `resolved`: `iso`, `rule`, `confidence`, `phrase`,
/// `source`, `basis`, `anchor` (+ `header`, `style`, and `direction` for an `absolute` date); on `period`: `phrase`, `source`, `basis`, `anchor`, `label`,
/// `relative_rule`.
pub fn decide(
    rec: &Value,
    span: Option<(usize, usize)>,
    blocks: &[Block],
    is_meeting: bool,
    meta: &Value,
    text: &str,
) -> Result<Value, Fault> {
    if rec_str(rec, "due").is_some_and(|d| !strip(d).is_empty()) {
        return Ok(verdict(false, "due_present", Map::new()));
    }
    let Some(f) = choose(rec)? else {
        return Ok(verdict(false, "no_phrase", Map::new()));
    };
    if effective_due(rec, meta, text).is_some() {
        return Ok(verdict(false, "due_from_raw", Map::new())); // the validator derives a due from `due_raw`: it exists, whatever the stored field says
    }
    let Some(an) = anchor_for_text(span, blocks, is_meeting, meta, text)? else {
        return Ok(verdict(false, "no_anchor", Map::new()));
    };
    let mut base = base_map(&f, &an);
    let anchor_v = Value::String(an.date.clone());
    if f.phrase.kind == Kind::Period {
        let mut out = base.clone();
        out.insert("label".into(), json!(period_label(&f.phrase.phrase)));
        out.insert("relative_rule".into(), json!(f.phrase.shape));
        let span_r = resolve_relative(&Value::String(f.phrase.phrase.clone()), &anchor_v)?;
        if let Some(sr) = span_r.filter(|x| x.end.is_some()) {
            // `next week`, `this month`: the span itself (first .. last day), period precision
            out.insert("iso".into(), json!(sr.iso));
            out.insert("end".into(), json!(sr.end));
            out.insert("confidence".into(), json!("medium"));
        } else if let Some(got) = end_of_period(&f.phrase.phrase, &an.date)? {
            // `end of year`: a deadline day, the period's last day
            base.insert("iso".into(), json!(got));
            base.insert("rule".into(), json!("end_of_period"));
            base.insert("confidence".into(), json!("medium"));
            return Ok(verdict(true, "resolved", base));
        }
        return Ok(verdict(false, "period", out));
    }
    let ctx = phrase_context(&f, rec_str(rec, "quote"));
    let shape = f.phrase.shape;
    if shape == tks_dates::anchored::SHAPE_DAY || shape == tks_dates::anchored::SHAPE_BOUND {
        return Ok(decide_anchored(&f, &an, base, ctx));
    }
    if matches!(shape, "weekday" | "today" | "in_n" | "end_of_week" | "tomorrow") && ctx.past {
        if shape != "weekday" {
            return Ok(verdict(false, "past_context", base));
        }
        let Some(back) = past_weekday(&f.phrase.phrase, &an.date) else {
            return Ok(verdict(false, "past_context", base));
        };
        base.insert("iso".into(), json!(back));
        base.insert("rule".into(), json!("past_weekday"));
        base.insert("confidence".into(), json!("medium"));
        base.insert("direction".into(), json!("past"));
        return Ok(verdict(true, "resolved", base));
    }
    let pc: Vec<char> = f.phrase.phrase.chars().collect();
    if matches!(shape, "today" | "in_n")
        && !ctx.deadline
        && !ctx.future
        && !matches!(rec_str(rec, "kind"), Some("action" | "milestone"))
        && rx().tonight.search(&pc).is_none()
    {
        return Ok(verdict(false, "not_a_deadline", base)); // `today` = currently, `in 28 days` = a duration
    }
    let Some(mut r) = resolve_phrase(&f.phrase, &an.date, Some(rec))? else {
        return Ok(verdict(false, "unresolved", base));
    };
    let tc: Vec<char> = f.text.chars().collect();
    let rest = &tc[f.phrase.end.min(tc.len())..];
    if let Some(alt) = rx().or_day.match_start(rest) {
        // `Friday or Monday`, `tonight or tomorrow`: the last day is the second one (`_OR_DAY.match(text, end)`)
        let d = rx().or_day.named(rest, &alt, "d").unwrap_or_default();
        if let Some(r2) = resolve_relative(&Value::String(d), &anchor_v)?
            && r2.end.is_none()
            && r2.iso > r.iso
        {
            r.end = Some(r2.iso);
        }
    }
    base.insert("iso".into(), json!(r.iso));
    base.insert("confidence".into(), json!(r.confidence));
    if r.rule == "absolute" || r.rule == SHAPE_TARGET {
        base.insert("direction".into(), json!(r.direction)); // only a year-less absolute date has a direction of its own
    }
    if let Some(e) = &r.end {
        base.insert("end".into(), json!(e));
    }
    base.insert("rule".into(), json!(r.rule));
    Ok(verdict(true, "resolved", base))
}

/// RX-1: install the workspace's `holidays.json` as the calendar of the anchored phrases (`Ok(false)`: no file, the default calendar
/// stays). D33: `<root>/config`, else `<corpus>/config`. D32: a present file that does not parse or holds a wrong type is an error.
///
/// # Errors
/// A present file that does not parse or holds a wrong type.
pub fn install_calendar(
    workspace_root: Option<&std::path::Path>,
    corpus: Option<&std::path::Path>,
) -> Result<bool, String> {
    tks_dates::anchored::install_for(workspace_root, corpus)
}

/// RX-1: an anchored phrase (`the Monday after the holiday week`, `the week after next`) through the holiday calendar. A day is
/// `resolved` with the calendar's confidence (a generic holiday reference far from any holiday is `low`); a week is a `period` with its
/// span; a phrase in a past context, or one whose day falls before the anchor, is not resolved. The phrase as written is kept.
fn decide_anchored(f: &Chosen, an: &Anchor, mut base: Map<String, Value>, ctx: PhraseContext) -> Value {
    if ctx.past {
        return verdict(false, "past_context", base);
    }
    let Some(a) = parse_date_value(&Value::String(an.date.clone())) else {
        return verdict(false, "unresolved", base);
    };
    let Some(r) = tks_dates::anchored::calendar().resolve(&f.phrase.phrase, a) else {
        return verdict(false, "unresolved", base);
    };
    let rule = format!("anchored:{}", r.rule);
    if let Some(end) = r.end {
        base.insert("label".into(), json!(period_label(&f.phrase.phrase)));
        base.insert("relative_rule".into(), json!(rule));
        base.insert("iso".into(), json!(r.iso));
        base.insert("end".into(), json!(end));
        base.insert(
            "confidence".into(),
            json!(if r.confidence == "high" {
                "medium"
            } else {
                r.confidence
            }),
        );
        return verdict(false, "period", base);
    }
    base.insert("iso".into(), json!(r.iso));
    base.insert("confidence".into(), json!(r.confidence));
    base.insert("rule".into(), json!(rule));
    verdict(true, "resolved", base)
}

// ---------------------------------------------------------------------------------------------
// application of a sidecar
// ---------------------------------------------------------------------------------------------

/// What [`apply_fixes`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ApplyCounts {
    pub resolved: usize,
    pub period: usize,
    pub due_present: usize,
    pub unmatched: usize,
}

impl ApplyCounts {
    #[must_use]
    pub fn to_value(self) -> Value {
        json!({"resolved": self.resolved, "period": self.period, "due_present": self.due_present, "unmatched": self.unmatched})
    }
}

fn has_raw_due(r: &Value, meta: Option<&Value>, text: &str) -> Result<bool, Fault> {
    let Some(raw) = rec_str(r, "due_raw").filter(|s| !strip(s).is_empty()) else {
        return Ok(false);
    };
    match meta {
        None => Ok(parse_partial(raw, None)?.is_some()), // no document context: any date-like `due_raw` is a due
        Some(m) => Ok(effective_due(r, m, text).is_some()),
    }
}

fn is_text(v: Option<&Value>) -> Option<&str> {
    v.and_then(Value::as_str).filter(|s| !strip(s).is_empty())
}

fn fix_usable(f: &Value) -> bool {
    let Some(m) = f.as_object() else { return false };
    m.get("kind").and_then(Value::as_str) == Some("due_resolve")
        && m.get("key").is_some_and(Value::is_string)
        && m.get("basis")
            .and_then(Value::as_str)
            .is_some_and(|b| data::BASES.contains(&b))
        && m.get("anchor")
            .and_then(Value::as_str)
            .is_some_and(is_iso_date_str)
        && is_text(m.get("phrase")).is_some()
        && is_text(m.get("rule")).is_some()
        && (m.get("period") == Some(&Value::Bool(true))
            || m.get("iso").and_then(Value::as_str).is_some_and(is_iso_date_str))
}

fn dir_of(v: Option<&Value>) -> Option<&str> {
    v.and_then(Value::as_str)
        .filter(|d| matches!(*d, "past" | "future"))
}

/// Apply `fixes` to `records` in place. A record that has a `due` now, or one the validator derives from its `due_raw`
/// ([`effective_due`]; without `meta` any `due_raw` that reads as a date counts), is never changed (`due_present`); an unusable entry
/// or one without a record is `unmatched`. A `date_direction` the record has (past / future) is never overwritten. `protect = false`
/// (used only by [`guard_violations`]) applies the fixes without those two refusals.
pub fn apply_fixes(
    records: &mut [Value],
    fixes: &[Value],
    meta: Option<&Value>,
    text: &str,
    protect: bool,
) -> Result<ApplyCounts, Fault> {
    let mut counts = ApplyCounts::default();
    if fixes.is_empty() {
        return Ok(counts);
    }
    let mut by_key: HashMap<String, Vec<usize>> = HashMap::new();
    for (n, r) in records.iter().enumerate() {
        if !unreadable_record(r) {
            by_key.entry(fix_key(r)?).or_default().push(n);
        }
    }
    for f in fixes {
        let targets: Vec<usize> = if fix_usable(f) {
            f.get("key")
                .and_then(Value::as_str)
                .and_then(|k| by_key.get(k))
                .cloned()
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        if targets.is_empty() {
            counts.unmatched += 1;
            continue;
        }
        for n in targets {
            if protect && rec_str(&records[n], "due").is_some_and(|d| !strip(d).is_empty()) {
                counts.due_present += 1;
                continue;
            }
            if protect && has_raw_due(&records[n], meta, text)? {
                counts.due_present += 1;
                continue;
            }
            apply_one(&mut records[n], f, &mut counts)?;
        }
    }
    Ok(counts)
}

fn apply_one(rec: &mut Value, f: &Value, counts: &mut ApplyCounts) -> Result<(), Fault> {
    let Some(r) = rec.as_object_mut() else {
        return Ok(());
    };
    let phrase = f.get("phrase").and_then(Value::as_str).unwrap_or("");
    let phrase = clip_chars(strip(phrase), 120);
    let mut dr = Map::new();
    dr.insert("basis".into(), f.get("basis").cloned().unwrap_or(Value::Null));
    dr.insert("rule".into(), f.get("rule").cloned().unwrap_or(Value::Null));
    dr.insert("anchor".into(), f.get("anchor").cloned().unwrap_or(Value::Null));
    dr.insert("phrase".into(), json!(phrase));
    let conf = f
        .get("confidence")
        .and_then(Value::as_str)
        .filter(|c| matches!(*c, "high" | "medium" | "low"))
        .unwrap_or("medium");
    dr.insert("confidence".into(), json!(conf));
    if f.get("period") == Some(&Value::Bool(true)) {
        dr.insert("period".into(), json!(true));
        let label = match f.get("label") {
            Some(v) if truthy(v) => py_str(v),
            _ => period_label(f.get("phrase").and_then(Value::as_str).unwrap_or("")),
        };
        dr.insert("period_label".into(), json!(clip_chars(&label, 40)));
        let iso_ok = |k: &str| {
            f.get(k)
                .and_then(Value::as_str)
                .filter(|i| is_iso_date_str(i))
                .map(str::to_string)
        };
        if let (Some(iso), Some(end)) = (iso_ok("iso"), iso_ok("end")) {
            // a relative period with its span (rule version 2): first day .. last day
            dr.insert("iso".into(), json!(iso));
            dr.insert("end".into(), json!(end));
            r.insert("due".into(), json!(iso));
        }
        r.insert("due_resolve".into(), Value::Object(dr));
        r.insert(PERIOD_FLAG.into(), json!(true));
        counts.period += 1;
    } else {
        let iso = f.get("iso").cloned().unwrap_or(Value::Null);
        dr.insert("iso".into(), iso.clone());
        if let Some(end) = f
            .get("end")
            .and_then(Value::as_str)
            .filter(|e| is_iso_date_str(e))
        {
            dr.insert("end".into(), json!(end));
        }
        r.insert("due".into(), iso);
        if dir_of(r.get("date_direction")).is_none() {
            let d = dir_of(f.get("direction")).unwrap_or("future");
            r.insert("date_direction".into(), json!(d));
        }
        if let Some(d) = dir_of(f.get("direction")) {
            dr.insert("direction".into(), json!(d));
        }
        let raw_ok = r
            .get("due_raw")
            .and_then(Value::as_str)
            .is_some_and(|s| !strip(s).is_empty());
        if !raw_ok {
            r.insert("due_raw".into(), json!(phrase));
        }
        r.insert("due_resolve".into(), Value::Object(dr));
        r.insert(RESOLVE_FLAG.into(), json!(true));
        counts.resolved += 1;
    }
    let mut prov: Map<String, Value> = match r.get("provenance") {
        Some(Value::Object(o)) => o.clone(),
        Some(v) if truthy(v) => {
            return Err(Fault::invalid_type("provenance is not an object"));
        }
        _ => Map::new(),
    };
    prov.insert("due_resolve_rule".into(), json!(RULE));
    prov.insert("due_resolve_version".into(), json!(RULE_VERSION));
    prov.insert(
        "due_resolve_source".into(),
        f.get("source").cloned().unwrap_or(Value::Null),
    );
    if let Some(h) = f.get("header").filter(|h| truthy(h)) {
        prov.insert("due_resolve_header".into(), h.clone());
    }
    r.insert("provenance".into(), Value::Object(prov));
    Ok(())
}

/// One record whose existing due a sidecar would change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    pub key: String,
    pub before: String,
    pub after: Option<String>,
}

/// Apply `fixes` to COPIES of the records they target and list every record whose effective due was not null before and is a
/// different value after. Empty is the only acceptable answer. Nothing is changed.
pub fn guard_violations(
    records: &[Value],
    fixes: &[Value],
    meta: &Value,
    text: &str,
) -> Result<Vec<Violation>, Fault> {
    let keys: std::collections::HashSet<&str> = fixes
        .iter()
        .filter_map(|f| f.get("key").and_then(Value::as_str))
        .collect();
    let mut touched: Vec<&Value> = Vec::new();
    for r in records {
        if !unreadable_record(r) && keys.contains(fix_key(r)?.as_str()) {
            touched.push(r);
        }
    }
    if touched.is_empty() {
        return Ok(Vec::new());
    }
    let before: Vec<Option<String>> = touched.iter().map(|r| effective_due(r, meta, text)).collect();
    let mut copies: Vec<Value> = touched.iter().map(|r| (*r).clone()).collect();
    apply_fixes(&mut copies, fixes, Some(meta), text, false)?;
    let mut out = Vec::new();
    for ((r, c), b) in touched.iter().zip(&copies).zip(before) {
        let a = effective_due(c, meta, text);
        let field_changed = c.get("due") != r.get("due");
        if let Some(b) = b
            && (a.as_deref() != Some(b.as_str()) || field_changed)
        {
            out.push(Violation {
                key: fix_key(r)?,
                after: if field_changed {
                    c.get("due").and_then(Value::as_str).map(str::to_string)
                } else {
                    a
                },
                before: b,
            });
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// a document
// ---------------------------------------------------------------------------------------------

/// The facts of one document that [`analyse_doc`] needs (what the reference reads from the session).
#[derive(Clone, Copy)]
pub struct DocContext<'a> {
    pub text: &'a str,
    pub meta: &'a Value,
    /// a meeting summary (pass-1 category in `INFER_SKIP_CATEGORIES`)
    pub is_meeting: bool,
    /// the span of a record's quote in `text` (`owner_infer._span_of`: the chunks named in `sources` first, then the whole text)
    pub span_of: &'a dyn Fn(&Value) -> Option<(usize, usize)>,
}

impl std::fmt::Debug for DocContext<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DocContext")
            .field("text_chars", &self.text.chars().count())
            .field("is_meeting", &self.is_meeting)
            .finish_non_exhaustive()
    }
}

/// What [`analyse_doc`] says about a document (nothing is written).
#[derive(Debug, Clone, PartialEq)]
pub struct Analysis {
    pub records: usize,
    pub null_due: usize,
    pub resolved: usize,
    pub period: usize,
    pub skipped: BTreeMap<String, usize>,
    pub by_basis: BTreeMap<String, usize>,
    pub fixes: Vec<Value>,
    pub samples: Vec<String>,
    pub guard: Vec<Violation>,
}

/// What the rules would do to the reconciled `records` of one document.
pub fn analyse_doc(ctx: &DocContext<'_>, records: &[Value]) -> Result<Analysis, Fault> {
    let mut res = Analysis {
        records: records.len(),
        null_due: 0,
        resolved: 0,
        period: 0,
        skipped: BTreeMap::new(),
        by_basis: BTreeMap::new(),
        fixes: Vec::new(),
        samples: Vec::new(),
        guard: Vec::new(),
    };
    let blocks = if ctx.is_meeting {
        Vec::new()
    } else {
        correspondence_blocks(ctx.text, ctx.meta)
    };
    for rec in records {
        if unreadable_record(rec) {
            continue;
        }
        if rec_str(rec, "due").is_some_and(|d| !strip(d).is_empty()) {
            continue;
        }
        res.null_due += 1;
        let span = if blocks.is_empty() {
            None
        } else {
            (ctx.span_of)(rec)
        };
        let d = decide(rec, span, &blocks, ctx.is_meeting, ctx.meta, ctx.text)?;
        let reason = d.get("reason").and_then(Value::as_str).unwrap_or("");
        if reason != "resolved" && reason != "period" {
            *res.skipped.entry(reason.to_string()).or_default() += 1;
            continue;
        }
        let g = |k: &str| d.get(k).cloned().unwrap_or(Value::Null);
        let period = reason == "period";
        let mut fix = Map::new();
        fix.insert("key".into(), json!(fix_key(rec)?));
        fix.insert("kind".into(), json!("due_resolve"));
        fix.insert("period".into(), json!(period));
        fix.insert("iso".into(), g("iso"));
        fix.insert("end".into(), g("end"));
        fix.insert(
            "rule".into(),
            if g("rule").is_null() {
                g("relative_rule")
            } else {
                g("rule")
            },
        );
        fix.insert("phrase".into(), g("phrase"));
        fix.insert("source".into(), g("source"));
        fix.insert("basis".into(), g("basis"));
        fix.insert("anchor".into(), g("anchor"));
        fix.insert("confidence".into(), g("confidence"));
        fix.insert("label".into(), g("label"));
        let quote = rec_str(rec, "quote").map(collapse_ws).unwrap_or_default();
        fix.insert("item".into(), json!(clip_chars(&quote, 100)));
        for k in ["header", "style", "direction"] {
            if g(k).as_str().is_some_and(|s| !s.is_empty()) {
                fix.insert(k.into(), g(k));
            }
        }
        res.fixes.push(Value::Object(fix));
        if period {
            res.period += 1;
        } else {
            res.resolved += 1;
        }
        let basis = g("basis").as_str().unwrap_or("").to_string();
        *res.by_basis.entry(basis).or_default() += 1;
        if res.samples.len() < 3 {
            let shown = g("iso").as_str().map_or("(period)".to_string(), str::to_string);
            res.samples.push(format!(
                "{} @ {} -> {}",
                g("phrase").as_str().unwrap_or(""),
                g("anchor").as_str().unwrap_or(""),
                shown
            ));
        }
    }
    res.guard = guard_violations(records, &res.fixes, ctx.meta, ctx.text)?;
    Ok(res)
}
