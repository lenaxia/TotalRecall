//! G1P-6 parity / measurement driver (not shipped): for each JSON line `{key, q, asof, page}` of a file, the block of
//! `recall.relational` on a workspace, as a JSON line `{key, text, docs, candidates, us}`.
//!
//! `cargo run --release -p tks-recall --example g1_block -- <workspace> <questions.jsonl> <rules v5|v5.1> > out.jsonl`

#![allow(clippy::expect_used)] // a measurement driver: a bad input stops it

use serde_json::{Value, json};
use std::io::{BufRead, Write};
use tks_sdk::{Api, OpenOptions, Tks};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (ws, qs, rules) = (&a[1], &a[2], &a[3]);
    let tks = Tks::open(
        ws,
        &OpenOptions {
            read_only: true,
            ..OpenOptions::default()
        },
    )
    .expect("open");
    let backed = tks_recall::Backed(&tks);
    let out = std::io::stdout();
    let mut out = out.lock();
    for line in std::io::BufReader::new(std::fs::File::open(qs).expect("questions")).lines() {
        let r: Value = serde_json::from_str(&line.expect("line")).expect("json");
        let t = std::time::Instant::now();
        let v = backed
            .call(
                tks_recall::relational::RELATIONAL_OP,
                &json!({"question": r["q"], "as_of": r["asof"], "page": r["page"], "rules": rules, "force": true}),
            )
            .expect("block");
        let us = t.elapsed().as_micros();
        writeln!(out, "{}", json!({"key": r["key"], "text": v["text"], "docs": v["docs"], "candidates": v["candidates"], "edges": v["edges"], "us": us}))
            .expect("write");
    }
}
