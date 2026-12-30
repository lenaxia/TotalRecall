//! The argument parsing of Python's `argparse` (3.9) for one parser tree described as data (`data/api_cli.json`, written from the
//! reference's parsers by `rust/tools/gen_cli_spec.py`), so a command line gets the reference's defaults, usage, help and error texts.
//!
//! Covered: optionals (`--name value`, `--name=value`, a unique prefix of a long option), `store` / `store_true` / `store_false` /
//! `append` / `help`, `type=int` / `type=float`, `choices`, positionals with `nargs` None or `?`, optionals with `nargs="*"` and `required=True`, one
//! subparsers action, `--`, negative numbers as
//! values, `the following arguments are required`, `expected one argument`, `invalid int value`, `invalid choice`, `ambiguous option`
//! and `unrecognized arguments` (reported by the main parser, as argparse does).

#![allow(clippy::many_single_char_names, clippy::too_many_lines)] // argparse's own walk, kept in one function

use serde_json::{Map, Value, json};

/// What a parse ended with: the namespace (`dest -> value`, the subcommand under the subparsers' dest), or the text and exit status argparse
/// would print and exit with.
#[derive(Debug)]
pub enum Parsed {
    Args(Map<String, Value>),
    Exit {
        code: u8,
        stdout: String,
        stderr: String,
    },
}

fn actions(p: &Value) -> &[Value] {
    p.get("actions")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or_default()
}

fn flags(a: &Value) -> Vec<&str> {
    a.get("flags")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

/// The name of an action in a message: its option strings joined by `/`, else its metavar, else its dest.
fn name(a: &Value) -> String {
    let f = flags(a);
    if !f.is_empty() {
        return f.join("/");
    }
    a.get("metavar")
        .and_then(Value::as_str)
        .map_or_else(|| s(a, "dest").to_string(), str::to_string)
}

fn is_negative_number(t: &str) -> bool {
    let Some(rest) = t.strip_prefix('-') else {
        return false;
    };
    if !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    rest.split_once('.').is_some_and(|(a, b)| {
        a.bytes().all(|x| x.is_ascii_digit()) && !b.is_empty() && b.bytes().all(|x| x.is_ascii_digit())
    })
}

fn looks_like_option(t: &str) -> bool {
    t.len() > 1 && t.starts_with('-') && !is_negative_number(t)
}

/// Python `int(text)`: surrounding whitespace, a sign, underscores between digits.
fn py_int(t: &str) -> Option<i64> {
    let t = t.trim();
    let (neg, body) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    if body.is_empty() || body.starts_with('_') || body.ends_with('_') || body.contains("__") {
        return None;
    }
    let digits: String = body.chars().filter(|c| *c != '_').collect();
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: i64 = digits.parse().ok()?;
    Some(if neg { -n } else { n })
}

/// Python `float(text)` for a finite value: surrounding whitespace, a sign, digits with underscores between them, a fraction, an exponent
/// (`inf` / `nan` are refused: a threshold is a finite number).
fn py_float(t: &str) -> Option<f64> {
    let t = t.trim();
    let ok = !t.is_empty()
        && t.bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.' | b'e' | b'E' | b'_'))
        && !t.starts_with('_')
        && !t.ends_with('_')
        && !t.contains("__")
        && !t.contains("_.")
        && !t.contains("._");
    if !ok {
        return None;
    }
    t.replace('_', "").parse::<f64>().ok().filter(|x| x.is_finite())
}

fn choice_list(c: &[Value]) -> String {
    c.iter()
        .map(tks_core::pyval::py_repr)
        .collect::<Vec<_>>()
        .join(", ")
}

struct Fail {
    /// the parser whose usage and prog the message carries
    parser: Value,
    message: String,
}

fn exit_error(top: &Value, f: &Fail) -> Parsed {
    let p = if f.parser.is_null() { top } else { &f.parser };
    Parsed::Exit {
        code: 2,
        stdout: String::new(),
        stderr: format!("{}{}: error: {}\n", s(p, "usage"), s(p, "prog"), f.message),
    }
}

/// Convert and check one value of an action.
fn value_of(p: &Value, a: &Value, raw: &str) -> Result<Value, Fail> {
    let v = if a.get("type").and_then(Value::as_str) == Some("int") {
        match py_int(raw) {
            Some(n) => json!(n),
            None => {
                return Err(Fail {
                    parser: p.clone(),
                    message: format!(
                        "argument {}: invalid int value: {}",
                        name(a),
                        tks_core::pyval::py_repr_str(raw)
                    ),
                });
            }
        }
    } else if a.get("type").and_then(Value::as_str) == Some("float") {
        match py_float(raw) {
            Some(x) => json!(x),
            None => {
                return Err(Fail {
                    parser: p.clone(),
                    message: format!(
                        "argument {}: invalid float value: {}",
                        name(a),
                        tks_core::pyval::py_repr_str(raw)
                    ),
                });
            }
        }
    } else {
        json!(raw)
    };
    if let Some(c) = a.get("choices").and_then(Value::as_array)
        && !c.contains(&v)
    {
        return Err(Fail {
            parser: p.clone(),
            message: format!(
                "argument {}: invalid choice: {} (choose from {})",
                name(a),
                tks_core::pyval::py_repr(&v),
                choice_list(c)
            ),
        });
    }
    Ok(v)
}

/// Parse `args` with parser `p` into `ns`; unknown options go to `extras`. `Ok(Some(text))` = help was asked for.
fn parse_into(
    p: &Value,
    args: &[String],
    ns: &mut Map<String, Value>,
    extras: &mut Vec<String>,
) -> Result<Option<String>, Fail> {
    for a in actions(p) {
        let dest = s(a, "dest");
        match s(a, "kind") {
            "help" => {}
            // `if not hasattr(ns, dest): setattr(ns, dest, action.default)`: the FIRST action naming a dest sets its default, as
            // recorded (a `store_true` with `default=None` stays None; a plain one records False)
            _ => {
                ns.entry(dest.to_string())
                    .or_insert_with(|| a.get("default").cloned().unwrap_or(Value::Null));
            }
        }
    }
    let positionals: Vec<&Value> = actions(p).iter().filter(|a| flags(a).is_empty()).collect();
    // dests of the optionals given (for `required=True` optionals)
    let mut seen: Vec<String> = Vec::new();
    let mut next_pos = 0usize;
    let mut i = 0usize;
    let mut only_positionals = false;
    while i < args.len() {
        let arg = &args[i];
        if !only_positionals && arg == "--" {
            only_positionals = true;
            i += 1;
            continue;
        }
        if !only_positionals && looks_like_option(arg) {
            let (opt, explicit) = match arg.split_once('=') {
                Some((o, v)) if arg.starts_with("--") => (o.to_string(), Some(v.to_string())),
                _ => (arg.clone(), None),
            };
            let exact = actions(p).iter().find(|a| flags(a).contains(&opt.as_str()));
            let found = match exact {
                Some(a) => Some(a),
                None if opt.starts_with("--")
                    && p.get("allow_abbrev").is_none_or(|v| v.as_bool() != Some(false)) =>
                {
                    let m: Vec<&Value> = actions(p)
                        .iter()
                        .filter(|a| flags(a).iter().any(|f| f.starts_with(&opt)))
                        .collect();
                    match m.len() {
                        0 => None,
                        1 => Some(m[0]),
                        _ => {
                            let names: Vec<String> = m
                                .iter()
                                .flat_map(|a| {
                                    flags(a)
                                        .into_iter()
                                        .filter(|f| f.starts_with(&opt))
                                        .map(str::to_string)
                                })
                                .collect();
                            return Err(Fail {
                                parser: p.clone(),
                                message: format!("ambiguous option: {opt} could match {}", names.join(", ")),
                            });
                        }
                    }
                }
                None => None,
            };
            let Some(a) = found else {
                extras.push(arg.clone());
                i += 1;
                continue;
            };
            let dest = s(a, "dest").to_string();
            match s(a, "kind") {
                "help" => return Ok(Some(s(p, "help").to_string())),
                k @ ("store_true" | "store_false") => {
                    if let Some(v) = explicit {
                        return Err(Fail {
                            parser: p.clone(),
                            message: format!(
                                "argument {}: ignored explicit argument {}",
                                name(a),
                                tks_core::pyval::py_repr_str(&v)
                            ),
                        });
                    }
                    ns.insert(dest, json!(k == "store_true"));
                }
                _ if a.get("nargs").and_then(Value::as_str) == Some("*") => {
                    // `nargs="*"`: every following argument up to the next option (none is a valid empty list)
                    let mut vals: Vec<Value> = Vec::new();
                    if let Some(v) = explicit {
                        vals.push(value_of(p, a, &v)?);
                    } else {
                        while let Some(v) = args.get(i + 1) {
                            if looks_like_option(v) && !only_positionals {
                                break;
                            }
                            vals.push(value_of(p, a, v)?);
                            i += 1;
                        }
                    }
                    seen.push(dest.clone());
                    ns.insert(dest, Value::Array(vals));
                }
                kind => {
                    seen.push(dest.clone());
                    let raw = if let Some(v) = explicit {
                        v
                    } else {
                        match args.get(i + 1) {
                            Some(v) if !looks_like_option(v) || only_positionals => {
                                i += 1;
                                v.clone()
                            }
                            _ => {
                                return Err(Fail {
                                    parser: p.clone(),
                                    message: format!("argument {}: expected one argument", name(a)),
                                });
                            }
                        }
                    };
                    let v = value_of(p, a, &raw)?;
                    if kind == "append" {
                        let e = ns.entry(dest).or_insert(Value::Null);
                        if !e.is_array() {
                            *e = json!([]);
                        }
                        if let Some(x) = e.as_array_mut() {
                            x.push(v);
                        }
                    } else {
                        ns.insert(dest, v);
                    }
                }
            }
            i += 1;
            continue;
        }
        // a positional
        let Some(a) = positionals.get(next_pos) else {
            extras.push(arg.clone());
            i += 1;
            continue;
        };
        next_pos += 1;
        if s(a, "kind") == "subparsers" {
            let choices = a
                .get("choices")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            if !choices.contains(&json!(arg)) {
                return Err(Fail {
                    parser: p.clone(),
                    message: format!(
                        "argument {}: invalid choice: {} (choose from {})",
                        name(a),
                        tks_core::pyval::py_repr_str(arg),
                        choice_list(&choices)
                    ),
                });
            }
            ns.insert(s(a, "dest").to_string(), json!(arg));
            let sub = a
                .pointer(&format!("/parsers/{}", arg.replace('~', "~0").replace('/', "~1")))
                .cloned()
                .unwrap_or(Value::Null);
            return parse_into(&sub, &args[i + 1..], ns, extras);
        }
        let v = value_of(p, a, arg)?;
        ns.insert(s(a, "dest").to_string(), v);
        i += 1;
    }
    // argparse reports the required actions not seen in the order they were added, optionals and positionals alike
    let given: Vec<&Value> = positionals.iter().take(next_pos).copied().collect();
    let missing: Vec<String> = actions(p)
        .iter()
        .filter(|a| a.get("required").and_then(Value::as_bool).unwrap_or(false))
        .filter(|a| {
            if flags(a).is_empty() {
                !given.iter().any(|g| std::ptr::eq(*g, *a))
                    && a.get("nargs").and_then(Value::as_str) != Some("?")
            } else {
                !seen.iter().any(|d| d == s(a, "dest"))
            }
        })
        .map(name)
        .collect();
    if !missing.is_empty() {
        return Err(Fail {
            parser: p.clone(),
            message: format!("the following arguments are required: {}", missing.join(", ")),
        });
    }
    Ok(None)
}

/// Parse `args` with the parser tree `top`.
#[must_use]
pub fn parse(top: &Value, args: &[String]) -> Parsed {
    let mut ns = Map::new();
    let mut extras = Vec::new();
    match parse_into(top, args, &mut ns, &mut extras) {
        Ok(Some(help)) => Parsed::Exit {
            code: 0,
            stdout: help,
            stderr: String::new(),
        },
        Ok(None) if !extras.is_empty() => exit_error(
            top,
            &Fail {
                parser: Value::Null,
                message: format!("unrecognized arguments: {}", extras.join(" ")),
            },
        ),
        Ok(None) => Parsed::Args(ns),
        Err(f) => exit_error(top, &f),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_ints_and_negative_numbers() {
        assert_eq!(py_int(" +1_0 "), Some(10));
        assert_eq!(py_int("1__0"), None);
        assert_eq!(super::py_float(" 0.5 "), Some(0.5));
        assert_eq!(super::py_float("1e-1"), Some(0.1));
        assert_eq!(super::py_float("x"), None);
        assert!(is_negative_number("-3") && is_negative_number("-.5") && !is_negative_number("-x"));
    }

    /// `argparse` sets each dest once, from the FIRST action naming it: `--possible-hr` (`store_true`, default None) and
    /// `--no-possible-hr` (`store_false`, default True) share `possible_hr`, which stays None when neither is given.
    #[test]
    fn a_dest_takes_the_default_of_its_first_action() {
        let act = |f: &str, d: &str, k: &str, def: Value| json!({"flags": [f], "dest": d, "kind": k, "nargs": 0, "type": null, "choices": null, "default": def, "required": false, "metavar": null});
        let p = json!({"prog": "t", "usage": "usage: t\n", "help": "usage: t\n", "allow_abbrev": true, "actions": [
            act("--possible-hr", "possible_hr", "store_true", Value::Null),
            act("--no-possible-hr", "possible_hr", "store_false", json!(true)),
            act("--json", "json", "store_true", json!(false)),
        ]});
        let Parsed::Args(ns) = parse(&p, &[]) else {
            panic!("not parsed")
        };
        assert_eq!(
            (ns["possible_hr"].clone(), ns["json"].clone()),
            (Value::Null, json!(false))
        );
        let Parsed::Args(ns) = parse(&p, &["--no-possible-hr".to_string()]) else {
            panic!("not parsed")
        };
        assert_eq!(ns["possible_hr"], json!(false));
    }
}
