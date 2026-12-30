//! The UTC offset of an IANA zone at a UTC instant, as Python's `zoneinfo` computes it for `datetime.astimezone(ZoneInfo(key))`: the
//! system `TZif` file (the same `TZPATH` Python searches), its version 2+ data, and the POSIX TZ string of the footer for instants after
//! the last transition.

#![allow(clippy::many_single_char_names)] // the TZif and POSIX-TZ field names (tks-pull allowed it crate-wide)

use std::path::PathBuf;

const TZPATH: [&str; 4] = [
    "/usr/share/zoneinfo",
    "/usr/lib/zoneinfo",
    "/usr/share/lib/zoneinfo",
    "/etc/zoneinfo",
];

#[derive(Debug, Clone)]
enum Rule {
    Julian { d: i64, julian: bool, secs: i64 },
    Calendar { m: i64, w: i64, d: i64, secs: i64 },
}

#[derive(Debug, Clone)]
enum After {
    Fixed(i64),
    Dst {
        std: i64,
        dst: i64,
        start: Rule,
        end: Rule,
    },
}

/// A loaded zone.
#[derive(Debug, Clone)]
pub struct Zone {
    trans: Vec<i64>,
    offs: Vec<i64>,
    before: i64,
    after: After,
}

fn days_before_year(year: i64) -> i64 {
    let y = year - 1;
    y * 365 + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400) - 719_163
}

fn is_leap(y: i64) -> bool {
    y % 4 == 0 && (y % 100 != 0 || y % 400 == 0)
}

const DAYS_BEFORE_MONTH: [i64; 13] = [-1, 0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];

fn days_in_month(y: i64, m: i64) -> i64 {
    match m {
        2 => {
            if is_leap(y) {
                29
            } else {
                28
            }
        }
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

impl Rule {
    fn year_to_epoch(&self, year: i64) -> i64 {
        match *self {
            Rule::Julian { d, julian, secs } => {
                let d = if julian && d >= 59 && is_leap(year) {
                    d + 1
                } else {
                    d
                };
                (days_before_year(year) + d) * 86_400 + secs
            }
            Rule::Calendar { m, w, d, secs } => {
                // calendar.monthrange: weekday of the first day (Monday = 0)
                let first_ord = days_before_year(year)
                    + DAYS_BEFORE_MONTH[usize::try_from(m).unwrap_or(1)]
                    + i64::from(m > 2 && is_leap(year))
                    + 1;
                let first_day = (first_ord + 3).rem_euclid(7); // 1970-01-01 (ordinal 0 here) was a Thursday (3)
                let mut month_day = (d - (first_day + 1)).rem_euclid(7) + 1;
                month_day += (w - 1) * 7;
                if month_day > days_in_month(year, m) {
                    month_day -= 7;
                }
                let ordinal = days_before_year(year)
                    + DAYS_BEFORE_MONTH[usize::try_from(m).unwrap_or(1)]
                    + i64::from(m > 2 && is_leap(year))
                    + month_day;
                ordinal * 86_400 + secs
            }
        }
    }
}

fn parse_delta(s: &str) -> Option<i64> {
    let (sign, rest) = match s.as_bytes().first() {
        Some(b'+') => (1, &s[1..]),
        Some(b'-') => (-1, &s[1..]),
        _ => (1, s),
    };
    let parts: Vec<&str> = rest.split(':').collect();
    let h: i64 = parts.first()?.parse().ok()?;
    let m: i64 = parts.get(1).map_or(Some(0), |x| x.parse().ok())?;
    let sec: i64 = parts.get(2).map_or(Some(0), |x| x.parse().ok())?;
    let total = h * 3600 + m * 60 + sec;
    if !(-86_400 < total && total < 86_400) {
        return None;
    }
    Some(if sign < 0 { total } else { -total })
}

fn parse_rule(s: &str) -> Option<Rule> {
    let (date, time) = s.split_once('/').map_or((s, None), |(a, b)| (a, Some(b)));
    let secs = match time {
        None => 7200,
        Some(t) => {
            let comps: Vec<i64> = t.split(':').map(str::parse).collect::<Result<_, _>>().ok()?;
            comps.first().copied().unwrap_or(0) * 3600
                + comps.get(1).copied().unwrap_or(0) * 60
                + comps.get(2).copied().unwrap_or(0)
        }
    };
    if let Some(r) = date.strip_prefix('M') {
        let p: Vec<i64> = r.split('.').map(str::parse).collect::<Result<_, _>>().ok()?;
        let [m, w, d] = p[..] else { return None };
        // D44: a POSIX `Mm.w.d` rule names month 1..12, week 1..5, weekday 0..6; another one is no rule (it would index past
        // DAYS_BEFORE_MONTH)
        if !(1..=12).contains(&m) || !(1..=5).contains(&w) || !(0..=6).contains(&d) {
            return None;
        }
        return Some(Rule::Calendar { m, w, d, secs });
    }
    let (julian, n) = date.strip_prefix('J').map_or((false, date), |n| (true, n));
    Some(Rule::Julian {
        d: n.parse().ok()?,
        julian,
        secs,
    })
}

/// Split `<name>` or an alphabetic name off the front.
fn take_name(s: &str) -> Option<(&str, &str)> {
    if let Some(r) = s.strip_prefix('<') {
        let e = r.find('>')?;
        return Some((&r[..e], &r[e + 1..]));
    }
    let e = s
        .find(|c: char| c.is_ascii_digit() || matches!(c, ':' | '.' | '+' | '-' | ','))
        .unwrap_or(s.len());
    (e > 0).then(|| (&s[..e], &s[e..]))
}

fn take_offset(s: &str) -> (&str, &str) {
    let e = s
        .char_indices()
        .find(|(i, c)| !(c.is_ascii_digit() || *c == ':' || (*i == 0 && matches!(c, '+' | '-'))))
        .map_or(s.len(), |(i, _)| i);
    (&s[..e], &s[e..])
}

fn parse_tz(s: &str) -> Option<After> {
    let (head, rules) = s.split_once(',').map_or((s, None), |(a, b)| (a, Some(b)));
    let (_std, rest) = take_name(head)?;
    let (stdoff, rest) = take_offset(rest);
    let std = if stdoff.is_empty() {
        0
    } else {
        parse_delta(stdoff)?
    };
    if rest.is_empty() {
        return rules.is_none().then_some(After::Fixed(std));
    }
    let (_dst, rest) = take_name(rest)?;
    let (dstoff, rest) = take_offset(rest);
    if !rest.is_empty() {
        return None;
    }
    let dst = if dstoff.is_empty() {
        std + 3600
    } else {
        parse_delta(dstoff)?
    };
    let (a, b) = rules?.split_once(',')?;
    Some(After::Dst {
        std,
        dst,
        start: parse_rule(a)?,
        end: parse_rule(b)?,
    })
}

fn be_i32(b: &[u8], i: usize) -> Option<i64> {
    Some(i64::from(i32::from_be_bytes(b.get(i..i + 4)?.try_into().ok()?)))
}

fn be_i64(b: &[u8], i: usize) -> Option<i64> {
    Some(i64::from_be_bytes(b.get(i..i + 8)?.try_into().ok()?))
}

impl Zone {
    /// `ZoneInfo(key)`. `None` when the key is not a zone of the system database.
    #[must_use]
    pub fn load(key: &str) -> Option<Self> {
        if key.is_empty() || key.starts_with('/') || key.split('/').any(|p| p == ".." || p.is_empty()) {
            return None;
        }
        let path = TZPATH
            .iter()
            .map(|d| PathBuf::from(d).join(key))
            .find(|p| p.is_file())?;
        Self::parse(&std::fs::read(path).ok()?)
    }

    fn parse(b: &[u8]) -> Option<Self> {
        if b.get(0..4)? != b"TZif" {
            return None;
        }
        let counts = |at: usize| -> Option<[usize; 6]> {
            let mut c = [0usize; 6];
            for (k, v) in c.iter_mut().enumerate() {
                *v = usize::try_from(be_i32(b, at + 20 + 4 * k)?).ok()?;
            }
            Some(c)
        };
        let v1 = counts(0)?;
        let [isut, isstd, leap, timecnt, typecnt, charcnt] = v1;
        let v1_len = 44 + timecnt * 5 + typecnt * 6 + charcnt + leap * 8 + isstd + isut;
        let version = *b.get(4)?;
        let (base, tsize, c) = if version >= b'2' {
            (v1_len, 8, counts(v1_len)?)
        } else {
            (0, 4, v1)
        };
        let [isut, isstd, leap, timecnt, typecnt, charcnt] = c;
        let mut p = base + 44;
        let mut trans = Vec::with_capacity(timecnt);
        for k in 0..timecnt {
            trans.push(if tsize == 8 {
                be_i64(b, p + 8 * k)?
            } else {
                be_i32(b, p + 4 * k)?
            });
        }
        p += timecnt * tsize;
        let idx: Vec<usize> = b.get(p..p + timecnt)?.iter().map(|x| usize::from(*x)).collect();
        p += timecnt;
        let mut utcoff = Vec::with_capacity(typecnt);
        let mut isdst = Vec::with_capacity(typecnt);
        for k in 0..typecnt {
            utcoff.push(be_i32(b, p + 6 * k)?);
            isdst.push(*b.get(p + 6 * k + 4)? != 0);
        }
        p += typecnt * 6 + charcnt + leap * (tsize + 4) + isstd + isut;
        let footer = if version >= b'2' {
            let rest = b.get(p..)?;
            let s = std::str::from_utf8(rest).ok()?;
            s.strip_prefix('\n')
                .and_then(|r| r.split('\n').next())
                .map(str::to_string)
        } else {
            None
        };
        let offs: Vec<i64> = idx
            .iter()
            .map(|i| utcoff.get(*i).copied())
            .collect::<Option<_>>()?;
        let before = isdst
            .iter()
            .position(|d| !d)
            .map(|i| utcoff[i])
            .or_else(|| offs.first().copied())
            .unwrap_or(0);
        let after = match footer.as_deref() {
            Some(f) if !f.is_empty() => parse_tz(f)?,
            _ => After::Fixed(*offs.last().or(utcoff.last())?),
        };
        Some(Self {
            trans,
            offs,
            before,
            after,
        })
    }

    /// The UTC offset in seconds at the UTC instant `ts` (seconds since 1970-01-01), with `year` the UTC year of `ts` (zoneinfo
    /// evaluates the TZ-string rule in the UTC year).
    #[must_use]
    pub fn offset_at(&self, ts: i64, year: i64) -> i64 {
        if let Some(first) = self.trans.first()
            && ts < *first
        {
            return self.before;
        }
        if self.trans.last().is_none_or(|last| ts > *last) {
            return match &self.after {
                After::Fixed(o) => *o,
                After::Dst { std, dst, start, end } => {
                    let s = start.year_to_epoch(year) - std;
                    let e = end.year_to_epoch(year) - dst;
                    let isdst = if s < e {
                        s <= ts && ts < e
                    } else {
                        !(e <= ts && ts < s)
                    };
                    if isdst { *dst } else { *std }
                }
            };
        }
        let idx = self.trans.partition_point(|t| *t <= ts);
        self.offs[idx - 1]
    }
}

/// Days since 1970-01-01 of a proleptic Gregorian date (1970-01-01 is 0); `None` when `m`/`d` name no day of the year `y`
/// (month 00 or 13+, day 00 or past the month's last day, leap years counted). D44: never a panic.
#[must_use]
pub fn days_from_civil(y: i64, m: i64, d: i64) -> Option<i64> {
    if !(1..=12).contains(&m) || d < 1 || d > days_in_month(y, m) {
        return None;
    }
    Some(
        days_before_year(y)
            + DAYS_BEFORE_MONTH[usize::try_from(m).ok()?]
            + i64::from(m > 2 && is_leap(y))
            + d,
    )
}

/// UTC seconds of a calendar date and a wall time; `None` when the date is no day ([`days_from_civil`]) or the time is out of
/// range (hour 24+, minute or second 60+, any negative part). D44: the one range check of every hand-written time parser.
#[must_use]
pub fn civil_secs(y: i64, m: i64, d: i64, h: i64, mi: i64, s: i64) -> Option<i64> {
    if !(0..=23).contains(&h) || !(0..=59).contains(&mi) || !(0..=59).contains(&s) {
        return None;
    }
    Some(days_from_civil(y, m, d)? * 86_400 + h * 3600 + mi * 60 + s)
}

/// A `ts` (UTC seconds) from an ISO date or time (`YYYY-MM-DD`, `YYYY-MM-DDTHH:MM:SS[.f][Z|±HH:MM]`), the reader of
/// `tks_pull::chatkey::secs_of_iso`. The date part must be a real calendar day ([`crate::is_iso_date_str`]) and the time in range;
/// anything else is `None` (D44), never a panic. Surrounding whitespace (`str.strip`) is ignored.
#[must_use]
pub fn iso_secs(iso: &str) -> Option<i64> {
    let z = iso.trim_matches(tks_textnorm::is_py_space);
    let day = z.get(..10)?;
    if !crate::is_iso_date_str(day) {
        return None;
    }
    let (y, m, d) = (
        day[..4].parse().ok()?,
        day[5..7].parse().ok()?,
        day[8..10].parse().ok()?,
    );
    if z.len() < 19 {
        return Some(days_from_civil(y, m, d)? * 86_400);
    }
    let num = |a: usize, b: usize| z.get(a..b)?.parse::<i64>().ok();
    let mut t = civil_secs(y, m, d, num(11, 13)?, num(14, 16)?, num(17, 19)?)?;
    let rest = z
        .get(19..)?
        .trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    if rest.len() >= 6 && (rest.starts_with('+') || rest.starts_with('-')) {
        let off = rest.get(1..3)?.parse::<i64>().ok()? * 3600 + rest.get(4..6)?.parse::<i64>().ok()? * 60;
        t += if rest.starts_with('+') { -off } else { off };
    }
    Some(t)
}

/// The date of a day number since 1970-01-01.
#[must_use]
pub fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// The number of days of a month (validation of a calendar date).
#[must_use]
pub fn month_days(y: i64, m: i64) -> i64 {
    days_in_month(y, m)
}

/// The user's zone when nothing else says (DY-2): the zone every pulled document is dated in (`make_doc.local_date`'s default,
/// `slack::TZ`).
pub const USER_ZONE: &str = "America/Los_Angeles";

/// The zone the user's day is read in: `TZ` when it names a zone this host has (the convention of the daily's `local_today`),
/// else [`USER_ZONE`]. The host's `/etc/localtime` is not read: a cloud desktop keeps UTC there, which is not the user's day.
#[must_use]
pub fn user_zone_key() -> String {
    std::env::var("TZ")
        .ok()
        .map(|t| t.trim_start_matches(':').to_string())
        .filter(|t| !t.is_empty() && Zone::load(t).is_some())
        .unwrap_or_else(|| USER_ZONE.to_string())
}

/// The UTC offset of the user's zone at `ts` (seconds); `-8 h` when the zone files are missing (as `slack.rs`).
#[must_use]
pub fn user_offset_at(ts: i64) -> i64 {
    let (y, _, _) = civil_from_days(ts.div_euclid(86_400));
    Zone::load(&user_zone_key()).map_or(-8 * 3600, |z| z.offset_at(ts, y))
}

/// `YYYY-MM-DD`: the user's local day at the Unix time `ts` (DY-2). Every "today" default (asks `as_of`, the digest, the
/// commitment-fix plan, recall's relative days, a document added without a date) reads it, so an item due today is not overdue
/// in the evening because UTC has already moved on.
#[must_use]
pub fn local_day(ts: i64) -> String {
    let (y, m, d) = civil_from_days((ts + user_offset_at(ts)).div_euclid(86_400));
    format!("{y:04}-{m:02}-{d:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_round_trip() {
        for z in [-1000, 0, 1, 20_000, 30_000] {
            let (y, m, d) = civil_from_days(z);
            assert_eq!(days_from_civil(y, m, d), Some(z));
        }
    }

    /// D44, class `class_iso_times_out_of_range_are_refused_never_panic`: every date/time reader of this crate
    /// ([`days_from_civil`], [`civil_secs`], [`iso_secs`], the TZ-string `Mm.w.d` rule) refuses a month 00/13/99, a day 00/32,
    /// 02-29 of a common year, 02-30, 04-31, hour 24, minute 60, second 60 (and the parse in every surface form: date only, `Z`,
    /// offset, fraction, space) with `None`, never a panic; near-misses (the last second of 2030, a leap day, month and year ends)
    /// are read as the calendar says.
    #[test]
    #[allow(clippy::too_many_lines)] // one table per entry point and surface form
    fn class_iso_times_out_of_range_are_refused_never_panic() {
        use chrono::{NaiveDate, NaiveTime};
        let call = |what: &str, f: &dyn Fn() -> Option<i64>| -> Result<Option<i64>, String> {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).map_err(|_| format!("{what}: PANIC"))
        };
        let mut bad: Vec<String> = Vec::new();
        let bad_days = [
            (2030_i64, 0_i64, 10_i64),
            (2030, 13, 10),
            (2030, 99, 10),
            (2026, 13, 45),
            (2030, 5, 0),
            (2030, 5, 32),
            (2029, 2, 29),
            (2031, 2, 29),
            (2030, 2, 30),
            (2030, 4, 31),
            (2031, 9, 31),
        ];
        let bad_times = [
            (24_i64, 0_i64, 0_i64),
            (23, 60, 0),
            (23, 59, 60),
            (99, 99, 99),
            (25, 30, 30),
        ];
        let good_days = [
            (2030_i64, 12_i64, 31_i64),
            (2028, 2, 29),
            (2029, 2, 28),
            (2031, 4, 30),
            (2030, 1, 1),
            (2031, 12, 1),
        ];
        let forms = |y: i64, m: i64, d: i64, h: i64, mi: i64, se: i64| {
            let day = format!("{y:04}-{m:02}-{d:02}");
            vec![
                format!("{day}T{h:02}:{mi:02}:{se:02}Z"),
                format!("{day}T{h:02}:{mi:02}:{se:02}+02:00"),
                format!("{day} {h:02}:{mi:02}:{se:02}.250Z"),
                format!("  {day}T{h:02}:{mi:02}:{se:02}-07:00\n"),
            ]
        };
        for (y, m, d) in bad_days {
            let r = call("days_from_civil", &|| days_from_civil(y, m, d));
            if r != Ok(None) {
                bad.push(format!("days_from_civil({y}, {m}, {d}) = {r:?}"));
            }
            let r = call("civil_secs", &|| civil_secs(y, m, d, 12, 0, 0));
            if r != Ok(None) {
                bad.push(format!("civil_secs({y}-{m}-{d} 12:00) = {r:?}"));
            }
            let mut texts = forms(y, m, d, 12, 0, 0);
            texts.push(format!("{y:04}-{m:02}-{d:02}"));
            for t in texts {
                let r = call("iso_secs", &|| iso_secs(&t));
                if r != Ok(None) {
                    bad.push(format!("iso_secs({t:?}) = {r:?}"));
                }
            }
        }
        for (h, mi, se) in bad_times {
            let r = call("civil_secs", &|| civil_secs(2030, 6, 15, h, mi, se));
            if r != Ok(None) {
                bad.push(format!("civil_secs(2030-06-15 {h}:{mi}:{se}) = {r:?}"));
            }
            for t in forms(2030, 6, 15, h, mi, se) {
                let r = call("iso_secs", &|| iso_secs(&t));
                if r != Ok(None) {
                    bad.push(format!("iso_secs({t:?}) = {r:?}"));
                }
            }
        }
        for (y, m, d) in good_days {
            let nd = NaiveDate::from_ymd_opt(
                i32::try_from(y).unwrap(),
                u32::try_from(m).unwrap(),
                u32::try_from(d).unwrap(),
            )
            .unwrap();
            let midnight = nd.and_time(NaiveTime::MIN).and_utc().timestamp();
            let last = midnight + 86_399;
            for (what, got, want) in [
                (
                    "days_from_civil",
                    call("", &|| days_from_civil(y, m, d).map(|z| z * 86_400)),
                    midnight,
                ),
                ("civil_secs", call("", &|| civil_secs(y, m, d, 23, 59, 59)), last),
                (
                    "iso_secs date",
                    call("", &|| iso_secs(&format!("{y:04}-{m:02}-{d:02}"))),
                    midnight,
                ),
            ] {
                if got != Ok(Some(want)) {
                    bad.push(format!("{what} {y}-{m}-{d}: {got:?}, want {want}"));
                }
            }
            for (t, want) in
                forms(y, m, d, 23, 59, 59)
                    .into_iter()
                    .zip([last, last - 7200, last, last + 7 * 3600])
            {
                let r = call("iso_secs", &|| iso_secs(&t));
                if r != Ok(Some(want)) {
                    bad.push(format!("iso_secs({t:?}) = {r:?}, want {want}"));
                }
            }
        }
        // the TZ string of a zone file: a `Mm.w.d` rule outside month 1..12 / week 1..5 / weekday 0..6 is no rule
        for rule in [
            "PST8PDT,M13.2.0,M11.1.0",
            "PST8PDT,M0.2.0,M11.1.0",
            "PST8PDT,M3.6.0,M11.1.0",
            "PST8PDT,M3.2.7,M11.1.0",
        ] {
            let r = std::panic::catch_unwind(|| parse_tz(rule).map(|a| matches!(a, After::Dst { .. })));
            if !matches!(r, Ok(None)) {
                bad.push(format!("parse_tz({rule:?}) = {r:?}"));
            }
        }
        if !matches!(parse_tz("PST8PDT,M3.2.0,M11.1.0"), Some(After::Dst { .. })) {
            bad.push("parse_tz of the Pacific rule is refused".into());
        }
        assert!(
            bad.is_empty(),
            "{} refusals missing:\n{}",
            bad.len(),
            bad.join("\n")
        );
    }

    #[test]
    fn los_angeles() {
        let Some(z) = Zone::load("America/Los_Angeles") else {
            return;
        };
        // 2026-12-09T20:30Z is PST (UTC-8); 2026-07-01T12:00Z is PDT (UTC-7)
        let ts = days_from_civil(2026, 12, 9).unwrap() * 86_400 + 20 * 3600 + 1800;
        assert_eq!(z.offset_at(ts, 2026), -8 * 3600);
        let ts = days_from_civil(2026, 7, 1).unwrap() * 86_400 + 12 * 3600;
        assert_eq!(z.offset_at(ts, 2026), -7 * 3600);
    }

    /// DY-2, class `class_local_day_is_the_users_day`: 23:30 local is still the local day while UTC is on the next one, in winter
    /// and summer, on the eve of both DST switches, at month and year ends; near-misses: 00:30 local is the next day, and noon
    /// local is the same day as UTC.
    #[test]
    fn class_local_day_is_the_users_day() {
        if std::env::var("TZ").is_ok_and(|t| !t.is_empty()) || Zone::load(USER_ZONE).is_none() {
            return;
        }
        let at = |y: i64, m: i64, d: i64, hh: i64, mm: i64, off_h: i64| {
            days_from_civil(y, m, d).unwrap() * 86_400 + hh * 3600 + mm * 60 - off_h * 3600
        };
        for (y, m, d, off, next) in [
            (2029_i64, 1_i64, 14_i64, -8_i64, "2029-01-15"),
            (2030, 7, 3, -7, "2030-07-04"),
            (2031, 3, 8, -8, "2031-03-09"),
            (2031, 11, 1, -7, "2031-11-02"),
            (2030, 2, 28, -8, "2030-03-01"),
            (2029, 12, 31, -8, "2030-01-01"),
        ] {
            let today = format!("{y:04}-{m:02}-{d:02}");
            assert_eq!(local_day(at(y, m, d, 23, 30, off)), today);
            assert_eq!(local_day(at(y, m, d, 0, 0, off)), today);
            assert_eq!(local_day(at(y, m, d, 23, 30, off) + 3600), next);
            assert_eq!(local_day(at(y, m, d, 12, 0, off)), today);
        }
    }
}
