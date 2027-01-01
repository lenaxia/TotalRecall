# Document format

A TKS document is a UTF-8 text file that `tks agent add FILE` or `tks agent ingest PATH...` puts into a workspace through the
Level-1 operation `documents.put`. Pulled documents (`tks pull` / the daily) are written by make-doc in the same format and then
added with `tks agent add`. This page gives the text grammar the readers accept, where each document property comes from, and the
limits. Schemas: `doc/front_matter`, `doc/front_matter_written`, `doc/header_block`, `doc/document_args` (shared shapes in
`doc/common`).

Code: `rust/crates/tks-agent/src/pipeline.rs` (`read_front_matter`, `unquote`, `expand_paths_report`, `ingest`),
`rust/crates/tks-agent/src/add.rs` (`header_block`, `declared_kind`, `guess_kind`, `add`), `rust/crates/tks-agent/src/doc_args.rs`
(`doc_date`, `doc_title`, `guess_title`, `check_flags`, `front_fidelity`, `check_key`, `path_key`),
`rust/crates/tks-pull/src/make_doc.rs` (`front_matter`, `header_lines`, `build_document`), `rust/crates/tks-l1/src/ops.rs`
(`documents_put`).

## 1. Text grammar

```
document      = [ front-matter ] body
front-matter  = [ BOM ] "---" NL { fm-line NL } "---" ( NL | end of text )  ; NL = LF, CRLF or CR; the first "---" line after
                                                           ; the opening one closes it (the very next line: an empty block)
fm-line       = blank | key ":" ws* value | flag-item
key           = "date" | "fidelity" | "title" | "flags" | "external_key" | "kind"   ; exact, lower case
value         = { any character except LF }                ; stripped, then one matching pair of ' or " removed (rule 6)
flags-value   = [ "[" ] item { "," item } [ "]" ]          ; one outer [ ] removed, split on ",", items stripped and unquoted,
                                                           ; empty dropped; a whole list in one pair of quotes is unquoted first
flag-item     = ws* "-" ws+ item                           ; a YAML block list, only on the lines right after an empty "flags:"
blank         = { whitespace }                             ; skipped
body          = [ header-block ] rest
header-block  = header-line { LF header-line }             ; at most 40 lines; ends at the first line that is not a header-line
header-line   = ws* hkey ":" [ SP | TAB ]* hvalue ws*
hkey          = letter { letter | digit | "_" | "-" } { SP ( letter | digit | "_" | "-" ) { letter | digit | "_" | "-" } }  ; 1 to 31 characters, ASCII; casefolded
hvalue        = { any character except LF }                ; stripped
```

Rules the grammar alone does not say:

1. **Front matter.** It is recognised when the text begins with `---\n` (after an optional BOM and with CRLF or CR read as LF,
   rules 2 and 4) and a later `---` line closes it (rule 3). Every non-blank line inside is `key: value` with one of the six keys (key `[A-Za-z_]+`,
   matched case-sensitively). WSC-6: a `key: value` line naming any other key (`owner: rowan`, an upper-case `Date:`) is skipped
   with one warning naming its line number in the file (the opening `---` is line 1) and the line, and the rest of the block is
   still read: `tks agent add` prints `warning: front matter line N: unknown key ...` on stderr and lists it under `warnings` in
   its JSON result; `tks agent ingest` logs a `warning` event and lists it under the item's `warnings`. A block that holds no
   known key at all (prose between two rules, a pasted mail header) is not front matter and stays in the body silently; a block
   with a known key and a line that is not `key: value` also stays in the body, with one warning naming that line.
2. **Line ends.** WSC-5: when the first line is `---` followed by any line end (LF, CRLF or a lone CR), the whole text is read
   with every CRLF and lone CR as LF, so a CRLF or CR front matter (or an LF opening line over CRLF lines) is read like an LF one
   and the body is returned with LF line ends. The header block reads CRLF as LF. `documents.put` stores the text with every CRLF
   and lone CR turned into LF.
3. **Closing line.** The block ends at the first line after the opening one that is exactly `---`. WSC-4: `---\n---\n` is an
   empty front matter (no key; the body starts after it, a later `---` rule in the body stays there). WSC-8: a closing `---` at
   the very end of the text, with no line end after it, closes the block too (the body is then empty).
4. **Byte order mark.** WSC-7: one leading UTF-8 BOM is dropped before the front matter is looked for.
5. **Repeated key.** The last occurrence wins. In the header block the FIRST occurrence wins.
6. **Quotes.** WSC-9: a value written in one matching pair of quotes loses that pair, YAML style: `title: "Plan"` and
   `title: 'Plan'` give `Plan`; inside single quotes `''` is one `'` (`'Orla''s plan'`), inside double quotes `\"` is `"` and `\\`
   is `\`. Any other value is kept as written: `title: 'Q3' plan` gives `'Q3' plan`, `Plan "B"` stays, a lone `"` stays.
   WSC-10: each flags item is unquoted the same way, inline (`flags: ["draft", 'sensitive']`, `flags: "draft, sensitive"`) or
   as a YAML block list after an empty `flags:` line:

   ```
   ---
   title: Depot move
   flags:
     - draft
     - 'sensitive'
   ---
   ```
7. **The header block ends at the first blank line** (a blank line is not a header line). Its lines stay in the document text;
   they are chunked and read like the rest.

Example, as make-doc writes a pulled e-mail:

```
---
external_key: thread-77a1
date: 2030-06-03
fidelity: RAW_TRANSCRIPT
title: Orchard API cutover
---
Source: email
Id: thread-77a1
Subject: Orchard API cutover
From: Ada Brook
Date: 2030-06-03

--- Ada Brook @ 2030-06-03T10:00:00Z
The cutover moves to Thursday.
```

### What make-doc writes

`front_matter()`: `---`, `external_key`, `date`, `fidelity`, then `flags: a, b` when there are flags (sorted, possible_hr removed),
then `title: <subject on one line>` when the subject is non-empty, then `---`. It never writes `kind`. WSC-9: an `external_key`
or `title` that starts or ends with `'` or `"` is written in single quotes with each `'` doubled (`make_doc::fm_value`), so rule 6
reads back exactly the value; every other value is written as is.
`header_lines()`: `Source:`, `Id:`, `Subject:`, `From:` (`unknown` when empty; a ticket adds ` (requester: R)`), `Date:`
(a calendar day, else the pull is refused), then for tickets `Assignee:` / `Requester:` and for slack `Channel:` / `Url:` when
they have a value, then one blank line. Schema of the parsed front matter: `doc/front_matter_written`.

## 2. Where each property comes from

D21: `add` and `ingest` take each property by the same rule (`rust/crates/tks-agent/src/doc_args.rs`), so the same file stores the
same document through either command; the rows marked "add only" are what only add has.

| property | rule (first that gives a value) |
|---|---|
| date | `--date` (must be YYYY-MM-DD) > front matter `date` (must be YYYY-MM-DD) > the header block's `Date:` / `Sent:` / `Created:` / `Meeting date:` (first key that holds an ISO date, else an RFC 2822 date) > the file name (`YYYY-MM-DD`, else `YYYYMMDD`, digit-bounded) > the file's mtime (UTC) > today (local day) for a pasted text (add's stdin). `date_source`: `argument`, `front_matter`, `header`, `file_name`, `file_mtime`, `today`. Only the header block counts: a `Date:` line further down the body (a quoted mail) or a date in a line of prose is document text, not the document's date. |
| title | `--title` (add only) > front matter `title` > the header block's `Subject:` > a first non-empty line (of the first 10) starting with `#`; cut to 200 characters; credentials redacted > none |
| flags | `--flag` ∪ `[defaults] flags` (ingest) ∪ front matter `flags`; the whole set is checked against the document flags; `possible_hr` is accepted and dropped (HR-0) |
| fidelity | front matter `fidelity` (checked) > add: the kind's fidelity; ingest: `--fidelity` > `[defaults] fidelity` of tks-agent.toml (STT_SUMMARY) |
| external_key | `--external-key` (add only) > front matter `external_key` (at most 512 characters) > ingest: the path relative to `--key-root` (refused outside it) > the canonical path; a path key over 512 characters becomes `sha256:<64 hex of the key>`; add's stdin: `paste:<32 hex of sha256(text)>` |
| kind (add only) | `--kind` > front matter `kind` > header `kind:` > header `source:` (each through the kind words, §3) > guessed (§3). `kind_source`: `argument`, `front_matter`, `header`, `inferred` |
| doc_id | add: `<prefix>-YYYYMMDD-NN`, the first free NN from 01 (prefix of the kind, date of the document), a key already known reuses its document; ingest: chosen by documents.put |
| text | the body after the front matter, credentials redacted (`redact_for_store`) |

A front-matter value one of the rules refuses (an unknown flag, a fidelity outside the four, a date not YYYY-MM-DD, a key over 512
characters): `add` exits 2 naming it; `ingest` counts the file `skipped.bad_front_matter`, lists it in `skips` with the value named
and goes on with the next file. A bad `--date` or `--flag` refuses the whole command before any file is read.

## 3. Kind vocabularies

Three vocabularies meet:

| pull kind (`make_doc::KINDS`) | `Source:` header written | add kind | add prefix | fidelity |
|---|---|---|---|---|
| design_doc | `design` | design | dd | DESIGN_DOC |
| email | `email` | mail | em | RAW_TRANSCRIPT |
| meeting_summary | `meeting-summary` | meeting | ms | STT_SUMMARY |
| ticket | `ticket` | ticket | tk | RAW_TRANSCRIPT |
| slack | `slack` | slack | sl | RAW_TRANSCRIPT |
| (none) | | transcript | tr | RAW_TRANSCRIPT |
| (none) | | note | nt | STT_SUMMARY |

`tks agent add --kind` takes an add kind or the pull kind of the same row as its alias (`email` = mail, `meeting_summary` = meeting,
`design_doc` = design; `tks-agent/src/add.rs` `KIND_ALIASES`); any other spelling is refused with both lists.

An adapter may override the `Source:` header (`header_source` or `source`, a short word) and the file prefix (`name_prefix`). The
`Source:` word never decides the kind of a pulled document (D18): make-doc writes its add kind into the front matter as `kind`
(`meta.add_kind`, else the source's `add_kind`, else the add kind of the pull kind in the table above), and `tks add` reads the front
matter first. The daily also passes the source's `add_kind` as `--kind` when it has one.

**Kind words** (front matter `kind`, header `kind:` and `source:`): the value is casefolded, runs of whitespace, `_` and `-` become
one space, and the whole value, else its first word, is looked up:
ticket ← `ticket`, `issue`, `bug`, `incident`, `case`, `task`; mail ← `mail`, `email`, `e mail`, `message`; meeting ← `meeting`,
`meeting summary`, `meeting notes`, `minutes`, `sync`; transcript ← `transcript`, `call transcript`, `meeting transcript`;
design ← `design`, `design doc`, `design document`, `doc`, `document`, `spec`, `one pager`; note ← `note`, `notes`;
slack ← `slack`. A value that maps to nothing is ignored (no error) and the next source is tried.

**Guessed kind** (no declared kind), from the first 25 lines' `key:` prefixes (lower-cased) and the text: `from` and `subject` →
mail; one of `ticket`, `issue`, `ticket id`, `issue id` with one of `status`, `severity`, `priority`, `assignee` → ticket; at least
8 speaker turns making half of the first 200 non-blank lines → transcript; a meeting word in the title or first line, or an
`attendees`/`participants` key → meeting; over 8000 characters with 5 or more `#` lines → design; else note.

## 4. Files, size and encoding

* `ingest DIR` walks the directory recursively, keeps files whose suffix (lower-cased) is `.md`, `.txt`, `.text`, `.markdown`,
  `.eml`, `.log`, `.csv`, `.html`, `.htm`, `.json` or none, and sorts the result. A file named on the command line is taken
  whatever its suffix or name. `.eml`, `.html` and `.json` are read as plain text (no MIME or HTML decoding). D22: the walk enters
  each directory once (by device and inode), so a link cycle ends; every entry it does not take is counted under
  `skipped.<reason>` and listed in `skips` (`path`, `reason`, `detail`; the text output prints one `skipped <reason>: <path>` line
  each). Reasons: `hidden` (a name starting with `.`; a hidden directory once, not walked), `suffix` (another suffix),
  `symlink_loop` (a link to the directory itself or one above it, or a link that resolves to itself), `duplicate_dir` (a link to a
  directory already walked under another path; its files are stored once, under the first path), `missing` (a dangling link, or a
  named file that does not exist), `unreadable` (no permission, a read error; a directory too), `not_a_file` (a socket, a FIFO),
  and per file `too_large`, `not_text`, `bad_front_matter`, `other` (documents.put refused it). A link to a directory outside the
  walked one is followed. The five counters `changed`, `not_text`, `too_large`, `missing`, `other` are always present; the others
  only when they count something.
* A file over 1 MiB (1,048,576 bytes) is skipped by ingest (`skipped.too_large`) and refused by add. `documents.put` refuses text
  over 1,048,576 characters (TOO_LARGE).
* The file must be valid UTF-8 (ingest: `skipped.not_text`; add: refused); a file that cannot be read is `skipped.unreadable`. A text that is only whitespace after the front matter
  is skipped (ingest) or refused (add).

## 5. What documents.put accepts

Schema `doc/document_args`: `external_key` 1..512 characters; `text` non-blank, at most 1,048,576 characters; `date` YYYY-MM-DD by
shape (any Unicode decimal digits; the day is not checked); `fidelity` one of DESIGN_DOC, RAW_TRANSCRIPT, STT_SUMMARY, DERIVED
(STT_SUMMARY when absent); `flags` distinct document flags, at most 8 after `possible_hr` is dropped; `title` any string, an
empty one ignored; `doc_id` any string; `revision` an integer >= 1; `idempotency_key` 8..128 of `[A-Za-z0-9._:-]`. Any other key
is refused (`unknown request key(s)`).
