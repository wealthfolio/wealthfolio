//! Presentation rules the web app computes in TypeScript, ported so the
//! native screens call Rust instead of re-implementing them in Swift:
//!
//! - chart period ranges: `packages/ui/src/components/financial/interval-selector.tsx`
//! - period gain, presented return and the one-year annualized rule:
//!   `apps/frontend/src/lib/performance.ts`
//!
//! These belong in `crates/core` once the web app can call them too; until
//! then the two copies must change together.

use chrono::{Datelike, Months, NaiveDate};
use rust_decimal::Decimal;
use wealthfolio_core::performance::{
    PerformanceResult, PerformanceReturnView, PerformanceSummaryStatus, ReturnData,
};

use crate::types::{
    ChartPeriod, DateRange, PerformanceReport, PresentedReturn, ReturnMethod, ReturnPoint,
    ReturnView,
};

const ANNUALIZED_DISPLAY_MIN_DAYS: i64 = 365;

/// The range a period selector value covers, ending `today` (in the user's
/// timezone). `All` sends no dates, so the backend uses inception.
pub fn period_range(period: ChartPeriod, today: NaiveDate) -> DateRange {
    let start = match period {
        ChartPeriod::OneDay => today.pred_opt(),
        ChartPeriod::OneWeek => today.checked_sub_days(chrono::Days::new(7)),
        ChartPeriod::OneMonth => today.checked_sub_months(Months::new(1)),
        ChartPeriod::ThreeMonths => today.checked_sub_months(Months::new(3)),
        ChartPeriod::SixMonths => today.checked_sub_months(Months::new(6)),
        ChartPeriod::YearToDate => NaiveDate::from_ymd_opt(today.year(), 1, 1),
        ChartPeriod::OneYear => today.checked_sub_months(Months::new(12)),
        ChartPeriod::FiveYears => today.checked_sub_months(Months::new(60)),
        ChartPeriod::All => {
            return DateRange {
                start_date: None,
                end_date: None,
            }
        }
    };
    DateRange {
        start_date: start.map(|date| date.to_string()),
        end_date: Some(today.to_string()),
    }
}

/// `chosenReturnView`: "irr" and legacy "valueReturn" choose money-weighted.
pub fn chosen_method(default_return_metric: &str) -> ReturnMethod {
    match default_return_metric {
        "irr" | "valueReturn" => ReturnMethod::MoneyWeighted,
        _ => ReturnMethod::TimeWeighted,
    }
}

/// `performancePeriodPnl`: the summary amount, only when it is complete.
pub fn period_gain(result: &PerformanceResult) -> Option<Decimal> {
    (result.summary.amount_status == PerformanceSummaryStatus::Complete)
        .then_some(result.summary.amount)
        .flatten()
}

fn view(result: &PerformanceResult, method: ReturnMethod) -> &PerformanceReturnView {
    match method {
        ReturnMethod::TimeWeighted => &result.returns.twr,
        ReturnMethod::MoneyWeighted => &result.returns.money_weighted,
        ReturnMethod::ReturnOnCost => &result.returns.return_on_cost,
    }
}

/// `shouldDisplayAnnualizedPerformanceReturn`: a period of at least a year.
pub fn shows_annualized(result: &PerformanceResult) -> bool {
    match (result.period.start_date, result.period.end_date) {
        (Some(start), Some(end)) if end >= start => {
            (end - start).num_days() >= ANNUALIZED_DISPLAY_MIN_DAYS
        }
        _ => false,
    }
}

/// `presentedReturn`: the chosen method, else return on cost, else the other
/// method.
pub fn presented_return(
    result: &PerformanceResult,
    chosen: ReturnMethod,
) -> Option<PresentedReturn> {
    let other = if chosen == ReturnMethod::TimeWeighted {
        ReturnMethod::MoneyWeighted
    } else {
        ReturnMethod::TimeWeighted
    };
    let chosen_view = view(result, chosen);
    let chosen_unavailable_reason = chosen_view
        .period
        .is_none()
        .then(|| chosen_view.unavailable_reason.clone())
        .flatten();
    let annualized_shown = shows_annualized(result);
    [chosen, ReturnMethod::ReturnOnCost, other]
        .into_iter()
        .find_map(|method| {
            let candidate = view(result, method);
            candidate.period.map(|value| PresentedReturn {
                method,
                value,
                annualized: candidate.annualized.filter(|_| annualized_shown),
                is_fallback: method != chosen,
                chosen_unavailable_reason: chosen_unavailable_reason.clone(),
            })
        })
}

fn series(points: &[ReturnData]) -> Vec<ReturnPoint> {
    points
        .iter()
        .map(|point| ReturnPoint {
            date: point.date.to_string(),
            value: point.value,
        })
        .collect()
}

fn return_view(view: &PerformanceReturnView) -> ReturnView {
    ReturnView {
        period: view.period,
        annualized: view.annualized,
        series: series(&view.series),
        unavailable_reason: view.unavailable_reason.clone(),
        unavailable_reason_code: view.unavailable_reason_code.clone(),
    }
}

pub fn performance_report(result: &PerformanceResult, chosen: ReturnMethod) -> PerformanceReport {
    PerformanceReport {
        scope_id: result.scope.id.clone(),
        currency: result.scope.currency.clone(),
        start_date: result.period.start_date.map(|date| date.to_string()),
        end_date: result.period.end_date.map(|date| date.to_string()),
        gain: period_gain(result),
        presented_return: presented_return(result, chosen),
        time_weighted: return_view(&result.returns.twr),
        money_weighted: return_view(&result.returns.money_weighted),
        return_on_cost: return_view(&result.returns.return_on_cost),
        start_value: result.amounts.start_value,
        end_value: result.amounts.end_value,
        money_in: result.amounts.money_in,
        money_out: result.amounts.money_out,
        volatility: result.risk.volatility,
        max_drawdown: result.risk.max_drawdown,
        data_quality: result.data_quality.status.clone(),
        warnings: result.data_quality.warnings.clone(),
    }
}

/// Net worth change over a series, as the web's net worth tab derives it
/// (`deriveChange` + `showChangeRatio` in `pages/net-worth`): the amount is
/// last minus first; the ratio needs a first value of at least 1 and is shown
/// only when the period starts above zero and ends at or above zero.
pub fn net_worth_change(series: &[Decimal]) -> (Decimal, Option<Decimal>) {
    let (Some(first), Some(last)) = (series.first(), series.last()) else {
        return (Decimal::ZERO, None);
    };
    if series.len() < 2 {
        return (Decimal::ZERO, None);
    }
    let amount = *last - *first;
    let shows_ratio = *first >= Decimal::ONE && *last >= Decimal::ZERO;
    (amount, shows_ratio.then(|| amount / *first))
}

#[cfg(test)]
mod tests {

    #[test]
    fn net_worth_change_follows_the_web_baseline_rules() {
        let dec = |value: &str| -> Decimal { value.parse().unwrap() };
        assert_eq!(net_worth_change(&[]), (Decimal::ZERO, None));
        assert_eq!(net_worth_change(&[dec("5")]), (Decimal::ZERO, None));
        assert_eq!(
            net_worth_change(&[dec("100"), dec("150")]),
            (dec("50"), Some(dec("0.5")))
        );
        // Below the floor of 1, or starting/ending negative: amount only.
        assert_eq!(
            net_worth_change(&[dec("0.5"), dec("10")]),
            (dec("9.5"), None)
        );
        assert_eq!(
            net_worth_change(&[dec("-100"), dec("50")]),
            (dec("150"), None)
        );
        assert_eq!(
            net_worth_change(&[dec("100"), dec("-20")]),
            (dec("-120"), None)
        );
    }
    use super::*;
    use wealthfolio_core::performance::empty_performance_metrics;

    fn date(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("test date")
    }

    #[test]
    fn period_ranges_match_the_web_selector() {
        let today = date("2026-03-31");
        let start = |period| period_range(period, today).start_date;
        assert_eq!(start(ChartPeriod::OneDay).as_deref(), Some("2026-03-30"));
        assert_eq!(start(ChartPeriod::OneWeek).as_deref(), Some("2026-03-24"));
        // Month arithmetic clamps to the last day, as date-fns does.
        assert_eq!(start(ChartPeriod::OneMonth).as_deref(), Some("2026-02-28"));
        assert_eq!(
            start(ChartPeriod::YearToDate).as_deref(),
            Some("2026-01-01")
        );
        assert_eq!(start(ChartPeriod::FiveYears).as_deref(), Some("2021-03-31"));
        assert_eq!(
            period_range(ChartPeriod::All, today),
            DateRange {
                start_date: None,
                end_date: None
            }
        );
        assert_eq!(
            period_range(ChartPeriod::ThreeMonths, today)
                .end_date
                .as_deref(),
            Some("2026-03-31")
        );
    }

    #[test]
    fn presented_return_falls_back_to_return_on_cost_then_the_other_method() {
        let mut result = empty_performance_metrics(
            "scope",
            "USD".into(),
            Some(date("2025-01-01")),
            Some(date("2025-06-30")),
        );
        result.returns.twr.period = None;
        result.returns.twr.unavailable_reason = Some("mixed".into());
        result.returns.money_weighted.period = Some(Decimal::new(7, 2));
        assert_eq!(chosen_method("irr"), ReturnMethod::MoneyWeighted);
        assert_eq!(chosen_method("twr"), ReturnMethod::TimeWeighted);

        let shown = presented_return(&result, ReturnMethod::TimeWeighted).expect("a return");
        assert_eq!(shown.method, ReturnMethod::MoneyWeighted);
        assert!(shown.is_fallback);
        assert_eq!(shown.chosen_unavailable_reason.as_deref(), Some("mixed"));

        result.returns.return_on_cost.period = Some(Decimal::new(3, 2));
        let shown = presented_return(&result, ReturnMethod::TimeWeighted).expect("a return");
        assert_eq!(shown.method, ReturnMethod::ReturnOnCost);
    }

    #[test]
    fn annualized_is_shown_only_for_a_year_or_more() {
        let mut result = empty_performance_metrics(
            "scope",
            "USD".into(),
            Some(date("2025-01-01")),
            Some(date("2025-12-31")),
        );
        result.returns.twr.period = Some(Decimal::new(10, 2));
        result.returns.twr.annualized = Some(Decimal::new(10, 2));
        let shown = presented_return(&result, ReturnMethod::TimeWeighted).expect("a return");
        assert_eq!(shown.annualized, None);
        result.period.end_date = Some(date("2026-01-01"));
        let shown = presented_return(&result, ReturnMethod::TimeWeighted).expect("a return");
        assert_eq!(shown.annualized, Some(Decimal::new(10, 2)));
    }

    #[test]
    fn gain_requires_a_complete_summary() {
        let mut result = empty_performance_metrics("scope", "USD".into(), None, None);
        result.summary.amount = Some(Decimal::new(125, 0));
        assert_eq!(period_gain(&result), None);
        result.summary.amount_status = PerformanceSummaryStatus::Complete;
        assert_eq!(period_gain(&result), Some(Decimal::new(125, 0)));
    }
}
