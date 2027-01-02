use std::sync::Arc;

use crate::{
    error::{ApiError, ApiResult},
    main_lib::AppState,
};
use axum::{
    extract::Path,
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use wealthfolio_core::{
    goals::{
        validate_retirement_plan, ApplyRetirementProposal, Goal, GoalFundingRule,
        GoalFundingRuleInput, GoalPlan, GoalUpdate, NewGoal, PairedMarketPath,
        RetirementComparison, RetirementProposal, SaveGoalPlan,
    },
    planning::retirement::{normalize_retirement_plan_ages, RetirementPlan, RetirementTimingMode},
    planning::{compute_save_up_overview, validate_save_up_input, SaveUpInput, SaveUpOverview},
    portfolio::fire::{
        self, DecisionSensitivityMap, DecisionSensitivityMatrix, MonteCarloResult,
        PairedMarketRisk, RetirementOverview, ScenarioResult, SorrScenario, StressTestResult,
    },
    utils::time_utils::{parse_user_timezone_or_default, user_today},
};

async fn get_goals(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<Vec<Goal>>> {
    let goals = state.goal_service.get_goals()?;
    Ok(Json(goals))
}

async fn get_goal(
    Path(id): Path<String>,
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<Goal>> {
    let goal = state.goal_service.get_goal(&id)?;
    Ok(Json(goal))
}

async fn create_goal(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(mut goal): Json<NewGoal>,
) -> ApiResult<Json<Goal>> {
    goal.currency = Some(
        state
            .base_currency
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone(),
    );
    let g = state.goal_service.create_goal(goal).await?;
    Ok(Json(g))
}

async fn update_goal(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(mut goal): Json<GoalUpdate>,
) -> ApiResult<Json<Goal>> {
    goal.goal.currency = Some(
        state
            .base_currency
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone(),
    );
    let goal = state.goal_service.update_goal(goal).await?;
    emit_goal_summaries_updated(&state.event_bus, std::slice::from_ref(&goal), true);
    Ok(Json(goal))
}

async fn delete_goal(
    Path(id): Path<String>,
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<StatusCode> {
    let goal = state.goal_service.get_goal(&id).ok();
    let deleted = state.goal_service.delete_goal(id).await?;
    // A deleted savings goal releases its shares, which changes what retirement
    // counts; other clients refresh their goal caches from this event.
    if let Some(goal) = goal.filter(|_| deleted > 0) {
        emit_goal_summaries_updated(&state.event_bus, std::slice::from_ref(&goal), true);
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn get_goal_funding(
    Path(id): Path<String>,
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<Vec<GoalFundingRule>>> {
    let rules = state.goal_service.get_goal_funding(&id)?;
    Ok(Json(rules))
}

async fn save_goal_funding(
    Path(id): Path<String>,
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(rules): Json<Vec<GoalFundingRuleInput>>,
) -> ApiResult<Json<Vec<GoalFundingRule>>> {
    let result = state.goal_service.save_goal_funding(&id, rules).await?;
    refresh_goal_summary_after_save(&state, &id).await;
    Ok(Json(result))
}

async fn get_goal_plan(
    Path(id): Path<String>,
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<Option<GoalPlan>>> {
    let plan = state.goal_service.get_goal_plan(&id)?;
    Ok(Json(plan))
}

async fn save_goal_plan(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(mut plan): Json<SaveGoalPlan>,
) -> ApiResult<Json<GoalPlan>> {
    let goal_id = plan.goal_id.clone();
    let base_currency = state
        .base_currency
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    normalize_plan_currency_to_base(&mut plan, &base_currency);
    let result = state.goal_service.save_goal_plan(plan).await?;
    refresh_goal_summary_after_save(&state, &goal_id).await;
    Ok(Json(result))
}

async fn refresh_goal_summary_after_save(state: &Arc<AppState>, goal_id: &str) -> Option<Goal> {
    match state.goal_service.refresh_goal_summary(goal_id).await {
        Ok(goal) => {
            emit_goal_summaries_updated(&state.event_bus, std::slice::from_ref(&goal), true);
            Some(goal)
        }
        Err(error) => {
            tracing::warn!(
                "Failed to refresh goal summary after save for {goal_id} ({})",
                wealthfolio_core::goals::summary_refresh_error_kind(&error)
            );
            None
        }
    }
}

pub(crate) fn emit_goal_summaries_updated(
    bus: &crate::events::EventBus,
    goals: &[Goal],
    inputs_changed: bool,
) {
    if let Some(payload) =
        wealthfolio_core::goals::GoalSummariesUpdated::from_goals(goals, inputs_changed)
    {
        bus.publish(crate::events::ServerEvent::with_payload(
            crate::events::GOAL_SUMMARIES_UPDATED,
            serde_json::json!(payload),
        ));
    }
}

fn normalize_plan_currency_to_base(plan: &mut SaveGoalPlan, base_currency: &str) {
    if plan.plan_kind != "retirement" {
        return;
    }
    if let Ok(mut settings) = serde_json::from_str::<serde_json::Value>(&plan.settings_json) {
        if let Some(object) = settings.as_object_mut() {
            object.insert(
                "currency".to_string(),
                serde_json::Value::String(base_currency.to_string()),
            );
        }
        if let Ok(settings_json) = serde_json::to_string(&settings) {
            plan.settings_json = settings_json;
        }
    }
}

async fn delete_goal_plan(
    Path(id): Path<String>,
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<StatusCode> {
    let _ = state.goal_service.delete_goal_plan(&id).await?;
    refresh_goal_summary_after_save(&state, &id).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn refresh_goal_summary(
    Path(id): Path<String>,
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<Goal>> {
    let goal = state.goal_service.refresh_goal_summary(&id).await?;
    emit_goal_summaries_updated(&state.event_bus, std::slice::from_ref(&goal), false);
    Ok(Json(goal))
}

async fn refresh_all_goal_summaries(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<Vec<Goal>>> {
    let goals = state.goal_service.refresh_all_goal_summaries().await?;
    emit_goal_summaries_updated(&state.event_bus, &goals, false);
    Ok(Json(goals))
}

async fn get_retirement_overview(
    Path(id): Path<String>,
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<RetirementOverview>> {
    let valuation_map = state.goal_service.current_valuation_map().await?;
    let overview = state
        .goal_service
        .compute_retirement_overview(&id, &valuation_map)
        .await?;
    Ok(Json(overview))
}

async fn compare_retirement_proposal(
    Path(id): Path<String>,
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(proposal): Json<RetirementProposal>,
) -> ApiResult<Json<RetirementComparison>> {
    let valuation_map = state.goal_service.current_valuation_map().await?;
    let comparison = state
        .goal_service
        .compare_retirement_proposal(&id, &proposal, &valuation_map)
        .await?;
    Ok(Json(comparison))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RetirementMarketRiskRequest {
    proposal: RetirementProposal,
    n_sims: Option<u32>,
}

/// The saved plan and a proposal on the same market paths. Saves nothing.
async fn compare_retirement_market_risk(
    Path(id): Path<String>,
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(req): Json<RetirementMarketRiskRequest>,
) -> ApiResult<Json<PairedMarketRisk>> {
    let valuation_map = state.goal_service.current_valuation_map().await?;
    let plans = state
        .goal_service
        .prepare_retirement_proposal_plans(&id, &req.proposal, &valuation_map)
        .await?;
    let n = normalize_sim_count(req.n_sims);
    Ok(Json(
        run_retirement_blocking(move || plans.market_risk(n)).await?,
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RetirementMarketPathRequest {
    proposal: RetirementProposal,
    path: u32,
}

/// One market path, year by year, as the saved plan and a proposal go through it.
async fn replay_retirement_market_path(
    Path(id): Path<String>,
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(req): Json<RetirementMarketPathRequest>,
) -> ApiResult<Json<PairedMarketPath>> {
    let valuation_map = state.goal_service.current_valuation_map().await?;
    let plans = state
        .goal_service
        .prepare_retirement_proposal_plans(&id, &req.proposal, &valuation_map)
        .await?;
    Ok(Json(
        run_retirement_blocking(move || plans.market_path(req.path)).await?,
    ))
}

/// Saves a reviewed proposal. Refused with `GOAL_PLAN_CHANGED`, and nothing written,
/// when the plan, its funding or the account values moved since the review.
async fn apply_retirement_proposal(
    Path(id): Path<String>,
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(request): Json<ApplyRetirementProposal>,
) -> ApiResult<Json<GoalPlan>> {
    let valuation_map = state.goal_service.current_valuation_map().await?;
    let plan = state
        .goal_service
        .apply_retirement_proposal(&id, &request, &valuation_map)
        .await?;
    refresh_goal_summary_after_save(&state, &id).await;
    Ok(Json(plan))
}

async fn get_save_up_overview(
    Path(id): Path<String>,
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<SaveUpOverview>> {
    let valuation_map = state.goal_service.current_valuation_map().await?;
    let overview = state
        .goal_service
        .compute_save_up_overview(&id, &valuation_map)
        .await?;
    Ok(Json(overview))
}

async fn preview_save_up_overview(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(input): Json<SaveUpInput>,
) -> ApiResult<Json<SaveUpOverview>> {
    let as_of = user_today(parse_user_timezone_or_default(
        &state
            .timezone
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner()),
    ));
    validate_save_up_input(&input, as_of)?;
    Ok(Json(compute_save_up_overview(&input, as_of)))
}

// ─── RetirementPlan-based Simulation Endpoints ───────────────────────────────

const MAX_SIMS: u32 = 500_000;
const DEFAULT_SIMS: u32 = 10_000;

fn normalize_sim_count(n_sims: Option<u32>) -> u32 {
    n_sims.unwrap_or(DEFAULT_SIMS).clamp(1, MAX_SIMS)
}

#[cfg(test)]
mod retirement_simulation_tests {
    use super::*;

    #[test]
    fn simulation_count_is_clamped_at_the_http_boundary() {
        assert_eq!(normalize_sim_count(Some(0)), 1);
        assert_eq!(normalize_sim_count(Some(42)), 42);
        assert_eq!(normalize_sim_count(Some(MAX_SIMS + 1)), MAX_SIMS);
        assert_eq!(normalize_sim_count(None), DEFAULT_SIMS);
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RetirementSimulationRequest {
    plan: RetirementPlan,
    current_portfolio: f64,
    goal_id: Option<String>,
    planner_mode: Option<RetirementTimingMode>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RetirementDecisionSensitivityMapRequest {
    plan: RetirementPlan,
    current_portfolio: f64,
    map: DecisionSensitivityMap,
    goal_id: Option<String>,
    planner_mode: Option<RetirementTimingMode>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RetirementMonteCarloRequest {
    plan: RetirementPlan,
    current_portfolio: f64,
    n_sims: Option<u32>,
    seed: Option<u64>,
    goal_id: Option<String>,
    planner_mode: Option<RetirementTimingMode>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RetirementSorrRequest {
    plan: RetirementPlan,
    portfolio_at_fire: f64,
    retirement_start_age: u32,
    goal_id: Option<String>,
}

async fn resolve_retirement_inputs(
    state: &Arc<AppState>,
    goal_id: &Option<String>,
    planner_mode: Option<RetirementTimingMode>,
    plan: RetirementPlan,
    current_portfolio: f64,
    as_of: chrono::NaiveDate,
) -> ApiResult<(RetirementPlan, f64, RetirementTimingMode)> {
    if let Some(goal_id) = goal_id {
        let valuation_map = state.goal_service.current_valuation_map().await?;
        let prepared = state
            .goal_service
            .prepare_retirement_simulation_input(goal_id, &valuation_map)
            .await?;
        Ok((
            prepared.plan,
            prepared.current_portfolio,
            prepared.planner_mode,
        ))
    } else {
        let mut plan = plan;
        normalize_retirement_plan_ages(&mut plan, as_of);
        validate_retirement_plan(&plan)?;
        Ok((
            plan,
            current_portfolio,
            planner_mode.unwrap_or(RetirementTimingMode::Fire),
        ))
    }
}

async fn run_retirement_blocking<T, F>(task: F) -> ApiResult<T>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    tokio::task::spawn_blocking(task).await.map_err(|err| {
        tracing::error!("Retirement calculation task failed: {err}");
        ApiError::Internal(format!("Retirement calculation task failed: {err}"))
    })
}

async fn retirement_projection(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(req): Json<RetirementSimulationRequest>,
) -> ApiResult<Json<fire::FireProjection>> {
    let as_of = user_today(parse_user_timezone_or_default(
        &state
            .timezone
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner()),
    ));
    let (plan, current_portfolio, planner_mode) = resolve_retirement_inputs(
        &state,
        &req.goal_id,
        req.planner_mode,
        req.plan,
        req.current_portfolio,
        as_of,
    )
    .await?;
    let result = fire::project_retirement_with_mode(&plan, current_portfolio, planner_mode, as_of);
    Ok(Json(result))
}

async fn retirement_monte_carlo(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(req): Json<RetirementMonteCarloRequest>,
) -> ApiResult<Json<MonteCarloResult>> {
    let as_of = user_today(parse_user_timezone_or_default(
        &state
            .timezone
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner()),
    ));
    let n = normalize_sim_count(req.n_sims);
    let (plan, current_portfolio, planner_mode) = resolve_retirement_inputs(
        &state,
        &req.goal_id,
        req.planner_mode,
        req.plan,
        req.current_portfolio,
        as_of,
    )
    .await?;
    let result = run_retirement_blocking(move || {
        fire::run_monte_carlo_with_mode_and_seed(
            &plan,
            current_portfolio,
            n,
            planner_mode,
            req.seed,
        )
    })
    .await?;
    Ok(Json(result))
}

async fn retirement_stress_tests(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(req): Json<RetirementSimulationRequest>,
) -> ApiResult<Json<Vec<StressTestResult>>> {
    let as_of = user_today(parse_user_timezone_or_default(
        &state
            .timezone
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner()),
    ));
    let (plan, current_portfolio, planner_mode) = resolve_retirement_inputs(
        &state,
        &req.goal_id,
        req.planner_mode,
        req.plan,
        req.current_portfolio,
        as_of,
    )
    .await?;
    let result = run_retirement_blocking(move || {
        fire::run_stress_tests_with_mode(&plan, current_portfolio, planner_mode, as_of)
    })
    .await?;
    Ok(Json(result))
}

async fn retirement_scenario_analysis(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(req): Json<RetirementSimulationRequest>,
) -> ApiResult<Json<Vec<ScenarioResult>>> {
    let as_of = user_today(parse_user_timezone_or_default(
        &state
            .timezone
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner()),
    ));
    let (plan, current_portfolio, planner_mode) = resolve_retirement_inputs(
        &state,
        &req.goal_id,
        req.planner_mode,
        req.plan,
        req.current_portfolio,
        as_of,
    )
    .await?;
    let result = run_retirement_blocking(move || {
        fire::run_scenario_analysis_with_mode(&plan, current_portfolio, planner_mode, as_of)
    })
    .await?;
    Ok(Json(result))
}

async fn retirement_decision_sensitivity_map(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(req): Json<RetirementDecisionSensitivityMapRequest>,
) -> ApiResult<Json<DecisionSensitivityMatrix>> {
    let as_of = user_today(parse_user_timezone_or_default(
        &state
            .timezone
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner()),
    ));
    let (plan, current_portfolio, planner_mode) = resolve_retirement_inputs(
        &state,
        &req.goal_id,
        req.planner_mode,
        req.plan,
        req.current_portfolio,
        as_of,
    )
    .await?;
    let result = run_retirement_blocking(move || {
        fire::run_decision_sensitivity_matrix_with_mode(
            &plan,
            current_portfolio,
            planner_mode,
            req.map,
            as_of,
        )
    })
    .await?;
    Ok(Json(result))
}

async fn retirement_sequence_of_returns(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(req): Json<RetirementSorrRequest>,
) -> ApiResult<Json<Vec<SorrScenario>>> {
    let as_of = user_today(parse_user_timezone_or_default(
        &state
            .timezone
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner()),
    ));
    if let Some(goal_id) = &req.goal_id {
        // A saved goal's crash paths start from the balances its own projection
        // retires on. The age and total sent with the request are what the page
        // shows, and are only checked against it.
        let valuation_map = state.goal_service.current_valuation_map().await?;
        let prepared = state
            .goal_service
            .prepare_retirement_simulation_input(goal_id, &valuation_map)
            .await?;
        let result = run_retirement_blocking(move || {
            fire::run_sorr_from_projection(
                &prepared.plan,
                prepared.current_portfolio,
                prepared.planner_mode,
                as_of,
                req.retirement_start_age,
                req.portfolio_at_fire,
            )
        })
        .await??;
        return Ok(Json(result));
    }
    let mut plan = req.plan;
    normalize_retirement_plan_ages(&mut plan, as_of);
    validate_retirement_plan(&plan)?;
    let result = run_retirement_blocking(move || {
        fire::run_sorr(&plan, req.portfolio_at_fire, req.retirement_start_age)
    })
    .await?;
    Ok(Json(result))
}

pub fn router<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route("/goals", get(get_goals).post(create_goal).put(update_goal))
        .route("/goals/{id}", get(get_goal).delete(delete_goal))
        .route(
            "/goals/{id}/funding",
            get(get_goal_funding).put(save_goal_funding),
        )
        .route(
            "/goals/{id}/plan",
            get(get_goal_plan).delete(delete_goal_plan),
        )
        .route("/goals/{id}/refresh-summary", post(refresh_goal_summary))
        .route("/goals/refresh-summaries", post(refresh_all_goal_summaries))
        .route(
            "/goals/{id}/retirement/overview",
            get(get_retirement_overview),
        )
        .route(
            "/goals/{id}/retirement/compare",
            post(compare_retirement_proposal),
        )
        .route(
            "/goals/{id}/retirement/apply",
            post(apply_retirement_proposal),
        )
        .route(
            "/goals/{id}/retirement/compare/market-risk",
            post(compare_retirement_market_risk),
        )
        .route(
            "/goals/{id}/retirement/compare/market-path",
            post(replay_retirement_market_path),
        )
        .route("/goals/{id}/save-up/overview", get(get_save_up_overview))
        .route("/goals/save-up/preview", post(preview_save_up_overview))
        .route("/goals/plan", post(save_goal_plan))
        // RetirementPlan-based simulation endpoints
        .route(
            "/goals/retirement/projection",
            axum::routing::post(retirement_projection),
        )
        .route(
            "/goals/retirement/monte-carlo",
            axum::routing::post(retirement_monte_carlo),
        )
        .route(
            "/goals/retirement/stress-tests",
            axum::routing::post(retirement_stress_tests),
        )
        .route(
            "/goals/retirement/scenario-analysis",
            axum::routing::post(retirement_scenario_analysis),
        )
        .route(
            "/goals/retirement/decision-sensitivity-map",
            axum::routing::post(retirement_decision_sensitivity_map),
        )
        .route(
            "/goals/retirement/sequence-of-returns",
            axum::routing::post(retirement_sequence_of_returns),
        )
}
