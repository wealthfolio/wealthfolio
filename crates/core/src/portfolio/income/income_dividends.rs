//! What an investment held now is expected to pay over the next 12 months, from
//! the dividends per share that a market data provider knows.

use std::collections::BTreeSet;

use chrono::{Days, Months, NaiveDate};
use rust_decimal::Decimal;

use super::income_report::{BalanceHistory, DATE_SHIFT, EX_DATE_LEAD};

/// How long after its ex-date a recorded payment can still be that dividend's.
const LONGEST_LEAD: Months = Months::new(3);

/// The most that a dividend's ex-date moves from one year to the next.
const LARGEST_SHIFT_DAYS: i64 = 60;

/// A dividend per share.
#[derive(Debug, Clone)]
pub(super) struct DividendPerShare {
    pub ex_date: NaiveDate,
    pub payment_date: Option<NaiveDate>,
    /// In the base currency, at today's rate.
    pub amount: Option<Decimal>,
    /// Whether it is paid in the base currency.
    pub is_in_base: bool,
}

/// A payment to one account in the next 12 months.
#[derive(Debug, Clone)]
pub(super) struct ExpectedPayment {
    pub date: NaiveDate,
    pub account_id: String,
    pub amount: Decimal,
    /// Known of an announced dividend, whose payment date is known too.
    pub ex_date: Option<NaiveDate>,
    /// Whether the amount is known to the cent, rather than an estimate.
    pub is_exact: bool,
}

/// The payments of the next 12 months: dividends announced or past their
/// ex-date and not paid yet, then those of the last 12 months made again a year
/// later. `None` when the last 12 months had none to go by.
///
/// `dividends` are in the order of their ex-dates, and `recorded` are the days
/// the accounts recorded a dividend of the asset.
pub(super) fn expected_dividends(
    asset_id: &str,
    dividends: &[DividendPerShare],
    recorded: &BTreeSet<NaiveDate>,
    history: &BalanceHistory,
    today: NaiveDate,
) -> Option<Vec<ExpectedPayment>> {
    let year = Months::new(12);
    let year_ago = today.checked_sub_months(year)?;
    let horizon = today.checked_add_months(year)?;
    // An announced dividend keeps its place past its ex-date until its amount
    // is known.
    let (past, announced): (Vec<&DividendPerShare>, Vec<&DividendPerShare>) = dividends
        .iter()
        .partition(|dividend| dividend.ex_date <= today && dividend.amount.is_some());
    let past: Vec<(&DividendPerShare, Decimal)> = past
        .into_iter()
        .filter_map(|dividend| Some((dividend, dividend.amount?)))
        .collect();
    let paid_a_year = past
        .iter()
        .filter(|(dividend, _)| dividend.ex_date > year_ago)
        .count() as i64;
    let (_, latest_amount) = *past.last().filter(|_| paid_a_year > 0)?;

    let paid_on = |dividend: &DividendPerShare| {
        // Some record a dividend on its ex-date.
        if recorded.contains(&dividend.ex_date) {
            return Some(dividend.ex_date);
        }
        // A broker can pay a little ahead of the date it was given.
        let earliest = dividend
            .payment_date
            .and_then(|date| date.checked_sub_days(DATE_SHIFT))
            .map_or(dividend.ex_date, |early| early.max(dividend.ex_date));
        let latest = dividend.ex_date.checked_add_months(LONGEST_LEAD)?;
        recorded
            .range(earliest..)
            .next()
            .copied()
            .filter(|date| *date <= latest)
            .or(dividend.payment_date)
    };
    let mut leads: Vec<i64> = dividends
        .iter()
        .filter_map(|dividend| Some((paid_on(dividend)? - dividend.ex_date).num_days()))
        .collect();
    leads.sort_unstable();
    let usual_lead = leads
        .get(leads.len() / 2)
        .and_then(|days| u64::try_from(*days).ok())
        .map_or(EX_DATE_LEAD, Days::new);
    let payment_date = |dividend: &DividendPerShare| {
        paid_on(dividend).or_else(|| dividend.ex_date.checked_add_days(usual_lead))
    };

    let mut expected = Vec::new();
    let mut expect = |date: NaiveDate, amount: Decimal, dividend: Option<&DividendPerShare>| {
        // Whoever holds it going into the ex-date is paid.
        let held_on = dividend
            .and_then(|dividend| dividend.ex_date.pred_opt())
            .map_or(today, |day| day.min(today));
        // A guessed payment date is no announcement.
        let announced = dividend.filter(|dividend| dividend.payment_date.is_some());
        for (account_id, units) in history.units_by_account(asset_id, held_on) {
            if let Some(amount) = amount.checked_mul(units) {
                expected.push(ExpectedPayment {
                    date,
                    account_id: account_id.to_string(),
                    amount,
                    ex_date: announced.map(|dividend| dividend.ex_date),
                    is_exact: announced
                        .is_some_and(|dividend| dividend.amount.is_some() && dividend.is_in_base),
                });
            }
        }
    };

    for (dividend, amount) in &past {
        if let Some(date) = payment_date(dividend).filter(|date| *date > today) {
            expect(date, *amount, Some(dividend));
        }
    }

    // A payment recorded around `date` that is of none of the known dividends.
    let known_payments: BTreeSet<NaiveDate> = dividends.iter().filter_map(paid_on).collect();
    let paid_near = |date: NaiveDate| {
        recorded
            .range(date.checked_sub_days(DATE_SHIFT)?..=date.checked_add_days(DATE_SHIFT)?)
            .find(|paid| !known_payments.contains(paid))
            .copied()
    };

    // Each dividend is made again a year later, unless the one that follows it
    // is known already: that one counts instead. When that one is late or not
    // reported yet, and its payment was due or made, the next is a year after.
    let largest_shift = (365 / (2 * paid_a_year)).min(LARGEST_SHIFT_DAYS);
    let mut followers: Vec<NaiveDate> = past
        .iter()
        .map(|(dividend, _)| dividend.ex_date)
        .chain(announced.iter().map(|dividend| dividend.ex_date))
        .collect();
    let mut amounts_before = Vec::new();
    for (dividend, amount) in &past {
        let next = dividend.ex_date.checked_add_months(year)?;
        let follower = followers
            .iter()
            .enumerate()
            .map(|(index, date)| (index, (*date - next).num_days().abs()))
            .filter(|(_, shift)| *shift <= largest_shift)
            .min_by_key(|(_, shift)| *shift);
        if let Some((index, _)) = follower {
            amounts_before.push((followers.remove(index), *amount));
        } else if (today - next).num_days() <= largest_shift {
            let date = payment_date(dividend)
                .and_then(|date| date.checked_add_months(year))
                .and_then(|date| match paid_near(date) {
                    Some(paid) => paid.checked_add_months(year),
                    None if date > today => Some(date),
                    None => date.checked_add_months(year),
                })
                .filter(|date| *date <= horizon);
            if let Some(date) = date {
                expect(date, *amount, None);
            }
        }
    }

    for dividend in announced {
        let amount = dividend.amount.unwrap_or_else(|| {
            amounts_before
                .iter()
                .find(|(ex_date, _)| *ex_date == dividend.ex_date)
                .map_or(latest_amount, |(_, amount)| *amount)
        });
        if let Some(date) = payment_date(dividend).filter(|date| *date > today && *date <= horizon)
        {
            expect(date, amount, Some(dividend));
        }
    }
    Some(expected)
}
