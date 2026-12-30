//! Tests of the short-horizon grammar (AC-6): each form with several surfaces, and the near-misses that must stay open-ended.

use super::{HorizonClass as C, short_horizon};

fn class(p: &str) -> Option<(C, i64)> {
    short_horizon(p).map(|h| (h.class, h.days))
}

#[test]
fn class_short_horizon_grammar_forms() {
    let yes: &[(&str, C, i64)] = &[
        ("in 5 minutes", C::Duration, 0),
        ("in a few min", C::Duration, 0),
        ("in like 10 min", C::Duration, 0),
        ("in about 30 minutes", C::Duration, 0),
        ("in ~15 mins", C::Duration, 0),
        ("in an hour", C::Duration, 0),
        ("in a couple of hours", C::Duration, 0),
        ("in half an hour", C::Duration, 0),
        ("within the hour", C::Immediate, 0),
        ("in 30", C::Duration, 0),
        ("in about 20", C::Duration, 0),
        ("In 2 hrs", C::Duration, 0),
        ("shortly", C::Immediate, 0),
        ("right now", C::Immediate, 0),
        ("Right away", C::Immediate, 0),
        ("in a bit", C::Immediate, 0),
        ("today", C::DayPart, 0),
        ("Today", C::DayPart, 0),
        ("later today", C::DayPart, 0),
        ("tonight", C::DayPart, 0),
        ("this afternoon", C::DayPart, 0),
        ("by EOD", C::DayPart, 0),
        ("tomorrow", C::DayPart, 1),
        ("tomorrow morning", C::DayPart, 1),
        ("EOD tomorrow", C::DayPart, 1),
        ("tmrw", C::DayPart, 1),
        ("first thing tomorrow", C::DayPart, 1),
        ("tomorrow during the EMEA morning", C::DayPart, 1),
        ("tomorrow at 9am", C::DayPart, 1),
        ("after standup", C::Event, 1),
        ("after today's ops meeting", C::Event, 1),
        ("before the call", C::Event, 1),
        ("right after this meeting", C::Event, 1),
        ("after lunch", C::Event, 1),
        ("after our 1:1", C::Event, 1),
        ("when I get home", C::Return, 1),
        ("once I'm back in the office tomorrow", C::Return, 1),
        ("when back in office", C::Return, 1),
        ("when I'm in the office tomorrow", C::Return, 1),
        ("as soon as I get back", C::Return, 1),
        ("when I get to my desk", C::Return, 1),
        ("today or tomorrow", C::DayPart, 1),
        ("later today, worst case tomorrow", C::DayPart, 1),
        ("Today (within ~2 hours)", C::DayPart, 0),
        ("Today, after stand-up", C::Event, 1),
        ("1pm today", C::DayPart, 0),
        ("by 9am tomorrow", C::DayPart, 1),
        ("before the meeting tomorrow", C::Event, 1),
        ("tomorrow's meeting", C::Event, 1),
        ("in next 2 hours", C::Duration, 0),
        ("latest tomorrow morning", C::DayPart, 1),
    ];
    for (p, c, d) in yes {
        assert_eq!(class(p), Some((*c, *d)), "{p}");
    }
}

#[test]
fn class_short_horizon_near_misses_stay_open() {
    for p in [
        "next week",
        "this week",
        "on Monday",
        "Friday",
        "by Friday",
        "Dec 8",
        "12/2",
        "2030-03-14",
        "end of week",
        "end of month",
        "Q3",
        "November",
        "soon",
        "later",
        "ASAP",
        "in 2 weeks",
        "in 3 days",
        "in 13 hours",
        "in 200",
        "after the release",
        "After next Tuesday's planning sync",
        "before the weekly review",
        "before the meeting next week",
        "tomorrow's release",
        "today or Monday",
        "Tomorrow (when the vendor returns)",
        "today until next week",
        "ASAP",
        "Friday or Monday",
        "when the build is green",
        "once the vendor replies",
        "after the launch on Friday",
        "",
        "this week & next",
    ] {
        assert_eq!(class(p), None, "{p}");
    }
}
