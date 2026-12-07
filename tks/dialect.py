"""Engine seam: the ONLY place engine-specific SQL may live.

PoC entry points:
  - facts_live_between(store, start, end): bitemporal overlap query.
    Portable predicate form (no GiST/range types) so SQLite and Postgres
    run the identical statement.
"""
from __future__ import annotations


def facts_live_between(store, start: str, end: str):
    """Facts whose validity interval overlaps [start, end].

    (valid_from < end) AND (valid_to IS NULL OR valid_to > start)
    Uses btree indexes; correct on both engines. At personal scale this is
    the right trade vs. engine-specific range indexes.
    """
    sql = ("SELECT fact_id, subject, predicate, qualifiers_json, object, object_entity_id, "
           "valid_from, valid_to, observed_at, assertion_mode, time_resolution, "
           "source_fidelity, supersedes, source_doc "
           "FROM facts WHERE valid_from < ? AND (valid_to IS NULL OR valid_to > ?) "
           "ORDER BY valid_from")
    return store.query(sql, (end, start))


ENGINE = "sqlite"  # prod target: "postgres" — DDL/query surface is identical by design
