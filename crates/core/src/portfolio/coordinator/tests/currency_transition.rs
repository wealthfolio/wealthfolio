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

    *harness.base_currency.write().unwrap() = "CAD".to_string();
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
    let lots =
        rows::account_lots(&h.lot_repo.get_all_lots_for_account("acc").await.unwrap()).unwrap();
    let disposals = rows::account_disposals(
        &h.lot_repo
            .get_lot_disposals_for_account("acc")
            .await
            .unwrap(),
    )
    .unwrap();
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
async fn missing_native_lot_does_not_block_portfolio_revaluation() {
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
    let mut lots = h
        .lot_repo
        .get_all_lots_for_account("foreign")
        .await
        .unwrap();
    assert!(lots[0].account_performance.take().is_some());
    h.lot_repo
        .replace_lots_for_account("foreign", &lots)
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
    assert!(rows::account_series(&h.rows("foreign")).is_err());
}
