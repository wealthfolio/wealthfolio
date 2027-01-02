use crate::profiles::ProfileAccess;
use std::sync::Arc;

use rust_decimal::prelude::ToPrimitive;

use crate::context::ServiceContext;
use wealthfolio_core::goals::{
    validate_retirement_plan, PairedMarketPath, RetirementProposal, RetirementProposalPlans,
};
use wealthfolio_core::planning::retirement::{
    normalize_retirement_plan_ages, RetirementPlan, RetirementTimingMode,
};
use wealthfolio_core::portfolio::fire::{
    project_retirement_with_mode, run_decision_sensitivity_matrix_with_mode,
    run_monte_carlo_with_mode_and_seed, run_scenario_analysis_with_mode, run_sorr,
    run_sorr_from_projection, run_stress_tests_with_mode,
};
use wealthfolio_core::portfolio::fire::{
    DecisionSensitivityMap, DecisionSensitivityMatrix, FireProjection, MonteCarloResult,
    PairedMarketRisk, ScenarioResult, SorrScenario, StressTestResult,
};
use wealthfolio_core::portfolio::valuation::CurrentAccountValuationService;
use wealthfolio_core::utils::time_utils::{parse_user_timezone_or_default, user_today};

const MAX_SIMS: u32 = 500_000;
const DEFAULT_SIMS: u32 = 10_000;

fn normalize_sim_count(n_sims: Option<u32>) -> u32 {
    n_sims.unwrap_or(DEFAULT_SIMS).clamp(1, MAX_SIMS)
}

fn normalize_and_validate_plan(
    mut plan: RetirementPlan,
    as_of: chrono::NaiveDate,
) -> Result<RetirementPlan, String> {
    normalize_retirement_plan_ages(&mut plan, as_of);
    validate_retirement_plan(&plan).map_err(|e| e.to_string())?;
    Ok(plan)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simulation_count_is_clamped_at_the_command_boundary() {
        assert_eq!(normalize_sim_count(Some(0)), 1);
        assert_eq!(normalize_sim_count(Some(42)), 42);
        assert_eq!(normalize_sim_count(Some(MAX_SIMS + 1)), MAX_SIMS);
        assert_eq!(normalize_sim_count(None), DEFAULT_SIMS);
    }
}

async fn build_valuation_map(
    state: &Arc<ServiceContext>,
) -> Result<std::collections::HashMap<String, f64>, String> {
    let accounts = state
        .account_service()
        .get_active_non_archived_accounts()
        .map_err(|e| e.to_string())?;
    let account_ids: Vec<String> = accounts.into_iter().map(|a| a.id).collect();
    let base_currency = state.get_base_currency();
    let timezone = state.get_timezone();
    let latest_snapshot_cutoff = user_today(parse_user_timezone_or_default(&timezone));
    let account_service = state.account_service();
    let snapshot_service = state.snapshot_service();
    let asset_service = state.asset_service();
    let quote_service = state.quote_service();
    let fx_service = state.fx_service();
    let service = CurrentAccountValuationService::new(
        account_service.as_ref(),
        snapshot_service.as_ref(),
        asset_service.as_ref(),
        quote_service,
        fx_service.as_ref(),
    );
    let response = service
        .get_current_valuation_for_scope(
            "all",
            &account_ids,
            &base_currency,
            latest_snapshot_cutoff,
            true,
        )
        .await
        .map_err(|e| e.to_string())?;

    let mut map = std::collections::HashMap::new();
    for v in &response.accounts {
        let value_in_base = v
            .total_value_base
            .to_f64()
            .ok_or_else(|| format!("Invalid base valuation total for account {}", v.account_id))?;
        map.insert(v.account_id.clone(), value_in_base);
    }
    Ok(map)
}

async fn resolve_retirement_inputs(
    state: &Arc<ServiceContext>,
    goal_id: &Option<String>,
    planner_mode: Option<RetirementTimingMode>,
    plan: RetirementPlan,
    current_portfolio: f64,
    as_of: chrono::NaiveDate,
) -> Result<(RetirementPlan, f64, RetirementTimingMode), String> {
    if let Some(goal_id) = goal_id {
        let valuation_map = build_valuation_map(state).await?;
        let prepared = state
            .goal_service()
            .prepare_retirement_simulation_input(goal_id, &valuation_map)
            .await
            .map_err(|e| e.to_string())?;
        Ok((
            prepared.plan,
            prepared.current_portfolio,
            prepared.planner_mode,
        ))
    } else {
        let plan = normalize_and_validate_plan(plan, as_of)?;
        Ok((
            plan,
            current_portfolio,
            planner_mode.unwrap_or(RetirementTimingMode::Fire),
        ))
    }
}

async fn run_retirement_blocking<T, F>(task: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    tokio::task::spawn_blocking(task).await.map_err(|err| {
        log::error!("Retirement calculation task failed: {err}");
        format!("Retirement calculation task failed: {err}")
    })
}

// ─── RetirementPlan-based commands ───────────────────────────────────────────

#[tauri::command]
pub async fn calculate_retirement_projection(
    plan: RetirementPlan,
    current_portfolio: f64,
    goal_id: Option<String>,
    planner_mode: Option<RetirementTimingMode>,
    state: ProfileAccess,
) -> Result<FireProjection, String> {
    let context = state.context()?;
    let as_of = user_today(parse_user_timezone_or_default(&context.get_timezone()));
    let (plan, current_portfolio, planner_mode) = resolve_retirement_inputs(
        &context,
        &goal_id,
        planner_mode,
        plan,
        current_portfolio,
        as_of,
    )
    .await?;
    Ok(project_retirement_with_mode(
        &plan,
        current_portfolio,
        planner_mode,
        as_of,
    ))
}

#[tauri::command]
pub async fn run_retirement_monte_carlo(
    plan: RetirementPlan,
    current_portfolio: f64,
    n_sims: Option<u32>,
    seed: Option<u64>,
    goal_id: Option<String>,
    planner_mode: Option<RetirementTimingMode>,
    state: ProfileAccess,
) -> Result<MonteCarloResult, String> {
    let context = state.context()?;
    let as_of = user_today(parse_user_timezone_or_default(&context.get_timezone()));
    let n = normalize_sim_count(n_sims);
    let (plan, current_portfolio, planner_mode) = resolve_retirement_inputs(
        &context,
        &goal_id,
        planner_mode,
        plan,
        current_portfolio,
        as_of,
    )
    .await?;
    run_retirement_blocking(move || {
        run_monte_carlo_with_mode_and_seed(&plan, current_portfolio, n, planner_mode, seed)
    })
    .await
}

/// The saved plan and a proposal on the same market paths. Saves nothing.
#[tauri::command]
pub async fn compare_retirement_market_risk(
    goal_id: String,
    proposal: RetirementProposal,
    n_sims: Option<u32>,
    state: ProfileAccess,
) -> Result<PairedMarketRisk, String> {
    let plans = prepare_proposal_plans(&state, &goal_id, &proposal).await?;
    let n = normalize_sim_count(n_sims);
    run_retirement_blocking(move || plans.market_risk(n)).await
}

/// One market path, year by year, as the saved plan and a proposal go through it.
#[tauri::command]
pub async fn replay_retirement_market_path(
    goal_id: String,
    proposal: RetirementProposal,
    path: u32,
    state: ProfileAccess,
) -> Result<PairedMarketPath, String> {
    let plans = prepare_proposal_plans(&state, &goal_id, &proposal).await?;
    run_retirement_blocking(move || plans.market_path(path)).await
}

async fn prepare_proposal_plans(
    state: &ProfileAccess,
    goal_id: &str,
    proposal: &RetirementProposal,
) -> Result<RetirementProposalPlans, String> {
    let context = state.context()?;
    let valuation_map = context
        .goal_service()
        .current_valuation_map()
        .await
        .map_err(|e| e.to_string())?;
    context
        .goal_service()
        .prepare_retirement_proposal_plans(goal_id, proposal, &valuation_map)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn run_retirement_stress_tests(
    plan: RetirementPlan,
    current_portfolio: f64,
    goal_id: Option<String>,
    planner_mode: Option<RetirementTimingMode>,
    state: ProfileAccess,
) -> Result<Vec<StressTestResult>, String> {
    let context = state.context()?;
    let as_of = user_today(parse_user_timezone_or_default(&context.get_timezone()));
    let (plan, current_portfolio, planner_mode) = resolve_retirement_inputs(
        &context,
        &goal_id,
        planner_mode,
        plan,
        current_portfolio,
        as_of,
    )
    .await?;
    run_retirement_blocking(move || {
        run_stress_tests_with_mode(&plan, current_portfolio, planner_mode, as_of)
    })
    .await
}

#[tauri::command]
pub async fn run_retirement_scenario_analysis(
    plan: RetirementPlan,
    current_portfolio: f64,
    goal_id: Option<String>,
    planner_mode: Option<RetirementTimingMode>,
    state: ProfileAccess,
) -> Result<Vec<ScenarioResult>, String> {
    let context = state.context()?;
    let as_of = user_today(parse_user_timezone_or_default(&context.get_timezone()));
    let (plan, current_portfolio, planner_mode) = resolve_retirement_inputs(
        &context,
        &goal_id,
        planner_mode,
        plan,
        current_portfolio,
        as_of,
    )
    .await?;
    run_retirement_blocking(move || {
        run_scenario_analysis_with_mode(&plan, current_portfolio, planner_mode, as_of)
    })
    .await
}

#[tauri::command]
pub async fn run_retirement_sorr(
    plan: RetirementPlan,
    portfolio_at_fire: f64,
    retirement_start_age: u32,
    goal_id: Option<String>,
    state: ProfileAccess,
) -> Result<Vec<SorrScenario>, String> {
    let context = state.context()?;
    let as_of = user_today(parse_user_timezone_or_default(&context.get_timezone()));
    if let Some(goal_id) = &goal_id {
        // A saved goal's crash paths start from the balances its own projection
        // retires on. The age and total sent with the request are what the page
        // shows, and are only checked against it.
        let valuation_map = build_valuation_map(&context).await?;
        let prepared = context
            .goal_service()
            .prepare_retirement_simulation_input(goal_id, &valuation_map)
            .await
            .map_err(|e| e.to_string())?;
        return run_retirement_blocking(move || {
            run_sorr_from_projection(
                &prepared.plan,
                prepared.current_portfolio,
                prepared.planner_mode,
                as_of,
                retirement_start_age,
                portfolio_at_fire,
            )
        })
        .await?
        // The refusal's code, which the page turns into its own words.
        .map_err(String::from);
    }
    let plan = normalize_and_validate_plan(plan, as_of)?;
    run_retirement_blocking(move || run_sorr(&plan, portfolio_at_fire, retirement_start_age)).await
}

#[tauri::command]
pub async fn run_retirement_decision_sensitivity_map(
    plan: RetirementPlan,
    current_portfolio: f64,
    map: DecisionSensitivityMap,
    goal_id: Option<String>,
    planner_mode: Option<RetirementTimingMode>,
    state: ProfileAccess,
) -> Result<DecisionSensitivityMatrix, String> {
    let context = state.context()?;
    let as_of = user_today(parse_user_timezone_or_default(&context.get_timezone()));
    let (plan, current_portfolio, planner_mode) = resolve_retirement_inputs(
        &context,
        &goal_id,
        planner_mode,
        plan,
        current_portfolio,
        as_of,
    )
    .await?;
    run_retirement_blocking(move || {
        run_decision_sensitivity_matrix_with_mode(
            &plan,
            current_portfolio,
            planner_mode,
            map,
            as_of,
        )
    })
    .await
}
