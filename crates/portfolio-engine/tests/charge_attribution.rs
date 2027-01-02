//! A fee or a tax on a row changes the gain by what it cost, and the
//! breakdown explains that gain in full: one table over the row types that
//! take a charge, in transactions accounts in the base currency, in each
//! scope that reads the row. Prices are flat, so a charge is the only thing
//! that moves the gain.
#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]

mod support;

use rust_decimal::Decimal;
use support::*;
use wealthfolio_portfolio_engine::model::AccountId;
use wealthfolio_portfolio_engine::{measure_scope, MeasureProfile, Window};

const EXTERNAL: &str = "metadata: { flow: { is_external: true } }";
const A: &[&str] = &["a"];
const B: &[&str] = &["b"];
const BOTH: &[&str] = &["a", "b"];

struct Case {
    name: String,
    rows: Vec<String>,
    /// The accounts read together, and the gain they report.
    scopes: Vec<(&'static [&'static str], i64)>,
}

/// Account `a` holds 10 units each of `q` (quoted throughout), `u` (never
/// quoted) and `v` (first quoted after the rows under test), bought at 100.
fn scenario(rows: &[String]) -> Scenario {
    let mut yaml = String::from(
        r#"
id: INLINE-CHARGE-ATTRIBUTION
policy: { base_currency: USD, timezone: UTC, as_of: 2025-01-10 }
accounts:
  - { id: a, currency: USD }
  - { id: b, currency: USD }
assets:
  - { id: q, quote_ccy: USD }
  - { id: u, quote_ccy: USD }
  - { id: v, quote_ccy: USD }
activities:
  - { id: dep-a, account: a, type: DEPOSIT, date: 2025-01-02T09:00:00Z, amount: 10000 }
  - { id: dep-b, account: b, type: DEPOSIT, date: 2025-01-02T09:00:00Z, amount: 1000 }
  - { id: buy-q, account: a, type: BUY, date: 2025-01-03T09:00:00Z, asset: q, quantity: 10, unit_price: 100, amount: 1000 }
  - { id: buy-u, account: a, type: BUY, date: 2025-01-03T09:10:00Z, asset: u, quantity: 10, unit_price: 100, amount: 1000 }
  - { id: buy-v, account: a, type: BUY, date: 2025-01-03T09:20:00Z, asset: v, quantity: 10, unit_price: 100, amount: 1000 }
"#,
    );
    for (i, row) in rows.iter().enumerate() {
        yaml.push_str(&format!("  - {{ id: x{i}, {row} }}\n"));
    }
    yaml.push_str(
        r#"quotes:
  - { asset: q, day: 2025-01-02, close: 100 }
  - { asset: q, day: 2025-01-10, close: 100 }
  - { asset: v, day: 2025-01-08, close: 100 }
  - { asset: v, day: 2025-01-10, close: 100 }
"#,
    );
    serde_yaml::from_str(&yaml).expect("scenario")
}

fn cases() -> Vec<Case> {
    let out_at = "date: 2025-01-06T10:00:00Z";
    let in_at = "date: 2025-01-06T11:00:00Z";
    let mut cases = Vec::new();

    // One row in account `a`.
    let mut one = |name: &str, row: &str, gain: i64| {
        cases.push(Case {
            name: name.to_string(),
            rows: vec![format!("account: a, {out_at}, {row}")],
            scopes: vec![(A, gain)],
        });
    };
    for (kind, amount) in [
        ("DEPOSIT", 95),
        ("WITHDRAWAL", 105),
        ("CREDIT, subtype: BONUS", 95),
    ] {
        one(
            &format!("{kind} fee"),
            &format!("type: {kind}, amount: {amount}, fee: 5"),
            -5,
        );
        one(
            &format!("{kind} tax"),
            &format!("type: {kind}, amount: {amount}, tax: 5"),
            -5,
        );
    }
    one(
        "DEPOSIT fee and tax",
        "type: DEPOSIT, amount: 90, fee: 5, tax: 5",
        -10,
    );
    one(
        "WITHDRAWAL fee and tax",
        "type: WITHDRAWAL, amount: 110, fee: 5, tax: 5",
        -10,
    );
    for (kind, amount) in [("TRANSFER_IN", 95), ("TRANSFER_OUT", 105)] {
        for charge in ["fee", "tax"] {
            one(
                &format!("cash {kind} {charge}"),
                &format!("type: {kind}, amount: {amount}, {charge}: 5, {EXTERNAL}"),
                -5,
            );
        }
    }
    // Income is gross: 100 earned, 5 charged.
    for head in [
        "type: CREDIT, subtype: REBATE",
        "type: INTEREST",
        "type: DIVIDEND, asset: q",
        "type: DIVIDEND, subtype: DRIP, asset: q, quantity: 0.95, unit_price: 100",
        "type: DIVIDEND, subtype: DIVIDEND_IN_KIND, asset: q, quantity: 0.95, unit_price: 100",
        "type: INTEREST, subtype: STAKING_REWARD, asset: q, quantity: 0.95, unit_price: 100",
    ] {
        for charge in ["fee", "tax"] {
            one(
                &format!("{head} {charge}"),
                &format!("{head}, amount: 95, {charge}: 5"),
                95,
            );
        }
    }
    one("FEE row", "type: FEE, amount: 5", -5);
    one("TAX row", "type: TAX, amount: 5", -5);
    for (kind, amount) in [("BUY", 105), ("SELL", 95)] {
        for charge in ["fee", "tax"] {
            one(
                &format!("{kind} {charge}"),
                &format!(
                    "type: {kind}, asset: q, quantity: 1, unit_price: 100, amount: {amount}, {charge}: 5"
                ),
                -5,
            );
        }
    }

    // Shares across the portfolio boundary. A transfer books no tax. A fee on
    // the way out is always a cash charge. On the way in it is a cash charge
    // against a quote, and otherwise part of the cost of the lots it opens:
    // no loss while they stand at cost (`u`), a price loss once quoted (`v`).
    for asset in ["q", "u", "v"] {
        let leg = format!("asset: {asset}, quantity: 2, unit_price: 100");
        one(
            &format!("share TRANSFER_OUT fee [{asset}]"),
            &format!("type: TRANSFER_OUT, {leg}, fee: 5, {EXTERNAL}"),
            -5,
        );
        one(
            &format!("share TRANSFER_OUT fee, all units [{asset}]"),
            &format!(
                "type: TRANSFER_OUT, asset: {asset}, quantity: 10, unit_price: 100, fee: 5, {EXTERNAL}"
            ),
            -5,
        );
        one(
            &format!("share TRANSFER_OUT fee, no unit price [{asset}]"),
            &format!("type: TRANSFER_OUT, asset: {asset}, quantity: 2, fee: 5, {EXTERNAL}"),
            -5,
        );
        one(
            &format!("share TRANSFER_IN fee [{asset}]"),
            &format!("type: TRANSFER_IN, {leg}, fee: 5, {EXTERNAL}"),
            if asset == "u" { 0 } else { -5 },
        );
        for kind in ["TRANSFER_OUT", "TRANSFER_IN"] {
            one(
                &format!("share {kind} tax [{asset}]"),
                &format!("type: {kind}, {leg}, tax: 5, {EXTERNAL}"),
                0,
            );
        }
    }
    // Account `b` holds no `q`: nothing moves, and the fee is still paid.
    cases.push(Case {
        name: "share TRANSFER_OUT fee, units not held".to_string(),
        rows: vec![format!(
            "account: b, {out_at}, type: TRANSFER_OUT, asset: q, quantity: 2, unit_price: 100, fee: 5, {EXTERNAL}"
        )],
        scopes: vec![(B, -5), (BOTH, -5)],
    });

    // A pair from `a` to `b`, read from each side and together.
    let mut pair = |name: &str, out_row: &str, in_row: &str, a: i64, b: i64| {
        cases.push(Case {
            name: name.to_string(),
            rows: vec![
                format!("account: a, {out_at}, type: TRANSFER_OUT, source_group_id: g, {out_row}"),
                format!("account: b, {in_at}, type: TRANSFER_IN, source_group_id: g, {in_row}"),
            ],
            scopes: vec![(A, a), (B, b), (BOTH, a + b)],
        });
    };
    pair(
        "cash pair, tax out",
        "amount: 105, tax: 5",
        "amount: 100",
        -5,
        0,
    );
    pair(
        "cash pair, tax in",
        "amount: 100",
        "amount: 95, tax: 5",
        0,
        -5,
    );
    for asset in ["q", "u", "v"] {
        let leg = format!("asset: {asset}, quantity: 2, unit_price: 100");
        let charged = format!("{leg}, fee: 5");
        pair(
            &format!("share pair, fee out [{asset}]"),
            &charged,
            &leg,
            -5,
            0,
        );
        pair(
            &format!("share pair, fee in [{asset}]"),
            &leg,
            &charged,
            0,
            if asset == "u" { 0 } else { -5 },
        );
        pair(
            &format!("share pair, tax out [{asset}]"),
            &format!("{leg}, tax: 5"),
            &leg,
            0,
            0,
        );
    }
    cases
}

#[test]
fn every_charge_moves_the_gain_and_the_breakdown_alike() {
    let mut failures = Vec::new();
    for case in cases() {
        let pipeline = Pipeline::from_scenario(&scenario(&case.rows));
        assert!(
            pipeline.bundle.rejected_activities().is_empty(),
            "{}",
            case.name
        );
        let lots = pipeline.lots();
        for (scope, gain) in case.scopes {
            let accounts: Vec<_> = scope.iter().copied().map(AccountId::new).collect();
            let result = measure_scope(
                &pipeline.measure_inputs(&lots),
                "portfolio",
                &accounts,
                Window::default(),
                MeasureProfile::Full,
                false,
            )
            .expect("measured");
            let explained = result.attribution.pnl();
            if result.amounts.gain != Some(Decimal::from(gain)) || explained != Decimal::from(gain)
            {
                failures.push(format!(
                    "{} [{}]: expected {gain}, gain {:?}, breakdown {explained} (fees {}, taxes {})",
                    case.name,
                    scope.join("+"),
                    result.amounts.gain,
                    result.attribution.fees,
                    result.attribution.taxes,
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
