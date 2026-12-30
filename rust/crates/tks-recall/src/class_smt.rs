//! Class-level regression test of SM-4 (debt10-fix SM-TRUNC, debt-pass10 row 2; rust-port-common "CLASS-LEVEL REGRESSION TESTS"):
//! the two newest `later` candidates of an open row were kept BEFORE SM-1 / SM-2 marked other items' rows, and a row whose kept rows
//! were all other items' still counted as having a later state for NS-1.
//! - `class_sm_prune_before_keeping_the_newest`: an open row with three later rows, the two newest a sibling ticket's (another
//!   account, region, region build, zone or id) and the oldest its own closer: the closer is its later state (`[closed by D]`), the
//!   newest sibling stays as an `other item:` row in the place left (two rows in all, as before).
//! - same test: an open blocked row whose only later rows are siblings' and whose newer state is in another document: NS-1's
//!   `newer state:` row and `[newer state in D]` mark, the siblings kept after it.
//! - near misses: the two newest name the SAME object (they are the row's later rows; the older closer is not shown); a blocked row
//!   with one later row of its own gets no NS-1 row; a blocked row with only siblings and no newer state gets no mark; four later
//!   rows (three siblings) show the closer and the newest sibling; an older done row of another document that names no object
//!   behind two siblings is not the row's own (no evidence it is; the siblings stay, no mark).
//!
//! A fake read side answers `facts.search` and `recall.newer` from tables. Invented names, years 2029-2031, ticket / mail / chat /
//! meeting / design documents, 0 / 5 / 30 more rows on the same service.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::many_single_char_names
)] // a test fails by panicking
use super::*;

#[derive(Default, Clone)]
struct Store {
    rows: Vec<Value>,
    /// (open row id, candidate rows `recall.newer` answers for it)
    newer: Vec<(String, Vec<Value>)>,
    subject: String,
}

impl Store {
    fn add(&mut self, doc: &str, date: &str, kind: &str, status: &str, text: &str) -> String {
        let id = format!("{doc}#0");
        self.rows.push(json!({"kind": "commitment", "id": id, "doc_id": doc, "doc_date": date,
                              "doc_title": format!("notes {doc}"), "text": text, "quote": "", "status": status,
                              "record_kind": kind, "flags": []}));
        id
    }
}

impl Api for Store {
    fn call(&self, op: &str, req: &Value) -> Result<Value, TksError> {
        #[allow(clippy::cast_possible_truncation)]
        let lim = req.get("limit").and_then(Value::as_u64).unwrap_or(10) as usize;
        Ok(match op {
            "facts.search" => {
                let words: Vec<String> = toks(s(req, "text"))
                    .iter()
                    .filter(|w| !cues().stop.contains(*w))
                    .map(|w| stem(w))
                    .collect();
                let all = s(req, "match") == "all";
                let doc = req
                    .get("doc")
                    .and_then(Value::as_array)
                    .and_then(|a| a.first())
                    .and_then(Value::as_str);
                let mut hits: Vec<(usize, &Value)> = self
                    .rows
                    .iter()
                    .map(|r| {
                        let rw = row_stems(r);
                        (words.iter().filter(|w| rw.contains(*w)).count(), r)
                    })
                    .filter(|(hit, r)| {
                        !words.is_empty()
                            && (if all { *hit == words.len() } else { *hit > 0 })
                            && doc.is_none_or(|d| d == s(r, "doc_id"))
                    })
                    .collect();
                hits.sort_by_key(|h| std::cmp::Reverse(h.0));
                let n = hits.len();
                json!({"total": n, "rows": hits.into_iter().take(lim).map(|(_, r)| r.clone()).collect::<Vec<_>>()})
            }
            newer::NEWER_OP => {
                let ids: Vec<&str> = req["ids"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(Value::as_str)
                    .collect();
                let out: Vec<Value> = self
                    .newer
                    .iter()
                    .filter(|(id, _)| ids.contains(&id.as_str()))
                    .map(|(id, c)| json!({"id": id, "subject": self.subject, "candidates": c}))
                    .collect();
                json!({"rows": out, "generic": [], "generic_codes": []})
            }
            _ => {
                json!({"rows": [], "values": [], "matches": [], "commitments": [], "asks": [], "items": [], "apart": []})
            }
        })
    }
}

/// One variant: the service, three objects of one shape (the row's own, two siblings'), the documents' kind, and the act.
struct Variant {
    service: &'static str,
    objects: [&'static str; 4],
    kind: &'static str,
    /// (act to do, act done, the thing acted on)
    act: (&'static str, &'static str, &'static str),
}

fn variants() -> Vec<Variant> {
    vec![
        Variant {
            service: "QuillmoorIngestService",
            objects: [
                "ACCT-30112233445",
                "ACCT-48887776665",
                "ACCT-51223344556",
                "ACCT-62334455667",
            ],
            kind: "ticket",
            act: ("rotate", "rotated", "reader key"),
        },
        Variant {
            service: "BrantleighRelay",
            objects: ["pod-north-1", "pod-south-2", "pod-west-1", "pod-central-1"],
            kind: "mail",
            act: ("renew", "renewed", "signing certificate"),
        },
        Variant {
            service: "OstravelQueueWorker",
            objects: ["SITE481", "SITE517", "SITE622", "SITE734"],
            kind: "chat",
            act: ("patch", "patched", "ingest agent"),
        },
        Variant {
            service: "TidewrenCache",
            objects: ["cell-a2-3", "cell-b1-7", "cell-c1-2", "cell-d1-4"],
            kind: "meeting",
            act: ("drain", "drained", "cache nodes"),
        },
        Variant {
            service: "MarrowfinPlanner",
            objects: ["HX-50101", "HX-50177", "HX-50230", "HX-50316"],
            kind: "design",
            act: ("approve", "approved", "rollout plan"),
        },
        Variant {
            service: "SaltreedArchive",
            objects: [
                "ACCT-73445566778",
                "ACCT-84556677889",
                "ACCT-95667788990",
                "ACCT-16778899001",
            ],
            kind: "ticket",
            act: ("restore", "restored", "snapshot policy"),
        },
    ]
}

/// The worlds of one variant.
#[derive(Clone, Copy, PartialEq, Debug)]
enum World {
    /// the oldest later row closes the open row, the two newest are siblings'
    Closer,
    /// a blocked row, only siblings' later rows, its newer state in another document
    Newer,
    /// near miss: the two newest later rows name the row's own object
    SameObject,
    /// near miss: a blocked row with a later row of its own and a newer state offered
    BlockedOwnLater,
    /// near miss: a blocked row, only siblings' later rows, no newer state
    BlockedNoNewer,
    /// three siblings and the closer
    ManySiblings,
    /// near miss: two siblings, and the oldest a done row of another document that names no object (a sibling no slot tells apart)
    OlderNoObject,
}

/// The page of a world: (page, open row id, the ids that must be its own later rows, the ids that must be other items' rows, the
/// mark the open row must carry or `None`).
fn world(
    v: &Variant,
    vi: usize,
    w: World,
    grow: usize,
) -> (Value, String, Vec<String>, Vec<String>, Option<String>) {
    let year = 2029 + (vi + grow) % 3;
    let day = |d: usize| format!("{year}-0{}-{:02}", 3 + vi % 6, 4 + d);
    let (todo, done, thing) = v.act;
    let svc = v.service;
    let [own, o2, o3, o4] = v.objects;
    let mut st = Store {
        subject: svc.to_string(),
        ..Store::default()
    };
    let k = &v.kind[..1];
    let blocked = matches!(w, World::Newer | World::BlockedOwnLater | World::BlockedNoNewer);
    let open = if blocked {
        st.add(
            &format!("{k}{vi}a"),
            &day(0),
            "blocker",
            "blocked",
            &format!("The {svc} {thing} work for {own} is blocked by the pending access group review."),
        )
    } else {
        st.add(
            &format!("{k}{vi}a"),
            &day(0),
            "action",
            "open",
            &format!("{svc} must {todo} the {thing} for {own} before the audit window closes."),
        )
    };
    let done_text = |o: &str| {
        if blocked {
            format!("The {svc} {thing} work for {o} is no longer blocked by the access group review.")
        } else {
            format!("{svc} {done} the {thing} for {o} before the audit window closed.")
        }
    };
    let (mut want_own, mut want_other) = (Vec::new(), Vec::new());
    let mut mark = None;
    match w {
        World::Closer | World::ManySiblings => {
            let c = st.add(&format!("{k}{vi}c"), &day(1), "event", "done", &done_text(own));
            st.add(&format!("{k}{vi}d"), &day(2), "event", "done", &done_text(o2));
            let e = st.add(&format!("{k}{vi}e"), &day(3), "event", "done", &done_text(o3));
            want_own.push(c.clone());
            mark = Some(format!("[closed by {k}{vi}c "));
            // the closer, then the newest sibling in the one place left
            if w == World::ManySiblings {
                let f = st.add(&format!("{k}{vi}f"), &day(4), "event", "done", &done_text(o4));
                want_other.push(f);
            } else {
                want_other.push(e);
            }
        }
        World::OlderNoObject => {
            st.add(
                &format!("{k}{vi}c"),
                &day(1),
                "event",
                "done",
                &format!("{svc} {done} the {thing} before the audit window closed."),
            );
            let d = st.add(&format!("{k}{vi}d"), &day(2), "event", "done", &done_text(o2));
            let e = st.add(&format!("{k}{vi}e"), &day(3), "event", "done", &done_text(o3));
            want_other.extend([e, d]);
        }
        World::SameObject => {
            st.add(&format!("{k}{vi}c"), &day(1), "event", "done", &done_text(own));
            let d = st.add(&format!("{k}{vi}d"), &day(2), "event", "done", &done_text(own));
            let e = st.add(
                &format!("{k}{vi}e"),
                &day(3),
                "event",
                "done",
                &format!("{svc} {done} the {thing} for {own} again after the audit window closed."),
            );
            want_own.extend([e, d]);
            mark = Some(format!("[closed by {k}{vi}e "));
        }
        World::Newer | World::BlockedOwnLater | World::BlockedNoNewer => {
            let first = if w == World::BlockedOwnLater { own } else { o2 };
            let d = st.add(&format!("{k}{vi}d"), &day(2), "event", "done", &done_text(first));
            let e = st.add(&format!("{k}{vi}e"), &day(3), "event", "done", &done_text(o3));
            if w == World::BlockedOwnLater {
                want_own.push(d);
                want_other.push(e);
                mark = Some(format!("[closed by {k}{vi}d "));
            } else {
                want_other.extend([e, d]);
            }
            if w != World::BlockedNoNewer {
                let b = format!("{k}{vi}b");
                let nid = format!("{b}#0");
                st.newer.push((
                    open.clone(),
                    vec![json!({"kind": "commitment", "id": nid, "doc_id": b, "doc_date": day(9), "date": day(9),
                                "text": format!("All {svc} {thing} work for {own} shipped; the access group review cleared."),
                                "quote": "", "status": "done", "record_kind": "event", "flags": [],
                                "relation": newer::RELATION})],
                ));
                if w == World::Newer {
                    want_own.insert(0, nid);
                    mark = Some(format!("[newer state in {b} "));
                }
            }
        }
    }
    for g in 0..grow {
        st.add(
            &format!("{k}{vi}g{g}"),
            &day(1),
            "event",
            "done",
            &format!("{svc} weekly notes {g}: the {thing} owners met and kept the agenda."),
        );
    }
    let q = format!("What happened to the {svc} {thing} for {own}?");
    let page = recall(&st, &json!({"question": q}).as_object().cloned().unwrap()).unwrap();
    (page, open, want_own, want_other, mark)
}

/// (id, relation) of the `later` rows of row `id` on the page.
fn later_of(page: &Value, id: &str) -> Option<Vec<(String, String)>> {
    page["groups"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|g| g["rows"].as_array().cloned().unwrap_or_default())
        .find(|r| s(r, "id") == id)
        .map(|r| {
            r["later"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|l| (s(l, "id").to_string(), s(l, "relation").to_string()))
                .collect()
        })
}

/// `class_sm_prune_before_keeping_the_newest`.
#[test]
fn class_sm_prune_before_keeping_the_newest() {
    tks_site::with_site(
        tks_site::Site::example(),
        class_sm_prune_before_keeping_the_newest_body,
    );
}

fn class_sm_prune_before_keeping_the_newest_body() {
    let mut bad = Vec::new();
    let mut checked = 0;
    for (vi, v) in variants().iter().enumerate() {
        for w in [
            World::Closer,
            World::Newer,
            World::SameObject,
            World::BlockedOwnLater,
            World::BlockedNoNewer,
            World::ManySiblings,
            World::OlderNoObject,
        ] {
            for grow in [0usize, 5, 30] {
                let (page, open, want_own, want_other, mark) = world(v, vi, w, grow);
                let Some(later) = later_of(&page, &open) else {
                    bad.push(format!(
                        "{} {w:?} +{grow}: the open row is not on page 1",
                        v.service
                    ));
                    continue;
                };
                let own: Vec<String> = later
                    .iter()
                    .filter(|l| l.1 != siblings::OTHER_ITEM)
                    .map(|l| l.0.clone())
                    .collect();
                let other: Vec<String> = later
                    .iter()
                    .filter(|l| l.1 == siblings::OTHER_ITEM)
                    .map(|l| l.0.clone())
                    .collect();
                if own != want_own || other != want_other {
                    bad.push(format!(
                        "{} {w:?} +{grow}: later {later:?}, want own {want_own:?}, other {want_other:?}",
                        v.service
                    ));
                }
                let text = page::render(&page);
                // OI-1: the hint names `other item:` exactly when the page shows one
                let shows = text.contains("    other item: ");
                if shows != text.contains(super::HINT_OTHER_ITEM) || shows == text.contains(super::HINT) {
                    bad.push(format!(
                        "{} {w:?} +{grow}: other item shown {shows}, hint {text}",
                        v.service
                    ));
                }
                let head = if matches!(
                    w,
                    World::Closer | World::SameObject | World::ManySiblings | World::OlderNoObject
                ) {
                    format!("{} must ", v.service)
                } else {
                    "is blocked by the pending".to_string()
                };
                let line = text
                    .lines()
                    .find(|l| l.starts_with(['-', '*']) && l.contains(&head))
                    .unwrap_or("");
                let marked = ["[closed by ", "[updated by ", "[newer state in "]
                    .iter()
                    .any(|m| line.contains(m));
                match &mark {
                    Some(m) if !line.contains(m.as_str()) => {
                        bad.push(format!("{} {w:?} +{grow}: no {m}: {line}", v.service));
                    }
                    None if marked => bad.push(format!("{} {w:?} +{grow}: a mark: {line}", v.service)),
                    _ => {}
                }
                checked += 1;
            }
        }
    }
    assert_eq!(checked, 126, "{bad:#?}");
    assert!(bad.is_empty(), "{bad:#?}");
}
