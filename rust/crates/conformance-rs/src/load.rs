//! Case file loading. Case files are ASCII with `\uXXXX` escapes; one case (`ids.stable_id-7e20419b`) contains a lone
//! surrogate escape, which `serde_json` rejects (and a Rust `String` cannot hold). The loader rewrites a lone surrogate escape to
//! the plane-15 private use character `U+F0000 + (unit - 0xD800)` (`tks_textnorm::lone`); `adapters::units_of` maps it back where a
//! function can represent it (stable ids hash UTF-16 code units). Properly paired surrogates are left alone. Lines are read by
//! `tks_validate::jsonpy` (the reference's `json.loads`: `NaN`, `Infinity`, big integers).

use serde_json::Value;
use std::path::Path;

/// Parse one JSON line the way the reference's `json.loads` does: lone surrogate escapes, `NaN` / `Infinity`, integers beyond 64
/// bits (see `tks_validate::jsonpy` for how they are represented).
pub fn parse_line(line: &str) -> Result<Value, String> {
    match tks_validate::jsonpy::loads(line) {
        Ok(v) => Ok(v),
        Err(tks_validate::jsonpy::JsonError::Decode { text, .. }) => Err(text),
        Err(e) => Err(format!("{e:?}")),
    }
}

/// Value of a top-level-looking string field (`"function":"x"`) found by text search; used only for a line that does not parse
/// (round-2 files contain Python `NaN` tokens that JSON parsers reject), so the runner can still attribute it to a function.
fn peek_field(line: &str, key: &str) -> String {
    let needle = format!("\"{key}\":\"");
    line.find(&needle)
        .map(|i| &line[i + needle.len()..])
        .and_then(|rest| rest.find('"').map(|j| rest[..j].to_string()))
        .unwrap_or_default()
}

/// One line of a case file: a parsed case, or a stub for a line this loader cannot parse (`_unparsed` = the parser error).
/// The runner fails an implemented function on a stub and counts a stub of an unimplemented function as not implemented.
pub fn read_cases(path: &Path) -> Result<Vec<Value>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        out.push(parse_line(line).unwrap_or_else(|e| {
            serde_json::json!({
                "function": peek_field(line, "function"),
                "id": format!("{}:{}", path.file_name().and_then(|f| f.to_str()).unwrap_or("?"), n + 1),
                "_unparsed": e,
            })
        }));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lone_surrogates_are_rewritten_pairs_are_not() {
        let v = parse_line(r#"{"a":"bad\ud800","b":"\ud83d\ude00","c":"\\ud800","d":"\udc00x"}"#).unwrap();
        assert_eq!(v["a"], "bad\u{F0000}");
        assert_eq!(v["b"], "\u{1f600}");
        assert_eq!(v["c"], "\\ud800");
        assert_eq!(v["d"], "\u{F0400}x");
    }

    #[test]
    fn unparsable_lines_become_stubs() {
        let dir = std::env::temp_dir().join(format!("tks-load-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("x.jsonl");
        std::fs::write(
            &p,
            "{\"function\":\"a.b\",\"id\":\"a.b-1\",\"expected\":{\"result\":}}\n{\"function\":\"c.d\"}\n",
        )
        .unwrap();
        let cases = read_cases(&p).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(cases[0]["function"], "a.b");
        assert!(cases[0]["_unparsed"].is_string());
        assert_eq!(cases[1]["function"], "c.d");
    }

    #[test]
    fn plain_text_is_unchanged() {
        let v = parse_line(r#"{"s":"caf\u00e9 \"q\" \\ \n"}"#).unwrap();
        assert_eq!(v["s"], "caf\u{e9} \"q\" \\ \n");
    }
}
