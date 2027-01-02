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

## Mutation proofs (`mutants/`)

Every MUST check and every never-show invariant must be able to fail: a check that still passes when the behaviour it guards is
removed is vacuous (E-INV-9 passed that way until D02, `e2e_reader_during_writes` is a guard only). `mutants/mutants.json` lists,
per check, a mutant that must make it fail, and `mutants/run_mutants.py` runs them:

| group kind | what changes | binary |
|---|---|---|
| `control` | nothing: every check passes | the real tree's |
| `fixture` | a copy of `tests/e2e` with the mutant's `ops` applied: an assertion's expected value or arguments (`F-expect`), a fake-model answer (`F-model`), a config file, the seed or the scripted daily procedure (`F-config`) | the real tree's |
| `revert` | nothing in the harness; the binary is built from a scratch copy of the tree with the group's `reverts/*.diff` applied (each removes one guard and names its defect) | built per group |

```
python3 tests/e2e/mutants/run_mutants.py --list
python3 tests/e2e/mutants/run_mutants.py --tks rust/target/release/tks            # control and every fixture group
CARGO_TARGET_DIR=... python3 tests/e2e/mutants/run_mutants.py --build R1 --scratch /tmp/tks-r1 --out /tmp/tks-r1.bin
python3 tests/e2e/mutants/run_mutants.py --revert R1=/tmp/tks-r1.bin --group R1
python3 tests/e2e/mutants/run_mutants.py --tks BIN --group F-expect --harness-from OLD/tests/e2e   # an older harness's checks
```

A mutant is `killed` when each of its targets fails in its group's run, `SURVIVED` otherwise (the check is vacuous for it: fix
the check, or mark it guard-only in `fixtures/TEST-PLAN.md` naming the class test that carries the proof). Exit 1 when a mutant
survived, a revert patch no longer applies, or the control run failed. A new MUST check gets a mutant in the same commit; a
revert patch that no longer applies after a code change is rewritten against the new code (it removes the same guard). Each
group is one full harness run (about 3 minutes with a release binary); the revert groups need one release build each, and their
reverts are grouped so that no revert masks another group member's check.

