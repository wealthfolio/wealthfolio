use std::sync::Arc;

use crate::{
    api::shared::{process_portfolio_job, PortfolioJobConfig},
    error::{ApiError, ApiResult},
    events::{
        MarketSyncResult, ServerEvent, MARKET_SYNC_COMPLETE, MARKET_SYNC_ERROR, MARKET_SYNC_START,
    },
    main_lib::AppState,
};
use axum::{
    http::HeaderMap,
    routing::{get, post},
    Json, Router,
};
use serde_json::json;
use wealthfolio_core::{
    health::{
        match_option_expiry_contracts, FixAction, HealthConfig, HealthStatus,
        MatchOptionExpiryContractsPayload, MATCH_OPTION_EXPIRY_CONTRACTS_FIX,
    },
    quotes::MarketSyncMode,
};

/// Get current health status (cached or coalesced fresh check).
async fn get_health_status(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    headers: HeaderMap,
) -> ApiResult<Json<HealthStatus>> {
    let client_timezone = extract_client_timezone(&headers);
    let status = get_or_run_health_checks_internal(&state, client_timezone.as_deref()).await?;
    Ok(Json(status))
}

/// Run health checks and return fresh status.
async fn run_health_checks(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    headers: HeaderMap,
) -> ApiResult<Json<HealthStatus>> {
    let client_timezone = extract_client_timezone(&headers);
    let status = run_health_checks_internal(&state, client_timezone.as_deref()).await?;
    Ok(Json(status))
}

/// Coalesces concurrent cold-cache status reads through `HealthService`.
async fn get_or_run_health_checks_internal(
    state: &Arc<AppState>,
    client_timezone: Option<&str>,
) -> Result<HealthStatus, anyhow::Error> {
    let read_settings = || {
        let base_currency = state
            .base_currency
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        let timezone = state
            .timezone
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        (base_currency, Some(timezone))
    };
    state
        .health_service
        .get_or_run_full_checks(
            &read_settings,
            state.account_service.clone(),
            state.holdings_service.clone(),
            state.quote_service.clone(),
            state.asset_service.clone(),
            state.taxonomy_service.clone(),
            state.valuation_service.clone(),
            state.snapshot_service.clone(),
            state.activity_service.clone(),
            state.lots_repository.clone(),
            client_timezone,
        )
        .await
        .map_err(|e| anyhow::anyhow!(e.to_string()))
}

/// Internal function to run health checks.
async fn run_health_checks_internal(
    state: &Arc<AppState>,
    client_timezone: Option<&str>,
) -> Result<HealthStatus, anyhow::Error> {
    let read_settings = || {
        let base_currency = state
            .base_currency
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        let timezone = state
            .timezone
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        (base_currency, Some(timezone))
    };
    state
        .health_service
        .run_full_checks(
            &read_settings,
            state.account_service.clone(),
            state.holdings_service.clone(),
            state.quote_service.clone(),
            state.asset_service.clone(),
            state.taxonomy_service.clone(),
            state.valuation_service.clone(),
            state.snapshot_service.clone(),
            state.activity_service.clone(),
            state.lots_repository.clone(),
            client_timezone,
        )
        .await
        .map_err(|e| anyhow::anyhow!(e.to_string()))
}

fn extract_client_timezone(headers: &HeaderMap) -> Option<String> {
    headers
        .get("X-Client-Timezone")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|tz| !tz.is_empty())
        .map(ToString::to_string)
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct DismissRequest {
    issue_id: String,
    data_hash: String,
}

/// Dismiss a health issue.
async fn dismiss_health_issue(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<DismissRequest>,
) -> ApiResult<()> {
    state
        .health_service
        .dismiss_issue(&body.issue_id, &body.data_hash)
        .await?;
    Ok(())
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct RestoreRequest {
    issue_id: String,
}

/// Restore a dismissed health issue.
async fn restore_health_issue(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<RestoreRequest>,
) -> ApiResult<()> {
    state.health_service.restore_issue(&body.issue_id).await?;
    Ok(())
}

/// Get list of dismissed issue IDs.
async fn get_dismissed_health_issues(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<Vec<String>>> {
    let ids = state.health_service.get_dismissed_ids().await?;
    Ok(Json(ids))
}

/// Execute a fix action.
async fn execute_health_fix(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(action): Json<FixAction>,
) -> ApiResult<()> {
    // Handle migrate_legacy_classifications action specially
    if action.id == "migrate_legacy_classifications" {
        wealthfolio_core::health::migrate_legacy_classifications(
            state.asset_service.as_ref(),
            state.taxonomy_service.as_ref(),
        )
        .await?;
        return Ok(());
    }

    // Handle sync_prices / retry_sync by triggering an actual market data sync
    if action.id == "sync_prices" || action.id == "retry_sync" {
        let asset_ids: Vec<String> = serde_json::from_value(action.payload.clone())
            .map_err(|e| anyhow::anyhow!("Invalid payload for {}: {}", action.id, e))?;
        if asset_ids.is_empty() {
            return Err(ApiError::BadRequest(
                "No assets selected for price sync".to_string(),
            ));
        }

        state.event_bus.publish(ServerEvent::new(MARKET_SYNC_START));

        match state
            .quote_service
            .sync(
                wealthfolio_core::quotes::SyncMode::Incremental,
                Some(asset_ids),
            )
            .await
        {
            Ok(result) => {
                let skipped_reasons: Vec<(String, String)> = result
                    .skipped_reasons
                    .into_iter()
                    .map(|(asset_id, reason)| (asset_id, reason.to_string()))
                    .collect();
                state.event_bus.publish(ServerEvent::with_payload(
                    MARKET_SYNC_COMPLETE,
                    json!(MarketSyncResult {
                        failed_syncs: result.failures,
                        skipped_reasons,
                        show_skipped_reasons: true,
                    }),
                ));
            }
            Err(error) => {
                let message = format!("Market data sync failed: {}", error);
                state
                    .event_bus
                    .publish(ServerEvent::with_payload(MARKET_SYNC_ERROR, json!(message)));
                return Err(anyhow::anyhow!(message).into());
            }
        }

        state.health_service.clear_cache().await;
        return Ok(());
    }

    // Move option expiries recorded against a stock onto their contracts.
    // The activity updates emit domain events, which recalculate the accounts.
    if action.id == MATCH_OPTION_EXPIRY_CONTRACTS_FIX {
        let payload: MatchOptionExpiryContractsPayload =
            serde_json::from_value(action.payload.clone()).map_err(|e| {
                ApiError::BadRequest(format!("Invalid payload for {}: {}", action.id, e))
            })?;
        let timezone = state
            .timezone
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        match_option_expiry_contracts(
            state.activity_service.clone(),
            state.account_service.clone(),
            state.asset_service.clone(),
            state.snapshot_service.clone(),
            payload,
            Some(timezone).filter(|tz| !tz.trim().is_empty()),
        )
        .await?;
        state.health_service.clear_cache().await;
        return Ok(());
    }

    // Handle rebuild_account_history by running an account-scoped full snapshot
    // + valuation recalculation via the shared portfolio job pipeline.
    if action.id == "rebuild_account_history" {
        let account_ids: Vec<String> = serde_json::from_value(action.payload.clone())
            .map_err(|e| anyhow::anyhow!("Invalid payload for {}: {}", action.id, e))?;
        if account_ids.is_empty() {
            return Err(ApiError::BadRequest(
                "No accounts selected for history rebuild".to_string(),
            ));
        }

        let job_config = PortfolioJobConfig {
            account_ids: Some(account_ids),
            // Prices/valuations were already fixed by the user; just rebuild.
            market_sync_mode: MarketSyncMode::Incremental { asset_ids: None },
            force_full: true,
        };

        process_portfolio_job(state.clone(), job_config)
            .await
            .map_err(|e| anyhow::anyhow!("Account history rebuild failed: {}", e))?;

        state.health_service.clear_cache().await;
        return Ok(());
    }

    state.health_service.execute_fix(&action).await?;
    Ok(())
}

/// Get health configuration.
async fn get_health_config(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<HealthConfig>> {
    let config = state.health_service.get_config().await;
    Ok(Json(config))
}

/// Update health configuration.
async fn update_health_config(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(config): Json<HealthConfig>,
) -> ApiResult<()> {
    state.health_service.update_config(config).await?;
    Ok(())
}

pub fn router<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route("/health/status", get(get_health_status))
        .route("/health/check", post(run_health_checks))
        .route("/health/dismiss", post(dismiss_health_issue))
        .route("/health/restore", post(restore_health_issue))
        .route("/health/dismissed", get(get_dismissed_health_issues))
        .route("/health/fix", post(execute_health_fix))
        .route(
            "/health/config",
            get(get_health_config).put(update_health_config),
        )
}
