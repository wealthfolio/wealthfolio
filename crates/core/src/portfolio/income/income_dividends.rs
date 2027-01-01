//! What an investment held now is expected to pay over the next 12 months, from
//! the dividends per share that a market data provider knows.

use std::collections::BTreeSet;

use chrono::{Days, Months, NaiveDate};
use rust_decimal::Decimal;

use super::income_report::{BalanceHistory, EX_DATE_LEAD};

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

pub(super) struct ExpectedDividends {
    /// Those of the next 12 months.
    pub payments: Vec<ExpectedPayment>,
    /// What one unit is paid in these 12 months, when held before every ex-date.
    pub per_unit: Decimal,
}

/// The payments of the next 12 months. Each dividend is paid on its date, and
/// again a year later until the one that follows it is known. `None` when there
/// are none to go by: a first dividend counts once its amount is announced.
///
/// Whether a payment was recorded makes no difference: it is expected until its
/// date, and the one a year later from then on, so there is always one of them.
/// `recorded` are the days of the asset's recorded dividends, which tell how
/// long after an ex-date they are paid. `dividends` are in the order of their
/// ex-dates.
pub(super) fn expected_dividends(
    asset_id: &str,
    dividends: &[DividendPerShare],
    recorded: &BTreeSet<NaiveDate>,
    history: &BalanceHistory,
    today: NaiveDate,
) -> Option<ExpectedDividends> {
    let year = Months::new(12);
    let year_ago = today.checked_sub_months(year)?;
    let horizon = today.checked_add_months(year)?;
    let past: Vec<(NaiveDate, Decimal)> = dividends
        .iter()
        .filter(|dividend| dividend.ex_date <= today)
        .filter_map(|dividend| Some((dividend.ex_date, dividend.amount?)))
        .collect();
    // A provider that knows no past dividend, or none of the last year, knows
    // less than the payments recorded since.
    let knows_last_year = !past.is_empty() && dividends.last()?.ex_date > year_ago;
    if !knows_last_year && recorded.last().is_some_and(|date| *date > year_ago) {
        return None;
    }
    let paid_a_year = past.iter().filter(|(date, _)| *date > year_ago).count() as i64;
    let largest_shift = (365 / (2 * paid_a_year.max(1))).min(LARGEST_SHIFT_DAYS);
    let usual_lead = usual_lead(dividends, recorded);

    let mut payments = Vec::new();
    let mut per_unit = Decimal::ZERO;
    let mut followers: Vec<NaiveDate> = dividends.iter().map(|other| other.ex_date).collect();
    for dividend in dividends {
        let next = dividend.ex_date.checked_add_months(year)?;
        let follower = closest(followers.iter().copied(), next, largest_shift);
        if let Some(index) = follower {
            followers.remove(index);
        }
        // One that should have followed long ago won't.
        let is_repeated = follower.is_none() && (today - next).num_days() <= largest_shift;
        let paid_on = dividend
            .payment_date
            .or_else(|| dividend.ex_date.checked_add_days(usual_lead))?;
        // When the next one is late, its payment is the one of the year after.
        let payment = (0..=if is_repeated { 2 } else { 0 })
            .filter_map(|years| Some((years, paid_on.checked_add_months(Months::new(12 * years))?)))
            .find(|(_, date)| *date > today)
            .filter(|(_, date)| *date <= horizon);
        let Some((years, date)) = payment else {
            continue;
        };
        // Until its amount is known: as a year before, or as the last one.
        let amount = dividend.amount.or_else(|| {
            let year_before = dividend.ex_date.checked_sub_months(year)?;
            let dates = past.iter().map(|(date, _)| *date);
            closest(dates, year_before, largest_shift)
                .map_or(past.last(), |index| past.get(index))
                .map(|(_, amount)| *amount)
        });
        let Some(amount) = amount else {
            continue;
        };
        per_unit += amount;
        // Whoever holds it going into the ex-date is paid.
        let holders = match dividend.ex_date.pred_opt() {
            Some(day) if years == 0 => history.units_going_into(asset_id, day.min(today)),
            _ => history.units_by_account(asset_id, today),
        };
        // A guessed payment date is no announcement.
        let is_announced = years == 0 && dividend.payment_date.is_some();
        for (account_id, units) in holders {
            if let Some(amount) = amount.checked_mul(units) {
                payments.push(ExpectedPayment {
                    date,
                    account_id: account_id.to_string(),
                    amount,
                    ex_date: is_announced.then_some(dividend.ex_date),
                    is_exact: is_announced && dividend.amount.is_some() && dividend.is_in_base,
                });
            }
        }
    }
    (paid_a_year > 0 || !payments.is_empty()).then_some(ExpectedDividends { payments, per_unit })
}

/// The index of the date closest to `day`, at most `largest_shift` days away.
fn closest(
    dates: impl Iterator<Item = NaiveDate>,
    day: NaiveDate,
    largest_shift: i64,
) -> Option<usize> {
    dates
        .map(|date| (date - day).num_days().abs())
        .enumerate()
        .filter(|(_, shift)| *shift <= largest_shift)
        .min_by_key(|(_, shift)| *shift)
        .map(|(index, _)| index)
}

/// How long after their ex-dates dividends are paid: the median of those with a
/// payment date and of the recorded payments, each after the last ex-date.
fn usual_lead(dividends: &[DividendPerShare], recorded: &BTreeSet<NaiveDate>) -> Days {
    let announced = dividends
        .iter()
        .filter_map(|dividend| Some((dividend.ex_date, dividend.payment_date?)));
    let recorded = recorded.iter().filter_map(|date| {
        let after = dividends.partition_point(|dividend| dividend.ex_date <= *date);
        let ex_date = dividends[..after].last()?.ex_date;
        (*date <= ex_date.checked_add_months(LONGEST_LEAD)?).then_some((ex_date, *date))
    });
    let mut leads: Vec<i64> = announced
        .chain(recorded)
        .map(|(ex_date, paid_on)| (paid_on - ex_date).num_days())
        .collect();
    leads.sort_unstable();
    leads
        .get(leads.len() / 2)
        .and_then(|days| u64::try_from(*days).ok())
        .map_or(EX_DATE_LEAD, Days::new)
}
