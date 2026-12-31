//! Device sync API endpoints for the web server.
//!
//! This module provides REST endpoints that mirror the Tauri device sync commands,
//! using the shared wealthfolio-device-sync crate for cloud API communication.

use std::sync::Arc;

use axum::{
    extract::{Path, Query},
    routing::{delete, get, patch, post},
    Json, Router,
};
use serde::Deserialize;
use tracing::info;

use crate::api::device_sync_engine;
use crate::error::{ApiError, ApiResult};
use crate::main_lib::AppState;
use wealthfolio_device_sync::engine::{RestoreApproval, RestoreOperation, StartRestore};
use wealthfolio_device_sync::pairing;
use wealthfolio_device_sync::{
    read_sync_identity_status, BindSigningKeyResponse, ClaimedPairingSession, Device,
    DeviceSyncClient, PolledPairingKeys, PolledPairingSession, ResetPortfolioSyncResponse,
    ResetTeamSyncResponse, StartedPairingSession, SuccessResponse, SyncIdentityStatus,
    UpdateDeviceRequest,
};

fn cloud_api_base_url() -> String {
    crate::features::cloud_api_base_url().unwrap_or_default()
}

/// Get a fresh access token by refreshing via the stored refresh token.
async fn get_access_token(state: &AppState) -> ApiResult<String> {
    super::connect::mint_access_token(state).await
}

/// Get the device ID from secret store.
fn get_device_id(state: &AppState) -> Option<String> {
    device_sync_engine::get_sync_identity_from_store(state).and_then(|identity| identity.device_id)
}

/// Create a device sync client bound to the profile's secret store for Ed25519 request signing.
fn create_client(state: &AppState) -> DeviceSyncClient {
    DeviceSyncClient::new(&cloud_api_base_url()).with_secret_store(Arc::clone(&state.secret_store))
}

/// Preserve reviewed pairing control codes (`SYNC_PAIRING_SESSION_*`, `SYNC_IDENTITY_CHANGED`)
/// as 400 BadRequest `PublicError` responses while keeping all other diagnostics internal.
fn pairing_error(message: String) -> ApiError {
    match wealthfolio_core::errors::PublicError::from_control_message(&message) {
        Some(public) if public.error_code == "SECRET_STORE_UNAVAILABLE" => {
            ApiError::Core(wealthfolio_core::errors::Error::SecretStoreUnavailable)
        }
        Some(_) => ApiError::BadRequest(message),
        None => ApiError::Internal(message),
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Request/Response Types
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateDeviceBody {
    pub display_name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListDevicesQuery {
    pub scope: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResetTeamSyncBody {
    pub reason: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingHandleBody {
    pub handle_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaimPairingSessionBody {
    pub code: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartRestoreBody {
    /// The user asked to finish setup; otherwise a recurring check.
    pub new_attempt: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApproveRestoreBody {
    pub operation_id: String,
    pub approval: RestoreApproval,
    #[serde(default)]
    pub expected_revision: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreOperationBody {
    pub operation_id: String,
}

// ─────────────────────────────────────────────────────────────────────────────
// Device Management
// ─────────────────────────────────────────────────────────────────────────────

async fn get_device_endpoint(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Path(device_id): Path<String>,
) -> ApiResult<Json<Device>> {
    let token = get_access_token(&state).await?;

    let device = create_client(&state)
        .get_device(&token, &device_id)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    Ok(Json(device))
}

async fn get_current_device(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<Device>> {
    let token = get_access_token(&state).await?;
    let device_id = get_device_id(&state)
        .ok_or_else(|| ApiError::BadRequest("No device ID configured".to_string()))?;

    let device = create_client(&state)
        .get_device(&token, &device_id)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    Ok(Json(device))
}

async fn list_devices(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Query(query): Query<ListDevicesQuery>,
) -> ApiResult<Json<Vec<Device>>> {
    info!("[DeviceSync] Listing devices (scope: {:?})...", query.scope);

    let token = get_access_token(&state).await?;

    let devices = create_client(&state)
        .list_devices(&token, query.scope.as_deref())
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    info!("[DeviceSync] Found {} devices", devices.len());
    Ok(Json(devices))
}

async fn update_device_endpoint(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Path(device_id): Path<String>,
    Json(body): Json<UpdateDeviceBody>,
) -> ApiResult<Json<SuccessResponse>> {
    info!(
        "Updating device {}: name={:?}",
        device_id, body.display_name
    );

    let token = get_access_token(&state).await?;

    let result = create_client(&state)
        .update_device(
            &token,
            &device_id,
            UpdateDeviceRequest {
                display_name: body.display_name,
                metadata: None,
            },
        )
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    Ok(Json(result))
}

async fn delete_device_endpoint(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Path(device_id): Path<String>,
) -> ApiResult<Json<SuccessResponse>> {
    info!("Deleting device: {}", device_id);

    let token = get_access_token(&state).await?;

    let result = create_client(&state)
        .delete_device(&token, &device_id)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    Ok(Json(result))
}

async fn revoke_device_endpoint(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Path(device_id): Path<String>,
) -> ApiResult<Json<SuccessResponse>> {
    info!("Revoking device: {}", device_id);

    let token = get_access_token(&state).await?;

    let result = create_client(&state)
        .revoke_device(&token, &device_id)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    Ok(Json(result))
}

// ─────────────────────────────────────────────────────────────────────────────
// Sanitized Identity Status & Team Keys Reset
// ─────────────────────────────────────────────────────────────────────────────

async fn get_identity_status(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<SyncIdentityStatus>> {
    let status =
        read_sync_identity_status(state.secret_store.as_ref()).map_err(ApiError::Internal)?;
    Ok(Json(status))
}

async fn reset_team_sync(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<ResetTeamSyncBody>,
) -> ApiResult<Json<ResetTeamSyncResponse>> {
    info!("[DeviceSync] Resetting team sync...");

    let expected_enrollment =
        wealthfolio_device_sync::read_enrollment_binding(state.secret_store.as_ref())
            .await
            .map_err(ApiError::Internal)?;
    let token = get_access_token(&state).await?;

    let result = create_client(&state)
        .reset_team_sync(&token, body.reason.as_deref())
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    super::connect::clear_local_sync_state(
        &state,
        wealthfolio_device_sync::EnrollmentClearGuard::IfMatches(expected_enrollment.as_ref()),
    )
    .await?;

    Ok(Json(result))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DestructiveTrustResetBody {
    expected_vault_id: String,
    expected_root_epoch: i32,
    expected_vault_revision: i32,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    operation_id: Option<String>,
}

/// Shared local sync cleanup after a recoverable device trust reset promotes a new
/// key epoch (either directly or via crash-recovery reconciliation). Preserves
/// `portfolio_sync_enabled` consent and leaves initial bootstrap pending.
pub(crate) async fn finalize_recoverable_trust_reset_local_state(
    state: &AppState,
    new_key_version: i32,
) -> ApiResult<()> {
    state.device_sync_runtime.clear_restore().await;
    state.device_sync_runtime.ensure_background_stopped().await;
    device_sync_engine::clear_min_snapshot_created_at_from_store(state);
    state
        .app_sync_repository
        .clear_all_min_snapshot_created_at()
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let status =
        read_sync_identity_status(state.secret_store.as_ref()).map_err(ApiError::Internal)?;
    let device_id = status.device_id.ok_or_else(|| {
        ApiError::Internal(
            "Missing enrolled device ID while finalizing recoverable trust reset".to_string(),
        )
    })?;
    state
        .app_sync_repository
        .reset_local_sync_session_for_trusted_epoch(device_id, new_key_version)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok(())
}

async fn reset_device_trust_recoverable(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    body: Option<Json<ResetTeamSyncBody>>,
) -> ApiResult<Json<wealthfolio_connect::DeviceTrustResetResponse>> {
    info!("[DeviceSync] Running staged recoverable device trust reset...");

    let client = super::connect::create_connect_client(&state).await?;
    let (_profile_id, user_id) = super::connect::require_verified_internal_user_id(&state).await?;
    let reason = body.and_then(|Json(b)| b.reason);

    let result = wealthfolio_connect::broker::v2_service::reset_device_trust_recoverable(
        &client,
        state.secret_store.as_ref(),
        &user_id,
        reason.as_deref(),
    )
    .await
    .map_err(super::connect::connect_control_error)?;

    // Cloud wiped the portfolio stream and bumped key_version; reset local sync cursor
    // while preserving portfolio_sync_enabled consent and keeping bootstrap pending.
    finalize_recoverable_trust_reset_local_state(&state, result.key_version).await?;

    Ok(Json(result))
}

async fn reset_device_trust_destructive(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<DestructiveTrustResetBody>,
) -> ApiResult<Json<wealthfolio_connect::DeviceTrustResetResponse>> {
    info!("[DeviceSync] Running destructive device trust reset...");

    let expected_enrollment =
        wealthfolio_device_sync::read_enrollment_binding(state.secret_store.as_ref())
            .await
            .map_err(ApiError::Internal)?;
    let client = super::connect::create_connect_client(&state).await?;

    let result = wealthfolio_connect::broker::v2_service::reset_device_trust_destructive(
        &client,
        body.reason.as_deref(),
        &body.expected_vault_id,
        body.expected_root_epoch,
        body.expected_vault_revision,
        body.operation_id,
    )
    .await
    .map_err(super::connect::connect_control_error)?;

    super::connect::clear_local_sync_state(
        &state,
        wealthfolio_device_sync::EnrollmentClearGuard::IfMatches(expected_enrollment.as_ref()),
    )
    .await?;

    Ok(Json(result))
}

async fn reset_portfolio_sync_data(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<ResetPortfolioSyncResponse>> {
    info!("[DeviceSync] Resetting synced portfolio stream data (preserving device trust)...");

    let expected_enrollment =
        wealthfolio_device_sync::read_enrollment_binding(state.secret_store.as_ref())
            .await
            .map_err(ApiError::Internal)?;
    let status =
        read_sync_identity_status(state.secret_store.as_ref()).map_err(ApiError::Internal)?;
    let device_id = status
        .device_id
        .clone()
        .filter(|_| status.has_root_key)
        .ok_or_else(|| {
            ApiError::BadRequest(
                "Device must complete sync setup before resetting portfolio data".to_string(),
            )
        })?;
    let engine_status = state
        .app_sync_repository
        .get_engine_status()
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let needs_bootstrap = state
        .app_sync_repository
        .needs_bootstrap(&device_id)
        .map_err(|e| ApiError::Internal(e.to_string()))?
        || matches!(
            engine_status.last_cycle_status.as_deref(),
            Some("stale_cursor" | "wait_snapshot" | "generation_mismatch")
        );
    let has_unfinished_restore = state
        .device_sync_runtime
        .restore_operation()
        .map_err(ApiError::Internal)?
        .is_some_and(|op| op.phase != wealthfolio_device_sync::engine::RestorePhase::Ready);
    if needs_bootstrap || has_unfinished_restore {
        return Err(ApiError::BadRequest(
            "SYNC_SOURCE_RESTORE_REQUIRED: Finish restoring this device before resetting the shared sync stream."
                .to_string(),
        ));
    }
    let token = get_access_token(&state).await?;

    let result = create_client(&state)
        .reset_portfolio_sync_data(&token, &device_id)
        .await
        .map_err(|e| pairing_error(e.to_string()))?;

    let _cycle_guard = state.device_sync_runtime.lock_cycle_for_snapshot().await;
    let current_enrollment =
        wealthfolio_device_sync::read_enrollment_binding(state.secret_store.as_ref())
            .await
            .map_err(ApiError::Internal)?;
    if current_enrollment == expected_enrollment {
        state.device_sync_runtime.clear_restore().await;
        device_sync_engine::clear_min_snapshot_created_at_from_store(&state);
        state
            .app_sync_repository
            .clear_all_min_snapshot_created_at()
            .await
            .map_err(|e| {
                ApiError::Internal(format!(
                    "Failed clearing local snapshot freshness gates: {}",
                    e
                ))
            })?;
        state
            .app_sync_repository
            .reset_and_mark_bootstrap_complete_with_generation(
                device_id,
                status.key_version,
                Some(result.portfolio_generation),
            )
            .await
            .map_err(|e| {
                ApiError::Internal(format!(
                    "Failed resetting local portfolio sync state: {}",
                    e
                ))
            })?;
        state.device_sync_runtime.notify_sync_work_available();
    }

    Ok(Json(result))
}

async fn bind_device_signing_key(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<BindSigningKeyResponse>> {
    let token = get_access_token(&state).await?;
    let result = state
        .device_enroll_service
        .bind_legacy_device_signing_key(&token)
        .await
        .map_err(|e| pairing_error(format!("{}: {}", e.code, e.message)))?;
    Ok(Json(result))
}

// ─────────────────────────────────────────────────────────────────────────────
// Pairing — Scoped Rust-Owned Sessions (Issuer & Claimer)
// ─────────────────────────────────────────────────────────────────────────────

async fn start_pairing_session(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<StartedPairingSession>> {
    let client = create_client(&state);
    let result = pairing::start_issuer_session(
        &state.device_sync_runtime,
        state.secret_store.as_ref(),
        &client,
        || async { get_access_token(&state).await.map_err(|e| e.to_string()) },
    )
    .await
    .map_err(pairing_error)?;
    Ok(Json(result))
}

async fn poll_pairing_session(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<PairingHandleBody>,
) -> ApiResult<Json<PolledPairingSession>> {
    let token = get_access_token(&state).await?;
    let client = create_client(&state);
    let result =
        pairing::poll_issuer_session(&state.device_sync_runtime, &client, &token, &body.handle_id)
            .await
            .map_err(pairing_error)?;
    Ok(Json(result))
}

async fn cancel_pairing_session(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<PairingHandleBody>,
) -> ApiResult<Json<SuccessResponse>> {
    let client = create_client(&state);
    let result = pairing::cancel_pairing_session(
        &state.device_sync_runtime,
        &client,
        || async { get_access_token(&state).await.map_err(|e| e.to_string()) },
        &body.handle_id,
    )
    .await
    .map_err(pairing_error)?;
    Ok(Json(result))
}

async fn claim_pairing_session(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<ClaimPairingSessionBody>,
) -> ApiResult<Json<ClaimedPairingSession>> {
    let client = create_client(&state);
    let result = pairing::claim_pairing_session(
        &state.device_sync_runtime,
        state.secret_store.as_ref(),
        &client,
        || async { get_access_token(&state).await.map_err(|e| e.to_string()) },
        body.code,
    )
    .await
    .map_err(pairing_error)?;
    Ok(Json(result))
}

async fn poll_pairing_keys(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<PairingHandleBody>,
) -> ApiResult<Json<PolledPairingKeys>> {
    let token = get_access_token(&state).await?;
    let client = create_client(&state);
    let result =
        pairing::poll_claimer_keys(&state.device_sync_runtime, &client, &token, &body.handle_id)
            .await
            .map_err(pairing_error)?;
    Ok(Json(result))
}

// ─────────────────────────────────────────────────────────────────────────────
// Composite Pairing Endpoints
// ─────────────────────────────────────────────────────────────────────────────

async fn complete_pairing_with_transfer(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<PairingHandleBody>,
) -> ApiResult<Json<serde_json::Value>> {
    device_sync_engine::complete_pairing_with_transfer(state, body.handle_id)
        .await
        .map_err(pairing_error)?;
    Ok(Json(serde_json::json!({ "success": true })))
}

// ─────────────────────────────────────────────────────────────────────────────
// Restore Operation
// ─────────────────────────────────────────────────────────────────────────────

async fn start_restore(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<StartRestoreBody>,
) -> ApiResult<Json<Option<RestoreOperation>>> {
    let result = device_sync_engine::start_restore(
        state,
        if body.new_attempt {
            StartRestore::NewAttempt
        } else {
            StartRestore::Recurring
        },
    )
    .await
    .map_err(ApiError::Internal)?;
    Ok(Json(result))
}

/// Read-only: polling never starts or advances restoration.
async fn get_restore(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<Option<RestoreOperation>>> {
    let result = device_sync_engine::get_restore(&state).map_err(ApiError::Internal)?;
    Ok(Json(result))
}

async fn approve_restore(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<ApproveRestoreBody>,
) -> ApiResult<Json<RestoreOperation>> {
    let result = device_sync_engine::approve_restore(
        state,
        &body.operation_id,
        body.approval,
        body.expected_revision,
    )
    .map_err(ApiError::BadRequest)?;
    Ok(Json(result))
}

async fn retry_restore(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<RestoreOperationBody>,
) -> ApiResult<Json<RestoreOperation>> {
    let result = device_sync_engine::retry_restore(state, &body.operation_id)
        .await
        .map_err(ApiError::BadRequest)?;
    Ok(Json(result))
}

async fn cancel_restore(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<RestoreOperationBody>,
) -> ApiResult<Json<RestoreOperation>> {
    let result = device_sync_engine::cancel_restore(state, &body.operation_id)
        .map_err(ApiError::BadRequest)?;
    Ok(Json(result))
}

async fn begin_pairing_restore(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<PairingHandleBody>,
) -> ApiResult<Json<Option<RestoreOperation>>> {
    let result = device_sync_engine::begin_pairing_restore(state, body.handle_id)
        .await
        .map_err(pairing_error)?;
    Ok(Json(result))
}

// ─────────────────────────────────────────────────────────────────────────────
// Router
// ─────────────────────────────────────────────────────────────────────────────

pub fn router<S: Clone + Send + Sync + 'static>() -> Router<S> {
    if !crate::features::device_sync_enabled() {
        return Router::new();
    }

    Router::new()
        // Sanitized identity status & device management
        .route("/sync/identity/status", get(get_identity_status))
        .route("/sync/device/current", get(get_current_device))
        .route("/sync/devices", get(list_devices))
        .route("/sync/device/{device_id}", get(get_device_endpoint))
        .route("/sync/device/{device_id}", patch(update_device_endpoint))
        .route("/sync/device/{device_id}", delete(delete_device_endpoint))
        .route(
            "/sync/device/{device_id}/revoke",
            post(revoke_device_endpoint),
        )
        // Sync reset & device signing key
        .route("/sync/team/reset", post(reset_team_sync))
        .route(
            "/sync/team/reset-recoverable",
            post(reset_device_trust_recoverable),
        )
        .route(
            "/sync/team/reset-destructive",
            post(reset_device_trust_destructive),
        )
        .route(
            "/sync/team/reset-portfolio",
            post(reset_portfolio_sync_data),
        )
        .route("/sync/device/signing-key", post(bind_device_signing_key))
        // Scoped Rust-owned pairing sessions
        .route("/sync/pairing/start", post(start_pairing_session))
        .route("/sync/pairing/poll", post(poll_pairing_session))
        .route("/sync/pairing/cancel", post(cancel_pairing_session))
        .route("/sync/pairing/claim", post(claim_pairing_session))
        .route("/sync/pairing/poll-keys", post(poll_pairing_keys))
        // Composite pairing endpoints
        .route(
            "/sync/pairing/complete-with-transfer",
            post(complete_pairing_with_transfer),
        )
        // Restore operation (receiving device)
        .route("/sync/pairing/begin-restore", post(begin_pairing_restore))
        .route("/sync/restore", get(get_restore))
        .route("/sync/restore/start", post(start_restore))
        .route("/sync/restore/approve", post(approve_restore))
        .route("/sync/restore/retry", post(retry_restore))
        .route("/sync/restore/cancel", post(cancel_restore))
        .route_layer(axum::middleware::from_fn(crate::profiles::admit_connect))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::StatusCode;
    use axum::response::IntoResponse;

    #[test]
    fn pairing_error_maps_invalid_and_expired_codes_to_bad_request() {
        for raw in [
            "API error (400): PAIRING_INVALID_CODE: Invalid or already used pairing code",
            "API error (400): PAIRING_SESSION_EXPIRED: Pairing session expired",
        ] {
            let response = pairing_error(raw.to_string()).into_response();
            assert_eq!(
                response.status(),
                StatusCode::BAD_REQUEST,
                "expected 400 for {raw}"
            );
        }

        let unknown =
            pairing_error("API error (500): DB_ERROR: connection lost".to_string()).into_response();
        assert_eq!(unknown.status(), StatusCode::INTERNAL_SERVER_ERROR);
    }
}
