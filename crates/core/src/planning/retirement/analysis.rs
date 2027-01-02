use std::collections::HashMap;

use rand::{rngs::StdRng, SeedableRng};
use rayon::prelude::*;

use super::dto::*;
use super::engine::*;
use super::model::*;
use super::timeline::{Timeline, YearDraw};

// ─── Monte Carlo ─────────────────────────────────────────────────────────────

pub fn run_monte_carlo(
    plan: &RetirementPlan,
    current_portfolio: f64,
    n_sims: u32,
) -> MonteCarloResult {
    run_monte_carlo_with_mode(plan, current_portfolio, n_sims, RetirementTimingMode::Fire)
}

pub fn run_monte_carlo_with_mode(
    plan: &RetirementPlan,
    current_portfolio: f64,
    n_sims: u32,
    mode: RetirementTimingMode,
) -> MonteCarloResult {
    run_monte_carlo_with_mode_and_seed(plan, current_portfolio, n_sims, mode, None)
}

/// The seed a simulation draws its market paths from unless it is given one. Path `k`
/// gets the same shocks year by year whatever the plan and however many paths run, so
/// two plans are compared on the same markets, path by path. It changes only together
/// with the way shocks are drawn.
pub const MARKET_PATH_SEED: u64 = 0x5745_414c_5448_0001;

/// One simulated path.
pub(super) struct SimulatedPath {
    /// The balance each year opens with.
    pub openings: Vec<f64>,
    /// What is left after the last year's spending.
    pub close: f64,
    /// The first age the balance met the amount retiring then needs.
    pub first_funded_age: Option<u32>,
    pub retired_at: Option<u32>,
    /// The first retirement year whose spending was not paid in full.
    pub first_unpaid_age: Option<u32>,
    /// The first saving year whose confirmed one-time bills were not paid in full. A
    /// later year going well does not undo it.
    pub first_unpaid_saving_age: Option<u32>,
    /// The years, saving or retired, whose spending was not paid in full.
    pub unpaid_years: u32,
    /// What those years left unpaid, each at its own year's prices on this path
    /// brought back to today's.
    pub unpaid_today: f64,
    /// `close` at the last year's prices on this path brought back to today's.
    pub close_today: f64,
}

impl SimulatedPath {
    /// Retired and paid every bill: what the success rate counts.
    fn paid_in_full(&self) -> bool {
        self.retired_at.is_some()
            && self.first_unpaid_age.is_none()
            && self.first_unpaid_saving_age.is_none()
    }

    pub(super) fn first_unpaid(&self) -> Option<u32> {
        match (self.first_unpaid_saving_age, self.first_unpaid_age) {
            (Some(saving), Some(retired)) => Some(saving.min(retired)),
            (saving, retired) => saving.or(retired),
        }
    }
}

/// Every path of a simulation, in order. Path `k` is seeded from `base_seed ^ k`, so
/// the paths do not depend on how many run or on which thread.
pub(super) fn simulate_paths(
    plan: &RetirementPlan,
    current_portfolio: f64,
    n_sims: u32,
    mode: RetirementTimingMode,
    base_seed: u64,
) -> Vec<SimulatedPath> {
    let inflation_rate = plan.investment.inflation_rate;
    let per_age_payouts = payouts_by_age(plan);
    (0..n_sims)
        .into_par_iter()
        .map(|sim_idx| {
            let sim_seed = splitmix64(base_seed ^ sim_idx as u64);
            let mut rng = StdRng::seed_from_u64(sim_seed);
            simulate_path(
                plan,
                current_portfolio,
                mode,
                &per_age_payouts,
                |mean, std_dev| {
                    sample_return_and_inflation(&mut rng, mean, std_dev, inflation_rate)
                },
            )
        })
        .collect()
}

/// One path from today to the plan's last age. `draw` gives each year's return and
/// inflation, from that year's mean return and its spread, after the year's decision
/// has been made.
pub(super) fn simulate_path(
    plan: &RetirementPlan,
    current_portfolio: f64,
    mode: RetirementTimingMode,
    per_age_payouts: &[HashMap<String, f64>],
    draw: impl FnMut(f64, f64) -> (f64, f64),
) -> SimulatedPath {
    simulate_path_years(plan, current_portfolio, mode, per_age_payouts, draw, |_| {})
}

/// `simulate_path`, handing each year to `record` as it is settled.
pub(super) fn simulate_path_years(
    plan: &RetirementPlan,
    current_portfolio: f64,
    mode: RetirementTimingMode,
    per_age_payouts: &[HashMap<String, f64>],
    mut draw: impl FnMut(f64, f64) -> (f64, f64),
    mut record: impl FnMut(MarketPathYear),
) -> SimulatedPath {
    // The first row's age: the age turned this calendar year.
    let current_age = plan.calendar().first_age;
    let target_fire_age = plan.personal.target_retirement_age;
    let planning_horizon_age = plan.personal.planning_horizon_age;
    let horizon_years = (planning_horizon_age as i32 - current_age as i32).max(1) as u32;
    let accumulation_mean = plan_accumulation_return(plan);
    let retirement_mean = plan_retirement_return(plan);
    let std_dev = plan.investment.annual_volatility;
    let annual_fee_rate = plan.investment.annual_investment_fee_rate;
    let glide_path = plan.investment.glide_path.as_ref();

    let mut timeline = Timeline::from_today(plan, current_portfolio);
    let mut first_funded_age: Option<u32> = None;
    let mut first_unpaid_age: Option<u32> = None;
    let mut first_unpaid_saving_age: Option<u32> = None;
    let mut openings = Vec::with_capacity(horizon_years as usize + 1);
    let mut cumulative_inflation = 1.0_f64;
    let mut payouts_at_retirement: Option<&HashMap<String, f64>> = None;
    let mut unpaid_years = 0_u32;
    let mut unpaid_today = 0.0_f64;
    let mut close_today = 0.0_f64;

    for i in 0..=horizon_years {
        let age = timeline.age();
        openings.push(timeline.total().max(0.0));

        if timeline.retired_at().is_none() {
            // Would retiring now pay every year? Judged on what this path holds and
            // has seen: its balances, its funds as their payments have left them, and
            // prices as they stand, carried on at the plan's inflation and returns.
            // The year about to be drawn plays no part. Asked only where the answer
            // is used: until the path is first funded, and where a plan waits to be.
            let waits_to_be_funded =
                matches!(mode, RetirementTimingMode::Fire) && age >= target_fire_age;
            let funded = (first_funded_age.is_none() || waits_to_be_funded)
                && opening_funds_retirement(
                    plan,
                    &timeline,
                    &per_age_payouts[i as usize],
                    Some(cumulative_inflation),
                );
            if first_funded_age.is_none() && funded {
                first_funded_age = Some(age);
            }
            if retirement_start_decision(mode, age, target_fire_age, funded).is_some() {
                timeline.retire();
                payouts_at_retirement = Some(&per_age_payouts[i as usize]);
            }
        }

        // A fund can start paying before this path reaches retirement, so the
        // depletion it carries starts at the fund's own start age. Until the
        // retirement decision picks a set of payouts, this year's set is the
        // right one: contributions stop at the earlier of the start age and
        // retirement either way.
        let payouts = payouts_at_retirement.unwrap_or(&per_age_payouts[i as usize]);
        timeline.open_due_funds();

        // Glide-path-blended return distribution for this year
        let (eff_mean, eff_std) = blended_return_params_mc(
            accumulation_mean,
            retirement_mean,
            std_dev,
            annual_fee_rate,
            current_age,
            timeline.retired_at().unwrap_or(target_fire_age),
            planning_horizon_age,
            glide_path,
            i,
            timeline.retired_at().is_some(),
        );
        let (annual_return, annual_inflation) = draw(eff_mean, eff_std);
        // A year that covers part of one earns, and sees prices rise, for that part.
        let year_fraction = timeline.year_fraction();
        let row_return = return_for_fraction(annual_return, year_fraction);
        let row_inflation = return_for_fraction(annual_inflation, year_fraction);

        // Nothing spends a fund's income in a saving year, but a fund paying
        // since 65 still has to be smaller, and its payout indexed, when
        // retirement begins at 70.
        let row = timeline.step(
            YearDraw {
                annual_return,
                cumulative_inflation: Some(cumulative_inflation),
                taken_whole: false,
            },
            Some(payouts),
        );
        // The same test as the main projection, so both call the same plan short.
        let unpaid = if is_material_shortfall(row.unpaid) {
            if timeline.retired_at().is_some() {
                first_unpaid_age.get_or_insert(age);
            } else {
                first_unpaid_saving_age.get_or_insert(age);
            }
            unpaid_years += 1;
            row.unpaid / cumulative_inflation
        } else {
            0.0
        };
        unpaid_today += unpaid;
        // A year's spending stands at that year's prices. What is left after it is the
        // next year's opening money, so it stands at prices after this year's rise.
        close_today = timeline.total().max(0.0) / (cumulative_inflation * (1.0 + row_inflation));
        record(MarketPathYear {
            age,
            retired: timeline.retired_at().is_some(),
            annual_return: row_return,
            annual_inflation: row_inflation,
            opening_today: openings[i as usize] / cumulative_inflation,
            planned_spending_today: row.planned_spending / cumulative_inflation,
            unpaid_today: unpaid,
            close_today,
        });

        cumulative_inflation *= 1.0 + row_inflation;
    }

    SimulatedPath {
        openings,
        close: timeline.total().max(0.0),
        first_funded_age,
        retired_at: timeline.retired_at(),
        first_unpaid_age,
        first_unpaid_saving_age,
        unpaid_years,
        unpaid_today,
        close_today,
    }
}

/// Market path `path` of a plan, year by year: the returns and inflation it drew and
/// what they did to the plan. It is the path a simulation of any size counts at that
/// place.
pub fn replay_market_path(
    plan: &RetirementPlan,
    current_portfolio: f64,
    mode: RetirementTimingMode,
    path: u32,
) -> Vec<MarketPathYear> {
    let inflation_rate = plan.investment.inflation_rate;
    let mut rng = StdRng::seed_from_u64(splitmix64(MARKET_PATH_SEED ^ path as u64));
    let mut years = Vec::new();
    simulate_path_years(
        plan,
        current_portfolio,
        mode,
        &payouts_by_age(plan),
        |mean, std_dev| sample_return_and_inflation(&mut rng, mean, std_dev, inflation_rate),
        |year| years.push(year),
    );
    years
}

/// Two plans on the same market paths: how each comes out, and on how many paths the
/// answer differs. Both start from the same money and decide when to retire the same
/// way.
pub fn compare_market_paths(
    saved: &RetirementPlan,
    proposal: &RetirementPlan,
    current_portfolio: f64,
    n_sims: u32,
    mode: RetirementTimingMode,
) -> PairedMarketRisk {
    let n_sims = n_sims.max(1);
    let saved_paths = simulate_paths(saved, current_portfolio, n_sims, mode, MARKET_PATH_SEED);
    let proposal_paths =
        simulate_paths(proposal, current_portfolio, n_sims, mode, MARKET_PATH_SEED);
    pair_market_paths(
        &saved_paths,
        saved.personal.target_retirement_age,
        &proposal_paths,
        proposal.personal.target_retirement_age,
    )
}

pub(super) fn pair_market_paths(
    saved: &[SimulatedPath],
    saved_goal_age: u32,
    proposal: &[SimulatedPath],
    proposal_goal_age: u32,
) -> PairedMarketRisk {
    let pairs = || saved.iter().zip(proposal);
    let count =
        |keep: fn(&(&SimulatedPath, &SimulatedPath)) -> bool| pairs().filter(keep).count() as u32;
    PairedMarketRisk {
        saved: summarize_market_paths(saved, saved_goal_age),
        proposal: summarize_market_paths(proposal, proposal_goal_age),
        gained: count(|(saved, proposal)| !saved.paid_in_full() && proposal.paid_in_full()),
        lost: count(|(saved, proposal)| saved.paid_in_full() && !proposal.paid_in_full()),
    }
}

fn summarize_market_paths(paths: &[SimulatedPath], goal_age: u32) -> MarketRiskSummary {
    let count = |keep: fn(&SimulatedPath, u32) -> bool| {
        paths.iter().filter(|path| keep(path, goal_age)).count() as u32
    };
    // The paths with spending left unpaid, smallest amount first. Their middle one is
    // the typical short path: its figures are the ones reported, and it is the path
    // offered to look at, so the two agree.
    let mut short: Vec<(u32, &SimulatedPath)> = (0..)
        .zip(paths)
        .filter(|(_, path)| path.unpaid_years > 0)
        .collect();
    short.sort_by(|(_, a), (_, b)| a.unpaid_today.total_cmp(&b.unpaid_today));
    let typical = short.get(short.len() / 2);
    // Each path is brought back to today's money at its own prices before the paths
    // are ranked: the middle close is a path's, not a mix of two.
    let mut closes: Vec<f64> = paths.iter().map(|path| path.close_today).collect();
    closes.sort_by(f64::total_cmp);

    MarketRiskSummary {
        paths: paths.len() as u32,
        on_time: count(|path, goal_age| path.retired_at.is_some_and(|age| age <= goal_age)),
        delayed: count(|path, goal_age| path.retired_at.is_some_and(|age| age > goal_age)),
        never_started: count(|path, _| path.retired_at.is_none()),
        paid_in_full: count(|path, _| path.paid_in_full()),
        with_unpaid: short.len() as u32,
        typical_first_unpaid_age: typical.and_then(|(_, path)| path.first_unpaid()),
        typical_unpaid_years: typical.map(|(_, path)| path.unpaid_years),
        typical_unpaid_today: typical.map(|(_, path)| path.unpaid_today),
        unpaid_path: typical.map(|(index, _)| *index),
        close_today: FinalPortfolioPercentiles {
            p10: percentile(&closes, 0.1),
            p25: percentile(&closes, 0.25),
            p50: percentile(&closes, 0.5),
            p75: percentile(&closes, 0.75),
            p90: percentile(&closes, 0.9),
        },
    }
}

pub fn run_monte_carlo_with_mode_and_seed(
    plan: &RetirementPlan,
    current_portfolio: f64,
    n_sims: u32,
    mode: RetirementTimingMode,
    seed: Option<u64>,
) -> MonteCarloResult {
    let n_sims = n_sims.max(1);
    // The first row's age: the age turned this calendar year.
    let current_age = plan.calendar().first_age;
    let horizon_years =
        (plan.personal.planning_horizon_age as i32 - current_age as i32).max(1) as u32;
    let base_seed = seed.unwrap_or(MARKET_PATH_SEED);
    let paths = simulate_paths(plan, current_portfolio, n_sims, mode, base_seed);

    let year_count = horizon_years as usize + 1;
    // Success: the path got to retire and every bill was paid, the confirmed one-time
    // ones before retirement included. Money running out with the last bill still pays
    // it, as in the main projection.
    let survived_count = paths.iter().filter(|path| path.paid_in_full()).count();
    // Only collect ages where FI target was genuinely reached. A FIRE path that never
    // got to retire did not reach it.
    let mut fire_ages: Vec<u32> = paths
        .iter()
        .filter_map(|path| {
            path.first_funded_age.filter(|_| {
                path.retired_at.is_some() || matches!(mode, RetirementTimingMode::Traditional)
            })
        })
        .collect();
    fire_ages.sort_unstable();

    let mut p10 = Vec::with_capacity(year_count);
    let mut p25 = Vec::with_capacity(year_count);
    let mut p50 = Vec::with_capacity(year_count);
    let mut p75 = Vec::with_capacity(year_count);
    let mut p90 = Vec::with_capacity(year_count);
    let mut age_axis = Vec::with_capacity(year_count);

    for i in 0..year_count {
        let mut vals: Vec<f64> = paths.iter().map(|path| path.openings[i]).collect();
        vals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        p10.push(percentile(&vals, 0.1));
        p25.push(percentile(&vals, 0.25));
        p50.push(percentile(&vals, 0.5));
        p75.push(percentile(&vals, 0.75));
        p90.push(percentile(&vals, 0.9));
        age_axis.push(current_age + i as u32);
    }

    // What is left after the last year's spending. The paths above hold the balance
    // each year opens with.
    let mut final_vals: Vec<f64> = paths.iter().map(|path| path.close).collect();
    final_vals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));

    // None when fewer than 50% of simulations reached FI (underfunded plan)
    let median_fire_age = if !fire_ages.is_empty() && fire_ages.len() * 2 >= n_sims as usize {
        Some(fire_ages[fire_ages.len() / 2])
    } else {
        None
    };

    MonteCarloResult {
        success_rate: survived_count as f64 / n_sims as f64,
        median_fire_age,
        percentiles: PercentilePaths {
            p10,
            p25,
            p50,
            p75,
            p90,
        },
        age_axis,
        final_portfolio_at_horizon: FinalPortfolioPercentiles {
            p10: percentile(&final_vals, 0.1),
            p25: percentile(&final_vals, 0.25),
            p50: percentile(&final_vals, 0.5),
            p75: percentile(&final_vals, 0.75),
            p90: percentile(&final_vals, 0.9),
        },
        n_simulations: n_sims,
    }
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e3779b97f4a7c15);
    let mut z = x;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
    z ^ (z >> 31)
}

// ─── Scenario Analysis ───────────────────────────────────────────────────────

pub fn run_scenario_analysis(
    plan: &RetirementPlan,
    current_portfolio: f64,
    as_of: chrono::NaiveDate,
) -> Vec<ScenarioResult> {
    run_scenario_analysis_with_mode(plan, current_portfolio, RetirementTimingMode::Fire, as_of)
}

pub fn run_scenario_analysis_with_mode(
    plan: &RetirementPlan,
    current_portfolio: f64,
    mode: RetirementTimingMode,
    as_of: chrono::NaiveDate,
) -> Vec<ScenarioResult> {
    let scenarios = [
        ("Pessimistic", -0.02_f64),
        ("Base case", 0.0_f64),
        ("Optimistic", 0.015_f64),
    ];

    scenarios
        .iter()
        .map(|(label, delta)| {
            let mut adjusted = plan.clone();
            adjusted.investment.pre_retirement_annual_return += delta;
            adjusted.investment.retirement_annual_return += delta;
            let proj = project_retirement_with_mode(&adjusted, current_portfolio, mode, as_of);
            let overview =
                compute_retirement_overview_with_mode(&adjusted, current_portfolio, mode, as_of);
            let portfolio_at_horizon = proj
                .year_by_year
                .last()
                .map(|s| s.portfolio_end_value)
                .unwrap_or(0.0);
            let success = matches!(overview.success_status.as_str(), "on_track" | "overfunded");
            ScenarioResult {
                label: label.to_string(),
                annual_return: plan_accumulation_return(&adjusted),
                fire_age: proj.fire_age,
                portfolio_at_horizon,
                funded_at_goal_age: overview.funded_at_goal_age,
                success,
                failure_age: overview.failure_age,
                spending_shortfall_age: overview.spending_shortfall_age,
                saving_shortfall_age: overview.saving_shortfall_age,
                year_by_year: proj.year_by_year,
            }
        })
        .collect()
}

// ─── Stress Tests ───────────────────────────────────────────────────────────

struct RiskLabPlanOutcome<'a> {
    /// The opening the plan retires on, when it does.
    retirement_opening: Option<Timeline<'a>>,
    fi_age: Option<u32>,
    retirement_start_age: Option<u32>,
    funded_at_goal_age: bool,
    shortfall_at_goal_age: f64,
    portfolio_at_horizon: f64,
    required_capital_at_goal_age: f64,
    failure_age: Option<u32>,
    spending_shortfall_age: Option<u32>,
    saving_shortfall_age: Option<u32>,
}

fn risk_lab_plan_outcome(
    plan: &RetirementPlan,
    current_portfolio: f64,
    mode: RetirementTimingMode,
    as_of: chrono::NaiveDate,
) -> RiskLabPlanOutcome<'_> {
    let mut required_capital_cache = RequiredCapitalCache::new();
    let (projection, retirement_opening) = project_to_retirement_opening(
        plan,
        current_portfolio,
        mode,
        &mut required_capital_cache,
        as_of,
    );
    let required_capital = required_capital_for(
        plan,
        plan.personal.target_retirement_age,
        &mut required_capital_cache,
    );
    let required_capital_value = required_capital.unwrap_or(0.0);
    let portfolio_at_goal = projection
        .year_by_year
        .iter()
        .find(|snap| snap.age == plan.personal.target_retirement_age)
        .map(|snap| snap.portfolio_value)
        .unwrap_or(0.0);
    let (failure_age, spending_shortfall_age) = unfunded_ages(&projection.year_by_year);

    RiskLabPlanOutcome {
        retirement_opening,
        fi_age: projection.fire_age,
        retirement_start_age: projection.retirement_start_age,
        funded_at_goal_age: required_capital.is_some_and(|target| portfolio_at_goal >= target),
        shortfall_at_goal_age: required_capital
            .map(|target| (target - portfolio_at_goal).max(0.0))
            .unwrap_or(0.0),
        portfolio_at_horizon: projection
            .year_by_year
            .last()
            .map(|snap| snap.portfolio_end_value)
            .unwrap_or(0.0),
        required_capital_at_goal_age: required_capital_value,
        failure_age,
        spending_shortfall_age,
        saving_shortfall_age: saving_shortfall_age(&projection.year_by_year),
    }
}

pub fn run_stress_tests(
    plan: &RetirementPlan,
    current_portfolio: f64,
    as_of: chrono::NaiveDate,
) -> Vec<StressTestResult> {
    run_stress_tests_with_mode(plan, current_portfolio, RetirementTimingMode::Fire, as_of)
}

pub fn run_stress_tests_with_mode(
    plan: &RetirementPlan,
    current_portfolio: f64,
    mode: RetirementTimingMode,
    as_of: chrono::NaiveDate,
) -> Vec<StressTestResult> {
    let baseline_outcome = risk_lab_plan_outcome(plan, current_portfolio, mode, as_of);
    let baseline = stress_outcome_from_plan_outcome(&baseline_outcome);
    let severity_base = baseline_outcome.required_capital_at_goal_age.max(1.0);

    // The 6 stress scenarios are independent, so run them across the rayon
    // pool instead of sequentially: this is ~N× faster on multi-core machines
    // and noticeably shortens the "What could break this plan?" spinner.
    type PlanMutator = fn(&mut RetirementPlan);
    let plan_stresses: [(StressTestId, &str, &str, StressCategory, PlanMutator); 5] = [
        (
            StressTestId::ReturnDrag,
            "Lower returns",
            "Pre-retirement and retirement returns are 2 percentage points lower.",
            StressCategory::Market,
            apply_return_drag_stress,
        ),
        (
            StressTestId::InflationShock,
            "Inflation shock",
            "General inflation is 1.5 percentage points higher.",
            StressCategory::Inflation,
            apply_inflation_shock_stress,
        ),
        (
            StressTestId::SpendingShock,
            "Higher spending",
            "Recurring retirement spending is 10% higher. One-time bills stay as entered.",
            StressCategory::Spending,
            apply_spending_shock_stress,
        ),
        (
            StressTestId::RetireEarlier,
            "Retire 2 years earlier",
            "Desired retirement age is moved two years earlier.",
            StressCategory::Timing,
            apply_retire_earlier_stress,
        ),
        (
            StressTestId::SaveLess,
            "Save less",
            "Monthly contributions are 25% lower.",
            StressCategory::Saving,
            apply_save_less_stress,
        ),
    ];

    let (mut specs, early_crash) = rayon::join(
        || {
            plan_stresses
                .par_iter()
                .map(|(id, label, description, category, mutate)| {
                    build_plan_stress(
                        id.clone(),
                        label,
                        description,
                        category.clone(),
                        plan,
                        current_portfolio,
                        mode,
                        &baseline,
                        severity_base,
                        *mutate,
                        as_of,
                    )
                })
                .collect::<Vec<_>>()
        },
        || build_early_crash_stress(plan, &baseline_outcome, &baseline, severity_base),
    );
    specs.push(early_crash);

    specs.sort_by(|a, b| {
        severity_rank(&b.severity)
            .cmp(&severity_rank(&a.severity))
            .then_with(|| {
                b.delta
                    .shortfall_at_goal_age
                    .partial_cmp(&a.delta.shortfall_at_goal_age)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
    });
    specs
}

#[allow(clippy::too_many_arguments)]
fn build_plan_stress<F>(
    id: StressTestId,
    label: &str,
    description: &str,
    category: StressCategory,
    plan: &RetirementPlan,
    current_portfolio: f64,
    mode: RetirementTimingMode,
    baseline: &StressOutcome,
    severity_base: f64,
    mutate: F,
    as_of: chrono::NaiveDate,
) -> StressTestResult
where
    F: FnOnce(&mut RetirementPlan),
{
    let mut stressed_plan = plan.clone();
    mutate(&mut stressed_plan);
    let outcome = risk_lab_plan_outcome(&stressed_plan, current_portfolio, mode, as_of);
    let stressed = stress_outcome_from_plan_outcome(&outcome);
    build_stress_result(
        id,
        label,
        description,
        category,
        baseline.clone(),
        stressed,
        severity_base,
    )
}

fn build_early_crash_stress(
    plan: &RetirementPlan,
    baseline_outcome: &RiskLabPlanOutcome<'_>,
    baseline: &StressOutcome,
    severity_base: f64,
) -> StressTestResult {
    let Some(opening) = &baseline_outcome.retirement_opening else {
        return build_stress_result(
            StressTestId::EarlyCrash,
            "Retire into a crash",
            "A 30% market drop happens in the first retirement year.",
            StressCategory::Market,
            baseline.clone(),
            baseline.clone(),
            severity_base,
        );
    };

    // From the opening the baseline retires on, so the crash is the same plan with one
    // year changed.
    let retirement_age = opening.age();
    let crash = crash_scenarios(plan, opening)
        .into_iter()
        .find(|s| s.label == "Crash Year 1 (-30%)");

    let stressed = match crash {
        Some(scenario) => StressOutcome {
            fi_age: baseline.fi_age,
            retirement_start_age: Some(retirement_age),
            funded_at_goal_age: baseline.funded_at_goal_age,
            shortfall_at_goal_age: baseline.shortfall_at_goal_age,
            portfolio_at_horizon: scenario.final_value,
            failure_age: scenario.failure_age,
            spending_shortfall_age: scenario.spending_shortfall_age,
            // The crash is in retirement: the saving years are the baseline's.
            saving_shortfall_age: baseline.saving_shortfall_age,
        },
        // Nothing is invested when retirement starts, so there is nothing to crash.
        None => baseline.clone(),
    };

    build_stress_result(
        StressTestId::EarlyCrash,
        "Retire into a crash",
        "A 30% market drop happens in the first retirement year.",
        StressCategory::Market,
        baseline.clone(),
        stressed,
        severity_base,
    )
}

fn build_stress_result(
    id: StressTestId,
    label: &str,
    description: &str,
    category: StressCategory,
    baseline: StressOutcome,
    stressed: StressOutcome,
    severity_base: f64,
) -> StressTestResult {
    let delta = StressDelta {
        fi_age_years: match (baseline.fi_age, stressed.fi_age) {
            (Some(base), Some(stress)) => Some(stress as i32 - base as i32),
            _ => None,
        },
        shortfall_at_goal_age: stressed.shortfall_at_goal_age - baseline.shortfall_at_goal_age,
        portfolio_at_horizon: stressed.portfolio_at_horizon - baseline.portfolio_at_horizon,
    };
    let severity = classify_stress(&baseline, &stressed, &delta, severity_base);

    StressTestResult {
        id,
        label: label.to_string(),
        description: description.to_string(),
        category,
        baseline,
        stressed,
        delta,
        severity,
    }
}

fn stress_outcome_from_plan_outcome(outcome: &RiskLabPlanOutcome) -> StressOutcome {
    StressOutcome {
        fi_age: outcome.fi_age,
        retirement_start_age: outcome.retirement_start_age,
        funded_at_goal_age: outcome.funded_at_goal_age,
        shortfall_at_goal_age: outcome.shortfall_at_goal_age,
        portfolio_at_horizon: outcome.portfolio_at_horizon,
        failure_age: outcome.failure_age,
        spending_shortfall_age: outcome.spending_shortfall_age,
        saving_shortfall_age: outcome.saving_shortfall_age,
    }
}

fn classify_stress(
    baseline: &StressOutcome,
    stressed: &StressOutcome,
    delta: &StressDelta,
    severity_base: f64,
) -> StressSeverity {
    let shortfall_increase = delta.shortfall_at_goal_age.max(0.0);
    if stressed.failure_age.is_some()
        || stressed.spending_shortfall_age.is_some()
        || stressed.saving_shortfall_age.is_some()
        || (baseline.fi_age.is_some() && stressed.fi_age.is_none())
        || delta.fi_age_years.is_some_and(|years| years >= 3)
        || shortfall_increase >= severity_base * 0.15
    {
        StressSeverity::High
    } else if delta.fi_age_years.is_some_and(|years| years >= 1)
        || shortfall_increase >= severity_base * 0.05
    {
        StressSeverity::Medium
    } else {
        StressSeverity::Low
    }
}

fn severity_rank(severity: &StressSeverity) -> u8 {
    match severity {
        StressSeverity::Low => 0,
        StressSeverity::Medium => 1,
        StressSeverity::High => 2,
    }
}

fn apply_return_drag_stress(plan: &mut RetirementPlan) {
    plan.investment.pre_retirement_annual_return -= 0.02;
    plan.investment.retirement_annual_return -= 0.02;
}

fn apply_inflation_shock_stress(plan: &mut RetirementPlan) {
    plan.investment.inflation_rate += 0.015;
}

fn apply_spending_shock_stress(plan: &mut RetirementPlan) {
    plan.expenses.scale_recurring(1.10);
}

fn apply_retire_earlier_stress(plan: &mut RetirementPlan) {
    plan.personal.target_retirement_age = plan
        .personal
        .target_retirement_age
        .saturating_sub(2)
        .max(plan.calendar().first_age);
}

fn apply_save_less_stress(plan: &mut RetirementPlan) {
    plan.investment.monthly_contribution *= 0.75;
}

// ─── Sequence of Returns Risk ────────────────────────────────────────────────

pub fn run_sorr(
    plan: &RetirementPlan,
    portfolio_at_fire: f64,
    retirement_start_age: u32,
) -> Vec<SorrScenario> {
    if portfolio_at_fire <= 0.0 {
        return vec![]; // SORR disabled when not funded
    }

    let calendar = plan.calendar();
    let resolved_payouts = resolve_plan_dc_payouts(
        &plan.income_streams,
        calendar,
        retirement_start_age,
        plan_accumulation_return(plan),
    );
    // A total and an age alone: the balance in the plan's mix, the funds as the plan
    // expects them.
    let opening = Timeline::from_hypothetical_capital(
        plan,
        retirement_start_age,
        portfolio_at_fire,
        &resolved_payouts,
    );
    crash_scenarios(plan, &opening)
}

/// The crash scenarios for a plan's own retirement, as the plan projects it.
///
/// The plan is projected once from today's balance to the opening it retires on, and
/// every scenario starts there: the balances by tax bucket and the funds as that year
/// begins. A total cannot be turned back into those, so `shown_start_age` and
/// `shown_balance`, which the caller has on screen, are only checked against the
/// projection. If they are no longer what it gives, nothing is run and the caller is
/// told the projection has changed.
///
/// Empty when the plan never retires or has nothing invested when it does.
pub fn run_sorr_from_projection(
    plan: &RetirementPlan,
    current_portfolio: f64,
    mode: RetirementTimingMode,
    as_of: chrono::NaiveDate,
    shown_start_age: u32,
    shown_balance: f64,
) -> crate::errors::Result<Vec<SorrScenario>> {
    let (_, opening) = project_to_retirement_opening(
        plan,
        current_portfolio,
        mode,
        &mut RequiredCapitalCache::new(),
        as_of,
    );
    let Some(opening) = opening else {
        return Ok(vec![]);
    };
    // Half a cent: the same balance, however it was rounded on the way here.
    if opening.age() != shown_start_age || (opening.total() - shown_balance).abs() > 0.005 {
        return Err(crate::errors::ValidationError::RetirementProjectionChanged.into());
    }
    Ok(crash_scenarios(plan, &opening))
}

/// The crash scenarios for a retirement that starts from `opening`, each from its own
/// copy of it.
pub(crate) fn crash_scenarios(plan: &RetirementPlan, opening: &Timeline) -> Vec<SorrScenario> {
    if opening.total() <= 0.0 {
        return vec![]; // Nothing is invested, so there is nothing to crash.
    }

    let retirement_start_age = opening.age();
    let resolved_payouts = resolve_plan_dc_payouts(
        &plan.income_streams,
        plan.calendar(),
        retirement_start_age,
        plan_accumulation_return(plan),
    );
    let r = plan_retirement_return(plan);
    // The plan's last age is a year of spending too, as in every other projection.
    let years =
        (plan.personal.planning_horizon_age + 1).saturating_sub(retirement_start_age) as usize;
    if years == 0 {
        return vec![];
    }

    let mut crash_year_1 = vec![r; years];
    crash_year_1[0] = -0.3;

    let mut crash_year_5 = vec![r; years];
    if years >= 5 {
        crash_year_5[4] = -0.3;
    }

    let mut double_crash = vec![r; years];
    double_crash[0] = -0.25;
    if years >= 5 {
        double_crash[4] = -0.2;
    }

    let mut lost_decade = vec![r; years];
    for year_return in lost_decade.iter_mut().take(10) {
        *year_return = 0.0;
    }

    let scenarios: Vec<(&str, Vec<f64>)> = vec![
        ("Base case", vec![r; years]),
        ("Crash Year 1 (-30%)", crash_year_1),
        ("Crash Year 5 (-30%)", crash_year_5),
        ("Double Crash", double_crash),
        ("Lost Decade", lost_decade),
    ];

    scenarios
        .into_iter()
        .map(|(label, returns)| {
            // Each scenario depletes its own funds; a shock year does not change
            // the draw, but the fund still has to have the money. A fund that started
            // paying before retirement arrives already part-drawn.
            let mut timeline = opening.clone();
            let mut path = Vec::with_capacity(years);
            let mut spending_shortfall_age = None;
            let mut failure_age = None;

            for &scenario_return in &returns {
                let age = timeline.age();
                path.push(timeline.total().max(0.0));
                timeline.open_due_funds();
                // Use the scenario's return but blend with glide path for the base-return component.
                // For non-base scenarios the shock return overrides the actual return for that year.
                let taken_whole = (scenario_return - r).abs() >= 1e-9;
                let annual_return = if taken_whole {
                    // shock or recovery year: the scenario's event, whole, even in a
                    // year that covers only part of one
                    scenario_return
                } else {
                    // "normal" year: use glide-path-adjusted mean
                    plan_blended_return(plan, timeline.year_index(), true, retirement_start_age)
                };
                let row = timeline.step(
                    YearDraw {
                        annual_return,
                        cumulative_inflation: None,
                        taken_whole,
                    },
                    Some(&resolved_payouts),
                );
                // The same test as the main projection, so both call the same plan short.
                if is_material_shortfall(row.unpaid) {
                    spending_shortfall_age.get_or_insert(age);
                    if row.close <= 0.0 {
                        failure_age.get_or_insert(age);
                    }
                }
            }
            SorrScenario {
                label: label.to_string(),
                returns,
                portfolio_path: path,
                final_value: timeline.total(),
                survived: spending_shortfall_age.is_none(),
                failure_age,
                spending_shortfall_age,
            }
        })
        .collect()
}

// ─── Sensitivity Analysis ────────────────────────────────────────────────────

pub fn run_sensitivity_analysis(
    plan: &RetirementPlan,
    current_portfolio: f64,
    as_of: chrono::NaiveDate,
) -> SensitivityResult {
    run_sensitivity_analysis_with_mode(plan, current_portfolio, RetirementTimingMode::Fire, as_of)
}

pub fn run_sensitivity_analysis_with_mode(
    plan: &RetirementPlan,
    current_portfolio: f64,
    mode: RetirementTimingMode,
    as_of: chrono::NaiveDate,
) -> SensitivityResult {
    let contribution_multipliers = [0.5_f64, 0.75, 1.0, 1.25, 1.5];
    let return_values = [0.04_f64, 0.05, 0.06, 0.07, 0.08, 0.09];

    let contribution_base = plan.investment.monthly_contribution;
    let contribution_rows: Vec<f64> = contribution_multipliers
        .iter()
        .map(|m| contribution_base * m)
        .collect();

    let fire_ages: Vec<Vec<Option<u32>>> = contribution_rows
        .iter()
        .map(|&contribution| {
            return_values
                .iter()
                .map(|&ret| {
                    let mut adjusted = plan.clone();
                    adjusted.investment.monthly_contribution = contribution;
                    adjusted.investment.pre_retirement_annual_return =
                        ret + adjusted.investment.annual_investment_fee_rate;
                    adjusted.investment.retirement_annual_return =
                        ret + adjusted.investment.annual_investment_fee_rate;
                    project_retirement_with_mode(&adjusted, current_portfolio, mode, as_of).fire_age
                })
                .collect()
        })
        .collect();

    SensitivityResult {
        contribution: SensitivityMatrix {
            contribution_rows,
            return_columns: return_values.to_vec(),
            fire_ages,
        },
    }
}

pub fn run_decision_sensitivity_matrix_with_mode(
    plan: &RetirementPlan,
    current_portfolio: f64,
    mode: RetirementTimingMode,
    map: DecisionSensitivityMap,
    as_of: chrono::NaiveDate,
) -> DecisionSensitivityMatrix {
    match map {
        DecisionSensitivityMap::ContributionReturn => {
            build_contribution_return_sensitivity(plan, current_portfolio, mode, as_of)
        }
        DecisionSensitivityMap::RetirementAgeSpending => {
            build_retirement_age_spending_sensitivity(plan, current_portfolio, mode, as_of)
        }
    }
}

fn build_contribution_return_sensitivity(
    plan: &RetirementPlan,
    current_portfolio: f64,
    mode: RetirementTimingMode,
    as_of: chrono::NaiveDate,
) -> DecisionSensitivityMatrix {
    let base_contribution = plan.investment.monthly_contribution;
    let base_net_return = plan_accumulation_return(plan);
    let contribution_values = contribution_axis(base_contribution);
    let return_values = return_axis(base_net_return);
    let baseline_row = return_values
        .iter()
        .position(|value| approx_eq(*value, base_net_return, 0.000_001));
    let baseline_column = contribution_values
        .iter()
        .position(|value| approx_eq(*value, base_contribution, 0.01));

    let cells = return_values
        .par_iter()
        .map(|&net_return| {
            contribution_values
                .par_iter()
                .map(|&contribution| {
                    let mut adjusted = plan.clone();
                    adjusted.investment.monthly_contribution = contribution;
                    apply_return_delta(&mut adjusted, net_return - base_net_return);
                    decision_cell_from_plan(&adjusted, current_portfolio, mode, as_of)
                })
                .collect()
        })
        .collect();

    DecisionSensitivityMatrix {
        row_label: "After-fee return".to_string(),
        column_label: "Monthly contribution".to_string(),
        row_labels: return_values
            .iter()
            .map(|value| format!("{:.1}%", value * 100.0))
            .collect(),
        column_labels: contribution_values
            .iter()
            .map(|value| format!("{:.0}", value))
            .collect(),
        row_values: return_values,
        column_values: contribution_values,
        cells,
        baseline_row,
        baseline_column,
    }
}

fn build_retirement_age_spending_sensitivity(
    plan: &RetirementPlan,
    current_portfolio: f64,
    mode: RetirementTimingMode,
    as_of: chrono::NaiveDate,
) -> DecisionSensitivityMatrix {
    let base_retirement_age = plan.personal.target_retirement_age;
    let base_monthly_spending = active_monthly_expense_today(plan, base_retirement_age);
    let spending_values = spending_axis(base_monthly_spending);
    let retirement_age_values = retirement_age_axis(plan);
    let baseline_row = spending_values
        .iter()
        .position(|value| approx_eq(*value, base_monthly_spending, 0.01));
    let baseline_column = retirement_age_values
        .iter()
        .position(|value| *value as u32 == base_retirement_age);

    let cells = spending_values
        .par_iter()
        .map(|&monthly_spending| {
            retirement_age_values
                .par_iter()
                .map(|&retirement_age| {
                    let mut adjusted = plan.clone();
                    adjusted.personal.target_retirement_age = retirement_age as u32;
                    set_total_monthly_expense(
                        &mut adjusted.expenses,
                        base_monthly_spending,
                        monthly_spending,
                    );
                    decision_cell_from_plan(&adjusted, current_portfolio, mode, as_of)
                })
                .collect()
        })
        .collect();

    DecisionSensitivityMatrix {
        row_label: "Monthly spending".to_string(),
        column_label: "Retirement age".to_string(),
        row_labels: spending_values
            .iter()
            .map(|value| format!("{:.0}", value))
            .collect(),
        column_labels: retirement_age_values
            .iter()
            .map(|value| format!("{value}"))
            .collect(),
        row_values: spending_values,
        column_values: retirement_age_values,
        cells,
        baseline_row,
        baseline_column,
    }
}

fn decision_cell_from_plan(
    plan: &RetirementPlan,
    current_portfolio: f64,
    mode: RetirementTimingMode,
    as_of: chrono::NaiveDate,
) -> DecisionSensitivityCell {
    let outcome = risk_lab_plan_outcome(plan, current_portfolio, mode, as_of);
    let target_factor = inflation_factor_to_age(plan, plan.personal.target_retirement_age);
    let horizon_factor = inflation_factor_to_age(plan, plan.personal.planning_horizon_age);
    DecisionSensitivityCell {
        fi_age: outcome.fi_age,
        retirement_start_age: outcome.retirement_start_age,
        funded_at_goal_age: outcome.funded_at_goal_age,
        shortfall_at_goal_age: outcome.shortfall_at_goal_age / target_factor,
        portfolio_at_horizon: outcome.portfolio_at_horizon / horizon_factor,
        saving_shortfall_age: outcome.saving_shortfall_age,
    }
}

fn inflation_factor_to_age(plan: &RetirementPlan, age: u32) -> f64 {
    bounded_inflation_factor(
        plan.investment.inflation_rate,
        plan.calendar().years_until(age),
    )
}

fn apply_return_delta(plan: &mut RetirementPlan, delta: f64) {
    plan.investment.pre_retirement_annual_return =
        (plan.investment.pre_retirement_annual_return + delta).max(-0.99);
    plan.investment.retirement_annual_return =
        (plan.investment.retirement_annual_return + delta).max(-0.99);
}

fn contribution_axis(base: f64) -> Vec<f64> {
    if base <= 0.0 {
        return vec![0.0, 500.0, 1_000.0, 1_500.0, 2_000.0];
    }

    let mut values = Vec::with_capacity(5);
    for multiplier in [0.6_f64, 0.8, 1.0, 1.2, 1.4] {
        let value = if approx_eq(multiplier, 1.0, 0.000_001) {
            base
        } else {
            round_money_axis(base * multiplier)
        };
        push_unique_axis_value(&mut values, value);
    }
    fill_money_axis(&mut values, base);
    values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    values
}

fn return_axis(base: f64) -> Vec<f64> {
    [-0.02_f64, -0.01, 0.0, 0.01, 0.02]
        .iter()
        .map(|delta| (base + delta).max(-0.95))
        .collect()
}

fn spending_axis(base: f64) -> Vec<f64> {
    if base <= 0.0 {
        return vec![0.0, 1_000.0, 2_000.0, 3_000.0, 4_000.0];
    }

    let mut values = Vec::with_capacity(5);
    for multiplier in [0.8_f64, 0.9, 1.0, 1.1, 1.2] {
        let value = if approx_eq(multiplier, 1.0, 0.000_001) {
            base
        } else {
            round_money_axis(base * multiplier)
        };
        push_unique_axis_value(&mut values, value);
    }
    fill_money_axis(&mut values, base);
    values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    values
}

fn retirement_age_axis(plan: &RetirementPlan) -> Vec<f64> {
    let target = plan.personal.target_retirement_age as i32;
    let min_age = plan.calendar().first_age as i32;
    let max_age = plan.personal.planning_horizon_age as i32;
    let mut values = Vec::with_capacity(5);
    for offset in [-3_i32, -1, 0, 2, 4] {
        let age = (target + offset).clamp(min_age, max_age);
        if !values.contains(&age) {
            values.push(age);
        }
    }
    let mut next = target;
    while values.len() < 5 && next < max_age {
        next += 1;
        if !values.contains(&next) {
            values.push(next);
        }
    }
    let mut prev = target;
    while values.len() < 5 && prev > min_age {
        prev -= 1;
        if !values.contains(&prev) {
            values.push(prev);
        }
    }
    values.sort_unstable();
    values.into_iter().map(f64::from).collect()
}

fn active_monthly_expense_today(plan: &RetirementPlan, age: u32) -> f64 {
    plan.expenses
        .all_buckets()
        .into_iter()
        .filter(|(bucket, _)| {
            !bucket.is_single_year()
                && bucket.start_age.is_none_or(|start| age >= start)
                && bucket.end_age.is_none_or(|end| age < end)
        })
        .map(|(bucket, _)| bucket.monthly_amount)
        .sum()
}

fn set_total_monthly_expense(expenses: &mut ExpenseBudget, base_total: f64, target_total: f64) {
    if base_total > 0.0 {
        // The axis is recurring spending. A one-time bill stays the amount entered.
        expenses.scale_recurring(target_total / base_total);
        return;
    }

    // Nothing is planned at this age, so there is nothing to scale. Expenses that start
    // later keep their amounts beside the one being tried.
    expenses.items.push(ExpenseBucket {
        applies_while_saving: None,
        id: None,
        label: None,
        monthly_amount: target_total,
        inflation_rate: None,
        start_age: None,
        end_age: None,
        essential: Some(true),
    });
}

fn round_money_axis(value: f64) -> f64 {
    let step = if value.abs() >= 1_000.0 { 100.0 } else { 50.0 };
    (value / step).round() * step
}

fn push_unique_axis_value(values: &mut Vec<f64>, value: f64) {
    if !values
        .iter()
        .any(|existing| approx_eq(*existing, value, 0.01))
    {
        values.push(value.max(0.0));
    }
}

fn fill_money_axis(values: &mut Vec<f64>, base: f64) {
    let step = round_money_axis((base.abs() * 0.2).max(100.0)).max(100.0);
    let mut next = base + step;
    while values.len() < 5 {
        push_unique_axis_value(values, round_money_axis(next));
        next += step;
    }
}

fn approx_eq(left: f64, right: f64, epsilon: f64) -> bool {
    (left - right).abs() <= epsilon
}

#[cfg(test)]
mod tests {
    const AS_OF: chrono::NaiveDate = chrono::NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
    use super::*;

    #[test]
    fn trying_a_spending_level_keeps_expenses_that_start_later() {
        let mut expenses = ExpenseBudget {
            items: vec![ExpenseBucket {
                applies_while_saving: None,
                id: Some("care".into()),
                label: None,
                monthly_amount: 4_000.0,
                inflation_rate: None,
                start_age: Some(75),
                end_age: None,
                essential: None,
            }],
        };

        set_total_monthly_expense(&mut expenses, 0.0, 1_000.0);

        assert_eq!(expenses.items.len(), 2);
        assert_eq!(expenses.items[0].monthly_amount, 4_000.0);
        assert_eq!(expenses.items[1].monthly_amount, 1_000.0);
        assert_eq!(expenses.items[1].start_age, None);
    }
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
    fn monte_carlo_success_rate_in_range() {
        let p = base_plan();
        let result = run_monte_carlo(&p, 100_000.0, 500);
        assert!(result.success_rate >= 0.0 && result.success_rate <= 1.0);
        assert_eq!(result.n_simulations, 500);
        assert_eq!(result.age_axis.first(), Some(&p.personal.current_age));
        assert_eq!(
            result.age_axis.last(),
            Some(&p.personal.planning_horizon_age)
        );
    }

    #[test]
    fn seeded_monte_carlo_is_stable() {
        let p = base_plan();
        let a = run_monte_carlo_with_mode_and_seed(
            &p,
            100_000.0,
            100,
            RetirementTimingMode::Fire,
            Some(42),
        );
        let b = run_monte_carlo_with_mode_and_seed(
            &p,
            100_000.0,
            100,
            RetirementTimingMode::Fire,
            Some(42),
        );

        assert_eq!(a.success_rate, b.success_rate);
        assert_eq!(a.median_fire_age, b.median_fire_age);
        assert_eq!(a.percentiles.p10, b.percentiles.p10);
        assert_eq!(a.percentiles.p50, b.percentiles.p50);
        assert_eq!(
            a.final_portfolio_at_horizon.p10,
            b.final_portfolio_at_horizon.p10
        );
    }

    #[test]
    fn monte_carlo_clamps_zero_simulations_to_one() {
        let p = base_plan();
        let result = run_monte_carlo_with_mode_and_seed(
            &p,
            100_000.0,
            0,
            RetirementTimingMode::Fire,
            Some(42),
        );

        assert_eq!(result.n_simulations, 1);
        assert_eq!(result.age_axis.first(), Some(&p.personal.current_age));
        assert_eq!(
            result.age_axis.last(),
            Some(&p.personal.planning_horizon_age)
        );
    }

    #[test]
    fn monte_carlo_accepts_zero_volatility() {
        let mut p = base_plan();
        p.investment.annual_volatility = 0.0;

        let result = run_monte_carlo_with_mode_and_seed(
            &p,
            100_000.0,
            25,
            RetirementTimingMode::Fire,
            Some(42),
        );

        assert_eq!(result.n_simulations, 25);
        assert!(result.success_rate >= 0.0 && result.success_rate <= 1.0);
    }

    #[test]
    fn sorr_produces_five_scenarios() {
        let p = base_plan();
        let scenarios = run_sorr(&p, 900_000.0, p.personal.target_retirement_age);
        assert_eq!(scenarios.len(), 5);
        assert_eq!(scenarios[0].label, "Base case");
        // Base scenario should survive with a healthy portfolio
        assert!(scenarios[0].survived);
    }

    #[test]
    fn sensitivity_dimensions() {
        let p = base_plan();
        let result = run_sensitivity_analysis(&p, 100_000.0, AS_OF);
        assert_eq!(result.contribution.contribution_rows.len(), 5);
        assert_eq!(result.contribution.return_columns.len(), 6);
        assert_eq!(result.contribution.fire_ages.len(), 5);
    }

    #[test]
    fn decision_sensitivity_returns_two_outcome_grids() {
        let p = base_plan();
        let contribution_return = run_decision_sensitivity_matrix_with_mode(
            &p,
            100_000.0,
            RetirementTimingMode::Fire,
            DecisionSensitivityMap::ContributionReturn,
            AS_OF,
        );
        let retirement_age_spending = run_decision_sensitivity_matrix_with_mode(
            &p,
            100_000.0,
            RetirementTimingMode::Fire,
            DecisionSensitivityMap::RetirementAgeSpending,
            AS_OF,
        );

        assert_eq!(contribution_return.row_values.len(), 5);
        assert_eq!(contribution_return.column_values.len(), 5);
        assert_eq!(contribution_return.cells.len(), 5);
        assert!(contribution_return.cells.iter().all(|row| row.len() == 5));
        assert_eq!(retirement_age_spending.row_values.len(), 5);
        assert_eq!(retirement_age_spending.column_values.len(), 5);
        assert_eq!(retirement_age_spending.cells.len(), 5);
        assert!(retirement_age_spending
            .cells
            .iter()
            .all(|row| row.len() == 5));
    }

    #[test]
    fn decision_sensitivity_highlights_baseline_cell() {
        let p = base_plan();
        let contribution_return = run_decision_sensitivity_matrix_with_mode(
            &p,
            100_000.0,
            RetirementTimingMode::Fire,
            DecisionSensitivityMap::ContributionReturn,
            AS_OF,
        );
        let retirement_age_spending = run_decision_sensitivity_matrix_with_mode(
            &p,
            100_000.0,
            RetirementTimingMode::Fire,
            DecisionSensitivityMap::RetirementAgeSpending,
            AS_OF,
        );

        assert_eq!(contribution_return.baseline_row, Some(2));
        assert_eq!(contribution_return.baseline_column, Some(2));
        assert_eq!(retirement_age_spending.baseline_row, Some(2));
        assert_eq!(retirement_age_spending.baseline_column, Some(2));
    }

    #[test]
    fn spending_axis_leaves_out_a_one_time_bill() {
        let p = base_plan();
        let at = p.personal.target_retirement_age;
        let mut with_bill = p.clone();
        with_bill.expenses.items.push(ExpenseBucket {
            monthly_amount: 10_000.0,
            start_age: Some(at),
            end_age: Some(at + 1),
            ..p.expenses.items[0].clone()
        });
        let axis = |plan: &RetirementPlan| {
            run_decision_sensitivity_matrix_with_mode(
                plan,
                100_000.0,
                RetirementTimingMode::Fire,
                DecisionSensitivityMap::RetirementAgeSpending,
                AS_OF,
            )
            .row_values
        };

        assert_eq!(axis(&with_bill), axis(&p));
    }

    #[test]
    fn decision_sensitivity_baseline_matches_overview() {
        let p = base_plan();
        let contribution_return = run_decision_sensitivity_matrix_with_mode(
            &p,
            100_000.0,
            RetirementTimingMode::Fire,
            DecisionSensitivityMap::ContributionReturn,
            AS_OF,
        );
        let overview =
            compute_retirement_overview_with_mode(&p, 100_000.0, RetirementTimingMode::Fire, AS_OF);
        let expected_horizon = overview
            .trajectory
            .last()
            .map(|point| point.portfolio_end)
            .unwrap_or(0.0)
            / inflation_factor_to_age(&p, p.personal.planning_horizon_age);
        let cell = &contribution_return.cells[contribution_return.baseline_row.unwrap()]
            [contribution_return.baseline_column.unwrap()];

        assert_eq!(cell.fi_age, overview.fi_age);
        assert!((cell.portfolio_at_horizon - expected_horizon).abs() < 0.01);
    }

    #[test]
    fn stress_tests_return_expected_presets() {
        let p = base_plan();
        let stresses = run_stress_tests(&p, 100_000.0, AS_OF);
        let mut ids: Vec<_> = stresses.iter().map(|s| s.id.clone()).collect();
        ids.sort_by_key(|id| format!("{:?}", id));

        assert_eq!(stresses.len(), 6);
        assert!(ids.contains(&StressTestId::ReturnDrag));
        assert!(ids.contains(&StressTestId::InflationShock));
        assert!(ids.contains(&StressTestId::SpendingShock));
        assert!(ids.contains(&StressTestId::RetireEarlier));
        assert!(ids.contains(&StressTestId::SaveLess));
        assert!(ids.contains(&StressTestId::EarlyCrash));
    }

    #[test]
    fn stress_deltas_use_same_baseline() {
        let p = base_plan();
        let stresses = run_stress_tests(&p, 100_000.0, AS_OF);
        let baseline_shortfall = stresses[0].baseline.shortfall_at_goal_age;
        let baseline_horizon = stresses[0].baseline.portfolio_at_horizon;

        for stress in stresses {
            assert_eq!(stress.baseline.shortfall_at_goal_age, baseline_shortfall);
            assert_eq!(stress.baseline.portfolio_at_horizon, baseline_horizon);
            assert!(
                (stress.delta.shortfall_at_goal_age
                    - (stress.stressed.shortfall_at_goal_age
                        - stress.baseline.shortfall_at_goal_age))
                    .abs()
                    < 0.01
            );
            assert!(
                (stress.delta.portfolio_at_horizon
                    - (stress.stressed.portfolio_at_horizon
                        - stress.baseline.portfolio_at_horizon))
                    .abs()
                    < 0.01
            );
        }
    }

    #[test]
    fn early_crash_is_neutral_when_fire_plan_does_not_retire() {
        let mut p = base_plan();
        p.investment.monthly_contribution = 0.0;
        let stresses = run_stress_tests_with_mode(&p, 0.0, RetirementTimingMode::Fire, AS_OF);
        let early_crash = stresses
            .iter()
            .find(|stress| stress.id == StressTestId::EarlyCrash)
            .expect("early crash stress should be returned");

        assert_eq!(early_crash.baseline.retirement_start_age, None);
        assert_eq!(early_crash.stressed.retirement_start_age, None);
        assert_eq!(early_crash.delta.fi_age_years, None);
        assert_eq!(early_crash.delta.shortfall_at_goal_age, 0.0);
        assert_eq!(early_crash.delta.portfolio_at_horizon, 0.0);
        assert_eq!(early_crash.severity, StressSeverity::Low);
    }

    #[test]
    fn stress_mutators_change_only_intended_inputs() {
        let p = base_plan();

        let mut actual = p.clone();
        apply_return_drag_stress(&mut actual);
        let mut expected = p.clone();
        expected.investment.pre_retirement_annual_return -= 0.02;
        expected.investment.retirement_annual_return -= 0.02;
        assert_eq!(actual, expected);

        let mut actual = p.clone();
        apply_inflation_shock_stress(&mut actual);
        let mut expected = p.clone();
        expected.investment.inflation_rate += 0.015;
        assert_eq!(actual, expected);

        let mut actual = p.clone();
        apply_spending_shock_stress(&mut actual);
        let mut expected = p.clone();
        for item in expected
            .expenses
            .items
            .iter_mut()
            .filter(|item| !item.is_single_year())
        {
            item.monthly_amount *= 1.10;
        }
        assert_eq!(actual, expected);

        let mut actual = p.clone();
        apply_retire_earlier_stress(&mut actual);
        let mut expected = p.clone();
        expected.personal.target_retirement_age =
            (expected.personal.target_retirement_age.saturating_sub(2))
                .max(expected.personal.current_age);
        assert_eq!(actual, expected);

        let mut actual = p.clone();
        apply_save_less_stress(&mut actual);
        let mut expected = p.clone();
        expected.investment.monthly_contribution *= 0.75;
        assert_eq!(actual, expected);
    }

    #[test]
    fn severe_stress_is_classified_high() {
        let baseline = StressOutcome {
            fi_age: Some(55),
            retirement_start_age: Some(55),
            funded_at_goal_age: true,
            shortfall_at_goal_age: 0.0,
            portfolio_at_horizon: 100_000.0,
            failure_age: None,
            spending_shortfall_age: None,
            saving_shortfall_age: None,
        };
        let stressed = StressOutcome {
            fi_age: Some(59),
            retirement_start_age: Some(59),
            funded_at_goal_age: false,
            shortfall_at_goal_age: 200_000.0,
            portfolio_at_horizon: 0.0,
            failure_age: None,
            spending_shortfall_age: None,
            saving_shortfall_age: None,
        };
        let delta = StressDelta {
            fi_age_years: Some(4),
            shortfall_at_goal_age: 200_000.0,
            portfolio_at_horizon: -100_000.0,
        };

        assert_eq!(
            classify_stress(&baseline, &stressed, &delta, 1_000_000.0),
            StressSeverity::High
        );
    }

    #[test]
    fn sorr_uses_retirement_start_age() {
        let p = base_plan();
        // SORR at age 50 (early retirement) vs 55 (target age)
        let sorr_50 = run_sorr(&p, 900_000.0, 50);
        let sorr_55 = run_sorr(&p, 900_000.0, 55);
        // Earlier retirement -> longer withdrawal period -> more data points
        assert!(
            sorr_50[0].portfolio_path.len() > sorr_55[0].portfolio_path.len(),
            "SORR at 50 should have longer path ({}) than at 55 ({})",
            sorr_50[0].portfolio_path.len(),
            sorr_55[0].portfolio_path.len(),
        );
    }

    #[test]
    fn sorr_does_not_extend_past_planning_horizon() {
        let mut p = base_plan();
        p.personal.target_retirement_age = 89;
        p.personal.planning_horizon_age = 90;

        let scenarios = run_sorr(&p, 900_000.0, 89);

        assert_eq!(scenarios.len(), 5);
        assert!(scenarios.iter().all(|scenario| scenario.returns.len() == 2));
        assert!(scenarios
            .iter()
            .all(|scenario| scenario.portfolio_path.len() == 2));
    }

    #[test]
    fn sorr_without_a_crash_matches_the_plan() {
        let mut p = base_plan();
        p.personal.current_age = p.personal.target_retirement_age;
        let mode = RetirementTimingMode::Traditional;

        let mut unfunded = false;
        for portfolio in [300_000.0, 900_000.0, 2_000_000.0] {
            let projection = project_retirement_with_mode(&p, portfolio, mode, AS_OF);
            let base = &run_sorr(&p, portfolio, p.personal.target_retirement_age)[0];
            let last = projection.year_by_year.last().unwrap();
            assert_eq!(last.age, p.personal.planning_horizon_age);
            assert!(approx_eq(base.final_value, last.portfolio_end_value, 0.01));
            let (failure_age, shortfall_age) = unfunded_ages(&projection.year_by_year);
            assert_eq!(base.failure_age, failure_age);
            assert_eq!(base.spending_shortfall_age, shortfall_age);
            assert_eq!(base.survived, shortfall_age.is_none());
            unfunded |= !base.survived;
        }
        assert!(unfunded, "one portfolio should run short");

        // A bill due only in the last year counts too.
        p.expenses.items[0].start_age = Some(p.personal.planning_horizon_age);
        p.expenses.items[0].monthly_amount = 1_000_000.0;
        let base = &run_sorr(&p, 900_000.0, p.personal.target_retirement_age)[0];
        assert!(!base.survived);
        assert_eq!(
            base.spending_shortfall_age,
            Some(p.personal.planning_horizon_age)
        );
    }

    #[test]
    fn sorr_covers_a_retirement_that_starts_at_the_horizon() {
        let mut p = base_plan();
        p.personal.target_retirement_age = 90;
        p.personal.planning_horizon_age = 90;

        let scenarios = run_sorr(&p, 900_000.0, 90);

        assert_eq!(scenarios.len(), 5);
        assert!(scenarios.iter().all(|scenario| scenario.returns.len() == 1));
    }

    #[test]
    fn sorr_does_not_add_recovery_premium_after_stress_years() {
        let p = base_plan();
        let normal_return = plan_retirement_return(&p);

        let scenarios = run_sorr(&p, 900_000.0, p.personal.target_retirement_age);

        assert!(scenarios[1].returns.iter().skip(1).all(|value| approx_eq(
            *value,
            normal_return,
            0.000_001
        )));
        assert!(scenarios[4].returns.iter().skip(10).all(|value| approx_eq(
            *value,
            normal_return,
            0.000_001
        )));
    }

    /// Retire today for two years of 12,000 spending. Nothing grows and prices
    /// stay put, so every path is the same and can be summed by hand.
    fn two_year_plan() -> RetirementPlan {
        let mut p = base_plan();
        p.personal.current_age = 65;
        p.personal.target_retirement_age = 65;
        p.personal.planning_horizon_age = 66;
        p.expenses.items[0].monthly_amount = 1_000.0;
        p.expenses.items[0].inflation_rate = Some(0.0);
        p.investment.pre_retirement_annual_return = 0.0;
        p.investment.retirement_annual_return = 0.0;
        p.investment.annual_volatility = 0.0;
        p.investment.inflation_rate = 0.0;
        p.investment.monthly_contribution = 0.0;
        p
    }

    /// Each spending row of the map is the plan with its recurring spending edited to
    /// that amount and nothing else changed.
    #[test]
    fn spending_map_rows_match_editing_recurring_spending() {
        // 12,000 a year for two years, and a 6,000 bill in the second.
        let mut p = two_year_plan();
        p.expenses.items.push(ExpenseBucket {
            monthly_amount: 500.0,
            start_age: Some(66),
            end_age: Some(67),
            ..p.expenses.items[0].clone()
        });
        let mode = RetirementTimingMode::Traditional;
        let map = build_retirement_age_spending_sensitivity(&p, 30_000.0, mode, AS_OF);
        let column = map.baseline_column.expect("the plan's own retirement age");
        assert!(map.row_values.contains(&800.0) && map.row_values.contains(&1_200.0));

        for (row, &monthly) in map.row_values.iter().enumerate() {
            let mut edited = p.clone();
            edited.expenses.items[0].monthly_amount = monthly;
            let direct = decision_cell_from_plan(&edited, 30_000.0, mode, AS_OF);
            let cell = &map.cells[row][column];
            assert_eq!(
                (cell.portfolio_at_horizon, cell.shortfall_at_goal_age),
                (direct.portfolio_at_horizon, direct.shortfall_at_goal_age),
                "{monthly} a month"
            );
        }
        // 30,000 less two years of 9,600 and the 6,000 bill.
        let at_800 = map.row_values.iter().position(|v| *v == 800.0).unwrap();
        assert_eq!(map.cells[at_800][column].portfolio_at_horizon, 4_800.0);
    }

    fn two_year_monte_carlo(p: &RetirementPlan, portfolio: f64) -> MonteCarloResult {
        run_monte_carlo_with_mode_and_seed(
            p,
            portfolio,
            200,
            RetirementTimingMode::Traditional,
            Some(42),
        )
    }

    #[test]
    fn monte_carlo_counts_a_plan_that_income_pays_for() {
        let mut p = two_year_plan();
        p.income_streams = serde_json::from_value(serde_json::json!([{
            "id": "pension",
            "label": "Pension",
            "streamType": "db",
            "startAge": 65,
            "adjustForInflation": false,
            "monthlyAmount": 1000.0
        }]))
        .unwrap();

        let result = two_year_monte_carlo(&p, 0.0);

        assert_eq!(result.success_rate, 1.0);
        assert_eq!(result.final_portfolio_at_horizon.p50, 0.0);
    }

    #[test]
    fn monte_carlo_lets_the_money_run_out_with_the_last_bill() {
        let p = two_year_plan();

        let exact = two_year_monte_carlo(&p, 24_000.0);
        assert_eq!(exact.success_rate, 1.0);
        assert!(approx_eq(exact.final_portfolio_at_horizon.p50, 0.0, 0.01));

        // One bill short: 6,000 of the last year's 12,000 goes unpaid.
        let short = two_year_monte_carlo(&p, 18_000.0);
        assert_eq!(short.success_rate, 0.0);
    }

    /// Every calculation judges the same plan by the same rule, also at the cents either
    /// side of exactly enough.
    #[test]
    fn every_calculation_agrees_at_the_edge_of_enough() {
        use super::super::dto::compute_retirement_overview;

        // Two years of 12,000 with no growth.
        let flat = two_year_plan();
        // 25 years of spending while the money grows at 3%.
        let mut growing = two_year_plan();
        growing.personal.planning_horizon_age = 89;
        growing.expenses.items[0].monthly_amount = 3_000.05;
        growing.investment.retirement_annual_return = 0.03;
        // Withdrawals taxed at different rates by account.
        let mut taxed = two_year_plan();
        taxed.expenses.items[0].monthly_amount = 1_000.23;
        taxed.tax = Some(TaxProfile {
            taxable_withdrawal_rate: 0.15,
            tax_deferred_withdrawal_rate: 0.30,
            tax_free_withdrawal_rate: 0.0,
            early_withdrawal_penalty_rate: None,
            early_withdrawal_penalty_age: None,
            country_code: None,
            withdrawal_buckets: TaxBucketBalances {
                taxable: 50_000.0,
                tax_deferred: 30_000.0,
                tax_free: 20_000.0,
            },
        });
        // A fee above the return, so the money shrinks.
        let mut shrinking = two_year_plan();
        shrinking.personal.planning_horizon_age = 95;
        shrinking.expenses.items[0].monthly_amount = 1_000.92;
        shrinking.investment.annual_investment_fee_rate = 0.01;
        // A pension that leaves 60 cents a year unpaid.
        let mut nearly_covered = growing.clone();
        nearly_covered.income_streams = serde_json::from_value(serde_json::json!([{
            "id": "pension",
            "label": "Pension",
            "streamType": "db",
            "startAge": 65,
            "adjustForInflation": false,
            "monthlyAmount": 3000.0
        }]))
        .unwrap();

        // Plans whose exact need falls on a whole cent, where rounding decides.
        let pension = |monthly: f64| -> Vec<RetirementIncomeStream> {
            serde_json::from_value(serde_json::json!([{
                "id": "pension",
                "label": "Pension",
                "streamType": "db",
                "startAge": 65,
                "adjustForInflation": false,
                "monthlyAmount": monthly
            }]))
            .unwrap()
        };
        let mut on_a_dollar = two_year_plan();
        on_a_dollar.expenses.items[0].monthly_amount = 1_015.52;
        on_a_dollar.investment.retirement_annual_return = 0.03;
        let mut on_a_cent = two_year_plan();
        on_a_cent.income_streams = pension(804.16);
        on_a_cent.investment.retirement_annual_return = 0.025;
        let mut part_pension = two_year_plan();
        part_pension.income_streams = pension(684.61);

        // Income that ends. A job pays the budget through 69 and a pension from 72.
        let income = |id: &str, start: u32, end: Option<u32>, monthly: f64| {
            serde_json::json!({
                "id": id,
                "label": id,
                "streamType": "db",
                "startAge": start,
                "endAge": end,
                "adjustForInflation": false,
                "monthlyAmount": monthly
            })
        };
        let mut bridged = two_year_plan();
        bridged.personal.planning_horizon_age = 75;
        bridged.income_streams = serde_json::from_value(serde_json::json!([
            income("job", 65, Some(70), 1_000.0),
            income("pension", 72, None, 1_000.0)
        ]))
        .unwrap();
        // Part of the budget for three years, while the money grows.
        let mut ending_job = two_year_plan();
        ending_job.personal.planning_horizon_age = 72;
        ending_job.investment.retirement_annual_return = 0.03;
        ending_job.income_streams =
            serde_json::from_value(serde_json::json!([income("job", 65, Some(68), 600.0)]))
                .unwrap();
        // A receipt and a bill that each fall in one year.
        let mut single_years = two_year_plan();
        single_years.personal.planning_horizon_age = 75;
        single_years.investment.retirement_annual_return = 0.03;
        single_years.income_streams =
            serde_json::from_value(serde_json::json!([income("receipt", 67, Some(68), 500.07)]))
                .unwrap();
        single_years.expenses.items.push(ExpenseBucket {
            monthly_amount: 2_000.0 / 12.0,
            start_age: Some(69),
            end_age: Some(70),
            ..single_years.expenses.items[0].clone()
        });

        // A receipt of five years' spending at 67: what that year leaves is kept, and
        // it is not enough for the rest. Once more with taxed withdrawals.
        let mut windfall = two_year_plan();
        windfall.personal.planning_horizon_age = 75;
        windfall.investment.retirement_annual_return = 0.03;
        windfall.income_streams = serde_json::from_value(serde_json::json!([income(
            "receipt",
            67,
            Some(68),
            5_000.07
        )]))
        .unwrap();
        let mut taxed_windfall = windfall.clone();
        taxed_windfall.tax = taxed.tax.clone();

        assert_eq!(
            compute_required_capital(&flat, 65).map(|required| (required * 100.0).round()),
            Some(2_400_000.0)
        );
        assert!(compute_required_capital(&nearly_covered, 65).unwrap() > 1.0);
        // Ages 70 and 71, between the job and the pension.
        assert_eq!(
            compute_required_capital(&bridged, 65).map(|required| (required * 100.0).round()),
            Some(2_400_000.0)
        );

        for (name, plan) in [
            ("flat", flat),
            ("growing", growing),
            ("taxed", taxed),
            ("shrinking", shrinking),
            ("nearly covered", nearly_covered),
            ("on a dollar", on_a_dollar),
            ("on a cent", on_a_cent),
            ("part pension", part_pension),
            ("bridged", bridged),
            ("ending job", ending_job),
            ("single years", single_years),
            ("windfall", windfall),
            ("taxed windfall", taxed_windfall),
        ] {
            let required = compute_required_capital(&plan, 65).unwrap();
            let cent_below = (required * 100.0).floor() / 100.0;
            let around = [-100.0_f64, -1.0, 0.0, 1.0, 2.0, 100.0]
                .map(|cents| ((cent_below + cents / 100.0) * 100.0).round() / 100.0);
            // Whole cents either side, and the required amount itself.
            for balance in around.into_iter().chain([required]) {
                if balance <= 0.0 {
                    continue;
                }
                let enough = balance >= required;
                let label = format!("{name} with {balance}, needs {required}");

                let overview = compute_retirement_overview(&plan, balance, "traditional", AS_OF);
                assert_eq!(overview.funded_at_goal_age, enough, "funded, {label}");
                assert_eq!(
                    overview.shortfall_at_goal_age == 0.0,
                    enough,
                    "gap, {label}"
                );
                assert_eq!(
                    overview.spending_shortfall_age.is_none(),
                    enough,
                    "unpaid, {label}"
                );
                assert_eq!(overview.failure_age.is_none(), enough, "runs out, {label}");
                assert_eq!(overview.status == "on_track", enough, "status, {label}");

                let simulated = two_year_monte_carlo(&plan, balance);
                assert_eq!(simulated.success_rate == 1.0, enough, "paths, {label}");
                assert_eq!(simulated.success_rate == 0.0, !enough, "no paths, {label}");

                let steady = &run_sorr(&plan, balance, 65)[0];
                assert_eq!(steady.survived, enough, "steady path, {label}");

                let fire = compute_retirement_overview(&plan, balance, "fire", AS_OF);
                assert_eq!(fire.status == "achieved", enough, "FIRE status, {label}");
                assert_eq!(fire.fi_reached, enough, "FIRE reached, {label}");
                assert_eq!(fire.coast_reached, enough, "coast, {label}");
                // A FIRE plan waits until it is funded, so compare its two calculations.
                let fire_lasts =
                    fire.retirement_start_age.is_some() && fire.spending_shortfall_age.is_none();
                let fire_paths = run_monte_carlo_with_mode_and_seed(
                    &plan,
                    balance,
                    200,
                    RetirementTimingMode::Fire,
                    Some(42),
                );
                assert_eq!(
                    fire_paths.success_rate == 1.0,
                    fire_lasts,
                    "FIRE paths, {label}"
                );
            }
        }
    }

    /// A year of saving first: the balance at retirement comes out of growing each tax
    /// bucket, where the other calculations split it from the total. The shortfall at
    /// 27,073.39 is a tenth of a cent exactly, so rounding alone would decide.
    #[test]
    fn calculations_agree_after_a_year_of_growth_in_tax_buckets() {
        use super::super::dto::compute_retirement_overview;

        let mut p = two_year_plan();
        p.personal.current_age = 64;
        p.expenses.items[0].monthly_amount = 1_031.0;
        p.investment.pre_retirement_annual_return = 0.03;
        p.tax = Some(TaxProfile {
            taxable_withdrawal_rate: 0.15,
            tax_deferred_withdrawal_rate: 0.25,
            tax_free_withdrawal_rate: 0.0,
            early_withdrawal_penalty_rate: None,
            early_withdrawal_penalty_age: None,
            country_code: None,
            withdrawal_buckets: TaxBucketBalances {
                taxable: 7_000.50,
                tax_deferred: 8_000.06,
                tax_free: 12_072.83,
            },
        });

        for cents in -3..=3 {
            let balance = ((27_073.39 + f64::from(cents) / 100.0) * 100.0_f64).round() / 100.0;
            let overview = compute_retirement_overview(&p, balance, "traditional", AS_OF);
            let funded = overview.funded_at_goal_age;
            let label = format!("{balance}");

            assert_eq!(
                overview.spending_shortfall_age.is_none(),
                funded,
                "unpaid, {label}"
            );
            assert_eq!(overview.failure_age.is_none(), funded, "runs out, {label}");
            assert_eq!(overview.status == "on_track", funded, "status, {label}");
            let simulated = two_year_monte_carlo(&p, balance);
            assert_eq!(simulated.success_rate == 1.0, funded, "paths, {label}");
            assert_eq!(simulated.success_rate == 0.0, !funded, "no paths, {label}");
            // The crash path with no crash starts from the projection's own opening.
            // A total and an age alone would be split by the plan's mix again, and at
            // this balance that moves the last digit and the verdict with it.
            let steady = &run_sorr_from_projection(
                &p,
                balance,
                RetirementTimingMode::Traditional,
                AS_OF,
                65,
                overview.portfolio_at_retirement_start,
            )
            .unwrap()[0];
            assert_eq!(steady.survived, funded, "steady path, {label}");
        }
    }

    /// A year of saving 1,000 a month, then two 12,000 bills from a three to one mix
    /// with deferred money taxed at 40%.
    fn saved_plan() -> RetirementPlan {
        let mut p = two_year_plan();
        p.personal.current_age = 64;
        p.investment.monthly_contribution = 1_000.0;
        p.tax = Some(TaxProfile {
            taxable_withdrawal_rate: 0.0,
            tax_deferred_withdrawal_rate: 0.4,
            tax_free_withdrawal_rate: 0.0,
            early_withdrawal_penalty_rate: None,
            early_withdrawal_penalty_age: None,
            country_code: None,
            withdrawal_buckets: TaxBucketBalances {
                taxable: 3.0,
                tax_deferred: 1.0,
                tax_free: 0.0,
            },
        });
        p
    }

    /// A saved plan's crash paths start where its projection retires: 12,000 saved on
    /// top of 12,000 is 24,000 at 65, 18,000 of it taxable. The first bill leaves
    /// 6,000 taxable and 6,000 deferred; the second takes the 6,000 taxable and all
    /// the deferred, which pays 3,600 of the 6,000 still owed.
    #[test]
    fn a_plans_crash_paths_start_where_its_projection_retires() {
        let p = saved_plan();
        let mode = RetirementTimingMode::Traditional;
        let projection = project_retirement_with_mode(&p, 12_000.0, mode, AS_OF);
        let at_65 = &projection.year_by_year[1];
        assert_eq!((at_65.age, at_65.portfolio_value), (65, 24_000.0));

        let paths = run_sorr_from_projection(&p, 12_000.0, mode, AS_OF, 65, 24_000.0).unwrap();
        assert_eq!(paths.len(), 5);
        let steady = &paths[0];
        assert_eq!(steady.portfolio_path, vec![24_000.0, 12_000.0]);
        assert_eq!(steady.final_value, 0.0);
        assert_eq!(steady.spending_shortfall_age, Some(66));
        // The same years as the projection, and the same first unpaid one.
        assert_eq!(
            steady.final_value,
            projection.year_by_year[2].portfolio_end_value
        );
        assert_eq!(
            unfunded_ages(&projection.year_by_year).1,
            steady.spending_shortfall_age
        );

        // The stress test is that plan with its first year changed.
        let stresses = run_stress_tests_with_mode(&p, 12_000.0, mode, AS_OF);
        let early_crash = stresses
            .iter()
            .find(|stress| stress.id == StressTestId::EarlyCrash)
            .unwrap();
        assert_eq!(early_crash.stressed.retirement_start_age, Some(65));
        assert_eq!(
            early_crash.stressed.portfolio_at_horizon,
            paths[1].final_value
        );
        assert_eq!(
            early_crash.stressed.spending_shortfall_age,
            paths[1].spending_shortfall_age
        );
    }

    /// The age and balance sent with a request are what the page shows. They are
    /// checked, never used to rebuild the opening.
    #[test]
    fn crash_paths_are_refused_when_the_page_is_out_of_date() {
        let p = saved_plan();
        let mode = RetirementTimingMode::Traditional;
        let run = |age: u32, balance: f64| {
            run_sorr_from_projection(&p, 12_000.0, mode, AS_OF, age, balance)
        };

        assert!(run(65, 24_000.0).is_ok());
        // The same balance, rounded on its way to the page and back.
        assert!(run(65, 24_000.004).is_ok());
        for (age, balance) in [(66, 24_000.0), (65, 24_000.01), (65, 23_999.99), (65, 0.0)] {
            let refused = run(age, balance).unwrap_err().public_error();
            assert_eq!(
                refused.error_code, "RETIREMENT_PROJECTION_CHANGED",
                "{age} {balance}"
            );
        }
    }

    #[test]
    fn a_plan_with_no_retirement_or_no_money_has_no_crash_paths() {
        // Waiting to be funded with nothing saved and nothing added never gets there.
        let mut waiting = base_plan();
        waiting.investment.monthly_contribution = 0.0;
        let mode = RetirementTimingMode::Fire;
        let projection = project_retirement_with_mode(&waiting, 0.0, mode, AS_OF);
        assert_eq!(projection.retirement_start_age, None);
        assert!(
            run_sorr_from_projection(&waiting, 0.0, mode, AS_OF, 55, 0.0)
                .unwrap()
                .is_empty()
        );

        // Retiring on time with nothing invested.
        let empty = two_year_plan();
        let mode = RetirementTimingMode::Traditional;
        assert!(run_sorr_from_projection(&empty, 0.0, mode, AS_OF, 65, 0.0)
            .unwrap()
            .is_empty());
    }

    /// Needing nothing is reaching it: income that pays for everything is financial
    /// independence, not a plan still on its way.
    #[test]
    fn a_plan_income_pays_for_has_reached_fi() {
        use super::super::dto::compute_retirement_overview;

        let mut p = two_year_plan();
        p.income_streams = serde_json::from_value(serde_json::json!([{
            "id": "pension",
            "label": "Pension",
            "streamType": "db",
            "startAge": 65,
            "adjustForInflation": false,
            "monthlyAmount": 1000.0
        }]))
        .unwrap();

        let overview = compute_retirement_overview(&p, 0.0, "fire", AS_OF);
        assert_eq!(overview.retirement_start_age, Some(65));
        assert_eq!(overview.progress, 1.0);
        assert!(overview.fi_reached);
        assert_eq!(overview.status, "achieved");
    }

    #[test]
    fn monte_carlo_final_balance_is_after_the_last_years_spending() {
        let p = two_year_plan();

        let result = two_year_monte_carlo(&p, 30_000.0);
        let projection =
            project_retirement_with_mode(&p, 30_000.0, RetirementTimingMode::Traditional, AS_OF);
        let last = projection.year_by_year.last().unwrap();

        assert!(approx_eq(last.portfolio_end_value, 6_000.0, 0.01));
        assert!(approx_eq(
            result.final_portfolio_at_horizon.p10,
            6_000.0,
            0.01
        ));
        assert!(approx_eq(
            result.final_portfolio_at_horizon.p50,
            6_000.0,
            0.01
        ));
        assert!(approx_eq(
            result.final_portfolio_at_horizon.p90,
            6_000.0,
            0.01
        ));
        // The chart series keeps the balance each year opens with.
        assert!(approx_eq(
            *result.percentiles.p50.last().unwrap(),
            18_000.0,
            0.01
        ));
    }

    #[test]
    fn mc_underfunded_plan_has_no_median_fire_age() {
        let mut plan = base_plan();
        plan.expenses.items[0].monthly_amount = 50_000.0; // Very high expenses
        plan.investment.monthly_contribution = 100.0; // Tiny contributions
        let result = run_monte_carlo(&plan, 1_000.0, 100);
        // FI target = 50000*12/0.04 = 15M — unreachable with tiny contributions.
        // Fewer than 50% of sims should reach FI, so median_fire_age is None.
        assert!(
            result.median_fire_age.is_none(),
            "underfunded plan should have no median fire age, got {:?}",
            result.median_fire_age,
        );
    }

    #[test]
    fn sorr_returns_empty_when_not_funded() {
        let plan = base_plan();
        let scenarios = run_sorr(&plan, 0.0, 55);
        assert!(
            scenarios.is_empty(),
            "SORR should be empty for zero portfolio",
        );
    }

    // ─── Calendar rows ──────────────────────────────────────────────────────

    /// 1 January, mid-year and four days before the year ends.
    fn calendar_dates() -> [chrono::NaiveDate; 3] {
        [
            chrono::NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
            chrono::NaiveDate::from_ymd_opt(2026, 7, 1).unwrap(),
            chrono::NaiveDate::from_ymd_opt(2026, 12, 27).unwrap(),
        ]
    }

    /// Born September 1981: 44 until September 2026, and 45 is the age turned in 2026.
    fn calendar_plan(as_of: chrono::NaiveDate) -> RetirementPlan {
        let mut plan = base_plan();
        plan.personal.birth_year_month = Some("1981-09".into());
        normalize_retirement_plan_ages(&mut plan, as_of);
        plan
    }

    /// Born September 1971, so 55 this year, the target age: retirement starts in the
    /// part year that is left, with a pension and a fund already paying.
    fn retiring_this_year_plan(as_of: chrono::NaiveDate) -> RetirementPlan {
        let mut plan = base_plan();
        plan.personal.birth_year_month = Some("1971-09".into());
        plan.personal.target_retirement_age = 55;
        plan.income_streams = vec![
            RetirementIncomeStream {
                id: "db".into(),
                label: "Pension".into(),
                stream_type: StreamKind::DefinedBenefit,
                start_age: 55,
                end_age: None,
                applies_while_saving: None,
                adjust_for_inflation: true,
                annual_growth_rate: None,
                monthly_amount: Some(800.0),
                linked_account_id: None,
                current_value: None,
                monthly_contribution: None,
                accumulation_return: None,
                payout_rate: None,
                payout_mode: None,
                post_payout_return: None,
            },
            RetirementIncomeStream {
                id: "dc".into(),
                label: "Fund".into(),
                stream_type: StreamKind::DefinedContribution,
                start_age: 55,
                end_age: None,
                applies_while_saving: None,
                adjust_for_inflation: false,
                annual_growth_rate: None,
                monthly_amount: None,
                linked_account_id: None,
                current_value: Some(150_000.0),
                monthly_contribution: None,
                accumulation_return: None,
                payout_rate: Some(0.05),
                payout_mode: Some(PayoutMode::Drawdown),
                post_payout_return: Some(0.03),
            },
        ];
        normalize_retirement_plan_ages(&mut plan, as_of);
        plan
    }

    #[test]
    fn rows_are_calendar_years_and_the_first_is_what_is_left_of_this_one() {
        for as_of in calendar_dates() {
            let plan = calendar_plan(as_of);
            let fraction = rest_of_year_fraction(as_of);
            let start = 250_000.0;
            let projection = project_retirement_with_mode(
                &plan,
                start,
                RetirementTimingMode::Traditional,
                as_of,
            );
            let first = &projection.year_by_year[0];
            let second = &projection.year_by_year[1];

            assert_eq!((first.year, first.age), (2026, 45), "{as_of}");
            assert_eq!((second.year, second.age), (2027, 46), "{as_of}");
            assert!((first.year_fraction - fraction).abs() < 1e-12, "{as_of}");
            assert_eq!(second.year_fraction, 1.0, "{as_of}");

            // The first row pays in and grows only for the part of the year it covers.
            assert!((first.annual_contribution - 2_000.0 * 12.0 * fraction).abs() < 1e-6);
            let expected_end = start * 1.07_f64.powf(fraction)
                + end_of_year_value_of_monthly_contributions(2_000.0, 0.07, fraction);
            assert!(
                (first.portfolio_end_value - expected_end).abs() < 1e-6,
                "{as_of}: {} vs {expected_end}",
                first.portfolio_end_value
            );
            assert!((second.portfolio_value - first.portfolio_end_value).abs() < 1e-9);
            assert!((second.annual_contribution - 24_000.0).abs() < 1e-9);
        }

        // Four days left: almost nothing is paid in or earned this year.
        let late = chrono::NaiveDate::from_ymd_opt(2026, 12, 27).unwrap();
        let projection = project_retirement_with_mode(
            &calendar_plan(late),
            250_000.0,
            RetirementTimingMode::Traditional,
            late,
        );
        assert!(projection.year_by_year[0].annual_contribution < 24_000.0 * 5.0 / 365.0 + 1e-6);
        assert!(projection.year_by_year[0].portfolio_end_value < 250_000.0 * 1.001 + 400.0);
    }

    #[test]
    fn on_new_years_day_the_rows_are_whole_years_from_today() {
        let as_of = chrono::NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        let mut dated = base_plan();
        dated.personal.birth_year_month = Some("1981-01".into());
        normalize_retirement_plan_ages(&mut dated, as_of);
        let mut undated = base_plan();
        undated.personal.current_age = 45;

        assert_eq!(dated.calendar(), PlanCalendar::whole_years(45));
        let a = project_retirement(&dated, 250_000.0, as_of);
        let b = project_retirement(&undated, 250_000.0, as_of);
        assert_eq!(a.year_by_year.len(), b.year_by_year.len());
        for (x, y) in a.year_by_year.iter().zip(&b.year_by_year) {
            assert_eq!(x.portfolio_value, y.portfolio_value);
            assert_eq!(x.portfolio_end_value, y.portfolio_end_value);
        }
    }

    /// The required amount, the projection, the stress path and the Monte Carlo
    /// ledger must call the same balance funded when retirement starts in the part
    /// year, at the amount itself, just under it and just over it.
    #[test]
    fn a_retirement_starting_in_the_part_year_is_judged_alike_everywhere() {
        for as_of in calendar_dates() {
            let plan = retiring_this_year_plan(as_of);
            assert_eq!(plan.calendar().first_age, 55);
            let required = try_compute_required_capital(&plan, 55).expect("reachable");

            for (label, balance, funded) in [
                ("exact", required, true),
                ("just over", required * (1.0 + 1e-6), true),
                ("just under", required * (1.0 - 1e-6), false),
            ] {
                let fire =
                    project_retirement_with_mode(&plan, balance, RetirementTimingMode::Fire, as_of);
                assert_eq!(
                    fire.retirement_start_age == Some(55),
                    funded,
                    "{as_of} {label}: FIRE start"
                );

                let traditional = project_retirement_with_mode(
                    &plan,
                    balance,
                    RetirementTimingMode::Traditional,
                    as_of,
                );
                let (_, shortfall_age) = unfunded_ages(&traditional.year_by_year);
                assert_eq!(
                    shortfall_age.is_none(),
                    funded,
                    "{as_of} {label}: projection shortfall at {shortfall_age:?}"
                );

                let sorr = run_sorr(&plan, balance, 55);
                assert_eq!(
                    sorr[0].survived, funded,
                    "{as_of} {label}: stress base case"
                );

                // A simulated path on the plan's own return and inflation asks the
                // same question of the same opening.
                let path = simulate_path_years(
                    &plan,
                    balance,
                    RetirementTimingMode::Fire,
                    &payouts_by_age(&plan),
                    |mean, _| (mean, plan.investment.inflation_rate),
                    |_| {},
                );
                assert_eq!(
                    path.retired_at == Some(55),
                    funded,
                    "{as_of} {label}: simulated path"
                );
            }

            // The first row spends only the part of the year it covers, and income is
            // paid for that part too.
            let projection = project_retirement_with_mode(
                &plan,
                required,
                RetirementTimingMode::Traditional,
                as_of,
            );
            let first = &projection.year_by_year[0];
            let fraction = rest_of_year_fraction(as_of);
            assert_eq!(first.phase, "fire");
            assert!((first.planned_expenses.unwrap() - 36_000.0 * fraction).abs() < 1e-6);
            let pension = 800.0 * 12.0 * fraction;
            let fund = 150_000.0 * 0.05 * fraction;
            assert!(
                (first.annual_income - (pension + fund)).abs() < 1e-6,
                "{as_of}: {}",
                first.annual_income
            );
        }
    }

    #[test]
    fn monte_carlo_without_volatility_saves_like_the_projection() {
        for as_of in calendar_dates() {
            let mut plan = calendar_plan(as_of);
            plan.investment.annual_volatility = 0.0;
            let projection = project_retirement_with_mode(
                &plan,
                250_000.0,
                RetirementTimingMode::Traditional,
                as_of,
            );
            let mc = run_monte_carlo_with_mode_and_seed(
                &plan,
                250_000.0,
                5,
                RetirementTimingMode::Traditional,
                Some(7),
            );

            assert_eq!(mc.age_axis.first(), Some(&45));
            // Saving years and the first retirement year's opening balance; inflation is
            // still drawn at random, so later spending differs by design.
            for (idx, snap) in projection
                .year_by_year
                .iter()
                .take_while(|snap| snap.age <= plan.personal.target_retirement_age)
                .enumerate()
            {
                let simulated = mc.percentiles.p50[idx];
                assert!(
                    (simulated - snap.portfolio_value).abs() <= snap.portfolio_value * 1e-12,
                    "{as_of} age {}: {simulated} vs {}",
                    snap.age,
                    snap.portfolio_value
                );
            }
        }
    }

    /// The "still needed" line and the projection step through the part year the same
    /// way: holding the line's first figure reaches the required amount at the target.
    #[test]
    fn the_needed_line_and_the_projection_agree_across_the_part_year() {
        for as_of in calendar_dates() {
            let plan = calendar_plan(as_of);
            let required = try_compute_required_capital(&plan, 55).expect("reachable");
            let overview = compute_retirement_overview_with_mode(
                &plan,
                100_000.0,
                RetirementTimingMode::Traditional,
                as_of,
            );
            let needed_now = overview.trajectory[0]
                .required_capital
                .expect("line starts today");
            let projection = project_retirement_with_mode(
                &plan,
                needed_now,
                RetirementTimingMode::Traditional,
                as_of,
            );
            let at_target = projection
                .year_by_year
                .iter()
                .find(|snap| snap.age == 55)
                .expect("target row")
                .portfolio_value;
            assert!(
                (at_target - required).abs() <= required * 1e-9,
                "{as_of}: {at_target} vs {required}"
            );
            assert_eq!(
                overview.trajectory[0].year_fraction,
                rest_of_year_fraction(as_of)
            );
        }
    }

    /// A fund's balance when it starts paying is the one the yearly rows reach, part
    /// year included, so its payout is a share of the balance shown.
    #[test]
    fn a_fund_reaches_the_same_balance_row_by_row_and_in_one_go() {
        for as_of in calendar_dates() {
            let mut plan = base_plan();
            plan.personal.birth_year_month = Some("1981-09".into());
            plan.income_streams = vec![RetirementIncomeStream {
                id: "dc".into(),
                label: "Fund".into(),
                stream_type: StreamKind::DefinedContribution,
                start_age: 50,
                end_age: None,
                applies_while_saving: None,
                adjust_for_inflation: false,
                annual_growth_rate: None,
                monthly_amount: None,
                linked_account_id: None,
                current_value: Some(80_000.0),
                monthly_contribution: Some(400.0),
                accumulation_return: Some(0.05),
                payout_rate: None,
                payout_mode: None,
                post_payout_return: None,
            }];
            normalize_retirement_plan_ages(&mut plan, as_of);
            let projection = project_retirement_with_mode(
                &plan,
                100_000.0,
                RetirementTimingMode::Traditional,
                as_of,
            );
            let at_49 = projection
                .year_by_year
                .iter()
                .find(|snap| snap.age == 49)
                .expect("row")
                .pension_assets;
            let stepped =
                at_49 * 1.05 + end_of_year_value_of_monthly_contributions(400.0, 0.05, 1.0);
            let in_one_go =
                projected_dc_balance_at_start(&plan.income_streams[0], plan.calendar(), 55, 0.0);
            assert!(
                (stepped - in_one_go).abs() <= in_one_go * 1e-12,
                "{as_of}: {stepped} vs {in_one_go}"
            );
        }
    }

    /// `dashboard-math.test.ts` checks the planner preview against these same numbers.
    #[test]
    fn the_planner_preview_shares_these_fund_payouts() {
        // Born November 1981, so 2026's row is at 45; paid into until 60.
        let monthly_payout = |as_of: chrono::NaiveDate, start_age: u32| {
            let mut plan = base_plan();
            plan.personal.birth_year_month = Some("1981-11".into());
            plan.personal.target_retirement_age = 60;
            plan.income_streams = vec![RetirementIncomeStream {
                id: "dc".into(),
                label: "Fund".into(),
                stream_type: StreamKind::DefinedContribution,
                start_age,
                end_age: None,
                applies_while_saving: None,
                adjust_for_inflation: false,
                annual_growth_rate: None,
                monthly_amount: None,
                linked_account_id: None,
                current_value: Some(120_000.0),
                monthly_contribution: Some(500.0),
                accumulation_return: Some(0.05),
                payout_rate: Some(0.04),
                payout_mode: None,
                post_payout_return: None,
            }];
            normalize_retirement_plan_ages(&mut plan, as_of);
            let payouts = resolve_plan_dc_payouts(
                &plan.income_streams,
                plan.calendar(),
                plan.personal.target_retirement_age,
                0.0,
            );
            (payouts["dc"], plan.calendar())
        };
        let close = |actual: f64, expected: f64| (actual - expected).abs() < 1e-9 * expected;

        let paid_from_65 = [
            (2026, 1, 1, 1624.636994394796, 20.0),
            (2026, 7, 1, 1573.321085431537, 19.0 + 184.0 / 365.0),
            (2026, 12, 27, 1523.779107811082, 19.0 + 5.0 / 365.0),
        ];
        for (y, m, d, expected, years_to_65) in paid_from_65 {
            let as_of = chrono::NaiveDate::from_ymd_opt(y, m, d).unwrap();
            let (payout, calendar) = monthly_payout(as_of, 65);
            assert!(close(payout, expected), "{as_of}: {payout}");
            assert!((calendar.years_until(65) - years_to_65).abs() < 1e-12);
        }

        // A fund that starts in this year's row, or earlier, is already paying out of
        // today's balance; one that starts next year still has this part year to grow.
        let mid_year = chrono::NaiveDate::from_ymd_opt(2026, 7, 1).unwrap();
        assert!(close(monthly_payout(mid_year, 44).0, 400.0));
        assert!(close(monthly_payout(mid_year, 45).0, 400.0));
        let (next_year, _) = monthly_payout(mid_year, 46);
        assert!(close(next_year, 420.146848170726), "{next_year}");
    }
}
