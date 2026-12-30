//! The deterministic chunk diff (`revisions.chunk_keys`, `diff_chunks`, `map_offset`).

use super::SIMILAR;
use super::hash::h;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::LazyLock;
use tks_candidates::difflib;
use tks_chunker::Chunk;
use tks_textnorm::{CharIndex, quote_key};

/// The fields of a chunk the diff reads (a chunk of the chunker, or a chunk object of a saved `chunks.json`).
#[derive(Debug, Clone, Default)]
pub struct ChunkSpan {
    pub id: String,
    pub kind: Option<String>,
    pub start: usize,
    pub own_start: usize,
    pub end: usize,
    pub context_header: String,
    pub continued: bool,
    pub header_text: String,
    pub header_repeat: bool,
}

impl ChunkSpan {
    #[must_use]
    pub fn from_chunk(c: &Chunk) -> Self {
        Self {
            id: c.id.clone(),
            kind: Some(c.kind.clone()),
            start: c.start,
            own_start: c.own_start,
            end: c.end,
            context_header: c.context_header.clone(),
            continued: c.continued,
            header_text: c.header_text.clone(),
            header_repeat: c.header_repeat,
        }
    }

    /// A chunk object of `chunks.json` (missing keys read as the reference's `c.get(...)` defaults).
    #[must_use]
    pub fn from_value(v: &Value) -> Self {
        let us = |k: &str| {
            v.get(k)
                .and_then(Value::as_u64)
                .and_then(|n| usize::try_from(n).ok())
                .unwrap_or(0)
        };
        let st = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        let b = |k: &str| v.get(k).is_some_and(tks_core::pyval::truthy);
        Self {
            id: st("id"),
            kind: v.get("kind").and_then(Value::as_str).map(str::to_string),
            start: us("start"),
            own_start: us("own_start"),
            end: us("end"),
            context_header: st("context_header"),
            continued: b("continued"),
            header_text: st("header_text"),
            header_repeat: b("header_repeat"),
        }
    }
}

/// `{id, idx, own_sha256, context_sha256, own}` of one chunk.
#[derive(Debug, Clone)]
pub struct ChunkKey {
    pub id: String,
    pub idx: usize,
    pub own_sha256: String,
    pub context_sha256: String,
    pub own: String,
}

/// `\bmessages? \d+(?:\s*-\s*\d+)?:\s*`: the position of a message in its thread is not context.
static POSITION_PREFIX: LazyLock<regex::Regex> =
    LazyLock::new(|| tks_chunker::pyre::compile(r"\bmessages? \d+(?:\s*-\s*\d+)?:\s*", ""));

fn slice(ci: &CharIndex, text: &str, from: usize, to: usize) -> String {
    let n = ci.len();
    let (from, to) = (from.min(n), to.min(n));
    if from >= to {
        return String::new();
    }
    match (ci.byte_of(from), ci.byte_of(to)) {
        (Some(x), Some(y)) => text[x..y].to_string(),
        _ => String::new(),
    }
}

/// `chunk_keys(text, chunks)`: the own-text and the context hash of every chunk of `text`.
#[must_use]
pub fn chunk_keys(text: &str, chunks: &[ChunkSpan]) -> Vec<ChunkKey> {
    let ci = CharIndex::new(text);
    chunks
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let own = slice(&ci, text, c.own_start, c.end);
            let overlap = slice(&ci, text, c.start, c.own_start);
            let header = POSITION_PREFIX.replace_all(&c.context_header, "").into_owned();
            let ctx = json!([
                c.kind,
                if header.is_empty() {
                    Value::Null
                } else {
                    Value::String(header)
                },
                quote_key(&overlap),
                c.continued,
                quote_key(&c.header_text),
                c.header_repeat
            ]);
            ChunkKey {
                id: c.id.clone(),
                idx: i,
                own_sha256: h(&quote_key(&own)),
                context_sha256: h(&tks_core::ids::canonical_json(&ctx)),
                own,
            }
        })
        .collect()
}

/// What a new chunk maps to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapEntry {
    /// `unchanged` | `changed` | `new`
    pub change: &'static str,
    pub from_chunk: Option<String>,
}

/// The result of [`diff_chunks`].
#[derive(Debug, Clone)]
pub struct Diff {
    /// new chunk id -> what it maps to (sorted by id: every consumer of the reference sorts or looks up)
    pub map: BTreeMap<String, MapEntry>,
    pub removed: Vec<String>,
    pub new: usize,
    pub changed: usize,
    pub unchanged: usize,
    pub total: usize,
}

impl Diff {
    /// `{new, changed, unchanged, removed, total}` in the reference's key order.
    #[must_use]
    pub fn counts(&self) -> Value {
        json!({"new": self.new, "changed": self.changed, "unchanged": self.unchanged, "removed": self.removed.len(), "total": self.total})
    }
}

/// `difflib.SequenceMatcher(None, a, b, autojunk=False)` ratio gate and value (`a` = the new text, `b` = the old one, as in the reference).
fn own_ratio(a: &str, b: &str) -> f64 {
    let ca: Vec<char> = a.chars().collect();
    let cb: Vec<char> = b.chars().collect();
    if ca.len() > 20_000 || cb.len() > 20_000 {
        return if a == b { 1.0 } else { 0.0 };
    }
    if difflib::real_quick_ratio(&ca, &cb) >= SIMILAR && difflib::quick_ratio(&ca, &cb) >= SIMILAR {
        difflib::ratio(&ca, &cb)
    } else {
        0.0
    }
}

/// Map the chunks of a new revision onto those of the old one: `unchanged` = equal (own, context) keys, matched as a multiset in document
/// order (a chunk that only moved is unchanged); leftovers pair by own-text similarity >= 0.5 (`changed`); the rest is `new` / `removed`.
#[must_use]
pub fn diff_chunks(old: &[ChunkKey], new: &[ChunkKey]) -> Diff {
    let mut by_key: HashMap<(&str, &str), Vec<usize>> = HashMap::new();
    for o in old {
        by_key
            .entry((o.own_sha256.as_str(), o.context_sha256.as_str()))
            .or_default()
            .push(o.idx);
    }
    let mut used_old: BTreeSet<usize> = BTreeSet::new();
    let mut map: BTreeMap<String, MapEntry> = BTreeMap::new();
    let mut last: i64 = -1;
    for n in new {
        let empty = Vec::new();
        let cands: Vec<usize> = by_key
            .get(&(n.own_sha256.as_str(), n.context_sha256.as_str()))
            .unwrap_or(&empty)
            .iter()
            .copied()
            .filter(|i| !used_old.contains(i))
            .collect();
        if cands.is_empty() {
            continue;
        }
        let after = cands
            .iter()
            .copied()
            .find(|&i| i64::try_from(i).unwrap_or(i64::MAX) > last);
        let pick = after.unwrap_or(cands[0]);
        used_old.insert(pick);
        last = i64::try_from(pick).unwrap_or(i64::MAX);
        map.insert(
            n.id.clone(),
            MapEntry {
                change: "unchanged",
                from_chunk: Some(old[pick].id.clone()),
            },
        );
    }
    let left_new: Vec<&ChunkKey> = new.iter().filter(|n| !map.contains_key(&n.id)).collect();
    let left_old: Vec<&ChunkKey> = old.iter().filter(|o| !used_old.contains(&o.idx)).collect();
    for n in left_new {
        let mut best: Option<((f64, usize, usize), &ChunkKey)> = None;
        for o in &left_old {
            if used_old.contains(&o.idx) {
                continue;
            }
            let r = own_ratio(&n.own, &o.own);
            if r >= SIMILAR {
                let key = (-r, o.idx.abs_diff(n.idx), o.idx);
                let better = match &best {
                    None => true,
                    Some((bk, _)) => key
                        .0
                        .total_cmp(&bk.0)
                        .then((key.1, key.2).cmp(&(bk.1, bk.2)))
                        .is_lt(),
                };
                if better {
                    best = Some((key, o));
                }
            }
        }
        match best {
            Some((_, o)) => {
                used_old.insert(o.idx);
                map.insert(
                    n.id.clone(),
                    MapEntry {
                        change: "changed",
                        from_chunk: Some(o.id.clone()),
                    },
                );
            }
            None => {
                map.insert(
                    n.id.clone(),
                    MapEntry {
                        change: "new",
                        from_chunk: None,
                    },
                );
            }
        }
    }
    let removed: Vec<String> = old
        .iter()
        .filter(|o| !used_old.contains(&o.idx))
        .map(|o| o.id.clone())
        .collect();
    let count = |k: &str| map.values().filter(|v| v.change == k).count();
    Diff {
        new: count("new"),
        changed: count("changed"),
        unchanged: count("unchanged"),
        total: new.len(),
        map,
        removed,
    }
}

fn line_starts(lines: &[&str]) -> Vec<i64> {
    let mut out = Vec::with_capacity(lines.len());
    let mut pos: i64 = 0;
    for ln in lines {
        out.push(pos);
        pos += i64::try_from(ln.chars().count()).unwrap_or(i64::MAX) + 1;
    }
    out
}

/// `revisions._bisect`: the index of the last start `<= x` (-1 when none).
fn bisect(starts: &[i64], x: i64) -> i64 {
    let (mut lo, mut hi) = (0usize, starts.len());
    while lo < hi {
        let mid = usize::midpoint(lo, hi);
        if starts[mid] <= x {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    i64::try_from(lo).unwrap_or(i64::MAX) - 1
}

/// Offset in `new` of the character at `offset` in `old` when its line is unchanged (line diff), else `None`. Deterministic.
#[must_use]
pub fn map_offset(old: &str, new: &str, offset: i64) -> Option<i64> {
    let ol: Vec<&str> = old.split('\n').collect();
    let nl: Vec<&str> = new.split('\n').collect();
    let ostart = line_starts(&ol);
    let nstart = line_starts(&nl);
    let last = i64::try_from(ol.len()).unwrap_or(i64::MAX) - 1;
    let i = bisect(&ostart, offset).min(last).max(0);
    for (tag, i1, i2, j1, _j2) in difflib::opcodes(&ol, &nl) {
        let (i1, i2) = (i64::try_from(i1).unwrap_or(0), i64::try_from(i2).unwrap_or(0));
        if i1 <= i && i < i2 && tag == difflib::Tag::Equal {
            let j = usize::try_from(i64::try_from(j1).unwrap_or(0) + (i - i1)).ok()?;
            let iu = usize::try_from(i).ok()?;
            return Some(nstart[j] + (offset - ostart[iu]));
        }
    }
    None
}
