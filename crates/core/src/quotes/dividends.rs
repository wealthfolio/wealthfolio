//! Dividends per share of held investments, kept from the market data providers.

use chrono::{DateTime, Days, Months, NaiveDate, NaiveTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

/// How far back dividends are kept: the last year, and before it enough to tell
/// which of them came again since.
pub(super) const DIVIDEND_HISTORY: Days = Days::new(500);

/// Dividends change a few times a year and are announced weeks ahead, and some
/// providers allow only a few requests a day.
const REFRESH_AFTER: Days = Days::new(7);

/// When to try again after a failure.
pub(super) const RETRY_AFTER: Days = Days::new(1);

/// How much later than last year's a dividend is looked for daily.
const LATE_FOR_DAYS: i64 = 14;

/// How long dividends are relied on when they can't be fetched again.
const CURRENT_FOR: Days = Days::new(30);

/// How far apart two dates of one ex-date can be: providers' days differ around
/// midnight UTC.
const SAME_EX_DATE_DAYS: i64 = 3;

/// A dividend paid or announced.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetDividend {
    pub ex_date: NaiveDate,
    pub payment_date: Option<NaiveDate>,
    /// Per share, in `currency`.
    pub amount: Option<Decimal>,
    pub currency: String,
}

/// The dividends of an asset by ex-date, as last fetched.
#[derive(Debug, Clone, PartialEq)]
pub struct AssetDividends {
    pub asset_id: String,
    pub dividends: Vec<AssetDividend>,
    pub fetched_at: DateTime<Utc>,
    /// When to fetch them again.
    pub refresh_at: DateTime<Utc>,
}

impl AssetDividends {
    /// Whether they were fetched lately enough to rely on.
    pub fn is_current(&self, today: NaiveDate) -> bool {
        self.fetched_at.date_naive() + CURRENT_FOR >= today
    }
}

/// When dividends fetched `now` are to be fetched again: in a week, or as soon
/// as there should be a new one, the day after an ex-date or a year after it,
/// and daily while that one is late.
pub(super) fn next_refresh(dividends: &[AssetDividend], now: DateTime<Utc>) -> DateTime<Utc> {
    let today = now.date_naive();
    let new_dividend = dividends
        .iter()
        .flat_map(|dividend| [dividend.ex_date, dividend.ex_date + Months::new(12)])
        .filter(|date| *date >= today)
        .min()
        .map(|date| (date + Days::new(1)).and_time(NaiveTime::MIN).and_utc());
    let is_late = dividends.iter().any(|dividend| {
        let due = dividend.ex_date + Months::new(12);
        (1..=LATE_FOR_DAYS).contains(&(today - due).num_days())
            && dividends
                .iter()
                .all(|other| (other.ex_date - due).num_days().abs() > LATE_FOR_DAYS)
    });
    if is_late {
        return now + RETRY_AFTER;
    }
    let in_a_week = now + REFRESH_AFTER;
    new_dividend.map_or(in_a_week, |date| date.min(in_a_week))
}

/// One list of those paid and those announced. A dividend can be in both from
/// its ex-date until it is paid: then one has its amount, the other its
/// payment date.
pub(super) fn merge_dividends(
    mut dividends: Vec<AssetDividend>,
    announced: Vec<AssetDividend>,
) -> Vec<AssetDividend> {
    for dividend in announced {
        let same = dividends
            .iter_mut()
            .find(|known| is_same_ex_date(known, &dividend));
        match same {
            Some(known) => {
                known.payment_date = dividend.payment_date;
                if known.amount.is_none() {
                    known.amount = dividend.amount;
                }
            }
            None => dividends.push(dividend),
        }
    }
    dividends.sort_by_key(|dividend| dividend.ex_date);
    dividends
}

/// Providers tell a payment date only until that day: those known `before` stay.
pub(super) fn keep_payment_dates(dividends: &mut [AssetDividend], before: &[AssetDividend]) {
    for dividend in dividends {
        if dividend.payment_date.is_none() {
            dividend.payment_date = before
                .iter()
                .find(|known| is_same_ex_date(known, dividend))
                .and_then(|known| known.payment_date);
        }
    }
}

fn is_same_ex_date(one: &AssetDividend, other: &AssetDividend) -> bool {
    (one.ex_date - other.ex_date).num_days().abs() <= SAME_EX_DATE_DAYS
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    #[test]
    fn dividends_are_fetched_again_in_a_week_or_when_a_new_one_should_be_there() {
        let now: DateTime<Utc> = "2026-09-25T15:00:00Z".parse().unwrap();
        let next = |ex_date: &str| {
            let dividend = AssetDividend {
                ex_date: ex_date.parse().unwrap(),
                payment_date: None,
                amount: None,
                currency: "USD".to_string(),
            };
            next_refresh(&[dividend], now).to_rfc3339()
        };
        let in_a_week = "2026-10-02T15:00:00+00:00";
        // Announced for Monday, or a year ago then.
        assert_eq!(next("2026-09-28"), "2026-09-29T00:00:00+00:00");
        assert_eq!(next("2025-09-28"), "2026-09-29T00:00:00+00:00");
        assert_eq!(next("2026-11-28"), in_a_week);
        assert_eq!(next("2026-06-26"), in_a_week);
        // Later than last year's, until it is given up.
        assert_eq!(next("2025-09-20"), "2026-09-26T15:00:00+00:00");
        assert_eq!(next("2025-09-05"), in_a_week);
    }

    #[test]
    fn a_dividend_past_its_ex_date_and_still_announced_is_one() {
        let dividend = |ex_date: &str, payment_date: Option<&str>, amount| AssetDividend {
            ex_date: ex_date.parse().unwrap(),
            payment_date: payment_date.map(|date| date.parse().unwrap()),
            amount,
            currency: "USD".to_string(),
        };
        let merged = merge_dividends(
            vec![
                dividend("2026-09-30", None, Some(dec!(0.27))),
                dividend("2026-12-30", None, Some(dec!(0.28))),
            ],
            vec![
                dividend("2026-12-31", Some("2027-01-15"), None),
                dividend("2027-01-29", Some("2027-02-12"), None),
            ],
        );
        assert_eq!(
            merged,
            vec![
                dividend("2026-09-30", None, Some(dec!(0.27))),
                dividend("2026-12-30", Some("2027-01-15"), Some(dec!(0.28))),
                dividend("2027-01-29", Some("2027-02-12"), None),
            ]
        );
    }
}
