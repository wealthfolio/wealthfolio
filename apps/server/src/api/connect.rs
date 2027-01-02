//! Wealthfolio Connect API endpoints for broker synchronization.
//!
//! This module provides REST endpoints for syncing broker accounts and activities
//! from the Wealthfolio Connect cloud service.

#[cfg(feature = "device-sync")]
use std::future::Future;
use std::sync::Arc;
use wealthfolio_core::errors::PublicError;
use wealthfolio_core::secrets::SecretStore;
use wealthfolio_core::settings::SettingsServiceTrait;

use axum::{
    extract::{Path, Query},
    routing::{delete, get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use tracing::{debug, error, info};

#[cfg(feature = "device-sync")]
use super::device_sync_engine;
use crate::error::{ApiError, ApiResult};
use crate::events::{
    EventBus, ServerEvent, BROKER_SYNC_COMPLETE, BROKER_SYNC_ERROR, BROKER_SYNC_START,
};
use crate::main_lib::AppState;
use axum::http::StatusCode;
use wealthfolio_connect::prepare_post_login_broker_bootstrap;
use wealthfolio_connect::{
    acquire_broker_sync_guard,
    broker::{
        BrokerApiClient, BrokerClientTransport, BrokerReadinessResponse, BrokerRelinkAction,
        BrokerRelinkPreview, CreateBrokerPortalRequest, CreateBrokerPortalResponse,
        EmergencyDisconnectResponse, PendingBrokerRelink, PlansResponse,
        PreviewBrokerRelinkRequest, ProfileBindingSnapshot, RemoveBrokerConnectionResponse,
        ResolveAmbiguousRelinkActivityRequest, ResolveBrokerRelinkRequest,
        ResolveBrokerRelinkResponse, ResolvedBrokerTransport, SyncAccountsResponse,
        SyncActivitiesResponse, SyncConnectionsResponse, UpdateAccountPreferencesResponse,
        UpgradeVaultResponse, UserInfo,
    },
    ensure_profile_access_token, fetch_subscription_plans_public, AccessTokenSource,
    BrokerSyncRunGuard, ConnectApiClient, PostLoginBootstrapReason, PostLoginBootstrapResult,
    PostLoginBootstrapSyncResult, PostLoginBrokerBootstrapDecision, SyncConfig, SyncOrchestrator,
    SyncProgressPayload, SyncProgressReporter, SyncResult, TokenLifecycleConfig,
    TokenLifecycleError, TokenLifecycleState, CLOUD_REFRESH_TOKEN_KEY,
};
#[cfg(feature = "device-sync")]
use wealthfolio_device_sync::{EnableSyncResult, SyncState, SyncStateResult};

#[cfg(feature = "device-sync")]
enum PostLoginDeviceBootstrapDecision {
    StartBackground,
    Skip(PostLoginBootstrapReason),
}

#[cfg(feature = "device-sync")]
async fn prepare_post_login_device_bootstrap<
    CheckBackgroundRunning,
    CheckBackgroundRunningFuture,
    LoadSyncState,
    LoadSyncStateFuture,
>(
    can_run_background: bool,
    check_background_running: CheckBackgroundRunning,
    load_sync_state: LoadSyncState,
) -> PostLoginDeviceBootstrapDecision
where
    CheckBackgroundRunning: FnOnce() -> CheckBackgroundRunningFuture,
    CheckBackgroundRunningFuture: Future<Output = bool>,
    LoadSyncState: FnOnce() -> LoadSyncStateFuture,
    LoadSyncStateFuture: Future<Output = Result<SyncState, String>>,
{
    if !can_run_background {
        return PostLoginDeviceBootstrapDecision::Skip(PostLoginBootstrapReason::NotEnrolled);
    }

    if check_background_running().await {
        return PostLoginDeviceBootstrapDecision::Skip(PostLoginBootstrapReason::AlreadyRunning);
    }

    let sync_state = match load_sync_state().await {
        Ok(sync_state) => sync_state,
        Err(err) => {
            debug!("[Connect] Post-login device sync skipped: {}", err);
            return PostLoginDeviceBootstrapDecision::Skip(PostLoginBootstrapReason::Error);
        }
    };

    if sync_state != SyncState::Ready {
        return PostLoginDeviceBootstrapDecision::Skip(PostLoginBootstrapReason::NotReady);
    }

    PostLoginDeviceBootstrapDecision::StartBackground
}

fn try_acquire_broker_sync_guard(state: &AppState) -> Option<BrokerSyncRunGuard> {
    acquire_broker_sync_guard(&state.broker_sync_running)
}

fn ensure_cloud_sync_enabled() -> ApiResult<()> {
    if crate::features::cloud_sync_enabled() {
        Ok(())
    } else {
        Err(ApiError::NotImplemented(
            "Cloud sync features are disabled in this build.".to_string(),
        ))
    }
}

fn ensure_connect_sync_enabled() -> ApiResult<()> {
    if crate::features::connect_sync_enabled() {
        Ok(())
    } else {
        Err(ApiError::NotImplemented(
            "Connect sync feature is disabled in this build.".to_string(),
        ))
    }
}

#[cfg(feature = "device-sync")]
fn ensure_device_sync_enabled() -> ApiResult<()> {
    if crate::features::device_sync_enabled() {
        Ok(())
    } else {
        Err(ApiError::NotImplemented(
            "Device sync feature is disabled in this build.".to_string(),
        ))
    }
}

pub(super) fn cloud_api_base_url() -> ApiResult<String> {
    ensure_cloud_sync_enabled()?;
    crate::features::cloud_api_base_url().ok_or_else(|| {
        ApiError::NotImplemented("Cloud sync features are disabled in this build.".to_string())
    })
}

pub(super) fn connect_auth_url() -> Option<String> {
    std::env::var("CONNECT_AUTH_URL")
        .ok()
        .map(|v| v.trim().trim_end_matches('/').to_string())
        .filter(|v| !v.is_empty())
        .or_else(|| option_env!("CONNECT_AUTH_URL").map(|v| v.trim_end_matches('/').to_string()))
        .or_else(|| Some("https://auth.wealthfolio.app".to_string()))
}

fn connect_auth_api_key() -> Option<String> {
    std::env::var("CONNECT_AUTH_PUBLISHABLE_KEY")
        .ok()
        .or_else(|| option_env!("CONNECT_AUTH_PUBLISHABLE_KEY").map(String::from))
        .or_else(|| Some("sb_publishable_ZSZbXNtWtnh9i2nqJ2UL4A_NV8ZVutd".to_string()))
}

fn token_lifecycle_config() -> Option<TokenLifecycleConfig> {
    let auth_url = connect_auth_url()?;
    let api_key = connect_auth_api_key()?;
    Some(TokenLifecycleConfig::new(auth_url, api_key))
}

/// The Connect client reports a cloud refusal as
/// `Unexpected("API error 403: CODE: …")`; keep the wrapper at the start so the
/// reviewed codes in it can be recognised.
fn connect_refusal(error: wealthfolio_core::Error) -> String {
    match error {
        wealthfolio_core::Error::Unexpected(message) => message,
        other => other.to_string(),
    }
}

/// Cloud refusals the app acts on (subscription, plan, rate limit, broker/trust gates)
/// keep their reviewed code; any other Connect failure stays internal.
fn connect_error(error: wealthfolio_core::Error) -> ApiError {
    connect_control_error(connect_refusal(error))
}

pub(super) fn connect_control_error(message: String) -> ApiError {
    if PublicError::from_control_message(&message).is_some() {
        ApiError::Forbidden(message)
    } else {
        ApiError::Internal(message)
    }
}

/// Maps typed domain/Connect errors while preserving reviewed control codes as
/// 403/429 and mapping validation/not-found/conflict errors to 4xx instead of 500.
fn connect_domain_error(error: wealthfolio_core::Error) -> ApiError {
    let refusal = match &error {
        wealthfolio_core::Error::Unexpected(message) => message.as_str(),
        _ => "",
    };
    if !refusal.is_empty() && PublicError::from_control_message(refusal).is_some() {
        return ApiError::Forbidden(refusal.to_string());
    }
    ApiError::from(error)
}

/// Create a ConnectApiClient that reads a current access token for each request
pub(super) async fn create_connect_client(state: &AppState) -> ApiResult<ConnectApiClient> {
    ConnectTokenSource::from_state(state).connect_client().await
}

async fn finalize_promoted_reset_if_needed(
    state: &AppState,
    promoted_epoch: Option<i32>,
) -> ApiResult<()> {
    #[cfg(feature = "device-sync")]
    if let Some(epoch) = promoted_epoch {
        super::device_sync::finalize_recoverable_trust_reset_local_state(state, epoch).await?;
    }
    #[cfg(not(feature = "device-sync"))]
    let _ = (state, promoted_epoch);
    Ok(())
}

async fn create_broker_transport(
    state: &AppState,
    allow_silent_upgrade: bool,
) -> ApiResult<(BrokerClientTransport, Option<ProfileBindingSnapshot>)> {
    let (resolved, snapshot) = ConnectTokenSource::from_state(state)
        .broker_transport_with_snapshot(allow_silent_upgrade)
        .await?;
    // Always finalize local sync cleanup when reconciliation promoted a staged reset,
    // even if brokerage transport itself is denied (e.g. SUBSCRIPTION_REQUIRED).
    finalize_promoted_reset_if_needed(state, resolved.promoted_reset_epoch).await?;
    let transport = resolved.transport.map_err(connect_control_error)?;
    Ok((transport, snapshot))
}

pub(super) fn verified_profile_user_id(
    state: &AppState,
) -> ApiResult<(Option<uuid::Uuid>, Option<String>)> {
    ConnectTokenSource::from_state(state).verified_profile_user_id()
}

pub(super) async fn require_verified_internal_user_id(
    state: &AppState,
) -> ApiResult<(Option<uuid::Uuid>, String)> {
    ConnectTokenSource::from_state(state)
        .require_verified_internal_user_id()
        .await
}

// ─────────────────────────────────────────────────────────────────────────────
// Request/Response Types
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoreSyncSessionRequest {
    pub refresh_token: String,
    #[serde(default)]
    pub confirm_rebind: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncSessionStatus {
    pub is_configured: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreSyncSessionResponse {
    pub access_token: String,
    pub refresh_token: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg(feature = "device-sync")]
struct DeviceSyncEngineStatusResponse {
    cursor: i64,
    last_push_at: Option<String>,
    last_pull_at: Option<String>,
    last_error: Option<String>,
    consecutive_failures: i32,
    next_retry_at: Option<String>,
    last_cycle_status: Option<String>,
    last_cycle_duration_ms: Option<i64>,
    background_running: bool,
    bootstrap_required: bool,
    busy: bool,
    last_successful_check_at: Option<String>,
    waiting_to_send: i64,
    unresolved_outgoing: i64,
    update_needed: bool,
    paused: bool,
    portfolio_sync_enabled: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg(feature = "device-sync")]
struct SetDeviceSyncPausedRequest {
    paused: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg(feature = "device-sync")]
struct SetDevicePortfolioSyncEnabledRequest {
    enabled: bool,
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
#[cfg(feature = "device-sync")]
struct EnableDeviceSyncRequest {
    #[serde(default)]
    portfolio_sync_enabled: Option<bool>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg(feature = "device-sync")]
struct DeviceSyncPairingSourceStatusResponse {
    status: String,
    message: String,
    local_cursor: i64,
    server_cursor: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg(feature = "device-sync")]
struct DeviceSyncCycleResponse {
    status: String,
    lock_version: i64,
    pushed_count: usize,
    pulled_count: usize,
    cursor: i64,
    needs_bootstrap: bool,
    bootstrap_snapshot_id: Option<String>,
    bootstrap_snapshot_seq: Option<i64>,
    dead_letter_count: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg(feature = "device-sync")]
struct DeviceSyncBackgroundResponse {
    status: String,
    message: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg(feature = "device-sync")]
struct DeviceSyncSnapshotUploadResponse {
    status: String,
    snapshot_id: Option<String>,
    oplog_seq: Option<i64>,
    message: String,
}

// ─────────────────────────────────────────────────────────────────────────────
// EventBus Progress Reporter
// ─────────────────────────────────────────────────────────────────────────────

/// Progress reporter that publishes events to the EventBus for SSE delivery.
struct EventBusProgressReporter {
    event_bus: EventBus,
}

impl EventBusProgressReporter {
    fn new(event_bus: EventBus) -> Self {
        Self { event_bus }
    }
}

impl SyncProgressReporter for EventBusProgressReporter {
    fn report_progress(&self, payload: SyncProgressPayload) {
        self.event_bus.publish(ServerEvent::with_payload(
            "sync-progress",
            serde_json::to_value(&payload).unwrap_or_default(),
        ));
    }

    fn report_sync_start(&self) {
        self.event_bus.publish(ServerEvent::new(BROKER_SYNC_START));
    }

    fn report_sync_complete(&self, result: &SyncResult) {
        if result.success {
            self.event_bus.publish(ServerEvent::with_payload(
                BROKER_SYNC_COMPLETE,
                serde_json::to_value(result).unwrap_or_default(),
            ));
        } else {
            self.event_bus.publish(ServerEvent::with_payload(
                BROKER_SYNC_ERROR,
                result.error_event_payload(),
            ));
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Session Management
// ─────────────────────────────────────────────────────────────────────────────

async fn store_sync_session(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    axum::Extension(profiles): axum::Extension<Arc<crate::profiles::WebProfiles>>,
    axum::Extension(access): axum::Extension<crate::profiles::ProfileAccess>,
    Json(body): Json<StoreSyncSessionRequest>,
) -> ApiResult<Json<()>> {
    let _transition = tokio::time::timeout(
        std::time::Duration::from_secs(3),
        state.connect_transition.clone().write_owned(),
    )
    .await
    .map_err(|_| {
        ApiError::Forbidden(
            "Profile operations are running. Wait for them to finish and try again.".into(),
        )
    })?;
    // The browser may have locked or switched profiles while Connect work finished.
    profiles
        .registry
        .sessions
        .admit(&access.owner, access.session.scope_id)
        .map_err(|error| ApiError::Forbidden(error.to_string()))?;
    let _sync_lifecycle = state.profile_lifecycle.lock().await;
    ensure_cloud_sync_enabled()?;
    let config = token_lifecycle_config()
        .ok_or_else(|| ApiError::Forbidden("Connect auth unavailable".into()))?;
    let (registry, id) = state
        .profile_binding
        .get()
        .ok_or_else(|| ApiError::Forbidden("Profile binding unavailable".into()))?;
    let _broker_guard = try_acquire_broker_sync_guard(&state).ok_or_else(|| {
        ApiError::Forbidden("Broker sync is running. Wait for it to finish and try again.".into())
    })?;
    state
        .token_lifecycle
        .store_profile_session(
            wealthfolio_connect::token_lifecycle::ProfileLoginContext {
                store: state.secret_store.as_ref(),
                settings: state.settings_service.as_ref(),
                registry: registry.as_ref(),
                profile_id: *id,
            },
            &body.refresh_token,
            body.confirm_rebind,
            &config,
            &cloud_api_base_url()?,
            || async {
                #[cfg(feature = "device-sync")]
                {
                    state.device_sync_runtime.clear_restore().await;
                    state.device_sync_runtime.ensure_background_stopped().await;
                    state.sync_approvals.clear()?;
                }
                state.household_sharing_runtime.clear().await;
                state
                    .app_sync_repository
                    .clear_connect_binding_state()
                    .await
                    .map_err(|e| e.to_string())?;
                Ok(())
            },
        )
        .await
        .map_err(ApiError::Forbidden)?;

    #[cfg(feature = "device-sync")]
    state
        .device_sync_runtime
        .reset_legacy_signing_bind_attempt();
    state.backup_scheduler.wake();
    Ok(Json(()))
}

async fn post_login_bootstrap(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<PostLoginBootstrapResult>> {
    // 1. Resolve existing device trust & signing-key readiness before broker work
    //    (never auto-enrolls brand-new users).
    run_post_login_trust_readiness(Arc::clone(&state)).await;
    // 2. Broker bootstrap (now guaranteed to see any freshly bound signing key).
    let broker_sync = run_broker_bootstrap(Arc::clone(&state)).await;
    // 3. Portfolio sync engine + WebSocket (strictly gated on local portfolioSyncEnabled consent).
    let device_sync = run_post_login_device_bootstrap(state).await;

    Ok(Json(PostLoginBootstrapResult {
        broker_sync,
        device_sync,
    }))
}

#[cfg(feature = "device-sync")]
async fn run_post_login_trust_readiness(state: Arc<AppState>) {
    let Some(identity) = device_sync_engine::get_sync_identity_from_store(&state) else {
        return;
    };
    if !device_sync_engine::sync_identity_can_run_background(&identity) {
        return;
    }
    state
        .device_sync_runtime
        .reset_legacy_signing_bind_attempt();
    let _ = state
        .device_enroll_service
        .try_auto_bind_legacy_signing_key(&state.device_sync_runtime, || async {
            mint_access_token(&state)
                .await
                .map_err(|err| format!("{err:?}"))
        })
        .await;
}

#[cfg(not(feature = "device-sync"))]
async fn run_post_login_trust_readiness(_state: Arc<AppState>) {}

pub(crate) async fn run_broker_bootstrap(state: Arc<AppState>) -> PostLoginBootstrapSyncResult {
    let connections_state = Arc::clone(&state);
    let guard_state = Arc::clone(&state);
    let resolved_transport = Arc::new(tokio::sync::Mutex::new(None));
    let transport_slot = Arc::clone(&resolved_transport);

    let decision = prepare_post_login_broker_bootstrap(
        crate::features::connect_sync_enabled(),
        move || async move {
            let (transport, snapshot) = create_broker_transport(&connections_state, true)
                .await
                .map_err(|e| e.to_string())?;
            let connections = transport
                .list_connections()
                .await
                .map_err(|e| e.to_string())?;
            *transport_slot.lock().await = Some((transport, snapshot));
            Ok(connections)
        },
        move || try_acquire_broker_sync_guard(&guard_state),
    )
    .await;

    let (guard, connections) = match decision {
        PostLoginBrokerBootstrapDecision::Start(guard, connections) => (guard, connections),
        PostLoginBrokerBootstrapDecision::Skip(reason) => {
            return PostLoginBootstrapSyncResult::skipped(reason);
        }
    };

    let transport_pair = resolved_transport.lock().await.take();
    tokio::spawn(async move {
        match perform_broker_sync_with_guard(&state, guard, Some(connections), transport_pair).await
        {
            Ok(_result) => {
                info!("[Connect] Broker bootstrap sync completed successfully");
            }
            Err(err) => {
                error!("[Connect] Broker bootstrap sync failed: {}", err);
            }
        }
    });

    PostLoginBootstrapSyncResult::started()
}

#[cfg(feature = "device-sync")]
async fn run_post_login_device_bootstrap(state: Arc<AppState>) -> PostLoginBootstrapSyncResult {
    let Some(identity) = device_sync_engine::get_sync_identity_from_store(&state) else {
        return PostLoginBootstrapSyncResult::skipped(PostLoginBootstrapReason::NotEnrolled);
    };
    if !state
        .app_sync_repository
        .is_portfolio_sync_enabled()
        .unwrap_or(false)
    {
        return PostLoginBootstrapSyncResult::skipped(PostLoginBootstrapReason::NotEnabled);
    }

    let background_state = Arc::clone(&state);
    let sync_state_state = Arc::clone(&state);
    let decision = prepare_post_login_device_bootstrap(
        device_sync_engine::sync_identity_can_run_background(&identity),
        move || async move {
            background_state
                .device_sync_runtime
                .is_background_running()
                .await
        },
        move || async move {
            let token = mint_access_token(&sync_state_state)
                .await
                .map_err(|err| format!("failed to mint token ({})", err))?;
            sync_state_state
                .device_enroll_service
                .get_sync_state(&token)
                .await
                .map(|sync_state| sync_state.state)
                .map_err(|err| format!("failed to get sync state ({})", err.message))
        },
    )
    .await;

    match decision {
        PostLoginDeviceBootstrapDecision::StartBackground => {}
        PostLoginDeviceBootstrapDecision::Skip(reason) => {
            if matches!(reason, PostLoginBootstrapReason::AlreadyRunning) {
                state.device_sync_runtime.notify_sync_work_available();
            }
            return PostLoginBootstrapSyncResult::skipped(reason);
        }
    }

    match device_sync_engine::ensure_background_engine_started(Arc::clone(&state)).await {
        Ok(()) => PostLoginBootstrapSyncResult::started(),
        Err(err) => {
            debug!(
                "[Connect] Post-login device sync background start failed: {}",
                err
            );
            PostLoginBootstrapSyncResult::skipped(PostLoginBootstrapReason::Error)
        }
    }
}

#[cfg(not(feature = "device-sync"))]
async fn run_post_login_device_bootstrap(_state: Arc<AppState>) -> PostLoginBootstrapSyncResult {
    PostLoginBootstrapSyncResult::skipped(PostLoginBootstrapReason::FeatureDisabled)
}

async fn clear_sync_session(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<()>> {
    ensure_cloud_sync_enabled()?;
    info!("[Connect] Clearing sync session");

    disconnect_cloud_session(&state)
        .await
        .map_err(ApiError::Internal)?;
    info!("[Connect] Sync session cleared");
    Ok(Json(()))
}

async fn disconnect_cloud_session(state: &AppState) -> Result<(), String> {
    state.backup_scheduler.wake();
    state
        .token_lifecycle
        .clear_session_with(state.secret_store.as_ref(), || async {
            #[cfg(feature = "device-sync")]
            state.device_sync_runtime.clear_restore().await;
            #[cfg(feature = "device-sync")]
            state
                .device_sync_runtime
                .reset_legacy_signing_bind_attempt();
            #[cfg(feature = "device-sync")]
            device_sync_engine::clear_min_snapshot_created_at_from_store(state);
            let _ = state
                .app_sync_repository
                .clear_all_min_snapshot_created_at()
                .await;
            #[cfg(feature = "device-sync")]
            state.device_sync_runtime.ensure_background_stopped().await;
            state.household_sharing_runtime.clear().await;
        })
        .await
        .map(|_| {
            state.backup_scheduler.wake();
        })
        .map_err(|err| err.to_string())
}

async fn get_sync_session_status(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<SyncSessionStatus>> {
    ensure_cloud_sync_enabled()?;
    let is_configured = !state
        .settings_service
        .requires_cloud_reconnect()
        .map_err(|e| ApiError::Internal(e.to_string()))?
        && state
            .token_lifecycle
            .is_session_configured(state.secret_store.as_ref())
            .map_err(map_token_lifecycle_error)?;

    Ok(Json(SyncSessionStatus { is_configured }))
}

async fn restore_sync_session(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<RestoreSyncSessionResponse>> {
    ensure_cloud_sync_enabled()?;
    let access_token = mint_access_token(&state).await?;
    let refresh_token = state
        .secret_store
        .get_secret(CLOUD_REFRESH_TOKEN_KEY)
        .map_err(|e| ApiError::Internal(format!("Failed to read refresh token: {}", e)))?
        .ok_or_else(|| ApiError::Forbidden("No sync session configured".to_string()))?;

    Ok(Json(RestoreSyncSessionResponse {
        access_token,
        refresh_token,
    }))
}

// ─────────────────────────────────────────────────────────────────────────────
// Token Management
// ─────────────────────────────────────────────────────────────────────────────

pub(crate) async fn mint_access_token(state: &AppState) -> ApiResult<String> {
    ConnectTokenSource::from_state(state).mint().await
}

type ProfileBinding =
    Arc<std::sync::OnceLock<(Arc<wealthfolio_core::profiles::ProfileRegistry>, uuid::Uuid)>>;

/// The bound profile's Connect access token. API handlers, the scheduler and
/// the event queue worker all read it here, over the same token lifecycle.
#[derive(Clone)]
pub(crate) struct ConnectTokenSource {
    settings: Arc<dyn SettingsServiceTrait>,
    secret_store: Arc<dyn SecretStore>,
    token_lifecycle: Arc<TokenLifecycleState>,
    profile_binding: ProfileBinding,
}

impl ConnectTokenSource {
    pub(crate) fn new(
        settings: Arc<dyn SettingsServiceTrait>,
        secret_store: Arc<dyn SecretStore>,
        token_lifecycle: Arc<TokenLifecycleState>,
        profile_binding: ProfileBinding,
    ) -> Self {
        Self {
            settings,
            secret_store,
            token_lifecycle,
            profile_binding,
        }
    }

    pub(super) fn from_state(state: &AppState) -> Self {
        Self::new(
            state.settings_service.clone(),
            state.secret_store.clone(),
            state.token_lifecycle.clone(),
            state.profile_binding.clone(),
        )
    }

    /// Returns the cached access token; the lifecycle refreshes it only near expiry.
    pub(crate) async fn mint(&self) -> ApiResult<String> {
        ensure_cloud_sync_enabled()?;
        if self
            .settings
            .requires_cloud_reconnect()
            .map_err(|e| ApiError::Internal(e.to_string()))?
        {
            return Err(ApiError::Forbidden(
                "Reconnect Wealthfolio Connect after restoring this backup.".into(),
            ));
        }
        let config = token_lifecycle_config();
        let (registry, id) = self
            .profile_binding
            .get()
            .ok_or_else(|| ApiError::Forbidden("Profile binding unavailable".into()))?;
        let token = ensure_profile_access_token(
            self.secret_store.as_ref(),
            self.token_lifecycle.as_ref(),
            config.as_ref(),
            &cloud_api_base_url()?,
            registry.as_ref(),
            *id,
        )
        .await
        .map_err(map_token_lifecycle_error)?;
        Ok(token)
    }

    /// A client that reads the token before each request. Reading one here
    /// first reports a missing or ended session before any request is made.
    pub(crate) async fn connect_client(self) -> ApiResult<ConnectApiClient> {
        self.mint().await?;
        let base_url = cloud_api_base_url()?;
        ConnectApiClient::with_token_source(&base_url, Arc::new(self))
            .map_err(|e| ApiError::Internal(e.to_string()))
    }

    pub(crate) fn verified_profile_user_id(
        &self,
    ) -> ApiResult<(Option<uuid::Uuid>, Option<String>)> {
        let Some((registry, profile_id)) = self.profile_binding.get() else {
            return Ok((None, None));
        };
        let profile = registry
            .profile(*profile_id)
            .map_err(|e| ApiError::Forbidden(e.to_string()))?;
        Ok((
            Some(*profile_id),
            profile.connect.map(|connect| connect.user_id),
        ))
    }

    pub(crate) fn capture_profile_binding_snapshot(
        &self,
    ) -> ApiResult<Option<ProfileBindingSnapshot>> {
        let Some((registry, profile_id)) = self.profile_binding.get() else {
            return Ok(None);
        };
        ProfileBindingSnapshot::capture(registry.as_ref(), *profile_id)
            .map(Some)
            .map_err(connect_control_error)
    }

    pub(crate) fn assert_profile_binding_unchanged(
        &self,
        snapshot: Option<&ProfileBindingSnapshot>,
    ) -> ApiResult<()> {
        let Some(snapshot) = snapshot else {
            return Ok(());
        };
        let (registry, _) = self
            .profile_binding
            .get()
            .ok_or_else(|| ApiError::Forbidden("PROFILE_STALE".into()))?;
        snapshot
            .assert_unchanged(registry.as_ref())
            .map_err(connect_control_error)
    }

    pub(crate) async fn require_verified_internal_user_id(
        self,
    ) -> ApiResult<(Option<uuid::Uuid>, String)> {
        // Authenticate first so adopted legacy profiles establish their ConnectBinding lazily.
        self.mint().await?;
        let (profile_id, user_id) = self.verified_profile_user_id()?;
        if let Some(uid) = user_id {
            return Ok((profile_id, uid));
        }
        let client = self.connect_client().await?;
        let user = client.get_user_info().await.map_err(connect_error)?;
        Ok((profile_id, user.id))
    }

    pub(crate) async fn broker_transport_with_snapshot(
        self,
        allow_silent_upgrade: bool,
    ) -> ApiResult<(ResolvedBrokerTransport, Option<ProfileBindingSnapshot>)> {
        // Authenticate first so adopted legacy profiles establish their ConnectBinding
        // before we read `verified_profile_user_id()` and capture the active snapshot.
        self.mint().await?;
        let store = self.secret_store.clone();
        let (profile_id, user_id) = self.verified_profile_user_id()?;
        let snapshot = self.capture_profile_binding_snapshot()?;
        let base_url = cloud_api_base_url()?;
        let client = ConnectApiClient::with_token_source(&base_url, Arc::new(self))
            .map_err(|e| ApiError::Internal(e.to_string()))?;
        let resolved =
            wealthfolio_connect::broker::v2_service::resolve_broker_api_transport_with_reconciliation(
                client,
                store.as_ref(),
                user_id.as_deref(),
                profile_id,
                allow_silent_upgrade,
            )
            .await;
        Ok((resolved, snapshot))
    }

    pub(crate) async fn broker_transport(
        self,
        allow_silent_upgrade: bool,
    ) -> ApiResult<BrokerClientTransport> {
        // Callers without `AppState` (e.g. event queue worker) cannot finalize local
        // SQLite sync cleanup if a crashed staged trust reset is promoted, so defer
        // reconciliation cleanly to API/scheduler paths that own `AppSyncRepository`.
        if wealthfolio_device_sync::has_staged_trust_reset(self.secret_store.as_ref()) {
            return Err(ApiError::Forbidden(
                "ROOT_EPOCH_MISMATCH: Pending staged trust reset awaits reconciliation.".into(),
            ));
        }
        let (resolved, _) = self
            .broker_transport_with_snapshot(allow_silent_upgrade)
            .await?;
        resolved.transport.map_err(connect_control_error)
    }
}

#[async_trait::async_trait]
impl AccessTokenSource for ConnectTokenSource {
    async fn access_token(&self) -> wealthfolio_core::Result<String> {
        self.mint()
            .await
            .map_err(|e| wealthfolio_core::Error::Unexpected(e.to_string()))
    }
}

fn map_token_lifecycle_error(err: TokenLifecycleError) -> ApiError {
    match err {
        TokenLifecycleError::Unauthorized(message) => ApiError::Forbidden(message),
        TokenLifecycleError::NotConfigured(message)
        | TokenLifecycleError::RefreshFailed(message)
        | TokenLifecycleError::Internal(message) => ApiError::Internal(message),
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Sync Operations
// ─────────────────────────────────────────────────────────────────────────────

async fn sync_broker_connections(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<SyncConnectionsResponse>> {
    ensure_connect_sync_enabled()?;
    info!("[Connect] Syncing broker connections...");

    let token_source = ConnectTokenSource::from_state(&state);
    let (transport, snapshot) = create_broker_transport(&state, true).await?;

    // Fetch connections from cloud using the v2-aware transport
    let connections = transport.list_connections().await.map_err(connect_error)?;
    token_source.assert_profile_binding_unchanged(snapshot.as_ref())?;

    info!(
        "[Connect] Fetched {} connections from cloud",
        connections.len()
    );

    // Sync to local database
    let result = state
        .connect_sync_service
        .sync_connections(connections)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    info!(
        "[Connect] Synced connections: {} platforms created, {} updated",
        result.platforms_created, result.platforms_updated
    );

    Ok(Json(result))
}

async fn sync_broker_accounts(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<SyncAccountsResponse>> {
    ensure_connect_sync_enabled()?;
    info!("[Connect] Syncing broker accounts...");

    let token_source = ConnectTokenSource::from_state(&state);
    let (transport, snapshot) = create_broker_transport(&state, true).await?;

    // Fetch accounts from cloud using the v2-aware transport and preserve all live provider IDs
    // so actively connected local accounts are never misclassified as orphaned relink candidates.
    let all_accounts = transport.list_accounts(None).await.map_err(connect_error)?;
    token_source.assert_profile_binding_unchanged(snapshot.as_ref())?;

    let all_live_provider_ids: std::collections::HashSet<String> = all_accounts
        .iter()
        .filter_map(|account| {
            account
                .id
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        })
        .collect();
    let accounts: Vec<_> = all_accounts
        .into_iter()
        .filter(|account| account.sync_enabled)
        .collect();

    info!(
        "[Connect] Fetched {} sync-enabled accounts from cloud",
        accounts.len()
    );

    // Sync to local database
    let result = state
        .connect_sync_service
        .sync_accounts_with_active_ids(accounts, all_live_provider_ids)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    info!(
        "[Connect] Synced accounts: {} created, {} updated, {} skipped",
        result.created, result.updated, result.skipped
    );

    Ok(Json(result))
}

async fn sync_broker_activities(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<SyncActivitiesResponse>> {
    ensure_connect_sync_enabled()?;
    info!("[Connect] Running activities-only broker sync");
    let result = perform_broker_activities_only_sync(&state)
        .await
        .map_err(ApiError::Internal)?;

    Ok(Json(result))
}

// ─────────────────────────────────────────────────────────────────────────────
// Unified Sync Operation (non-blocking with SSE notifications)
// ─────────────────────────────────────────────────────────────────────────────

/// Trigger a full broker data sync (connections → accounts → activities).
/// Returns immediately with 202 Accepted. Sync runs in background and emits SSE events.
async fn sync_broker_data(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<StatusCode> {
    ensure_connect_sync_enabled()?;
    let token_source = ConnectTokenSource::from_state(&state);
    let (transport, snapshot) = create_broker_transport(&state, true).await?;
    let Some(guard) = try_acquire_broker_sync_guard(&state) else {
        return Ok(StatusCode::CONFLICT);
    };
    // Authorize using a real protected operation before accepting background work.
    let connections = transport
        .list_connections()
        .await
        .map_err(|error| ApiError::Forbidden(connect_refusal(error)))?;
    token_source.assert_profile_binding_unchanged(snapshot.as_ref())?;
    info!("[Connect] Starting broker data sync (non-blocking)...");

    // Spawn background task to perform the sync, reusing the already-resolved transport.
    tokio::spawn(async move {
        match perform_broker_sync_with_guard(
            &state,
            guard,
            Some(connections),
            Some((transport, snapshot)),
        )
        .await
        {
            Ok(_result) => {
                info!("[Connect] Broker sync completed successfully");
                // Events are emitted by the orchestrator via EventBusProgressReporter
            }
            Err(err) => {
                error!("[Connect] Broker sync failed: {}", err);
                // Error event is also emitted by the orchestrator
            }
        }
    });

    Ok(StatusCode::ACCEPTED)
}

/// Core broker sync logic - syncs connections, accounts, and activities from cloud to local DB.
/// Uses the centralized SyncOrchestrator for full pagination support.
/// Also used by the background scheduler for periodic syncs.
pub async fn perform_broker_sync(state: &AppState) -> Result<SyncResult, String> {
    let guard = try_acquire_broker_sync_guard(state)
        .ok_or_else(|| "Broker sync already running".to_string())?;
    perform_broker_sync_with_guard(state, guard, None, None).await
}

async fn perform_broker_sync_with_guard(
    state: &AppState,
    _guard: BrokerSyncRunGuard,
    connections: Option<Vec<wealthfolio_connect::broker::BrokerConnection>>,
    resolved_transport: Option<(BrokerClientTransport, Option<ProfileBindingSnapshot>)>,
) -> Result<SyncResult, String> {
    ensure_connect_sync_enabled().map_err(|e| e.to_string())?;
    let token_source = ConnectTokenSource::from_state(state);
    let (transport, snapshot) = match resolved_transport {
        Some(pair) => pair,
        None => match create_broker_transport(state, true).await {
            Ok(pair) => pair,
            Err(err) => {
                let message = err.to_string();
                if !wealthfolio_connect::is_quiet_broker_pause_error(&message) {
                    state.event_bus.publish(ServerEvent::with_payload(
                        BROKER_SYNC_ERROR,
                        serde_json::json!({ "error": message }),
                    ));
                }
                return Err(message);
            }
        },
    };

    let connections = match connections {
        Some(connections) => connections,
        None => transport
            .list_connections()
            .await
            .map_err(|e| e.to_string())?,
    };
    token_source
        .assert_profile_binding_unchanged(snapshot.as_ref())
        .map_err(|e| e.to_string())?;

    // Create progress reporter and orchestrator
    let reporter = Arc::new(EventBusProgressReporter::new(state.event_bus.clone()));
    let orchestrator = SyncOrchestrator::new(
        state.connect_sync_service.clone(),
        reporter,
        SyncConfig::default(),
    );

    // Run the sync via the centralized orchestrator
    // Note: Asset enrichment is handled automatically via domain events (AssetsCreated)
    orchestrator
        .sync_all_with_connections(&transport, Some(connections))
        .await
}

/// Sync only brokerage activities for existing TRANSACTIONS accounts.
/// This preserves legacy /connect/sync/activities behavior (no connections/accounts/holdings sync).
async fn perform_broker_activities_only_sync(
    state: &AppState,
) -> Result<SyncActivitiesResponse, String> {
    ensure_connect_sync_enabled().map_err(|e| e.to_string())?;
    let (transport, _snapshot) = create_broker_transport(state, true)
        .await
        .map_err(|e| e.to_string())?;
    let reporter = Arc::new(EventBusProgressReporter::new(state.event_bus.clone()));
    let orchestrator = SyncOrchestrator::new(
        state.connect_sync_service.clone(),
        reporter,
        SyncConfig::default(),
    );

    orchestrator.sync_activities_only(&transport).await
}

async fn get_subscription_plans(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<PlansResponse>> {
    ensure_cloud_sync_enabled()?;
    info!("[Connect] Getting subscription plans...");

    let client = create_connect_client(&state).await?;

    let plans = client
        .get_subscription_plans()
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    Ok(Json(plans))
}

async fn get_subscription_plans_public() -> ApiResult<Json<PlansResponse>> {
    ensure_cloud_sync_enabled()?;
    info!("[Connect] Getting subscription plans (public)...");

    let base_url = cloud_api_base_url()?;

    let plans = fetch_subscription_plans_public(&base_url)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    Ok(Json(plans))
}

async fn get_user_info(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<UserInfo>> {
    ensure_cloud_sync_enabled()?;

    let client = create_connect_client(&state).await?;

    let user_info = client.get_user_info().await.map_err(connect_error)?;

    Ok(Json(user_info))
}

// ─────────────────────────────────────────────────────────────────────────────
// List Operations (fetch from cloud without syncing to local)
// ─────────────────────────────────────────────────────────────────────────────

async fn list_broker_connections(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<Vec<wealthfolio_connect::broker::BrokerConnection>>> {
    ensure_connect_sync_enabled()?;
    info!("[Connect] Listing broker connections from cloud...");

    let token_source = ConnectTokenSource::from_state(&state);
    let (transport, snapshot) = create_broker_transport(&state, true).await?;

    let connections = transport.list_connections().await.map_err(connect_error)?;
    token_source.assert_profile_binding_unchanged(snapshot.as_ref())?;

    info!("[Connect] Found {} broker connections", connections.len());
    Ok(Json(connections))
}

async fn list_broker_accounts(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<Vec<wealthfolio_connect::broker::BrokerAccount>>> {
    ensure_connect_sync_enabled()?;
    info!("[Connect] Listing broker accounts from cloud...");

    let token_source = ConnectTokenSource::from_state(&state);
    let (transport, snapshot) = create_broker_transport(&state, true).await?;

    let accounts = transport.list_accounts(None).await.map_err(connect_error)?;
    token_source.assert_profile_binding_unchanged(snapshot.as_ref())?;

    info!("[Connect] Found {} broker accounts", accounts.len());
    Ok(Json(accounts))
}

async fn list_broker_relink_candidates(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<Vec<PendingBrokerRelink>>> {
    ensure_connect_sync_enabled()?;
    let token_source = ConnectTokenSource::from_state(&state);
    let (transport, snapshot) = create_broker_transport(&state, true).await?;

    let accounts = transport.list_accounts(None).await.map_err(connect_error)?;
    token_source.assert_profile_binding_unchanged(snapshot.as_ref())?;

    let candidates = state
        .connect_sync_service
        .list_relink_candidates(&accounts)
        .map_err(ApiError::from)?;
    Ok(Json(candidates))
}

async fn preview_broker_relink(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(request): Json<PreviewBrokerRelinkRequest>,
) -> ApiResult<Json<BrokerRelinkPreview>> {
    ensure_connect_sync_enabled()?;
    let token_source = ConnectTokenSource::from_state(&state);
    let (transport, snapshot) = create_broker_transport(&state, true).await?;

    let accounts = transport.list_accounts(None).await.map_err(connect_error)?;
    token_source.assert_profile_binding_unchanged(snapshot.as_ref())?;

    let reporter = Arc::new(wealthfolio_connect::NoOpProgressReporter);
    let orchestrator = SyncOrchestrator::new(
        state.connect_sync_service.clone(),
        reporter,
        SyncConfig::default(),
    );
    let preview = orchestrator
        .preview_relink(&transport, &accounts, &request)
        .await
        .map_err(connect_domain_error)?;
    token_source.assert_profile_binding_unchanged(snapshot.as_ref())?;
    Ok(Json(preview))
}

async fn resolve_broker_relink(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(request): Json<ResolveBrokerRelinkRequest>,
) -> ApiResult<Json<ResolveBrokerRelinkResponse>> {
    ensure_connect_sync_enabled()?;
    let _broker_guard = try_acquire_broker_sync_guard(&state).ok_or_else(|| {
        ApiError::Forbidden(
            "PROFILE_BUSY: Broker sync is running. Wait for it to finish and try again.".into(),
        )
    })?;
    let token_source = ConnectTokenSource::from_state(&state);
    let (transport, snapshot) = create_broker_transport(&state, true).await?;

    let connections = if matches!(request.action, BrokerRelinkAction::Skip) {
        Vec::new()
    } else {
        transport.list_connections().await.map_err(connect_error)?
    };
    let accounts = transport.list_accounts(None).await.map_err(connect_error)?;
    token_source.assert_profile_binding_unchanged(snapshot.as_ref())?;

    let reporter = Arc::new(EventBusProgressReporter::new(state.event_bus.clone()));
    let orchestrator = SyncOrchestrator::new(
        state.connect_sync_service.clone(),
        reporter,
        SyncConfig::default(),
    );
    let response = orchestrator
        .resolve_relink(&transport, connections, &accounts, &request)
        .await
        .map_err(connect_domain_error)?;
    Ok(Json(response))
}

async fn resolve_ambiguous_relink_activity(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(request): Json<ResolveAmbiguousRelinkActivityRequest>,
) -> ApiResult<Json<wealthfolio_core::activities::Activity>> {
    ensure_connect_sync_enabled()?;
    let activity = state
        .activity_service
        .resolve_ambiguous_relink_activity(&request.activity_id, request.resolution)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(activity))
}

// ─────────────────────────────────────────────────────────────────────────────
// Device-Authorized Brokerage v2 Management Endpoints
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct BrokerReadinessQuery {
    #[serde(default)]
    allow_silent_upgrade: bool,
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct OptionalOperationIdBody {
    #[serde(default)]
    operation_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateBrokerAccountPreferencesBody {
    authorization_id: String,
    sync_enabled: bool,
    #[serde(default)]
    operation_id: Option<String>,
}

async fn get_broker_readiness(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Query(query): Query<BrokerReadinessQuery>,
) -> ApiResult<Json<BrokerReadinessResponse>> {
    ensure_connect_sync_enabled()?;
    let client = create_connect_client(&state).await?;
    let (profile_id, user_id) = verified_profile_user_id(&state)?;
    let response = wealthfolio_connect::broker::v2_service::resolve_broker_readiness(
        &client,
        state.secret_store.as_ref(),
        user_id.as_deref(),
        profile_id,
        query.allow_silent_upgrade,
    )
    .await;
    finalize_promoted_reset_if_needed(&state, response.promoted_reset_epoch).await?;
    Ok(Json(response))
}

async fn upgrade_broker_vault(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    body: Option<Json<OptionalOperationIdBody>>,
) -> ApiResult<Json<UpgradeVaultResponse>> {
    ensure_connect_sync_enabled()?;
    let client = create_connect_client(&state).await?;
    let (profile_id, user_id) = require_verified_internal_user_id(&state).await?;
    let operation_id = body.and_then(|Json(b)| b.operation_id);
    let response = wealthfolio_connect::broker::v2_service::upgrade_broker_vault(
        &client,
        state.secret_store.as_ref(),
        &user_id,
        profile_id,
        operation_id,
    )
    .await
    .map_err(connect_control_error)?;
    Ok(Json(response))
}

async fn create_broker_portal_url(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    body: Option<Json<CreateBrokerPortalRequest>>,
) -> ApiResult<Json<CreateBrokerPortalResponse>> {
    ensure_connect_sync_enabled()?;
    let client = create_connect_client(&state).await?;
    let (profile_id, user_id) = require_verified_internal_user_id(&state).await?;
    let request = body.map(|Json(b)| b).unwrap_or_default();
    let response = wealthfolio_connect::broker::v2_service::create_broker_portal(
        &client,
        state.secret_store.as_ref(),
        &user_id,
        profile_id,
        &request,
    )
    .await
    .map_err(connect_control_error)?;
    Ok(Json(response))
}

async fn remove_broker_connection(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Path(authorization_id): Path<String>,
    body: Option<Json<OptionalOperationIdBody>>,
) -> ApiResult<Json<RemoveBrokerConnectionResponse>> {
    ensure_connect_sync_enabled()?;
    let client = create_connect_client(&state).await?;
    let (profile_id, user_id) = require_verified_internal_user_id(&state).await?;
    let operation_id = body.and_then(|Json(b)| b.operation_id);
    let response = wealthfolio_connect::broker::v2_service::remove_broker_connection(
        &client,
        state.secret_store.as_ref(),
        &user_id,
        profile_id,
        &authorization_id,
        operation_id,
    )
    .await
    .map_err(connect_control_error)?;
    Ok(Json(response))
}

async fn update_broker_account_preferences(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Path(account_id): Path<String>,
    Json(body): Json<UpdateBrokerAccountPreferencesBody>,
) -> ApiResult<Json<UpdateAccountPreferencesResponse>> {
    ensure_connect_sync_enabled()?;
    let client = create_connect_client(&state).await?;
    let (profile_id, user_id) = require_verified_internal_user_id(&state).await?;
    let response = wealthfolio_connect::broker::v2_service::update_broker_account_preferences(
        &client,
        state.secret_store.as_ref(),
        &user_id,
        profile_id,
        &account_id,
        &body.authorization_id,
        body.sync_enabled,
        body.operation_id,
    )
    .await
    .map_err(connect_control_error)?;
    Ok(Json(response))
}

async fn emergency_disconnect_all_brokerages(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    body: Option<Json<OptionalOperationIdBody>>,
) -> ApiResult<Json<EmergencyDisconnectResponse>> {
    ensure_connect_sync_enabled()?;
    let client = create_connect_client(&state).await?;
    let operation_id = body.and_then(|Json(b)| b.operation_id);
    let response =
        wealthfolio_connect::broker::v2_service::emergency_disconnect_all(&client, operation_id)
            .await
            .map_err(connect_control_error)?;
    Ok(Json(response))
}

// ─────────────────────────────────────────────────────────────────────────────
// Local Data Queries (from local database, not cloud)
// ─────────────────────────────────────────────────────────────────────────────

/// Request params for get_import_runs
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetImportRunsQuery {
    pub run_type: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

/// Get all synced accounts (accounts with provider_account_id set)
async fn get_synced_accounts(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<Vec<wealthfolio_core::accounts::Account>>> {
    if !crate::features::connect_sync_enabled() {
        return Ok(Json(vec![]));
    }

    info!("[Connect] Getting synced accounts from local database...");

    let accounts = state
        .connect_sync_service
        .get_synced_accounts()
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    info!("[Connect] Found {} synced accounts", accounts.len());
    Ok(Json(accounts))
}

/// Get all broker sync states from local database
async fn get_broker_sync_states(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<Vec<wealthfolio_connect::BrokerSyncState>>> {
    if !crate::features::connect_sync_enabled() {
        return Ok(Json(vec![]));
    }

    debug!("[Connect] Getting broker sync states from local database...");

    let states = state
        .connect_sync_service
        .get_all_sync_states()
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    Ok(Json(states))
}

/// Get import runs with optional type filter and pagination
async fn get_import_runs(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Query(query): Query<GetImportRunsQuery>,
) -> ApiResult<Json<Vec<wealthfolio_connect::ImportRun>>> {
    if !crate::features::connect_sync_enabled() {
        return Ok(Json(vec![]));
    }

    let limit = query.limit.unwrap_or(50);
    let offset = query.offset.unwrap_or(0);
    debug!(
        "[Connect] Getting import runs (type={:?}, limit={}, offset={})...",
        query.run_type, limit, offset
    );

    let runs = state
        .connect_sync_service
        .get_import_runs(query.run_type.as_deref(), limit, offset)
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    Ok(Json(runs))
}

// ─────────────────────────────────────────────────────────────────────────────
// Broker Sync Profile Operations
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BrokerSyncProfileQuery {
    account_id: String,
    source_system: String,
}

async fn get_broker_sync_profile(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Query(q): Query<BrokerSyncProfileQuery>,
) -> ApiResult<Json<wealthfolio_core::activities::BrokerSyncProfileData>> {
    Ok(Json(
        state
            .activity_service
            .get_broker_sync_profile(q.account_id, q.source_system)?,
    ))
}

async fn save_broker_sync_profile_rules(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(request): Json<wealthfolio_core::activities::SaveBrokerSyncProfileRulesRequest>,
) -> ApiResult<Json<wealthfolio_core::activities::BrokerSyncProfileData>> {
    Ok(Json(
        state
            .activity_service
            .save_broker_sync_profile_rules(request)
            .await?,
    ))
}

// ─────────────────────────────────────────────────────────────────────────────
// Device Enroll Operations
// ─────────────────────────────────────────────────────────────────────────────

/// Get the current device sync state (FRESH, REGISTERED, READY, STALE, RECOVERY, ORPHANED)
#[cfg(feature = "device-sync")]
async fn get_device_sync_state(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<SyncStateResult>> {
    ensure_device_sync_enabled()?;
    info!("[Connect] Getting device sync state...");
    let token = mint_access_token(&state).await?;

    let result = state
        .device_enroll_service
        .get_sync_state(&token)
        .await
        .map_err(|e| ApiError::Internal(e.message))?;

    Ok(Json(result))
}

/// Enable device trust/sync - enrolls the device and initializes E2EE if first device.
/// When `portfolioSyncEnabled` is `false`, establishes trust only and keeps portfolio
/// replication + WebSocket notifications disabled until opted in.
#[cfg(feature = "device-sync")]
async fn enable_device_sync(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    body: Option<Json<EnableDeviceSyncRequest>>,
) -> ApiResult<Json<EnableSyncResult>> {
    ensure_device_sync_enabled()?;
    let sync_enabled = body
        .and_then(|Json(req)| req.portfolio_sync_enabled)
        .unwrap_or(true);
    info!(
        "[Connect] Enabling device sync (portfolio_sync_enabled={})...",
        sync_enabled
    );
    let token = mint_access_token(&state).await?;

    let result = state
        .device_enroll_service
        .enable_sync(&token)
        .await
        .map_err(|e| connect_control_error(e.message))?;

    device_sync_engine::clear_min_snapshot_created_at_from_store(&state);
    let _ = state
        .app_sync_repository
        .clear_all_min_snapshot_created_at()
        .await;

    if result.state == SyncState::Ready {
        let needs_bootstrap = state
            .app_sync_repository
            .needs_bootstrap(&result.device_id)
            .unwrap_or(true);
        if needs_bootstrap {
            let _ = device_sync_engine::ensure_background_engine_stopped(Arc::clone(&state)).await;
            let _ = state.app_sync_repository.reset_local_sync_session().await;
        }
        state
            .app_sync_repository
            .set_portfolio_sync_enabled(sync_enabled)
            .await
            .map_err(|e| ApiError::Internal(e.to_string()))?;
        // Record trusted device status without marking bootstrap complete prematurely:
        // when Device Sync is enabled, initial bootstrap (snapshot upload or restore)
        // must succeed before regular sync and outgoing uploads start.
        let _ = state
            .app_sync_repository
            .upsert_device_config(
                result.device_id.clone(),
                result.key_version,
                "trusted".to_string(),
            )
            .await;

        if sync_enabled && !needs_bootstrap {
            let _ = device_sync_engine::ensure_background_engine_started(Arc::clone(&state)).await;
        }
    }

    info!("[Connect] Device sync enabled successfully");
    Ok(Json(result))
}

/// Shared local cleanup reused by both `clear_device_sync_data` and `reset_team_sync`.
#[cfg(feature = "device-sync")]
pub(crate) async fn clear_local_sync_state(
    state: &Arc<AppState>,
    guard: wealthfolio_device_sync::EnrollmentClearGuard<'_>,
) -> ApiResult<()> {
    let cleared = state
        .device_enroll_service
        .clear_sync_data_with_guard(guard)
        .await
        .map_err(|e| ApiError::Internal(e.message))?;
    if !cleared {
        return Ok(());
    }
    // A restore or pairing prepared for the old identity must never complete later.
    state.device_sync_runtime.clear_restore().await;
    state
        .device_sync_runtime
        .reset_legacy_signing_bind_attempt();
    device_sync_engine::ensure_background_engine_stopped(Arc::clone(state))
        .await
        .map_err(ApiError::Internal)?;
    let _ = state.app_sync_repository.reset_local_sync_session().await;
    device_sync_engine::clear_min_snapshot_created_at_from_store(state);
    let _ = state
        .app_sync_repository
        .clear_all_min_snapshot_created_at()
        .await;
    Ok(())
}

/// Clear all device sync data and return to FRESH state
#[cfg(feature = "device-sync")]
async fn clear_device_sync_data(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<()>> {
    ensure_device_sync_enabled()?;
    info!("[Connect] Clearing device sync data...");
    clear_local_sync_state(
        &state,
        wealthfolio_device_sync::EnrollmentClearGuard::Unconditional,
    )
    .await?;
    info!("[Connect] Device sync data cleared");
    Ok(Json(()))
}

/// Reinitialize device sync - resets server data and enables sync in one operation
#[cfg(feature = "device-sync")]
async fn reinitialize_device_sync(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<EnableSyncResult>> {
    ensure_device_sync_enabled()?;
    info!("[Connect] Reinitializing device sync...");
    state.device_sync_runtime.clear_restore().await;
    let token = mint_access_token(&state).await?;

    let result = state
        .device_enroll_service
        .reinitialize_sync(&token)
        .await
        .map_err(|e| connect_control_error(e.message))?;

    device_sync_engine::clear_min_snapshot_created_at_from_store(&state);
    let _ = state
        .app_sync_repository
        .clear_all_min_snapshot_created_at()
        .await;

    if result.state == SyncState::Ready {
        device_sync_engine::ensure_background_engine_stopped(Arc::clone(&state))
            .await
            .map_err(ApiError::Internal)?;
        let _ = state.app_sync_repository.reset_local_sync_session().await;
        let _ = state
            .app_sync_repository
            .set_portfolio_sync_enabled(true)
            .await;
        let _ = state
            .app_sync_repository
            .upsert_device_config(
                result.device_id.clone(),
                result.key_version,
                "trusted".to_string(),
            )
            .await;
    }

    info!("[Connect] Device sync reinitialized successfully");
    Ok(Json(result))
}

#[cfg(feature = "device-sync")]
async fn get_device_sync_engine_status(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<DeviceSyncEngineStatusResponse>> {
    ensure_device_sync_enabled()?;
    let status = device_sync_engine::get_engine_status(&state)
        .await
        .map_err(ApiError::Internal)?;
    Ok(Json(DeviceSyncEngineStatusResponse {
        cursor: status.cursor,
        last_push_at: status.last_push_at,
        last_pull_at: status.last_pull_at,
        last_error: status.last_error,
        consecutive_failures: status.consecutive_failures,
        next_retry_at: status.next_retry_at,
        last_cycle_status: status.last_cycle_status,
        last_cycle_duration_ms: status.last_cycle_duration_ms,
        background_running: status.background_running,
        bootstrap_required: status.bootstrap_required,
        busy: status.busy,
        last_successful_check_at: status.last_successful_check_at,
        waiting_to_send: status.waiting_to_send,
        unresolved_outgoing: status.unresolved_outgoing,
        update_needed: status.update_needed,
        paused: status.paused,
        portfolio_sync_enabled: status.portfolio_sync_enabled,
    }))
}

#[cfg(feature = "device-sync")]
async fn set_device_sync_paused(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(payload): Json<SetDeviceSyncPausedRequest>,
) -> ApiResult<Json<DeviceSyncEngineStatusResponse>> {
    ensure_device_sync_enabled()?;
    let status = device_sync_engine::set_sync_paused(state, payload.paused)
        .await
        .map_err(ApiError::Internal)?;
    Ok(Json(DeviceSyncEngineStatusResponse {
        cursor: status.cursor,
        last_push_at: status.last_push_at,
        last_pull_at: status.last_pull_at,
        last_error: status.last_error,
        consecutive_failures: status.consecutive_failures,
        next_retry_at: status.next_retry_at,
        last_cycle_status: status.last_cycle_status,
        last_cycle_duration_ms: status.last_cycle_duration_ms,
        background_running: status.background_running,
        bootstrap_required: status.bootstrap_required,
        busy: status.busy,
        last_successful_check_at: status.last_successful_check_at,
        waiting_to_send: status.waiting_to_send,
        unresolved_outgoing: status.unresolved_outgoing,
        update_needed: status.update_needed,
        paused: status.paused,
        portfolio_sync_enabled: status.portfolio_sync_enabled,
    }))
}

#[cfg(feature = "device-sync")]
async fn set_device_portfolio_sync_enabled(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(payload): Json<SetDevicePortfolioSyncEnabledRequest>,
) -> ApiResult<Json<DeviceSyncEngineStatusResponse>> {
    ensure_device_sync_enabled()?;
    let status = device_sync_engine::set_portfolio_sync_enabled(state, payload.enabled)
        .await
        .map_err(ApiError::Internal)?;
    Ok(Json(DeviceSyncEngineStatusResponse {
        cursor: status.cursor,
        last_push_at: status.last_push_at,
        last_pull_at: status.last_pull_at,
        last_error: status.last_error,
        consecutive_failures: status.consecutive_failures,
        next_retry_at: status.next_retry_at,
        last_cycle_status: status.last_cycle_status,
        last_cycle_duration_ms: status.last_cycle_duration_ms,
        background_running: status.background_running,
        bootstrap_required: status.bootstrap_required,
        busy: status.busy,
        last_successful_check_at: status.last_successful_check_at,
        waiting_to_send: status.waiting_to_send,
        unresolved_outgoing: status.unresolved_outgoing,
        update_needed: status.update_needed,
        paused: status.paused,
        portfolio_sync_enabled: status.portfolio_sync_enabled,
    }))
}

#[cfg(feature = "device-sync")]
async fn retry_device_sync_unresolved(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<device_sync_engine::SyncUnresolvedActionResult>> {
    ensure_device_sync_enabled()?;
    let result = device_sync_engine::retry_unresolved(state)
        .await
        .map_err(ApiError::Internal)?;
    Ok(Json(result))
}

#[cfg(feature = "device-sync")]
async fn dismiss_device_sync_unresolved(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<usize>> {
    ensure_device_sync_enabled()?;
    let dismissed = device_sync_engine::dismiss_unresolved(state)
        .await
        .map_err(ApiError::Internal)?;
    Ok(Json(dismissed))
}

#[cfg(feature = "device-sync")]
async fn get_device_sync_report(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<device_sync_engine::SyncDiagnosticReport>> {
    ensure_device_sync_enabled()?;
    let report = device_sync_engine::get_diagnostic_report(&state)
        .await
        .map_err(ApiError::Internal)?;
    Ok(Json(report))
}

#[cfg(feature = "device-sync")]
async fn get_device_sync_pairing_source_status(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<DeviceSyncPairingSourceStatusResponse>> {
    ensure_device_sync_enabled()?;
    let status = device_sync_engine::get_pairing_source_status(&state)
        .await
        .map_err(ApiError::Internal)?;
    Ok(Json(DeviceSyncPairingSourceStatusResponse {
        status: status.status,
        message: status.message,
        local_cursor: status.local_cursor,
        server_cursor: status.server_cursor,
    }))
}

#[cfg(feature = "device-sync")]
async fn trigger_device_sync_cycle(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<DeviceSyncCycleResponse>> {
    ensure_device_sync_enabled()?;
    let result = device_sync_engine::run_sync_cycle(state, false)
        .await
        .map_err(ApiError::Internal)?;
    Ok(Json(DeviceSyncCycleResponse {
        status: result.status,
        lock_version: result.lock_version,
        pushed_count: result.pushed_count,
        pulled_count: result.pulled_count,
        cursor: result.cursor,
        needs_bootstrap: result.needs_bootstrap,
        bootstrap_snapshot_id: result.bootstrap_snapshot_id,
        bootstrap_snapshot_seq: result.bootstrap_snapshot_seq,
        dead_letter_count: result.dead_letter_count,
    }))
}

#[cfg(feature = "device-sync")]
async fn start_device_sync_background_engine(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<DeviceSyncBackgroundResponse>> {
    ensure_device_sync_enabled()?;
    device_sync_engine::ensure_background_engine_started(Arc::clone(&state))
        .await
        .map_err(ApiError::Internal)?;
    let background_running = state.device_sync_runtime.is_background_running().await;
    Ok(Json(DeviceSyncBackgroundResponse {
        status: if background_running {
            "started".to_string()
        } else {
            "skipped".to_string()
        },
        message: if background_running {
            "Device sync background engine started".to_string()
        } else {
            "Background engine not started because sync identity is not configured".to_string()
        },
    }))
}

#[cfg(feature = "device-sync")]
async fn stop_device_sync_background_engine(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<DeviceSyncBackgroundResponse>> {
    ensure_device_sync_enabled()?;
    device_sync_engine::ensure_background_engine_stopped(state)
        .await
        .map_err(ApiError::Internal)?;
    Ok(Json(DeviceSyncBackgroundResponse {
        status: "stopped".to_string(),
        message: "Device sync background engine stopped".to_string(),
    }))
}

#[cfg(feature = "device-sync")]
async fn generate_device_snapshot_now(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<DeviceSyncSnapshotUploadResponse>> {
    ensure_device_sync_enabled()?;
    let result = device_sync_engine::generate_snapshot_now(state)
        .await
        .map_err(|message| {
            match wealthfolio_core::errors::PublicError::from_control_message(&message) {
                Some(public) if public.error_code == "SECRET_STORE_UNAVAILABLE" => {
                    ApiError::Core(wealthfolio_core::errors::Error::SecretStoreUnavailable)
                }
                Some(_) => ApiError::BadRequest(message),
                None => ApiError::Internal(message),
            }
        })?;
    Ok(Json(DeviceSyncSnapshotUploadResponse {
        status: result.status,
        snapshot_id: result.snapshot_id,
        oplog_seq: result.oplog_seq,
        message: result.message,
    }))
}

#[cfg(feature = "device-sync")]
async fn cancel_device_snapshot_upload(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<DeviceSyncBackgroundResponse>> {
    ensure_device_sync_enabled()?;
    device_sync_engine::cancel_snapshot_upload(state).await;
    Ok(Json(DeviceSyncBackgroundResponse {
        status: "cancel_requested".to_string(),
        message: "Snapshot upload cancellation requested".to_string(),
    }))
}

// ─────────────────────────────────────────────────────────────────────────────
// Router
// ─────────────────────────────────────────────────────────────────────────────

pub fn router<S: Clone + Send + Sync + 'static>() -> Router<S> {
    let router = Router::new()
        // Session management
        .route("/connect/post-login-bootstrap", post(post_login_bootstrap))
        .route("/connect/session", delete(clear_sync_session))
        .route("/connect/session/status", get(get_sync_session_status))
        .route("/connect/session/restore", get(restore_sync_session))
        // Encrypted Household Balance Sharing (v1)
        .merge(super::household_sharing::router())
        // List operations (fetch from cloud without syncing)
        .route("/connect/connections", get(list_broker_connections))
        .route("/connect/accounts", get(list_broker_accounts))
        // Broker account relink discovery, preview, and resolution
        .route(
            "/connect/relink-candidates",
            get(list_broker_relink_candidates),
        )
        .route("/connect/relink/preview", post(preview_broker_relink))
        .route("/connect/relink/resolve", post(resolve_broker_relink))
        .route(
            "/connect/relink/resolve-activity",
            post(resolve_ambiguous_relink_activity),
        )
        // Device-authorized Brokerage v2 management endpoints
        .route("/connect/brokerage/readiness", get(get_broker_readiness))
        .route(
            "/connect/brokerage/upgrade-vault",
            post(upgrade_broker_vault),
        )
        .route("/connect/brokerage/portal", post(create_broker_portal_url))
        .route(
            "/connect/brokerage/connections/{authorization_id}/remove",
            post(remove_broker_connection),
        )
        .route(
            "/connect/brokerage/accounts/{account_id}/preferences",
            post(update_broker_account_preferences),
        )
        .route(
            "/connect/brokerage/disconnect-all",
            post(emergency_disconnect_all_brokerages),
        )
        // Unified sync (non-blocking, emits SSE events)
        .route("/connect/sync", post(sync_broker_data))
        // Individual sync operations (kept for backwards compatibility)
        .route("/connect/sync/connections", post(sync_broker_connections))
        .route("/connect/sync/accounts", post(sync_broker_accounts))
        .route("/connect/sync/activities", post(sync_broker_activities))
        // Local data queries (from local database)
        .route("/connect/synced-accounts", get(get_synced_accounts))
        .route("/connect/sync-states", get(get_broker_sync_states))
        .route("/connect/import-runs", get(get_import_runs))
        // Broker sync profile
        .route(
            "/connect/broker-sync-profile",
            get(get_broker_sync_profile).post(save_broker_sync_profile_rules),
        )
        // User & Subscription
        .route("/connect/plans", get(get_subscription_plans))
        .route("/connect/plans/public", get(get_subscription_plans_public))
        .route("/connect/user", get(get_user_info));

    #[cfg(feature = "device-sync")]
    let router = router
        .route("/connect/device/sync-state", get(get_device_sync_state))
        .route("/connect/device/enable", post(enable_device_sync))
        .route("/connect/device/sync-data", delete(clear_device_sync_data))
        .route(
            "/connect/device/reinitialize",
            post(reinitialize_device_sync),
        )
        .route(
            "/connect/device/engine-status",
            get(get_device_sync_engine_status),
        )
        .route(
            "/connect/device/pairing-source-status",
            get(get_device_sync_pairing_source_status),
        )
        .route(
            "/connect/device/trigger-cycle",
            post(trigger_device_sync_cycle),
        )
        .route(
            "/connect/device/start-background",
            post(start_device_sync_background_engine),
        )
        .route(
            "/connect/device/stop-background",
            post(stop_device_sync_background_engine),
        )
        .route(
            "/connect/device/generate-snapshot",
            post(generate_device_snapshot_now),
        )
        .route(
            "/connect/device/cancel-snapshot",
            post(cancel_device_snapshot_upload),
        )
        .route("/connect/device/set-paused", post(set_device_sync_paused))
        .route(
            "/connect/device/portfolio-sync",
            post(set_device_portfolio_sync_enabled),
        )
        .route(
            "/connect/device/retry-unresolved",
            post(retry_device_sync_unresolved),
        )
        .route(
            "/connect/device/dismiss-unresolved",
            post(dismiss_device_sync_unresolved),
        )
        .route("/connect/device/report", get(get_device_sync_report));

    router
        .route_layer(axum::middleware::from_fn(crate::profiles::admit_connect))
        // Login owns the exclusive guard; it must not also acquire a shared guard.
        .route("/connect/session", post(store_sync_session))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    fn broker_connection(
        status: Option<&str>,
        disabled: bool,
    ) -> wealthfolio_connect::broker::BrokerConnection {
        wealthfolio_connect::broker::BrokerConnection {
            id: "connection-1".to_string(),
            brokerage: None,
            connection_type: None,
            status: status.map(str::to_string),
            disabled,
            disabled_date: None,
            updated_at: None,
            name: None,
            known_limitations: Vec::new(),
        }
    }

    #[tokio::test]
    async fn connect_domain_error_preserves_validation_400_and_control_codes() {
        use axum::response::IntoResponse;

        let validation = wealthfolio_core::Error::Validation(
            wealthfolio_core::errors::ValidationError::InvalidInput(
                "Target account is already connected".to_string(),
            ),
        );
        let validation_resp = connect_domain_error(validation).into_response();
        assert_eq!(validation_resp.status(), StatusCode::BAD_REQUEST);

        let start_date_not_ready = wealthfolio_core::Error::Validation(
            wealthfolio_core::errors::ValidationError::BrokerRelinkStartDateNotReady,
        );
        let not_ready_resp = connect_domain_error(start_date_not_ready).into_response();
        assert_eq!(not_ready_resp.status(), StatusCode::BAD_REQUEST);
        let not_ready_body = axum::body::to_bytes(not_ready_resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let not_ready_json: serde_json::Value = serde_json::from_slice(&not_ready_body).unwrap();
        assert_eq!(
            not_ready_json["errorCode"],
            wealthfolio_core::errors::BROKER_RELINK_START_DATE_NOT_READY
        );

        let control = wealthfolio_core::Error::Unexpected(
            "API error 403: SUBSCRIPTION_CANCELED: Subscription required".to_string(),
        );
        let control_resp = connect_domain_error(control).into_response();
        assert_eq!(control_resp.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn connect_refusals_keep_their_codes_through_the_client() {
        use axum::response::IntoResponse;
        // The cloud as it answers a canceled subscription and a rate limit.
        let cloud = axum::Router::new()
            .route(
                "/api/v1/sync/brokerage/connections",
                axum::routing::get(|| async {
                    (
                        StatusCode::FORBIDDEN,
                        axum::Json(serde_json::json!({
                            "code": "SUBSCRIPTION_CANCELED", "message": "Subscription required"
                        })),
                    )
                }),
            )
            .route(
                "/api/v1/user/me",
                axum::routing::get(|| async {
                    (
                        StatusCode::TOO_MANY_REQUESTS,
                        axum::Json(serde_json::json!({
                            "error": "rate_limited", "message": "Please try again in 60 seconds."
                        })),
                    )
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, cloud).await.unwrap() });
        let client = ConnectApiClient::new(&url, "synthetic-token").unwrap();

        let error_code = |response: axum::response::Response| async move {
            let status = response.status();
            let body = axum::body::to_bytes(response.into_body(), 4096)
                .await
                .unwrap();
            let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
            (status, json["errorCode"].as_str().unwrap().to_string())
        };
        // Manual broker sync.
        let refusal = client.list_connections().await.unwrap_err();
        let response = ApiError::Forbidden(connect_refusal(refusal)).into_response();
        assert_eq!(
            error_code(response).await,
            (StatusCode::FORBIDDEN, "SUBSCRIPTION_REQUIRED".to_string())
        );
        // Profile refresh.
        let refusal = client.get_user_info().await.unwrap_err();
        assert_eq!(
            error_code(connect_error(refusal).into_response()).await,
            (StatusCode::TOO_MANY_REQUESTS, "RATE_LIMITED".to_string())
        );
        server.abort();

        let other = wealthfolio_core::Error::Unexpected("Request failed: connection reset".into());
        assert_eq!(
            connect_error(other).into_response().status(),
            StatusCode::INTERNAL_SERVER_ERROR
        );
    }

    #[tokio::test]
    async fn broker_preflight_feature_disabled_skips_without_checks() {
        let list_calls = Arc::new(AtomicUsize::new(0));

        let decision = prepare_post_login_broker_bootstrap(
            false,
            {
                let list_calls = Arc::clone(&list_calls);
                move || async move {
                    list_calls.fetch_add(1, Ordering::SeqCst);
                    Ok(vec![broker_connection(Some("connected"), false)])
                }
            },
            || Some(()),
        )
        .await;

        assert!(matches!(
            decision,
            PostLoginBrokerBootstrapDecision::Skip(PostLoginBootstrapReason::FeatureDisabled)
        ));
        assert_eq!(list_calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn broker_preflight_server_denial_skips_without_starting() {
        let list_calls = Arc::new(AtomicUsize::new(0));
        let start_calls = Arc::new(AtomicUsize::new(0));
        let decision = prepare_post_login_broker_bootstrap(
            true,
            {
                let list_calls = Arc::clone(&list_calls);
                move || async move {
                    list_calls.fetch_add(1, Ordering::SeqCst);
                    Err("API error 403: SUBSCRIPTION_CANCELED".to_string())
                }
            },
            {
                let start_calls = Arc::clone(&start_calls);
                move || {
                    start_calls.fetch_add(1, Ordering::SeqCst);
                    Some(())
                }
            },
        )
        .await;
        assert!(matches!(
            decision,
            PostLoginBrokerBootstrapDecision::Skip(PostLoginBootstrapReason::NotEntitled)
        ));
        assert_eq!(list_calls.load(Ordering::SeqCst), 1);
        assert_eq!(start_calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn broker_preflight_zero_connections_skips_without_starting() {
        let start_calls = Arc::new(AtomicUsize::new(0));

        let decision = prepare_post_login_broker_bootstrap(true, || async { Ok(vec![]) }, {
            let start_calls = Arc::clone(&start_calls);
            move || {
                start_calls.fetch_add(1, Ordering::SeqCst);
                Some(())
            }
        })
        .await;

        assert!(matches!(
            decision,
            PostLoginBrokerBootstrapDecision::Skip(PostLoginBootstrapReason::NoConnections)
        ));
        assert_eq!(start_calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn broker_preflight_requires_active_usable_connection() {
        let decision = prepare_post_login_broker_bootstrap(
            true,
            || async {
                Ok(vec![
                    broker_connection(Some("disconnected"), false),
                    broker_connection(Some("connected"), true),
                    broker_connection(None, false),
                ])
            },
            || Some(()),
        )
        .await;

        assert!(matches!(
            decision,
            PostLoginBrokerBootstrapDecision::Skip(PostLoginBootstrapReason::NoConnections)
        ));
    }

    #[tokio::test]
    async fn broker_preflight_active_connection_starts() {
        let decision = prepare_post_login_broker_bootstrap(
            true,
            || async { Ok(vec![broker_connection(Some("connected"), false)]) },
            || Some("guard"),
        )
        .await;

        assert!(matches!(
            decision,
            PostLoginBrokerBootstrapDecision::Start("guard", _)
        ));
    }

    #[tokio::test]
    async fn broker_preflight_already_running_skips() {
        let decision = prepare_post_login_broker_bootstrap(
            true,
            || async { Ok(vec![broker_connection(Some("connected"), false)]) },
            || None::<()>,
        )
        .await;

        assert!(matches!(
            decision,
            PostLoginBrokerBootstrapDecision::Skip(PostLoginBootstrapReason::AlreadyRunning)
        ));
    }

    #[cfg(feature = "device-sync")]
    #[tokio::test]
    async fn device_preflight_not_enrolled_skips_without_remote_state() {
        let remote_calls = Arc::new(AtomicUsize::new(0));

        let decision = prepare_post_login_device_bootstrap(false, || async { false }, {
            let remote_calls = Arc::clone(&remote_calls);
            move || async move {
                remote_calls.fetch_add(1, Ordering::SeqCst);
                Ok(SyncState::Ready)
            }
        })
        .await;

        assert!(matches!(
            decision,
            PostLoginDeviceBootstrapDecision::Skip(PostLoginBootstrapReason::NotEnrolled)
        ));
        assert_eq!(remote_calls.load(Ordering::SeqCst), 0);
    }

    #[cfg(feature = "device-sync")]
    #[tokio::test]
    async fn device_preflight_already_running_skips_without_remote_state() {
        let remote_calls = Arc::new(AtomicUsize::new(0));

        let decision = prepare_post_login_device_bootstrap(true, || async { true }, {
            let remote_calls = Arc::clone(&remote_calls);
            move || async move {
                remote_calls.fetch_add(1, Ordering::SeqCst);
                Ok(SyncState::Ready)
            }
        })
        .await;

        assert!(matches!(
            decision,
            PostLoginDeviceBootstrapDecision::Skip(PostLoginBootstrapReason::AlreadyRunning)
        ));
        assert_eq!(remote_calls.load(Ordering::SeqCst), 0);
    }

    #[cfg(feature = "device-sync")]
    #[tokio::test]
    async fn device_preflight_not_ready_skips() {
        let decision = prepare_post_login_device_bootstrap(
            true,
            || async { false },
            || async { Ok(SyncState::Registered) },
        )
        .await;

        assert!(matches!(
            decision,
            PostLoginDeviceBootstrapDecision::Skip(PostLoginBootstrapReason::NotReady)
        ));
    }

    #[cfg(feature = "device-sync")]
    #[tokio::test]
    async fn device_preflight_ready_starts_background() {
        let decision = prepare_post_login_device_bootstrap(
            true,
            || async { false },
            || async { Ok(SyncState::Ready) },
        )
        .await;

        assert!(matches!(
            decision,
            PostLoginDeviceBootstrapDecision::StartBackground
        ));
    }

    #[cfg(feature = "device-sync")]
    #[test]
    fn connect_router_includes_device_engine_routes() {
        let _router: Router = router();
    }
}
