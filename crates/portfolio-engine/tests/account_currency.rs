//! The same account in two portfolios must report the same native return.
#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]
mod support;

use rust_decimal_macros::dec;
use support::{Pipeline, Scenario};
use wealthfolio_portfolio_engine::{measure_account, model::*, MeasureProfile, Window};

fn result(p: &Pipeline, id: &str) -> PerformanceResult {
    let lots = p.lots();
    measure_account(
        &p.measure_inputs(&lots),
        &AccountId::new(id),
        Window::default(),
        MeasureProfile::Full,
        true,
    )
    .unwrap()
}

fn transfer() -> Scenario {
    serde_yaml::from_str(r#"
id: NATIVE-TRANSFER
policy: {base_currency: CAD, as_of: 2026-01-04}
accounts:
  - {id: source, currency: CAD}
  - {id: receiver, currency: USD}
assets: [{id: relay, quote_ccy: USD}]
activities:
  - {id: buy, account: source, type: BUY, asset: relay, date: 2026-01-01T10:00:00Z, currency: USD, quantity: 10, unit_price: 100, amount: 1000}
  - {id: send, account: source, type: TRANSFER_OUT, asset: relay, date: 2026-01-02T10:00:00Z, currency: USD, quantity: 10, unit_price: 100, source_group_id: pair}
  - {id: receive, account: receiver, type: TRANSFER_IN, asset: relay, date: 2026-01-02T11:00:00Z, currency: USD, quantity: 10, unit_price: 100, source_group_id: pair}
quotes:
  - {asset: relay, day: 2026-01-01, close: 100}
  - {asset: relay, day: 2026-01-02, close: 126}
  - {asset: relay, day: 2026-01-04, close: 132}
fx_rates:
  - {from: USD, to: CAD, day: 2026-01-01, rate: 1.25}
  - {from: USD, to: CAD, day: 2026-01-04, rate: 1.30}
"#).unwrap()
}

#[test]
fn receiver_reports_only_post_delivery_movement_in_its_own_currency() {
    let mut s = transfer();
    let portfolio = Pipeline::from_scenario(&s);
    assert_eq!(
        result(&portfolio, "receiver").summary.amount,
        Some(dec!(141))
    );
    let native = in_account_currency(&portfolio, "receiver");
    s.policy.base_currency = "USD".into();
    let reference = result(&Pipeline::from_scenario(&s), "receiver");
    assert_eq!(reference.summary.amount, Some(dec!(60)));
    assert_eq!(native.summary.amount, reference.summary.amount);
    assert_eq!(native.attribution.contributions, dec!(1260));
    assert_eq!(native.returns.twr.period, Some(dec!(0.04761905)));
    assert_eq!(native, reference);
}

#[test]
fn a_missing_portfolio_rate_does_not_hide_a_local_deposit() {
    let s: Scenario = serde_yaml::from_str(
        r#"
id: NATIVE-NO-FX
policy: {base_currency: CAD, as_of: 2026-01-04}
accounts: [{id: acc, currency: USD}]
activities:
  - {id: dep, account: acc, type: DEPOSIT, date: 2026-01-01T10:00:00Z, currency: USD, amount: 100}
  - {id: more, account: acc, type: DEPOSIT, date: 2026-01-03T10:00:00Z, currency: USD, amount: 50}
"#,
    )
    .unwrap();
    let portfolio = Pipeline::from_scenario(&s);
    let native = in_account_currency(&portfolio, "acc");
    assert_eq!(native.summary.amount, Some(dec!(0)));
    assert_eq!(native.attribution.contributions, dec!(150));
}

fn in_account_currency(p: &Pipeline, account: &str) -> PerformanceResult {
    use wealthfolio_portfolio_engine::{
        lot_records, measure_inputs, value_window, AccountCurrency, ValueInputs,
    };
    let id = AccountId::new(account);
    let groups = AccountCurrency::groups(p.facts(), &[id.clone()].into());
    let group = &groups[0];
    let r = group.resolved(p.ledger(), p.surfaces(), p.range());
    let bundle = group
        .project(p.ledger(), p.surfaces(), None, p.range())
        .unwrap();
    let lots = lot_records(&bundle, r.facts, &r.fx());
    let series = value_window(
        &ValueInputs {
            resolved: r,
            bundle: &bundle,
            lots: Some(&lots),
        },
        &Default::default(),
        Some(group.accounts()),
    );
    let inputs = measure_inputs(
        &r,
        &series,
        &lots,
        &bundle.disposals,
        &bundle.rejected_activities(),
        MeasureProfile::Full,
    );
    measure_account(&inputs, &id, Window::default(), MeasureProfile::Full, true).unwrap()
}

#[test]
fn holdings_ignore_costs_from_the_old_reporting_currency() {
    let s: Scenario = serde_yaml::from_str(r#"
id: NATIVE-HOLDINGS
policy: {base_currency: CAD, as_of: 2026-01-04}
accounts: [{id: acc, currency: USD, tracking_mode: HOLDINGS}]
assets: [{id: stock, quote_ccy: EUR}]
activities:
  - {id: start, account: acc, type: DEPOSIT, date: 2026-01-01T10:00:00Z, currency: USD, amount: 100}
observed_snapshots:
  - {account: acc, date: 2026-01-01, positions: [{asset: stock, quantity: 1, average_cost: 100, currency: EUR}]}
quotes: [{asset: stock, day: 2026-01-01, close: 110, currency: EUR}]
fx_rates:
  - {from: EUR, to: USD, day: 2026-01-01, rate: 1.2}
  - {from: USD, to: CAD, day: 2026-01-01, rate: 1.3}
"#).unwrap();
    let mut raw = s.raw_facts();
    let position = &mut raw.observed_snapshots[0].positions[0];
    position.cost_basis_account = Some(dec!(115));
    position.cost_basis_base = Some(dec!(140));
    let p = Pipeline::run(raw).unwrap();
    assert_eq!(
        in_account_currency(&p, "acc").summary.amount,
        Some(dec!(17))
    );
}

#[test]
fn native_measurement_matches_an_independent_portfolio_across_the_corpus() {
    let mut checked = 0;
    for s in support::load_all_scenarios()
        .into_iter()
        .chain(support::generated_scenarios())
    {
        if s.markers.iter().any(|m| m == "S") {
            continue;
        }
        let p = Pipeline::from_scenario(&s);
        for account in p.facts().accounts().values() {
            if account.archived || account.currency == p.facts().policy().base_currency {
                continue;
            }
            let mut raw = s.raw_facts();
            raw.policy.base_currency = account.currency.clone();
            for snap in &mut raw.observed_snapshots {
                snap.net_contribution_base = snap.net_contribution;
                snap.cash_total_base_currency = snap.cash_total_account_currency;
                for position in &mut snap.positions {
                    position.cost_basis_base = position.cost_basis_account;
                }
            }
            let target = account.id.as_str();
            let reference = Pipeline::run(raw).unwrap();
            assert_eq!(
                in_account_currency(&p, target),
                result(&reference, target),
                "{} {target}",
                s.id
            );
            checked += 1;
        }
    }
    assert!(checked > 10);
}

#[test]
fn adjusted_basis_and_execution_fx_survive_partial_and_complete_sales() {
    let mut s: Scenario = serde_yaml::from_str(r#"
id: NATIVE-ADJUSTED
policy: {base_currency: CAD, as_of: 2026-01-06}
accounts: [{id: acc, currency: USD}]
assets: [{id: fund, quote_ccy: EUR}]
activities:
  - {id: dep, account: acc, type: DEPOSIT, date: 2026-01-01T09:00:00Z, amount: 500, currency: USD}
  - {id: buy, account: acc, type: BUY, asset: fund, date: 2026-01-01T10:00:00Z, currency: EUR, quantity: 10, unit_price: 10, amount: 100, fx_rate: 1.2}
  - {id: roc, account: acc, type: DIVIDEND, subtype: RETURN_OF_CAPITAL, date: 2026-01-02T10:00:00Z, asset: fund, amount: 10, currency: EUR}
  - {id: nd, account: acc, type: ADJUSTMENT, subtype: NOTIONAL_DISTRIBUTION, date: 2026-01-03T10:00:00Z, asset: fund, amount: 5, currency: EUR}
  - {id: sell, account: acc, type: SELL, asset: fund, date: 2026-01-04T10:00:00Z, currency: EUR, quantity: 5, unit_price: 12, amount: 60, fx_rate: 1.25}
  - {id: close, account: acc, type: SELL, asset: fund, date: 2026-01-05T10:00:00Z, currency: EUR, quantity: 5, unit_price: 12, amount: 60, fx_rate: 1.25}
quotes:
  - {asset: fund, day: 2026-01-01, close: 10, currency: EUR}
  - {asset: fund, day: 2026-01-04, close: 12, currency: EUR}
fx_rates:
  - {from: EUR, to: USD, day: 2026-01-01, rate: 1.1}
  - {from: EUR, to: USD, day: 2026-01-02, rate: 1.3}
  - {from: EUR, to: USD, day: 2026-01-03, rate: 1.4}
  - {from: USD, to: CAD, day: 2026-01-01, rate: 1.5}
"#).unwrap();
    for sales in [2, 1] {
        let p = Pipeline::from_scenario(&s);
        let mut reference = s.clone();
        reference.policy.base_currency = "USD".into();
        let native = in_account_currency(&p, "acc");
        assert_eq!(native, result(&Pipeline::from_scenario(&reference), "acc"));
        // USD 120 paid, 14 in ROC cash at the closing rate, 75 per sale.
        // A remaining half is worth 60 EUR at 1.40.
        assert_eq!(
            native.summary.amount,
            Some(if sales == 2 { dec!(44) } else { dec!(53) })
        );
        s.activities.pop();
    }
}

#[test]
fn checkpoint_preserves_lots_in_transit_and_excludes_base_accounts() {
    use wealthfolio_portfolio_engine::AccountCurrency;
    let mut s = transfer();
    s.activities[2].date = "2026-01-03T11:00:00Z".to_string();
    let p = Pipeline::from_scenario(&s);
    let id = AccountId::new("receiver");
    let groups =
        AccountCurrency::groups(p.facts(), &p.facts().accounts().keys().cloned().collect());
    assert_eq!(groups.len(), 1);
    let group = &groups[0];
    assert_eq!(group.accounts(), &[id].into());
    let first = DateRange {
        end: "2026-01-02".parse().unwrap(),
        ..p.range()
    };
    let last = DateRange {
        start: "2026-01-03".parse().unwrap(),
        ..p.range()
    };
    let state = group
        .project(p.ledger(), p.surfaces(), None, first)
        .unwrap()
        .final_state;
    assert!(!state.transfer_cache.is_empty());
    let resumed = group
        .project(p.ledger(), p.surfaces(), Some(state), last)
        .unwrap();
    let whole = group
        .project(p.ledger(), p.surfaces(), None, p.range())
        .unwrap();
    assert_eq!(resumed.final_state, whole.final_state);
}

#[test]
fn only_active_foreign_accounts_share_a_projection_in_their_currency() {
    use wealthfolio_portfolio_engine::AccountCurrency;
    let mut s = transfer();
    for (name, currency, is_archived) in [
        ("another", "USD", false),
        ("closed", "USD", true),
        ("europe", "EUR", false),
    ] {
        s.accounts.push(support::AccountSpec {
            id: name.into(),
            currency: currency.into(),
            is_archived,
            ..s.accounts[1].clone()
        });
    }
    let p = Pipeline::from_scenario(&s);
    let groups =
        AccountCurrency::groups(p.facts(), &p.facts().accounts().keys().cloned().collect());
    let members: std::collections::BTreeMap<_, _> = groups
        .iter()
        .map(|g| {
            (
                g.resolved(p.ledger(), p.surfaces(), p.range())
                    .facts
                    .policy()
                    .base_currency
                    .as_str(),
                g.accounts()
                    .iter()
                    .map(AccountId::as_str)
                    .collect::<Vec<_>>(),
            )
        })
        .collect();
    assert_eq!(groups.len(), 2);
    assert_eq!(members["USD"], ["another", "receiver"]);
    assert_eq!(members["EUR"], ["europe"]);
}
