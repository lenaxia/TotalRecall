//! `tks-passes-cli`: the `tks passes` command line as a library ([`passes::run_on`]: on a given workspace, writing to given streams,
//! so a harness runs it in process with the session's policies and clock), and the argparse-tree parser the CLIs share ([`argparse`]).

#![forbid(unsafe_code)]

pub mod argparse;
pub mod passes;

pub use passes::{SystemExitStr, run, run_on};
