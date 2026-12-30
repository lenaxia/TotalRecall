//! The published request schemas of the Level-1 operations (`spec/schemas/api/ops/<op>.request.schema.json`) against the
//! dispatcher's OPS table: the same keys, the same required keys.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // a test fails by panicking

use std::collections::BTreeSet;
use tks_l1::OPS;
use tks_schema::load;

#[test]
fn spec_every_operation_request_schema_has_the_keys_of_ops() {
    let mut out = Vec::new();
    for d in OPS {
        let s = load(&format!("api/ops/{}.request.schema.json", d.name)).unwrap();
        let props: BTreeSet<String> = s["properties"]
            .as_object()
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
        let mut want: BTreeSet<String> = d
            .required
            .iter()
            .chain(d.optional)
            .map(|k| (*k).to_string())
            .collect();
        let extra: BTreeSet<String> = ["idempotency_key", "actor"]
            .iter()
            .map(|k| (*k).to_string())
            .collect();
        let props_core: BTreeSet<String> = props.difference(&extra).cloned().collect();
        want = want.difference(&extra).cloned().collect();
        if props_core != want {
            out.push(format!("{}: schema {props_core:?} vs OPS {want:?}", d.name));
        }
        let req: BTreeSet<String> = s["required"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str())
                    .filter(|k| *k != "idempotency_key")
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let want_req: BTreeSet<String> = d.required.iter().map(|k| (*k).to_string()).collect();
        if req != want_req {
            out.push(format!("{}: required {req:?} vs OPS {want_req:?}", d.name));
        }
    }
    assert!(out.is_empty(), "{out:#?}");
}
