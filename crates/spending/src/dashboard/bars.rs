//! Bars of the spending chart, alone and against the period before.

use std::collections::BTreeMap;

use chrono::{Datelike, Days, NaiveDate};
use wealthfolio_core::portfolio::dashboard_period::{BucketSize, CalendarMonth, DayRange};

use super::model::{ComparedBars, SpendingBar};
use crate::analytics::DayBucket;

/// Spending per day within the range.
fn daily_outflow(days: &[DayBucket], range: DayRange) -> BTreeMap<NaiveDate, f64> {
    let mut outflow = BTreeMap::new();
    for day in days {
        let Ok(date) = day.date.parse::<NaiveDate>() else {
            continue;
        };
        if date >= range.from && date <= range.to {
            *outflow.entry(date).or_default() += day.outflow;
        }
    }
    outflow
}

fn plus_days(date: NaiveDate, days: u64) -> NaiveDate {
    date.checked_add_days(Days::new(days)).unwrap_or(date)
}

/// First and last day of the calendar bucket holding `date`; weeks start on
/// Monday.
fn bucket_of(date: NaiveDate, size: BucketSize) -> (NaiveDate, NaiveDate) {
    match size {
        BucketSize::Day => (date, date),
        BucketSize::Week => {
            let back = u64::from(date.weekday().num_days_from_monday());
            let monday = date.checked_sub_days(Days::new(back)).unwrap_or(date);
            (monday, plus_days(monday, 6))
        }
        BucketSize::Month => {
            let month = CalendarMonth::of(date);
            (month.first_day(), month.last_day())
        }
    }
}

/// Bars by calendar day, week or month. Days without activity keep their place;
/// weeks and months appear once something happened in them.
pub(super) fn spending_bars(
    days: &[DayBucket],
    range: DayRange,
    size: BucketSize,
    today: NaiveDate,
) -> Vec<SpendingBar> {
    let outflow = daily_outflow(days, range);
    if outflow.is_empty() {
        return Vec::new();
    }
    let mut bars: BTreeMap<NaiveDate, SpendingBar> = BTreeMap::new();
    let mut add = |date: NaiveDate, amount: f64| {
        let (start, end) = bucket_of(date, size);
        let bar = bars.entry(start).or_insert_with(|| SpendingBar {
            start,
            from: start.max(range.from),
            to: end.min(range.to),
            amount: 0.0,
            is_future: true,
        });
        bar.amount += amount;
        bar.is_future &= date > today;
    };
    if size == BucketSize::Day {
        for date in range.from.iter_days().take_while(|date| *date <= range.to) {
            add(date, 0.0);
        }
    }
    for (date, amount) in outflow {
        add(date, amount);
    }
    bars.into_values().collect()
}

/// Average of the bars that have spending.
pub(super) fn average_bar(bars: &[SpendingBar]) -> Option<f64> {
    let spent: Vec<f64> = bars
        .iter()
        .map(|bar| bar.amount)
        .filter(|amount| *amount > 0.0)
        .collect();
    (!spent.is_empty()).then(|| spent.iter().sum::<f64>() / spent.len() as f64)
}

/// Bars counted from the first day of the range, so two ranges line up by
/// position: weeks are runs of seven days, months are clipped to the range.
fn positioned_bars(
    days: &[DayBucket],
    range: DayRange,
    size: BucketSize,
    today: NaiveDate,
) -> Vec<SpendingBar> {
    let first_month = CalendarMonth::of(range.from);
    let position = |date: NaiveDate| -> usize {
        let days = (date - range.from).num_days();
        let index = match size {
            BucketSize::Day => days,
            BucketSize::Week => days / 7,
            BucketSize::Month => i64::from(
                (date.year() - range.from.year()) * 12 + date.month() as i32
                    - range.from.month() as i32,
            ),
        };
        usize::try_from(index).unwrap_or(0)
    };
    if range.to < range.from {
        return Vec::new();
    }
    let mut bars: Vec<SpendingBar> = (0..=position(range.to))
        .map(|index| {
            let (from, to) = match size {
                BucketSize::Day => {
                    let day = plus_days(range.from, index as u64);
                    (day, day)
                }
                BucketSize::Week => {
                    let first = plus_days(range.from, index as u64 * 7);
                    (first, plus_days(first, 6))
                }
                BucketSize::Month => {
                    let month = first_month.plus(index as i32).unwrap_or(first_month);
                    (month.first_day(), month.last_day())
                }
            };
            let from = from.max(range.from);
            SpendingBar {
                start: from,
                from,
                to: to.min(range.to),
                amount: 0.0,
                is_future: from > today,
            }
        })
        .collect();
    for (date, amount) in daily_outflow(days, range) {
        if let Some(bar) = bars.get_mut(position(date)) {
            bar.amount += amount;
        }
    }
    bars
}

/// Both periods bar by bar. A position only one of them reaches stays, such as
/// the 31st day of one month.
pub(super) fn compared_bars(
    (days, range): (&[DayBucket], DayRange),
    (prior_days, prior_range): (&[DayBucket], DayRange),
    size: BucketSize,
    today: NaiveDate,
) -> Vec<ComparedBars> {
    let mut current = positioned_bars(days, range, size, today).into_iter();
    let mut prior = positioned_bars(prior_days, prior_range, size, today).into_iter();
    let mut pairs = Vec::new();
    loop {
        match (current.next(), prior.next()) {
            (None, None) => return pairs,
            (current, prior) => pairs.push(ComparedBars { current, prior }),
        }
    }
}

#[cfg(test)]
mod tests {
    //! Includes the cases of the web's `chart-comparison.test.ts`.
    use super::*;

    fn day(text: &str) -> NaiveDate {
        text.parse().unwrap()
    }

    fn range(from: &str, to: &str) -> DayRange {
        DayRange {
            from: day(from),
            to: day(to),
        }
    }

    fn spent(rows: &[(&str, f64)]) -> Vec<DayBucket> {
        rows.iter()
            .map(|(date, outflow)| DayBucket {
                date: date.to_string(),
                income: 0.0,
                outflow: *outflow,
            })
            .collect()
    }

    fn describe(bars: &[SpendingBar]) -> Vec<(String, f64, bool)> {
        bars.iter()
            .map(|bar| (bar.start.to_string(), bar.amount, bar.is_future))
            .collect()
    }

    #[test]
    fn days_keep_their_place_without_spending() {
        let bars = spending_bars(
            &spent(&[("2026-03-02", 20.0)]),
            range("2026-03-01", "2026-03-04"),
            BucketSize::Day,
            day("2026-03-03"),
        );
        assert_eq!(
            describe(&bars),
            [
                ("2026-03-01".into(), 0.0, false),
                ("2026-03-02".into(), 20.0, false),
                ("2026-03-03".into(), 0.0, false),
                ("2026-03-04".into(), 0.0, true),
            ]
        );
        assert_eq!(average_bar(&bars), Some(20.0));
        assert!(spending_bars(
            &[],
            range("2026-03-01", "2026-03-04"),
            BucketSize::Day,
            day("2026-03-03")
        )
        .is_empty());
        assert_eq!(average_bar(&[]), None);
    }

    #[test]
    fn weeks_start_on_monday_and_months_on_the_first() {
        let days = spent(&[
            ("2026-01-15", 10.0),
            ("2026-01-18", 5.0),
            ("2026-01-19", 7.0),
            ("2026-03-02", 3.0),
        ]);
        let shown = range("2026-01-14", "2026-03-31");
        let weeks = spending_bars(&days, shown, BucketSize::Week, day("2026-03-31"));
        assert_eq!(
            describe(&weeks),
            [
                ("2026-01-12".into(), 15.0, false),
                ("2026-01-19".into(), 7.0, false),
                ("2026-03-02".into(), 3.0, false),
            ]
        );
        // Opening a bar stays within the period shown.
        assert_eq!(weeks[0].from, day("2026-01-14"));
        assert_eq!(weeks[0].to, day("2026-01-18"));
        let months = spending_bars(&days, shown, BucketSize::Month, day("2026-03-31"));
        assert_eq!(
            describe(&months),
            [
                ("2026-01-01".into(), 22.0, false),
                ("2026-03-01".into(), 3.0, false)
            ]
        );
    }

    #[test]
    fn compared_days_keep_a_31st_day_only_one_month_has() {
        let pairs = compared_bars(
            (
                &spent(&[("2026-03-31", 31.0)]),
                range("2026-03-01", "2026-03-31"),
            ),
            (
                &spent(&[("2026-02-28", 28.0)]),
                range("2026-02-01", "2026-02-28"),
            ),
            BucketSize::Day,
            day("2026-04-10"),
        );
        assert_eq!(pairs.len(), 31);
        let amounts = |pair: &ComparedBars| {
            (
                pair.current.as_ref().map(|bar| bar.amount),
                pair.prior.as_ref().map(|bar| bar.amount),
            )
        };
        assert_eq!(amounts(&pairs[27]), (Some(0.0), Some(28.0)));
        assert_eq!(amounts(&pairs[30]), (Some(31.0), None));
        assert_eq!(pairs[27].difference(), Some(-28.0));
        assert_eq!(pairs[30].difference(), None);
    }

    #[test]
    fn compared_weeks_count_from_each_start_and_months_are_clipped() {
        let days = spent(&[
            ("2026-01-10", 1.0),
            ("2026-01-16", 2.0),
            ("2026-01-17", 4.0),
        ]);
        let shown = range("2026-01-10", "2026-02-05");
        let weeks = positioned_bars(&days, shown, BucketSize::Week, day("2026-01-20"));
        assert_eq!(
            describe(&weeks),
            [
                ("2026-01-10".into(), 3.0, false),
                ("2026-01-17".into(), 4.0, false),
                ("2026-01-24".into(), 0.0, true),
                ("2026-01-31".into(), 0.0, true),
            ]
        );
        assert_eq!(weeks[3].to, day("2026-02-05"));
        let months = positioned_bars(&days, shown, BucketSize::Month, day("2026-01-20"));
        assert_eq!(
            months
                .iter()
                .map(|bar| (bar.from, bar.to, bar.amount))
                .collect::<Vec<_>>(),
            [
                (day("2026-01-10"), day("2026-01-31"), 7.0),
                (day("2026-02-01"), day("2026-02-05"), 0.0),
            ]
        );
    }
}
