//! A month's spending against its budget and its usual pace.

use std::collections::{BTreeMap, HashMap};

use chrono::{Datelike, NaiveDate};
use wealthfolio_core::portfolio::dashboard_period::{CalendarMonth, DayRange};
use wealthfolio_core::taxonomies::Category;

use super::categories::{by_top_category, SPENDING_TAXONOMY};
use super::model::{
    BudgetCard, BudgetForecast, BudgetStatus, CategoryBudget, CategoryBudgetStatus,
};
use crate::analytics::{DayBucket, MonthlyReport};
use crate::budget::BudgetSnapshotComputed;

/// Full months before the one shown that set its usual pace.
const HISTORY_MONTHS: i32 = 3;
/// Months with spending needed before history says anything about pace.
const MIN_PACE_MONTHS: usize = 2;
/// Days into a month without history before its own pace is worth projecting.
const MIN_FORECAST_DAY: u32 = 7;
const FORECAST_HEADLINE_RATIO: f64 = 0.05;
const NEAR_LIMIT_RATIO: f64 = 0.85;

/// The days of `month` covered by `today`.
pub(super) fn month_range(month: CalendarMonth, today: NaiveDate) -> DayRange {
    let range = month.range();
    DayRange {
        from: range.from,
        to: range.to.min(today).max(range.from),
    }
}

/// The full months before `month` that its pace is drawn from.
pub(super) fn history_range(month: CalendarMonth) -> Option<DayRange> {
    Some(DayRange {
        from: month.plus(-HISTORY_MONTHS)?.first_day(),
        to: month.plus(-1)?.last_day(),
    })
}

pub(super) fn budget_card(
    month: CalendarMonth,
    today: NaiveDate,
    budget: &BudgetSnapshotComputed,
    report: &MonthlyReport,
    history: Option<(DayRange, &MonthlyReport)>,
    meta: &HashMap<String, Category>,
) -> BudgetCard {
    let days_in_month = month.last_day().day();
    let is_current_month = CalendarMonth::of(today) == month;
    let day = if is_current_month {
        today.day()
    } else {
        days_in_month
    };
    let target = budget.totals.spending_planned;
    let spent = report.current.outflow;

    let usual_pace = history.and_then(|(_, report)| usual_pace(&report.by_day, days_in_month));
    let pace_at_day = match &usual_pace {
        Some(pace) => pace[day as usize - 1],
        None => f64::from(day) / f64::from(days_in_month),
    };
    let pace_gap = spent - target * pace_at_day;
    let status = if spent > target {
        BudgetStatus::Over
    } else if is_current_month && pace_gap >= 0.0 {
        BudgetStatus::TrendingHigh
    } else {
        BudgetStatus::OnTrack
    };

    let daily_average = history.map_or(0.0, |(range, report)| {
        report.current.outflow.max(0.0) / range.days().max(1) as f64
    });
    let uses_history = daily_average > 0.0;
    let forecast = (target > 0.0 && is_current_month && (uses_history || day >= MIN_FORECAST_DAY))
        .then(|| {
            let amount = if uses_history {
                spent + daily_average * f64::from(days_in_month - day)
            } else {
                spent / f64::from(day) * f64::from(days_in_month)
            };
            let over_by = amount - target;
            BudgetForecast {
                amount,
                over_by,
                uses_history,
                is_headline: over_by > target * FORECAST_HEADLINE_RATIO,
            }
        });

    BudgetCard {
        month,
        is_current_month,
        day,
        days_in_month,
        currency: budget.currency.clone(),
        target,
        spent,
        status,
        remaining: (target - spent).max(0.0),
        over_by: (spent - target).max(0.0),
        pace_gap,
        forecast,
        spent_by_day: running_total(&report.by_day, month, day),
        pace_by_day: match usual_pace {
            Some(pace) => pace.iter().map(|ratio| ratio * target).collect(),
            // Without history the budget is drawn as a straight line.
            None => (0..days_in_month)
                .map(|index| target * f64::from(index) / f64::from(days_in_month.max(2) - 1))
                .collect(),
        },
        categories: category_budgets(budget, report, meta),
    }
}

fn running_total(days: &[DayBucket], month: CalendarMonth, through: u32) -> Vec<f64> {
    let mut amounts = vec![0.0; through as usize];
    for day in days {
        let Ok(date) = day.date.parse::<NaiveDate>() else {
            continue;
        };
        if CalendarMonth::of(date) == month {
            if let Some(amount) = amounts.get_mut(date.day0() as usize) {
                *amount += day.outflow;
            }
        }
    }
    let mut running = 0.0;
    for amount in &mut amounts {
        running += *amount;
        *amount = running;
    }
    amounts
}

/// The share of a month's spending usually reached by each of its days: the
/// median of the past months, each stretched to the length of this one.
fn usual_pace(days: &[DayBucket], days_in_month: u32) -> Option<Vec<f64>> {
    let mut months: BTreeMap<CalendarMonth, f64> = BTreeMap::new();
    for day in days {
        if let Ok(date) = day.date.parse::<NaiveDate>() {
            *months.entry(CalendarMonth::of(date)).or_default() += day.outflow;
        }
    }
    let curves: Vec<Vec<f64>> = months
        .into_iter()
        .filter(|(_, total)| *total > 0.0)
        .map(|(month, total)| {
            let mut highest: f64 = 0.0;
            running_total(days, month, month.last_day().day())
                .into_iter()
                .map(|running| {
                    // A refund doesn't undo the pace already reached.
                    highest = highest.max(running.clamp(0.0, total));
                    highest / total
                })
                .collect()
        })
        .collect();
    if curves.len() < MIN_PACE_MONTHS {
        return None;
    }
    let pace = (1..=days_in_month)
        .map(|day| {
            let position = f64::from(day) / f64::from(days_in_month);
            let reached = curves
                .iter()
                .map(|curve| {
                    let day = (position * curve.len() as f64).ceil() as usize;
                    curve[day.clamp(1, curve.len()) - 1]
                })
                .collect();
            median(reached)
        })
        .collect();
    Some(pace)
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    let middle = values.len() / 2;
    match values.len() {
        0 => 0.0,
        length if length % 2 == 1 => values[middle],
        _ => (values[middle - 1] + values[middle]) / 2.0,
    }
}

/// Spending categories with a target. Savings goals are not limits.
fn category_budgets(
    budget: &BudgetSnapshotComputed,
    report: &MonthlyReport,
    meta: &HashMap<String, Category>,
) -> Vec<CategoryBudget> {
    let spent_by_category = by_top_category(&report.spending_breakdown, meta);
    let mut categories: Vec<CategoryBudget> = budget
        .group_rows
        .iter()
        .flat_map(|group| &group.categories)
        .filter(|row| row.taxonomy_id == SPENDING_TAXONOMY && row.target > 0.0)
        .map(|row| {
            let spent = spent_by_category
                .get(&row.category_id)
                .map_or(0.0, |(amount, _)| amount.max(0.0));
            let ratio = spent / row.target;
            CategoryBudget {
                category_id: row.category_id.clone(),
                name: row.name.clone(),
                color: row.color.clone(),
                icon: row.icon.clone(),
                target: row.target,
                spent,
                ratio,
                difference: (row.target - spent).abs(),
                status: if spent > row.target {
                    CategoryBudgetStatus::Over
                } else if ratio > NEAR_LIMIT_RATIO {
                    CategoryBudgetStatus::NearLimit
                } else {
                    CategoryBudgetStatus::Ok
                },
            }
        })
        .collect();
    categories.sort_by(|a, b| b.ratio.total_cmp(&a.ratio));
    categories
}

#[cfg(test)]
mod tests {
    use super::super::categories::tests::{category, group, spent};
    use super::*;
    use crate::analytics::PeriodSummary;
    use crate::budget::{BudgetSnapshot, BudgetTotals};

    fn day(text: &str) -> NaiveDate {
        text.parse().unwrap()
    }

    fn report(days: &[(&str, f64)]) -> MonthlyReport {
        MonthlyReport {
            base_currency: "USD".into(),
            current: PeriodSummary {
                outflow: days.iter().map(|(_, amount)| amount).sum(),
                ..Default::default()
            },
            prior: PeriodSummary::default(),
            spending_breakdown: vec![],
            income_breakdown: vec![],
            savings_breakdown: vec![],
            by_day: days
                .iter()
                .map(|(date, outflow)| DayBucket {
                    date: date.to_string(),
                    income: 0.0,
                    outflow: *outflow,
                })
                .collect(),
            by_day_by_category: vec![],
        }
    }

    fn budget(target: f64) -> BudgetSnapshotComputed {
        let mut computed = BudgetSnapshot::empty("2026-04".into(), "USD".into()).computed;
        computed.totals = BudgetTotals {
            spending_planned: target,
            ..Default::default()
        };
        computed
    }

    fn card(
        today: &str,
        target: f64,
        month: &MonthlyReport,
        history: Option<&MonthlyReport>,
    ) -> BudgetCard {
        let shown: CalendarMonth = "2026-04".parse().unwrap();
        budget_card(
            shown,
            day(today),
            &budget(target),
            month,
            history.map(|history| (history_range(shown).unwrap(), history)),
            &HashMap::new(),
        )
    }

    #[test]
    fn windows_cover_the_month_so_far_and_three_full_months_before() {
        let month: CalendarMonth = "2026-04".parse().unwrap();
        let shown = month_range(month, day("2026-04-12"));
        assert_eq!(
            (shown.from, shown.to),
            (day("2026-04-01"), day("2026-04-12"))
        );
        assert_eq!(month_range(month, day("2026-06-12")).to, day("2026-04-30"));
        let history = history_range(month).unwrap();
        assert_eq!(
            (history.from, history.to),
            (day("2026-01-01"), day("2026-03-31"))
        );
    }

    #[test]
    fn without_history_the_pace_is_even_and_the_forecast_waits_a_week() {
        let early = card("2026-04-03", 300.0, &report(&[("2026-04-02", 50.0)]), None);
        assert_eq!(early.status, BudgetStatus::TrendingHigh);
        assert_eq!(early.pace_gap, 20.0);
        assert_eq!(early.forecast, None);
        assert_eq!(early.spent_by_day, [0.0, 50.0, 50.0]);
        assert_eq!(early.pace_by_day.len(), 30);
        assert_eq!(early.pace_by_day[0], 0.0);
        assert_eq!(early.pace_by_day[29], 300.0);

        let later = card("2026-04-10", 300.0, &report(&[("2026-04-02", 80.0)]), None);
        assert_eq!(later.status, BudgetStatus::OnTrack);
        let forecast = later.forecast.unwrap();
        assert_eq!((forecast.amount, forecast.over_by), (240.0, -60.0));
        assert!(!forecast.uses_history && !forecast.is_headline);
    }

    #[test]
    fn history_sets_the_pace_and_the_forecast() {
        // Both months spend everything on day one: the pace is reached at once.
        let history = report(&[("2026-02-01", 450.0), ("2026-03-01", 450.0)]);
        let shown = card(
            "2026-04-10",
            300.0,
            &report(&[("2026-04-02", 250.0)]),
            Some(&history),
        );
        assert_eq!(shown.pace_by_day[0], 300.0);
        assert_eq!(shown.pace_gap, -50.0);
        assert_eq!(shown.status, BudgetStatus::OnTrack);
        // 900 over the 90 days of January to March is 10 a day for 20 days.
        let forecast = shown.forecast.unwrap();
        assert_eq!((forecast.amount, forecast.over_by), (450.0, 150.0));
        assert!(forecast.uses_history && forecast.is_headline);
    }

    #[test]
    fn one_month_of_history_is_no_pace_and_refunds_never_lower_it() {
        let days = report(&[("2026-03-01", 10.0)]).by_day;
        assert_eq!(usual_pace(&days, 30), None);
        let days = report(&[
            ("2026-02-01", 100.0),
            ("2026-02-10", -50.0),
            ("2026-02-28", 50.0),
            ("2026-03-31", 100.0),
        ])
        .by_day;
        let pace = usual_pace(&days, 30).unwrap();
        // February is spent from day one; March only on its last day.
        assert_eq!(pace[0], 0.5);
        assert_eq!(pace[15], 0.5);
        assert_eq!(pace[29], 1.0);
    }

    #[test]
    fn a_past_month_has_a_result_and_no_forecast() {
        let closed = card("2026-06-10", 300.0, &report(&[("2026-04-30", 320.0)]), None);
        assert!(!closed.is_current_month);
        assert_eq!((closed.day, closed.days_in_month), (30, 30));
        assert_eq!(closed.status, BudgetStatus::Over);
        assert_eq!((closed.over_by, closed.remaining), (20.0, 0.0));
        assert_eq!(closed.forecast, None);
        let under = card("2026-06-10", 300.0, &report(&[("2026-04-30", 299.0)]), None);
        assert_eq!(under.status, BudgetStatus::OnTrack);
    }

    #[test]
    fn category_budgets_rank_by_use_and_include_subcategories() {
        let meta = HashMap::from([
            category("food", "Food", None),
            category("dining", "Dining", Some("food")),
            category("home", "Home", None),
            category("fun", "Fun", None),
        ]);
        let mut report = report(&[]);
        report.spending_breakdown = vec![
            spent("dining", 90.0, 1),
            spent("home", 120.0, 1),
            spent("fun", -10.0, 1),
        ];
        let mut budget = budget(400.0);
        budget.group_rows = vec![group(
            "needs",
            "needs",
            &[
                ("food", 100.0),
                ("home", 100.0),
                ("fun", 50.0),
                ("none", 0.0),
            ],
        )];
        let rows = category_budgets(&budget, &report, &meta);
        let described: Vec<_> = rows
            .iter()
            .map(|row| (row.category_id.as_str(), row.status, row.difference))
            .collect();
        assert_eq!(
            described,
            [
                ("home", CategoryBudgetStatus::Over, 20.0),
                ("food", CategoryBudgetStatus::NearLimit, 10.0),
                ("fun", CategoryBudgetStatus::Ok, 50.0),
            ]
        );
    }
}
