use crate::constants::DISPLAY_DECIMAL_PRECISION;
use crate::utils::time_utils::{activity_date_in_tz, parse_user_timezone_or_default, user_today};
use crate::{
    activities::{ActivityError, ActivityRepositoryTrait, IncomeData},
    Error, Result,
};
use async_trait::async_trait;
use chrono::{Datelike, Months, NaiveDate};
use chrono_tz::Tz;
use wealthfolio_portfolio_engine as engine;

use super::income_dividends::DividendPerShare;
use super::income_report::{
    build_income_report, BalanceHistory, HeldNow, IncomeReport, IncomeReportInput, Payment,
    EX_DATE_LEAD,
};
use super::IncomeSummary;
use crate::errors::ValidationError;
use crate::fx::FxServiceTrait;
use crate::portfolio::coordinator::{blocking, raw_activity};
use crate::portfolio::holdings::{HoldingType, HoldingsServiceTrait};
use crate::portfolio::snapshot::{AccountStateSnapshot, SnapshotServiceTrait, SnapshotSource};
use crate::quotes::{AssetDividends, QuoteServiceTrait};
use log::{debug, error};
use num_traits::Zero;
use rust_decimal::Decimal;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, RwLock};
// Define the trait for the income service
#[async_trait]
pub trait IncomeServiceTrait: Send + Sync {
    fn get_income_summary(&self, account_ids: Option<&[String]>) -> Result<Vec<IncomeSummary>>;

    /// Income the accounts received from `start_date` (all of it without one)
    /// through `end_date` (today without one), both included, with an estimate
    /// of the next 12 months and the yield on what they hold now. Without
    /// accounts the report is empty.
    async fn get_income_report(
        &self,
        _account_ids: &[String],
        _start_date: Option<NaiveDate>,
        _end_date: Option<NaiveDate>,
    ) -> Result<IncomeReport> {
        Err(Error::Unexpected(
            "the income report needs the portfolio services".to_string(),
        ))
    }
}

/// What the income report reads beyond the activities.
#[derive(Clone)]
struct PortfolioServices {
    holdings: Arc<dyn HoldingsServiceTrait>,
    snapshots: Arc<dyn SnapshotServiceTrait>,
    quotes: Arc<dyn QuoteServiceTrait>,
}

pub struct IncomeService {
    fx_service: Arc<dyn FxServiceTrait>,
    activity_repository: Arc<dyn ActivityRepositoryTrait>,
    base_currency: Arc<RwLock<String>>,
    timezone: Arc<RwLock<String>>,
    portfolio: Option<PortfolioServices>,
}

impl IncomeService {
    pub fn new(
        fx_service: Arc<dyn FxServiceTrait>,
        activity_repository: Arc<dyn ActivityRepositoryTrait>,
        base_currency: Arc<RwLock<String>>,
    ) -> Self {
        Self::new_with_timezone(
            fx_service,
            activity_repository,
            base_currency,
            Arc::new(RwLock::new(String::new())),
        )
    }

    pub fn new_with_timezone(
        fx_service: Arc<dyn FxServiceTrait>,
        activity_repository: Arc<dyn ActivityRepositoryTrait>,
        base_currency: Arc<RwLock<String>>,
        timezone: Arc<RwLock<String>>,
    ) -> Self {
        IncomeService {
            fx_service,
            activity_repository,
            base_currency,
            timezone,
            portfolio: None,
        }
    }

    /// Adds what [`IncomeServiceTrait::get_income_report`] needs.
    pub fn with_portfolio_services(
        mut self,
        holdings: Arc<dyn HoldingsServiceTrait>,
        snapshots: Arc<dyn SnapshotServiceTrait>,
        quotes: Arc<dyn QuoteServiceTrait>,
    ) -> Self {
        self.portfolio = Some(PortfolioServices {
            holdings,
            snapshots,
            quotes,
        });
        self
    }

    fn base_currency(&self) -> String {
        self.base_currency
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn user_timezone(&self) -> Tz {
        parse_user_timezone_or_default(
            &self
                .timezone
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        )
    }

    /// `None` when the previous period has no income to compare with,
    /// including when all of it was left out for lack of an exchange rate.
    fn calculate_yoy_growth(current: Decimal, previous: Decimal) -> Option<Decimal> {
        if previous > Decimal::zero() {
            Some((current - previous) / previous)
        } else {
            None
        }
    }
}

/// The income activities through `today`, converted to `base`.
fn read_payments(
    activities: &dyn ActivityRepositoryTrait,
    fx: &dyn FxServiceTrait,
    account_ids: &[String],
    base: &str,
    timezone: Tz,
    today: NaiveDate,
) -> Result<Vec<Payment>> {
    Ok(activities
        .get_income_activities_data(Some(account_ids))?
        .into_iter()
        .filter_map(|income| {
            let date = activity_date_in_tz(income.activity_date, timezone);
            if date > today {
                return None;
            }
            Some(Payment {
                date,
                original_amount: income.amount,
                amount: fx
                    .convert_currency_for_date(income.amount, &income.currency, base, date)
                    .ok(),
                amount_today: fx
                    .convert_currency(income.amount, &income.currency, base)
                    .ok(),
                income_type: income.income_type,
                asset_id: income.asset_id,
                asset_kind: income.asset_kind,
                symbol: income.symbol,
                name: income.symbol_name,
                account_id: income.account_id,
                account_name: income.account_name,
                currency: income.currency,
            })
        })
        .collect())
}

/// The splits to carry an account's `states` across, of those recorded in any
/// account (`rows`, and `shared` with each split once).
///
/// Engine rule R1.5: a holdings account follows every split recorded of an
/// asset, a transactions account only those it records itself. One that records
/// none was entered in units already split, unless it held none that day: then
/// its earlier units left before the split.
fn splits_for(
    account_id: &str,
    states: &[AccountStateSnapshot],
    rows: &[(String, engine::SplitRow)],
    shared: &[engine::SplitEvent],
) -> Vec<engine::SplitEvent> {
    if states
        .iter()
        .any(|state| state.source != SnapshotSource::Calculated)
    {
        return shared.to_vec();
    }
    let mut splits: Vec<engine::SplitEvent> = rows
        .iter()
        .filter(|(recorded_in, _)| recorded_in == account_id)
        .map(|(_, row)| engine::SplitEvent {
            asset: row.asset.clone(),
            split_date: row.date,
            ratio: row.ratio,
        })
        .collect();
    let recorded: HashSet<_> = splits.iter().map(|split| split.asset.clone()).collect();
    let held_on = |asset: &str, day: NaiveDate| {
        states
            .iter()
            .filter(|state| state.snapshot_date <= day)
            .max_by_key(|state| state.snapshot_date)
            .and_then(|state| state.positions.get(asset))
            .is_some_and(|position| !position.quantity.is_zero())
    };
    splits.extend(
        shared
            .iter()
            .filter(|split| {
                !recorded.contains(&split.asset) && !held_on(split.asset.as_str(), split.split_date)
            })
            .cloned(),
    );
    splits
}

/// An asset's dividends in `base`, or the currency without an exchange rate to it.
fn dividends_per_share(
    kept: AssetDividends,
    fx: &dyn FxServiceTrait,
    base: &str,
) -> std::result::Result<Vec<DividendPerShare>, String> {
    kept.dividends
        .into_iter()
        .map(|dividend| {
            let amount = match dividend.amount {
                Some(amount) => Some(
                    fx.convert_currency(amount, &dividend.currency, base)
                        .map_err(|_| dividend.currency.clone())?,
                ),
                None => None,
            };
            Ok(DividendPerShare {
                ex_date: dividend.ex_date,
                payment_date: dividend.payment_date,
                amount,
                is_in_base: dividend.currency == base,
            })
        })
        .collect()
}

/// What the accounts held over the last year, and as long before it as a
/// payment's units are looked up; with the assets split since then.
fn read_balance_history(
    activities: &dyn ActivityRepositoryTrait,
    snapshots: &dyn SnapshotServiceTrait,
    account_ids: &[String],
    timezone: Tz,
    today: NaiveDate,
) -> Result<(BalanceHistory, HashSet<String>)> {
    // Interest paid once a year was earned over the year before.
    let from = today
        .checked_sub_months(Months::new(24))
        .unwrap_or(NaiveDate::MIN);
    let splits_from = today
        .checked_sub_months(Months::new(12))
        .and_then(|year_ago| year_ago.checked_sub_days(EX_DATE_LEAD))
        .unwrap_or(NaiveDate::MIN);
    let mut by_account = Vec::with_capacity(account_ids.len());
    let mut assets = BTreeSet::new();
    for account_id in account_ids {
        // The state on that day, then every change since.
        let mut states: Vec<_> = snapshots
            .get_latest_holdings_keyframe(account_id, from)?
            .into_iter()
            .collect();
        states.extend(snapshots.get_holdings_keyframes(
            account_id,
            from.succ_opt(),
            Some(today),
        )?);
        for state in &states {
            assets.extend(state.positions.keys().cloned());
        }
        by_account.push((account_id, states));
    }
    let assets: Vec<String> = assets.into_iter().collect();
    let rows: Vec<(String, engine::SplitRow)> = activities
        .get_split_activities_by_asset_ids(&assets)?
        .iter()
        .map(raw_activity)
        .filter_map(|raw| {
            let row = engine::SplitRow::from_raw(&raw, &timezone)?;
            Some((raw.account_id, row))
        })
        .collect();
    let shared_splits = engine::group_splits(rows.iter().map(|(_, row)| row.clone()));
    let mut history = BalanceHistory::default();
    for (account_id, states) in by_account {
        let splits = splits_for(account_id, &states, &rows, &shared_splits);
        history.add_account(account_id, states, &splits, today);
    }
    let split_assets = shared_splits
        .iter()
        .filter(|split| splits_from <= split.split_date && split.split_date <= today)
        .map(|split| split.asset.as_str().to_string())
        .collect();
    Ok((history, split_assets))
}

// Implement the trait for IncomeService
#[async_trait]
impl IncomeServiceTrait for IncomeService {
    fn get_income_summary(&self, account_ids: Option<&[String]>) -> Result<Vec<IncomeSummary>> {
        debug!("Getting income summary...");

        let activities = match self
            .activity_repository
            .get_income_activities_data(account_ids)
        {
            Ok(activity) => activity,
            Err(e) => {
                error!("Error getting aggregated income data: {:?}", e);
                return Err(Error::Activity(ActivityError::InvalidData(e.to_string())));
            }
        };

        if activities.is_empty() {
            return Ok(Vec::new());
        }

        let base_currency = self.base_currency();
        let timezone = self.user_timezone();
        let current_date = user_today(timezone);
        let current_year = current_date.year();
        let last_year = current_year - 1;
        let two_years_ago = current_year - 2;
        let current_month = current_date.month();

        // Scope baseline date to member accounts so monthly-average denominators are correct.
        // Falls back to portfolio-wide when no filter.
        let oldest_date = if let Some(ids) = account_ids.filter(|ids| !ids.is_empty()) {
            match self.activity_repository.get_first_activity_date(Some(ids)) {
                Ok(Some(date)) => date,
                Ok(None) => return Ok(Vec::new()),
                Err(e) => {
                    error!("Error getting first activity date for accounts: {:?}", e);
                    return Err(e);
                }
            }
        } else {
            match self.activity_repository.get_first_activity_date_overall() {
                Ok(date) => date,
                Err(e) => {
                    error!("Error getting first transaction date: {:?}", e);
                    return Err(e);
                }
            }
        };
        // Months count in the user's timezone, as the income below does.
        let oldest_date = activity_date_in_tz(oldest_date, timezone);

        // Every period averages over the same months: from the later of its
        // start and the first activity's month through the earlier of its end
        // and the current month, both included.
        let month_index = |year: i32, month: u32| year * 12 + month as i32 - 1;
        let first_month = month_index(oldest_date.year(), oldest_date.month());
        let this_month = month_index(current_year, current_month);
        let months_between = |start: i32, end: i32| -> u32 {
            let start = start.max(first_month);
            let end = end.min(this_month);
            u32::try_from(end - start + 1).unwrap_or(0)
        };
        let months_since_first_transaction = months_between(first_month, this_month);
        let months_this_year = months_between(month_index(current_year, 1), this_month);
        let months_in_last_year =
            months_between(month_index(last_year, 1), month_index(last_year, 12));
        let months_two_years_ago = months_between(
            month_index(two_years_ago, 1),
            month_index(two_years_ago, 12),
        );

        let mut total_summary = IncomeSummary::new("ALL", base_currency.clone());
        let mut ytd_summary = IncomeSummary::new("YTD", base_currency.clone());
        let mut last_year_summary = IncomeSummary::new("LAST_YEAR", base_currency.clone());
        let mut two_years_ago_summary = IncomeSummary::new("TWO_YEARS_AGO", base_currency.clone());

        // Year to Date growth compares the same part of both years: income
        // through today against last year's through the same month and day.
        let today_in_year = (current_month, current_date.day());
        let mut last_year_income_to_date = Decimal::ZERO;

        for activity in activities {
            // Income counts toward the month and year of the day it was
            // received in the user's timezone, the date the activity list
            // shows, not its UTC date.
            let date = activity_date_in_tz(activity.activity_date, timezone);
            // Income entered ahead of its date counts from that day on, as it
            // does in holdings.
            if date > current_date {
                continue;
            }
            let month = date.format("%Y-%m").to_string();

            // Income converts at the rate on the day it was received, as the
            // holdings income column does, so past totals don't move with
            // today's rate.
            let converted_amount = match self.fx_service.convert_currency_for_date(
                activity.amount,
                &activity.currency,
                &base_currency,
                date,
            ) {
                Ok(amount) => Some(amount),
                Err(e) => {
                    // Counting the amount as if it were already in the base
                    // currency would misstate every total, so it is left out
                    // and the summary names its currency instead.
                    error!("Error converting currency: {:?}", e);
                    None
                }
            };

            // Create a copy of the activity with cloned fields to avoid ownership issues
            let activity_copy = IncomeData {
                activity_date: activity.activity_date,
                income_type: activity.income_type.clone(),
                asset_id: activity.asset_id.clone(),
                asset_kind: activity.asset_kind.clone(),
                symbol: activity.symbol.clone(),
                symbol_name: activity.symbol_name.clone(),
                currency: activity.currency.clone(),
                amount: activity.amount,
                account_id: activity.account_id.clone(),
                account_name: activity.account_name.clone(),
            };

            let add = |summary: &mut IncomeSummary| match converted_amount {
                Some(amount) => summary.add_income(&activity_copy, &month, amount),
                None => summary.add_unconverted_income(&activity_copy),
            };
            add(&mut total_summary);

            if date.year() == current_year {
                add(&mut ytd_summary);
            } else if date.year() == last_year {
                add(&mut last_year_summary);
                if (date.month(), date.day()) <= today_in_year {
                    last_year_income_to_date += converted_amount.unwrap_or_default();
                }
            } else if date.year() == two_years_ago {
                add(&mut two_years_ago_summary);
            }
        }

        total_summary.calculate_monthly_average(Some(months_since_first_transaction));
        ytd_summary.calculate_monthly_average(Some(months_this_year));
        last_year_summary.calculate_monthly_average(Some(months_in_last_year));
        two_years_ago_summary.calculate_monthly_average(Some(months_two_years_ago));

        // Calculate Year-over-Year Growth using the static helper method
        let ytd_yoy_growth =
            IncomeService::calculate_yoy_growth(ytd_summary.total_income, last_year_income_to_date);
        let last_year_yoy_growth = IncomeService::calculate_yoy_growth(
            last_year_summary.total_income,
            two_years_ago_summary.total_income,
        );

        ytd_summary.yoy_growth = ytd_yoy_growth;
        last_year_summary.yoy_growth = last_year_yoy_growth;

        // Two years ago YoY growth can't be calculated without activity from three years ago
        two_years_ago_summary.yoy_growth = None;

        // YoY growth and the page's previous-period comparison read the
        // previous period's income, so its left-out currencies apply too. The
        // page compares with the whole of last year's monthly average, so
        // Year to Date names all of last year's.
        ytd_summary
            .unconverted_currencies
            .extend(last_year_summary.unconverted_currencies.iter().cloned());
        last_year_summary
            .unconverted_currencies
            .extend(two_years_ago_summary.unconverted_currencies.iter().cloned());

        // Round monetary values before returning, not the ratios formatted as percentages.
        let summaries = vec![
            total_summary,
            ytd_summary,
            last_year_summary,
            two_years_ago_summary,
        ];

        let rounded_summaries = summaries
            .into_iter()
            .map(|mut summary| {
                summary.total_income = summary.total_income.round_dp(DISPLAY_DECIMAL_PRECISION);
                summary.monthly_average =
                    summary.monthly_average.round_dp(DISPLAY_DECIMAL_PRECISION);
                for val in summary.by_month.values_mut() {
                    *val = val.round_dp(DISPLAY_DECIMAL_PRECISION);
                }
                for val in summary.by_type.values_mut() {
                    *val = val.round_dp(DISPLAY_DECIMAL_PRECISION);
                }
                for entry in summary.by_asset.values_mut() {
                    entry.income = entry.income.round_dp(DISPLAY_DECIMAL_PRECISION);
                    entry.dividend_income =
                        entry.dividend_income.round_dp(DISPLAY_DECIMAL_PRECISION);
                }
                for val in summary.by_currency.values_mut() {
                    *val = val.round_dp(DISPLAY_DECIMAL_PRECISION);
                }
                for val in summary.by_currency_base.values_mut() {
                    *val = val.round_dp(DISPLAY_DECIMAL_PRECISION);
                }
                for entry in summary.by_account.values_mut() {
                    entry.total = entry.total.round_dp(DISPLAY_DECIMAL_PRECISION);
                    for val in entry.by_month.values_mut() {
                        *val = val.round_dp(DISPLAY_DECIMAL_PRECISION);
                    }
                }
                summary
            })
            .collect();

        debug!("Income summary calculation and rounding completed successfully");
        Ok(rounded_summaries)
    }

    async fn get_income_report(
        &self,
        account_ids: &[String],
        start_date: Option<NaiveDate>,
        end_date: Option<NaiveDate>,
    ) -> Result<IncomeReport> {
        // As the performance reads reject it.
        if let (Some(start), Some(end)) = (start_date, end_date) {
            if start > end {
                return Err(Error::Validation(ValidationError::InvalidInput(
                    "Start date must be before end date".to_string(),
                )));
            }
        }
        let timezone = self.user_timezone();
        let today = user_today(timezone);
        let currency = self.base_currency();
        let mut input = IncomeReportInput {
            currency: currency.clone(),
            today,
            start: start_date,
            end: end_date.unwrap_or(today).min(today),
            payments: Vec::new(),
            history: BalanceHistory::default(),
            held: HashMap::new(),
            dividends: HashMap::new(),
            unconverted_dividends: Vec::new(),
            incomplete_accounts: Vec::new(),
        };
        // The activity query reads no accounts as every account.
        if account_ids.is_empty() {
            return Ok(build_income_report(input));
        }
        let portfolio = self.portfolio.clone().ok_or_else(|| {
            Error::Unexpected("the income report needs the portfolio services".to_string())
        })?;

        let scope = portfolio
            .holdings
            .get_holdings_scope(account_ids, &currency, "income", false)
            .await?;
        input.incomplete_accounts = scope.incomplete_accounts;
        for holding in scope.holdings {
            if holding.holding_type != HoldingType::Security {
                continue;
            }
            if let Some(instrument) = holding.instrument {
                input.held.insert(
                    instrument.id,
                    HeldNow {
                        name: instrument.name.unwrap_or_else(|| instrument.symbol.clone()),
                        symbol: instrument.symbol,
                        quantity: holding.quantity,
                        value: holding.market_value.base,
                        cost: holding.cost_basis.and_then(|cost| cost.base),
                    },
                );
            }
        }

        let activities = self.activity_repository.clone();
        let fx = self.fx_service.clone();
        let account_ids = account_ids.to_vec();
        blocking(move || {
            input.payments = read_payments(
                activities.as_ref(),
                fx.as_ref(),
                &account_ids,
                &currency,
                timezone,
                today,
            )?;
            // Those left out of the holdings are left out of the estimate too.
            let counted: Vec<String> = account_ids
                .iter()
                .filter(|id| {
                    !input
                        .incomplete_accounts
                        .iter()
                        .any(|account| account.account_id == **id && account.withholds_holdings())
                })
                .cloned()
                .collect();
            let splits;
            (input.history, splits) = read_balance_history(
                activities.as_ref(),
                portfolio.snapshots.as_ref(),
                &counted,
                timezone,
                today,
            )?;
            let held: Vec<String> = input.held.keys().cloned().collect();
            for kept in portfolio.quotes.get_asset_dividends(&held)? {
                // Some providers state amounts per share as they were before a
                // split, others after it.
                if !kept.is_current(today) || splits.contains(&kept.asset_id) {
                    continue;
                }
                let asset_id = kept.asset_id.clone();
                match dividends_per_share(kept, fx.as_ref(), &currency) {
                    Ok(dividends) => {
                        input.dividends.insert(asset_id, dividends);
                    }
                    Err(currency) => input.unconverted_dividends.push((asset_id, currency)),
                }
            }
            Ok(build_income_report(input))
        })
        .await
    }
}
