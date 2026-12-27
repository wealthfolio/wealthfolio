use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::engine::{
    annual_expenses_at_year, bounded_inflation_factor, opening_funds_retirement,
    opening_reaches_funded_retirement, payouts_by_age, plan_accumulation_return,
    plan_income_by_stream_at_retirement, plan_retirement_return,
    project_retirement_with_mode_cached, required_capital_for, required_capital_to_reach,
    save_a_year, RequiredCapitalCache,
};
use super::model::{
    RetirementPlan, RetirementStartReason, RetirementTimingMode, TaxBucketBalances,
};
use super::timeline::Timeline;
use super::withdrawal::compute_gross_withdrawal;

// ─── Output types ────────────────────────────────────────────────────────────

/// What one income stream paid in one year, in that year's money.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamPayment {
    pub stream_id: String,
    pub amount: f64,
}

fn whole_year() -> f64 {
    1.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct YearlySnapshot {
    pub age: u32,
    pub year: u32,
    /// The share of the calendar year this row covers. Only the first row, the rest of
    /// the current year, covers less than all of it; its flows are for that part.
    #[serde(default = "whole_year")]
    pub year_fraction: f64,
    pub phase: String,
    pub portfolio_value: f64,
    pub portfolio_end_value: f64,
    pub annual_contribution: f64,
    pub annual_withdrawal: f64,
    pub annual_income: f64,
    pub net_withdrawal_from_portfolio: f64,
    pub pension_assets: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub annual_taxes: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gross_withdrawal: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub planned_expenses: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub funded_expenses: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub annual_shortfall: Option<f64>,
    /// What each stream paying this year pays, in plan order. In retirement it adds
    /// up to `annual_income`. Before retirement the plan counts only the funds in
    /// drawdown and the confirmed receipts among these; the rest is income that
    /// retiring this year would bring.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub income_by_stream: Vec<StreamPayment>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FireProjection {
    /// Age when portfolio first reached the FIRE target. None if target was never reached.
    pub fire_age: Option<u32>,
    pub fire_year: Option<u32>,
    /// Age when retirement withdrawals actually begin under the selected timing mode.
    pub retirement_start_age: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retirement_start_reason: Option<RetirementStartReason>,
    pub portfolio_at_fire: f64,
    /// True when retirement withdrawal phase started with portfolio >= required capital.
    pub funded_at_retirement: bool,
    pub year_by_year: Vec<YearlySnapshot>,
    /// Drawdown funds that empty before the horizon, earliest first. Always empty
    /// for a plan whose funds all annuitise, which is every plan by default.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub income_stream_exhaustion: Vec<IncomeStreamExhaustion>,
}

/// A fund drawn down faster than it grows, and the age its balance reaches zero.
/// Income from the stream stops after that age.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct IncomeStreamExhaustion {
    pub stream_id: String,
    pub label: String,
    pub exhausted_age: u32,
}

/// Type alias for clarity; `FireProjection` is the canonical name for backward compatibility.
pub type RetirementProjection = FireProjection;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PercentilePaths {
    pub p10: Vec<f64>,
    pub p25: Vec<f64>,
    pub p50: Vec<f64>,
    pub p75: Vec<f64>,
    pub p90: Vec<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FinalPortfolioPercentiles {
    pub p10: f64,
    pub p25: f64,
    pub p50: f64,
    pub p75: f64,
    pub p90: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonteCarloResult {
    pub success_rate: f64,
    /// Median age at which FI target was reached across simulations. None if fewer than 50% of
    /// simulations reached the target before the planning horizon.
    pub median_fire_age: Option<u32>,
    pub percentiles: PercentilePaths,
    pub age_axis: Vec<u32>,
    pub final_portfolio_at_horizon: FinalPortfolioPercentiles,
    pub n_simulations: u32,
}

/// How a plan comes out across a set of market paths. The counts are paths.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketRiskSummary {
    pub paths: u32,
    /// Retirement began by the plan's age, began later, or never began. A plan that
    /// retires at its age whatever it holds is always on time.
    pub on_time: u32,
    pub delayed: u32,
    pub never_started: u32,
    /// Retired and paid every bill: what the success rate counts.
    pub paid_in_full: u32,
    /// Left spending unpaid in some year.
    pub with_unpaid: u32,
    /// The typical one of those paths, the one with the middle amount left unpaid: its
    /// number, the first age it was short, for how many years, and the amount in
    /// today's money.
    pub unpaid_path: Option<u32>,
    pub typical_first_unpaid_age: Option<u32>,
    pub typical_unpaid_years: Option<u32>,
    pub typical_unpaid_today: Option<f64>,
    /// What is left after the last year, each path in today's money at its own prices.
    pub close_today: FinalPortfolioPercentiles,
}

/// A saved plan and a proposal on the same market paths.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairedMarketRisk {
    pub saved: MarketRiskSummary,
    pub proposal: MarketRiskSummary,
    /// Paths the proposal pays in full and the saved plan does not, and the reverse.
    pub gained: u32,
    pub lost: u32,
}

/// One year of one market path. Amounts are in today's money at the path's own prices.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketPathYear {
    pub age: u32,
    pub retired: bool,
    pub annual_return: f64,
    pub annual_inflation: f64,
    pub opening_today: f64,
    pub planned_spending_today: f64,
    pub unpaid_today: f64,
    pub close_today: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScenarioResult {
    pub label: String,
    pub annual_return: f64,
    pub fire_age: Option<u32>,
    pub portfolio_at_horizon: f64,
    pub funded_at_goal_age: bool,
    pub success: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure_age: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spending_shortfall_age: Option<u32>,
    /// The first saving year that left a confirmed one-time bill unpaid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saving_shortfall_age: Option<u32>,
    pub year_by_year: Vec<YearlySnapshot>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SorrScenario {
    pub label: String,
    pub returns: Vec<f64>,
    pub portfolio_path: Vec<f64>,
    pub final_value: f64,
    pub survived: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure_age: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spending_shortfall_age: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SensitivityMatrix {
    pub contribution_rows: Vec<f64>,
    pub return_columns: Vec<f64>,
    pub fire_ages: Vec<Vec<Option<u32>>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SensitivityResult {
    pub contribution: SensitivityMatrix,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DecisionSensitivityCell {
    pub fi_age: Option<u32>,
    pub retirement_start_age: Option<u32>,
    pub funded_at_goal_age: bool,
    pub shortfall_at_goal_age: f64,
    pub portfolio_at_horizon: f64,
    /// The first saving year that left a confirmed one-time bill unpaid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saving_shortfall_age: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DecisionSensitivityMatrix {
    pub row_label: String,
    pub column_label: String,
    pub row_values: Vec<f64>,
    pub column_values: Vec<f64>,
    pub row_labels: Vec<String>,
    pub column_labels: Vec<String>,
    pub cells: Vec<Vec<DecisionSensitivityCell>>,
    pub baseline_row: Option<usize>,
    pub baseline_column: Option<usize>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum DecisionSensitivityMap {
    ContributionReturn,
    RetirementAgeSpending,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum StressTestId {
    ReturnDrag,
    InflationShock,
    SpendingShock,
    RetireEarlier,
    SaveLess,
    EarlyCrash,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum StressCategory {
    Market,
    Inflation,
    Spending,
    Timing,
    Saving,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
pub enum StressSeverity {
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StressOutcome {
    pub fi_age: Option<u32>,
    pub retirement_start_age: Option<u32>,
    pub funded_at_goal_age: bool,
    pub shortfall_at_goal_age: f64,
    pub portfolio_at_horizon: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure_age: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spending_shortfall_age: Option<u32>,
    /// The first saving year that left a confirmed one-time bill unpaid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saving_shortfall_age: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StressDelta {
    pub fi_age_years: Option<i32>,
    pub shortfall_at_goal_age: f64,
    pub portfolio_at_horizon: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StressTestResult {
    pub id: StressTestId,
    pub label: String,
    pub description: String,
    pub category: StressCategory,
    pub baseline: StressOutcome,
    pub stressed: StressOutcome,
    pub delta: StressDelta,
    pub severity: StressSeverity,
}

// ─── Retirement Overview ────────────────────────────────────────────────────

/// Retirement overview computed from the unified retirement ledger.
///
/// # Semantic definitions
///
/// - `funded_at_goal_age`: The plan reaches financial independence at or before
///   `desired_fire_age`. FI = portfolio >= inflation-adjusted net target at that age.
///
/// - `eventually_reaches_fi`: The plan reaches FI at some age before the planning
///   horizon, even if after the desired age.
///
/// - `portfolio_at_retirement_start`: Portfolio value at the year retirement actually
///   begins. The deterministic planner reports the first FI age separately, but does not
///   start withdrawals before the desired retirement age unless the desired age itself is
///   earlier.
///
/// - Success (Monte Carlo): Retirement starts and every year's planned spending is
///   paid through the horizon. Ending at zero with the last year paid is a success.
///
/// - Failure: Any year that leaves planned spending unpaid.
///
/// - SORR rule: SORR analysis runs only when retirement actually starts. In `fire` mode
///   that requires FI. In `traditional` mode it runs from target retirement age.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RetirementOverview {
    pub analysis_mode: String,
    pub status: String, // "on_track", "at_risk", "off_track", "achieved"
    /// Mode-neutral readiness label for retirement planning UIs.
    /// Values: "on_track", "shortfall", "depleted", "overfunded".
    pub success_status: String,
    pub desired_fire_age: u32,
    pub fi_age: Option<u32>,
    pub retirement_start_age: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retirement_start_reason: Option<RetirementStartReason>,
    pub funded_at_goal_age: bool,
    pub eventually_reaches_fi: bool,
    pub funded_at_retirement_start: bool,
    pub portfolio_now: f64,
    pub portfolio_at_retirement_start: f64,
    pub net_fire_target: f64,
    pub gross_fire_target: f64,
    pub portfolio_at_goal_age: f64,
    pub required_capital_reachable: bool,
    pub required_capital_at_goal_age: f64,
    #[serde(default)]
    pub lean_required_capital_at_goal_age: Option<f64>,
    #[serde(default)]
    pub fat_required_capital_at_goal_age: Option<f64>,
    /// What active savings goals plan to add each month, from their own plans.
    /// Shown beside the retirement contribution so the same money isn't entered twice.
    #[serde(default)]
    pub savings_goals_monthly_contribution: f64,
    pub shortfall_at_goal_age: f64,
    pub surplus_at_goal_age: f64,
    pub funded_through_age: Option<u32>,
    pub failure_age: Option<u32>,
    pub spending_shortfall_age: Option<u32>,
    /// The first saving year that left a confirmed one-time bill unpaid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saving_shortfall_age: Option<u32>,
    /// Drawdown funds that run out before the horizon. A fund emptying at 79 is a
    /// planning problem in its own right, so it is reported beside portfolio
    /// failure rather than left in the year-by-year table.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub income_stream_exhaustion: Vec<IncomeStreamExhaustion>,
    pub required_additional_monthly_contribution: f64,
    pub suggested_goal_age_if_unchanged: Option<u32>,
    /// The recurring spending a month, as entered and in all, that retiring at the goal
    /// age pays for with one-time bills left as entered. None when the plan pays for
    /// what is entered, when nothing recurs, or when no amount is low enough.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sustainable_monthly_spending: Option<f64>,
    pub coast_amount_today: f64,
    pub coast_reached: bool,
    /// Today's portfolio already covers retiring now.
    pub fi_reached: bool,
    pub progress: f64, // 0.0 to 1.0
    pub tax_bucket_balances: TaxBucketBalances,
    pub budget_breakdown: BudgetBreakdown,
    pub target_reconciliation: TargetReconciliation,
    pub trajectory: Vec<RetirementTrajectoryPoint>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RetirementTrajectoryPoint {
    pub age: u32,
    pub year: u32,
    /// As `YearlySnapshot::year_fraction`.
    #[serde(default = "whole_year")]
    pub year_fraction: f64,
    pub phase: String,
    pub portfolio_start: f64,
    pub annual_contribution: f64,
    pub annual_income: f64,
    pub annual_expenses: f64,
    pub net_withdrawal_from_portfolio: f64,
    pub portfolio_end: f64,
    pub required_capital: Option<f64>,
    pub pension_assets: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub annual_taxes: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gross_withdrawal: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub planned_expenses: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub funded_expenses: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub annual_shortfall: Option<f64>,
    /// See `YearlySnapshot::income_by_stream`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub income_by_stream: Vec<StreamPayment>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BudgetBreakdown {
    pub total_monthly_budget: f64,
    pub monthly_portfolio_withdrawal: f64,
    pub income_streams: Vec<BudgetStreamItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effective_tax_rate: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BudgetStreamItem {
    pub stream_id: String,
    pub label: String,
    pub monthly_amount: f64,
    pub percentage_of_budget: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetReconciliation {
    pub target_age: u32,
    pub required_capital_reachable: bool,
    pub inflation_factor_to_target: f64,
    pub planned_annual_expenses_today_value: f64,
    pub planned_annual_expenses_nominal: f64,
    pub annual_income_today_value: f64,
    pub annual_income_nominal: f64,
    pub net_annual_spending_gap_today_value: f64,
    pub net_annual_spending_gap_nominal: f64,
    pub gross_annual_portfolio_withdrawal_today_value: f64,
    pub gross_annual_portfolio_withdrawal_nominal: f64,
    pub estimated_annual_taxes_today_value: f64,
    pub estimated_annual_taxes_nominal: f64,
    pub required_capital_today_value: f64,
    pub required_capital_nominal: f64,
    pub portfolio_at_target_today_value: f64,
    pub portfolio_at_target_nominal: f64,
    pub shortfall_today_value: f64,
    pub shortfall_nominal: f64,
    pub pre_retirement_net_return: f64,
    pub retirement_net_return: f64,
    pub annual_investment_fee_rate: f64,
}

// ─── Overview builders ──────────────────────────────────────────────────────

/// Plan-aware nominal monthly budget breakdown at the given retirement age.
fn compute_budget_breakdown(plan: &RetirementPlan, retirement_age: u32) -> BudgetBreakdown {
    let (annual_budget, _) = annual_expenses_at_year(
        &plan.expenses,
        retirement_age,
        plan.calendar().years_until(retirement_age),
        plan.investment.inflation_rate,
    );
    let total_monthly_budget = annual_budget / 12.0;

    let income_streams: Vec<BudgetStreamItem> =
        plan_income_by_stream_at_retirement(plan, retirement_age)
            .into_iter()
            .map(|(stream, annual_income)| {
                let monthly_amount = annual_income / 12.0;
                BudgetStreamItem {
                    stream_id: stream.id.clone(),
                    label: stream.label.clone(),
                    monthly_amount,
                    percentage_of_budget: if total_monthly_budget > 0.0 {
                        monthly_amount / total_monthly_budget
                    } else {
                        0.0
                    },
                }
            })
            .collect();
    let total_income_monthly: f64 = income_streams
        .iter()
        .map(|stream| stream.monthly_amount)
        .sum();

    // Portfolio withdrawal is gross (includes tax drag)
    let net_gap_annual = (total_monthly_budget - total_income_monthly).max(0.0) * 12.0;
    let (gross_gap_annual, tax_gap_annual) =
        compute_gross_withdrawal(net_gap_annual, &plan.tax, retirement_age);
    let monthly_portfolio_withdrawal = gross_gap_annual / 12.0;
    let effective_tax_rate = if gross_gap_annual > 0.0 {
        Some((tax_gap_annual / gross_gap_annual).clamp(0.0, 0.99))
    } else if plan.tax.is_some() {
        Some(0.0)
    } else {
        None
    };

    BudgetBreakdown {
        total_monthly_budget,
        monthly_portfolio_withdrawal,
        income_streams,
        effective_tax_rate,
    }
}

fn compute_target_reconciliation(
    plan: &RetirementPlan,
    retirement_age: u32,
    required_capital: Option<f64>,
    portfolio_at_target: f64,
) -> TargetReconciliation {
    let years_to_target = plan.calendar().years_until(retirement_age);
    let inflation_factor =
        bounded_inflation_factor(plan.investment.inflation_rate, years_to_target);
    let today_value = |value: f64| value / inflation_factor;

    let (planned_expenses_nominal, _) = annual_expenses_at_year(
        &plan.expenses,
        retirement_age,
        years_to_target,
        plan.investment.inflation_rate,
    );
    let annual_income_nominal: f64 = plan_income_by_stream_at_retirement(plan, retirement_age)
        .iter()
        .map(|(_, income)| income)
        .sum();
    let net_gap_nominal = (planned_expenses_nominal - annual_income_nominal).max(0.0);
    let (gross_withdrawal_nominal, taxes_nominal) =
        compute_gross_withdrawal(net_gap_nominal, &plan.tax, retirement_age);
    let required_capital_nominal = required_capital.unwrap_or(0.0);
    let shortfall_nominal = required_capital
        .map(|target| (target - portfolio_at_target).max(0.0))
        .unwrap_or(0.0);

    TargetReconciliation {
        target_age: retirement_age,
        required_capital_reachable: required_capital.is_some(),
        inflation_factor_to_target: inflation_factor,
        planned_annual_expenses_today_value: today_value(planned_expenses_nominal),
        planned_annual_expenses_nominal: planned_expenses_nominal,
        annual_income_today_value: today_value(annual_income_nominal),
        annual_income_nominal,
        net_annual_spending_gap_today_value: today_value(net_gap_nominal),
        net_annual_spending_gap_nominal: net_gap_nominal,
        gross_annual_portfolio_withdrawal_today_value: today_value(gross_withdrawal_nominal),
        gross_annual_portfolio_withdrawal_nominal: gross_withdrawal_nominal,
        estimated_annual_taxes_today_value: today_value(taxes_nominal),
        estimated_annual_taxes_nominal: taxes_nominal,
        required_capital_today_value: today_value(required_capital_nominal),
        required_capital_nominal,
        portfolio_at_target_today_value: today_value(portfolio_at_target),
        portfolio_at_target_nominal: portfolio_at_target,
        shortfall_today_value: today_value(shortfall_nominal),
        shortfall_nominal,
        pre_retirement_net_return: plan_accumulation_return(plan),
        retirement_net_return: plan_retirement_return(plan),
        annual_investment_fee_rate: plan.investment.annual_investment_fee_rate,
    }
}

/// Plan-aware trajectory builder.
fn build_trajectory(
    year_by_year: &[YearlySnapshot],
    plan: &RetirementPlan,
    current_portfolio: f64,
    per_age_payouts: &[HashMap<String, f64>],
    required_capital_cache: &mut RequiredCapitalCache,
) -> Vec<RetirementTrajectoryPoint> {
    let goal_age = plan.personal.target_retirement_age;
    // Target at goal age: schedule-based capital needed when retirement starts.
    let target_at_goal = required_capital_for(plan, goal_age, required_capital_cache);

    let started_at = year_by_year
        .iter()
        .find(|snap| snap.phase == "fire")
        .map(|snap| snap.age);

    // Before the goal age: the least a year could open with and still get to a funded
    // retirement at the goal age, with the saving and the confirmed one-time amounts
    // still to come. Asked of the balances the plan holds that year, in their mix.
    let mut saving = Timeline::from_today(plan, current_portfolio);
    let required_capitals: Vec<Option<f64>> = year_by_year
        .iter()
        .map(|snap| {
            if snap.age < goal_age {
                let needed = target_at_goal.and_then(|_| {
                    required_capital_to_reach(plan, &saving, goal_age, per_age_payouts)
                });
                save_a_year(plan, &mut saving, per_age_payouts);
                needed
            } else if snap.age == goal_age {
                target_at_goal
            } else if started_at.is_some_and(|start| snap.age > start) {
                // Once withdrawals begin, what is still needed depends on the tax mix
                // left and on funds whose deposits have stopped. Sizing a fresh
                // retirement at this age knows neither, so the line ends here.
                None
            } else {
                // A FIRE plan still waiting: what retiring at this age would need.
                required_capital_for(plan, snap.age, required_capital_cache)
            }
        })
        .collect();

    year_by_year
        .iter()
        .enumerate()
        .map(|(idx, snap)| RetirementTrajectoryPoint {
            age: snap.age,
            year: snap.year,
            year_fraction: snap.year_fraction,
            phase: snap.phase.clone(),
            portfolio_start: snap.portfolio_value,
            annual_contribution: snap.annual_contribution,
            annual_income: snap.annual_income,
            annual_expenses: snap.planned_expenses.unwrap_or(snap.annual_withdrawal),
            net_withdrawal_from_portfolio: snap.net_withdrawal_from_portfolio,
            portfolio_end: snap.portfolio_end_value,
            required_capital: required_capitals[idx],
            pension_assets: snap.pension_assets,
            annual_taxes: snap.annual_taxes,
            gross_withdrawal: snap.gross_withdrawal,
            planned_expenses: snap.planned_expenses,
            funded_expenses: snap.funded_expenses,
            // Rounding is not a shortfall, so the page has nothing to judge.
            annual_shortfall: snap.annual_shortfall.map(|unpaid| {
                if is_material_shortfall(unpaid) {
                    unpaid
                } else {
                    0.0
                }
            }),
            income_by_stream: snap.income_by_stream.clone(),
        })
        .collect()
}

/// How much more a month gets the plan to a funded retirement at its goal age, with
/// every confirmed one-time bill on the way paid. Each trial is replayed, so it is
/// judged on the tax mix it would hold. More saving never makes a trial worse, which
/// is what lets the amount be found by halving.
fn solve_required_additional_monthly(
    plan: &RetirementPlan,
    current_portfolio: f64,
    // Only where the search starts: a twelfth of what the goal age needs.
    required_capital: f64,
    per_age_payouts: &[HashMap<String, f64>],
) -> f64 {
    let goal_age = plan.personal.target_retirement_age;
    let reaches_goal = |extra_monthly: f64| {
        let mut adjusted = plan.clone();
        adjusted.investment.monthly_contribution += extra_monthly;
        opening_reaches_funded_retirement(
            &adjusted,
            &Timeline::from_today(&adjusted, current_portfolio),
            goal_age,
            per_age_payouts,
        )
    };

    let mut lo = 0.0_f64;
    let mut hi = (required_capital / 12.0).max(1.0);
    // Far enough for a bill of any size when retirement itself needs nothing and the
    // search starts at 1.
    for _ in 0..64 {
        if reaches_goal(hi) {
            break;
        }
        if !hi.is_finite() || hi >= f64::MAX / 2.0 {
            return hi;
        }
        hi *= 2.0;
    }

    if !reaches_goal(hi) {
        return hi;
    }

    for _ in 0..50 {
        let mid = (lo + hi) / 2.0;
        if reaches_goal(mid) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    // The end that gets there, so the amount shown is enough when saved exactly.
    hi
}

/// The recurring spending a month, as entered and in all, that gets the plan to a
/// funded retirement at its goal age. Recurring amounts are scaled together and
/// one-time bills stay as entered. Each trial is replayed. Spending less never makes
/// a trial worse, which is what lets the amount be found by halving. None when
/// nothing recurs, or when the plan can pay for no recurring spending at all.
fn solve_sustainable_monthly_spending(
    plan: &RetirementPlan,
    current_portfolio: f64,
    per_age_payouts: &[HashMap<String, f64>],
) -> Option<f64> {
    let entered: f64 = plan
        .expenses
        .items
        .iter()
        .filter(|item| !item.is_single_year())
        .map(|item| item.monthly_amount)
        .sum();
    if entered <= 0.0 {
        return None;
    }
    let goal_age = plan.personal.target_retirement_age;
    let reaches_goal = |share: f64| {
        let mut adjusted = plan.clone();
        adjusted.expenses.scale_recurring(share);
        opening_reaches_funded_retirement(
            &adjusted,
            &Timeline::from_today(&adjusted, current_portfolio),
            goal_age,
            per_age_payouts,
        )
    };
    if !reaches_goal(0.0) {
        return None;
    }

    let mut lo = 0.0_f64;
    let mut hi = 1.0_f64;
    for _ in 0..50 {
        let mid = (lo + hi) / 2.0;
        if reaches_goal(mid) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    // Down to the cent, so the amount shown is paid for when spent exactly.
    let affordable = (lo * entered * 100.0).floor() / 100.0;
    (affordable > 0.0).then_some(affordable)
}

/// The first age a plan that goes on saving could retire at: the first year whose
/// opening pays every year of a retirement begun there. None once a saving year
/// leaves a confirmed bill unpaid: no later age pays it.
fn first_funded_age_while_saving(
    plan: &RetirementPlan,
    current_portfolio: f64,
    per_age_payouts: &[HashMap<String, f64>],
) -> Option<u32> {
    let ages = (plan.personal.planning_horizon_age as i32 - plan.calendar().first_age as i32).max(0)
        as usize
        + 1;
    let mut saving = Timeline::from_today(plan, current_portfolio);
    for payouts in per_age_payouts.iter().take(ages) {
        if opening_funds_retirement(plan, &saving, payouts, None) {
            return Some(saving.age());
        }
        if is_material_shortfall(save_a_year(plan, &mut saving, per_age_payouts).unpaid) {
            return None;
        }
    }
    None
}

pub(crate) fn has_material_spending_shortfall(snap: &YearlySnapshot) -> bool {
    if snap.phase != "fire" {
        return false;
    }
    is_material_shortfall(snap.annual_shortfall.unwrap_or(0.0))
}

/// The first saving year that left a confirmed one-time bill unpaid. Kept apart from
/// the retirement years: a year that goes well later does not undo it, and "funded
/// through" stays a statement about retirement.
pub(crate) fn saving_shortfall_age(year_by_year: &[YearlySnapshot]) -> Option<u32> {
    year_by_year
        .iter()
        .find(|snap| {
            snap.phase != "fire" && snap.annual_shortfall.is_some_and(is_material_shortfall)
        })
        .map(|snap| snap.age)
}

/// A tenth of a cent, the one allowance for rounding.
const ROUNDING_TOLERANCE: f64 = 0.001;

/// What a year's spending is short by, after income and what the portfolio paid. Every
/// calculation works it out here, in the same order, so they get the same figure.
pub(crate) fn unpaid_spending(expenses: f64, income: f64, paid_from_portfolio: f64) -> f64 {
    (expenses - income).max(0.0) - paid_from_portfolio
}

/// Whether a year left spending unpaid. Every calculation asks this one question. The
/// required amount is the least that passes it in every year, so a balance is compared
/// with that amount exactly and no second allowance can disagree with this one.
pub(crate) fn is_material_shortfall(shortfall: f64) -> bool {
    // An amount too large to compute is not a number, and counts as unpaid.
    shortfall.is_nan() || shortfall > ROUNDING_TOLERANCE
}

/// The first age the portfolio is emptied with spending still uncovered, and the first
/// age spending is not covered for any reason. Income can cover spending with the
/// portfolio empty.
pub(crate) fn unfunded_ages(year_by_year: &[YearlySnapshot]) -> (Option<u32>, Option<u32>) {
    let first_shortfall_age = year_by_year
        .iter()
        .find(|snap| has_material_spending_shortfall(snap))
        .map(|snap| snap.age);
    let failure_age = year_by_year
        .iter()
        .find(|snap| snap.portfolio_end_value <= 0.0 && has_material_spending_shortfall(snap))
        .map(|snap| snap.age);
    (failure_age, first_shortfall_age)
}

pub fn compute_retirement_overview(
    plan: &RetirementPlan,
    current_portfolio: f64,
    analysis_mode: &str,
    as_of: chrono::NaiveDate,
) -> RetirementOverview {
    compute_retirement_overview_with_mode(
        plan,
        current_portfolio,
        RetirementTimingMode::from_str(analysis_mode),
        as_of,
    )
}

pub fn compute_retirement_overview_with_mode(
    plan: &RetirementPlan,
    current_portfolio: f64,
    mode: RetirementTimingMode,
    as_of: chrono::NaiveDate,
) -> RetirementOverview {
    let mut required_capital_cache = RequiredCapitalCache::new();
    // First, so the targets below are the ones its own openings need.
    let projection = project_retirement_with_mode_cached(
        plan,
        current_portfolio,
        mode,
        &mut required_capital_cache,
        as_of,
    );

    // Schedule-based targets
    let net_target_today =
        required_capital_for(plan, plan.calendar().first_age, &mut required_capital_cache);
    let required_capital = required_capital_for(
        plan,
        plan.personal.target_retirement_age,
        &mut required_capital_cache,
    );
    let net_target_today_value = net_target_today.unwrap_or(0.0);
    let required_capital_value = required_capital.unwrap_or(0.0);
    let per_age_payouts = payouts_by_age(plan);
    // What today would have to hold for the plan to get there with no more saving:
    // funds still receive their deposits and confirmed one-time amounts still land.
    let coast = if plan.personal.target_retirement_age <= plan.calendar().first_age {
        required_capital_value
    } else {
        let mut coasting = plan.clone();
        coasting.investment.monthly_contribution = 0.0;
        required_capital
            .and_then(|_| {
                required_capital_to_reach(
                    &coasting,
                    &Timeline::from_today(&coasting, 0.0),
                    plan.personal.target_retirement_age,
                    &per_age_payouts,
                )
            })
            .unwrap_or(0.0)
    };

    let fi_age = projection.fire_age;

    let retirement_start_age = projection.retirement_start_age;
    let portfolio_at_retirement_start = projection
        .retirement_start_age
        .and_then(|age| {
            projection
                .year_by_year
                .iter()
                .find(|s| s.age == age)
                .map(|s| s.portfolio_value)
        })
        .unwrap_or(0.0);

    let portfolio_at_goal = projection
        .year_by_year
        .iter()
        .find(|s| s.age == plan.personal.target_retirement_age)
        .map(|s| s.portfolio_value)
        .unwrap_or(0.0);

    let required_capital_reachable = required_capital.is_some();
    let funded_at_goal_age = required_capital.is_some_and(|target| portfolio_at_goal >= target);
    let shortfall = required_capital
        .filter(|_| !funded_at_goal_age)
        .map(|target| (target - portfolio_at_goal).max(0.0))
        .unwrap_or(0.0);
    let surplus = required_capital
        .map(|target| (portfolio_at_goal - target).max(0.0))
        .unwrap_or(0.0);
    let (failure_age, spending_shortfall_age) = unfunded_ages(&projection.year_by_year);
    let saving_shortfall_age = saving_shortfall_age(&projection.year_by_year);
    let first_unfunded_age = match (failure_age, spending_shortfall_age) {
        (Some(depletion), Some(shortfall)) => Some(depletion.min(shortfall)),
        (Some(depletion), None) => Some(depletion),
        (None, Some(shortfall)) => Some(shortfall),
        (None, None) => None,
    };
    // The last retirement year paid in full. None when no retirement year was: the plan
    // never retires, or its first year is already short.
    let funded_through_age = match (projection.retirement_start_age, first_unfunded_age) {
        (None, _) => None,
        (Some(start), Some(unfunded)) if unfunded <= start => None,
        (Some(_), Some(unfunded)) => Some(unfunded - 1),
        (Some(_), None) => Some(plan.personal.planning_horizon_age),
    };

    // More saving only helps while there is a working year left to save in.
    let has_working_years = plan.personal.target_retirement_age > plan.calendar().first_age;
    let bill_missed_before_goal =
        saving_shortfall_age.is_some_and(|age| age < plan.personal.target_retirement_age);
    let required_additional = if (shortfall > 0.0 || bill_missed_before_goal) && has_working_years {
        solve_required_additional_monthly(
            plan,
            current_portfolio,
            required_capital_value,
            &per_age_payouts,
        )
    } else {
        0.0
    };

    let sustainable_monthly_spending = if !funded_at_goal_age || bill_missed_before_goal {
        solve_sustainable_monthly_spending(plan, current_portfolio, &per_age_payouts)
    } else {
        None
    };

    // If not funded at goal age, find the earliest age at which FI would be reached
    // by going on saving (no forced retirement).
    // A FIRE projection already waits for that age, so one that never retires has none.
    let never_retires =
        matches!(mode, RetirementTimingMode::Fire) && retirement_start_age.is_none();
    let suggested_age = if !funded_at_goal_age && !never_retires {
        first_funded_age_while_saving(plan, current_portfolio, &per_age_payouts)
    } else {
        None
    };
    let effective_fi_age = fi_age.or(suggested_age);
    let eventually_reaches_fi = effective_fi_age.is_some();
    let success_status = if !required_capital_reachable {
        "shortfall"
    } else if failure_age.is_some() {
        "depleted"
    } else if shortfall > 0.0 || spending_shortfall_age.is_some() || saving_shortfall_age.is_some()
    {
        "shortfall"
    } else if required_capital_value > 0.0 && surplus >= required_capital_value * 0.1 {
        "overfunded"
    } else {
        "on_track"
    };

    // Today's balance as the projection holds it, summed from its tax buckets. The
    // last digit can differ from the amount passed in, and today's targets are worked
    // out from this one.
    let held_today = match projection.year_by_year.first() {
        Some(today) if current_portfolio > 0.0 => today.portfolio_value,
        _ => current_portfolio,
    };
    // Needing nothing, because income pays for it all, is reached too.
    let fi_reached = net_target_today.is_some_and(|target| held_today >= target);

    // Match readiness across detail views and persisted goal summaries.
    // Warnings take precedence over FI reached; traditional retirement isn't a FIRE milestone.
    let status = if !required_capital_reachable
        || net_target_today.is_none()
        || failure_age.is_some()
    {
        "off_track"
    } else if spending_shortfall_age.is_some() || !projection.income_stream_exhaustion.is_empty() {
        "at_risk"
    } else if matches!(mode, RetirementTimingMode::Traditional) {
        if success_status == "shortfall" {
            "at_risk"
        } else {
            "on_track"
        }
    } else if effective_fi_age.is_some() && fi_reached {
        "achieved"
    } else if effective_fi_age.is_some_and(|age| age <= plan.personal.target_retirement_age) {
        "on_track"
    } else if effective_fi_age.is_some_and(|age| age <= plan.personal.target_retirement_age + 3) {
        "at_risk"
    } else {
        "off_track"
    };
    // A bill left unpaid while saving puts a healthy plan at risk. It does not lift one
    // that is already off track.
    let status = if saving_shortfall_age.is_some() && status != "off_track" {
        "at_risk"
    } else {
        status
    };

    let fire_age_for_budget = retirement_start_age.unwrap_or(plan.personal.target_retirement_age);
    // What a year of retirement costs and pays, without amounts that land once.
    let recurring = plan.recurring_only();
    // The budget is the recurring one when the first retirement year is paid in full:
    // the page lists that year's one-time amounts beside it. A year that is short, or
    // a plan that never retires, is shown whole, so its budget keeps them.
    let first_year_paid = projection.year_by_year.iter().any(|year| {
        year.age == fire_age_for_budget
            && year.phase == "fire"
            && year.annual_shortfall.is_none_or(|unpaid| unpaid <= 0.0)
    });
    let budget = compute_budget_breakdown(
        if first_year_paid { &recurring } else { plan },
        fire_age_for_budget,
    );
    let target_reconciliation = compute_target_reconciliation(
        &recurring,
        plan.personal.target_retirement_age,
        required_capital,
        portfolio_at_goal,
    );
    // Measured against the target shown beside it, in the same money as today's portfolio.
    let progress = match target_reconciliation.required_capital_today_value {
        _ if !required_capital_reachable => 0.0,
        target if target > 0.0 => (held_today / target).clamp(0.0, 1.0),
        _ => 1.0,
    };
    let tax_bucket_balances = plan
        .tax
        .as_ref()
        .map(|tax| tax.withdrawal_buckets)
        .unwrap_or_default();

    let trajectory = build_trajectory(
        &projection.year_by_year,
        plan,
        current_portfolio,
        &per_age_payouts,
        &mut required_capital_cache,
    );

    RetirementOverview {
        analysis_mode: mode.as_str().to_string(),
        status: status.to_string(),
        success_status: success_status.to_string(),
        desired_fire_age: plan.personal.target_retirement_age,
        fi_age,
        retirement_start_age,
        retirement_start_reason: projection.retirement_start_reason,
        funded_at_goal_age,
        eventually_reaches_fi,
        funded_at_retirement_start: projection.funded_at_retirement,
        portfolio_now: current_portfolio,
        portfolio_at_retirement_start,
        net_fire_target: net_target_today_value,
        gross_fire_target: required_capital_value,
        portfolio_at_goal_age: portfolio_at_goal,
        required_capital_reachable,
        required_capital_at_goal_age: required_capital_value,
        lean_required_capital_at_goal_age: None,
        fat_required_capital_at_goal_age: None,
        savings_goals_monthly_contribution: 0.0,
        shortfall_at_goal_age: shortfall,
        surplus_at_goal_age: surplus,
        funded_through_age,
        failure_age,
        spending_shortfall_age,
        saving_shortfall_age,
        income_stream_exhaustion: projection.income_stream_exhaustion.clone(),
        required_additional_monthly_contribution: required_additional,
        suggested_goal_age_if_unchanged: suggested_age,
        sustainable_monthly_spending,
        coast_amount_today: coast,
        coast_reached: required_capital_reachable && held_today >= coast,
        fi_reached,
        progress,
        tax_bucket_balances,
        budget_breakdown: budget,
        target_reconciliation,
        trajectory,
    }
}

#[cfg(test)]
mod tests {
    const AS_OF: chrono::NaiveDate = chrono::NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
    use super::*;
    use crate::planning::retirement::*;

    fn base_plan() -> RetirementPlan {
        RetirementPlan {
            version: None,
            personal: PersonalProfile {
                birth_year_month: None,
                current_age: 35,
                target_retirement_age: 55,
                planning_horizon_age: 90,
                current_annual_salary: None,
                salary_growth_rate: None,
                calendar: None,
            },
            expenses: ExpenseBudget {
                items: vec![ExpenseBucket {
                    applies_while_saving: None,
                    id: None,
                    label: None,
                    monthly_amount: 3_000.0,
                    inflation_rate: None,
                    start_age: None,
                    end_age: None,
                    essential: None,
                }],
            },
            income_streams: vec![],
            investment: InvestmentAssumptions {
                pre_retirement_annual_return: 0.07,
                retirement_annual_return: 0.07,
                annual_investment_fee_rate: 0.0,
                annual_volatility: 0.12,
                inflation_rate: 0.02,
                monthly_contribution: 2_000.0,
                contribution_growth_rate: 0.0,
                glide_path: None,
            },
            tax: None,
            currency: "EUR".to_string(),
        }
    }

    #[test]
    fn target_reconciliation_exposes_nominal_and_today_values() {
        let p = base_plan();
        let overview = compute_retirement_overview(&p, 100_000.0, "fire", AS_OF);
        let recon = overview.target_reconciliation;

        assert_eq!(recon.target_age, p.personal.target_retirement_age);
        assert!(recon.inflation_factor_to_target > 1.0);
        assert!(
            (recon.required_capital_nominal - overview.required_capital_at_goal_age).abs() < 0.01
        );
        assert!(
            recon.required_capital_today_value < recon.required_capital_nominal,
            "today-value target should be lower than nominal target when inflation is positive",
        );
        assert!((recon.pre_retirement_net_return - plan_accumulation_return(&p)).abs() < 0.000001);
        assert!((recon.retirement_net_return - plan_retirement_return(&p)).abs() < 0.000001);
    }

    #[test]
    fn overview_underfunded_at_goal_age_suggests_later() {
        // Low contribution -> FI not reached by target age.
        // suggested_goal_age_if_unchanged should indicate a later achievable age.
        let mut p = base_plan();
        p.investment.monthly_contribution = 500.0;
        p.personal.target_retirement_age = 45;
        let overview = compute_retirement_overview(&p, 50_000.0, "fire", AS_OF);

        assert!(
            !overview.funded_at_goal_age,
            "should not be funded at goal age with low contributions",
        );
        // Accumulation-only scan should find a later achievable age before the horizon.
        assert!(overview.eventually_reaches_fi);
        assert!(
            overview.suggested_goal_age_if_unchanged.is_some(),
            "should suggest a later goal age",
        );
        assert!(
            overview.suggested_goal_age_if_unchanged.unwrap() > 45,
            "suggested age {} should be after target 45",
            overview.suggested_goal_age_if_unchanged.unwrap(),
        );
    }

    #[test]
    fn overview_never_reaches_fi() {
        // Very high expenses, tiny contribution -> never FI
        let mut p = base_plan();
        p.expenses.items[0].monthly_amount = 50_000.0;
        p.investment.monthly_contribution = 100.0;
        let overview = compute_retirement_overview(&p, 1_000.0, "fire", AS_OF);

        assert!(!overview.eventually_reaches_fi);
        assert!(overview.fi_age.is_none());
        assert!(!overview.funded_at_goal_age);
    }

    #[test]
    fn portfolio_at_retirement_start_matches_retirement_start_age() {
        let p = base_plan();
        let overview = compute_retirement_overview(&p, 100_000.0, "fire", AS_OF);

        if let Some(retirement_start_age) = overview.retirement_start_age {
            let projection = project_retirement(&p, 100_000.0, AS_OF);
            let snap_at_start = projection
                .year_by_year
                .iter()
                .find(|snap| snap.age == retirement_start_age)
                .expect("snapshot at retirement_start_age must exist");
            assert!(
                (overview.portfolio_at_retirement_start - snap_at_start.portfolio_value).abs()
                    < 0.01,
                "portfolio_at_retirement_start ({}) should match snapshot at retirement_start_age ({}) = {}",
                overview.portfolio_at_retirement_start,
                retirement_start_age,
                snap_at_start.portfolio_value,
            );
        }
    }

    #[test]
    fn funded_at_goal_age_true_when_fi_on_time() {
        let p = base_plan();
        let overview = compute_retirement_overview(&p, 100_000.0, "fire", AS_OF);

        if let Some(fi_age) = overview.fi_age {
            if fi_age <= p.personal.target_retirement_age {
                assert!(overview.funded_at_goal_age);
            }
        }
    }

    #[test]
    fn budget_breakdown_uses_same_age_and_units_for_expenses_and_income() {
        let mut plan = base_plan();
        plan.personal.current_age = 35;
        plan.personal.target_retirement_age = 65;
        plan.expenses.items[0].monthly_amount = 1_000.0;
        plan.investment.inflation_rate = 0.02;
        plan.income_streams.push(RetirementIncomeStream {
            applies_while_saving: None,
            id: "pension".into(),
            label: "Pension".into(),
            stream_type: StreamKind::DefinedBenefit,
            start_age: 65,
            end_age: None,
            adjust_for_inflation: true,
            annual_growth_rate: None,
            monthly_amount: Some(500.0),
            linked_account_id: None,
            current_value: None,
            monthly_contribution: None,
            accumulation_return: None,
            payout_rate: None,
            payout_mode: None,
            post_payout_return: None,
        });

        let budget = compute_budget_breakdown(&plan, 65);
        let inflation_factor = 1.02_f64.powi(30);

        assert!((budget.total_monthly_budget - 1_000.0 * inflation_factor).abs() < 0.01);
        assert!((budget.income_streams[0].monthly_amount - 500.0 * inflation_factor).abs() < 0.01);
        assert!((budget.income_streams[0].percentage_of_budget - 0.5).abs() < 0.0001);
    }

    #[test]
    fn tiny_spending_residual_is_not_reported_as_shortfall() {
        let snap = YearlySnapshot {
            age: 65,
            year: 2046,
            year_fraction: 1.0,
            phase: "fire".to_string(),
            portfolio_value: 1_000_000.0,
            portfolio_end_value: 990_000.0,
            annual_contribution: 0.0,
            annual_withdrawal: 59_950.0,
            annual_income: 12_000.0,
            net_withdrawal_from_portfolio: 47_950.0,
            pension_assets: 0.0,
            annual_taxes: Some(0.0),
            gross_withdrawal: Some(47_950.0),
            planned_expenses: Some(60_000.0),
            funded_expenses: Some(59_950.0),
            annual_shortfall: Some(0.0004),
            income_by_stream: vec![],
        };

        assert!(!has_material_spending_shortfall(&snap));

        let material = YearlySnapshot {
            annual_shortfall: Some(40.0),
            ..snap
        };
        assert!(has_material_spending_shortfall(&material));
    }

    #[test]
    fn fire_plan_that_never_gets_to_retire_is_not_achieved() {
        // One expense at 90: affordable today at 5%, but cash earning nothing until 65
        // leaves too little by then, so retirement never starts.
        let mut plan = base_plan();
        plan.personal.current_age = 30;
        plan.personal.target_retirement_age = 65;
        plan.personal.planning_horizon_age = 90;
        plan.investment.pre_retirement_annual_return = 0.0;
        plan.investment.retirement_annual_return = 0.05;
        plan.investment.inflation_rate = 0.0;
        plan.investment.annual_volatility = 0.0;
        plan.investment.monthly_contribution = 0.0;
        plan.expenses.items[0].start_age = Some(90);
        let needed_today = try_compute_required_capital(&plan, 30).unwrap();
        let portfolio = needed_today * 1.01;

        let overview = compute_retirement_overview(&plan, portfolio, "fire", AS_OF);

        assert_eq!(overview.fi_age, None);
        assert_eq!(overview.suggested_goal_age_if_unchanged, None);
        assert_eq!(overview.retirement_start_age, None);
        assert_eq!(overview.status, "off_track");
        assert!(!overview.eventually_reaches_fi);
        let simulated = run_monte_carlo_with_mode_and_seed(
            &plan,
            portfolio,
            1,
            RetirementTimingMode::Fire,
            Some(1),
        );
        assert_eq!(simulated.success_rate, 0.0);
        assert_eq!(simulated.median_fire_age, None);
    }

    #[test]
    fn income_that_covers_everything_needs_no_portfolio() {
        let mut plan = base_plan();
        plan.investment.monthly_contribution = 0.0;
        plan.income_streams.push(RetirementIncomeStream {
            applies_while_saving: None,
            id: "db".into(),
            label: "Pension".into(),
            stream_type: StreamKind::DefinedBenefit,
            start_age: 55,
            end_age: None,
            adjust_for_inflation: true,
            annual_growth_rate: None,
            monthly_amount: Some(3_500.0),
            linked_account_id: None,
            current_value: None,
            monthly_contribution: None,
            accumulation_return: None,
            payout_rate: None,
            payout_mode: None,
            post_payout_return: None,
        });

        let covered = compute_retirement_overview(&plan, 0.0, "traditional", AS_OF);
        assert_eq!(covered.required_capital_at_goal_age, 0.0);
        assert_eq!(covered.failure_age, None);
        assert_eq!(covered.funded_through_age, Some(90));
        assert_eq!(covered.success_status, "on_track");
        assert_eq!(covered.status, "on_track");
        assert_eq!(covered.progress, 1.0);

        // Income that matches spending to the cent leaves only rounding noise to fund.
        let mut matched = plan.clone();
        matched.expenses.items.push(ExpenseBucket {
            monthly_amount: 300.0,
            ..plan.expenses.items[0].clone()
        });
        let spending: f64 = matched
            .expenses
            .items
            .iter()
            .map(|e| e.monthly_amount)
            .sum();
        matched.income_streams[0].monthly_amount = Some(spending);
        let covered = compute_retirement_overview(&matched, 0.0, "traditional", AS_OF);
        assert_eq!(covered.required_capital_at_goal_age, 0.0);
        assert_eq!(covered.progress, 1.0);

        // An empty portfolio is only a problem from the year income stops covering spending.
        plan.expenses.items.push(ExpenseBucket {
            start_age: Some(80),
            ..plan.expenses.items[0].clone()
        });
        let short = compute_retirement_overview(&plan, 0.0, "traditional", AS_OF);
        assert_eq!(short.failure_age, Some(80));
        assert_eq!(short.spending_shortfall_age, Some(80));
        assert_eq!(short.funded_through_age, Some(79));
        assert_eq!(short.success_status, "depleted");
    }

    /// Retire today on 12,000 a year through `last_age`. Nothing grows and prices
    /// stay put, so each year can be summed by hand.
    fn flat_plan(last_age: u32) -> RetirementPlan {
        let mut p = base_plan();
        p.personal.current_age = 65;
        p.personal.target_retirement_age = 65;
        p.personal.planning_horizon_age = last_age;
        p.expenses.items[0].monthly_amount = 1_000.0;
        p.expenses.items[0].inflation_rate = Some(0.0);
        p.investment.pre_retirement_annual_return = 0.0;
        p.investment.retirement_annual_return = 0.0;
        p.investment.inflation_rate = 0.0;
        p.investment.monthly_contribution = 0.0;
        p
    }

    #[test]
    fn funded_through_age_needs_a_retirement_year_paid_in_full() {
        // Two years of 12,000 and nothing to pay them with.
        let never_retires = compute_retirement_overview(&flat_plan(66), 0.0, "fire", AS_OF);
        assert_eq!(never_retires.retirement_start_age, None);
        assert_eq!(never_retires.funded_through_age, None);

        // Retiring anyway misses the first bill, so no year is paid.
        let first_year_short =
            compute_retirement_overview(&flat_plan(66), 0.0, "traditional", AS_OF);
        assert_eq!(first_year_short.spending_shortfall_age, Some(65));
        assert_eq!(first_year_short.funded_through_age, None);

        // One year paid, then short.
        let one_year = compute_retirement_overview(&flat_plan(66), 12_000.0, "traditional", AS_OF);
        assert_eq!(one_year.funded_through_age, Some(65));
        // Every year paid.
        let paid = compute_retirement_overview(&flat_plan(66), 24_000.0, "traditional", AS_OF);
        assert_eq!(paid.funded_through_age, Some(66));
    }

    #[test]
    fn money_runs_out_in_the_first_year_a_bill_goes_unpaid() {
        // 13,000 pays the first year and 1,000 of the second.
        let overview = compute_retirement_overview(&flat_plan(67), 13_000.0, "traditional", AS_OF);

        let at_66 = &overview.trajectory[1];
        assert!((at_66.portfolio_start - 1_000.0).abs() < 0.01);
        assert!((at_66.annual_shortfall.unwrap() - 11_000.0).abs() < 0.01);
        assert_eq!(overview.spending_shortfall_age, Some(66));
        assert_eq!(overview.failure_age, Some(66));
        assert_eq!(overview.funded_through_age, Some(65));

        // A bill missed only in the last year still empties the portfolio that year.
        let last_year = compute_retirement_overview(&flat_plan(66), 18_000.0, "traditional", AS_OF);
        assert_eq!(last_year.failure_age, Some(66));
        assert_eq!(last_year.funded_through_age, Some(65));
    }

    #[test]
    fn exactly_enough_money_is_enough() {
        let p = flat_plan(66);
        let traditional = compute_retirement_overview(&p, 24_000.0, "traditional", AS_OF);
        assert!(traditional.funded_at_goal_age);
        assert_eq!(traditional.shortfall_at_goal_age, 0.0);
        assert_eq!(traditional.status, "on_track");
        assert_eq!(traditional.spending_shortfall_age, None);
        let fire = compute_retirement_overview(&p, 24_000.0, "fire", AS_OF);
        assert_eq!(fire.retirement_start_age, Some(65));

        // One more working year: 924,000 plus 12 deposits of 1,000 pays 26 years of 36,000.
        let mut saving = flat_plan(90);
        saving.personal.current_age = 64;
        saving.expenses.items[0].monthly_amount = 3_000.0;
        saving.investment.monthly_contribution = 1_000.0;
        for mode in ["traditional", "fire"] {
            let overview = compute_retirement_overview(&saving, 924_000.0, mode, AS_OF);
            assert!(overview.funded_at_goal_age, "{mode}");
            assert_eq!(overview.retirement_start_age, Some(65), "{mode}");
            assert_eq!(overview.status, "on_track", "{mode}");
            assert_eq!(overview.required_additional_monthly_contribution, 0.0);
        }

        // A dollar short is still short.
        let short = compute_retirement_overview(&saving, 923_999.0, "fire", AS_OF);
        assert!(!short.funded_at_goal_age);
        assert_eq!(short.retirement_start_age, Some(66));
    }

    #[test]
    fn no_extra_saving_is_suggested_when_no_working_year_is_left() {
        let overview = compute_retirement_overview(&flat_plan(66), 0.0, "traditional", AS_OF);

        assert!(overview.shortfall_at_goal_age > 0.0);
        assert_eq!(overview.required_additional_monthly_contribution, 0.0);
    }

    #[test]
    fn income_above_the_budget_is_not_counted_as_spending() {
        let mut p = flat_plan(66);
        p.income_streams = serde_json::from_value(serde_json::json!([{
            "id": "pension",
            "label": "Pension",
            "streamType": "db",
            "startAge": 65,
            "adjustForInflation": false,
            "monthlyAmount": 1500.0
        }]))
        .unwrap();

        let overview = compute_retirement_overview(&p, 0.0, "traditional", AS_OF);

        for year in &overview.trajectory {
            assert_eq!(year.annual_income, 18_000.0);
            assert_eq!(year.planned_expenses, Some(12_000.0));
            assert_eq!(year.funded_expenses, Some(12_000.0));
            assert_eq!(year.annual_shortfall, Some(0.0));
        }
    }

    fn income(
        id: &str,
        start_age: u32,
        end_age: Option<u32>,
        monthly: f64,
    ) -> RetirementIncomeStream {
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

    #[test]
    fn income_stops_at_its_end_age() {
        // A job pays the 12,000 budget from 60 through 64. The pension starts at 67.
        let mut p = flat_plan(70);
        p.personal.current_age = 60;
        p.personal.target_retirement_age = 60;
        p.income_streams = vec![
            income("job", 60, Some(65), 1_000.0),
            income("pension", 67, None, 1_000.0),
        ];

        let empty = compute_retirement_overview(&p, 0.0, "traditional", AS_OF);
        for year in &empty.trajectory {
            let paid = !(65..67).contains(&year.age);
            assert_eq!(
                year.annual_income,
                if paid { 12_000.0 } else { 0.0 },
                "age {}",
                year.age
            );
            assert_eq!(
                year.annual_shortfall,
                Some(if paid { 0.0 } else { 12_000.0 })
            );
        }
        assert_eq!(empty.spending_shortfall_age, Some(65));

        // 24,000 bridges the two years between the job and the pension.
        let bridged = compute_retirement_overview(&p, 24_000.0, "traditional", AS_OF);
        assert_eq!(bridged.spending_shortfall_age, None);
        assert_eq!(bridged.required_capital_at_goal_age.round(), 24_000.0);
        assert!(bridged.trajectory.last().unwrap().portfolio_end.abs() < 0.01);

        // Retiring at 66, after the job ended and before the pension starts, counts neither.
        let mut later = p.clone();
        later.personal.target_retirement_age = 66;
        let at_66 = compute_retirement_overview(&later, 0.0, "traditional", AS_OF);
        assert!(at_66.budget_breakdown.income_streams.is_empty());
        assert_eq!(at_66.target_reconciliation.annual_income_nominal, 0.0);

        // A plan saved before end ages existed keeps paying through the last age.
        let saved: RetirementIncomeStream = serde_json::from_value(serde_json::json!({
            "id": "job", "label": "Job", "streamType": "db", "startAge": 60,
            "adjustForInflation": false, "monthlyAmount": 1000.0
        }))
        .unwrap();
        assert_eq!(saved.end_age, None);
        assert!(saved.pays_at(70));

        // A fund stops by its own payout rules, not by an end age left on it.
        let mut fund = income("fund", 60, Some(65), 0.0);
        fund.stream_type = StreamKind::DefinedContribution;
        assert!(fund.pays_at(69));
    }

    #[test]
    fn one_time_receipt_and_bill_land_in_their_year_only() {
        // At 65 a 6,000 receipt and a 2,000 bill meet the 12,000 budget: 8,000 is drawn.
        let mut p = flat_plan(67);
        p.income_streams = vec![income("inheritance", 65, Some(66), 500.0)];
        p.expenses.items.push(ExpenseBucket {
            monthly_amount: 2_000.0 / 12.0,
            start_age: Some(65),
            end_age: Some(66),
            ..p.expenses.items[0].clone()
        });

        let overview = compute_retirement_overview(&p, 100_000.0, "traditional", AS_OF);
        let draws: Vec<f64> = overview
            .trajectory
            .iter()
            .map(|year| year.net_withdrawal_from_portfolio.round())
            .collect();

        assert_eq!(draws, vec![8_000.0, 12_000.0, 12_000.0]);

        // The recurring figures leave both out: 1,000 a month, covered by the portfolio.
        assert_eq!(overview.budget_breakdown.total_monthly_budget, 1_000.0);
        assert!(overview.budget_breakdown.income_streams.is_empty());
        let target = &overview.target_reconciliation;
        assert_eq!(target.planned_annual_expenses_today_value, 12_000.0);
        assert_eq!(target.annual_income_nominal, 0.0);
    }

    #[test]
    fn a_year_shown_whole_keeps_its_one_time_amounts_in_the_budget() {
        // 12,000 a year, plus a 6,000 receipt and a 2,000 bill at 65.
        let mut p = flat_plan(67);
        p.income_streams = vec![income("inheritance", 65, Some(66), 500.0)];
        p.expenses.items.push(ExpenseBucket {
            monthly_amount: 2_000.0 / 12.0,
            start_age: Some(65),
            end_age: Some(66),
            ..p.expenses.items[0].clone()
        });
        let with_one_time = |overview: &RetirementOverview| {
            let budget = &overview.budget_breakdown;
            (
                (budget.total_monthly_budget * 12.0).round(),
                budget.income_streams.len(),
            )
        };

        // Paid in full: the recurring budget, with the one-time amounts listed apart.
        let paid = compute_retirement_overview(&p, 100_000.0, "traditional", AS_OF);
        assert_eq!(with_one_time(&paid), (12_000.0, 0));
        // A first year that is short is shown whole.
        let short = compute_retirement_overview(&p, 1_000.0, "traditional", AS_OF);
        assert_eq!(short.spending_shortfall_age, Some(65));
        assert_eq!(with_one_time(&short), (14_000.0, 1));
        // So is the desired age of a FIRE plan that never retires.
        let never = compute_retirement_overview(&p, 1_000.0, "fire", AS_OF);
        assert_eq!(never.retirement_start_age, None);
        assert_eq!(with_one_time(&never), (14_000.0, 1));
        // The headline's yearly spending stays the recurring one in every case.
        for overview in [&paid, &short, &never] {
            let target = &overview.target_reconciliation;
            assert_eq!(target.planned_annual_expenses_today_value, 12_000.0);
        }
    }

    #[test]
    fn one_time_income_above_the_years_spending_is_kept() {
        // 12,000 a year from 65 to 84 with 100,000 saved. What a one-time receipt
        // at 65 leaves after that year's spending stays in the portfolio.
        for (receipt, required, short_at) in [
            (0.0, 240_000.0, Some(73)),
            (12_000.0, 228_000.0, Some(74)),
            (100_000.0, 140_000.0, Some(81)),
            (500_000.0, 0.0, None),
        ] {
            let mut p = flat_plan(84);
            if receipt > 0.0 {
                p.income_streams = vec![income("inheritance", 65, Some(66), receipt / 12.0)];
            }
            let overview = compute_retirement_overview(&p, 100_000.0, "traditional", AS_OF);
            assert!(
                (overview.required_capital_at_goal_age - required).abs() < 1.0,
                "receipt {receipt}: required {}",
                overview.required_capital_at_goal_age
            );
            assert_eq!(
                overview.spending_shortfall_age, short_at,
                "receipt {receipt}"
            );
        }

        // Income that repeats is still used only up to the year's spending.
        let mut p = flat_plan(84);
        p.income_streams = vec![income("job", 65, Some(67), 50_000.0 / 12.0)];
        let overview = compute_retirement_overview(&p, 100_000.0, "traditional", AS_OF);
        assert_eq!(overview.spending_shortfall_age, Some(75));

        // With a 10,000 pension, a 100,000 receipt at 67 covers that year's last 2,000.
        // The row shows the other 98,000 as money added, and adds up.
        let mut p = flat_plan(84);
        p.income_streams = vec![
            income("pension", 65, None, 10_000.0 / 12.0),
            income("inheritance", 67, Some(68), 100_000.0 / 12.0),
        ];
        let overview = compute_retirement_overview(&p, 100_000.0, "traditional", AS_OF);
        for year in &overview.trajectory {
            let kept = if year.age == 67 { 98_000.0 } else { 0.0 };
            assert!(
                (year.annual_contribution - kept).abs() < 0.01,
                "age {}",
                year.age
            );
            assert!(
                year.annual_contribution.is_sign_positive(),
                "age {}",
                year.age
            );
            let end = year.portfolio_start - year.gross_withdrawal.unwrap() + kept;
            assert!((year.portfolio_end - end).abs() < 0.01, "age {}", year.age);
        }
    }

    #[test]
    fn only_a_one_year_item_counts_as_one_time() {
        // The editor's `isOneTime` is tested against the same table.
        let bucket = |start_age, end_age| ExpenseBucket {
            start_age,
            end_age,
            ..flat_plan(67).expenses.items[0].clone()
        };
        assert!(bucket(Some(65), Some(66)).is_single_year());
        assert!(!bucket(Some(65), Some(67)).is_single_year());
        assert!(!bucket(None, Some(66)).is_single_year());
        assert!(!bucket(Some(65), None).is_single_year());

        assert!(income("once", 65, Some(66), 1.0).is_single_year());
        assert!(!income("two years", 65, Some(67), 1.0).is_single_year());
        assert!(!income("open", 65, None, 1.0).is_single_year());
        // A fund stops by its own rules, whatever end age it carries.
        let mut fund = income("fund", 65, Some(66), 1.0);
        fund.stream_type = StreamKind::DefinedContribution;
        assert!(!fund.is_single_year());
    }

    #[test]
    fn required_line_stops_when_retirement_starts() {
        // After the first withdrawal the balance left is taxed differently from the
        // one the plan started with, and a fund's deposits have stopped. A fresh
        // sizing at a later age knows neither, so the line ends at retirement.
        let mut p = flat_plan(70);
        p.personal.current_age = 63;
        let overview = compute_retirement_overview(&p, 100_000.0, "traditional", AS_OF);

        for year in &overview.trajectory {
            assert_eq!(
                year.required_capital.is_some(),
                year.age <= 65,
                "age {}",
                year.age
            );
        }

        // A FIRE plan still waiting is sized afresh each year it could start.
        let waiting = compute_retirement_overview(&p, 10_000.0, "fire", AS_OF);
        assert_eq!(waiting.retirement_start_age, None);
        assert!(waiting
            .trajectory
            .iter()
            .all(|y| y.required_capital.is_some()));
    }

    #[test]
    fn budget_breakdown_shows_what_each_fund_still_pays_at_retirement() {
        let fund = |id: &str, start_age, payout_mode| RetirementIncomeStream {
            applies_while_saving: None,
            id: id.into(),
            label: "Pension".into(),
            stream_type: StreamKind::DefinedContribution,
            start_age,
            end_age: None,
            adjust_for_inflation: true,
            annual_growth_rate: None,
            monthly_amount: None,
            linked_account_id: None,
            current_value: Some(120_000.0),
            monthly_contribution: None,
            accumulation_return: Some(0.0),
            payout_rate: Some(0.25),
            payout_mode,
            post_payout_return: Some(0.0),
        };
        let mut plan = base_plan();
        // Paid out from 45, so empty well before the target age of 55.
        plan.income_streams = vec![
            fund("emptied", 45, Some(PayoutMode::Drawdown)),
            fund("annuity", 55, None),
        ];

        let overview = compute_retirement_overview(&plan, 5_000_000.0, "traditional", AS_OF);
        let streams = &overview.budget_breakdown.income_streams;
        assert_eq!(streams.len(), 2);
        assert_eq!(streams[0].stream_id, "emptied");
        assert_eq!(streams[0].monthly_amount, 0.0);
        assert_eq!(streams[1].stream_id, "annuity");
        assert!((streams[1].monthly_amount - 2_500.0).abs() < 1e-6);

        let at_retirement = overview.trajectory.iter().find(|p| p.age == 55).unwrap();
        assert!((at_retirement.annual_income - 30_000.0).abs() < 1e-6);
        assert!(
            (overview.target_reconciliation.annual_income_nominal - 30_000.0).abs() < 1e-6,
            "the target uses the income the projection pays"
        );
    }

    /// The coverage card reads the first retirement year from the budget and any other
    /// year from that year's own list, so the two must name the same streams at the same
    /// amounts for the year they share.
    #[test]
    fn the_budget_and_the_first_retirement_year_list_the_same_stream_payments() {
        let fund = |id: &str, start_age, payout_mode, value| RetirementIncomeStream {
            applies_while_saving: None,
            id: id.into(),
            label: "Fund".into(),
            stream_type: StreamKind::DefinedContribution,
            start_age,
            end_age: None,
            adjust_for_inflation: true,
            annual_growth_rate: None,
            monthly_amount: None,
            linked_account_id: None,
            current_value: Some(value),
            monthly_contribution: Some(200.0),
            accumulation_return: None,
            payout_rate: Some(0.1),
            payout_mode,
            post_payout_return: None,
        };
        let mut pension = fund("pension", 50, None, 0.0);
        pension.stream_type = StreamKind::DefinedBenefit;
        pension.monthly_amount = Some(1_500.0);
        pension.monthly_contribution = None;
        let mut plan = base_plan();
        plan.income_streams = vec![
            pension,
            // Drawn on since 52, so part spent by the target age of 55.
            fund("drawdown", 52, Some(PayoutMode::Drawdown), 80_000.0),
            fund("annuity", 55, None, 120_000.0),
            // Not paying yet: in neither list.
            fund("later", 60, None, 50_000.0),
        ];

        for mode in ["traditional", "fire"] {
            let overview = compute_retirement_overview(&plan, 5_000_000.0, mode, AS_OF);
            let start = overview.retirement_start_age.expect("retires");
            let year = overview.trajectory.iter().find(|p| p.age == start).unwrap();
            let budget = &overview.budget_breakdown.income_streams;
            assert_eq!(budget.len(), 3, "{mode}");
            assert_eq!(year.income_by_stream.len(), 3, "{mode}");
            for (line, paid) in budget.iter().zip(&year.income_by_stream) {
                assert_eq!(line.stream_id, paid.stream_id, "{mode}");
                assert!(paid.amount > 0.0, "{mode} {}", paid.stream_id);
                assert!(
                    (line.monthly_amount * 12.0 - paid.amount).abs() < 1e-6,
                    "{mode} {}: {} a month against {} a year",
                    paid.stream_id,
                    line.monthly_amount,
                    paid.amount
                );
            }
        }
    }

    #[test]
    fn trajectory_last_point_uses_end_of_year_portfolio() {
        let mut plan = base_plan();
        plan.personal.current_age = 30;
        plan.personal.target_retirement_age = 35;
        plan.personal.planning_horizon_age = 36;
        plan.investment.monthly_contribution = 1_000.0;
        plan.expenses.items[0].monthly_amount = 1_000_000.0;

        let overview = compute_retirement_overview(&plan, 0.0, "fire", AS_OF);
        let last = overview.trajectory.last().unwrap();

        assert!(
            last.portfolio_end > last.portfolio_start,
            "the terminal trajectory point should include the final year's growth and contributions"
        );
    }

    #[test]
    fn unreachable_required_capital_stays_unavailable_in_trajectory() {
        let mut plan = base_plan();
        plan.expenses.items[0].monthly_amount = f64::MAX / 4.0;

        let overview = compute_retirement_overview(&plan, 0.0, "fire", AS_OF);

        assert!(!overview.required_capital_reachable);
        assert!(
            overview
                .trajectory
                .iter()
                .all(|point| point.required_capital.is_none()),
            "unreachable plans must not render the required path as zero"
        );
    }

    #[test]
    fn required_additional_contribution_expands_until_feasible() {
        let mut plan = base_plan();
        plan.personal.current_age = 54;
        plan.personal.target_retirement_age = 55;
        plan.personal.planning_horizon_age = 56;
        plan.investment.monthly_contribution = 0.0;
        plan.investment.pre_retirement_annual_return = -0.50;

        // A year of saving that loses half its value: the first amount tried, a twelfth
        // of what retiring at 55 needs, is not enough.
        let required_capital = compute_required_capital(&plan, 55).unwrap();
        let additional =
            solve_required_additional_monthly(&plan, 0.0, required_capital, &payouts_by_age(&plan));
        assert!(additional > required_capital / 12.0);
        let mut adjusted = plan.clone();
        adjusted.investment.monthly_contribution += additional;
        let portfolio_at_goal = project_retirement(&adjusted, 0.0, AS_OF)
            .year_by_year
            .iter()
            .find(|snapshot| snapshot.age == plan.personal.target_retirement_age)
            .map(|snapshot| snapshot.portfolio_value)
            .unwrap_or(0.0);

        assert!(
            portfolio_at_goal >= required_capital * 0.999,
            "solver returned {}, but projected only {} toward {}",
            additional,
            portfolio_at_goal,
            required_capital
        );
        // And no more than it takes.
        assert!(portfolio_at_goal <= required_capital * 1.001);
    }

    #[test]
    fn required_glidepath_credits_remaining_contributions() {
        let mut with_contributions = base_plan();
        with_contributions.investment.monthly_contribution = 2_000.0;

        let mut without_contributions = with_contributions.clone();
        without_contributions.investment.monthly_contribution = 0.0;

        let with_overview =
            compute_retirement_overview(&with_contributions, 100_000.0, "fire", AS_OF);
        let without_overview =
            compute_retirement_overview(&without_contributions, 100_000.0, "fire", AS_OF);

        let with_required_today = with_overview
            .trajectory
            .first()
            .unwrap()
            .required_capital
            .expect("required glidepath should be available");
        let without_required_today = without_overview
            .trajectory
            .first()
            .unwrap()
            .required_capital
            .expect("required glidepath should be available");

        assert!(
            with_required_today < without_required_today,
            "planned future contributions should lower today's required glidepath balance"
        );
        assert!(
            (with_overview
                .trajectory
                .iter()
                .find(|pt| pt.age == with_contributions.personal.target_retirement_age)
                .unwrap()
                .required_capital
                .expect("target-age required capital should be available")
                - with_overview.required_capital_at_goal_age)
                .abs()
                < 0.01,
            "required glidepath should still meet the full target at retirement age"
        );
    }

    #[test]
    fn required_glidepath_balance_reaches_goal_with_planned_contributions() {
        let mut p = base_plan();
        p.investment.monthly_contribution = 500.0;
        let required_today = compute_retirement_overview(&p, 0.0, "traditional", AS_OF)
            .trajectory
            .first()
            .unwrap()
            .required_capital
            .expect("required glidepath should be available");

        let overview = compute_retirement_overview(&p, required_today, "traditional", AS_OF);
        let at_goal = overview.target_reconciliation.portfolio_at_target_nominal;

        assert!(
            (at_goal - overview.required_capital_at_goal_age).abs() < 0.01,
            "starting at the required glidepath balance should land exactly on the target: at_goal={}, target={}, required_today={}",
            at_goal,
            overview.required_capital_at_goal_age,
            required_today,
        );
    }

    #[test]
    fn traditional_overview_reports_depletion_window() {
        let mut p = base_plan();
        p.investment.monthly_contribution = 0.0;
        p.expenses.items[0].monthly_amount = 20_000.0;

        let overview = compute_retirement_overview(&p, 0.0, "traditional", AS_OF);

        assert_eq!(overview.analysis_mode, "traditional");
        assert_eq!(overview.success_status, "depleted");
        assert_eq!(overview.failure_age, overview.retirement_start_age);
        assert_eq!(
            overview.spending_shortfall_age,
            overview.retirement_start_age
        );
        // The first retirement year is already short, so no year is paid in full.
        assert_eq!(overview.funded_through_age, None);
    }

    #[test]
    fn traditional_overview_reports_funded_through_horizon_when_sustainable() {
        let p = base_plan();
        let overview = compute_retirement_overview(&p, 5_000_000.0, "traditional", AS_OF);

        assert_eq!(overview.analysis_mode, "traditional");
        assert!(matches!(
            overview.success_status.as_str(),
            "on_track" | "overfunded"
        ));
        assert_eq!(overview.failure_age, None);
        assert_eq!(
            overview.funded_through_age,
            Some(p.personal.planning_horizon_age)
        );
    }

    #[test]
    fn trajectory_uses_planned_expenses_when_available() {
        let mut plan = base_plan();
        plan.personal.target_retirement_age = 36;
        let overview = compute_retirement_overview(&plan, 1_000_000.0, "traditional", AS_OF);
        let fire_point = overview
            .trajectory
            .iter()
            .find(|point| point.phase == "fire")
            .expect("retirement point should exist");

        assert_eq!(
            fire_point.planned_expenses,
            Some(fire_point.annual_expenses)
        );
    }
    #[test]
    fn readiness_status_preserves_warnings_before_achieved() {
        let plan = base_plan();
        let fire = compute_retirement_overview(&plan, 5_000_000.0, "fire", AS_OF);
        assert_eq!(fire.status, "achieved");
        let traditional = compute_retirement_overview(&plan, 5_000_000.0, "traditional", AS_OF);
        assert_eq!(traditional.status, "on_track");
        let mut depleted_plan = plan.clone();
        depleted_plan.investment.monthly_contribution = 0.0;
        depleted_plan.expenses.items[0].monthly_amount = 20_000.0;
        let depleted = compute_retirement_overview(&depleted_plan, 0.0, "traditional", AS_OF);
        assert!(depleted.failure_age.is_some());
        assert_eq!(depleted.status, "off_track");
        let mut funded = plan;
        funded.income_streams.push(RetirementIncomeStream {
            applies_while_saving: None,
            id: "fund".into(),
            label: "Drawdown".into(),
            stream_type: StreamKind::DefinedContribution,
            start_age: 55,
            end_age: None,
            adjust_for_inflation: false,
            annual_growth_rate: None,
            monthly_amount: None,
            linked_account_id: None,
            current_value: Some(10_000.0),
            monthly_contribution: Some(0.0),
            accumulation_return: Some(0.0),
            payout_rate: Some(0.25),
            payout_mode: Some(PayoutMode::Drawdown),
            post_payout_return: Some(0.0),
        });
        let warning = compute_retirement_overview(&funded, 5_000_000.0, "fire", AS_OF);
        assert!(warning.failure_age.is_none());
        assert!(!warning.income_stream_exhaustion.is_empty());
        assert_eq!(warning.status, "at_risk");
    }
}
