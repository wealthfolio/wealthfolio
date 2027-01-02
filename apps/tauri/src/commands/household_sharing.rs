//! Thin Tauri commands for directional encrypted household balance sharing (v1).

use async_trait::async_trait;
use std::sync::Arc;
use wealthfolio_connect::household::{
    claim_partner_pairing, get_shared_net_worth_view, poll_partner_pairing,
    publish_all_outgoing_balances, revoke_grant, start_partner_pairing, update_shared_accounts,
    HouseholdConfigStore, HouseholdPairingClaimResult, HouseholdPairingPollResult,
    HouseholdPairingStartResult, HouseholdRuntimeDeps, HouseholdSharedNetWorthView,
    PublishHouseholdBalancesResult, SharedAccountSelectionInput,
};
use wealthfolio_core::errors::PublicError;
use wealthfolio_storage_sqlite::sync::AppSyncRepository;

use crate::context::ServiceContext;
use crate::profiles::ConnectAccess;
use crate::services::cloud_api_base_url;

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

fn map_household_error(message: String) -> String {
    PublicError::from_control_message(&message).map_or(message, |public| public.error_code)
}

async fn resolve_token_and_url(context: &ServiceContext) -> Result<(String, String), String> {
    let url = cloud_api_base_url()
        .ok_or_else(|| "Cloud sync features are disabled in this build.".to_string())?;
    let token = context
        .connect_service()
        .get_valid_access_token()
        .await
        .map_err(|e| map_household_error(e.to_string()))?;
    Ok((url, token))
}

#[tauri::command]
pub async fn get_household_shared_net_worth(
    state: ConnectAccess,
) -> Result<HouseholdSharedNetWorthView, String> {
    let context = state.context()?;
    let (cloud_api_url, access_token) = resolve_token_and_url(&context).await?;
    let base_currency = context.get_base_currency();
    let timezone = context.get_timezone();
    let config_store = AppSyncHouseholdConfigStore(context.app_sync_repository.as_ref());
    let deps = HouseholdRuntimeDeps {
        cloud_api_url: &cloud_api_url,
        access_token: &access_token,
        base_currency: &base_currency,
        timezone: &timezone,
        secret_store: Arc::clone(&context.secret_store),
        config_store: &config_store,
        account_service: context.account_service.as_ref(),
        snapshot_service: context.snapshot_service.as_ref(),
        asset_service: context.asset_service.as_ref(),
        quote_service: Arc::clone(&context.quote_service),
        fx_service: context.fx_service.as_ref(),
    };
    get_shared_net_worth_view(&context.household_sharing_runtime, &deps)
        .await
        .map_err(map_household_error)
}

#[tauri::command]
pub async fn start_household_partner_pairing(
    recipient_user_id: String,
    accounts: Vec<SharedAccountSelectionInput>,
    state: ConnectAccess,
) -> Result<HouseholdPairingStartResult, String> {
    let context = state.context()?;
    let (cloud_api_url, access_token) = resolve_token_and_url(&context).await?;
    let base_currency = context.get_base_currency();
    let timezone = context.get_timezone();
    let config_store = AppSyncHouseholdConfigStore(context.app_sync_repository.as_ref());
    let deps = HouseholdRuntimeDeps {
        cloud_api_url: &cloud_api_url,
        access_token: &access_token,
        base_currency: &base_currency,
        timezone: &timezone,
        secret_store: Arc::clone(&context.secret_store),
        config_store: &config_store,
        account_service: context.account_service.as_ref(),
        snapshot_service: context.snapshot_service.as_ref(),
        asset_service: context.asset_service.as_ref(),
        quote_service: Arc::clone(&context.quote_service),
        fx_service: context.fx_service.as_ref(),
    };
    start_partner_pairing(
        &context.household_sharing_runtime,
        &deps,
        &recipient_user_id,
        &accounts,
    )
    .await
    .map_err(map_household_error)
}

#[tauri::command]
pub async fn claim_household_partner_pairing(
    invite_token: String,
    state: ConnectAccess,
) -> Result<HouseholdPairingClaimResult, String> {
    let context = state.context()?;
    let (cloud_api_url, access_token) = resolve_token_and_url(&context).await?;
    let base_currency = context.get_base_currency();
    let timezone = context.get_timezone();
    let config_store = AppSyncHouseholdConfigStore(context.app_sync_repository.as_ref());
    let deps = HouseholdRuntimeDeps {
        cloud_api_url: &cloud_api_url,
        access_token: &access_token,
        base_currency: &base_currency,
        timezone: &timezone,
        secret_store: Arc::clone(&context.secret_store),
        config_store: &config_store,
        account_service: context.account_service.as_ref(),
        snapshot_service: context.snapshot_service.as_ref(),
        asset_service: context.asset_service.as_ref(),
        quote_service: Arc::clone(&context.quote_service),
        fx_service: context.fx_service.as_ref(),
    };
    claim_partner_pairing(&context.household_sharing_runtime, &deps, &invite_token)
        .await
        .map_err(map_household_error)
}

#[tauri::command]
pub async fn poll_household_partner_pairing(
    session_id: String,
    state: ConnectAccess,
) -> Result<HouseholdPairingPollResult, String> {
    let context = state.context()?;
    let (cloud_api_url, access_token) = resolve_token_and_url(&context).await?;
    let base_currency = context.get_base_currency();
    let timezone = context.get_timezone();
    let config_store = AppSyncHouseholdConfigStore(context.app_sync_repository.as_ref());
    let deps = HouseholdRuntimeDeps {
        cloud_api_url: &cloud_api_url,
        access_token: &access_token,
        base_currency: &base_currency,
        timezone: &timezone,
        secret_store: Arc::clone(&context.secret_store),
        config_store: &config_store,
        account_service: context.account_service.as_ref(),
        snapshot_service: context.snapshot_service.as_ref(),
        asset_service: context.asset_service.as_ref(),
        quote_service: Arc::clone(&context.quote_service),
        fx_service: context.fx_service.as_ref(),
    };
    poll_partner_pairing(&context.household_sharing_runtime, &deps, &session_id)
        .await
        .map_err(map_household_error)
}

#[tauri::command]
pub async fn update_household_shared_accounts(
    grant_id: String,
    accounts: Vec<SharedAccountSelectionInput>,
    state: ConnectAccess,
) -> Result<PublishHouseholdBalancesResult, String> {
    let context = state.context()?;
    let (cloud_api_url, access_token) = resolve_token_and_url(&context).await?;
    let base_currency = context.get_base_currency();
    let timezone = context.get_timezone();
    let config_store = AppSyncHouseholdConfigStore(context.app_sync_repository.as_ref());
    let deps = HouseholdRuntimeDeps {
        cloud_api_url: &cloud_api_url,
        access_token: &access_token,
        base_currency: &base_currency,
        timezone: &timezone,
        secret_store: Arc::clone(&context.secret_store),
        config_store: &config_store,
        account_service: context.account_service.as_ref(),
        snapshot_service: context.snapshot_service.as_ref(),
        asset_service: context.asset_service.as_ref(),
        quote_service: Arc::clone(&context.quote_service),
        fx_service: context.fx_service.as_ref(),
    };
    update_shared_accounts(
        &context.household_sharing_runtime,
        &deps,
        &grant_id,
        &accounts,
    )
    .await
    .map_err(map_household_error)
}

#[tauri::command]
pub async fn publish_household_shared_balances(
    state: ConnectAccess,
) -> Result<Vec<PublishHouseholdBalancesResult>, String> {
    let context = state.context()?;
    let (cloud_api_url, access_token) = resolve_token_and_url(&context).await?;
    let base_currency = context.get_base_currency();
    let timezone = context.get_timezone();
    let config_store = AppSyncHouseholdConfigStore(context.app_sync_repository.as_ref());
    let deps = HouseholdRuntimeDeps {
        cloud_api_url: &cloud_api_url,
        access_token: &access_token,
        base_currency: &base_currency,
        timezone: &timezone,
        secret_store: Arc::clone(&context.secret_store),
        config_store: &config_store,
        account_service: context.account_service.as_ref(),
        snapshot_service: context.snapshot_service.as_ref(),
        asset_service: context.asset_service.as_ref(),
        quote_service: Arc::clone(&context.quote_service),
        fx_service: context.fx_service.as_ref(),
    };
    publish_all_outgoing_balances(&context.household_sharing_runtime, &deps)
        .await
        .map_err(map_household_error)
}

#[tauri::command]
pub async fn revoke_household_share_grant(
    grant_id: String,
    reason: Option<String>,
    state: ConnectAccess,
) -> Result<(), String> {
    let context = state.context()?;
    let (cloud_api_url, access_token) = resolve_token_and_url(&context).await?;
    let base_currency = context.get_base_currency();
    let timezone = context.get_timezone();
    let config_store = AppSyncHouseholdConfigStore(context.app_sync_repository.as_ref());
    let deps = HouseholdRuntimeDeps {
        cloud_api_url: &cloud_api_url,
        access_token: &access_token,
        base_currency: &base_currency,
        timezone: &timezone,
        secret_store: Arc::clone(&context.secret_store),
        config_store: &config_store,
        account_service: context.account_service.as_ref(),
        snapshot_service: context.snapshot_service.as_ref(),
        asset_service: context.asset_service.as_ref(),
        quote_service: Arc::clone(&context.quote_service),
        fx_service: context.fx_service.as_ref(),
    };
    revoke_grant(
        &context.household_sharing_runtime,
        &deps,
        &grant_id,
        reason.as_deref(),
    )
    .await
    .map_err(map_household_error)
}
