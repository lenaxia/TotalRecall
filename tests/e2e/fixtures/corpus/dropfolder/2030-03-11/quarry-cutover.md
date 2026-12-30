Title: Quarry cutover design
Date: 2030-03-11
Updated: 2030-03-11T19:00:00Z
From: Quill, Tess <tess.quill@example.com>

# Quarry cutover design

Revision 2 (2030-03-11).

## Strategy

We switch to a phased cutover of orchard-api: 10% of traffic on 2030-03-25 and 100% on 2030-03-29.
Decision: we use a phased cutover because the queue leak showed that a big-bang cutover is too risky.

## Risks

A rollback needs a runbook; Rowan Vale is writing it.
