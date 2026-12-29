//! A linked transfer whose legs do not post together (rules R2.6, #3042). The
//! pending leg books nothing, and still confirms where the posted leg's money
//! came from or went.
#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]

mod support;

use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use support::*;
use wealthfolio_portfolio_engine::model::{AccountId, PerformanceResult, QualityNote};
use wealthfolio_portfolio_engine::{measure_scope, MeasureProfile, Window};

/// The accounts the default All Portfolio scope measures: not the card.
const PORTFOLIO: [&str; 2] = ["reserve", "wallet"];

/// One transfer row: id, account, type, status, and what differs from a
/// linked 75 USD cash leg.
type Leg<'a> = (&'a str, &'a str, &'a str, &'a str, &'a str);

/// 5000 USD in Reserve since June 1, a share bought at 50 in Broker, and `legs`
/// on June 9, all in one group. The share is quoted at 80 from that day.
fn pipeline(legs: &[Leg<'_>]) -> Pipeline {
    let mut yaml = String::from(
        r#"
id: PENDING-TRANSFER
policy: { base_currency: USD, timezone: UTC, as_of: 2025-06-19 }
accounts:
  - { id: reserve, currency: USD, account_type: CASH }
  - { id: wallet, currency: USD, account_type: CASH }
  - { id: card, currency: USD, account_type: CREDIT_CARD }
  - { id: broker, currency: USD }
assets:
  - { id: aapl, quote_ccy: USD }
  - { id: msft, quote_ccy: USD }
activities:
  - { id: dep, account: reserve, type: DEPOSIT, date: 2025-06-01T08:00:00Z, amount: 5000 }
  - { id: dep-broker, account: broker, type: DEPOSIT, date: 2025-06-01T09:00:00Z, amount: 50 }
  - { id: buy, account: broker, type: BUY, date: 2025-06-02T08:00:00Z, asset: aapl, quantity: 1, unit_price: 50, amount: 50 }
"#,
    );
    for (id, account, kind, status, rest) in legs {
        let rest = if rest.is_empty() { "amount: 75" } else { rest };
        yaml.push_str(&format!(
            "  - {{ id: {id}, account: {account}, type: {kind}, status: {status}, \
             date: 2025-06-09T08:00:00Z, source_group_id: a, \
             metadata: {{ flow: {{ is_external: false }} }}, {rest} }}\n"
        ));
    }
    yaml.push_str(
        "quotes:\n  - { asset: aapl, day: 2025-06-02, close: 50 }\n  \
         - { asset: aapl, day: 2025-06-09, close: 80 }\n",
    );
    Pipeline::from_scenario(&serde_yaml::from_str::<Scenario>(&yaml).unwrap())
}

fn measure(legs: &[Leg<'_>], scope: &[&str]) -> PerformanceResult {
    let p = pipeline(legs);
    let lots = p.lots();
    measure_scope(
        &p.measure_inputs(&lots),
        "portfolio",
        &scope
            .iter()
            .copied()
            .map(AccountId::new)
            .collect::<Vec<_>>(),
        Window {
            start: Some("2025-06-05".parse().unwrap()),
            end: Some("2025-06-19".parse().unwrap()),
        },
        MeasureProfile::Full,
        true,
    )
    .unwrap()
}

/// Both returns are 0% on all 15 days, with this money in, out and at the end.
fn assert_no_gain(
    case: &str,
    result: &PerformanceResult,
    [money_in, money_out, end]: [Decimal; 3],
) {
    for view in [&result.returns.twr, &result.returns.money_weighted] {
        assert_eq!(view.unavailable_reason, None, "{case}");
        assert_eq!(view.period, Some(Decimal::ZERO), "{case}");
        assert_eq!(view.series.len(), 15, "{case}");
    }
    assert_eq!(result.amounts.money_in, Some(money_in), "{case}");
    assert_eq!(result.amounts.money_out, Some(money_out), "{case}");
    assert_eq!(result.amounts.gain, Some(Decimal::ZERO), "{case}");
    assert_eq!(result.amounts.end_value, Some(end), "{case}");
    assert!(result.unclassified_transfers.is_empty(), "{case}");
}

fn assert_unknown_flow(case: &str, result: &PerformanceResult) {
    let date = "2025-06-09".parse().unwrap();
    assert_eq!(
        result.returns.twr.unavailable_reason,
        Some(QualityNote::TwrUnknownFlow { date }),
        "{case}"
    );
    assert_eq!(
        result.returns.money_weighted.unavailable_reason,
        Some(QualityNote::MoneyWeightedUnknownFlow),
        "{case}"
    );
    assert!(!result.unclassified_transfers.is_empty(), "{case}");
}

#[test]
fn a_transfer_with_an_account_outside_the_scope_counts_once_its_scoped_leg_posts() {
    let none = Decimal::ZERO;
    let received = [dec!(75), none, dec!(5075)];
    let sent = [none, dec!(75), dec!(4925)];
    let nothing = [none, none, dec!(5000)];
    for (card, scoped, from_card, to_card) in [
        ("PENDING", "POSTED", received, sent),
        ("POSTED", "POSTED", received, sent),
        ("POSTED", "PENDING", nothing, nothing),
        ("PENDING", "PENDING", nothing, nothing),
    ] {
        let case = format!("card {card}, scoped {scoped}");
        let result = measure(
            &[
                ("out", "card", "TRANSFER_OUT", card, ""),
                ("in", "wallet", "TRANSFER_IN", scoped, ""),
            ],
            &PORTFOLIO,
        );
        assert_no_gain(&format!("from card: {case}"), &result, from_card);
        let result = measure(
            &[
                ("out", "reserve", "TRANSFER_OUT", scoped, ""),
                ("in", "card", "TRANSFER_IN", card, ""),
            ],
            &PORTFOLIO,
        );
        assert_no_gain(&format!("to card: {case}"), &result, to_card);
    }
}

/// With both accounts measured, the posted leg counts as money in or out until
/// the other one posts; then the two cancel. No step shows a gain or a loss.
#[test]
fn a_transfer_inside_the_scope_counts_its_posted_leg_until_both_have_posted() {
    let none = Decimal::ZERO;
    for (sent, received, amounts) in [
        ("PENDING", "PENDING", [none, none, dec!(5000)]),
        ("PENDING", "POSTED", [dec!(75), none, dec!(5075)]),
        ("POSTED", "PENDING", [none, dec!(75), dec!(4925)]),
        ("POSTED", "POSTED", [none, none, dec!(5000)]),
    ] {
        let result = measure(
            &[
                ("out", "reserve", "TRANSFER_OUT", sent, ""),
                ("in", "wallet", "TRANSFER_IN", received, ""),
            ],
            &PORTFOLIO,
        );
        assert_no_gain(
            &format!("sent {sent}, received {received}"),
            &result,
            amounts,
        );
    }
}

#[test]
fn a_pending_leg_stays_out_of_its_account() {
    let legs = |card| {
        pipeline(&[
            ("out", "card", "TRANSFER_OUT", card, ""),
            ("in", "wallet", "TRANSFER_IN", "POSTED", ""),
        ])
    };
    let card = AccountId::new("card");
    let cash = |p: &Pipeline| {
        p.series
            .get(&card)
            .and_then(|series| series.days.last())
            .map_or(Decimal::ZERO, |day| day.cash_balance)
    };
    assert_eq!(cash(&legs("PENDING")), Decimal::ZERO);
    assert_eq!(cash(&legs("POSTED")), dec!(-75));
}

/// The share arrives at its market price either way. Until the sender posts,
/// the wallet books it at the transfer's own price; then it takes the sender's
/// lot at its cost.
#[test]
fn a_share_whose_sending_leg_is_pending_moves_no_lot() {
    let shares = "asset: aapl, quantity: 1, unit_price: 75";
    for (sender, cost, sender_holds) in [("PENDING", dec!(75), true), ("POSTED", dec!(50), false)] {
        let legs = [
            ("out", "broker", "TRANSFER_OUT", sender, shares),
            ("in", "wallet", "TRANSFER_IN", "POSTED", shares),
        ];
        assert_no_gain(
            sender,
            &measure(&legs, &PORTFOLIO),
            [dec!(80), Decimal::ZERO, dec!(5080)],
        );

        let p = pipeline(&legs);
        let open_costs = |account: &str| -> Vec<Decimal> {
            p.lots()
                .iter()
                .filter(|lot| lot.account.as_str() == account && !lot.remaining_quantity.is_zero())
                .map(|lot| lot.remaining_cost_basis)
                .collect()
        };
        assert_eq!(open_costs("wallet"), [cost], "{sender}");
        assert_eq!(!open_costs("broker").is_empty(), sender_holds, "{sender}");
        let contributed = p.series[&AccountId::new("wallet")]
            .days
            .last()
            .map(|day| day.net_contribution);
        assert_eq!(contributed, Some(cost), "{sender}");
    }
}

#[test]
fn without_one_valid_pending_counterpart_the_flow_stays_unknown() {
    let posted_in = ("in", "wallet", "TRANSFER_IN", "POSTED", "");
    let shares = "asset: aapl, quantity: 1, unit_price: 75";
    for (case, legs) in [
        ("missing", vec![posted_in]),
        (
            "voided",
            vec![posted_in, ("out", "card", "TRANSFER_OUT", "VOID", "")],
        ),
        (
            "draft",
            vec![posted_in, ("out", "card", "TRANSFER_OUT", "DRAFT", "")],
        ),
        (
            "two candidates",
            vec![
                posted_in,
                ("out", "card", "TRANSFER_OUT", "PENDING", ""),
                ("out-2", "reserve", "TRANSFER_OUT", "PENDING", ""),
            ],
        ),
        (
            "same direction",
            vec![posted_in, ("in-2", "card", "TRANSFER_IN", "PENDING", "")],
        ),
        (
            "same account",
            vec![posted_in, ("out", "wallet", "TRANSFER_OUT", "PENDING", "")],
        ),
        (
            "cash against shares",
            vec![
                posted_in,
                ("out", "card", "TRANSFER_OUT", "PENDING", shares),
            ],
        ),
        (
            "different shares",
            vec![
                ("in", "wallet", "TRANSFER_IN", "POSTED", shares),
                (
                    "out",
                    "card",
                    "TRANSFER_OUT",
                    "PENDING",
                    "asset: msft, quantity: 1, unit_price: 75",
                ),
            ],
        ),
    ] {
        assert_unknown_flow(case, &measure(&legs, &PORTFOLIO));
    }
}

#[test]
fn a_voided_pending_leg_does_not_block_its_replacement() {
    let result = measure(
        &[
            ("in", "wallet", "TRANSFER_IN", "POSTED", ""),
            ("old", "card", "TRANSFER_OUT", "VOID", ""),
            ("out", "card", "TRANSFER_OUT", "PENDING", ""),
        ],
        &PORTFOLIO,
    );
    assert_no_gain("replaced", &result, [dec!(75), Decimal::ZERO, dec!(5075)]);
}
