"""Object schemas, part 2: facts, commitments, terms, decisions, review items, query rows, lookups, export."""
from lib import *
from defs_common import *
from defs_objects1 import PROV_HUMAN, PROV_AUTO, ENTITY, MANIFEST, DOCUMENT

common("StaleReason", E("alias_added_elsewhere", "entity_retyped", "surface_gone", "source_changed",
                        "evidence_contradicted"), "entity_retyped", [("not_in_enum", "boredom")])
common("Attributes", {"type": "object", "maxProperties": 50,
                      "x-reason": "source-defined attributes; scalar or list-of-scalar values only",
                      "additionalProperties": {"anyOf": [S(0, 500), N(), B, A(S(0, 200), 50)]}},
       {"team": "platform", "level": 5}, [("nested_value", {"team": {"x": 1}})])

# ---- dates and endpoints ------------------------------------------------------------------------------------------
DATE_INFO = {"iso": "2026-12-14", "confidence": "high", "basis": "weekday matches the document anchor",
             "direction": "future", "direction_source": "extractor", "raw": "Monday 14th", "llm_iso": None, "end": None,
             "precision": "day", "period": None, "time_resolution": None}
DATE_INFO_MONTH = {"iso": "2027-06-01", "confidence": "medium", "basis": "explicit-year;period:june", "direction": "future",
                   "direction_source": "extractor", "raw": "June 2027", "llm_iso": None, "end": "2027-06-30", "precision": "month",
                   "period": "june", "time_resolution": "period:june"}
schema("DateInfo", O({"iso": nul(C("IsoDate")), "confidence": C("DateConfidence"), "basis": S(1, 200),
                      "direction": nul(C("DateDirection")), "direction_source": E("extractor", "cue", "none"),
                      "raw": nul(S(1, 200)), "llm_iso": nul(C("IsoDate")), "end": nul(C("IsoDate")),
                      "precision": C("DatePrecision"), "period": nul(S(1, 40)), "time_resolution": nul(S(1, 60, r"^period:.+$")),
                      "relative_rule?": S(1, 40), "anchor?": C("IsoDate")},
                     "how a date was resolved. precision != day means a SPAN: iso is its first day (a storage convenience, never a claim), "
                     "end its last day, period its label (june, q3, h1, mid-march, 2027); rows written before precision existed read as day. "
                     "iso is null when the text could not be resolved. basis relative_to_block: a RELATIVE phrase (tomorrow, next week, Friday, by EOD) was resolved "
                     "against the date of the correspondence block it was written in (relative_rule names the rule, anchor is that date); relative_to_meeting: the same against the "
                     "meeting date of a meeting summary, relative_to_doc: against the document date; a PERIOD phrase (next week, Q3, end of month) the post-pass flags has iso null, "
                     "precision period and the phrase slug in period (the text names a span, no day is written)"),
       DATE_INFO, [("bad_confidence", {**DATE_INFO, "confidence": "certain"}), ("bad_precision", {**DATE_INFO, "precision": "week"}),
                   ("time_resolution_not_period", {**DATE_INFO_MONTH, "time_resolution": "month"})],
       extra_valid=[("month", DATE_INFO_MONTH),
                    ("quarter", {**DATE_INFO_MONTH, "iso": "2027-07-01", "end": "2027-09-30", "precision": "quarter", "period": "q3",
                                 "raw": "Q3 2027", "time_resolution": "period:q3"}),
                    ("year", {**DATE_INFO_MONTH, "iso": "2029-01-01", "end": "2029-12-31", "precision": "year", "period": "2029", "raw": "2029",
                              "time_resolution": None}),
                    ("unresolved", {**DATE_INFO, "iso": None, "confidence": "low", "basis": "unresolved", "direction": "unknown",
                                    "direction_source": "none", "end": None}),
                    ("relative_to_block", {**DATE_INFO, "iso": "2026-04-14", "confidence": "high", "basis": "relative_to_block", "direction": "future",
                                           "direction_source": "none", "raw": "tomorrow", "llm_iso": "2026-04-11", "relative_rule": "tomorrow",
                                           "anchor": "2026-04-13"}),
                    ("relative_to_meeting", {**DATE_INFO, "iso": "2026-06-02", "confidence": "high", "basis": "relative_to_meeting", "direction": "future", "direction_source": "none",
                                             "raw": "tomorrow", "relative_rule": "tomorrow", "anchor": "2026-06-01"}),
                    ("period_without_day", {**DATE_INFO, "iso": None, "confidence": "medium", "basis": "relative_to_block", "direction": "future", "direction_source": "none",
                                            "raw": "next week", "relative_rule": "period_week_month", "anchor": "2026-06-03", "end": None, "precision": "period", "period": "next-week"})])
DERIVE_BASIS = {"rule": "owns:table_owner_column", "rule_version": 2, "extractor": "derive-1", "derived_from": [CMT]}
schema("DeriveBasis", O({"rule": S(1, 100), "rule_version": I(1), "extractor": S(1, 60), "derived_from": A(C("CommitmentId"), 20, 1, True)},
                        "which derive rule (and rule-set version) produced a derived fact, from which records; POC keys were rule/version/from"),
       DERIVE_BASIS, [("rule_version_zero", {**DERIVE_BASIS, "rule_version": 0}), ("poc_key_names", {"rule": "x", "version": 2, "from": CMT})])
STATED_ON = {"iso": "2027-10-31", "start": "2027-09-01", "end": "2027-12-31", "precision": "period", "confidence": "low",
             "basis": "when_column", "raw": "Late 2027", "reported_on": "2028-06-01", "extracted_valid_from": "2028-06-01"}
schema("StatedOn", O({"iso": C("IsoDate"), "start": C("IsoDate"), "end": C("IsoDate"),
                      "precision": E("day", "month", "period", "quarter", "half", "year", "before"), "confidence": C("DateConfidence"),
                      "basis": E("when_column", "leading_date", "as_of", "change_verb", "value_dated_in_document", "replaced_in_sentence"),
                      "raw": S(0, 200), "reported_on": C("IsoDate"), "extracted_valid_from": nul(C("IsoDate"))},
                     "RX-10 (Rust product): the date a value was SET, read from its own table row or sentence or from the document's history of "
                     "the same value, instead of the document date. iso is the fact's valid_from (a span's middle, kept between its neighbouring "
                     "rows; precision before = some day before the document); reported_on is the document date; extracted_valid_from is the "
                     "valid_from the extraction gave, which the fact id keeps hashing"),
       STATED_ON, [("bad_basis", {**STATED_ON, "basis": "guess"})])
schema("DateBasis", O({"valid_from": nul(R("DateInfo")), "object": nul(R("DateInfo")), "derive": nul(R("DeriveBasis")),
                       "stated_on?": R("StatedOn")},
                      "per-date resolution record of a fact, plus the derive rule for derived facts, plus (RX-10) the stated-on date that "
                      "replaced the document date as its valid_from"),
       {"valid_from": DATE_INFO, "object": None, "derive": None}, [("extra_key", {"valid_from": None, "object": None, "derive": None, "due": None})],
       extra_valid=[("target_date_month", {"valid_from": None, "object": DATE_INFO_MONTH, "derive": None}),
                    ("derived", {"valid_from": None, "object": None, "derive": DERIVE_BASIS}),
                    ("stated_on", {"valid_from": None, "object": DATE_INFO, "derive": None, "stated_on": STATED_ON})])
schema("Qualifiers", O({"region?": S(1, 100), "milestone?": S(1, 100)},
                       "closed per ontology: region applies to owns, milestone to target_date"),
       {"region": "EU"}, [("unknown_qualifier", {"scope": "migration"})])
ENDPOINT = {"surface": "Sink Enjin", "entity_id": None, "type_guess": "Service"}
schema("Endpoint", O({"surface": C("Surface"), "entity_id": nul(C("EntityId")), "type_guess": C("TypeGuess")},
                     "one end of a claim: the surface exactly as written, plus the entity id ONLY when the surface equals a "
                     "listed id, name or alias"),
       ENDPOINT, [("no_surface", {"entity_id": ENT_SYNC, "type_guess": "Service"})])
OBJ_ENTITY = {"kind": "entity", **ENDPOINT}
OBJ_VALUE = {"kind": "value", "text": "at risk"}
OBJ_DATE = {"kind": "date", "iso": "2026-12-14", "raw": None}
schema("ObjectRef", U(O({"kind": K("entity"), "surface": C("Surface"), "entity_id": nul(C("EntityId")),
                         "type_guess": C("TypeGuess")}),
                      O({"kind": K("value"), "text": S(1, 300)}),
                      O({"kind": K("date"), "iso": nul(C("IsoDate")), "raw": nul(S(1, 200))}),
                      desc="object of a claim as extracted: an entity endpoint, a plain value, or a date"),
       OBJ_ENTITY, [("unknown_kind", {"kind": "number", "text": "3"}), ("entity_without_surface", {"kind": "entity", "entity_id": ENT_SYNC, "type_guess": "Service"})])
PARTIAL_DATE = {"iso": None, "raw": "Monday", "direction": "future"}
schema("PartialDate", O({"iso": nul(C("IsoDate")), "raw": nul(S(1, 200)), "direction": nul(C("DateDirection"))},
                        "a date the model reports: ISO when a year is written, else the raw text and a direction; code resolves the year"),
       PARTIAL_DATE, [("bad_direction", {**PARTIAL_DATE, "direction": "sideways"})])

# ---- Fact / StagedFact ---------------------------------------------------------------------------------------------
SUPERSEDES = S(4, 410, r"^(none|slot|slot:[^\s]{3,400})$", None, "none | slot (same slot) | slot:<target slot_key> (cross-slot decomposition)")
FACT = {"fact_id": FCT, "claim_key": CLM, "slot_key": "ent_priya|owns|", "subject": ENT_PRIYA, "predicate": "owns",
        "qualifiers": {}, "object": {"kind": "entity", "entity_id": ENT_SYNC}, "valid_from": "2026-12-01",
        "valid_to": None, "observed_at": "2026-12-01", "ingested_at": T0, "assertion_mode": "FORWARD_DECISION",
        "time_resolution": "EXPLICIT_DATE", "fidelity": "STT_SUMMARY", "doc_id": DOC, "revision": 1,
        "spans": ["Priya now owns the sync engine."], "extractor": "extract_chunk@1", "ontology_version": 2, "flags": [], "supersedes": "slot",
        "date_basis": None, "date_confidence": None, "derived_from": None, "dismissed": False,
        "loose_links": []}
FACT_OBJ = U(O({"kind": K("entity"), "entity_id": C("EntityId")}), O({"kind": K("value"), "text": S(1, 300)}),
             O({"kind": K("date"), "iso": C("IsoDate")}))
schema("FactObject", FACT_OBJ, {"kind": "entity", "entity_id": ENT_PRIYA},
       [("surface_in_confirmed_fact", {"kind": "entity", "surface": "Priya"})], desc="object of a confirmed fact")
LOOSE = {"surface": "Sink Enjin", "entity_id": ENT_SYNC, "confidence": 0.9}
schema("LooseLink", O({"surface": C("Surface"), "entity_id": C("EntityId"), "confidence": C("Confidence")},
                      "a fuzzy bind that was accepted but is flagged; answers built on it carry it"),
       LOOSE, [("confidence_missing", {"surface": "x", "entity_id": ENT_SYNC})])
schema("Fact", O({"fact_id": C("FactId"), "claim_key": C("ClaimKey"), "slot_key": C("SlotKey"), "subject": C("EntityId"),
                  "predicate": C("Predicate"), "qualifiers": R("Qualifiers"), "object": R("FactObject"),
                  "valid_from": nul(C("IsoDate")), "valid_to": nul(C("IsoDate")), "observed_at": C("IsoDate"),
                  "ingested_at": C("Timestamp"), "assertion_mode": C("AssertionMode"),
                  "time_resolution": C("TimeResolution"), "fidelity": C("Fidelity"), "doc_id": C("DocId"),
                  "revision": I(1), "spans": A(C("Quote"), 5, 1), "extractor": S(1, 60), "ontology_version": I(1),
                  "flags": A(C("FactFlag"), 8, 0, True), "supersedes": SUPERSEDES,
                  "date_basis": nul(R("DateBasis")), "date_confidence": nul(C("DateConfidence")),
                  "derived_from": nul(A(C("CommitmentId"), 20, 1)), "dismissed": B, "loose_links": A(R("LooseLink"), 5)},
                 "a confirmed claim: resolved, type-valid endpoints; append-only; truth is computed by the fold"),
       FACT, [("time_unknown_with_date_missing_spans", {**FACT, "spans": []}), ("bad_supersedes", {**FACT, "supersedes": "SLOT"}),
              ("subject_is_surface", {**FACT, "subject": "Sink Enjin"}),
              ("ontology_version_zero", {**FACT, "ontology_version": 0}), ("ontology_version_text", {**FACT, "ontology_version": "3"})],
       # the main example was written under ontology_version 2 (a single-valued `owns`, hence its `slot` edge) and is still valid:
       # a fact keeps its version, the fold reads it by the current rules (docs/INTERFACE.md 3.1). Version 3 (`uses`, `owns` are sets):
       # two `uses` facts of one subject are two members, both current; a retraction removes one of them.
       extra_valid=[
           ("uses_member_one_version_3", {**FACT, "slot_key": "ent_sync-engine|uses|", "subject": ENT_SYNC, "predicate": "uses",
                                          "object": {"kind": "entity", "entity_id": "ent_object-store"}, "ontology_version": 3,
                                          "supersedes": "none", "assertion_mode": "OBSERVATION",
                                          "spans": ["Sync engine keeps its blobs in the object store."]}),
           ("uses_member_two_version_3", {**FACT, "fact_id": FCT2, "slot_key": "ent_sync-engine|uses|", "subject": ENT_SYNC, "predicate": "uses",
                                          "object": {"kind": "entity", "entity_id": "ent_queue-broker"}, "ontology_version": 3,
                                          "supersedes": "none", "assertion_mode": "OBSERVATION", "valid_from": "2026-12-03",
                                          "spans": ["Sync engine publishes changes to the queue broker."]}),
           ("uses_retraction_version_3", {**FACT, "slot_key": "ent_sync-engine|uses|", "subject": ENT_SYNC, "predicate": "uses",
                                          "object": {"kind": "entity", "entity_id": "ent_queue-broker"}, "ontology_version": 3,
                                          "supersedes": "none", "assertion_mode": "RETRACTION", "valid_from": "2026-12-09",
                                          "spans": ["Sync engine no longer uses the queue broker."]}),
           ("owns_retraction_with_qualifiers", {**FACT, "slot_key": "ent_priya|owns|region=EU", "qualifiers": {"region": "EU"},
                                                "ontology_version": 3, "supersedes": "none", "assertion_mode": "RETRACTION",
                                                "valid_from": "2026-12-09", "spans": ["Priya no longer owns the sync engine in the EU."]})])
STAGED = {"staged_fact_id": STG, "claim_key": CLM, "slot_key": "?sink enjin|owns|", "predicate": "owns", "qualifiers": {},
          "subject": {"surface": "Sink Enjin", "entity_id": None, "type_guess": "Service"},
          "object": {"kind": "entity", "surface": "Project Atlas", "entity_id": ENT_ATLAS, "type_guess": "Project"},
          "valid_from": "2026-12-01", "observed_at": "2026-12-01", "ingested_at": T0, "assertion_mode": "OBSERVATION",
          "time_resolution": "DEFAULTED_TO_OBSERVED", "fidelity": "STT_SUMMARY", "doc_id": DOC, "revision": 1,
          "quote": "Sink Enjin belongs to Project Atlas.", "extractor": "extract_chunk@1", "supersedes": "none",
          "date_basis": None, "date_confidence": None, "status": "open", "reason": "unresolved_endpoint",
          "reason_detail": None, "flags": [], "queue_only": False, "promoted_fact_id": None}
schema("StagedFact", O({"staged_fact_id": C("StagedFactId"), "claim_key": C("ClaimKey"), "slot_key": S(1, 420),
                        "predicate": C("Predicate"), "qualifiers": R("Qualifiers"), "subject": R("Endpoint"),
                        "object": R("ObjectRef"), "valid_from": nul(C("IsoDate")), "observed_at": C("IsoDate"),
                        "ingested_at": C("Timestamp"), "assertion_mode": C("AssertionMode"),
                        "time_resolution": C("TimeResolution"), "fidelity": C("Fidelity"), "doc_id": C("DocId"),
                        "revision": I(1), "quote": C("Quote"), "extractor": S(1, 60), "supersedes": SUPERSEDES,
                        "date_basis": nul(R("DateBasis")), "date_confidence": nul(C("DateConfidence")),
                        "status": C("StagedStatus"), "reason": C("StagedReason"), "reason_detail": nul(S(1, 500)),
                        "flags": A(C("StagedFlag"), 11, 0, True), "queue_only": B, "promoted_fact_id": nul(C("FactId"))},
                       "an unconfirmed claim: an endpoint did not resolve, violates the predicate's types, a target_date is unresolved, or it is held on "
                       "purpose; never read by the fold. queue_only is true when flags include later_closure_possible, stale_context or "
                       "date_unresolved: `promote` never moves such a fact, only a human decision in the review queue does (rephrased_to_dodge_type "
                       "also needs a human but stays open as a type conflict)"),
       STAGED,
       [("bad_status", {**STAGED, "status": "maybe"}), ("no_quote", {k: v for k, v in STAGED.items() if k != "quote"}),
        ("queue_only_wrong_type", {**STAGED, "queue_only": "yes"}), ("unknown_flag", {**STAGED, "flags": ["spicy"]}),
        ("flag_with_wrong_precision", {**STAGED, "flags": ["date_precision:week"]})],
       extra_valid=[
           ("held_later_closure", {**STAGED, "predicate": "status", "object": {"kind": "value", "text": "in development"}, "reason": "held",
                                   "reason_detail": "later_closure_possible: 'The migration finished on Friday.'",
                                   "flags": ["derived", "later_closure_possible"], "queue_only": True, "fidelity": "DERIVED",
                                   "subject": {"surface": "Sync Engine", "entity_id": ENT_SYNC, "type_guess": "Service"}}),
           ("date_unresolved", {**STAGED, "predicate": "target_date", "object": {"kind": "date", "iso": None, "raw": "sometime after the offsite"},
                                "subject": {"surface": "Sync Engine", "entity_id": ENT_SYNC, "type_guess": "Service"},
                                "reason": "date_unresolved",
                                "reason_detail": "target_date text 'sometime after the offsite' could not be resolved to a day",
                                "flags": ["date_unresolved"], "queue_only": True}),
           ("month_precision", {**STAGED, "predicate": "target_date", "object": {"kind": "date", "iso": "2027-06-01", "raw": "June 2027"},
                                "subject": {"surface": "Sync Engine", "entity_id": ENT_SYNC, "type_guess": "Service"},
                                "flags": ["date_precision:month"], "date_basis": {"valid_from": None, "object": DATE_INFO_MONTH, "derive": None}})])

# ---- Commitments / terms -----------------------------------------------------------------------------------------
OWNER_PROV = {"rule": "trailing_metadata:tail-at-end-of-line-N-belongs-to-item-N+1", "item": "Draft the migration plan", "old_owner": "Sam",
              "old_due": None, "old_due_raw": None, "owner_dropped": None, "unverified_reason": None}
OWNER_PROV_INFERRED = {**OWNER_PROV, "rule": None, "item": None, "old_owner": None, "owner_basis": "correspondence_block_author",
                       "owner_rule": "correspondence_block_author:first_person_commitment", "owner_rule_version": 1,
                       "owner_header": "--- ravi @ 2026-04-10T09:00:00Z (reply)", "owner_block_date": "2026-04-10", "owner_block_style": "separator",
                       "owner_block_confidence": 0.95, "owner_wording": "I'll", "due_basis": None, "due_anchor_header": None}
schema("OwnerProvenance", O({"rule": nul(S(1, 200)), "item": nul(S(1, 500)), "old_owner": nul(C("Surface")), "old_due": nul(C("IsoDate")),
                             "old_due_raw": nul(S(1, 200)), "owner_dropped": nul(C("Surface")), "unverified_reason": nul(S(1, 300)),
                             "owner_basis?": E("correspondence_block_author"), "owner_rule?": S(1, 200), "owner_rule_version?": I(1),
                             "owner_header?": S(1, 400), "owner_block_date?": nul(C("IsoDate")), "owner_block_style?": S(1, 40),
                             "owner_block_confidence?": N(0, 1), "owner_wording?": S(1, 100),
                             "due_basis?": nul(E("relative_to_block")), "due_anchor_header?": nul(S(1, 400)),
                             "owner_components?": A(C("Surface"), 10, 2)},
                            "why an owner was changed, removed or inferred after extraction: old values, the layout rule, the dropped surface; for an inferred "
                            "owner (flag owner_inferred_author) the basis: the header line of the correspondence block whose author it is, the block date, the "
                            "matched first-person wording, the rule and its version; due_basis relative_to_block: a relative due phrase was resolved against the block date; "
                            "owner_components (flag owner_composite): the surfaces an owner text such as `A / B` is made of"),
       OWNER_PROV, [("old_due_not_date", {**OWNER_PROV, "old_due": "Friday"}), ("basis_unknown", {**OWNER_PROV_INFERRED, "owner_basis": "guess"})],
       extra_valid=[("inferred_author", OWNER_PROV_INFERRED)])
COMMIT = {"commitment_id": CMT, "kind": "action", "text": "Priya will migrate the sync engine to the new queue by 14 December.",
          "owner": {"surface": "Priya", "entity_id": ENT_PRIYA, "type_guess": "Person"}, "subject": ENDPOINT,
          "due": "2026-12-14", "due_end": None, "due_raw": "by the 14th", "due_confidence": "high", "date_basis": DATE_INFO,
          "status": "open", "doc_id": DOC, "revision": 1, "observed_at": "2026-12-01",
          "quote": "Priya will migrate the sync engine to the new queue by the 14th.", "extractor": "extract_chunk@1",
          "flags": [], "owner_fixed_by": None, "owner_provenance": None}
schema("Commitment", O({"commitment_id": C("CommitmentId"), "kind": C("RecordKind"), "text": C("ShortText"),
                        "owner": nul(R("Endpoint")), "subject": nul(R("Endpoint")), "due": nul(C("IsoDate")),
                        "due_end": nul(C("IsoDate")), "due_raw": nul(S(1, 200)), "due_confidence": nul(C("DateConfidence")),
                        "date_basis": nul(R("DateInfo")), "status": C("RecordStatus"), "doc_id": C("DocId"),
                        "revision": I(1), "observed_at": C("IsoDate"), "quote": C("Quote"), "extractor": S(1, 60),
                        "flags": A(C("CommitmentFlag"), 9, 0, True), "owner_fixed_by": nul(C("OwnerFixedBy")),
                        "owner_provenance": nul(R("OwnerProvenance")),
                        "stated_by?": nul(C("Surface")), "stated_at?": nul(C("IsoDate")),
                        "project_entity_id?": nul(C("EntityId")), "project_basis?": nul(C("ProjectBasis"))},
                       "action, decision, blocker, milestone, event or risk record; owner/subject may be unresolved surfaces. "
                       "project_entity_id / project_basis (XF-1, present only when set): the Project the record is about, named by its own words, "
                       "its list's lead-in, its section heading, its document's title or its document body (tks.record_project); never the subject. "
                       "flags owner_unverified: the owner surface was not supported by the chunk text (owner is null, owner_provenance.owner_dropped "
                       "keeps the surface); owner_fixed_by layout: a layout rule corrected owner/due (old values in owner_provenance); owner_inferred_author: the owner is the author "
                       "of the correspondence block of a first-person quote (basis in owner_provenance, lower confidence than an owner the text names); "
                       "owner_tbd: the owner text was a placeholder (owner null); owner_composite: the owner text names several owners (kept as written). "
                       "stated_by / stated_at: the author surface and the date of the correspondence block the quote lies in (a fact about the text, never an owner)"),
       COMMIT, [("bad_kind", {**COMMIT, "kind": "wish"}), ("due_not_date", {**COMMIT, "due": "soon"}),
                ("unknown_flag", {**COMMIT, "flags": ["suspicious"]}), ("fixed_by_unknown", {**COMMIT, "owner_fixed_by": "magic"}),
                ("stated_at_not_date", {**COMMIT, "stated_by": "ravi", "stated_at": "yesterday"}), ("stated_by_not_text", {**COMMIT, "stated_by": 5})],
       extra_valid=[("owner_unverified", {**COMMIT, "owner": None, "flags": ["owner_unverified"],
                                          "owner_provenance": {**OWNER_PROV, "owner_dropped": "Dana", "item": None, "rule": None, "old_owner": None,
                                                               "old_due": None, "old_due_raw": None, "unverified_reason": "owner not in chunk text"}}),
                    ("owner_fixed_by_layout", {**COMMIT, "owner_fixed_by": "layout", "owner_provenance": OWNER_PROV}),
                    ("owner_inferred_author", {**COMMIT, "flags": ["owner_inferred_author"], "owner_provenance": OWNER_PROV_INFERRED}),
                    ("owner_tbd", {**COMMIT, "owner": None, "flags": ["owner_tbd"]}),
                    ("stated_by", {**COMMIT, "owner": None, "stated_by": "ravi", "stated_at": "2026-04-10"}),
                    ("due_resolved_postpass", {**COMMIT, "flags": ["due_resolved_postpass"], "due": "2026-04-14", "due_raw": "tomorrow",
                                               "date_basis": {**DATE_INFO, "iso": "2026-04-14", "basis": "relative_to_meeting", "direction_source": "none", "raw": "tomorrow",
                                                              "relative_rule": "tomorrow", "anchor": "2026-04-13"}}),
                    ("due_period", {**COMMIT, "flags": ["due_period"], "due": None, "due_end": None, "due_raw": "next week",
                                    "date_basis": {**DATE_INFO, "iso": None, "confidence": "medium", "basis": "relative_to_block", "direction_source": "none", "raw": "next week",
                                                   "relative_rule": "period_week_month", "anchor": "2026-04-13", "precision": "period", "period": "next-week"}}),
                    ("owner_composite", {**COMMIT, "owner": {"surface": "Priya / Sam", "entity_id": None, "type_guess": "unknown"}, "flags": ["owner_composite"],
                                         "owner_provenance": {**OWNER_PROV, "item": None, "rule": None, "old_owner": None, "owner_components": ["Priya", "Sam"]}}),
                    ("relative_to_block", {**COMMIT, "due": "2026-04-14", "due_raw": "tomorrow",
                                           "date_basis": {**DATE_INFO, "iso": "2026-04-14", "basis": "relative_to_block", "direction_source": "none",
                                                          "raw": "tomorrow", "relative_rule": "tomorrow", "anchor": "2026-04-13"}})])
TERM = {"term_id": TRM, "term_norm": "sync engine", "surface": "Sync Engine", "kind_guess": "service",
        "definition": "the service that replicates data between regions", "definition_form": "explicit", "expansion": None,
        "quote": "The Sync Engine is the service that replicates data between regions.", "doc_id": DOC, "chunk_id": CHK}
schema("TermEvidence", O({"term_id": C("TermId"), "term_norm": S(1, 200), "surface": C("Surface"), "kind_guess": C("TermKind"),
                          "definition": nul(S(1, 1000)), "definition_form": C("DefinitionForm"), "expansion": nul(S(1, 200)),
                          "quote": nul(C("Quote")), "doc_id": C("DocId"), "chunk_id": nul(C("ChunkId"))},
                         "a term a document defines or uses; evidence for auto-promotion and review, never promoted by itself"),
       TERM, [("form_missing", {k: v for k, v in TERM.items() if k != "definition_form"})])

# ---- Decisions -------------------------------------------------------------------------------------------------------------
EFFECTS = {"aliases_added": ["Sink Enjin"], "entity_created": None, "facts_promoted": 2, "commitments_bound": 1,
           "documents_to_requeue": [DOC]}
schema("DecisionEffects", O({"aliases_added": A(C("Surface"), 50), "entity_created": nul(C("EntityId")),
                             "facts_promoted": C("Count"), "commitments_bound": C("Count"),
                             "documents_to_requeue": A(C("DocId"), 200)},
                            "what a decision changed; kept so it can be undone exactly"),
       EFFECTS, [("negative_count", {**EFFECTS, "facts_promoted": -1})])


def _dv(action, props, valid):
    sch = O({"decision_id": C("DecisionId"), "action": K(action), "state": C("DecisionState"), **props,
             "provenance": R("Provenance"), "effects": R("DecisionEffects")})
    ex = {"decision_id": DEC, "action": action, "state": "active", **valid, "provenance": PROV_HUMAN, "effects": EFFECTS}
    return sch, ex


_dvs = [
    _dv("alias", {"surfaces": A(C("Surface"), 50, 1, True), "entity_id": C("EntityId")}, {"surfaces": ["Sink Enjin"], "entity_id": ENT_SYNC}),
    _dv("new_entity", {"surfaces": A(C("Surface"), 50, 1, True), "entity_id": C("EntityId"), "entity_type": C("EntityType"),
                       "definition": nul(S(1, 1000))},
        {"surfaces": ["Project Hydra"], "entity_id": "ent_project-hydra", "entity_type": "Project", "definition": None}),
    _dv("noise", {"surfaces": A(C("Surface"), 50, 1, True)}, {"surfaces": ["the team"]}),
    _dv("merge", {"surfaces": A(C("Surface"), 50, 2, True)}, {"surfaces": ["Trels", "Trel"]}),
    _dv("retype", {"entity_id": C("EntityId"), "old_type": C("EntityType"), "new_type": C("EntityType")},
        {"entity_id": ENT_TEAM, "old_type": "Service", "new_type": "Team"}),
    _dv("confirm", {"confirms": C("DecisionId")}, {"confirms": DEC2}),
    _dv("dismiss_claim", {"claim_key": C("ClaimKey"), "reason": S(1, 500)}, {"claim_key": CLM, "reason": "misread: this was a restatement"}),
    _dv("restore_claim", {"claim_key": C("ClaimKey"), "restores": C("DecisionId")}, {"claim_key": CLM, "restores": DEC2}),
    _dv("revert", {"reverts": C("DecisionId"), "reason": S(1, 500)}, {"reverts": DEC2, "reason": "wrong entity"}),
]
schema("Decision", U(*[s for s, _ in _dvs], desc="one event-sourced registry decision; replaying the event log rebuilds the registry"),
       _dvs[0][1], [("alias_without_entity", {k: v for k, v in _dvs[0][1].items() if k != "entity_id"}),
                    ("unknown_action", {**_dvs[0][1], "action": "adopt"}),
                    ("merge_single_surface", {**_dvs[3][1], "surfaces": ["Trels"]})])
DECISION_EXAMPLES = [e for _, e in _dvs]

# ---- Review queue ---------------------------------------------------------------------------------------------------------------
SUGG = {"entity_id": ENT_SYNC, "score": 0.9, "band": "likely_variant", "reasons": ["one token differs by 2 characters"]}
schema("Suggestion", O({"entity_id": C("EntityId"), "score": C("Confidence"), "band": C("Band"), "reasons": A(S(1, 200), 10)},
                       "a matcher proposal; ranks and pre-fills, never binds"),
       SUGG, [("score_over_one", {**SUGG, "score": 7})])
GROUP = {"group_id": CLG, "members": [{"surface": "Sink Enjin", "doc_count": 3}, {"surface": "Sync Enjin", "doc_count": 1}],
         "type_guess": "Service", "kind": "service",
         "impact": {"facts_unblocked": 4, "commitments_unblocked": 1, "documents": 3}, "suggestions": [SUGG],
         "evidence": [], "definition_hint": None, "external": [], "state": "open",
         "auto_decision_id": None}
GROUP["evidence"] = [{"kind": "quote", "doc_id": DOC, "chunk_id": CHK, "quote": "Sink Enjin is down again.", "span": None,
                      "source": None, "ext_id": None, "url": None, "pattern": None}]
schema("ClarificationGroup", O({"group_id": C("ClarificationGroupId"),
                                "members": A(O({"surface": C("Surface"), "doc_count": C("Count")}), 50, 1),
                                "type_guess": C("TypeGuess"), "kind": C("GroupKind"),
                                "impact": O({"facts_unblocked": C("Count"), "commitments_unblocked": C("Count"),
                                             "documents": C("Count")}),
                                "suggestions": A(R("Suggestion"), 5), "evidence": A(R("Evidence"), 5),
                                "definition_hint": nul(S(1, 500)),
                                "external": A(O({"source": C("Slug"), "ext_id": nul(S(1, 200)), "name": nul(S(1, 300)),
                                                 "state": E("answered", "pending", "blocked")}), 5),
                                "state": E("open", "answered", "auto", "stale"), "auto_decision_id": nul(C("DecisionId"))},
                               "variants of one surface that probably name one thing, ranked by what answering unblocks"),
       GROUP, [("no_members", {**GROUP, "members": []}), ("bad_state", {**GROUP, "state": "closed"})])
_ri = {"item_id": S(1, 100), "question": C("ShortText"), "options": A(S(1, 100), 10)}
_ri_ex = {"item_id": CLG, "question": "What is 'Sink Enjin'? Possibly ent_sync-engine (likely_variant, 0.90).",
          "options": ["alias:<entity_id>", "new:<Type>:<slug>", "noise", "merge", "skip"]}
RQ = [
    (O({**_ri, "kind": K("clarification_group"), "group": R("ClarificationGroup")}),
     {**_ri_ex, "kind": "clarification_group", "group": GROUP}),
    (O({**_ri, "kind": K("contested_slot"), "slot_key": C("SlotKey"), "predicate": C("Predicate"),
        "sides": A(O({"object": S(1, 300), "valid_from": nul(C("IsoDate")), "doc_id": C("DocId"), "claim_key": C("ClaimKey"),
                      "fact_id": C("FactId")}), 10, 2)}),
     {"item_id": "ent_courier|status|", "question": "Conflicting truth for courier status: at risk vs on track. Which is right?",
      "options": ["dismiss:<claim_key>", "keep_both"], "kind": "contested_slot", "slot_key": "ent_courier|status|", "predicate": "status",
      "sides": [{"object": "at risk", "valid_from": "2026-12-01", "doc_id": DOC, "claim_key": CLM, "fact_id": FCT},
                {"object": "on track", "valid_from": "2026-12-01", "doc_id": DOC2, "claim_key": "clm_aaaaaaaaaaaaaaaaaaaaaaaa",
                 "fact_id": FCT2}]}),
    (O({**_ri, "kind": K("type_conflict"), "entity_id": C("EntityId"), "entity_type": C("EntityType"),
        "endpoint": E("subject", "object"), "expected_types": A(C("EntityType"), 5, 1, True),
        "predicates": A(C("Predicate"), 6, 1, True), "fact_count": C("Count"), "documents": C("Count")}),
     {**_ri_ex, "kind": "type_conflict", "entity_id": ENT_TEAM, "entity_type": "Service", "endpoint": "subject",
      "expected_types": ["Person", "Team"], "predicates": ["owns"], "fact_count": 3, "documents": 2}),
    (O({**_ri, "kind": K("auto_review"), "decision_id": C("DecisionId"), "surface": C("Surface"),
        "entity_id": nul(C("EntityId")), "confidence": C("Confidence"), "rule": S(1, 100), "auto_state": C("AutoState")}),
     {**_ri_ex, "kind": "auto_review", "decision_id": DEC2, "surface": "Northern Data Region", "entity_id": ENT_SYNC,
      "confidence": 0.93, "rule": "explicit_definition_two_docs", "auto_state": "auto"}),
    (O({**_ri, "kind": K("stale_decision"), "decision_id": C("DecisionId"), "reason": C("StaleReason"), "detail": S(1, 500)}),
     {**_ri_ex, "kind": "stale_decision", "decision_id": DEC2, "reason": "entity_retyped",
      "detail": "ent_team was retyped from Service to Team after this alias was bound"}),
    (O({**_ri, "kind": K("held_fact"), "staged_fact_id": C("StagedFactId"), "flags": A(C("StagedFlag"), 11, 1, True),
        "detail": S(1, 500)}),
     {**_ri_ex, "kind": "held_fact", "item_id": STG, "question": "Sync Engine status 'in development' was derived, but a later sentence may close it. Keep or discard?",
      "options": ["promote", "discard"], "staged_fact_id": STG, "flags": ["derived", "later_closure_possible"],
      "detail": "later_closure_possible: 'The migration finished on Friday.'"}),
]
schema("ReviewQueueItem", U(*[s for s, _ in RQ], desc="one entry of the single inbox: everything that needs the user"),
       RQ[0][1], [("unknown_kind", {**RQ[0][1], "kind": "chore"}), ("group_missing", {k: v for k, v in RQ[0][1].items() if k != "group"})])
REVIEW_EXAMPLES = [e for _, e in RQ]

# ---- Query rows ------------------------------------------------------------------------------------------------------------------
ROW_ID = S(28, 28, r"^(fct|stg)_[0-9a-f]{24}$")
FACT_ROW = {"row_id": FCT, "confirmed": True, "claim_key": CLM, "slot_key": "ent_priya|owns|",
            "subject": {"surface": "Priya Nair", "entity_id": ENT_PRIYA, "type_guess": "Person"}, "predicate": "owns",
            "qualifiers": {}, "object": {"kind": "entity", "surface": "Sync Engine", "entity_id": ENT_SYNC, "type_guess": "Service"},
            "valid_from": "2026-12-01", "observed_at": "2026-12-01", "assertion_mode": "FORWARD_DECISION",
            "time_resolution": "EXPLICIT_DATE", "fidelity": "STT_SUMMARY", "doc_id": DOC, "quote": "Priya now owns the sync engine.",
            "staged_status": None, "reason": None, "reason_detail": None, "flags": [], "date_confidence": None,
            "match": "entity", "match_score": 1.0, "match_reasons": ["exact after normalisation"], "matched_entity": ENT_SYNC,
            "matched_surface": None, "loose_links": [], "provenance_note": None, "object_display": None}
schema("FactRow", O({"row_id": ROW_ID, "confirmed": B, "claim_key": C("ClaimKey"), "slot_key": S(1, 420), "subject": R("Endpoint"),
                     "predicate": C("Predicate"), "qualifiers": R("Qualifiers"), "object": R("ObjectRef"),
                     "valid_from": nul(C("IsoDate")), "observed_at": C("IsoDate"), "assertion_mode": C("AssertionMode"),
                     "time_resolution": C("TimeResolution"), "fidelity": C("Fidelity"), "doc_id": C("DocId"),
                     "quote": nul(C("Quote")), "quote_truncated?": B, "staged_status": nul(C("StagedStatus")), "reason": nul(C("StagedReason")),
                     "reason_detail": nul(S(1, 500)), "flags": A(C("StagedFlag"), 11, 0, True),
                     "date_confidence": nul(C("DateConfidence")), "match": C("QueryMatch"), "match_score": C("Confidence"),
                     "match_reasons": A(S(1, 200), 10), "matched_entity": nul(C("EntityId")), "matched_surface": nul(C("Surface")),
                     "loose_links": A(R("LooseLink"), 5), "provenance_note": nul(S(1, 300)), "object_display": nul(S(1, 60)),
                     "doc_title?": nul(S(1, 300)), "doc_date?": nul(C("IsoDate")), "doc_kind?": nul(S(1, 64)),
                     "revision?": I(1), "older_revision?": B, "withdrawn_in_revision?": I(2)},
                    "unified retrieval row: a Fact (confirmed true) or a StagedFact (confirmed false); object_display is set for target_date "
                    "rows and never shows a month/quarter/half/year as a day ('Jun 2027 (month)', 'Q3 2027 (quarter)', '2029 (year)')"),
       FACT_ROW, extra_valid=[("target_date_month", {**FACT_ROW, "predicate": "target_date", "slot_key": "ent_sync-engine|target_date|",
                                                      "subject": {"surface": "Sync Engine", "entity_id": ENT_SYNC, "type_guess": "Service"},
                                                      "object": {"kind": "date", "iso": "2027-06-01", "raw": "June 2027"},
                                                      "object_display": "Jun 2027 (month)", "flags": []}),
                                  ("quote_cut", {**FACT_ROW, "quote_truncated": True}),
                                  ("with_document", {**FACT_ROW, "doc_title": "Planning sync", "doc_date": "2026-12-01", "doc_kind": "STT_SUMMARY"})],
       invalid=[("row_id_wrong_prefix", {**FACT_ROW, "row_id": "doc_5f1c0a9e3b7d42a8c6e1f034"}), ("bad_match", {**FACT_ROW, "match": "vibes"})])
CROW = {**{k: COMMIT[k] for k in ("commitment_id", "kind", "text", "due", "due_end", "due_raw", "due_confidence", "status",
                                  "doc_id", "observed_at", "quote")},
        "owner": COMMIT["owner"], "subject": COMMIT["subject"], "confirmed": False, "unresolved_endpoints": ["subject"],
        "subject_suggestion": SUGG, "owner_suggestion": None, "provenance_note": None, "flags": [], "owner_fixed_by": None,
        "due_precision": "day", "due_display": "2026-12-14"}
schema("CommitmentRow", O({"commitment_id": C("CommitmentId"), "kind": C("RecordKind"), "text": C("ShortText"),
                           "owner": nul(R("Endpoint")), "subject": nul(R("Endpoint")), "due": nul(C("IsoDate")),
                           "due_end": nul(C("IsoDate")), "due_raw": nul(S(1, 200)), "due_confidence": nul(C("DateConfidence")),
                           "status": C("RecordStatus"), "doc_id": C("DocId"), "observed_at": C("IsoDate"), "quote": C("Quote"), "quote_truncated?": B, "revision?": I(1), "older_revision?": B, "withdrawn_in_revision?": I(2),
                           "confirmed": B, "unresolved_endpoints": A(E("owner", "subject"), 2, 0, True),
                           "owner_suggestion": nul(R("Suggestion")), "subject_suggestion": nul(R("Suggestion")),
                           "provenance_note": nul(S(1, 300)), "flags": A(C("CommitmentFlag"), 9, 0, True),
                           "owner_fixed_by": nul(C("OwnerFixedBy")), "due_precision": C("DatePrecision"), "due_display": nul(S(1, 60)),
                           "doc_title?": nul(S(1, 300)), "doc_date?": nul(C("IsoDate")), "doc_kind?": nul(S(1, 64)),
                           "score?": N(0), "stated_by?": nul(C("Surface")), "stated_at?": nul(C("IsoDate")),
                           "addressee?": S(1, 68, None, None, "entity-views (EV-5): the workspace owner, when the record is an ask addressed to them as the reader"),
                           "project_entity_id?": C("EntityId"), "project_name?": nul(S(1, 300)), "project_basis?": C("ProjectBasis")},
                          "retrieval row for a commitment; confirmed = every endpoint it has is resolved; due_display never shows a span as a "
                          "day ('Jun 2027 (month)'); stated_by / stated_at (present only when set): who wrote the sentence and when, a fact about the text "
                          "that is separate from the owner"),
       CROW, [("bad_unresolved", {**CROW, "unresolved_endpoints": ["owner", "owner"]}), ("due_precision_unknown", {**CROW, "due_precision": "week"}),
              ("stated_at_not_date", {**CROW, "stated_by": "ravi", "stated_at": "monday"}), ("stated_by_not_text", {**CROW, "stated_by": ["ravi"]})],
       extra_valid=[("month_due", {**CROW, "due": "2027-06-01", "due_end": "2027-06-30", "due_raw": "June 2027", "due_precision": "month",
                                   "due_display": "Jun 2027 (month)"}),
                    ("with_document", {**CROW, "doc_title": "Planning sync", "doc_date": "2026-12-01", "doc_kind": "STT_SUMMARY", "score": 4.25}),
                    ("quote_cut", {**CROW, "quote_truncated": True}),
                    ("no_due", {**CROW, "due": None, "due_end": None, "due_raw": None, "due_confidence": None, "due_display": None}),
                    ("stated_by", {**CROW, "stated_by": "ravi", "stated_at": "2026-04-10"}),
                    ("project", {**CROW, "project_entity_id": ENT_SYNC, "project_name": "Sync Engine", "project_basis": "section"})])
QENT = {"entity": {"entity_id": ENT_SYNC, "type": "Service", "name": "Sync Engine", "definition": None},
        "how": "alias", "score": 1.0, "reasons": ["exact after normalisation"], "provenance_note": None}
schema("QueryEntity", O({"entity": R("EntitySummary"), "how": E("id", "name", "alias", "first_name", "likely_variant", "possible_variant"),
                         "score": C("Confidence"), "reasons": A(S(1, 200), 10), "provenance_note": nul(S(1, 300))},
                        "how a query text was resolved to one entity"),
       QENT, [("how_unknown", {**QENT, "how": "telepathy"})])
