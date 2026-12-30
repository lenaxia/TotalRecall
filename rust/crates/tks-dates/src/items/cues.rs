//! The word lists of `tks/passes_config.py` that the read-side rules use (copied verbatim: config, generic English wording) and the
//! cue patterns built from them.

use crate::items::py::constant;
use crate::pyre::Regex;
use std::sync::LazyLock;

/// `HISTORY_CHANGE_CUES`: a statement whose quote carries one of these changes the value even when it was held before.
pub const HISTORY_CHANGE_CUES: &[&str] = &[
    r"mov(?:e|es|ed|ing)",
    r"slip(?:s|ped|ping)?",
    r"push(?:ed|es)? (?:out|back|to)",
    r"pull(?:ed|s)? in",
    r"brought forward",
    r"rescheduled?",
    r"postpon(?:e|ed|es)",
    r"delay(?:ed|s)?",
    r"now",
    r"no longer",
    r"instead",
    r"chang(?:e|ed|es|ing)",
    r"revised",
    r"updated?",
    r"new (?:target|date|owner|plan)",
    r"take(?:s|n)? over",
    r"took over",
    r"hand(?:ed|s)? (?:over|off)",
    r"handover",
    r"reassign(?:ed|s)?",
    r"transferr?(?:ed|s)?",
    r"back to",
    r"revert(?:ed|s)?",
    r"from .{1,40} to",
];

/// `DECISION_REVERSAL_CUES`: a later decision record with one of these supersedes an earlier one of its topic.
pub const DECISION_REVERSAL_CUES: &[&str] = &[
    r"revers(?:e|ed|es|ing|al)",
    r"instead of",
    r"rather than",
    r"replac(?:e|es|ed|ing)",
    r"supersed(?:e|es|ed|ing)",
    r"go(?:ing)? back to",
    r"went back to",
    r"revert(?:ed|s|ing)?(?: to)?",
    r"switch(?:ed|es|ing)? (?:from|to|back)",
    r"no longer",
    r"overturn(?:ed|s)?",
    r"drop(?:ped|s)? the (?:earlier|previous|old)",
    r"we will now",
    r"will now (?:use|be|go)",
    r"changed? (?:from|to) ",
    r"moving (?:from|away from)",
    r"abandon(?:ed|s)?",
];

/// `ITEM_OWN_WORDS`: a noun after the subject's name that names the subject's own end point or kind.
pub const ITEM_OWN_WORDS: &[&str] = &[
    "date",
    "dates",
    "target",
    "targets",
    "deadline",
    "ecd",
    "eta",
    "etd",
    "timeline",
    "schedule",
    "plan",
    "milestone",
    "launch",
    "ga",
    "release",
    "go-live",
    "golive",
    "rollout",
    "ship",
    "delivery",
    "completion",
    "complete",
    "done",
    "deprecation",
    "decommission",
    "sunset",
    "shutdown",
    "retirement",
    "migration",
    "cutover",
    "cut-over",
    "deployment",
    "goal",
    "objective",
    "okr",
    "project",
    "program",
    "programme",
    "initiative",
    "effort",
    "workstream",
    "work",
    "task",
    "team",
    "group",
    "org",
    "service",
    "services",
    "system",
    "platform",
    "product",
    "feature",
    "region",
    "account",
    "status",
    "state",
    "health",
    "progress",
    "update",
    "owner",
    "ownership",
    "lead",
    "review",
    "readiness",
    "version",
    "due",
    "scheduled",
    "targeted",
    "planned",
    "slated",
    "development",
    "implementation",
    "ready",
    "deadline",
    "process",
];

/// `ITEM_FUNCTION_WORDS`: never the head of an item noun phrase.
pub const ITEM_FUNCTION_WORDS: &[&str] = &[
    "is",
    "was",
    "are",
    "were",
    "be",
    "been",
    "being",
    "will",
    "would",
    "shall",
    "should",
    "can",
    "could",
    "may",
    "might",
    "must",
    "has",
    "have",
    "had",
    "does",
    "do",
    "did",
    "to",
    "and",
    "or",
    "but",
    "nor",
    "by",
    "on",
    "in",
    "at",
    "for",
    "of",
    "with",
    "from",
    "as",
    "into",
    "onto",
    "over",
    "under",
    "after",
    "before",
    "until",
    "since",
    "via",
    "per",
    "that",
    "which",
    "who",
    "whom",
    "whose",
    "where",
    "when",
    "while",
    "if",
    "unless",
    "than",
    "then",
    "so",
    "its",
    "it",
    "the",
    "a",
    "an",
    "this",
    "these",
    "those",
    "their",
    "his",
    "her",
    "our",
    "my",
    "your",
    "not",
    "no",
    "also",
    "still",
    "now",
    "already",
    "only",
    "just",
    "too",
    "again",
    "here",
    "there",
    "is",
    "remains",
    "gets",
    "got",
    "goes",
    "went",
    "needs",
    "need",
    "wants",
    "targets",
    "targeting",
    "aims",
    "expects",
    "expected",
    "plans",
    "continues",
    "itself",
    "today",
    "tomorrow",
    "yesterday",
    "team's",
    "s",
    "out",
    "up",
    "off",
    "down",
    "back",
    "through",
    "around",
    "ahead",
    "away",
    "cannot",
    "can't",
    "won't",
    "isn't",
    "wasn't",
    "aren't",
    "doesn't",
    "didn't",
    "hasn't",
    "haven't",
    "shouldn't",
    "wouldn't",
    "couldn't",
    "being",
    "currently",
    "probably",
    "across",
    "along",
    "among",
    "against",
    "within",
    "without",
    "about",
    "above",
    "below",
    "beyond",
    "toward",
    "towards",
    "behind",
    "beside",
    "despite",
    "during",
    "except",
    "inside",
    "outside",
    "near",
    "past",
    "plus",
    "regarding",
    "upon",
    "versus",
    "till",
    "all",
    "any",
    "each",
    "every",
    "both",
    "either",
    "neither",
    "very",
];

/// `ITEM_COMMON_VERBS`: common verbs that follow a name.
pub const ITEM_COMMON_VERBS: &[&str] = &[
    "go",
    "goes",
    "come",
    "comes",
    "get",
    "make",
    "makes",
    "take",
    "takes",
    "give",
    "gives",
    "see",
    "sees",
    "say",
    "says",
    "ship",
    "ships",
    "land",
    "lands",
    "end",
    "ends",
    "run",
    "runs",
    "hit",
    "hits",
    "reach",
    "reaches",
    "become",
    "becomes",
    "own",
    "owns",
    "lead",
    "leads",
    "use",
    "uses",
    "depend",
    "depends",
    "require",
    "requires",
    "remain",
    "stay",
    "stays",
    "look",
    "looks",
    "seem",
    "seems",
    "work",
    "works",
    "need",
    "want",
    "plan",
    "aim",
    "expect",
    "target",
    "launches",
    "releases",
    "completes",
    "finishes",
    "close",
    "closes",
    "wait",
    "waits",
    "block",
    "blocks",
    "fail",
    "fails",
];

/// `ITEM_START_CUES`: words before the subject's name that make the date its start.
pub const ITEM_START_CUES: &[&str] = &[
    r"begin(?:s|ning)?",
    r"began",
    r"start(?:s|ed|ing)?",
    r"kick(?:s|ed|ing)?[ -]?off",
    r"kickoff",
    r"commenc(?:e|es|ed|ing)",
];

/// `ITEM_PHASE_WORDS`: a phase label is one of these followed by a number, a letter or a roman numeral.
pub const ITEM_PHASE_WORDS: &[&str] = &[
    r"phase",
    r"wave",
    r"stage",
    r"step",
    r"tranche",
    r"cohort",
    r"batch",
    r"part",
    r"sprint",
    r"increment",
    r"iteration",
];

/// `ITEM_OWNER_FOR_CUES`: owner statements "the <cue> for <NP>".
pub const ITEM_OWNER_FOR_CUES: &[&str] = &[
    r"owner",
    r"owners",
    r"ownership",
    r"owning",
    r"responsible",
    r"accountable",
    r"dri",
    r"point of contact",
    r"poc",
];

/// `(?<![\w])(?:cue|...)(?![\w])` with `re.I` (`tks.history._cue_rx`).
fn cue_rx(cues: &[&str]) -> Regex {
    constant(&format!(r"(?<![\w])(?:{})(?![\w])", cues.join("|")), true)
}

/// `tks.history.CHANGE_RX`: a change cue on word boundaries.
pub static CHANGE_RX: LazyLock<Regex> = LazyLock::new(|| cue_rx(HISTORY_CHANGE_CUES));
/// A literal of every alternative of [`HISTORY_CHANGE_CUES`]: a match holds one of them, case-insensitively.
const CHANGE_ANCHORS: [&str; 23] = [
    "mov",
    "slip",
    "push",
    "pull",
    "brought",
    "reschedule",
    "postpon",
    "delay",
    "now",
    "no longer",
    "instead",
    "chang",
    "revised",
    "update",
    "new",
    "take",
    "took",
    "hand",
    "reassign",
    "transfer",
    "back",
    "revert",
    "from",
];

/// `CHANGE_RX.search(text) is not None`. An ASCII text that holds no anchor of the cues (lowercased) cannot match, and the
/// regex is not run on it.
#[must_use]
pub fn has_change_cue(text: &str) -> bool {
    if text.is_ascii() {
        let low = text.to_ascii_lowercase();
        if !CHANGE_ANCHORS.iter().any(|a| low.contains(a)) {
            return false;
        }
    }
    CHANGE_RX.search(&crate::items::py::chars(text)).is_some()
}

/// A literal of every alternative of [`DECISION_REVERSAL_CUES`]: a match holds one of them, case-insensitively.
const REVERSAL_ANCHORS: [&str; 15] = [
    "revers",
    "instead of",
    "rather than",
    "replac",
    "supersed",
    "back to",
    "revert",
    "switch",
    "no longer",
    "overturn",
    "drop",
    "will now",
    "chang",
    "moving",
    "abandon",
];

/// `false` when `REVERSAL_RX` cannot match `text`: an ASCII text that holds none of the cues' literals (lowercased).
#[must_use]
pub fn may_reverse(text: &str) -> bool {
    !text.is_ascii() || {
        let low = text.to_ascii_lowercase();
        REVERSAL_ANCHORS.iter().any(|a| low.contains(a))
    }
}

/// `tks.history.REVERSAL_RX`: a reversal cue on word boundaries.
pub static REVERSAL_RX: LazyLock<Regex> = LazyLock::new(|| cue_rx(DECISION_REVERSAL_CUES));

#[cfg(test)]
mod tests {
    use super::*;
    use crate::items::py::chars;

    #[test]
    fn cues_compile_and_match() {
        assert!(CHANGE_RX.search(&chars("The date slipped to May")).is_some());
        assert!(CHANGE_RX.search(&chars("Nowhere")).is_none());
        for (t, want) in [
            ("The date slipped to May", true),
            ("Nowhere", false),
            ("it moved from March to June", true),
            ("Owner: Dana; due 2026-05-01", false),
            ("The NEW TARGET is set", true),
            ("ownership was handed off", true),
            ("Dana takes over the rollout", true),
        ] {
            assert_eq!(has_change_cue(t), want, "{t}");
            assert_eq!(CHANGE_RX.search(&chars(t)).is_some(), want, "{t}");
        }
        assert!(REVERSAL_RX.search(&chars("We will use X instead of Y")).is_some());
        for t in [
            "We will use X instead of Y",
            "The team went back to the old schema",
            "Switched to Postgres; the earlier plan is abandoned",
            "We will now use the queue",
            "Launch on Friday",
            "Owner: Dana",
        ] {
            let hit = REVERSAL_RX.search(&chars(t)).is_some();
            assert!(may_reverse(t) || !hit, "{t}");
        }
        assert!(!may_reverse("Launch on Friday"));
        assert!(
            crate::pyre::Regex::new_py(
                &format!(r"(?<![\w])(?:{})(?![\w])", HISTORY_CHANGE_CUES.join("|")),
                true
            )
            .is_ok()
        );
    }
}
