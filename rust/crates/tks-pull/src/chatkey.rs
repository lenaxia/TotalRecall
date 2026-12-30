//! Chat document keys and times. A chat source (an adapter) makes one document per thread (`sl-<channel>-<thread ts>`) or per
//! channel and local day for messages outside a thread (`sl-<channel>-<YYYYMMDD>`); a message time is a `ts`
//! (`"1900000000.000100"`, seconds and microseconds). The read side ([`parse_key`]) and the daily run ([`secs_of_iso`]) read
//! them here; the adapters write them.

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
    let start_utc = crate::tz::days_from_civil(y, m, d) * 86_400;
    let at = |t: i64| t - pt_offset(t - pt_offset(t));
    Some((at(start_utc), at(start_utc + 86_400)))
}

/// A `ts` from an ISO time (`Z` or offset), for comparing with message times.
#[must_use]
pub fn secs_of_iso(iso: &str) -> Option<i64> {
    let z = crate::pystr::strip(iso);
    let day = z.get(..10)?;
    let (y, m, d) = (
        day.get(..4)?.parse().ok()?,
        day.get(5..7)?.parse().ok()?,
        day.get(8..10)?.parse().ok()?,
    );
    let mut t = crate::tz::days_from_civil(y, m, d) * 86_400;
    if z.len() >= 19 {
        t += z.get(11..13)?.parse::<i64>().ok()? * 3600
            + z.get(14..16)?.parse::<i64>().ok()? * 60
            + z.get(17..19)?.parse::<i64>().ok()?;
        let rest = z
            .get(19..)?
            .trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
        if rest.len() >= 6 && (rest.starts_with('+') || rest.starts_with('-')) {
            let off = rest.get(1..3)?.parse::<i64>().ok()? * 3600 + rest.get(4..6)?.parse::<i64>().ok()? * 60;
            t += if rest.starts_with('+') { -off } else { off };
        }
    }
    Some(t)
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
