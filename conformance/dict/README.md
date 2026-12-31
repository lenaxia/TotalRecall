# Vendored dictionary of the conformance runner

`usr/share/hunspell/en_US.dic` is the hunspell en_US dictionary of Debian package `hunspell-en-us` (source `scowl`
2020.12.07-2), byte for byte (sha256 `829a043cf078d1e80e886289a13823454977f442a239a859d2133ea61944aa60`). The conformance
goldens were made on a host where this was the ONLY dictionary of the alias guard (`/usr/share/dict/words` absent).

`conformance-rs` uses this directory as the dictionary root of every session (DECISIONS PE-1): the alias guard's DEFAULT word
files (`/usr/share/hunspell/en_US.dic`, `/usr/share/dict/words`) are read under it (in-process via
`tks_registry::alias_guard::pin_dict_root`, and for the `tks` subprocesses of `cli.session` via env `TKS_DICT_ROOT`), while
rules still record the logical path (`word_sources: ["/usr/share/hunspell/en_US.dic"]`). The results therefore do not depend on
the host's dictionaries. There is deliberately no `usr/share/dict/words` here.

Only the `.dic` file is vendored (`read_words` reads the word before each `/`; the affix file is not used).

## License

SCOWL / hunspell en_US is permissively licensed (no copyleft): "Permission to use, copy, modify, distribute and sell these word
lists, the associated scripts, the output created from the scripts, and its documentation for any purpose is hereby granted
without fee, provided that the above copyright notice appears in all copies and that both that copyright notice and this
permission notice appear in supporting documentation." Copyright 2000-2011 Kevin Atkinson, with the notices of the
included sources (Moby lexicon: public domain; WordNet; UK English Wordlist; Ispell; ...). The full Debian copyright file, which
these terms require to travel with the list, is `COPYRIGHT-hunspell-en-us` next to this README.
