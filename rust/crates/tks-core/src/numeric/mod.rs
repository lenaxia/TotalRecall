//! Deterministic quantisation of scores and confidences (port of `tks/numeric.py`).
//!
//! Python's `round(x, n)` rounds the *binary* value half-to-even (`round(2.675, 2) == 2.67`), so a threshold test on a rounded
//! score can flip with an arithmetic reordering and differs between languages. Here a value is first turned into its
//! **shortest round-trip decimal text** (Python `repr(float)`; Rust's `{:e}` formatting yields the same digits), then rounded
//! with an explicit rule on that decimal: `ROUND_HALF_UP`, ties away from zero (`0.0005 -> 0.001`, `-0.0005 -> -0.001`).
//!
//! * [`q3`] integer thousandths (`0.8049999 -> 805`, `2.675 -> 2675`), [`quantise`] for other precisions.
//! * [`qf`] / [`q3f`] the quantised value as `f64` (`numerator / 10^places`, correctly rounded, so equal to the float literal
//!   of that decimal).
//! * [`fmt`] fixed-point text with the same rule (replaces `format!("{x:.2}")`).
//!
//! NaN and infinities are `invalid_value`. Results are `i128`; a value whose scaled integer does not fit is `out_of_range`
//! (Python would return a big integer; no TKS score comes near 10^38).

use crate::Fault;

/// A decimal number: `(-1)^negative * digits * 10^exp10`, with `digits` an ASCII digit string without leading zeros
/// (empty means zero).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Decimal {
    negative: bool,
    digits: String,
    exp10: i64,
}

impl Decimal {
    fn from_f64(x: f64) -> Result<Self, Fault> {
        if !x.is_finite() {
            return Err(Fault::invalid_value(format!("cannot quantise {x:?}")));
        }
        Self::parse(&shortest_repr(x))
    }

    fn from_i128(x: i128) -> Self {
        Self {
            negative: x < 0,
            digits: strip_zeros(&x.unsigned_abs().to_string()),
            exp10: 0,
        }
    }

    /// `[+-]digits[.digits][e[+-]digits]` (Python `Decimal(str)` without the `NaN`/`Infinity` forms).
    fn parse(text: &str) -> Result<Self, Fault> {
        let bad = || Fault::invalid_value(format!("invalid decimal {text:?}"));
        let t = text.trim();
        let (negative, rest) = match t.as_bytes().first() {
            Some(b'-') => (true, &t[1..]),
            Some(b'+') => (false, &t[1..]),
            _ => (false, t),
        };
        let (mantissa, exp) = match rest.find(['e', 'E']) {
            Some(i) => (&rest[..i], rest[i + 1..].parse::<i64>().map_err(|_| bad())?),
            None => (rest, 0),
        };
        let (int_part, frac_part) = match mantissa.split_once('.') {
            Some((a, b)) => (a, b),
            None => (mantissa, ""),
        };
        if int_part.is_empty() && frac_part.is_empty() {
            return Err(bad());
        }
        if !int_part
            .bytes()
            .chain(frac_part.bytes())
            .all(|b| b.is_ascii_digit())
        {
            return Err(bad());
        }
        let frac_len = i64::try_from(frac_part.len()).map_err(|_| bad())?;
        let digits = strip_zeros(&format!("{int_part}{frac_part}"));
        Ok(Self {
            negative,
            digits,
            exp10: exp - frac_len,
        })
    }

    /// `self * 10^places` rounded to an integer, half up (ties away from zero), as a signed value.
    fn quantise(&self, places: u32) -> Result<i128, Fault> {
        if self.digits.is_empty() {
            return Ok(0);
        }
        let exp = self.exp10 + i64::from(places);
        let too_big = || Fault::out_of_range("quantised value does not fit in 128 bits");
        let magnitude: String = if exp >= 0 {
            if i64::try_from(self.digits.len()).map_or(true, |l| l.saturating_add(exp) > 38) {
                return Err(too_big());
            }
            let mut s = self.digits.clone();
            s.extend(std::iter::repeat_n(
                '0',
                usize::try_from(exp).map_err(|_| too_big())?,
            ));
            s
        } else {
            let drop = usize::try_from(-exp).map_err(|_| too_big())?;
            if drop > self.digits.len() {
                // |value| < 0.1 of the last kept place: rounds to zero
                return Ok(0);
            }
            let keep = self.digits.len() - drop;
            let (kept, dropped) = self.digits.split_at(keep);
            let round_up = dropped.as_bytes().first().is_some_and(|d| *d >= b'5');
            let mut n: u128 = if kept.is_empty() {
                0
            } else {
                kept.parse().map_err(|_| too_big())?
            };
            if round_up {
                n = n.checked_add(1).ok_or_else(too_big)?;
            }
            n.to_string()
        };
        let n: u128 = magnitude.parse().map_err(|_| too_big())?;
        let n = i128::try_from(n).map_err(|_| too_big())?;
        Ok(if self.negative { -n } else { n })
    }
}

/// Shortest round-trip decimal text of a finite float, equal to Python's `repr` digits.
///
/// Rust's `{:e}` yields the shortest digit string (`"8.049999e-1"`, `"1e-7"`), but when two shortest strings both round-trip
/// it may pick the larger one where Python picks the one closest to the exact value (ties: even digit). Example found by the
/// differential test: `-1982426649562443.2` (exact value `...443.25`): Python `repr` ends in `.2`, `{:e}` ends in `.3`.
/// Re-rendering the same number of digits with Rust's exact, round-half-even formatter and keeping it when it round-trips
/// gives Python's choice. (For scores in [0, 1] the two never differ in practice: a tie needs an exact decimal expansion
/// of 18 significant digits.)
fn shortest_repr(x: f64) -> String {
    let short = format!("{x:e}");
    let digits = short
        .split('e')
        .next()
        .map_or(0, |m| m.bytes().filter(u8::is_ascii_digit).count());
    if digits >= 2 {
        let exact = format!("{x:.prec$e}", prec = digits - 1);
        if exact.parse::<f64>().is_ok_and(|y| y.to_bits() == x.to_bits()) {
            return exact;
        }
    }
    short
}

fn strip_zeros(s: &str) -> String {
    s.trim_start_matches('0').to_string()
}

/// `x * 10^places`, rounded half up (away from zero on ties) on the shortest decimal text of the float.
pub fn quantise(x: f64, places: u32) -> Result<i128, Fault> {
    Decimal::from_f64(x)?.quantise(places)
}

/// Integer input (exact).
pub fn quantise_int(x: i128, places: u32) -> Result<i128, Fault> {
    Decimal::from_i128(x).quantise(places)
}

/// Decimal text input such as `"2.5"` or `"1e-3"`.
pub fn quantise_text(x: &str, places: u32) -> Result<i128, Fault> {
    Decimal::parse(x)?.quantise(places)
}

/// Integer thousandths of a float.
pub fn q3(x: f64) -> Result<i128, Fault> {
    quantise(x, 3)
}

/// Integer thousandths of an integer.
pub fn q3_int(x: i128) -> Result<i128, Fault> {
    quantise_int(x, 3)
}

/// `numerator / 10^places` as a float, correctly rounded (the same value as Python's `int / 10 ** places`).
fn scaled(numerator: i128, places: u32) -> f64 {
    format!("{numerator}e-{places}").parse().unwrap_or(f64::NAN)
}

/// Float with `places` decimals, rounded as [`quantise`].
pub fn qf(x: f64, places: u32) -> Result<f64, Fault> {
    Ok(scaled(quantise(x, places)?, places))
}

/// Float with 3 decimals (the replacement for `round(x, 3)`).
pub fn q3f(x: f64) -> Result<f64, Fault> {
    qf(x, 3)
}

/// Fixed-point text with the same half-up rule (the replacement for `format!("{x:.2}")`).
pub fn fmt(x: f64, places: u32) -> Result<String, Fault> {
    let n = quantise(x, places)?;
    let sign = if n < 0 { "-" } else { "" };
    let n = n.unsigned_abs();
    if places == 0 {
        return Ok(format!("{sign}{n}"));
    }
    let scale = 10u128.pow(places);
    Ok(format!(
        "{sign}{}.{:0width$}",
        n / scale,
        n % scale,
        width = places as usize
    ))
}

#[cfg(test)]
#[allow(clippy::unreadable_literal, clippy::inconsistent_digit_grouping)]
// literals mirror the Python golden table
mod tests;
