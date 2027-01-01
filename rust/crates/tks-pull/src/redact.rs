//! SEC-1: meeting-bridge credentials are replaced by `[REDACTED]` before a document is stored (USER DECISION via the orchestrator,
//! 2026-12-16: "keep secrets out", redact rather than drop the mail). The meeting id, the time and every other word stay.
//!
//! What is redacted (narrow on purpose; each rule has positive and negative tests below):
//! - the value of a `Passcode:` / `Pass code:` / `Meeting password:` / `Meeting passcode:` / `PIN:` / `Meeting PIN:` label (a colon
//!   or `=` is required, so "pass code review" or "PIN the ticket" never match);
//! - the value of a `Password:` / `Pwd:` label, only in a document that carries a conference bridge (a URL of a meeting-bridge host: [`BRIDGE_DOMAINS`] and the site profile's `meeting_bridge_domains`, or
//!   a "Conference Bridge" / "Join by Telephone" / "dial-in" block); elsewhere a password line is left to the `[secrets]` exclusion;
//! - the `pwd=`, `passcode=`, `password=` and `tk=` query parameters of meeting-bridge URLs;
//! - the participant passcode of a one-tap dial string (`,,<meeting id>#,,,,*<passcode>#`): the `*<digits>#` part only, so the
//!   meeting id before it stays.

use regex::{Captures, Regex};
use std::sync::OnceLock;
use tks_core::SortDyn;

/// The replacement text.
pub const REDACTED: &str = "[REDACTED]";

struct Rules {
    label: Regex,
    password: Regex,
    bridge: Regex,
    url: Regex,
    param: Regex,
    dial: Regex,
}

/// The meeting-bridge hosts every profile knows (common public conferencing services, and invented hosts for tests); the site
/// profile's `meeting_bridge_domains` add the ones an organisation uses.
pub const BRIDGE_DOMAINS: [&str; 6] = [
    "zoom.us",
    "webex.com",
    "teams.microsoft.com",
    "meet.google.com",
    "meet.example.com",
    "meet.example.org",
];

fn bridge_alternation() -> String {
    BRIDGE_DOMAINS
        .iter()
        .map(|d| (*d).to_string())
        .chain(tks_site::site().meeting_bridge_domains.iter().cloned())
        .map(|d| regex::escape(&d))
        .collect::<Vec<_>>()
        .join("|")
}

fn rules() -> &'static Rules {
    static R: OnceLock<Rules> = OnceLock::new();
    tks_site::cached(&R, || {
        let hosts = bridge_alternation();
        Rules {
        // `<label>: <value>` where the value is one token, optionally followed by digit groups ("1234 5678 90")
        label: Regex::new(
            r"(?i)\b((?:meeting\s+)?(?:passcode|pass\s+code|meeting\s+password|pin)\s*[:=]\s*)([^\s\[]+(?:[ \t]+\d+)*)",
        )
        .unwrap_or_else(|_| unreachable!("constant pattern")),
        password: Regex::new(r"(?i)\b((?:password|pwd)\s*[:=]\s*)([^\s\[]+)")
            .unwrap_or_else(|_| unreachable!("constant pattern")),
        bridge: Regex::new(&format!(
            r"(?i)(?:{hosts})/|conference bridge|join by telephone|dial-in|dial in number"
        ))
        .unwrap_or_else(|_| unreachable!("constant pattern")),
        url: Regex::new(&format!(r#"(?i)https?://[^\s<>"'\])]*(?:{hosts})[^\s<>"'\])]*"#))
            .unwrap_or_else(|_| unreachable!("constant pattern")),
        param: Regex::new(r"(?i)([?&;](?:pwd|passcode|password|tk)=)([^&#\s\[\]]+)")
            .unwrap_or_else(|_| unreachable!("constant pattern")),
        dial: Regex::new(r",,\d{6,}#,*\*(\d{4,})#").unwrap_or_else(|_| unreachable!("constant pattern")),
        }
    })
}

/// `text` with every meeting-bridge credential replaced by [`REDACTED`], and how many values were replaced.
#[must_use]
pub fn redact_secrets(text: &str) -> (String, usize) {
    let r = rules();
    let mut n = 0usize;
    let mut out = r
        .url
        .replace_all(text, |c: &Captures<'_>| {
            r.param
                .replace_all(&c[0], |p: &Captures<'_>| {
                    n += 1;
                    format!("{}{REDACTED}", &p[1])
                })
                .into_owned()
        })
        .into_owned();
    out = r
        .dial
        .replace_all(&out, |c: &Captures<'_>| {
            n += 1;
            let m = c.get(0).map_or("", |m| m.as_str());
            let star = m.rfind('*').unwrap_or(0);
            format!("{}*{REDACTED}#", &m[..star])
        })
        .into_owned();
    let mut labels = |rx: &Regex, s: &str| -> String {
        rx.replace_all(s, |c: &Captures<'_>| {
            n += 1;
            format!("{}{REDACTED}", &c[1])
        })
        .into_owned()
    };
    out = labels(&r.label, &out);
    if r.bridge.is_match(text) {
        out = labels(&r.password, &out);
    }
    (out, n)
}

/// SEC-2: the built-in secret shapes (the `[secrets]` set of `docs/examples/pull-config/excludes.toml`), in Python `re` syntax. Every
/// Level-2 ingest path and Level 1 `documents.put` replace each match with [`REDACTED`] before the text is stored; `tks daily`
/// still excludes a pulled document that matches its `[secrets]` rules. A `(?P<secret>...)` group names the part that is replaced
/// (the label before it stays); a pattern without one is replaced as a whole. Each pattern matches exactly what the example's does.
pub const BUILTIN_SECRETS: [(&str, &str, &str); 6] = [
    (
        "aws_access_key_id",
        r"\b(AKIA|ASIA)[0-9A-Z]{16}\b",
        r"\b(?P<secret>(AKIA|ASIA)[0-9A-Z]{16})\b",
    ),
    (
        "private_key_block",
        r"-----BEGIN [A-Z ]*PRIVATE KEY",
        // the whole block when its END line is there, else the BEGIN line and the whole base64 lines (16+ characters) after it
        r"(?m)(?P<secret>-----BEGIN [A-Z ]*PRIVATE KEY(?:-----[\s\S]*?-----END [A-Z ]*PRIVATE KEY-----|[^\n]*(?:\r?\n[A-Za-z0-9+/=]{16,}\r?$)*))",
    ),
    (
        "password_line",
        r"(?i)\bpassword\s*[:=]\s*\S{4,}",
        r"(?i)\bpassword\s*[:=]\s*(?P<secret>\S{4,})",
    ),
    (
        "secret_key_line",
        r"(?i)secret_?(access_)?key\s*[:=]\s*\S{6,}",
        r"(?i)secret_?(access_)?key\s*[:=]\s*(?P<secret>\S{6,})",
    ),
    (
        "api_key_line",
        r"(?i)api[_-]?key\s*[:=]\s*[A-Za-z0-9]{16,}",
        r"(?i)api[_-]?key\s*[:=]\s*(?P<secret>[A-Za-z0-9]{16,})",
    ),
    (
        "bearer_token",
        r"Bearer [A-Za-z0-9._\-]{25,}",
        r"Bearer (?P<secret>[A-Za-z0-9._\-]{25,})",
    ),
];

/// One compiled secret shape: a built-in (the linear-time `regex` crate: a 1 MiB document never backtracks) or an owner pattern of
/// `excludes.toml` (Python syntax, [`crate::pyrx`], as the exclusion screen reads it).
#[derive(Debug, Clone)]
enum Shape {
    Builtin(Regex),
    Owner(crate::pyrx::Regex),
}

/// The secret shapes one workspace redacts: [`BUILTIN_SECRETS`] and the `[secrets]` table of its `config/excludes.toml`.
#[derive(Debug, Clone)]
pub struct SecretRules(Vec<(String, Shape)>);

impl Default for SecretRules {
    fn default() -> Self {
        Self::builtin()
    }
}

fn builtin_shapes() -> &'static [(String, Shape)] {
    static B: OnceLock<Vec<(String, Shape)>> = OnceLock::new();
    B.get_or_init(|| {
        BUILTIN_SECRETS
            .iter()
            .map(|(n, _, p)| {
                let rx = Regex::new(p).unwrap_or_else(|_| unreachable!("constant pattern"));
                ((*n).to_string(), Shape::Builtin(rx))
            })
            .collect()
    })
}

impl SecretRules {
    /// The built-in shapes only.
    #[must_use]
    pub fn builtin() -> Self {
        Self(builtin_shapes().to_vec())
    }

    /// The built-in shapes and the `[secrets]` patterns of `config_dir/excludes.toml` (when that file is there and has the table).
    /// A pattern the built-ins already hold (the same text) is not added twice; an unreadable file or an invalid pattern is skipped
    /// and the built-ins stay (the rules never fall back to nothing, and a store path never refuses for a config problem).
    #[must_use]
    pub fn for_config_dir(config_dir: Option<&std::path::Path>) -> Self {
        let mut r = Self::builtin();
        let Some(dir) = config_dir else { return r };
        let Ok(text) = std::fs::read_to_string(dir.join("excludes.toml")) else {
            return r;
        };
        let Ok(serde_json::Value::Object(m)) = crate::toml::loads(&text) else {
            return r;
        };
        let Some(serde_json::Value::Object(sec)) = m.get("secrets") else {
            return r;
        };
        let mut items: Vec<(&String, &serde_json::Value)> = sec.iter().collect();
        items.sort_by_dyn(|a, b| a.0.cmp(b.0));
        for (name, v) in items {
            let Some(p) = v.as_str() else { continue };
            if BUILTIN_SECRETS.iter().any(|(_, orig, _)| *orig == p) {
                continue;
            }
            if let Ok(rx) = crate::pyrx::Regex::new(p, 0) {
                r.0.push((name.clone(), Shape::Owner(rx)));
            }
        }
        r
    }

    /// The rule names, in the order they are applied.
    #[must_use]
    pub fn names(&self) -> Vec<&str> {
        self.0.iter().map(|(n, _)| n.as_str()).collect()
    }
}

/// `text` with every match of a known secret shape ([`SecretRules`]) replaced by [`REDACTED`], and how many values were replaced.
/// A built-in replaces its `secret` group (the label before it stays: `password: [REDACTED]`); an owner pattern replaces its whole
/// match. An empty match, or a value that already holds a [`REDACTED`], is left alone, so redaction is idempotent. The matched values
/// are never returned, printed or logged.
#[must_use]
pub fn redact_known_secrets(text: &str, rules: &SecretRules) -> (String, usize) {
    let mut out = text.to_string();
    let mut n = 0usize;
    for (_, shape) in &rules.0 {
        out = match shape {
            Shape::Builtin(rx) => rx
                .replace_all(&out, |c: &Captures<'_>| {
                    let whole = c.get(0).map_or("", |m| m.as_str());
                    let Some(v) = c.name("secret").or_else(|| c.get(0)) else {
                        return whole.to_string();
                    };
                    if v.as_str().is_empty() || v.as_str().contains(REDACTED) {
                        return whole.to_string();
                    }
                    n += 1;
                    let base = c.get(0).map_or(0, |m| m.start());
                    format!(
                        "{}{REDACTED}{}",
                        &whole[..v.start() - base],
                        &whole[v.end() - base..]
                    )
                })
                .into_owned(),
            Shape::Owner(rx) => rx.sub_with(&out, |t, c| {
                let whole: String = t[c.start()..c.end()].iter().collect();
                if whole.is_empty() || whole.contains(REDACTED) {
                    return whole;
                }
                n += 1;
                REDACTED.to_string()
            }),
        };
    }
    (out, n)
}

/// What every store path applies (SEC-1 and SEC-2): the meeting-bridge credentials of [`redact_secrets`], then the secret shapes of
/// [`redact_known_secrets`]; the total count of replaced values.
#[must_use]
pub fn redact_for_store(text: &str, rules: &SecretRules) -> (String, usize) {
    let (a, n) = redact_secrets(text);
    let (b, m) = redact_known_secrets(&a, rules);
    (b, n + m)
}

/// Does `text` hold a credential [`redact_secrets`] would replace?
#[must_use]
pub fn has_secrets(text: &str) -> bool {
    redact_secrets(text).1 > 0
}

/// The character offsets of `old` mapped into `new`, where `new` is `old` after [`redact_secrets`]: `map[i]` is the offset in `new` of
/// `old`'s character `i` (`map[len]` = the new length). Every replaced value sits between the same characters in both texts, so the
/// texts are walked in step: a `[REDACTED]` in `new` that `old` does not have at that point is skipped, and `old` is skipped up to
/// the character that follows it. An offset inside a replaced value maps to the start of its `[REDACTED]`. `None` when the texts do
/// not align that way.
#[must_use]
pub fn offset_map(old: &str, new: &str) -> Option<Vec<usize>> {
    let o: Vec<char> = old.chars().collect();
    let n: Vec<char> = new.chars().collect();
    let r: Vec<char> = REDACTED.chars().collect();
    let (mut i, mut j) = (0usize, 0usize);
    let mut map = Vec::with_capacity(o.len() + 1);
    while i < o.len() {
        let red_here = n[j..].starts_with(&r) && !o[i..].starts_with(&r);
        if !red_here && j < n.len() && o[i] == n[j] {
            map.push(j);
            i += 1;
            j += 1;
            continue;
        }
        if !red_here {
            return None;
        }
        let at = j;
        j += r.len();
        // the replaced value ends where `old` reads on as `new` does: up to 24 characters of what follows (to the next
        // `[REDACTED]`), not its first character only, which a value may itself hold (`PIN: 9182 3346 and ...`; DECISIONS CT-8)
        let next_red = (j..n.len()).find(|&x| n[x..].starts_with(&r)).unwrap_or(n.len());
        let w = &n[j..next_red.min(j + 24)];
        let k = if j == n.len() {
            o.len()
        } else if w.is_empty() {
            return None; // two values replaced with nothing between them: no way to tell where the first one ends
        } else {
            (i + 1..=o.len()).find(|&k| o[k..].starts_with(w))?
        };
        if k <= i {
            return None;
        }
        map.extend(std::iter::repeat_n(at, k - i));
        i = k;
    }
    (j == n.len()).then(|| {
        map.push(n.len());
        map
    })
}

/// D02: `text` with every credential [`redact_secrets`] knows and every match of an `excludes.toml` `[secrets]` pattern replaced by
/// [`REDACTED`], and how many values were replaced.
#[must_use]
pub fn screen_text(text: &str, rules: &crate::make_doc::Excludes) -> (String, usize) {
    let (mut out, mut n) = redact_secrets(text);
    for (_, rx) in &rules.secrets {
        let chars: Vec<char> = out.chars().collect();
        let hits = rx
            .find_iter(&chars)
            .iter()
            .filter(|c| c.end() > c.start())
            .count();
        if hits > 0 {
            n += hits;
            out = rx.sub_with(&out, |t, c| {
                if c.end() > c.start() {
                    REDACTED.to_string()
                } else {
                    t[c.start()..c.end()].iter().collect()
                }
            });
        }
    }
    (out, n)
}

/// D02: does `text` hold a credential or match an `excludes.toml` `[secrets]` pattern?
#[must_use]
pub fn holds_secret(text: &str, rules: &crate::make_doc::Excludes) -> bool {
    screen_text(text, rules).1 > 0
}

fn screen_value(v: &mut serde_json::Value, rules: &crate::make_doc::Excludes) -> usize {
    match v {
        serde_json::Value::String(s) => {
            let (out, n) = screen_text(s, rules);
            if n > 0 {
                *s = out;
            }
            n
        }
        serde_json::Value::Array(a) => a.iter_mut().map(|x| screen_value(x, rules)).sum(),
        serde_json::Value::Object(m) => m.values_mut().map(|x| screen_value(x, rules)).sum(),
        _ => 0,
    }
}

/// The fields of a candidate that identify it: `take` needs them as listed, so they are never rewritten. A candidate whose
/// identity holds a secret is dropped instead ([`screen_listing`], `dropped.secret_key`).
pub const IDENTITY_FIELDS: [&str; 3] = ["key", "last", "channel"];

/// D02: screen the display fields of one candidate (`title`, `preview`, `senders`, `status` and any other field an adapter adds,
/// nested lists and objects included) with [`screen_text`]; `key`, `last` and `channel` are left as they are. Returns how many
/// values were replaced.
pub fn screen_display(
    cand: &mut serde_json::Map<String, serde_json::Value>,
    rules: &crate::make_doc::Excludes,
) -> usize {
    cand.iter_mut()
        .filter(|(k, _)| !IDENTITY_FIELDS.contains(&k.as_str()))
        .map(|(_, v)| screen_value(v, rules))
        .sum()
}

/// D02: screen every candidate of a listing (`{"candidates": [...], "dropped": {...}, ...}`) before it is kept or shown: a
/// candidate whose `key` or `channel` holds a secret is removed and counted in `dropped.secret_key`; the display fields of the others
/// go through [`screen_display`], and `redacted` is set to the number of values replaced (0 when none). Returns that number.
pub fn screen_listing(listing: &mut serde_json::Value, rules: &crate::make_doc::Excludes) -> usize {
    let cands = listing
        .get_mut("candidates")
        .and_then(serde_json::Value::as_array_mut)
        .map(std::mem::take)
        .unwrap_or_default();
    let mut kept = Vec::with_capacity(cands.len());
    let (mut redacted, mut secret_key) = (0usize, 0usize);
    for mut c in cands {
        let Some(m) = c.as_object_mut() else {
            kept.push(c);
            continue;
        };
        let ident = ["key", "channel"]
            .iter()
            .filter_map(|k| m.get(*k))
            .any(|v| v.as_str().is_some_and(|s| holds_secret(s, rules)));
        if ident {
            secret_key += 1;
            continue;
        }
        redacted += screen_display(m, rules);
        kept.push(c);
    }
    if let Some(o) = listing.as_object_mut() {
        o.insert("candidates".into(), serde_json::Value::Array(kept));
        if secret_key > 0 {
            if !o.get("dropped").is_some_and(serde_json::Value::is_object) {
                o.insert("dropped".into(), serde_json::json!({}));
            }
            if let Some(d) = o.get_mut("dropped").and_then(serde_json::Value::as_object_mut) {
                let before = d
                    .get("secret_key")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0);
                d.insert("secret_key".into(), serde_json::json!(before + secret_key as u64));
            }
        }
        o.insert("redacted".into(), serde_json::json!(redacted));
    }
    redacted
}

#[cfg(test)]
mod tests {
    use super::*;

    const INVITE: &str = "==============Conference Bridge Information============== Join Video Meeting\n\
        Meeting URL: https://meet.example.com/j/91234500017?pwd=YT7aIaaAs4zbiA5132p9SHpIQLwovB.1\n\
        Meeting ID: 91234500017\nPasscode: 66634180\n\
        One tap mobile: US: +1 669 900 6833,,91234500017#,,,,*66634180# or +1 719 359 4580,,91234500017#,,,,*66634180#\n\
        Join by Telephone\nDial: 888 788 0099 (US toll free)\nMeeting ID: 91234500017\nPasscode: 66634180\n";

    #[test]
    fn a_bridge_invite_keeps_the_meeting_id_and_loses_every_passcode() {
        let (out, n) = redact_secrets(INVITE);
        assert!(!out.contains("66634180") && !out.contains("YT7aIaaA"), "{out}");
        assert_eq!(n, 5);
        assert!(out.contains("Meeting ID: 91234500017"));
        assert!(out.contains("https://meet.example.com/j/91234500017?pwd=[REDACTED]"));
        assert!(out.contains("+1 669 900 6833,,91234500017#,,,,*[REDACTED]#"));
        assert!(out.contains("Dial: 888 788 0099 (US toll free)"));
        let (again, m) = redact_secrets(&out);
        assert_eq!((again.as_str(), m), (out.as_str(), 0), "idempotent");
    }

    #[test]
    fn offsets_follow_the_redaction() {
        let (new, _) = redact_secrets(INVITE);
        let map = offset_map(INVITE, &new).expect("aligned");
        let o: Vec<char> = INVITE.chars().collect();
        let n: Vec<char> = new.chars().collect();
        assert_eq!(map.len(), o.len() + 1);
        assert_eq!(map[o.len()], n.len());
        // every line start maps to the same line start
        for (i, c) in o.iter().enumerate() {
            if i == 0 || o[i - 1] == '\n' {
                assert_eq!(n[map[i]], *c, "line start {i}");
                assert!(map[i] == 0 || n[map[i] - 1] == '\n');
            }
        }
        assert!(offset_map("abc", "abd").is_none());
        assert_eq!(offset_map("same", "same"), Some(vec![0, 1, 2, 3, 4]));
    }

    #[test]
    fn two_bridge_forms() {
        let t = "Join: https://meet.example.org/1234567890?tk=abcDEF123\nMeeting PIN: 1234 5678 90\n\
                 https://acme.meet.example.com/meet/x?passcode=9876&other=1\nMeeting password: Kx9!pQ";
        let (out, n) = redact_secrets(t);
        assert_eq!(n, 4, "{out}");
        assert!(out.contains("meet.example.org/1234567890?tk=[REDACTED]"));
        assert!(out.contains("Meeting PIN: [REDACTED]"));
        assert!(out.contains("?passcode=[REDACTED]&other=1"));
        assert!(out.contains("Meeting password: [REDACTED]"));
        assert!(!out.contains("Kx9") && !out.contains("1234 5678"), "{out}");
    }

    /// class `class_meeting_bridge_hosts_come_from_the_site_profile`: a bridge URL of a host the site profile names is redacted, the
    /// same URL is left alone without that profile (near miss), and the invented default hosts are always known.
    #[test]
    fn class_meeting_bridge_hosts_come_from_the_site_profile() {
        for (i, host) in ["bridge.example.net", "conf.example.org", "v.example.com"]
            .iter()
            .enumerate()
        {
            let t = format!("Join: https://{host}/j/44556677{i}8?tk=s3cr3tPa55{i}");
            let site = tks_site::Site::from_value(
                &serde_json::json!({"version": 1, "meeting_bridge_domains": [host]}),
            )
            .unwrap_or_default();
            let (out, n) = tks_site::with_site(site, || redact_secrets(&t));
            assert_eq!(n, 1, "{out}");
            assert!(out.contains("?tk=[REDACTED]"), "{out}");
            // near miss: without the profile the host is no bridge and the URL stays as written
            assert_eq!(redact_secrets(&t), (t.clone(), 0));
        }
        let (plain, m) = redact_secrets("Join: https://meet.example.com/j/1?tk=abc");
        assert_eq!(m, 1, "the invented default hosts are known: {plain}");
    }

    #[test]
    fn ordinary_text_is_untouched() {
        for t in [
            "Please pass code review before Friday.",
            "PIN the ticket T1101010301 to the board",
            "Date: 2026-12-09 ticket Q559822087 RV-330297595",
            "run pwd and paste the output",
            "the tk= parameter of https://example.com/x?tk=123 is a tracking id",
            "Password: hunter22 (no bridge in this mail: the [secrets] exclusion decides)",
            "Meeting ID: 91234500017",
            "+1 669 900 6833,,91234500017#",
        ] {
            assert_eq!(redact_secrets(t), (t.to_string(), 0), "{t}");
        }
    }

    #[test]
    fn a_password_line_in_a_bridge_mail_is_redacted() {
        let t = "Join by Telephone\nPassword: hunter22\n";
        assert_eq!(
            redact_secrets(t),
            ("Join by Telephone\nPassword: [REDACTED]\n".to_string(), 1)
        );
    }
}
