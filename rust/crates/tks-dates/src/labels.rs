//! Planned-date labels (`ECD 12/14`, `go-live date: Jan 5`), one list for every reader of them: the due post-pass's
//! `absolute_target` shape (DECISIONS SW-5) and the thread `target` rule (RX-12). Two lists had drifted (the post-pass lacked `ETC`,
//! `completion date`, `go-live date`, `launch date`, `expected ... date` and the `now` / `moved to` joiners: class test
//! `class_a_yearless_day_after_a_target_label_is_a_due`, DECISIONS CT-1). Regex fragments without groups; callers set case.

/// A label naming a planned or estimated date.
pub const TARGET_LABEL: &str = r"ECD|ETA|ETC|target(?:ed|ing)?(?:\s+date)?|expected\s+(?:completion|resolution|delivery|fix)\s+date|new\s+(?:due\s+|target\s+)?date|due\s+date|completion\s+date|go-live\s+date|launch\s+date";

/// Words between a label and its day that keep the day the label's value (`ETA is`, `ECD moved to`); each is followed by space.
pub const TARGET_JOINER: &str = r"is|was|of|for|to|now|moved\s+to|updated\s+to|set\s+to|changed\s+to|pushed\s+to|slipped\s+to|revised\s+to|by|on";
