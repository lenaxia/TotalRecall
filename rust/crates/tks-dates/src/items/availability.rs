//! rows-a4 item 5 (audit #4 H1-10, H1-12): whether a record's text says when its person is away or available: leave, out of office,
//! days off, travel, working from home, a day they cannot take on-call, being back. Word rules only (no data-set word list): each
//! cue word counts only next to the words that make it about a person's time (`on leave`, `is off 12/15`, `out till`, `not
//! available this week`), so `leave the flag on`, `turned off`, `rolled out from`, `available in qa-east-1` are not availability.
//! The callers (the entity page, recall) apply it to a person's own records only.

/// Words that make a following `leave` a person's leave.
const LEAVE_BEFORE: [&str; 17] = [
    "on",
    "paternity",
    "maternity",
    "parental",
    "medical",
    "sick",
    "family",
    "bereavement",
    "annual",
    "go",
    "going",
    "goes",
    "went",
    "take",
    "taking",
    "from",
    "personal",
];
/// Words after `leave` that make it a period.
const LEAVE_AFTER: [&str; 6] = ["from", "starting", "until", "till", "through", "next"];
/// A form of `be` (and the words that stand for one).
const BE: [&str; 13] = [
    "be", "is", "am", "are", "was", "were", "being", "been", "i'm", "he's", "she's", "they're", "will",
];
/// Words after `off` / `out` / `away` / `back` that make them a period.
const PERIOD_AFTER: [&str; 16] = [
    "from", "till", "until", "through", "on", "next", "this", "today", "tomorrow", "all", "most", "the",
    "between", "sick", "starting", "that",
];
/// Nouns before `off` (`days off`).
const OFF_NOUN: [&str; 9] = [
    "day",
    "days",
    "time",
    "week",
    "weeks",
    "afternoon",
    "morning",
    "half",
    "evening",
];
const NEG: [&str; 8] = ["can't", "cannot", "can", "not", "unable", "won't", "no", "isn't"];
const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];
const WEEKDAYS: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];

fn words(text: &str) -> Vec<String> {
    let t = text.replace(['\u{2019}', '\u{2018}'], "'");
    t.split(|c: char| !(c.is_alphanumeric() || c == '\'' || c == '-' || c == '/'))
        .map(|w| {
            w.trim_matches(|c| c == '\'' || c == '-' || c == '/')
                .to_lowercase()
        })
        .filter(|w| !w.is_empty())
        .collect()
}

/// A date-like word: digits (`11/25`, `28th`, `2031-02-03`), a month or a weekday (or their prefix of three letters).
fn dateish(w: &str) -> bool {
    w.starts_with(|c: char| c.is_ascii_digit())
        || (w.len() >= 3 && (MONTHS.iter().chain(WEEKDAYS.iter()).any(|m| w.starts_with(m))))
}

/// Words before `availability` that make it a person's.
const POSSESSIVE: [&str; 7] = ["his", "her", "their", "my", "your", "our", "team"];

/// Whether `text` says when its person is away or available (see the module documentation).
#[must_use]
pub fn is_availability(text: &str) -> bool {
    let w = words(text);
    let at = |i: usize| w.get(i).map(String::as_str);
    let prev = |i: usize, k: usize| i.checked_sub(k).and_then(|j| w.get(j)).map(String::as_str);
    let be = |p: Option<&str>| p.is_some_and(|p| BE.contains(&p));
    let period = |n: Option<&str>| n.is_some_and(|n| PERIOD_AFTER.contains(&n) || dateish(n));
    for (i, x) in w.iter().enumerate() {
        let hit = match x.as_str() {
            "ooo" | "pto" | "wfh" | "vacation" | "vacationing" | "flying" => true,
            a if tks_site::site().away_words.iter().any(|w| w == a) => true,
            "unavailable" => !matches!(at(i + 1), Some("in" | "at" | "via" | "through" | "to" | "for")),
            "availability" => {
                prev(i, 1).is_some_and(|p| {
                    POSSESSIVE.contains(&p) || p.ends_with("'s") || p == "on-call" || p == "oncall"
                }) || matches!(at(i + 1), Some("this" | "next" | "today" | "tomorrow"))
            }
            "holiday" | "holidays" => prev(i, 1) == Some("on"),
            "leave" => {
                prev(i, 1).is_some_and(|p| LEAVE_BEFORE.contains(&p))
                    || ((be(prev(i, 1)) || prev(i, 1) == Some("the"))
                        && at(i + 1).is_some_and(|n| LEAVE_AFTER.contains(&n)))
                    || prev(i, 2) == Some("on")
            }
            "off" => {
                prev(i, 1).is_some_and(|p| OFF_NOUN.contains(&p)) || (be(prev(i, 1)) && period(at(i + 1)))
            }
            "out" | "away" => {
                (x == "out" && at(i + 1) == Some("of") && at(i + 2) == Some("office"))
                    || (be(prev(i, 1)) && period(at(i + 1)))
            }
            "back" => {
                be(prev(i, 1))
                    && at(i + 1)
                        .is_some_and(|n| matches!(n, "on" | "from" | "next" | "tomorrow") || dateish(n))
            }
            "available" => {
                (be(prev(i, 1)) || prev(i, 1) == Some("not"))
                    && at(i + 1).is_some_and(|n| matches!(n, "any" | "all" | "every") || period(Some(n)))
            }
            "on-call" | "oncall" => (1..=3).any(|k| prev(i, k).is_some_and(|p| NEG.contains(&p))),
            "travel" | "travelling" | "traveling" => be(prev(i, 1)) || period(at(i + 1)),
            _ => false,
        };
        if hit {
            return true;
        }
    }
    let t = text.to_lowercase();
    [
        "out of the office",
        "out of office",
        "back in office",
        "back in the office",
        "work from home",
        "working from home",
        "half day",
    ]
    .iter()
    .any(|p| t.contains(p))
}

#[cfg(test)]
mod tests {
    use super::is_availability;

    /// `class_a_person_availability_record_is_recognised`: leave, out of office, days off, travel, home working, on-call they cannot
    /// take, being back, in several wordings and positions; near misses that use the same words about something else.
    #[test]
    fn class_a_person_availability_record_is_recognised() {
        let yes = [
            "Tarsin Vell will go on paternity leave starting Monday 2030-09-28.",
            "Odile is on parental leave until 2031-01-12, so Bruno covers the importer.",
            "Maren Lind is OOO from 11/25 until 11/30.",
            "Teju is out till 12/04 and back on 12/05.",
            "Ilse is off 2/10 - 2/21 and cannot cover the rota on 2/21.",
            "Ansa listed 3/02-3/03, 3/09-3/13 and 4/20-5/04 as days off.",
            "Bruno said he is not available this week and works from home on Tuesday.",
            "Varga is flying on 11/23 and 11/30.",
            "Holm will be out of office the week of 2029-03-12.",
            "Tejuo takes time off over the holidays, December 24 - Jan 1.",
            "Lind can't be on-call on 11/27 or 12/25.",
            "Okafor is WFH tomorrow and will be back Monday.",
            "Arce will be away from 2031-04-02 through 2031-04-09.",
            "Mlind is on vacation next week.",
            "I'm out sick today, so the review moves to Thursday.",
            "Ilse will be on medical leave from 2030-05-01.",
            "Varga asked Teju to clarify his availability this week.",
            "Holm will update the on-call availability list by Friday.",
            "Arce is on holiday until the 9th.",
            "Lind will be back in the office on 2029-06-02.",
        ];
        let no = [
            "Leave the flag on until the canary finishes.",
            "We turned off the larkspur alarm after the fix.",
            "The fix rolled out from qa-east-1 to every region.",
            "PrivateLink is available in pod-de-east-1 since GA.",
            "Add a CSV export button if it is not already there; the feature is available to admins.",
            "The importer is out of sync with the ledger.",
            "Holiday code freeze starts 12/18 for every pipeline.",
            "Bruno will take the on-call rotation next week.",
            "We should back up the cache before the cutover.",
            "Ansa will leave a comment on the review.",
            "Sign off the dive plan by Friday.",
            "The team rolled back the change and the alarm cleared.",
            "Send the notice announcing PrivateLink availability for the console.",
            "No dates are available yet and nothing is promised.",
            "The second rollout step is going out for the eastern region tonight.",
            "After the holidays the team should revisit the shard design.",
            "Gamma availability dips for about 3 minutes every day.",
            "The rollback is available and takes under 10 minutes.",
            "The old beta was switched off before the preview opened on May 3.",
            "The cache is back in sync after the rebuild.",
        ];
        for t in yes {
            assert!(is_availability(t), "missed: {t}");
        }
        for t in no {
            assert!(!is_availability(t), "false: {t}");
        }
    }
}
