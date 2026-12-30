//! Holdings tool - fetch portfolio holdings.

use rust_decimal::{prelude::ToPrimitive, Decimal};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use wealthfolio_core::accounts::{account_supports_purpose, AccountPurpose};
use wealthfolio_core::assets::InstrumentType;
use wealthfolio_core::holdings::Holding;

use super::account_scope::portfolio_account_ids;
use crate::constants::MAX_HOLDINGS;
use crate::env::AgentEnvironment;
use crate::scope::AgentScope;
use crate::tool::{AgentTool, AgentToolAccess, AgentToolError, AgentToolResult};

/// Arguments for the get_holdings tool.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetHoldingsArgs {
    /// Account ID. Omit for all accounts.
    #[serde(default)]
    pub account_id: Option<String>,

    /// View mode: "table", "treemap", or "both". Default is "treemap".
    /// - "table": Show holdings as a detailed list with values and gains
    /// - "treemap": Show portfolio composition chart with daily performance colors
    /// - "both": Show treemap first, then table below
    #[serde(default = "default_view_mode")]
    pub view_mode: String,
}

fn default_view_mode() -> String {
    "treemap".to_string()
}

/// DTO for holding data in tool output.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HoldingDto {
    pub account: String,
    /// Asset id to pass to tools that take one, such as the quote and
    /// classification tools.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_id: Option<String>,
    pub symbol: String,
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instrument_type: Option<InstrumentType>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exchange_mic: Option<String>,
    pub holding_type: String,
    /// Date the position was first opened, YYYY-MM-DD.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_date: Option<String>,
    pub quantity: f64,
    pub market_value_base: Option<f64>,
    pub cost_basis_base: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unrealized_gain_base: Option<f64>,
    /// Base-currency unrealized return, including FX effects.
    pub unrealized_gain_pct: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub realized_gain_base: Option<f64>,
    pub total_gain_base: Option<f64>,
    /// Base-currency total gain return, including FX effects.
    pub total_gain_pct: Option<f64>,
    pub income_base: Option<f64>,
    pub total_return_base: Option<f64>,
    /// Base-currency total return, including FX effects.
    pub total_return_pct: Option<f64>,
    /// What the return percentages divide by: open cost plus the cost of what
    /// was sold, each long or short side counted without its sign.
    pub return_basis_base: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub day_change_base: Option<f64>,
    pub day_change_pct: Option<f64>,
    pub weight: Option<f64>,
    /// Portfolio base currency used by the monetary fields above.
    pub currency: String,
    /// The holding's own currency, used by the fields below.
    pub local_currency: String,
    /// Latest unit price.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price: Option<f64>,
    pub market_value_local: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_basis_local: Option<f64>,
    /// Rate converting `local_currency` into `currency`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fx_rate: Option<f64>,
}

/// Output envelope for holdings tool.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetHoldingsOutput {
    pub holdings: Vec<HoldingDto>,
    pub total_value: Option<f64>,
    pub currency: String,
    pub account_scope: String,
    /// View mode requested: "table", "treemap", or "both"
    pub view_mode: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub truncated: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original_count: Option<usize>,
}

/// Tool to get portfolio holdings.
pub struct GetHoldings;

fn base_percentage(amount: Option<Decimal>, basis: Option<Decimal>) -> Option<f64> {
    let amount = amount?;
    let basis = basis?;
    let exposure = basis.abs();
    if exposure > Decimal::ZERO {
        (amount / exposure).to_f64()
    } else if amount.is_zero() {
        Some(0.0)
    } else {
        None
    }
}

/// Drops cash and caps the rest at `MAX_HOLDINGS`. Returns the uncapped count
/// only when the cap removed holdings, and the base market value of every
/// non-cash holding, including those past the cap.
fn limit_holdings(holdings: Vec<Holding>) -> (Vec<Holding>, Option<usize>, Option<f64>) {
    let mut kept: Vec<Holding> = holdings
        .into_iter()
        .filter(|h| h.holding_type != wealthfolio_core::holdings::HoldingType::Cash)
        .collect();
    let total_value: Option<f64> = kept
        .iter()
        .map(|h| h.market_value.base.and_then(|value| value.to_f64()))
        .sum();
    let original_count = kept.len();
    kept.truncate(MAX_HOLDINGS);
    let truncated = (original_count > kept.len()).then_some(original_count);
    (kept, truncated, total_value)
}

fn holding_to_dto(h: Holding, account: String) -> HoldingDto {
    let (symbol, name) = h
        .instrument
        .as_ref()
        .map(|i| (i.symbol.clone(), i.name.clone()))
        .unwrap_or_else(|| ("CASH".to_string(), None));
    let asset_id = h.instrument.as_ref().map(|i| i.id.clone());
    let instrument_type = h
        .instrument
        .as_ref()
        .and_then(|i| i.instrument_type.clone());
    let exchange_mic = h.instrument.as_ref().and_then(|i| i.exchange_mic.clone());

    let holding_type = match h.holding_type {
        wealthfolio_core::holdings::HoldingType::Cash => "Cash",
        wealthfolio_core::holdings::HoldingType::Security => "Security",
        wealthfolio_core::holdings::HoldingType::AlternativeAsset => "AlternativeAsset",
    };

    let cost_basis_base = h.cost_basis.as_ref().and_then(|value| value.base);
    let gross_cost_base = h
        .gross_cost_basis
        .as_ref()
        .or(h.cost_basis.as_ref())
        .and_then(|value| value.base);
    let return_basis_base = h
        .gross_return_basis
        .as_ref()
        .or(h.return_basis.as_ref())
        .and_then(|value| value.base);
    let unrealized_gain_base = h.unrealized_gain.as_ref().and_then(|value| value.base);
    let total_gain_base = h.total_gain.as_ref().and_then(|value| value.base);
    let total_return_base = h.total_return.as_ref().and_then(|value| value.base);

    HoldingDto {
        account,
        asset_id,
        symbol,
        name,
        instrument_type,
        exchange_mic,
        holding_type: holding_type.to_string(),
        open_date: h.open_date.map(|d| d.date_naive().to_string()),
        quantity: h.quantity.to_f64().unwrap_or(0.0),
        market_value_base: h.market_value.base.and_then(|value| value.to_f64()),
        cost_basis_base: cost_basis_base.and_then(|value| value.to_f64()),
        unrealized_gain_base: unrealized_gain_base.and_then(|value| value.to_f64()),
        unrealized_gain_pct: base_percentage(unrealized_gain_base, gross_cost_base),
        realized_gain_base: h
            .realized_gain
            .as_ref()
            .and_then(|v| v.base.and_then(|value| value.to_f64())),
        total_gain_base: total_gain_base.and_then(|value| value.to_f64()),
        total_gain_pct: base_percentage(total_gain_base, return_basis_base),
        income_base: h
            .income
            .as_ref()
            .and_then(|v| v.base.and_then(|value| value.to_f64())),
        total_return_base: total_return_base.and_then(|value| value.to_f64()),
        total_return_pct: base_percentage(total_return_base, return_basis_base),
        return_basis_base: return_basis_base.and_then(|value| value.to_f64()),
        day_change_base: h
            .day_change
            .as_ref()
            .and_then(|v| v.base.and_then(|value| value.to_f64())),
        day_change_pct: h.day_change_pct.and_then(|d| d.to_f64()),
        weight: h.weight.and_then(|value| value.to_f64()),
        currency: h.base_currency,
        local_currency: h.local_currency,
        price: h.price.and_then(|p| p.to_f64()),
        market_value_local: h.market_value.local.and_then(|value| value.to_f64()),
        cost_basis_local: h
            .cost_basis
            .as_ref()
            .and_then(|v| v.local.and_then(|value| value.to_f64())),
        fx_rate: h.fx_rate.and_then(|r| r.to_f64()),
    }
}

#[async_trait::async_trait]
impl AgentTool for GetHoldings {
    fn name(&self) -> &'static str {
        "get_holdings"
    }

    fn description(&self) -> &'static str {
        "Get portfolio holdings for an account or all accounts. Returns symbol, quantity, market value, cost basis, and gain/loss for each holding. Gain/loss amounts and percentages are expressed in the portfolio base currency and include FX effects. Gains, returns and incomeBase are cumulative, not for a period: incomeBase is all income recorded for that asset in that account: dividends and interest plus notional distributions, net of returns of capital. For income over a period, use get_income. Returns at most 100 holdings; when more exist, truncated is true and originalCount gives the full count. totalValue covers non-cash holdings in the selected accounts. Use get_cash_balances for cash and list_alternative_assets for standalone assets and liabilities. Omit accountId for aggregate holdings across all accounts. Use viewMode to control display: 'treemap' for visual composition chart with daily performance, 'table' for detailed list, or 'both' to show both views."
    }

    fn input_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "accountId": {
                    "type": "string",
                    "description": "Account ID to get holdings for. Omit for all accounts."
                },
                "viewMode": {
                    "type": "string",
                    "enum": ["table", "treemap", "both"],
                    "description": "Display mode: 'treemap' for composition chart with daily gains (best for 'how is my portfolio today?'), 'table' for detailed list, 'both' for treemap + table",
                    "default": "treemap"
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
        use std::collections::HashMap;

        let args: GetHoldingsArgs = serde_json::from_value(args)?;
        let base_currency = env.base_currency();
        let account_id = args.account_id.as_deref().filter(|id| !id.is_empty());

        let holdings = if let Some(account_id) = account_id {
            let account = env
                .account_service()
                .get_account(account_id)
                .map_err(|e| AgentToolError::ExecutionFailed(e.to_string()))?;
            if !account_supports_purpose(&account.account_type, AccountPurpose::Holdings) {
                Vec::new()
            } else {
                env.holdings_service()
                    .get_holdings(account_id, &base_currency)
                    .await
                    .map_err(|e| AgentToolError::ExecutionFailed(e.to_string()))?
            }
        } else {
            let account_ids = portfolio_account_ids(env.as_ref(), AccountPurpose::Holdings)?;
            env.holdings_service()
                .get_holdings_for_accounts(&account_ids, &base_currency, "all")
                .await
                .map_err(|e| AgentToolError::ExecutionFailed(e.to_string()))?
        };

        // Build account_id → name lookup
        let accounts = env
            .account_service()
            .list_accounts(None, None, None)
            .map_err(|e| AgentToolError::ExecutionFailed(e.to_string()))?;
        let account_names: HashMap<String, String> =
            accounts.into_iter().map(|a| (a.id, a.name)).collect();

        let (holdings, original_count, total_value) = limit_holdings(holdings);

        let holdings_dto: Vec<HoldingDto> = holdings
            .into_iter()
            .map(|h| {
                let account = account_names
                    .get(&h.account_id)
                    .cloned()
                    .unwrap_or_else(|| h.account_id.clone());
                holding_to_dto(h, account)
            })
            .collect();

        let output = GetHoldingsOutput {
            holdings: holdings_dto,
            total_value,
            currency: base_currency,
            account_scope: account_id.unwrap_or("all").to_string(),
            view_mode: args.view_mode.clone(),
            truncated: original_count.map(|_| true),
            original_count,
        };
        Ok(AgentToolResult {
            content: serde_json::to_value(output)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{base_percentage, holding_to_dto, limit_holdings};
    use crate::constants::MAX_HOLDINGS;
    use chrono::NaiveDate;
    use rust_decimal::Decimal;
    use wealthfolio_core::assets::InstrumentType;
    use wealthfolio_core::holdings::{Holding, HoldingType, Instrument, MonetaryValue};

    #[test]
    fn base_percentage_uses_signed_amount_and_absolute_basis() {
        assert_eq!(
            base_percentage(Some(Decimal::from(-20)), Some(Decimal::from(50))),
            Some(-0.4)
        );
        assert_eq!(
            base_percentage(Some(Decimal::from(20)), Some(Decimal::from(-50))),
            Some(0.4)
        );
    }

    #[test]
    fn base_percentage_handles_zero_and_missing_basis() {
        assert_eq!(
            base_percentage(Some(Decimal::ZERO), Some(Decimal::ZERO)),
            Some(0.0)
        );
        assert_eq!(
            base_percentage(Some(Decimal::ONE), Some(Decimal::ZERO)),
            None
        );
        assert_eq!(base_percentage(Some(Decimal::ONE), None), None);
    }

    fn holding() -> Holding {
        Holding {
            id: "holding-1".to_string(),
            account_id: "account-1".to_string(),
            holding_type: HoldingType::Security,
            is_closed: false,
            instrument: None,
            asset_kind: None,
            quantity: Decimal::ONE,
            open_date: None,
            lots: None,
            contract_multiplier: Decimal::ONE,
            local_currency: "USD".to_string(),
            base_currency: "CAD".to_string(),
            translate_observed_basis: false,
            fx_rate: None,
            market_value: MonetaryValue::new(Decimal::from(80), Decimal::from(100)),
            cost_basis: None,
            price: None,
            purchase_price: None,
            unrealized_gain: None,
            unrealized_gain_pct: None,
            realized_gain: None,
            realized_gain_pct: None,
            total_gain: None,
            total_gain_pct: None,
            income: None,
            total_return: None,
            total_return_pct: None,
            return_basis: None,
            gross_cost_basis: None,
            gross_return_basis: None,
            day_change: None,
            day_change_pct: None,
            prev_close_value: None,
            weight: Some(Decimal::ZERO),
            as_of_date: NaiveDate::from_ymd_opt(2026, 7, 13).unwrap(),
            metadata: None,
            source_account_ids: Vec::new(),
        }
    }

    fn securities(count: usize) -> Vec<Holding> {
        (0..count)
            .map(|i| Holding {
                id: format!("holding-{i}"),
                ..holding()
            })
            .collect()
    }

    fn cash() -> Holding {
        Holding {
            id: "cash".to_string(),
            holding_type: HoldingType::Cash,
            ..holding()
        }
    }

    #[test]
    fn limit_holdings_does_not_report_dropped_cash_as_truncation() {
        let mut holdings = securities(3);
        holdings.push(cash());

        let (kept, original_count, total_value) = limit_holdings(holdings);

        assert_eq!(kept.len(), 3);
        assert!(kept.iter().all(|h| h.holding_type != HoldingType::Cash));
        assert_eq!(original_count, None);
        assert_eq!(total_value, Some(300.0));
    }

    #[test]
    fn limit_holdings_reports_count_when_cap_cuts() {
        let (kept, original_count, total_value) = limit_holdings(securities(MAX_HOLDINGS + 1));

        assert_eq!(kept.len(), MAX_HOLDINGS);
        assert_eq!(original_count, Some(MAX_HOLDINGS + 1));
        assert_eq!(total_value, Some(100.0 * (MAX_HOLDINGS + 1) as f64));
    }

    #[test]
    fn limit_holdings_leaves_cash_out_of_original_count() {
        let mut holdings = securities(MAX_HOLDINGS + 1);
        holdings.insert(0, cash());

        let (kept, original_count, _) = limit_holdings(holdings);

        assert_eq!(kept.len(), MAX_HOLDINGS);
        assert_eq!(original_count, Some(MAX_HOLDINGS + 1));
    }

    #[test]
    fn holding_dto_labels_base_currency_amounts_with_base_currency() {
        let holding = holding();

        let dto = holding_to_dto(holding, "Account".to_string());

        assert_eq!(dto.market_value_base, Some(100.0));
        assert_eq!(dto.currency, "CAD");
    }

    #[test]
    fn holding_dto_carries_asset_identity_local_values_and_gain_amounts() {
        let mut holding = holding();
        holding.instrument = Some(Instrument {
            id: "asset-1".to_string(),
            symbol: "AAPL".to_string(),
            name: Some("Apple".to_string()),
            currency: "USD".to_string(),
            notes: None,
            pricing_mode: "MARKET".to_string(),
            preferred_provider: None,
            exchange_mic: Some("XNAS".to_string()),
            instrument_type: Some(InstrumentType::Equity),
            classifications: None,
        });
        holding.price = Some(Decimal::from(80));
        holding.fx_rate = Some(Decimal::new(125, 2));
        holding.open_date = Some(
            NaiveDate::from_ymd_opt(2024, 3, 1)
                .unwrap()
                .and_hms_opt(0, 0, 0)
                .unwrap()
                .and_utc(),
        );
        holding.cost_basis = Some(MonetaryValue::new(Decimal::from(60), Decimal::from(75)));
        holding.unrealized_gain = Some(MonetaryValue::new(Decimal::from(20), Decimal::from(25)));
        holding.realized_gain = Some(MonetaryValue::new(Decimal::from(4), Decimal::from(5)));
        holding.day_change = Some(MonetaryValue::new(Decimal::from(-1), Decimal::new(-125, 2)));

        let dto = holding_to_dto(holding, "Account".to_string());

        assert_eq!(dto.asset_id.as_deref(), Some("asset-1"));
        assert_eq!(dto.instrument_type, Some(InstrumentType::Equity));
        assert_eq!(dto.exchange_mic.as_deref(), Some("XNAS"));
        assert_eq!(dto.local_currency, "USD");
        assert_eq!(dto.price, Some(80.0));
        assert_eq!(dto.market_value_local, Some(80.0));
        assert_eq!(dto.cost_basis_local, Some(60.0));
        assert_eq!(dto.fx_rate, Some(1.25));
        assert_eq!(dto.unrealized_gain_base, Some(25.0));
        assert_eq!(dto.realized_gain_base, Some(5.0));
        assert_eq!(dto.day_change_base, Some(-1.25));
        assert_eq!(dto.open_date.as_deref(), Some("2024-03-01"));
    }
}
