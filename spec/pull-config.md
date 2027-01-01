# Pull configuration: `pull_sources.json`, `excludes.toml`, `pull_state.json`

Three files in the workspace's `config/` directory control the pull side of the daily run. Adapters receive the directory as
`--config DIR` ([source-adapter.md](source-adapter.md)) and may read all three; only TKS writes them.

| file | schema (parsed form) | read by | missing file |
|---|---|---|---|
| `pull_sources.json` | `spec/schemas/config/pull_sources.schema.json` | every `tks daily` step that needs sources (`fetch::load_sources`, `sources::sources`) | `{}`: one drop folder `design` |
| `excludes.toml` | `spec/schemas/config/excludes.schema.json` | `candidates`, `take`, `make`, `tks pull make-doc` (`make_doc::load_config`) | **refused** |
| `pull_state.json` | `spec/schemas/config/pull_state.schema.json` | `begin`, `candidates` (per_channel), `finish`, `tks pull state` | `{"version": 1, "sources": {}}` |

## `pull_sources.json`

A JSON object. A file that is not valid JSON or not an object refuses every step.

### Top-level keys

| key | read by the base | default | meaning |
|---|---|---|---|
| `sources` | yes | one drop folder `design` | the run's sources, in the order the digest reports them; `null` counts as absent; `[]` means no source at all |
| `design_inbox` | yes | `~/tks-inbox/design` | the drop folder's directory when a source names no `folder` |
| `owner_login` | yes | `unknown` | the `From:` of a drop-folder file without a `From:` header; also names the owner for the automation rule ([source-adapter.md](source-adapter.md#automated-items)) |
| `owner_names`, `owner_user_id` | yes | none | the owner's display names and user ids, for the automation rule (an automated item that names the owner) |
| `skip_sender_patterns` | defaulted only | 11 generic patterns (`no-?reply`, `notif`, `\bbot\b`, ...) | filled in by `load_sources` for adapters written against the base crate; the base itself never reads it. A sender that matches makes an item automated, not dropped: an adapter that judges automation sends it with `meta.automated` |
| `owner_addresses` | yes | `[]` | the owner's mail addresses, for the automation rule |
| `skip_mail_rules` | helper only | none | `[{"subject": RX, "sender"?: RX}]`; parsed by the helper `fetch::drop_rules`, which the base never calls |
| `skip_ticket_rules` | helper only | none | `[{"title": RX, "sender"?: RX}]`; as above |
| anything else | no | | free for adapters: keep an adapter's own settings under one top-level key named after it (`"lantern_mail": {...}`) |

The top level is open (`additionalProperties: true`) because adapters keep their settings here. The `skip_*_rules` patterns are
Python regular expressions searched case-sensitively; a rule drops an item when its text matches and, with `sender`, every sender
matches too.

### A source

```json
{"name": "mail", "kind": "email", "adapter": {"type": "command", "argv": ["lantern-mail"]}, "window": "day", "label": "mail"}
```

Exactly these ten keys are accepted; any other key refuses the file.

| key | required | rule and default |
|---|---|---|
| `name` | yes | `[a-z][a-z0-9_-]{0,31}`, unique in the list |
| `kind` | yes | `design_doc`, `email`, `meeting_summary`, `ticket` or `slack` |
| `adapter` | yes | `{"type": "drop_folder"}` (only with kind `design_doc`) or `{"type": "command", "argv": [...], timeouts}` ([source-adapter.md](source-adapter.md#configuring-an-adapter-source)) |
| `window` | no | `day` (the window start is a date) or `time` (an ISO time); default `day` for `email` and `meeting_summary`, `time` otherwise |
| `label` | no | what one document is, in the digest (one non-empty line); default `mail`, `summary mail`, `ticket`, `chat thread`, `design document` by kind |
| `pulled` | no | `true` or `false`: whether the digest names the source when it stayed silent; default true for a command adapter, false for a drop folder |
| `add_kind` | no | the `tks add --kind` of its documents: `meeting`, `transcript`, `mail`, `ticket`, `design`, `note`, `slack`; default `design` for a drop folder, none for an adapter (then the add kind of the source's `kind`: `mail`, `meeting`, `ticket`, `slack`, `design`). It is written into each document's front matter as `kind`, which `tks add` reads before any header word (D18) |
| `header_source` | no | the `Source:` line of its documents (1-40 of `a-z 0-9 - _`); an adapter's documents get it when their meta names none |
| `name_prefix` | no | the doc-id prefix the digest uses for the source (1-4 of `a-z 0-9`); a drop folder's documents also get it as file prefix |
| `folder` | no | a drop folder: its directory, a non-empty string (`~` is expanded); default `design_inbox`, else `~/tks-inbox/design` |

D19: every key is checked when `tks daily` loads the file, not when a document first
uses it: an unknown key, a value of the wrong type (`null` included), a `window` other than `day` / `time`, an `add_kind` outside the
list, a `header_source` or `name_prefix` that breaks its word rule, or a timeout that is not a positive integer refuses the whole
file, and the refusal names the source and the key (never the value). The shared keys the base reads are checked the same way:
`design_inbox` and `owner_login` are strings; `owner_addresses`, `owner_names` and `skip_sender_patterns` lists of strings;
`owner_user_id` a string or a list of strings; `skip_mail_rules` / `skip_ticket_rules` lists of objects with a `subject` / `title`
and an optional `sender`. Every pattern (`skip_sender_patterns[i]`, `skip_mail_rules[i].subject`, `.sender`, `skip_ticket_rules[i].title`)
must compile as a Python regular expression, or the load is refused naming it (`pull_sources.json skip_mail_rules[0].sender is not a
valid regular expression`). Any other top-level key belongs to the adapters and is not read.

### The drop folder

A `drop_folder` source lists the regular files of its folder whose name is `[A-Za-z0-9][A-Za-z0-9._-]{0,119}` with extension `md`,
`markdown`, `txt`, `html` or `htm`, at most 1 MiB, changed (later of mtime and ctime) after the window start. A file may begin with
`Key: value` header lines (`Url`, `Id`, `Title` / `Subject`, `Updated`, `Date`, `From`, `Source`, and the automation facts `Automated` (`yes`), `To` (`;`-separated), `Assignee`, `Created`, D47): `Url` is the external key
(default `inbox:design/<file name>`), `Id` an earlier source id, `Source` the document's `Source:` word (1-40 of `a-z 0-9 - _`;
another value refuses the file at make-doc, D18). Unlike an adapter's listing, the drop folder's listing is screened
by `excludes.toml` (counted as `dropped.excluded`), and its fetch screens the key and the document again before make-doc.

## `excludes.toml`

The exclusion rules. **A missing file refuses** `candidates` (for every source, adapter sources included), `take` of a drop folder,
`make` and `tks pull make-doc`: the policy files must exist in the live workspace, even if empty.

```toml
# config/excludes.toml
ids = ["TKT-0099", "doc-secret-roadmap"]
phrases = ["salary band"]
subjects = ["^Personal:", "^\\[confidential\\]"]

[topics]
miner = 'xmrig|coin ?miner'

[secrets]
key_block = '-----BEGIN [A-Z ]*PRIVATE KEY'
password_line = '(?i)\bpassword\s*[:=]\s*\S{4,}'
```

### TOML subset

The file is read by a small TOML reader (`rust/crates/tks-pull/src/toml.rs`, the same subset `spec/validate.py` parses): comments,
`[table]` and `[a.b]` headers, `key = value` with bare keys of `A-Z a-z 0-9 _ -`, basic strings `"..."` with JSON escapes, literal
strings `'...'`, integers, floats, booleans, arrays (also over several lines) and inline tables. Arrays of tables (`[[x]]`), quoted
keys, dotted keys, multi-line strings and dates are errors, and so is a key written twice in one table. Prefer literal strings for
regular expressions: `'\bword\b'` needs no doubled backslashes.

### Keys

Only these five keys are allowed; any other refuses the file.

| key | TOML type | rule | matched against | case | reason |
|---|---|---|---|---|---|
| `ids` | list | a key or id | equal to a document key (case-insensitive), or a whole token of subject + text: not preceded or followed by an ASCII letter or digit | insensitive | `id:<entry as written>` |
| `subjects` | list | regular expression | the subject only, searched (anchor with `^`) | insensitive | `subject:<0-based index>` |
| `phrases` | list | plain text | a substring of subject + text, no word boundary | insensitive | `phrase:<entry as written>` |
| `topics` | table `name = regex` | regular expression | subject + text, searched | insensitive | `topic:<name>` |
| `secrets` | table `name = regex` | regular expression | subject + text, searched | **sensitive** (write `(?i)`) | `secret:<name>` |

The checks run in that order (ids, subjects, phrases, topics, secrets; topics and secrets by name), and the first match is the
reason. The reason names the rule, never the matched text. Regular expressions are Python `re` syntax (look-around and
backreferences work); one that does not compile refuses the file. D19: every list entry and table value is a string; a number or a
boolean refuses the file. A refusal names the entry (`subjects[1]`, `secrets.api_key`), never the pattern.

What "key", "subject" and "text" are depends on the step:

| step | keys | subject | text |
|---|---|---|---|
| make-doc (every pulled document) | `external_key`, `id`, `aliases` | `subject`, else `title` | the whole document (header lines `Source:`, `Id:`, `Subject:`, `From:`, `Date:` and the extra lines, then the body) after credential redaction, plus the raw body parts (message texts or HTML, description, entries) |
| drop-folder listing | file name, external key, `Id` | the title | the first 4 KiB of the file after its header |
| drop-folder fetch | the file name, then `external_key` and `id` | none, then the subject | none |

An excluded document is not written; make-doc appends `{"at", "kind", "key", "reason"}` to `config/excluded.log.jsonl` and the item's
outcome is `excluded`. Known credential shapes are redacted from the text before the screen runs, so a `secrets` rule for a shape the
redactor already removes never fires.

## `pull_state.json`

The pull marks. Written only by TKS (`tks daily finish`, `tks pull state set`), atomically, mode 0600, with one-space indentation
and sorted keys, under an exclusive lock on `pull_state.json.lock`.

```json
{"version": 1, "sources": {
  "mail": {"last_pull": "2030-12-09T18:00:00Z", "seen": ["em-20301209-0a0b0c0d"]},
  "chat": {"last_pull": "2030-12-13T15:00:00Z", "seen": [], "channels": {"C0LANTERN1": "1923847200.000100"}}}}
```

| key | rule |
|---|---|
| `version` | written as 1; not checked when read |
| `sources` | an object (anything else refuses the file): source name -> its marks |
| `sources.<s>.last_pull` | `YYYY-MM-DDTHH:MM:SSZ` exactly; empty or absent means never pulled (then `tks daily candidates` needs `--since`). Any other form refuses `tks daily begin`. The next window starts one day before it |
| `sources.<s>.seen` | the doc ids written at this mark, newest last; reset when the mark moves, merged when it stays; at most 2000 kept |
| `sources.<s>.channels` | per_channel sources: channel -> newest handled chat time `<seconds>.<microseconds>`; each only moves forward, a value that is no chat time is ignored |

Unknown keys, top-level and per source, are kept on write. A mark moves backwards only with `tks pull state set --force`.
