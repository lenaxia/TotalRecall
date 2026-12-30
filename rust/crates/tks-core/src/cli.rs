//! The one-line error a command-line main prints for a failure nothing else handled (DECISIONS QF-8, replaces RD-12).
//!
//! The reference died with a Python traceback; the port printed its last line (`Traceback (most recent call last): <Type>: <message>`).
//! The product prints `error: <message>`: a `TksError` keeps its code (`error: NOT_FOUND: no work item ...`), any other failure drops the
//! exception class and an `[Errno N]` prefix (`error: No such file or directory: '<path>'`). Exit status 1 stays.

/// `error: <message>` for the failure line `line` (`<Type>: <message>`, the shape the mains build).
#[must_use]
pub fn error_line(line: &str) -> String {
    let (class, rest) = match line.split_once(": ") {
        Some((c, r)) if is_class(c) => (c, r),
        _ => ("", line),
    };
    if class == "TksError" {
        return format!("error: {rest}");
    }
    let rest = rest
        .strip_prefix("[Errno ")
        .and_then(|r| r.split_once("] "))
        .map_or(rest, |(_, m)| m);
    format!("error: {rest}")
}

/// A Python exception class name as the mains write it (`OSError`, `json.decoder.JSONDecodeError`, `KeyError`).
fn is_class(c: &str) -> bool {
    let last = c.rsplit('.').next().unwrap_or(c);
    !c.is_empty()
        && c.chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '.' || ch == '_')
        && last.chars().next().is_some_and(|ch| ch.is_ascii_uppercase())
        && (last.ends_with("Error") || last.ends_with("Exception") || last == "StopIteration")
}

#[cfg(test)]
mod tests {
    use super::error_line;

    #[test]
    fn lines() {
        assert_eq!(
            error_line("TksError: NOT_FOUND: no backlog rerun event 'rev-unknown'"),
            "error: NOT_FOUND: no backlog rerun event 'rev-unknown'"
        );
        assert_eq!(
            error_line("FileNotFoundError: [Errno 2] No such file or directory: '/w/no-answer.json'"),
            "error: No such file or directory: '/w/no-answer.json'"
        );
        assert_eq!(error_line("json.decoder.JSONDecodeError: bad"), "error: bad");
        assert_eq!(error_line("KeyError: 'x'"), "error: 'x'");
        assert_eq!(
            error_line("plain text: with colon"),
            "error: plain text: with colon"
        );
    }
}
