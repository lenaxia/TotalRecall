"""Operations, part 2: entities, clarifications, auto, sources, eval, audit."""
from lib import *
from defs_common import *
from defs_objects1 import *
from defs_objects2 import *
from defs_objects3 import *
from defs_objects4 import *
from defs_opslib import *
from defs_ops1 import SUBMIT_PAYLOADS  # noqa: F401

# ---- entities --------------------------------------------------------------------------------------------------------
# entity-views (docs/INTERFACE.md 9.15, decisions EV-2..EV-4): the entity page and the timeline; the page sections are optional additions
PAGE_OPTS = {"as_of?": C("IsoDate"), "include_unconfirmed?": B, "compact?": S_COMPACT,
             "doc?": C("DocSelector"), "revision?": I(1, None, "with `doc` (ONE document): what that revision (else the one current on as_of, else "
                                                               "the current one) says about the entity or text, and what the current revision says: the "
                                                               "revision page (tks.history.revision_page) instead of the entity page"),
             "limits?": O({"relations?": I(1, 200), "actions?": I(1, 200), "stale?": I(1, 200), "decisions?": I(1, 200), "risks?": I(1, 200),
                           "timeline?": I(1, 200), "documents?": I(1, 200), "related?": I(1, 200), "rows_per_doc?": I(1, 200),
                           "bytes?": I(1000, 10000000)},
                          "per-section caps of the page (defaults 10, 10, 2, 4, 4, 6, 8, 8; a surface page: documents 20, rows_per_doc 5); "
                          "the default page is cut to 18,000 bytes, explicit limits only to `bytes` when given (EV-9)")}
schema("EntitiesGetRequest", U(O({"entity_id": C("EntityId"), **PAGE_OPTS}), O({"surface": C("Surface"), **PAGE_OPTS}),
                               desc="by id, or by any registered surface form (name, alias, login, `Last, First`); the page options are optional"),
       {"entity_id": ENT_PRIYA}, [("both", {"entity_id": ENT_PRIYA, "surface": "Priya"}), ("none", {})], kind="request",
       extra_valid=[("page_options", {"surface": "Priya", "as_of": "2026-12-01", "limits": {"actions": 5}})])
PAGE_REC = O({"rec_id": S(1, 64), "kind": C("RecordKind"), "status": C("RecordStatus"), "text": C("ShortText"), "due?": nul(C("IsoDate")),
              "due_end?": nul(C("IsoDate")), "due_raw?": nul(S(1, 200)), "owner?": nul(S(1, 300)), "owner_confirmed?": nul(B), "doc_id?": S(1, 200),
              "doc_date?": nul(C("IsoDate")), "doc_title?": nul(S(1, 300)), "observed_at?": nul(S(1, 40)),
              "roles": A(E("owner", "addressee", "subject", "project", "stated_by", "mention"), 6, 1, True),
              "quote?": nul(C("Quote")), "quote_truncated?": B, "stated_by?": nul(C("Surface")), "addressee?": S(1, 68)},
             "a commitment record on the page; `roles` = how it links the entity (owner, addressee, subject, project, writer, mention). A null value and "
             "`quote_truncated: false` are left out; the title of `doc_id` is in the page's `doc_titles` (a gist row also has no doc_id: its document's)")
PAGE_VAL = O({"value?": S(1, 300), "role": C("ValueRole"), "confirmed": B, "valid_from?": nul(C("IsoDate")), "doc_id?": S(0, 200),
              "doc_date?": nul(C("IsoDate")), "doc_title?": nul(S(1, 300)), "fact_id?": nul(S(1, 64)), "mode?": nul(C("AssertionMode")),
              "quote?": nul(C("Quote")), "quote_truncated?": B, "predicate?": C("Predicate"), "weight?": N(0), "relation?": E("owns", "owned_by", "uses", "used_by",
              "member_of", "members", "reports_to", "reports", "replaces", "replaced_by", "part_of", "has_part", "depends_on", "needed_by",
              "related_to"), "other?": nul(S(1, 300)), "other_name?": nul(S(1, 300)), "subject?": nul(S(1, 300)),
              "qualifiers?": R("Qualifiers"), "flags?": A(S(1, 64), 20)},
             "a fact value on the page or the timeline (retrieve.value_entry reduced); confirmed false = a staged row; on the page a relation's "
             "`value` is its `other` and is left out, and `weight` = (1 + ln documents of the other end) x its type weight x 0.8 when staged (EV-9)")
PAGE_DOC = O({"doc_id": S(1, 200), "date": nul(C("IsoDate")), "title": nul(S(1, 300)), "kind": nul(S(1, 64)), "possible_hr": B,
              "roles": {"type": "object", "additionalProperties": C("Count"), "x-reason": "keys are link roles (owner, addressee, subject, project, stated_by, fact, mention)"},
              "score": N(0), "records": C("Count"), "gist": A(O({"rec_id": S(1, 64), "kind": C("RecordKind"), "status?": C("RecordStatus"),
                                                                 "text?": C("ShortText"), "due?": C("IsoDate"), "owner?": S(1, 300),
                                                                 "roles?": A(S(1, 32), 6), "quote?": C("Quote")}), 6),
              "gist_facts?": A(O({"fact_id?": S(1, 64), "relation?": S(1, 40), "predicate?": C("Predicate"), "value?": S(1, 300),
                                  "other?": S(1, 300), "role?": C("ValueRole"), "confirmed?": B, "quote?": C("Quote")}), 6)},
             "one document that links the entity: how strongly (score: link weights over the square root of the document's rows) and its best rows")
CO_MENTION = O({"entity_id": S(1, 68), "name": nul(S(1, 300)), "type": nul(C("EntityType")), "docs": C("Count"), "weight": N(0), "score": N(0),
                 "rank?": N(0), "newest_doc": S(1, 200), "newest_date": nul(C("IsoDate")), "doc_ids": A(S(1, 200), 5), "layer": K("co_mention"),
                 "fact": K(False)},
               "an entity named in the same documents (tks.mentions): weight = sum of the shared documents' recency (half every 90 days before "
               "the newest document), score = weight / sqrt(docs(a) * docs(b)); on the page `rank` = shared documents x type weight orders them, "
               "and an entity named in more than a third of the documents (a footer, the reader) is left out (EV-9); a suggestion, never a fact")
SURFACE_ROW = O({"kind": E("fact", "staged", "commitment"), "id": S(1, 64), "date": nul(C("IsoDate")), "confirmed": nul(B), "text?": nul(S(0, 2000)),
                 "quote": nul(C("Quote")), "quote_truncated": B, "subject?": nul(S(1, 300)), "predicate?": C("Predicate"), "object?": nul(S(1, 300)),
                 "record_kind?": C("RecordKind"), "status?": C("RecordStatus"), "due?": nul(C("IsoDate")), "owner?": nul(S(1, 300)),
                 "flags?": A(S(1, 64), 12), "variant?": S(1, 300)},
                "a row whose quote (or text, or a fact's subject / object) names the surface; `variant` = the variant form it was found through")
SURFACE_DOC = O({"doc_id": S(1, 200), "date": nul(C("IsoDate")), "title": nul(S(1, 300)), "kind": nul(S(1, 64)), "possible_hr": B,
                 "matches": C("Count"), "rows": A(SURFACE_ROW, 200), "passages?": A(S(1, 400), 2)},
                "one document of a surface page: its rows, and up to 2 sentences of its text that name the surface and are no row's quote")
PAGE_ACTIONS_STALE = O({"count": C("Count"), "rows": A(PAGE_REC, 200)},
                       "open actions due before the 14 days ending at actions_as_of, or undated and stated more than 30 days before it, newest first")
op("entities.get", "One entity with aliases, external refs and the decisions that shaped it; with the page: relations, open actions owed, decisions, "
                   "risks / blockers, the status / target_date timeline, the documents that link it and the entities named with it (related: "
                   "co-mentions, never facts), bounded, each row with its quote.", ro=True,
   req_name="EntitiesGetRequest",
   res={"entity": nul(R("Entity")), "fact_counts?": O({"as_subject": C("Count"), "as_object": C("Count")}),
        "decisions?": A(C("DecisionId"), 100),
        "resolution?": O({"surface": nul(S(0, 200)), "how": nul(S(1, 32)), "status?": S(1, 32)}), "relations?": A(PAGE_VAL, 200),
        "actions?": A(PAGE_REC, 200), "actions_possibly_stale?": PAGE_ACTIONS_STALE, "actions_as_of?": nul(C("IsoDate")),
        "decision_records?": A(PAGE_REC, 200), "risks?": A(PAGE_REC, 200), "timeline?": A(PAGE_VAL, 200),
        "documents?": A(U(PAGE_DOC, SURFACE_DOC), 200), "related?": A(CO_MENTION, 200),
        "doc_titles?": {"type": "object", "additionalProperties": S(1, 300), "x-reason": "doc id -> title of the documents the section rows cite"},
        "counts?": O({"relations?": C("Count"), "relations_confirmed?": C("Count"), "actions?": C("Count"), "actions_possibly_stale?": C("Count"),
                      "decisions?": C("Count"), "risks?": C("Count"), "timeline?": C("Count"), "documents": C("Count"), "records?": C("Count"),
                      "related?": C("Count"), "documents_literal?": C("Count"), "documents_text?": C("Count"), "rows?": C("Count"),
                      "rows_literal?": C("Count")}),
        "truncated?": A(E("relations", "actions", "decisions", "risks", "timeline", "documents", "related", "rows"), 8, 0, True),
        "budget?": O({"bytes": I(1), "cut": A(S(1, 64), 100)}), "as_of?": C("IsoDate"),
        # the surface page (EV-10): `page` surface, `entity` null
        "page?": K("surface"), "surface?": S(1, 200),
        "variants?": A(O({"form": S(1, 300), "entity_id": S(1, 68), "how": K("likely_variant"), "reasons": A(S(1, 300), 10)}), 20),
        "candidates?": A(O({"entity_id": S(1, 68), "name": nul(S(1, 300)), "type": nul(C("EntityType")), "how": S(1, 32), "score": N(0),
                            "docs": C("Count")}), 20),
        "suggest?": O({"operation": K("poc.resolve_clarification"), "args": O({"surface": S(1, 200), "action": S(1, 300)}), "cli": S(1, 500),
                       "why": S(1, 500)})},
   res_ex={"entity": ENTITY, "fact_counts": {"as_subject": 2, "as_object": 5}, "decisions": [DEC]}, errors=["NOT_FOUND"])
op("entities.search", "Find entities by text (id, name, alias, first name, matcher variants).", ro=True,
   req={"text": S(1, 200), "types?": A(C("EntityType"), 5, 1, True), "limit?": I(1, 50), "include_weak?": B},
   req_ex={"text": "Priya", "types": ["Person"]},
   res={"matches": A(R("QueryEntity"), 50), "query?": S(1, 200)}, res_ex={"matches": [QENT]})
# ---- change over time (docs/HISTORY.md, decisions T-1..T-8) ------------------------------------------------------------
HV = S(1, 600)
HIST_STMT = O({"value": HV, "name?": S(1, 300), "values?": A(HV, 20), "valid_from": nul(C("IsoDate")), "stated_on": nul(C("IsoDate")), "doc_id": S(0, 200),
               "doc_title?": nul(S(1, 300)), "role": nul(E("initial", "change", "restated", "restated_old", "evidence")), "fact_id": S(1, 64),
               "confirmed": B, "revision?": I(1), "withdrawn_in_revision?": I(1), "quote?": nul(C("Quote")), "mode?": C("AssertionMode")},
              "one statement of a slot value: the document (revision) and day it was stated in, its role in the history")
HIST_EPISODE = O({"value": HV, "name?": S(1, 300), "since": nul(C("IsoDate")), "until?": nul(C("IsoDate")), "stated_in": HIST_STMT, "restated": C("Count"),
                  "restated_in": A(HIST_STMT, 20), "stale_restatements?": A(HIST_STMT, 20),
                  "superseded_by?": O({"value": HV, "name?": S(1, 300), "on": nul(C("IsoDate")), "doc_id": S(0, 200), "fact_id": S(1, 64)}),
                  "contested?": B, "contested_by?": A(HIST_STMT, 3), "mixed?": A(S(1, 300), 20)},
                 "one value of a slot over time: where it was first stated, its restatements, stale restatements of an older value made while it held, "
                 "the statement that superseded it, and whether a contradiction was left unanswered (`mixed`: one document gave these values of one "
                 "item and nothing says which replaced which)")
HIST_CURRENT = O({"value": HV, "name?": S(1, 300), "since": nul(C("IsoDate")), "doc_id": S(0, 200), "quote": nul(C("Quote")), "last_stated": nul(C("IsoDate")),
                  "last_doc_id": S(0, 200), "state": E("settled", "contested"), "contested_by?": A(HIST_STMT, 3), "mixed?": A(S(1, 300), 20),
                  "item?": S(1, 300)},
                 "the value that holds (on as_of): since when, where it was set, when it was last stated; `item` when the only value is of a part "
                 "of the subject")
HIST_ITEM = O({"item": S(1, 300), "rule": nul(E("Q", "S1", "S2", "S3", "S4", "L")), "current": nul(HIST_CURRENT), "changes": C("Count"),
               "episodes": A(HIST_EPISODE, 5), "evidence?": A(HIST_STMT, 1)},
              "the history of one item of the slot that is not the subject itself (tks.items: a stored milestone Q, a part S1, the start S2, a "
              "phase label S3, owner-for S4, a section of the document L): its values never count as changes of the subject")
HIST_CHANGE = O({"subject": S(1, 300), "subject_name": nul(S(1, 300)), "old": HV, "new": HV, "old_name?": S(1, 300), "new_name?": S(1, 300),
                 "changed_on": nul(C("IsoDate")), "stated_on": nul(C("IsoDate")), "doc_id": S(0, 200), "doc_title": nul(S(1, 300)), "quote": nul(C("Quote")),
                 "fact_id": S(1, 64), "old_since": nul(C("IsoDate")), "confirmed": B, "delta_days?": nul(I()), "revision?": I(1), "contested?": B,
                 "item?": S(1, 300)},
                "one change of a slot value: old value, new value, the delta in days (target_date) and the statement that made it")
DEC_LINK = O({"rec_id": S(1, 64), "text": nul(S(1, 1000)), "on?": nul(C("IsoDate")), "doc_id?": S(0, 200), "basis": E("cue", "revision"), "cue?": S(1, 80),
              "quote?": nul(C("Quote"))}, "a supersession link: cue = the later record's text says it reverses / replaces the earlier one on the same "
                                         "topic; revision = an in-place edit of the document replaced the earlier record by one on the same topic")
HIST_DECISION = O({"rec_id": S(1, 64), "text": nul(S(1, 1000)), "status": nul(S(1, 32)), "stated_on": nul(C("IsoDate")), "doc_id": S(0, 200),
                   "doc_title": nul(S(1, 300)), "quote": nul(C("Quote")), "subject": nul(S(1, 300)), "revision?": I(1), "withdrawn_in_revision?": I(1),
                   "state": E("active", "superseded"), "superseded_by?": DEC_LINK, "supersedes?": A(DEC_LINK, 5)}, "a decision record with its links")
HIST_SUBJECT = O({"entity_id": nul(S(1, 68)), "name": nul(S(1, 300)), "surface?": nul(S(1, 200))})
HIST_REV_META = O({"doc_id": S(1, 200), "revision": I(1), "current_revision": I(1), "revision_date": nul(C("IsoDate"))})
TL_EP = O({"value": HV, "name?": S(1, 300), "since": nul(C("IsoDate")), "until": nul(C("IsoDate")), "doc_id": S(0, 200), "quote": nul(C("Quote")),
           "restated": C("Count"), "contested?": B, "stale_restatements?": C("Count"), "revision?": I(1)})
TL_SLOT = O({"current": nul(HIST_CURRENT), "changes": C("Count"), "episodes": A(TL_EP, 50), "truncated": B})
TL_DEC = O({"rec_id": S(1, 64), "text?": S(1, 1000), "stated_on?": C("IsoDate"), "doc_id?": S(0, 200), "state?": E("active", "superseded"),
            "superseded_by?": DEC_LINK, "supersedes?": A(DEC_LINK, 5), "revision?": I(1)})
TIMELINE_HISTORY = O({"target_date?": TL_SLOT, "status?": TL_SLOT, "owner?": TL_SLOT,
                      "decisions?": O({"total": C("Count"), "superseded": C("Count"), "rows": A(TL_DEC, 50), "truncated": B})},
                     "the slot histories (target_date, status, owner) and decision chains of the entity (tks.entity_view.timeline_history)")
schema("FactsHistoryResult", U(
    O({"view": K("slot"), "subject": HIST_SUBJECT, "predicate": S(1, 64), "as_of": nul(C("IsoDate")), "current": nul(HIST_CURRENT), "episodes": A(HIST_EPISODE, 500),
       "announced?": A(HIST_STMT, 10), "doc_scope?": nul(HIST_REV_META), "item?": O({"label": S(1, 300), "rule": nul(S(1, 4))}),
       "items?": A(HIST_ITEM, 10), "items_truncated?": B,
       "counts": O({"statements": C("Count"), "changes": C("Count"), "restated": C("Count"), "restated_old": C("Count"), "evidence": C("Count"),
                    "unconfirmed": C("Count"), "contested": C("Count"), "items?": C("Count")}), "total": C("Count"), "offset": C("Count"), "truncated": B},
      "view slot: every value of one slot, newest first; the values of other items of the subject (a part, a phase, a section) in `items`"),
    O({"view": E("slips", "owners"), "predicate": S(1, 64), "subject": nul(HIST_SUBJECT), "since": nul(C("IsoDate")),
       "until": nul(C("IsoDate")), "as_of": nul(C("IsoDate")), "changes": A(HIST_CHANGE, 500), "total": C("Count"), "offset": C("Count"), "truncated": B,
       "counts": O({"subjects": C("Count"), "later?": C("Count"), "earlier?": C("Count"), "days_total?": C("Count")})},
      "views slips / owners: every change in the window, oldest first"),
    O({"view": K("decisions"), "subject": nul(HIST_SUBJECT), "as_of": nul(C("IsoDate")), "decisions": A(HIST_DECISION, 500), "total": C("Count"),
       "offset": C("Count"), "truncated": B, "counts": O({"superseded": C("Count")})}, "view decisions: decision records newest first"),
    desc="facts.history: one shape per view"),
    {"view": "slot", "subject": {"entity_id": "ent_dxb90", "name": "QZB90", "surface": None}, "predicate": "target_date", "as_of": None,
     "current": {"value": "2027-07-30", "since": "2026-12-07", "doc_id": "d3", "quote": "QZB90 now lands on July 30.", "last_stated": "2026-12-07",
                 "last_doc_id": "d3", "state": "settled"}, "episodes": [],
     "counts": {"statements": 3, "changes": 2, "restated": 0, "restated_old": 0, "evidence": 0, "unconfirmed": 0, "contested": 0},
     "total": 3, "offset": 0, "truncated": False}, kind="result")
op("facts.history", "Change over time. view slot: every value of one slot (target_date, status, owner, any predicate) in order, where and "
                    "when stated, what superseded it, restatements (stale ones are no change), contested values. slips / owners: every "
                    "target-date / owner change in a window with old, new, delta in days and source. decisions: records with supersession "
                    "links. as_of: only what was known then; doc + revision: what that revision stated.", ro=True,
   req={"view?": E("slot", "slips", "owners", "decisions"), "text?": S(1, 200), "predicate?": S(1, 64), "as_of?": C("IsoDate"), "since?": C("IsoDate"),
        "until?": C("IsoDate"), "doc?": C("DocSelector"), "revision?": I(1), "only_changed?": B, "include_unconfirmed?": B,
        "limit?": I(1, 500), "offset?": C("Count")},
   req_ex={"view": "slot", "text": "QZB90", "predicate": "target_date"}, res_name="FactsHistoryResult", max_result_chars=200000)
op("facts.timeline", "How a thing changed: every status / target_date value of a surface or entity (with its fold role) and the records that "
                     "mention it, grouped by document in date order; a record whose due date a later document restates is marked superseded.", ro=True,
   req={"text": S(1, 200), "docs?": I(1, 50), "per_doc?": I(1, 20), "include_unconfirmed?": B, "since?": C("IsoDate"), "until?": C("IsoDate"),
        "compact?": S_COMPACT, "as_of?": C("IsoDate"), "history?": B},
   req_ex={"text": "QZB90", "docs": 10},
   res={"query": S(1, 200), "entity": nul(O({"entity_id": S(1, 68), "name": nul(S(1, 200))})), "headline": nul(S(1, 400)),
        "values": A(PAGE_VAL, 400),
        "documents": A(O({"doc_id": S(1, 200), "date": nul(C("IsoDate")), "title": nul(S(1, 300)), "kind": nul(S(1, 64)), "values": A(PAGE_VAL, 100),
                          "records": A(O({"rec_id": S(1, 64), "kind": nul(C("RecordKind")), "status": nul(C("RecordStatus")), "text": nul(C("ShortText")),
                                          "due": nul(C("IsoDate")), "owner": nul(S(1, 300)), "quote": nul(C("Quote")), "quote_truncated": B,
                                          "superseded_by?": S(1, 200)}), 20),
                          "records_total": C("Count")}), 50),
        "counts": O({"documents": C("Count"), "values": C("Count"), "records": C("Count")}), "truncated": B,
        "as_of?": C("IsoDate"), "history?": TIMELINE_HISTORY},
   res_ex={"query": "QZB90", "entity": None, "headline": "3 target_date values; newest 2027-07-30 (d3 2026-12-07, unconfirmed)", "values": [],
           "documents": [], "counts": {"documents": 3, "values": 3, "records": 12}, "truncated": False})
# ---- graph (docs/INTERFACE.md 9.16, decisions G-1..G-4): computed from the folds at query time, never stored ----------------------
GRAPH_NODE = O({"entity_id": S(1, 68), "name": S(1, 300), "type": nul(C("EntityType")), "distance?": I(0, 10)}, "an entity of the graph")
GRAPH_EVIDENCE = O({"quote": nul(C("Quote")), "doc_id": nul(S(1, 200)), "doc_date": nul(C("IsoDate")), "doc_title?": nul(S(1, 300)),
                    "fact_id": nul(S(1, 64)), "mode": nul(C("AssertionMode")), "possible_hr?": B, "quote_withheld?": K("possible_hr")},
                   "the statement behind an edge; export leaves out the quote of a possible_hr document (quote null, quote_withheld)")
GRAPH_RESOLUTION = O({"surface": S(1, 200), "entity_id": S(1, 68), "name": nul(S(1, 300)), "how": K("likely_variant"), "reasons": A(S(1, 300), 10)},
                     "an endpoint text that names no entity, read as the entity it most likely means (EV-11: a likely variant of the matcher, or a "
                     "transcript variant that sounds like an established entity's name, such as Sink for Sync)")
EDGE_KIND = E("uses", "owns", "reports_to", "member_of", "replaces", "part_of", "depends_on", "related_to", "co_mention")
GRAPH_EDGE = O({"source": S(1, 68), "target": S(1, 68), "predicate": EDGE_KIND, "confirmed": B,
                "status": E("confirmed", "contested", "staged", "co_mention"), "layer": E("fact", "co_mention"), "evidence": A(GRAPH_EVIDENCE, 3),
                "evidence_count?": C("Count"), "flags?": A(S(1, 64), 10), "source_name?": S(1, 300), "target_name?": S(1, 300),
                "direction?": E("forward", "inverse"), "relation?": S(1, 40), "fact?": K(False), "weight?": N(0), "score?": N(0), "docs?": C("Count"),
                "doc_ids?": A(S(1, 200), 5), "step_from?": S(1, 68), "step_to?": S(1, 68), "text?": S(1, 700)},
               "one edge: subject -> object of a live fact (confirmed / contested), an open staged fact with both ends resolved (staged, "
               "confirmed false), or a co-mention (layer co_mention, fact false: a suggestion, never a relation)")
GRAPH_COUNTS = O({"nodes": C("Count"), "edges": C("Count"), "confirmed": C("Count"), "staged": C("Count"), "co_mentions": C("Count"),
                  "quotes_withheld?": C("Count")})
EDGE_EX = {"source": "ent_queue-broker", "target": ENT_SYNC, "predicate": "replaces", "confirmed": True, "status": "confirmed", "layer": "fact",
           "evidence": [{"quote": "The queue broker replaces the sync engine.", "doc_id": "d1", "doc_date": "2026-12-01", "fact_id": "f1",
                         "mode": "OBSERVATION"}]}
op("graph.neighbourhood", "The entities within `depth` hops of an entity and the edges that reach them, computed from the folds (live set members, "
                          "slot winners), staged edges with both ends resolved (include_staged) and, from the entity itself, co-mentions "
                          "(mentions: never facts). `kinds` filters by predicate, inverse name (used_by, replaced_by, ...) or co_mention.", ro=True,
   req={"entity": S(1, 200), "depth?": I(1, 4), "kinds?": A(S(1, 40), 20, 1, True), "include_staged?": B, "mentions?": B, "as_of?": C("IsoDate"),
        "max_nodes?": I(1, 500)},
   req_ex={"entity": "sync engine", "depth": 1},
   res={"entity": GRAPH_NODE, "depth": I(1, 4), "nodes": A(GRAPH_NODE, 500), "edges": A(GRAPH_EDGE, 1000), "counts": GRAPH_COUNTS, "truncated": B,
        "as_of?": C("IsoDate"), "resolution?": A(GRAPH_RESOLUTION, 2)},
   res_ex={"entity": {"entity_id": ENT_SYNC, "name": "Sync Engine", "type": "Service"}, "depth": 1,
           "nodes": [{"entity_id": ENT_SYNC, "name": "Sync Engine", "type": "Service", "distance": 0}], "edges": [],
           "counts": {"nodes": 1, "edges": 0, "confirmed": 0, "staged": 0, "co_mentions": 0}, "truncated": False}, errors=["NOT_FOUND"])
PATH_HOP = GRAPH_EDGE
op("graph.path", "How two entities are related: up to k shortest paths of at most max_hops, over confirmed edges first, then staged ones, then "
                 "(mentions) co-mentions; `tier` names the edges that found it. NO_PATH is a status, not an error.", ro=True,
   req={"source": S(1, 200), "target": S(1, 200), "max_hops?": I(1, 6), "include_staged?": B, "mentions?": B, "k?": I(1, 10), "as_of?": C("IsoDate")},
   req_ex={"source": "Priya", "target": "sync engine", "max_hops": 3},
   res={"source": GRAPH_NODE, "target": GRAPH_NODE, "max_hops": I(1, 6), "status": E("FOUND", "NO_PATH"),
        "tier": nul(E("confirmed", "staged", "co_mention")),
        "paths": A(O({"hops": A(PATH_HOP, 6, 1), "length": I(1, 6), "confirmed": B}), 10), "as_of?": C("IsoDate"),
        "resolution?": A(GRAPH_RESOLUTION, 2)},
   res_ex={"source": {"entity_id": ENT_PRIYA, "name": "Priya Nair", "type": "Person"}, "target": {"entity_id": ENT_SYNC, "name": "Sync Engine", "type": "Service"},
           "max_hops": 3, "status": "FOUND", "tier": "confirmed",
           "paths": [{"hops": [{**EDGE_EX, "source": ENT_PRIYA, "predicate": "owns", "step_from": ENT_PRIYA, "step_to": ENT_SYNC, "direction": "forward",
                                "relation": "owns", "text": "Priya Nair owns Sync Engine"}], "length": 1, "confirmed": True}]},
   errors=["NOT_FOUND"])
op("graph.export", "The whole graph for a viewer: JSON nodes and edges (format json) or a GraphML document (format graphml). The quotes of "
                   "possible_hr documents are left out (quote null, quote_withheld).", ro=True,
   req={"format?": E("json", "graphml"), "include_staged?": B, "mentions?": B, "as_of?": C("IsoDate")}, req_ex={"format": "json"},
   res={"format": E("json", "graphml"), "nodes?": A(GRAPH_NODE, 100000), "edges?": A(GRAPH_EDGE, 1000000), "counts?": GRAPH_COUNTS,
        "graphml?": S(1, 200000000)},
   res_ex={"format": "json", "nodes": [{"entity_id": ENT_SYNC, "name": "Sync Engine", "type": "Service"}], "edges": [],
           "counts": {"nodes": 1, "edges": 0, "confirmed": 0, "staged": 0, "co_mentions": 0, "quotes_withheld": 0}}, max_result_chars=200000000)
op("entities.create", "Create an entity (a Decision of action new_entity). The slug becomes ent_<slug>; omitted slug is derived from the name.",
   req={"name": S(1, 200), "type": C("EntityType"), "slug?": C("Slug"), "aliases?": A(C("Surface"), 100, 0, True), "definition?": S(1, 1000),
        "external_refs?": A(O({"source": C("Slug"), "ext_id": S(1, 200), "url?": S(1, 2000, None, "uri"), "name?": S(1, 300)}), 20)},
   req_ex={"name": "Project Hydra", "type": "Project", "slug": "project-hydra", "aliases": ["Hydra"]},
   res={"entity": R("Entity"), "decision": R("Decision")},
   res_ex={"entity": {**ENTITY, "entity_id": "ent_project-hydra", "type": "Project", "name": "Project Hydra", "aliases": ["Hydra"],
                      "external_refs": []}, "decision": DECISION_EXAMPLES[1]}, errors=["ENTITY_EXISTS", "SLUG_TAKEN"])
op("entities.alias", "Add a surface form to an entity (Decision alias). Staged facts that now resolve are promoted by the core.",
   req={"entity_id": C("EntityId"), "alias": C("Surface")}, req_ex={"entity_id": ENT_SYNC, "alias": "Sink Enjin"},
   res={"entity": R("Entity"), "alias": R("Alias"), "decision": R("Decision"), "facts_promoted": C("Count")},
   res_ex={"entity": ENTITY, "alias": {"entity_id": ENT_SYNC, "alias": "Sink Enjin", "decision_id": DEC, "created_at": T0},
           "decision": DECISION_EXAMPLES[0], "facts_promoted": 2}, errors=["NOT_FOUND", "DECISION_CONFLICT"])
op("entities.retype", "Change an entity's type (Decision retype); staged type-conflict facts that now validate are promoted.",
   req={"entity_id": C("EntityId"), "new_type": C("EntityType")}, req_ex={"entity_id": ENT_TEAM, "new_type": "Team"},
   res={"entity": R("Entity"), "decision": R("Decision"), "facts_promoted": C("Count")},
   res_ex={"entity": {**ENTITY, "entity_id": ENT_TEAM, "type": "Team", "name": "Platform Team"}, "decision": DECISION_EXAMPLES[4],
           "facts_promoted": 3}, errors=["NOT_FOUND"])
op("entities.merge_suggest", "Pairs of entities that may be the same thing. Suggestions only; merging is a clarification decision.", ro=True,
   req={"entity_id?": C("EntityId"), "min_score?": C("Confidence"), "limit?": I(1, 100)}, req_ex={"min_score": 0.8, "limit": 20},
   res={"suggestions": A(O({"a": R("EntitySummary"), "b": R("EntitySummary"), "score": C("Confidence"), "band": C("Band"),
                            "reasons": A(S(1, 200), 10)}), 100)},
   res_ex={"suggestions": [{"a": {"entity_id": ENT_SYNC, "type": "Service", "name": "Sync Engine", "definition": None},
                            "b": {"entity_id": "ent_sync-enjin", "type": "Service", "name": "Sync Enjin", "definition": None},
                            "score": 0.92, "band": "likely_variant", "reasons": ["one token differs by 1 character"]}]},
   errors=["NOT_FOUND"])

# ---- registry corrections (refactor-b, docs/DECISIONS.md RE-1..RE-6): split, alias removal, undo by event id, the event list ----------
EVIDENCE_ITEM = O({"doc": S(1, 200), "quote": C("Quote")}, "where the conflation shows")
REG_EVENT = O({"event_id": C("RegistryEventId"), "line": I(1), "status": S(1, 40), "entity_id": nul(S(1, 300)), "surface": nul(S(0, 300)),
               "actor": nul(S(1, 128)), "decided_at": nul(S(1, 40)), "reverted": B,
               "event": {"type": "object", "x-reason": "the event as written in the registry log (its keys depend on status)"}},
              "one registry-log event; reverted = a later revert event names it (the replay skips it)")
UNDONE = {"undone": S(1, 40), "event_id": C("RegistryEventId"), "revert_id?": nul(C("RegistryEventId")), "rebind_needed?": B,
          "message?": S(1, 500), "audit_id?": S(1, 80)}
op("entities.split", "Split a conflated entity in two: create new_entity_id and move the named aliases to it (flagged, reversible: registry.undo). "
                     "Commitment and staged rows whose written surface is a moved alias are rebound at once; confirmed facts follow on the "
                     "next replay of the stored answers.",
   req={"entity_id": C("EntityId"), "new_entity_id": C("EntityId"), "name": S(1, 200), "type": C("EntityType"),
        "aliases": A(C("Surface"), 50, 1, True), "reason": S(1, 1000), "evidence?": A(EVIDENCE_ITEM, 20), "dry_run?": B,
        "allow_unspecific?": B},
   req_ex={"entity_id": ENT_ATLAS, "new_entity_id": "ent_atlas-api", "name": "Atlas API", "type": "Service", "aliases": ["Atlas API"],
           "reason": "the project and the service it changes are two things"},
   res={"split_id?": S(1, 80), "event?": {"type": "object", "x-reason": "the registry-log event as written (tks.split)"}, "moved": A(C("Surface"), 50), "missing?": A(C("Surface"), 50),
        "created?": B, "rebound": O({"commitments": C("Count"), "staged": C("Count")}), "rebind_needed?": B, "note?": S(1, 1000), "dry_run?": B},
   res_ex={"split_id": "split-0a1b2c3d4e5f60718293a4b5", "moved": ["Atlas API"], "rebound": {"commitments": 2, "staged": 0},
           "rebind_needed": True},
   errors=["NOT_FOUND", "ENTITY_EXISTS", "INVALID_REQUEST"], stability="provisional")
op("entities.alias_remove", "Take aliases off an entity (registry event alias_remove; flagged, reversible: registry.undo). Commitment and "
                            "staged rows bound only through one of them are unbound.",
   req={"entity_id": C("EntityId"), "aliases": A(C("Surface"), 50, 1, True), "reason": S(1, 1000), "dry_run?": B},
   req_ex={"entity_id": ENT_SYNC, "aliases": ["Sync"], "reason": "a single common word"},
   res={"removal_id?": S(1, 80), "event?": {"type": "object", "x-reason": "the registry-log event as written (tks.alias_guard)"}, "removed": A(C("Surface"), 50), "missing": A(C("Surface"), 50),
        "unbound": O({"commitments": A(A(S(1, 80), 2, 2), 1000), "staged": A(A(S(1, 80), 2, 2), 1000)}), "dry_run?": B},
   res_ex={"removal_id": "alias_remove-0a1b2c3d4e5f60718293a4b5", "removed": ["Sync"], "missing": [], "unbound": {"commitments": [], "staged": []}},
   errors=["NOT_FOUND", "INVALID_REQUEST"], stability="provisional")
op("registry.undo", "Undo one registry event by its id. The log is append-only: a revert event is appended and the replay skips the event. "
                    "Refused (UNDO_BLOCKED) while a later live event depends on it (undo that one first).",
   req={"event_id": C("RegistryEventId"), "force?": B}, req_ex={"event_id": "rev-0a1b2c3d4e5f60718293a4b5"},
   res=dict(UNDONE), res_ex={"undone": "split", "event_id": "rev-0a1b2c3d4e5f60718293a4b5", "revert_id": "rev-1a2b3c4d5e6f708192a3b4c5"},
   errors=["NOT_FOUND", "UNDO_BLOCKED", "UNSUPPORTED"], destructive=True, stability="provisional")
op("registry.events", "The registry-log events, newest first, with the ids registry.undo takes.", ro=True,
   req={"status?": S(1, 40), "entity_id?": C("EntityId"), "include_reverted?": B, "limit?": I(1, 200), "offset?": I(0)},
   req_ex={"status": "split", "limit": 20},
   res={"events": A(REG_EVENT, 200), "total": C("Count"), "next_offset": nul(I(0))},
   res_ex={"events": [], "total": 0, "next_offset": None}, stability="provisional")

# ---- clarifications ----------------------------------------------------------------------------------------------------
op("clarifications.queue", "The single inbox: clarification groups, contested slots, type conflicts, auto decisions to review, stale decisions.",
   ro=True, req={"kind?": C("GroupKind"), "review_kinds?": A(C("ReviewKind"), 6, 1, True), "min_docs?": I(1, 100),
                 "include_generic?": B, "limit?": C("Limit"), "cursor?": C("Cursor")},
   req_ex={"kind": "person", "limit": 20},
   res={"items": A(R("ReviewQueueItem"), 200), "next_cursor": nul(C("Cursor")),
        "totals": O({"clarification_groups": C("Count"), "contested_slots": C("Count"), "type_conflicts": C("Count"),
                     "auto_review": C("Count"), "stale_decisions": C("Count"), "held_facts": C("Count")})},
   res_ex={"items": [REVIEW_EXAMPLES[0]], "next_cursor": None,
           "totals": {"clarification_groups": 1, "contested_slots": 0, "type_conflicts": 0, "auto_review": 0, "stale_decisions": 0, "held_facts": 0}},
   max_result_chars=120000)
GA = [O({"action": K("alias"), "entity_id": C("EntityId")}),
      O({"action": K("new_entity"), "entity_type": C("EntityType"), "slug?": C("Slug"), "name?": S(1, 200), "definition?": S(1, 1000)}),
      O({"action": K("noise")}), O({"action": K("merge")}), O({"action": K("skip")})]
GA_EX = [{"action": "alias", "entity_id": ENT_SYNC}, {"action": "new_entity", "entity_type": "Project", "slug": "project-hydra"},
         {"action": "noise"}, {"action": "merge"}, {"action": "skip"}]
schema("GroupAnswer", U(*GA, desc="one decision applied to a whole clarification group"), GA_EX[0],
       [("alias_without_entity", {"action": "alias"}), ("unknown_action", {"action": "adopt"})], kind="request")
op("clarifications.answer", "Apply one answer to a whole group. basis says who stands behind it; policy agent_answers decides what an "
   "agent_suggestion does (queue, apply, or reject).",
   req={"group_id": C("ClarificationGroupId"), "answer": R("GroupAnswer"),
        "basis": E("human_stated", "source_record", "agent_suggestion"), "note?": S(1, 500)},
   req_ex={"group_id": CLG, "answer": GA_EX[0], "basis": "human_stated"},
   res={"decision": nul(R("Decision")), "applied": B, "queued_for_human": B, "effects": R("DecisionEffects")},
   res_ex={"decision": DECISION_EXAMPLES[0], "applied": True, "queued_for_human": False, "effects": EFFECTS},
   errors=["NOT_FOUND", "DECISION_CONFLICT", "AGENT_ANSWER_REJECTED", "ENTITY_EXISTS"])
schema("ClarificationsUndoRequest",
       U(O({"decision_id": C("DecisionId"), "idempotency_key": C("IdempotencyKey"), "actor?": R("ActorRef")}),
         O({"last": I(1, 20), "idempotency_key": C("IdempotencyKey"), "actor?": R("ActorRef")}), desc="one decision, or the last N"),
       {"decision_id": DEC, "idempotency_key": IDEM}, [("both", {"decision_id": DEC, "last": 1, "idempotency_key": IDEM})], kind="request")
op("clarifications.undo", "Revert decisions (aliases, created entities, promotions, bound owners). Refuses when later work depends on one.",
   req_name="ClarificationsUndoRequest",
   res={"reverted": A(R("Decision"), 20), "entities_removed": A(C("EntityId"), 100), "facts_demoted": C("Count")},
   res_ex={"reverted": [{**DECISION_EXAMPLES[8]}], "entities_removed": [], "facts_demoted": 0},
   errors=["NOT_FOUND", "UNDO_BLOCKED", "ALREADY_REVERTED"], destructive=True)
op("clarifications.stats", "What answering the first 20/50/100 groups (or all groups of a kind) unblocks.", ro=True,
   req={"by_kind?": B, "tops?": A(I(1, 1000), 5, 1, True)}, req_ex={"by_kind": True, "tops": [20, 50, 100]},
   res={"open_groups": C("Count"),
        "payoff": A(O({"top": I(1), "facts_unblocked": C("Count"), "commitments_unblocked": C("Count")}), 5),
        "by_kind": nul(A(O({"kind": C("GroupKind"), "groups": C("Count"), "facts_unblocked": C("Count"),
                            "top20_facts_unblocked": C("Count")}), 10))},
   res_ex={"open_groups": 120, "payoff": [{"top": 20, "facts_unblocked": 140, "commitments_unblocked": 30}],
           "by_kind": [{"kind": "person", "groups": 40, "facts_unblocked": 90, "top20_facts_unblocked": 60}]})
op("clarifications.enrich", "Ask the configured sources about groups: queues lookup work items (or serves cached answers). No I/O here.",
   req={"group_ids?": A(C("ClarificationGroupId"), 200, 1, True), "limit?": I(1, 200), "allow_cached?": B}, req_ex={"limit": 50},
   res={"work_item_ids": A(C("WorkItemId"), 500), "served_from_cache": C("Count"), "blocked_by_privacy": C("Count"),
        "no_source": C("Count")},
   res_ex={"work_item_ids": [WI], "served_from_cache": 2, "blocked_by_privacy": 1, "no_source": 0}, errors=["NOT_FOUND"])
op("clarifications.stale", "Decisions and pre-filled suggestions that later evidence or registry changes made out of date.", ro=True,
   req={"limit?": C("Limit"), "cursor?": C("Cursor")}, req_ex={"limit": 20},
   res={"items": A(R("ReviewQueueItem"), 200), "next_cursor": nul(C("Cursor"))},
   res_ex={"items": [REVIEW_EXAMPLES[4]], "next_cursor": None})

# ---- question packs (Level 2 `review-pack`; added 2026-12-09, level2): ask many groups at once, apply the answers --------------------------
PACK_Q = {"id": "c0", "text": "Sink Enjin (Service, 1 doc(s)). Answering promotes ~1 fact(s).",
          "choices": ["Alias of Sync Engine (0.90)", "New Service", "Noise / ignore", "Skip"]}
schema("PackQuestion", O({"id": S(1, 20), "text": S(1, 4000), "choices": A(S(1, 300), 20, 1), "kind?": E("entity", "commitment"),
                          "payoff?": N(0), "quote?": nul(S(1, 400)),
                          "keys?": O({"a?": S(1, 300), "r?": S(1, 300), "e?": S(1, 300), "s?": S(1, 300), "h?": S(1, 300)}),
                          "effect?": O({"settles": I(0, 100000), "changes": I(0, 100000), "tier?": I(0, 9),
                                        "by?": O({"asks?": I(0, 100000), "slot?": I(0, 100000), "owner?": I(0, 100000), "page?": I(0, 100000),
                                                  "query?": I(0, 100000)}),
                                        "confirms?": I(0, 100000), "held?": I(0, 100000),
                                        "held_by?": O({k + "?": I(0, 100000) for k in ("stale_plan", "predicate", "date_clause", "item", "mixed",
                                                                                       "restates", "task_phrase")})}),
                          "held_facts?": A(O({"fact_id": S(1, 64), "subject": nul(S(1, 400)), "predicate": S(1, 40), "object": nul(S(1, 400)),
                                              "reason": S(1, 600), "quote": nul(S(1, 400))}), 10)},
                         "one question of a question pack: the group in words and the answers on offer; the merged daily review (kind all) adds "
                         "the kind, the payoff, the source quote, one key per answer (a accept, r reject, e edit as free text, s skip) and the "
                         "effect of the accept answer (review-bound RB-5: the items it settles, the answers it changes by surface: the reader's "
                         "asks, current slot values, owners, entity pages, logged queries; tier 0 = the reader's asks, 1 = current slot values, 2 = the rest). "
                         "A group question with a proposal also says what accepting does to its staged facts (promote-gate PG-3): confirms, held and "
                         "held_by (the promotion gate's check per held fact), held_facts (the first ten, with reason and quote) and the key h that "
                         "shows them (h is not an answer)"),
       PACK_Q, [("no_choices", {**PACK_Q, "choices": []}), ("missing_text", {"id": "c0", "choices": ["Skip"]})])
PACK_ENTRY = {"id": "c0", "members": ["Sink Enjin"], "head": "Sink Enjin", "type_guess": "Service",
              "choices": [{"label": "Alias of Sync Engine (0.90)", "answer": "alias:ent_sync-engine"}, {"label": "Skip", "answer": "skip"}]}
schema("PackIndexEntry", O({"id": S(1, 20), "members": A(C("Surface"), 100, 1, True), "head": nul(C("Surface")), "type_guess": nul(S(1, 30)),
                            "choices": A(O({"label": S(1, 300), "answer": S(1, 400)}), 20, 1)},
                           "how the answers of one pack question become decisions: the group's surfaces and, per choice label, the answer string"),
       PACK_ENTRY, [("no_members", {**PACK_ENTRY, "members": []}), ("choice_without_answer", {**PACK_ENTRY, "choices": [{"label": "Skip"}]})])
op("clarifications.pack", "The top groups as plain questions with a closed list of answers, plus the index that maps the answers back "
   "(the `clarify pack` loop: any person or agent can answer without knowing the registry).", ro=True,
   req={"kind?": C("GroupKind"), "min_docs?": I(1, 100), "limit?": I(1, 200), "offset?": I(0, 100000)}, req_ex={"kind": "person", "limit": 10},
   res={"questions": A(R("PackQuestion"), 200), "index": A(R("PackIndexEntry"), 200)},
   res_ex={"questions": [PACK_Q], "index": [PACK_ENTRY]}, max_result_chars=120000)
op("clarifications.apply_pack", "Apply the answers of a question pack: one decision per answered group; unanswered and skipped groups are untouched. "
   "dry_run changes nothing.",
   req={"index": A(R("PackIndexEntry"), 200, 1), "answers": A(O({"id": S(1, 20), "choice?": S(1, 300), "other?": S(1, 1000)}), 200),
        "dry_run?": B},
   req_ex={"index": [PACK_ENTRY], "answers": [{"id": "c0", "choice": "Alias of Sync Engine (0.90)"}]},
   res={"applied": C("Count"), "skipped": C("Count"), "unanswered": C("Count"),
        "errors": A(O({"id": S(1, 20), "error": S(1, 500)}), 200), "facts_promoted": C("Count"), "owners_bound": C("Count")},
   res_ex={"applied": 1, "skipped": 0, "unanswered": 0, "errors": [], "facts_promoted": 2, "owners_bound": 0},
   errors=["NOT_FOUND", "DECISION_CONFLICT"])

# ---- auto ----------------------------------------------------------------------------------------------------------------
DECISION_AUTO = {**DECISION_EXAMPLES[0], "provenance": PROV_AUTO}
op("auto.run", "Evaluate definitions and promote what clears the policy thresholds. Flagged, reversible, replayable. dry_run changes nothing.",
   req={"dry_run?": B, "doc_ids?": A(C("DocId"), 200, 1, True), "min_confidence?": C("Confidence"), "full?": B},
   req_ex={"dry_run": True},
   res={"dry_run": B, "evaluated": C("Count"), "decisions": A(R("Decision"), 500),
        "skipped": A(O({"surface": C("Surface"), "reason": E("low_confidence", "conflicting_expansion", "type_conflict", "digit_mismatch",
                                                             "noise_listed", "human_answered", "reverted_before", "needs_two_documents")}), 1000)},
   res_ex={"dry_run": True, "evaluated": 12, "decisions": [DECISION_AUTO],
           "skipped": [{"surface": "Atlas", "reason": "conflicting_expansion"}]}, errors=["NOT_FOUND"])
op("auto.log", "Automatic decisions, newest first, with confidence, rule and evidence.", ro=True,
   req={"state?": C("AutoState"), "limit?": C("Limit"), "cursor?": C("Cursor")}, req_ex={"state": "auto", "limit": 20},
   res={"decisions": A(R("Decision"), 200), "next_cursor": nul(C("Cursor"))}, res_ex={"decisions": [DECISION_AUTO], "next_cursor": None})
op("auto.review", "Review one automatic decision: confirm (becomes a human decision) or leave (seen, unchanged).",
   req={"decision_id": C("DecisionId"), "verdict": E("confirm", "leave")}, req_ex={"decision_id": DEC2, "verdict": "confirm"},
   res={"decision": R("Decision")}, res_ex={"decision": DECISION_EXAMPLES[5]}, errors=["NOT_FOUND", "ALREADY_REVERTED"])
op("auto.revert", "Revert an automatic decision; its effects (alias, entity, promotions) are undone exactly.",
   req={"decision_id": C("DecisionId"), "reason": S(1, 500)}, req_ex={"decision_id": DEC2, "reason": "wrong entity"},
   res={"decision": R("Decision"), "reverted": C("DecisionId"), "effects": R("DecisionEffects")},
   res_ex={"decision": DECISION_EXAMPLES[8], "reverted": DEC2, "effects": EFFECTS}, errors=["NOT_FOUND", "UNDO_BLOCKED", "ALREADY_REVERTED"],
   destructive=True)

# ---- sources ----------------------------------------------------------------------------------------------------------------
op("sources.list", "Configured sources with state and queue depth. No credentials.", ro=True, req={}, req_ex={},
   res={"sources": A(O({"config": R("SourceConfig"), "state": E("ok", "breaker_open", "disabled"), "pending_requests": C("Count"),
                        "last_success_at": nul(C("Timestamp"))}), 50)},
   res_ex={"sources": [{"config": SRC, "state": "ok", "pending_requests": 0, "last_success_at": None}]})
op("sources.check", "Validate source configuration and show exactly what a sample request would send after the privacy policy.", ro=True,
   req={"name?": C("Slug"), "sample_surface?": C("Surface"), "sample_flags?": A(C("DocFlag"), 8, 0, True)},
   req_ex={"name": "people", "sample_surface": "Priya N", "sample_flags": ["possible_hr"]},
   res={"checks": A(O({"source": C("Slug"), "config_valid": B, "issues": A(R("ValidationIssue"), 50), "privacy_preview": nul(R("LookupRequest")),
                       "blocked": B}), 50)},
   res_ex={"checks": [{"source": "people", "config_valid": True, "issues": [], "privacy_preview": LREQ[0][1], "blocked": False}]},
   errors=["NOT_FOUND"])
_lk = {"request_id": C("LookupRequestId"), "state": E("answered", "pending", "requeued", "new", "blocked"),
       "response": nul(R("LookupResponse")), "work_item_id": nul(C("WorkItemId")),
       "privacy": O({"dropped": A(S(1, 100), 20), "truncated": B, "flag_blocked": B})}
_lk_ex = {"request_id": LKQ, "state": "new", "response": None, "work_item_id": WI,
          "privacy": {"dropped": ["query.context.quote"], "truncated": False, "flag_blocked": False}}
op("sources.lookup", "Ask a source (resolve, define, describe). Cached answer, or a queued lookup work item for a wrapper to perform.",
   req={"source?": C("Slug"), "request": R("LookupRequest"), "context_doc_id?": C("DocId"), "allow_cached?": B},
   req_ex={"source": "people", "request": LREQ[0][1], "allow_cached": True}, res=_lk, res_ex=_lk_ex,
   errors=["NOT_FOUND", "PRIVACY_BLOCKED", "UNSUPPORTED", "SOURCE_UNAVAILABLE"])
op("sources.scope", "Enumerate a named set (team_of, org_of, group, project, custom) through a source; same queue semantics as lookup.",
   req={"scope": O({"kind": C("ScopeKind"), "anchor": S(1, 200), "depth?": I(0, 10), "name?": S(1, 100)}), "source?": C("Slug"),
        "allow_cached?": B},
   req_ex={"scope": {"kind": "team_of", "anchor": "pnair", "depth": 1}}, res=_lk, res_ex=_lk_ex,
   errors=["NOT_FOUND", "PRIVACY_BLOCKED", "UNSUPPORTED", "SOURCE_UNAVAILABLE"])
op("sources.answer", "Supply the answer to a queued lookup out of band (a person or a tool-using agent). Validated like a submission.",
   req={"request_id": C("LookupRequestId"), "response": R("ModelAnswer")}, answers=["LookupResponse"], req_ex={"request_id": LKQ, "response": LRESP[0][1]},
   res={"request_id": C("LookupRequestId"), "accepted": B, "issues": A(R("ValidationIssue"), 50), "work_item_id": nul(C("WorkItemId"))},
   res_ex={"request_id": LKQ, "accepted": True, "issues": [], "work_item_id": WI}, errors=["NOT_FOUND"])

# ---- eval ----------------------------------------------------------------------------------------------------------------------
GOLD = {"version": 1,
        "facts": [{"doc_id": DOC, "subject": ENT_PRIYA, "predicate": "owns", "object": "ent_sync-engine", "assertion_mode": "FORWARD_DECISION",
                   "supersedes_slot": True, "optional": False}],
        "commitments": [{"doc_id": DOC, "kind": "action", "text_contains": "migrate the sync engine", "owner": ENT_PRIYA, "optional": False}]}
schema("GoldFile", O({"version": K(1),
                      "facts": A(O({"doc_id": C("DocId"), "subject": C("EntityId"), "predicate": C("Predicate"), "object": S(1, 300),
                                    "assertion_mode": C("AssertionMode"), "supersedes_slot": B, "optional": B}), 5000),
                      "commitments": A(O({"doc_id": C("DocId"), "kind": C("RecordKind"), "text_contains": S(1, 300),
                                          "owner": nul(C("EntityId")), "optional": B}), 5000)},
                     "hand-labelled expectations supplied by the harness; the core never reads files"),
       GOLD, [("unknown_version", {**GOLD, "version": 2})], kind="request")
_score = O({"extracted": C("Count"), "matched": C("Count"), "corrections": C("Count"), "missed": C("Count"),
            "recall": nul(C("Confidence")), "corrections_per_100": nul(N(0)), "extra_items": A(S(1, 300), 100),
            "missed_items": A(S(1, 300), 100)})
_score_ex = {"extracted": 21, "matched": 19, "corrections": 2, "missed": 1, "recall": 0.95, "corrections_per_100": 9.5,
             "extra_items": ["ent_sync-engine uses ent_x"], "missed_items": ["ent_priya owns ent_sync-engine"]}
op("eval.score", "Score the workspace's facts and commitments against a gold file: corrections per 100 extracted facts and the verdict.",
   ro=True, req={"gold": R("GoldFile"), "doc_ids?": A(C("DocId"), 1000, 1, True)}, req_ex={"gold": GOLD},
   res={"facts": _score, "commitments": _score, "verdict": E("go", "tune", "pivot", "no_data")},
   res_ex={"facts": _score_ex, "commitments": {**_score_ex, "extracted": 4, "matched": 4, "corrections": 0, "missed": 0, "recall": 1.0,
                                                "corrections_per_100": 0.0, "extra_items": [], "missed_items": []}, "verdict": "tune"},
   stability="provisional", max_input_chars=2000000)

# ---- audit --------------------------------------------------------------------------------------------------------------------------
op("audit.tail", "Newest audit events after a sequence number; the log is append-only and never holds document text.", ro=True,
   req={"since_seq?": I(0), "types?": A(C("AuditType"), 30, 1, True), "limit?": I(1, 500)}, req_ex={"since_seq": 40, "limit": 100},
   res={"events": A(R("AuditEvent"), 500), "next_seq": nul(I(1))}, res_ex={"events": [AUDIT], "next_seq": None})
