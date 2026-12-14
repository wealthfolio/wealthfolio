//! Synthetic portfolios and public numerical examples. See fixtures/README.md for scope and sources.
//! All amounts are in major currency units. No market or network access.
#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]

mod support;

use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use support::{Pipeline, Scenario};
use wealthfolio_portfolio_engine::model::{AccountId, AssetId, PerformanceResult, QualityStatus};
use wealthfolio_portfolio_engine::{measure_scope, MeasureProfile, Window};

fn run(yaml: &str) -> Pipeline {
    let s: Scenario = serde_yaml::from_str(yaml).unwrap();
    let p = Pipeline::from_scenario(&s);
    assert!(p.bundle.rejected_activities().is_empty());
    p
}

fn result(p: &Pipeline, ids: &[&str], profile: MeasureProfile) -> PerformanceResult {
    let scope = ids.iter().copied().map(AccountId::new).collect::<Vec<_>>();
    let lots = p.lots();
    let inputs = p.engine.measure_inputs(
        &p.series,
        &lots,
        &p.bundle.disposals,
        &p.bundle.rejected_activities(),
        profile,
    );
    measure_scope(
        &inputs,
        "reference",
        &scope,
        Window::default(),
        profile,
        false,
    )
    .unwrap()
}

fn check_gain(p: &Pipeline, ids: &[&str], gain: Decimal) {
    for profile in [
        MeasureProfile::Dashboard,
        MeasureProfile::Summary,
        MeasureProfile::Full,
    ] {
        let r = result(p, ids, profile);
        assert_eq!(r.summary.quality, QualityStatus::Ok, "{ids:?} {profile:?}");
        assert_eq!(
            r.amounts.gain.unwrap().round_dp(2),
            gain,
            "{ids:?} {profile:?}"
        );
        assert_eq!(
            r.summary.amount.unwrap().round_dp(2),
            gain,
            "{ids:?} {profile:?}"
        );
        if profile != MeasureProfile::Dashboard {
            assert_eq!(r.attribution.pnl().round_dp(2), gain, "{ids:?} {profile:?}");
            assert_eq!(r.attribution.residual.round_dp(2), Decimal::ZERO);
        }
    }
}

#[test]
fn cra_stu_average_cost() {
    let p = run(r#"
id: CRA-STU
policy: {base_currency: CAD, timezone: UTC, as_of: 2025-01-05}
accounts:
  - {id: a, currency: CAD, cost_basis_method: WAC}
assets:
  - {id: stu, quote_ccy: CAD}
activities:
  - {id: dep, account: a, date: 2025-01-01T10:00:00Z, type: DEPOSIT, amount: 15000}
  - {id: b1, account: a, date: 2025-01-02T10:00:00Z, type: BUY, asset: stu, quantity: 100, unit_price: 15, amount: 1500}
  - {id: b2, account: a, date: 2025-01-03T10:00:00Z, type: BUY, asset: stu, quantity: 150, unit_price: 20, amount: 3000}
  - {id: sell, account: a, date: 2025-01-04T10:00:00Z, type: SELL, asset: stu, quantity: 200, unit_price: 18, amount: 3600}
  - {id: b3, account: a, date: 2025-01-05T10:00:00Z, type: BUY, asset: stu, quantity: 350, unit_price: 21, amount: 7350}
"#);
    let pos = &p.bundle.final_state.accounts[&AccountId::new("a")].positions[&AssetId::new("stu")];
    assert_eq!(pos.quantity, dec!(400));
    assert_eq!(pos.total_cost_basis, dec!(8250));
    assert_eq!(pos.average_cost, dec!(20.625));
    assert_eq!(
        p.bundle
            .disposals
            .iter()
            .map(|d| d.cost_basis_base)
            .sum::<Decimal>(),
        dec!(3600)
    );
}

#[test]
fn ibkr_cad_to_gbp_in_usd() {
    let p = run(r#"
id: IBKR-FX
policy: {base_currency: USD, timezone: UTC, as_of: 2012-01-03}
accounts:
  - {id: a, currency: USD}
activities:
  - {id: dep, account: a, date: 2012-01-02T09:00:00Z, type: DEPOSIT, amount: 10000, currency: USD}
  - {id: usd, account: a, date: 2012-01-02T10:00:00Z, type: TRANSFER_OUT, amount: 10000, currency: USD, source_group_id: g1, metadata: {flow: {is_external: false}}}
  - {id: cad, account: a, date: 2012-01-02T10:01:00Z, type: TRANSFER_IN, amount: 15000, currency: CAD, source_group_id: g1, metadata: {flow: {is_external: false}}}
  - {id: cad2, account: a, date: 2012-01-03T10:00:00Z, type: TRANSFER_OUT, amount: 15000, currency: CAD, source_group_id: g2, metadata: {flow: {is_external: false}}}
  - {id: gbp, account: a, date: 2012-01-03T10:01:00Z, type: TRANSFER_IN, amount: 8000, currency: GBP, source_group_id: g2, metadata: {flow: {is_external: false}}}
fx_rates:
  - {from: USD, to: CAD, day: 2012-01-02, rate: 1.50}
  - {from: USD, to: CAD, day: 2012-01-03, rate: 1.25}
  - {from: GBP, to: USD, day: 2012-01-03, rate: 1.50}
"#);
    let r = result(&p, &["a"], MeasureProfile::Full);
    assert_eq!(r.amounts.end_value, Some(dec!(12000)));
    assert_eq!(r.attribution.fx_effect.round_dp(2), dec!(2000));
    check_gain(&p, &["a"], dec!(2000));
}

// TD Wealth, Personal (Money-Weighted) Rate of Return, November 2016.
// A synthetic holding reproduces the bank's published portfolio balances.
#[test]
fn td_2015_deposits() {
    for (start, pre, day, deposit, end, expected_mwr, expected_twr) in [
        (
            550000,
            588500,
            "2015-08-01",
            30000,
            667980,
            dec!(0.157),
            dec!(0.1556),
        ),
        (
            12000,
            13000,
            "2015-04-01",
            5000,
            15000,
            dec!(-0.127),
            dec!(-0.098),
        ),
    ] {
        let prev = day
            .parse::<chrono::NaiveDate>()
            .unwrap()
            .pred_opt()
            .unwrap();
        let last = end - deposit;
        let p = run(&format!(
            r#"
id: TD-DEPOSIT
policy: {{base_currency: CAD, timezone: UTC, as_of: 2015-12-31}}
accounts:
  - {{id: a, currency: CAD}}
assets:
  - {{id: fund, quote_ccy: CAD}}
activities:
  - {{id: start, account: a, date: 2014-12-31T09:00:00Z, type: DEPOSIT, amount: {start}}}
  - {{id: buy, account: a, date: 2014-12-31T10:00:00Z, type: BUY, asset: fund, quantity: 1, unit_price: {start}, amount: {start}}}
  - {{id: deposit, account: a, date: {day}T09:00:00Z, type: DEPOSIT, amount: {deposit}}}
quotes:
  - {{asset: fund, day: 2014-12-31, close: {start}}}
  - {{asset: fund, day: {prev}, close: {pre}}}
  - {{asset: fund, day: {day}, close: {pre}}}
  - {{asset: fund, day: 2015-12-31, close: {last}}}
"#
        ));
        let r = result(&p, &["a"], MeasureProfile::Full);
        let mwr = r.returns.money_weighted.period.unwrap();
        let twr = r.returns.twr.period.unwrap();
        assert_eq!(r.amounts.end_value, Some(Decimal::from(end)));
        assert!((mwr - expected_mwr).abs() <= dec!(0.001));
        // Sarah's published percentage uses rounded intermediate returns.
        assert!((twr - expected_twr).abs() <= dec!(0.001));
        let exact = Decimal::from(pre) / Decimal::from(start) * Decimal::from(end)
            / Decimal::from(pre + deposit)
            - Decimal::ONE;
        assert_eq!(twr, exact.round_dp(8));
        check_gain(&p, &["a"], Decimal::from(end - start - deposit));
    }
}

#[test]
fn td_2015_withdrawal() {
    let p = run(r#"
id: TD-WITHDRAWAL
policy: {base_currency: CAD, timezone: UTC, as_of: 2015-12-31}
accounts:
  - {id: a, currency: CAD}
assets:
  - {id: fund, quote_ccy: CAD}
activities:
  - {id: start, account: a, date: 2014-12-31T09:00:00Z, type: DEPOSIT, amount: 1500000}
  - {id: buy, account: a, date: 2014-12-31T10:00:00Z, type: BUY, asset: fund, quantity: 2, unit_price: 750000, amount: 1500000}
  - {id: sell, account: a, date: 2015-02-19T10:00:00Z, type: SELL, asset: fund, quantity: 1, unit_price: 705000, amount: 705000}
  - {id: draw, account: a, date: 2015-02-19T11:00:00Z, type: WITHDRAWAL, amount: 600000}
quotes:
  - {asset: fund, day: 2014-12-31, close: 750000}
  - {asset: fund, day: 2015-02-19, close: 705000}
  - {asset: fund, day: 2015-12-31, close: 945000}
"#);
    let r = result(&p, &["a"], MeasureProfile::Full);
    let mwr = r.returns.money_weighted.period.unwrap();
    let twr = r.returns.twr.period.unwrap();
    assert_eq!(r.amounts.end_value, Some(dec!(1050000)));
    assert!((mwr - dec!(0.1519)).abs() <= dec!(0.001));
    assert_eq!(twr.round_dp(4), dec!(0.2185));
    check_gain(&p, &["a"], dec!(150000));
}

// CRA Schedule 3 examples combined. An extra day at the original market
// price separates the gain before the split from the split itself.
#[test]
fn cra_stock_splits() {
    for (ratio, close) in [(2, 30), (5, 12)] {
        for before in [60, close] {
            let p = run(&format!(
                r#"
id: CRA-SPLIT
policy: {{base_currency: CAD, timezone: UTC, as_of: 2025-01-04}}
accounts:
  - {{id: a, currency: CAD, cost_basis_method: WAC}}
assets:
  - {{id: xyz, quote_ccy: CAD}}
activities:
  - {{id: start, account: a, date: 2025-01-01T09:00:00Z, type: DEPOSIT, amount: 1000}}
  - {{id: buy, account: a, date: 2025-01-01T10:00:00Z, type: BUY, asset: xyz, quantity: 100, unit_price: 10, amount: 1000}}
  - {{id: split, account: a, date: 2025-01-03T10:00:00Z, type: SPLIT, asset: xyz, amount: {ratio}}}
quotes:
  - {{asset: xyz, day: 2025-01-02, close: {before}}}
  - {{asset: xyz, day: 2025-01-03, close: {close}}}
  - {{asset: xyz, day: 2025-01-04, close: {close}}}
"#
            ));
            let pos = &p.bundle.final_state.accounts[&AccountId::new("a")].positions
                [&AssetId::new("xyz")];
            assert_eq!(pos.quantity, Decimal::from(100 * ratio));
            assert_eq!(pos.total_cost_basis, dec!(1000));
            assert_eq!(pos.average_cost, Decimal::from(10 / ratio));
            for day in &p.series[&AccountId::new("a")].days[1..] {
                assert_eq!(
                    day.total_value_base,
                    dec!(6000),
                    "ratio {ratio}, pre-split quote {before}, {}",
                    day.date
                );
            }
            assert!(p.bundle.disposals.is_empty());
            check_gain(&p, &["a"], dec!(5000));
        }
    }
}

// The imported transfer amount can disagree with the market close.
// The other account sells the same security from its own inventory.
#[test]
fn receiving_return_uses_the_close_and_sale_basis_stays_local() {
    for recorded in [360, 336] {
        let p = run(&r#"
id: LOCAL-INVENTORY
policy: {base_currency: EUR, timezone: UTC, as_of: 2025-02-28}
accounts:
  - {id: source, currency: EUR}
  - {id: new, currency: EUR}
  - {id: trading, currency: EUR}
assets:
  - {id: ridge, quote_ccy: EUR}
activities:
  - {id: fund, account: source, date: 2025-02-03T08:00:00Z, type: DEPOSIT, amount: 808}
  - {id: first, account: source, date: 2025-02-03T12:00:00Z, type: BUY, asset: ridge, quantity: 32, unit_price: 25, amount: 808, fee: 8}
  - {id: cash, account: trading, date: 2025-02-05T08:00:00Z, type: DEPOSIT, amount: 312}
  - {id: second, account: trading, date: 2025-02-05T12:00:00Z, type: BUY, asset: ridge, quantity: 8, unit_price: 39, amount: 312}
  - {id: trim, account: trading, date: 2025-02-07T12:00:00Z, type: SELL, asset: ridge, quantity: 5, unit_price: 38, amount: 190}
  - {id: send, account: source, date: 2025-02-12T12:00:00Z, type: TRANSFER_OUT, asset: ridge, quantity: 12, amount: RECORDED, source_group_id: move}
  - {id: receive, account: new, date: 2025-02-12T12:00:00Z, type: TRANSFER_IN, asset: ridge, quantity: 12, amount: RECORDED, source_group_id: move}
quotes:
  - {asset: ridge, day: 2025-02-03, close: 25}
  - {asset: ridge, day: 2025-02-05, close: 39}
  - {asset: ridge, day: 2025-02-07, close: 38}
  - {asset: ridge, day: 2025-02-12, close: 30}
  - {asset: ridge, day: 2025-02-28, close: 27}
"#.replace("RECORDED", &recorded.to_string()));
        // Book cost includes 12/32 of the fee. Performance starts at 12 x 30.
        let lot = &p.bundle.final_state.accounts[&AccountId::new("new")].positions
            [&AssetId::new("ridge")];
        assert_eq!(lot.quantity, dec!(12));
        assert_eq!(lot.total_cost_basis, dec!(303));
        let receiver = result(&p, &["new"], MeasureProfile::Full);
        assert_eq!(receiver.attribution.contributions, dec!(360));
        assert_eq!(receiver.amounts.end_value, Some(dec!(324)));
        assert_eq!(receiver.returns.twr.period, Some(dec!(-0.10)));
        check_gain(&p, &["new"], dec!(-36));
        check_gain(&p, &["source"], dec!(92));
        check_gain(&p, &["trading"], dec!(-41));
        let all = &["source", "new", "trading"];
        check_gain(&p, all, dec!(15));
        let a = result(&p, all, MeasureProfile::Full).attribution;
        assert_eq!(a.realized_pnl, dec!(-5));
        assert_eq!(a.unrealized_pnl_change, dec!(28));
        assert_eq!(a.fees, dec!(8));
    }
}

#[test]
fn partial_delivery_then_liquidation_counts_charges_once() {
    let p = run(r#"
id: RECOVERY
policy: {base_currency: EUR, timezone: UTC, as_of: 2023-09-29}
accounts:
  - {id: joint, currency: EUR}
  - {id: solo, currency: EUR}
assets:
  - {id: inlet, quote_ccy: EUR}
activities:
  - {id: cash, account: joint, date: 2023-09-04T09:00:00Z, type: DEPOSIT, amount: 772}
  - {id: purchase, account: joint, date: 2023-09-05T09:00:00Z, type: BUY, asset: inlet, quantity: 24, unit_price: 32, amount: 772, fee: 4}
  - {id: release, account: joint, date: 2023-09-12T09:00:00Z, type: TRANSFER_OUT, asset: inlet, quantity: 15, amount: 420, source_group_id: division}
  - {id: accept, account: solo, date: 2023-09-12T09:00:00Z, type: TRANSFER_IN, asset: inlet, quantity: 15, amount: 420, source_group_id: division}
  - {id: exit, account: solo, date: 2023-09-21T09:00:00Z, type: SELL, asset: inlet, quantity: 15, unit_price: 37, amount: 550, fee: 3, tax: 2}
quotes:
  - {asset: inlet, day: 2023-09-05, close: 32}
  - {asset: inlet, day: 2023-09-12, close: 28}
  - {asset: inlet, day: 2023-09-21, close: 37}
  - {asset: inlet, day: 2023-09-29, close: 35}
"#);
    // Joint retains nine shares. Solo receives 420 and sells for 550 net.
    check_gain(&p, &["joint"], dec!(-37));
    check_gain(&p, &["solo"], dec!(130));
    check_gain(&p, &["joint", "solo"], dec!(93));
    let sold = result(&p, &["solo"], MeasureProfile::Full).attribution;
    assert_eq!(sold.realized_pnl, dec!(135));
    assert_eq!(sold.unrealized_pnl_change, Decimal::ZERO);
    let a = result(&p, &["joint", "solo"], MeasureProfile::Full).attribution;
    assert_eq!(a.realized_pnl, dec!(75));
    assert_eq!(a.unrealized_pnl_change, dec!(27));
    assert_eq!(a.fees, dec!(7));
    assert_eq!(a.taxes, dec!(2));
}

#[test]
fn split_after_partial_sale_preserves_profit_by_cost_method() {
    // Before the split, 45 units remain. The sale consumes units at 18 FIFO
    // or 24 weighted average. The reverse split leaves fractional units.
    for (method, realized, unrealized) in
        [("FIFO", dec!(120), dec!(-90)), ("WAC", dec!(30), dec!(0))]
    {
        for (ratio, close) in [(dec!(1), 24), (dec!(3), 8), (dec!(0.25), 96)] {
            let split = if ratio == Decimal::ONE {
                String::new()
            } else {
                format!("  - {{id: resize, account: saver, date: 2022-06-20T10:00:00Z, type: SPLIT, asset: kiln, amount: {ratio}}}")
            };
            let p = run(&format!(
                r#"
id: RESIZE
policy: {{base_currency: EUR, timezone: UTC, as_of: 2022-06-30}}
accounts:
  - {{id: saver, currency: EUR, cost_basis_method: {method}}}
assets:
  - {{id: kiln, quote_ccy: EUR}}
activities:
  - {{id: seed, account: saver, date: 2022-06-01T09:00:00Z, type: DEPOSIT, amount: 1440}}
  - {{id: low, account: saver, date: 2022-06-02T09:00:00Z, type: BUY, asset: kiln, quantity: 36, unit_price: 18, amount: 648}}
  - {{id: high, account: saver, date: 2022-06-09T09:00:00Z, type: BUY, asset: kiln, quantity: 24, unit_price: 33, amount: 792}}
  - {{id: trim, account: saver, date: 2022-06-16T09:00:00Z, type: SELL, asset: kiln, quantity: 15, unit_price: 26, amount: 390}}
{split}
quotes:
  - {{asset: kiln, day: 2022-06-02, close: 18}}
  - {{asset: kiln, day: 2022-06-09, close: 33}}
  - {{asset: kiln, day: 2022-06-16, close: 26}}
  - {{asset: kiln, day: 2022-06-17, close: 24}}
  - {{asset: kiln, day: 2022-06-20, close: {close}}}
  - {{asset: kiln, day: 2022-06-30, close: {close}}}
"#
            ));
            let pos = &p.bundle.final_state.accounts[&AccountId::new("saver")].positions
                [&AssetId::new("kiln")];
            assert_eq!(pos.quantity, dec!(45) * ratio);
            assert_eq!(pos.total_cost_basis, dec!(1080) - unrealized);
            check_gain(&p, &["saver"], dec!(30));
            let r = result(&p, &["saver"], MeasureProfile::Full);
            assert_eq!(r.amounts.end_value, Some(dec!(1470)));
            assert_eq!(r.attribution.realized_pnl, realized);
            assert_eq!(r.attribution.unrealized_pnl_change, unrealized);
        }
    }
}

#[test]
fn foreign_deliveries_keep_book_cost_after_withdrawal_and_top_up() {
    // The withdrawal precedes the last delivery. FIFO removes 10 x 36.80
    // and WAC removes a third of the original EUR 1,190.40.
    for (method, basis) in [("FIFO", dec!(998.80)), ("WAC", dec!(970))] {
        for account in ["EUR", "USD"] {
            let p = run(&r#"
id: TOP-UP
policy: {base_currency: EUR, timezone: UTC, as_of: 2025-04-30}
accounts:
  - {id: reserve, currency: ACCOUNT, cost_basis_method: METHOD}
assets:
  - {id: dune, quote_ccy: USD}
activities:
  - {id: seed, account: reserve, date: 2025-04-02T10:00:00Z, type: TRANSFER_IN, asset: dune, quantity: 18, unit_price: 40, currency: USD, fx_rate: 0.92, metadata: {flow: {is_external: true}}}
  - {id: add, account: reserve, date: 2025-04-08T10:00:00Z, type: TRANSFER_IN, asset: dune, quantity: 12, unit_price: 55, currency: USD, fx_rate: 0.80, metadata: {flow: {is_external: true}}}
  - {id: take, account: reserve, date: 2025-04-11T10:00:00Z, type: TRANSFER_OUT, asset: dune, quantity: 10, unit_price: 48, currency: USD, fx_rate: 0.85, metadata: {flow: {is_external: true}}}
  - {id: refill, account: reserve, date: 2025-04-23T10:00:00Z, type: TRANSFER_IN, asset: dune, quantity: 5, unit_price: 42, currency: USD, fx_rate: 0.84, metadata: {flow: {is_external: true}}}
quotes:
  - {asset: dune, day: 2025-04-02, close: 40}
  - {asset: dune, day: 2025-04-08, close: 55}
  - {asset: dune, day: 2025-04-11, close: 48}
  - {asset: dune, day: 2025-04-23, close: 42}
  - {asset: dune, day: 2025-04-30, close: 51}
fx_rates:
  - {from: USD, to: EUR, day: 2025-04-02, rate: 0.92}
  - {from: USD, to: EUR, day: 2025-04-07, rate: 0.92}
  - {from: USD, to: EUR, day: 2025-04-08, rate: 0.80}
  - {from: USD, to: EUR, day: 2025-04-11, rate: 0.85}
  - {from: USD, to: EUR, day: 2025-04-22, rate: 0.85}
  - {from: USD, to: EUR, day: 2025-04-23, rate: 0.84}
  - {from: USD, to: EUR, day: 2025-04-30, rate: 0.90}
"#.replace("METHOD", method).replace("ACCOUNT", account));
            let pos = &p.bundle.final_state.accounts[&AccountId::new("reserve")].positions
                [&AssetId::new("dune")];
            assert_eq!(pos.quantity, dec!(25));
            assert_eq!(pos.cost_basis_base.unwrap().round_dp(2), basis);
            check_gain(&p, &["reserve"], dec!(188.70));
            let r = result(&p, &["reserve"], MeasureProfile::Full);
            assert_eq!(r.amounts.end_value, Some(dec!(1147.50)));
            assert_eq!(r.attribution.contributions, dec!(1366.80));
            assert_eq!(r.attribution.distributions, dec!(408));
            // Explicit previous closes fix the denominator on both top-up days.
            let factor = dec!(1224) / dec!(1190.40) * dec!(1147.50) / dec!(992.40);
            assert_eq!(
                r.returns.twr.period,
                Some((factor - Decimal::ONE).round_dp(8))
            );
            if account == "USD" {
                // Local movement is 25 x 51 + 480 - 1,590 = USD 165.
                assert_eq!(r.attribution.unrealized_pnl_change, dec!(148.50));
                assert_eq!(r.attribution.fx_effect, dec!(40.20));
            }
        }
    }
}

fn relay() -> Pipeline {
    run(r#"
id: RELAY
policy: {base_currency: EUR, timezone: UTC, as_of: 2024-11-29}
accounts:
  - {id: origin, currency: EUR, cost_basis_method: FIFO}
  - {id: hub, currency: EUR, cost_basis_method: FIFO}
  - {id: exit, currency: EUR, cost_basis_method: FIFO}
assets:
  - {id: loom, quote_ccy: EUR}
activities:
  - {id: seed, account: origin, date: 2024-11-01T09:00:00Z, type: DEPOSIT, amount: 1376}
  - {id: early, account: origin, date: 2024-11-04T09:00:00Z, type: BUY, asset: loom, quantity: 7, unit_price: 34, amount: 238}
  - {id: late, account: origin, date: 2024-11-06T09:00:00Z, type: BUY, asset: loom, quantity: 13, unit_price: 46, amount: 598}
  - {id: first_out, account: origin, date: 2024-11-08T09:00:00Z, type: TRANSFER_OUT, asset: loom, quantity: 7, amount: 350, source_group_id: first}
  - {id: z_in, account: hub, date: 2024-11-08T09:00:00Z, type: TRANSFER_IN, asset: loom, quantity: 7, amount: 350, source_group_id: first}
  - {id: retain, account: origin, date: 2024-11-11T09:00:00Z, type: BUY, asset: loom, quantity: 9, unit_price: 60, amount: 540}
  - {id: second_out, account: origin, date: 2024-11-13T09:00:00Z, type: TRANSFER_OUT, asset: loom, quantity: 13, amount: 754, source_group_id: second}
  - {id: a_in, account: hub, date: 2024-11-13T09:00:00Z, type: TRANSFER_IN, asset: loom, quantity: 13, amount: 754, source_group_id: second}
  - {id: move_out, account: hub, date: 2024-11-18T09:00:00Z, type: TRANSFER_OUT, asset: loom, quantity: 16, amount: 912, source_group_id: onward}
  - {id: move_in, account: exit, date: 2024-11-18T09:00:00Z, type: TRANSFER_IN, asset: loom, quantity: 16, amount: 912, source_group_id: onward}
  - {id: sale, account: exit, date: 2024-11-22T09:00:00Z, type: SELL, asset: loom, quantity: 11, unit_price: 63, amount: 693}
quotes:
  - {asset: loom, day: 2024-11-04, close: 34}
  - {asset: loom, day: 2024-11-06, close: 46}
  - {asset: loom, day: 2024-11-08, close: 50}
  - {asset: loom, day: 2024-11-11, close: 60}
  - {asset: loom, day: 2024-11-13, close: 58}
  - {asset: loom, day: 2024-11-18, close: 57}
  - {asset: loom, day: 2024-11-22, close: 63}
  - {asset: loom, day: 2024-11-29, close: 52}
"#)
}

#[test]
fn relay_preserves_acquisition_cost_across_two_transfers() {
    let p = relay();
    for (id, units, basis, gain) in [
        ("origin", dec!(9), dec!(540), dec!(196)),
        ("hub", dec!(4), dec!(184), dec!(16)),
        ("exit", dec!(5), dec!(230), dec!(41)),
    ] {
        let pos =
            &p.bundle.final_state.accounts[&AccountId::new(id)].positions[&AssetId::new("loom")];
        assert_eq!(pos.quantity, units);
        assert_eq!(pos.total_cost_basis.round_dp(2), basis);
        check_gain(&p, &[id], gain);
    }
    // FIFO sold 7 at cost 34 and 4 at cost 46. Nine units at 46 and
    // nine at 60 remain across the three accounts.
    let all = &["origin", "hub", "exit"];
    check_gain(&p, all, dec!(253));
    let a = result(&p, all, MeasureProfile::Full).attribution;
    assert_eq!(a.realized_pnl, dec!(271));
    assert_eq!(a.unrealized_pnl_change, dec!(-18));
}

#[test]
fn relay_inside_scope_realizes_only_movement_since_entry() {
    let p = relay();
    let scope = &["hub", "exit"];
    check_gain(&p, scope, dec!(57));
    // Entry prices were 50 and 58. Sale gain = 7 x (63 - 50) + 4 x (63 - 58).
    // All nine remaining shares entered at 58 and now trade at 52.
    let components = [MeasureProfile::Summary, MeasureProfile::Full].map(|profile| {
        let a = result(&p, scope, profile).attribution;
        (a.realized_pnl, a.unrealized_pnl_change)
    });
    assert_eq!(components, [(dec!(111), dec!(-54)); 2]);
}
