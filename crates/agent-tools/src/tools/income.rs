//! Income tool - fetch income summaries (dividends, interest, other income).

use rust_decimal::prelude::ToPrimitive;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

use wealthfolio_core::accounts::{account_in_aggregate_scope, AccountPurpose};
use wealthfolio_core::portfolio::income::IncomeSummary;

/// The periods the income service summarises.
const INCOME_PERIODS: [&str; 4] = ["ALL", "YTD", "LAST_YEAR", "TWO_YEARS_AGO"];

/// Zero-income summaries for every period, for when no account counts toward
/// income: the requested period then reads as zero instead of missing.
fn empty_income_summaries(currency: &str) -> Vec<IncomeSummary> {
    INCOME_PERIODS
        .iter()
        .map(|period| IncomeSummary::new(period, currency.to_string()))
        .collect()
}

/// The service returns no summaries when the counted accounts have no income
/// (or no account is counted); that is zero income, not a missing period.
fn summaries_or_zero(summaries: Vec<IncomeSummary>, currency: &str) -> Vec<IncomeSummary> {
    if summaries.is_empty() {
        empty_income_summaries(currency)
    } else {
        summaries
    }
}

use crate::env::AgentEnvironment;
use crate::scope::AgentScope;
use crate::tool::{AgentTool, AgentToolAccess, AgentToolError, AgentToolResult};

/// Arguments for the get_income tool.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetIncomeArgs {
    /// Period to show: "YTD", "LAST_YEAR", or "ALL" (default: "YTD").
    pub period: Option<String>,
}

/// DTO for top income-generating asset.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TopAssetDto {
    pub symbol: String,
    pub name: String,
    pub income: f64,
}

/// Output envelope for income tool.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetIncomeOutput {
    /// Total income for the period in base currency.
    pub total_income: f64,
    /// Base currency code.
    pub currency: String,
    /// Average monthly income.
    pub monthly_average: f64,
    /// Year-over-year growth percentage (if available).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub yoy_growth: Option<f64>,
    /// Income breakdown by type (DIVIDEND, INTEREST, OTHER_INCOME).
    pub by_type: HashMap<String, f64>,
    /// Top income-generating assets (up to 10).
    pub top_assets: Vec<TopAssetDto>,
    /// Monthly income breakdown (YYYY-MM -> amount).
    pub by_month: HashMap<String, f64>,
    /// Period label (YTD, LAST_YEAR, ALL).
    pub period: String,
    /// Currencies with income but no exchange rate to the base currency, in
    /// this period or the one `yoy_growth` compares against. That income is
    /// left out of the totals and the growth.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unconverted_currencies: Vec<String>,
}

/// Tool to fetch income summaries (dividends, interest, other income).
pub struct GetIncome;

#[async_trait::async_trait]
impl AgentTool for GetIncome {
    fn name(&self) -> &'static str {
        "get_income"
    }

    fn description(&self) -> &'static str {
        "Fetch income summary including dividends, interest, and other income. Returns total income, monthly average, year-over-year growth, breakdown by type, and top income-generating assets. unconvertedCurrencies lists currencies with no exchange rate to the base currency; their income is left out of the totals and growth, so say they are incomplete."
    }

    fn input_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "period": {
                    "type": "string",
                    "enum": ["YTD", "LAST_YEAR", "ALL"],
                    "description": "Time period for income summary: YTD (year to date), LAST_YEAR, or ALL (all time). Defaults to YTD."
                }
            },
            "required": []
        })
    }

    fn required_scopes(&self) -> &'static [AgentScope] {
        &[AgentScope::HoldingsRead]
    }

    fn access_level(&self) -> AgentToolAccess {
        AgentToolAccess::Read
    }

    async fn call(
        &self,
        env: Arc<dyn AgentEnvironment>,
        args: serde_json::Value,
    ) -> Result<AgentToolResult, AgentToolError> {
        let args: GetIncomeArgs = serde_json::from_value(args)?;

        // Accounts the user left out of performance are skipped. An empty id list means
        // "no filter" to the income service, so it must not be passed through.
        let account_ids: Vec<String> = env
            .account_service()
            .get_non_archived_accounts()
            .map_err(|e| AgentToolError::ExecutionFailed(e.to_string()))?
            .into_iter()
            .filter(|account| account_in_aggregate_scope(account, AccountPurpose::Income))
            .map(|account| account.id)
            .collect();
        let summaries = if account_ids.is_empty() {
            Vec::new()
        } else {
            env.income_service()
                .get_income_summary(Some(&account_ids))
                .map_err(|e| AgentToolError::ExecutionFailed(e.to_string()))?
        };
        let summaries = summaries_or_zero(summaries, &env.base_currency());

        // Determine which period to return
        let period = args.period.unwrap_or_else(|| "YTD".to_string());
        let period_upper = period.to_uppercase();

        // Find the requested period summary
        let summary = summaries
            .iter()
            .find(|s| s.period == period_upper)
            .ok_or_else(|| {
                AgentToolError::ExecutionFailed(format!(
                    "Period '{}' not found in income data",
                    period
                ))
            })?;

        // Convert by_type HashMap<String, Decimal> -> HashMap<String, f64>
        let by_type: HashMap<String, f64> = summary
            .by_type
            .iter()
            .map(|(k, v)| (k.clone(), v.to_f64().unwrap_or(0.0)))
            .collect();

        // Convert by_month HashMap<String, Decimal> -> HashMap<String, f64>
        let by_month: HashMap<String, f64> = summary
            .by_month
            .iter()
            .map(|(k, v)| (k.clone(), v.to_f64().unwrap_or(0.0)))
            .collect();

        // Get top 10 income-generating assets, sorted by income descending
        let mut assets: Vec<_> = summary
            .by_asset
            .values()
            .filter(|a| a.income.to_f64().unwrap_or(0.0) > 0.0)
            .collect();
        assets.sort_by(|a, b| {
            b.income
                .to_f64()
                .unwrap_or(0.0)
                .partial_cmp(&a.income.to_f64().unwrap_or(0.0))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let top_assets: Vec<TopAssetDto> = assets
            .into_iter()
            .take(10)
            .map(|a| TopAssetDto {
                symbol: a.symbol.clone(),
                name: a.name.clone(),
                income: a.income.to_f64().unwrap_or(0.0),
            })
            .collect();

        let output = GetIncomeOutput {
            total_income: summary.total_income.to_f64().unwrap_or(0.0),
            currency: summary.currency.clone(),
            monthly_average: summary.monthly_average.to_f64().unwrap_or(0.0),
            yoy_growth: summary.yoy_growth.and_then(|g| g.to_f64()),
            by_type,
            top_assets,
            by_month,
            period: summary.period.clone(),
            unconverted_currencies: summary.unconverted_currencies.iter().cloned().collect(),
        };
        Ok(AgentToolResult {
            content: serde_json::to_value(output)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal::Decimal;

    #[test]
    fn empty_summaries_cover_every_period_with_zero_income() {
        let summaries = empty_income_summaries("EUR");
        for period in INCOME_PERIODS {
            let summary = summaries
                .iter()
                .find(|s| s.period == period)
                .expect("period present");
            assert_eq!(summary.total_income, Decimal::ZERO);
            assert_eq!(summary.currency, "EUR");
        }
    }

    #[test]
    fn no_summaries_from_counted_accounts_read_as_zero_income() {
        let summaries = summaries_or_zero(Vec::new(), "EUR");
        assert_eq!(summaries.len(), INCOME_PERIODS.len());
        assert!(summaries.iter().all(|s| s.total_income == Decimal::ZERO));

        let mut ytd = IncomeSummary::new("YTD", "EUR".to_string());
        ytd.total_income = Decimal::ONE;
        let kept = summaries_or_zero(vec![ytd], "EUR");
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].total_income, Decimal::ONE);
    }
}
