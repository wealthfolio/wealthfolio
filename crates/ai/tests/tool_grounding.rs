//! The numbers a read tool gives the model must be the portfolio's numbers,
//! and a call the tool can't answer must be an error, not a default.
//!
//! Each test seeds the service boundary with known values and reads the tool
//! result the way the model receives it, through `RigAgentTool`.

#![cfg(feature = "test-utils")]
#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]

use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use wealthfolio_agent_tools::AgentTool;
use wealthfolio_ai::env::test_env::{MockAccountService, MockEnvironment, MockHoldingsService};
use wealthfolio_ai::tools::{GetHoldings, GetIncome, GetPerformance, RecordActivity, RigAgentTool};
use wealthfolio_core::accounts::Account;
use wealthfolio_core::errors::Result;
use wealthfolio_core::holdings::{Holding, HoldingType, Instrument, MonetaryValue};
use wealthfolio_core::portfolio::income::{IncomeByAsset, IncomeServiceTrait, IncomeSummary};

fn d(value: &str) -> Decimal {
    value.parse().unwrap()
}

fn account() -> Account {
    Account {
        id: "acc-1".into(),
        name: "Brokerage".into(),
        account_type: "SECURITIES".into(),
        currency: "USD".into(),
        is_active: true,
        ..Account::default()
    }
}

fn holding(symbol: &str, quantity: Decimal, value: Decimal, cost: Decimal) -> Holding {
    let money = |amount: Decimal| MonetaryValue::new(amount / d("1.1"), amount);
    Holding {
        id: format!("acc-1-{symbol}"),
        account_id: "acc-1".into(),
        holding_type: HoldingType::Security,
        is_closed: false,
        instrument: Some(Instrument {
            id: format!("{symbol}:XETR"),
            symbol: symbol.into(),
            name: Some(format!("{symbol} AG")),
            currency: "EUR".into(),
            notes: None,
            pricing_mode: "MARKET".into(),
            preferred_provider: None,
            exchange_mic: Some("XETR".into()),
            instrument_type: None,
            classifications: None,
        }),
        asset_kind: None,
        quantity,
        open_date: None,
        lots: None,
        contract_multiplier: Decimal::ONE,
        local_currency: "EUR".into(),
        base_currency: "USD".into(),
        fx_rate: Some(d("1.1")),
        translate_observed_basis: false,
        market_value: money(value),
        cost_basis: Some(money(cost)),
        price: None,
        purchase_price: None,
        unrealized_gain: Some(money(value - cost)),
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
        weight: None,
        as_of_date: NaiveDate::from_ymd_opt(2026, 12, 11).unwrap(),
        metadata: None,
        source_account_ids: Vec::new(),
    }
}

fn env_with_holdings(holdings: Vec<Holding>) -> Arc<MockEnvironment> {
    let mut env = MockEnvironment::new();
    env.account_service = Arc::new(MockAccountService {
        accounts: vec![account()],
    });
    env.holdings_service = Arc::new(MockHoldingsService {
        holdings,
        incomplete_account_ids: Vec::new(),
    });
    Arc::new(env)
}

async fn model_sees(
    tool: impl AgentTool + 'static,
    env: Arc<MockEnvironment>,
    args: Value,
) -> std::result::Result<Value, String> {
    RigAgentTool::new(Arc::new(tool), env)
        .call(args)
        .await
        .map_err(|error| error.to_string())
}

#[tokio::test]
async fn holdings_give_the_model_the_base_currency_figures() {
    let env = env_with_holdings(vec![
        holding("SAP", d("12"), d("2904.60"), d("2400")),
        holding("SIE", d("5.5"), d("1100.25"), d("1250.50")),
    ]);
    let output = model_sees(GetHoldings, env, json!({})).await.unwrap();

    assert_eq!(output["currency"], "USD");
    let sap = &output["holdings"][0];
    assert_eq!(sap["symbol"], "SAP");
    assert_eq!(sap["quantity"], 12.0);
    assert_eq!(sap["marketValueBase"], 2904.6);
    assert_eq!(sap["costBasisBase"], 2400.0);
    assert_eq!(sap["unrealizedGainBase"], 504.6);
    assert_eq!(sap["unrealizedGainPct"], 0.21025);
    let sie = &output["holdings"][1];
    assert_eq!(sie["quantity"], 5.5);
    assert_eq!(sie["unrealizedGainBase"], -150.25);
    // A loss over a positive basis stays negative.
    assert!(sie["unrealizedGainPct"].as_f64().unwrap() < 0.0);
    assert_eq!(output["totalValue"], 2904.6 + 1100.25);
}

/// The description promises totalValue covers the securities; the list is
/// capped at 100 rows, the total must not be.
#[tokio::test]
async fn holdings_total_counts_rows_past_the_list_cap() {
    let holdings: Vec<Holding> = (0..101)
        .map(|n| holding(&format!("S{n:03}"), Decimal::ONE, d("10"), d("8")))
        .collect();
    let output = model_sees(GetHoldings, env_with_holdings(holdings), json!({}))
        .await
        .unwrap();

    assert_eq!(output["holdings"].as_array().unwrap().len(), 100);
    assert_eq!(output["truncated"], true);
    assert_eq!(output["originalCount"], 101);
    assert_eq!(output["totalValue"], 1010.0);
}

struct IncomeStub;

impl IncomeServiceTrait for IncomeStub {
    fn get_income_summary(&self, _: Option<&[String]>) -> Result<Vec<IncomeSummary>> {
        let mut ytd = IncomeSummary::new("YTD", "USD".into());
        ytd.total_income = d("1234.56");
        ytd.monthly_average = d("112.23");
        ytd.yoy_growth = Some(d("0.125"));
        ytd.by_type = HashMap::from([
            ("DIVIDEND".into(), d("1000.06")),
            ("INTEREST".into(), d("234.50")),
        ]);
        ytd.by_month = HashMap::from([("2026-03".into(), d("600.06"))]);
        for (symbol, income) in [
            ("KO", d("150")),
            ("MSFT", d("400.06")),
            ("NONE", d("0")),
            ("JNJ", d("450")),
        ] {
            ytd.by_asset.insert(
                symbol.into(),
                IncomeByAsset {
                    asset_id: symbol.into(),
                    kind: "DIVIDEND".into(),
                    symbol: symbol.into(),
                    name: symbol.into(),
                    income,
                    dividend_income: income,
                },
            );
        }
        Ok(vec![ytd, IncomeSummary::new("ALL", "USD".into())])
    }
}

#[tokio::test]
async fn income_gives_the_model_the_summary_figures() {
    let mut env = MockEnvironment::new();
    env.account_service = Arc::new(MockAccountService {
        accounts: vec![account()],
    });
    env.income_service = Arc::new(IncomeStub);
    let env = Arc::new(env);
    let output = model_sees(GetIncome, env.clone(), json!({"period": "ytd"}))
        .await
        .unwrap();

    assert_eq!(output["period"], "YTD");
    assert_eq!(output["totalIncome"], 1234.56);
    assert_eq!(output["monthlyAverage"], 112.23);
    assert_eq!(output["yoyGrowth"], 0.125);
    assert_eq!(output["byType"]["DIVIDEND"], 1000.06);
    assert_eq!(output["byType"]["INTEREST"], 234.5);
    assert_eq!(output["byMonth"]["2026-03"], 600.06);
    let top: Vec<(&str, f64)> = output["topAssets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| (a["symbol"].as_str().unwrap(), a["income"].as_f64().unwrap()))
        .collect();
    assert_eq!(top, [("JNJ", 450.0), ("MSFT", 400.06), ("KO", 150.0)]);

    // A period the service has no summary for is an error, not another period.
    let error = model_sees(GetIncome, env, json!({"period": "LAST_YEAR"}))
        .await
        .unwrap_err();
    assert!(error.contains("LAST_YEAR"), "{error}");
}

#[tokio::test]
async fn an_unknown_account_is_an_error_not_the_whole_portfolio() {
    let env = env_with_holdings(vec![holding("SAP", d("1"), d("10"), d("8"))]);
    for tool in [
        Arc::new(GetHoldings) as Arc<dyn AgentTool>,
        Arc::new(GetPerformance) as Arc<dyn AgentTool>,
    ] {
        let name = tool.name();
        let error = RigAgentTool::new(tool, env.clone())
            .call(json!({"accountId": "acc-404"}))
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("acc-404"), "{name}: {error}");
    }
}

#[tokio::test]
async fn a_draft_with_missing_fields_says_so_instead_of_filling_them() {
    let env = env_with_holdings(Vec::new());
    let output = model_sees(
        RecordActivity,
        env,
        json!({"activityType": "BUY", "symbol": "AAPL", "activityDate": "2026-01-17"}),
    )
    .await
    .unwrap();
    assert_eq!(output["validation"]["isValid"], false);
    let missing = output["validation"]["missingFields"].to_string();
    assert!(missing.contains("quantity"), "{missing}");
    assert_eq!(output["draft"]["quantity"], Value::Null);
}
