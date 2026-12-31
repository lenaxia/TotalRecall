//! `tks-pull`: the pull tooling of TKS Level 2. It talks to no Level-1 code: it turns source items into
//! document files, screens them (exclusions, secrets; the `possible_hr` keyword screen was removed by HR-0) and keeps the pull marks.
//!
//! * [`make_doc`]: the text policy, header lines, thread / ticket composition, the screens, `build_document`, `make`
//! * [`html_to_text`]: HTML bodies -> text that keeps row, item and cell boundaries (`html.parser` port, HTML5 entities)
//! * [`state`]: `pull_state.json` marks and `known_ids`
//! * [`mcp`]: a read-only stdio MCP client (a [`mcp::Policy`] of allowed servers, tools and actions)
//! * [`fetch`]: the errors, `pull_sources.json`, the exclusion and drop rules, the metadata file of a fetched item
//! * [`sources`]: the sources of a daily run, named in `pull_sources.json`, and what each one is
//! * [`adapter`]: the source-adapter protocol client (an external command speaking `tks-source/1` JSON lines)
//! * [`automation`]: the one rule for automated items addressed to the owner, and deadline-with-a-consequence clauses (D47)
//! * [`inbox`]: the design-document drop folder, the built-in `drop_folder` adapter (BR-1)
//! * [`chatkey`]: chat document keys and message times
//! * [`pyrx`], [`pystr`], [`pyjson`], [`tz`], [`toml`]: the Python semantics the reference relies on (`re`, `str`, `json.dumps`,
//!   `zoneinfo`, `tks_agent.tomlmini`)

// Short names (`s`, `i`, `t`, `m`) mirror the reference's Python and the regex engine's conventions.
#![allow(clippy::many_single_char_names, clippy::similar_names)]

pub mod adapter;
pub mod automation;
pub mod chatkey;
#[cfg(test)]
mod class_tests;
#[cfg(test)]
mod class_torn_tail;
#[allow(clippy::unreadable_literal)]
pub mod entities;
pub mod fetch;
pub mod fetched;
pub mod html_to_text;
pub mod inbox;
#[cfg(test)]
mod inbox_class_tests;
pub mod make_doc;
pub mod mcp;
pub mod pyjson;
pub mod pyrx;
pub mod pystr;
pub mod redact;
pub mod sources;
pub mod state;
pub mod toml;
pub mod tz;
