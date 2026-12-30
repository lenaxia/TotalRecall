"""Object schemas, part 4: query/ask results, capabilities, export framing, stats."""
from lib import *
from defs_common import *
from defs_objects1 import *
from defs_objects2 import *
from defs_objects3 import *

def ONE_OR_MANY(item, n=8):
    """A string or a list of strings (serde-friendly: anyOf of primitives only)."""
    return {"anyOf": [item, A(item, n, 1, True)]}


RECORD_KINDS = ("action", "decision", "blocker", "milestone", "event", "risk")
RECORD_STATUSES = ("open", "done", "blocked", "planned", "hedged")
WARN = {"soft_contested": True, "reason": "ineligible evidence conflicts with the current winner",
        "conflicting_evidence": [{"object": "2026-09-30", "mode": "BACKGROUND_RESTATEMENT", "valid_from": "2026-11-05"}]}
schema("AskWarning", {**O({"soft_contested?": K(True), "reason?": S(1, 300),
                           "conflicting_evidence?": A(O({"object": S(1, 300), "mode": C("AssertionMode"), "valid_from": nul(C("IsoDate")),
                                                         "source_doc?": nul(C("DocId"))}), 20),
                           "only_derived?": K(True), "only_derived_reason?": S(1, 300)},
                          "why a RESOLVED answer is not plain: `soft_contested` (ineligible evidence differs from the winner: the conflicting "
                          "evidence is listed) and / or `only_derived` (ontology version 4: every eligible fact of the slot is DERIVED from a "
                          "commitment record; no extracted statement supports the answer)"), "minProperties": 1},
       WARN, [("empty", {}), ("soft_contested_false", {**WARN, "soft_contested": False}), ("only_derived_false", {"only_derived": False})],
       extra_valid=[("only_derived", {"only_derived": True, "only_derived_reason": "every eligible fact of this slot is DERIVED from a commitment record"}),
                    ("both", {**WARN, "only_derived": True})], kind="result")

# ---- every known value of a status / target_date slot (ontology version 4; docs/INTERFACE.md 9.4b; reference tks/retrieve.py slot_view) ----
SVAL = {"value": "2026-12-15", "object": "2026-12-15", "valid_from": "2026-11-05", "role": "current", "confirmed": True, "fact_id": FCT,
        "source_doc": DOC, "doc_title": "Planning sync", "doc_date": "2026-11-05", "fidelity": "STT_SUMMARY", "mode": "OBSERVATION",
        "flags": [], "quote": "Hull block 7 launch now slips to 2026-12-15."}
schema("SlotValue", O({"value": S(1, 300), "object": S(1, 300), "valid_from": nul(C("IsoDate")), "role": C("ValueRole"), "confirmed": B,
                       "fact_id": S(1, 64), "source_doc": nul(C("DocId")), "doc_title": nul(S(1, 300)), "doc_date": nul(C("IsoDate")),
                       "fidelity": C("Fidelity"), "mode": C("AssertionMode"), "flags": A(C("ValueFlag"), 20, 0, True),
                       "quote": nul(S(1, 2000)), "quote_truncated?": B, "who?": S(1, 300), "qualifiers?": R("Qualifiers")},
                      "one known value of a status / target_date slot with where it came from; `value` is the display form (a month or quarter "
                      "is never shown as a day), `object` the stored value; retr3: `who` = the OPEN END of the slot (the subject when the question was object-directed, \
else the object; for such a question `value` is `who`), `qualifiers` when the fact has some, `quote_truncated` = the text view cuts `quote` at 400 characters (tks.quotes); lists of these are ordered newest first by (valid_from, document date, "
                      "fidelity, role, confirmed, fact id), all descending, undated last"),
       SVAL, [("role_unknown", {**SVAL, "role": "winner"}), ("flag_unknown", {**SVAL, "flags": ["boring"]}), ("quote_missing", {k: v for k, v in SVAL.items() if k != "quote"})],
       extra_valid=[("set_member_retraction", {**SVAL, "value": "ent_priya", "object": "ent_sync-engine", "role": "retraction", "who": "ent_priya",
                                               "valid_from": "2026-12-09", "mode": "RETRACTION", "qualifiers": {"region": "EU"}, "quote_truncated": False}),
                    ("object_directed_cut_quote", {**SVAL, "value": "ent_sam", "who": "ent_sam", "quote_truncated": True}),
                    ("unconfirmed_derived", {**SVAL, "role": "unconfirmed", "confirmed": False, "fidelity": "DERIVED", "flags": ["derived", "unconfirmed", "stale_context"],
                                             "valid_from": None, "doc_date": None, "doc_title": None})], kind="result")
SGRP = {"slot": "ent_hull-block-7|target_date", "subject": "ent_hull-block-7", "subject_name": "Hull Block 7", "predicate": "target_date", "status": "RESOLVED",
        "answer": "2026-12-15", "values": [SVAL]}
schema("SlotGroup", O({"slot": S(1, 420), "subject": S(1, 300), "subject_name": nul(S(1, 200)), "predicate": E("status", "target_date"),
                       "status": E("RESOLVED", "CONTESTED", "ONLY_EVIDENCE", "DECOMPOSED", "NO_EVIDENCE"),
                       "answer?": S(1, 300), "warning?": R("AskWarning"), "values": A(R("SlotValue"), 200)},
                      "the slot of a recency-first predicate (status, target_date) found by a query or a search, with the fold status over the confirmed "
                      "facts and EVERY known value, resolved and staged, newest first; `answer` only when RESOLVED"),
       SGRP, [("status_unknown", {**SGRP, "status": "MAYBE"}), ("predicate_not_recency_first", {**SGRP, "predicate": "owns"}), ("values_missing", {k: v for k, v in SGRP.items() if k != "values"})],
       extra_valid=[("staged_only", {k: v for k, v in {**SGRP, "status": "NO_EVIDENCE", "subject": "Keel laying for hull block 8", "subject_name": None,
                                                        "slot": "~keel laying for hull block 8|target_date"}.items() if k != "answer"})], kind="result")

S_COMPACT = {"type": "boolean", "description": "retr3: drop the verbatim quotes (`quote`, `quotes`, `quote_truncated`) from every row, and make a search row's `text` its `summary`; for a call that only lists or counts"}
S_HISTORY = {"type": "boolean", "description": "docrev: also return rows a newer revision of their document withdrew (their quote is no longer in the current text); default false. They carry revision, older_revision and withdrawn_in_revision (docs/DOCUMENT_REVISIONS.md section 5)"}
QREQ = {"text": "sync engine", "predicate": "owns", "include_unconfirmed": True, "include_weak": False, "limit": 50}
schema("QueryRequest", O({"text": S(1, 200), "predicate?": C("Predicate"), "doc_id?": C("DocId"), "as_of?": C("IsoDate"),
                          "doc?": C("DocSelector"),
                          "include?": ONE_OR_MANY(E("doc")),
                          "include_unconfirmed?": B, "include_weak?": B, "limit?": C("Limit"), "cursor?": C("Cursor"),
                          "compact?": S_COMPACT, "include_history?": S_HISTORY},
                         "everything known about an entity (name, alias, first name), an unresolved surface or free text; "
                         "include_unconfirmed defaults to true, include_weak to false"),
       QREQ, [("empty_text", {**QREQ, "text": ""}), ("limit_too_big", {**QREQ, "limit": 9999})], kind="request")
QRES = {"query": "sync engine", "entities": [QENT], "facts": [FACT_ROW], "commitments": [CROW],
        "counts": {"facts_confirmed": 1, "facts_unconfirmed": 0, "commitments": 1, "commitments_unconfirmed": 1},
        "truncated": False, "next_cursor": None}
schema("QueryResult", O({"query": S(1, 200), "entities": A(R("QueryEntity"), 25), "facts": A(R("FactRow"), 200),
                         "commitments": A(R("CommitmentRow"), 200),
                         "counts": O({"facts_confirmed": C("Count"), "facts_unconfirmed": C("Count"), "commitments": C("Count"),
                                      "commitments_unconfirmed": C("Count")}),
                         "truncated": B, "next_cursor": nul(C("Cursor")), "slot_values?": A(R("SlotGroup"), 20)},
                        "confirmed rows first, then unconfirmed, each newest first; unconfirmed rows never alter any fold. `slot_values` (ontology "
                        "version 4, present only when a status / target_date slot was found): every known value of each such slot, newest first"),
       QRES, [("counts_missing", {**QRES, "counts": {"facts_confirmed": 1}}), ("fact_row_wrong", {**QRES, "facts": [{"row_id": FCT}]})],
       kind="result")

# ---- ranked token search (facts.search; contract: docs/INTERFACE.md 9.4a, reference tks/search.py) -------------------------------------
SEARCH_KINDS = ("fact", "staged", "commitment", "document")
SEARCH_FLAGS = ("unconfirmed", "derived", "held", "stale", "auto", "owner_unverified", "owner_inferred_author", "owner_tbd", "owner_composite", "due_resolved_postpass", "due_period", "possible_hr")
SROW = {"kind": "fact", "id": FCT, "score": 12.6858, "complete": True, "doc_id": DOC, "doc_title": "Planning sync", "doc_date": "2026-12-01",
        "doc_kind": "STT_SUMMARY", "date": "2026-12-01", "text": "Priya now owns the sync engine.", "quote": "Priya now owns the sync engine.",
        "summary": "ent_priya owns ent_sync-engine", "confirmed": True, "flags": [],
        "matched": {"units": ["sync engine"], "via_registry": [], "via_entity": []},
        "subject": ENT_PRIYA, "predicate": "owns", "object": "ent_sync-engine"}
schema("SearchRow", O({"kind": E(*SEARCH_KINDS), "id": S(1, 64), "score": N(0), "complete": B, "doc_id": nul(C("DocId")),
                       "doc_title": nul(S(1, 300)), "doc_date": nul(C("IsoDate")), "doc_kind": nul(S(1, 64)), "date": nul(C("IsoDate")),
                       "text": S(0, 2000), "quote": nul(S(1, 2000)), "quote_truncated?": B, "revision?": I(1), "older_revision?": B, "withdrawn_in_revision?": I(2),
                       "summary": S(0, 2000), "confirmed": nul(B),
                       "flags": A(E(*SEARCH_FLAGS), 12, 0, True),
                       "matched": O({"units": A(S(1, 200), 30), "via_registry": A(S(1, 200), 30), "via_entity": A(S(1, 200), 30)}),
                       "subject?": S(1, 300), "predicate?": C("Predicate"), "object?": S(1, 300), "record_kind?": C("RecordKind"),
                       "status?": C("RecordStatus"), "due?": nul(C("IsoDate")), "owner_entity_id?": nul(C("EntityId")),
                       "owner_surface?": nul(S(1, 200)), "stated_by?": nul(C("Surface")), "stated_at?": nul(C("IsoDate")),
                       "counts?": O({"facts": C("Count"), "staged": C("Count"), "commitments": C("Count")}),
                       "fact_row?": R("FactRow"), "commitment_row?": R("CommitmentRow"),
                       "also?": A(O({"kind": E(*SEARCH_KINDS), "id": S(1, 64), "doc_id": nul(S(1, 200)), "date": nul(C("IsoDate")),
                                     "summary": S(0, 2000)}), 20),
                       "also_count?": I(1), "doc_ids?": A(S(1, 200), 1000, 1)},
                      "one ranked hit. kind fact|staged|commitment|document; complete = every query unit matched; matched.via_registry lists "
                      "the units that matched only through an alias of the registry, via_entity those that matched only the entity names of the row; "
                      "`also` / `also_count` / `doc_ids`: the later rows with the same normalised text folded into this one (docs/INTERFACE.md 9.4a, 7a)"),
       SROW, [("kind_unknown", {**SROW, "kind": "claim"}), ("flag_unknown", {**SROW, "flags": ["spicy"]}), ("score_negative", {**SROW, "score": -1})],
       extra_valid=[("quote_cut", {**SROW, "quote_truncated": True}),
                    ("document", {**{k: v for k, v in SROW.items() if k not in ("subject", "predicate", "object")}, "kind": "document", "id": DOC,
                                  "quote": None, "confirmed": None, "text": "Planning sync", "summary": "Planning sync",
                                  "counts": {"facts": 2, "staged": 1, "commitments": 4}}),
                    ("commitment", {**{k: v for k, v in SROW.items() if k not in ("subject", "predicate", "object")}, "kind": "commitment",
                                    "id": "cmt_0123456789abcdef", "record_kind": "action", "status": "open", "due": "2026-12-14",
                                    "owner_entity_id": ENT_PRIYA, "owner_surface": "Priya", "flags": ["owner_unverified"]}),
                    ("commitment_stated_by", {**{k: v for k, v in SROW.items() if k not in ("subject", "predicate", "object")}, "kind": "commitment",
                                              "id": "cmt_0123456789abcdef", "record_kind": "action", "status": "open", "due": None,
                                              "owner_entity_id": None, "owner_surface": None, "flags": ["owner_composite"],
                                              "stated_by": "ravi", "stated_at": "2026-04-10"})])
SREQ = {"text": "sync engine migration", "kind": ["fact", "commitment"], "since": "2026-11-01", "match": "auto", "limit": 20}
schema("FactsSearchRequest", O({"text": S(1, 500, None, None, "words (any order, stemmed), \"quoted phrases\", -excluded words"),
                                "kind?": ONE_OR_MANY(E(*SEARCH_KINDS), 4), "since?": C("IsoDate"), "until?": C("IsoDate"),
                                "doc?": C("DocSelector"),
                                "owner?": S(1, 200, None, None, "entity id, alias, name or first name: commitments by owner; owns-facts by subject"),
                                "stated_by?": S(1, 200, None, None, "who wrote the sentence (the author of its correspondence block), matched like owner; commitments only"),
                                "status?": ONE_OR_MANY(E(*RECORD_STATUSES), 5), "unconfirmed?": B,
                                "predicate?": C("Predicate"), "possible_hr?": B, "match?": E("auto", "all", "any"),
                                "limit?": C("Limit"), "offset?": C("Count"), "detail?": B, "include_weak?": B, "compact?": S_COMPACT,
                                "include_history?": S_HISTORY},
                               "ranked token search; the scoring and ordering contract is normative (docs/INTERFACE.md 9.4a)"),
       SREQ, [("empty_text", {**SREQ, "text": ""}), ("kind_unknown", {**SREQ, "kind": ["rumour"]}), ("limit_too_big", {**SREQ, "limit": 5000}),
              ("match_unknown", {**SREQ, "match": "most"})], kind="request")
SRES = {"query": "sync engine migration", "parsed": {"units": [{"text": "sync engine", "alternatives": [["sync", "engin"], ["synceng"]]},
                                                               {"text": "migration", "alternatives": [["migrat"]]}], "excluded": []},
        "match": "auto", "relaxed": False, "total": 1, "total_complete": 1, "limit_applied": 20, "offset": 0, "truncated": False,
        "rows": [SROW], "index": {"stamp": "0123456789abcdef", "rows": 1204}}
schema("FactsSearchResult", O({"query": S(0, 500), "parsed": O({"units": A(O({"text": S(1, 200), "alternatives": A(A(S(1, 100), 20), 20, 1)}), 30),
                                                                 "excluded": A(A(S(1, 100), 20), 30)}),
                               "match": E("auto", "all", "any"), "relaxed": B, "total": C("Count"), "total_complete": C("Count"),
                               "limit_applied": C("Limit"), "offset": C("Count"), "truncated": B, "rows": A(R("SearchRow"), 200),
                               "index": O({"stamp": S(1, 64), "rows": C("Count")}), "note?": S(1, 300), "slot_values?": A(R("SlotGroup"), 20),
                               "collapsed?": I(1)},
                              "`slot_values` (ontology version 4; only when a status / target_date slot was hit): every known value of those slots, newest first. "
                              "rows ordered: (auto) complete rows first; then score descending, kind (fact, staged, commitment, document), id; "
                              "relaxed = the query has >= 2 units and no row has all of them"),
       SRES, [("rows_missing", {k: v for k, v in SRES.items() if k != "rows"}), ("row_bad", {**SRES, "rows": [{"kind": "fact"}]})], kind="result")

ANS = O({"entity_id": nul(C("EntityId")), "text": S(1, 300)}, desc="the answer: an entity id (with its name in text) or a plain value")
SRC_DOC = C("DocId")
SUBJECT_RES = O({"surface": S(0, 200), "entity_id": nul(C("EntityId")), "name": nul(S(1, 200)),
                 "how": E("id", "name", "alias", "surface_match", "first_name", "as_given", "ambiguous")},
                "how the subject of the question was resolved through the registry: an entity id as given, a name / alias (after normalisation), the match key "
                "of tks.surface_match (`Last, First`, a middle name or initial, a team word), a unique first name, or `as_given` (no entity: the surface is used "
                "as written, staged rows may still match it); `ambiguous` accompanies status AMBIGUOUS_SUBJECT")
_ask = {"slot": S(1, 420), "confirmed": B, "unconfirmed": A(R("FactRow"), 50), "note": nul(S(1, 300)),
        "values?": A(R("SlotValue"), 200),
        "doc_scope?": O({"doc": S(1, 200), "documents": A(C("DocId"), 200)}, "present when `doc` was given: the documents the fold was limited to"),
        # retr3 (D102-D104): the subject as a surface, every value for every predicate, search hits when nothing is held for the slot
        "subject_resolution?": SUBJECT_RES, "related_rows?": A(R("SearchRow"), 5),
        "related_rows_note?": S(1, 300, None, None, "present with related_rows: they are search hits, never an answer"),
        # entity-views (EV-4): the fold decided nothing (NO_EVIDENCE / ONLY_EVIDENCE) but the slot holds values
        "headline?": S(1, 400, None, None, "present when the fold decided nothing and `values` is not empty: `N <predicate> values, newest X (doc, date, confirmed|unconfirmed)`"),
        # temporal (T-2): the slot history's verdict when it differs from the fold (status / target_date)
        "history?": O({"current": S(1, 600), "since": nul(C("IsoDate")), "state": E("settled", "contested"), "doc_id": S(0, 200), "note": S(1, 300),
                       "contested_by?": A(O({"value": S(1, 600), "doc_id": S(0, 200), "stated_on": nul(C("IsoDate"))}), 3)},
                      "present when the slot history (facts.history) disagrees with the fold: a stale restatement of a replaced value, or a contradiction left unanswered"),
        "revision_scope?": O({"doc_id": S(1, 200), "revision": I(1), "current_revision": I(1), "revision_date": nul(C("IsoDate"))},
                             "present with `revision` (or doc + as_of on a revised document): the document revision the fold was limited to")}
_ask_ex = {"slot": "ent_sync-engine|owns|", "confirmed": True, "unconfirmed": [], "note": None}
ASK = [
    (O({"status": K("RESOLVED"), **_ask, "answer": ANS, "as_of": nul(C("IsoDate")),
        "why": O({"mode": C("AssertionMode"), "fidelity": C("Fidelity"), "edge": B, "source_doc": SRC_DOC,
                  "shadowed": A(O({"object": S(1, 300), "until": nul(C("IsoDate"))}), 50)}),
        "warning": nul(R("AskWarning")),
        "loose_match": A(R("LooseLink"), 5)}),
     {"status": "RESOLVED", **_ask_ex, "slot": "?|owns|object=ent_sync-engine", "answer": {"entity_id": ENT_PRIYA, "text": "Priya Nair"}, "as_of": "2026-12-01",
      "why": {"mode": "FORWARD_DECISION", "fidelity": "STT_SUMMARY", "edge": True, "source_doc": DOC,
              "shadowed": [{"object": "ent_sam", "until": "2026-12-01"}]}, "warning": None, "loose_match": []}),
    (O({"status": K("CONTESTED"), **_ask, "sides": A(O({"object": S(1, 300), "valid_from": nul(C("IsoDate")), "source_doc": SRC_DOC,
                                                        "claim_key": C("ClaimKey")}), 10, 2)}),
     {"status": "CONTESTED", **_ask_ex, "slot": "ent_courier|status|", "sides": [{"object": "at risk", "valid_from": "2026-12-01", "source_doc": DOC, "claim_key": CLM},
                                                  {"object": "on track", "valid_from": "2026-12-01", "source_doc": DOC2,
                                                   "claim_key": "clm_aaaaaaaaaaaaaaaaaaaaaaaa"}]}),
    (O({"status": K("DECOMPOSED"), **_ask, "members": A(O({"who": C("EntityId"), "qualifiers": R("Qualifiers"), "since": nul(C("IsoDate")),
                                                           "source_doc": SRC_DOC}), 50),
        "decomposed_into": A(C("SlotKey"), 50)}),
     {"status": "DECOMPOSED", **_ask_ex, "slot": "?|owns|object=ent_sync-engine", "members": [{"who": ENT_PRIYA, "qualifiers": {"region": "EU"}, "since": "2026-12-01", "source_doc": DOC}],
      "decomposed_into": ["ent_priya|owns|region=EU"]}),
    (O({"status": K("SET"), **_ask,
        "members": A(O({"who": C("EntityId"), "since": nul(C("IsoDate")), "source_doc": SRC_DOC, "qualifiers?": R("Qualifiers")}), 200),
        "removed": A(O({"who": C("EntityId"), "removed_at": nul(C("IsoDate")), "qualifiers?": R("Qualifiers")}), 200),
        "corroborated_only": A(O({"who": C("EntityId"), "mode": C("AssertionMode"), "qualifiers?": R("Qualifiers")}), 200)},
       "a set predicate (member_of, uses, owns): the live members, newest first by (since, fact id). `who` is the OPEN END of the slot: "
       "the subject of each member when the slot is `?|<predicate>|object=<id>` (who uses / owns / is in X), the OBJECT when the slot is "
       "`<subject>|<predicate>` (what S uses / owns). `removed` = members whose latest effective event is a retraction; "
       "`corroborated_only` = facts that decide nothing (hedged, conditional, restatements, unknown time)"),
     {"status": "SET", **_ask_ex, "slot": "?|member_of|object=ent_project-atlas", "members": [{"who": ENT_PRIYA, "since": "2026-12-01", "source_doc": DOC}], "removed": [],
      "corroborated_only": []}),
    (O({"status": K("ONLY_EVIDENCE"), **_ask, "evidence": A(O({"object": S(1, 300), "mode": C("AssertionMode")}), 50)}),
     {"status": "ONLY_EVIDENCE", **_ask_ex, "slot": "?|owns|object=ent_sync-engine", "evidence": [{"object": "ent_priya", "mode": "HEDGED"}]}),
    (O({"status": K("NO_EVIDENCE"), **_ask}), {"status": "NO_EVIDENCE", **_ask_ex, "slot": "ent_sync-engine|status|", "confirmed": False}),
    (O({"status": K("AMBIGUOUS_SUBJECT"), **_ask, "candidates": A(O({"entity_id": C("EntityId"), "name": nul(S(1, 200)), "type": C("EntityType"),
                                                                    "how": E("id", "name", "alias", "surface_match", "first_name", "likely_variant"),
                                                                    "score": N(0, 1), "docs": C("Count")}), 25)},
       "retr3: the subject surface names several entities; `candidates` = id, name, type, how it matched, score, and the number of documents that touch the entity, "
       "ordered by docs descending then entity id. Ask again with one entity id. No fold ran: `values` is absent"),
     {"status": "AMBIGUOUS_SUBJECT", **_ask_ex, "slot": "Marta|owns", "confirmed": False,
      "subject_resolution": {"surface": "Marta", "entity_id": None, "name": None, "how": "ambiguous"},
      "candidates": [{"entity_id": "ent_marta-venn", "name": "Marta Venn", "type": "Person", "how": "first_name", "score": 1.0, "docs": 2},
                     {"entity_id": ENT_PRIYA, "name": "Marta Quill", "type": "Person", "how": "first_name", "score": 1.0, "docs": 1}],
      "note": "'Marta' names 2 entities; ask again with one entity_id"}),
]
ASK_EXAMPLES = {e["status"]: e for _, e in ASK}
schema("AskResult", U(*[s for s, _ in ASK], desc="the fold of one slot over confirmed facts; shape depends on status"),
       ASK[0][1], [("resolved_without_why", {k: v for k, v in ASK[0][1].items() if k != "why"}),
                   ("status_unknown", {**ASK[0][1], "status": "MAYBE"}),
                   ("warning_not_soft_contested", {**ASK[0][1], "warning": {"soft_contested": False, "reason": "x", "conflicting_evidence": []}}),
                   ("ambiguous_without_candidates", {k: v for k, v in ASK_EXAMPLES["AMBIGUOUS_SUBJECT"].items() if k != "candidates"}),
                   ("subject_resolution_how_unknown", {**ASK[0][1], "subject_resolution": {"surface": "x", "entity_id": None, "name": None, "how": "vibes"}}),
                   ("related_rows_over_five", {**ASK[0][1], "related_rows": [{"kind": "fact"}] * 6}),
                   ("set_without_removed", {k: v for k, v in ASK_EXAMPLES["SET"].items() if k != "removed"}),
                   ("set_member_qualifiers_not_an_object", {**ASK_EXAMPLES["SET"], "members": [{**ASK_EXAMPLES["SET"]["members"][0], "qualifiers": "EU"}]})],
       extra_valid=[
           # ontology_version 3: `uses` and `owns` are sets, so a subject with two dependencies has two members, both current
           ("set_uses_two_current", {"status": "SET", **_ask_ex, "slot": "ent_sync-engine|uses",
                                     "members": [{"who": "ent_queue-broker", "since": "2026-12-03", "source_doc": DOC2},
                                                 {"who": "ent_object-store", "since": "2026-12-01", "source_doc": DOC}],
                                     "removed": [], "corroborated_only": []}),
           # a retraction removes ONE object; the other stays; the retraction is listed under `removed`
           ("set_uses_one_retracted", {"status": "SET", **_ask_ex, "slot": "ent_sync-engine|uses",
                                       "members": [{"who": "ent_object-store", "since": "2026-12-01", "source_doc": DOC}],
                                       "removed": [{"who": "ent_queue-broker", "removed_at": "2026-12-09"}],
                                       "corroborated_only": [{"who": "ent_object-store", "mode": "HEDGED"}]}),
           # who owns X: the open end is the subject; a qualified member carries its qualifiers
           ("set_owns_by_object_qualified", {"status": "SET", **_ask_ex, "slot": "?|owns|object=ent_sync-engine",
                                             "members": [{"who": ENT_PRIYA, "since": "2026-12-01", "source_doc": DOC, "qualifiers": {"region": "EU"}},
                                                         {"who": "ent_sam", "since": "2026-11-01", "source_doc": DOC2}],
                                             "removed": [], "corroborated_only": []}),
           # retr3: the subject given as a surface; nothing held for the slot, so search hits follow (labelled, never an answer)
           ("no_evidence_with_related_rows", {"status": "NO_EVIDENCE", **_ask_ex, "slot": "ent_priya|owns", "confirmed": False, "values": [],
                                              "subject_resolution": {"surface": "Priya Nair", "entity_id": ENT_PRIYA, "name": "Priya Nair", "how": "name"},
                                              "related_rows": [SROW], "related_rows_note": "search hits that mention the subject and the predicate word; they are NOT an answer to this slot"}),
           ("staged_only_values_with_quotes", {"status": "NO_EVIDENCE", **_ask_ex, "slot": "Lamination Bot|status", "confirmed": False,
                                               "subject_resolution": {"surface": "Lamination Bot", "entity_id": None, "name": None, "how": "as_given"},
                                               "values": [{"value": "paused", "object": "paused", "valid_from": "2026-03-16", "role": "unconfirmed", "confirmed": False,
                                                           "fact_id": FCT, "source_doc": DOC, "doc_title": "Winter menu notes", "doc_date": "2026-03-16",
                                                           "fidelity": "STT_SUMMARY", "mode": "OBSERVATION", "flags": ["unconfirmed"],
                                                           "quote": "The lamination bot is paused until April.", "quote_truncated": False, "who": "paused"}]}),
           ("set_owns_no_members", {"status": "SET", **_ask_ex, "slot": "ent_priya|owns", "members": [],
                                    "removed": [{"who": ENT_SYNC, "removed_at": "2026-12-09", "qualifiers": {"region": "EU"}}],
                                    "corroborated_only": []})],
       kind="result")

ALL_TYPES = ["Person", "Team", "Service", "Project", "Concept"]
ONTOLOGY_VERSION = 5
# 2026-12-12 (graph, version 5): four SET predicates between things, Concept endpoints allowed: replaces, part_of, depends_on (not a Person)
# and related_to (any type). No qualifiers; additive (no stored fact changes).
THING_TYPES = ["Team", "Service", "Project", "Concept"]
# 2026-12-09 (user decision, version 4, tdate2): `status` and `target_date` are RECENCY-FIRST: the later statement of a different document
# supersedes the earlier one before fidelity is consulted (docs/INTERFACE.md 3.1 / 6). A fact keeps the version it was written under; the fold
# reads it by the CURRENT rules.
RECENCY_FIRST = {"status", "target_date"}
# id -> (subject types, object types, object kind, cardinality, qualifiers). Normative: PredicateRule / ClaimSignature encode it.
# 2026-12-08 (user decision, version 2): status and target_date accept a subject of ANY entity type.
# 2026-12-09 (user decision, version 3): uses and owns are SET predicates (cardinality multi), like member_of. A fact keeps the
# ontology_version it was written under; the fold reads it by the CURRENT rules (docs/INTERFACE.md section 3.1).
ONTOLOGY = {
    "uses": (["Service", "Project", "Team"], ["Service", "Concept"], "entity", "multi", []),
    "owns": (["Person", "Team", "Service"], ["Service", "Project"], "entity", "multi", ["region"]),
    "reports_to": (["Person", "Team"], ["Person", "Team"], "entity", "single", []),
    "member_of": (["Person", "Team"], ["Project", "Team"], "entity", "multi", []),
    "status": (ALL_TYPES, [], "value", "single", []),
    "target_date": (ALL_TYPES, [], "value", "single", ["milestone"]),
    "replaces": (THING_TYPES, THING_TYPES, "entity", "multi", []),
    "part_of": (THING_TYPES, THING_TYPES, "entity", "multi", []),
    "depends_on": (THING_TYPES, THING_TYPES, "entity", "multi", []),
    "related_to": (ALL_TYPES, ALL_TYPES, "entity", "multi", []),
}


def _rule_variant(pid, subj, obj, kind, card, quals):
    return O({"id": K(pid), "subject_types": A(E(*subj), len(subj), 1, True),
              "object_types": A(E(*obj), len(obj), 0, True) if obj else A(C("EntityType"), 0),
              "object_kind": K(kind), "cardinality": K(card), "recency_first": K(pid in RECENCY_FIRST),
              "qualifiers": A(E(*quals), len(quals), 0, True) if quals else A(S(1, 50), 0)})


def _rule_example(pid):
    subj, obj, kind, card, quals = ONTOLOGY[pid]
    return {"id": pid, "subject_types": subj, "object_types": obj, "object_kind": kind, "cardinality": card, "recency_first": pid in RECENCY_FIRST,
            "qualifiers": quals}


schema("PredicateRule", U(*[_rule_variant(p, *v) for p, v in ONTOLOGY.items()],
                          desc="one predicate's type signature: which entity types may be its subject and (for entity-valued predicates) object"),
       _rule_example("status"),
       [("owns_allows_concept_subject", {**_rule_example("owns"), "subject_types": ["Person", "Team", "Service", "Concept"]}),
        ("status_with_object_types", {**_rule_example("status"), "object_types": ["Service"]}),
        ("member_of_wrong_cardinality", {**_rule_example("member_of"), "cardinality": "single"}),
        ("uses_wrong_cardinality", {**_rule_example("uses"), "cardinality": "single"}),          # ontology_version 3: a set
        ("owns_wrong_cardinality", {**_rule_example("owns"), "cardinality": "single"}),
        ("reports_to_wrong_cardinality", {**_rule_example("reports_to"), "cardinality": "multi"}),
        ("status_wrong_cardinality", {**_rule_example("status"), "cardinality": "multi"}),
        ("status_not_recency_first", {**_rule_example("status"), "recency_first": False}),                  # ontology_version 4
        ("target_date_not_recency_first", {**_rule_example("target_date"), "recency_first": False}),
        ("owns_recency_first", {**_rule_example("owns"), "recency_first": True}),
        ("recency_first_missing", {k: v for k, v in _rule_example("status").items() if k != "recency_first"}),
        ("unknown_predicate", {**_rule_example("status"), "id": "likes"})],
       extra_valid=[(p, _rule_example(p)) for p in ONTOLOGY if p != "status"], kind="result")


def _sig_variant(pid, subj, obj, kind, card, quals):
    return O({"predicate": K(pid), "subject_type": E(*subj), "object_type": E(*obj) if obj else NULL, "cardinality": K(card),
              "recency_first": K(pid in RECENCY_FIRST), "ontology_version": I(1)})


def _sig(pid, st, ot=None, version=None):
    # `cardinality` = what the fold applies NOW (current rules); `ontology_version` = the version the claim was checked under
    return {"predicate": pid, "subject_type": st, "object_type": ot, "cardinality": ONTOLOGY[pid][3] if pid in ONTOLOGY else "single",
            "recency_first": pid in RECENCY_FIRST, "ontology_version": version or ONTOLOGY_VERSION}


schema("ClaimSignature", U(*[_sig_variant(p, *v) for p, v in ONTOLOGY.items()],
                           desc="the (subject type, predicate, object type) a claim satisfied when it was confirmed; the type check as data"),
       _sig("owns", "Person", "Service"),
       [("owns_with_concept_subject", _sig("owns", "Concept", "Service")),
        ("uses_declared_single", {**_sig("uses", "Service", "Service"), "cardinality": "single"}),
        ("status_declared_multi", {**_sig("status", "Team"), "cardinality": "multi"}),
        ("status_signature_not_recency_first", {**_sig("status", "Team"), "recency_first": False}),           # ontology_version 4
        ("uses_signature_recency_first", {**_sig("uses", "Service", "Service"), "recency_first": True}),
        ("recency_first_missing", {k: v for k, v in _sig("status", "Team").items() if k != "recency_first"}),
        ("cardinality_missing", {k: v for k, v in _sig("owns", "Person", "Service").items() if k != "cardinality"}),
        ("status_with_object_type", _sig("status", "Team", "Service")),
        ("member_of_service_subject", _sig("member_of", "Service", "Team")),
        ("unknown_predicate", _sig("likes", "Team"))],
       extra_valid=[("status_on_team", _sig("status", "Team")), ("status_on_concept", _sig("status", "Concept")),
                    ("status_on_person", _sig("status", "Person")), ("target_date_on_team", _sig("target_date", "Team")),
                    ("target_date_on_concept", _sig("target_date", "Concept")), ("uses_team_service", _sig("uses", "Team", "Service")),
                    ("reports_to_person_team", _sig("reports_to", "Person", "Team")), ("member_of_person_team", _sig("member_of", "Person", "Team")),
                    ("uses_service_service", _sig("uses", "Service", "Service")),
                    # checked under ontology_version 2 (when `owns` was single-valued): still valid, now read as a set member
                    ("owns_checked_under_version_2", _sig("owns", "Person", "Service", version=2))],
       kind="result")

CAP = {"spec_version": "1.0.0-draft.1", "supported_majors": [1], "storage_schema_version": 1, "ontology_version": ONTOLOGY_VERSION,
       "operations": ["workspace.capabilities", "documents.put", "tasks.next"],
       "work_item_kinds": [{"kind": "extract_chunk", "template_id": "extract_chunk", "template_version": 1,
                           "response_schema": RSREF}],
       "predicates": [_rule_example(p) for p in ONTOLOGY],
       "limits": {"max_request_bytes": 2097152, "max_response_bytes": 4194304, "max_text_bytes": 1048576,
                  "max_lease_seconds": 3600, "max_page_size": 200},
       "backends": ["sqlite", "postgres"]}
schema("Capabilities", O({"spec_version": S(1, 40), "supported_majors": A(I(1), 10, 1, True), "storage_schema_version": I(1),
                          "ontology_version": I(1), "operations": A(C("OperationId"), 200),
                          "work_item_kinds": A(O({"kind": C("WorkItemKind"), "template_id": S(1, 100), "template_version": I(1),
                                                  "response_schema": R("ResponseSchemaRef")}), 20),
                          "predicates": A(R("PredicateRule"), 10),
                          "limits": O({"max_request_bytes": I(1), "max_response_bytes": I(1), "max_text_bytes": I(1),
                                       "max_lease_seconds": I(1), "max_page_size": I(1)}),
                          "backends": A(C("Backend"), 2, 1, True)},
                         "capability negotiation: what this server supports; clients call it first"),
       CAP, [("no_majors", {**CAP, "supported_majors": []}), ("bad_backend", {**CAP, "backends": ["oracle"]}),
             ("owns_rule_allows_concept_subject", {**CAP, "predicates": [{**_rule_example("owns"), "subject_types": ["Concept"]}]})],
       kind="result")

# ---- export framing --------------------------------------------------------------------------------------------------------------
_er = {"seq": I(1), "digest": C("Sha256")}
_er_ex = {"seq": 1, "digest": SHA}
STATS = {"documents": {"active": 12, "deleted": 1}, "chunks": 40, "entities": {"Person": 9, "Team": 2, "Service": 6, "Project": 4, "Concept": 3},
         "facts": {"confirmed": 120, "dismissed": 3}, "staged_facts": {"open": 14, "promoted": 40, "rejected": 0}, "commitments": 55,
         "clarifications_open": 7, "contested_slots": 1,
         "work_items": {"pending": 4, "blocked": 0, "leased": 1, "submitted": 80, "needs_attention": 0, "cancelled": 0, "superseded": 2},
         "decisions": 31, "audit_events": 410}
EXPORT_BODIES = [
    ("workspace", R("Workspace"), WS_OBJ), ("document", R("Document"), DOCUMENT), ("entity", R("Entity"), ENTITY),
    ("decision", R("Decision"), DECISION_EXAMPLES[0]), ("fact", R("Fact"), FACT), ("staged_fact", R("StagedFact"), STAGED),
    ("commitment", R("Commitment"), COMMIT), ("term_evidence", R("TermEvidence"), TERM),
    ("external_ref", R("ExternalRef"), SCHEMAS["ExternalRef"]["valid"]), ("audit_event", R("AuditEvent"), AUDIT)]
_variants = []
for t, ref, ex in EXPORT_BODIES:
    props = {**_er, "type": K(t), "record": ref}
    if t == "document":
        props["text"] = nul(S(0, 1048576))
    _variants.append(O(props))
EXPORT_EX = {t: {**_er_ex, "type": t, "record": ex, **({"text": "Priya now owns the sync engine."} if t == "document" else {})}
             for t, _, ex in EXPORT_BODIES}
schema("ExportRecord", U(*_variants, desc="one line of an export file (JSON Lines); import replays them in seq order"),
       EXPORT_EX["fact"], [("type_record_mismatch", {**EXPORT_EX["fact"], "type": "document"}),
                           ("digest_wrong_length", {**EXPORT_EX["fact"], "digest": "abc"})])
schema("Stats", O({"documents": O({"active": C("Count"), "deleted": C("Count")}), "chunks": C("Count"),
                   "entities": O({t: C("Count") for t in ["Person", "Team", "Service", "Project", "Concept"]}),
                   "facts": O({"confirmed": C("Count"), "dismissed": C("Count")}),
                   "staged_facts": O({"open": C("Count"), "promoted": C("Count"), "rejected": C("Count")}),
                   "commitments": C("Count"), "clarifications_open": C("Count"), "contested_slots": C("Count"),
                   "work_items": O({s: C("Count") for s in ["pending", "blocked", "leased", "submitted", "needs_attention", "cancelled", "superseded"]}),
                   "decisions": C("Count"), "audit_events": C("Count")}, "counts by object and state; cheap to compute"),
       STATS, [("unknown_entity_type", {**STATS, "entities": {**STATS["entities"], "Place": 1}})], kind="result")
