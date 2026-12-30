//! Class test of dup-precision DP-1 in `my_asks` (rederive-drift D2: 2dab97c6 / 715e3a39 are live, DEV): two asks of the reader
//! in two documents that read alike but name different objects (an offboarding of one person and of another) are two asks, not one
//! ask and its copy; an ask told again without its object, or the same message quoted in another thread, is still one ask.
//! Synthetic worlds read through `commitments.asks` as the product does: chat, mail and ticket documents; logins written `name@`
//! and bare; near-misses; corpus growth 0 / 5 / 30 unrelated documents. Invented people, years 2029-2031.

#![allow(clippy::too_many_lines)] // tables of synthetic variants

use super::xd_cases::{YS, chat, mail, ticket, with_growth};
use super::{D, all_asks, r};

const QUOTE: &str = "Please run the leaver checklist for this teammate in the roster tool.";

fn doc_of(form: usize, key: &'static str, date: &'static str, n: usize) -> D {
    let ts = format!("{date}T09:0{n}:00Z");
    match form {
        0 => chat(
            key,
            date,
            "#orrin-people",
            &format!("c{n}"),
            &[(YS, "09:00", QUOTE)],
        ),
        1 => mail(
            key,
            date,
            &format!("Leaver notice {n}"),
            &[(YS, ts.as_str(), QUOTE)],
        ),
        _ => ticket(key, date, &format!("Leaver {n}"), QUOTE, &[]),
    }
}

#[test]
pub(super) fn class_dp_my_asks_different_objects_are_two_asks() {
    let text =
        |who: &str| format!("Run the leaver checklist in the roster tool for {who} before the team move.");
    for form in 0..3 {
        for (a, b) in [("crook@", "ovance@"), ("crook", "efyfe"), ("tgale@", "ymarr")] {
            for grow in [0, 5, 30] {
                let docs = [
                    doc_of(form, "dp-0", "2030-03-02", 0),
                    doc_of(form, "dp-1", "2030-03-05", 1),
                ];
                // two people: two asks
                let recs = [r("p0", "dp-0", &text(a), QUOTE), r("p1", "dp-1", &text(b), QUOTE)];
                let w = with_growth(&docs, &recs, grow);
                let asks = all_asks(&w, "2030-03-20");
                assert!(
                    asks.contains_key("p0") && asks.contains_key("p1"),
                    "form {form} {a}/{b} +{grow}: {:?}",
                    asks.keys().collect::<Vec<_>>()
                );
                // near-miss: the later ask names no one (the same ask told with less detail): one ask with its copy
                let recs = [
                    r("q0", "dp-0", &text(a), QUOTE),
                    r(
                        "q1",
                        "dp-1",
                        "Run the leaver checklist in the roster tool before the team move.",
                        QUOTE,
                    ),
                ];
                let w = with_growth(&docs, &recs, grow);
                let asks = all_asks(&w, "2030-03-20");
                assert_eq!(
                    usize::from(asks.contains_key("q0")) + usize::from(asks.contains_key("q1")),
                    1,
                    "form {form} {a} +{grow}: {:?}",
                    asks.keys().collect::<Vec<_>>()
                );
                // near-miss: the same message, the same person, quoted in another thread: one ask
                let recs = [r("s0", "dp-0", &text(a), QUOTE), r("s1", "dp-1", &text(a), QUOTE)];
                let w = with_growth(&docs, &recs, grow);
                let asks = all_asks(&w, "2030-03-20");
                assert_eq!(
                    usize::from(asks.contains_key("s0")) + usize::from(asks.contains_key("s1")),
                    1,
                    "form {form} {a} +{grow}"
                );
            }
        }
    }
}
