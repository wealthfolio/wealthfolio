//! A bounded transaction window covering inception includes the opening day's
//! gain, just like ALL. Transaction TWR/MWR still use the stored daily endpoints.
#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]

mod support;

use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use support::*;
use wealthfolio_portfolio_engine::model::{
    AccountId, ActivityId, Amounts, AmountsPart, Currency, FlowKnowledge, PerformanceResult,
    QualityNote, QualityStatus, SummaryStatus, TrackingMode, UnclassifiedTransfer, ValueStatus,
};
use wealthfolio_portfolio_engine::{
    measure_account, measure_price_series_replayed, measure_scope, scope_cash_flows,
    MeasureProfile, RiskFreeRate, Window,
};

const REPORT: &str = r#"
id: PERFORMANCE-WINDOW-INCEPTION
policy: { base_currency: USD, timezone: UTC, as_of: 2026-10-30 }
accounts:
  - { id: acc, currency: USD }
assets:
  - { id: vt, quote_ccy: USD }
activities:
  - { id: dep, account: acc, type: DEPOSIT, date: 2026-01-30T07:12:00Z, amount: 1000 }
  - { id: buy, account: acc, type: BUY, date: 2026-01-30T07:12:00Z, asset: vt, quantity: 1, unit_price: 50, amount: 50 }
quotes:
  - { asset: vt, day: 2026-01-30, close: 145.45 }
  - { asset: vt, day: 2026-10-30, close: 157.97 }
"#;

fn pipeline(yaml: &str) -> Pipeline {
    Pipeline::from_scenario(&serde_yaml::from_str::<Scenario>(yaml).unwrap())
}

fn window(start: Option<&str>) -> Window {
    Window {
        start: start.map(|date| date.parse().unwrap()),
        end: Some("2026-10-30".parse().unwrap()),
    }
}

fn account(p: &Pipeline, id: &str, window: Window) -> PerformanceResult {
    let lots = p.lots();
    measure_account(
        &p.measure_inputs(&lots),
        &AccountId::new(id),
        window,
        MeasureProfile::Full,
        true,
    )
    .unwrap()
}

fn scope(p: &Pipeline, ids: &[&str], window: Window) -> PerformanceResult {
    let lots = p.lots();
    measure_scope(
        &p.measure_inputs(&lots),
        "portfolio",
        &ids.iter().copied().map(AccountId::new).collect::<Vec<_>>(),
        window,
        MeasureProfile::Full,
        true,
    )
    .unwrap()
}

fn assert_gain(result: &PerformanceResult, amount: Decimal) {
    assert_eq!(result.summary.amount_status, SummaryStatus::Complete);
    assert_eq!(result.summary.amount, Some(amount));
    assert_eq!(result.attribution.pnl(), amount);
    assert_eq!(result.attribution.residual, Decimal::ZERO);
    assert!(
        !result.data_quality.warnings.iter().any(|note| matches!(
            note,
            QualityNote::AttributionIncomplete { .. }
                | QualityNote::MixedAttributionUnreconciled { .. }
        )),
        "{:?}",
        result.data_quality
    );
}

#[test]
fn full_history_ranges_include_the_first_day_gain_without_changing_returns() {
    // Quotes are constructed from the reported difference, not reporter data.
    let p = pipeline(REPORT);
    for all in [
        account(&p, "acc", window(None)),
        scope(&p, &["acc"], window(None)),
    ] {
        assert_gain(&all, dec!(107.97));
        assert_eq!(all.returns.twr.period, Some(dec!(0.01142909)));
        for start in ["2021-10-30", "2025-10-30", "2026-01-30"] {
            for bounded in [
                account(&p, "acc", window(Some(start))),
                scope(&p, &["acc"], window(Some(start))),
            ] {
                assert_gain(&bounded, dec!(107.97));
                assert_eq!(bounded.attribution, all.attribution);
                assert_eq!(bounded.returns, all.returns);
                assert_eq!(bounded.risk, all.risk);
                assert_eq!(bounded.period_start, all.period_start);
                assert_eq!(bounded.period_end, all.period_end);
            }
        }
    }
    for bounded in [
        account(&p, "acc", window(Some("2026-02-01"))),
        scope(&p, &["acc"], window(Some("2026-02-01"))),
    ] {
        assert_gain(&bounded, dec!(12.52));
        assert_eq!(bounded.attribution.contributions, Decimal::ZERO);
    }
}

#[test]
fn summaries_and_history_use_the_same_baseline_and_respect_the_end_date() {
    let p = pipeline(REPORT);
    let lots = p.lots();
    let inputs = p.measure_inputs(&lots);
    let id = AccountId::new("acc");
    for (end, expected) in [("2026-02-01", dec!(95.45)), ("2026-10-30", dec!(107.97))] {
        for start in [None, Some("2021-10-30"), Some("2026-01-30")] {
            let window = Window {
                start: start.map(|date| date.parse().unwrap()),
                end: Some(end.parse().unwrap()),
            };
            for profile in [MeasureProfile::Full, MeasureProfile::Summary] {
                for result in [
                    measure_account(&inputs, &id, window, profile, false).unwrap(),
                    measure_scope(
                        &inputs,
                        "portfolio",
                        std::slice::from_ref(&id),
                        window,
                        profile,
                        false,
                    )
                    .unwrap(),
                ] {
                    assert_gain(&result, expected);
                    assert_eq!(result.attribution.contributions, dec!(1000));
                    assert_eq!(result.period_end, window.end);
                }
            }
        }
    }
}

#[test]
fn opening_income_trade_charges_and_realized_gain_are_attributed_once() {
    let p = pipeline(
        r#"
id: PERFORMANCE-WINDOW-CHARGES
policy: { base_currency: USD, timezone: UTC, as_of: 2026-10-30 }
accounts:
  - { id: acc, currency: USD }
assets:
  - { id: vt, quote_ccy: USD }
activities:
  - { id: dep, account: acc, type: DEPOSIT, date: 2026-01-30T07:00:00Z, amount: 1000 }
  - { id: buy, account: acc, type: BUY, date: 2026-01-30T08:00:00Z, asset: vt, quantity: 2, unit_price: 50, amount: 110, fee: 6, tax: 4 }
  - { id: sell, account: acc, type: SELL, date: 2026-01-30T09:00:00Z, asset: vt, quantity: 1, unit_price: 100, amount: 97, fee: 2, tax: 1 }
  - { id: income, account: acc, type: DIVIDEND, date: 2026-01-30T10:00:00Z, asset: vt, amount: 15, tax: 5 }
quotes:
  - { asset: vt, day: 2026-01-30, close: 145.45 }
  - { asset: vt, day: 2026-10-30, close: 157.97 }
"#,
    );
    // Ending cash 1000 - 110 + 97 + 15 = 1002; security 157.97.
    for start in [None, Some("2021-10-30"), Some("2026-01-30")] {
        for result in [
            account(&p, "acc", window(start)),
            scope(&p, &["acc"], window(start)),
        ] {
            assert_gain(&result, dec!(159.97));
            assert_eq!(result.attribution.contributions, dec!(1000));
            assert_eq!(result.attribution.income, dec!(20));
            assert_eq!(result.attribution.realized_pnl, dec!(50));
            assert_eq!(result.attribution.unrealized_pnl_change, dec!(107.97));
            assert_eq!(result.attribution.fees, dec!(8));
            assert_eq!(result.attribution.taxes, dec!(10));
        }
    }
    for result in [
        account(&p, "acc", window(Some("2026-02-01"))),
        scope(&p, &["acc"], window(Some("2026-02-01"))),
    ] {
        assert_gain(&result, dec!(12.52));
        assert_eq!(result.attribution.income, Decimal::ZERO);
        assert_eq!(result.attribution.realized_pnl, Decimal::ZERO);
        assert_eq!(result.attribution.fees, Decimal::ZERO);
        assert_eq!(result.attribution.taxes, Decimal::ZERO);
    }
}

#[test]
fn staggered_accounts_do_not_double_count_later_opening_gains() {
    let p = pipeline(
        r#"
id: PERFORMANCE-WINDOW-STAGGERED
policy: { base_currency: USD, timezone: UTC, as_of: 2026-10-30 }
accounts:
  - { id: early, currency: USD }
  - { id: late, currency: USD }
assets:
  - { id: vt, quote_ccy: USD }
activities:
  - { id: dep-early, account: early, type: DEPOSIT, date: 2026-01-30T07:00:00Z, amount: 1000 }
  - { id: buy-early, account: early, type: BUY, date: 2026-01-30T08:00:00Z, asset: vt, quantity: 1, unit_price: 50, amount: 50 }
  - { id: dep-late, account: late, type: DEPOSIT, date: 2026-03-01T07:00:00Z, amount: 500 }
  - { id: buy-late, account: late, type: BUY, date: 2026-03-01T08:00:00Z, asset: vt, quantity: 1, unit_price: 100, amount: 100 }
quotes:
  - { asset: vt, day: 2026-01-30, close: 145.45 }
  - { asset: vt, day: 2026-10-30, close: 157.97 }
"#,
    );
    for start in [None, Some("2021-10-30"), Some("2026-01-30")] {
        let result = scope(&p, &["early", "late"], window(start));
        assert_gain(&result, dec!(165.94));
        assert_eq!(result.attribution.contributions, dec!(1500));
    }
    // Excludes early's opening 95.45; includes late's full 57.97 once.
    let within = scope(&p, &["early", "late"], window(Some("2026-02-01")));
    assert_gain(&within, dec!(70.49));
    assert_eq!(within.attribution.contributions, dec!(500));
    // A selected subset must use its own inception, not other accounts'.
    for start in ["2026-02-01", "2026-03-01"] {
        assert_gain(&scope(&p, &["late"], window(Some(start))), dec!(57.97));
    }
}

#[test]
fn mixed_scopes_fix_transaction_components_and_keep_holdings_rules() {
    let p = pipeline(
        r#"
id: PERFORMANCE-WINDOW-MIXED
policy: { base_currency: USD, timezone: UTC, as_of: 2026-10-30 }
accounts:
  - { id: acc, currency: USD }
  - { id: holdings, currency: USD, tracking_mode: HOLDINGS }
assets:
  - { id: vt, quote_ccy: USD }
  - { id: held, quote_ccy: USD }
activities:
  - { id: dep, account: acc, type: DEPOSIT, date: 2026-01-30T07:00:00Z, amount: 1000 }
  - { id: buy, account: acc, type: BUY, date: 2026-01-30T08:00:00Z, asset: vt, quantity: 1, unit_price: 50, amount: 50 }
quotes:
  - { asset: vt, day: 2026-01-30, close: 145.45 }
  - { asset: vt, day: 2026-10-30, close: 157.97 }
  - { asset: held, day: 2026-01-01, close: 200 }
  - { asset: held, day: 2026-10-30, close: 220 }
observed_snapshots:
  - { account: holdings, date: 2026-01-01, positions: [{ asset: held, quantity: 1, average_cost: 100 }], cash: {} }
"#,
    );
    let all = scope(&p, &["acc", "holdings"], window(None));
    assert_gain(&all, dec!(227.97)); // 107.97 transaction + 120 book gain.
                                     // Jan15 starts after holdings inception but before transaction inception.
    for start in ["2021-10-30", "2026-01-15", "2026-01-30"] {
        let bounded = scope(&p, &["acc", "holdings"], window(Some(start)));
        assert_gain(&bounded, dec!(127.97)); // 107.97 + 20 period gain.
        assert_eq!(bounded.attribution.contributions, dec!(1000));
        // A holdings account has no recorded deposits or withdrawals, so the
        // scope has neither a time-weighted nor a money-weighted return.
        assert_eq!(bounded.returns.twr.period, None);
        assert_eq!(bounded.returns.money_weighted.period, None);
        assert_eq!(
            bounded.returns.money_weighted.unavailable_reason,
            Some(QualityNote::MixedMoneyWeightedNotApplicable)
        );
        // Its one figure is ROI: (107.97 + 20) gain over (1000 contributed +
        // 200 holdings opening value) of capital, with no yearly rate.
        let roi = &bounded.returns.return_on_cost;
        assert_eq!(roi.period, Some(dec!(0.10664167)));
        assert_eq!(roi.annualized, None);
        assert!(roi.series.is_empty());
        assert!(bounded
            .data_quality
            .warnings
            .contains(&QualityNote::MixedSeriesUnavailable));
    }
    let within = scope(&p, &["acc", "holdings"], window(Some("2026-02-01")));
    assert_gain(&within, dec!(32.52));
    assert_eq!(
        within
            .returns
            .return_on_cost
            .series
            .last()
            .map(|point| point.value),
        within.returns.return_on_cost.period
    );
    assert!(!within
        .data_quality
        .warnings
        .contains(&QualityNote::MixedSeriesUnavailable));
    let lots = p.lots();
    let inputs = p.measure_inputs(&lots);
    let ids = [AccountId::new("acc"), AccountId::new("holdings")];
    for profile in [
        MeasureProfile::Full,
        MeasureProfile::Summary,
        MeasureProfile::Dashboard,
    ] {
        // Every profile counts the transactions' first-day gain when they
        // begin inside the window, so the Dashboard matches the account page.
        // A gain measured from inception cannot be drawn as a bounded series.
        let result = measure_scope(
            &inputs,
            "portfolio",
            &ids,
            window(Some("2026-01-15")),
            profile,
            profile == MeasureProfile::Dashboard,
        )
        .unwrap();
        assert_gain(&result, dec!(127.97));
        assert!(result.returns.return_on_cost.series.is_empty());
        assert_eq!(
            result
                .data_quality
                .warnings
                .contains(&QualityNote::MixedSeriesUnavailable),
            profile == MeasureProfile::Dashboard,
            "{profile:?}: only a series request reports the missing series"
        );
    }
    // Holdings-only retains the existing book-basis vs period distinction.
    assert_eq!(
        account(&p, "holdings", window(None)).summary.amount,
        Some(dec!(120))
    );
    for start in ["2021-10-30", "2026-01-01"] {
        assert_eq!(
            account(&p, "holdings", window(Some(start))).summary.amount,
            Some(dec!(20))
        );
        assert_eq!(
            scope(&p, &["holdings"], window(Some(start))).summary.amount,
            Some(dec!(20))
        );
    }
}

#[test]
fn inception_selection_preserves_unavailable_and_missing_history() {
    for first in [true, false] {
        let mut p = pipeline(REPORT);
        let days = &mut p.series.get_mut(&AccountId::new("acc")).unwrap().days;
        let index = if first { 0 } else { days.len() - 1 };
        days[index].value_status = ValueStatus::Unavailable;
        for result in [
            account(&p, "acc", window(Some("2021-10-30"))),
            scope(&p, &["acc"], window(Some("2021-10-30"))),
        ] {
            assert_eq!(result.summary.amount_status, SummaryStatus::Unavailable);
            assert_eq!(result.summary.amount, None);
            assert_eq!(result.returns.twr.period, None);
        }
    }
    let mut p = pipeline(REPORT);
    p.series.clear();
    for result in [
        account(&p, "acc", window(Some("2021-10-30"))),
        scope(&p, &["acc"], window(Some("2021-10-30"))),
    ] {
        assert_eq!(result.summary.amount_status, SummaryStatus::Unavailable);
        assert_eq!(result.summary.amount, None);
    }
}

#[test]
fn dashboard_counts_the_first_days_gain_like_the_account_page() {
    let p = pipeline(REPORT);
    let lots = p.lots();
    let inputs = p.measure_inputs(&lots);
    let id = AccountId::new("acc");
    for start in [None, Some("2021-10-30"), Some("2026-01-30")] {
        for result in [
            measure_account(
                &inputs,
                &id,
                window(start),
                MeasureProfile::Dashboard,
                false,
            )
            .unwrap(),
            measure_scope(
                &inputs,
                "portfolio",
                std::slice::from_ref(&id),
                window(start),
                MeasureProfile::Dashboard,
                false,
            )
            .unwrap(),
        ] {
            // 107.97 earned on the 1000 deposited, including the first day's
            // 95.45, as the full calculation reports it.
            assert_eq!(result.summary.amount, Some(dec!(107.97)));
        }
    }
}

#[test]
fn scope_cash_flows_follow_the_money_weighted_opening() {
    let mut p = pipeline(
        r#"
id: PERFORMANCE-WINDOW-REPLAY
policy: { base_currency: USD, timezone: UTC, as_of: 2026-10-30 }
accounts:
  - { id: acc, currency: USD }
assets:
  - { id: vt, quote_ccy: USD }
activities:
  - { id: dep, account: acc, type: DEPOSIT, date: 2026-01-30T07:00:00Z, amount: 1000 }
  - { id: buy, account: acc, type: BUY, date: 2026-01-30T08:00:00Z, asset: vt, quantity: 1, unit_price: 50, amount: 50 }
  - { id: dep2, account: acc, type: DEPOSIT, date: 2026-03-02T07:00:00Z, amount: 500 }
quotes:
  - { asset: vt, day: 2026-01-30, close: 145.45 }
  - { asset: vt, day: 2026-10-30, close: 157.97 }
"#,
    );
    let lots = p.lots();
    let inputs = p.measure_inputs(&lots);
    let ids = [AccountId::new("acc")];
    let day = |date: &str| date.parse::<chrono::NaiveDate>().unwrap();

    // From inception: the money contributed by the first close.
    let all = scope_cash_flows(&inputs, &ids, window(None))
        .unwrap()
        .unwrap();
    assert_eq!(all.opening_date, day("2026-01-30"));
    assert_eq!(all.opening_capital, dec!(1000));
    assert_eq!(all.flows, vec![(day("2026-03-02"), dec!(500), dec!(0))]);

    // After inception: the first close of the window (950 cash + 145.45).
    let later = scope_cash_flows(&inputs, &ids, window(Some("2026-02-15")))
        .unwrap()
        .unwrap();
    assert_eq!(later.opening_date, day("2026-02-15"));
    assert_eq!(later.opening_capital, dec!(1095.45));
    assert_eq!(later.flows, all.flows);

    // An unvalued opening close is not capital to replay: the scope's own
    // money-weighted return is unavailable there too.
    let days = &mut p.series.get_mut(&ids[0]).unwrap().days;
    let opening = days
        .iter()
        .position(|d| d.date == day("2026-02-15"))
        .unwrap();
    days[opening].value_status = ValueStatus::Unavailable;
    let lots = p.lots();
    let inputs = p.measure_inputs(&lots);
    let window = window(Some("2026-02-15"));
    assert_eq!(scope_cash_flows(&inputs, &ids, window).unwrap(), None);
    assert_eq!(
        measure_scope(&inputs, "acc", &ids, window, MeasureProfile::Full, false)
            .unwrap()
            .returns
            .money_weighted
            .period,
        None
    );
}

#[test]
fn a_scope_with_a_holdings_account_has_no_money_to_replay() {
    // Neither a holdings account nor a scope that includes one has a
    // money-weighted return: their flows are estimated from snapshots. A
    // benchmark has nothing of theirs to replay either.
    let p = pipeline(MIXED);
    let lots = p.lots();
    let inputs = p.measure_inputs(&lots);
    for ids in [vec!["holdings"], vec!["acc", "holdings"]] {
        let ids: Vec<AccountId> = ids.into_iter().map(AccountId::new).collect();
        for window in [window(None), window(Some("2026-02-01"))] {
            assert_eq!(scope_cash_flows(&inputs, &ids, window).unwrap(), None);
            let own =
                measure_scope(&inputs, "s", &ids, window, MeasureProfile::Full, false).unwrap();
            assert_eq!(own.returns.money_weighted.period, None);
        }
    }
    // The transactions account alone still has its money to replay.
    let alone = [AccountId::new("acc")];
    assert!(scope_cash_flows(&inputs, &alone, window(None))
        .unwrap()
        .is_some());
}

const MIXED: &str = r#"
id: PERFORMANCE-AMOUNTS-MIXED
policy: { base_currency: USD, timezone: UTC, as_of: 2026-10-30 }
accounts:
  - { id: acc, currency: USD }
  - { id: holdings, currency: USD, tracking_mode: HOLDINGS }
assets:
  - { id: vt, quote_ccy: USD }
  - { id: held, quote_ccy: USD }
activities:
  - { id: dep, account: acc, type: DEPOSIT, date: 2026-01-30T07:00:00Z, amount: 1000 }
  - { id: buy, account: acc, type: BUY, date: 2026-01-30T08:00:00Z, asset: vt, quantity: 1, unit_price: 50, amount: 50 }
quotes:
  - { asset: vt, day: 2026-01-30, close: 145.45 }
  - { asset: vt, day: 2026-10-30, close: 157.97 }
  - { asset: held, day: 2026-01-01, close: 200 }
  - { asset: held, day: 2026-10-30, close: 220 }
observed_snapshots:
  - { account: holdings, date: 2026-01-01, positions: [{ asset: held, quantity: 1, average_cost: 100 }], cash: {} }
"#;

#[test]
fn the_amounts_behind_a_return_add_up_for_each_kind_of_scope() {
    let p = pipeline(MIXED);
    // A transactions account from inception: it opens empty, and the deposit
    // is the money in.
    assert_eq!(
        account(&p, "acc", window(None)).amounts,
        Amounts {
            start_date: None,
            start_value: Some(dec!(0)),
            money_in: Some(dec!(1000)),
            money_out: Some(dec!(0)),
            gain: Some(dec!(107.97)),
            end_value: Some(dec!(1107.97)),
            capital: None,
            flows: FlowKnowledge::Confirmed,
            parts: vec![],
        }
    );
    // A later window opens on what the account held: 950 cash and one share.
    assert_eq!(
        account(&p, "acc", window(Some("2026-02-01"))).amounts,
        Amounts {
            start_date: None,
            start_value: Some(dec!(1095.45)),
            money_in: Some(dec!(0)),
            money_out: Some(dec!(0)),
            gain: Some(dec!(12.52)),
            end_value: Some(dec!(1107.97)),
            capital: None,
            flows: FlowKnowledge::Confirmed,
            parts: vec![],
        }
    );
    // A holdings account over its full history: gain on what the position
    // cost, with no opening value and no dated flows.
    assert_eq!(
        account(&p, "holdings", window(None)).amounts,
        Amounts {
            gain: Some(dec!(120)),
            end_value: Some(dec!(220)),
            capital: Some(dec!(100)),
            flows: FlowKnowledge::Inferred,
            ..Amounts::default()
        }
    );
    // Over a window its flows are read from the snapshots: inferred.
    assert_eq!(
        account(&p, "holdings", window(Some("2026-02-01"))).amounts,
        Amounts {
            start_date: None,
            start_value: Some(dec!(200)),
            money_in: Some(dec!(0)),
            money_out: Some(dec!(0)),
            gain: Some(dec!(20)),
            end_value: Some(dec!(220)),
            capital: None,
            flows: FlowKnowledge::Inferred,
            parts: vec![],
        }
    );
}

#[test]
fn a_mixed_scope_shows_the_gain_and_capital_of_its_two_halves() {
    let p = pipeline(MIXED);
    let part = |tracking, gain, capital| AmountsPart {
        tracking,
        gain,
        capital,
    };
    let within = scope(&p, &["acc", "holdings"], window(Some("2026-02-01")));
    assert_eq!(
        within.amounts,
        Amounts {
            start_date: None,
            start_value: Some(dec!(1295.45)),
            money_in: Some(dec!(0)),
            money_out: Some(dec!(0)),
            gain: Some(dec!(32.52)),
            end_value: Some(dec!(1327.97)),
            capital: Some(dec!(1295.45)),
            flows: FlowKnowledge::Inferred,
            parts: vec![
                part(TrackingMode::Transactions, dec!(12.52), dec!(1095.45)),
                part(TrackingMode::Holdings, dec!(20), dec!(200)),
            ],
        }
    );
    // The ROI is the two halves added up.
    assert_eq!(
        within.returns.return_on_cost.period,
        Some((dec!(32.52) / dec!(1295.45)).round_dp(8))
    );
    // Over the full history the holdings half has no opening value or flows,
    // so the scope has none either: gain and capital only.
    let all = scope(&p, &["acc", "holdings"], window(None));
    assert_eq!(
        all.amounts,
        Amounts {
            gain: Some(dec!(227.97)),
            end_value: Some(dec!(1327.97)),
            capital: Some(dec!(1100)),
            flows: FlowKnowledge::Inferred,
            parts: vec![
                part(TrackingMode::Transactions, dec!(107.97), dec!(1000)),
                part(TrackingMode::Holdings, dec!(120), dec!(100)),
            ],
            ..Amounts::default()
        }
    );
}

#[test]
fn a_mixed_scope_curve_ends_on_its_headline() {
    // The transactions account doubles and is emptied a day into the window,
    // so its average capital is negative (100 − 200 × 9/10 = −80). The curve
    // counts it as the headline does: 100 over 1,000 − 80.
    let p = pipeline(
        r#"
id: PERFORMANCE-MIXED-CURVE
policy: { base_currency: USD, timezone: UTC, as_of: 2026-02-11 }
accounts:
  - { id: acc, currency: USD }
  - { id: holdings, currency: USD, tracking_mode: HOLDINGS }
assets:
  - { id: vt, quote_ccy: USD }
  - { id: held, quote_ccy: USD }
activities:
  - { id: dep, account: acc, type: DEPOSIT, date: 2026-01-20T07:00:00Z, amount: 100 }
  - { id: buy, account: acc, type: BUY, date: 2026-01-20T08:00:00Z, asset: vt, quantity: 1, unit_price: 100, amount: 100 }
  - { id: sell, account: acc, type: SELL, date: 2026-02-02T08:00:00Z, asset: vt, quantity: 1, unit_price: 200, amount: 200 }
  - { id: wd, account: acc, type: WITHDRAWAL, date: 2026-02-02T09:00:00Z, amount: 200 }
quotes:
  - { asset: vt, day: 2026-01-20, close: 100 }
  - { asset: vt, day: 2026-02-01, close: 100 }
  - { asset: vt, day: 2026-02-02, close: 200 }
  - { asset: held, day: 2026-01-01, close: 1000 }
  - { asset: held, day: 2026-02-11, close: 1000 }
observed_snapshots:
  - { account: holdings, date: 2026-01-01, positions: [{ asset: held, quantity: 1, average_cost: 1000 }], cash: {} }
"#,
    );
    let emptied = scope(
        &p,
        &["acc", "holdings"],
        Window {
            start: Some("2026-02-01".parse().unwrap()),
            end: Some("2026-02-11".parse().unwrap()),
        },
    );
    assert_eq!(emptied.amounts.capital, Some(dec!(920)));
    assert_eq!(
        emptied.returns.return_on_cost.period,
        Some((dec!(100) / dec!(920)).round_dp(8))
    );
    let steady = scope(
        &pipeline(MIXED),
        &["acc", "holdings"],
        window(Some("2026-02-01")),
    );
    for result in [emptied, steady] {
        let roi = &result.returns.return_on_cost;
        assert!(roi.period.is_some());
        assert_eq!(roi.series.last().map(|point| point.value), roi.period);
    }
}

#[test]
fn explicit_zero_cash_flows_do_not_block_returns() {
    let with_activity = |fields: &str| {
        let p = pipeline(&format!(
            r#"
id: VERIFICATION-DEPOSIT
policy: {{ base_currency: EUR, as_of: 2026-10-30 }}
accounts: [{{ id: acc, currency: EUR }}]
activities:
  - {{ id: open, account: acc, type: DEPOSIT, date: 2026-01-01T10:00:00Z, currency: EUR, amount: 1000 }}
  - {{ id: check, account: acc, date: 2026-02-01T10:00:00Z, {fields} }}
  - {{ id: earn, account: acc, type: INTEREST, date: 2026-03-01T10:00:00Z, currency: EUR, amount: 100 }}
"#
        ));
        account(&p, "acc", window(None))
    };

    for fields in [
        "type: DEPOSIT, currency: EUR, amount: 0",
        "type: DEPOSIT, currency: USD, amount: 0",
        "type: WITHDRAWAL, currency: EUR, amount: 0",
        "type: CREDIT, subtype: BONUS, currency: EUR, amount: 0",
        "type: TRANSFER_IN, metadata: { flow: { is_external: true } }, currency: EUR, amount: 0",
        "type: TRANSFER_OUT, metadata: { flow: { is_external: true } }, currency: EUR, amount: 0",
    ] {
        let verified = with_activity(fields);
        assert_eq!(verified.amounts.end_value, Some(dec!(1100)), "{fields}");
        assert_eq!(verified.returns.twr.period, Some(dec!(0.1)), "{fields}");
        assert_eq!(
            verified.returns.money_weighted.period,
            Some(dec!(0.1)),
            "{fields}"
        );
        assert_eq!(verified.attribution.contributions, dec!(1000), "{fields}");
    }

    // The fee still leaves the account even though the external gross is zero.
    let charged = with_activity("type: WITHDRAWAL, currency: EUR, amount: 5, fee: 5");
    assert_eq!(charged.amounts.end_value, Some(dec!(1095)));
    assert_eq!(charged.attribution.contributions, dec!(1000));
    assert_eq!(charged.returns.twr.period, Some(dec!(0.095)));
    assert_eq!(charged.returns.money_weighted.period, Some(dec!(0.095)));

    for fields in [
        "type: DEPOSIT, amount: null",
        "type: WITHDRAWAL, amount: 1, fee: 2",
    ] {
        let missing = with_activity(&format!("currency: EUR, {fields}"));
        assert_eq!(missing.returns.twr.period, None);
        assert_eq!(missing.returns.money_weighted.period, None);
    }

    for fields in [
        "amount: 0.01",
        "amount: 0, fee: 0.01",
        "amount: 0, tax: 0.01",
    ] {
        let funded = with_activity(&format!("type: DEPOSIT, currency: EUR, {fields}"));
        assert_eq!(funded.attribution.contributions, dec!(1000.01), "{fields}");
        assert!(funded.returns.twr.period.is_some(), "{fields}");
        assert!(funded.returns.money_weighted.period.is_some(), "{fields}");
    }
}

#[test]
fn income_before_the_first_deposit_is_not_a_gain_on_it() {
    // A savings account is credited interest for months before any money is
    // put in. Neither method has capital to measure on until the deposit:
    // over the full history both open on the close before it, on the 508.50
    // the account holds then, exactly as a period dated from that close.
    let p = pipeline(
        r#"
id: PERFORMANCE-INCOME-BEFORE-FUNDING
policy: { base_currency: USD, timezone: UTC, as_of: 2026-11-20 }
accounts:
  - { id: savings, currency: USD }
activities:
  - { id: int-1, account: savings, type: INTEREST, date: 2023-06-30T10:00:00Z, amount: 85.50 }
  - { id: int-2, account: savings, type: INTEREST, date: 2024-06-30T10:00:00Z, amount: 423 }
  - { id: dep, account: savings, type: DEPOSIT, date: 2025-02-04T10:00:00Z, amount: 20000 }
  - { id: int-3, account: savings, type: INTEREST, date: 2026-02-04T10:00:00Z, amount: 700 }
"#,
    );
    let window = |start: Option<&str>| Window {
        start: start.map(|date| date.parse().unwrap()),
        end: Some("2026-11-20".parse().unwrap()),
    };
    let funded = "2025-02-03".parse::<chrono::NaiveDate>().unwrap();
    let all = account(&p, "savings", window(None));
    let dated = account(&p, "savings", window(Some("2025-02-03")));

    // 700 earned on 20,508.50: about 3.4 %, by either method.
    let earned = (dec!(700) / dec!(20508.50)).round_dp(8);
    assert_eq!(all.returns.twr.period, Some(earned));
    assert_eq!(all.returns.money_weighted.period, Some(earned));
    assert_eq!(
        all.returns.money_weighted.period,
        dated.returns.money_weighted.period
    );
    assert_eq!(
        all.returns.money_weighted.annualized,
        dated.returns.money_weighted.annualized
    );
    // The time-weighted yearly rate also counts from the funded close.
    assert!(all.returns.twr.annualized.is_some());
    assert_eq!(all.returns.twr.annualized, dated.returns.twr.annualized);
    // No point of the curve leaves that range: before the deposit it is 0.
    assert!(all
        .returns
        .money_weighted
        .series
        .iter()
        .all(|point| point.value >= dec!(0) && point.value <= earned));
    // The amounts open on the same close, and add up to the end value.
    assert_eq!(
        all.amounts,
        Amounts {
            start_date: Some(funded),
            start_value: Some(dec!(508.50)),
            money_in: Some(dec!(20000)),
            money_out: Some(dec!(0)),
            gain: Some(dec!(700)),
            end_value: Some(dec!(21208.50)),
            capital: None,
            flows: FlowKnowledge::Confirmed,
            parts: vec![],
        }
    );
    assert_eq!(
        dated.amounts,
        Amounts {
            start_date: None,
            ..all.amounts.clone()
        }
    );
    // The period, and the gain shown for it, still cover the whole history.
    assert_eq!(all.period_start, Some("2023-06-30".parse().unwrap()));
    assert_gain(&all, dec!(1208.50));

    // A benchmark replays the same money from the same close.
    let lots = p.lots();
    let inputs = p.measure_inputs(&lots);
    let ids = [AccountId::new("savings")];
    let replay = scope_cash_flows(&inputs, &ids, window(None))
        .unwrap()
        .unwrap();
    assert_eq!(replay.opening_date, funded);
    assert_eq!(replay.opening_capital, dec!(508.50));
    assert_eq!(
        replay.flows,
        vec![("2025-02-04".parse().unwrap(), dec!(20000), dec!(0))]
    );
}

#[test]
fn money_in_and_out_on_the_first_day_are_counted_apart() {
    // 1,000 goes in and 800 comes out on the day the account opens; 130 of
    // interest the next day leaves 330. As on any later day, the deposit is
    // invested from the close before and the withdrawal leaves at the close:
    // 1000·g² − 800·g = 330 with g = √(1 + R), so R = 1.1² − 1 = 21 %. Netted
    // into 200 put in, the same history would read 65 %.
    let p = pipeline(
        r#"
id: PERFORMANCE-FIRST-DAY-GROSS
policy: { base_currency: USD, timezone: UTC, as_of: 2026-01-02 }
accounts:
  - { id: acc, currency: USD }
  - { id: other, currency: USD }
  - { id: round, currency: USD }
activities:
  - { id: dep, account: acc, type: DEPOSIT, date: 2026-01-01T09:00:00Z, amount: 1000 }
  - { id: wd, account: acc, type: WITHDRAWAL, date: 2026-01-01T15:00:00Z, amount: 800 }
  - { id: int, account: acc, type: INTEREST, date: 2026-01-02T10:00:00Z, amount: 130 }
  - { id: dep-other, account: other, type: DEPOSIT, date: 2026-01-01T09:00:00Z, amount: 500 }
  - { id: dep-round, account: round, type: DEPOSIT, date: 2026-01-01T09:00:00Z, amount: 1000 }
  - { id: wd-round, account: round, type: WITHDRAWAL, date: 2026-01-01T15:00:00Z, amount: 1000 }
"#,
    );
    let window = Window {
        start: None,
        end: Some("2026-01-02".parse().unwrap()),
    };
    let alone = account(&p, "acc", window);
    assert_eq!(alone.returns.money_weighted.period, Some(dec!(0.21)));
    assert_eq!(
        alone.amounts,
        Amounts {
            start_date: None,
            start_value: Some(dec!(0)),
            money_in: Some(dec!(1000)),
            money_out: Some(dec!(800)),
            gain: Some(dec!(130)),
            end_value: Some(dec!(330)),
            capital: None,
            flows: FlowKnowledge::Confirmed,
            parts: vec![],
        }
    );
    assert_eq!(alone.attribution.contributions, dec!(1000));
    assert_eq!(alone.attribution.distributions, dec!(800));
    assert_gain(&alone, dec!(130));

    // A scope of that account alone reads the same.
    let one = scope(&p, &["acc"], window);
    assert_eq!(one.returns.money_weighted, alone.returns.money_weighted);
    assert_eq!(one.amounts, alone.amounts);

    // With a second account opened the same day, the scope's first day
    // brings 1,500 in and 800 out: 1500·g² − 800·g = 830.
    let both = scope(&p, &["acc", "other"], window);
    let g = (800.0 + (800.0_f64.powi(2) + 4.0 * 1500.0 * 830.0).sqrt()) / 3000.0;
    let expected = g * g - 1.0;
    let period = both.returns.money_weighted.period.unwrap();
    assert!(
        (period.to_string().parse::<f64>().unwrap() - expected).abs() < 1e-8,
        "{period} against {expected}"
    );
    assert_eq!(both.amounts.money_in, Some(dec!(1500)));
    assert_eq!(both.amounts.money_out, Some(dec!(800)));
    assert_eq!(both.amounts.gain, Some(dec!(130)));

    // Everything put in on the first day taken out the same day: nothing
    // earned on it, and the popover shows both movements.
    let round = account(&p, "round", window);
    assert_eq!(round.returns.money_weighted.period, Some(dec!(0)));
    assert_eq!(round.amounts.money_in, Some(dec!(1000)));
    assert_eq!(round.amounts.money_out, Some(dec!(1000)));
    assert_eq!(round.amounts.gain, Some(dec!(0)));

    // A benchmark replays the first day's money the same way: the deposits
    // invested from the close before, the withdrawals apart.
    let lots = p.lots();
    let inputs = p.measure_inputs(&lots);
    for (ids, money_in, money_out) in [
        (vec!["acc"], dec!(1000), dec!(800)),
        (vec!["acc", "other"], dec!(1500), dec!(800)),
        (vec!["round"], dec!(1000), dec!(1000)),
    ] {
        let ids: Vec<AccountId> = ids.into_iter().map(AccountId::new).collect();
        let cash = scope_cash_flows(&inputs, &ids, window).unwrap().unwrap();
        assert_eq!(cash.opening_capital, money_in, "{ids:?}");
        assert_eq!(cash.opening_outflow, money_out, "{ids:?}");
        assert!(cash.invested_before_opening);
    }
}

#[test]
fn an_unvalued_day_in_one_account_puts_no_dip_in_a_mixed_curve() {
    // The transactions account cannot be valued on one day in the middle
    // (its row carries zero): it holds its last gain and capital that day.
    let mut p = pipeline(MIXED);
    let gap = "2026-06-15".parse::<chrono::NaiveDate>().unwrap();
    let day = p
        .series
        .get_mut(&AccountId::new("acc"))
        .unwrap()
        .days
        .iter_mut()
        .find(|day| day.date == gap)
        .unwrap();
    day.value_status = ValueStatus::Unavailable;
    day.total_value_base = dec!(0);
    let roi = scope(&p, &["acc", "holdings"], window(Some("2026-02-01")))
        .returns
        .return_on_cost;
    let at = |date| {
        roi.series
            .iter()
            .find(|point| point.date == date)
            .map(|point| point.value)
    };
    assert!(at(gap).is_some());
    assert_eq!(at(gap), at(gap.pred_opt().unwrap()));
    assert_eq!(roi.series.last().map(|point| point.value), roi.period);
}

#[test]
fn a_transfer_with_no_known_boundary_is_named_where_it_withholds_a_return() {
    let p = pipeline(
        r#"
id: PERFORMANCE-UNCLASSIFIED-TRANSFER
policy: { base_currency: USD, timezone: UTC, as_of: 2025-01-08 }
accounts:
  - { id: acc-a, currency: USD }
  - { id: acc-b, currency: USD }
activities:
  - { id: dep-a, account: acc-a, type: DEPOSIT, date: 2025-01-02T10:00:00Z, amount: 1000 }
  - { id: tin-a, account: acc-a, type: TRANSFER_IN, date: 2025-01-04T10:00:00Z, amount: 200 }
  - { id: dep-b, account: acc-b, type: DEPOSIT, date: 2025-01-02T11:00:00Z, amount: 1000 }
"#,
    );
    let window = |start: Option<&str>| Window {
        start: start.map(|date| date.parse().unwrap()),
        end: Some("2025-01-08".parse().unwrap()),
    };
    let transfer = UnclassifiedTransfer {
        activity: ActivityId::new("tin-a"),
        account: AccountId::new("acc-a"),
        date: "2025-01-04".parse().unwrap(),
        amount: Some(dec!(200)),
        currency: Currency::parse("USD").unwrap(),
        outflow: false,
    };
    for (result, end_value) in [
        (account(&p, "acc-a", window(None)), dec!(1200)),
        (scope(&p, &["acc-a", "acc-b"], window(None)), dec!(2200)),
    ] {
        assert_eq!(result.unclassified_transfers, vec![transfer.clone()]);
        assert_eq!(result.returns.twr.period, None);
        assert_eq!(result.returns.money_weighted.period, None);
        // The money in cannot be totalled, so neither can the gain.
        assert_eq!(result.amounts.flows, FlowKnowledge::Missing);
        assert_eq!(result.amounts.money_in, None);
        assert_eq!(result.amounts.gain, None);
        assert_eq!(result.amounts.end_value, Some(end_value));
    }
    // The other account is untouched, and so is a window that opens after it.
    assert!(account(&p, "acc-b", window(None))
        .unclassified_transfers
        .is_empty());
    let after = account(&p, "acc-a", window(Some("2025-01-04")));
    assert!(after.unclassified_transfers.is_empty());
    assert_eq!(after.returns.twr.period, Some(dec!(0)));
    assert_eq!(after.amounts.flows, FlowKnowledge::Confirmed);
}

#[test]
fn an_account_opened_by_a_share_transfer_measures_from_its_value_that_day() {
    // 100 shares bought at 100 arrive at 126, fall to 120 and end at 132, in a
    // matched transfer (`b`) and in one the user has not marked yet (`c`).
    let p = pipeline(
        r#"
id: OPENED-BY-TRANSFER
policy: { base_currency: USD, timezone: UTC, as_of: 2026-10-30 }
accounts:
  - { id: a, currency: USD }
  - { id: b, currency: USD }
  - { id: c, currency: USD }
  - { id: h, currency: USD, tracking_mode: HOLDINGS }
assets:
  - { id: vt, quote_ccy: USD }
activities:
  - { id: dep, account: a, type: DEPOSIT, date: 2026-01-30T07:12:00Z, amount: 10000 }
  - { id: buy, account: a, type: BUY, date: 2026-01-30T07:12:00Z, asset: vt, quantity: 100, unit_price: 100, amount: 10000 }
  - { id: out, account: a, type: TRANSFER_OUT, date: 2026-05-29T07:12:00Z, asset: vt, quantity: 100, source_group_id: g }
  - { id: in, account: b, type: TRANSFER_IN, date: 2026-05-29T07:12:00Z, asset: vt, quantity: 100, source_group_id: g }
  - { id: unmarked, account: c, type: TRANSFER_IN, date: 2026-05-29T07:12:00Z, asset: vt, quantity: 100, unit_price: 100 }
quotes:
  - { asset: vt, day: 2026-01-30, close: 100 }
  - { asset: vt, day: 2026-05-29, close: 126 }
  - { asset: vt, day: 2026-08-31, close: 120 }
  - { asset: vt, day: 2026-10-30, close: 132 }
observed_snapshots:
  - { account: h, date: 2026-01-30, positions: [{ asset: vt, quantity: 10, average_cost: 100 }], cash: {} }
"#,
    );
    let lots = p.lots();
    let inputs = p.measure_inputs(&lots);
    for id in ["b", "c"] {
        let ids = [AccountId::new(id)];
        for (end, gain, rate) in [
            ("2026-08-31", dec!(-600), dec!(-0.0476)),
            ("2026-10-30", dec!(600), dec!(0.0476)),
        ] {
            for start in [None, Some("2026-01-01"), Some("2026-05-29")] {
                let period = Window {
                    end: Some(end.parse().unwrap()),
                    ..window(start)
                };
                let result = account(&p, id, period);
                assert_eq!(
                    result.returns.money_weighted.period.unwrap().round_dp(4),
                    rate
                );
                assert_eq!(result.amounts.gain, Some(gain));
                let dashboard =
                    measure_scope(&inputs, id, &ids, period, MeasureProfile::Dashboard, false)
                        .unwrap();
                assert_eq!(dashboard.summary.amount, Some(gain), "{id} {period:?}");
                assert_eq!(dashboard.amounts.gain, Some(gain));
            }
        }
    }

    // The holdings account gained 320. The receiving account adds only 600.
    let mixed = measure_scope(
        &inputs,
        "mixed",
        &[AccountId::new("b"), AccountId::new("h")],
        window(None),
        MeasureProfile::Dashboard,
        false,
    )
    .unwrap();
    assert_eq!(mixed.summary.amount, Some(dec!(920)));
    assert_eq!(mixed.amounts.gain, mixed.summary.amount);
    let full = scope(&p, &["b", "h"], window(None));
    assert_gain(&full, dec!(920));
    assert_eq!(full.amounts.gain, mixed.amounts.gain);
}

#[test]
fn transfer_day_fees_and_trading_gains_count_from_inception() {
    // The ten shares gained 60 after arrival. A fee reduces that gain, and
    // buying five more at 120 adds 60, including 30 earned on the first day.
    for (activity, gain) in [
        ("type: FEE, amount: 25", dec!(35)),
        (
            "type: BUY, asset: aapl, quantity: 5, unit_price: 120, amount: 600",
            dec!(120),
        ),
    ] {
        let mut scenario: Scenario =
            serde_yaml::from_str(include_str!("fixtures/scenarios/edge/EDGE-TXF-25.yaml")).unwrap();
        let extra: Vec<ActivitySpec> = serde_yaml::from_str(&format!(
            r#"
  - {{ id: cash, account: acc-b, type: DEPOSIT, date: 2025-01-03T09:00:00Z, amount: 1000 }}
  - {{ id: extra, account: acc-b, date: 2025-01-03T11:00:00Z, {activity} }}
"#
        ))
        .unwrap();
        scenario.activities.extend(extra);
        let p = Pipeline::from_scenario(&scenario);
        let lots = p.lots();
        let result = measure_account(
            &p.measure_inputs(&lots),
            &AccountId::new("acc-b"),
            Window::default(),
            MeasureProfile::Dashboard,
            false,
        )
        .unwrap();
        assert_eq!(result.amounts.money_in, Some(dec!(2260)));
        assert_eq!(result.amounts.gain, Some(gain));
        assert_eq!(result.summary.amount, Some(gain));
    }
}

#[test]
fn a_portfolio_opened_by_a_transfer_between_its_accounts_counts_the_shares() {
    // The sender's purchases were never imported: 1,000 of cost arrives worth
    // 1,260 and ends at 1,320, alone or with 1,000 deposited that day.
    let deposit =
        "  - { id: dep, account: a, type: DEPOSIT, date: 2026-05-29T07:12:00Z, amount: 1000 }";
    for (deposit, money_in) in [("", dec!(1260)), (deposit, dec!(2260))] {
        let mut s: Scenario = serde_yaml::from_str(&format!(
            r#"
id: OPENED-BY-PAIR
policy: {{ base_currency: USD, timezone: UTC, as_of: 2026-10-30 }}
accounts:
  - {{ id: a, currency: USD }}
  - {{ id: b, currency: USD }}
assets:
  - {{ id: vt, quote_ccy: USD }}
activities:
{deposit}
  - {{ id: out, account: a, type: TRANSFER_OUT, date: 2026-05-29T07:12:00Z, asset: vt, quantity: 10, unit_price: 100, source_group_id: g }}
  - {{ id: in, account: b, type: TRANSFER_IN, date: 2026-05-29T07:12:00Z, asset: vt, quantity: 10, unit_price: 100, source_group_id: g }}
quotes:
  - {{ asset: vt, day: 2026-05-29, close: 126 }}
  - {{ asset: vt, day: 2026-10-30, close: 132 }}
"#
        )).unwrap();
        let both = scope(&Pipeline::from_scenario(&s), &["a", "b"], window(None));
        assert_eq!(both.amounts.start_value, Some(dec!(0)));
        assert_eq!(both.amounts.money_in, Some(money_in));
        assert_eq!(both.amounts.gain, Some(dec!(60)));
        assert_eq!(
            both.returns.money_weighted.period.unwrap().round_dp(4),
            (dec!(60) / money_in).round_dp(4)
        );
        // The unmatched shares enter at the quoted 1,260. Selling at
        // the last close changes only which component earns the 60.
        s.activities.push(serde_yaml::from_str(
            "{ id: sale, account: b, type: SELL, date: 2026-10-30T10:00:00Z, asset: vt, quantity: 10, unit_price: 132, amount: 1320 }",
        ).unwrap());
        let sold = scope(&Pipeline::from_scenario(&s), &["a", "b"], window(None));
        for (r, realized) in [(&both, dec!(0)), (&sold, dec!(60))] {
            assert_eq!(r.attribution.contributions, money_in);
            assert_eq!(r.attribution.realized_pnl, realized);
            assert_eq!(r.attribution.unrealized_pnl_change, dec!(60) - realized);
            assert_gain(r, dec!(60));
            assert_eq!(r.data_quality.status, QualityStatus::Ok);
        }
    }
}

#[test]
fn close_derived_opening_uses_close_timing_in_mwr_and_benchmark_replay() {
    // Unmarked transfer with book cost 50 and opening value 100 triggers the
    // close-derived fallback. A Day-2 deposit of 100 ending at 220 must yield
    // 10% (not 13.48%) and a benchmark flat from Day 1 must yield 0% (not +11.11%).
    let p = pipeline(
        r#"
id: CLOSE-OPENING-TIMING
policy: { base_currency: USD, timezone: UTC, as_of: 2026-05-30 }
accounts:
  - { id: acc, currency: USD }
  - { id: cash_acc, currency: USD }
assets:
  - { id: vt, quote_ccy: USD }
activities:
  - { id: txf, account: acc, type: TRANSFER_IN, date: 2026-05-29T07:12:00Z, asset: vt, quantity: 1, unit_price: 50 }
  - { id: dep, account: acc, type: DEPOSIT, date: 2026-05-30T07:12:00Z, amount: 100 }
  - { id: dep_cash, account: cash_acc, type: DEPOSIT, date: 2026-05-29T07:12:00Z, amount: 100 }
quotes:
  - { asset: vt, day: 2026-05-29, close: 100 }
  - { asset: vt, day: 2026-05-30, close: 120 }
"#,
    );
    let lots = p.lots();
    let inputs = p.measure_inputs(&lots);
    let acc_id = AccountId::new("acc");
    let result = measure_account(
        &inputs,
        &acc_id,
        Window::default(),
        MeasureProfile::Full,
        false,
    )
    .unwrap();
    assert_eq!(result.returns.twr.period.unwrap().round_dp(4), dec!(0.1000));
    assert_eq!(
        result.returns.money_weighted.period.unwrap().round_dp(4),
        dec!(0.1000)
    );
    assert_eq!(result.amounts.start_value, Some(dec!(100)));
    assert_eq!(result.amounts.money_in, Some(dec!(100)));
    assert_eq!(result.amounts.gain, Some(dec!(20)));

    let cash = scope_cash_flows(&inputs, std::slice::from_ref(&acc_id), Window::default())
        .unwrap()
        .unwrap();
    assert!(!cash.invested_before_opening);
    assert_eq!(cash.opening_capital, dec!(100));

    let usd = Currency::parse("USD").unwrap();
    let d0 = "2026-05-28".parse().unwrap();
    let d1 = "2026-05-29".parse().unwrap();
    let d2 = "2026-05-30".parse().unwrap();
    let benchmark = measure_price_series_replayed(
        "SPY",
        &usd,
        &[(d1, dec!(100)), (d2, dec!(100))],
        Some((d0, dec!(90))),
        &cash,
        RiskFreeRate::Zero,
    );
    assert_eq!(
        benchmark.returns.money_weighted.period.unwrap().round_dp(4),
        dec!(0.0000)
    );

    // Reconciled first-day deposits retain contribution timing.
    let cash_id = AccountId::new("cash_acc");
    let cash_flows = scope_cash_flows(&inputs, std::slice::from_ref(&cash_id), Window::default())
        .unwrap()
        .unwrap();
    assert!(cash_flows.invested_before_opening);
}

#[test]
fn combined_scope_preserves_opening_fee_on_priced_transfer() {
    let mut scenario: Scenario =
        serde_yaml::from_str(include_str!("fixtures/scenarios/edge/EDGE-TXF-25.yaml")).unwrap();
    scenario
        .accounts
        .push(serde_yaml::from_str("{ id: acc-d, currency: USD }").unwrap());
    let extra: Vec<ActivitySpec> = serde_yaml::from_str(
        r#"
  - { id: dep-b, account: acc-b, type: DEPOSIT, date: 2025-01-03T09:00:00Z, amount: 1000 }
  - { id: fee-b, account: acc-b, type: FEE, date: 2025-01-03T11:00:00Z, amount: 25 }
  - { id: dep-d, account: acc-d, type: DEPOSIT, date: 2025-01-03T09:00:00Z, amount: 1000 }
"#,
    )
    .unwrap();
    scenario.activities.extend(extra);
    let p = Pipeline::from_scenario(&scenario);
    let lots = p.lots();
    let inputs = p.measure_inputs(&lots);
    let combined = measure_scope(
        &inputs,
        "b+d",
        &[AccountId::new("acc-b"), AccountId::new("acc-d")],
        Window::default(),
        MeasureProfile::Dashboard,
        false,
    )
    .unwrap();
    assert_eq!(combined.amounts.money_in, Some(dec!(3260)));
    assert_eq!(combined.amounts.gain, Some(dec!(35)));
    assert_eq!(combined.summary.amount, Some(dec!(35)));
}

#[test]
fn opening_counts_both_quoted_shortfall_and_external_delivery() {
    // Scope [a, b] opens with an incomplete internal pair (10 VT worth 1260,
    // sender had no prior lots) AND a same-day external priced transfer (1 AAPL
    // worth 100). All 1360 entered the portfolio on day one.
    let p = pipeline(
        r#"
id: INCOMPLETE-PAIR-WITH-EXTERNAL
policy: { base_currency: USD, timezone: UTC, as_of: 2026-05-30 }
accounts:
  - { id: a, currency: USD }
  - { id: b, currency: USD }
assets:
  - { id: vt, quote_ccy: USD }
  - { id: aapl, quote_ccy: USD }
activities:
  - { id: out, account: a, type: TRANSFER_OUT, date: 2026-05-29T07:12:00Z, asset: vt, quantity: 10, unit_price: 100, source_group_id: g }
  - { id: in, account: b, type: TRANSFER_IN, date: 2026-05-29T07:12:00Z, asset: vt, quantity: 10, unit_price: 100, source_group_id: g }
  - { id: ext, account: b, type: TRANSFER_IN, date: 2026-05-29T08:00:00Z, asset: aapl, quantity: 1, unit_price: 100, metadata: { flow: { is_external: true } } }
quotes:
  - { asset: vt, day: 2026-05-29, close: 126 }
  - { asset: vt, day: 2026-05-30, close: 132 }
  - { asset: aapl, day: 2026-05-29, close: 100 }
  - { asset: aapl, day: 2026-05-30, close: 100 }
"#,
    );
    let lots = p.lots();
    let inputs = p.measure_inputs(&lots);
    let ids = [AccountId::new("a"), AccountId::new("b")];
    let full = measure_scope(
        &inputs,
        "ab",
        &ids,
        Window::default(),
        MeasureProfile::Full,
        false,
    )
    .unwrap();
    assert_eq!(full.amounts.start_value, Some(dec!(0)));
    assert_eq!(full.amounts.money_in, Some(dec!(1360)));
    assert_eq!(full.amounts.gain, Some(dec!(60)));
    assert_eq!(
        full.returns.money_weighted.period.unwrap().round_dp(4),
        (dec!(60) / dec!(1360)).round_dp(4)
    );
    let dash = measure_scope(
        &p.inputs_for(&lots, MeasureProfile::Dashboard),
        "ab",
        &ids,
        Window::default(),
        MeasureProfile::Dashboard,
        false,
    )
    .unwrap();
    assert_eq!(dash.summary.amount, Some(dec!(60)));
    let summary = measure_scope(
        &p.inputs_for(&lots, MeasureProfile::Summary),
        "ab",
        &ids,
        Window::default(),
        MeasureProfile::Summary,
        false,
    )
    .unwrap();
    for r in [summary, full] {
        // Both quoted deliveries are external to the recorded history.
        assert_eq!(r.attribution.contributions, dec!(1360));
        assert_eq!(r.attribution.distributions, dec!(0));
        assert_eq!(r.attribution.unrealized_pnl_change, dec!(60));
        assert_gain(&r, dec!(60));
        assert_eq!(r.data_quality.status, QualityStatus::Ok);
    }
}

#[test]
fn cash_in_transit_keeps_its_fx_in_the_combined_scope() {
    let p = cash_in_transit(false);
    let r = scope(&p, &["a", "b"], Window::default());
    assert_eq!(r.amounts.money_in, Some(dec!(1075)));
    assert_eq!(r.amounts.end_value, Some(dec!(1074)));
    assert_eq!(r.amounts.gain, Some(dec!(-1)));
    assert_eq!(r.attribution.fx_effect, dec!(-1));
    assert_gain(&r, dec!(-1));
}

#[test]
fn idle_holdings_do_not_erase_cash_in_transit_fx() {
    let p = cash_in_transit(true);
    let ids = ["a", "b", "h"].map(AccountId::new);
    let lots = p.lots();
    for profile in [
        MeasureProfile::Dashboard,
        MeasureProfile::Summary,
        MeasureProfile::Full,
    ] {
        let r = measure_scope(
            &p.inputs_for(&lots, profile),
            "all",
            &ids,
            Window::default(),
            profile,
            false,
        )
        .unwrap();
        assert_eq!(r.amounts.gain, Some(dec!(-1)), "{profile:?}");
        assert_eq!(r.summary.amount, Some(dec!(-1)));
        if profile != MeasureProfile::Dashboard {
            assert_eq!(r.attribution.fx_effect, dec!(-1));
            assert_gain(&r, dec!(-1));
        }
    }
}

#[test]
fn withdrawal_fee_reduces_gain_once_even_below_the_warning_threshold() {
    for (kind, deposit) in [("CASH", 1000), ("SECURITIES", 10000)] {
        let p = pipeline(&format!(
            r#"
id: WITHDRAWAL-FEE
policy: {{ base_currency: USD, as_of: 2025-01-06 }}
accounts:
  - {{ id: a, currency: USD, account_type: {kind} }}
activities:
  - {{ id: dep, account: a, type: DEPOSIT, date: 2025-01-02, amount: {deposit} }}
  - {{ id: out, account: a, type: WITHDRAWAL, date: 2025-01-03, amount: 105, fee: 5 }}
"#
        ));
        let lots = p.lots();
        for profile in [
            MeasureProfile::Dashboard,
            MeasureProfile::Summary,
            MeasureProfile::Full,
        ] {
            let r = measure_account(
                &p.inputs_for(&lots, profile),
                &AccountId::new("a"),
                Window::default(),
                profile,
                false,
            )
            .unwrap();
            assert_eq!(r.amounts.end_value, Some(Decimal::from(deposit - 105)));
            assert_eq!(r.amounts.money_out, Some(dec!(100)));
            assert_eq!(r.amounts.gain, Some(dec!(-5)));
            assert_eq!(r.summary.amount, Some(dec!(-5)), "{kind} {profile:?}");
            assert_eq!(r.data_quality.status, QualityStatus::Ok);
            if profile != MeasureProfile::Dashboard {
                assert_eq!(r.attribution.fees, dec!(5));
                assert_eq!(r.attribution.pnl(), dec!(-5));
            }
        }
    }
}

#[test]
fn money_in_attributes_its_embedded_fee_once() {
    for movement in [
        "type: DEPOSIT",
        "type: CREDIT, subtype: BONUS",
        "type: TRANSFER_IN, metadata: { flow: { is_external: true } }",
    ] {
        let p = pipeline(&format!(
            r#"
id: DEPOSIT-FEE
policy: {{ base_currency: USD, as_of: 2025-01-06 }}
accounts:
  - {{ id: a, currency: USD, account_type: CASH }}
activities:
  - {{ id: in, account: a, date: 2025-01-02, amount: 189.49, fee: 10.51, {movement} }}
"#
        ));
        let lots = p.lots();
        for profile in [
            MeasureProfile::Dashboard,
            MeasureProfile::Summary,
            MeasureProfile::Full,
        ] {
            let r = measure_account(
                &p.inputs_for(&lots, profile),
                &AccountId::new("a"),
                Window::default(),
                profile,
                false,
            )
            .unwrap();
            let case = format!("{movement} {profile:?}");
            assert_eq!(r.amounts.end_value, Some(dec!(189.49)), "{case}");
            assert_eq!(r.amounts.money_in, Some(dec!(200)), "{case}");
            assert_eq!(r.amounts.gain, Some(dec!(-10.51)), "{case}");
            assert_eq!(r.summary.amount, Some(dec!(-10.51)), "{case}");
            assert_eq!(r.data_quality.status, QualityStatus::Ok, "{case}");
            if profile != MeasureProfile::Dashboard {
                assert_eq!(r.attribution.fees, dec!(10.51), "{case}");
                assert_eq!(r.attribution.pnl(), dec!(-10.51), "{case}");
            }
        }
    }
}

#[test]
fn internal_transfer_fee_is_charged_once_to_the_leg_that_paid_it() {
    for ((sent, out_fee), (received, in_fee)) in [
        ((105, 5), (100, 0)),
        ((100, 0), (95, 5)),
        ((103, 3), (98, 2)),
    ] {
        let p = pipeline(&format!(
            r#"
id: TRANSFER-FEE
policy: {{ base_currency: USD, as_of: 2025-01-06 }}
accounts:
  - {{ id: a, currency: USD }}
  - {{ id: b, currency: USD }}
activities:
  - {{ id: dep, account: a, type: DEPOSIT, date: 2025-01-02, amount: 1000 }}
  - {{ id: out, account: a, type: TRANSFER_OUT, date: 2025-01-03T10:00:00Z, amount: {sent}, fee: {out_fee}, source_group_id: g }}
  - {{ id: in, account: b, type: TRANSFER_IN, date: 2025-01-03T11:00:00Z, amount: {received}, fee: {in_fee}, source_group_id: g }}
"#
        ));
        for (ids, end, fees) in [
            (&["a"][..], 1000 - sent, out_fee),
            (&["b"], received, in_fee),
            (&["a", "b"], 995, 5),
        ] {
            let r = scope(&p, ids, Window::default());
            let case = format!("{sent}/{received} {ids:?}");
            let fees = Decimal::from(fees);
            assert_eq!(r.amounts.end_value, Some(Decimal::from(end)), "{case}");
            assert_eq!(r.amounts.gain, Some(-fees), "{case}");
            assert_eq!(r.summary.amount, Some(-fees), "{case}");
            assert_eq!(r.attribution.fees, fees, "{case}");
            assert_eq!(r.attribution.pnl(), -fees, "{case}");
            assert_eq!(r.data_quality.status, QualityStatus::Ok, "{case}");
        }
    }
}

#[test]
fn cash_in_transit_excludes_unexplained_principal_differences_from_fx() {
    for (currency, receipt, expected_fx, gain) in [
        ("USD", "2025-01-05", dec!(0), dec!(-5)),
        ("CAD", "2025-01-05", dec!(-1), dec!(-4.7)),
        ("USD", "2025-01-03", dec!(0), dec!(-5)),
        // When both legs settle on the 3rd, only the 95 received sees the rate change.
        ("CAD", "2025-01-03", dec!(-0.95), dec!(-4.7)),
    ] {
        let mut s = cash_transfer_scenario();
        s.accounts[0].currency = currency.into();
        for a in &mut s.activities {
            if a.id != "cash" {
                a.currency = Some(currency.into());
            }
        }
        s.activities[3].amount = Some(Dec(dec!(95)));
        s.activities[3].date = format!("{receipt}T11:00:00Z");
        let p = Pipeline::from_scenario(&s);
        let r = scope(&p, &["a", "b"], Window::default());
        // Neither a fee nor a currency loss can be inferred from the missing 5.
        assert_eq!(r.attribution.fx_effect, expected_fx, "{currency}");
        assert_eq!(r.amounts.gain, Some(gain));
        assert_eq!(r.summary.amount, Some(gain));
        assert_eq!(r.data_quality.status, QualityStatus::Partial);
        assert!(matches!(
            r.data_quality.warnings.as_slice(),
            [QualityNote::AttributionIncomplete { difference, .. }] if *difference == gain - expected_fx
        ));
        assert_eq!(r.attribution.fees, dec!(0));
    }
}

#[test]
fn cash_shortfall_keeps_income_before_the_first_deposit_in_the_headline() {
    let p = pipeline(
        r#"
id: CASH-SHORTFALL-AFTER-INTEREST
policy: { base_currency: USD, timezone: UTC, as_of: 2025-01-06 }
accounts:
  - { id: a, currency: USD }
  - { id: b, currency: USD }
activities:
  - { id: interest, account: a, type: INTEREST, date: 2024-12-30T10:00:00Z, amount: 10 }
  - { id: deposit, account: a, type: DEPOSIT, date: 2025-01-02T10:00:00Z, amount: 100 }
  - { id: out, account: a, type: TRANSFER_OUT, date: 2025-01-03T10:00:00Z, amount: 100, source_group_id: g }
  - { id: in, account: b, type: TRANSFER_IN, date: 2025-01-05T10:00:00Z, amount: 95, source_group_id: g }
"#,
    );
    let ids = ["a", "b"].map(AccountId::new);
    let lots = p.lots();
    for profile in [
        MeasureProfile::Dashboard,
        MeasureProfile::Summary,
        MeasureProfile::Full,
    ] {
        let r = measure_scope(
            &p.inputs_for(&lots, profile),
            "all",
            &ids,
            Window::default(),
            profile,
            false,
        )
        .unwrap();
        // The return starts just before funding. The headline spans the whole history.
        assert!(r.amounts.start_date.is_some());
        assert_eq!(r.amounts.gain, Some(dec!(-5)));
        assert_eq!(r.summary.amount, Some(dec!(5)), "{profile:?}");
        if profile != MeasureProfile::Dashboard {
            assert_eq!(r.attribution.income, dec!(10));
            assert_eq!(r.attribution.fx_effect, dec!(0));
            assert_eq!(r.data_quality.status, QualityStatus::Partial);
        }
    }
}

fn cash_transfer_scenario() -> Scenario {
    // 100 CAD stays inside the portfolio while its USD value falls by 1.
    // The idle USD balance keeps this below the quality warning threshold.
    serde_yaml::from_str(
        r#"
id: CASH-IN-TRANSIT
policy: { base_currency: USD, timezone: UTC, as_of: 2025-01-06 }
accounts:
  - { id: a, currency: CAD }
  - { id: b, currency: USD }
activities:
  - { id: deposit, account: a, type: DEPOSIT, date: 2025-01-02T10:00:00Z, amount: 100, currency: CAD }
  - { id: cash, account: b, type: DEPOSIT, date: 2025-01-02T10:00:00Z, amount: 1000 }
  - { id: out, account: a, type: TRANSFER_OUT, date: 2025-01-03T10:00:00Z, amount: 100, currency: CAD, source_group_id: g }
  - { id: in, account: b, type: TRANSFER_IN, date: 2025-01-05T10:00:00Z, amount: 100, currency: CAD, source_group_id: g }
fx_rates:
  - { from: CAD, to: USD, day: 2025-01-02, rate: 0.75 }
  - { from: CAD, to: USD, day: 2025-01-03, rate: 0.75 }
  - { from: CAD, to: USD, day: 2025-01-05, rate: 0.74 }
"#,
    ).unwrap()
}

fn cash_in_transit(mixed: bool) -> Pipeline {
    let mut s = cash_transfer_scenario();
    if mixed {
        s.accounts
            .push(serde_yaml::from_str("{id: h, currency: USD, tracking_mode: HOLDINGS}").unwrap());
        s.observed_snapshots = serde_yaml::from_str("[{account: h, date: 2025-01-02, cash: {USD: 500}}, {account: h, date: 2025-01-06, cash: {USD: 500}}]").unwrap();
    }
    Pipeline::from_scenario(&s)
}

#[test]
fn holdings_accounts_together_gain_the_sum_of_their_gains() {
    // `late` starts inside the period: its first snapshot's 130 gain came before.
    let p = pipeline(
        r#"
id: HOLDINGS-SCOPE-GAIN
policy: { base_currency: USD, timezone: UTC, as_of: 2026-10-30 }
accounts:
  - { id: early, currency: USD, tracking_mode: HOLDINGS }
  - { id: late, currency: USD, tracking_mode: HOLDINGS }
assets:
  - { id: vt, quote_ccy: USD }
activities: []
quotes:
  - { asset: vt, day: 2025-06-01, close: 100 }
  - { asset: vt, day: 2025-12-31, close: 110 }
  - { asset: vt, day: 2026-05-29, close: 126 }
  - { asset: vt, day: 2026-10-30, close: 132 }
observed_snapshots:
  - { account: early, date: 2025-06-01, positions: [{ asset: vt, quantity: 10, average_cost: 100 }], cash: {} }
  - { account: late, date: 2026-05-29, positions: [{ asset: vt, quantity: 5, average_cost: 100 }], cash: {} }
"#,
    );
    let year = window(Some("2026-01-01"));
    assert_eq!(account(&p, "early", year).summary.amount, Some(dec!(220)));
    assert_eq!(account(&p, "late", year).summary.amount, Some(dec!(30)));
    let both = scope(&p, &["early", "late"], year);
    assert_eq!(both.summary.amount, Some(dec!(250)));
    assert_eq!(both.amounts.gain, Some(dec!(250)));
}

#[test]
fn foreign_cash_alone_gains_in_a_holdings_scope() {
    let p = pipeline(
        r#"
id: HOLDINGS-SCOPE-CASH
policy: { base_currency: USD, timezone: UTC, as_of: 2026-10-30 }
accounts:
  - { id: a, currency: CAD, tracking_mode: HOLDINGS }
  - { id: b, currency: CAD, tracking_mode: HOLDINGS }
assets: []
activities: []
fx_rates:
  - { from: CAD, to: USD, day: 2025-06-01, rate: 0.7 }
  - { from: CAD, to: USD, day: 2026-10-30, rate: 0.8 }
quotes: []
observed_snapshots:
  - { account: a, date: 2025-06-01, positions: [], cash: { CAD: 1000 } }
  - { account: b, date: 2025-06-01, positions: [], cash: { CAD: 1000 } }
"#,
    );
    let both = scope(&p, &["a", "b"], window(Some("2026-01-01")));
    assert_eq!(both.summary.amount, Some(dec!(200)));
}

// Yahoo Finance daily Close, split-adjusted. The purchases are synthetic.
// Both funds split 6:1 on April 21. A $450 lot becomes six shares at $75 cost.
#[test]
fn issue_885_etf_split_preserves_book_cost_and_unrealized_gain() {
    for (symbol, prior, close) in [
        ("VUG", dec!(82.0967), dec!(81.50)),
        ("VOOG", dec!(76.7433), dec!(76.25)),
    ] {
        let p = pipeline(&format!(
            r#"
id: ETF-SPLIT-885
policy: {{ base_currency: USD, timezone: UTC, as_of: 2026-04-21 }}
accounts:
  - {{ id: a, currency: USD }}
assets:
  - {{ id: {symbol}, quote_ccy: USD }}
activities:
  - {{ id: dep, account: a, type: DEPOSIT, date: 2026-04-20T13:30:00Z, amount: 450 }}
  - {{ id: buy, account: a, type: BUY, date: 2026-04-20T14:00:00Z, asset: {symbol}, quantity: 1, unit_price: 450, amount: 450 }}
  - {{ id: split, account: a, type: SPLIT, date: 2026-04-21T13:30:00Z, asset: {symbol}, amount: 6 }}
quotes:
  - {{ asset: {symbol}, day: 2026-04-20, close: {prior} }}
  - {{ asset: {symbol}, day: 2026-04-21, close: {close} }}
"#
        ));
        let days = &p.series[&AccountId::new("a")].days;
        assert_eq!(
            days[0].investment_market_value_base,
            prior * dec!(6),
            "{symbol}"
        );
        assert_eq!(
            days[1].investment_market_value_base,
            close * dec!(6),
            "{symbol}"
        );
        assert_eq!(days[1].book_basis_base, dec!(450), "{symbol}");
        let lot = &p.lots()[0];
        assert_eq!(
            lot.remaining_quantity * lot.split_ratio,
            dec!(6),
            "{symbol}"
        );
        assert_eq!(lot.remaining_cost_basis_base, dec!(450), "{symbol}");
        let result = account(&p, "a", Window::default());
        let gain = close * dec!(6) - dec!(450);
        assert_gain(&result, gain);
        assert_eq!(result.attribution.unrealized_pnl_change, gain, "{symbol}");
        assert_eq!(result.attribution.realized_pnl, dec!(0), "{symbol}");
    }
}

// #1804: Yahoo's AMZN closes already reflect the June 6 split. Recording the
// 20:1 split on June 8 must not multiply the position's value a second time.
#[test]
fn issue_1804_late_split_keeps_daily_value_on_the_same_scale() {
    for day in ["2022-06-06", "2022-06-08"] {
        let p = pipeline(&format!(
            r#"
id: AMZN-SPLIT-1804
policy: {{ base_currency: USD, timezone: UTC, as_of: 2022-06-09 }}
accounts:
  - {{ id: a, currency: USD }}
assets:
  - {{ id: amzn, quote_ccy: USD }}
activities:
  - {{ id: in, account: a, type: TRANSFER_IN, date: 2022-06-03T14:00:00Z, asset: amzn, quantity: 1, unit_price: 2000, metadata: {{ flow: {{ is_external: true }} }} }}
  - {{ id: split, account: a, type: SPLIT, date: {day}T13:30:00Z, asset: amzn, amount: 20 }}
quotes:
  - {{ asset: amzn, day: 2022-06-03, close: 122.35 }}
  - {{ asset: amzn, day: 2022-06-06, close: 124.79 }}
  - {{ asset: amzn, day: 2022-06-07, close: 123.00 }}
  - {{ asset: amzn, day: 2022-06-08, close: 121.18 }}
  - {{ asset: amzn, day: 2022-06-09, close: 116.15 }}
"#
        ));
        let days = &p.series[&AccountId::new("a")].days;
        // Twenty shares at adjusted closes, carrying Friday across the weekend.
        let values = [
            dec!(2447),
            dec!(2447),
            dec!(2447),
            dec!(2495.80),
            dec!(2460),
            dec!(2423.60),
            dec!(2323),
        ];
        assert_eq!(days.len(), values.len());
        for (row, expected) in days.iter().zip(values) {
            assert_eq!(
                row.investment_market_value_base, expected,
                "split {day} on {}",
                row.date
            );
            assert_eq!(row.book_basis_base, dec!(2000), "{}", row.date);
        }
    }
}

// #2785. Expected flows come from the quantities and quotes in the fixture.
// Checking only the portfolio or adding the accounts misses a misallocation.
mod transfer_attribution {
    use super::*;

    fn fixture() -> Scenario {
        serde_yaml::from_str(include_str!("fixtures/scenarios/edge/EDGE-TXF-25.yaml")).unwrap()
    }

    fn check(
        p: &Pipeline,
        ids: &[&str],
        period: Window,
        money_in: i64,
        money_out: i64,
        gain: i64,
    ) -> PerformanceResult {
        let [money_in, money_out, gain] = [money_in, money_out, gain].map(Decimal::from);
        let lots = p.lots();
        let accounts: Vec<_> = ids.iter().copied().map(AccountId::new).collect();
        let read = |profile| {
            let inputs = p.inputs_for(&lots, profile);
            measure_scope(&inputs, "scope", &accounts, period, profile, false).unwrap()
        };
        let dashboard = read(MeasureProfile::Dashboard);
        let summary = read(MeasureProfile::Summary);
        let full = read(MeasureProfile::Full);
        for (profile, result) in [
            ("Dashboard", &dashboard),
            ("Summary", &summary),
            ("Full", &full),
        ] {
            let amounts = &result.amounts;
            assert_eq!(amounts.money_in, Some(money_in), "{ids:?} {profile}");
            assert_eq!(amounts.money_out, Some(money_out), "{ids:?} {profile}");
            assert_eq!(
                amounts.end_value.unwrap() - amounts.start_value.unwrap() - money_in + money_out,
                gain
            );
            assert_eq!(amounts.gain, Some(gain), "{ids:?} {profile}");
        }
        assert_eq!(
            [
                dashboard.summary.amount,
                summary.summary.amount,
                full.summary.amount
            ],
            [Some(gain); 3],
            "{ids:?} {period:?} Dashboard, Summary, Full"
        );
        assert_gain(&summary, gain);
        assert_gain(&full, gain);
        assert_eq!(summary.attribution, full.attribution);
        assert_eq!(full.attribution.contributions, money_in);
        assert_eq!(full.attribution.distributions, money_out);
        if let [id] = ids {
            let direct = account(p, id, period);
            assert_gain(&direct, gain);
            assert_eq!(direct.attribution, full.attribution);
        }
        full
    }

    #[test]
    fn transfer_inside_the_portfolio_leaves_the_purchase_intact() {
        let p = Pipeline::from_scenario(&fixture());
        let both = check(&p, &["acc-a", "acc-b"], Window::default(), 1000, 0, 320);
        assert_eq!(both.attribution.realized_pnl, dec!(0));
        assert_eq!(both.attribution.unrealized_pnl_change, dec!(320));
        let lots = p.lots();
        let received = lots
            .iter()
            .find(|lot| lot.account.as_str() == "acc-b")
            .unwrap();
        assert_eq!(received.remaining_cost_basis_base, dec!(1000));
    }

    #[test]
    fn sender_keeps_the_move_before_delivery_without_a_sale() {
        let p = Pipeline::from_scenario(&fixture());
        let a = check(&p, &["acc-a"], Window::default(), 1000, 1260, 260);
        assert_eq!(a.attribution.realized_pnl, dec!(0));
        assert_eq!(a.attribution.unrealized_pnl_change, dec!(260));
    }

    #[test]
    fn receiver_starts_at_market_value_even_on_the_transfer_date() {
        let p = Pipeline::from_scenario(&fixture());
        for start in [None, Some("2025-01-01"), Some("2025-01-03")] {
            let period = Window {
                start: start.map(|d| d.parse().unwrap()),
                end: None,
            };
            let b = check(&p, &["acc-b"], period, 1260, 0, 60);
            assert_eq!(b.attribution.unrealized_pnl_change, dec!(60));
        }
    }

    #[test]
    fn a_later_window_does_not_count_the_transfer_again() {
        let p = Pipeline::from_scenario(&fixture());
        let period = Window {
            start: Some("2025-01-04".parse().unwrap()),
            end: None,
        };
        check(&p, &["acc-b"], period, 0, 0, 60);
    }

    #[test]
    fn a_fall_after_delivery_is_a_loss_even_above_purchase_price() {
        let mut s = fixture();
        s.quotes.last_mut().unwrap().close = Dec(dec!(120));
        let p = Pipeline::from_scenario(&s);
        check(&p, &["acc-a", "acc-b"], Window::default(), 1000, 0, 200);
        check(&p, &["acc-b"], Window::default(), 1260, 0, -60);
    }

    #[test]
    fn sale_realizes_only_the_receivers_gain_and_charges_the_fee_once() {
        let mut s = fixture();
        s.activities.push(serde_yaml::from_str(
            "{ id: sell, account: acc-b, type: SELL, date: 2025-01-06T11:00:00Z, asset: aapl, quantity: 10, unit_price: 132, amount: 1315, fee: 5 }"
        ).unwrap());
        let p = Pipeline::from_scenario(&s);
        let both = check(&p, &["acc-a", "acc-b"], Window::default(), 1000, 0, 315);
        assert_eq!(both.attribution.realized_pnl, dec!(320));
        let b = check(&p, &["acc-b"], Window::default(), 1260, 0, 55);
        assert_eq!(b.attribution.realized_pnl, dec!(60));
        assert_eq!(b.attribution.unrealized_pnl_change, dec!(0));
        assert_eq!(b.attribution.fees, dec!(5));
    }

    #[test]
    fn issue_2785_sale_after_an_internal_hop_realizes_only_the_selected_accounts_gain() {
        let mut s = fixture();
        s.accounts
            .push(serde_yaml::from_str("{ id: acc-c, currency: USD }").unwrap());
        s.quotes.insert(
            2,
            serde_yaml::from_str("{ asset: aapl, day: 2025-01-04, close: 130 }").unwrap(),
        );
        let hop: Vec<ActivitySpec> = serde_yaml::from_str(r#"
  - { id: out-b, account: acc-b, type: TRANSFER_OUT, date: 2025-01-04T10:00:00Z, asset: aapl, quantity: 10, source_group_id: g2 }
  - { id: in-c, account: acc-c, type: TRANSFER_IN, date: 2025-01-04T10:01:00Z, asset: aapl, quantity: 10, source_group_id: g2 }
  - { id: sell, account: acc-c, type: SELL, date: 2025-01-06T11:00:00Z, asset: aapl, quantity: 10, unit_price: 132, amount: 1320 }
"#).unwrap();
        s.activities.extend(hop);
        let p = Pipeline::from_scenario(&s);
        // A paid 100, B received at 126, C received at 130 and sold at 132.
        check(
            &p,
            &["acc-a", "acc-b", "acc-c"],
            Window::default(),
            1000,
            0,
            320,
        );
        check(&p, &["acc-c"], Window::default(), 1300, 0, 20);
        let bc = check(&p, &["acc-b", "acc-c"], Window::default(), 1260, 0, 60);
        assert_eq!(
            (
                bc.attribution.realized_pnl,
                bc.attribution.unrealized_pnl_change
            ),
            (dec!(60), dec!(0))
        );

        // Only four shares move on to C. Selling two realizes 2 × (132 - 126).
        for leg in s
            .activities
            .iter_mut()
            .filter(|a| a.source_group_id.as_deref() == Some("g2"))
        {
            leg.quantity = Some(Dec(dec!(4)));
        }
        let sale = s.activities.last_mut().unwrap();
        sale.quantity = Some(Dec(dec!(2)));
        sale.amount = Some(Dec(dec!(264)));
        let p = Pipeline::from_scenario(&s);
        let bc = check(&p, &["acc-b", "acc-c"], Window::default(), 1260, 0, 60);
        assert_eq!(bc.attribution.realized_pnl, dec!(12));
        assert_eq!(bc.attribution.unrealized_pnl_change, dec!(48));
    }

    #[test]
    fn a_funded_receiver_counts_a_transfer_day_fee_once() {
        let mut s = fixture();
        let extra: Vec<ActivitySpec> = serde_yaml::from_str(
            r#"
  - { id: cash, account: acc-b, type: DEPOSIT, date: 2025-01-02T09:00:00Z, amount: 100 }
  - { id: fee, account: acc-b, type: FEE, date: 2025-01-03T12:00:00Z, amount: 25 }
"#,
        )
        .unwrap();
        s.activities.extend(extra);
        let p = Pipeline::from_scenario(&s);
        check(&p, &["acc-a", "acc-b"], Window::default(), 1100, 0, 295);
        let b = check(&p, &["acc-b"], Window::default(), 1360, 0, 35);
        assert_eq!(b.attribution.fees, dec!(25));
    }

    fn partial_transfer(method: &str) -> Pipeline {
        let mut s = fixture();
        let buys: Vec<ActivitySpec> = serde_yaml::from_str(r#"
  - { id: low, account: acc-a, type: BUY, date: 2025-01-02T11:00:00Z, asset: aapl, quantity: 5, unit_price: 80, amount: 400 }
  - { id: high, account: acc-a, type: BUY, date: 2025-01-02T12:00:00Z, asset: aapl, quantity: 5, unit_price: 120, amount: 600 }
"#).unwrap();
        s.activities.retain(|a| a.id != "buy");
        for leg in s
            .activities
            .iter_mut()
            .filter(|a| a.source_group_id.is_some())
        {
            leg.quantity = Some(Dec(dec!(4)));
        }
        s.activities.extend(buys);
        for account in &mut s.accounts {
            account.cost_basis_method = Some(method.into());
        }
        Pipeline::from_scenario(&s)
    }

    #[test]
    fn partial_transfer_carries_the_selected_lots_at_cost() {
        for (method, cost) in [
            ("FIFO", dec!(320)),
            ("LIFO", dec!(480)),
            ("HIFO", dec!(480)),
            ("WAC", dec!(400)),
        ] {
            let p = partial_transfer(method);
            let carried: Decimal = p
                .lots()
                .iter()
                .filter(|l| l.account.as_str() == "acc-b")
                .map(|l| l.remaining_cost_basis_base)
                .sum();
            assert_eq!(carried, cost, "{method}");
        }
    }

    #[test]
    fn partial_transfer_gain_is_independent_of_the_lots_selected() {
        for method in ["FIFO", "LIFO", "HIFO", "WAC"] {
            let p = partial_transfer(method);
            // A holds six at 132 and sent four at 126. B gained 4 x (132 - 126).
            check(&p, &["acc-a", "acc-b"], Window::default(), 1000, 0, 320);
            check(&p, &["acc-a"], Window::default(), 1000, 504, 296);
            check(&p, &["acc-b"], Window::default(), 504, 0, 24);
        }
    }

    #[test]
    fn moving_the_transfer_price_only_redistributes_the_gain() {
        let mut s = fixture();
        for price in [80, 100, 126, 140] {
            s.quotes[1].close = Dec(Decimal::from(price));
            let p = Pipeline::from_scenario(&s);
            let period = Window::default();
            let a = check(&p, &["acc-a"], period, 1000, 10 * price, 10 * (price - 100));
            let b = check(&p, &["acc-b"], period, 10 * price, 0, 10 * (132 - price));
            let both = check(&p, &["acc-a", "acc-b"], period, 1000, 0, 320);
            assert_eq!(
                a.attribution.pnl() + b.attribution.pnl(),
                both.attribution.pnl()
            );
        }
    }

    #[test]
    fn partial_sale_uses_the_delivery_price_even_in_a_later_window() {
        let mut s = fixture();
        s.activities.push(serde_yaml::from_str(
            "{ id: sell, account: acc-b, type: SELL, date: 2025-01-06T11:00:00Z, asset: aapl, quantity: 4, unit_price: 130, amount: 520 }"
        ).unwrap());
        let p = Pipeline::from_scenario(&s);
        // Four sold at 130 and six held at 132, all received at 126.
        for (start, money_in) in [(None, 1260), (Some("2025-01-04"), 0)] {
            let period = Window {
                start: start.map(|d| d.parse().unwrap()),
                end: None,
            };
            let b = check(&p, &["acc-b"], period, money_in, 0, 52);
            assert_eq!(b.attribution.realized_pnl, dec!(16));
            assert_eq!(b.attribution.unrealized_pnl_change, dec!(36));
        }
        // A sale after the report must not turn earlier appreciation into realized P&L.
        let before = Window {
            start: None,
            end: Some("2025-01-05".parse().unwrap()),
        };
        let b = check(&p, &["acc-b"], before, 1260, 0, 0);
        assert_eq!(b.attribution.realized_pnl, dec!(0));
    }

    #[test]
    fn a_fee_on_arrival_is_not_absorbed_into_a_combined_opening_value() {
        let mut s = fixture();
        s.accounts
            .push(serde_yaml::from_str("{id: c, currency: USD}").unwrap());
        let extra: Vec<ActivitySpec> = serde_yaml::from_str(
            r#"
  - { id: cash, account: c, type: DEPOSIT, date: 2025-01-03T09:00:00Z, amount: 100 }
  - { id: fee, account: acc-b, type: FEE, date: 2025-01-03T12:00:00Z, amount: 25 }
"#,
        )
        .unwrap();
        s.activities.extend(extra);
        let p = Pipeline::from_scenario(&s);
        check(&p, &["acc-b"], Window::default(), 1260, 0, 35);
        check(&p, &["acc-b", "c"], Window::default(), 1360, 0, 35);
    }

    // Yahoo Finance NVDA daily Close (split-adjusted, rounded to $0.001).
    // The trades are synthetic, in trade-date units.
    // https://query1.finance.yahoo.com/v8/finance/chart/NVDA?period1=1717372800&period2=1718150400&interval=1d&events=splits
    fn nvda_split() -> Scenario {
        serde_yaml::from_str(
            r#"
id: NVDA-SPLIT
policy: { base_currency: USD, timezone: UTC, as_of: 2024-06-10 }
accounts:
  - { id: a, currency: USD }
  - { id: b, currency: USD }
assets:
  - { id: nvda, quote_ccy: USD }
activities:
  - { id: dep, account: a, type: DEPOSIT, date: 2024-06-03T13:30:00Z, amount: 11500 }
  - { id: buy, account: a, type: BUY, date: 2024-06-03T20:00:00Z, asset: nvda, quantity: 10, unit_price: 1150, amount: 11500 }
  - { id: out, account: a, type: TRANSFER_OUT, date: 2024-06-04T15:00:00Z, asset: nvda, quantity: 10, source_group_id: move }
  - { id: in, account: b, type: TRANSFER_IN, date: 2024-06-04T15:01:00Z, asset: nvda, quantity: 10, source_group_id: move }
  - { id: sale, account: b, type: SELL, date: 2024-06-07T20:00:00Z, asset: nvda, quantity: 4, unit_price: 1208.88, amount: 4835.52 }
  - { id: split, account: b, type: SPLIT, date: 2024-06-10T13:30:00Z, asset: nvda, amount: 10 }
quotes:
  - { asset: nvda, day: 2024-06-03, close: 115.000 }
  - { asset: nvda, day: 2024-06-04, close: 116.437 }
  - { asset: nvda, day: 2024-06-05, close: 122.440 }
  - { asset: nvda, day: 2024-06-06, close: 120.998 }
  - { asset: nvda, day: 2024-06-07, close: 120.888 }
  - { asset: nvda, day: 2024-06-10, close: 121.790 }
"#,
        )
        .unwrap()
    }

    fn check_nvda_sale(s: &Scenario, entry: Decimal, fee: Decimal) {
        // Same investment three ways: Yahoo closes, original closes with a
        // recorded split, and the equivalent unsplit shares throughout.
        let mut original = s.clone();
        for quote in original
            .quotes
            .iter_mut()
            .filter(|q| q.day < s.policy.as_of)
        {
            quote.close.0 *= dec!(10);
        }
        let mut unsplit = original.clone();
        unsplit.activities.retain(|a| a.activity_type != "SPLIT");
        unsplit.quotes.last_mut().unwrap().close.0 *= dec!(10);
        for scenario in [s, &original, &unsplit] {
            assert_nvda_breakdown(scenario, entry, fee);
        }
    }

    fn assert_nvda_breakdown(s: &Scenario, entry: Decimal, fee: Decimal) {
        let p = Pipeline::from_scenario(s);
        // Friday's sale stays realized at 4 x (1208.88 - entry). Only the
        // six remaining shares participate in Monday's price movement.
        let realized = dec!(4) * (dec!(1208.88) - entry);
        let friday = Window {
            start: None,
            end: Some("2024-06-07".parse().unwrap()),
        };
        let before = dec!(6) * (dec!(1208.88) - entry);
        let after = dec!(60) * dec!(121.79) - dec!(6) * entry;
        let breakdown = |period, unrealized: Decimal| {
            let b = account(&p, "b", period);
            assert_gain(&b, realized + unrealized - fee);
            let a = b.attribution;
            (a.realized_pnl, a.unrealized_pnl_change, a.fees)
        };
        assert_eq!(
            [
                breakdown(friday, before),
                breakdown(Window::default(), after)
            ],
            [(realized, before, fee), (realized, after, fee)],
            "Friday and Monday (realized, unrealized, fees)"
        );
    }

    #[test]
    fn nvda_split_preserves_a_partial_sale_before_the_split() {
        check_nvda_sale(&nvda_split(), dec!(1164.37), dec!(0));
    }

    #[test]
    fn nvda_split_sales_on_both_sides_use_their_own_units() {
        let mut s = nvda_split();
        s.activities.push(serde_yaml::from_str(
            "{ id: monday, account: b, type: SELL, date: 2024-06-10T20:00:00Z, asset: nvda, quantity: 60, unit_price: 121.79, amount: 7307.40 }"
        ).unwrap());
        let b = account(&Pipeline::from_scenario(&s), "b", Window::default());
        assert_gain(&b, dec!(499.22));
        assert_eq!(b.attribution.realized_pnl, dec!(499.22));
        assert_eq!(b.attribution.unrealized_pnl_change, Decimal::ZERO);
    }

    #[test]
    fn nvda_split_preserves_transfer_weights_when_one_lot_closed_before_the_split() {
        let mut s = nvda_split();
        // Same transfer, but the sale closes the first lot completely.
        s.activities.retain(|a| a.id != "buy");
        let buys: Vec<ActivitySpec> = serde_yaml::from_str(
            r#"
  - { id: first, account: a, type: BUY, date: 2024-06-03T19:59:00Z, asset: nvda, quantity: 4, unit_price: 1150, amount: 4600 }
  - { id: second, account: a, type: BUY, date: 2024-06-03T20:00:00Z, asset: nvda, quantity: 6, unit_price: 1150, amount: 6900 }
"#,
        )
        .unwrap();
        s.activities.extend(buys);
        check_nvda_sale(&s, dec!(1164.37), dec!(0));
    }

    fn nvda_purchase_with_fee() -> Scenario {
        let mut s = nvda_split();
        s.activities.retain(|a| a.source_group_id.is_none());
        for activity in &mut s.activities {
            activity.account = "b".into();
            if activity.id == "buy" || activity.id == "dep" {
                activity.amount = Some(Dec(dec!(11510)));
            }
            if activity.id == "buy" {
                activity.fee = Some(Dec(dec!(10)));
            }
        }
        s
    }

    #[test]
    fn sale_before_a_later_split_on_the_same_day() {
        // Four of ten shares at 11:00 are equivalent to forty of a hundred
        // after the 13:30 split. A lot closed at 11:00 never splits.
        for (time, units, price, realized, unrealized) in [
            ("11:00", 4, dec!(1208.88), dec!(235.52), dec!(407.40)),
            ("13:30", 40, dec!(120.888), dec!(235.52), dec!(407.40)),
            ("15:00", 40, dec!(120.888), dec!(235.52), dec!(407.40)),
            ("11:00", 10, dec!(1208.88), dec!(588.80), dec!(0)),
        ] {
            let mut s = nvda_purchase_with_fee();
            let sale = s.activities.iter_mut().find(|a| a.id == "sale").unwrap();
            sale.date = format!("2024-06-10T{time}:00Z");
            sale.quantity = Some(Dec(Decimal::from(units)));
            sale.unit_price = Some(Dec(price));
            sale.amount = Some(Dec(Decimal::from(units) * price));
            let r = scope(&Pipeline::from_scenario(&s), &["b"], Window::default());
            assert_gain(&r, realized + unrealized - dec!(10));
            let a = r.attribution;
            assert_eq!(
                (a.realized_pnl, a.unrealized_pnl_change, a.fees),
                (realized, unrealized, dec!(10)),
                "{time} {units}"
            );
        }
    }

    #[test]
    fn split_and_future_trades_preserve_the_earlier_breakdown() {
        // Keep the adjusted quote surface and split identical. Move the sale
        // across the split instant, then append an unrelated later purchase.
        let through_sale = Window {
            start: None,
            end: Some("2024-06-10".parse().unwrap()),
        };
        for mut s in under_every_method([nvda_split(), nvda_purchase_with_fee()]) {
            s.policy.as_of = "2024-06-11".parse().unwrap();
            let read = |s: &Scenario| account(&Pipeline::from_scenario(s), "b", through_sale);
            for sold in [1, 4, 10] {
                let mut before = s.clone();
                let sale = before
                    .activities
                    .iter_mut()
                    .find(|a| a.id == "sale")
                    .unwrap();
                sale.date = "2024-06-10T11:00:00Z".into();
                sale.quantity = Some(Dec(Decimal::from(sold)));
                sale.amount = Some(Dec(Decimal::from(sold) * dec!(1208.88)));
                let expected = read(&before);
                let entry = if s
                    .activities
                    .iter()
                    .any(|a| a.activity_type == "TRANSFER_IN")
                {
                    dec!(1164.37)
                } else {
                    dec!(1150)
                };
                assert_eq!(
                    expected.attribution.realized_pnl,
                    Decimal::from(sold) * (dec!(1208.88) - entry),
                    "{}",
                    s.id
                );
                if sold == 10 {
                    assert_eq!(
                        expected.attribution.unrealized_pnl_change,
                        dec!(0),
                        "{}",
                        s.id
                    );
                }
                let mut after = before.clone();
                let sale = after
                    .activities
                    .iter_mut()
                    .find(|a| a.id == "sale")
                    .unwrap();
                sale.date = "2024-06-10T15:00:00Z".into();
                sale.quantity = Some(Dec(Decimal::from(sold * 10)));
                sale.unit_price = Some(Dec(dec!(120.888)));
                for variant in [&mut before, &mut after] {
                    let r = read(variant);
                    assert_eq!(r.attribution, expected.attribution, "{} sold {sold}", s.id);
                    assert_eq!(r.amounts, expected.amounts);
                    variant.activities.push(serde_yaml::from_str(
                        "{ id: later, account: b, type: BUY, date: 2024-06-11T15:00:00Z, asset: nvda, quantity: 5, unit_price: 120, amount: 605, fee: 5 }",
                    ).unwrap());
                    let later = read(variant);
                    assert_eq!(later.attribution, r.attribution, "{} sold {sold}", s.id);
                    assert_eq!(later.amounts, r.amounts);
                }
            }
        }
    }

    #[test]
    fn nvda_split_preserves_purchase_fee_allocation_without_a_transfer() {
        check_nvda_sale(&nvda_purchase_with_fee(), dec!(1150), dec!(10));
    }

    #[test]
    fn a_purchase_fee_is_counted_once_across_a_split_sale_and_delivery() {
        let p = pipeline(
            r#"
id: SPLIT-SALE-TRANSFER
policy: { base_currency: USD, timezone: UTC, as_of: 2025-01-06 }
accounts:
  - { id: a, currency: USD }
  - { id: b, currency: USD }
assets:
  - { id: x, quote_ccy: USD }
activities:
  - { id: dep, account: a, type: DEPOSIT, date: 2025-01-01T09:00:00Z, amount: 303 }
  - { id: buy, account: a, type: BUY, date: 2025-01-01T10:00:00Z, asset: x, quantity: 3, unit_price: 100, fee: 3, amount: 303 }
  - { id: split, account: a, type: SPLIT, date: 2025-01-02T11:00:00Z, asset: x, amount: 2 }
  - { id: sale, account: a, type: SELL, date: 2025-01-03T10:00:00Z, asset: x, quantity: 4, unit_price: 55, amount: 220 }
  - { id: out, account: a, type: TRANSFER_OUT, date: 2025-01-04T10:00:00Z, asset: x, quantity: 2, source_group_id: g }
  - { id: in, account: b, type: TRANSFER_IN, date: 2025-01-04T11:00:00Z, asset: x, quantity: 2, source_group_id: g }
quotes:
  - { asset: x, day: 2025-01-01, close: 100 }
  - { asset: x, day: 2025-01-02, close: 50 }
  - { asset: x, day: 2025-01-03, close: 55 }
  - { asset: x, day: 2025-01-04, close: 60 }
  - { asset: x, day: 2025-01-06, close: 65 }
"#,
        );
        let a = check(&p, &["a"], Window::default(), 303, 120, 37);
        assert_eq!(a.attribution.fees, dec!(3));
        assert_eq!(a.attribution.realized_pnl, dec!(20));
        assert_eq!(a.attribution.unrealized_pnl_change, dec!(20));
        check(&p, &["b"], Window::default(), 120, 0, 10);
        check(&p, &["a", "b"], Window::default(), 303, 0, 47);
    }

    #[test]
    fn a_delivery_covering_the_entire_short_still_charges_the_transfer_fee() {
        let mut s = fixture();
        let extra: Vec<ActivitySpec> = serde_yaml::from_str(r#"
  - { id: cash, account: acc-b, type: DEPOSIT, date: 2025-01-02T08:00:00Z, amount: 500 }
  - { id: short, account: acc-b, type: SELL, subtype: POSITION_OPEN, date: 2025-01-02T09:00:00Z, asset: aapl, quantity: 10, unit_price: 100, amount: 1000 }
"#).unwrap();
        s.activities.extend(extra);
        s.activities.iter_mut().find(|a| a.id == "in").unwrap().fee = Some(Dec(dec!(5)));
        let p = Pipeline::from_scenario(&s);
        let b = check(&p, &["acc-b"], Window::default(), 1760, 0, -265);
        assert_eq!(b.attribution.realized_pnl, dec!(-260));
        let both = check(&p, &["acc-a", "acc-b"], Window::default(), 1500, 0, -5);
        assert_eq!(both.attribution.fees, dec!(5));
    }

    // #1782: the sender's loss predates the transfer. The receiving account
    // has no gain while the bond stays at the delivery price.
    #[test]
    fn issue_1782_bond_transferred_below_cost_reconciles_in_each_account() {
        let p = pipeline(
            r#"
id: BOND-1782
policy: { base_currency: EUR, timezone: UTC, as_of: 2026-01-09 }
accounts:
  - { id: a, currency: EUR }
  - { id: b, currency: EUR }
assets:
  - { id: bond, quote_ccy: EUR, instrument_type: BOND }
activities:
  - { id: dep, account: a, type: DEPOSIT, date: 2026-01-05T09:00:00Z, amount: 12000 }
  - { id: buy, account: a, type: BUY, date: 2026-01-05T10:00:00Z, asset: bond, quantity: 10000, unit_price: 1.20, amount: 12000 }
  - { id: out, account: a, type: TRANSFER_OUT, date: 2026-01-07T10:00:00Z, asset: bond, quantity: 10000, unit_price: 1.20, source_group_id: g, metadata: { flow: { is_external: false } } }
  - { id: in, account: b, type: TRANSFER_IN, date: 2026-01-07T10:01:00Z, asset: bond, quantity: 10000, unit_price: 1.20, source_group_id: g, metadata: { flow: { is_external: false } } }
quotes:
  - { asset: bond, day: 2026-01-05, close: 1.20 }
  - { asset: bond, day: 2026-01-07, close: 1.10 }
  - { asset: bond, day: 2026-01-09, close: 1.10 }
"#,
        );
        let period = Window::default();
        let receiver = check(&p, &["b"], period, 11000, 0, 0);
        assert_eq!(receiver.attribution.unrealized_pnl_change, dec!(0));
        let sender = check(&p, &["a"], period, 12000, 11000, -1000);
        assert_eq!(sender.attribution.unrealized_pnl_change, dec!(-1000));
        check(&p, &["a", "b"], period, 12000, 0, -1000);
        let lots = p.lots();
        let received = lots.iter().find(|l| l.account.as_str() == "b").unwrap();
        assert_eq!(received.remaining_cost_basis_base, dec!(12000));
    }

    fn usd_transfer_in_cad() -> Scenario {
        let mut s = fixture();
        s.policy.base_currency = "CAD".into();
        for quote in &mut s.quotes {
            quote.close = Dec(dec!(100));
        }
        s.fx_rates = serde_yaml::from_str(
            r#"
  - { from: USD, to: CAD, day: 2025-01-02, rate: 1.4 }
  - { from: USD, to: CAD, day: 2025-01-03, rate: 1.5 }
  - { from: USD, to: CAD, day: 2025-01-06, rate: 1.5 }
"#,
        )
        .unwrap();
        s
    }

    #[test]
    fn transfer_fx_before_delivery_belongs_to_sender_only() {
        let p = Pipeline::from_scenario(&usd_transfer_in_cad());
        let period = Window::default();
        let sender = check(&p, &["acc-a"], period, 1400, 1500, 100);
        let receiver = check(&p, &["acc-b"], period, 1500, 0, 0);
        let both = check(&p, &["acc-a", "acc-b"], period, 1400, 0, 100);
        for (result, fx) in [(sender, dec!(100)), (receiver, dec!(0)), (both, dec!(100))] {
            assert_eq!(result.attribution.unrealized_pnl_change, Decimal::ZERO);
            assert_eq!(result.attribution.fx_effect, fx);
        }
    }

    #[test]
    fn transfer_fx_and_price_can_cancel_at_delivery() {
        let mut s = usd_transfer_in_cad();
        for q in s.quotes.iter_mut().skip(1) {
            q.close = Dec(dec!(112));
        }
        for fx in s.fx_rates.iter_mut().skip(1) {
            fx.rate = Dec(dec!(1.25));
        }
        // The CAD value stayed at 1400, but the stock gained USD 120.
        let p = Pipeline::from_scenario(&s);
        let a = check(&p, &["acc-a"], Window::default(), 1400, 1400, 0);
        let b = check(&p, &["acc-b"], Window::default(), 1400, 0, 0);
        assert_eq!(a.attribution.unrealized_pnl_change, dec!(150));
        assert_eq!(a.attribution.fx_effect, dec!(-150));
        assert_eq!(b.attribution.unrealized_pnl_change, Decimal::ZERO);
        assert_eq!(b.attribution.fx_effect, Decimal::ZERO);

        // After delivery, a sale at the unchanged price and FX rate has no gain.
        s.activities.push(serde_yaml::from_str(
            "{ id: sale, account: acc-b, type: SELL, date: 2025-01-06T11:00:00Z, asset: aapl, quantity: 10, unit_price: 112, amount: 1120 }"
        ).unwrap());
        let p = Pipeline::from_scenario(&s);
        let period = Window {
            start: Some("2025-01-04".parse().unwrap()),
            end: None,
        };
        let b = check(&p, &["acc-b"], period, 0, 0, 0);
        assert_eq!(
            (b.attribution.unrealized_pnl_change, b.attribution.fx_effect),
            (Decimal::ZERO, Decimal::ZERO)
        );
    }

    #[test]
    fn transfer_fx_sale_releases_only_the_sold_shares_adjustment() {
        let mut s = usd_transfer_in_cad();
        s.quotes.last_mut().unwrap().close = Dec(dec!(110));
        s.fx_rates.last_mut().unwrap().rate = Dec(dec!(1.6));
        for (sold, realized, unrealized, fx) in [(4, 104, 96, 60), (10, 260, 0, 0)] {
            let mut sale = s.clone();
            sale.activities.push(serde_yaml::from_str(&format!(
                "{{ id: sale, account: acc-b, type: SELL, date: 2025-01-06T11:00:00Z, asset: aapl, quantity: {sold}, unit_price: 110, amount: {} }}", sold * 110
            )).unwrap());
            let p = Pipeline::from_scenario(&sale);
            // Per share: CAD 26 since delivery. For unsold shares this is
            // USD 10 at 1.6 plus CAD 10 of FX on the USD 100 entry price.
            for (start, inflow) in [(None, 1500), (Some("2025-01-04"), 0)] {
                let period = Window {
                    start: start.map(|d| d.parse().unwrap()),
                    end: None,
                };
                let b = check(&p, &["acc-b"], period, inflow, 0, 260);
                assert_eq!(b.attribution.realized_pnl, Decimal::from(realized));
                assert_eq!(
                    b.attribution.unrealized_pnl_change,
                    Decimal::from(unrealized)
                );
                assert_eq!(b.attribution.fx_effect, Decimal::from(fx));
            }
        }
    }

    #[test]
    fn issue_2785_flat_after_transfer_in_ron() {
        let p = pipeline(
            r#"
id: ISSUE-2785
policy: { base_currency: RON, timezone: UTC, as_of: 2026-01-09 }
accounts:
  - { id: a, currency: RON }
  - { id: b, currency: USD }
assets:
  - { id: demo, quote_ccy: USD }
activities:
  - { id: dep, account: a, type: DEPOSIT, date: 2026-01-05T09:00:00Z, amount: 100 }
  - { id: buy, account: a, type: BUY, date: 2026-01-05T10:00:00Z, asset: demo, quantity: 10, unit_price: 1, amount: 10, currency: USD, fx_rate: 5 }
  - { id: out, account: a, type: TRANSFER_OUT, date: 2026-01-07T10:00:00Z, asset: demo, quantity: 10, unit_price: 2, currency: USD, source_group_id: g, metadata: { flow: { is_external: false } } }
  - { id: in, account: b, type: TRANSFER_IN, date: 2026-01-07T10:01:00Z, asset: demo, quantity: 10, unit_price: 2, currency: USD, source_group_id: g, metadata: { flow: { is_external: false } } }
quotes:
  - { asset: demo, day: 2026-01-05, close: 1 }
  - { asset: demo, day: 2026-01-06, close: 2 }
  - { asset: demo, day: 2026-01-07, close: 2 }
  - { asset: demo, day: 2026-01-08, close: 2 }
  - { asset: demo, day: 2026-01-09, close: 2 }
fx_rates:
  - { from: USD, to: RON, day: 2026-01-05, rate: 5 }
  - { from: USD, to: RON, day: 2026-01-06, rate: 5 }
  - { from: USD, to: RON, day: 2026-01-07, rate: 5 }
  - { from: USD, to: RON, day: 2026-01-08, rate: 5 }
  - { from: USD, to: RON, day: 2026-01-09, rate: 5 }
"#,
        );
        let lots = p.lots();
        let received = lots.iter().find(|lot| lot.account.as_str() == "b").unwrap();
        assert_eq!(received.remaining_cost_basis_base, dec!(50));
        let period = Window::default();
        check(&p, &["a", "b"], period, 100, 0, 50);
        check(&p, &["a"], period, 100, 100, 50);
        check(&p, &["b"], period, 100, 0, 0);
    }

    fn with_flat_holdings() -> Scenario {
        let mut s = fixture();
        s.accounts.push(
            serde_yaml::from_str("{ id: h, currency: USD, tracking_mode: HOLDINGS }").unwrap(),
        );
        s.observed_snapshots = serde_yaml::from_str(
            r#"
  - { account: h, date: 2025-01-02, positions: [], cash: { USD: 500 } }
  - { account: h, date: 2025-01-06, positions: [], cash: { USD: 500 } }
"#,
        )
        .unwrap();
        s
    }

    #[test]
    fn sold_transfer_with_flat_holdings_account() {
        let s = with_flat_holdings();
        for sold in [4, 10] {
            let mut sale = s.clone();
            sale.activities.push(serde_yaml::from_str(&format!(
                "{{ id: sale, account: acc-b, type: SELL, date: 2025-01-06T11:00:00Z, asset: aapl, quantity: {sold}, unit_price: 132, amount: {} }}", sold * 132
            )).unwrap());
            let p = Pipeline::from_scenario(&sale);
            // Adding a flat holdings account must not move gain between buckets.
            // A+B earned $32/share since purchase, B earned $6 since delivery.
            for (ids, per_share) in [(&["acc-a", "acc-b"][..], 32), (&["acc-b"][..], 6)] {
                let mut mixed = ids.to_vec();
                mixed.push("h");
                for accounts in [ids, &mixed] {
                    let r = scope(&p, accounts, Window::default());
                    assert_gain(&r, Decimal::from(10 * per_share));
                    assert_eq!(
                        (
                            r.attribution.realized_pnl,
                            r.attribution.unrealized_pnl_change
                        ),
                        (
                            Decimal::from(sold * per_share),
                            Decimal::from((10 - sold) * per_share)
                        ),
                        "{accounts:?} sold {sold}"
                    );
                }
            }
        }
    }

    #[test]
    fn flat_holdings_preserve_gain_across_delivery_days() {
        let mut s = with_flat_holdings();
        s.activities.iter_mut().find(|a| a.id == "in").unwrap().date =
            "2025-01-04T10:01:00Z".into();
        s.quotes.insert(
            2,
            serde_yaml::from_str("{ asset: aapl, day: 2025-01-04, close: 132 }").unwrap(),
        );
        let p = Pipeline::from_scenario(&s);
        let lots = p.lots();
        let inputs = p.measure_inputs(&lots);
        // All 10 units moved internally. The 126 -> 132 gain in transit
        // belongs to the scope. A flat cash account earns nothing.
        let ids = ["acc-a", "acc-b", "h"].map(AccountId::new);
        for scope in [&ids[..2], &ids[..]] {
            for profile in [
                MeasureProfile::Dashboard,
                MeasureProfile::Summary,
                MeasureProfile::Full,
            ] {
                let r = measure_scope(&inputs, "scope", scope, Window::default(), profile, false)
                    .unwrap();
                assert_eq!(r.summary.amount, Some(dec!(320)), "{scope:?} {profile:?}");
                assert_eq!(r.amounts.gain, Some(dec!(320)));
                if profile != MeasureProfile::Dashboard {
                    assert_gain(&r, dec!(320));
                    assert_eq!(r.attribution.contributions, dec!(1000));
                    assert_eq!(r.attribution.distributions, Decimal::ZERO);
                }
            }
        }
        // On the delivery close the entire change is already in the price.
        let after = Window {
            start: Some("2025-01-04".parse().unwrap()),
            end: None,
        };
        assert_gain(&scope(&p, &["acc-a", "acc-b", "h"], after), Decimal::ZERO);
    }

    fn unrelated_late_purchase() -> Scenario {
        let mut s = with_flat_holdings();
        s.accounts
            .push(serde_yaml::from_str("{ id: c, currency: USD }").unwrap());
        s.assets
            .push(serde_yaml::from_str("{ id: fund, quote_ccy: USD }").unwrap());
        s.activities.extend(serde_yaml::from_str::<Vec<_>>(r#"
  - { id: cash, account: c, type: DEPOSIT, date: 2025-01-05T10:00:00Z, amount: 1000 }
  - { id: investment, account: c, type: BUY, date: 2025-01-05T11:00:00Z, asset: fund, quantity: 10, unit_price: 100, amount: 1000 }
"#).unwrap());
        for q in &mut s.quotes {
            q.close = Dec(dec!(100));
        }
        s.quotes.extend(
            serde_yaml::from_str::<Vec<_>>(
                r#"
  - { asset: fund, day: 2025-01-05, close: 100 }
  - { asset: fund, day: 2025-01-06, close: 110 }
"#,
            )
            .unwrap(),
        );
        s
    }

    #[test]
    fn mixed_return_keeps_unrelated_capital_separate() {
        let s = unrelated_late_purchase();
        // C earns 100 on its own opening capital of 1000. Whether the A-to-B
        // delivery falls inside the window cannot change C's denominator.
        let p = Pipeline::from_scenario(&s);
        for day in ["2025-01-02", "2025-01-04"] {
            let period = Window {
                start: Some(day.parse().unwrap()),
                end: None,
            };
            let r = scope(&p, &["acc-a", "acc-b", "c", "h"], period);
            assert_gain(&r, dec!(100));
            assert_eq!(r.amounts.capital, Some(dec!(2500)));
            assert_eq!(r.returns.return_on_cost.period, Some(dec!(0.04)));
        }
    }

    #[test]
    fn independent_deliveries_keep_their_own_opening_capital() {
        let mut s = unrelated_late_purchase();
        s.accounts
            .push(serde_yaml::from_str("{ id: d, currency: USD }").unwrap());
        s.activities.push(serde_yaml::from_str(
            "{ id: cash-d, account: d, type: DEPOSIT, date: 2025-01-05T10:00:00Z, amount: 500 }",
        ).unwrap());
        let period = Window {
            start: Some("2025-01-02".parse().unwrap()),
            end: None,
        };
        let read = |s: &Scenario| {
            scope(
                &Pipeline::from_scenario(s),
                &["acc-a", "acc-b", "c", "d", "h"],
                period,
            )
        };
        let held = read(&s);
        s.activities.extend(serde_yaml::from_str::<Vec<_>>(r#"
  - { id: out-c, account: c, type: TRANSFER_OUT, date: 2025-01-06T10:00:00Z, asset: fund, quantity: 10, unit_price: 110, source_group_id: cd }
  - { id: in-d, account: d, type: TRANSFER_IN, date: 2025-01-06T10:01:00Z, asset: fund, quantity: 10, unit_price: 110, source_group_id: cd }
"#).unwrap());
        // A/B and C/D never interact. Moving the fund from C to D cannot
        // turn their 1,500 of opening capital into a later deposit to A/B.
        for r in [held, read(&s)] {
            assert_gain(&r, dec!(100));
            assert_eq!(r.amounts.capital, Some(dec!(3000)));
            assert_eq!(r.returns.return_on_cost.period, Some(dec!(0.03333333)));
        }
    }

    #[test]
    fn mixed_scope_keeps_results_when_a_linked_history_ends_early() {
        let mut p = Pipeline::from_scenario(&with_flat_holdings());
        p.series
            .get_mut(&AccountId::new("acc-b"))
            .unwrap()
            .days
            .pop();
        let r = scope(&p, &["acc-a", "acc-b", "h"], Window::default());
        assert_eq!(r.summary.amount, Some(dec!(260)));
        assert!(r
            .data_quality
            .warnings
            .iter()
            .any(|w| matches!(w, QualityNote::ScopeHistoryIncomplete { .. })));
    }

    #[test]
    fn wac_sale_after_a_split_and_drip_relieves_half_the_fee() {
        let p = pipeline(
            r#"
id: WAC-DRIP
policy: { base_currency: USD, timezone: UTC, as_of: 2025-01-06 }
accounts:
  - { id: a, currency: USD, cost_basis_method: WAC }
assets:
  - { id: x, quote_ccy: USD }
activities:
  - { id: dep, account: a, type: DEPOSIT, date: 2025-01-02T09:00:00Z, amount: 5000 }
  - { id: b1, account: a, type: BUY, date: 2025-01-02T10:00:00Z, asset: x, quantity: 5, unit_price: 100, amount: 524, fee: 24 }
  - { id: b2, account: a, type: BUY, date: 2025-01-03T10:00:00Z, asset: x, quantity: 10, unit_price: 100, amount: 1000 }
  - { id: split, account: a, type: SPLIT, date: 2025-01-04T09:00:00Z, asset: x, amount: 2 }
  - { id: drip, account: a, type: DIVIDEND, subtype: DRIP, date: 2025-01-04T10:00:00Z, asset: x, quantity: 30, unit_price: 50, amount: 1500 }
  - { id: sale, account: a, type: SELL, date: 2025-01-04T11:00:00Z, asset: x, quantity: 30, unit_price: 50, amount: 1500 }
quotes:
  - { asset: x, day: 2025-01-02, close: 50 }
  - { asset: x, day: 2025-01-04, close: 50 }
"#,
        );
        assert_eq!(
            p.bundle
                .disposals
                .iter()
                .map(|d| d.realized_pnl_base)
                .sum::<Decimal>(),
            dec!(-12)
        );
        let r = account(&p, "a", Window::default());
        assert_gain(&r, dec!(1476));
        assert_eq!(r.attribution.income, dec!(1500));
        assert_eq!(r.attribution.fees, dec!(24));
        assert_eq!(
            (
                r.attribution.realized_pnl,
                r.attribution.unrealized_pnl_change
            ),
            (dec!(0), dec!(0))
        );
    }

    #[test]
    fn wac_split_does_not_move_fees_between_disposals() {
        let mut s: Scenario = serde_yaml::from_str(r#"
id: WAC-RESET
policy: { base_currency: USD, timezone: UTC, as_of: 2025-01-09 }
accounts:
  - { id: a, currency: USD, cost_basis_method: WAC }
assets:
  - { id: x, quote_ccy: USD }
activities:
  - { id: dep, account: a, type: DEPOSIT, date: 2025-01-02T09:00:00Z, amount: 4000 }
  - { id: buy1, account: a, type: BUY, date: 2025-01-02T10:00:00Z, asset: x, quantity: 10, unit_price: 100, amount: 1000 }
  - { id: buy2, account: a, type: BUY, date: 2025-01-03T10:00:00Z, asset: x, quantity: 10, unit_price: 100, amount: 1000 }
  - { id: sale, account: a, type: SELL, date: 2025-01-04T10:00:00Z, asset: x, quantity: 5, unit_price: 100, amount: 500 }
  - { id: split, account: a, type: SPLIT, date: 2025-01-05T10:00:00Z, asset: x, amount: 2 }
  - { id: later, account: a, type: BUY, date: 2025-01-06T10:00:00Z, asset: x, quantity: 10, unit_price: 50, amount: 540, fee: 40 }
quotes:
  - { asset: x, day: 2025-01-02, close: 50 }
  - { asset: x, day: 2025-01-04, close: 50 }
  - { asset: x, day: 2025-01-05, close: 50 }
  - { asset: x, day: 2025-01-09, close: 50 }
"#).unwrap();
        let later_sale = serde_yaml::from_str("{ id: sale2, account: a, type: SELL, date: 2025-01-07T10:00:00Z, asset: x, quantity: 1, unit_price: 50, amount: 50 }").unwrap();
        // The second sale re-pools the split shares and the new purchase.
        // Neither sale has a price gain. The only loss is the purchase fee.
        let before_sale = Window {
            start: None,
            end: Some("2025-01-06".parse().unwrap()),
        };
        for early_fee in [false, true] {
            let mut scenario = s.clone();
            if early_fee {
                scenario.activities[1].fee = Some(Dec(dec!(40)));
                scenario.activities[1].amount = Some(Dec(dec!(1040)));
                scenario.activities.pop();
            }
            for period in [before_sale, Window::default()] {
                let r = account(&Pipeline::from_scenario(&scenario), "a", period);
                assert_gain(&r, dec!(-40));
                assert_eq!(
                    (
                        r.attribution.realized_pnl,
                        r.attribution.unrealized_pnl_change,
                        r.attribution.fees
                    ),
                    (dec!(0), dec!(0), dec!(40))
                );
            }
        }
        s.activities.push(later_sale);
        let p = Pipeline::from_scenario(&s);
        for period in [before_sale, Window::default()] {
            let r = account(&p, "a", period);
            assert_gain(&r, dec!(-40));
            assert_eq!(
                (
                    r.attribution.realized_pnl,
                    r.attribution.unrealized_pnl_change,
                    r.attribution.fees
                ),
                (dec!(0), dec!(0), dec!(40))
            );
        }
    }

    #[test]
    fn relay_inside_scope_realizes_only_movement_since_entry() {
        let mut p = pipeline(
            r#"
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
"#,
        );
        for (id, units, basis, gain) in [
            ("origin", dec!(9), dec!(540), dec!(196)),
            ("hub", dec!(4), dec!(184), dec!(16)),
            ("exit", dec!(5), dec!(230), dec!(41)),
        ] {
            let pos = &p.bundle.final_state.accounts[&AccountId::new(id)].positions
                [&wealthfolio_portfolio_engine::model::AssetId::new("loom")];
            assert_eq!(
                (pos.quantity, pos.total_cost_basis.round_dp(2)),
                (units, basis)
            );
            assert_gain(&account(&p, id, Window::default()), gain);
        }
        // The sale consumes 7 at 34 and 4 at 46 in the full portfolio.
        let all = check(
            &p,
            &["origin", "hub", "exit"],
            Window::default(),
            1376,
            0,
            253,
        );
        assert_eq!(all.attribution.realized_pnl, dec!(271));
        assert_eq!(all.attribution.unrealized_pnl_change, dec!(-18));
        check(&p, &["hub", "exit"], Window::default(), 1104, 0, 57);
        // SQLite sorts disposal IDs alphabetically. The older lot is z_in.
        p.bundle.disposals.sort_by(|a, b| a.id.cmp(&b.id));
        for reverse in [false, true] {
            let mut lots = p.lots();
            if reverse {
                lots.reverse();
                p.bundle.disposals.reverse();
            }
            let ids = [AccountId::new("hub"), AccountId::new("exit")];
            for profile in [MeasureProfile::Summary, MeasureProfile::Full] {
                let r = measure_scope(
                    &p.inputs_for(&lots, profile),
                    "relay",
                    &ids,
                    Window::default(),
                    profile,
                    false,
                )
                .unwrap();
                // The same sale uses entry prices of 50 and 58 for hub + exit.
                // 7 x (63 - 50) + 4 x (63 - 58) = 111, and 9 x (52 - 58) = -54.
                assert_gain(&r, dec!(57));
                assert_eq!(
                    (
                        r.attribution.realized_pnl,
                        r.attribution.unrealized_pnl_change
                    ),
                    (dec!(111), dec!(-54))
                );
            }
        }
    }

    fn incomplete_delivery(cross_day: bool) -> Scenario {
        let mut s = with_flat_holdings();
        // Only ten of twenty incoming shares have a matching outgoing lot.
        for a in &mut s.activities[2..] {
            a.quantity = Some(Dec(dec!(20)));
            a.unit_price = Some(Dec(dec!(100)));
        }
        if cross_day {
            s.activities[3].date = "2025-01-04T10:01:00Z".into();
            s.quotes.insert(
                2,
                serde_yaml::from_str("{ asset: aapl, day: 2025-01-04, close: 132 }").unwrap(),
            );
        } else {
            s.quotes.last_mut().unwrap().close = Dec(dec!(126));
        }
        s
    }

    #[test]
    fn first_day_shortfall_only_rebases_the_unmatched_shares() {
        let mut s = incomplete_delivery(false);
        // A buys ten at 100 then sends twenty. The missing ten arrive at
        // 126. Only the purchased ten earned the opening day's 260.
        s.activities[0].date = "2025-01-03T08:00:00Z".into();
        s.activities[1].date = "2025-01-03T09:00:00Z".into();
        s.quotes.remove(0);
        let p = Pipeline::from_scenario(&s);
        let r = check(&p, &["acc-a", "acc-b"], Window::default(), 2260, 0, 260);
        assert_eq!(r.amounts.start_value, Some(dec!(0)));
        assert_eq!(r.attribution.unrealized_pnl_change, dec!(260));
        assert_eq!(r.data_quality.status, QualityStatus::Ok);
        assert_eq!(r.returns.twr.period, Some(Decimal::ZERO));
        assert_eq!(r.returns.money_weighted.period, Some(dec!(0.11504425)));
        let lots = p.lots();
        let cash = scope_cash_flows(
            &p.measure_inputs(&lots),
            &[AccountId::new("acc-a"), AccountId::new("acc-b")],
            Window::default(),
        )
        .unwrap()
        .unwrap();
        assert!(cash.invested_before_opening);
        assert_eq!(cash.opening_capital, dec!(2260));
    }

    #[test]
    fn only_unmatched_units_start_at_market_when_covering_an_opposite_position() {
        let mut s = incomplete_delivery(false);
        s.activities.extend(serde_yaml::from_str::<Vec<_>>(r#"
  - { id: cash, account: acc-b, type: DEPOSIT, date: 2025-01-02T08:00:00Z, amount: 500 }
  - { id: short, account: acc-b, type: SELL, subtype: POSITION_OPEN, date: 2025-01-02T09:00:00Z, asset: aapl, quantity: 10, unit_price: 100, amount: 1000 }
"#).unwrap());
        // Both lots can have today's acquisition date. HIFO consumes
        // the higher-cost missing lot, leaving the sender's ten intact.
        let mut same_day = s.clone();
        same_day.activities[1].date = "2025-01-03T09:00:00Z".into();
        same_day.activities[3].unit_price = Some(Dec(dec!(110)));
        same_day.accounts[1].cost_basis_method = Some("HIFO".into());
        let r = check(
            &Pipeline::from_scenario(&same_day),
            &["acc-a", "acc-b"],
            Window::default(),
            2760,
            0,
            0,
        );
        assert_eq!(r.attribution.realized_pnl, dec!(-260));
        assert_eq!(r.attribution.unrealized_pnl_change, dec!(260));

        // The ten matched units carry 100 and the extra ten enter at 126.
        // FIFO covers with matched units, LIFO with the extra units, WAC
        // with half of each. Reverse both positions to check the signs.
        for reverse in [false, true] {
            if reverse {
                s.activities[1].activity_type = "SELL".into();
                s.activities[1].subtype = Some("POSITION_OPEN".into());
                s.activities.last_mut().unwrap().activity_type = "BUY".into();
                s.activities.last_mut().unwrap().subtype = None;
            }
            for (method, loss) in [
                ("FIFO", dec!(0)),
                ("LIFO", dec!(260)),
                ("WAC", dec!(130)),
                ("HIFO", dec!(0)),
            ] {
                s.accounts[1].cost_basis_method = Some(method.into());
                let p = Pipeline::from_scenario(&s);
                let r = scope(&p, &["acc-a", "acc-b"], Window::default());
                let realized = if reverse { loss } else { -loss };
                assert_eq!(
                    (
                        r.attribution.realized_pnl,
                        r.attribution.unrealized_pnl_change
                    ),
                    (realized, -realized),
                    "{method} reverse={reverse}"
                );
                assert_gain(&r, dec!(0));
            }
        }
    }

    #[test]
    fn mixed_gain_keeps_the_unmatched_delivery_external() {
        for (cross_day, gain) in [(true, dec!(320)), (false, dec!(260))] {
            let p = Pipeline::from_scenario(&incomplete_delivery(cross_day));
            let lots = p.lots();
            let inputs = p.measure_inputs(&lots);
            let ids = ["acc-a", "acc-b", "h"].map(AccountId::new);
            for profile in [
                MeasureProfile::Dashboard,
                MeasureProfile::Summary,
                MeasureProfile::Full,
            ] {
                let r = measure_scope(&inputs, "mixed", &ids, Window::default(), profile, false)
                    .unwrap();
                assert_eq!(r.amounts.gain, Some(gain));
                assert_eq!(r.summary.amount, Some(gain));
                if profile != MeasureProfile::Dashboard {
                    assert_gain(&r, gain);
                }
            }
        }
    }

    #[test]
    fn only_unmatched_units_enter_at_the_delivery_quote() {
        for (cross_day, price) in [(false, 126), (true, 132)] {
            let mut s = incomplete_delivery(cross_day);
            let ids = ["acc-a", "acc-b"];
            let invested = 1000 + 10 * price;
            let gain = 10 * (price - 100);
            check(
                &Pipeline::from_scenario(&s),
                &ids,
                Window::default(),
                invested,
                0,
                gain,
            );
            // FIFO sells the ten carried shares and half the unrecorded ones.
            // Only the carried shares earned a gain before delivery.
            s.activities.push(serde_yaml::from_str(&format!(
                "{{ id: sale, account: acc-b, type: SELL, date: 2025-01-06T10:00:00Z, asset: aapl, quantity: 15, unit_price: {price}, amount: {} }}", 15 * price
            )).unwrap());
            let p = Pipeline::from_scenario(&s);
            let r = check(&p, &ids, Window::default(), invested, 0, gain);
            assert_eq!(r.attribution.realized_pnl, Decimal::from(gain));
            assert_eq!(r.attribution.unrealized_pnl_change, Decimal::ZERO);
            let after = Window {
                start: Some("2025-01-05".parse().unwrap()),
                end: None,
            };
            let r = scope(&p, &ids, after);
            assert_gain(&r, Decimal::ZERO);
            // The sale realizes the pre-window gain on the carried shares.
            assert_eq!(r.attribution.realized_pnl, Decimal::from(gain));
            assert_eq!(r.attribution.unrealized_pnl_change, -Decimal::from(gain));
        }
    }

    #[test]
    fn synthetic_opening_close_is_not_a_book_contribution() {
        let mut s = fixture();
        s.activities = serde_yaml::from_str(r#"
  - { id: unlinked, account: acc-a, type: TRANSFER_IN, date: 2025-01-02T10:00:00Z, asset: aapl, quantity: 1, unit_price: 100, amount: 100 }
"#).unwrap();
        for q in &mut s.quotes {
            q.close = Dec(dec!(126));
        }
        let p = Pipeline::from_scenario(&s);
        let r = account(&p, "acc-a", Window::default());
        assert_eq!(r.amounts.start_value, Some(dec!(126)));
        assert_eq!(r.amounts.gain, Some(Decimal::ZERO));
        assert_eq!(r.attribution.contributions, dec!(100));
        assert_gain(&r, dec!(26));

        // A later delivery at its market price adds no gain and cannot
        // turn the synthetic opening close into an actual contribution.
        s.activities.push(serde_yaml::from_str(
            "{ id: later, account: acc-a, type: TRANSFER_IN, date: 2025-01-03T10:00:00Z, asset: aapl, quantity: 1, unit_price: 126, amount: 126, metadata: { flow: { is_external: true } } }",
        ).unwrap());
        let r = account(&Pipeline::from_scenario(&s), "acc-a", Window::default());
        assert_eq!(r.amounts.gain, Some(Decimal::ZERO));
        assert_gain(&r, dec!(26));
    }

    #[test]
    fn mixed_attribution_warns_only_for_material_differences() {
        // The broker's execution rate is a real movement. Only an actual
        // discrepancy with the stored disposal should trigger a warning.
        for (gap, warn) in [(dec!(0.004), false), (dec!(0.01), true)] {
            let mut p = pipeline(
                r#"
id: MIXED-ROUNDING
policy: { base_currency: CAD, timezone: UTC, as_of: 2025-01-06 }
accounts:
  - { id: a, currency: CAD }
  - { id: h, currency: CAD, tracking_mode: HOLDINGS }
assets:
  - { id: fund, quote_ccy: USD }
activities:
  - { id: t, account: a, type: TRANSFER_IN, date: 2025-01-02T10:00:00Z, asset: fund, quantity: 1, unit_price: 100, currency: USD, metadata: { flow: { is_external: true } } }
  - { id: s, account: a, type: SELL, date: 2025-01-06T10:00:00Z, asset: fund, quantity: 1, unit_price: 100, amount: 100, currency: USD }
quotes:
  - { asset: fund, day: 2025-01-02, close: 100 }
  - { asset: fund, day: 2025-01-06, close: 100 }
fx_rates:
  - { from: USD, to: CAD, day: 2025-01-02, rate: 1.40 }
  - { from: USD, to: CAD, day: 2025-01-06, rate: 1.40 }
observed_snapshots:
  - { account: h, date: 2025-01-02, positions: [], cash: { CAD: 500 } }
  - { account: h, date: 2025-01-06, positions: [], cash: { CAD: 500 } }
"#,
            );
            p.bundle.disposals[0].realized_pnl_base += gap;
            let r = scope(&p, &["a", "h"], Window::default());
            assert_eq!(
                r.data_quality
                    .warnings
                    .iter()
                    .any(|w| matches!(w, QualityNote::MixedAttributionUnreconciled { .. })),
                warn,
                "{gap}: {:?}",
                r.data_quality.warnings
            );
        }
    }

    #[test]
    fn cross_currency_security_in_transit_has_no_second_fx_gain() {
        let mut s = fixture();
        s.accounts[1].currency = "CAD".into();
        s.activities[3].date = "2025-01-06T10:00:00Z".into();
        s.fx_rates =
            serde_yaml::from_str("[{from: USD, to: CAD, day: 2025-01-02, rate: 1.25}]").unwrap();
        // Shares rose from 126 to 132 during transit. The holding already
        // captures that move, and the exchange rate stayed flat.
        let p = Pipeline::from_scenario(&s);
        let r = check(&p, &["acc-a", "acc-b"], Window::default(), 1000, 0, 320);
        assert_eq!(r.attribution.fx_effect, Decimal::ZERO);
        assert_eq!(r.attribution.unrealized_pnl_change, dec!(320));
    }

    #[test]
    fn receiving_fee_is_counted_once_even_when_half_the_delivery_is_unmatched() {
        let mut s = incomplete_delivery(false);
        s.activities[3].fee = Some(Dec(dec!(20)));
        // Ten matched shares gained 26 each. Ten entered at the closing
        // price. All twenty share the same 20 charge.
        let p = Pipeline::from_scenario(&s);
        let r = check(&p, &["acc-a", "acc-b"], Window::default(), 2260, 0, 240);
        assert_eq!(
            (r.attribution.unrealized_pnl_change, r.attribution.fees),
            (dec!(260), dec!(20))
        );
    }

    #[test]
    fn receiving_fee_stays_a_fee_after_a_partial_sale() {
        let mut s = fixture();
        s.activities[3].fee = Some(Dec(dec!(25)));
        s.activities.push(serde_yaml::from_str("{ id: sell, account: acc-b, type: SELL, date: 2025-01-06T11:00:00Z, asset: aapl, quantity: 4, unit_price: 132, amount: 528 }").unwrap());
        let p = Pipeline::from_scenario(&s);
        // The portfolio gained 32 per share, of which four were sold.
        let r = check(&p, &["acc-a", "acc-b"], Window::default(), 1000, 0, 295);
        assert_eq!(r.attribution.fees, dec!(25));
        assert_eq!(r.attribution.realized_pnl, dec!(128));
        assert_eq!(r.attribution.unrealized_pnl_change, dec!(192));
        let b = check(&p, &["acc-b"], Window::default(), 1260, 0, 35);
        assert_eq!(b.attribution.fees, dec!(25));
        assert_eq!(b.attribution.realized_pnl, dec!(24));
        assert_eq!(b.attribution.unrealized_pnl_change, dec!(36));

        // Move delivery after the opening close. The carried lot was bought
        // before this window, but the receiving charge was paid inside it.
        s.activities[2].date = "2025-01-04T10:00:00Z".into();
        s.activities[3].date = "2025-01-04T10:01:00Z".into();
        let p = Pipeline::from_scenario(&s);
        let r = scope(
            &p,
            &["acc-a", "acc-b"],
            Window {
                start: Some("2025-01-03".parse().unwrap()),
                end: None,
            },
        );
        assert_gain(&r, dec!(35));
        assert_eq!(r.attribution.realized_pnl, dec!(128));
        assert_eq!(r.attribution.unrealized_pnl_change, dec!(-68));
    }

    #[test]
    fn explicit_sale_fx_reconciles_without_a_transfer() {
        let mut s: Scenario = serde_yaml::from_str(
            r#"
id: EXPLICIT-SALE-FX
policy: { base_currency: CAD, timezone: UTC, as_of: 2025-01-06 }
accounts:
  - { id: a, currency: CAD }
assets:
  - { id: fund, quote_ccy: USD }
activities:
  - { id: d, account: a, type: DEPOSIT, date: 2025-01-02T09:00:00Z, amount: 140 }
  - { id: b, account: a, type: BUY, date: 2025-01-02T10:00:00Z, asset: fund, quantity: 1, unit_price: 100, amount: 100, currency: USD, fx_rate: 1.40 }
  - { id: s, account: a, type: SELL, date: 2025-01-06T10:00:00Z, asset: fund, quantity: 1, unit_price: 100, amount: 100, currency: USD, fx_rate: 1.35 }
quotes:
  - { asset: fund, day: 2025-01-02, close: 100 }
  - { asset: fund, day: 2025-01-06, close: 100 }
fx_rates:
  - { from: USD, to: CAD, day: 2025-01-02, rate: 1.40 }
  - { from: USD, to: CAD, day: 2025-01-06, rate: 1.40 }
"#,
        ).unwrap();
        let p = Pipeline::from_scenario(&s);
        let r = check(&p, &["a"], Window::default(), 140, 0, -5);
        // The sale yielded CAD 135 against CAD 140 invested. Only the
        // execution rate moved. The market quote and daily FX stayed flat.
        assert_eq!(r.attribution.realized_pnl, dec!(-5));
        assert_eq!(r.attribution.fx_effect, Decimal::ZERO);
        // The same trade net of USD 2 costs another CAD 2.70.
        s.activities[2].fee = Some(Dec(dec!(2)));
        s.activities[2].amount = Some(Dec(dec!(98)));
        let p = Pipeline::from_scenario(&s);
        let r = account(&p, "a", Window::default());
        assert_gain(&r, dec!(-7.70));
        assert_eq!(r.attribution.fees, dec!(2.70));
        assert_eq!(r.attribution.realized_pnl, dec!(-5));
    }
}

#[test]
fn money_weighted_return_stops_at_full_withdrawal_and_resumes_after_a_new_deposit() {
    let p = pipeline(
        r#"
id: MWR-EMPTY
policy: { base_currency: USD, timezone: UTC, as_of: 2026-10-30 }
accounts:
  - { id: acc, currency: USD }
activities:
  - { id: deposit, account: acc, type: DEPOSIT, date: 2024-01-01, amount: 100 }
  - { id: income, account: acc, type: INTEREST, date: 2024-12-30, amount: 10 }
  - { id: exit, account: acc, type: WITHDRAWAL, date: 2024-12-31, amount: 110 }
  - { id: resume, account: acc, type: DEPOSIT, date: 2026-01-01, amount: 200 }
  - { id: gain, account: acc, type: INTEREST, date: 2026-01-02, amount: 50 }
"#,
    );
    let through = |end: &str| Window {
        start: None,
        end: Some(end.parse().unwrap()),
    };
    let exit = account(&p, "acc", through("2024-12-31"))
        .returns
        .money_weighted;
    assert_eq!(exit.period, Some(dec!(0.1)));
    assert!(exit.annualized.is_some());
    let lots = p.lots();
    let inputs = p.measure_inputs(&lots);
    for profile in [
        MeasureProfile::Full,
        MeasureProfile::Summary,
        MeasureProfile::Dashboard,
    ] {
        for series in [false, true] {
            let result = measure_account(
                &inputs,
                &AccountId::new("acc"),
                through("2025-12-31"),
                profile,
                series,
            )
            .unwrap();
            let mwr = result.returns.money_weighted;
            assert_eq!(mwr.period, exit.period, "{profile:?}, series={series}");
            if profile == MeasureProfile::Full {
                assert_eq!(mwr.annualized, exit.annualized);
                if series {
                    assert_eq!(Some(mwr.series.last().unwrap().date), result.period_end);
                    assert!(mwr
                        .series
                        .iter()
                        .rev()
                        .take(366)
                        .all(|pt| pt.value == dec!(0.1)));
                }
            }
        }
    }
    let day = |s: &str| s.parse().unwrap();
    let replay = |end: &str, exit_price: Decimal| {
        let cash = scope_cash_flows(&inputs, &[AccountId::new("acc")], through(end))
            .unwrap()
            .unwrap();
        let prices = [
            (day("2024-01-01"), dec!(100)),
            (day("2024-12-31"), exit_price),
            (day("2025-12-31"), dec!(150)),
            (day("2026-10-30"), dec!(150)),
        ];
        let points = &prices[..prices.partition_point(|(date, _)| *date <= day(end))];
        measure_price_series_replayed(
            "index",
            &Currency::parse("USD").unwrap(),
            points,
            Some((day("2023-12-31"), dec!(100))),
            &cash,
            RiskFreeRate::Zero,
        )
        .returns
    };
    // Re-entry resumes the original dated flows. Withdrawing 110 at 120
    // leaves 10/120 units, worth 12.50 at 150, plus the new 200 deposit.
    // Solve the same equation as below with 212.50 on the right.
    let resumed = replay("2026-10-30", dec!(120)).money_weighted;
    assert_eq!(resumed.period, Some(dec!(0.26236232)));
    assert_eq!(
        resumed.series.last().unwrap().value,
        resumed.period.unwrap()
    );
    assert_eq!(
        resumed
            .series
            .iter()
            .find(|pt| pt.date == day("2025-12-31"))
            .unwrap()
            .value,
        dec!(0.2)
    );

    for price in [dec!(105), dec!(110), dec!(120)] {
        let at_exit = replay("2024-12-31", price).money_weighted;
        let idle = replay("2025-12-31", price);
        assert_eq!(idle.twr.period, Some(dec!(0.5)));
        let expected = price / dec!(100) - dec!(1);
        assert_eq!(at_exit.period, Some(expected));
        assert_eq!(idle.money_weighted.period, Some(expected), "price={price}");
        assert_eq!(idle.money_weighted.annualized, at_exit.annualized);
        assert_eq!(
            idle.money_weighted.series.last().unwrap().date,
            day("2025-12-31")
        );
        assert!(idle
            .money_weighted
            .series
            .iter()
            .rev()
            .take(366)
            .all(|pt| pt.value == expected));
    }

    let reopened = account(&p, "acc", window(None));
    assert_gain(&reopened, dec!(60));
    let mwr = reopened.returns.money_weighted;
    // Full dated cash flows resume. For g = 1 + return over the 1,034 days,
    // 100g - 110g^(668/1034) + 200g^(303/1034) = 250.
    assert_eq!(mwr.period, Some(dec!(0.716367)));
    assert_eq!(
        mwr.series
            .iter()
            .find(|pt| pt.date.to_string() == "2025-12-31")
            .unwrap()
            .value,
        dec!(0.1)
    );
    assert_eq!(mwr.series.last().unwrap().value, mwr.period.unwrap());
}

#[test]
fn only_a_full_exit_stops_the_money_weighted_clock() {
    let p = pipeline(
        r#"
id: MWR-EXIT
policy: { base_currency: USD, timezone: UTC, as_of: 2026-10-30 }
accounts:
  - { id: exit, currency: USD }
  - { id: partial, currency: USD }
  - { id: loss, currency: USD }
  - { id: same, currency: USD }
activities:
  - { id: d1, account: exit, type: DEPOSIT, date: 2025-01-01, amount: 100 }
  - { id: fee, account: exit, type: FEE, date: 2025-01-15, amount: 10 }
  - { id: out, account: exit, type: WITHDRAWAL, date: 2025-01-31, amount: 90 }
  - { id: d2, account: partial, type: DEPOSIT, date: 2025-01-01, amount: 100 }
  - { id: part, account: partial, type: WITHDRAWAL, date: 2025-01-31, amount: 50 }
  - { id: income, account: partial, type: INTEREST, date: 2026-10-30, amount: 10 }
  - { id: d3, account: loss, type: DEPOSIT, date: 2025-01-01, amount: 100 }
  - { id: all, account: loss, type: FEE, date: 2025-01-31, amount: 100 }
  - { id: d4, account: same, type: DEPOSIT, date: 2025-01-01T09:00:00Z, amount: 100 }
  - { id: fee4, account: same, type: FEE, date: 2025-01-01T10:00:00Z, amount: 1 }
  - { id: out4, account: same, type: WITHDRAWAL, date: 2025-01-01T11:00:00Z, amount: 99 }
"#,
    );
    let mwr = |id| account(&p, id, window(None)).returns.money_weighted;
    let exit = mwr("exit");
    assert_eq!(exit.period, Some(dec!(-0.1)));
    assert_eq!(
        exit.annualized, None,
        "idle days cannot turn a month into a year"
    );
    let partial = mwr("partial");
    assert!(partial.period.unwrap() > dec!(0.1));
    assert!(partial.annualized.is_some());
    assert_eq!(mwr("loss").period, Some(dec!(-1)));

    // The first close can already be empty. A one-day fee stays a 1% loss.
    let same = mwr("same");
    assert_eq!(same.period, Some(dec!(-0.01)));
    assert_eq!(same.annualized, None);
    assert!(!same.series.is_empty());
    assert!(same.series.iter().all(|pt| pt.value == dec!(-0.01)));
    let lots = p.lots();
    let summary = measure_account(
        &p.measure_inputs(&lots),
        &AccountId::new("same"),
        window(None),
        MeasureProfile::Full,
        false,
    )
    .unwrap();
    assert_eq!(summary.returns.money_weighted.period, same.period);
    assert_eq!(summary.returns.money_weighted.annualized, same.annualized);
}
