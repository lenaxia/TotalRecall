//! `tks/date_clause.py`: is the date of a `target_date` fact the deadline of the fact's subject, or of another clause of the same
//! sentence (decision EV-7)? Rules R1 (scoped head), R2 (deadline of another noun phrase), R3 (a leading frame); see the reference.

use crate::items::py::{chars, constant, join_ws, re_escape, rx, slice, strip};
use crate::pyre::Regex;
use std::sync::LazyLock;

/// `MONTH_RX` of `tks/dates.py`.
const MONTH_RX: &str = "(?:january|february|march|april|may|june|july|august|september|october|november|december|jan|feb|mar|apr|jun|jul|aug|sept|sep|oct|nov|dec)";

fn date_pat() -> String {
    let months = format!(r"{MONTH_RX}\.?");
    format!(
        r"(?:{months}(?:\s+\d{{1,2}}(?:st|nd|rd|th)?)?(?:,?\s+\d{{4}})?|\d{{1,2}}/\d{{1,2}}(?:/\d{{2,4}})?|\d{{4}}-\d{{2}}-\d{{2}}|q[1-4](?:\s*'?\d{{2,4}})?|h[12](?:\s*'?\d{{2,4}})?|eo[yqm](?:\s*'?\d{{2,4}})?|end\s+of\s+(?:the\s+)?(?:year|quarter|month|week|day|sprint)|(?:next\s+|this\s+)?(?:mon|tues|wednes|thurs|fri|satur|sun)day|(?:next|this)\s+(?:week|month|quarter|year|sprint)|\d{{1,2}}(?:st|nd|rd|th))"
    )
}

const LEAD: &str = r"(?:before|until|till|prior\s+to|ahead\s+of)";
const PREP: &str = r"(?:before|until|till|through|by|after|prior\s+to|ahead\s+of)";
const COPULA: &str =
    r"(?:was|is|were|are|has\s+been|have\s+been|will\s+be|would\s+be|remains?|became|becomes)";
const DET: &str = r"(?:the|a|an|our|my|their|his|her|its|this|that)";
const DEADLINE: &str = r"(?:deadline|due\s+date|target\s+date|ecd|eta|cut-?off|freeze|code\s+freeze)";

static R1: LazyLock<Regex> = LazyLock::new(|| {
    constant(
        &format!(
            r"^\W*(?:{DET}\s+)?(?P<head>(?:[\w'-]+\s+){{0,3}}?[\w'-]+)\s+{PREP}\s+(?:the\s+)?{}\s+{COPULA}\b(?P<rest>.*)$",
            date_pat()
        ),
        true,
    )
});
static R2: LazyLock<Regex> = LazyLock::new(|| {
    constant(
        &format!(
            r"\b{DEADLINE}\s+(?:for|of)\s+(?P<np>[^.;:]{{1,80}}?)\s*(?:{COPULA}|:)\s*(?:on\s+)?{}",
            date_pat()
        ),
        true,
    )
});
static R3: LazyLock<Regex> = LazyLock::new(|| {
    constant(
        &format!(
            r"^\W*(?:{LEAD})\s+(?:the\s+)?(?:{}\s+)?(?P<np>[^,;]{{1,60}}?)\s*,",
            date_pat()
        ),
        true,
    )
});
static DATE_OR_DIGIT: LazyLock<Regex> = LazyLock::new(|| constant(&format!(r"\b{}|\d", date_pat()), true));

/// `_names`: one of the forms (two characters or more, stripped) is in the text as a whole word, case-insensitive.
fn names<S: AsRef<str>>(text: &str, forms: &[S]) -> bool {
    let t = chars(text);
    forms.iter().any(|f| {
        let f = strip(f.as_ref());
        f.chars().count() >= 2
            && rx(&format!(r"(?<!\w){}(?!\w)", re_escape(f)), true)
                .search(&t)
                .is_some()
    })
}

/// Python's `repr` of a string (the reason text quotes the head with `!r`).
fn py_repr(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::new();
    out.push(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                use std::fmt::Write as _;
                let _ = write!(out, "\\x{:02x}", c as u32);
            }
            c if !is_printable(c) => {
                use std::fmt::Write as _;
                let n = c as u32;
                let _ = if n <= 0xff {
                    write!(out, "\\x{n:02x}")
                } else if n <= 0xffff {
                    write!(out, "\\u{n:04x}")
                } else {
                    write!(out, "\\U{n:08x}")
                };
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

/// `str.isprintable` for one code point: not in the categories Cc, Cf, Cs, Co, Cn, Zl, Zp, Zs (the ASCII space is printable).
fn is_printable(c: char) -> bool {
    use unicode_general_category::{GeneralCategory as G, get_general_category};
    if c == ' ' {
        return true;
    }
    !matches!(
        get_general_category(c),
        G::Control
            | G::Format
            | G::Surrogate
            | G::PrivateUse
            | G::Unassigned
            | G::LineSeparator
            | G::ParagraphSeparator
            | G::SpaceSeparator
    )
}

/// `other_clause`: a reason (`R1: the date modifies 'priority'; ...`) when the quote attaches its date to another clause than the
/// subject's, else `None`.
#[must_use]
pub fn other_clause<S: AsRef<str>>(quote: Option<&str>, subject_forms: &[S]) -> Option<String> {
    let quote = quote?;
    if strip(quote).is_empty() {
        return None;
    }
    let q = join_ws(quote);
    let qc = chars(&q);
    if let Some(m) = R1.match_start(&qc) {
        let head = R1.named(&qc, &m, "head").unwrap_or_default();
        if !names(&head, subject_forms) {
            let rest = R1.named(&qc, &m, "rest").unwrap_or_default();
            let tail = if names(&rest, subject_forms) {
                ", the subject is named only after the verb"
            } else {
                "; the subject is not named"
            };
            return Some(format!("R1: the date modifies {}{tail}", py_repr(strip(&head))));
        }
    }
    if !names(&q, subject_forms) {
        return None;
    }
    if let Some(m) = R2.search(&qc) {
        let np = R2.named(&qc, &m, "np").unwrap_or_default();
        if !names(&np, subject_forms) {
            return Some(format!("R2: the date is the deadline of {}", py_repr(strip(&np))));
        }
    }
    if let Some(m) = R3.match_start(&qc) {
        let np = R3.named(&qc, &m, "np").unwrap_or_default();
        if !strip(&np).is_empty()
            && DATE_OR_DIGIT.search(&chars(&np)).is_none()
            && !names(&np, subject_forms)
            && names(&slice(&qc, m.end(), qc.len()), subject_forms)
        {
            return Some(format!(
                "R3: the date frames {}, not the subject",
                py_repr(strip(&np))
            ));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules() {
        let f = ["QMS"];
        assert_eq!(
            other_clause(
                Some("The priority before March 9th was named as finishing QMS work."),
                &f
            )
            .as_deref(),
            Some("R1: the date modifies 'priority', the subject is named only after the verb")
        );
        assert!(other_clause(Some("QMS launches by 12/18."), &f).is_none());
        assert_eq!(
            other_clause(
                Some("Before the 12/18 freeze, the team wants the QMS read path done."),
                &f
            )
            .as_deref(),
            Some("R3: the date frames 'freeze', not the subject")
        );
    }
}
