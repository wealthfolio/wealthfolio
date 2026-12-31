//! Commands for device sync and E2EE pairing.
//!
//! This module provides Tauri commands that wrap the shared device sync client,
//! handling token/device ID storage via the keyring.

use crate::profiles::ConnectAccess;
mod engine;
mod restore;
mod snapshot;

use log::{debug, info};
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use tauri::AppHandle;

use crate::context::ServiceContext;
use wealthfolio_core::secrets::SYNC_IDENTITY_KEY;
use wealthfolio_device_sync::engine::{RestoreApproval, RestoreOperation, StartRestore};
use wealthfolio_device_sync::pairing;
use wealthfolio_device_sync::{
    read_sync_identity_status, BindSigningKeyResponse, ClaimedPairingSession, Device,
    DeviceSyncClient, PolledPairingKeys, PolledPairingSession, ResetPortfolioSyncResponse,
    ResetTeamSyncResponse, StartedPairingSession, SuccessResponse, SyncIdentityStatus,
    UpdateDeviceRequest,
};

// Re-export public items consumed by lib.rs
pub use engine::{ensure_background_engine_started, ensure_background_engine_stopped};

/// Best-effort explicit lifecycle hook; backup failures never fail sync pairing.
pub(crate) async fn share_backup_access(context: &Arc<ServiceContext>) -> Result<(), String> {
    if !get_sync_identity_from_store(context).is_some_and(|i| sync_identity_can_run_background(&i))
    {
        return Ok(());
    }
    if let (Ok(url), Ok(token)) = (cloud_api_base_url(), get_access_token(context).await) {
        if let Ok(client) = wealthfolio_device_sync::backups::client::BackupClient::new(&url)
            .map(|client| client.with_secret_store(Arc::clone(&context.secret_store)))
        {
            let result = async {
                let policy = client.policy(&token).await?;
                let material = {
                    let _guard = context.sync_lifecycle.lock().await;
                    if !context.is_active()
                        || !get_sync_identity_from_store(context)
                            .is_some_and(|i| sync_identity_can_run_background(&i))
                    {
                        return Ok(());
                    }
                    wealthfolio_device_sync::backups::client::BackupClient::access_material(
                        context.secret_store.as_ref(),
                        &policy,
                    )?
                };
                let resolved = client.resolve_access(&token, material).await?;
                let gained_access = resolved.restores_local_access();
                let _guard = context.sync_lifecycle.lock().await;
                if context.is_active() {
                    resolved.apply(context.secret_store.as_ref())?;
                    if gained_access {
                        context.backup_scheduler.request_check();
                    }
                }
                Ok::<(), wealthfolio_device_sync::DeviceSyncError>(())
            }
            .await;
            if result.is_err() {
                if let Err(error) = result {
                    if wealthfolio_device_sync::backups::client::BackupClient::is_key_conflict(
                        &error,
                    ) {
                        return Err(error.to_string());
                    }
                }
                log::warn!("Backup access sharing unavailable; retry on a linked device");
            }
        }
    }
    Ok(())
}

// ─────────────────────────────────────────────────────────────────────────────
// Shared Constants & Helpers
// ─────────────────────────────────────────────────────────────────────────────

fn cloud_api_base_url() -> Result<String, String> {
    crate::services::cloud_api_base_url().ok_or_else(|| {
        "Cloud API base URL is unavailable. Device sync operations are disabled.".to_string()
    })
}

pub(super) async fn get_access_token(context: &Arc<ServiceContext>) -> Result<String, String> {
    context.connect_service().get_valid_access_token().await
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SyncIdentity {
    device_id: Option<String>,
    root_key: Option<String>,
    key_version: Option<i32>,
}

pub(crate) fn get_sync_identity_from_store(context: &ServiceContext) -> Option<SyncIdentity> {
    match context.secret_store.get_secret(SYNC_IDENTITY_KEY) {
        Ok(Some(json)) => match serde_json::from_str::<SyncIdentity>(&json) {
            Ok(identity) => {
                if let Some(ref device_id) = identity.device_id {
                    debug!(
                            "[DeviceSync] Loaded sync_identity (device_id={}, has_root_key={}, key_version={})",
                            device_id,
                            identity.root_key.is_some(),
                            identity.key_version.unwrap_or_default()
                        );
                } else {
                    debug!(
                            "[DeviceSync] sync_identity exists but deviceId is not set (has_root_key={}, key_version={})",
                            identity.root_key.is_some(),
                            identity.key_version.unwrap_or_default()
                        );
                }
                Some(identity)
            }
            Err(e) => {
                log::warn!("[DeviceSync] Failed to parse sync_identity: {}", e);
                None
            }
        },
        Ok(None) => {
            debug!("[DeviceSync] No sync_identity found in keyring");
            None
        }
        Err(e) => {
            log::warn!("[DeviceSync] Failed to read sync_identity: {}", e);
            None
        }
    }
}

pub(crate) fn sync_identity_can_run_background(identity: &SyncIdentity) -> bool {
    identity.device_id.is_some() && identity.root_key.is_some()
}

pub(super) fn get_device_id_from_store(context: &ServiceContext) -> Option<String> {
    get_sync_identity_from_store(context).and_then(|identity| identity.device_id)
}

pub(super) const SYNC_SOURCE_RESTORE_REQUIRED_CODE: &str = "SYNC_SOURCE_RESTORE_REQUIRED";

/// Pairing freshness gates kept in memory beside their SQLite copies.
#[derive(Default)]
pub struct SyncApprovals {
    min_snapshot: Mutex<HashMap<String, String>>,
}
impl SyncApprovals {
    pub(crate) fn clear(&self) -> Result<(), String> {
        self.min_snapshot
            .lock()
            .map_err(|_| "Sync approval state unavailable")?
            .clear();
        Ok(())
    }
}

pub(super) fn get_min_snapshot_created_at_from_store(
    context: &ServiceContext,
    device_id: &str,
) -> Option<String> {
    context
        .sync_approvals
        .min_snapshot
        .lock()
        .ok()
        .and_then(|map| map.get(device_id).cloned())
}

pub(super) fn clear_min_snapshot_created_at_from_store(context: &ServiceContext) {
    if let Ok(mut guard) = context.sync_approvals.min_snapshot.lock() {
        guard.clear();
    }
}

async fn persist_device_config_from_identity(
    context: &ServiceContext,
    identity: &SyncIdentity,
    trust_state: &str,
) {
    if let Some(device_id) = &identity.device_id {
        if let Err(err) = context
            .app_sync_repository()
            .upsert_device_config(
                device_id.clone(),
                identity.key_version,
                trust_state.to_string(),
            )
            .await
        {
            log::warn!("[DeviceSync] Failed to persist device config: {}", err);
        }
    }
}

fn create_client(context: &ServiceContext) -> Result<DeviceSyncClient, String> {
    Ok(DeviceSyncClient::new(&cloud_api_base_url()?)
        .with_secret_store(Arc::clone(&context.secret_store)))
}

// ─────────────────────────────────────────────────────────────────────────────
// Result types
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncEngineStatusResult {
    pub cursor: i64,
    pub last_push_at: Option<String>,
    pub last_pull_at: Option<String>,
    pub last_error: Option<String>,
    pub consecutive_failures: i32,
    pub next_retry_at: Option<String>,
    pub last_cycle_status: Option<String>,
    pub last_cycle_duration_ms: Option<i64>,
    pub background_running: bool,
    pub bootstrap_required: bool,
    pub busy: bool,
    pub last_successful_check_at: Option<String>,
    pub waiting_to_send: i64,
    pub unresolved_outgoing: i64,
    pub update_needed: bool,
    pub paused: bool,
    pub portfolio_sync_enabled: bool,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncUnresolvedActionResult {
    pub outgoing_retried: usize,
}

/// Strictly allowlisted, privacy-safe diagnostic report (zero tokens, URLs, or financial data).
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncDiagnosticReport {
    pub generated_at: String,
    pub app_version: String,
    pub os: String,
    pub sync_schema_version: i32,
    pub device_id_prefix: Option<String>,
    pub paused: bool,
    pub portfolio_sync_enabled: bool,
    pub busy: bool,
    pub background_running: bool,
    pub bootstrap_required: bool,
    pub cursor: i64,
    pub waiting_to_send: i64,
    pub unresolved_outgoing: i64,
    pub update_needed: bool,
    pub consecutive_failures: i32,
    pub last_cycle_status: Option<String>,
    pub last_successful_check_at: Option<String>,
    pub last_push_at: Option<String>,
    pub last_pull_at: Option<String>,
    pub next_retry_at: Option<String>,
    pub recent_cycles: Vec<wealthfolio_device_sync::engine::SyncCycleReportEntry>,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncPairingSourceStatusResult {
    pub status: String,
    pub message: String,
    pub local_cursor: i64,
    pub server_cursor: i64,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncCycleResult {
    pub status: String,
    pub lock_version: i64,
    pub pushed_count: usize,
    pub pulled_count: usize,
    pub cursor: i64,
    pub needs_bootstrap: bool,
    pub bootstrap_snapshot_id: Option<String>,
    pub bootstrap_snapshot_seq: Option<i64>,
    pub dead_letter_count: usize,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncBackgroundEngineResult {
    pub status: String,
    pub message: String,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncSnapshotUploadResult {
    pub status: String,
    pub snapshot_id: Option<String>,
    pub oplog_seq: Option<i64>,
    pub message: String,
}

// ─────────────────────────────────────────────────────────────────────────────
// Shared utility functions
// ─────────────────────────────────────────────────────────────────────────────

fn sha256_checksum(bytes: &[u8]) -> String {
    wealthfolio_device_sync::crypto::sha256_checksum(bytes)
}

fn encrypt_sync_payload(
    plaintext_payload: &str,
    identity: &SyncIdentity,
    payload_key_version: i32,
) -> Result<String, String> {
    let root_key = identity
        .root_key
        .as_deref()
        .ok_or_else(|| "Sync root key is not configured".to_string())?;
    wealthfolio_device_sync::event_envelope::encrypt_event_payload_v1(
        root_key,
        payload_key_version,
        plaintext_payload,
    )
}

// ─────────────────────────────────────────────────────────────────────────────
// Device Management
// ─────────────────────────────────────────────────────────────────────────────

#[tauri::command(rename_all = "camelCase")]
pub async fn get_device(device_id: Option<String>, state: ConnectAccess) -> Result<Device, String> {
    let context = state.context()?;
    let token = get_access_token(&context).await?;
    let device_id = device_id
        .or_else(|| get_device_id_from_store(&context))
        .ok_or_else(|| "No device ID configured".to_string())?;

    create_client(&context)?
        .get_device(&token, &device_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn list_devices(
    scope: Option<String>,
    state: ConnectAccess,
) -> Result<Vec<Device>, String> {
    let context = state.context()?;
    info!("[DeviceSync] Listing devices (scope: {:?})...", scope);

    let token = get_access_token(&context).await?;

    let devices = create_client(&context)?
        .list_devices(&token, scope.as_deref())
        .await
        .map_err(|e| e.to_string())?;

    info!("[DeviceSync] Found {} devices", devices.len());
    Ok(devices)
}

#[tauri::command(rename_all = "camelCase")]
pub async fn update_device(
    device_id: String,
    display_name: Option<String>,
    state: ConnectAccess,
) -> Result<SuccessResponse, String> {
    let context = state.context()?;
    info!(
        "[DeviceSync] Updating device {}: name={:?}",
        device_id, display_name
    );

    let token = get_access_token(&context).await?;

    create_client(&context)?
        .update_device(
            &token,
            &device_id,
            UpdateDeviceRequest {
                display_name,
                metadata: None,
            },
        )
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "camelCase")]
pub async fn delete_device(
    device_id: String,
    state: ConnectAccess,
) -> Result<SuccessResponse, String> {
    let context = state.context()?;
    info!("[DeviceSync] Deleting device: {}", device_id);

    let token = get_access_token(&context).await?;

    create_client(&context)?
        .delete_device(&token, &device_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "camelCase")]
pub async fn revoke_device(
    device_id: String,
    state: ConnectAccess,
) -> Result<SuccessResponse, String> {
    let context = state.context()?;
    info!("[DeviceSync] Revoking device: {}", device_id);

    let token = get_access_token(&context).await?;

    create_client(&context)?
        .revoke_device(&token, &device_id)
        .await
        .map_err(|e| e.to_string())
}

// ─────────────────────────────────────────────────────────────────────────────
// Sanitized Identity Status & Sync Reset
// ─────────────────────────────────────────────────────────────────────────────

// Reads the keyring off the UI thread (`async`) and returns strictly non-secret metadata.
#[tauri::command]
pub async fn device_sync_identity_status(
    state: ConnectAccess,
) -> Result<SyncIdentityStatus, String> {
    read_sync_identity_status(state.secret_store.as_ref())
}

#[tauri::command]
pub async fn reset_team_sync(
    reason: Option<String>,
    state: ConnectAccess,
) -> Result<ResetTeamSyncResponse, String> {
    let context = state.context()?;
    info!("[DeviceSync] Resetting team sync...");

    let expected_enrollment =
        wealthfolio_device_sync::read_enrollment_binding(context.secret_store.as_ref()).await?;
    let token = get_access_token(&context).await?;

    let result = create_client(&context)?
        .reset_team_sync(&token, reason.as_deref())
        .await
        .map_err(|e| e.to_string())?;

    crate::commands::device_enroll_service::clear_local_sync_state(
        &context,
        wealthfolio_device_sync::EnrollmentClearGuard::IfMatches(expected_enrollment.as_ref()),
    )
    .await?;

    Ok(result)
}

/// Shared local sync cleanup after a recoverable device trust reset promotes a new
/// key epoch (either directly or via crash-recovery reconciliation). Preserves
/// `portfolio_sync_enabled` consent and leaves initial bootstrap pending.
pub(crate) async fn finalize_recoverable_trust_reset_local_state(
    context: &ServiceContext,
    new_key_version: i32,
) -> Result<(), String> {
    context.device_sync_runtime().clear_restore().await;
    context
        .device_sync_runtime()
        .ensure_background_stopped()
        .await;
    clear_min_snapshot_created_at_from_store(context);
    context
        .app_sync_repository()
        .clear_all_min_snapshot_created_at()
        .await
        .map_err(|e| e.to_string())?;
    let status = read_sync_identity_status(context.secret_store.as_ref())?;
    let device_id = status.device_id.ok_or_else(|| {
        "Missing enrolled device ID while finalizing recoverable trust reset".to_string()
    })?;
    context
        .app_sync_repository()
        .reset_local_sync_session_for_trusted_epoch(device_id, new_key_version)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Crash-safe staged recoverable device trust reset: rotates personal root key &
/// Ed25519 signing key while keeping broker connections intact.
#[tauri::command]
pub async fn reset_device_trust_recoverable(
    reason: Option<String>,
    state: ConnectAccess,
) -> Result<wealthfolio_connect::DeviceTrustResetResponse, String> {
    let context = state.context()?;
    info!("[DeviceSync] Running staged recoverable device trust reset...");

    let client = context.connect_service().get_api_client().await?;
    let (_profile_id, user_id) = context
        .connect_service()
        .require_verified_internal_user_id()
        .await?;

    let result = wealthfolio_connect::broker::v2_service::reset_device_trust_recoverable(
        &client,
        context.secret_store.as_ref(),
        &user_id,
        reason.as_deref(),
    )
    .await
    .map_err(control_error)?;

    // Cloud wiped the portfolio stream and bumped key_version; reset local sync cursor
    // while preserving portfolio_sync_enabled consent and keeping bootstrap pending.
    finalize_recoverable_trust_reset_local_state(&context, result.key_version).await?;

    Ok(result)
}

/// Destructive device trust reset bound to the confirmed Vault v2 identity snapshot.
/// Works when all trusted devices are lost; clears local sync state after Cloud accepts.
#[tauri::command]
pub async fn reset_device_trust_destructive(
    expected_vault_id: String,
    expected_root_epoch: i32,
    expected_vault_revision: i32,
    reason: Option<String>,
    operation_id: Option<String>,
    state: ConnectAccess,
) -> Result<wealthfolio_connect::DeviceTrustResetResponse, String> {
    let context = state.context()?;
    info!("[DeviceSync] Running destructive device trust reset...");

    let expected_enrollment =
        wealthfolio_device_sync::read_enrollment_binding(context.secret_store.as_ref()).await?;
    let client = context.connect_service().get_api_client().await?;

    let result = wealthfolio_connect::broker::v2_service::reset_device_trust_destructive(
        &client,
        reason.as_deref(),
        &expected_vault_id,
        expected_root_epoch,
        expected_vault_revision,
        operation_id,
    )
    .await
    .map_err(control_error)?;

    crate::commands::device_enroll_service::clear_local_sync_state(
        &context,
        wealthfolio_device_sync::EnrollmentClearGuard::IfMatches(expected_enrollment.as_ref()),
    )
    .await?;

    Ok(result)
}

/// Normalize reviewed control error codes so the Tauri adapter preserves typed
/// `BackendError` classifications without leaking diagnostic suffixes.
fn control_error(message: String) -> String {
    wealthfolio_core::errors::PublicError::from_control_message(&message)
        .map_or(message, |public| public.error_code)
}

/// Reset synced portfolio stream data while preserving device trust, Ed25519 signing keys,
/// personal E2EE root key, and cloud backup envelopes.
#[tauri::command]
pub async fn reset_portfolio_sync_data(
    state: ConnectAccess,
) -> Result<ResetPortfolioSyncResponse, String> {
    let context = state.context()?;
    info!("[DeviceSync] Resetting synced portfolio stream data (preserving device trust)...");

    let expected_enrollment =
        wealthfolio_device_sync::read_enrollment_binding(context.secret_store.as_ref()).await?;
    let status = read_sync_identity_status(context.secret_store.as_ref())?;
    let device_id = status
        .device_id
        .clone()
        .filter(|_| status.has_root_key)
        .ok_or_else(|| {
            "Device must complete sync setup before resetting portfolio data".to_string()
        })?;
    let runtime = context.device_sync_runtime();
    let sync_repo = context.app_sync_repository();
    let engine_status = sync_repo.get_engine_status().map_err(|e| e.to_string())?;
    let needs_bootstrap = sync_repo
        .needs_bootstrap(&device_id)
        .map_err(|e| e.to_string())?
        || matches!(
            engine_status.last_cycle_status.as_deref(),
            Some("stale_cursor" | "wait_snapshot" | "generation_mismatch")
        );
    let has_unfinished_restore = runtime
        .restore_operation()?
        .is_some_and(|op| op.phase != wealthfolio_device_sync::engine::RestorePhase::Ready);
    if needs_bootstrap || has_unfinished_restore {
        return Err(
            "SYNC_SOURCE_RESTORE_REQUIRED: Finish restoring this device before resetting the shared sync stream."
                .to_string(),
        );
    }
    let token = get_access_token(&context).await?;

    let result = create_client(&context)?
        .reset_portfolio_sync_data(&token, &device_id)
        .await
        .map_err(|e| control_error(e.to_string()))?;

    let _cycle_guard = runtime.lock_cycle_for_snapshot().await;
    let current_enrollment =
        wealthfolio_device_sync::read_enrollment_binding(context.secret_store.as_ref()).await?;
    if current_enrollment == expected_enrollment {
        runtime.clear_restore().await;
        clear_min_snapshot_created_at_from_store(&context);
        context
            .app_sync_repository()
            .clear_all_min_snapshot_created_at()
            .await
            .map_err(|e| format!("Failed clearing local snapshot freshness gates: {}", e))?;
        context
            .app_sync_repository()
            .reset_and_mark_bootstrap_complete_with_generation(
                device_id,
                status.key_version,
                Some(result.portfolio_generation),
            )
            .await
            .map_err(|e| format!("Failed resetting local portfolio sync state: {}", e))?;
        runtime.notify_sync_work_available();
    }

    Ok(result)
}

/// Bind an Ed25519 device signing key to an already-trusted legacy device.
#[tauri::command]
pub async fn bind_device_signing_key(
    state: ConnectAccess,
) -> Result<BindSigningKeyResponse, String> {
    let context = state.context()?;
    let token = get_access_token(&context).await?;
    context
        .device_enroll_service()
        .bind_legacy_device_signing_key(&token)
        .await
        .map_err(|e| control_error(format!("{}: {}", e.code, e.message)))
}

// ─────────────────────────────────────────────────────────────────────────────
// Engine Status & Tauri Command Wrappers
// ─────────────────────────────────────────────────────────────────────────────

pub async fn sync_engine_status(state: ConnectAccess) -> Result<SyncEngineStatusResult, String> {
    let context = state.context()?;
    let sync_repo = context.app_sync_repository();
    let status = sync_repo.get_engine_status().map_err(|e| e.to_string())?;
    let bootstrap_required = match get_device_id_from_store(&context) {
        Some(device_id) => sync_repo
            .needs_bootstrap(&device_id)
            .map_err(|e| e.to_string())?,
        None => true,
    };
    let runtime = context.device_sync_runtime();
    let background_running = runtime.is_background_running().await;
    let busy = runtime.is_busy();

    Ok(SyncEngineStatusResult {
        cursor: status.cursor,
        last_push_at: status.last_push_at,
        last_pull_at: status.last_pull_at,
        last_error: status.last_error,
        consecutive_failures: status.consecutive_failures,
        next_retry_at: status.next_retry_at,
        last_cycle_status: status.last_cycle_status,
        last_cycle_duration_ms: status.last_cycle_duration_ms,
        background_running,
        bootstrap_required,
        busy,
        last_successful_check_at: status.last_successful_check_at,
        waiting_to_send: status.waiting_to_send,
        unresolved_outgoing: status.unresolved_outgoing,
        update_needed: status.update_needed,
        paused: status.paused,
        portfolio_sync_enabled: status.portfolio_sync_enabled,
    })
}

pub async fn sync_trigger_cycle(state: ConnectAccess) -> Result<SyncCycleResult, String> {
    let context = state.context()?;
    engine::run_sync_cycle(Arc::clone(&context), false).await
}

#[tauri::command]
pub async fn device_sync_set_paused(
    state: ConnectAccess,
    paused: bool,
) -> Result<SyncEngineStatusResult, String> {
    let context = state.context()?;
    context
        .app_sync_repository()
        .set_sync_paused(paused)
        .await
        .map_err(|e| e.to_string())?;
    if paused {
        ensure_background_engine_stopped(Arc::clone(&context)).await?;
    } else if context
        .app_sync_repository()
        .is_portfolio_sync_enabled()
        .unwrap_or(false)
    {
        let _ = ensure_background_engine_started(Arc::clone(&context)).await;
        context.device_sync_runtime().notify_sync_work_available();
    }
    sync_engine_status(state).await
}

#[tauri::command]
pub async fn device_sync_set_portfolio_sync_enabled(
    state: ConnectAccess,
    enabled: bool,
) -> Result<SyncEngineStatusResult, String> {
    let context = state.context()?;
    context
        .app_sync_repository()
        .set_portfolio_sync_enabled(enabled)
        .await
        .map_err(|e| e.to_string())?;
    if !enabled {
        context
            .device_sync_runtime()
            .stop_replication_and_drain()
            .await;
    } else if !context
        .app_sync_repository()
        .is_sync_paused()
        .unwrap_or(false)
    {
        let _ = ensure_background_engine_started(Arc::clone(&context)).await;
        context.device_sync_runtime().notify_sync_work_available();
    }
    sync_engine_status(state).await
}

#[tauri::command]
pub async fn device_sync_retry_unresolved(
    state: ConnectAccess,
) -> Result<SyncUnresolvedActionResult, String> {
    let context = state.context()?;
    let sync_repo = context.app_sync_repository();
    let outgoing_retried = sync_repo
        .retry_unresolved_outgoing()
        .await
        .map_err(|e| e.to_string())?;
    if !sync_repo.is_sync_paused().unwrap_or(false) {
        context.device_sync_runtime().notify_sync_work_available();
    }
    Ok(SyncUnresolvedActionResult { outgoing_retried })
}

#[tauri::command]
pub async fn device_sync_dismiss_unresolved(state: ConnectAccess) -> Result<usize, String> {
    let context = state.context()?;
    context
        .app_sync_repository()
        .dismiss_unresolved()
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn device_sync_get_report(state: ConnectAccess) -> Result<SyncDiagnosticReport, String> {
    let context = state.context()?;
    let status = sync_engine_status(state).await?;
    let device_id_prefix =
        get_device_id_from_store(&context).map(|id| id.chars().take(8).collect::<String>());
    let recent_cycles = context.device_sync_runtime().recent_cycle_history();
    Ok(SyncDiagnosticReport {
        generated_at: chrono::Utc::now().to_rfc3339(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        os: std::env::consts::OS.to_string(),
        sync_schema_version: wealthfolio_core::sync::SNAPSHOT_SCHEMA_VERSION,
        device_id_prefix,
        paused: status.paused,
        portfolio_sync_enabled: status.portfolio_sync_enabled,
        busy: status.busy,
        background_running: status.background_running,
        bootstrap_required: status.bootstrap_required,
        cursor: status.cursor,
        waiting_to_send: status.waiting_to_send,
        unresolved_outgoing: status.unresolved_outgoing,
        update_needed: status.update_needed,
        consecutive_failures: status.consecutive_failures,
        last_cycle_status: status.last_cycle_status,
        last_successful_check_at: status.last_successful_check_at,
        last_push_at: status.last_push_at,
        last_pull_at: status.last_pull_at,
        next_retry_at: status.next_retry_at,
        recent_cycles,
    })
}

#[tauri::command]
pub async fn device_sync_start_background_engine(
    state: ConnectAccess,
) -> Result<SyncBackgroundEngineResult, String> {
    let context = state.context()?;
    ensure_background_engine_started(Arc::clone(&context)).await?;
    let background_running = context.device_sync_runtime().is_background_running().await;
    Ok(SyncBackgroundEngineResult {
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
    })
}

#[tauri::command]
pub async fn device_sync_stop_background_engine(
    state: ConnectAccess,
) -> Result<SyncBackgroundEngineResult, String> {
    let context = state.context()?;
    ensure_background_engine_stopped(Arc::clone(&context)).await?;
    Ok(SyncBackgroundEngineResult {
        status: "stopped".to_string(),
        message: "Device sync background engine stopped".to_string(),
    })
}

#[tauri::command]
pub async fn device_sync_generate_snapshot_now(
    handle: AppHandle,
    state: ConnectAccess,
) -> Result<SyncSnapshotUploadResult, String> {
    let context = state.context()?;
    snapshot::generate_snapshot_now_internal(Some(&handle), Arc::clone(&context)).await
}

#[tauri::command]
pub async fn device_sync_cancel_snapshot_upload(
    state: ConnectAccess,
) -> Result<SyncBackgroundEngineResult, String> {
    let context = state.context()?;
    context
        .device_sync_runtime()
        .snapshot_upload_cancelled
        .store(true, Ordering::Relaxed);
    Ok(SyncBackgroundEngineResult {
        status: "cancel_requested".to_string(),
        message: "Snapshot upload cancellation requested".to_string(),
    })
}

#[tauri::command]
pub async fn device_sync_engine_status(
    state: ConnectAccess,
) -> Result<SyncEngineStatusResult, String> {
    sync_engine_status(state).await
}

#[tauri::command]
pub async fn device_sync_pairing_source_status(
    state: ConnectAccess,
) -> Result<SyncPairingSourceStatusResult, String> {
    let context = state.context()?;
    snapshot::get_pairing_source_status_internal(Arc::clone(&context)).await
}

#[tauri::command]
pub async fn device_sync_trigger_cycle(state: ConnectAccess) -> Result<SyncCycleResult, String> {
    sync_trigger_cycle(state).await
}

// ─────────────────────────────────────────────────────────────────────────────
// Pairing — Scoped Rust-Owned Sessions (Issuer & Claimer)
// ─────────────────────────────────────────────────────────────────────────────

#[tauri::command(rename_all = "camelCase")]
pub async fn start_pairing_session(state: ConnectAccess) -> Result<StartedPairingSession, String> {
    let context = state.context()?;
    let client = create_client(&context)?;
    let runtime = context.device_sync_runtime();
    pairing::start_issuer_session(&runtime, context.secret_store.as_ref(), &client, || async {
        get_access_token(&context).await
    })
    .await
    .map_err(control_error)
}

#[tauri::command(rename_all = "camelCase")]
pub async fn poll_pairing_session(
    handle_id: String,
    state: ConnectAccess,
) -> Result<PolledPairingSession, String> {
    let context = state.context()?;
    let token = get_access_token(&context).await?;
    let client = create_client(&context)?;
    let runtime = context.device_sync_runtime();
    pairing::poll_issuer_session(&runtime, &client, &token, &handle_id)
        .await
        .map_err(control_error)
}

#[tauri::command(rename_all = "camelCase")]
pub async fn cancel_pairing_session(
    handle_id: String,
    state: ConnectAccess,
) -> Result<SuccessResponse, String> {
    let context = state.context()?;
    let client = create_client(&context)?;
    let runtime = context.device_sync_runtime();
    pairing::cancel_pairing_session(
        &runtime,
        &client,
        || async { get_access_token(&context).await },
        &handle_id,
    )
    .await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn claim_pairing_session(
    code: String,
    state: ConnectAccess,
) -> Result<ClaimedPairingSession, String> {
    let context = state.context()?;
    let client = create_client(&context)?;
    let runtime = context.device_sync_runtime();
    pairing::claim_pairing_session(
        &runtime,
        context.secret_store.as_ref(),
        &client,
        || async { get_access_token(&context).await },
        code,
    )
    .await
    .map_err(control_error)
}

#[tauri::command(rename_all = "camelCase")]
pub async fn poll_pairing_keys(
    handle_id: String,
    state: ConnectAccess,
) -> Result<PolledPairingKeys, String> {
    let context = state.context()?;
    let token = get_access_token(&context).await?;
    let client = create_client(&context)?;
    let runtime = context.device_sync_runtime();
    pairing::poll_claimer_keys(&runtime, &client, &token, &handle_id).await
}

/// Issuer: Approve Pairing v2 → share backup envelope → transfer personal root key.
/// Pairing is trust-first and never uploads a portfolio snapshot.
#[tauri::command(rename_all = "camelCase")]
pub async fn complete_pairing_with_transfer(
    handle_id: String,
    _handle: AppHandle,
    state: ConnectAccess,
) -> Result<serde_json::Value, String> {
    let context = state.context()?;
    info!("[DeviceSync] complete_pairing_with_transfer: starting trust-only key transfer");
    let runtime = context.device_sync_runtime();
    let _in_flight = runtime.begin_pairing_in_flight(&handle_id, true)?;

    let token = get_access_token(&context).await?;
    let client = create_client(&context)?;

    // 1. Approve pairing (idempotent on retry; detects lost-response completion).
    let approved = pairing::approve_issuer_pairing(&runtime, &client, &token, &handle_id)
        .await
        .map_err(control_error)?;
    if !approved.already_completed {
        let _ = share_backup_access(&context).await;

        // 2. Key-only transfer phase.
        info!("[DeviceSync] complete_pairing_with_transfer: completing Pairing v2 key transfer");
        pairing::prepare_and_send_issuer_key_bundle(
            &runtime,
            context.secret_store.as_ref(),
            &client,
            || async {
                get_access_token(&context)
                    .await
                    .map_err(wealthfolio_device_sync::DeviceSyncError::Auth)
            },
            &handle_id,
        )
        .await
        .map_err(control_error)?;
    }

    // 3. Ensure background engine is running if Device Sync is enabled & bootstrapped here.
    let engine_context = Arc::clone(&context);
    tauri::async_runtime::spawn(async move {
        if let Err(err) = ensure_background_engine_started(engine_context).await {
            log::warn!("[DeviceSync] Post-pairing engine start failed: {}", err);
        }
    });

    Ok(serde_json::json!({ "success": true }))
}

// ─────────────────────────────────────────────────────────────────────────────
// Restore Operation
// ─────────────────────────────────────────────────────────────────────────────

#[tauri::command(rename_all = "camelCase")]
pub async fn device_sync_start_restore(
    new_attempt: bool,
    handle: AppHandle,
    state: ConnectAccess,
) -> Result<Option<RestoreOperation>, String> {
    let context = state.context()?;
    if !context
        .app_sync_repository()
        .is_portfolio_sync_enabled()
        .unwrap_or(false)
    {
        return Ok(None);
    }
    let ports = restore::restore_ports(&context, handle, &state);
    context
        .device_sync_runtime()
        .start_restore(
            ports,
            if new_attempt {
                StartRestore::NewAttempt
            } else {
                StartRestore::Recurring
            },
        )
        .await
}

/// Read-only: polling never starts or advances restoration.
#[tauri::command]
pub async fn device_sync_get_restore(
    state: ConnectAccess,
) -> Result<Option<RestoreOperation>, String> {
    state.context()?.device_sync_runtime().restore_operation()
}

#[tauri::command(rename_all = "camelCase")]
pub async fn device_sync_approve_restore(
    operation_id: String,
    approval: RestoreApproval,
    expected_revision: Option<u64>,
    handle: AppHandle,
    state: ConnectAccess,
) -> Result<RestoreOperation, String> {
    let context = state.context()?;
    let ports = restore::restore_ports(&context, handle, &state);
    context
        .device_sync_runtime()
        .approve_restore(ports, &operation_id, approval, expected_revision)
}

#[tauri::command(rename_all = "camelCase")]
pub async fn device_sync_retry_restore(
    operation_id: String,
    handle: AppHandle,
    state: ConnectAccess,
) -> Result<RestoreOperation, String> {
    let context = state.context()?;
    let ports = restore::restore_ports(&context, handle, &state);
    context
        .device_sync_runtime()
        .retry_restore(ports, &operation_id)
        .await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn device_sync_cancel_restore(
    operation_id: String,
    handle: AppHandle,
    state: ConnectAccess,
) -> Result<RestoreOperation, String> {
    let context = state.context()?;
    let ports = restore::restore_ports(&context, handle, &state);
    context
        .device_sync_runtime()
        .cancel_restore(&*ports, &operation_id)
}

/// Receiving device: persist decrypted credentials, confirm pairing, and hand restoration to the restore owner
/// (or finish immediately without touching local data for trust-only pairing).
#[tauri::command(rename_all = "camelCase")]
pub async fn device_sync_begin_pairing_restore(
    handle_id: String,
    handle: AppHandle,
    state: ConnectAccess,
) -> Result<Option<RestoreOperation>, String> {
    restore::begin_pairing_restore(handle_id, handle, state).await
}

#[cfg(test)]
mod tests {
    use wealthfolio_device_sync::pairing::is_pairing_already_approved_error;

    #[test]
    fn pairing_already_approved_error_is_detected() {
        let err = wealthfolio_device_sync::DeviceSyncError::api_structured(
            409,
            "PAIRING_ALREADY_APPROVED",
            "Pairing already approved",
            None,
        );

        assert!(is_pairing_already_approved_error(&err));
    }

    #[test]
    fn pairing_invalid_approval_error_is_not_detected_as_idempotent() {
        let err = wealthfolio_device_sync::DeviceSyncError::api_structured(
            400,
            "PAIRING_INVALID_STATE",
            "Pairing cannot be approved from this state",
            None,
        );

        assert!(!is_pairing_already_approved_error(&err));
    }
}
