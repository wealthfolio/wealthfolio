//! An option expiry books only against an option contract: one that names a
//! stock must never dispose of its shares. An exercise or assignment closes the
//! contract the same way.
#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]

mod support;

use rust_decimal::Decimal;
use support::{Pipeline, Scenario};
use wealthfolio_portfolio_engine::model::{AccountId, AssetId};
use wealthfolio_portfolio_engine::{ActivityReason, DiagnosticCode};

fn quantity(pipeline: &Pipeline, asset: &str) -> Option<Decimal> {
    pipeline.bundle.final_state.accounts[&AccountId::new("acc-1")]
        .positions
        .get(&AssetId::new(asset))
        .map(|position| position.quantity)
}

#[test]
fn an_exercise_or_assignment_without_cash_closes_the_contract() {
    // Brokers book the contract on its own row, signed by side, and the shares
    // as a trade at the strike.
    let scenario: Scenario = serde_yaml::from_str(
        r#"
id: OPTION-EXERCISE
policy: { base_currency: USD, timezone: UTC, as_of: 2025-01-22 }
accounts:
  - { id: acc-1, currency: USD }
assets:
  - { id: stock, quote_ccy: USD, instrument_type: EQUITY }
  - { id: long-call, quote_ccy: USD, instrument_type: OPTION, contract_multiplier: 100 }
  - { id: short-put, quote_ccy: USD, instrument_type: OPTION, contract_multiplier: 100 }
  - { id: index-put, quote_ccy: USD, instrument_type: OPTION, contract_multiplier: 100 }
activities:
  - { id: dep, account: acc-1, type: DEPOSIT, date: 2025-01-02T10:00:00Z, amount: 50000 }
  - { id: buy-call, account: acc-1, type: BUY, date: 2025-01-03T10:00:00Z, asset: long-call, quantity: 1, unit_price: 5, amount: 500 }
  - { id: sell-put, account: acc-1, type: SELL, date: 2025-01-03T11:00:00Z, asset: short-put, quantity: 2, unit_price: 3, amount: 600 }
  - { id: buy-index, account: acc-1, type: BUY, date: 2025-01-03T12:00:00Z, asset: index-put, quantity: 1, unit_price: 10, amount: 1000 }
  - { id: exercise, account: acc-1, type: ADJUSTMENT, subtype: OPTION_EXERCISE, date: 2025-01-21T05:00:00Z, asset: long-call, quantity: -1, unit_price: 0, amount: 0 }
  - { id: exercise-shares, account: acc-1, type: BUY, date: 2025-01-21T05:00:00Z, asset: stock, quantity: 100, unit_price: 50, amount: 5000 }
  - { id: assignment, account: acc-1, type: ADJUSTMENT, subtype: OPTION_ASSIGNMENT, date: 2025-01-21T05:00:00Z, asset: short-put, quantity: 2, unit_price: 0, amount: 0 }
  - { id: assignment-shares, account: acc-1, type: BUY, subtype: OPTION_ASSIGNMENT, date: 2025-01-21T05:00:00Z, asset: stock, quantity: 200, unit_price: 40, amount: 8000 }
  - { id: cash-settled, account: acc-1, type: ADJUSTMENT, subtype: OPTION_EXERCISE, date: 2025-01-21T05:00:00Z, asset: index-put, quantity: -1, unit_price: 90, amount: 9000 }
"#,
    )
    .unwrap();
    let pipeline = Pipeline::from_scenario(&scenario);

    for contract in ["long-call", "short-put"] {
        assert!(
            quantity(&pipeline, contract).is_none_or(|q| q.is_zero()),
            "{contract} still open"
        );
    }
    assert_eq!(quantity(&pipeline, "stock"), Some(Decimal::from(300)));

    // A row that carries cash is not booked: closing the contract at zero
    // would record a gain without the cash that settled it.
    assert_eq!(quantity(&pipeline, "index-put"), Some(Decimal::ONE));
}

#[test]
fn an_expiry_naming_a_stock_is_rejected_and_keeps_the_shares() {
    // A broker sent the expiry with only the underlying ticker: it names the
    // stock the account also holds, with the contract count as quantity.
    let scenario: Scenario = serde_yaml::from_str(
        r#"
id: OPTION-EXPIRY-STOCK
policy: { base_currency: USD, timezone: UTC, as_of: 2025-01-20 }
accounts:
  - { id: acc-1, currency: USD }
assets:
  - { id: btg, quote_ccy: USD, instrument_type: EQUITY }
  - { id: btg-call, quote_ccy: USD, instrument_type: OPTION }
  - { id: legacy, quote_ccy: USD, instrument_type: NONE }
activities:
  - { id: dep, account: acc-1, type: DEPOSIT, date: 2025-01-02T10:00:00Z, amount: 10000 }
  - { id: buy-stock, account: acc-1, type: BUY, date: 2025-01-03T10:00:00Z, asset: btg, quantity: 100, unit_price: 4, amount: 400 }
  - { id: buy-call, account: acc-1, type: BUY, date: 2025-01-03T11:00:00Z, asset: btg-call, quantity: 99, unit_price: 0.03, amount: 297 }
  - { id: buy-legacy, account: acc-1, type: BUY, date: 2025-01-03T12:00:00Z, asset: legacy, quantity: 2, unit_price: 1, amount: 2 }
  - { id: exp-stock, account: acc-1, type: ADJUSTMENT, subtype: OPTION_EXPIRY, date: 2025-01-17T21:30:00Z, asset: btg, quantity: 99 }
  - { id: exp-call, account: acc-1, type: ADJUSTMENT, subtype: OPTION_EXPIRY, date: 2025-01-17T21:31:00Z, asset: btg-call, quantity: 99 }
  - { id: exp-legacy, account: acc-1, type: ADJUSTMENT, subtype: OPTION_EXPIRY, date: 2025-01-17T21:32:00Z, asset: legacy, quantity: 2 }
"#,
    )
    .unwrap();
    let pipeline = Pipeline::from_scenario(&scenario);

    let rejection = pipeline
        .bundle
        .diagnostics
        .iter()
        .find(|d| d.source == "exp-stock")
        .unwrap_or_else(|| panic!("exp-stock not reported: {:?}", pipeline.bundle.diagnostics));
    assert_eq!(rejection.code, DiagnosticCode::ActivityRejected);
    assert_eq!(
        rejection.reason,
        Some(ActivityReason::OptionExpiryNotOption {
            asset: "btg".into()
        })
    );
    assert_eq!(quantity(&pipeline, "btg"), Some(Decimal::from(100)));

    // The contract and an untyped (legacy) asset still expire.
    assert!(quantity(&pipeline, "btg-call").is_none_or(|q| q.is_zero()));
    assert!(quantity(&pipeline, "legacy").is_none_or(|q| q.is_zero()));
    for id in ["exp-call", "exp-legacy"] {
        assert!(
            !pipeline.bundle.diagnostics.iter().any(|d| d.source == id),
            "{id} reported: {:?}",
            pipeline.bundle.diagnostics
        );
    }
}

#[test]
fn a_contract_held_a_week_past_its_expiration_is_worth_nothing() {
    // The expiry was never recorded: the account still holds the contracts,
    // and their last quote is from before they expired.
    let scenario: Scenario = serde_yaml::from_str(
        r#"
id: OPTION-HELD-PAST-EXPIRATION
policy: { base_currency: USD, timezone: UTC, as_of: 2025-01-27 }
accounts:
  - { id: acc-1, currency: USD }
assets:
  - { id: btg-call, quote_ccy: USD, instrument_type: OPTION, option_expiration: 2025-01-17 }
activities:
  - { id: dep, account: acc-1, type: DEPOSIT, date: 2025-01-02T10:00:00Z, amount: 1000 }
  - { id: buy-call, account: acc-1, type: BUY, date: 2025-01-03T11:00:00Z, asset: btg-call, quantity: 2, unit_price: 3, amount: 600 }
quotes:
  - { asset: btg-call, day: 2025-01-10, close: 4 }
"#,
    )
    .unwrap();
    let pipeline = Pipeline::from_scenario(&scenario);

    assert_eq!(quantity(&pipeline, "btg-call"), Some(Decimal::from(2)));
    let investment = |day: &str| {
        pipeline.series[&AccountId::new("acc-1")]
            .days
            .iter()
            .find(|valuation| valuation.date.to_string() == day)
            .map(|valuation| valuation.investment_market_value)
    };
    assert_eq!(investment("2025-01-17"), Some(Decimal::from(800)));
    assert_eq!(investment("2025-01-24"), Some(Decimal::from(800)));
    assert_eq!(investment("2025-01-25"), Some(Decimal::ZERO));
    assert_eq!(investment("2025-01-27"), Some(Decimal::ZERO));
}

#[test]
fn an_exercise_booked_after_the_weekend_leaves_no_dip() {
    // The call expires in the money on a Friday, worth 30 a share, and the
    // broker books its exercise on Tuesday.
    let scenario: Scenario = serde_yaml::from_str(
        r#"
id: OPTION-EXERCISED-LATE
policy: { base_currency: USD, timezone: UTC, as_of: 2025-01-22 }
accounts:
  - { id: acc-1, currency: USD }
assets:
  - { id: stock, quote_ccy: USD, instrument_type: EQUITY }
  - { id: call, quote_ccy: USD, instrument_type: OPTION, option_expiration: 2025-01-17 }
activities:
  - { id: dep, account: acc-1, type: DEPOSIT, date: 2025-01-02T10:00:00Z, amount: 20000 }
  - { id: buy-call, account: acc-1, type: BUY, date: 2025-01-03T10:00:00Z, asset: call, quantity: 1, unit_price: 5, amount: 500 }
  - { id: exercise, account: acc-1, type: ADJUSTMENT, subtype: OPTION_EXERCISE, date: 2025-01-21T05:00:00Z, asset: call, quantity: -1, amount: 0 }
  - { id: shares, account: acc-1, type: BUY, date: 2025-01-21T05:00:00Z, asset: stock, quantity: 100, unit_price: 120, amount: 12000 }
quotes:
  - { asset: call, day: 2025-01-17, close: 30 }
  - { asset: stock, day: 2025-01-17, close: 150 }
"#,
    )
    .unwrap();
    let pipeline = Pipeline::from_scenario(&scenario);

    let totals: Vec<_> = pipeline.series[&AccountId::new("acc-1")]
        .days
        .iter()
        .filter(|valuation| valuation.date.to_string().as_str() >= "2025-01-17")
        .map(|valuation| valuation.total_value)
        .collect();
    assert_eq!(totals, vec![Decimal::from(22500); 6]);
}
