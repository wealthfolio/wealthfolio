//! Repository traits for portfolio valuations.

use async_trait::async_trait;
use chrono::NaiveDate;

use super::{DailyAccountValuation, DailyBaseValuation, DailyCashBalance, NegativeBalanceInfo};
use crate::errors::Result;

/// Repository trait for managing daily account valuations.
#[async_trait]
pub trait ValuationRepositoryTrait: Send + Sync {
    /// Atomically replace valuation rows for an account/date range.
    /// If `since_date` is `None`, replaces all rows for the account.
    async fn replace_valuations_for_account(
        &self,
        account_id: &str,
        since_date: Option<NaiveDate>,
        valuation_records: &[DailyAccountValuation],
    ) -> Result<()>;

    /// Get historical valuations for a specific account within optional date range.
    fn get_historical_valuations(
        &self,
        account_id: &str,
        start_date: Option<NaiveDate>,
        end_date: Option<NaiveDate>,
    ) -> Result<Vec<DailyAccountValuation>>;

    /// Each day's cash from `get_historical_valuations`. Storage reads only
    /// those columns; the default converts whole valuations.
    fn get_daily_cash_balances(
        &self,
        account_id: &str,
        start_date: Option<NaiveDate>,
        end_date: Option<NaiveDate>,
    ) -> Result<Vec<DailyCashBalance>> {
        Ok(self
            .get_historical_valuations(account_id, start_date, end_date)?
            .into_iter()
            .map(|valuation| DailyCashBalance {
                valuation_date: valuation.valuation_date,
                cash_balance: valuation.cash_balance,
                account_currency: valuation.account_currency,
                value_status: valuation.value_status,
            })
            .collect())
    }

    /// Get historical valuations for multiple real accounts in one ordered read.
    fn get_historical_valuations_for_accounts(
        &self,
        account_ids: &[String],
        start_date: Option<NaiveDate>,
        end_date: Option<NaiveDate>,
    ) -> Result<Vec<DailyAccountValuation>>;

    /// Base-currency totals for multiple accounts. Storage reads only those
    /// columns in index order; the default projects whole valuations.
    fn get_historical_base_valuations_for_accounts(
        &self,
        account_ids: &[String],
        start_date: Option<NaiveDate>,
        end_date: Option<NaiveDate>,
    ) -> Result<Vec<DailyBaseValuation>> {
        Ok(self
            .get_historical_valuations_for_accounts(account_ids, start_date, end_date)?
            .into_iter()
            .map(|row| DailyBaseValuation {
                valuation_date: row.valuation_date,
                cash_balance_base: row.cash_balance_base,
                investment_market_value_base: row.investment_market_value_base,
                total_value_base: row.total_value_base,
                cost_basis_base: row.cost_basis_base,
                book_basis_base: row.book_basis_base,
                net_contribution_base: row.net_contribution_base,
                external_inflow_base: row.external_inflow_base,
                external_outflow_base: row.external_outflow_base,
                external_flow_source: row.external_flow_source,
                performance_eligible_value_base: row.performance_eligible_value_base,
                value_status: row.value_status,
                basis_status: row.basis_status,
                calculated_at: row.calculated_at,
            })
            .collect())
    }

    /// Returns the latest calculation timestamp for a scoped history read.
    ///
    /// Implementations can answer this with a cheap aggregate query so callers can
    /// check aggregate-history caches before loading the full valuation rows.
    fn get_max_calculated_at_for_accounts(
        &self,
        account_ids: &[String],
        start_date: Option<NaiveDate>,
        end_date: Option<NaiveDate>,
    ) -> Result<Option<String>> {
        let max_calculated_at = self
            .get_historical_valuations_for_accounts(account_ids, start_date, end_date)?
            .into_iter()
            .map(|valuation| valuation.calculated_at.to_rfc3339())
            .max();
        Ok(max_calculated_at)
    }

    /// Delete valuations for a specific account.
    /// If `since_date` is `Some(date)`, deletes only records on or after that date.
    /// If `since_date` is `None`, deletes all records for the account.
    async fn delete_valuations_for_account(
        &self,
        account_id: &str,
        since_date: Option<NaiveDate>,
    ) -> Result<()>;

    /// Get the latest valuations for multiple accounts.
    fn get_latest_valuations(&self, account_ids: &[String]) -> Result<Vec<DailyAccountValuation>>;

    /// Get valuations for multiple accounts on a specific date.
    fn get_valuations_on_date(
        &self,
        account_ids: &[String],
        date: NaiveDate,
    ) -> Result<Vec<DailyAccountValuation>>;

    /// Returns, per account, the first day its cash balance or total value was negative.
    fn get_accounts_with_negative_balance(
        &self,
        account_ids: &[String],
    ) -> Result<Vec<NegativeBalanceInfo>>;
}
