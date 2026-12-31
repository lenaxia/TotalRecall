//! D49: a readable requester. `asked_by` names a person, a system or a queue a reader can recognise, never a machine identity: a
//! cloud role or resource name (`arn:<partition>:...`, an assumed-role session), a bare UUID or long hex token, a cloud principal's
//! unique id (`AROA...`, `AIDA...`), a chat platform's user or bot id (`U0..`, `B0..`), a workload service account
//! (`system:serviceaccount:...`), or an address whose local part is one of those. [`readable`] takes the candidates in the order an
//! item gives them (the requester, the `From:` line, the assigned group or queue, ...) and returns the first readable one (a display
//! name kept from `Name <machine id>`), else "an automated system" when every candidate was a machine identity, else nothing.
//! The one rule: [`crate::view`]'s D46 fallback and [`crate::my_asks`]'s stored `stated_by` both go through it.

use crate::py::Rx;

/// The text shown for an item whose every named requester is a machine identity.
pub const AUTOMATED_SYSTEM: &str = "an automated system";

static ARN: Rx = Rx::new(r"\barn:[a-z0-9-]*:[a-z0-9-]*:", true);
static UUID: Rx = Rx::new(
    r"^[0-9a-f]{8}-?[0-9a-f]{4}-?[0-9a-f]{4}-?[0-9a-f]{4}-?[0-9a-f]{12}$",
    true,
);
/// A token of 20 or more hex digits (a session or key id) with at least one digit and one letter.
static HEX_TOKEN: Rx = Rx::new(r"^(?=[0-9a-f]*[0-9])(?=[0-9a-f]*[a-f])[0-9a-f]{20,}$", true);
/// A cloud principal's unique id.
static PRINCIPAL_ID: Rx = Rx::new(r"^A(?:ROA|IDA|KIA|SIA|NPA|GPA|PKA)[A-Z0-9]{12,}$", false);
/// A chat platform's user, bot or workspace id: an upper-case letter and 8 or more upper-case letters and digits, one a digit.
static CHAT_ID: Rx = Rx::new(r"^[UBWT](?=[A-Z0-9]*[0-9])[A-Z0-9]{8,}$", false);
static SERVICE_ACCOUNT: Rx = Rx::new(r"^system:serviceaccount:", true);
/// `Name <addr>` / `Name (addr)`.
static NAME_ADDR: Rx = Rx::new(r"^\s*([^<>()]*?)\s*[<(]\s*([^<>()]*?)\s*[>)]\s*$", false);

fn bare_machine(s: &str) -> bool {
    let s = s.trim().trim_matches(|c| c == '"' || c == '\'');
    if s.is_empty() {
        return false;
    }
    if ARN.found(s) || SERVICE_ACCOUNT.found(s) {
        return true;
    }
    // a principal written as `<word>/<id>` or `<word>:<id>` (`user/3f2a...`)
    let last = s.rsplit(['/', ':']).next().unwrap_or(s);
    let id = |x: &str| UUID.full(x) || HEX_TOKEN.full(x) || PRINCIPAL_ID.full(x) || CHAT_ID.full(x);
    if id(s) || (last != s && !last.contains(' ') && id(last)) {
        return true;
    }
    // an address whose local part is a machine id
    s.split_once('@')
        .is_some_and(|(l, d)| !l.contains(' ') && !d.contains(' ') && (id(l) || UUID.found(l)))
}

/// Is `s` a machine identity, no name a reader can recognise? A display name with a machine address (`Review Bot <0f3e...@x>`)
/// is not: [`readable_form`] keeps its name.
#[must_use]
pub fn is_machine_identity(s: &str) -> bool {
    readable_form(s).is_none() && !s.trim().is_empty()
}

/// The readable form of a name: the value itself, or the display name of `Name <machine id>`; `None` for a machine identity (or
/// an empty value).
#[must_use]
pub fn readable_form(s: &str) -> Option<String> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    if let Some((c, m)) = NAME_ADDR.match_at0(t) {
        let name = m.text(&c, 1).unwrap_or_default().trim().to_string();
        let addr = m.text(&c, 2).unwrap_or_default();
        if bare_machine(&addr) || ARN.found(&name) {
            return (!name.is_empty() && !bare_machine(&name)).then_some(name);
        }
        if bare_machine(&name) {
            return (!addr.trim().is_empty()).then(|| addr.trim().to_string());
        }
        return Some(t.to_string());
    }
    if bare_machine(t) || ARN.found(t) {
        return None;
    }
    Some(t.to_string())
}

/// The requester to show from the candidates an item gives, in order: the first readable one, else [`AUTOMATED_SYSTEM`] when
/// some candidate was given and every one was a machine identity, else `None`.
#[must_use]
pub fn readable<I: IntoIterator<Item = Option<String>>>(candidates: I) -> Option<String> {
    let mut any = false;
    for c in candidates.into_iter().flatten() {
        if c.trim().is_empty() {
            continue;
        }
        any = true;
        if let Some(r) = readable_form(&c) {
            return Some(r);
        }
    }
    any.then(|| AUTOMATED_SYSTEM.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_compile() {
        for r in [
            &ARN,
            &UUID,
            &HEX_TOKEN,
            &PRINCIPAL_ID,
            &CHAT_ID,
            &SERVICE_ACCOUNT,
            &NAME_ADDR,
        ] {
            r.check().unwrap();
        }
    }
}
