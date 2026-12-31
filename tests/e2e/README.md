# End-to-end tests

`fixtures/` holds the synthetic e2e fixtures (an invented team, three weeks of mail, tickets, chat, meetings and design documents
in 2030, a fake source adapter, a deterministic fake model, the scripted daily runs and the expected outcomes); see
[fixtures/README.md](fixtures/README.md) and [fixtures/TEST-PLAN.md](fixtures/TEST-PLAN.md).

| what | how | in `cargo test` |
|---|---|---|
| fixtures against the published schemas | `python3 tests/e2e/fixtures/validate_fixtures.py [--skip-slow]` | yes (`tks-schema`, `--skip-slow`) |
| adapter conformance: the protocol client and make-doc against every variant of the fake adapter (TEST-PLAN C) | `cargo test -p tks-pull --test adapter_conformance` | yes |
| D47: the escalation world (`escalation/build_world.py`: an automated ticket naming the owner, bot reminders, an escalation mail, the manager's message; on day 9 the owner resolves the ticket, D51) over daily runs on day 1, 4, 5, 8, 9 | `python3 tests/e2e/check_escalation.py --tks rust/target/release/tks [--json OUT] [--keep]` | no (needs a release build; about 2 minutes) |
| the scripted daily runs R01-R15 with the assertions of `fixtures/expected/expected.json` | `python3 tests/e2e/check_e2e.py --tks rust/target/release/tks [--runs R01-R15] [--json OUT]` | no (needs a release build; about 10-30 minutes) |
| the daily run lock alone (D09-D11: one holder after a stale lock, a failing begin releases it, resume or new chosen under it, the extraction keeps it fresh), each on a fresh workspace | `python3 tests/e2e/check_e2e.py --tks rust/target/release/tks --only-run-lock [--json OUT]` | no (part of the full run too; about 2-3 minutes) |

`check_e2e.py` starts from an empty temporary workspace, pins the clock with `TKS_FIXED_NOW` per run, and keeps every file it
writes (workspace, pre-run backups, review packs, command outputs) under that temporary directory. It exits 1 when a MUST
assertion fails and lists SHOULD failures with their notes. Every assertion is checked: phrase assertions by matching, rule
assertions (marks, decided items, digest shape, model calls, review answer and undo, front matter) by a scripted check.

`known_failures.json` lists the assertions that fail on today's code, each with its defect: they are reported as `known`, and the
harness fails when one of them passes, so the entry is removed in the commit that fixes the defect.
