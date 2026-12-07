"""Ontology: predicates, assertion modes, fidelity, time resolution.

Small closed sets + a generic fallback, per design §3a/§4. This module is the
single source of truth for extraction validation and fold semantics.
"""
from __future__ import annotations

from dataclasses import dataclass, field

# --- Assertion modes (§5). Only eligible modes may win a slot; the rest corroborate.
FORWARD_DECISION = "FORWARD_DECISION"
BACKGROUND_RESTATEMENT = "BACKGROUND_RESTATEMENT"
OBSERVATION = "OBSERVATION"
HEDGED = "HEDGED"
CONDITIONAL = "CONDITIONAL"
RETRACTION = "RETRACTION"  # structural removal on multi-cardinality slots

ASSERTION_MODES = {FORWARD_DECISION, BACKGROUND_RESTATEMENT, OBSERVATION, HEDGED, CONDITIONAL, RETRACTION}
ELIGIBLE_MODES = {FORWARD_DECISION, OBSERVATION, RETRACTION}

# --- Source fidelity (§7): higher rank wins absent an explicit supersession edge.
DESIGN_DOC = "DESIGN_DOC"
RAW_TRANSCRIPT = "RAW_TRANSCRIPT"
STT_SUMMARY = "STT_SUMMARY"
DERIVED = "DERIVED"

FIDELITY_RANK = {DESIGN_DOC: 4, RAW_TRANSCRIPT: 3, STT_SUMMARY: 2, DERIVED: 1}

# --- Time resolution (§5). UNKNOWN never wins ("never a silent winner").
EXPLICIT_DATE = "EXPLICIT_DATE"
RELATIVE_RESOLVED = "RELATIVE_RESOLVED"
DEFAULTED_TO_OBSERVED = "DEFAULTED_TO_OBSERVED"
UNKNOWN = "UNKNOWN"

TIME_RESOLUTIONS = {EXPLICIT_DATE, RELATIVE_RESOLVED, DEFAULTED_TO_OBSERVED, UNKNOWN}
WINNABLE_RESOLUTIONS = {EXPLICIT_DATE, RELATIVE_RESOLVED, DEFAULTED_TO_OBSERVED}

# --- Entity types (§3a, PoC subset)
ENTITY_TYPES = {"Person", "Service", "Project", "Concept"}

OBJECT_KIND_ENTITY = "entity"
OBJECT_KIND_VALUE = "value"


@dataclass(frozen=True)
class Predicate:
    id: str
    subject_types: tuple[str, ...]
    object_types: tuple[str, ...]        # for OBJECT_KIND_ENTITY
    object_kind: str                     # entity | value
    cardinality: str                     # PoC: single only (multi/qualified-single deferred)
    aliases: tuple[str, ...] = ()


def _p(pid, subj, obj, kind, aliases=()):
    return Predicate(pid, tuple(subj), tuple(obj), kind, "single", tuple(aliases))


PREDICATES: dict[str, Predicate] = {
    p.id: p
    for p in [
        _p("uses", ["Service", "Project"], ["Service", "Concept"], OBJECT_KIND_ENTITY,
           ("uses", "runs on", "built with", "depends on", "relies on")),
        _p("owns", ["Person", "Service"], ["Service", "Project"], OBJECT_KIND_ENTITY,
           ("owns", "owner of", "responsible for", "takes over", "now owns")),
        _p("reports_to", ["Person"], ["Person"], OBJECT_KIND_ENTITY,
           ("reports to", "reports_to")),
        Predicate("member_of", ("Person",), ("Project",), OBJECT_KIND_ENTITY, "multi",
                  ("member of", "on the team", "joins", "part of")),
        _p("status", ["Project", "Service"], [], OBJECT_KIND_VALUE,
           ("status", "state", "is")),
        _p("target_date", ["Project", "Service"], [], OBJECT_KIND_VALUE,
           ("target date", "ships", "target", "due", "eta", "launch date")),
    ]
}

STATUS_VALUES = {"planned", "in development", "on track", "at risk", "paused", "beta", "ga", "done", "deprecated"}


PREDICATE_QUALIFIERS = {"owns": {"region"}, "member_of": set(), "reports_to": set(),
                        "status": set(), "target_date": set(), "uses": set()}


class ValidationError(ValueError):
    pass


def validate_qualifiers(predicate: str, qualifiers: dict) -> dict:
    allowed = PREDICATE_QUALIFIERS.get(predicate, set())
    bad = set(qualifiers or {}) - allowed
    if bad:
        raise ValidationError(f"predicate {predicate} does not allow qualifiers {sorted(bad)}")
    return dict(qualifiers or {})


def canonical_qualifiers(qualifiers: dict | None) -> list[str]:
    """Canonical qualifier list: sorted k=v strings. The slot is (subject, predicate, quals)."""
    return sorted(f"{k}={v}" for k, v in sorted((qualifiers or {}).items()))


def slot_key(subject: str, predicate: str, qualifiers: dict | None) -> str:
    return "|".join([subject, predicate, ",".join(canonical_qualifiers(qualifiers))])


def validate_subject(predicate: str, subject: str, resolve_entity) -> str:
    """Resolve subject to an entity id; raises ValidationError if unresolvable."""
    p = PREDICATES.get(predicate)
    if p is None:
        raise ValidationError(f"unknown predicate: {predicate}")
    eid = resolve_entity(subject)
    if eid is None:
        raise ValidationError(f"subject does not resolve to a known entity: {subject!r}")
    etype = resolve_entity(eid, want_type=True)
    if etype not in p.subject_types:
        raise ValidationError(f"predicate {predicate} requires subject type in {p.subject_types}, got {etype}")
    return eid


def validate_object(candidate: dict, resolve_entity) -> str:
    """Validate object against the predicate's typed signature; returns normalized object."""
    p = PREDICATES[candidate["predicate"]]
    kind = candidate.get("object_kind", OBJECT_KIND_VALUE)
    obj = (candidate.get("object") or "").strip()
    if not obj:
        raise ValidationError("empty object")
    if p.object_kind == OBJECT_KIND_ENTITY or kind == OBJECT_KIND_ENTITY:
        eid = resolve_entity(obj)
        if eid is None:
            raise ValidationError(f"object does not resolve to a known entity: {obj!r}")
        etype = resolve_entity(eid, want_type=True)
        if etype not in p.object_types:
            raise ValidationError(f"predicate {predicate} requires object type in {p.object_types}, got {etype}")
        return eid
    if p.id == "status" and obj.lower() not in STATUS_VALUES:
        raise ValidationError(f"invalid status value: {obj!r}; expected one of {sorted(STATUS_VALUES)}")
    if p.id == "target_date" and not _is_date(obj):
        raise ValidationError(f"target_date object must be YYYY-MM-DD, got {obj!r}")
    return obj


def _is_date(s: str) -> bool:
    import re
    return bool(re.fullmatch(r"\d{4}-\d{2}-\d{2}", s or ""))
