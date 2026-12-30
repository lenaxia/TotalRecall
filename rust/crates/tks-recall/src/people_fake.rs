//! The one test-only fake read side of the person-recall class tests (debt-pass4 T-2, debt-pass3 Q4-1; DECISIONS AG-3): person
//! entities (id, name, aliases) and rows (`facts.search` / `commitments.query` shapes) with their writer (`stated_by`) and owner.
//! `class_pr` (PR-1 / PR-2), `class_dn` (DN-2 / DN-3) and `class_nm` (NM-1) each copied it with a small difference; the
//! differences are the [`Opts`] here, so every test keeps the read side it asserted against.
#![allow(clippy::cast_possible_truncation, clippy::unwrap_used, clippy::too_many_lines)] // a request's limit is small; a test fails by panicking; one op table
use super::*;

/// A person entity: id, name, aliases.
pub(super) type Person = (String, String, Vec<String>);

/// A person entity without aliases.
pub(super) fn person(id: &str, name: &str) -> Person {
    (id.to_string(), name.to_string(), Vec::new())
}

/// How a sender (`stated_by`) or owner surface binds a person entity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Binding {
    /// the surface as written only; a sender resolves to no entity (`class_dn`)
    Surface,
    /// the store's entity binding: an id, a name, or a `Last, First` surface of the name; `stated_by` and `owner` match by the
    /// entity, and a sender carries its `entity_id` (`class_pr`)
    Entity,
    /// `stated_by` given as a registry id matches a sender whose name key ([`crate::names::key`]) is that entity's; `owner` as
    /// written; a sender resolves to no entity (`class_nm`)
    Key,
}

/// What the fake answers beyond the common shape.
#[derive(Debug, Clone, Copy)]
pub(super) struct Opts {
    /// `entities.search` also finds an entity by an alias, and says `how: alias` (`class_nm`)
    pub aliases: bool,
    /// `recall.namesakes` runs the real rule over the fake registry and senders (`class_nm`); otherwise it answers nothing
    pub namesakes: bool,
    /// how a sender or owner surface binds a person
    pub binding: Binding,
}

/// The fake store.
pub(super) struct People {
    pub entities: Vec<Person>,
    pub rows: Vec<Value>,
    pub opts: Opts,
}

impl People {
    fn entity_of(&self, surface: &str) -> Option<&str> {
        let w = surface.to_lowercase();
        self.entities
            .iter()
            .find(|(id, n, _)| {
                *id == w || n.to_lowercase() == w || person::name_matches(n, surface) && surface.contains(',')
            })
            .map(|e| e.0.as_str())
    }

    /// `Binding::Entity`: the same surface, or the same entity
    fn same(&self, who: &str, surface: &str) -> bool {
        !surface.is_empty()
            && (who == surface
                || self
                    .entity_of(who)
                    .is_some_and(|e| self.entity_of(surface) == Some(e)))
    }

    fn stated_by_is(&self, who: &str, r: &Value) -> bool {
        let sf = s(r, "stated_by");
        match self.opts.binding {
            Binding::Surface => who == sf,
            Binding::Entity => self.same(who, sf),
            Binding::Key => {
                who == sf
                    || self
                        .entities
                        .iter()
                        .any(|(id, n, _)| id == who && crate::names::key(n) == crate::names::key(sf))
            }
        }
    }

    fn owner_is(&self, who: &str, r: &Value) -> bool {
        let sf = s(r, "owner_surface");
        match self.opts.binding {
            Binding::Entity => self.same(who, sf),
            Binding::Surface | Binding::Key => who == sf,
        }
    }
}

fn crow(r: &Value) -> Value {
    json!({"rec_id": s(r, "id"), "source_doc": s(r, "doc_id"), "doc_date": s(r, "doc_date"), "doc_title": s(r, "doc_title"),
           "text": s(r, "text"), "quote": s(r, "quote"), "kind": "action", "status": s(r, "status"), "stated_by": s(r, "stated_by"),
           "stated_at": s(r, "doc_date"), "owner_surface": s(r, "owner_surface")})
}

impl Api for People {
    fn call(&self, op: &str, req: &Value) -> Result<Value, TksError> {
        let lim = req.get("limit").and_then(Value::as_u64).unwrap_or(10) as usize;
        Ok(match op {
            "entities.search" => {
                let t = s(req, "text");
                let m: Vec<Value> = self
                    .entities
                    .iter()
                    .find(|(id, n, al)| {
                        *id == t.to_lowercase()
                            || n.eq_ignore_ascii_case(t)
                            || self.opts.aliases && al.iter().any(|a| a.eq_ignore_ascii_case(t))
                    })
                    .map(|(id, n, _)| {
                        let how = if self.opts.aliases { "alias" } else { "name" };
                        json!({"entity": {"entity_id": id, "type": "Person", "name": n}, "how": how, "score": 1.0})
                    })
                    .into_iter()
                    .collect();
                json!({"matches": m})
            }
            source::SENDERS_OP => {
                let mut out = Vec::new();
                for n in req["names"].as_array().unwrap().iter().filter_map(Value::as_str) {
                    let mut seen: Vec<String> = Vec::new();
                    for r in &self.rows {
                        let sf = s(r, "stated_by");
                        if !sf.is_empty() && !seen.iter().any(|x| x == sf) && person::name_matches(n, sf) {
                            seen.push(sf.to_string());
                            let eid = match self.opts.binding {
                                Binding::Entity => self.entity_of(sf),
                                Binding::Surface | Binding::Key => None,
                            };
                            out.push(json!({"name": n, "surface": sf, "n": 1, "entity_id": eid}));
                        }
                    }
                }
                json!({"rows": out})
            }
            namesake::NAMESAKES_OP if self.opts.namesakes => {
                // the real rule over the fake registry and the fake senders (none resolves to an entity)
                let people: Vec<namesake::Registered> = self
                    .entities
                    .iter()
                    .map(|(id, n, al)| namesake::Registered {
                        id: id.clone(),
                        name: n.clone(),
                        aliases: al.clone(),
                    })
                    .collect();
                let mut senders: Vec<(String, Option<String>)> = Vec::new();
                for r in &self.rows {
                    let sf = s(r, "stated_by").to_string();
                    if !sf.is_empty() && !senders.iter().any(|(x, _)| *x == sf) {
                        senders.push((sf, None));
                    }
                }
                let out: Vec<Value> = req["firsts"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(Value::as_str)
                    .flat_map(|f| namesake::known_with_first(f, &people, &senders))
                    .collect();
                json!({"rows": out})
            }
            "commitments.query" => {
                let as_of = s(req, "as_of");
                let docs: Vec<&str> = req
                    .get("doc")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect();
                let mut c: Vec<&Value> = self
                    .rows
                    .iter()
                    .filter(|r| s(r, "kind") == "commitment")
                    .filter(|r| as_of.is_empty() || s(r, "doc_date") <= as_of)
                    .filter(|r| {
                        req.get("stated_by")
                            .and_then(Value::as_str)
                            .is_none_or(|w| self.stated_by_is(w, r))
                    })
                    .filter(|r| {
                        req.get("owner")
                            .and_then(Value::as_str)
                            .is_none_or(|w| self.owner_is(w, r))
                    })
                    .filter(|r| req.get("status").is_none() || s(r, "status") == "open")
                    .filter(|r| docs.is_empty() || docs.contains(&s(r, "doc_id")))
                    .collect();
                c.sort_by(|a, b| s(b, "doc_date").cmp(s(a, "doc_date")));
                let out: Vec<Value> = c.into_iter().take(lim).map(crow).collect();
                json!({"commitments": out, "total": out.len()})
            }
            "facts.search" => {
                if req.get("owner").is_some() {
                    return Ok(json!({"total": 0, "rows": []}));
                }
                let words: Vec<String> = toks(s(req, "text"))
                    .iter()
                    .filter(|w| !cues().stop.contains(*w))
                    .map(|w| stem(w))
                    .collect();
                let all = s(req, "match") == "all";
                let mut hits: Vec<(usize, &Value)> = self
                    .rows
                    .iter()
                    .map(|r| {
                        let rw = row_stems(r);
                        (words.iter().filter(|w| rw.contains(*w)).count(), r)
                    })
                    .filter(|(hit, _)| !words.is_empty() && if all { *hit == words.len() } else { *hit > 0 })
                    .collect();
                hits.sort_by_key(|h| std::cmp::Reverse(h.0));
                let n = hits.len();
                json!({"total": n, "rows": hits.into_iter().take(lim).map(|(_, r)| r.clone()).collect::<Vec<_>>()})
            }
            _ => json!({"rows": [], "values": [], "matches": [], "commitments": [], "asks": [], "items": []}),
        })
    }
}
