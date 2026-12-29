//! Seeded portfolios for eval cases that ask about the user's own holdings
//! and spending, so a case can check the answer, not only the tool called.
//!
//! - `holdings`: 12 holdings in a Brokerage and a Retirement account. VTI is
//!   the largest (41,500), Apple is worth 40,350, Shopify is the only one at a
//!   loss, and there is no Tesla.
//! - `large_portfolio`: the same 12, then 88 smaller ones, to check that a
//!   large portfolio still fits a small model's context window.
//! - `spending_month`: Spending turned on, and an insight for November to
//!   date: 2,410 spent, Rent (1,800 on Tuesday the 3rd) the largest.

use std::sync::Arc;

use chrono::NaiveDate;
use rust_decimal::Decimal;
use wealthfolio_core::accounts::Account;
use wealthfolio_core::assets::InstrumentType;
use wealthfolio_core::holdings::{Holding, HoldingType, Instrument, MonetaryValue};
use wealthfolio_spending::cash_activities::SpendingContext;
use wealthfolio_spending::insight::{InsightServiceTrait, SpendingInsight, SpendingInsightRequest};

use crate::env::test_env::{
    MockAccountService, MockCashActivityService, MockEnvironment, MockHoldingsService,
};

/// The seeded accounts, as (id, name).
const ACCOUNTS: &[(&str, &str)] = &[
    ("acc-brokerage", "Brokerage"),
    ("acc-retirement", "Retirement"),
];

/// The 12 named holdings, largest first.
const NAMED: &[(&str, &str)] = &[
    ("VTI", "Vanguard Total Stock Market ETF"),
    ("AAPL", "Apple Inc."),
    ("MSFT", "Microsoft Corporation"),
    ("SHOP", "Shopify Inc."),
    ("XEQT", "iShares Core Equity ETF Portfolio"),
    ("NVDA", "NVIDIA Corporation"),
    ("BND", "Vanguard Total Bond Market ETF"),
    ("TD", "Toronto-Dominion Bank"),
    ("KO", "Coca-Cola Company"),
    ("AMZN", "Amazon.com Inc."),
    ("GOOGL", "Alphabet Inc."),
    ("JNJ", "Johnson & Johnson"),
];

/// The accounts and the first `count` holdings.
pub(super) fn seed_holdings(env: &mut MockEnvironment, count: usize) {
    env.account_service = Arc::new(MockAccountService {
        accounts: ACCOUNTS
            .iter()
            .map(|(id, name)| Account {
                id: (*id).to_string(),
                name: (*name).to_string(),
                account_type: "SECURITIES".to_string(),
                currency: "USD".to_string(),
                is_active: true,
                is_archived: false,
                ..Account::default()
            })
            .collect(),
    });
    env.holdings_service = Arc::new(MockHoldingsService {
        holdings: (0..count).map(holding).collect(),
        incomplete_account_ids: Vec::new(),
    });
}

/// Holding `index`: the named ones first, worth 41,500 down in steps of
/// 1,150, then smaller ones down from 5,000, all positive.
fn holding(index: usize) -> Holding {
    let step = i64::try_from(index).unwrap_or(0);
    let (symbol, name, value) = match NAMED.get(index) {
        Some((symbol, name)) => (
            (*symbol).to_string(),
            (*name).to_string(),
            41_500 - 1_150 * step,
        ),
        None => (
            format!("TKR{index}"),
            format!("Sample Company {index}"),
            5_000 - 40 * (step - 12),
        ),
    };
    let value = Decimal::from(value);
    // Shopify, the fourth, is the only one at a loss.
    let gain = if index == 3 {
        Decimal::from(-2_240)
    } else {
        Decimal::from(900 + 75 * step)
    };
    let cost = value - gain;
    let both = |amount: Decimal| MonetaryValue::new(amount, amount);
    Holding {
        id: format!("holding-{index}"),
        account_id: if index.is_multiple_of(2) {
            "acc-brokerage"
        } else {
            "acc-retirement"
        }
        .to_string(),
        holding_type: HoldingType::Security,
        is_closed: false,
        instrument: Some(Instrument {
            id: format!("asset-{index}"),
            symbol,
            name: Some(name),
            currency: "USD".to_string(),
            notes: None,
            pricing_mode: "MARKET".to_string(),
            preferred_provider: None,
            exchange_mic: Some("XNAS".to_string()),
            instrument_type: Some(InstrumentType::Equity),
            classifications: None,
        }),
        asset_kind: None,
        quantity: Decimal::from(100),
        open_date: None,
        lots: None,
        contract_multiplier: Decimal::ONE,
        local_currency: "USD".to_string(),
        base_currency: "USD".to_string(),
        translate_observed_basis: false,
        fx_rate: None,
        market_value: both(value),
        cost_basis: Some(both(cost)),
        price: Some(value / Decimal::from(100)),
        purchase_price: None,
        unrealized_gain: Some(both(gain)),
        unrealized_gain_pct: None,
        realized_gain: None,
        realized_gain_pct: None,
        total_gain: Some(both(gain)),
        total_gain_pct: None,
        income: None,
        total_return: Some(both(gain)),
        total_return_pct: None,
        return_basis: Some(both(cost)),
        gross_cost_basis: None,
        gross_return_basis: None,
        day_change: None,
        day_change_pct: None,
        prev_close_value: None,
        weight: None,
        as_of_date: NaiveDate::from_ymd_opt(2026, 11, 10).expect("a real date"),
        metadata: None,
        source_account_ids: Vec::new(),
    }
}

/// Spending on for the Brokerage account, and the fixed November insight
/// whatever window is asked.
pub(super) fn seed_spending_month(env: &mut MockEnvironment) {
    seed_holdings(env, 0);
    env.cash_activity_service = Arc::new(MockCashActivityService {
        context: SpendingContext {
            enabled: true,
            account_ids: vec!["acc-brokerage".to_string()],
            excluded_category_ids: Vec::new(),
        },
        ..MockCashActivityService::default()
    });
    env.spending_insight_service = Some(Arc::new(FixedInsight));
}

struct FixedInsight;

#[async_trait::async_trait]
impl InsightServiceTrait for FixedInsight {
    async fn compute(
        &self,
        _: SpendingInsightRequest,
        _: &str,
        _: &str,
    ) -> anyhow::Result<SpendingInsight> {
        Ok(serde_json::from_value(spending_insight())?)
    }
}

/// (date, category, amount) of each day's spending: Rent on Tuesday the 3rd
/// is the largest day and category, and Saturday the 7th the next day.
const SPENDING: &[(&str, &str, f64)] = &[
    ("2026-11-02", "Groceries", 35.0),
    ("2026-11-03", "Rent", 1800.0),
    ("2026-11-06", "Restaurants", 95.0),
    ("2026-11-07", "Groceries", 160.0),
    ("2026-11-07", "Shopping", 220.0),
    ("2026-11-10", "Transport", 60.0),
    ("2026-11-11", "Restaurants", 40.0),
];

fn spending_insight() -> serde_json::Value {
    use serde_json::json;
    let total: f64 = SPENDING.iter().map(|(_, _, amount)| amount).sum();
    let mut categories: Vec<(&str, f64)> = Vec::new();
    let mut days: Vec<(&str, f64)> = Vec::new();
    for (date, category, amount) in SPENDING {
        match categories.iter_mut().find(|(name, _)| name == category) {
            Some((_, sum)) => *sum += amount,
            None => categories.push((category, *amount)),
        }
        match days.iter_mut().find(|(day, _)| day == date) {
            Some((_, sum)) => *sum += amount,
            None => days.push((date, *amount)),
        }
    }
    let amount = |total: f64| json!({ "total": total, "monthlyBreakdown": [] });
    let period = |start: &str, end: &str| json!({ "start": start, "end": end, "months": [&start[..7]], "dayCount": 12 });
    json!({
        "period": period("2026-11-01T00:00:00Z", "2026-11-12T23:59:59Z"),
        "prior": period("2026-10-20T00:00:00Z", "2026-10-31T23:59:59Z"),
        "currency": "USD",
        "headline": {
            "spent": total, "income": 4200.0, "netCashflow": 4200.0 - total,
            "budget": 0.0, "remaining": 0.0, "priorSpent": 2050.0,
            "deltaVsPriorPct": total / 2050.0 - 1.0,
            "pace": { "dailyAvg": 0.0, "daysElapsed": 12, "daysRemaining": 0,
                      "projectedSpend": total, "expectedSpendToDate": 0.0 },
            "status": "on_track"
        },
        "groups": [{
            "group": { "id": "g1", "name": "Spending", "key": "spending", "sortOrder": 0,
                       "isSystem": true, "createdAt": "2026-01-01T00:00:00",
                       "updatedAt": "2026-01-01T00:00:00" },
            "budget": amount(0.0), "buffer": amount(0.0), "spent": total,
            "priorSpent": 2050.0, "remaining": 0.0, "overspent": false,
            "pctOfTotalSpent": 1.0,
            "categories": categories.iter().map(|(name, spent)| json!({
                "taxonomyId": "spending_categories", "categoryId": name.to_lowercase(),
                "name": name, "budget": amount(0.0), "spent": spent, "priorSpent": 0.0,
                "remaining": 0.0, "overspent": false, "pctOfTotalSpent": spent / total,
                "txnCount": 1
            })).collect::<Vec<_>>()
        }],
        "uncategorized": { "spent": 0.0, "priorSpent": 0.0, "txnCount": 0 },
        "byDay": days.iter().map(|(date, spent)| json!({
            "date": date, "spent": spent, "income": 0.0
        })).collect::<Vec<_>>(),
        "byDayByCategory": [],
        "byMonth": [{ "month": "2026-11", "spent": total, "income": 4200.0 }]
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Datelike;

    #[test]
    fn the_seeded_values_are_what_the_cases_check() {
        let values: Vec<Decimal> = (0..100)
            .map(|index| holding(index).market_value.base.expect("set"))
            .collect();
        assert_eq!(values[0], Decimal::from(41_500), "VTI is the largest");
        assert_eq!(values[1], Decimal::from(40_350), "Apple's value");
        assert!(values.iter().all(|value| *value > Decimal::ZERO));
        assert!(
            values.windows(2).all(|pair| pair[0] > pair[1]),
            "largest first"
        );
        assert!(holding(3).unrealized_gain.and_then(|gain| gain.base) < Some(Decimal::ZERO));
        assert!((0..100).all(|index| { holding(index).instrument.expect("set").symbol != "TSLA" }));

        let insight: SpendingInsight =
            serde_json::from_value(spending_insight()).expect("a valid insight");
        let spent: f64 = SPENDING.iter().map(|(_, _, amount)| amount).sum();
        assert_eq!(spent, 2410.0);
        assert_eq!(insight.headline.spent, 2410.0);
        // The costliest day is not the period's first, so restating the
        // period does not name it by accident.
        let costliest = SPENDING
            .iter()
            .max_by(|a, b| a.2.total_cmp(&b.2))
            .expect("spending");
        assert_eq!(costliest.0, "2026-11-03");
        assert_eq!(
            NaiveDate::from_ymd_opt(2026, 11, 3)
                .expect("a real date")
                .weekday(),
            chrono::Weekday::Tue
        );
    }
}
