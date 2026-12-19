//! Regression tests for mixed accounts with zero capital. The engine sums
//! capital across the scope before checking the denominator.

use chrono::NaiveDate;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;

use super::{build_mixed_result, ComponentMetrics, MixedComponent, Opening};
use crate::model::*;

fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 6, day).expect("valid test date")
}

fn component(account: &str, tracking: TrackingMode) -> MixedComponent<'static> {
    MixedComponent {
        account: AccountId::new(account),
        scope: &[],
        opening: Opening::Close,
        tracking,
        history: Vec::new(),
    }
}

fn metrics(
    account: &str,
    amount: Decimal,
    denominator: Option<Decimal>,
    contributes_to_scope: bool,
    holdings: bool,
) -> ComponentMetrics {
    ComponentMetrics {
        account: AccountId::new(account),
        start_date: date(12),
        end_date: date(19),
        amount: Some(amount),
        gain: Some(amount),
        capital: denominator,
        holdings,
        amounts: Amounts::default(),
        contributes_to_scope,
        coverage_unavailable: false,
        basis_status: BasisStatus::NotApplicable,
        attribution: Attribution::default(),
        warnings: Vec::new(),
        reasons: Vec::new(),
    }
}

fn combined_percent(
    components: &[MixedComponent],
    metrics: Vec<ComponentMetrics>,
) -> PerformanceResult {
    let currency = Currency::parse("CAD").expect("valid currency");
    build_mixed_result(
        components,
        &metrics,
        Vec::new(),
        &currency,
        Some(date(12)),
        false,
        false,
    )
}

#[test]
fn dormant_account_does_not_hide_the_combined_percent() {
    let components = [
        component("zero-account", TrackingMode::Transactions),
        component("holdings", TrackingMode::Holdings),
    ];
    let result = combined_percent(
        &components,
        vec![
            metrics(
                "zero-account",
                Decimal::ZERO,
                Some(Decimal::ZERO),
                false,
                false,
            ),
            metrics("holdings", dec!(100), Some(dec!(1000)), true, true),
        ],
    );

    assert_eq!(result.returns.return_on_cost.period, Some(dec!(0.1)));
}

#[test]
fn transaction_account_earning_from_zero_keeps_the_combined_percent() {
    let components = [
        component("emptied-cash", TrackingMode::Transactions),
        component("holdings", TrackingMode::Holdings),
    ];
    let result = combined_percent(
        &components,
        vec![
            metrics("emptied-cash", dec!(0.01), Some(Decimal::ZERO), true, false),
            metrics("holdings", dec!(100), Some(dec!(1000)), true, true),
        ],
    );

    let percent = result
        .returns
        .return_on_cost
        .period
        .expect("combined percent");
    assert!(percent > dec!(0.1) && percent < dec!(0.1001), "{percent}");
}

#[test]
fn holdings_account_without_denominator_still_hides_the_combined_percent() {
    let components = [
        component("new-holdings", TrackingMode::Holdings),
        component("holdings", TrackingMode::Holdings),
    ];
    let result = combined_percent(
        &components,
        vec![
            metrics("new-holdings", dec!(50), None, true, true),
            metrics("holdings", dec!(100), Some(dec!(1000)), true, true),
        ],
    );

    assert_eq!(result.returns.return_on_cost.period, None);
}
