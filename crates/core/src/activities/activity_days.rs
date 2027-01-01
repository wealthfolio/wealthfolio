//! The calendar day an activity counts for when an import compares two.
//!
//! Import keys hash the UTC day of an activity's instant, which is not always
//! its day in the user's timezone. East of UTC a local midnight, where CSV
//! imports used to store a date without a time, falls on the UTC day before.
//! West of UTC an evening falls on the UTC day after. These rules say when two
//! instants share a day all the same, and when one UTC day is two local ones.

use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveTime, Utc};
use chrono_tz::Tz;

use crate::utils::time_utils::{activity_date_in_tz, local_date_start_utc};

/// How the days of two activities compare.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DayMatch {
    /// One local day.
    Same,
    /// One UTC day, which is all that keys compare, but two local ones, and
    /// nothing says which day one of them is for. It counts as a last resort.
    Unsure,
    /// Two days.
    Different,
}

/// The day an activity counts for: its day in `tz`. UTC midnight is how
/// sources send a bare date, so it names its UTC day in every timezone.
pub(crate) fn activity_day(instant: DateTime<Utc>, tz: Tz) -> NaiveDate {
    if instant.time() == NaiveTime::MIN {
        instant.date_naive()
    } else {
        activity_date_in_tz(instant, tz)
    }
}

/// Whether an instant is where a date without a time is stored, now or by an
/// earlier import: UTC midnight, or the start of a local day.
pub(crate) fn has_no_time(instant: DateTime<Utc>, tz: Tz) -> bool {
    instant.time() == NaiveTime::MIN || is_local_midnight(instant, tz)
}

fn is_local_midnight(instant: DateTime<Utc>, tz: Tz) -> bool {
    local_date_start_utc(activity_date_in_tz(instant, tz), tz).ok() == Some(instant)
}

/// Compares the days of two activities. Two times of day compare their UTC
/// day, as they always did. A date without a time is compared by its own day,
/// but for a time that can be that day's midnight further west: brokers send
/// their own midnight, which is the evening before for a user west of them.
pub(crate) fn match_days(a: DateTime<Utc>, b: DateTime<Utc>, tz: Tz) -> DayMatch {
    let (day_a, day_b) = (activity_day(a, tz), activity_day(b, tz));
    let (bare_a, bare_b) = (has_no_time(a, tz), has_no_time(b, tz));
    let one_utc_day = a.date_naive() == b.date_naive();
    if day_a == day_b && (one_utc_day || bare_a || bare_b) {
        return DayMatch::Same;
    }
    let west_midnight = |instant: DateTime<Utc>, day| {
        instant.date_naive() == day && could_start_elsewhere(instant, day)
    };
    let can_be_one = match (bare_a, bare_b) {
        (false, false) => true,
        (true, false) => west_midnight(b, day_a),
        (false, true) => west_midnight(a, day_b),
        (true, true) => false,
    };
    if one_utc_day && can_be_one {
        DayMatch::Unsure
    } else {
        DayMatch::Different
    }
}

/// Whether a UTC day holds two local days, so that one key can name both.
pub(crate) fn holds_two_local_days(utc_day: NaiveDate, tz: Tz) -> bool {
    let start = utc_day.and_time(NaiveTime::MIN).and_utc();
    let end = start + Duration::days(1) - Duration::nanoseconds(1);
    activity_date_in_tz(start, tz) != activity_date_in_tz(end, tz)
}

/// The date that stands for a local day in an import key when an activity of
/// another local day holds the key of `utc_day`: the same date 10,000 years
/// later, or 20,000 when it falls on the other UTC day, where no activity is.
/// Two times of one local day on two UTC days keep two keys that way.
pub(crate) fn local_day_key_date(day: NaiveDate, utc_day: NaiveDate) -> Option<NaiveDate> {
    let years = if day == utc_day { 10_000 } else { 20_000 };
    day.with_year(day.year() + years)
}

/// The other UTC day that the activity's day covers, if it covers two.
pub(crate) fn other_utc_day(instant: DateTime<Utc>, tz: Tz) -> Option<NaiveDate> {
    let day = activity_day(instant, tz);
    let first = local_date_start_utc(day, tz).ok()?;
    let last = local_date_start_utc(day.succ_opt()?, tz).ok()? - Duration::nanoseconds(1);
    [first, last]
        .map(|edge| edge.date_naive())
        .into_iter()
        .find(|utc_day| *utc_day != instant.date_naive())
}

/// Whether an earlier import stored the activity's day, sent without a time,
/// on this UTC day.
pub(crate) fn was_stored_on(instant: DateTime<Utc>, utc_day: NaiveDate, tz: Tz) -> bool {
    local_date_start_utc(activity_day(instant, tz), tz)
        .is_ok_and(|midnight| midnight.date_naive() == utc_day)
}

/// Whether an instant could be the midnight that starts `day` in some
/// timezone, from UTC-12 to UTC+14: where an import on a device set to another
/// timezone stored that day. Only a hint, since it can be a time of day too.
pub(crate) fn could_start_elsewhere(instant: DateTime<Utc>, day: NaiveDate) -> bool {
    let offset = day.and_time(NaiveTime::MIN).and_utc() - instant;
    offset >= Duration::hours(-12)
        && offset <= Duration::hours(14)
        && offset == Duration::minutes(offset.num_minutes() / 15 * 15)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::time_utils::calendar_day_instant;
    use DayMatch::{Different, Same, Unsure};

    fn at(text: &str) -> DateTime<Utc> {
        text.parse().expect("instant")
    }

    fn zone(name: &str) -> Tz {
        name.parse().expect("zone")
    }

    #[test]
    fn days_match_when_one_side_has_no_time() {
        for (tz, a, b, expected) in [
            // The 29th in Paris: its old midnight, its stored day, its times.
            (
                "Europe/Paris",
                "2026-12-28T23:00:00Z",
                "2026-12-29T00:00:00Z",
                Same,
            ),
            (
                "Europe/Paris",
                "2026-12-28T23:00:00Z",
                "2026-12-29T22:59:59Z",
                Same,
            ),
            (
                "Europe/Paris",
                "2026-12-28T23:30:00Z",
                "2026-12-29T00:00:00Z",
                Same,
            ),
            // The 28th and the 29th in Paris, on one UTC day.
            (
                "Europe/Paris",
                "2026-12-28T23:00:00Z",
                "2026-12-28T22:59:59Z",
                Different,
            ),
            (
                "Europe/Paris",
                "2026-12-28T23:00:00Z",
                "2026-12-28T00:00:00Z",
                Different,
            ),
            (
                "Europe/Paris",
                "2026-12-28T00:00:00Z",
                "2026-12-28T23:30:00Z",
                Different,
            ),
            // The 29th and the 30th in Paris.
            (
                "Europe/Paris",
                "2026-12-29T00:00:00Z",
                "2026-12-29T23:00:00Z",
                Different,
            ),
            // An afternoon of the 28th, then the 29th as an old import has it.
            (
                "Europe/Paris",
                "2026-12-28T13:30:00Z",
                "2026-12-28T23:00:00Z",
                Different,
            ),
            // The 28th and a morning of the 29th in Tokyo, on one UTC day.
            (
                "Asia/Tokyo",
                "2026-12-28T00:00:00Z",
                "2026-12-28T23:30:00Z",
                Different,
            ),
            // Two times of day keep comparing their UTC day.
            (
                "Europe/Paris",
                "2026-12-28T22:59:59Z",
                "2026-12-28T23:00:01Z",
                Unsure,
            ),
            (
                "Europe/Paris",
                "2026-12-28T23:30:00Z",
                "2026-12-29T10:00:00Z",
                Different,
            ),
            // The 29th in New York and its evening, then the 30th.
            (
                "America/New_York",
                "2026-12-29T05:00:00Z",
                "2026-12-30T01:00:00Z",
                Same,
            ),
            (
                "America/New_York",
                "2026-12-29T05:00:00Z",
                "2026-12-30T04:59:59Z",
                Same,
            ),
            (
                "America/New_York",
                "2026-12-29T05:00:00Z",
                "2026-12-30T05:00:00Z",
                Different,
            ),
            (
                "America/New_York",
                "2026-12-30T05:00:00Z",
                "2026-12-30T01:07:00Z",
                Different,
            ),
            (
                "America/New_York",
                "2026-12-29T19:00:00Z",
                "2026-12-30T01:00:00Z",
                Different,
            ),
            // The 28th in Los Angeles and that midnight in Toronto, which a
            // broker sends: it reads as 21:00 on the 27th.
            (
                "America/Los_Angeles",
                "2026-12-28T08:00:00Z",
                "2026-12-28T05:00:00Z",
                Unsure,
            ),
            // A bare date sent as UTC midnight is that date, not the evening
            // before it in New York.
            (
                "America/New_York",
                "2026-12-29T05:00:00Z",
                "2026-12-29T00:00:00Z",
                Same,
            ),
            (
                "America/New_York",
                "2026-12-28T05:00:00Z",
                "2026-12-29T00:00:00Z",
                Different,
            ),
        ] {
            let tz = zone(tz);
            assert_eq!(match_days(at(a), at(b), tz), expected, "{tz} {a} {b}");
            assert_eq!(match_days(at(b), at(a), tz), expected, "{tz} {b} {a}");
        }
    }

    #[test]
    fn a_local_day_covers_one_or_two_utc_days() {
        for (tz, instant, expected) in [
            ("Europe/Paris", "2026-12-29T10:00:00Z", Some("2026-12-28")),
            ("Europe/Paris", "2026-12-28T23:30:00Z", Some("2026-12-29")),
            (
                "America/New_York",
                "2026-12-29T10:00:00Z",
                Some("2026-12-30"),
            ),
            (
                "America/New_York",
                "2026-12-30T01:00:00Z",
                Some("2026-12-29"),
            ),
            (
                "America/New_York",
                "2026-12-29T00:00:00Z",
                Some("2026-12-30"),
            ),
            ("Europe/London", "2026-12-29T10:00:00Z", None),
            ("Europe/London", "2026-07-14T10:00:00Z", Some("2026-07-13")),
            ("UTC", "2026-12-29T10:00:00Z", None),
        ] {
            let expected = expected.map(|day| day.parse().expect("day"));
            assert_eq!(
                other_utc_day(at(instant), zone(tz)),
                expected,
                "{tz} {instant}"
            );
        }
    }

    /// The midnight an earlier import stored names one day only, in every
    /// timezone and through every clock change.
    #[test]
    fn a_stored_date_names_its_own_day_in_every_timezone() {
        let first: NaiveDate = "2025-01-01".parse().expect("day");
        for tz in chrono_tz::TZ_VARIANTS {
            for day in first.iter_days().take(2 * 365) {
                let stored = |day| {
                    let midnight = local_date_start_utc(day, tz).expect("day exists");
                    [midnight, calendar_day_instant(day, tz)]
                };
                let [old, new] = stored(day);
                assert_eq!(match_days(old, new, tz), Same, "{tz} {day}");
                for next in stored(day.succ_opt().expect("next day")) {
                    assert_eq!(match_days(old, next, tz), Different, "{tz} {day}");
                    assert_eq!(match_days(new, next, tz), Different, "{tz} {day}");
                }
            }
        }
    }

    #[test]
    fn a_midnight_elsewhere_is_a_whole_quarter_hour_around_the_day() {
        let day: NaiveDate = "2026-12-29".parse().expect("day");
        for (instant, expected) in [
            ("2026-12-28T10:00:00Z", true),
            ("2026-12-28T09:45:00Z", false),
            ("2026-12-28T15:00:00Z", true),
            ("2026-12-28T18:15:00Z", true),
            ("2026-12-28T15:07:00Z", false),
            ("2026-12-28T15:00:01Z", false),
            ("2026-12-29T12:00:00Z", true),
            ("2026-12-29T12:15:00Z", false),
        ] {
            assert_eq!(
                could_start_elsewhere(at(instant), day),
                expected,
                "{instant}"
            );
        }
    }
}
