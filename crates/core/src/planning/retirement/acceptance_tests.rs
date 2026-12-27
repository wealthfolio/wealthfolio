//! Plans small enough to work out by hand, with the answer written down first.
//!
//! Unless a case says otherwise: 12,000 a year of spending, no growth, inflation, fees,
//! taxes or saving. The expected figures come from the arithmetic in each comment, not
//! from running the planner.
//!
//! The last test is of another kind: it checks that the calculations give each other
//! the same answers, whatever those are.

use super::timeline::{Timeline, YearDraw};
use super::*;
use crate::planning::retirement::withdrawal::compute_gross_withdrawal;
use std::collections::HashMap;

const AS_OF: chrono::NaiveDate = chrono::NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
const BOTH_MODES: [RetirementTimingMode; 2] = [
    RetirementTimingMode::Fire,
    RetirementTimingMode::Traditional,
];

fn flat_plan(current_age: u32, retirement_age: u32, last_age: u32) -> RetirementPlan {
    RetirementPlan {
        version: None,
        personal: PersonalProfile {
            birth_year_month: None,
            current_age,
            target_retirement_age: retirement_age,
            planning_horizon_age: last_age,
            current_annual_salary: None,
            salary_growth_rate: None,
            calendar: None,
        },
        expenses: ExpenseBudget {
            items: vec![spending(1_000.0, None, None)],
        },
        income_streams: vec![],
        investment: InvestmentAssumptions {
            pre_retirement_annual_return: 0.0,
            retirement_annual_return: 0.0,
            annual_investment_fee_rate: 0.0,
            annual_volatility: 0.0,
            inflation_rate: 0.0,
            monthly_contribution: 0.0,
            contribution_growth_rate: 0.0,
            glide_path: None,
        },
        tax: None,
        currency: "USD".to_string(),
    }
}

fn spending(monthly: f64, start_age: Option<u32>, end_age: Option<u32>) -> ExpenseBucket {
    ExpenseBucket {
        applies_while_saving: None,
        id: None,
        label: None,
        monthly_amount: monthly,
        // Its own rate, so a simulated path's inflation leaves it alone.
        inflation_rate: Some(0.0),
        start_age,
        end_age,
        essential: None,
    }
}

fn income(id: &str, start_age: u32, end_age: Option<u32>, monthly: f64) -> RetirementIncomeStream {
    serde_json::from_value(serde_json::json!({
        "id": id,
        "label": id,
        "streamType": "db",
        "startAge": start_age,
        "endAge": end_age,
        "adjustForInflation": false,
        "monthlyAmount": monthly
    }))
    .unwrap()
}

fn tax(taxable_rate: f64, deferred_rate: f64, buckets: TaxBucketBalances) -> Option<TaxProfile> {
    Some(TaxProfile {
        taxable_withdrawal_rate: taxable_rate,
        tax_deferred_withdrawal_rate: deferred_rate,
        tax_free_withdrawal_rate: 0.0,
        early_withdrawal_penalty_rate: None,
        early_withdrawal_penalty_age: None,
        country_code: None,
        withdrawal_buckets: buckets,
    })
}

fn year(projection: &FireProjection, age: u32) -> &YearlySnapshot {
    projection
        .year_by_year
        .iter()
        .find(|row| row.age == age)
        .unwrap_or_else(|| panic!("no row at {age}"))
}

fn unpaid(projection: &FireProjection, age: u32) -> f64 {
    year(projection, age).annual_shortfall.unwrap_or(0.0)
}

fn assert_money(actual: f64, expected: f64, what: &str) {
    assert!(
        (actual - expected).abs() < 0.005,
        "{what}: expected {expected}, got {actual}"
    );
}

fn simulate(plan: &RetirementPlan, portfolio: f64, mode: RetirementTimingMode) -> MonteCarloResult {
    run_monte_carlo_with_mode_and_seed(plan, portfolio, 200, mode, Some(42))
}

/// A1. A 12,000 pension pays both 12,000 bills, so no money is needed at all.
#[test]
fn a1_income_pays_every_bill_with_no_assets() {
    let mut plan = flat_plan(65, 65, 66);
    plan.income_streams = vec![income("pension", 65, None, 1_000.0)];

    assert_eq!(compute_required_capital(&plan, 65), Some(0.0));
    for mode in BOTH_MODES {
        let projection = project_retirement_with_mode(&plan, 0.0, mode, AS_OF);
        assert_eq!(projection.retirement_start_age, Some(65), "{mode:?}");
        for age in [65, 66] {
            let row = year(&projection, age);
            assert_eq!(row.annual_shortfall, Some(0.0), "{mode:?} at {age}");
            assert_eq!(row.funded_expenses, Some(12_000.0), "{mode:?} at {age}");
            assert_eq!(row.portfolio_end_value, 0.0, "{mode:?} at {age}");
        }

        let simulated = simulate(&plan, 0.0, mode);
        assert_eq!(simulated.success_rate, 1.0, "{mode:?}");
        assert_eq!(simulated.final_portfolio_at_horizon.p50, 0.0, "{mode:?}");

        let overview = compute_retirement_overview_with_mode(&plan, 0.0, mode, AS_OF);
        assert_eq!(overview.required_capital_at_goal_age, 0.0, "{mode:?}");
        assert_eq!(overview.required_additional_monthly_contribution, 0.0);
        assert_eq!(overview.funded_through_age, Some(66), "{mode:?}");
    }
    // There is nothing invested for a crash to hit.
    assert!(run_sorr(&plan, 0.0, 65).is_empty());
}

/// A2. Two 12,000 bills: 30,000 leaves 18,000 then 6,000; 24,000 leaves 12,000 then
/// nothing; 18,000 leaves 6,000, then pays 6,000 of the second bill.
#[test]
fn a2_the_last_bill_can_take_the_last_of_the_money() {
    let plan = flat_plan(65, 65, 66);
    for (opening, closes, gap_at_66) in [
        (30_000.0, [18_000.0, 6_000.0], 0.0),
        (24_000.0, [12_000.0, 0.0], 0.0),
        (18_000.0, [6_000.0, 0.0], 6_000.0),
    ] {
        let mode = RetirementTimingMode::Traditional;
        let projection = project_retirement_with_mode(&plan, opening, mode, AS_OF);
        assert_money(year(&projection, 65).portfolio_end_value, closes[0], "65");
        assert_money(year(&projection, 66).portfolio_end_value, closes[1], "66");
        assert_money(unpaid(&projection, 65), 0.0, "unpaid at 65");
        assert_money(unpaid(&projection, 66), gap_at_66, "unpaid at 66");

        // Every path is the same path here, so the final percentile is the last close.
        let simulated = simulate(&plan, opening, mode);
        assert_money(simulated.final_portfolio_at_horizon.p50, closes[1], "p50");
        assert_eq!(
            simulated.success_rate,
            if gap_at_66 > 0.0 { 0.0 } else { 1.0 }
        );

        let steady = &run_sorr(&plan, opening, 65)[0];
        assert_money(steady.final_value, closes[1], "steady crash path");
        assert_eq!(steady.survived, gap_at_66 == 0.0);
        assert_eq!(
            steady.spending_shortfall_age,
            (gap_at_66 > 0.0).then_some(66)
        );
    }

    // Exactly enough is enough: a plan that waits to be funded starts on time.
    let exact = project_retirement_with_mode(&plan, 24_000.0, RetirementTimingMode::Fire, AS_OF);
    assert_eq!(exact.retirement_start_age, Some(65));
    assert_eq!(
        exact.retirement_start_reason,
        Some(RetirementStartReason::Funded)
    );
    // A dollar short waits a year, when 23,999 is more than the one bill left.
    let short = project_retirement_with_mode(&plan, 23_999.0, RetirementTimingMode::Fire, AS_OF);
    assert_eq!(short.retirement_start_age, Some(66));
}

/// A3. 5, 12 and 13 short of 24,000 are each reported, to the cent, in the second year.
#[test]
fn a3_a_small_gap_is_still_a_gap() {
    let plan = flat_plan(65, 65, 66);
    for (opening, gap) in [(23_995.0, 5.0), (23_988.0, 12.0), (23_987.0, 13.0)] {
        let projection =
            project_retirement_with_mode(&plan, opening, RetirementTimingMode::Traditional, AS_OF);
        assert_money(unpaid(&projection, 65), 0.0, "unpaid at 65");
        assert_money(unpaid(&projection, 66), gap, "unpaid at 66");
    }
    // The quote is 24,000 to the cent: a year is unpaid only above a tenth of a cent.
    assert_money(
        compute_required_capital(&plan, 65).unwrap(),
        24_000.0,
        "needed",
    );
}

/// The audit's 400,000 plan: 3,000 a month in today's money from 65 to 90, 2% inflation,
/// 3.37% return before a 0.60% fee, 15% tax on withdrawals, nothing saved.
fn audit_plan() -> RetirementPlan {
    let mut plan = flat_plan(65, 65, 90);
    plan.expenses.items = vec![ExpenseBucket {
        inflation_rate: None,
        ..spending(3_000.0, None, None)
    }];
    plan.investment.pre_retirement_annual_return = 0.0577;
    plan.investment.retirement_annual_return = 0.0337;
    plan.investment.annual_investment_fee_rate = 0.006;
    plan.investment.inflation_rate = 0.02;
    plan.tax = tax(
        0.15,
        0.0,
        TaxBucketBalances {
            taxable: 400_000.0,
            tax_deferred: 0.0,
            tax_free: 0.0,
        },
    );
    plan
}

fn assert_dollars(actual: f64, expected: f64, what: &str) {
    assert!(
        (actual - expected).abs() <= 1.0,
        "{what}: expected about {expected}, got {actual}"
    );
}

/// A4. The rows the audit recorded for that plan, to the dollar. The money pays for
/// 1,730 of the bill at 75 and none of the bill at 76.
#[test]
fn a4_the_audit_plan_runs_short_at_75() {
    let plan = audit_plan();
    let mode = RetirementTimingMode::Traditional;
    let projection = project_retirement_with_mode(&plan, 400_000.0, mode, AS_OF);

    assert_dollars(
        compute_required_capital(&plan, 65).unwrap(),
        976_909.0,
        "needed at 65",
    );
    assert_dollars(
        year(&projection, 65).portfolio_end_value,
        368_727.0,
        "first close",
    );
    for (age, opening, planned, paid, missed, close) in [
        (74, 51_179.0, 43_023.0, 43_023.0, 0.0, 1_980.0),
        (75, 1_980.0, 43_884.0, 1_730.0, 42_154.0, 0.0),
        (76, 0.0, 44_761.0, 0.0, 44_761.0, 0.0),
    ] {
        let row = year(&projection, age);
        assert_dollars(row.portfolio_value, opening, "opening");
        assert_dollars(row.planned_expenses.unwrap(), planned, "planned");
        assert_dollars(row.net_withdrawal_from_portfolio, paid, "paid");
        assert_dollars(row.annual_shortfall.unwrap(), missed, "missed");
        assert_dollars(row.portfolio_end_value, close, "close");
    }
    // 42,154 at 75 is 34,581 in today's money after ten years at 2%.
    assert_dollars(unpaid(&projection, 75) / 1.02_f64.powi(10), 34_581.0, "gap");

    let overview = compute_retirement_overview_with_mode(&plan, 400_000.0, mode, AS_OF);
    assert_eq!(overview.spending_shortfall_age, Some(75));
    assert_eq!(overview.funded_through_age, Some(74));
}

/// A4. Two more working years, saving 1,000 a month that grows 2% a year at a 5.77%
/// return before the fee, move the first unpaid year from 75 to 78.
#[test]
fn a4_two_more_working_years_move_the_first_gap_to_78() {
    let mut plan = audit_plan();
    plan.personal.target_retirement_age = 67;
    plan.investment.monthly_contribution = 1_000.0;
    plan.investment.contribution_growth_rate = 0.02;
    let mode = RetirementTimingMode::Traditional;
    let projection = project_retirement_with_mode(&plan, 400_000.0, mode, AS_OF);

    let today = 1.02_f64.powi(2);
    assert_eq!(projection.retirement_start_age, Some(67));
    assert_dollars(
        year(&projection, 67).portfolio_value / today,
        449_705.0,
        "at 67",
    );
    assert_dollars(
        compute_required_capital(&plan, 67).unwrap() / today,
        908_355.0,
        "needed at 67",
    );
    let overview = compute_retirement_overview_with_mode(&plan, 400_000.0, mode, AS_OF);
    assert_eq!(overview.spending_shortfall_age, Some(78));
    assert_money(
        projection.year_by_year.last().unwrap().portfolio_end_value,
        0.0,
        "close at 90",
    );
}

/// A5. A plan that never retires has no retirement year paid, a plan whose first year
/// is short has none either, and retiring in the last year pays that one year.
#[test]
fn a5_no_retirement_year_paid_means_no_funded_through_age() {
    let plan = flat_plan(65, 65, 66);

    let never =
        compute_retirement_overview_with_mode(&plan, 0.0, RetirementTimingMode::Fire, AS_OF);
    assert_eq!(never.retirement_start_age, None);
    assert_eq!(never.fi_age, None);
    assert_eq!(never.funded_through_age, None);
    let simulated = simulate(&plan, 0.0, RetirementTimingMode::Fire);
    assert_eq!(simulated.success_rate, 0.0);
    assert_eq!(simulated.median_fire_age, None);

    let first_year_short =
        compute_retirement_overview_with_mode(&plan, 0.0, RetirementTimingMode::Traditional, AS_OF);
    assert_eq!(first_year_short.spending_shortfall_age, Some(65));
    assert_eq!(first_year_short.funded_through_age, None);

    // Retiring at the plan's last age: one bill, and 12,000 pays it.
    let last_age = flat_plan(65, 66, 66);
    let mode = RetirementTimingMode::Traditional;
    let projection = project_retirement_with_mode(&last_age, 12_000.0, mode, AS_OF);
    assert_eq!(projection.retirement_start_age, Some(66));
    assert_money(unpaid(&projection, 66), 0.0, "unpaid at 66");
    assert_money(year(&projection, 66).portfolio_end_value, 0.0, "close");
    let overview = compute_retirement_overview_with_mode(&last_age, 12_000.0, mode, AS_OF);
    assert_eq!(overview.funded_through_age, Some(66));
}

/// A5. Marking every expense flexible, as older plans could, hides none of the gap.
#[test]
fn a5_flexible_spending_is_still_spending() {
    let mut plan = flat_plan(65, 65, 66);
    plan.expenses.items[0].essential = Some(false);
    let mode = RetirementTimingMode::Traditional;

    let projection = project_retirement_with_mode(&plan, 18_000.0, mode, AS_OF);
    assert_money(unpaid(&projection, 66), 6_000.0, "unpaid at 66");
    assert_eq!(simulate(&plan, 18_000.0, mode).success_rate, 0.0);
    assert_eq!(
        compute_required_capital(&plan, 65).map(f64::round),
        Some(24_000.0)
    );
}

/// A6. 18,000 of income against a 12,000 bill pays 12,000; the other 6,000 pays for
/// nothing in the plan.
#[test]
fn a6_income_above_the_bill_is_not_spending() {
    let mut plan = flat_plan(65, 65, 66);
    plan.income_streams = vec![income("pension", 65, None, 1_500.0)];
    let projection =
        project_retirement_with_mode(&plan, 0.0, RetirementTimingMode::Traditional, AS_OF);

    let row = year(&projection, 65);
    assert_eq!(row.annual_income, 18_000.0);
    assert_eq!(row.funded_expenses, Some(12_000.0));
    assert_eq!(row.net_withdrawal_from_portfolio, 0.0);
    assert_eq!(row.annual_shortfall, Some(0.0));
}

/// A6. Half taxable at 0% and half deferred at 40%: 12,000 comes out of the taxable
/// half, so the year's tax is nothing. A blend of the two rates would say 3,000.
#[test]
fn a6_tax_follows_the_bucket_the_money_came_from() {
    let mut plan = flat_plan(65, 65, 66);
    plan.tax = tax(
        0.0,
        0.4,
        TaxBucketBalances {
            taxable: 50_000.0,
            tax_deferred: 50_000.0,
            tax_free: 0.0,
        },
    );
    let projection =
        project_retirement_with_mode(&plan, 100_000.0, RetirementTimingMode::Traditional, AS_OF);

    let row = year(&projection, 65);
    assert_eq!(row.annual_taxes, Some(0.0));
    assert_eq!(row.gross_withdrawal, Some(12_000.0));
    assert_money(row.portfolio_end_value, 88_000.0, "close");
    // The display estimate blends the rates: 12,000 / (1 - 20%) = 15,000 before tax.
    let (gross, estimate) = compute_gross_withdrawal(12_000.0, &plan.tax, 65);
    assert_money(gross, 15_000.0, "blended estimate before tax");
    assert_money(estimate, 3_000.0, "blended tax estimate");
}

/// A7. Deferred money taxed at 40% pays 60 cents on the dollar: a 12,000 bill takes
/// 20,000.
#[test]
fn a7_a_deferred_only_bill_costs_its_tax_too() {
    let mut plan = flat_plan(65, 65, 66);
    plan.tax = tax(
        0.0,
        0.4,
        TaxBucketBalances {
            taxable: 0.0,
            tax_deferred: 40_000.0,
            tax_free: 0.0,
        },
    );
    let projection =
        project_retirement_with_mode(&plan, 40_000.0, RetirementTimingMode::Traditional, AS_OF);

    for (age, close) in [(65, 20_000.0), (66, 0.0)] {
        let row = year(&projection, age);
        assert_money(row.gross_withdrawal.unwrap(), 20_000.0, "gross");
        assert_money(row.annual_taxes.unwrap(), 8_000.0, "tax");
        assert_money(row.annual_shortfall.unwrap(), 0.0, "unpaid");
        assert_money(row.portfolio_end_value, close, "close");
    }
    assert_money(
        compute_required_capital(&plan, 65).unwrap(),
        40_000.0,
        "needed",
    );
}

/// A7. A fund that is empty today and is paid into only until retirement pays nothing
/// once retirement has begun at 65. Six bills from 65 to 70 need 72,000, and the four
/// from 67 need the 48,000 still there at 67.
///
/// Asking afresh what retiring at 67 would need is another question: two more years of
/// 1,000 a month put 24,000 in the fund, 10% of which pays 2,400 a year, so four years
/// need 4 x 9,600 = 38,400.
#[test]
fn a7_a_fund_paid_into_until_retirement_stops_growing_there() {
    let mut plan = flat_plan(65, 65, 70);
    plan.income_streams = vec![serde_json::from_value(serde_json::json!({
        "id": "fund",
        "label": "Fund",
        "streamType": "dc",
        "startAge": 67,
        "adjustForInflation": false,
        "currentValue": 0.0,
        "monthlyContribution": 1_000.0,
        "accumulationReturn": 0.0,
        "payoutRate": 0.10
    }))
    .unwrap()];
    let mode = RetirementTimingMode::Traditional;

    assert_money(
        compute_required_capital(&plan, 65).unwrap(),
        72_000.0,
        "at 65",
    );
    let projection = project_retirement_with_mode(&plan, 72_000.0, mode, AS_OF);
    assert_money(year(&projection, 67).portfolio_value, 48_000.0, "at 67");
    assert_eq!(year(&projection, 67).annual_income, 0.0);
    assert_money(year(&projection, 70).portfolio_end_value, 0.0, "close");
    assert_money(unpaid(&projection, 70), 0.0, "unpaid at 70");

    assert_money(
        compute_required_capital(&plan, 67).unwrap(),
        38_400.0,
        "at 67",
    );
}

/// A8. One working year, 12,000 today, then two 12,000 bills. Without saving, 12,000
/// pays the first bill only. Saving 1,000 a month adds the missing 12,000.
#[test]
fn a8_a_year_of_saving_closes_the_gap() {
    let mut plan = flat_plan(64, 65, 66);
    assert_money(
        compute_required_capital(&plan, 65).unwrap(),
        24_000.0,
        "needed",
    );

    let mode = RetirementTimingMode::Traditional;
    let without = project_retirement_with_mode(&plan, 12_000.0, mode, AS_OF);
    assert_money(year(&without, 64).portfolio_end_value, 12_000.0, "64");
    assert_money(year(&without, 65).portfolio_end_value, 0.0, "65");
    assert_money(unpaid(&without, 66), 12_000.0, "unpaid at 66");
    let overview = compute_retirement_overview_with_mode(&plan, 12_000.0, mode, AS_OF);
    assert!(
        (overview.required_additional_monthly_contribution - 1_000.0).abs() < 0.01,
        "{}",
        overview.required_additional_monthly_contribution
    );

    plan.investment.monthly_contribution = 1_000.0;
    for mode in BOTH_MODES {
        let with = project_retirement_with_mode(&plan, 12_000.0, mode, AS_OF);
        assert_eq!(year(&with, 64).annual_contribution, 12_000.0, "{mode:?}");
        assert_money(year(&with, 64).portfolio_end_value, 24_000.0, "64");
        assert_eq!(with.retirement_start_age, Some(65), "{mode:?}");
        assert_money(year(&with, 65).portfolio_end_value, 12_000.0, "65");
        assert_money(year(&with, 66).portfolio_end_value, 0.0, "66");
        assert_money(unpaid(&with, 66), 0.0, "unpaid at 66");
    }
}

/// B1. A job pays the 12,000 budget from 60 until 65, and a pension from 67. The two
/// years between are unpaid, less whatever money there is.
#[test]
fn b1_income_stops_at_its_end_age() {
    let mut plan = flat_plan(60, 60, 68);
    plan.income_streams = vec![
        income("job", 60, Some(65), 1_000.0),
        income("pension", 67, None, 1_000.0),
    ];
    let mode = RetirementTimingMode::Traditional;

    let projection = project_retirement_with_mode(&plan, 0.0, mode, AS_OF);
    let job_income: f64 = (60..65)
        .map(|age| year(&projection, age).annual_income)
        .sum();
    assert_eq!(job_income, 60_000.0);
    for age in 60..=68 {
        let gap = if age == 65 || age == 66 {
            12_000.0
        } else {
            0.0
        };
        assert_money(unpaid(&projection, age), gap, "unpaid");
    }

    // 5,000 on hand pays that much of the first unpaid year.
    let projection = project_retirement_with_mode(&plan, 5_000.0, mode, AS_OF);
    assert_money(
        year(&projection, 65).portfolio_value,
        5_000.0,
        "opening at 65",
    );
    assert_money(unpaid(&projection, 65), 7_000.0, "unpaid at 65");
    assert_money(unpaid(&projection, 66), 12_000.0, "unpaid at 66");
}

/// B2. A 6,000 receipt and a 2,000 bill at 65 on top of the 12,000 budget: 14,000 of
/// spending less 6,000 is 8,000 from the portfolio that year, and 12,000 the next.
#[test]
fn b2_one_time_amounts_land_once() {
    let mut plan = flat_plan(65, 65, 66);
    plan.expenses
        .items
        .push(spending(2_000.0 / 12.0, Some(65), Some(66)));
    plan.income_streams = vec![income("receipt", 65, Some(66), 500.0)];
    let projection =
        project_retirement_with_mode(&plan, 20_000.0, RetirementTimingMode::Traditional, AS_OF);

    let first = year(&projection, 65);
    assert_money(first.planned_expenses.unwrap(), 14_000.0, "planned at 65");
    assert_money(first.annual_income, 6_000.0, "income at 65");
    assert_money(first.net_withdrawal_from_portfolio, 8_000.0, "draw at 65");
    let second = year(&projection, 66);
    assert_money(second.planned_expenses.unwrap(), 12_000.0, "planned at 66");
    assert_eq!(second.annual_income, 0.0);
    assert_money(second.net_withdrawal_from_portfolio, 12_000.0, "draw at 66");
    assert_money(second.portfolio_end_value, 0.0, "close");
}

/// B3. 2,000 a month from 60 until 65, then 1,000 through 66, against a 1,000 a month
/// job with no end: 144,000 of bills, 84,000 of income, 60,000 from the portfolio.
#[test]
fn b3_open_ended_income_pays_to_the_last_age() {
    let mut plan = flat_plan(60, 60, 66);
    plan.expenses.items = vec![
        spending(2_000.0, Some(60), Some(65)),
        spending(1_000.0, Some(65), None),
    ];
    plan.income_streams = vec![income("job", 60, None, 1_000.0)];
    let projection =
        project_retirement_with_mode(&plan, 60_000.0, RetirementTimingMode::Traditional, AS_OF);

    let rows = &projection.year_by_year;
    let planned: f64 = rows.iter().filter_map(|row| row.planned_expenses).sum();
    let earned: f64 = rows.iter().map(|row| row.annual_income).sum();
    let drawn: f64 = rows
        .iter()
        .map(|row| row.net_withdrawal_from_portfolio)
        .sum();
    assert_eq!(rows.len(), 7);
    assert_money(planned, 144_000.0, "bills");
    assert_money(earned, 84_000.0, "income");
    assert_money(drawn, 60_000.0, "from the portfolio");
    assert_money(rows[6].portfolio_end_value, 0.0, "close");
    assert!(rows.iter().all(|row| row.annual_shortfall == Some(0.0)));
}

/// C2. The same total in another mix is another plan. 10,000 and one 8,000 bill, with
/// deferred money taxed at 40%. Half taxable pays 5,000 and then 3,000 after tax. All
/// deferred pays 6,000 and leaves 2,000, and would need 8,000 / 0.6 = 13,333.33.
#[test]
fn c2_the_same_total_in_another_mix_pays_a_different_amount() {
    let with_mix = |taxable: f64, deferred: f64| {
        let mut plan = flat_plan(65, 65, 66);
        plan.expenses.items = vec![spending(8_000.0 / 12.0, Some(65), Some(66))];
        plan.tax = tax(
            0.0,
            0.4,
            TaxBucketBalances {
                taxable,
                tax_deferred: deferred,
                tax_free: 0.0,
            },
        );
        plan
    };

    for (plan, short_by, needed) in [
        (with_mix(1.0, 1.0), 0.0, 10_000.0),
        (with_mix(0.0, 1.0), 2_000.0, 13_333.33),
    ] {
        let pays = short_by == 0.0;
        let on_time = compute_retirement_overview(&plan, 10_000.0, "traditional", AS_OF);
        assert_eq!(on_time.funded_at_goal_age, pays);
        assert_money(on_time.required_capital_at_goal_age, needed, "needed");
        assert_money(on_time.shortfall_at_goal_age, needed - 10_000.0, "gap");
        assert_eq!(on_time.spending_shortfall_age, (!pays).then_some(65));
        let row = &on_time.trajectory[0];
        assert_money(row.annual_shortfall.unwrap(), short_by, "unpaid");
        assert_money(row.funded_expenses.unwrap(), 8_000.0 - short_by, "paid");

        // Waiting to be funded: the plan that cannot pay the bill sits it out.
        let waiting = compute_retirement_overview(&plan, 10_000.0, "fire", AS_OF);
        assert_eq!(
            waiting.retirement_start_age,
            Some(if pays { 65 } else { 66 })
        );

        let simulated = simulate(&plan, 10_000.0, RetirementTimingMode::Traditional);
        assert_eq!(simulated.success_rate == 1.0, pays);
        assert_eq!(simulated.success_rate == 0.0, !pays);
        assert_eq!(run_sorr(&plan, 10_000.0, 65)[0].survived, pays);
    }
}

/// C2. Two 8,000 bills and 20,000. Half taxable pays both and retires at 65. All
/// deferred is 12,000 after tax: not enough for two, enough for the one left at 66.
#[test]
fn c2_a_plan_waiting_to_be_funded_starts_when_its_own_mix_pays() {
    let mut plan = flat_plan(65, 65, 66);
    plan.expenses.items = vec![spending(8_000.0 / 12.0, None, None)];
    let mut starts = Vec::new();
    for (taxable, deferred) in [(1.0, 1.0), (0.0, 1.0)] {
        plan.tax = tax(
            0.0,
            0.4,
            TaxBucketBalances {
                taxable,
                tax_deferred: deferred,
                tax_free: 0.0,
            },
        );
        let projection =
            project_retirement_with_mode(&plan, 20_000.0, RetirementTimingMode::Fire, AS_OF);
        assert_eq!(projection.fire_age, projection.retirement_start_age);
        assert!(projection
            .year_by_year
            .iter()
            .all(|row| !row.annual_shortfall.is_some_and(is_material_shortfall)));
        starts.push(projection.retirement_start_age);
    }
    assert_eq!(starts, vec![Some(65), Some(66)]);
}

/// One simulated path with its years written out: each year's return and inflation.
fn path(
    plan: &RetirementPlan,
    portfolio: f64,
    mode: RetirementTimingMode,
    years: &[(f64, f64)],
) -> SimulatedPath {
    let mut years = years.iter().copied();
    simulate_path(plan, portfolio, mode, &payouts_by_age(plan), |_, _| {
        years.next().expect("a draw for every year")
    })
}

/// A bill that follows prices in general, unlike the fixed ones above.
fn indexed_spending(yearly: f64) -> ExpenseBucket {
    ExpenseBucket {
        inflation_rate: None,
        ..spending(yearly / 12.0, None, None)
    }
}

/// A path decides on the prices it has seen. One 10,000 bill in today's money at 65
/// and 11,000 to pay it. Where prices have not moved, it is paid. Where they rose by
/// a fifth in the year before, it is 12,000: a plan waiting to be funded does not
/// start, and one starting on time leaves 1,000 unpaid.
#[test]
fn a_path_decides_on_the_prices_it_has_seen() {
    let mut plan = flat_plan(64, 65, 65);
    plan.expenses.items = vec![indexed_spending(10_000.0)];
    let unmoved = [(0.0, 0.0), (0.0, 0.0)];
    let risen = [(0.0, 0.2), (0.0, 0.0)];

    for mode in BOTH_MODES {
        let paid = path(&plan, 11_000.0, mode, &unmoved);
        assert_eq!(paid.first_funded_age, Some(65), "{mode:?}");
        assert_eq!(paid.retired_at, Some(65), "{mode:?}");
        assert_eq!(paid.first_unpaid_age, None, "{mode:?}");
        assert_money(paid.close, 1_000.0, "left over");
    }

    let waiting = path(&plan, 11_000.0, RetirementTimingMode::Fire, &risen);
    assert_eq!(waiting.first_funded_age, None);
    assert_eq!(waiting.retired_at, None);
    assert_eq!(waiting.first_unpaid_age, None);
    assert_money(waiting.close, 11_000.0, "never drawn");

    let on_time = path(&plan, 11_000.0, RetirementTimingMode::Traditional, &risen);
    assert_eq!(on_time.first_funded_age, None);
    assert_eq!(on_time.retired_at, Some(65));
    assert_eq!(on_time.first_unpaid_age, Some(65));
    assert_eq!(on_time.close, 0.0);

    // The same two histories at the opening itself, and the 1,000.
    let payouts = HashMap::new();
    let mut opening = Timeline::from_today(&plan, 11_000.0);
    opening.step(
        YearDraw {
            annual_return: 0.0,
            cumulative_inflation: Some(1.0),
            taken_whole: false,
        },
        Some(&payouts),
    );
    assert!(opening_funds_retirement(
        &plan,
        &opening,
        &payouts,
        Some(1.0)
    ));
    assert!(!opening_funds_retirement(
        &plan,
        &opening,
        &payouts,
        Some(1.2)
    ));
    opening.retire();
    let forced = opening.step(
        YearDraw {
            annual_return: 0.0,
            cumulative_inflation: Some(1.2),
            taken_whole: false,
        },
        Some(&payouts),
    );
    assert_money(forced.unpaid, 1_000.0, "unpaid");

    // A bill fixed in money is 10,000 on both histories.
    plan.expenses.items = vec![spending(10_000.0 / 12.0, None, None)];
    for mode in BOTH_MODES {
        for history in [&unmoved, &risen] {
            let fixed = path(&plan, 11_000.0, mode, history);
            assert_eq!(fixed.first_funded_age, Some(65), "{mode:?}");
            assert_eq!(fixed.retired_at, Some(65), "{mode:?}");
            assert_eq!(fixed.first_unpaid_age, None, "{mode:?}");
        }
    }
}

/// From an opening on, prices are expected to follow the plan's inflation. Bills of
/// 10,000 in today's money at 65 and 66, the plan expecting 10% a year, and prices a
/// fifth higher at 65: 12,000 and then 13,200, which is 25,200.
#[test]
fn prices_carry_on_from_where_a_path_has_taken_them() {
    let mut plan = flat_plan(64, 65, 66);
    plan.investment.inflation_rate = 0.1;
    plan.expenses.items = vec![indexed_spending(10_000.0)];
    let payouts = HashMap::new();
    let at_65 = |held: f64| {
        let mut opening = Timeline::from_today(&plan, held);
        opening.step(
            YearDraw {
                annual_return: 0.0,
                cumulative_inflation: Some(1.0),
                taken_whole: false,
            },
            Some(&payouts),
        );
        opening
    };

    assert!(opening_funds_retirement(
        &plan,
        &at_65(25_200.01),
        &payouts,
        Some(1.2)
    ));
    assert!(!opening_funds_retirement(
        &plan,
        &at_65(25_199.99),
        &payouts,
        Some(1.2)
    ));
    // On the plan's own prices a year from today: 11,000 and then 12,100.
    assert!(opening_funds_retirement(
        &plan,
        &at_65(23_100.01),
        &payouts,
        None
    ));
    assert!(!opening_funds_retirement(
        &plan,
        &at_65(23_099.99),
        &payouts,
        None
    ));
}

/// Two paths with the same years up to an opening decide the same there, whatever
/// comes after: one goes on to a boom and the other to a crash with rising prices.
#[test]
fn what_comes_after_an_opening_does_not_change_its_decision() {
    let mut plan = flat_plan(60, 62, 66);
    plan.investment.inflation_rate = 0.02;
    plan.expenses.items = vec![indexed_spending(12_000.0)];
    let shared = [(0.05, 0.03), (-0.10, 0.06)];
    let boom = [
        shared[0],
        shared[1],
        (0.3, 0.0),
        (0.3, 0.0),
        (0.3, 0.0),
        (0.3, 0.0),
        (0.3, 0.0),
    ];
    let crash = [
        shared[0],
        shared[1],
        (-0.4, 0.15),
        (-0.4, 0.15),
        (0.0, 0.15),
        (0.0, 0.15),
        (0.0, 0.15),
    ];

    for mode in BOTH_MODES {
        let up = path(&plan, 75_000.0, mode, &boom);
        let down = path(&plan, 75_000.0, mode, &crash);
        // The same balances at 60, 61 and 62, and the same decisions on them: funded
        // from 61, retired at 62.
        assert_eq!(up.openings[..3], down.openings[..3], "{mode:?}");
        assert_eq!(up.first_funded_age, Some(61), "{mode:?}");
        assert_eq!(down.first_funded_age, Some(61), "{mode:?}");
        assert_eq!(up.retired_at, Some(62), "{mode:?}");
        assert_eq!(down.retired_at, Some(62), "{mode:?}");
        // What followed is the path's own.
        assert_eq!(up.first_unpaid_age, None, "{mode:?}");
        assert!(down.first_unpaid_age.is_some(), "{mode:?}");
    }
}

/// A one-time bill of `amount` at `age`, confirmed as paid at that age even while saving.
fn confirmed_bill(amount: f64, age: u32) -> ExpenseBucket {
    ExpenseBucket {
        applies_while_saving: Some(true),
        ..spending(amount / 12.0, Some(age), Some(age + 1))
    }
}

/// A one-time receipt of `amount` at `age`, confirmed in the same way.
fn confirmed_receipt(id: &str, amount: f64, age: u32) -> RetirementIncomeStream {
    RetirementIncomeStream {
        applies_while_saving: Some(true),
        ..income(id, age, Some(age + 1), amount / 12.0)
    }
}

/// The projection's opening at its retirement age, by tax bucket.
fn retirement_opening(
    plan: &RetirementPlan,
    portfolio: f64,
    mode: RetirementTimingMode,
) -> Option<f64> {
    project_to_retirement_opening(
        plan,
        portfolio,
        mode,
        &mut RequiredCapitalCache::new(),
        AS_OF,
    )
    .1
    .map(|opening| opening.total())
}

/// D1. 10,000 taxable and 10,000 deferred, deferred money taxed at 40%. A confirmed
/// 10,000 bill at 64 takes the taxable money. At 65 only the deferred 10,000 is left,
/// which pays 6,000 of an 8,000 bill. Nothing puts the taxable money back.
#[test]
fn d1_a_bill_paid_while_saving_leaves_the_buckets_it_left() {
    let mut plan = flat_plan(64, 65, 65);
    plan.tax = tax(
        0.0,
        0.4,
        TaxBucketBalances {
            taxable: 1.0,
            tax_deferred: 1.0,
            tax_free: 0.0,
        },
    );
    plan.expenses.items = vec![
        confirmed_bill(10_000.0, 64),
        spending(8_000.0 / 12.0, None, None),
    ];

    let on_time =
        project_retirement_with_mode(&plan, 20_000.0, RetirementTimingMode::Traditional, AS_OF);
    let saving = year(&on_time, 64);
    assert_eq!(saving.phase, "accumulation");
    assert_eq!(saving.planned_expenses, Some(10_000.0));
    assert_eq!(saving.funded_expenses, Some(10_000.0));
    assert_eq!(saving.gross_withdrawal, Some(10_000.0));
    assert_eq!(saving.annual_taxes, Some(0.0));
    assert_eq!(saving.annual_shortfall, Some(0.0));
    assert_eq!(saving.portfolio_end_value, 10_000.0);
    let retired = year(&on_time, 65);
    assert_eq!(retired.portfolio_value, 10_000.0);
    assert_money(retired.funded_expenses.unwrap(), 6_000.0, "paid at 65");
    assert_money(retired.annual_shortfall.unwrap(), 2_000.0, "unpaid at 65");
    assert_money(retired.gross_withdrawal.unwrap(), 10_000.0, "drawn at 65");
    assert_money(retired.annual_taxes.unwrap(), 4_000.0, "tax at 65");

    // All of it deferred: what it needs is 8,000 / 0.6, in the mix it now has.
    let mut targets = RequiredCapitalCache::new();
    let (_, opening) = project_to_retirement_opening(
        &plan,
        20_000.0,
        RetirementTimingMode::Traditional,
        &mut targets,
        AS_OF,
    );
    let opening = opening.unwrap();
    assert_eq!(opening.total(), 10_000.0);
    assert_money(targets[&65].unwrap(), 13_333.33, "needed at 65");
    // The crash path with no crash is the projection's year.
    let steady = &crash_scenarios(&plan, &opening)[0];
    assert_eq!(steady.spending_shortfall_age, Some(65));
    assert_eq!(steady.final_value, retired.portfolio_end_value);

    // Waiting to be funded, it never starts, and the bill at 64 is still paid once.
    let waiting = project_retirement_with_mode(&plan, 20_000.0, RetirementTimingMode::Fire, AS_OF);
    assert_eq!(waiting.retirement_start_age, None);
    assert_eq!(year(&waiting, 64).funded_expenses, Some(10_000.0));
    assert_eq!(year(&waiting, 65).portfolio_value, 10_000.0);
    assert_eq!(year(&waiting, 65).planned_expenses, None);

    // A simulated path does the same.
    for mode in BOTH_MODES {
        let path = path(&plan, 20_000.0, mode, &[(0.0, 0.0), (0.0, 0.0)]);
        assert_eq!(path.openings, vec![20_000.0, 10_000.0], "{mode:?}");
        assert_eq!(path.first_unpaid_saving_age, None, "{mode:?}");
        assert_eq!(path.first_funded_age, None, "{mode:?}");
    }

    // Without the confirmation the same bill is not charged while saving, as before.
    plan.expenses.items[0].applies_while_saving = None;
    let legacy =
        project_retirement_with_mode(&plan, 20_000.0, RetirementTimingMode::Traditional, AS_OF);
    assert_eq!(year(&legacy, 64).planned_expenses, None);
    assert_eq!(year(&legacy, 64).portfolio_end_value, 20_000.0);
    assert_eq!(year(&legacy, 65).annual_shortfall, Some(0.0));
}

/// D2. A receipt pays a bill of the same year before any saving is touched. 6,000 in
/// and 2,000 out with nothing saved: 4,000 is kept, as taxable money. The other way
/// round with 5,000 taxed at 20%: the 4,000 still owed costs 5,000, 1,000 of it tax.
#[test]
fn d2_a_receipt_pays_the_years_bill_first() {
    let mut plan = flat_plan(64, 65, 65);
    plan.expenses.items = vec![confirmed_bill(2_000.0, 64)];
    plan.income_streams = vec![confirmed_receipt("sale", 6_000.0, 64)];
    plan.tax = tax(
        0.2,
        0.0,
        TaxBucketBalances {
            taxable: 0.0,
            tax_deferred: 0.0,
            tax_free: 1.0,
        },
    );
    let projection =
        project_retirement_with_mode(&plan, 0.0, RetirementTimingMode::Traditional, AS_OF);
    let row = year(&projection, 64);
    assert_eq!(row.planned_expenses, Some(2_000.0));
    assert_eq!(row.funded_expenses, Some(2_000.0));
    assert_eq!(row.annual_income, 6_000.0);
    assert_eq!(row.annual_contribution, 4_000.0);
    assert_eq!(row.gross_withdrawal, Some(0.0));
    assert_eq!(row.annual_shortfall, Some(0.0));
    assert_eq!(row.portfolio_end_value, 4_000.0);
    // Kept as taxable money, whatever the plan's mix: drawing it at 65 is taxed at 20%.
    plan.expenses
        .items
        .push(spending(3_200.0 / 12.0, None, None));
    let spent = project_retirement_with_mode(&plan, 0.0, RetirementTimingMode::Traditional, AS_OF);
    assert_money(
        year(&spent, 65).gross_withdrawal.unwrap(),
        4_000.0,
        "drawn at 65",
    );
    assert_money(year(&spent, 65).annual_taxes.unwrap(), 800.0, "tax at 65");
    assert_money(
        year(&spent, 65).annual_shortfall.unwrap(),
        0.0,
        "unpaid at 65",
    );

    // A one-year job saved before there was anything to confirm is still read as
    // income already counted in the saving: it adds nothing before retirement.
    plan.income_streams[0].applies_while_saving = None;
    let legacy = project_retirement_with_mode(&plan, 0.0, RetirementTimingMode::Traditional, AS_OF);
    assert_eq!(year(&legacy, 64).annual_income, 0.0);
    assert_eq!(year(&legacy, 64).annual_contribution, 0.0);
    assert_money(
        year(&legacy, 64).annual_shortfall.unwrap(),
        2_000.0,
        "bill unpaid",
    );
    assert_eq!(year(&legacy, 64).portfolio_end_value, 0.0);

    let mut plan = flat_plan(64, 65, 65);
    plan.expenses.items = vec![confirmed_bill(6_000.0, 64)];
    plan.income_streams = vec![confirmed_receipt("sale", 2_000.0, 64)];
    plan.tax = tax(
        0.2,
        0.0,
        TaxBucketBalances {
            taxable: 1.0,
            tax_deferred: 0.0,
            tax_free: 0.0,
        },
    );
    let projection =
        project_retirement_with_mode(&plan, 5_000.0, RetirementTimingMode::Traditional, AS_OF);
    let row = year(&projection, 64);
    assert_eq!(row.planned_expenses, Some(6_000.0));
    assert_money(row.funded_expenses.unwrap(), 6_000.0, "paid");
    assert_money(row.net_withdrawal_from_portfolio, 4_000.0, "net draw");
    assert_money(row.gross_withdrawal.unwrap(), 5_000.0, "gross draw");
    assert_money(row.annual_taxes.unwrap(), 1_000.0, "tax");
    assert_money(row.annual_shortfall.unwrap(), 0.0, "unpaid");
    assert_money(row.portfolio_end_value, 0.0, "close");
    assert_eq!(row.annual_contribution, 0.0);
}

/// D3. A 1,000 bill with a cent less, exactly enough, and a cent more. The cent short
/// stays the first miss even when a receipt the next year more than makes up for it.
#[test]
fn d3_a_saving_year_bill_is_paid_to_the_cent() {
    let mut plan = flat_plan(63, 65, 65);
    plan.expenses.items = vec![confirmed_bill(1_000.0, 63)];
    plan.income_streams = vec![confirmed_receipt("later", 5_000.0, 64)];
    let two_flat_years = [(0.0, 0.0), (0.0, 0.0), (0.0, 0.0)];

    for (held, unpaid, left) in [
        (999.99, 0.01, 0.0),
        (1_000.0, 0.0, 0.0),
        (1_000.01, 0.0, 0.01),
    ] {
        let projection =
            project_retirement_with_mode(&plan, held, RetirementTimingMode::Traditional, AS_OF);
        let row = year(&projection, 63);
        assert_money(row.annual_shortfall.unwrap(), unpaid, "unpaid");
        assert_money(row.portfolio_end_value, left, "left");
        // The receipt arrives the year after and stays. That year has no bill, which
        // is a plain zero.
        let after = year(&projection, 64);
        assert_money(after.portfolio_end_value, left + 5_000.0, "after");
        for nothing in [after.planned_expenses, after.funded_expenses] {
            assert!(nothing.is_some_and(|zero| zero == 0.0 && zero.is_sign_positive()));
        }

        for mode in BOTH_MODES {
            let path = path(&plan, held, mode, &two_flat_years);
            let missed = (unpaid > 0.0).then_some(63);
            assert_eq!(path.first_unpaid_saving_age, missed, "{held} {mode:?}");
            // No retirement year went unpaid: the two are counted apart.
            assert_eq!(path.first_unpaid_age, None, "{held} {mode:?}");
        }
        // A path that missed a bill is not a success, however it ends.
        let simulated = simulate(&plan, held, RetirementTimingMode::Traditional);
        assert_eq!(
            simulated.success_rate,
            if unpaid > 0.0 { 0.0 } else { 1.0 },
            "{held}"
        );
    }
}

/// A saving-year bill follows the prices its own path has seen. 11,000 held and one
/// 10,000 bill in today's money at 64. Where prices have not moved it is paid and
/// 1,000 is left. Where they rose by a fifth the year before, it is 12,000 and 1,000
/// of it goes unpaid.
#[test]
fn a_saving_year_bill_follows_the_prices_its_path_has_seen() {
    let mut plan = flat_plan(63, 65, 65);
    plan.expenses.items = vec![ExpenseBucket {
        inflation_rate: None,
        ..confirmed_bill(10_000.0, 64)
    }];
    let unmoved = [(0.0, 0.0), (0.0, 0.0), (0.0, 0.0)];
    let risen = [(0.0, 0.2), (0.0, 0.0), (0.0, 0.0)];

    for mode in BOTH_MODES {
        let paid = path(&plan, 11_000.0, mode, &unmoved);
        assert_eq!(paid.first_unpaid_saving_age, None, "{mode:?}");
        assert_money(paid.openings[2], 1_000.0, "left at 65");

        let short = path(&plan, 11_000.0, mode, &risen);
        assert_eq!(short.first_unpaid_saving_age, Some(64), "{mode:?}");
        assert_money(short.openings[2], 0.0, "left at 65");
    }
}

/// A saving-year bill drawn from deferred money before the penalty age costs the
/// penalty too. 30,000 deferred, taxed at 20%, with 10% more before 60. A confirmed
/// 7,000 bill at 58 takes 7,000 / 0.7 = 10,000, of which 3,000 is tax. At 60 the
/// penalty is over: 12,000 of spending takes 15,000, and 5,000 is left.
#[test]
fn a_saving_year_bill_before_the_penalty_age_pays_the_penalty() {
    let mut plan = flat_plan(58, 60, 60);
    plan.expenses.items.push(confirmed_bill(7_000.0, 58));
    plan.tax = Some(TaxProfile {
        early_withdrawal_penalty_rate: Some(0.1),
        early_withdrawal_penalty_age: Some(60),
        ..tax(
            0.0,
            0.2,
            TaxBucketBalances {
                taxable: 0.0,
                tax_deferred: 30_000.0,
                tax_free: 0.0,
            },
        )
        .unwrap()
    });

    let projection =
        project_retirement_with_mode(&plan, 30_000.0, RetirementTimingMode::Traditional, AS_OF);
    let bill = year(&projection, 58);
    assert_money(bill.gross_withdrawal.unwrap(), 10_000.0, "taken at 58");
    assert_money(bill.annual_taxes.unwrap(), 3_000.0, "tax at 58");
    assert_money(bill.annual_shortfall.unwrap(), 0.0, "unpaid at 58");
    assert_money(bill.portfolio_end_value, 20_000.0, "left at 58");
    let retired = year(&projection, 60);
    assert_money(retired.gross_withdrawal.unwrap(), 15_000.0, "taken at 60");
    assert_money(retired.portfolio_end_value, 5_000.0, "left at 60");
}

/// B4. A confirmed 5,000 bill at 66 is paid once, at 66, whether retirement is at 65
/// or at 67, and when a plan waiting to be funded never starts. Dated at the
/// retirement age itself it is the retirement year that pays it, once.
#[test]
fn b4_a_confirmed_bill_is_paid_once_at_its_own_age() {
    let paid_at = |projection: &FireProjection| -> Vec<(u32, f64)> {
        projection
            .year_by_year
            .iter()
            .filter_map(|row| {
                Some((row.age, row.planned_expenses?)).filter(|(_, bill)| *bill > 0.0)
            })
            .collect()
    };
    for retire_at in [65, 66, 67] {
        let mut plan = flat_plan(64, retire_at, 68);
        plan.expenses.items = vec![confirmed_bill(5_000.0, 66)];
        for mode in BOTH_MODES {
            let projection = project_retirement_with_mode(&plan, 8_000.0, mode, AS_OF);
            assert_eq!(
                paid_at(&projection),
                vec![(66, 5_000.0)],
                "{retire_at} {mode:?}"
            );
            assert_eq!(year(&projection, 66).portfolio_end_value, 3_000.0);
            assert_eq!(year(&projection, 68).portfolio_end_value, 3_000.0);
            assert_eq!(unpaid(&projection, 66), 0.0);
        }

        // The same bill left unconfirmed counts only once retired, as it always did.
        plan.expenses.items[0].applies_while_saving = None;
        let legacy =
            project_retirement_with_mode(&plan, 8_000.0, RetirementTimingMode::Traditional, AS_OF);
        let expected = if retire_at <= 66 {
            vec![(66, 5_000.0)]
        } else {
            vec![]
        };
        assert_eq!(paid_at(&legacy), expected, "{retire_at} unconfirmed");
    }

    // Waiting to be funded on too little for the 12,000 a year: never starts, and the
    // bill is still paid at 66.
    let mut plan = flat_plan(64, 65, 68);
    plan.expenses.items.push(confirmed_bill(5_000.0, 66));
    let waiting = project_retirement_with_mode(&plan, 8_000.0, RetirementTimingMode::Fire, AS_OF);
    assert_eq!(waiting.retirement_start_age, None);
    assert_eq!(paid_at(&waiting), vec![(66, 5_000.0)]);
    assert_eq!(year(&waiting, 68).portfolio_end_value, 3_000.0);

    // Funded late, at 67, after paying the bill out of its saving at 66. Retiring at
    // 66 would have needed 8,000 and it held 6,000.
    let mut plan = flat_plan(64, 65, 68);
    plan.expenses.items = vec![
        spending(1_000.0 / 12.0, None, None),
        confirmed_bill(5_000.0, 66),
    ];
    plan.investment.monthly_contribution = 250.0;
    let late = project_retirement_with_mode(&plan, 0.0, RetirementTimingMode::Fire, AS_OF);
    assert_eq!(late.retirement_start_age, Some(67));
    let saving = year(&late, 66);
    assert_eq!(saving.phase, "accumulation");
    assert_money(saving.portfolio_value, 6_000.0, "opening at 66");
    assert_eq!(saving.planned_expenses, Some(5_000.0));
    assert_money(saving.portfolio_end_value, 4_000.0, "close at 66");
    assert_money(
        year(&late, 67).planned_expenses.unwrap(),
        1_000.0,
        "spending at 67",
    );
    assert_money(year(&late, 68).portfolio_end_value, 2_000.0, "close at 68");

    // A receipt, a bill and retirement in the same year: one settlement.
    let mut plan = flat_plan(64, 66, 66);
    plan.expenses.items = vec![confirmed_bill(5_000.0, 66)];
    plan.income_streams = vec![confirmed_receipt("sale", 2_000.0, 66)];
    assert_eq!(
        retirement_opening(&plan, 8_000.0, RetirementTimingMode::Traditional),
        Some(8_000.0)
    );
    let same_year =
        project_retirement_with_mode(&plan, 8_000.0, RetirementTimingMode::Traditional, AS_OF);
    let row = year(&same_year, 66);
    assert_eq!(row.phase, "fire");
    assert_eq!(row.planned_expenses, Some(5_000.0));
    assert_eq!(row.net_withdrawal_from_portfolio, 3_000.0);
    assert_eq!(row.portfolio_end_value, 5_000.0);
}

/// D6. A plan with a bill that follows prices, a fund in drawdown and uneven years:
/// the projection, a simulated path given the same years, the amount needed and the
/// crash paths all walk the same balances.
#[test]
fn d6_every_calculation_walks_the_same_saving_years() {
    let mut plan = flat_plan(60, 64, 70);
    plan.investment.inflation_rate = 0.03;
    plan.investment.pre_retirement_annual_return = 0.04;
    plan.investment.retirement_annual_return = 0.02;
    plan.investment.monthly_contribution = 500.0;
    plan.tax = tax(
        0.1,
        0.25,
        TaxBucketBalances {
            taxable: 3.0,
            tax_deferred: 2.0,
            tax_free: 1.0,
        },
    );
    plan.expenses.items = vec![
        indexed_spending(30_000.0),
        ExpenseBucket {
            inflation_rate: None,
            ..confirmed_bill(40_000.0, 62)
        },
    ];
    plan.income_streams = vec![
        confirmed_receipt("sale", 15_000.0, 61),
        serde_json::from_value(serde_json::json!({
            "id": "fund", "label": "fund", "streamType": "dc", "startAge": 62,
            "adjustForInflation": true, "currentValue": 90_000.0, "monthlyContribution": 200.0,
            "accumulationReturn": 0.03, "payoutMode": "drawdown", "payoutRate": 0.08,
            "postPayoutReturn": 0.02
        }))
        .unwrap(),
    ];

    for mode in BOTH_MODES {
        let mut targets = RequiredCapitalCache::new();
        let (projection, opening) =
            project_to_retirement_opening(&plan, 200_000.0, mode, &mut targets, AS_OF);
        // The bill at 62 is the 40,000 two years of 3% on, and the receipt at 61 stays.
        assert_money(
            year(&projection, 62).planned_expenses.unwrap(),
            40_000.0 * 1.03 * 1.03,
            "bill",
        );
        assert_money(
            year(&projection, 61).annual_contribution,
            6_000.0 + 15_000.0,
            "receipt kept",
        );

        // A simulated path given the projection's own years opens each one with the
        // same balance.
        let years: Vec<(f64, f64)> = projection
            .year_by_year
            .iter()
            .map(|row| {
                let retired = row.phase == "fire";
                let rate = if retired { 0.02 } else { 0.04 };
                (rate, 0.03)
            })
            .collect();
        let path = path(&plan, 200_000.0, mode, &years);
        assert_eq!(path.retired_at, projection.retirement_start_age, "{mode:?}");
        for (opening, row) in path.openings.iter().zip(&projection.year_by_year) {
            assert_money(
                *opening,
                row.portfolio_value,
                &format!("{mode:?} at {}", row.age),
            );
        }
        assert_eq!(path.first_unpaid_saving_age, None, "{mode:?}");

        // The funded age is the first whose opening holds what that opening needs,
        // with the bill and the receipt still ahead of it or already behind, and the
        // path finds the same age.
        let first_holding_enough = projection
            .year_by_year
            .iter()
            .find(|row| {
                targets.get(&row.age).is_some_and(|needed| {
                    needed.is_some_and(|needed| row.portfolio_value >= needed)
                })
            })
            .map(|row| row.age);
        assert!(first_holding_enough.is_some(), "{mode:?}");
        assert_eq!(projection.fire_age, first_holding_enough, "{mode:?}");
        assert_eq!(path.first_funded_age, projection.fire_age, "{mode:?}");

        // From the retirement opening, the crash path with no crash is the projection.
        if let Some(opening) = opening {
            let steady = &crash_scenarios(&plan, &opening)[0];
            let last = projection.year_by_year.last().unwrap();
            assert_eq!(steady.final_value, last.portfolio_end_value, "{mode:?}");
            assert_eq!(
                steady.spending_shortfall_age,
                unfunded_ages(&projection.year_by_year).1,
                "{mode:?}"
            );
        }
    }
}

fn overview(plan: &RetirementPlan, portfolio: f64) -> RetirementOverview {
    compute_retirement_overview_with_mode(plan, portfolio, RetirementTimingMode::Traditional, AS_OF)
}

/// Whether the plan gets to its goal age funded, with every bill on the way paid.
fn gets_there(plan: &RetirementPlan, portfolio: f64) -> bool {
    let overview = overview(plan, portfolio);
    overview.funded_at_goal_age && overview.saving_shortfall_age.is_none()
}

fn need_line(overview: &RetirementOverview) -> Vec<(u32, f64)> {
    overview
        .trajectory
        .iter()
        .filter_map(|point| Some((point.age, point.required_capital?)))
        .collect()
}

/// The figures that read the working years (the need line, Coast, extra saving and
/// the suggested age) each say where a line is. The projection is asked at that
/// line, a cent under and a cent over, and has to agree. `plan` saves 6,000 a year
/// and holds `held`, short of what its goal age needs.
fn assert_readers_agree_with_the_projection(plan: &RetirementPlan, held: f64) {
    let base = overview(plan, held);
    assert!(!base.funded_at_goal_age, "the fixture has to start short");

    // The need line today: holding it gets there, a cent less does not.
    let needed_today = need_line(&base)[0].1;
    assert!(gets_there(plan, needed_today));
    assert!(gets_there(plan, needed_today + 0.01));
    assert!(!gets_there(plan, needed_today - 0.01));
    // And at the goal age it is the target.
    let at_goal = need_line(&base)
        .into_iter()
        .find(|(age, _)| *age == plan.personal.target_retirement_age)
        .unwrap();
    assert_eq!(at_goal.1, base.required_capital_at_goal_age);

    // Coast: the same question with no more saving.
    let mut coasting = plan.clone();
    coasting.investment.monthly_contribution = 0.0;
    assert!(gets_there(&coasting, base.coast_amount_today));
    assert!(gets_there(&coasting, base.coast_amount_today + 0.01));
    assert!(!gets_there(&coasting, base.coast_amount_today - 0.01));
    assert!(overview(plan, base.coast_amount_today).coast_reached);
    assert!(!overview(plan, base.coast_amount_today - 0.01).coast_reached);

    // Extra saving: that much more a month gets there, a cent a month less does not.
    let extra = base.required_additional_monthly_contribution;
    assert!(extra > 0.0);
    let mut saving_more = plan.clone();
    saving_more.investment.monthly_contribution = plan.investment.monthly_contribution + extra;
    assert!(gets_there(&saving_more, held));
    saving_more.investment.monthly_contribution += 0.01;
    assert!(gets_there(&saving_more, held));
    saving_more.investment.monthly_contribution -= 0.02;
    assert!(!gets_there(&saving_more, held));

    // Spending: that much a month in all is paid for, a cent a month more is not.
    assert_spending_quote_replays(plan, held, RetirementTimingMode::Traditional);

    // The suggested age is where a plan waiting to be funded first is.
    let waiting = project_retirement_with_mode(plan, held, RetirementTimingMode::Fire, AS_OF);
    assert!(base.suggested_goal_age_if_unchanged.is_some());
    assert_eq!(base.suggested_goal_age_if_unchanged, waiting.fire_age);
}

/// Retiring at 65 on 12,000 a year to 70 needs 72,000. Five years of 6,000 make
/// 30,000 of it, so today needs 42,000, and with no more saving 72,000.
#[test]
fn readers_of_the_working_years_agree_with_the_projection() {
    let mut plan = flat_plan(60, 65, 70);
    plan.investment.monthly_contribution = 500.0;

    let base = overview(&plan, 30_000.0);
    let line = need_line(&base);
    for (age, needed) in [
        (60, 42_000.0),
        (61, 48_000.0),
        (64, 66_000.0),
        (65, 72_000.0),
    ] {
        let at = line.iter().find(|(line_age, _)| *line_age == age).unwrap();
        assert_money(at.1, needed, &format!("needed at {age}"));
    }
    assert_money(base.coast_amount_today, 72_000.0, "coast");
    assert_money(
        base.required_additional_monthly_contribution,
        200.0,
        "extra saving",
    );
    assert_eq!(base.suggested_goal_age_if_unchanged, Some(66));
    assert_eq!(base.saving_shortfall_age, None);
    assert_readers_agree_with_the_projection(&plan, 30_000.0);

    // With growth, prices, a fee and tax, the figures are no longer round and the
    // agreement is the same.
    plan.investment.pre_retirement_annual_return = 0.05;
    plan.investment.retirement_annual_return = 0.03;
    plan.investment.annual_investment_fee_rate = 0.005;
    plan.investment.inflation_rate = 0.02;
    plan.investment.contribution_growth_rate = 0.02;
    plan.expenses.items = vec![indexed_spending(12_000.0)];
    plan.tax = tax(
        0.15,
        0.3,
        TaxBucketBalances {
            taxable: 2.0,
            tax_deferred: 2.0,
            tax_free: 1.0,
        },
    );
    assert_readers_agree_with_the_projection(&plan, 30_000.0);
}

/// The same plan with a confirmed 10,000 bill at 62: every figure that reads the
/// working years counts it, once, until it is paid.
#[test]
fn readers_of_the_working_years_count_a_confirmed_bill() {
    let mut plan = flat_plan(60, 65, 70);
    plan.investment.monthly_contribution = 500.0;
    plan.expenses.items.push(confirmed_bill(10_000.0, 62));

    let base = overview(&plan, 40_000.0);
    let line = need_line(&base);
    // The bill is in what a year needs while it is still ahead, and gone after.
    for (age, needed) in [
        (60, 52_000.0),
        (61, 58_000.0),
        (62, 64_000.0),
        (63, 60_000.0),
        (64, 66_000.0),
        (65, 72_000.0),
    ] {
        let at = line.iter().find(|(line_age, _)| *line_age == age).unwrap();
        assert_money(at.1, needed, &format!("needed at {age}"));
    }
    assert_money(base.coast_amount_today, 82_000.0, "coast");
    // 40,000 and 30,000 of saving less the bill is 60,000 at 65: 12,000 short.
    assert_money(base.portfolio_at_goal_age, 60_000.0, "held at 65");
    assert_money(
        base.required_additional_monthly_contribution,
        200.0,
        "extra saving",
    );
    assert_eq!(base.suggested_goal_age_if_unchanged, Some(66));
    assert_readers_agree_with_the_projection(&plan, 40_000.0);

    // A quote for retiring at an age after the bill does not charge it again, and one
    // for an age before it does, once.
    assert_money(
        compute_required_capital(&plan, 63).unwrap(),
        96_000.0,
        "quote at 63",
    );
    assert_money(
        compute_required_capital(&plan, 62).unwrap(),
        118_000.0,
        "quote at 62",
    );

    // The bill is paid from taxable money, so the mix at 65 depends on how much was
    // saved. Each trial is judged on the mix it would hold.
    plan.tax = tax(
        0.0,
        0.4,
        TaxBucketBalances {
            taxable: 1.0,
            tax_deferred: 1.0,
            tax_free: 0.0,
        },
    );
    assert_readers_agree_with_the_projection(&plan, 40_000.0);

    // With a receipt as well, and both following prices.
    plan.investment.inflation_rate = 0.03;
    plan.investment.pre_retirement_annual_return = 0.04;
    plan.expenses.items[1].inflation_rate = None;
    plan.income_streams = vec![confirmed_receipt("sale", 4_000.0, 61)];
    assert_readers_agree_with_the_projection(&plan, 40_000.0);
}

/// A 60,000 bill at 61 that two years of saving cannot pay, and a 100,000 receipt at
/// 63 that more than makes up for it. The goal age is funded and every retirement
/// year is paid, and the plan is still reported as having missed the bill.
#[test]
fn a_missed_saving_year_bill_is_reported_apart_from_retirement() {
    let mut plan = flat_plan(60, 65, 70);
    plan.investment.monthly_contribution = 500.0;
    plan.expenses.items.push(confirmed_bill(60_000.0, 61));
    plan.income_streams = vec![confirmed_receipt("sale", 100_000.0, 63)];

    for mode in BOTH_MODES {
        let overview = compute_retirement_overview_with_mode(&plan, 0.0, mode, AS_OF);
        assert_eq!(overview.saving_shortfall_age, Some(61), "{mode:?}");
        // Retirement itself is paid in full, and reported so.
        assert!(overview.funded_at_goal_age, "{mode:?}");
        assert_eq!(overview.spending_shortfall_age, None, "{mode:?}");
        assert_eq!(overview.failure_age, None, "{mode:?}");
        assert_eq!(overview.funded_through_age, Some(70), "{mode:?}");
        assert_eq!(overview.retirement_start_age, Some(65), "{mode:?}");
        // The plan as a whole is not on track.
        assert_eq!(overview.success_status, "shortfall", "{mode:?}");
        assert_eq!(overview.status, "at_risk", "{mode:?}");
        // The row says what was planned, paid and left unpaid.
        let row = overview
            .trajectory
            .iter()
            .find(|point| point.age == 61)
            .unwrap();
        assert_eq!(row.phase, "accumulation");
        assert_eq!(row.planned_expenses, Some(60_000.0));
        assert_money(row.funded_expenses.unwrap(), 12_000.0, "paid at 61");
        assert_money(row.annual_shortfall.unwrap(), 48_000.0, "unpaid at 61");

        // What it would take to pay the bill: 30,000 a year, 2,000 a month more.
        assert_money(
            overview.required_additional_monthly_contribution,
            2_000.0,
            "extra saving",
        );
        let mut saving_more = plan.clone();
        saving_more.investment.monthly_contribution += 2_000.01;
        let fixed = compute_retirement_overview_with_mode(&saving_more, 0.0, mode, AS_OF);
        assert_eq!(fixed.saving_shortfall_age, None, "{mode:?}");
        assert!(matches!(
            fixed.success_status.as_str(),
            "on_track" | "overfunded"
        ));

        // Scenarios and stresses carry the same miss.
        for scenario in run_scenario_analysis_with_mode(&plan, 0.0, mode, AS_OF) {
            assert_eq!(
                scenario.saving_shortfall_age,
                Some(61),
                "{}",
                scenario.label
            );
            assert!(!scenario.success, "{}", scenario.label);
        }
        for stress in run_stress_tests_with_mode(&plan, 0.0, mode, AS_OF) {
            assert_eq!(
                stress.baseline.saving_shortfall_age,
                Some(61),
                "{:?}",
                stress.id
            );
            assert!(
                stress.stressed.saving_shortfall_age.is_some(),
                "{:?}",
                stress.id
            );
            assert_eq!(stress.severity, StressSeverity::High, "{:?}", stress.id);
        }
        // So does the plan's own cell on each decision map.
        for map in [
            DecisionSensitivityMap::ContributionReturn,
            DecisionSensitivityMap::RetirementAgeSpending,
        ] {
            let matrix = run_decision_sensitivity_matrix_with_mode(&plan, 0.0, mode, map, AS_OF);
            let cell = &matrix.cells[matrix.baseline_row.unwrap()][matrix.baseline_column.unwrap()];
            assert_eq!(cell.saving_shortfall_age, Some(61), "{mode:?} {map:?}");
        }
        // No simulated path that missed it counts as a success.
        assert_eq!(simulate(&plan, 0.0, mode).success_rate, 0.0, "{mode:?}");
    }

    // An old client's result, without the field, still reads.
    let mut json = serde_json::to_value(overview(&plan, 100_000.0)).unwrap();
    assert!(json.get("savingShortfallAge").is_none());
    json.as_object_mut().unwrap().remove("savingShortfallAge");
    let read: RetirementOverview = serde_json::from_value(json).unwrap();
    assert_eq!(read.saving_shortfall_age, None);
}

/// Saving 12,000 a year from nothing, with a 60,000 bill at 61 and 12,000 a year to
/// pay from 65 to 75. Two years of saving hold 24,000 when the bill comes, so 36,000
/// of it goes unpaid whatever age retirement starts at. No later age is suggested:
/// working longer does not pay a bill already missed.
#[test]
fn no_later_age_is_suggested_past_a_bill_it_cannot_pay() {
    let mut plan = flat_plan(60, 65, 75);
    plan.investment.monthly_contribution = 1_000.0;
    plan.expenses.items.push(confirmed_bill(60_000.0, 61));

    for mode in BOTH_MODES {
        let overview = compute_retirement_overview_with_mode(&plan, 0.0, mode, AS_OF);
        assert_eq!(overview.saving_shortfall_age, Some(61), "{mode:?}");
        assert!(!overview.funded_at_goal_age, "{mode:?}");
        assert_eq!(overview.suggested_goal_age_if_unchanged, None, "{mode:?}");
        // The age the projection itself retires at is still reported.
        if matches!(mode, RetirementTimingMode::Fire) {
            assert_eq!(overview.retirement_start_age, overview.fi_age, "{mode:?}");
            assert!(overview.fi_age.is_some_and(|age| age > 65), "{mode:?}");
        }

        // A bill the saving does pay leaves a later age to suggest, and retiring
        // then is funded with nothing missed on the way.
        let mut payable = plan.clone();
        payable.expenses.items[1] = confirmed_bill(20_000.0, 61);
        let overview = compute_retirement_overview_with_mode(&payable, 0.0, mode, AS_OF);
        assert_eq!(overview.saving_shortfall_age, None, "{mode:?}");
        let suggested = overview.suggested_goal_age_if_unchanged.or(overview.fi_age);
        let suggested = suggested.expect("an age the plan can retire at");
        assert!(suggested > 65, "{mode:?}");
        let mut later = payable.clone();
        later.personal.target_retirement_age = suggested;
        let later = compute_retirement_overview_with_mode(&later, 0.0, mode, AS_OF);
        assert!(later.funded_at_goal_age, "{mode:?}");
        assert_eq!(later.saving_shortfall_age, None, "{mode:?}");
    }
}

/// Saving 500 a month from nothing gets to independence five years after 65, which is
/// off track. A 60,000 bill at 61 that it cannot pay does not make that plan healthier.
/// The same bill on a plan that is otherwise on time puts it at risk.
#[test]
fn an_unpaid_bill_never_improves_a_plans_health() {
    let fire = RetirementTimingMode::Fire;
    let mut late = flat_plan(60, 65, 75);
    late.investment.monthly_contribution = 500.0;
    let before = compute_retirement_overview_with_mode(&late, 0.0, fire, AS_OF);
    assert_eq!(before.status, "off_track");
    late.expenses.items.push(confirmed_bill(60_000.0, 61));
    let after = compute_retirement_overview_with_mode(&late, 0.0, fire, AS_OF);
    assert_eq!(after.saving_shortfall_age, Some(61));
    assert_eq!(after.status, "off_track");

    let mut on_time = flat_plan(60, 65, 75);
    on_time.income_streams = vec![income("pension", 65, None, 1_000.0)];
    let before = compute_retirement_overview_with_mode(&on_time, 0.0, fire, AS_OF);
    assert!(matches!(before.status.as_str(), "on_track" | "achieved"));
    on_time.expenses.items.push(confirmed_bill(60_000.0, 61));
    let after = compute_retirement_overview_with_mode(&on_time, 0.0, fire, AS_OF);
    assert_eq!(after.saving_shortfall_age, Some(61));
    assert_eq!(after.status, "at_risk");
}

/// A pension pays the spending, so retirement needs nothing, and a 100 billion bill
/// falls due this year. The extra saving is searched from a small first amount, and
/// has to get as far as the bill: 100 billion over twelve months.
#[test]
fn extra_saving_reaches_a_bill_far_above_what_retirement_needs() {
    let mut plan = flat_plan(60, 65, 70);
    plan.income_streams = vec![income("pension", 60, None, 1_000.0)];
    plan.expenses.items.push(confirmed_bill(100e9, 60));

    for mode in BOTH_MODES {
        let overview = compute_retirement_overview_with_mode(&plan, 0.0, mode, AS_OF);
        assert_eq!(overview.saving_shortfall_age, Some(60), "{mode:?}");
        let extra = overview.required_additional_monthly_contribution;
        assert!((extra - 100e9 / 12.0).abs() < 1.0, "{mode:?} {extra}");

        let mut saving_more = plan.clone();
        saving_more.investment.monthly_contribution += extra;
        let fixed = compute_retirement_overview_with_mode(&saving_more, 0.0, mode, AS_OF);
        assert_eq!(fixed.saving_shortfall_age, None, "{mode:?}");
    }
}

/// 10,000 held and a 10,000 roof at 61; a pension pays the spending from 65 with room
/// to spare. Spending 10% more is about spending that repeats: the roof stays 10,000
/// and is still paid, so the stress has nothing to report.
#[test]
fn spending_more_leaves_a_one_time_bill_as_entered() {
    let mut plan = flat_plan(60, 65, 70);
    plan.income_streams = vec![income("pension", 65, None, 2_000.0)];
    plan.expenses.items.push(confirmed_bill(10_000.0, 61));

    for mode in BOTH_MODES {
        let stress = run_stress_tests_with_mode(&plan, 10_000.0, mode, AS_OF)
            .into_iter()
            .find(|stress| stress.id == StressTestId::SpendingShock)
            .unwrap();
        assert_eq!(stress.baseline.saving_shortfall_age, None, "{mode:?}");
        assert_eq!(stress.stressed.saving_shortfall_age, None, "{mode:?}");
        assert!(stress.stressed.funded_at_goal_age, "{mode:?}");
    }
}

/// With nothing random in a plan, every simulated path is the projection: the same
/// opening balances, the same retirement age and the same first unpaid year.
///
/// One working year saving 12,000, then two 12,000 bills. Starting with nothing, the
/// 12,000 saved pays the first bill only. Starting with 6,000 pays half the second.
/// Starting with 12,000 pays both.
///
/// A plan that waits to be funded needs 24,000 at 65 or 12,000 at 66. It has 12,000,
/// 18,000 or 24,000 at 65, so only the last retires then; the others have 24,000 and
/// 30,000 at 66, retire with one bill left, and pay it.
#[test]
fn a_simulated_path_with_nothing_random_is_the_projection() {
    let mut plan = flat_plan(64, 65, 66);
    plan.investment.monthly_contribution = 1_000.0;

    for (opening, first_unpaid_on_time, funded_at) in [
        (0.0, Some(66), 66),
        (6_000.0, Some(66), 66),
        (12_000.0, None, 65),
    ] {
        for mode in BOTH_MODES {
            let projection = project_retirement_with_mode(&plan, opening, mode, AS_OF);
            let rows = &projection.year_by_year;
            let first_unpaid = rows
                .iter()
                .find(|row| row.annual_shortfall.is_some_and(is_material_shortfall))
                .map(|row| row.age);
            match mode {
                RetirementTimingMode::Traditional => {
                    assert_eq!(projection.retirement_start_age, Some(65));
                    assert_eq!(first_unpaid, first_unpaid_on_time, "{opening}");
                    // Retiring on time ends the wait: only 24,000 at 65 was funded.
                    assert_eq!(projection.fire_age, (funded_at == 65).then_some(65));
                }
                RetirementTimingMode::Fire => {
                    assert_eq!(projection.retirement_start_age, Some(funded_at));
                    assert_eq!(first_unpaid, None, "{opening}");
                    assert_eq!(projection.fire_age, Some(funded_at), "{opening}");
                }
            }

            let paths = simulate_paths(&plan, opening, 8, mode, 7);
            assert_eq!(paths.len(), 8);
            for path in &paths {
                let case = format!("{opening} {mode:?}");
                assert_eq!(path.retired_at, projection.retirement_start_age, "{case}");
                assert_eq!(path.first_unpaid_age, first_unpaid, "{case}");
                assert_eq!(path.first_funded_age, projection.fire_age, "{case}");
                assert_eq!(path.openings.len(), rows.len(), "{case}");
                for (opening_balance, row) in path.openings.iter().zip(rows) {
                    assert_eq!(
                        opening_balance.to_bits(),
                        row.portfolio_value.to_bits(),
                        "{case}"
                    );
                }
                assert_eq!(
                    path.close.to_bits(),
                    rows.last().unwrap().portfolio_end_value.to_bits(),
                    "{case}"
                );
            }
        }
    }
}

/// A projection works out what retiring would need at each saving age as it goes,
/// while a fund is being drawn down. Having those answers already changes nothing, and
/// each is the answer for the opening the projection had at that age. A seeded
/// simulation repeats, and the crash path with no crash is the projection's retirement
/// years.
#[test]
fn calculations_do_not_disturb_each_other() {
    let mut plan = audit_plan();
    plan.personal.current_age = 55;
    plan.investment.monthly_contribution = 1_500.0;
    plan.investment.annual_volatility = 0.12;
    plan.tax = tax(
        0.15,
        0.3,
        TaxBucketBalances {
            taxable: 7_000.50,
            tax_deferred: 8_000.06,
            tax_free: 12_072.83,
        },
    );
    plan.income_streams = vec![serde_json::from_value(serde_json::json!({
        "id": "fund",
        "label": "Fund",
        "streamType": "dc",
        "startAge": 60,
        "adjustForInflation": true,
        "currentValue": 80_000.0,
        "monthlyContribution": 200.0,
        "payoutRate": 0.08,
        "payoutMode": "drawdown"
    }))
    .unwrap()];
    let mode = RetirementTimingMode::Traditional;

    let mut targets = RequiredCapitalCache::new();
    let before = project_retirement_with_mode_cached(&plan, 400_000.0, mode, &mut targets, AS_OF);
    // One for each age from 55 to 65, each worked out between two years of the plan.
    assert_eq!(targets.len(), 11);
    let after = project_retirement_with_mode_cached(&plan, 400_000.0, mode, &mut targets, AS_OF);
    assert_eq!(format!("{before:?}"), format!("{after:?}"));
    // Saving keeps the plan's mix, so each is the plan-and-age amount to the cent.
    for (age, target) in &targets {
        assert_money(
            target.unwrap(),
            compute_required_capital(&plan, *age).unwrap(),
            &format!("needed at {age}"),
        );
    }
    assert_eq!(before.income_stream_exhaustion.len(), 1);

    let first = run_monte_carlo_with_mode_and_seed(&plan, 400_000.0, 64, mode, Some(7));
    let second = run_monte_carlo_with_mode_and_seed(&plan, 400_000.0, 64, mode, Some(7));
    assert_eq!(format!("{first:?}"), format!("{second:?}"));

    // From the opening the projection retires on: its balances by tax bucket and
    // its fund, part drawn.
    let (replayed, opening) = project_to_retirement_opening(
        &plan,
        400_000.0,
        mode,
        &mut RequiredCapitalCache::new(),
        AS_OF,
    );
    assert_eq!(format!("{before:?}"), format!("{replayed:?}"));
    let steady = &crash_scenarios(&plan, &opening.unwrap())[0];
    let retirement_years: Vec<&YearlySnapshot> = before
        .year_by_year
        .iter()
        .filter(|row| row.age >= 65)
        .collect();
    assert_eq!(steady.portfolio_path.len(), retirement_years.len());
    for (opening, row) in steady.portfolio_path.iter().zip(&retirement_years) {
        assert_eq!(
            opening.to_bits(),
            row.portfolio_value.to_bits(),
            "{}",
            row.age
        );
    }
    assert_eq!(
        steady.final_value.to_bits(),
        retirement_years
            .last()
            .unwrap()
            .portfolio_end_value
            .to_bits()
    );
}

// ─── 4.1 What each stream paid, year by year ─────────────────────────────────

fn paid(projection: &FireProjection, age: u32) -> Vec<(&str, f64)> {
    year(projection, age)
        .income_by_stream
        .iter()
        .map(|payment| (payment.stream_id.as_str(), payment.amount))
        .collect()
}

/// B1's plan, a job until 65 and a pension from 67. Each year names the stream that
/// paid and its amount; 65 and 66, with neither, name nothing.
#[test]
fn each_year_lists_what_each_stream_paid() {
    let mut plan = flat_plan(60, 60, 68);
    plan.income_streams = vec![
        income("job", 60, Some(65), 1_000.0),
        income("pension", 67, None, 1_000.0),
    ];
    let projection =
        project_retirement_with_mode(&plan, 0.0, RetirementTimingMode::Traditional, AS_OF);
    for age in 60..=68 {
        let expected = match age {
            60..=64 => vec![("job", 12_000.0)],
            67.. => vec![("pension", 12_000.0)],
            _ => vec![],
        };
        assert_eq!(paid(&projection, age), expected, "at {age}");
    }
}

/// A fund of 30,000 in drawdown pays 12,000 a year from 65: twice in full, then the
/// 6,000 it has left, then nothing. The pension beside it pays in full every year, and
/// a one-time 5,000 lands at 66. Every year's list adds up to the year's income.
#[test]
fn a_fund_running_out_is_listed_at_what_it_still_paid() {
    let mut plan = flat_plan(65, 65, 69);
    plan.income_streams = vec![
        serde_json::from_value(serde_json::json!({
            "id": "fund", "label": "Fund", "streamType": "dc", "startAge": 65,
            "adjustForInflation": false, "currentValue": 30_000.0, "monthlyContribution": 0.0,
            "accumulationReturn": 0.0, "payoutRate": 0.4, "payoutMode": "drawdown",
            "postPayoutReturn": 0.0
        }))
        .unwrap(),
        income("pension", 65, None, 500.0),
        income("gift", 66, Some(67), 5_000.0 / 12.0),
    ];
    let projection =
        project_retirement_with_mode(&plan, 0.0, RetirementTimingMode::Traditional, AS_OF);
    let fund = [12_000.0, 12_000.0, 6_000.0, 0.0, 0.0];
    for (age, fund_paid) in (65..=69).zip(fund) {
        let mut expected = vec![("fund", fund_paid), ("pension", 6_000.0)];
        if age == 66 {
            expected.push(("gift", 5_000.0));
        }
        let listed = paid(&projection, age);
        assert_eq!(listed.len(), expected.len(), "at {age}");
        for ((id, amount), (expected_id, expected_amount)) in listed.iter().zip(&expected) {
            assert_eq!(id, expected_id, "at {age}");
            assert_money(*amount, *expected_amount, &format!("{id} at {age}"));
        }
        let total: f64 = listed.iter().map(|(_, amount)| amount).sum();
        assert_eq!(total, year(&projection, age).annual_income, "at {age}");
    }
}

/// A plan waiting to be funded, with nothing saved and a pension from 62. The years
/// it is still saving count no income, as before, and each still names what the
/// pension pays that year: it is what retiring then would bring. A confirmed receipt
/// at 61 is both named and counted.
#[test]
fn a_saving_year_names_income_it_does_not_count() {
    let mut plan = flat_plan(60, 60, 64);
    plan.expenses.items = vec![spending(2_000.0, None, None)];
    plan.income_streams = vec![
        income("pension", 62, None, 1_000.0),
        confirmed_receipt("sale", 3_000.0, 61),
    ];
    let projection = project_retirement_with_mode(&plan, 0.0, RetirementTimingMode::Fire, AS_OF);
    assert_eq!(projection.retirement_start_age, None);
    assert_eq!(paid(&projection, 60), vec![]);
    assert_eq!(paid(&projection, 61), vec![("sale", 3_000.0)]);
    assert_eq!(year(&projection, 61).annual_income, 3_000.0);
    for age in 62..=64 {
        assert_eq!(
            paid(&projection, age),
            vec![("pension", 12_000.0)],
            "at {age}"
        );
        assert_eq!(year(&projection, age).annual_income, 0.0, "at {age}");
    }
}

/// A fund paid as an annuity from 67, with 1,000 a month going in from 64. The plan
/// never gets to retire, so the fund is paid into until it starts: three years, 36,000,
/// and 5% of that a year from 67. A saving year names it though it counts none of it.
#[test]
fn a_fund_starting_while_still_saving_is_paid_into_until_it_starts() {
    let mut plan = flat_plan(64, 65, 69);
    plan.income_streams = vec![serde_json::from_value(serde_json::json!({
        "id": "fund", "label": "Fund", "streamType": "dc", "startAge": 67,
        "adjustForInflation": false, "currentValue": 0.0, "monthlyContribution": 1_000.0,
        "accumulationReturn": 0.0, "payoutRate": 0.05, "payoutMode": "annuity"
    }))
    .unwrap()];
    let projection = project_retirement_with_mode(&plan, 0.0, RetirementTimingMode::Fire, AS_OF);
    assert_eq!(projection.retirement_start_age, None);
    for age in 64..=66 {
        assert_eq!(paid(&projection, age), vec![], "at {age}");
    }
    for age in 67..=69 {
        let listed = paid(&projection, age);
        assert_eq!(listed.len(), 1, "at {age}");
        assert_money(listed[0].1, 1_800.0, &format!("fund at {age}"));
        assert_eq!(year(&projection, age).annual_income, 0.0, "at {age}");
    }
}

/// Two funds while still saving: one in drawdown from 62 and one paid as an annuity
/// from 65, with 1,000 a month going in from 60. The second is paid into until its
/// own start, five years and 60,000, so it is named at 5% of that: the first fund
/// opening earlier does not fix its figure.
#[test]
fn a_fund_opening_earlier_does_not_fix_a_later_funds_payout() {
    let mut plan = flat_plan(60, 60, 67);
    plan.expenses.items = vec![spending(20_000.0, None, None)];
    plan.income_streams = vec![
        serde_json::from_value(serde_json::json!({
            "id": "drawdown", "label": "Drawdown", "streamType": "dc", "startAge": 62,
            "adjustForInflation": false, "currentValue": 10_000.0, "monthlyContribution": 0.0,
            "accumulationReturn": 0.0, "payoutRate": 0.1, "payoutMode": "drawdown",
            "postPayoutReturn": 0.0
        }))
        .unwrap(),
        serde_json::from_value(serde_json::json!({
            "id": "annuity", "label": "Annuity", "streamType": "dc", "startAge": 65,
            "adjustForInflation": false, "currentValue": 0.0, "monthlyContribution": 1_000.0,
            "accumulationReturn": 0.0, "payoutRate": 0.05, "payoutMode": "annuity"
        }))
        .unwrap(),
    ];
    let projection = project_retirement_with_mode(&plan, 0.0, RetirementTimingMode::Fire, AS_OF);
    assert_eq!(projection.retirement_start_age, None);
    for age in 65..=67 {
        let listed = paid(&projection, age);
        assert_eq!(listed.len(), 2, "at {age}");
        assert_money(listed[0].1, 1_000.0, &format!("drawdown at {age}"));
        assert_money(listed[1].1, 3_000.0, &format!("annuity at {age}"));
    }
}

// ── 4.4 The recurring spending the goal age can pay for ──────────────────────

fn recurring_monthly(plan: &RetirementPlan) -> f64 {
    plan.expenses
        .items
        .iter()
        .filter(|item| !item.is_single_year())
        .map(|item| item.monthly_amount)
        .sum()
}

/// The plan with its recurring spending changed to `monthly` in all, as a proposal
/// does it. One-time bills are left alone.
fn spending_in_all(plan: &RetirementPlan, monthly: f64) -> RetirementPlan {
    let mut changed = plan.clone();
    changed
        .expenses
        .scale_recurring(monthly / recurring_monthly(plan));
    changed
}

/// The quote, checked by running the plan again: spending it gets there, a cent a
/// month more does not.
fn assert_spending_quote_replays(plan: &RetirementPlan, held: f64, mode: RetirementTimingMode) {
    let reaches = |monthly: f64| {
        let overview = compute_retirement_overview_with_mode(
            &spending_in_all(plan, monthly),
            held,
            mode,
            AS_OF,
        );
        overview.funded_at_goal_age && overview.saving_shortfall_age.is_none()
    };
    let quote = compute_retirement_overview_with_mode(plan, held, mode, AS_OF)
        .sustainable_monthly_spending
        .expect("a quote");
    assert!(reaches(quote), "{mode:?}: {quote} is not paid for");
    assert!(!reaches(quote + 0.01), "{mode:?}: {quote} is too low");
}

/// A8 without the saving. 12,000 held pays one of the two 12,000 years, so both years
/// can have half: 500 a month. Saving the 1,000 a month pays for all of it, and then
/// there is nothing to quote.
#[test]
fn a8_the_money_held_pays_for_half_the_spending() {
    let mut plan = flat_plan(64, 65, 66);
    for mode in BOTH_MODES {
        let overview = compute_retirement_overview_with_mode(&plan, 12_000.0, mode, AS_OF);
        assert_eq!(
            overview.sustainable_monthly_spending,
            Some(500.0),
            "{mode:?}"
        );
        assert_spending_quote_replays(&plan, 12_000.0, mode);
    }

    plan.investment.monthly_contribution = 1_000.0;
    for mode in BOTH_MODES {
        let overview = compute_retirement_overview_with_mode(&plan, 12_000.0, mode, AS_OF);
        assert!(overview.funded_at_goal_age, "{mode:?}");
        assert_eq!(overview.sustainable_monthly_spending, None, "{mode:?}");
    }
}

/// B4 with a quote. 100,000 held and no saving; a confirmed 10,000 bill at 62, a
/// 20,000 roof at 70 and 2,000 a month from 65 to 74. The two bills take 30,000 and
/// stay as entered, which leaves 70,000 for ten years: 7,000 a year, 583.33 a month.
#[test]
fn b4_one_time_bills_stay_fixed_when_recurring_spending_is_solved() {
    let mut plan = flat_plan(60, 65, 74);
    plan.expenses.items = vec![
        spending(2_000.0, None, None),
        confirmed_bill(10_000.0, 62),
        spending(20_000.0 / 12.0, Some(70), Some(71)),
    ];

    for mode in BOTH_MODES {
        let overview = compute_retirement_overview_with_mode(&plan, 100_000.0, mode, AS_OF);
        let quote = overview.sustainable_monthly_spending.expect("a quote");
        assert_money(quote, 583.33, "quote");
        assert_spending_quote_replays(&plan, 100_000.0, mode);

        let quoted = spending_in_all(&plan, quote);
        let traditional = RetirementTimingMode::Traditional;
        let replay = project_retirement_with_mode(&quoted, 100_000.0, traditional, AS_OF);
        assert_money(
            year(&replay, 62).planned_expenses.unwrap(),
            10_000.0,
            "bill at 62",
        );
        assert_money(
            year(&replay, 70).planned_expenses.unwrap(),
            20_000.0 + quote * 12.0,
            "roof year",
        );
        assert_eq!(unfunded_ages(&replay.year_by_year), (None, None));
    }
}

/// Where there is no amount to quote, and where saving has no say but spending does.
#[test]
fn a_spending_quote_is_given_only_where_one_exists() {
    for mode in BOTH_MODES {
        let quote = |plan: &RetirementPlan, held: f64| {
            compute_retirement_overview_with_mode(plan, held, mode, AS_OF)
                .sustainable_monthly_spending
        };

        // Nothing recurs: a 50,000 roof at 66 against 10,000 held has nothing to scale.
        let mut one_bill = flat_plan(60, 65, 70);
        one_bill.expenses.items = vec![spending(50_000.0 / 12.0, Some(66), Some(67))];
        assert_eq!(quote(&one_bill, 10_000.0), None, "{mode:?}");

        // A 60,000 bill at 61 that two years of saving cannot pay is missed even by a
        // plan that spends nothing in retirement.
        let mut missed = flat_plan(60, 65, 75);
        missed.investment.monthly_contribution = 1_000.0;
        missed.expenses.items.push(confirmed_bill(60_000.0, 61));
        assert_eq!(quote(&missed, 0.0), None, "{mode:?}");

        // Nothing held, nothing saved and no income: no spending at all is paid for,
        // so no amount is offered.
        assert_eq!(quote(&flat_plan(64, 65, 66), 0.0), None, "{mode:?}");

        // A pension that pays the spending needs nothing held.
        let mut pensioned = flat_plan(60, 65, 70);
        pensioned.income_streams = vec![income("pension", 65, None, 1_000.0)];
        let overview = compute_retirement_overview_with_mode(&pensioned, 0.0, mode, AS_OF);
        assert_eq!(overview.required_capital_at_goal_age, 0.0, "{mode:?}");
        assert_eq!(overview.sustainable_monthly_spending, None, "{mode:?}");

        // Already at the goal age: no working year to save in, and still half to spend.
        let retiring_now = flat_plan(65, 65, 66);
        let overview = compute_retirement_overview_with_mode(&retiring_now, 12_000.0, mode, AS_OF);
        assert_eq!(
            overview.required_additional_monthly_contribution, 0.0,
            "{mode:?}"
        );
        assert_eq!(
            overview.sustainable_monthly_spending,
            Some(500.0),
            "{mode:?}"
        );
    }
}

// ─── 4.6 · Two plans on the same market paths ────────────────────────────────

/// One path with every year written out, and the years it went through.
fn path_with_years(
    plan: &RetirementPlan,
    portfolio: f64,
    mode: RetirementTimingMode,
    years: &[(f64, f64)],
) -> (SimulatedPath, Vec<MarketPathYear>) {
    let mut draws = years.iter().copied();
    let mut rows = Vec::new();
    let path = simulate_path_years(
        plan,
        portfolio,
        mode,
        &payouts_by_age(plan),
        |_, _| draws.next().expect("a draw for every year"),
        |year| rows.push(year),
    );
    (path, rows)
}

/// B6: 100 held, retiring next year whatever happens, with one 100 bill that year.
fn b6_plan() -> RetirementPlan {
    let mut plan = flat_plan(64, 65, 65);
    plan.expenses.items = vec![spending(100.0 / 12.0, None, None)];
    plan
}

/// B6. Three paths, the year before retirement returning -20%, 0% and +20%. Two pay
/// the bill. They close with 0, 0 and 20, and the one gap is 20.
#[test]
fn b6_three_paths_two_pay_the_bill_and_one_is_20_short() {
    let plan = b6_plan();
    let mode = RetirementTimingMode::Traditional;
    let (paths, years): (Vec<_>, Vec<_>) = [-0.2, 0.0, 0.2]
        .iter()
        .map(|year_before| path_with_years(&plan, 100.0, mode, &[(*year_before, 0.0), (0.0, 0.0)]))
        .unzip();

    let closes: Vec<f64> = paths.iter().map(|path| path.close_today).collect();
    assert_eq!(closes, vec![0.0, 0.0, 20.0]);
    let risk = pair_market_paths(&paths, 65, &paths, 65);
    let summary = &risk.saved;
    assert_eq!(
        (summary.paths, summary.paid_in_full, summary.with_unpaid),
        (3, 2, 1)
    );
    assert_eq!(
        (summary.on_time, summary.delayed, summary.never_started),
        (3, 0, 0)
    );
    assert_eq!(summary.typical_first_unpaid_age, Some(65));
    assert_eq!(summary.typical_unpaid_years, Some(1));
    assert!((summary.typical_unpaid_today.unwrap() - 20.0).abs() < 1e-9);
    assert_eq!(summary.unpaid_path, Some(0));
    assert_eq!(summary.close_today.p50, 0.0);
    assert_eq!(summary.close_today.p90, 20.0);

    // The losing path, year by year: 100 becomes 80, the bill is 100, 20 goes unpaid.
    let lost = &years[0];
    assert_eq!(lost.len(), 2);
    assert_eq!((lost[0].age, lost[0].retired), (64, false));
    assert_eq!(
        (lost[0].opening_today, lost[0].annual_return),
        (100.0, -0.2)
    );
    assert!((lost[0].close_today - 80.0).abs() < 1e-9);
    assert_eq!((lost[1].age, lost[1].retired), (65, true));
    assert!((lost[1].opening_today - 80.0).abs() < 1e-9);
    assert!((lost[1].planned_spending_today - 100.0).abs() < 1e-9);
    assert!((lost[1].unpaid_today - 20.0).abs() < 1e-9);
    assert_eq!(lost[1].close_today, paths[0].close_today);

    // A plan set against itself differs on no path.
    assert_eq!((risk.gained, risk.lost), (0, 0));
    assert_eq!(risk.saved, risk.proposal);
}

/// A plan with markets that move, so paths differ: 30 years of saving, 30 of spending.
fn moving_plan() -> RetirementPlan {
    let mut plan = flat_plan(35, 65, 95);
    plan.expenses.items = vec![indexed_spending(48_000.0)];
    plan.investment.pre_retirement_annual_return = 0.06;
    plan.investment.retirement_annual_return = 0.04;
    plan.investment.annual_volatility = 0.15;
    plan.investment.inflation_rate = 0.02;
    plan.investment.monthly_contribution = 1_200.0;
    plan
}

/// Every plan meets the same markets. Path `k` draws the same returns and inflation
/// whatever the plan is called, however many paths run and on however many threads,
/// and the path a simulation counted is the one a replay shows.
#[test]
fn market_paths_are_the_same_for_every_plan_and_run() {
    let plan = moving_plan();
    let portfolio = 150_000.0;
    for mode in [
        RetirementTimingMode::Fire,
        RetirementTimingMode::Traditional,
    ] {
        let outcome = |path: &SimulatedPath| {
            (
                path.retired_at,
                path.first_unpaid(),
                path.unpaid_years,
                path.unpaid_today.to_bits(),
                path.close_today.to_bits(),
            )
        };
        let run = |plan: &RetirementPlan, n: u32| -> Vec<_> {
            simulate_paths(plan, portfolio, n, mode, MARKET_PATH_SEED)
                .iter()
                .map(outcome)
                .collect()
        };
        let base = run(&plan, 200);
        // The paths are not all alike, or the checks below would say nothing.
        assert!(base.iter().any(|path| path != &base[0]), "{mode:?}");

        // More paths: the first 200 are the same paths.
        assert_eq!(run(&plan, 500)[..200], base[..], "{mode:?}");
        // One thread.
        let single = rayon::ThreadPoolBuilder::new()
            .num_threads(1)
            .build()
            .unwrap()
            .install(|| run(&plan, 200));
        assert_eq!(single, base, "{mode:?}");
        // Another name on a row is the same plan.
        let mut renamed = plan.clone();
        renamed.expenses.items[0].label = Some("Everything".into());
        assert_eq!(run(&renamed, 200), base, "{mode:?}");

        // A different plan draws the same returns and inflation, year by year.
        let mut later = plan.clone();
        later.personal.target_retirement_age = 67;
        later.investment.monthly_contribution = 2_000.0;
        for path in [0, 7, 199] {
            let draws = |plan: &RetirementPlan| -> Vec<_> {
                replay_market_path(plan, portfolio, mode, path)
                    .iter()
                    // The return is the shock on that year's mean, which a later
                    // retirement moves. Inflation has one mean for both.
                    .map(|year| year.annual_inflation.to_bits())
                    .collect()
            };
            assert_eq!(draws(&plan), draws(&later), "{mode:?} {path}");

            // The replay is the path that was counted.
            let years = replay_market_path(&plan, portfolio, mode, path);
            let counted = &base[path as usize];
            let unpaid: f64 = years.iter().map(|year| year.unpaid_today).sum();
            assert_eq!(
                years.iter().find(|year| year.retired).map(|year| year.age),
                counted.0
            );
            assert_eq!(unpaid.to_bits(), counted.3, "{mode:?} {path}");
            assert_eq!(
                years.last().unwrap().close_today.to_bits(),
                counted.4,
                "{mode:?} {path}"
            );
        }

        // The paired run's saved side is the simulation's own answer, and a plan set
        // against itself differs on no path.
        let risk = compare_market_paths(&plan, &plan, portfolio, 200, mode);
        let alone = run_monte_carlo_with_mode_and_seed(&plan, portfolio, 200, mode, None);
        assert_eq!(
            risk.saved.paid_in_full as f64 / 200.0,
            alone.success_rate,
            "{mode:?}"
        );
        assert_eq!((risk.gained, risk.lost), (0, 0), "{mode:?}");
        assert_eq!(risk.saved, risk.proposal, "{mode:?}");
        assert_eq!(
            risk.saved.on_time + risk.saved.delayed + risk.saved.never_started,
            200,
            "{mode:?}"
        );

        // Saving more and retiring later, on the same markets. Every path that
        // changes sides is counted once.
        let risk = compare_market_paths(&plan, &later, portfolio, 200, mode);
        assert!(risk.gained > 0, "{mode:?}");
        assert_eq!(
            risk.proposal.paid_in_full + risk.lost,
            risk.saved.paid_in_full + risk.gained,
            "{mode:?}"
        );
        // Retiring at a set age, more money on the same markets loses no path. A plan
        // that retires once funded can lose some: the extra saving lets a path start
        // sooner than it otherwise would, on markets that then turn.
        if matches!(mode, RetirementTimingMode::Traditional) {
            assert_eq!(risk.lost, 0);
        }
    }
}

/// Each path is brought back to today's money at its own prices before the paths are
/// ranked. Two paths close with the same 100: where prices doubled it is worth 50.
#[test]
fn a_close_is_ranked_in_its_own_paths_money() {
    let mut plan = flat_plan(64, 65, 65);
    plan.expenses.items = vec![];
    let mode = RetirementTimingMode::Traditional;
    let (steady, _) = path_with_years(&plan, 100.0, mode, &[(0.0, 0.0), (0.0, 0.0)]);
    let (dearer, _) = path_with_years(&plan, 100.0, mode, &[(0.0, 1.0), (0.0, 0.0)]);
    assert_eq!((steady.close, dearer.close), (100.0, 100.0));
    assert_eq!((steady.close_today, dearer.close_today), (100.0, 50.0));
    let paths = [steady, dearer];
    let summary = pair_market_paths(&paths, 65, &paths, 65).saved;
    assert_eq!(summary.close_today.p10, 50.0);
    assert_eq!(summary.close_today.p90, 100.0);
}

/// What is left after a year has been through that year's prices. 100 that earns 10%
/// in a year when prices rise 10% is worth the same 100, as it would be as the next
/// year's opening.
#[test]
fn a_close_counts_its_own_years_inflation() {
    let mut plan = flat_plan(64, 65, 65);
    plan.expenses.items = vec![];
    let mode = RetirementTimingMode::Traditional;
    let (path, years) = path_with_years(&plan, 100.0, mode, &[(0.10, 0.10), (0.10, 0.10)]);
    assert!((path.close - 121.0).abs() < 1e-9);
    assert!((path.close_today - 100.0).abs() < 1e-9);
    // A year closes on what the next one opens with.
    assert!((years[0].close_today - years[1].opening_today).abs() < 1e-9);
}

/// The typical short path's figures are that path's own, so opening it shows them.
/// Spending lines that move apart leave gaps of different shapes: here the path with
/// the middle amount is not the one with the middle number of short years.
#[test]
fn the_typical_short_path_is_one_path() {
    let mut plan = moving_plan();
    plan.expenses.items = vec![
        ExpenseBucket {
            inflation_rate: Some(0.035),
            ..spending(3_000.0, None, None)
        },
        spending(1_500.0, None, Some(75)),
    ];
    let portfolio = 150_000.0;
    for mode in [
        RetirementTimingMode::Fire,
        RetirementTimingMode::Traditional,
    ] {
        let paths = simulate_paths(&plan, portfolio, 500, mode, MARKET_PATH_SEED);
        let summary = pair_market_paths(&paths, 65, &paths, 65).saved;
        let typical = summary.unpaid_path.expect("some paths run short");
        let years = replay_market_path(&plan, portfolio, mode, typical);
        let short: Vec<_> = years
            .iter()
            .filter(|year| year.unpaid_today > 0.0)
            .collect();
        assert_eq!(
            summary.typical_first_unpaid_age,
            short.first().map(|year| year.age),
            "{mode:?}"
        );
        assert_eq!(
            summary.typical_unpaid_years,
            Some(short.len() as u32),
            "{mode:?}"
        );
        assert_eq!(
            summary.typical_unpaid_today.map(f64::to_bits),
            Some(
                short
                    .iter()
                    .map(|year| year.unpaid_today)
                    .sum::<f64>()
                    .to_bits()
            ),
            "{mode:?}"
        );
    }
}

// ─── Calendar years ──────────────────────────────────────────────────────────

fn day(year: i32, month: u32, day: u32) -> chrono::NaiveDate {
    chrono::NaiveDate::from_ymd_opt(year, month, day).unwrap()
}

/// Born June 1981, saving 6,500 a month towards retiring at 50 on 7,500 a month.
fn dated_saver(as_of: chrono::NaiveDate) -> RetirementPlan {
    let mut plan = flat_plan(45, 50, 90);
    plan.personal.birth_year_month = Some("1981-06".into());
    plan.expenses.items = vec![spending(7_500.0, None, None)];
    plan.investment.pre_retirement_annual_return = 0.052;
    plan.investment.retirement_annual_return = 0.028;
    plan.investment.monthly_contribution = 6_500.0;
    normalize_retirement_plan_ages(&mut plan, as_of);
    plan
}

/// What the plan holds as retirement starts, and the calendar year it starts in.
fn retirement_opening_on(as_of: chrono::NaiveDate) -> (u32, f64) {
    let projection = project_retirement_with_mode(
        &dated_saver(as_of),
        843_000.0,
        RetirementTimingMode::Traditional,
        as_of,
    );
    let start = year(&projection, 50);
    (start.year, start.portfolio_value)
}

/// The same person with the same money is planned alike on the day before a birthday
/// month and on its first day, and on 31 December and 1 January: a day changes the
/// plan by a day's saving, never by a year's. Retirement at 50 is 2031 on every date.
#[test]
fn a_birthday_or_a_new_year_does_not_move_the_plan_by_a_year() {
    for as_of in [
        day(2026, 12, 26),
        day(2027, 1, 1),
        day(2027, 5, 31),
        day(2027, 6, 1),
        day(2027, 12, 31),
        day(2028, 1, 1),
    ] {
        assert_eq!(retirement_opening_on(as_of).0, 2031, "{as_of}");
    }

    // A year of this saving is about 80,000. A day is about 200 of saving and as much
    // again of return on what is held.
    for (before, after) in [
        (day(2027, 5, 31), day(2027, 6, 1)),
        (day(2027, 12, 31), day(2028, 1, 1)),
    ] {
        let (_, held_before) = retirement_opening_on(before);
        let (_, held_after) = retirement_opening_on(after);
        let moved = (held_before - held_after).abs();
        assert!(moved < 1_000.0, "{before} to {after}: moved {moved}");
    }
}

/// On 27 December five days of the year are left. A repeating amount is paid for those
/// days. A one-time amount dated this year is paid whole.
#[test]
fn a_one_time_amount_is_paid_whole_in_what_is_left_of_the_year() {
    let as_of = day(2026, 12, 27);
    let left = 5.0 / 365.0;

    // Already retired: 1,000 a month, a 50,000 bill and a 24,000 receipt this year.
    let mut retired = flat_plan(65, 65, 70);
    retired.personal.birth_year_month = Some("1961-06".into());
    retired.expenses.items = vec![
        spending(1_000.0, None, None),
        spending(50_000.0 / 12.0, Some(65), Some(66)),
    ];
    retired.income_streams = vec![income("gift", 65, Some(66), 2_000.0)];
    normalize_retirement_plan_ages(&mut retired, as_of);
    let projection = project_retirement_with_mode(
        &retired,
        100_000.0,
        RetirementTimingMode::Traditional,
        as_of,
    );
    let row = year(&projection, 65);
    assert_money(row.year_fraction, left, "share of the year");
    assert_money(
        row.planned_expenses.unwrap(),
        50_000.0 + 12_000.0 * left,
        "spending",
    );
    assert_money(row.annual_income, 24_000.0, "income");
    // The receipt pays 24,000 of it and the portfolio the rest.
    assert_money(
        row.portfolio_end_value,
        100_000.0 - (50_000.0 + 12_000.0 * left - 24_000.0),
        "close",
    );
    // Next year is whole again.
    assert_money(
        year(&projection, 66).planned_expenses.unwrap(),
        12_000.0,
        "next year",
    );

    // Still saving: a confirmed 6,000 bill dated this year is paid whole too.
    let mut saving = flat_plan(45, 50, 60);
    saving.personal.birth_year_month = Some("1981-06".into());
    saving.expenses.items.push(confirmed_bill(6_000.0, 45));
    normalize_retirement_plan_ages(&mut saving, as_of);
    let projection =
        project_retirement_with_mode(&saving, 100_000.0, RetirementTimingMode::Traditional, as_of);
    let row = year(&projection, 45);
    assert_money(row.planned_expenses.unwrap(), 6_000.0, "saving-year bill");
    assert_money(row.portfolio_end_value, 94_000.0, "saving-year close");
}

/// A crash scenario's return is an event, so a year with five days left takes it
/// whole. An ordinary return is earned for the five days only.
#[test]
fn a_crash_is_taken_whole_in_what_is_left_of_the_year() {
    let as_of = day(2026, 12, 27);
    let left = 5.0 / 365.0;
    let mut plan = flat_plan(65, 65, 70);
    plan.personal.birth_year_month = Some("1961-06".into());
    normalize_retirement_plan_ages(&mut plan, as_of);
    let no_payouts = HashMap::new();
    let close_after = |taken_whole: bool| {
        let mut timeline = Timeline::from_today(&plan, 100_000.0);
        timeline.retire();
        timeline
            .step(
                YearDraw {
                    annual_return: -0.30,
                    cumulative_inflation: None,
                    taken_whole,
                },
                Some(&no_payouts),
            )
            .close
    };
    let spent = 12_000.0 * left;
    assert_money(close_after(true), 70_000.0 - spent, "crash");
    assert_money(
        close_after(false),
        100_000.0 * 0.70_f64.powf(left) - spent,
        "ordinary return",
    );
}
