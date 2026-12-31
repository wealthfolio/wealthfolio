//! Temporary. The four yearly calculations as they were, against the same four run on
//! the shared timeline, over every plan shape they treat differently. Removed with the
//! original loops once they agree.

use std::collections::HashMap;

use rand::{rngs::StdRng, SeedableRng};
use rayon::prelude::*;

use super::analysis::{
    run_monte_carlo_with_mode_and_seed, run_sorr, run_sorr_on_timeline, simulate_paths, splitmix64,
    SimulatedPath,
};
use super::dto::*;
use super::engine::*;
use super::model::*;
use super::withdrawal::{
    add_contribution, apply_growth, apply_planned_spending_withdrawal, initial_withdrawal_buckets,
};
use crate::portfolio::fire::GlidepathSettings;

const AS_OF: chrono::NaiveDate = chrono::NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
const MODES: [RetirementTimingMode; 2] = [
    RetirementTimingMode::Fire,
    RetirementTimingMode::Traditional,
];

fn grid_base() -> RetirementPlan {
    RetirementPlan {
        version: None,
        personal: PersonalProfile {
            birth_year_month: None,
            current_age: 35,
            target_retirement_age: 55,
            planning_horizon_age: 90,
            current_annual_salary: None,
            salary_growth_rate: None,
        },
        expenses: ExpenseBudget {
            items: vec![grid_expense(3_000.0, None, None, None)],
        },
        income_streams: vec![],
        investment: InvestmentAssumptions {
            pre_retirement_annual_return: 0.07,
            retirement_annual_return: 0.05,
            annual_investment_fee_rate: 0.005,
            annual_volatility: 0.12,
            inflation_rate: 0.02,
            monthly_contribution: 2_000.0,
            contribution_growth_rate: 0.01,
            glide_path: None,
        },
        tax: None,
        currency: "USD".to_string(),
    }
}

fn grid_expense(
    monthly: f64,
    inflation_rate: Option<f64>,
    start_age: Option<u32>,
    end_age: Option<u32>,
) -> ExpenseBucket {
    ExpenseBucket {
        id: None,
        label: None,
        monthly_amount: monthly,
        inflation_rate,
        start_age,
        end_age,
        essential: None,
    }
}

fn grid_income(
    id: &str,
    start_age: u32,
    end_age: Option<u32>,
    monthly: f64,
) -> RetirementIncomeStream {
    RetirementIncomeStream {
        id: id.to_string(),
        label: id.to_string(),
        stream_type: StreamKind::DefinedBenefit,
        start_age,
        end_age,
        adjust_for_inflation: false,
        annual_growth_rate: None,
        monthly_amount: Some(monthly),
        linked_account_id: None,
        current_value: None,
        monthly_contribution: None,
        accumulation_return: None,
        payout_rate: None,
        payout_mode: None,
        post_payout_return: None,
    }
}

fn grid_fund(
    id: &str,
    start_age: u32,
    value: f64,
    monthly_contribution: f64,
    payout_rate: f64,
) -> RetirementIncomeStream {
    RetirementIncomeStream {
        stream_type: StreamKind::DefinedContribution,
        monthly_amount: None,
        current_value: Some(value),
        monthly_contribution: Some(monthly_contribution),
        payout_rate: Some(payout_rate),
        ..grid_income(id, start_age, None, 0.0)
    }
}

fn grid_tax(taxable: f64, deferred: f64, free: f64) -> TaxProfile {
    TaxProfile {
        taxable_withdrawal_rate: 0.15,
        tax_deferred_withdrawal_rate: 0.30,
        tax_free_withdrawal_rate: 0.0,
        early_withdrawal_penalty_rate: None,
        early_withdrawal_penalty_age: None,
        country_code: None,
        withdrawal_buckets: TaxBucketBalances {
            taxable,
            tax_deferred: deferred,
            tax_free: free,
        },
    }
}

/// Name, plan, and the balances to start it from.
fn parity_grid() -> Vec<(&'static str, RetirementPlan, Vec<f64>)> {
    let mut grid: Vec<(&'static str, RetirementPlan, Vec<f64>)> = Vec::new();
    let mut add = |name: &'static str, portfolios: &[f64], edit: &dyn Fn(&mut RetirementPlan)| {
        let mut plan = grid_base();
        edit(&mut plan);
        grid.push((name, plan, portfolios.to_vec()));
    };
    let usual = [0.0, 150_000.0, 2_500_000.0];

    add("base", &[-1_000.0, 0.0, 150_000.0, 2_500_000.0], &|_| {});
    add("retire today", &[0.0, 400_000.0, 1_500_000.0], &|p| {
        p.personal.current_age = 60;
        p.personal.target_retirement_age = 60;
    });
    add("target age already passed", &[0.0, 900_000.0], &|p| {
        p.personal.current_age = 60;
        p.personal.target_retirement_age = 50;
    });
    add(
        "retire at the last age",
        &[0.0, 60_000.0, 600_000.0],
        &|p| {
            p.personal.current_age = 60;
            p.personal.target_retirement_age = 70;
            p.personal.planning_horizon_age = 70;
        },
    );
    add("one age only", &[0.0, 40_000.0], &|p| {
        p.personal.current_age = 70;
        p.personal.target_retirement_age = 70;
        p.personal.planning_horizon_age = 70;
    });
    add("never funded", &[0.0, 5_000.0], &|p| {
        p.investment.monthly_contribution = 50.0;
    });
    add("funded late", &[0.0, 60_000.0], &|p| {
        p.personal.target_retirement_age = 45;
        p.investment.monthly_contribution = 2_500.0;
    });
    add("glide path", &usual, &|p| {
        p.investment.glide_path = Some(GlidepathSettings {
            enabled: true,
            bond_return_rate: 0.03,
            bond_allocation_at_fire: 0.2,
            bond_allocation_at_horizon: 0.6,
        });
    });
    add("glide path switched off", &[150_000.0], &|p| {
        p.investment.glide_path = Some(GlidepathSettings {
            enabled: false,
            bond_return_rate: 0.03,
            bond_allocation_at_fire: 0.2,
            bond_allocation_at_horizon: 0.6,
        });
    });
    add("salary growth sets the saving growth", &usual, &|p| {
        p.personal.salary_growth_rate = Some(0.03);
    });
    add("no saving", &usual, &|p| {
        p.investment.monthly_contribution = 0.0
    });
    add("zero returns and inflation", &usual, &|p| {
        p.investment.pre_retirement_annual_return = 0.0;
        p.investment.retirement_annual_return = 0.0;
        p.investment.annual_investment_fee_rate = 0.0;
        p.investment.inflation_rate = 0.0;
    });
    add("negative returns", &usual, &|p| {
        p.investment.pre_retirement_annual_return = -0.02;
        p.investment.retirement_annual_return = -0.01;
    });
    add("fee above the return", &usual, &|p| {
        p.investment.retirement_annual_return = 0.01;
        p.investment.annual_investment_fee_rate = 0.02;
    });
    add("zero volatility", &usual, &|p| {
        p.investment.annual_volatility = 0.0
    });
    add("high volatility", &usual, &|p| {
        p.investment.annual_volatility = 0.35
    });
    add("zero inflation", &usual, &|p| {
        p.investment.inflation_rate = 0.0
    });
    add("high inflation", &usual, &|p| {
        p.investment.inflation_rate = 0.06
    });

    add("income pays for everything", &[0.0, 10_000.0], &|p| {
        p.personal.current_age = 62;
        p.personal.target_retirement_age = 65;
        p.investment.monthly_contribution = 0.0;
        p.income_streams = vec![RetirementIncomeStream {
            adjust_for_inflation: true,
            ..grid_income("pension", 65, None, 4_000.0)
        }];
    });
    add("pensions, a job and one-time income", &usual, &|p| {
        p.income_streams = vec![
            grid_income("job", 55, Some(60), 1_500.0),
            RetirementIncomeStream {
                adjust_for_inflation: true,
                ..grid_income("state", 67, None, 1_200.0)
            },
            RetirementIncomeStream {
                annual_growth_rate: Some(0.015),
                ..grid_income("employer", 62, None, 800.0)
            },
            grid_income("inheritance", 70, Some(71), 20_000.0),
            grid_income("early windfall", 40, Some(41), 5_000.0),
            RetirementIncomeStream {
                current_value: Some(30_000.0),
                ..grid_income("was a fund", 60, None, 300.0)
            },
        ];
    });
    add("spending windows and one-time bills", &usual, &|p| {
        p.expenses.items = vec![
            grid_expense(2_200.0, None, None, None),
            grid_expense(900.0, None, None, Some(70)),
            grid_expense(400.0, Some(0.04), Some(65), None),
            grid_expense(2_500.0, Some(0.0), Some(60), Some(61)),
            grid_expense(1_000.0, None, Some(45), Some(46)),
            ExpenseBucket {
                essential: Some(false),
                ..grid_expense(350.0, None, None, None)
            },
        ];
    });

    add("annuity fund starting after retirement", &usual, &|p| {
        p.income_streams = vec![RetirementIncomeStream {
            adjust_for_inflation: true,
            accumulation_return: Some(0.04),
            ..grid_fund("fund", 65, 40_000.0, 500.0, 0.05)
        }];
    });
    add("annuity fund starting before retirement", &usual, &|p| {
        p.personal.target_retirement_age = 62;
        p.income_streams = vec![RetirementIncomeStream {
            adjust_for_inflation: true,
            ..grid_fund("fund", 58, 60_000.0, 400.0, 0.04)
        }];
    });
    add("drawdown fund starting before retirement", &usual, &|p| {
        p.personal.target_retirement_age = 62;
        p.income_streams = vec![RetirementIncomeStream {
            adjust_for_inflation: true,
            payout_mode: Some(PayoutMode::Drawdown),
            post_payout_return: Some(0.02),
            ..grid_fund("fund", 57, 80_000.0, 600.0, 0.10)
        }];
    });
    add("drawdown fund starting after retirement", &usual, &|p| {
        p.income_streams = vec![RetirementIncomeStream {
            payout_mode: Some(PayoutMode::Drawdown),
            accumulation_return: Some(0.03),
            ..grid_fund("fund", 60, 50_000.0, 300.0, 0.12)
        }];
    });
    add("drawdown fund that never empties", &[150_000.0], &|p| {
        p.income_streams = vec![RetirementIncomeStream {
            payout_mode: Some(PayoutMode::Drawdown),
            post_payout_return: Some(0.06),
            ..grid_fund("fund", 60, 50_000.0, 300.0, 0.03)
        }];
    });
    add("funds already paying today", &[0.0, 300_000.0], &|p| {
        p.personal.current_age = 66;
        p.personal.target_retirement_age = 68;
        p.income_streams = vec![
            RetirementIncomeStream {
                monthly_amount: Some(700.0),
                payout_mode: Some(PayoutMode::Drawdown),
                ..grid_fund("declared", 64, 90_000.0, 0.0, 0.05)
            },
            RetirementIncomeStream {
                adjust_for_inflation: true,
                payout_mode: Some(PayoutMode::Drawdown),
                ..grid_fund("estimated", 65, 70_000.0, 0.0, 0.08)
            },
            grid_fund("annuitised", 60, 120_000.0, 0.0, 0.04),
        ];
    });
    add("funds and pensions in mixed order", &usual, &|p| {
        p.personal.target_retirement_age = 60;
        p.income_streams = vec![
            RetirementIncomeStream {
                payout_mode: Some(PayoutMode::Drawdown),
                adjust_for_inflation: true,
                ..grid_fund("early drawdown", 56, 45_000.0, 250.0, 0.09)
            },
            grid_income("pension", 65, None, 900.0),
            RetirementIncomeStream {
                accumulation_return: Some(0.035),
                ..grid_fund("late annuity", 67, 20_000.0, 350.0, 0.05)
            },
            RetirementIncomeStream {
                payout_mode: Some(PayoutMode::Drawdown),
                post_payout_return: Some(-0.01),
                ..grid_fund("late drawdown", 63, 30_000.0, 150.0, 0.2)
            },
            grid_fund("empty fund", 61, 0.0, 0.0, 0.05),
            grid_income("bonus", 58, Some(59), 3_000.0),
        ];
    });

    add("mixed tax buckets", &usual, &|p| {
        p.tax = Some(grid_tax(200_000.0, 250_000.0, 50_000.0));
    });
    add("mixed buckets with an early penalty", &usual, &|p| {
        p.personal.target_retirement_age = 50;
        p.tax = Some(TaxProfile {
            early_withdrawal_penalty_rate: Some(0.10),
            early_withdrawal_penalty_age: Some(60),
            ..grid_tax(60_000.0, 300_000.0, 40_000.0)
        });
    });
    add("all taxable", &usual, &|p| {
        p.tax = Some(grid_tax(100_000.0, 0.0, 0.0))
    });
    add("all deferred", &usual, &|p| {
        p.tax = Some(grid_tax(0.0, 100_000.0, 0.0))
    });
    add("tax profile with no balances", &usual, &|p| {
        p.tax = Some(grid_tax(0.0, 0.0, 0.0))
    });
    add("everything at once", &usual, &|p| {
        p.personal.target_retirement_age = 58;
        p.personal.salary_growth_rate = Some(0.02);
        p.investment.glide_path = Some(GlidepathSettings {
            enabled: true,
            bond_return_rate: 0.025,
            bond_allocation_at_fire: 0.3,
            bond_allocation_at_horizon: 0.7,
        });
        p.tax = Some(TaxProfile {
            early_withdrawal_penalty_rate: Some(0.10),
            early_withdrawal_penalty_age: Some(60),
            ..grid_tax(120_000.0, 180_000.0, 30_000.0)
        });
        p.expenses.items = vec![
            grid_expense(2_600.0, None, None, None),
            grid_expense(500.0, Some(0.045), Some(65), None),
            grid_expense(3_000.0, None, Some(63), Some(64)),
        ];
        p.income_streams = vec![
            RetirementIncomeStream {
                payout_mode: Some(PayoutMode::Drawdown),
                adjust_for_inflation: true,
                post_payout_return: Some(0.03),
                ..grid_fund("drawdown", 55, 70_000.0, 450.0, 0.08)
            },
            RetirementIncomeStream {
                adjust_for_inflation: true,
                ..grid_income("state", 67, None, 1_100.0)
            },
            grid_fund("annuity", 62, 25_000.0, 200.0, 0.045),
            grid_income("sale", 66, Some(67), 15_000.0),
        ];
    });
    grid
}

fn bits(values: &[f64]) -> Vec<u64> {
    values.iter().map(|value| value.to_bits()).collect()
}

fn row_bits(row: &YearlySnapshot) -> Vec<u64> {
    let optional = |value: Option<f64>| value.map_or(u64::MAX, f64::to_bits);
    vec![
        row.portfolio_value.to_bits(),
        row.portfolio_end_value.to_bits(),
        row.annual_contribution.to_bits(),
        row.annual_withdrawal.to_bits(),
        row.annual_income.to_bits(),
        row.net_withdrawal_from_portfolio.to_bits(),
        row.pension_assets.to_bits(),
        optional(row.annual_taxes),
        optional(row.gross_withdrawal),
        optional(row.planned_expenses),
        optional(row.funded_expenses),
        optional(row.annual_shortfall),
    ]
}

#[test]
fn the_projection_is_unchanged() {
    let mut compared = 0;
    for (name, plan, portfolios) in parity_grid() {
        for portfolio in portfolios {
            for mode in MODES {
                let case = format!("{name} | {portfolio} | {mode:?}");
                let mut original_cache = RequiredCapitalCache::new();
                let mut cache = RequiredCapitalCache::new();
                let original = project_retirement_with_mode_cached(
                    &plan,
                    portfolio,
                    mode,
                    &mut original_cache,
                    AS_OF,
                );
                let on_timeline =
                    project_retirement_on_timeline(&plan, portfolio, mode, &mut cache, AS_OF);

                // Statuses, ages, reasons, optional fields and the fund exhaustion list.
                assert_eq!(
                    format!("{original:?}"),
                    format!("{on_timeline:?}"),
                    "{case}"
                );
                assert_eq!(original.year_by_year.len(), on_timeline.year_by_year.len());
                for (was, is) in original.year_by_year.iter().zip(&on_timeline.year_by_year) {
                    assert_eq!(row_bits(was), row_bits(is), "{case} at {}", was.age);
                }
                assert_eq!(
                    original.portfolio_at_fire.to_bits(),
                    on_timeline.portfolio_at_fire.to_bits(),
                    "{case}"
                );
                assert_eq!(
                    original.coast_fire_amount.to_bits(),
                    on_timeline.coast_fire_amount.to_bits(),
                    "{case}"
                );

                // Asking again, with every target already worked out, changes nothing.
                let again =
                    project_retirement_on_timeline(&plan, portfolio, mode, &mut cache, AS_OF);
                assert_eq!(format!("{on_timeline:?}"), format!("{again:?}"), "{case}");
                compared += 1;
            }
        }
    }
    assert!(compared > 150, "{compared}");
}

#[test]
fn the_sizing_check_is_unchanged() {
    let mut compared = 0;
    for (name, plan, _) in parity_grid() {
        let current = plan.personal.current_age;
        let horizon = plan.personal.planning_horizon_age;
        for age in current.saturating_sub(2)..=horizon + 1 {
            let mut capitals = vec![-1.0, 0.0, 1.0, 1e3, 1e5, 1e7, 1e12];
            if let Some(target) = try_compute_required_capital(&plan, age) {
                // Around the answer, down to the neighbouring amounts a balance can be.
                capitals.extend([
                    target * 0.25,
                    target * 0.5,
                    target * 0.9,
                    target * 0.999,
                    target.next_down().next_down(),
                    target.next_down(),
                    target,
                    target.next_up(),
                    target.next_up().next_up(),
                    target * 1.001,
                    target * 2.0,
                ]);
            }
            for capital in capitals {
                assert_eq!(
                    retirement_feasible_from_capital(&plan, age, capital),
                    retirement_feasible_on_timeline(&plan, age, capital),
                    "{name} | retire at {age} with {capital}"
                );
                compared += 1;
            }
        }
    }
    assert!(compared > 10_000, "{compared}");
}

#[test]
fn the_crash_paths_are_unchanged() {
    let mut compared = 0;
    for (name, plan, portfolios) in parity_grid() {
        let target_age = plan.personal.target_retirement_age;
        let horizon = plan.personal.planning_horizon_age;
        for portfolio in portfolios {
            for mode in MODES {
                let projection = project_retirement_with_mode(&plan, portfolio, mode, AS_OF);
                let start = projection.retirement_start_age;
                let at_start = start
                    .and_then(|age| projection.year_by_year.iter().find(|row| row.age == age))
                    .map_or(0.0, |row| row.portfolio_value);
                for (age, capital) in [
                    (start.unwrap_or(target_age), at_start),
                    (target_age, portfolio.max(0.0) + 250_000.0),
                    (horizon, portfolio.max(0.0) + 1_000.0),
                    (horizon + 1, 1_000.0),
                    (plan.personal.current_age.saturating_sub(3), 80_000.0),
                ] {
                    let case = format!("{name} | {mode:?} | from {age} with {capital}");
                    let original = run_sorr(&plan, capital, age);
                    let on_timeline = run_sorr_on_timeline(&plan, capital, age);
                    assert_eq!(
                        format!("{original:?}"),
                        format!("{on_timeline:?}"),
                        "{case}"
                    );
                    for (was, is) in original.iter().zip(&on_timeline) {
                        assert_eq!(
                            bits(&was.portfolio_path),
                            bits(&is.portfolio_path),
                            "{case}"
                        );
                        assert_eq!(
                            was.final_value.to_bits(),
                            is.final_value.to_bits(),
                            "{case}"
                        );
                    }
                    compared += 1;
                }
            }
        }
    }
    assert!(compared > 700, "{compared}");
}

/// The path loop of `run_monte_carlo_with_mode_and_seed` as it was, also noting when each
/// path retired and the first year it could not pay. Returns each path with the
/// original's own `survived` and `fi_age`.
fn original_simulated_paths(
    plan: &RetirementPlan,
    current_portfolio: f64,
    n_sims: u32,
    mode: RetirementTimingMode,
    base_seed: u64,
) -> Vec<(SimulatedPath, bool, Option<u32>)> {
    let current_age = plan.personal.current_age;
    let target_fire_age = plan.personal.target_retirement_age;
    let planning_horizon_age = plan.personal.planning_horizon_age;
    let horizon_years = (planning_horizon_age as i32 - current_age as i32).max(1) as u32;
    let inflation_rate = plan.investment.inflation_rate;
    let monthly_contribution = plan.investment.monthly_contribution;
    let contrib_growth = plan
        .personal
        .salary_growth_rate
        .unwrap_or(plan.investment.contribution_growth_rate);
    let accumulation_mean = plan_accumulation_return(plan);
    let retirement_mean = plan_retirement_return(plan);
    let std_dev = plan.investment.annual_volatility;
    let annual_fee_rate = plan.investment.annual_investment_fee_rate;

    // Clone fields needed inside the parallel closure
    let expenses_clone = plan.expenses.clone();
    let streams_clone = plan.income_streams.clone();
    let tax_clone = plan.tax.clone();
    let glide_path = plan.investment.glide_path.clone();

    // Precompute per-age required capital and DC payouts for all possible retirement ages.
    // These are deterministic and shared across all simulations.
    let age_range = horizon_years as usize + 1;
    let per_age_capitals: Vec<Option<f64>> = (0..age_range)
        .map(|i| try_compute_required_capital(plan, current_age + i as u32))
        .collect();
    let per_age_payouts: Vec<HashMap<String, f64>> = (0..age_range)
        .map(|i| {
            resolve_plan_dc_payouts(
                &plan.income_streams,
                current_age,
                current_age + i as u32,
                plan_accumulation_return(plan),
            )
        })
        .collect();
    let accumulation_return = plan_accumulation_return(plan);
    let default_post_payout_return = plan_retirement_return(plan);

    (0..n_sims)
        .into_par_iter()
        .map(|sim_idx| {
            let sim_seed = splitmix64(base_seed ^ sim_idx as u64);
            let mut rng = StdRng::seed_from_u64(sim_seed);
            let mut buckets = initial_withdrawal_buckets(&tax_clone, current_portfolio);
            let mut in_fire = false;
            let mut sim_fi_age: Option<u32> = None;
            let mut spending_funded_every_year = true;
            let mut noted_retired_at: Option<u32> = None;
            let mut noted_first_unpaid_age: Option<u32> = None;
            let mut path = Vec::with_capacity(horizon_years as usize + 1);
            let mut cumulative_inflation = 1.0_f64;
            let mut sim_resolved_payouts: Option<&HashMap<String, f64>> = None;
            let mut sim_drawdown = DrawdownLedger::default();
            let mut sim_retirement_age = target_fire_age;

            for i in 0..=horizon_years {
                let age = current_age + i;
                let portfolio = buckets.total();
                path.push(portfolio.max(0.0));

                if !in_fire {
                    let required = per_age_capitals[i as usize];
                    if sim_fi_age.is_none() && required.is_some_and(|target| portfolio >= target) {
                        sim_fi_age = Some(age);
                    }
                    if retirement_start_decision(mode, age, target_fire_age, portfolio, required)
                        .is_some()
                    {
                        in_fire = true;
                        // As in the main projection, so both do the same sums from here on.
                        buckets = initial_withdrawal_buckets(&tax_clone, portfolio);
                        sim_retirement_age = age;
                        noted_retired_at = Some(age);
                        sim_resolved_payouts = Some(&per_age_payouts[i as usize]);
                    }
                }

                // A fund can start paying before this path reaches retirement, so the
                // depletion it carries starts at the fund's own start age. Until the
                // retirement decision picks a set of payouts, this year's set is the
                // right one: contributions stop at the earlier of the start age and
                // retirement either way.
                let payouts = sim_resolved_payouts.unwrap_or(&per_age_payouts[i as usize]);
                open_due_drawdown_funds(
                    &mut sim_drawdown,
                    &streams_clone,
                    age,
                    current_age,
                    if in_fire { sim_retirement_age } else { age },
                    accumulation_return,
                );

                // Glide-path-blended return distribution for this year
                let (eff_mean, eff_std) = blended_return_params_mc(
                    accumulation_mean,
                    retirement_mean,
                    std_dev,
                    annual_fee_rate,
                    current_age,
                    sim_retirement_age,
                    planning_horizon_age,
                    glide_path.as_ref(),
                    i,
                    in_fire,
                );
                let (annual_return, annual_inflation) =
                    sample_return_and_inflation(&mut rng, eff_mean, eff_std, inflation_rate);

                if in_fire {
                    let grown_buckets = apply_growth(buckets, annual_return);
                    let (total_expenses, _) = annual_expenses_at_year_stochastic(
                        &expenses_clone,
                        age,
                        i,
                        inflation_rate,
                        cumulative_inflation,
                    );
                    let income = plan_income_at_age_with_drawdown(
                        &streams_clone,
                        payouts,
                        &mut sim_drawdown,
                        age,
                        i,
                        inflation_rate,
                        Some(cumulative_inflation),
                        default_post_payout_return,
                    );
                    let one_time_income = one_time_income_at_age(
                        &streams_clone,
                        payouts,
                        age,
                        i,
                        inflation_rate,
                        Some(cumulative_inflation),
                    );
                    let outcome = apply_planned_spending_withdrawal(
                        &grown_buckets,
                        total_expenses,
                        income,
                        one_time_income,
                        &tax_clone,
                        age,
                    );

                    // The same test as the main projection, so both call the same plan short.
                    let unpaid = unpaid_spending(total_expenses, income, outcome.spending_funded);
                    if is_material_shortfall(unpaid) {
                        spending_funded_every_year = false;
                        noted_first_unpaid_age.get_or_insert(age);
                    }

                    buckets = outcome.remaining_buckets;
                } else {
                    // Nothing spends this income yet, but a fund paying since 65 still has
                    // to be smaller, and its payout indexed, when retirement begins at 70.
                    plan_income_at_age_with_drawdown(
                        &streams_clone,
                        payouts,
                        &mut sim_drawdown,
                        age,
                        i,
                        inflation_rate,
                        Some(cumulative_inflation),
                        default_post_payout_return,
                    );
                    let year_monthly_contribution =
                        monthly_contribution * (1.0 + contrib_growth).powi(i as i32);
                    let annual_contribution = end_of_year_value_of_monthly_contributions(
                        year_monthly_contribution,
                        annual_return,
                    );
                    let grown_buckets = apply_growth(buckets, annual_return);
                    buckets = add_contribution(grown_buckets, annual_contribution, &tax_clone);
                }

                cumulative_inflation *= 1.0 + annual_inflation;
            }

            // Success: the path got to retire and every year's spending was paid. Money
            // running out with the last bill still pays it, as in the main projection.
            let ending_portfolio = buckets.total().max(0.0);
            let survived = spending_funded_every_year && in_fire;
            // A FIRE path that never got to retire did not reach it.
            let fi_age =
                sim_fi_age.filter(|_| in_fire || matches!(mode, RetirementTimingMode::Traditional));
            (
                SimulatedPath {
                    openings: path,
                    close: ending_portfolio,
                    first_funded_age: sim_fi_age,
                    retired_at: noted_retired_at,
                    first_unpaid_age: noted_first_unpaid_age,
                },
                survived,
                fi_age,
            )
        })
        .collect()
}

const PATHS: u32 = 64;
const SEED: u64 = 42;

fn every_simulated_path_is_unchanged(mode: RetirementTimingMode) {
    let mut retired = 0;
    let mut short = 0;
    let mut never_retired = 0;
    for (name, plan, portfolios) in parity_grid() {
        for (index, portfolio) in portfolios.into_iter().enumerate() {
            let case = format!("{name} | {portfolio} | {mode:?}");
            let original = original_simulated_paths(&plan, portfolio, PATHS, mode, SEED);
            let on_timeline = simulate_paths(&plan, portfolio, PATHS, mode, SEED);
            assert_eq!(original.len(), on_timeline.len(), "{case}");

            for (path, ((was, survived, fi_age), is)) in
                original.iter().zip(&on_timeline).enumerate()
            {
                let case = format!("{case} | path {path}");
                // One return and one inflation draw a year, in the original order: any
                // other use of the generator changes every later opening balance.
                assert_eq!(bits(&was.openings), bits(&is.openings), "{case}");
                assert_eq!(was.close.to_bits(), is.close.to_bits(), "{case}");
                assert_eq!(was.first_funded_age, is.first_funded_age, "{case}");
                assert_eq!(was.retired_at, is.retired_at, "{case}");
                assert_eq!(was.first_unpaid_age, is.first_unpaid_age, "{case}");
                // What the result is built from.
                assert_eq!(
                    *survived,
                    is.retired_at.is_some() && is.first_unpaid_age.is_none(),
                    "{case}"
                );
                assert_eq!(
                    *fi_age,
                    is.first_funded_age.filter(|_| {
                        is.retired_at.is_some() || matches!(mode, RetirementTimingMode::Traditional)
                    }),
                    "{case}"
                );
                retired += usize::from(is.retired_at.is_some());
                short += usize::from(is.first_unpaid_age.is_some());
                never_retired += usize::from(is.retired_at.is_none());
            }

            // The copy above is the original: path k of a run is the one-path run
            // seeded with seed ^ k, which the public function reports whole.
            if index == 0 {
                for (path, (copied, survived, fi_age)) in original.iter().take(2).enumerate() {
                    let alone = run_monte_carlo_with_mode_and_seed(
                        &plan,
                        portfolio,
                        1,
                        mode,
                        Some(SEED ^ path as u64),
                    );
                    assert_eq!(
                        bits(&alone.percentiles.p50),
                        bits(&copied.openings),
                        "{case}"
                    );
                    assert_eq!(
                        alone.final_portfolio_at_horizon.p50.to_bits(),
                        copied.close.to_bits(),
                        "{case}"
                    );
                    assert_eq!(alone.success_rate == 1.0, *survived, "{case}");
                    assert_eq!(alone.median_fire_age, *fi_age, "{case}");
                }
            }
        }
    }
    // The grid reaches every kind of path.
    assert!(
        retired > 1_000 && short > 500,
        "{retired} retired, {short} short"
    );
    if matches!(mode, RetirementTimingMode::Fire) {
        assert!(never_retired > 50, "{never_retired}");
    }
}

#[test]
fn every_simulated_path_is_unchanged_when_waiting_to_be_funded() {
    every_simulated_path_is_unchanged(RetirementTimingMode::Fire);
}

#[test]
fn every_simulated_path_is_unchanged_when_retiring_on_time() {
    every_simulated_path_is_unchanged(RetirementTimingMode::Traditional);
}
