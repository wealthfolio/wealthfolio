//! Thin Axum handlers for directional encrypted household balance sharing (v1).

use async_trait::async_trait;
use axum::{
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use std::sync::Arc;
use wealthfolio_connect::household::{
    claim_partner_pairing, get_shared_net_worth_view, poll_partner_pairing,
    publish_all_outgoing_balances, revoke_grant, start_partner_pairing, update_shared_accounts,
    HouseholdConfigStore, HouseholdPairingClaimResult, HouseholdPairingPollResult,
    HouseholdPairingStartResult, HouseholdRuntimeDeps, HouseholdSharedNetWorthView,
    PublishHouseholdBalancesResult, SharedAccountSelectionInput,
};
use wealthfolio_storage_sqlite::sync::AppSyncRepository;

use super::connect::{cloud_api_base_url, connect_control_error, ConnectTokenSource};
use crate::error::ApiResult;
use crate::main_lib::AppState;

struct AppSyncHouseholdConfigStore<'a>(&'a AppSyncRepository);

#[async_trait]
impl HouseholdConfigStore for AppSyncHouseholdConfigStore<'_> {
    fn get_config(&self, key: &str) -> Result<Option<String>, String> {
        self.0
            .get_local_device_setting(key)
            .map_err(|e| e.to_string())
    }

    async fn set_config(&self, key: &str, value: &str) -> Result<(), String> {
        self.0
            .set_local_device_setting(key.to_string(), value.to_string())
            .await
            .map_err(|e| e.to_string())
    }

    async fn delete_config(&self, key: &str) -> Result<(), String> {
        self.0
            .delete_local_device_setting(key.to_string())
            .await
            .map_err(|e| e.to_string())
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StartPairingBody {
    recipient_user_id: String,
    #[serde(default)]
    accounts: Vec<SharedAccountSelectionInput>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClaimPairingBody {
    invite_token: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PollPairingBody {
    session_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateAccountsBody {
    grant_id: String,
    #[serde(default)]
    accounts: Vec<SharedAccountSelectionInput>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RevokeGrantBody {
    grant_id: String,
    #[serde(default)]
    reason: Option<String>,
}

async fn resolve_token_and_url(state: &AppState) -> ApiResult<(String, String)> {
    let url = cloud_api_base_url()?;
    let token = ConnectTokenSource::from_state(state).mint().await?;
    Ok((url, token))
}

fn read_state_base_currency(state: &AppState) -> String {
    state
        .base_currency
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

fn read_state_timezone(state: &AppState) -> String {
    state
        .timezone
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

async fn get_household_shared_net_worth(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<HouseholdSharedNetWorthView>> {
    let (cloud_api_url, access_token) = resolve_token_and_url(&state).await?;
    let base_currency = read_state_base_currency(&state);
    let timezone = read_state_timezone(&state);
    let config_store = AppSyncHouseholdConfigStore(state.app_sync_repository.as_ref());
    let deps = HouseholdRuntimeDeps {
        cloud_api_url: &cloud_api_url,
        access_token: &access_token,
        base_currency: &base_currency,
        timezone: &timezone,
        secret_store: Arc::clone(&state.secret_store),
        config_store: &config_store,
        account_service: state.account_service.as_ref(),
        snapshot_service: state.snapshot_service.as_ref(),
        asset_service: state.asset_service.as_ref(),
        quote_service: state.quote_service.clone()
            as Arc<dyn wealthfolio_core::quotes::QuoteServiceTrait>,
        fx_service: state.fx_service.as_ref(),
    };
    let result = get_shared_net_worth_view(&state.household_sharing_runtime, &deps)
        .await
        .map_err(connect_control_error)?;
    Ok(Json(result))
}

async fn start_household_partner_pairing(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<StartPairingBody>,
) -> ApiResult<Json<HouseholdPairingStartResult>> {
    let (cloud_api_url, access_token) = resolve_token_and_url(&state).await?;
    let base_currency = read_state_base_currency(&state);
    let timezone = read_state_timezone(&state);
    let config_store = AppSyncHouseholdConfigStore(state.app_sync_repository.as_ref());
    let deps = HouseholdRuntimeDeps {
        cloud_api_url: &cloud_api_url,
        access_token: &access_token,
        base_currency: &base_currency,
        timezone: &timezone,
        secret_store: Arc::clone(&state.secret_store),
        config_store: &config_store,
        account_service: state.account_service.as_ref(),
        snapshot_service: state.snapshot_service.as_ref(),
        asset_service: state.asset_service.as_ref(),
        quote_service: state.quote_service.clone()
            as Arc<dyn wealthfolio_core::quotes::QuoteServiceTrait>,
        fx_service: state.fx_service.as_ref(),
    };
    let result = start_partner_pairing(
        &state.household_sharing_runtime,
        &deps,
        &body.recipient_user_id,
        &body.accounts,
    )
    .await
    .map_err(connect_control_error)?;
    Ok(Json(result))
}

async fn claim_household_partner_pairing(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<ClaimPairingBody>,
) -> ApiResult<Json<HouseholdPairingClaimResult>> {
    let (cloud_api_url, access_token) = resolve_token_and_url(&state).await?;
    let base_currency = read_state_base_currency(&state);
    let timezone = read_state_timezone(&state);
    let config_store = AppSyncHouseholdConfigStore(state.app_sync_repository.as_ref());
    let deps = HouseholdRuntimeDeps {
        cloud_api_url: &cloud_api_url,
        access_token: &access_token,
        base_currency: &base_currency,
        timezone: &timezone,
        secret_store: Arc::clone(&state.secret_store),
        config_store: &config_store,
        account_service: state.account_service.as_ref(),
        snapshot_service: state.snapshot_service.as_ref(),
        asset_service: state.asset_service.as_ref(),
        quote_service: state.quote_service.clone()
            as Arc<dyn wealthfolio_core::quotes::QuoteServiceTrait>,
        fx_service: state.fx_service.as_ref(),
    };
    let result = claim_partner_pairing(&state.household_sharing_runtime, &deps, &body.invite_token)
        .await
        .map_err(connect_control_error)?;
    Ok(Json(result))
}

async fn poll_household_partner_pairing(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<PollPairingBody>,
) -> ApiResult<Json<HouseholdPairingPollResult>> {
    let (cloud_api_url, access_token) = resolve_token_and_url(&state).await?;
    let base_currency = read_state_base_currency(&state);
    let timezone = read_state_timezone(&state);
    let config_store = AppSyncHouseholdConfigStore(state.app_sync_repository.as_ref());
    let deps = HouseholdRuntimeDeps {
        cloud_api_url: &cloud_api_url,
        access_token: &access_token,
        base_currency: &base_currency,
        timezone: &timezone,
        secret_store: Arc::clone(&state.secret_store),
        config_store: &config_store,
        account_service: state.account_service.as_ref(),
        snapshot_service: state.snapshot_service.as_ref(),
        asset_service: state.asset_service.as_ref(),
        quote_service: state.quote_service.clone()
            as Arc<dyn wealthfolio_core::quotes::QuoteServiceTrait>,
        fx_service: state.fx_service.as_ref(),
    };
    let result = poll_partner_pairing(&state.household_sharing_runtime, &deps, &body.session_id)
        .await
        .map_err(connect_control_error)?;
    Ok(Json(result))
}

async fn update_household_shared_accounts(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<UpdateAccountsBody>,
) -> ApiResult<Json<PublishHouseholdBalancesResult>> {
    let (cloud_api_url, access_token) = resolve_token_and_url(&state).await?;
    let base_currency = read_state_base_currency(&state);
    let timezone = read_state_timezone(&state);
    let config_store = AppSyncHouseholdConfigStore(state.app_sync_repository.as_ref());
    let deps = HouseholdRuntimeDeps {
        cloud_api_url: &cloud_api_url,
        access_token: &access_token,
        base_currency: &base_currency,
        timezone: &timezone,
        secret_store: Arc::clone(&state.secret_store),
        config_store: &config_store,
        account_service: state.account_service.as_ref(),
        snapshot_service: state.snapshot_service.as_ref(),
        asset_service: state.asset_service.as_ref(),
        quote_service: state.quote_service.clone()
            as Arc<dyn wealthfolio_core::quotes::QuoteServiceTrait>,
        fx_service: state.fx_service.as_ref(),
    };
    let result = update_shared_accounts(
        &state.household_sharing_runtime,
        &deps,
        &body.grant_id,
        &body.accounts,
    )
    .await
    .map_err(connect_control_error)?;
    Ok(Json(result))
}

async fn publish_household_shared_balances(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<Vec<PublishHouseholdBalancesResult>>> {
    let (cloud_api_url, access_token) = resolve_token_and_url(&state).await?;
    let base_currency = read_state_base_currency(&state);
    let timezone = read_state_timezone(&state);
    let config_store = AppSyncHouseholdConfigStore(state.app_sync_repository.as_ref());
    let deps = HouseholdRuntimeDeps {
        cloud_api_url: &cloud_api_url,
        access_token: &access_token,
        base_currency: &base_currency,
        timezone: &timezone,
        secret_store: Arc::clone(&state.secret_store),
        config_store: &config_store,
        account_service: state.account_service.as_ref(),
        snapshot_service: state.snapshot_service.as_ref(),
        asset_service: state.asset_service.as_ref(),
        quote_service: state.quote_service.clone()
            as Arc<dyn wealthfolio_core::quotes::QuoteServiceTrait>,
        fx_service: state.fx_service.as_ref(),
    };
    let result = publish_all_outgoing_balances(&state.household_sharing_runtime, &deps)
        .await
        .map_err(connect_control_error)?;
    Ok(Json(result))
}

async fn revoke_household_share_grant(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<RevokeGrantBody>,
) -> ApiResult<Json<()>> {
    let (cloud_api_url, access_token) = resolve_token_and_url(&state).await?;
    let base_currency = read_state_base_currency(&state);
    let timezone = read_state_timezone(&state);
    let config_store = AppSyncHouseholdConfigStore(state.app_sync_repository.as_ref());
    let deps = HouseholdRuntimeDeps {
        cloud_api_url: &cloud_api_url,
        access_token: &access_token,
        base_currency: &base_currency,
        timezone: &timezone,
        secret_store: Arc::clone(&state.secret_store),
        config_store: &config_store,
        account_service: state.account_service.as_ref(),
        snapshot_service: state.snapshot_service.as_ref(),
        asset_service: state.asset_service.as_ref(),
        quote_service: state.quote_service.clone()
            as Arc<dyn wealthfolio_core::quotes::QuoteServiceTrait>,
        fx_service: state.fx_service.as_ref(),
    };
    revoke_grant(
        &state.household_sharing_runtime,
        &deps,
        &body.grant_id,
        body.reason.as_deref(),
    )
    .await
    .map_err(connect_control_error)?;
    Ok(Json(()))
}

pub fn router<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route(
            "/connect/household-shares/net-worth",
            get(get_household_shared_net_worth),
        )
        .route(
            "/connect/household-shares/pairings",
            post(start_household_partner_pairing),
        )
        .route(
            "/connect/household-shares/pairings/claim",
            post(claim_household_partner_pairing),
        )
        .route(
            "/connect/household-shares/pairings/poll",
            post(poll_household_partner_pairing),
        )
        .route(
            "/connect/household-shares/accounts",
            post(update_household_shared_accounts),
        )
        .route(
            "/connect/household-shares/publish",
            post(publish_household_shared_balances),
        )
        .route(
            "/connect/household-shares/revoke",
            post(revoke_household_share_grant),
        )
}
