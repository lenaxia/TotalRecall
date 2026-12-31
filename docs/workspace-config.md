# Workspace configuration

A workspace is a directory with `workspace.json`. Its policies live in that file; a few data files live in `config/`
directories. Schemas: `config/workspace`, `config/policies`, `config/alias_guard`, `config/entity_anchors`, `config/holidays`,
`config/seed`, `config/agent`. The pull-side files (`pull_sources`, `excludes`, `site`, `pull_state`) are documented on their own
page. Paths below are relative to `rust/crates/`.

## 1. Files and where they are read

| file | location | reader | when absent | schema |
|---|---|---|---|---|
| `workspace.json` | workspace root | `tks-workspace/src/workspace.rs:220` `Workspace::open`; raw readers listed in §4 | NOT_FOUND (`tks init` creates it) | config/workspace |
| `seed.json` | `<corpus>/seed.json` | `tks-engine/src/seed.rs:46` | NOT_FOUND (`tks init` writes `{}`) | config/seed |
| `alias_guard.json` | `<corpus>/config/` | `tks-registry/src/alias_guard.rs:74` | defaults | config/alias_guard |
| `entity_anchors.json` | `<corpus>/config/` | `tks-anchors/src/lib.rs:77` | no service names | config/entity_anchors |
| `holidays.json` | `<workspace root>/config/` | `tks-dates/src/anchored.rs:647` (installed by `tks passes`, `tks-passes-cli/src/passes.rs:189`) | built-in calendar | config/holidays |
| `tks-agent.toml` | workspace root (or `--config`, or env TKS_AGENT_CONFIG) | `tks-agent/src/config.rs:304` | built-in defaults, no transport | config/agent |
| word list files | named by `alias_guard.json` `word_files` | `tks-registry/src/alias_guard.rs:100` | see docs/word-lists.md | (text) |

`<corpus>` is `poc.corpus_dir` of the manifest (default `corpus`). The two `config/` directories are the same only when
`corpus_dir` is `.` (the corpus is the root).

## 2. `workspace.json` (the manifest)

`Workspace::open` needs three string keys: `name`, `location` (`{"backend": "sqlite", "path": "out/tks.db"}`; another backend is
UNSUPPORTED_BACKEND) and `created_at`. A missing one, or a file that is not JSON, is INVALID_REQUEST `workspace.json: ...`.
Everything else is optional:

| key | type | default | effect |
|---|---|---|---|
| `name` | string | (required) | workspace name; part of `workspace_id`; names `out/<name>/` when the corpus is the root (FR-1) |
| `location.path` | string | (required) | database file, relative to the root |
| `created_at` | string | (required) | written as an ISO UTC time; part of `workspace_id` |
| `read_only` | boolean | false | opens read-only; a non-boolean reads as false |
| `policies` | object | defaults | §3 |
| `poc.corpus_dir` | string | `corpus` | corpus directory, relative to the root (`.` = the root) |
| `poc.out_dir` | string | `out` | output directory (lock, working files) |
| `poc.passes_out` | string | none | explicit passes base directory |
| `workspace_id`, `spec_version`, `storage_schema_version`, `ontology_version` | | written | not read back |

Unknown top-level keys are ignored. Note that there are two `poc` objects: the manifest's top-level `poc` (layout) and
`policies.poc` (policies).

## 3. Policies (`policies`)

Read by `WorkspacePolicies::from_value` (`tks-workspace/src/policies.rs`) every time the workspace opens; every other reader of
these keys (the precheck, the anchors, the query log) reads them through it (D31). A missing key takes the default; a section that
is `null` or `{}` is empty, and any other non-object section is refused. A value of the wrong type, or outside its range, is refused
(INVALID_REQUEST `workspace.json: ...`); an unknown key is refused in `auto_promotion`, `lease`, `poc.backlog` and `poc.passes` and
kept everywhere else. `to_value` writes the manifest form back (keys in the order below) and keeps every key it read (D07): a key
the type does not model is written back verbatim, a modelled key with its current value. `tks init DIR --policies FILE` creates a
workspace with the policies of FILE, read and checked the same way (a refused value: exit 2, nothing written).

| key | type | default | effect | reader |
|---|---|---|---|---|
| `privacy.blocked_flags` | list of strings (refused otherwise) | `["possible_hr"]` | documents with one of these flags are left out of the relations (links) plan | `tks-tasks/src/tasks.rs:1077` |
| `privacy.max_context_chars` | integer 0..5000 (refused otherwise) | 500 | none: no crate reads it | `policies.rs:296` only |
| `privacy.keep_text` | boolean (refused otherwise) | true | none: no crate reads it | `policies.rs:297` only |
| `auto_promotion.enabled` | boolean (refused otherwise) | true | auto.run promotes; env TKS_AUTO=0 for an environment workspace | `tks-autopromote/src/run.rs:935` |
| `auto_promotion.min_confidence_alias` | number 0..1 | 0.85 | alias promotion threshold (pack) | `tks-review/src/pack.rs:40` |
| `auto_promotion.min_confidence_entity` | number 0..1 | 0.9 | new-entity threshold | `tks-autopromote/src/run.rs:320` |
| `auto_promotion.min_agreeing_documents` | integer 1..10 | 2 | documents a new entity needs | `tks-autopromote/src/run.rs:321` |
| `agent_answers` | `queue_for_human` \| `allow` \| `deny` (refused otherwise) | `queue_for_human` | none: validated, no crate reads it | `policies.rs:317` only |
| `lease.default_seconds` | integer 30..3600 | 1800 | work-item lease length | `tks-tasks/src/tasks.rs:762` |
| `lease.max_attempts` | integer 1..10 | 3 | attempts per work item | `tks-tasks/src/tasks.rs:515` |
| `lease.independent_review` | boolean | true | the reviewer must differ from the extractor | `tks-tasks/src/docstate.rs:214` |
| `retention.keep_responses_days` | integer 0..3650 | 90 | prune of work_item_responses | `tks-tasks/src/prune.rs:42` |
| `retention.idempotency_days` | any | | not read (see `poc.idempotency_days`); kept | |
| `sources` | any | `[]` | ignored since the lookup sources were removed | |
| `poc.derive` | boolean | true | reconcile derives facts; env TKS_DERIVE=0 overrides | `tks-passes-cli/src/passes.rs:383` |
| `poc.idempotency_days` | integer 1..365 | 7 | replay window of idempotency keys | `tks-workspace/src/idempotency.rs:98` |
| `poc.leases` | `off` \| `on` (refused otherwise) | `off` | leased work items | `tks-passes-cli/src/passes.rs:686` |
| `poc.sources_auto`, `poc.sources_auto_max` | any | `true`, `null` | ignored; written back as constants | |
| `poc.owner` | text or null (`""`: none) | none | entity id of the reader (the owner); env TKS_OWNER without a manifest | `tks-asks/src/view.rs:100`, `tks-commitment-fix/src/ops.rs:51` |
| `poc.owner_roles` | list of text or null | `[]` | roles of the owner: an ask of that role is the owner's | `tks-asks/src/view.rs:105` |
| `poc.backlog` | object, §3.1 | defaults | clarification backlog rules | `tks-review/src/backlog.rs:1010` and others |
| `poc.passes` | object of PassConfig field → integer (or integer text) | `{}` | pass settings; an unknown field is refused | `tks-tasks/src/tasks.rs:288` |
| `poc.derive_rule_version` | integer or null (refused otherwise, booleans too) | null | derive rule set; env TKS_DERIVE_RULE_VERSION | `tks-passes-cli/src/passes.rs:122` |
| `poc.promote_gate` | boolean | true | extract promote holds facts failing a fresh check; env TKS_PROMOTE_GATE=0 | `tks-triage/src/promote.rs:39` |
| `poc.entities.anchors` | string | `provisional` | `off` turns provisional anchor entities off (a policy the reader refuses: off) | `tks-anchors/src/lib.rs:71` |
| `poc.entities.anchor_kinds` | list of strings | every kind | identifier kinds to create (login, work_item, ticket, queue, channel, service_name, acronym, first_name, plus the site's) | `tks-anchors/src/lib.rs:74` |
| `poc.precheck.*` | §3.2 | all off | the review precheck | `tks-review/src/precheck.rs:86` |
| `poc.asks.escalation_lead_days` | integer of at least 0 (refused otherwise) | 3 | D47: an open ask whose escalation day (`escalates.at`) is at most this many days away leads the daily digest's "Act on" (other `poc.asks` keys are kept, not read) | `tks-agent/src/daily.rs` `escalation_lead` |
| `recall.relational_block` | boolean | false | tks_recall adds the person/topic block; written only when true | `tks-recall/src/relational.rs:1777` |
| `recall.newer_state` | boolean | true | tks_recall shows newer states of a blocked row; written only when false | `tks-recall/src/newer.rs:115` |
| `threads.status_lines` | boolean | false | `passes threadrows` adds status_line rows; also read for an environment workspace | `tks-passes-cli/src/passes.rs:1252`, `tks-workspace/src/workspace.rs:27` |
| `derive` (top level) | any | | not read (the switch is `poc.derive`); kept | |

Integers must be JSON integers without a fraction (`1800.0` is refused); numbers may be integers or decimals.

PassConfig fields (`poc.passes`): chunk_target, chunk_hard_max, table_row_group, overlap_max_chars, min_chunk,
min_adopted_piece, lead_in_max, pass1_fulltext_max, pass1_head_chars, pass1_tail_chars, pass1_sample_budget, rolling_terms_cap,
rolling_records_cap, rolling_records_chars, entity_lines_cap, prompt_budget_chars, meta_text_max, compact, compact_budget_chars,
compact_terms_cap, compact_records_cap, compact_records_chars, compact_entity_cap, compact_notes_max, relations,
recategorize_revisions, review.

### 3.1 `poc.backlog`

`BacklogPolicy::from_value` (`tks-workspace/src/backlog_policy.rs:152`). An unknown key is refused. Switches are booleans,
integers integers, lists lists of text, `identifier_regex` text (another type is refused); `confidence` and `weights` merge over the
defaults.

| key | default | key | default |
|---|---|---|---|
| enabled | true | head_noun_type | true |
| concept_max_docs | 1 | task_verbs | `[]` (built-in verbs) |
| typed_name_max_docs | 2 | identifier_regex | `^[A-Za-z][A-Za-z0-9]{0,15}-\d{4,}$` |
| named_phrase_max_docs | 3 | min_acronym_len | 5 |
| descriptive_concept | false | work_verbs | `[]` (built-in) |
| work_item_concept | false | work_nouns | `[]` (built-in) |
| typed_name | false | confidence | descriptive_concept 0.9, form_variant_alias 0.9, identifier_concept 0.95, near_duplicate_alias 0.85, typed_name 0.85, work_item_concept 0.85 |
| identifier_concept | false | weights | closed 0.5, fact 1, fact_alone 3, owner 4, query 5, recent 2, subject 1 |
| form_variant_alias | true | recent_days | 30 |
| near_duplicate_alias | true | dormant_days | 30 |
| task_phrase_guard | true | daily_review | 20 |
| owns_min_docs | 1 | query_log | false (true: read tools append to `<corpus_out>/query_log.jsonl`) |

### 3.2 `poc.precheck`

Checked by `WorkspacePolicies::from_value` (`PRECHECK_KEYS`) and read by `policy_of` (`tks-review/src/precheck.rs`). Unknown keys
are kept and not read; a value of the wrong type is refused (switches booleans, `items` / `promote_min_docs` integers of at least 0,
the confidences numbers 0..1).
`enabled` (false) gates `auto_resolve`, `prefill` and `promote` (all false); `items` (30, clamped 1..200); `min_confidence` (0.8);
`promote_min_docs` (2, at least 2); `promote_min_confidence` (0.85); `choices` (false) and `proposals` (false) are independent of
`enabled`. The short-acronym bound comes from `poc.backlog.min_acronym_len`.

## 4. Other readers of `workspace.json`

These read the file themselves. Since WP05 (D31) the policy readers among them go through `WorkspacePolicies`; the layout and
backup readers read their own keys:

* `tks-anchors/src/lib.rs:63` `policies.poc.entities`, through `WorkspacePolicies::from_value` (a refused policy: anchors off);
* `tks-review/src/precheck.rs:79` `policies.poc.precheck`, as the workspace read it;
* `tks-cli/src/api.rs:371` `policies.poc.backlog.query_log`, through `WorkspacePolicies::from_value` (a refused policy: no log);
* `tks-backup/src/lib.rs:158` `location.path`, `location.backend` (sqlite only), `poc.out_dir`;
* `tks-pull/src/state.rs:189` `poc.corpus_dir` (any value, read as text; `Workspace::open` refuses a non-string since WP05, this
  reader is not changed yet);
* `tks-workspace/src/workspace.rs:27` `policies.threads` for an environment workspace;
* `tks-asks/src/view.rs:98` the owner policy, through `WorkspacePolicies::from_value` (a refused file falls back to TKS_OWNER);
* `tks-agent/src/daily.rs` `escalation_lead` `policies.poc.asks`, through `WorkspacePolicies::from_value` (a refused policy: the
  default lead).

## 5. `<corpus>/config/alias_guard.json`

`{"word_files": [...], "extra_words": [...], "allow": [...], "min_chars": 3}`, all optional, unknown keys ignored, a file that is
not a JSON object ignored silently. `word_files` replaces the default list (`/usr/share/hunspell/en_US.dic`,
`/usr/share/dict/words`); a relative path is relative to this config directory; missing files are skipped; the format is in
docs/word-lists.md. `extra_words` adds words, `allow` lists aliases that are always allowed (both casefolded). `min_chars`: a
single plain word shorter than this is unspecific (a value that is not a positive integer gives 3). The built-in common-word list
is always part of the dictionary.

**Host dependency.** Without `word_files`, the guard reads the dictionaries of the machine it runs on: the same alias can be
refused on a host with hunspell en_US and allowed on one without (a minimal container often has neither file), and the guard's
rules record what they found as `word_sources` (also used by project matching, `tks-engine/src/record_project.rs`
`dictionary_word_of`). `tks check` prints a warning on stderr when no word file exists. For results that are the same on every
machine, ship the list with the workspace and name it, e.g. copy a `.dic` to `<corpus>/config/words/en_US.dic` and write

```json
{"word_files": ["words/en_US.dic"]}
```

to `<corpus>/config/alias_guard.json` (relative to `<corpus>/config/`; `~` is expanded). Env `TKS_DICT_ROOT=<dir>` instead
reads the DEFAULT files under `<dir>` (`<dir>/usr/share/hunspell/en_US.dic`, ...), still recording the logical paths; the
conformance runner uses it with the dictionary vendored in `conformance/dict` (see its README). A configured `word_files` is never
relocated.

## 6. `<corpus>/config/entity_anchors.json`

`{"service_names": ["lantern", "orchard-api"]}`: names the provisional anchor scan finds as whole words, case-sensitively
(kind `service_name`). Unknown keys are ignored; non-string items are dropped; names shorter than 2 bytes are skipped. The switch
and the kinds are policies (`poc.entities`).

## 7. `<workspace root>/config/holidays.json`

`{"holidays": [{"name": "Founders Day", "aliases": ["founders day"], "date": "03-14", "through": "03-15", "major": false}]}`.
Replaces the built-in calendar of the anchored date resolver. `date` and `through` are rules: `MM-DD`, or
`<1st..5th|last> <weekday> of <month>`, optionally followed by `+N` / `-N` days. `major` holidays are what `the holidays` refers
to. A file that cannot be read, has no `holidays` list, or has a bad rule, name or alias is an error and the built-in calendar
stays. Unknown keys are ignored.

## 8. `<corpus>/seed.json`

`{"<group>": {"<entity id>": {"type": "Person", "name": "Ada Brook", "aliases": ["Ada"]}}}`. Applied in file order on every
writable open, before `registry_log.jsonl`. Each entity needs `type`, `name` (strings) and `aliases` (a list; non-string items
dropped); other keys are ignored.

## 9. `tks-agent.toml`

Top-level keys: `workspace`, `state_dir`, `[client]` (`mode` inprocess|http, `url`, `token_env`, `timeout_seconds`),
`[transport]` (`type` = `command` | `fixture` | `queue` | `http`, each with its own keys; `http` also needs
`allow_network = true`), `[drain]` (workers ≥ 1, lease_seconds 900, max_item_tries 3, backoff_base_seconds 2, backoff_max_seconds
60, poll_seconds 1, heartbeat true), `[budget]` (max_steps, max_chars, max_tokens, max_wall_seconds), `[passes]` (PassConfig
overrides), `[safety]` (allow_hr false, blocked_flags [], debug_dir ""), `[defaults]` (fidelity STT_SUMMARY, flags []). Unknown
keys are refused at the top and in client, drain, budget, safety and defaults. The file must not be readable by group or others.
`${NAME}` and `${NAME:-default}` are expanded in every string.
