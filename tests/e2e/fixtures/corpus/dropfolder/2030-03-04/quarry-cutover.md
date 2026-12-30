Title: Quarry cutover design
Date: 2030-03-04
Updated: 2030-03-04T20:00:00Z
From: Quill, Tess <tess.quill@example.com>

# Quarry cutover design

Revision 1.

## Strategy

We do a big-bang cutover of orchard-api on 2030-03-15.
Decision: we use a big-bang cutover because the dual-write path doubles the load on lantern-ingest.

## Risks

A rollback needs a runbook; nobody has written one yet.
