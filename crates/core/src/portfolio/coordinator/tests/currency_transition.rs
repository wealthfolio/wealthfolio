use super::*;

/// A base-currency setting change invalidates every historical row. A forced
/// genesis rebuild must replace the old base amounts and flow conversions on
/// every date, rather than leaving rows calculated under the old setting.
#[tokio::test]
async fn switching_base_currency_rebuilds_all_historical_rows_and_flows() {
    let mut facts = scenario("EDGE-FX-03").facts();
    let mut later_deposit = facts.activities[0].clone();
    later_deposit.id = "later-deposit".to_string();
    // Keep the flow on the fixture's nearest dated quote under either FX policy.
    later_deposit.activity_date += chrono::Duration::days(1);
    later_deposit.amount = Some(dec!(200));
    let flow_day = later_deposit.activity_date.date_naive();
    facts.activities.push(later_deposit);
    let harness = harness(facts.clone()).await;
    let first = harness
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    assert!(first.failures.is_empty(), "{:?}", first.failures);

    let before = harness.rows("acc-1");
    assert!(!before.is_empty());
    assert!(before.iter().all(|row| row.base_currency == "USD"));
    assert!(before
        .iter()
        .any(|row| row.net_contribution_base == dec!(700)));
    let before_dates: Vec<_> = before.iter().map(|row| row.valuation_date).collect();
    assert_eq!(
        before
            .iter()
            .find(|row| row.valuation_date == flow_day)
            .unwrap()
            .external_inflow_base,
        dec!(140)
    );
    // The selected account is CAD even while this portfolio reports in USD.
    let native_series = rows::account_series(&before).unwrap();
    let native_days = &native_series[&engine::model::AccountId::new("acc-1")].days;
    let native = native_days
        .iter()
        .find(|row| row.date == flow_day)
        .unwrap()
        .flow
        .inflow_base;
    assert_eq!(native, dec!(200));
    let scope = vec!["acc-1".to_string()];
    let (_, before_performance) = scope_reads(&harness, &scope).await;
    assert!(before_performance
        .returns
        .twr
        .period
        .is_some_and(|value| value != Decimal::ZERO));

    use crate::portfolio::performance::{
        PerformanceService, PerformanceServiceTrait, PerformanceSummaryProfile,
    };
    let service = PerformanceService::new(
        harness.base_currency.clone(),
        harness.timezone.clone(),
        harness.sources.clone(),
        harness.valuation_repo.clone(),
        harness.lot_repo.clone(),
        Arc::new(InMemorySettings::default()),
    );
    let account = harness.sources.accounts.get_by_id("acc-1").unwrap();
    let default = service
        .calculate_performance_history("account", &account.id, None, None, None, None)
        .await
        .unwrap();
    assert_eq!(default.scope.currency, "USD");
    let native = service
        .account_performance(&account, None, None, None)
        .await
        .unwrap();
    assert_eq!(native.scope.currency, "CAD");
    // An edit can arrive before the background refold. Never label old
    // CAD facts as EUR or block the portfolio's independent USD result.
    let mut edited = account.clone();
    edited.currency = "EUR".into();
    let error = service
        .account_performance(&edited, None, None, None)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("pending recalculation"));
    assert_eq!(
        service
            .calculate_performance_history("account", &account.id, None, None, None, None)
            .await
            .unwrap(),
        default
    );

    let bounded = service
        .account_performance(
            &account,
            Some(flow_day),
            None,
            Some(PerformanceSummaryProfile::Summary),
        )
        .await
        .unwrap();
    *harness.base_currency.write().unwrap() = "CAD".to_string();
    // USD base rows must not be presented as CAD while the rebuild is pending.
    assert!(service
        .account_performance(&account, None, None, None)
        .await
        .is_err_and(|e| e.to_string().contains("pending recalculation")));
    let report = harness
        .coordinator
        .run_job(
            PortfolioJobRequest {
                force_full: true,
                ..request()
            },
            &SilentObserver,
        )
        .await
        .unwrap();
    assert!(report.failures.is_empty(), "{:?}", report.failures);
    assert_eq!(
        plan_of(&report, "acc-1"),
        Some(RebuildPlan::Refold { from: GENESIS })
    );

    let after = harness.rows("acc-1");
    assert_eq!(
        before_dates,
        after
            .iter()
            .map(|row| row.valuation_date)
            .collect::<Vec<_>>()
    );
    assert_eq!(
        native_days,
        &rows::stored_series(&after)[&engine::model::AccountId::new("acc-1")].days
    );
    for row in &after {
        assert_eq!(row.base_currency, "CAD");
        assert_eq!(row.fx_rate_to_base, Decimal::ONE);
        assert_eq!(row.cash_balance_base, row.cash_balance);
        assert_eq!(
            row.investment_market_value_base,
            row.investment_market_value
        );
        assert_eq!(row.total_value_base, row.total_value);
        assert_eq!(row.cost_basis_base, row.cost_basis);
        assert_eq!(row.book_basis_base, row.book_basis);
        assert_eq!(row.net_contribution_base, row.net_contribution);
    }
    let deposit_day = facts.activities[0].activity_date.date_naive();
    let deposit = after
        .iter()
        .find(|row| row.valuation_date == deposit_day)
        .expect("deposit valuation");
    assert_eq!(deposit.net_contribution_base, dec!(1000));
    // Opening capital is the performance baseline, not an external flow.
    assert_eq!(deposit.external_inflow_base, Decimal::ZERO);
    assert_eq!(
        after
            .iter()
            .find(|row| row.valuation_date == flow_day)
            .unwrap()
            .external_inflow_base,
        dec!(200)
    );
    let fresh = service
        .calculate_performance_history("account", &account.id, None, None, None, None)
        .await
        .unwrap();
    assert_eq!(native, fresh);
    assert_eq!(
        bounded,
        service
            .calculate_performance_summary(
                "account",
                &account.id,
                Some(flow_day),
                None,
                None,
                None,
                PerformanceSummaryProfile::Summary
            )
            .await
            .unwrap()
    );
    let (history, after_performance) = scope_reads(&harness, &scope).await;
    assert!(history
        .unwrap()
        .iter()
        .all(|row| row.base_currency == "CAD"));
    assert_eq!(after_performance.returns.twr.period, Some(Decimal::ZERO));
    assert_ne!(
        before_performance.returns.twr.period,
        after_performance.returns.twr.period
    );
    assert!(harness.projections.pending_markers().unwrap().is_empty());
}

#[tokio::test]
async fn native_lots_and_disposals_match_a_fresh_build_after_revaluation() {
    let s: Scenario = serde_yaml::from_str(r#"
id: NATIVE-STORED
title: Currency facts for a closed lot
policy: {base_currency: CAD, timezone: UTC, as_of: 2026-01-07}
accounts: [{id: acc, currency: USD}]
assets: [{id: fund, quote_ccy: EUR}]
activities:
  - {id: dep, account: acc, type: DEPOSIT, date: 2026-01-01T09:00:00Z, amount: 500, currency: USD}
  - {id: buy, account: acc, type: BUY, asset: fund, date: 2026-01-01T10:00:00Z, currency: EUR, quantity: 10, unit_price: 10, fee: 2, amount: 100, fx_rate: 1.2}
  - {id: roc, account: acc, type: DIVIDEND, subtype: RETURN_OF_CAPITAL, date: 2026-01-02T10:00:00Z, asset: fund, amount: 10, currency: EUR}
  - {id: sell, account: acc, type: SELL, asset: fund, date: 2026-01-04T10:00:00Z, currency: EUR, quantity: 5, unit_price: 12, amount: 60, fx_rate: 1.25}
  - {id: close, account: acc, type: SELL, asset: fund, date: 2026-01-05T10:00:00Z, currency: EUR, quantity: 5, unit_price: 12, amount: 60, fx_rate: 1.25}
quotes:
  - {asset: fund, day: 2026-01-01, close: 10, currency: EUR}
  - {asset: fund, day: 2026-01-04, close: 12, currency: EUR}
fx_rates:
  - {from: EUR, to: USD, day: 2026-01-01, rate: 1.2}
  - {from: EUR, to: USD, day: 2026-01-02, rate: 1.3}
  - {from: USD, to: CAD, day: 2026-01-01, rate: 1.5}
"#).unwrap();
    let facts = s.facts();
    let h = harness(facts.clone()).await;
    let run = h
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    assert!(run.failures.is_empty(), "{:?}", run.failures);
    // A later cash activity only rewrites the tail of the history.
    let mut later = facts.activities[0].clone();
    later.id = "later".into();
    later.activity_date += chrono::Duration::days(6);
    let added_on = later.activity_date.date_naive();
    h.change_activities(vec![later], vec![], &[], &facts.activities);
    let run = h
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    assert!(run.failures.is_empty());
    assert!(matches!(
        plan_of(&run, "acc"),
        Some(RebuildPlan::Refold { from }) if from > GENESIS
    ));
    assert_eq!(h.rows("acc").last().unwrap().valuation_date, added_on);
    let engine = rows::measure_engine(&h.sources, &["acc".into()], "USD", "UTC", added_on).unwrap();
    let bundle = engine.project().unwrap();
    let lots = engine.lots(&bundle);
    let disposals = bundle.disposals;
    assert_eq!(lots.len(), 1);
    assert!(lots[0].is_closed());
    assert_eq!(lots[0].fee_allocated_base, dec!(2.4));
    assert_eq!(disposals.len(), 2);
    h.store.mark(MarkerScope::Prices("fund".into()), GENESIS);
    let run = h
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    assert!(matches!(
        plan_of(&run, "acc"),
        Some(RebuildPlan::Revalue { .. })
    ));
    let native = rows::account_series(&h.rows("acc")).unwrap();
    *h.base_currency.write().unwrap() = "USD".to_string();
    h.coordinator
        .run_job(
            PortfolioJobRequest {
                force_full: true,
                ..request()
            },
            &SilentObserver,
        )
        .await
        .unwrap();
    assert_eq!(native, rows::stored_series(&h.rows("acc")));
    assert_eq!(
        lots,
        rows::stored_lots(&h.lot_repo.get_all_lots_for_account("acc").await.unwrap())
    );
    assert_eq!(
        disposals,
        rows::stored_disposals(
            &h.lot_repo
                .get_lot_disposals_for_account("acc")
                .await
                .unwrap()
        )
    );
}

#[tokio::test]
async fn missing_native_day_is_unavailable_and_does_not_block_portfolio_revaluation() {
    let s: Scenario = serde_yaml::from_str(r#"
id: NATIVE-MISSING
title: Missing supplementary facts
policy: {base_currency: CAD, timezone: UTC, as_of: 2026-01-03}
accounts: [{id: foreign, currency: USD}, {id: local, currency: CAD}]
assets: [{id: fund, quote_ccy: USD}]
activities:
  - {id: a, account: foreign, type: BUY, asset: fund, date: 2026-01-01T10:00:00Z, currency: USD, quantity: 1, unit_price: 10, amount: 10}
  - {id: b, account: local, type: BUY, asset: fund, date: 2026-01-01T10:00:00Z, currency: USD, quantity: 1, unit_price: 10, amount: 10}
quotes:
  - {asset: fund, day: 2026-01-01, close: 10, currency: USD}
fx_rates:
  - {from: USD, to: CAD, day: 2026-01-01, rate: 1.5}
"#).unwrap();
    let h = harness(s.facts()).await;
    h.coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    let mut rows = h.rows("foreign");
    rows[0].account_performance = None;
    h.valuation_repo
        .replace_valuations_for_account("foreign", None, &rows)
        .await
        .unwrap();
    assert!(rows::account_series(&h.rows("foreign")).is_err());
    let mut local = h.rows("local");
    let expected = local[0].total_value;
    local[0].total_value += dec!(1);
    h.valuation_repo
        .replace_valuations_for_account("local", None, &local)
        .await
        .unwrap();
    h.store.mark(MarkerScope::Prices("fund".into()), GENESIS);
    let run = h
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    assert!(run.failures.is_empty());
    assert!(matches!(
        plan_of(&run, "local"),
        Some(RebuildPlan::Revalue { .. })
    ));
    assert!(rows::account_series(&h.rows("foreign")).is_ok());
    assert_eq!(h.rows("local")[0].total_value, expected);
}

fn cash_receiver() -> Scenario {
    // The receiver has no position actions even though its cash transfer
    // links it to a sender with a security lot.
    serde_yaml::from_str(r#"
id: NATIVE-CASH-RECEIVER
title: Cash sent by an account with investments
policy: {base_currency: CAD, timezone: UTC, as_of: 2026-01-05}
accounts: [{id: sender, currency: CAD}, {id: receiver, currency: USD}]
assets: [{id: fund, quote_ccy: CAD}]
activities:
  - {id: dep, account: sender, type: DEPOSIT, date: 2026-01-01T09:00:00Z, amount: 500, currency: CAD}
  - {id: buy, account: sender, type: BUY, asset: fund, date: 2026-01-01T10:00:00Z, currency: CAD, quantity: 1, unit_price: 10, amount: 10}
  - {id: out, account: sender, type: TRANSFER_OUT, date: 2026-01-02T09:00:00Z, amount: 130, currency: CAD, source_group_id: pair}
  - {id: in, account: receiver, type: TRANSFER_IN, date: 2026-01-02T10:00:00Z, amount: 100, currency: USD, source_group_id: pair}
  - {id: interest, account: receiver, type: INTEREST, date: 2026-01-04T10:00:00Z, amount: 2, currency: USD}
quotes: [{asset: fund, day: 2026-01-01, close: 10, currency: CAD}]
fx_rates: [{from: USD, to: CAD, day: 2026-01-01, rate: 1.3}]
"#).unwrap()
}

#[tokio::test]
async fn pending_transfer_partner_blocks_native_history_and_summary_until_recalculation() {
    use crate::portfolio::performance::{
        PerformanceService, PerformanceServiceTrait, PerformanceSummaryProfile,
    };
    let h = harness(cash_receiver().facts()).await;
    h.coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    let receiver = h.sources.accounts.get_by_id("receiver").unwrap();
    let service = PerformanceService::new(
        h.base_currency.clone(),
        h.timezone.clone(),
        h.sources.clone(),
        h.valuation_repo.clone(),
        h.lot_repo.clone(),
        Arc::new(InMemorySettings::default()),
    );
    let read = |profile| service.account_performance(&receiver, None, None, profile);
    let expected = read(None).await.unwrap().summary.amount;
    h.store.mark(MarkerScope::Account("sender".into()), GENESIS);
    for profile in [None, Some(PerformanceSummaryProfile::Summary)] {
        let error = read(profile).await.unwrap_err();
        assert_eq!(
            error.public_error().error_code,
            "ACCOUNT_PERFORMANCE_PENDING"
        );
    }
    h.coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    assert_eq!(read(None).await.unwrap().summary.amount, expected);
}

#[tokio::test]
async fn native_history_matches_portfolio_in_account_currency() {
    use crate::portfolio::performance::{PerformanceService, PerformanceServiceTrait};
    let mut count = 0;
    let generated = crate::test_support::generate::scenario_yamls()
        .map(|yaml| serde_yaml::from_str::<Scenario>(&yaml).unwrap());
    for scenario in load_all_scenarios()
        .into_iter()
        .filter(|s| s.is_parity_eligible())
        .chain([cash_receiver(), adjustment_without_portfolio_fx()])
        .chain(generated)
    {
        let facts = scenario.facts();
        for account in facts
            .accounts
            .iter()
            .filter(|a| !a.is_archived && a.currency != facts.base_currency)
        {
            let mut expected = facts.clone();
            expected.base_currency = account.currency.clone();
            // A holdings snapshot supplies user observations in both currencies.
            // The reference portfolio must receive its own base amounts.
            for snapshot in expected
                .observed_snapshots
                .iter_mut()
                .filter(|s| s.account_id == account.id)
            {
                snapshot.base_currency = Some(account.currency.clone());
                snapshot.net_contribution_base = snapshot.net_contribution;
                snapshot.cash_total_base_currency = snapshot.cash_total_account_currency;
                for position in snapshot.positions.values_mut() {
                    position.cost_basis_base = position.cost_basis_account;
                }
            }
            let read = |input, native: bool| async move {
                let h = harness(input).await;
                let report = h
                    .coordinator
                    .run_job(request(), &SilentObserver)
                    .await
                    .unwrap();
                assert!(report.failures.is_empty());
                let service = PerformanceService::new(
                    h.base_currency.clone(),
                    h.timezone.clone(),
                    h.sources.clone(),
                    h.valuation_repo.clone(),
                    h.lot_repo.clone(),
                    Arc::new(InMemorySettings::default()),
                );
                if native {
                    service
                        .account_performance(account, None, None, None)
                        .await
                        .unwrap()
                } else {
                    service
                        .calculate_performance_history(
                            "account",
                            &account.id,
                            None,
                            None,
                            None,
                            None,
                        )
                        .await
                        .unwrap()
                }
            };
            let actual = read(facts.clone(), true).await;
            let fresh = read(expected, false).await;
            assert_eq!(actual, fresh, "{}", scenario.id);
            count += 1;
        }
    }
    assert!(count > 0);
    eprintln!("Verified {count} foreign account histories");
}

#[tokio::test]
async fn native_return_of_capital_can_realize_in_only_one_currency() {
    use crate::portfolio::performance::{PerformanceService, PerformanceServiceTrait};
    for (currency, realized, gain) in [("USD", dec!(0), dec!(5)), ("EUR", dec!(10), dec!(16.5))] {
        let scenario: Scenario = serde_yaml::from_str(&format!(r#"
id: NATIVE-ROC
title: A full distribution creates a disposal in only one reporting currency
policy: {{base_currency: CAD, timezone: UTC, as_of: 2026-01-03}}
accounts: [{{id: acc, currency: USD}}]
assets: [{{id: fund, quote_ccy: {currency}}}]
activities:
  - {{id: deposit, account: acc, type: DEPOSIT, amount: 100, currency: {currency}, date: 2026-01-01T09:00:00Z}}
  - {{id: buy, account: acc, type: BUY, asset: fund, quantity: 1, unit_price: 100, amount: 100, currency: {currency}, date: 2026-01-01T10:00:00Z}}
  - {{id: roc, account: acc, type: DIVIDEND, subtype: RETURN_OF_CAPITAL, asset: fund, amount: 100, currency: {currency}, date: 2026-01-03T10:00:00Z}}
quotes:
  - {{asset: fund, day: 2026-01-01, close: 100, currency: {currency}}}
  - {{asset: fund, day: 2026-01-03, close: 5, currency: {currency}}}
fx_rates:
  - {{from: USD, to: CAD, day: 2026-01-01, rate: 1.30}}
  - {{from: USD, to: CAD, day: 2026-01-03, rate: 1.40}}
  - {{from: EUR, to: USD, day: 2026-01-01, rate: 1.20}}
  - {{from: EUR, to: USD, day: 2026-01-03, rate: 1.30}}
  - {{from: EUR, to: CAD, day: 2026-01-01, rate: 1.50}}
  - {{from: EUR, to: CAD, day: 2026-01-03, rate: 1.50}}
"#)).unwrap();
        let h = harness(scenario.facts()).await;
        let run = h
            .coordinator
            .run_job(request(), &SilentObserver)
            .await
            .unwrap();
        assert!(run.failures.is_empty(), "{:?}", run.failures);
        let service = PerformanceService::new(
            h.base_currency.clone(),
            h.timezone.clone(),
            h.sources.clone(),
            h.valuation_repo.clone(),
            h.lot_repo.clone(),
            Arc::new(InMemorySettings::default()),
        );
        let account = h.sources.accounts.get_by_id("acc").unwrap();
        let result = service
            .account_performance(&account, None, None, None)
            .await
            .unwrap();
        assert_eq!(result.attribution.realized_pnl, realized);
        assert_eq!(result.summary.amount, Some(gain));
    }
}

#[tokio::test]
async fn native_revaluation_keeps_historical_contributions_at_market_fx() {
    let s: Scenario = serde_yaml::from_str(r#"
id: NATIVE-CASH
title: A later price update must preserve third-currency cash flows
policy: {base_currency: CAD, timezone: UTC, as_of: 2026-01-05}
accounts: [{id: acc, currency: USD}]
assets: [{id: fund, quote_ccy: USD}]
activities:
  - {id: dep, account: acc, type: DEPOSIT, date: 2026-01-01T09:00:00Z, amount: 100, currency: EUR, fx_rate: 1.25}
  - {id: buy, account: acc, type: BUY, asset: fund, date: 2026-01-01T10:00:00Z, currency: USD, quantity: 1, unit_price: 10, amount: 10}
  - {id: out, account: acc, type: WITHDRAWAL, date: 2026-01-02T09:00:00Z, amount: 10, currency: EUR, fx_rate: 1.25}
quotes:
  - {asset: fund, day: 2026-01-01, close: 10, currency: USD}
fx_rates:
  - {from: EUR, to: USD, day: 2026-01-01, rate: 1.2}
  - {from: USD, to: CAD, day: 2026-01-01, rate: 1.5}
"#).unwrap();
    let h = harness(s.facts()).await;
    let run = h
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    assert!(run.failures.is_empty());
    let before = rows::account_series(&h.rows("acc")).unwrap();
    let days = &before[&engine::model::AccountId::new("acc")].days;
    assert_eq!(days.last().unwrap().net_contribution_base, dec!(108));
    h.store
        .mark(MarkerScope::Prices("fund".into()), days[3].date);
    let run = h
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    assert!(run.failures.is_empty());
    assert!(matches!(
        plan_of(&run, "acc"),
        Some(RebuildPlan::Revalue { .. })
    ));
    let after = rows::account_series(&h.rows("acc")).unwrap();
    assert_eq!(
        after[&engine::model::AccountId::new("acc")]
            .days
            .last()
            .unwrap()
            .net_contribution_base,
        dec!(108)
    );
    assert_eq!(before, after);
}

#[tokio::test]
async fn native_revaluation_matches_a_fresh_build_after_a_transfer_or_holdings_change() {
    for (fixture, account, expected_inflow) in [
        ("NOM-TXF-02", "acc-b", dec!(1100)),
        ("PERF-HOLD-01", "acc-h", dec!(300)),
    ] {
        let mut facts = scenario(fixture).facts();
        facts.base_currency = "CAD".into();
        if fixture == "NOM-TXF-02" {
            facts
                .accounts
                .iter_mut()
                .find(|a| a.id == "acc-a")
                .unwrap()
                .currency = "CAD".into();
        }
        let first = facts.quotes[0].clone();
        facts.fx_rates.push(crate::fx::ExchangeRate {
            id: "usd-cad".into(),
            from_currency: "USD".into(),
            to_currency: "CAD".into(),
            rate: dec!(1.3),
            source: "MANUAL".into(),
            timestamp: first.timestamp - chrono::Duration::days(2),
        });
        let live = harness(facts.clone()).await;
        let report = live
            .coordinator
            .run_job(request(), &SilentObserver)
            .await
            .unwrap();
        assert!(report.failures.is_empty());
        let mut late = first;
        late.id = "late".into();
        late.timestamp += chrono::Duration::days(8);
        late.close = dec!(125);
        live.add_quotes(vec![late.clone()]);
        let report = live
            .coordinator
            .run_job(request(), &SilentObserver)
            .await
            .unwrap();
        assert!(report.failures.is_empty());
        assert!(matches!(
            plan_of(&report, account),
            Some(RebuildPlan::Revalue { .. })
        ));
        facts.quotes.push(late);
        let fresh = harness(facts).await;
        let report = fresh
            .coordinator
            .run_job(request(), &SilentObserver)
            .await
            .unwrap();
        assert!(report.failures.is_empty());
        let actual = rows::account_series(&live.rows(account)).unwrap();
        assert_eq!(actual, rows::account_series(&fresh.rows(account)).unwrap());
        let days = &actual[&engine::model::AccountId::new(account)].days;
        assert!(
            days.iter().any(|d| d.flow.inflow_base == expected_inflow),
            "{fixture}"
        );
    }
}

fn adjustment_without_portfolio_fx() -> Scenario {
    serde_yaml::from_str(r#"
id: NATIVE-NOTIONAL
title: Adjustment has an execution rate into USD but no EUR to CAD rate
policy: {base_currency: CAD, timezone: UTC, as_of: 2026-01-04}
accounts: [{id: acc, currency: USD}]
assets: [{id: fund, quote_ccy: USD}]
activities:
  - {id: dep, account: acc, type: DEPOSIT, date: 2026-01-01T09:00:00Z, amount: 100, currency: USD}
  - {id: buy, account: acc, type: BUY, asset: fund, date: 2026-01-01T10:00:00Z, currency: USD, quantity: 1, unit_price: 100, amount: 100}
  - {id: nd, account: acc, type: ADJUSTMENT, subtype: NOTIONAL_DISTRIBUTION, date: 2026-01-02T10:00:00Z, asset: fund, quantity: 0, unit_price: 0, amount: 10, currency: EUR, fx_rate: 2}
quotes: [{asset: fund, day: 2026-01-01, close: 100, currency: USD}]
fx_rates: [{from: USD, to: CAD, day: 2026-01-01, rate: 1.3}]
"#).unwrap()
}

#[tokio::test]
async fn native_basis_preserves_an_adjustment_without_portfolio_fx() {
    use crate::portfolio::performance::{PerformanceService, PerformanceServiceTrait};

    // The broker's EUR/USD rate books the adjustment at USD 20. Without
    // EUR/CAD the portfolio rejects it and keeps its original USD 100 basis.
    let h = harness(adjustment_without_portfolio_fx().facts()).await;
    let account = h.sources.accounts.get_by_id("acc").unwrap();
    let service = PerformanceService::new(
        h.base_currency.clone(),
        h.timezone.clone(),
        h.sources.clone(),
        h.valuation_repo.clone(),
        h.lot_repo.clone(),
        Arc::new(InMemorySettings::default()),
    );
    for revalue in [false, true] {
        if revalue {
            h.store.mark(MarkerScope::Prices("fund".into()), GENESIS);
        }
        let run = h
            .coordinator
            .run_job(request(), &SilentObserver)
            .await
            .unwrap();
        assert!(run.failures.is_empty());
        if revalue {
            assert!(matches!(
                plan_of(&run, "acc"),
                Some(RebuildPlan::Revalue { .. })
            ));
        }
        let stored = h.rows("acc");
        assert_eq!(stored.last().unwrap().cost_basis, dec!(100));
        let native = rows::account_series(&stored).unwrap();
        let day = native[&engine::model::AccountId::new("acc")]
            .days
            .last()
            .unwrap();
        assert_eq!(day.cost_basis_base, dec!(120));
        assert_eq!(day.book_basis_base, dec!(120));
        let result = service
            .account_performance(&account, None, None, None)
            .await
            .unwrap();
        assert_eq!(result.attribution.unrealized_pnl_change, dec!(-20));
        assert_eq!(result.summary.amount, Some(dec!(-20)));
    }
}

#[tokio::test]
async fn account_performance_waits_for_a_pending_sale() {
    use crate::portfolio::performance::{PerformanceService, PerformanceServiceTrait};
    let scenario: Scenario = serde_yaml::from_str(r#"
id: NATIVE-PENDING-SALE
title: A sale entered before the next calculation
policy: {base_currency: CAD, timezone: UTC, as_of: 2026-01-04}
accounts: [{id: acc, currency: USD}]
assets: [{id: fund, quote_ccy: USD}]
activities:
  - {id: dep, account: acc, type: DEPOSIT, date: 2026-01-01T09:00:00Z, amount: 100, currency: USD}
  - {id: buy, account: acc, type: BUY, asset: fund, date: 2026-01-01T10:00:00Z, currency: USD, quantity: 1, unit_price: 100, amount: 100}
  - {id: sale, account: acc, type: SELL, asset: fund, date: 2026-01-03T10:00:00Z, currency: USD, quantity: 1, unit_price: 120, amount: 120}
quotes: [{asset: fund, day: 2026-01-01, close: 100, currency: USD}, {asset: fund, day: 2026-01-03, close: 115, currency: USD}]
fx_rates: [{from: USD, to: CAD, day: 2026-01-01, rate: 1.3}]
"#).unwrap();
    let mut facts = scenario.facts();
    let sale = facts.activities.pop().unwrap();
    let h = harness(facts.clone()).await;
    let account = h.sources.accounts.get_by_id("acc").unwrap();
    let service = PerformanceService::new(
        h.base_currency.clone(),
        h.timezone.clone(),
        h.sources.clone(),
        h.valuation_repo.clone(),
        h.lot_repo.clone(),
        Arc::new(InMemorySettings::default()),
    );
    h.coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    let read = || service.account_performance(&account, None, None, None);
    // A pending price update alone does not introduce a new disposal.
    h.store.mark(MarkerScope::Prices("fund".into()), GENESIS);
    assert_eq!(read().await.unwrap().summary.amount, Some(dec!(15)));
    h.change_activities(vec![sale], vec![], &[], &facts.activities);
    let pending = read().await.unwrap_err();
    assert_eq!(
        pending.public_error().error_code,
        "ACCOUNT_PERFORMANCE_PENDING"
    );
    service
        .calculate_performance_history("account", "acc", None, None, None, None)
        .await
        .unwrap();
    h.coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    let result = read().await.unwrap();
    assert_eq!(result.summary.amount, Some(dec!(20)));
    assert_eq!(result.attribution.realized_pnl, dec!(20));
}

#[tokio::test]
async fn a_summary_batch_reports_an_account_in_its_own_currency_as_its_page_does() {
    use crate::portfolio::performance::{
        calculate_performance_summary_batch_for_accounts, PerformanceService,
        PerformanceServiceTrait, PerformanceSummaryBatchScope, PerformanceSummaryProfile,
        ReportingCurrency,
    };
    use std::collections::HashMap;
    let scenario: Scenario = serde_yaml::from_str(r#"
id: NATIVE-BATCH-ACCOUNT-CURRENCY
title: A USD account in a CAD portfolio, on the dashboard and on its own page
policy: {base_currency: CAD, timezone: UTC, as_of: 2026-01-04}
accounts: [{id: acc, currency: USD}]
assets: [{id: fund, quote_ccy: USD}]
activities:
  - {id: dep, account: acc, type: DEPOSIT, date: 2026-01-01T09:00:00Z, amount: 100, currency: USD}
  - {id: buy, account: acc, type: BUY, asset: fund, date: 2026-01-01T10:00:00Z, currency: USD, quantity: 1, unit_price: 100, amount: 100}
quotes: [{asset: fund, day: 2026-01-01, close: 100, currency: USD}, {asset: fund, day: 2026-01-03, close: 115, currency: USD}]
fx_rates: [{from: USD, to: CAD, day: 2026-01-01, rate: 1.3}, {from: USD, to: CAD, day: 2026-01-03, rate: 1.4}]
"#).unwrap();
    let h = harness(scenario.facts()).await;
    let account = h.sources.accounts.get_by_id("acc").unwrap();
    let service = Arc::new(PerformanceService::new(
        h.base_currency.clone(),
        h.timezone.clone(),
        h.sources.clone(),
        h.valuation_repo.clone(),
        h.lot_repo.clone(),
        Arc::new(InMemorySettings::default()),
    ));
    h.coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    let profile = PerformanceSummaryProfile::Dashboard;
    let scope = |reporting_currency| PerformanceSummaryBatchScope {
        account_ids: vec!["acc".to_string()],
        reporting_currency,
    };
    let batch = calculate_performance_summary_batch_for_accounts(
        Arc::clone(&service),
        vec![scope(Some(ReportingCurrency::Account)), scope(None)],
        HashMap::from([("acc".to_string(), account.clone())]),
        "CAD".to_string(),
        None,
        None,
        profile,
    )
    .await;
    assert_eq!(batch.failed_scope_count, 0);

    let own_page = service
        .account_performance(&account, None, None, Some(profile))
        .await
        .unwrap();
    let in_account = &batch.results["accounts:acc|account"];
    assert_eq!(in_account, &own_page);
    assert_eq!(in_account.summary.amount, Some(dec!(15)));

    // The same account in the base currency keeps its key and its figures.
    let accounts = ["acc".to_string()];
    let in_base = service
        .calculate_performance_summary_for_accounts(
            "accounts:acc",
            &accounts,
            "CAD",
            &HashMap::from([("acc".to_string(), account.tracking_mode)]),
            &HashMap::from([("acc".to_string(), account.account_type.clone())]),
            None,
            None,
            profile,
        )
        .await
        .unwrap();
    assert_eq!(&batch.results["accounts:acc"], &in_base);
    assert_ne!(in_base.summary.amount, in_account.summary.amount);

    // A repeated id shares the key, so it must get the same answer. A scope that
    // also names an excluded account is not one account, so it fails alone.
    let in_own = |ids: &[&str]| PerformanceSummaryBatchScope {
        account_ids: ids.iter().map(|id| id.to_string()).collect(),
        reporting_currency: Some(ReportingCurrency::Account),
    };
    let checked = calculate_performance_summary_batch_for_accounts(
        Arc::clone(&service),
        vec![in_own(&["acc", "acc"]), in_own(&["acc", "gone"])],
        HashMap::from([("acc".to_string(), account.clone())]),
        "CAD".to_string(),
        None,
        None,
        profile,
    )
    .await;
    assert_eq!(checked.failed_scope_count, 1);
    assert_eq!(&checked.results["accounts:acc|account"], &own_page);
    assert_eq!(
        checked.results["accounts:acc,gone|account"].summary.amount,
        None
    );

    // While the account waits for a recalculation, its page is told so, and the
    // batch says the same, so the dashboard can keep its last figure.
    h.store.mark(MarkerScope::Account("acc".into()), GENESIS);
    let pending = calculate_performance_summary_batch_for_accounts(
        Arc::clone(&service),
        vec![scope(Some(ReportingCurrency::Account)), scope(None)],
        HashMap::from([("acc".to_string(), account.clone())]),
        "CAD".to_string(),
        None,
        None,
        profile,
    )
    .await;
    let waiting = &pending.results["accounts:acc|account"];
    // It describes itself as the account's own result does.
    assert_eq!(waiting.scope, own_page.scope);
    assert_eq!(waiting.scope.currency, "USD");
    let returns = &waiting.returns;
    for view in [
        &returns.twr,
        &returns.money_weighted,
        &returns.return_on_cost,
    ] {
        assert_eq!(
            view.unavailable_reason_code.as_deref(),
            Some(crate::errors::ACCOUNT_PERFORMANCE_PENDING)
        );
    }
    assert_eq!(
        service
            .account_performance(&account, None, None, Some(profile))
            .await
            .unwrap_err()
            .public_error()
            .error_code,
        crate::errors::ACCOUNT_PERFORMANCE_PENDING
    );
    let base_returns = &pending.results["accounts:acc"].returns;
    assert_ne!(
        base_returns.twr.unavailable_reason_code.as_deref(),
        Some(crate::errors::ACCOUNT_PERFORMANCE_PENDING)
    );
}
