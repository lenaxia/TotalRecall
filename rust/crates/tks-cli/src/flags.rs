//! A strict flag parser for the `serve`, `mcp` and `init` subcommands: `--name value`, `--name=value`, boolean switches. An unknown
//! flag is an error (a typo must not silently start a server without its token).

use std::collections::{HashMap, HashSet};

#[derive(Debug, Default)]
pub struct Flags {
    values: HashMap<String, String>,
    switches: HashSet<String>,
}

impl Flags {
    /// `valued`: flags that take a value; `switches`: flags that do not.
    pub fn parse(args: &[String], valued: &[&str], switches: &[&str]) -> Result<Self, String> {
        let mut flags = Self::default();
        let mut pos = 0;
        while pos < args.len() {
            let arg = &args[pos];
            let Some(body) = arg.strip_prefix("--") else {
                return Err(format!("unexpected argument {arg:?}"));
            };
            let (name, inline) = match body.split_once('=') {
                Some((key, value)) => (key, Some(value.to_string())),
                None => (body, None),
            };
            if switches.contains(&name) {
                if inline.is_some() {
                    return Err(format!("--{name} takes no value"));
                }
                flags.switches.insert(name.to_string());
            } else if valued.contains(&name) {
                let value = if let Some(value) = inline {
                    value
                } else {
                    pos += 1;
                    args.get(pos)
                        .cloned()
                        .ok_or_else(|| format!("--{name} needs a value"))?
                };
                flags.values.insert(name.to_string(), value);
            } else {
                return Err(format!("unknown flag --{name}"));
            }
            pos += 1;
        }
        Ok(flags)
    }

    pub fn value(&self, name: &str) -> Option<&str> {
        self.values.get(name).map(String::as_str)
    }

    pub fn switch(&self, name: &str) -> bool {
        self.switches.contains(name)
    }

    pub fn number<T: std::str::FromStr>(&self, name: &str) -> Result<Option<T>, String> {
        self.value(name)
            .map(|v| {
                v.parse::<T>()
                    .map_err(|_| format!("--{name}: {v:?} is not a valid number"))
            })
            .transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| (*x).to_string()).collect()
    }

    #[test]
    fn parses_values_switches_and_refuses_the_rest() {
        let f = Flags::parse(
            &a(&["--workspace", "w", "--bind=1.2.3.4:5", "--read-only"]),
            &["workspace", "bind"],
            &["read-only"],
        )
        .unwrap();
        assert_eq!(
            (f.value("workspace"), f.value("bind"), f.switch("read-only")),
            (Some("w"), Some("1.2.3.4:5"), true)
        );
        assert!(Flags::parse(&a(&["--bogus"]), &[], &[]).is_err());
        assert!(Flags::parse(&a(&["--workspace"]), &["workspace"], &[]).is_err());
        assert!(Flags::parse(&a(&["w"]), &["workspace"], &[]).is_err());
        assert!(Flags::parse(&a(&["--read-only=1"]), &[], &["read-only"]).is_err());
        let f = Flags::parse(&a(&["--n", "x"]), &["n"], &[]).unwrap();
        assert!(f.number::<u32>("n").is_err());
    }
}
