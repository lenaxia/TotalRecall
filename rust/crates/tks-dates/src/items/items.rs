//! `tks/items.py`: which item a slot statement is about (docs/HISTORY.md section 2b; decisions SJ-1..SJ-3).
//!
//! Rules: Q (the stored `milestone` qualifier of a target date), S1 (the subject named as the modifier of another noun), S2 (a start
//! cue before the subject), S3 (a phase label the subject's own name does not carry), S4 (an owner statement "the owner for <NP>"),
//! L (`section_label`: the label of the section a quote sits in). `item_of` returns the item or `None` for the subject itself.

use crate::items::cues::{
    HISTORY_CHANGE_CUES, ITEM_COMMON_VERBS, ITEM_FUNCTION_WORDS, ITEM_OWN_WORDS, ITEM_OWNER_FOR_CUES,
    ITEM_PHASE_WORDS, ITEM_START_CUES,
};
use crate::items::py::{chars, constant, join_ws, re_escape, rstrip, rx, slice, split_ws, strip};
use crate::pyre::{Regex, is_word};
use std::collections::BTreeSet;
use std::sync::LazyLock;
use tks_core::SortDyn;
use tks_textnorm::{casefold, is_alnum, is_py_space};

/// `MAX_ITEM_WORDS`: an S1 item is at most this many words.
pub const MAX_ITEM_WORDS: usize = 3;
/// `ITEM_SAME_MIN`: two item names with this share of their words in common (Jaccard) name one item.
pub const ITEM_SAME_MIN: f64 = 0.5;

/// An item: its key (what joins statements), the label shown and the rule that found it (`Q`, `S1`..`S4`, `L`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub key: String,
    pub label: String,
    pub rule: &'static str,
}

fn folded(words: &[&str]) -> BTreeSet<String> {
    words.iter().map(|w| casefold(w)).collect()
}

static OWN: LazyLock<BTreeSet<String>> = LazyLock::new(|| folded(ITEM_OWN_WORDS));
static FUNC: LazyLock<BTreeSet<String>> = LazyLock::new(|| folded(ITEM_FUNCTION_WORDS));
static VERBS: LazyLock<BTreeSet<String>> = LazyLock::new(|| folded(ITEM_COMMON_VERBS));
static CHANGE_FULL: LazyLock<Regex> =
    LazyLock::new(|| constant(&format!("(?:{})", HISTORY_CHANGE_CUES.join("|")), true));
static START_RX: LazyLock<Regex> = LazyLock::new(|| {
    constant(
        &format!(r"(?<![\w])(?:{})(?![\w])", ITEM_START_CUES.join("|")),
        true,
    )
});
static PHASE_RX: LazyLock<Regex> = LazyLock::new(|| {
    constant(
        &format!(
            r"(?<![\w])((?:{})\s+(?:\d+(?:\.\d+)?|[A-Z](?![\w])|[ivx]+(?![\w])|one|two|three|four))",
            ITEM_PHASE_WORDS.join("|")
        ),
        true,
    )
});
static OWNER_RX: LazyLock<Regex> = LazyLock::new(|| {
    constant(
        &format!(
            r"(?<![\w])(?:{})\s+(?:for|of|on)\s+(?P<np>[^.;:,()\n]{{3,80}})",
            ITEM_OWNER_FOR_CUES.join("|")
        ),
        true,
    )
});
static PAREN: LazyLock<Regex> = LazyLock::new(|| constant(r"\s*\([^()]{0,80}\)", false));

/// `_ACRONYM`: `^[A-Z][A-Z0-9]{1,7}$`.
fn is_acronym(w: &str) -> bool {
    let c: Vec<char> = w.chars().collect();
    (2..=8).contains(&c.len())
        && c[0].is_ascii_uppercase()
        && c[1..]
            .iter()
            .all(|x| x.is_ascii_uppercase() || x.is_ascii_digit())
}

/// `short_names`: the leading acronym of a registered entity's multi-word names ("HRB" of "HRB Dredging").
#[must_use]
pub fn short_names<S: AsRef<str>>(names: &[S]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for f in names {
        let w = split_ws(f.as_ref());
        if w.len() >= 2 && is_acronym(w[0]) && !out.iter().any(|o| o == w[0]) {
            out.push(w[0].to_string());
        }
    }
    out
}

/// `_forms`: the distinct stripped forms of two characters or more, longest first, then by text.
fn forms_of<S: AsRef<str>>(forms: &[S]) -> Vec<String> {
    let set: BTreeSet<String> = forms
        .iter()
        .map(|f| strip(f.as_ref()).to_string())
        .filter(|f| f.chars().count() >= 2)
        .collect();
    let mut v: Vec<String> = set.into_iter().collect();
    v.sort_by_dyn(|a, b| b.chars().count().cmp(&a.chars().count()).then_with(|| a.cmp(b)));
    v
}

/// `_form_rx`: a form on word boundaries (a hyphen before it also blocks), its spaces matching runs of spaces or hyphens.
fn form_pattern(form: &str) -> String {
    format!(r"(?<![\w-]){}(?![\w])", re_escape(form).replace("\\ ", r"[\s-]+"))
}

/// `_occurrences`: `[(start, end)]` of the forms in `t`, longest form first, non-overlapping, sorted.
fn occurrences(t: &[char], forms: &[String]) -> Vec<(usize, usize)> {
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for f in forms {
        for m in rx(&form_pattern(f), true).find_all(t) {
            let (s, e) = (m.start(), m.end());
            if !spans.iter().any(|&(a, b)| a < e && s < b) {
                spans.push((s, e));
            }
        }
    }
    spans.sort_unstable();
    spans
}

fn ends_with_chars(s: &str, n: usize, suffix: &str) -> bool {
    s.chars().count() > n && s.ends_with(suffix)
}

fn verb_like(w: &str) -> bool {
    let lw = casefold(w);
    FUNC.contains(&lw)
        || VERBS.contains(&lw)
        || (lw.chars().count() > 4 && (lw.ends_with("ing") || lw.ends_with("ed")))
        || CHANGE_FULL.fullmatch(&chars(&lw)).is_some()
        || START_RX.fullmatch(&chars(&lw)).is_some()
}

/// `_WORD` (`[A-Za-z][\w'/-]*`) matches of `t` from `from`: `[(start, end)]`.
fn word_spans(t: &[char]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < t.len() {
        if t[i].is_ascii_alphabetic() {
            let s = i;
            i += 1;
            while i < t.len() && (is_word(t[i]) || matches!(t[i], '\'' | '/' | '-')) {
                i += 1;
            }
            out.push((s, i));
        } else {
            i += 1;
        }
    }
    out
}

fn strip_sp_tab(t: &[char]) -> bool {
    t.iter().any(|c| *c != ' ' && *c != '\t')
}

/// `_modifier` (S1): the words right after a mention of the subject, when they are a noun phrase the subject modifies.
fn modifier(q: &[char], occ: &[(usize, usize)]) -> Option<(String, String)> {
    for &(a, b) in occ {
        let before = slice(q, 0, a);
        let before = rstrip(&before);
        match before.chars().last() {
            Some(c) if is_alnum(c) || c == '\'' => {}
            _ => continue,
        }
        let tail: Vec<char> = q[b..].to_vec();
        let tail_s: String = tail.iter().collect();
        let rest: Vec<char> = if tail_s.trim_start_matches(is_py_space).starts_with('(') {
            match PAREN.search(&tail) {
                Some(m) => {
                    let mut r = tail[..m.start()].to_vec();
                    r.extend_from_slice(&tail[m.end()..]);
                    r
                }
                None => tail,
            }
        } else {
            tail
        };
        if !matches!(rest.first(), Some(' ' | '\t')) || rest.starts_with(&[' ', '-']) {
            continue;
        }
        let mut words: Vec<(String, usize)> = Vec::new();
        for (ms, me) in word_spans(&rest) {
            if words.is_empty() && strip_sp_tab(&rest[..ms]) {
                break;
            }
            if let Some(last) = words.last()
                && strip_sp_tab(&rest[last.1..ms])
            {
                break;
            }
            let w: String = rest[ms..me].iter().collect();
            let mut lw = casefold(&w);
            if lw.ends_with("'s") {
                lw.truncate(lw.len() - 2);
            }
            let plural_own = ends_with_chars(&lw, 3, "s") && OWN.contains(&lw[..lw.len() - 1]);
            if OWN.contains(&lw) || plural_own || verb_like(&w) || ends_with_chars(&lw, 4, "ly") {
                break;
            }
            words.push((w, me));
            if words.len() >= MAX_ITEM_WORDS {
                break;
            }
        }
        if !words.is_empty() {
            let label = words
                .iter()
                .map(|(w, _)| w.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            return Some((casefold(&label), label));
        }
    }
    None
}

/// `[\w'/-]+` runs of `s`.
fn word_runs(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for c in s.chars() {
        if is_word(c) || matches!(c, '\'' | '/' | '-') {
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

/// `_norm`: the casefolded `[\w'/-]+` runs joined by one space.
fn norm(s: &str) -> String {
    word_runs(&casefold(s)).join(" ")
}

/// `item_of`: the item a statement is about, or `None` for the subject itself. `milestone` is the stored `milestone` qualifier.
#[must_use]
pub fn item_of<S: AsRef<str>>(
    quote: Option<&str>,
    forms: &[S],
    predicate: &str,
    milestone: Option<&str>,
) -> Option<Item> {
    if predicate == "target_date"
        && let Some(ms) = milestone
        && !strip(ms).is_empty()
    {
        let ms = strip(ms);
        let k = norm(ms);
        return Some(Item {
            key: if k.is_empty() { casefold(ms) } else { k },
            label: ms.to_string(),
            rule: "Q",
        });
    }
    let q = join_ws(quote.unwrap_or(""));
    if q.is_empty() {
        return None;
    }
    let qc = chars(&q);
    let fl = forms_of(forms);
    let occ = occurrences(&qc, &fl);
    if predicate == "owns" || predicate == "owner" {
        for m in OWNER_RX.find_all(&qc) {
            let np_raw = OWNER_RX.named(&qc, &m, "np").unwrap_or_default();
            let np = strip(&np_raw);
            if !np.is_empty() && occurrences(&chars(np), &fl).is_empty() {
                let np = split_ws(np).into_iter().take(6).collect::<Vec<_>>().join(" ");
                return Some(Item {
                    key: format!("for: {}", norm(&np)),
                    label: np,
                    rule: "S4",
                });
            }
        }
        if !occ.is_empty()
            && let Some((key, label)) = modifier(&qc, &occ)
        {
            return Some(Item {
                key,
                label,
                rule: "S1",
            });
        }
        return None;
    }
    if !occ.is_empty() {
        let head: Vec<char> = qc[..occ[0].0].to_vec();
        if START_RX.search(&head).is_some() {
            return Some(Item {
                key: "start".into(),
                label: "start".into(),
                rule: "S2",
            });
        }
        if let Some((key, label)) = modifier(&qc, &occ) {
            return Some(Item {
                key,
                label,
                rule: "S1",
            });
        }
    }
    let subj_phase = fl.iter().any(|f| PHASE_RX.search(&chars(f)).is_some());
    if !subj_phase {
        let hits: Vec<_> = PHASE_RX
            .find_all(&qc)
            .into_iter()
            .filter(|m| !occ.iter().any(|&(a, b)| a <= m.start() && m.start() < b))
            .collect();
        if hits.len() == 1 {
            let lab = hits[0].text(&qc, 1).unwrap_or_default();
            return Some(Item {
                key: norm(&lab),
                label: lab,
                rule: "S3",
            });
        }
    }
    None
}

// ---------------------------------------------------------------------------------------------------------------------------
// section labels (rule L)
// ---------------------------------------------------------------------------------------------------------------------------

static HEADING: LazyLock<Regex> = LazyLock::new(|| constant(r"^\s{0,3}#{1,6}\s+(?P<t>.+?)\s*#*\s*$", false));
static BOLD: LazyLock<Regex> = LazyLock::new(|| constant(r"^\s*\*\*(?P<t>[^*]{2,80})\*\*\s*:?\s*$", false));
static RULE_ROW: LazyLock<Regex> = LazyLock::new(|| constant(r"^\s*\|?\s*:?-{2,}", false));
static PLAIN_HEAD: LazyLock<Regex> =
    LazyLock::new(|| constant(r"^\s*[A-Z][^|#\n]{2,58}[A-Za-z0-9)]\s*$", false));
static LEADIN: LazyLock<Regex> = LazyLock::new(|| constant(r"^\s*(?P<t>[^|#\n]{3,80}?):\s*$", false));

fn invisible(c: char) -> bool {
    matches!(
        c,
        '\u{200b}' | '\u{200c}' | '\u{200d}' | '\u{2060}' | '\u{feff}' | '\u{a0}'
    )
}

/// `_cells`: the cells of a table line `| a | b |` (invisible characters removed, stripped), else `None`.
fn cells(line: &[char]) -> Option<Vec<String>> {
    let mut i = 0;
    while i < line.len() && is_py_space(line[i]) {
        i += 1;
    }
    if line.get(i) != Some(&'|') {
        return None;
    }
    let body = &line[i + 1..];
    let mut end = body.len();
    while end > 0 && is_py_space(body[end - 1]) {
        end -= 1;
    }
    // `(.*)\|\s*$`: `.` stops at a newline (a line has none); the group ends at the last `|` with only whitespace after it
    if end == 0 || body[end - 1] != '|' || body[..end - 1].contains(&'\n') {
        return None;
    }
    let inner: String = body[..end - 1].iter().collect();
    Some(
        inner
            .split('|')
            .map(|c| strip(&c.chars().filter(|x| !invisible(*x)).collect::<String>()).to_string())
            .collect(),
    )
}

fn find_from(t: &[char], pat: &[char], from: usize) -> Option<usize> {
    if pat.is_empty() {
        return Some(from.min(t.len()));
    }
    if pat.len() > t.len() {
        return None;
    }
    (from..=t.len() - pat.len()).find(|&i| t[i..i + pat.len()] == *pat)
}

/// `_locate`: the position of a quote in the text (its first 60 characters, else its first eight words with any non-word run between).
fn locate(t: &[char], quote: &str) -> Option<usize> {
    let q = join_ws(quote);
    let qc = chars(&q);
    if qc.len() < 4 {
        return None;
    }
    let first: Vec<char> = qc.iter().take_while(|c| **c != '\n').take(60).copied().collect();
    if let Some(i) = find_from(t, &first, 0) {
        return Some(i);
    }
    let words: Vec<String> = split_ws(&q).into_iter().take(8).map(re_escape).collect();
    if words.is_empty() {
        return None;
    }
    rx(&words.join(r"\W+"), false).search(t).map(|m| m.start())
}

fn has_py_digit(s: &str) -> bool {
    s.chars().any(|c| {
        unicode_general_category::get_general_category(c)
            == unicode_general_category::GeneralCategory::DecimalNumber
    })
}

fn last_word_folded(s: &str) -> String {
    casefold(split_ws(s).last().copied().unwrap_or(""))
}

fn strip_star_space(s: &str) -> String {
    s.trim_matches(|c| c == '*' || c == ' ').to_string()
}

/// `section_label`: the label of the section the quote sits in (the nearest table group row above it in the same table, a lead-in or a
/// plain-text heading of its paragraph, else the nearest heading or bold line); `None` when the quote is not found.
#[must_use]
pub fn section_label(text: Option<&str>, quote: Option<&str>) -> Option<String> {
    let (text, quote) = (text?, quote?);
    if text.is_empty() || quote.is_empty() {
        return None;
    }
    let t = chars(text);
    let pos = locate(&t, quote)?;
    let start = t[..pos].iter().rposition(|c| *c == '\n').map_or(0, |i| i + 1);
    let end = t[pos..]
        .iter()
        .position(|c| *c == '\n')
        .map_or(t.len(), |i| pos + i);
    let own_line = &t[start..end];
    let mut in_table = cells(own_line).is_some();
    let lines: Vec<Vec<char>> = if start > 0 {
        t[..start.saturating_sub(1)]
            .split(|c| *c == '\n')
            .map(<[char]>::to_vec)
            .collect()
    } else {
        Vec::new()
    };
    let own = cells(own_line).unwrap_or_else(|| vec![String::new()]);
    let own_head = last_word_folded(&own[0]);
    let mut para = true;
    for ln in lines.iter().rev() {
        let ln_s: String = ln.iter().collect();
        if let Some(c) = cells(ln) {
            if !in_table || RULE_ROW.match_start(ln).is_some() {
                continue;
            }
            let filled = c.iter().filter(|x| !x.is_empty()).count();
            if c.len() >= 2
                && filled == 1
                && !c[0].is_empty()
                && !has_py_digit(&c[0])
                && last_word_folded(&c[0]) != own_head
            {
                return Some(strip_star_space(&c[0]));
            }
            continue;
        }
        if strip(&ln_s).is_empty() {
            in_table = false;
            para = false;
        } else if !in_table && para && LEADIN.match_start(ln).is_some() {
            let m = LEADIN.match_start(ln)?;
            return Some(strip_star_space(&LEADIN.named(ln, &m, "t").unwrap_or_default()));
        } else if !in_table && para && PLAIN_HEAD.match_start(ln).is_some() {
            return Some(strip(&ln_s).to_string());
        }
        if let Some(m) = HEADING.match_start(ln) {
            return Some(strip_star_space(&HEADING.named(ln, &m, "t").unwrap_or_default()));
        }
        if let Some(m) = BOLD.match_start(ln) {
            return Some(strip_star_space(&BOLD.named(ln, &m, "t").unwrap_or_default()));
        }
    }
    None
}

/// `_words`: the content words of an item key (after its `rule: ` prefix), function words and single letters left out.
fn key_words(key: &str) -> BTreeSet<String> {
    let tail = key.split_once(": ").map_or(key, |(_, r)| r);
    word_runs(&casefold(tail))
        .into_iter()
        .filter(|w| !FUNC.contains(w) && w.chars().count() > 1)
        .collect()
}

/// `same_item`: two item keys name the same item (equal, one's words inside the other's, or Jaccard >= `ITEM_SAME_MIN`); section
/// labels only join section labels.
#[must_use]
pub fn same_item(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    if a.starts_with("section: ") != b.starts_with("section: ") {
        return false;
    }
    let (wa, wb) = (key_words(a), key_words(b));
    if wa.is_empty() || wb.is_empty() {
        return false;
    }
    if wa.is_subset(&wb) || wb.is_subset(&wa) {
        return true;
    }
    #[allow(clippy::cast_precision_loss)]
    let j = wa.intersection(&wb).count() as f64 / wa.union(&wb).count() as f64;
    j >= ITEM_SAME_MIN
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules() {
        let f = ["Sync Engine"];
        assert_eq!(
            item_of(
                Some("Migrate the Sync Engine endpoints to TLS by 12/04"),
                &f,
                "target_date",
                None
            )
            .map(|i| i.label),
            Some("endpoints".into())
        );
        assert_eq!(
            item_of(Some("Sync Engine launch is 12/04"), &f, "target_date", None),
            None
        );
        assert_eq!(
            item_of(
                Some("Begin scoping Sync Engine before 12/18"),
                &f,
                "target_date",
                None
            )
            .map(|i| i.rule),
            Some("S2")
        );
        assert_eq!(
            item_of(Some("Wave 2 of the rollout lands 12/18"), &f, "target_date", None).map(|i| i.key),
            Some("wave 2".into())
        );
        assert_eq!(
            item_of(Some("x"), &f, "target_date", Some(" Beta ")).map(|i| (i.key, i.rule)),
            Some(("beta".into(), "Q"))
        );
        assert!(same_item("wave 2 rollout", "wave 2"));
        assert!(!same_item("section: a", "a"));
        assert_eq!(short_names(&["HRB Dredging", "HRB"]), vec!["HRB".to_string()]);
    }

    #[test]
    fn sections() {
        let text = "# Plan\n\n## Pilot readiness\n\nSync Engine ready by 12/04.\n";
        assert_eq!(
            section_label(Some(text), Some("Sync Engine ready by 12/04.")),
            Some("Pilot readiness".into())
        );
        let tbl = "| Item | Date |\n|---|---|\n| Pilot | |\n| Sync | 12/04 |\n";
        assert_eq!(
            section_label(Some(tbl), Some("| Sync | 12/04 |")),
            Some("Pilot".into())
        );
    }
}
