# e2e fixtures

Synthetic fixtures for the end-to-end and source-adapter conformance tests: three weeks of an invented team ("Fernhill Labs":
Rowan Vale, the reader; Ada Brook, Ivo Marsh, Tess Quill, Juno Park, Otto Reyes, Mira Solberg; the vendor Pellworth; services
orchard-api, lantern-ingest, beacon; Project Quarry), a fake source adapter that serves them by day, a deterministic fake model,
the scripted daily runs and the expected outcomes. Everything is invented; mail is at example.com / example.org; dates are in 2030.

* `TEST-PLAN.md`: every test, its steps, fixture files and assertions, and what each covers.
* `expected/EXPECTED.md`: the scripted runs and every assertion (question -> key facts; invariants).
* `python3 validate_fixtures.py [--skip-slow]`: checks every fixture against the interface schemas (exit 0 = all pass).
* `python3 tools/build_fixtures.py`: regenerates every generated file from `tools/corpus_def.py` and `tools/expectations_def.py`
  (deterministic). Edit those two files, never the generated ones (`corpus/`, `model/answers.json`, `runs.json`, `config/`,
  `adapter/recorded/`, `expected/`).
* `python3 tools/run_e2e.py`: prints the command sequence of the scripted runs; `--execute --tks BIN --workspace DIR` runs it.

## The fake adapter

`adapter/fake_adapter.py [--variant NAME] hello|list|fetch ...` speaks `tks-source/1` (spec/source-adapter.md). Its clock is
`TKS_FIXED_NOW` (else `E2E_NOW`); a version of an item exists once the clock reached its `last`. Sources: `mail` (email, accepts
`--until`), `tickets`, `chat` (slack, `per_channel` marks), `meetings` (meeting_summary). It honours `--decided` (counted as
`dropped.decided_before`), `--known` (`dropped.known_unchanged`) and `--marks`. `fake_adapter.py --variant NAME` changes one thing
for a conformance test; `VARIANTS` in the file lists all 52, and `config/variants/<NAME>.pull_sources.template.json` is the
matching source configuration.

## The fake model

`model/fake_model.py` is a `command` model transport (prompt on stdin). It takes the chunk text out of the prompt, normalises it
and selects the canned answer whose anchor phrase it contains (answers are keyed by the sha256 of the normalised anchor). After a
first real run, `tools/freeze_pins.py <state> --write` pins the exact chunk-text hashes in `model/pins.json`, so a later change of
the chunk text shows up as pin drift. A prompt with no answer exits 3 and is logged in `<state>/misses.jsonl`; every call is logged
(hashes only, never text) in `<state>/calls.jsonl`. Three answers are wrong on purpose (an initialism typed as a service, a vendor
typed as a person, a spaced variant of a service name) so the review pack has questions; one answer is invalid once and one always.
