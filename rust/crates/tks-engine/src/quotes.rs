//! `tks/quotes.py`: quotes in row views (retr3, D101). The JSON of a row always carries the full `quote`; `quote_truncated` says that the
//! text view cuts it; `compact_tree` is the compact view of a result that only lists or counts.

use serde_json::Value;
use tks_textnorm::{collapse_ws, is_py_space};

/// `QUOTE_VIEW_MAX`: the longest quote of a text view, in code points.
pub const QUOTE_VIEW_MAX: usize = 400;
/// `QUOTE_ELLIPSIS`.
pub const QUOTE_ELLIPSIS: &str = " [...]";

/// `view_quote`: `(text, truncated, total)`; `text` is `None` for no quote, `total` the code points after whitespace collapse.
#[must_use]
pub fn view_quote(quote: Option<&str>) -> (Option<String>, bool, usize) {
    view_quote_max(quote, QUOTE_VIEW_MAX)
}

/// [`view_quote`] with another cut length (`max_chars`).
#[must_use]
pub fn view_quote_max(quote: Option<&str>, max_chars: usize) -> (Option<String>, bool, usize) {
    let Some(q) = quote.filter(|q| !q.trim_matches(is_py_space).is_empty()) else {
        return (None, false, 0);
    };
    let c = collapse_ws(q);
    let total = c.chars().count();
    if total <= max_chars {
        return (Some(c), false, total);
    }
    let cut: String = c.chars().take(max_chars).collect();
    (
        Some(format!("{}{QUOTE_ELLIPSIS}", cut.trim_end_matches(' '))),
        true,
        total,
    )
}

/// `quote_truncated`: `len(collapse_ws(q)) > 400`.
#[must_use]
pub fn quote_truncated(quote: Option<&str>) -> bool {
    view_quote(quote).1
}

/// `quote_line`: one text line `<indent>quote: "<text>"` (+ the truncation note), or `None` without a quote.
#[must_use]
pub fn quote_line(quote: Option<&str>, indent: &str) -> Option<String> {
    quote_line_label(quote, indent, "quote")
}

/// [`quote_line`] with another `label`.
#[must_use]
pub fn quote_line_label(quote: Option<&str>, indent: &str, label: &str) -> Option<String> {
    let (text, truncated, total) = view_quote(quote);
    let text = text?;
    let tail = if truncated {
        format!("  [quote_truncated: {total} chars, the JSON has the full quote]")
    } else {
        String::new()
    };
    Some(format!("{indent}{label}: \"{text}\"{tail}"))
}

/// `compact_tree`: every dict loses `quote`, `quotes` and `quote_truncated`; a dict that has both `summary` and `text` gets `text` =
/// `summary` (a search row's `text` may be the quote). In place, key order kept.
pub fn compact_tree(v: &mut Value) {
    match v {
        Value::Object(m) => {
            for k in ["quote", "quotes", "quote_truncated"] {
                m.shift_remove(k);
            }
            if let (Some(s), true) = (m.get("summary").cloned(), m.contains_key("text")) {
                m.insert("text".into(), s);
            }
            for x in m.values_mut() {
                compact_tree(x);
            }
        }
        Value::Array(a) => {
            for x in a {
                compact_tree(x);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn views_and_compacts() {
        assert_eq!(view_quote(None), (None, false, 0));
        assert_eq!(view_quote(Some("  \u{a0}\n")), (None, false, 0));
        assert_eq!(view_quote(Some("a \n b")), (Some("a b".into()), false, 3));
        let long = "x".repeat(401);
        let (t, tr, n) = view_quote(Some(&long));
        assert!(tr && n == 401 && t.is_some_and(|t| t.ends_with(" [...]") && t.chars().count() == 406));
        assert!(!quote_truncated(Some(&"y".repeat(400))));
        let mut v = json!({"quote": "q", "text": "t", "summary": "s", "rows": [{"quotes": [], "quote_truncated": false, "k": 1}]});
        compact_tree(&mut v);
        assert_eq!(v, json!({"text": "s", "summary": "s", "rows": [{"k": 1}]}));
    }
}
