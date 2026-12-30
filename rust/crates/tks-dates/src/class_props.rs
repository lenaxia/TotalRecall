//! Property tests of the year resolver (`pick_year`): a month-day without a year resolves to that month and day in some year;
//! `future` never lands more than `FUTURE_TOLERANCE_DAYS` before the anchor, `past` never more than `PAST_TOLERANCE_DAYS` after it,
//! and the chosen year is the nearest eligible one (checked by brute force over 25 candidate years); `unknown` picks a nearest
//! year. Generated over anchors 2029-2031, every month, every valid day (Feb 29 included), and the three directions; days that
//! exist in no year (Feb 30, Apr 31) are refused.

use crate::{FUTURE_TOLERANCE_DAYS, PAST_TOLERANCE_DAYS, pick_year, shift_days, valid_date};
use chrono::Datelike;

struct Lcg(u64);
impl Lcg {
    fn next(&mut self, n: u64) -> i64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        i64::try_from((self.0 >> 33) % n).unwrap_or(0)
    }
}

#[test]
#[allow(clippy::many_single_char_names, clippy::too_many_lines)] // a generator, a store, a retriever, a date
fn class_year_resolver_picks_the_nearest_eligible_year() {
    let mut g = Lcg(0xda7e_2029);
    let start = valid_date(2029, 1, 1).unwrap_or_else(|| unreachable!());
    let mut checked = 0;
    for _ in 0..4000 {
        let anchor = shift_days(start, g.next(1095)).unwrap_or_else(|_| unreachable!());
        let month = 1 + g.next(12);
        let day = 1 + g.next(31);
        let dir = ["future", "past", "unknown"][usize::try_from(g.next(3)).unwrap_or(0)];
        let exists = (2020..2040).any(|y| valid_date(y, month, day).is_some());
        let r = pick_year(month, Some(day), anchor, dir);
        if !exists {
            assert!(r.is_err(), "{month}-{day} exists in no year but resolved: {r:?}");
            continue;
        }
        let (got, _, _) = r.unwrap_or_else(|e| panic!("{month}-{day} {dir} from {anchor}: {e:?}"));
        assert_eq!(
            (i64::from(got.month()), i64::from(got.day())),
            (month, day),
            "{dir} from {anchor}"
        );
        let off = |d: chrono::NaiveDate| (d - anchor).num_days();
        let eligible = |o: i64| match dir {
            "future" => o >= -FUTURE_TOLERANCE_DAYS,
            "past" => o <= PAST_TOLERANCE_DAYS,
            _ => true,
        };
        assert!(
            eligible(off(got)),
            "{month}-{day} {dir} from {anchor}: {got} is not eligible"
        );
        let best = (i64::from(anchor.year()) - 12..=i64::from(anchor.year()) + 12)
            .filter_map(|y| valid_date(y, month, day))
            .map(off)
            .filter(|o| eligible(*o))
            .map(i64::abs)
            .min()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(
            off(got).abs(),
            best,
            "{month}-{day} {dir} from {anchor}: {got} is not the nearest eligible year"
        );
        checked += 1;
    }
    assert!(checked > 3000, "{checked}");
}
