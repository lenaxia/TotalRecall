//! Chat document keys and times. A chat source (an adapter) makes one document per thread (`sl-<channel>-<thread ts>`) or per
//! channel and local day for messages outside a thread (`sl-<channel>-<YYYYMMDD>`); a message time is a `ts`
//! (`"1900000000.000100"`, seconds and microseconds). The read side ([`parse_key`]) and the daily run ([`secs_of_iso`]) read
//! them here; the adapters write them. A candidate's `last` is read by one parser, [`to_utc_iso`] (D15), for the adapter client and
//! the daily run alike.

use regex::Regex;
use std::sync::LazyLock;

/// The zone a chat day is counted in.
pub const TZ: &str = "America/Los_Angeles";

// ------------------------------------------------------------------------------------------------ time

/// Seconds of a Slack `ts` (`"1900000000.000100"`).
#[must_use]
pub fn ts_secs(ts: &str) -> Option<i64> {
    ts.split('.').next()?.parse().ok()
}

pub fn pt_offset(secs: i64) -> i64 {
    let (y, _, _) = crate::tz::civil_from_days(secs.div_euclid(86_400));
    crate::tz::Zone::load(TZ).map_or(-8 * 3600, |z| z.offset_at(secs, y))
}

/// A `ts` as `(seconds, microseconds)`, the order of messages (two messages in one second are different).
#[must_use]
pub fn ts_key(ts: &str) -> Option<(i64, i64)> {
    let (a, b) = ts.split_once('.').unwrap_or((ts, "0"));
    Some((a.parse().ok()?, format!("{b:0<6}").get(..6)?.parse().ok()?))
}

/// `2029-03-04T09:05:00-08:00`: a Slack `ts` in Pacific time with its offset.
#[must_use]
pub fn pt_iso(ts: &str) -> String {
    let Some(secs) = ts_secs(ts) else {
        return String::new();
    };
    let off = pt_offset(secs);
    let local = crate::make_doc::iso_of(secs + off);
    let sign = if off < 0 { '-' } else { '+' };
    let a = off.abs();
    format!("{}{sign}{:02}:{:02}", &local[..19], a / 3600, a % 3600 / 60)
}

/// The Pacific day of a `ts`, `YYYYMMDD`.
#[must_use]
pub fn pt_day(ts: &str) -> String {
    pt_iso(ts).get(..10).unwrap_or("").replace('-', "")
}

/// UTC ISO of a `ts`.
#[must_use]
pub fn utc_iso(ts: &str) -> String {
    ts_secs(ts).map(crate::make_doc::iso_of).unwrap_or_default()
}

/// The UTC seconds a Pacific day `YYYYMMDD` starts at, and the next day's.
#[must_use]
pub fn pt_day_bounds(day: &str) -> Option<(i64, i64)> {
    let (y, m, d) = (
        day.get(..4)?.parse().ok()?,
        day.get(4..6)?.parse().ok()?,
        day.get(6..8)?.parse().ok()?,
    );
    let start_utc = crate::tz::days_from_civil(y, m, d)? * 86_400;
    let at = |t: i64| t - pt_offset(t - pt_offset(t));
    Some((at(start_utc), at(start_utc + 86_400)))
}

/// A `ts` from an ISO time (`Z` or offset), for comparing with message times; `None` when it is no date or time, including an
/// out-of-range month, day, hour, minute or second (D44: [`tks_dates::tz::iso_secs`], never a panic).
#[must_use]
pub fn secs_of_iso(iso: &str) -> Option<i64> {
    crate::tz::iso_secs(iso)
}

/// D15: the one reader of a candidate's `last` (`datetime.fromisoformat(s.replace("Z", "+00:00"))` in the daily run) -> UTC
/// `YYYY-MM-DDTHH:MM:SSZ`; `None` when unreadable. A date, or a date and `T` / space and `HH:MM[:SS[.fraction]]`, then nothing, `Z`
/// or an offset `+HH:MM` / `+HHMM` (hours below 24, minutes below 60), then the end of the string; the month, day and time in range
/// (D44). The adapter client refuses a `last` this does not read ([`crate::adapter::read_listing`]), and the daily run compares
/// `last` values only in this form, so every listed `last` can match an earlier decision and move a cut listing's mark.
#[must_use]
pub fn to_utc_iso(s: &str) -> Option<String> {
    if s.is_empty() {
        return None;
    }
    let s = s.replace('Z', "+00:00");
    let c: Vec<char> = s.chars().collect();
    let num = |a: usize, b: usize| -> Option<i64> {
        let part = c.get(a..b)?;
        if !part.iter().all(char::is_ascii_digit) {
            return None;
        }
        part.iter().collect::<String>().parse().ok()
    };
    let (y, mo, d) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    if c.get(4) != Some(&'-') || c.get(7) != Some(&'-') {
        return None;
    }
    let (mut h, mut mi, mut se) = (0, 0, 0);
    let mut i = 10;
    if c.len() > 10 {
        if !matches!(c[10], 'T' | ' ') {
            return None;
        }
        h = num(11, 13)?;
        mi = if c.get(13) == Some(&':') {
            num(14, 16)?
        } else {
            return None;
        };
        i = 16;
        if c.get(16) == Some(&':') {
            se = num(17, 19)?;
            i = 19;
            if c.get(19) == Some(&'.') {
                i = 20;
                while c.get(i).is_some_and(char::is_ascii_digit) {
                    i += 1;
                }
                if i == 20 {
                    return None;
                }
            }
        }
    }
    let mut off = 0;
    if i < c.len() {
        let sign = match c[i] {
            '+' => -1,
            '-' => 1,
            _ => return None,
        };
        let oh = num(i + 1, i + 3)?;
        let (om, end) = if c.get(i + 3) == Some(&':') {
            (num(i + 4, i + 6)?, i + 6)
        } else {
            (num(i + 3, i + 5)?, i + 5)
        };
        // nothing may follow the offset, and it is a real one
        if end != c.len() || oh > 23 || om > 59 {
            return None;
        }
        off = sign * (oh * 3600 + om * 60);
    }
    // D44: the one range check (month, day of the month, hour, minute, second)
    Some(crate::make_doc::iso_of(
        crate::tz::civil_secs(y, mo, d, h, mi, se)? + off,
    ))
}

// ------------------------------------------------------------------------------------------------ keys

/// A conversation a document is made of.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Unit {
    Thread { channel: String, ts: String },
    Day { channel: String, day: String },
}

impl Unit {
    #[must_use]
    pub fn key(&self) -> String {
        match self {
            Self::Thread { channel, ts } => format!("sl-{channel}-{ts}"),
            Self::Day { channel, day } => format!("sl-{channel}-{day}"),
        }
    }

    #[must_use]
    pub fn channel(&self) -> &str {
        match self {
            Self::Thread { channel, .. } | Self::Day { channel, .. } => channel,
        }
    }
}

static KEY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^sl-([CGD][A-Z0-9]{6,14})-(?:(\d{9,11}\.\d{1,6})|(\d{8}))$")
        .unwrap_or_else(|_| unreachable!())
});

/// The unit of a key, `None` for anything else.
#[must_use]
pub fn parse_key(key: &str) -> Option<Unit> {
    let c = KEY.captures(key)?;
    let channel = c[1].to_string();
    Some(match (c.get(2), c.get(3)) {
        (Some(t), _) => Unit::Thread {
            channel,
            ts: t.as_str().to_string(),
        },
        (_, Some(d)) => Unit::Day {
            channel,
            day: d.as_str().to_string(),
        },
        _ => return None,
    })
}
