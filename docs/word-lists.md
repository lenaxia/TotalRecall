# Word lists

Some rules need to know whether a word is ordinary English. A user can supply word lists in two places: dictionary files for the
alias guard, and the backlog policy's word lists. Every other list the rules use is compiled into the code and is not a user file.

## 1. Dictionary files of the alias guard

The alias guard (`rust/crates/tks-registry/src/alias_guard.rs`) refuses a one-word alias that is a dictionary word (or one whose
stem, after removing one of `'s`, `ers`, `ing`, `es`, `ed`, `er`, `ly`, `s`, `d`, is a dictionary word of at least 3 characters),
unless the alias is specific for another reason (two words, an acronym, a digit, an inner capital, `-_@.`, the entity's own id or
name, a capitalised alias of a Person, or listed in `allow`).

Files: `word_files` in `config/alias_guard.json` (docs/workspace-config.md §5; the configuration directory is `<root>/config`,
else `<corpus>/config`, §1.1). Default:
`/usr/share/hunspell/en_US.dic` and `/usr/share/dict/words`, whichever exist. Giving `word_files` replaces the default list.
The defaults are host files, so the outcome depends on the machine; see docs/workspace-config.md §5 (host dependency,
`TKS_DICT_ROOT`, the `tks check` warning).

Format, as `read_words` reads it (`alias_guard.rs:191` `word_of_line`, D32):

* the file is read as bytes and decoded as UTF-8, an invalid sequence becoming U+FFFD; a file that cannot be read gives no words;
* one entry per line (LF, or CRLF);
* surrounding whitespace is removed; a line that then starts with `#` is a comment and gives no entry;
* the entry is the text before the first `/`, TAB or space (a hunspell `.dic` affix field such as `walk/USDG` gives `walk`, the
  morphological fields of `walk\tpo:verb` give `walk`); a `#` inside an entry is part of it (`team#1`);
* an empty entry, or one made only of numeric characters (the word count on the first line of a `.dic` file), is skipped;
* the entry is casefolded; matching is case-insensitive;
* a file is read once per process (the words are cached by path).

`extra_words` adds single words without a file; `allow` takes aliases out of the check. The built-in common-word list
(`BUILTIN_COMMON`) is always added, so a workspace without any dictionary file still refuses the most frequent words.

Example `words/team.dic` (relative to the directory holding `alias_guard.json`):

```
3
# team words
lantern
orchard/S
relay	po:noun
```

## 2. Backlog word lists (policy)

`policies.poc.backlog` (docs/workspace-config.md §3.1) can replace three built-in lists. Each is a JSON list of words; an empty
or absent list keeps the built-in one; a non-empty list replaces it entirely (it does not add to it); words are lower-cased:

| key | replaces | used by |
|---|---|---|
| `task_verbs` | the action verbs of the task-phrase lexicon (`Lexicon.verbs`, `tks-ontology/src/rules/phrases.rs:87`) | task-phrase guard and promotion gate (`tks-triage/src/backlog.rs:128`) |
| `work_verbs` | the work verbs of the descriptive-phrase rule | `tks-review/src/backlog.rs:104` |
| `work_nouns` | the work nouns of the descriptive-phrase rule | `tks-review/src/backlog.rs:105` |

`Lexicon::with` can also replace the activity nouns and state words, but no policy key reaches it: `BacklogPolicy` has no such
fields and refuses unknown keys.

## 3. Built-in lists (not user files)

Compiled into the code and changed only by a code change: `BUILTIN_COMMON` (alias guard), `ACTION_VERBS`, `FUNCTION_WORDS`,
`ACTIVITY_NOUNS`, `STATE_WORDS` (task-phrase lexicon), `WORK_VERBS`, `WORK_NOUNS` (backlog), `KIND_WORDS` and the meeting words
(document kinds, docs/document-format.md §3), and the default holiday calendar (replaceable by `config/holidays.json`).
