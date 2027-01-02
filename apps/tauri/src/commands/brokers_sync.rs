//! Commands for syncing broker data from the cloud API.

use crate::profiles::ConnectAccess;
use log::{debug, error, info};
use std::sync::Arc;
use tauri::AppHandle;
use wealthfolio_core::errors::PublicError;

use crate::context::ServiceContext;
use crate::events::{BROKER_SYNC_COMPLETE, BROKER_SYNC_ERROR, BROKER_SYNC_START};
use wealthfolio_connect::{
    acquire_broker_sync_guard, broker::BrokerApiClient, fetch_subscription_plans_public,
    BrokerAccount, BrokerClientTransport, BrokerConnection, BrokerReadinessResponse,
    BrokerRelinkAction, BrokerRelinkPreview, BrokerSyncRunGuard, CreateBrokerPortalRequest,
    CreateBrokerPortalResponse, EmergencyDisconnectResponse, PendingBrokerRelink, PlansResponse,
    PreviewBrokerRelinkRequest, ProfileBindingSnapshot, RemoveBrokerConnectionResponse,
    ResolveAmbiguousRelinkActivityRequest, ResolveBrokerRelinkRequest, ResolveBrokerRelinkResponse,
    SyncConfig, SyncOrchestrator, SyncProgressPayload, SyncProgressReporter, SyncResult,
    UpdateAccountPreferencesResponse, UpgradeVaultResponse, UserInfo,
};

pub(crate) fn try_acquire_broker_sync_guard(
    context: &ServiceContext,
) -> Option<BrokerSyncRunGuard> {
    acquire_broker_sync_guard(&context.broker_sync_running())
}

pub(crate) fn emit_broker_sync_error(
    app_handle: &AppHandle,
    context: &ServiceContext,
    error_message: &str,
) {
    crate::events::emit_for_profile(
        app_handle,
        context,
        BROKER_SYNC_ERROR,
        serde_json::json!({ "error": error_message }),
    )
    .unwrap_or_else(|e| {
        error!("Failed to emit broker:sync-error event: {}", e);
    });
}

// ─────────────────────────────────────────────────────────────────────────────
// Tauri Progress Reporter
// ─────────────────────────────────────────────────────────────────────────────

/// Progress reporter that emits Tauri events.
struct TauriProgressReporter {
    context: Arc<ServiceContext>,
    app_handle: AppHandle,
}

impl TauriProgressReporter {
    fn new(app_handle: AppHandle, context: Arc<ServiceContext>) -> Self {
        Self {
            app_handle,
            context,
        }
    }
}

impl SyncProgressReporter for TauriProgressReporter {
    fn report_progress(&self, payload: SyncProgressPayload) {
        if !self.context.is_active() {
            return;
        }
        if let Err(e) = crate::events::emit_for_profile(
            &self.app_handle,
            &self.context,
            "sync-progress",
            &payload,
        ) {
            debug!("Failed to emit sync-progress event: {}", e);
        }
    }

    fn report_sync_start(&self) {
        if !self.context.is_active() {
            return;
        }
        crate::events::emit_for_profile(&self.app_handle, &self.context, BROKER_SYNC_START, ())
            .unwrap_or_else(|e| {
                error!("Failed to emit broker:sync-start event: {}", e);
            });
    }

    fn report_sync_complete(&self, result: &SyncResult) {
        if !self.context.is_active() {
            return;
        }
        if result.success {
            crate::events::emit_for_profile(
                &self.app_handle,
                &self.context,
                BROKER_SYNC_COMPLETE,
                result,
            )
            .unwrap_or_else(|e| {
                error!("Failed to emit broker:sync-complete event: {}", e);
            });
        } else {
            crate::events::emit_for_profile(
                &self.app_handle,
                &self.context,
                BROKER_SYNC_ERROR,
                result.error_event_payload(),
            )
            .unwrap_or_else(|e| {
                error!("Failed to emit broker:sync-error event: {}", e);
            });
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Broker Sync Commands
// ─────────────────────────────────────────────────────────────────────────────

/// Cloud refusals the app acts on (subscription, plan, rate limit) are sent as
/// their reviewed code alone; other failures keep their text. The Connect
/// client reports a refusal as `Unexpected("API error 403: CODE: …")`.
fn connect_error(error: wealthfolio_core::Error) -> String {
    let public = error.public_error();
    if !matches!(
        public.error_code.as_str(),
        "internal_error" | "invalid_input"
    ) {
        return public.error_code;
    }
    let message = match error {
        wealthfolio_core::Error::Unexpected(message) => message,
        other => other.to_string(),
    };
    connect_control_message(message)
}

fn connect_control_message(message: String) -> String {
    PublicError::from_control_message(&message).map_or(message, |public| public.error_code)
}

async fn finalize_promoted_reset_if_needed(
    context: &ServiceContext,
    promoted_epoch: Option<i32>,
) -> Result<(), String> {
    #[cfg(feature = "device-sync")]
    if let Some(epoch) = promoted_epoch {
        crate::commands::device_sync::finalize_recoverable_trust_reset_local_state(context, epoch)
            .await?;
    }
    #[cfg(not(feature = "device-sync"))]
    let _ = (context, promoted_epoch);
    Ok(())
}

pub(crate) async fn resolve_broker_transport_for_context(
    context: &ServiceContext,
    allow_silent_upgrade: bool,
) -> Result<(BrokerClientTransport, Option<ProfileBindingSnapshot>), String> {
    let (resolved, snapshot) = context
        .connect_service()
        .get_broker_api_transport(allow_silent_upgrade)
        .await?;
    // Always finalize local sync cleanup when reconciliation promoted a staged reset,
    // even if brokerage transport itself is denied (e.g. SUBSCRIPTION_REQUIRED).
    finalize_promoted_reset_if_needed(context, resolved.promoted_reset_epoch).await?;
    let transport = resolved.transport?;
    Ok((transport, snapshot))
}

/// Sync broker data from the cloud API (non-blocking with SSE events).
/// Returns immediately after triggering the sync. Results are delivered via events:
/// - `broker:sync-start` - emitted when sync begins
/// - `broker:sync-complete` - emitted with SyncResult payload on success
/// - `broker:sync-error` - emitted with error message on failure
#[tauri::command]
pub async fn sync_broker_data(app: AppHandle, state: ConnectAccess) -> Result<(), String> {
    let context = state.context()?;
    let (transport, snapshot) = resolve_broker_transport_for_context(context.as_ref(), true)
        .await
        .map_err(connect_control_message)?;
    let Some(guard) = try_acquire_broker_sync_guard(context.as_ref()) else {
        info!("[Connect] Broker sync skipped: sync already running");
        return Err("Broker sync already running".to_string());
    };

    // The first real protected operation preserves synchronous rejection. Its
    // result and resolved transport belong to this run and are reused by the worker.
    let connections = transport.list_connections().await.map_err(connect_error)?;
    context
        .connect_service()
        .assert_profile_binding_unchanged(snapshot.as_ref())
        .map_err(connect_control_message)?;

    info!("[Connect] Starting broker data sync ...");

    // Clone what we need for the spawned task
    let cloned_context = context.clone();
    let app_handle = app.clone();

    // Spawn background task
    tauri::async_runtime::spawn(async move {
        match perform_broker_sync_with_guard(
            &cloned_context,
            Some(&app_handle),
            guard,
            Some(connections),
            Some((transport, snapshot)),
        )
        .await
        {
            Ok(_result) => {
                info!("[Connect] Broker sync completed successfully");
                // Events are emitted by the orchestrator via TauriProgressReporter
            }
            Err(err) => {
                error!("[Connect] Broker sync failed: {}", err);
                // Error event also emitted by orchestrator
            }
        }
    });

    Ok(())
}

/// Alias for `sync_broker_data` using explicit broker-ingest vocabulary.
#[tauri::command]
pub async fn broker_ingest_run(app: AppHandle, state: ConnectAccess) -> Result<(), String> {
    sync_broker_data(app, state).await
}

/// Core broker sync logic that can be called from Tauri command or scheduler.
///
/// This function is public so the scheduler can call it directly.
/// FX rate registration is handled automatically by AccountService during account creation.
///
/// # Arguments
///
/// * `context` - Service context
/// * `app` - Optional AppHandle for progress reporting. If None, progress events are not emitted.
pub async fn perform_broker_sync(
    context: &Arc<ServiceContext>,
    app: Option<&AppHandle>,
) -> Result<SyncResult, String> {
    let guard = try_acquire_broker_sync_guard(context)
        .ok_or_else(|| "Broker sync already running".to_string())?;
    perform_broker_sync_with_guard(context, app, guard, None, None).await
}

pub(crate) async fn perform_broker_sync_with_guard(
    context: &Arc<ServiceContext>,
    app: Option<&AppHandle>,
    _guard: BrokerSyncRunGuard,
    connections: Option<Vec<BrokerConnection>>,
    resolved_transport: Option<(BrokerClientTransport, Option<ProfileBindingSnapshot>)>,
) -> Result<SyncResult, String> {
    info!("Starting broker data sync...");

    let (transport, snapshot) = match resolved_transport {
        Some(pair) => pair,
        None => match resolve_broker_transport_for_context(context.as_ref(), true).await {
            Ok(pair) => pair,
            Err(err) => {
                if !wealthfolio_connect::is_quiet_broker_pause_error(&err) {
                    if let Some(app_handle) = app {
                        emit_broker_sync_error(app_handle, context, &err);
                    }
                }
                return Err(connect_control_message(err));
            }
        },
    };

    let connections = match connections {
        Some(connections) => connections,
        None => transport.list_connections().await.map_err(connect_error)?,
    };

    context
        .connect_service()
        .assert_profile_binding_unchanged(snapshot.as_ref())
        .map_err(connect_control_message)?;

    // Create progress reporter and orchestrator
    // Use TauriProgressReporter if we have an AppHandle, otherwise use NoOp
    if let Some(app_handle) = app {
        let reporter = Arc::new(TauriProgressReporter::new(
            app_handle.clone(),
            context.clone(),
        ));
        let orchestrator =
            SyncOrchestrator::new(context.sync_service(), reporter, SyncConfig::default());
        orchestrator
            .sync_all_with_connections(&transport, Some(connections))
            .await
    } else {
        let reporter = Arc::new(wealthfolio_connect::NoOpProgressReporter);
        let orchestrator =
            SyncOrchestrator::new(context.sync_service(), reporter, SyncConfig::default());
        orchestrator
            .sync_all_with_connections(&transport, Some(connections))
            .await
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Account and Platform Queries
// ─────────────────────────────────────────────────────────────────────────────

/// Get all synced accounts
#[tauri::command]
pub async fn get_synced_accounts(
    state: ConnectAccess,
) -> Result<Vec<wealthfolio_core::accounts::Account>, String> {
    let context = state.context()?;
    context
        .sync_service()
        .get_synced_accounts()
        .map_err(|e| format!("Failed to get synced accounts: {}", e))
}

// ─────────────────────────────────────────────────────────────────────────────
// Broker Connection Management Commands
// ─────────────────────────────────────────────────────────────────────────────

/// List broker connections from the cloud API
#[tauri::command]
pub async fn list_broker_connections(
    state: ConnectAccess,
) -> Result<Vec<BrokerConnection>, String> {
    let context = state.context()?;
    debug!("Fetching broker connections from cloud API...");

    let (transport, snapshot) = resolve_broker_transport_for_context(context.as_ref(), true)
        .await
        .map_err(connect_control_message)?;
    let connections = transport.list_connections().await.map_err(connect_error)?;
    context
        .connect_service()
        .assert_profile_binding_unchanged(snapshot.as_ref())
        .map_err(connect_control_message)?;

    Ok(connections)
}

/// List broker accounts from the cloud API
/// Returns the live account data including sync_enabled and owner info
#[tauri::command]
pub async fn list_broker_accounts(state: ConnectAccess) -> Result<Vec<BrokerAccount>, String> {
    let context = state.context()?;
    debug!("Fetching broker accounts from cloud API...");

    let (transport, snapshot) = resolve_broker_transport_for_context(context.as_ref(), true)
        .await
        .map_err(connect_control_message)?;
    let accounts = transport.list_accounts(None).await.map_err(connect_error)?;
    context
        .connect_service()
        .assert_profile_binding_unchanged(snapshot.as_ref())
        .map_err(connect_control_message)?;

    Ok(accounts)
}

/// List pending broker accounts that match one or more existing local accounts
/// and require a user relink decision before importing.
#[tauri::command]
pub async fn list_broker_relink_candidates(
    state: ConnectAccess,
) -> Result<Vec<PendingBrokerRelink>, String> {
    let context = state.context()?;
    let (transport, snapshot) = resolve_broker_transport_for_context(context.as_ref(), true)
        .await
        .map_err(connect_control_message)?;
    let accounts = transport.list_accounts(None).await.map_err(connect_error)?;
    context
        .connect_service()
        .assert_profile_binding_unchanged(snapshot.as_ref())
        .map_err(connect_control_message)?;

    context
        .sync_service()
        .list_relink_candidates(&accounts)
        .map_err(|e| e.to_string())
}

/// Strictly read-only preview of reconciling a broker account into an existing local account.
#[tauri::command]
pub async fn preview_broker_relink(
    request: PreviewBrokerRelinkRequest,
    state: ConnectAccess,
) -> Result<BrokerRelinkPreview, String> {
    let context = state.context()?;
    let (transport, snapshot) = resolve_broker_transport_for_context(context.as_ref(), true)
        .await
        .map_err(connect_control_message)?;
    let accounts = transport.list_accounts(None).await.map_err(connect_error)?;
    context
        .connect_service()
        .assert_profile_binding_unchanged(snapshot.as_ref())
        .map_err(connect_control_message)?;

    let reporter = Arc::new(wealthfolio_connect::NoOpProgressReporter);
    let orchestrator =
        SyncOrchestrator::new(context.sync_service(), reporter, SyncConfig::default());
    let preview = orchestrator
        .preview_relink(&transport, &accounts, &request)
        .await
        .map_err(connect_error)?;
    context
        .connect_service()
        .assert_profile_binding_unchanged(snapshot.as_ref())
        .map_err(connect_control_message)?;
    Ok(preview)
}

/// Resolve a pending broker account by linking to an existing permanent account,
/// creating a separate account, or skipping sync.
#[tauri::command]
pub async fn resolve_broker_relink(
    app: AppHandle,
    request: ResolveBrokerRelinkRequest,
    state: ConnectAccess,
) -> Result<ResolveBrokerRelinkResponse, String> {
    let context = state.context()?;
    let _broker_guard = try_acquire_broker_sync_guard(context.as_ref()).ok_or_else(|| {
        "PROFILE_BUSY: Broker sync is running. Wait for it to finish and try again.".to_string()
    })?;
    let (transport, snapshot) = resolve_broker_transport_for_context(context.as_ref(), true)
        .await
        .map_err(connect_control_message)?;
    let connections = if matches!(request.action, BrokerRelinkAction::Skip) {
        Vec::new()
    } else {
        transport.list_connections().await.map_err(connect_error)?
    };
    let accounts = transport.list_accounts(None).await.map_err(connect_error)?;
    context
        .connect_service()
        .assert_profile_binding_unchanged(snapshot.as_ref())
        .map_err(connect_control_message)?;

    let reporter = Arc::new(TauriProgressReporter::new(app, context.clone()));
    let orchestrator =
        SyncOrchestrator::new(context.sync_service(), reporter, SyncConfig::default());
    orchestrator
        .resolve_relink(&transport, connections, &accounts, &request)
        .await
        .map_err(connect_error)
}

/// Resolve a staged ambiguous broker-relink `DRAFT` activity (`keep_both` or `discard_duplicate`).
#[tauri::command]
pub async fn resolve_ambiguous_relink_activity(
    request: ResolveAmbiguousRelinkActivityRequest,
    state: ConnectAccess,
) -> Result<wealthfolio_core::activities::Activity, String> {
    let context = state.context()?;
    context
        .activity_service()
        .resolve_ambiguous_relink_activity(&request.activity_id, request.resolution)
        .await
        .map_err(|e| e.to_string())
}

// ─────────────────────────────────────────────────────────────────────────────
// Device-Authorized Brokerage v2 Management Commands
// ─────────────────────────────────────────────────────────────────────────────

/// Evaluate brokerage Vault v2 readiness (non-secret metadata only; never exposes unlock keys).
#[tauri::command]
pub async fn get_broker_readiness(
    allow_silent_upgrade: Option<bool>,
    state: ConnectAccess,
) -> Result<BrokerReadinessResponse, String> {
    let context = state.context()?;
    let client = context.connect_service().get_api_client().await?;
    let (profile_id, user_id) = context.connect_service().verified_profile_user_id()?;
    let response = wealthfolio_connect::broker::v2_service::resolve_broker_readiness(
        &client,
        context.secret_store.as_ref(),
        user_id.as_deref(),
        profile_id,
        allow_silent_upgrade.unwrap_or(false),
    )
    .await;
    finalize_promoted_reset_if_needed(context.as_ref(), response.promoted_reset_epoch).await?;
    Ok(response)
}

/// Explicitly upgrade an existing v1 brokerage vault to device-authorized Vault v2.
#[tauri::command]
pub async fn upgrade_broker_vault(
    operation_id: Option<String>,
    state: ConnectAccess,
) -> Result<UpgradeVaultResponse, String> {
    let context = state.context()?;
    let client = context.connect_service().get_api_client().await?;
    let (profile_id, user_id) = context
        .connect_service()
        .require_verified_internal_user_id()
        .await?;
    wealthfolio_connect::broker::v2_service::upgrade_broker_vault(
        &client,
        context.secret_store.as_ref(),
        &user_id,
        profile_id,
        operation_id,
    )
    .await
    .map_err(connect_control_message)
}

/// Create a signed SnapTrade Connect or Reconnect portal URL.
#[tauri::command]
pub async fn create_broker_portal_url(
    request: Option<CreateBrokerPortalRequest>,
    state: ConnectAccess,
) -> Result<CreateBrokerPortalResponse, String> {
    let context = state.context()?;
    let client = context.connect_service().get_api_client().await?;
    let (profile_id, user_id) = context
        .connect_service()
        .require_verified_internal_user_id()
        .await?;
    let request = request.unwrap_or_default();
    wealthfolio_connect::broker::v2_service::create_broker_portal(
        &client,
        context.secret_store.as_ref(),
        &user_id,
        profile_id,
        &request,
    )
    .await
    .map_err(connect_control_message)
}

/// Remove a single brokerage connection using device-authorized proof.
#[tauri::command]
pub async fn remove_broker_connection(
    authorization_id: String,
    operation_id: Option<String>,
    state: ConnectAccess,
) -> Result<RemoveBrokerConnectionResponse, String> {
    let context = state.context()?;
    let client = context.connect_service().get_api_client().await?;
    let (profile_id, user_id) = context
        .connect_service()
        .require_verified_internal_user_id()
        .await?;
    wealthfolio_connect::broker::v2_service::remove_broker_connection(
        &client,
        context.secret_store.as_ref(),
        &user_id,
        profile_id,
        &authorization_id,
        operation_id,
    )
    .await
    .map_err(connect_control_message)
}

/// Update `sync_enabled` preference for an owned brokerage account.
#[tauri::command]
pub async fn update_broker_account_preferences(
    account_id: String,
    authorization_id: String,
    sync_enabled: bool,
    operation_id: Option<String>,
    state: ConnectAccess,
) -> Result<UpdateAccountPreferencesResponse, String> {
    let context = state.context()?;
    let client = context.connect_service().get_api_client().await?;
    let (profile_id, user_id) = context
        .connect_service()
        .require_verified_internal_user_id()
        .await?;
    wealthfolio_connect::broker::v2_service::update_broker_account_preferences(
        &client,
        context.secret_store.as_ref(),
        &user_id,
        profile_id,
        &account_id,
        &authorization_id,
        sync_enabled,
        operation_id,
    )
    .await
    .map_err(connect_control_message)
}

/// Emergency disconnect all brokerages without requiring device trust or an active plan.
#[tauri::command]
pub async fn emergency_disconnect_all_brokerages(
    operation_id: Option<String>,
    state: ConnectAccess,
) -> Result<EmergencyDisconnectResponse, String> {
    let context = state.context()?;
    let client = context.connect_service().get_api_client().await?;
    wealthfolio_connect::broker::v2_service::emergency_disconnect_all(&client, operation_id)
        .await
        .map_err(connect_control_message)
}

// ─────────────────────────────────────────────────────────────────────────────
// User & Subscription Commands
// ─────────────────────────────────────────────────────────────────────────────

/// Get subscription plans from the cloud API (requires authentication)
#[tauri::command]
pub async fn get_subscription_plans(state: ConnectAccess) -> Result<PlansResponse, String> {
    let context = state.context()?;
    debug!("Fetching subscription plans from cloud API...");

    let client = context.connect_service().get_api_client().await?;
    match client.get_subscription_plans().await {
        Ok(response) => Ok(response),
        Err(e) => {
            error!("Failed to get subscription plans: {}", e);
            Err(e.to_string())
        }
    }
}

/// Get subscription plans from the cloud API (public, no authentication required)
#[tauri::command]
pub async fn get_subscription_plans_public() -> Result<PlansResponse, String> {
    debug!("Fetching subscription plans from cloud API (public)...");

    let base_url = crate::services::cloud_api_base_url().ok_or_else(|| {
        "Cloud API base URL is unavailable. Connect API operations are disabled.".to_string()
    })?;

    match fetch_subscription_plans_public(&base_url).await {
        Ok(response) => {
            debug!("Found {} subscription plans (public)", response.plans.len());
            Ok(response)
        }
        Err(e) => {
            error!("Failed to get subscription plans (public): {}", e);
            Err(e.to_string())
        }
    }
}

/// Get current user info from the cloud API
#[tauri::command]
pub async fn get_user_info(state: ConnectAccess) -> Result<UserInfo, String> {
    let context = state.context()?;
    debug!("Fetching user info from cloud API...");

    let client = context.connect_service().get_api_client().await?;
    match client.get_user_info().await {
        Ok(user_info) => Ok(user_info),
        Err(e) => {
            error!("Failed to get user info: {}", e);
            Err(connect_error(e))
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Sync State and Import Run Commands
// ─────────────────────────────────────────────────────────────────────────────

/// Get all broker sync states
#[tauri::command]
pub async fn get_broker_sync_states(
    state: ConnectAccess,
) -> Result<Vec<wealthfolio_connect::BrokerSyncState>, String> {
    let context = state.context()?;
    debug!("Fetching all broker sync states...");
    context
        .sync_service()
        .get_all_sync_states()
        .map_err(|e| format!("Failed to get broker sync states: {}", e))
}

/// Alias for `get_broker_sync_states` using explicit broker-ingest vocabulary.
#[tauri::command]
pub async fn get_broker_ingest_states(
    state: ConnectAccess,
) -> Result<Vec<wealthfolio_connect::BrokerSyncState>, String> {
    get_broker_sync_states(state).await
}

/// Get import runs with optional type filter and pagination
#[tauri::command]
pub async fn get_import_runs(
    run_type: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
    state: ConnectAccess,
) -> Result<Vec<wealthfolio_connect::ImportRun>, String> {
    let context = state.context()?;
    let limit = limit.unwrap_or(50);
    let offset = offset.unwrap_or(0);
    debug!(
        "Fetching import runs (type={:?}, limit={}, offset={})...",
        run_type, limit, offset
    );
    context
        .sync_service()
        .get_import_runs(run_type.as_deref(), limit, offset)
        .map_err(|e| format!("Failed to get import runs: {}", e))
}

/// Alias for `get_import_runs` using neutral terminology, because runs include
/// both broker ingest and manual CSV import operations.
#[tauri::command]
pub async fn get_data_import_runs(
    run_type: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
    state: ConnectAccess,
) -> Result<Vec<wealthfolio_connect::ImportRun>, String> {
    get_import_runs(run_type, limit, offset, state).await
}

// ─────────────────────────────────────────────────────────────────────────────
// Broker Sync Profile Commands
// ─────────────────────────────────────────────────────────────────────────────

/// Get broker sync profile (rules learned from sync)
#[tauri::command]
pub async fn get_broker_sync_profile(
    account_id: String,
    source_system: String,
    state: ConnectAccess,
) -> Result<wealthfolio_core::activities::BrokerSyncProfileData, String> {
    let context = state.context()?;
    log::debug!(
        "Getting broker sync profile for account: {}, source: {}",
        account_id,
        source_system
    );
    context
        .activity_service()
        .get_broker_sync_profile(account_id, source_system)
        .map_err(|e| e.to_string())
}

/// Save broker sync profile rules (learned corrections)
#[tauri::command]
pub async fn save_broker_sync_profile_rules(
    request: wealthfolio_core::activities::SaveBrokerSyncProfileRulesRequest,
    state: ConnectAccess,
) -> Result<wealthfolio_core::activities::BrokerSyncProfileData, String> {
    let context = state.context()?;
    log::debug!(
        "Saving broker sync profile rules for account: {}, source: {}",
        request.account_id,
        request.source_system
    );
    context
        .activity_service()
        .save_broker_sync_profile_rules(request)
        .await
        .map_err(|e| e.to_string())
}

// ─────────────────────────────────────────────────────────────────────────────
// Foreground Sync Command
// ─────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::connect_error;
    use wealthfolio_core::Error;

    #[test]
    fn connect_refusals_reach_the_app_as_their_code() {
        for (message, expected) in [
            (
                "API error 403: SUBSCRIPTION_CANCELED: Subscription required (request_id=r)",
                "SUBSCRIPTION_REQUIRED",
            ),
            ("API error 429 (request_id=r)", "RATE_LIMITED"),
        ] {
            assert_eq!(connect_error(Error::Unexpected(message.into())), expected);
        }
        assert_eq!(
            connect_error(Error::Validation(
                wealthfolio_core::errors::ValidationError::BrokerRelinkStartDateNotReady
            )),
            wealthfolio_core::errors::BROKER_RELINK_START_DATE_NOT_READY
        );
        assert_eq!(
            connect_error(Error::Unexpected("Request failed: reset".into())),
            "Request failed: reset"
        );
    }
}
