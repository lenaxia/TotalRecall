//! Class test of stale-asks ORD-1 (C3-3 (b), critic3: the default `my_asks` page led with 16 overdue rows from 02-27 on): overdue
//! rows due in the last 30 days come first; older overdue rows follow the undated rows under an `older than 30 days` heading; the
//! header says how many are older; nothing is hidden and every count is unchanged. Synthetic worlds (invented people and products,
//! years 2029-2031), mail / ticket / meeting-summary / chat documents, several reading days, x 0 / 30 unrelated documents.
//! Near-misses: a row exactly 30 days late stays with the recent ones; a world with no older row prints neither the heading nor the
//! `(N older ...)` note.

use serde_json::{Value, json};

use super::{D, R, World, asks_at, doc, growth, r, world};

fn with_growth(docs: &[D], recs: &[R], n: usize) -> World {
    let (gd, gr) = growth(n);
    let mut d = docs.to_vec();
    d.extend(gd);
    let mut rs = recs.to_vec();
    rs.extend(gr);
    world(&d, &rs)
}

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

fn day(as_of: &str, back: i64) -> &'static str {
    let n = crate::my_asks::day_number(as_of).unwrap();
    leak(crate::chat::iso_of(n - back).unwrap())
}

const KINDS: [&str; 4] = ["email", "ticket", "meeting-summary", "slack"];
const THINGS: [&str; 8] = [
    "Larch capacity report",
    "Quarry runbook",
    "Saltash cost sheet",
    "Tidewell rollout plan",
    "Pellow alarm list",
    "Ivel migration notes",
    "Brisk access review",
    "Ossory test summary",
];

#[test]
pub(super) fn class_ord_older_overdue_after_undated() {
    // (as_of, days late of each dated row, undated rows); a row `days late` > 30 is older
    let worlds: [(&str, &[i64], usize); 6] = [
        ("2030-05-20", &[2, 12, 31, 45, 120], 2),
        ("2029-11-03", &[40, 5, 200, 29], 1),
        ("2031-02-14", &[30, 31], 3),
        ("2030-08-30", &[1, 3, 9], 2),
        ("2029-07-01", &[90, 60, 35], 1),
        ("2031-10-10", &[64, 8, 30, 33, 300], 0),
    ];
    let mut checked = 0;
    for (wi, (as_of, lates, undated)) in worlds.iter().enumerate() {
        let mut docs = Vec::new();
        let mut recs = Vec::new();
        let mut want_recent = Vec::new();
        let mut want_older = Vec::new();
        let mut want_undated = Vec::new();
        for (i, late) in lates
            .iter()
            .map(Some)
            .chain(std::iter::repeat_n(None, *undated))
            .enumerate()
        {
            let id = leak(format!("w{wi}r{i}"));
            let key = leak(format!("ord{wi}-{i}"));
            let kind = KINDS[(wi + i) % KINDS.len()];
            let thing = THINGS[(wi * 3 + i) % THINGS.len()];
            let said = day(as_of, late.map_or(10, |l| l + 3));
            let text = format!("Brannoc Tull will send the {thing} to Ysolde Marr.");
            let quote = format!("I will send you the {thing}");
            docs.push(doc(
                key,
                kind,
                said,
                &format!("{thing} {wi}-{i}"),
                &format!("--- Tull, Brannoc @ {said}T10:00:00Z\n{quote}\n"),
            ));
            recs.push(R {
                due: late.map(|l| day(as_of, *l)),
                ..r(id, key, &text, &quote)
            });
            match late {
                Some(l) if *l > 30 => want_older.push(id.to_string()),
                Some(_) => want_recent.push(id.to_string()),
                None => want_undated.push(id.to_string()),
            }
        }
        for grow in [0usize, 30] {
            let w = with_growth(&docs, &recs, grow);
            let v = asks_at(&w.root, as_of, &json!({"limit": 200, "max_bytes": 28000}));
            let rows = v["asks"].as_array().unwrap();
            let mine: Vec<&Value> = rows
                .iter()
                .filter(|x| x["rec_id"].as_str().unwrap().starts_with(&format!("w{wi}r")))
                .collect();
            let ids = |pred: &dyn Fn(&Value) -> bool| -> Vec<String> {
                mine.iter()
                    .filter(|x| pred(x))
                    .map(|x| x["rec_id"].as_str().unwrap().to_string())
                    .collect()
            };
            let mut got_recent = ids(&|x| x["band"] == "overdue" && x["days"].as_i64().unwrap() >= -30);
            let mut got_older = ids(&|x| x["band"] == "overdue" && x["days"].as_i64().unwrap() < -30);
            let mut got_undated = ids(&|x| x["band"] == "undated");
            for v in [&mut got_recent, &mut got_older, &mut got_undated] {
                v.sort();
            }
            let mut wr = want_recent.clone();
            let mut wo = want_older.clone();
            let mut wu = want_undated.clone();
            for v in [&mut wr, &mut wo, &mut wu] {
                v.sort();
            }
            assert_eq!(
                (&got_recent, &got_older, &got_undated),
                (&wr, &wo, &wu),
                "world {wi} (+{grow}): every row listed, none hidden"
            );
            // order: recent overdue, then undated, then older overdue (the whole page, growth rows included)
            let pos = |id: &str| rows.iter().position(|x| x["rec_id"] == id).unwrap();
            let first_undated = rows.iter().position(|x| x["band"] == "undated");
            for o in &wo {
                for rr in &wr {
                    assert!(pos(rr) < pos(o), "world {wi}: {rr} before {o}");
                }
                if let Some(u) = first_undated {
                    assert!(u < pos(o), "world {wi}: undated before {o}");
                }
            }
            // counts unchanged; the header says how many are older; one heading before the first older row
            let overdue = i64::try_from(wr.len() + wo.len()).unwrap();
            assert_eq!(v["counts"]["overdue"], json!(overdue), "world {wi}");
            let text = crate::my_asks::render(&v);
            let head = text.lines().next().unwrap();
            if wo.is_empty() {
                assert!(v.get("overdue_older").is_none(), "world {wi}: {v}");
                assert!(!text.contains("older than 30 days"), "world {wi}: {text}");
            } else {
                assert_eq!(v["overdue_older"], json!(wo.len()), "world {wi}");
                assert!(
                    head.contains(&format!("{overdue} overdue ({} older than 30 days)", wo.len())),
                    "world {wi}: {head}"
                );
                assert_eq!(
                    text.matches("older than 30 days (overdue):").count(),
                    1,
                    "world {wi}: {text}"
                );
                let lines: Vec<&str> = text.lines().collect();
                let h = lines
                    .iter()
                    .position(|l| *l == "older than 30 days (overdue):")
                    .unwrap();
                assert!(lines[h + 1].starts_with("- [overdue]"), "world {wi}: {text}");
                let late = |l: &str| -> i64 {
                    l.split(" (")
                        .nth(1)
                        .and_then(|p| p.split('d').next())
                        .and_then(|n| n.parse().ok())
                        .unwrap_or(0)
                };
                assert!(
                    lines[1..h]
                        .iter()
                        .filter(|l| l.starts_with("- [overdue]"))
                        .all(|l| late(l) <= 30),
                    "world {wi}: {text}"
                );
                assert!(
                    lines[h + 1..]
                        .iter()
                        .filter(|l| l.starts_with("- [overdue]"))
                        .all(|l| late(l) > 30),
                    "world {wi}: {text}"
                );
            }
            checked += 1;
        }
    }
    assert_eq!(checked, 12);
}
