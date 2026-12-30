"""Common.json: shared primitives and closed enums. Also the shared sample ids used by all examples."""
from lib import *

# ---- sample values reused by every example (one toy world) -----------------------------------------
WS = "ws_0123456789abcdef"
DOC = "doc_5f1c0a9e3b7d42a8c6e1f034"
DOC2 = "doc_a41b7c2d9e0f13586c7d8e90"
CHK = "chk_00aa11bb22cc33dd"
CHK2 = "chk_44ee55ff66aa77bb"
FCT = "fct_9d8c7b6a5f4e3d2c1b0a9f8e"
FCT2 = "fct_1a2b3c4d5e6f708192a3b4c5"
CLM = "clm_0f1e2d3c4b5a69788796a5b4"
STG = "stg_c0ffee00c0ffee00c0ffee00"
CMT = "cmt_1122334455667788"
CLG = "clg_8899aabbccddeeff"
DEC = "dec_0102030405060708"
DEC2 = "dec_a0b0c0d0e0f00102"
WI = "wi_1357913579abcdef"
WI2 = "wi_2468a2468ace0246"
LSE = "lse_fedcba9876543210"
TRM = "trm_abcdef0123456789"
AUD = "aud_0011223344556677"
LKQ = "lkq_7766554433221100"
EXP = "exp_13579bdf02468ace"
ENT_PRIYA = "ent_priya"
ENT_SYNC = "ent_sync-engine"
ENT_ATLAS = "ent_project-atlas"
ENT_TEAM = "ent_platform-team"
T0 = "2026-12-08T19:14:11Z"
T1 = "2026-12-08T19:44:11Z"
D0 = "2026-12-08"
SHA = "a" * 64
IDEM = "idem-2026-12-08-0001"
ACTOR = {"kind": "human", "id": "jvalden", "on_behalf_of": None}

# ---- primitives -------------------------------------------------------------------------------------
common("Timestamp", S(20, 32, r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d{1,6})?Z$", "date-time",
                      "RFC 3339 UTC, always with a trailing Z"),
       T0, [("offset_not_utc", "2026-12-08T11:14:11-08:00"), ("date_only", "2026-12-08")])
common("IsoDate", S(10, 10, r"^\d{4}-\d{2}-\d{2}$", "date", "ISO 8601 calendar date"),
       D0, [("slashes", "12/08/2026"), ("impossible_day", "2026-02-30")])
common("Sha256", S(64, 64, r"^[0-9a-f]{64}$", None, "lower-case hex SHA-256"), SHA,
       [("short", "abc123"), ("upper_case", "A" * 64)])
common("IdempotencyKey", S(8, 128, r"^[A-Za-z0-9._:-]{8,128}$", None,
                           "caller-chosen key; same key + same request = same result"),
       IDEM, [("too_short", "k1"), ("has_space", "key with space")])
common("Confidence", N(0, 1), 0.93, [("above_one", 1.5), ("negative", -0.1)])
common("Count", I(0), 3, [("negative", -1), ("fraction", 1.5)])
common("Limit", I(1, 200), 50, [("zero", 0), ("too_big", 5000)])
common("DocSelector", U(S(1, 200), A(S(1, 200), 20, 1, True), desc="P7-50: a document id (a trailing `.md` is not part of it), words of a title (all words must match), or a LIST of those (ids and "
                          "title words may be mixed; the union is selected). Text that matches no document selects nothing (never every document)"),
       "planning sync", [("empty_list", []), ("number", 5), ("list_of_numbers", [1, 2])])
common("Cursor", S(1, 512, None, None, "opaque; pass back unchanged"), "eyJvIjoyMH0", [("empty", "")])
common("Slug", S(1, 63, r"^[a-z0-9][a-z0-9-]{0,62}$"), "lookup-queue", [("upper_case", "Lookup_Queue")])
common("Surface", S(1, 200, r"^\S(.*\S)?$", None, "a name exactly as written in a document; single line, trimmed"),
       "Sink Enjin", [("empty", ""), ("leading_space", " Sink")])
common("Quote", S(1, 2000, None, None, "verbatim span of the source text (whitespace-normalised comparison)"),
       "Priya now owns the sync engine.", [("empty", "")])
common("ShortText", S(1, 500), "one self-contained sentence", [("empty", "")])
common("LongText", S(0, 20000), "free text, bounded", [("too_long", "x" * 20001)])
common("SlotKey", S(3, 400, None, None, "subject|predicate|k=v,k=v (canonical, sorted qualifiers)"),
       "ent_sync-engine|owns|", [("empty", "")])
common("JsonPointer", S(0, 300, r"^(/[^/]*)*$"), "/facts/0/predicate", [("no_slash", "facts.0.predicate")])

common("RegistryEventId", S(5, 80, r"^[a-z][a-z0-9]*-[0-9a-f]{1,64}$", None,
                            "a registry-log event: `rev-` + 24 hex (envelope v2), or the writer's own id (`junk-`); docs/DECISIONS.md RE-1"),
       "rev-0a1b2c3d4e5f60718293a4b5", [("no_prefix", "0a1b2c3d4e5f"), ("upper_case", "REV-0A1B")])
# ---- ids ----------------------------------------------------------------------------------------------
for nm, pre, n, ok, bad in [
    ("WorkspaceId", "ws", 16, WS, "ws_123"), ("DocId", "doc", 24, DOC, "doc_xyz"),
    ("ChunkId", "chk", 16, CHK, "c001"), ("FactId", "fct", 24, FCT, "fct_123"),
    ("ClaimKey", "clm", 24, CLM, "clm_123"), ("StagedFactId", "stg", 24, STG, "stg_123"),
    ("CommitmentId", "cmt", 16, CMT, "cmt_123"), ("ClarificationGroupId", "clg", 16, CLG, "clg_123"),
    ("DecisionId", "dec", 16, DEC, "dec_123"), ("WorkItemId", "wi", 16, WI, "wi_123"),
    ("LeaseId", "lse", 16, LSE, "lse_123"), ("TermId", "trm", 16, TRM, "trm_123"),
    ("AuditId", "aud", 16, AUD, "aud_123"), ("LookupRequestId", "lkq", 16, LKQ, "lkq_123"),
    ("ExportId", "exp", 16, EXP, "exp_123")]:
    common(nm, S(n + len(pre) + 1, n + len(pre) + 1, pfx_id(pre, n), None, f"`{pre}_` + {n} lower-case hex"),
           ok, [("wrong_format", bad)])
common("EntityId", S(6, 68, r"^ent_[a-z0-9][a-z0-9-]{1,63}$", None, "`ent_` + human slug (the one id class a person chooses)"),
       ENT_PRIYA, [("no_prefix", "priya"), ("upper_case", "ent_Priya")])

# ---- closed enums ----------------------------------------------------------------------------------
def enum(name, vals, ok, bad="NOPE", ext=False, desc=None):
    common(name, E(*vals, ext=ext, desc=desc), ok, [("not_in_enum", bad)])


enum("EntityType", ["Person", "Team", "Service", "Project", "Concept"], "Team")
enum("TypeGuess", ["Person", "Team", "Service", "Project", "Concept", "unknown"], "unknown", desc="an extractor's type guess")
enum("Predicate", ["uses", "owns", "reports_to", "member_of", "status", "target_date", "replaces", "part_of", "depends_on", "related_to"], "owns", "likes")
enum("ExtractAssertionMode", ["FORWARD_DECISION", "OBSERVATION", "BACKGROUND_RESTATEMENT", "HEDGED", "CONDITIONAL"],
     "FORWARD_DECISION", "RETRACTION", desc="modes a model may emit (removals use retracts=true)")
enum("AssertionMode", ["FORWARD_DECISION", "OBSERVATION", "BACKGROUND_RESTATEMENT", "HEDGED", "CONDITIONAL",
                       "RETRACTION"], "OBSERVATION", "MAYBE")
enum("TimeResolution", ["EXPLICIT_DATE", "RELATIVE_RESOLVED", "DEFAULTED_TO_OBSERVED", "UNKNOWN"], "EXPLICIT_DATE", "SOON")
enum("Fidelity", ["DESIGN_DOC", "RAW_TRANSCRIPT", "STT_SUMMARY", "DERIVED"], "STT_SUMMARY", "WIKI",
     desc="how trustworthy the source form is; higher wins absent an explicit supersession edge")
enum("DateConfidence", ["high", "medium", "low"], "high", "certain")
enum("DateDirection", ["past", "future", "unknown"], "future")
enum("DocFlag", ["possible_hr", "sensitive", "draft", "generated"], "possible_hr", "secret", ext=True)
enum("DocState", ["active", "deleted"], "active")
enum("DocAge", ["recent", "old", "unknown"], "recent")
enum("MediaType", ["text/plain", "text/markdown", "text/html"], "text/markdown", "application/pdf")
enum("CategoryType", ["meeting_notes", "email_thread", "ticket", "design_doc", "plan_or_schedule", "status_report",
                      "chat", "contract", "log_or_alert", "other"], "meeting_notes", ext=True)
enum("ItemKind", ["actions", "decisions", "blockers", "milestones", "events", "risks", "ownership", "dependencies",
                  "status_changes", "dates"], "actions")
enum("RecordKind", ["action", "decision", "blocker", "milestone", "event", "risk"], "action")
enum("RecordStatus", ["open", "done", "blocked", "planned", "hedged"], "open")
enum("TermKind", ["person", "team", "service", "project", "concept", "place", "date_term", "unknown"], "service")
enum("DefinitionForm", ["explicit", "inferred"], "explicit")
enum("WorkItemKind", ["categorize_document", "extract_chunk", "review_chunk", "extract_relations", "extract_links", "lookup", "clarify_group",
                      "derive"],
     "extract_chunk")
enum("WorkItemState", ["pending", "blocked", "leased", "submitted", "needs_attention", "cancelled", "superseded"],
     "pending", desc="pending (available); leased (one worker holds it); submitted (= DONE: an answer was accepted); needs_attention (= DEAD: "
     "attempts reached max_attempts, or released as cannot_do/too_large/privacy_block; not served until tasks.requeue); cancelled; "
     "blocked and superseded are spec-only (the POC serves only the document's current step)")
enum("ReleaseReason", ["submitted", "expired", "cannot_do", "too_large", "privacy_block", "error", "cancelled_by_user", "attempts_exhausted"],
     "expired", "bored", desc="why a lease ended (stored; the caller-supplied subset is tasks.release.reason)")
enum("ChunkKind", ["prose", "list", "table", "message", "quote", "heading", "meta"], "prose")
enum("ProvenanceActorKind", ["human", "auto", "source", "derived"], "human", "robot")
enum("DecisionBasis", ["human_stated", "source_record", "agent_suggestion", "rule_match", "derivation"], "human_stated")
enum("DecisionAction", ["alias", "new_entity", "noise", "merge", "retype", "confirm", "dismiss_claim", "restore_claim",
                        "revert"], "alias")
enum("DecisionState", ["active", "reverted", "contradicted"], "active")
enum("ClientKind", ["human", "agent", "script", "system"], "agent")
enum("Backend", ["sqlite", "postgres"], "sqlite", "mysql")
enum("QueryMatch", ["entity", "alias", "surface", "likely_variant", "possible_variant", "quote"], "entity")
enum("Band", ["likely_variant", "possible_variant", "new_concept"], "likely_variant")
enum("AnswerStatus", ["RESOLVED", "CONTESTED", "DECOMPOSED", "SET", "ONLY_EVIDENCE", "NO_EVIDENCE"], "RESOLVED")
enum("StagedStatus", ["open", "promoted", "rejected"], "open")
enum("StagedReason", ["unresolved_endpoint", "type_conflict", "date_unresolved", "held"], "unresolved_endpoint",
     desc="why a claim is staged: an endpoint did not resolve, an endpoint type violates the predicate, a target_date could not be "
          "resolved to a day, or it is held on purpose (derived; later closure possible / stale context)")
STAGED_FLAGS = ["surface_composed", "rephrased_to_dodge_type", "derived", "date_unresolved", "stale_context", "later_closure_possible",
                "date_precision:month", "date_precision:quarter", "date_precision:half", "date_precision:period", "date_precision:year",
                "pass:relations", "pass:links"]
# flags prefixed `pass:` are INTERNAL PROVENANCE flags (which extraction step found the claim): `pass:relations` (tks/extract.py, the
# relations step) and `pass:links` (the links step, graph / ontology 5). They are kept on SlotValue.flags and on staged rows (P7-52) and filtered from `facts.describe`; a consumer ignores
# a `pass:` flag it does not know. They never gate the fold, promotion or the review queue.
# flags that make a staged fact queue-only: tks/extract.py HOLD_FLAGS (later_closure_possible, stale_context) and date_unresolved.
# `promote` never moves such a fact; a human decides in the review queue.
QUEUE_ONLY_FLAGS = ["later_closure_possible", "stale_context", "date_unresolved"]
enum("StagedFlag", STAGED_FLAGS, "derived", "boring", ext=True,
     desc="flags on staged facts and retrieval rows; date_precision:<p> marks a month/quarter/half/period/year reference (a span, not a day); "
          "flags prefixed `pass:` are internal provenance flags (`pass:relations` = found by the relations step, `pass:links` = by the links step), kept on rows and values, ignorable")
enum("FactFlag", ["derived", "date_precision:month", "date_precision:quarter", "date_precision:half", "date_precision:period",
                  "date_precision:year"], "date_precision:month", "stale_context", ext=True,
     desc="flags a confirmed fact keeps from staging (the hold flags cannot occur: held facts are never promoted)")
enum("ValueFlag", STAGED_FLAGS + ["unconfirmed"], "unconfirmed", "boring", ext=True,
     desc="flags on one entry of a SlotGroup / `values` list: the staged flags as stored, `derived` (fidelity DERIVED), `unconfirmed` (a staged fact), "
          "`stale_context` (the source document is tagged old); a flag prefixed `pass:` is an internal provenance flag (`pass:relations`), kept as stored")
enum("ValueRole", ["current", "superseded", "contested", "evidence", "unconfirmed", "retraction"], "current", "winner",
     desc="what a known value is to the fold of its slot: current (the winner), superseded (shadowed by it), contested (a side of a CONTESTED slot), "
          "evidence (restatement, hedged, conditional or unknown time: decides nothing), unconfirmed (a staged fact: never decides), \n          "
     "retraction (retr3, a set predicate: the fact that took a member out). For a set predicate `current` is a live member and `superseded` an earlier event of a member")
enum("DatePrecision", ["day", "month", "quarter", "half", "period", "year"], "month", "week",
     desc="granularity of a resolved date; anything but day names a span whose ISO value is its first day (period = early/mid/late/end of a month)")
enum("LayoutKind", ["trailing_metadata", "owner_column_table", "owner_first_list", "heading_owner_sections"], "trailing_metadata", "poetry",
     ext=True, desc="layout detectors (open: new detectors may appear)")
enum("CommitmentFlag", ["owner_unverified", "owner_inferred_author", "owner_tbd", "owner_composite", "due_resolved_postpass", "due_period",
                        "status_later_entry", "review_corrected"], "owner_unverified", ext=True,
     desc="owner_unverified: the owner surface was not supported by the text (owner null, kept in owner_provenance.owner_dropped); owner_inferred_author: the owner is "
          "the AUTHOR of the correspondence block the record's first-person quote sits in, inferred by code (owner_provenance holds the basis); "
          "owner_tbd: the owner text was a placeholder (TBD, unassigned, ...): owner null, counted apart from an absent owner; "
          "owner_composite: the owner text names several owners (`A / B`, `A and B`, `A, B, C`): kept as written, never merged with one of them, "
          "the component surfaces are in owner_provenance.owner_components; "
          "due_resolved_postpass: `due` is a day the post-pass resolved for a day-level phrase (tomorrow, by Friday, EOD today) against the block / meeting / document date "
          "(date_basis.basis relative_to_block | relative_to_meeting | relative_to_doc); due_period: the text names a PERIOD (next week, Q3, end of month): due stays null "
          "and date_basis.period / precision hold it; status_later_entry (XF-5): an action or blocker of a thread took the status of the latest dated "
          "entry that reports on the same work item; review_corrected (XF-7): the independent reviewer corrected a field (old and new value kept)")
enum("OwnerFixedBy", ["layout"], "layout", ext=True)
enum("ProjectBasis", ["subject", "own", "lead_in", "section", "document", "body"], "section", "guess",
     desc="XF-1: which part of the document named a record's project: its subject (a Project), its own words, its list's lead-in line, a heading "
          "above it, the document's title, or the document body (the only project it names)")
common("StepToken", S(8, 8, r"^[0-9a-f]{8}$", None, "identity of the document's CURRENT step; changes whenever a step is accepted or reopened. On tasks.submit the request argument wins over a step_token inside the answer; when both are given and differ the call is STEP_TOKEN_MISMATCH"),
       "3fa91c07", [("wrong_length", "3fa9")])
common("StepKey", S(1, 80, r"^[a-z_]+(:c\d{3,4})?$", None, "`<kind>` or `<kind>:<chunk label>`, e.g. extract_chunk:c003"),
       "extract_chunk:c003", [("pass_numbering", "pass2:c003")])
common("GuideVersion", S(3, 40, r"^\d+\.[0-9a-f]{6}$", None, "`<guide revision>.<6 hex of the guide body hash>`"), "2.ab12cd",
       [("no_hash", "2")])
enum("SourceKind", ["people_directory", "org_tree", "wiki", "tracker", "glossary", "other"], "people_directory")
enum("SourceTransport", ["queue", "file", "exec", "module", "llm"], "queue")
enum("Trust", ["authoritative", "advisory", "weak"], "advisory")
enum("SendContext", ["none", "surface_only", "quote"], "surface_only")
enum("LookupOp", ["resolve", "scope", "define", "describe"], "resolve")
enum("ScopeKind", ["org_of", "team_of", "group", "project", "custom"], "team_of")
enum("ReviewKind", ["clarification_group", "contested_slot", "type_conflict", "auto_review", "stale_decision", "held_fact"],
     "clarification_group")
enum("GroupKind", ["any", "person", "service", "project", "team", "concept", "unknown", "commitment", "all"], "person")
enum("AutoState", ["auto", "confirmed", "reverted", "auto_contradicted", "contradicted"], "auto")
enum("RecordType", ["workspace", "document", "entity", "decision", "fact", "staged_fact", "commitment",
                    "term_evidence", "external_ref", "audit_event"], "document")
