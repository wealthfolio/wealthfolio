//! Income over any dates, what the last 12 months of payments suggest for the
//! next 12, and the yield they give on what is held now.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use chrono::{Datelike, Days, Months, NaiveDate};
use rust_decimal::Decimal;
use serde::Serialize;
use wealthfolio_portfolio_engine as engine;

use super::income_dividends::{expected_dividends, DividendPerShare, ExpectedDividends};
use crate::activities::{ACTIVITY_TYPE_DIVIDEND, ACTIVITY_TYPE_INTEREST};
use crate::constants::DISPLAY_DECIMAL_PRECISION;
use crate::portfolio::holdings::IncompleteHoldingsAccount;
use crate::portfolio::snapshot::{AccountStateSnapshot, SnapshotSource};

/// Kind of income that belongs to no asset, as the income query reports it.
const CASH_KIND: &str = "CASH";
/// Decimal places kept in ratios, enough for a hundredth of a percent.
const RATIO_PRECISION: u32 = 6;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IncomeReport {
    pub currency: String,
    /// First day covered; absent for all time.
    pub start_date: Option<NaiveDate>,
    /// Last day covered, never after today.
    pub end_date: NaiveDate,
    /// Gross income received in the period.
    pub received: Decimal,
    pub dividends: Decimal,
    pub interest: Decimal,
    pub other_income: Decimal,
    /// Income received on the same dates a year earlier; absent for all time
    /// and for more than a year.
    pub previous: Option<Decimal>,
    /// Growth over `previous`, as a ratio; absent when there was none.
    pub growth: Option<Decimal>,
    /// The last 12 months of payments made again on what is held now.
    /// Absent when there is nothing to estimate from.
    pub next_year: Option<Decimal>,
    /// The payments expected in the next 12 months, first to last. Whatever the
    /// period.
    pub upcoming: Vec<IncomeUpcomingPayment>,
    /// Holdings that paid but were held for less than a year: they are in
    /// neither `next_year` nor the yields.
    pub short_history_count: usize,
    /// What investments pay in a year on the units held now, over their value
    /// now, as a ratio. More than `next_year` when some were bought too late for
    /// a payment on its way, less when some were sold since its ex-date.
    pub yield_on_value: Option<Decimal>,
    /// The same over what they cost.
    pub yield_on_cost: Option<Decimal>,
    pub holdings: Vec<IncomeReportHolding>,
    /// Every month of the period, then of the next 12 when it reaches today.
    pub months: Vec<IncomeReportMonth>,
    /// Currencies with income but no exchange rate to `currency`: that income
    /// is left out of every amount.
    pub unconverted_currencies: BTreeSet<String>,
    /// Accounts whose holdings may be missing or out of date.
    pub incomplete_accounts: Vec<IncompleteHoldingsAccount>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IncomeReportHolding {
    pub asset_id: String,
    pub symbol: String,
    pub name: String,
    /// Interest on cash rather than income of an investment.
    pub is_cash: bool,
    pub received: Decimal,
    /// Part of the period's income, as a ratio.
    pub share: Option<Decimal>,
    pub next_year: Option<Decimal>,
    pub yield_on_value: Option<Decimal>,
    pub yield_on_cost: Option<Decimal>,
    /// Held now, but for less than a year.
    pub is_short_history: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IncomeReportMonth {
    /// `YYYY-MM`.
    pub month: String,
    pub received: Decimal,
    pub estimated: Decimal,
    /// Received on the month's covered dates a year earlier.
    pub previous: Decimal,
    pub items: Vec<IncomeReportItem>,
}

/// A payment expected on one day, over every account.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IncomeUpcomingPayment {
    pub date: NaiveDate,
    pub asset_id: String,
    pub symbol: String,
    pub name: String,
    pub is_cash: bool,
    pub amount: Decimal,
    /// Whether the amount is an estimate, even of an announced dividend.
    pub is_estimate: bool,
    /// Present when the dividend is announced.
    pub ex_date: Option<NaiveDate>,
}

/// A month's income of one asset in one account.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IncomeReportItem {
    pub asset_id: String,
    pub symbol: String,
    pub account_id: String,
    pub account_name: String,
    pub received: Decimal,
    pub estimated: Decimal,
}

/// About how long before its payment day a dividend's ex-date is.
pub(super) const EX_DATE_LEAD: Days = Days::new(21);

/// How much earlier than a year ago's a payment can come and still be the same
/// one: less than half a month, so that a monthly payment is not taken for the
/// next.
const DATE_SHIFT: Days = Days::new(14);

/// The highest yearly rate on cash taken for a real one: 15%.
const HIGHEST_INTEREST_RATE: Decimal = Decimal::from_parts(15, 0, 0, false, 2);

/// One income activity through today, with its amount in the base currency.
#[derive(Debug, Clone)]
pub(super) struct Payment {
    pub date: NaiveDate,
    pub income_type: String,
    pub asset_id: String,
    pub asset_kind: String,
    pub symbol: String,
    pub name: String,
    pub account_id: String,
    pub account_name: String,
    pub currency: String,
    /// In `currency`.
    pub original_amount: Decimal,
    /// At the rate of its day; absent without an exchange rate.
    pub amount: Option<Decimal>,
    /// At today's rate, for the estimate.
    pub amount_today: Option<Decimal>,
}

/// An investment held now, over the whole scope.
#[derive(Debug, Clone)]
pub(super) struct HeldNow {
    pub symbol: String,
    pub name: String,
    pub quantity: Decimal,
    pub value: Option<Decimal>,
    pub cost: Option<Decimal>,
}

struct Balances {
    date: NaiveDate,
    /// From the account's activities, rather than entered or from a broker.
    is_calculated: bool,
    /// Units per asset, in today's units.
    units: HashMap<String, Decimal>,
    cash: HashMap<String, Decimal>,
}

/// What each account held over the last two years.
#[derive(Default)]
pub(super) struct BalanceHistory {
    accounts: HashMap<String, Vec<Balances>>,
}

impl BalanceHistory {
    /// Adds an account's snapshots, their units carried across the splits
    /// recorded since: a payment made before a split was made on fewer units.
    pub fn add_account(
        &mut self,
        account_id: &str,
        snapshots: Vec<AccountStateSnapshot>,
        splits: &[engine::SplitEvent],
        today: NaiveDate,
    ) {
        let mut balances: Vec<Balances> = snapshots
            .into_iter()
            .map(|snapshot| Balances {
                date: snapshot.snapshot_date,
                is_calculated: snapshot.source == SnapshotSource::Calculated,
                units: snapshot
                    .positions
                    .into_values()
                    .filter_map(|position| {
                        let factor = engine::split_quantity_factor(
                            splits,
                            &engine::model::AssetId::new(&position.asset_id),
                            snapshot.snapshot_date,
                            today,
                        )?;
                        Some((position.asset_id, position.quantity.checked_mul(factor)?))
                    })
                    .collect(),
                cash: snapshot.cash_balances,
            })
            .collect();
        balances.sort_by_key(|balance| balance.date);
        self.accounts.insert(account_id.to_string(), balances);
    }

    fn on(balances: &[Balances], day: NaiveDate) -> Option<&Balances> {
        balances[..balances.partition_point(|balance| balance.date <= day)].last()
    }

    /// Units held at the end of `day` over the whole scope: a payment can be
    /// recorded in another account than the units.
    fn units(&self, asset_id: &str, day: NaiveDate) -> Decimal {
        self.accounts
            .values()
            .filter_map(|balances| Self::on(balances, day)?.units.get(asset_id))
            .sum()
    }

    /// Units each account that held some had at the end of `day`.
    pub fn units_by_account(&self, asset_id: &str, day: NaiveDate) -> Vec<(&str, Decimal)> {
        self.units_in(asset_id, |balances| Self::on(balances, day))
    }

    /// The same for an ex-date shortly before today. An account known only by
    /// its holdings starts on the day it was added, not when it bought them.
    pub fn units_going_into(&self, asset_id: &str, day: NaiveDate) -> Vec<(&str, Decimal)> {
        self.units_in(asset_id, |balances| {
            Self::on(balances, day)
                .or_else(|| balances.first().filter(|first| !first.is_calculated))
        })
    }

    fn units_in<'a>(
        &'a self,
        asset_id: &str,
        pick: impl Fn(&'a [Balances]) -> Option<&'a Balances>,
    ) -> Vec<(&'a str, Decimal)> {
        self.accounts
            .iter()
            .filter_map(|(account, balances)| {
                let units = *pick(balances)?.units.get(asset_id)?;
                (units > Decimal::ZERO).then_some((account.as_str(), units))
            })
            .collect()
    }

    /// Whether an account had some, rather than only being paid for those of
    /// another account.
    fn has_held(&self, account_id: &str, asset_id: &str) -> bool {
        self.accounts.get(account_id).is_some_and(|balances| {
            balances
                .iter()
                .any(|balance| balance.units.contains_key(asset_id))
        })
    }

    /// Units a payment on `day` was made on: those held going into it, so that
    /// units it was reinvested in don't count, or those held some weeks before
    /// when that was more, as units sold after the ex-date (which is not
    /// recorded) were paid too.
    fn units_paid(&self, asset_id: &str, day: NaiveDate) -> Option<Decimal> {
        let units = |date: Option<NaiveDate>| {
            date.map(|date| self.units(asset_id, date))
                .filter(|units| *units > Decimal::ZERO)
        };
        units(day.pred_opt())
            .max(units(day.checked_sub_days(EX_DATE_LEAD)))
            .or_else(|| units(Some(day)))
    }

    /// How much of a cash interest payment to expect again: the cash held now
    /// over the average held while it was earned, which is the same rate on
    /// today's balance.
    fn cash_ratio(
        &self,
        payment: &Payment,
        dates: &PaymentDates,
        today: NaiveDate,
    ) -> Option<Decimal> {
        let balances = self.accounts.get(&payment.account_id)?;
        let cash = |balance: &Balances| {
            let cash = balance.cash.get(&payment.currency).copied();
            cash.unwrap_or_default().max(Decimal::ZERO)
        };
        let now = cash(Self::on(balances, today)?);
        if now.is_zero() {
            return None;
        }
        // Earned since the payment before it. The first one is taken to cover as
        // long as the next, or a month.
        let dates = dates.get(&payment_series(payment))?;
        let previous = dates.range(..payment.date).next_back().copied();
        let next = dates.range(payment.date.succ_opt()?..).next();
        let since = previous
            .or_else(|| next.map(|next| payment.date - (*next - payment.date)))
            .or_else(|| payment.date.checked_sub_months(Months::new(1)))?
            .max(payment.date.checked_sub_months(Months::new(12))?)
            .max(balances.first()?.date);
        let mut cash_days = Decimal::ZERO;
        for (index, balance) in balances.iter().enumerate() {
            let next = balances.get(index + 1).map(|next| next.date);
            let until = next.map_or(payment.date, |next| next.min(payment.date));
            let days = (until - balance.date.max(since)).num_days().max(0);
            cash_days += cash(balance).checked_mul(days.into())?;
        }
        if cash_days.is_zero() {
            return Some(Decimal::ONE);
        }
        let ratio = now
            .checked_mul((payment.date - since).num_days().into())?
            .checked_div(cash_days)?;
        let a_year = payment.original_amount.checked_mul(Decimal::from(365))?;
        // More than any bank pays: some of the cash it was earned on is not
        // recorded, so its growth tells nothing.
        let is_plausible = a_year <= cash_days.checked_mul(HIGHEST_INTEREST_RATE)?;
        Some(if is_plausible {
            ratio
        } else {
            ratio.min(Decimal::ONE)
        })
    }
}

pub(super) struct IncomeReportInput {
    pub currency: String,
    pub today: NaiveDate,
    pub start: Option<NaiveDate>,
    pub end: NaiveDate,
    pub payments: Vec<Payment>,
    pub history: BalanceHistory,
    /// By asset ID.
    pub held: HashMap<String, HeldNow>,
    /// What a market data provider knows of the investments held, by asset ID.
    pub dividends: HashMap<String, Vec<DividendPerShare>>,
    /// Investments whose dividends are in a currency without an exchange rate.
    pub unconverted_dividends: Vec<(String, String)>,
    pub incomplete_accounts: Vec<IncompleteHoldingsAccount>,
}

/// Payments of one asset in one account.
type PaymentDates<'a> = HashMap<[&'a str; 4], BTreeSet<NaiveDate>>;

/// What payments that follow each other share. All of an account's cash income
/// has one asset, so its kind and currency tell interest from a bonus.
fn payment_series(payment: &Payment) -> [&str; 4] {
    [
        &payment.asset_id,
        &payment.account_id,
        &payment.income_type,
        &payment.currency,
    ]
}

/// Whether the payment expected a year after `payment` already came, some days
/// early: the days up to today had more payments than the same days a year
/// before, and those are not used up by the ones just before `payment`.
/// Repeating it would count it twice.
fn came_early(payment: &Payment, dates: &PaymentDates, today: NaiveDate) -> bool {
    let year = Months::new(12);
    let (Some(next), Some(year_ago)) = (
        payment.date.checked_add_months(year),
        today.checked_sub_months(year),
    ) else {
        return false;
    };
    let (Some(from), Some(from_year_ago)) = (
        next.checked_sub_days(DATE_SHIFT),
        payment.date.checked_sub_days(DATE_SHIFT),
    ) else {
        return false;
    };
    // Nothing is this close yet.
    if from >= today {
        return false;
    }
    let Some(dates) = dates.get(&payment_series(payment)) else {
        return false;
    };
    let count = |from: NaiveDate, to: NaiveDate| {
        dates
            .iter()
            .filter(|date| from < **date && **date <= to)
            .count()
    };
    // Those between a year ago and `payment` have come early first.
    let before = dates
        .iter()
        .filter(|date| year_ago < **date && **date < payment.date)
        .count();
    count(from, today) > count(from_year_ago, year_ago) + before
}

fn month_index(date: NaiveDate) -> i32 {
    date.year() * 12 + date.month0() as i32
}

fn month_key(index: i32) -> String {
    format!(
        "{:04}-{:02}",
        index.div_euclid(12),
        index.rem_euclid(12) + 1
    )
}

fn money(amount: Decimal) -> Decimal {
    amount.round_dp(DISPLAY_DECIMAL_PRECISION)
}

/// `None` unless `whole` is positive.
fn ratio(part: Decimal, whole: Decimal) -> Option<Decimal> {
    if whole <= Decimal::ZERO {
        return None;
    }
    Some(part.checked_div(whole)?.round_dp(RATIO_PRECISION))
}

fn positive(amount: Option<Decimal>) -> Option<Decimal> {
    amount.filter(|amount| *amount > Decimal::ZERO)
}

#[derive(Default)]
struct AssetTotals {
    symbol: String,
    name: String,
    is_cash: bool,
    received: Decimal,
    /// Absent until a payment could be estimated.
    next_year: Option<Decimal>,
    /// The same with every payment on the units held now, for the yields.
    a_year: Decimal,
    paid_in_last_year: bool,
    /// A payment of the last year could not be converted.
    is_incomplete: bool,
}

pub(super) fn build_income_report(input: IncomeReportInput) -> IncomeReport {
    let IncomeReportInput {
        currency,
        today,
        start,
        end,
        payments,
        history,
        held,
        dividends: per_share,
        unconverted_dividends,
        incomplete_accounts,
    } = input;
    let year = Months::new(12);
    let year_ago = today.checked_sub_months(year).unwrap_or(NaiveDate::MIN);
    let in_period = |date: NaiveDate| start.is_none_or(|start| start <= date) && date <= end;
    // The chart goes on into the next 12 months only from a period that
    // reaches today.
    let horizon = if end == today {
        today.checked_add_months(year).unwrap_or(end)
    } else {
        end
    };
    // Whether an investment held now was already held a year ago, so that the
    // last 12 months show all it pays in a year.
    let has_full_year = |asset_id: &str| history.units(asset_id, year_ago) > Decimal::ZERO;

    let mut payment_dates = PaymentDates::new();
    for payment in &payments {
        payment_dates
            .entry(payment_series(payment))
            .or_default()
            .insert(payment.date);
    }

    // What the provider's dividends make of an investment comes before what the
    // recorded payments do: they cover one bought lately too.
    let by_provider: BTreeMap<&str, ExpectedDividends> = held
        .iter()
        .filter(|(_, held)| held.quantity > Decimal::ZERO)
        .filter_map(|(asset_id, _)| {
            let recorded: BTreeSet<NaiveDate> = payments
                .iter()
                .filter(|payment| {
                    payment.asset_id == *asset_id
                        && payment.income_type == ACTIVITY_TYPE_DIVIDEND
                        && payment.date <= today
                })
                .map(|payment| payment.date)
                .collect();
            let dividends = per_share.get(asset_id)?;
            let expected = expected_dividends(asset_id, dividends, &recorded, &history, today)?;
            Some((asset_id.as_str(), expected))
        })
        .collect();
    let account_names: HashMap<&str, &str> = payments
        .iter()
        .map(|payment| (payment.account_id.as_str(), payment.account_name.as_str()))
        .collect();

    let mut upcoming: BTreeMap<(NaiveDate, String), IncomeUpcomingPayment> = BTreeMap::new();
    let mut assets: BTreeMap<String, AssetTotals> = BTreeMap::new();
    let mut items: BTreeMap<(i32, String, String), IncomeReportItem> = BTreeMap::new();
    let mut previous_by_month: HashMap<i32, Decimal> = HashMap::new();
    let mut unconverted_currencies = BTreeSet::new();
    let (mut dividends, mut interest, mut other_income) =
        (Decimal::ZERO, Decimal::ZERO, Decimal::ZERO);
    let mut previous = Decimal::ZERO;
    let mut first_month: Option<i32> = None;

    for payment in &payments {
        if payment.date > today {
            continue;
        }
        let is_cash = payment.asset_kind == CASH_KIND;
        let asset = assets
            .entry(payment.asset_id.clone())
            .or_insert_with(|| AssetTotals {
                symbol: payment.symbol.clone(),
                name: payment.name.clone(),
                is_cash,
                ..Default::default()
            });
        let mut add = |date: NaiveDate, account_id: &str, received: Decimal, estimated: Decimal| {
            let item = items
                .entry((
                    month_index(date),
                    payment.asset_id.clone(),
                    account_id.to_string(),
                ))
                .or_insert_with(|| IncomeReportItem {
                    asset_id: payment.asset_id.clone(),
                    symbol: payment.symbol.clone(),
                    account_id: account_id.to_string(),
                    account_name: account_names
                        .get(account_id)
                        .copied()
                        .unwrap_or_default()
                        .to_string(),
                    received: Decimal::ZERO,
                    estimated: Decimal::ZERO,
                });
            item.received += received;
            item.estimated += estimated;
        };
        let next_date = payment.date.checked_add_months(year);
        let is_compared = next_date
            .is_some_and(|date| start.is_none_or(|start| start <= date) && date <= horizon);

        match payment.amount {
            Some(amount) => {
                if in_period(payment.date) {
                    match payment.income_type.as_str() {
                        ACTIVITY_TYPE_DIVIDEND => dividends += amount,
                        ACTIVITY_TYPE_INTEREST => interest += amount,
                        _ => other_income += amount,
                    }
                    asset.received += amount;
                    add(payment.date, &payment.account_id, amount, Decimal::ZERO);
                    let month = month_index(payment.date);
                    first_month = Some(first_month.map_or(month, |first| first.min(month)));
                }
                if let Some(date) = next_date.filter(|_| is_compared) {
                    *previous_by_month.entry(month_index(date)).or_default() += amount;
                    if date <= end {
                        previous += amount;
                    }
                }
            }
            None if in_period(payment.date) || is_compared => {
                unconverted_currencies.insert(payment.currency.clone());
            }
            None => {}
        }

        // Other income (a rebate, a bonus) gives no reason to expect it again.
        if payment.date <= year_ago
            || !matches!(
                payment.income_type.as_str(),
                ACTIVITY_TYPE_DIVIDEND | ACTIVITY_TYPE_INTEREST
            )
        {
            continue;
        }
        asset.paid_in_last_year = true;
        if by_provider.contains_key(payment.asset_id.as_str())
            || came_early(payment, &payment_dates, today)
        {
            continue;
        }
        let expected = if is_cash {
            history.cash_ratio(payment, &payment_dates, today)
        } else {
            held.get(&payment.asset_id)
                .filter(|held| held.quantity > Decimal::ZERO && has_full_year(&payment.asset_id))
                // The units of an account whose holdings are missing are unknown.
                .filter(|_| history.accounts.contains_key(&payment.account_id))
                .and_then(|held| {
                    held.quantity
                        .checked_div(history.units_paid(&payment.asset_id, payment.date)?)
                })
        };
        let Some(expected) = expected else {
            continue;
        };
        match payment
            .amount_today
            .and_then(|amount| amount.checked_mul(expected))
        {
            Some(estimate) => {
                *asset.next_year.get_or_insert(Decimal::ZERO) += estimate;
                asset.a_year += estimate;
                if let Some(date) = next_date {
                    // Units that were moved are paid where they are now.
                    let holders = history.units_by_account(&payment.asset_id, today);
                    let units: Decimal = holders.iter().map(|(_, units)| units).sum();
                    let is_moved = units > Decimal::ZERO
                        && history.has_held(&payment.account_id, &payment.asset_id)
                        && holders
                            .iter()
                            .all(|(account_id, _)| *account_id != payment.account_id);
                    if is_moved {
                        for (account_id, held) in holders {
                            let share = held.checked_div(units).unwrap_or_default();
                            let estimate = estimate.checked_mul(share).unwrap_or_default();
                            add(date, account_id, Decimal::ZERO, estimate);
                        }
                    } else {
                        add(date, &payment.account_id, Decimal::ZERO, estimate);
                    }
                    upcoming
                        .entry((date, payment.asset_id.clone()))
                        .or_insert_with(|| IncomeUpcomingPayment {
                            date,
                            asset_id: payment.asset_id.clone(),
                            symbol: payment.symbol.clone(),
                            name: payment.name.clone(),
                            is_cash,
                            amount: Decimal::ZERO,
                            is_estimate: true,
                            ex_date: None,
                        })
                        .amount += estimate;
                }
            }
            None => {
                asset.is_incomplete = true;
                unconverted_currencies.insert(payment.currency.clone());
            }
        }
    }

    for (asset_id, expected) in &by_provider {
        let holding = &held[*asset_id];
        let asset = assets
            .entry(asset_id.to_string())
            .or_insert_with(|| AssetTotals {
                symbol: holding.symbol.clone(),
                name: holding.name.clone(),
                ..Default::default()
            });
        let next_year = asset.next_year.get_or_insert(Decimal::ZERO);
        asset.a_year += expected
            .per_unit
            .checked_mul(holding.quantity)
            .unwrap_or_default();
        for payment in &expected.payments {
            *next_year += payment.amount;
            items
                .entry((
                    month_index(payment.date),
                    asset_id.to_string(),
                    payment.account_id.clone(),
                ))
                .or_insert_with(|| IncomeReportItem {
                    asset_id: asset_id.to_string(),
                    symbol: asset.symbol.clone(),
                    account_id: payment.account_id.clone(),
                    account_name: account_names
                        .get(payment.account_id.as_str())
                        .copied()
                        .unwrap_or_default()
                        .to_string(),
                    received: Decimal::ZERO,
                    estimated: Decimal::ZERO,
                })
                .estimated += payment.amount;
            upcoming
                .entry((payment.date, asset_id.to_string()))
                .or_insert_with(|| IncomeUpcomingPayment {
                    date: payment.date,
                    asset_id: asset_id.to_string(),
                    symbol: asset.symbol.clone(),
                    name: asset.name.clone(),
                    is_cash: false,
                    amount: Decimal::ZERO,
                    is_estimate: !payment.is_exact,
                    ex_date: payment.ex_date,
                })
                .amount += payment.amount;
        }
    }
    for (asset_id, currency) in unconverted_dividends {
        let asset = assets.entry(asset_id).or_default();
        // Payments recorded in the last year are used instead.
        if !asset.paid_in_last_year {
            asset.is_incomplete = true;
            unconverted_currencies.insert(currency);
        }
    }
    // Whether the estimate covers a year of what an investment pays.
    let is_covered = |asset_id: &str| by_provider.contains_key(asset_id) || has_full_year(asset_id);

    let received = dividends + interest + other_income;
    // Over more than a year the same dates a year earlier would mostly be the
    // same days again.
    let previous = start
        .filter(|start| {
            start
                .checked_add_months(year)
                .is_none_or(|next| end <= next)
        })
        .map(|_| previous);

    // Yields compare like with like: an investment is in both the income and
    // the value, or in neither. One not known to pay counts as paying zero,
    // however long it is held.
    let (mut value_income, mut value) = (Decimal::ZERO, Decimal::ZERO);
    let (mut cost_income, mut cost) = (Decimal::ZERO, Decimal::ZERO);
    for (asset_id, holding) in &held {
        let asset = assets.get(asset_id);
        if holding.quantity <= Decimal::ZERO
            || asset.is_some_and(|asset| {
                asset.is_incomplete || (asset.paid_in_last_year && !is_covered(asset_id))
            })
        {
            continue;
        }
        let income = asset.map(|asset| asset.a_year).unwrap_or_default();
        if let Some(amount) = positive(holding.value) {
            value_income += income;
            value += amount;
        }
        if let Some(amount) = positive(holding.cost) {
            cost_income += income;
            cost += amount;
        }
    }

    let is_short_history = |asset_id: &str| {
        held.get(asset_id)
            .is_some_and(|held| held.quantity > Decimal::ZERO)
            && !is_covered(asset_id)
    };
    let next_year = assets
        .values()
        .filter_map(|asset| asset.next_year)
        .reduce(|total, amount| total + amount);
    let short_history_count = assets
        .iter()
        .filter(|(id, asset)| asset.paid_in_last_year && !asset.is_cash && is_short_history(id))
        .count();
    let mut holdings: Vec<IncomeReportHolding> = assets
        .iter()
        .filter(|(_, asset)| !asset.received.is_zero() || asset.next_year.is_some())
        .map(|(asset_id, asset)| {
            let over = |amount: Option<Decimal>| {
                asset.next_year.filter(|_| !asset.is_incomplete)?;
                ratio(asset.a_year, amount?)
            };
            let holding = held.get(asset_id).filter(|_| !asset.is_cash);
            IncomeReportHolding {
                asset_id: asset_id.clone(),
                symbol: asset.symbol.clone(),
                name: asset.name.clone(),
                is_cash: asset.is_cash,
                received: money(asset.received),
                share: ratio(asset.received, received),
                next_year: asset.next_year.map(money),
                yield_on_value: over(holding.and_then(|holding| holding.value)),
                yield_on_cost: over(holding.and_then(|holding| holding.cost)),
                is_short_history: !asset.is_cash && is_short_history(asset_id),
            }
        })
        .collect();
    holdings.sort_by(|a, b| {
        (b.received, b.next_year)
            .cmp(&(a.received, a.next_year))
            .then_with(|| a.symbol.cmp(&b.symbol))
    });

    let last_month = month_index(horizon);
    let first_month = start
        .map(month_index)
        .or(first_month)
        .unwrap_or_else(|| month_index(end));
    let mut items_by_month: HashMap<i32, Vec<IncomeReportItem>> = HashMap::new();
    for ((month, _, _), mut item) in items {
        // Only a period that reaches today goes on into what is expected.
        if end != today {
            item.estimated = Decimal::ZERO;
            if item.received.is_zero() {
                continue;
            }
        }
        items_by_month.entry(month).or_default().push(item);
    }
    let months = (first_month..=last_month)
        .map(|index| {
            let mut items = items_by_month.remove(&index).unwrap_or_default();
            let total =
                |amount: fn(&IncomeReportItem) -> Decimal| money(items.iter().map(amount).sum());
            let (received, estimated) = (total(|item| item.received), total(|item| item.estimated));
            for item in &mut items {
                item.received = money(item.received);
                item.estimated = money(item.estimated);
            }
            items.sort_by(|a, b| {
                (b.received + b.estimated)
                    .cmp(&(a.received + a.estimated))
                    .then_with(|| a.symbol.cmp(&b.symbol))
            });
            IncomeReportMonth {
                month: month_key(index),
                received,
                estimated,
                previous: money(previous_by_month.get(&index).copied().unwrap_or_default()),
                items,
            }
        })
        .collect();

    IncomeReport {
        currency,
        start_date: start,
        end_date: end,
        received: money(received),
        dividends: money(dividends),
        interest: money(interest),
        other_income: money(other_income),
        previous: previous.map(money),
        growth: previous.and_then(|previous| ratio(received - previous, previous)),
        next_year: next_year.map(money),
        upcoming: upcoming
            .into_values()
            .map(|payment| IncomeUpcomingPayment {
                amount: money(payment.amount),
                ..payment
            })
            .collect(),
        short_history_count,
        yield_on_value: ratio(value_income, value),
        yield_on_cost: ratio(cost_income, cost),
        holdings,
        months,
        unconverted_currencies,
        incomplete_accounts,
    }
}
