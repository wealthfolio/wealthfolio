//! Once a position enters the selected accounts, forwarding it must not
//! bring the original owner's gains back into the breakdown.
#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]

mod support;

use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use support::{Dec, Pipeline, Scenario};
use wealthfolio_portfolio_engine::model::{AccountId, PerformanceResult};
use wealthfolio_portfolio_engine::{measure_scope, MeasureProfile, Window};

fn chain() -> Scenario {
    let mut s: Scenario =
        serde_yaml::from_str(include_str!("fixtures/scenarios/edge/EDGE-TXF-25.yaml")).unwrap();
    // Ten shares bought at 100 enter B at 126, then move to C at 126.
    s.accounts
        .push(serde_yaml::from_str("{id: c, currency: USD}").unwrap());
    s.activities.extend(serde_yaml::from_str::<Vec<_>>(r#"
  - { id: send, account: acc-b, date: 2025-01-05T10:00:00Z, type: TRANSFER_OUT, asset: aapl, quantity: 10, source_group_id: onward }
  - { id: receive, account: c, date: 2025-01-05T10:01:00Z, type: TRANSFER_IN, asset: aapl, quantity: 10, source_group_id: onward }
"#).unwrap());
    s.quotes[2].close = Dec(dec!(126));
    s
}

fn read(s: &Scenario, accounts: &[&str], window: Window) -> PerformanceResult {
    let p = Pipeline::from_scenario(s);
    assert!(p.bundle.rejected_activities().is_empty());
    let lots = p.lots();
    let ids = accounts
        .iter()
        .copied()
        .map(AccountId::new)
        .collect::<Vec<_>>();
    let result = measure_scope(
        &p.measure_inputs(&lots),
        "selected",
        &ids,
        window,
        MeasureProfile::Full,
        false,
    )
    .unwrap();
    assert_eq!(result.attribution.residual, Decimal::ZERO);
    result
}

fn fx_chain() -> Scenario {
    let mut s = chain();
    s.policy.base_currency = "CAD".into();
    s.fx_rates = serde_yaml::from_str(
        r#"
  - { from: USD, to: CAD, day: 2025-01-02, rate: 1.4 }
  - { from: USD, to: CAD, day: 2025-01-03, rate: 1.5 }
"#,
    )
    .unwrap();
    s
}

#[test]
fn forwarding_into_base_currency_does_not_turn_prior_fx_into_price_gain() {
    let mut s = fx_chain();
    for currency in ["USD", "CAD"] {
        s.accounts[2].currency = currency.into();
        let r = read(&s, &["acc-b", "c"], Window::default());
        assert_eq!(r.amounts.gain, Some(dec!(0)));
        assert_eq!(
            (r.attribution.unrealized_pnl_change, r.attribution.fx_effect),
            (dec!(0), dec!(0)),
            "{currency}"
        );
    }
    // A later 6 USD price rise belongs to the ten remaining shares.
    s.quotes[2].close = Dec(dec!(132));
    let r = read(&s, &["acc-b", "c"], Window::default());
    assert_eq!(
        (r.attribution.unrealized_pnl_change, r.attribution.fx_effect),
        (dec!(90), dec!(0))
    );
}

// Moving through CAD must produce the same breakdown as a direct USD
// delivery. The USD account may have no valuation on the entry date.
#[test]
fn forwarding_out_of_base_preserves_the_entry_rate() {
    let mut s = fx_chain();
    s.accounts[1].currency = "CAD".into();
    let r = read(&s, &["acc-b", "c"], Window::default());
    assert_eq!(r.amounts.gain, Some(dec!(0)));
    assert_eq!(
        (r.attribution.unrealized_pnl_change, r.attribution.fx_effect),
        (dec!(0), dec!(0))
    );
}

#[test]
fn forwarding_through_base_is_neutral_for_the_units_forwarded() {
    for (close, rate) in [(dec!(126), dec!(1.5)), (dec!(132), dec!(1.6))] {
        let mut s = fx_chain();
        s.quotes[2].close = Dec(close);
        s.fx_rates.push(
            serde_yaml::from_str(&format!(
                "{{from: USD, to: CAD, day: 2025-01-06, rate: {rate}}}"
            ))
            .unwrap(),
        );
        let direct = read(&s, &["acc-b", "c"], Window::default());
        // 10 shares entered at USD 126 and FX 1.5. Only subsequent
        // changes in the underlying price and exchange rate belong here.
        let price = dec!(10) * (close - dec!(126)) * rate;
        let fx = dec!(1260) * (rate - dec!(1.5));
        assert_eq!(
            (
                direct.attribution.unrealized_pnl_change,
                direct.attribution.fx_effect
            ),
            (price, fx)
        );
        s.accounts[2].currency = "CAD".into();
        s.accounts
            .push(serde_yaml::from_str("{id: d, currency: USD}").unwrap());
        for units in [10, 5] {
            let mut routed = s.clone();
            routed.activities.extend(serde_yaml::from_str::<Vec<_>>(&format!(r#"
  - {{ id: out2, account: c, date: 2025-01-06T10:00:00Z, type: TRANSFER_OUT, asset: aapl, quantity: {units}, source_group_id: last }}
  - {{ id: in2, account: d, date: 2025-01-06T10:01:00Z, type: TRANSFER_IN, asset: aapl, quantity: {units}, source_group_id: last }}
"#)).unwrap());
            let r = read(&routed, &["acc-b", "c", "d"], Window::default());
            assert_eq!(r.amounts.gain, direct.amounts.gain);
            // The units left in CAD report their entire change as price.
            let forwarded_fx = fx * Decimal::from(units) / dec!(10);
            assert_eq!(
                (r.attribution.unrealized_pnl_change, r.attribution.fx_effect),
                (price + fx - forwarded_fx, forwarded_fx),
                "forwarded {units} at {rate}"
            );
        }
    }
}

#[test]
fn forwarded_units_cover_at_the_scopes_entry_value() {
    for (covered, price) in [(10, 126), (4, 130)] {
        let mut s = chain();
        s.activities.extend(serde_yaml::from_str::<Vec<_>>(&format!(r#"
  - {{ id: cash, account: c, type: DEPOSIT, date: 2025-01-03T08:00:00Z, amount: 500 }}
  - {{ id: short, account: c, type: SELL, subtype: POSITION_OPEN, date: 2025-01-03T09:00:00Z, asset: aapl, quantity: {covered}, unit_price: {price}, amount: {} }}
"#, covered * price)).unwrap());
        s.quotes[2].close = Dec(dec!(132));
        let r = read(&s, &["acc-b", "c"], Window::default());
        let held_gain = Decimal::from((10 - covered) * 6);
        let realized = Decimal::from(covered * (price - 126));
        assert_eq!(r.amounts.gain, Some(held_gain + realized));
        assert_eq!(
            (
                r.attribution.realized_pnl,
                r.attribution.unrealized_pnl_change
            ),
            (realized, held_gain),
            "covered {covered}"
        );
    }
}

#[test]
fn forwarding_keeps_the_receiving_fee_paid_inside_the_window() {
    let mut s = chain();
    s.activities[2].date = "2025-01-04T10:00:00Z".into();
    s.activities[3].date = "2025-01-04T10:01:00Z".into();
    s.activities[3].fee = Some(Dec(dec!(25)));
    let period = Window {
        start: Some("2025-01-03".parse().unwrap()),
        end: None,
    };
    let r = read(&s, &["acc-a", "acc-b", "c"], period);
    assert_eq!(r.amounts.gain, Some(dec!(-25)));
    assert_eq!(r.attribution.fees, dec!(25));
    assert_eq!(
        (
            r.attribution.realized_pnl,
            r.attribution.unrealized_pnl_change
        ),
        (dec!(0), dec!(0))
    );

    // A subsequent sale should still show the full gross gain.
    s.activities.push(serde_yaml::from_str(
        "{id: sale, account: c, type: SELL, date: 2025-01-06T10:00:00Z, asset: aapl, quantity: 4, unit_price: 130, amount: 520}"
    ).unwrap());
    let r = read(&s, &["acc-a", "acc-b", "c"], period);
    assert_eq!(r.amounts.gain, Some(dec!(-9)));
    assert_eq!(r.attribution.realized_pnl, dec!(120));
    assert_eq!(r.attribution.unrealized_pnl_change, dec!(-104));
    assert_eq!(r.attribution.fees, dec!(25));
}

#[test]
fn forwarding_with_no_quote_currency_converts_the_lot_gap() {
    let mut s = chain();
    s.policy.base_currency = "CAD".into();
    s.assets[0].quote_ccy.clear();
    for quote in &mut s.quotes {
        quote.currency = Some("USD".into());
    }
    s.accounts[2].currency = "EUR".into();
    s.activities[5].currency = Some("EUR".into());
    s.fx_rates = serde_yaml::from_str(
        r#"
  - { from: USD, to: CAD, day: 2025-01-02, rate: 1.5 }
  - { from: EUR, to: CAD, day: 2025-01-02, rate: 2 }
"#,
    )
    .unwrap();
    // USD 260 of pre-entry movement is EUR 195 on the forwarded lot.
    let r = read(&s, &["acc-b", "c"], Window::default());
    assert_eq!(r.amounts.gain, Some(dec!(0)));
    assert_eq!(
        (r.attribution.unrealized_pnl_change, r.attribution.fx_effect),
        (dec!(0), dec!(0))
    );
}
