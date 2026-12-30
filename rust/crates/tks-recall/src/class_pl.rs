//! Class-level regression test of proj-link PL-2 (rust-port-common "CLASS-LEVEL REGRESSION TESTS"): a project document ABOUT a
//! service (its deprecation, migration, launch, retrospective) reaches the recall page of a question that names the service, through
//! the document's title, not through a stray alias. A fake read side holds documents and rows and answers `recall.about` with the
//! store's rule ([`about::about_rows`] over the titles of its documents). Invented names, years 2029-2031; near-misses; corpus-growth
//! variants x 0 / 30 unrelated documents. The same worlds without the `recall.about` answer (an HTTP backend) are the control: the
//! project document is not on page 1 there.
#![allow(clippy::unwrap_used, clippy::panic, clippy::too_many_lines)]
use super::*;
use crate::about::{Titles, about_rows, names, title_about, title_of, usable_form};

const WORDS: [&str; 31] = [
    "amber", "birch", "cobalt", "delta", "ember", "fjord", "garnet", "harbor", "indigo", "juniper",
    "kestrel", "lumen", "marble", "nectar", "onyx", "pewter", "quartz", "russet", "sable", "tundra", "umber",
    "velvet", "willow", "xenon", "yarrow", "zephyr", "alder", "basalt", "cedar", "dune", "elm",
];

const CROWD: usize = 60;

struct Fake {
    docs: Vec<(String, String, String)>, // id, date, text
    rows: Vec<Value>,
    services: Vec<(String, Vec<String>)>,
    about: bool,
}

impl Fake {
    fn new(about: bool) -> Self {
        Self {
            docs: Vec::new(),
            rows: Vec::new(),
            services: vec![
                (
                    "svc-pennant".into(),
                    vec!["Pennant".into(), "PNT".into(), "pennent".into()],
                ),
                ("svc-quillon".into(), vec!["Quillon".into()]),
            ],
            about,
        }
    }
    fn doc(&mut self, id: &str, date: &str, title: &str, rows: &[&str]) {
        self.docs.push((
            id.into(),
            date.into(),
            format!("Source: design\nSubject: {title}\nDate: {date}\n\n# {title}\n\nbody\n"),
        ));
        for (n, t) in rows.iter().enumerate() {
            self.rows.push(json!({"kind": "commitment", "id": format!("{id}#{n}"), "doc_id": id, "doc_date": date,
                                  "doc_title": title, "text": t, "quote": "", "status": "open", "record_kind": "action", "flags": []}));
        }
    }
    /// [`CROWD`] documents, one row each, that say the question's words as the project document's row does: they fill page 1 ahead of it
    /// (they rank first in every search)
    fn crowd(&mut self, svc: &str, year: u32) {
        for i in 0..CROWD {
            self.doc(
                &format!("c{i:02}"),
                &format!("{year}-05-{:02}", i % 28 + 1),
                &format!("{svc} status sync {i}"),
                &[&format!(
                    "Classic launch scope covers the {} {} work.",
                    WORDS[i % WORDS.len()],
                    WORDS[(i * 7 + 3) % WORDS.len()]
                )],
            );
        }
    }
    fn grow(&mut self, n: usize) {
        for i in 0..n {
            self.doc(
                &format!("g{i:02}"),
                "2030-02-01",
                &format!("Saltreed lunch order {i}"),
                &[&format!("The Saltreed lunch order {i} was placed.")],
            );
        }
    }
    fn titles(&self) -> Titles {
        let mut docs: Vec<(String, String, String)> = self
            .docs
            .iter()
            .map(|(d, dt, t)| (d.clone(), dt.clone(), title_of(t)))
            .collect();
        docs.sort_by(|a, b| b.1.cmp(&a.1).then(b.0.cmp(&a.0)));
        Titles {
            services: self.services.clone(),
            docs,
        }
    }
}

impl Api for Fake {
    fn call(&self, op: &str, req: &Value) -> Result<Value, TksError> {
        let lim = usize::try_from(req.get("limit").and_then(Value::as_u64).unwrap_or(10)).unwrap();
        let until = if s(req, "until").is_empty() {
            "9999"
        } else {
            s(req, "until")
        };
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
                            && s(r, "doc_date") <= until
                    })
                    .collect();
                hits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| s(a.1, "id").cmp(s(b.1, "id"))));
                json!({"total": hits.len(), "rows": hits.into_iter().take(lim).map(|(_, r)| r.clone()).collect::<Vec<_>>()})
            }
            "documents.get" => {
                let d = self.docs.iter().find(|d| d.0 == s(req, "doc_id")).unwrap();
                json!({"document": {"doc_id": d.0, "date": d.1, "title": title_of(&d.2), "flags": []}, "text": d.2})
            }
            about::ABOUT_OP if self.about => {
                json!({"rows": about_rows(s(req, "question"), if s(req, "until").is_empty() { "9999-12-31" } else { until }, &self.titles())})
            }
            about::ABOUT_OP => return Err(TksError::new(ErrorCode::InvalidRequest, "unknown operation")),
            _ => json!({}),
        })
    }
}

fn page1_docs(f: &Fake, q: &str, as_of: &str) -> Vec<String> {
    let mut req = Map::new();
    req.insert("question".into(), json!(q));
    req.insert("as_of".into(), json!(as_of));
    let r = recall(f, &req).unwrap();
    r["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| s(g, "doc_id").to_string())
        .collect()
}

#[test]
fn class_pl_project_doc_reaches_its_service() {
    // the rules, pure: titles about a service (form near the start, a project noun after it; `[The] <noun> of <form>`)
    let pennant: Vec<String> = vec!["Pennant".into(), "PNT".into(), "pennent".into()];
    for (title, want) in [
        ("Pennant Legacy Deprecation Change", true),
        ("Pennant Migration timeline", true),
        ("Pennant Launch Retro", true),
        ("PNT decommissioning plan", true),
        ("The Sunset of Pennant", true),
        ("Pennant rollout checklist", true),
        ("Pennant-Quillon Translation Project Retrospective", true),
        ("Pennant Q3 capacity migration", true),
        // near-misses
        ("Legacy cleanup notes", false),
        ("Pennant notes: legacy cleanup", false),
        ("Team offsite with Pennant folks", false),
        ("Quarterly notes on the docs wiki and Pennant migration", false),
        ("pennent deprecation", false),
        ("Pennantry Migration", false),
        ("Pennant status sync 3", false),
    ] {
        assert_eq!(title_about(title, &pennant), want, "{title}");
    }
    for (raw, want) in [
        (
            "Subject: Re: Pennant Migration timeline\nFrom: x\n",
            "Pennant Migration timeline",
        ),
        (
            "Source: slack\nSubject: #pennant-devs: Pennant rollout checklist\n",
            "Pennant rollout checklist",
        ),
        (
            "Source: wiki\n\n# Meeting summary: Pennant Launch Retro\n",
            "Pennant Launch Retro",
        ),
        (
            "Subject: [Draft] [v2] PNT decommissioning plan\n",
            "PNT decommissioning plan",
        ),
        ("no heading at all\n", ""),
    ] {
        assert_eq!(title_of(raw), want, "{raw:?}");
    }
    for (q, want) in [
        (
            "what is the current classic launch target for Pennant-Quillon",
            true,
        ),
        ("is pennant still on track", true),
        ("when does PNT go away", true),
        ("what did the pennent team decide", false),
        ("what about the Pennantry", false),
        ("what is Quillon doing", false),
    ] {
        assert_eq!(names(q, &pennant), want, "{q}");
    }
    assert!(usable_form("PNT") && usable_form("Pennant") && !usable_form("pennent") && usable_form("v2x"));

    // the page: a question that names the service; 30 crowding documents say its words as the project document's row does
    let q = "what is the classic launch scope of Pennant";
    // (variant, title, date, the question, the crowd's service words, reached)
    let cases: Vec<(&str, &str, &str, &str, &str, bool)> = vec![
        (
            "design doc, legacy deprecation",
            "Pennant Legacy Deprecation Change",
            "2030-04-02",
            q,
            "Pennant",
            true,
        ),
        (
            "mail, migration",
            "Re: Pennant Migration timeline",
            "2029-11-20",
            q,
            "Pennant",
            true,
        ),
        (
            "meeting, launch retro",
            "Meeting summary: Pennant Launch Retro",
            "2031-01-15",
            q,
            "Pennant",
            true,
        ),
        (
            "alias form, decommissioning",
            "[Draft] PNT decommissioning plan",
            "2030-04-02",
            q,
            "Pennant PNT",
            true,
        ),
        (
            "noun of form",
            "The Sunset of Pennant",
            "2030-04-02",
            q,
            "Pennant",
            true,
        ),
        (
            "chat channel, rollout",
            "#pennant-devs: Pennant rollout checklist",
            "2030-04-02",
            q,
            "Pennant",
            true,
        ),
        (
            "hyphenated question, two services",
            "Pennant-Quillon Translation Project Retrospective",
            "2030-04-02",
            "what is the classic launch scope of Pennant-Quillon",
            "Pennant-Quillon",
            true,
        ),
        // near-misses
        (
            "no service in the title",
            "Pennant notes: legacy cleanup",
            "2030-04-02",
            q,
            "Pennant",
            false,
        ),
        (
            "no project noun",
            "Team offsite with Pennant folks",
            "2030-04-02",
            q,
            "Pennant",
            false,
        ),
        (
            "only a heard lowercase variant",
            "pennent deprecation Pennant",
            "2030-04-02",
            q,
            "Pennant",
            false,
        ),
        (
            "the question names another service",
            "Pennant Legacy Deprecation Change",
            "2030-04-02",
            "what is the classic launch scope of Quillon",
            "Quillon Pennant",
            false,
        ),
        (
            "dated after as_of",
            "Pennant Legacy Deprecation Change",
            "2031-07-01",
            q,
            "Pennant",
            false,
        ),
    ];
    for (name, title, date, question, svc, reached) in &cases {
        for grow in [0usize, 30] {
            for about in [true, false] {
                let mut f = Fake::new(about);
                f.crowd(svc, 2030);
                f.grow(grow);
                f.doc(
                    "pd",
                    date,
                    title,
                    &["Classic launch scope of the cloned stack is handed over."],
                );
                let on = page1_docs(&f, question, "2031-06-30").contains(&"pd".to_string());
                // the control (no `recall.about`, as over HTTP) never reaches it
                let want = *reached && about;
                assert_eq!(on, want, "{name} (+{grow}, about {about})");
            }
        }
    }
}
