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
use wealthfolio_device_sync::engine::{RestoreOperation, StartRestore};
use wealthfolio_device_sync::pairing;
use wealthfolio_device_sync::{
    read_sync_identity_status, ClaimedPairingSession, Device, DeviceSyncClient, PolledPairingKeys,
    PolledPairingSession, ResetTeamSyncResponse, StartedPairingSession, SuccessResponse,
    SyncIdentityStatus, UpdateDeviceRequest,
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

/// Create a device sync client.
fn create_client() -> DeviceSyncClient {
    DeviceSyncClient::new(&cloud_api_base_url())
}

/// Preserve reviewed pairing control codes (`SYNC_PAIRING_SESSION_*`, `SYNC_IDENTITY_CHANGED`)
/// as 400 BadRequest `PublicError` responses while keeping all other diagnostics internal.
fn pairing_error(message: String) -> ApiError {
    if wealthfolio_core::errors::PublicError::from_control_message(&message).is_some() {
        ApiError::BadRequest(message)
    } else {
        ApiError::Internal(message)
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
    pub backup: bool,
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

    let device = create_client()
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

    let device = create_client()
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

    let devices = create_client()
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

    let result = create_client()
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

    let result = create_client()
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

    let result = create_client()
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

    let result = create_client()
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

// ─────────────────────────────────────────────────────────────────────────────
// Pairing — Scoped Rust-Owned Sessions (Issuer & Claimer)
// ─────────────────────────────────────────────────────────────────────────────

async fn start_pairing_session(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<StartedPairingSession>> {
    let client = create_client();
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
    let client = create_client();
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
    let client = create_client();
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
    let client = create_client();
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
    let client = create_client();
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
    let result = device_sync_engine::approve_restore(state, &body.operation_id, body.backup)
        .map_err(ApiError::BadRequest)?;
    Ok(Json(result))
}

async fn retry_restore(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<RestoreOperationBody>,
) -> ApiResult<Json<RestoreOperation>> {
    let result = device_sync_engine::retry_restore(state, &body.operation_id)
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
) -> ApiResult<Json<RestoreOperation>> {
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
        // Sync reset
        .route("/sync/team/reset", post(reset_team_sync))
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
