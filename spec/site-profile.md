# Site profile (`TKS_SITE`)

The generic rules of TKS read documents of any organisation. Some readings need words only one organisation uses: the mail domain its
logins live under, the names of its document tools, the word its people write before a ticket number, the shapes of its
infrastructure identifiers. Those come from the **site profile**, a JSON file named by the environment variable `TKS_SITE`
(`rust/crates/tks-site/src/lib.rs`, schema `spec/schemas/config/site.schema.json`, example `rust/crates/tks-site/example-site.json`).

* `TKS_SITE` unset or empty: the empty profile; only the generic rules apply.
* The file is read once per process.
* A file that cannot be read, is not JSON, or is refused by the rules below is reported once on standard error
  (`tks: TKS_SITE: <reason>; using the empty site profile`) and the **empty profile** is used. A broken profile therefore never
  half-applies; check standard error after editing it.

```json
{"version": 1,
 "org_mail_domains": ["corp.example.com"],
 "doc_tool_sources": ["wikiplus"],
 "ticket_sources": ["tracker"],
 "ticket_id_words": ["tkt"],
 "record_words": ["postmortem"],
 "away_words": ["afk"],
 "artifact_words": ["rfc"],
 "ticket_field_words": ["owning team"],
 "object_shapes": [{"slot": "zone", "pattern": "\\bzone-[a-z]{2}[0-9]\\b"},
                   {"slot": "rack", "pattern": "\\brk[0-9]{3}\\b", "scope": "siblings"}],
 "anchor_patterns": [{"kind": "repo", "entity_type": "Service", "pattern": "/repos/([A-Za-z][A-Za-z0-9_.-]{2,80})", "name": "camel"}],
 "queue_kind": "team_queue"}
```

## Keys

Every key except `version` is optional. Any key not listed here refuses the profile.

| key | type | meaning |
|---|---|---|
| `version` | the integer `1` | the profile format; anything else (`2`, `"1"`, `1.0`, missing) refuses the profile |
| `org_mail_domains` | word list | mail domains whose local part is a person's login (`login@domain`); compared case-insensitively |
| `doc_tool_sources` | word list | `Source:` names of document tools, whose `Date:` is the page's last modification |
| `ticket_sources` | word list | `Source:` names that are ticket systems (beside `ticket`) |
| `ticket_id_words` | word list | words written before a ticket id (`tkt A123456789`) |
| `record_words` | word list | words naming a tracked record written with its number (`postmortem 414514`) |
| `away_words` | word list | extra words that say a person is away |
| `artifact_words` | word list | extra singular words naming a kind of tracked item (`rfc`, `change`) |
| `infra_words` | word list | extra single words naming a part of a service, an infrastructure unit (`nodepool`): `<service> <word>` is a part of the service, not a name of its own |
| `ticket_field_words` | word list | extra ticket field names a field-change notice names (`owning team`) |
| `meeting_bridge_domains` | word list | conferencing hosts whose URLs carry meeting passcodes; their passcodes are redacted before a document is stored, beside the base hosts (`zoom.us`, `webex.com`, `teams.microsoft.com`, `meet.google.com`) |
| `object_shapes` | list of shapes | identifier shapes beyond the generic ones |
| `anchor_patterns` | list of anchors | identity-anchor patterns beyond the generic ones, in priority order (after `ticket`) |
| `queue_kind` | string of `a-z` and `_` | the anchor kind of a ticket's `Assignee:` queue; default `queue` |
| `author_label_pattern` | regular expression with a capture group | a machine author's label: when the pattern matches a message's author, its first capture group is the author shown (a role inside an identity) |

A **word list** is a JSON list of strings. Each entry is trimmed and lower-cased when the profile is loaded; an entry that is empty
after trimming, or not a string, refuses the profile, as does a list that is not a list.

### `object_shapes`

`{"slot": S, "pattern": RX, "scope"?: "all" | "siblings"}`, no other keys. `slot` and `pattern` must be non-empty strings, and a
`scope` that is not one of the two strings is refused (D19: it is never read as `all`). Values that
match `pattern` fill the object slot `slot` of a row: two rows naming different values of one slot concern different objects.
`scope: all` (default) uses the shape for a row's object slots and for the sibling test; `siblings` only for the sibling test of the
recall's `later` join.

### `anchor_patterns`

`{"kind": K, "entity_type": T, "pattern": RX, "name"?: "camel" | "slug" | ""}`, no other keys. `kind` is a non-empty word of `a-z`
and `_`; `entity_type` one of `Person`, `Service`, `Team`, `Project`, `Concept`. `pattern` must compile and have at least one capture
group: the first group names an entity of `entity_type`, anchored under `kind`. `name: camel` keeps a captured name of three or more
characters that has a capital letter (a trailing `.`, `-` or `_` is cut); `slug` keeps it as written (a trailing `-` cut); an empty
or missing `name` keeps it unfiltered. Every value is a string: a `name` of another type is refused (D19), never read as empty.

## Regular expressions

`pattern` values are compiled with the Rust [`regex`](https://docs.rs/regex) crate, not Python `re`:

* no look-around (`(?=...)`, `(?<!...)`) and no backreferences; such a pattern refuses the profile;
* `\b`, `\w`, `\d` are Unicode-aware;
* matching is case-sensitive unless the pattern starts with `(?i)`; patterns are **not** lower-cased (only the word lists are);
* in JSON every backslash is doubled: `"\\bzone-[a-z]{2}[0-9]\\b"`.

`excludes.toml` and the `skip_*_rules` of `pull_sources.json` use Python `re` syntax instead ([pull-config.md](pull-config.md)).

## What the schema cannot check

The schema checks keys, types, enums and word shapes. Two rules need the code: that a `pattern` compiles in the Rust dialect, and
that an anchor `pattern` has a capture group. Validate a profile with the schema, then load it once (`TKS_SITE=site.json tks ...`)
and read standard error.
