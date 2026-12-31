//! Shared brokerage Vault v2 orchestration for desktop (Tauri) and web (Axum).
//!
//! Keeps Tauri commands and Axum handlers thin while enforcing all security invariants:
//! - Reconciles any crash-interrupted staged recoverable trust reset against
//!   `GET /api/v1/brokerage/status` before inspecting readiness or making signed calls.
//! - Performs silent in-place v1 → v2 upgrade when the device is trusted and
//!   `recent_auth_valid == true` (never loops when auth is expired).
//! - Fails closed once Vault v2 is active or `vault_v2_required == true` (never falls
//!   back to unsigned legacy `GET /api/v1/sync/brokerage/*`).
//! - Never returns unlock keys or private signing seeds across IPC/HTTP boundaries.

use async_trait::async_trait;
use log::{debug, info, warn};
use wealthfolio_core::errors::{Error, Result};
use wealthfolio_core::secrets::SecretStore;
use wealthfolio_device_sync::trust_reset::{
    clear_staged_trust_reset, promote_staged_trust_reset, reconcile_staged_trust_reset,
    stage_recoverable_trust_reset, StagedResetReconciliation,
};

use super::auth::BrokerUnlockContext;
use super::models::{
    BrokerAccount, BrokerBrokerage, BrokerConnection, BrokerHoldingsResponse,
    PaginatedUniversalActivity,
};
use super::readiness::{
    classify_broker_error_code, evaluate_broker_readiness, readiness_from_error,
    should_use_signed_broker_api, BrokerConnectIn, BrokerDeletionStatus, BrokerReadiness,
    BrokerReadinessResponse, CreateBrokerPortalRequest, CreateBrokerPortalResponse,
    DeviceTrustResetResponse, EmergencyDisconnectResponse, LocalDeviceTrustSnapshot,
    RemoveBrokerConnectionResponse, UpdateAccountPreferencesResponse, UpgradeVaultResponse,
};
use super::traits::{BrokerAccountContext, BrokerApiClient, BrokerTrackingMode};
use super::ui_state::broker_ui_state;
use crate::client::{ConnectApiClient, SignedBrokerApiClient};

/// Transport chosen by [`resolve_broker_api_transport`].
///
/// - `Legacy`: ONLY selected when Cloud says brokerages are managed on the website.
/// - `Signed`: ALWAYS used for Vault v2 and never falls back to `Legacy`.
#[derive(Debug, Clone)]
pub enum BrokerClientTransport {
    Legacy(ConnectApiClient),
    Signed(Box<SignedBrokerApiClient>),
}

impl BrokerClientTransport {
    pub fn is_signed(&self) -> bool {
        matches!(self, Self::Signed(_))
    }
}

#[async_trait]
impl BrokerApiClient for BrokerClientTransport {
    async fn list_connections(&self) -> Result<Vec<BrokerConnection>> {
        match self {
            Self::Legacy(c) => c.list_connections().await,
            Self::Signed(c) => c.list_connections().await,
        }
    }

    async fn list_accounts(
        &self,
        authorization_ids: Option<Vec<String>>,
    ) -> Result<Vec<BrokerAccount>> {
        match self {
            Self::Legacy(c) => c.list_accounts(authorization_ids).await,
            Self::Signed(c) => c.list_accounts(authorization_ids).await,
        }
    }

    async fn list_brokerages(&self) -> Result<Vec<BrokerBrokerage>> {
        match self {
            Self::Legacy(c) => c.list_brokerages().await,
            Self::Signed(c) => c.list_brokerages().await,
        }
    }

    async fn get_account_activities(
        &self,
        account_id: &str,
        tracking_mode: BrokerTrackingMode,
        account_context: &BrokerAccountContext,
        start_date: Option<&str>,
        end_date: Option<&str>,
        offset: Option<i64>,
        limit: Option<i64>,
    ) -> Result<PaginatedUniversalActivity> {
        match self {
            Self::Legacy(c) => {
                c.get_account_activities(
                    account_id,
                    tracking_mode,
                    account_context,
                    start_date,
                    end_date,
                    offset,
                    limit,
                )
                .await
            }
            Self::Signed(c) => {
                c.get_account_activities(
                    account_id,
                    tracking_mode,
                    account_context,
                    start_date,
                    end_date,
                    offset,
                    limit,
                )
                .await
            }
        }
    }

    async fn get_account_holdings(
        &self,
        account_id: &str,
        tracking_mode: BrokerTrackingMode,
    ) -> Result<BrokerHoldingsResponse> {
        match self {
            Self::Legacy(c) => c.get_account_holdings(account_id, tracking_mode).await,
            Self::Signed(c) => c.get_account_holdings(account_id, tracking_mode).await,
        }
    }

    async fn disable_account_sync(&self, account_id: &str, authorization_id: &str) -> Result<()> {
        match self {
            Self::Legacy(_) => Err(Error::Validation(
                wealthfolio_core::errors::ValidationError::InvalidInput(
                    "Skipping broker accounts requires device-authorized brokerage management"
                        .to_string(),
                ),
            )),
            Self::Signed(c) => c.disable_account_sync(account_id, authorization_id).await,
        }
    }
}

/// Reconcile any interrupted staged recoverable trust reset against Cloud's status,
/// evaluate `BrokerReadiness`, and optionally perform silent in-place v1 → v2 upgrade
/// when `allow_silent_upgrade` is true and `recent_auth_valid` is true.
pub async fn resolve_broker_readiness(
    client: &ConnectApiClient,
    store: &dyn SecretStore,
    internal_user_id: Option<&str>,
    profile_id: Option<uuid::Uuid>,
    allow_silent_upgrade: bool,
) -> BrokerReadinessResponse {
    let mut local = match LocalDeviceTrustSnapshot::read_from_store(store) {
        Ok(snapshot) => snapshot,
        Err(err) => {
            let readiness = BrokerReadiness::ProviderFailure {
                code: err,
                retryable: false,
            };
            return BrokerReadinessResponse {
                ui_state: broker_ui_state(&readiness, None),
                readiness,
                status: None,
                has_local_device_trust: false,
                has_staged_trust_reset: false,
                silent_upgrade_completed: false,
                promoted_reset_epoch: None,
            };
        }
    };

    let mut status = match client.get_broker_status(local.device_id.as_deref()).await {
        Ok(status) => status,
        Err(err) => {
            let readiness = readiness_from_error(&err.to_string());
            return BrokerReadinessResponse {
                ui_state: broker_ui_state(&readiness, None),
                readiness,
                status: None,
                has_local_device_trust: local.has_complete_local_trust(),
                has_staged_trust_reset: local.has_staged_trust_reset,
                silent_upgrade_completed: false,
                promoted_reset_epoch: None,
            };
        }
    };

    let mut promoted_reset_epoch = None;

    // Reconcile any interrupted staged recoverable trust reset before computing readiness.
    if local.has_staged_trust_reset {
        let server_sig_key_id = status
            .device
            .as_ref()
            .and_then(|d| d.signing_key_id.as_deref());
        match reconcile_staged_trust_reset(store, status.current_root_epoch, server_sig_key_id) {
            Ok(StagedResetReconciliation::Promoted { new_epoch, .. }) => {
                info!(
                    "[BrokerV2] Reconciled and promoted staged recoverable trust reset to epoch {}",
                    new_epoch
                );
                promoted_reset_epoch = Some(new_epoch);
                if let Ok(refreshed) = LocalDeviceTrustSnapshot::read_from_store(store) {
                    local = refreshed;
                }
            }
            Ok(StagedResetReconciliation::NotCommittedCanRetry { .. }) => {
                debug!("[BrokerV2] Staged recoverable trust reset not committed remotely");
            }
            Ok(StagedResetReconciliation::ConflictDiscarded { server_epoch }) => {
                warn!(
                    "[BrokerV2] Discarded stale staged recoverable trust reset (server epoch {})",
                    server_epoch
                );
                if let Ok(refreshed) = LocalDeviceTrustSnapshot::read_from_store(store) {
                    local = refreshed;
                }
            }
            Ok(StagedResetReconciliation::NoStagedReset) => {}
            Err(err) => {
                warn!("[BrokerV2] Failed to reconcile staged trust reset: {}", err);
            }
        }
    }

    let mut readiness = evaluate_broker_readiness(&status, &local);
    let mut silent_upgrade_completed = false;

    if allow_silent_upgrade && matches!(readiness, BrokerReadiness::UpgradeAvailable { .. }) {
        if let Some(uid) = internal_user_id {
            match BrokerUnlockContext::derive_from_secret_store(store, uid, profile_id) {
                Ok(unlock_ctx) => {
                    let op_id = uuid::Uuid::new_v4().to_string();
                    match client.upgrade_broker_vault(&unlock_ctx, &op_id).await {
                        Ok(upgrade_res) => {
                            info!(
                                "[BrokerV2] Silent in-place vault v1->v2 upgrade completed (status={}, epoch={})",
                                upgrade_res.status, upgrade_res.root_epoch
                            );
                            silent_upgrade_completed = true;
                            status.connect_in = BrokerConnectIn::App;
                            status.vault_schema_version = 2;
                            status.upgrade_eligible = false;
                            status.current_root_epoch = upgrade_res.root_epoch;
                            readiness = BrokerReadiness::Ready {
                                vault_schema_version: 2,
                                current_root_epoch: upgrade_res.root_epoch,
                                active_connection_count: status.active_connection_count,
                            };
                        }
                        Err(err) => {
                            let msg = err.to_string();
                            debug!("[BrokerV2] Silent in-place vault upgrade skipped: {}", msg);
                            // If Cloud rejected because auth expired or another gate kicked in,
                            // surface the authoritative readiness rather than failing noisily.
                            let mapped = readiness_from_error(&msg);
                            if !matches!(mapped, BrokerReadiness::ProviderFailure { .. }) {
                                readiness = mapped;
                            }
                        }
                    }
                }
                Err(err) => {
                    debug!(
                        "[BrokerV2] Cannot derive unlock context for silent upgrade: {}",
                        err
                    );
                }
            }
        }
    }

    BrokerReadinessResponse {
        ui_state: broker_ui_state(&readiness, Some(&status)),
        readiness,
        status: Some(status),
        has_local_device_trust: local.has_complete_local_trust(),
        has_staged_trust_reset: local.has_staged_trust_reset,
        silent_upgrade_completed,
        promoted_reset_epoch,
    }
}

/// Resolved broker transport outcome plus any staged trust reset epoch that was
/// reconciled and promoted during readiness evaluation.
///
/// Keeping `promoted_reset_epoch` outside the `Result` guarantees callers always run
/// local SQLite sync cleanup even when brokerage transport itself is denied (e.g.
/// `SUBSCRIPTION_REQUIRED` or `BROKER_DELETION_PENDING`).
#[derive(Debug, Clone)]
pub struct ResolvedBrokerTransport {
    pub transport: std::result::Result<BrokerClientTransport, String>,
    pub promoted_reset_epoch: Option<i32>,
}

/// Resolve the broker API transport (Legacy v1 vs Signed v2) for sync/list operations,
/// always preserving `promoted_reset_epoch` so runtimes finalize local sync cleanup
/// even when brokerage access is refused.
pub async fn resolve_broker_api_transport_with_reconciliation(
    client: ConnectApiClient,
    store: &dyn SecretStore,
    internal_user_id: Option<&str>,
    profile_id: Option<uuid::Uuid>,
    allow_silent_upgrade: bool,
) -> ResolvedBrokerTransport {
    let resolved = resolve_broker_readiness(
        &client,
        store,
        internal_user_id,
        profile_id,
        allow_silent_upgrade,
    )
    .await;
    let promoted_reset_epoch = resolved.promoted_reset_epoch;

    let transport = match resolved.status {
        None => Err(readiness_error_message(&resolved.readiness)),
        Some(status) => {
            if status.deletion_status.is_blocking() {
                Err(deletion_error_code(status.deletion_status).to_string())
            } else if !status.broker_plan_active {
                Err("SUBSCRIPTION_REQUIRED".to_string())
            } else if should_use_signed_broker_api(&status) {
                match &resolved.readiness {
                    BrokerReadiness::Ready { .. } | BrokerReadiness::Unconfigured => {
                        match internal_user_id {
                            Some(uid) => BrokerUnlockContext::derive_from_secret_store(
                                store, uid, profile_id,
                            )
                            .map(|unlock_ctx| {
                                BrokerClientTransport::Signed(Box::new(SignedBrokerApiClient::new(
                                    client, unlock_ctx,
                                )))
                            })
                            .map_err(|e| e.to_string()),
                            None => Err(
                                "CONNECT_IDENTITY_MISMATCH: Verified internal Connect user ID unavailable"
                                    .to_string(),
                            ),
                        }
                    }
                    other => {
                        // Fail closed: NEVER fall back to legacy unsigned endpoints.
                        Err(readiness_error_message(other))
                    }
                }
            } else {
                // Legacy v1 coexistence path (`vault_schema_version <= 1 && !vault_v2_required`).
                Ok(BrokerClientTransport::Legacy(client))
            }
        }
    };

    ResolvedBrokerTransport {
        transport,
        promoted_reset_epoch,
    }
}

/// Resolve the broker API transport (Legacy v1 vs Signed v2) for sync/list operations.
pub async fn resolve_broker_api_transport(
    client: ConnectApiClient,
    store: &dyn SecretStore,
    internal_user_id: Option<&str>,
    profile_id: Option<uuid::Uuid>,
    allow_silent_upgrade: bool,
) -> std::result::Result<BrokerClientTransport, String> {
    resolve_broker_api_transport_with_reconciliation(
        client,
        store,
        internal_user_id,
        profile_id,
        allow_silent_upgrade,
    )
    .await
    .transport
}

fn deletion_error_code(status: BrokerDeletionStatus) -> &'static str {
    match status {
        BrokerDeletionStatus::Failed => "BROKER_DELETION_FAILED",
        BrokerDeletionStatus::Pending | BrokerDeletionStatus::Requested => {
            "BROKER_DELETION_PENDING"
        }
        BrokerDeletionStatus::None | BrokerDeletionStatus::Confirmed => "BROKER_DELETION_PENDING",
    }
}

fn readiness_error_message(readiness: &BrokerReadiness) -> String {
    match readiness {
        BrokerReadiness::Ready { .. } | BrokerReadiness::Unconfigured => {
            "Brokerage sync is ready".to_string()
        }
        BrokerReadiness::TrustRequired {
            mandatory: true, ..
        } => "BROKER_VAULT_V2_REQUIRED: Trust this device to continue using broker connections."
            .to_string(),
        BrokerReadiness::TrustRequired {
            mandatory: false, ..
        } => "DEVICE_NOT_TRUSTED: Trust this device to access broker connections.".to_string(),
        BrokerReadiness::RecentAuthRequired {
            mandatory: true, ..
        } => "RECENT_AUTH_REQUIRED: Sign in again to upgrade your broker connection security."
            .to_string(),
        BrokerReadiness::RecentAuthRequired {
            mandatory: false, ..
        } => "RECENT_AUTH_REQUIRED: Sign in again to complete this security update.".to_string(),
        BrokerReadiness::UpgradeAvailable {
            mandatory: true, ..
        } => "BROKER_VAULT_V2_REQUIRED: Upgrade your broker connection security to continue."
            .to_string(),
        BrokerReadiness::UpgradeAvailable {
            mandatory: false, ..
        } => "BROKER_VAULT_V2_REQUIRED: Broker vault upgrade is available.".to_string(),
        BrokerReadiness::PendingDeletion { status } => deletion_error_code(*status).to_string(),
        BrokerReadiness::RootEpochMismatch { .. } => {
            "ROOT_EPOCH_MISMATCH: This device's encryption keys are out of date.".to_string()
        }
        BrokerReadiness::DeviceRevoked => {
            "DEVICE_REVOKED: This device was revoked and can no longer access broker connections."
                .to_string()
        }
        BrokerReadiness::SigningKeyMissing { .. } => {
            "DEVICE_SIGNATURE_REQUIRED: This device lost its security key.".to_string()
        }
        BrokerReadiness::PlanUnavailable => "SUBSCRIPTION_REQUIRED".to_string(),
        BrokerReadiness::Offline => {
            "Request failed: unable to reach Wealthfolio Connect".to_string()
        }
        BrokerReadiness::ProviderFailure { code, .. } => code.clone(),
    }
}

/// Explicitly upgrade the owner's broker vault from v1 to v2 (`POST /api/v1/brokerage/upgrade-vault`).
pub async fn upgrade_broker_vault(
    client: &ConnectApiClient,
    store: &dyn SecretStore,
    internal_user_id: &str,
    profile_id: Option<uuid::Uuid>,
    operation_id: Option<String>,
) -> std::result::Result<UpgradeVaultResponse, String> {
    let unlock_ctx =
        BrokerUnlockContext::derive_from_secret_store(store, internal_user_id, profile_id)
            .map_err(|e| e.to_string())?;
    let op_id = operation_id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    client
        .upgrade_broker_vault(&unlock_ctx, &op_id)
        .await
        .map_err(format_connect_error)
}

/// Create a signed SnapTrade Connect or Reconnect portal URL (`POST /api/v1/brokerage/portal`).
pub async fn create_broker_portal(
    client: &ConnectApiClient,
    store: &dyn SecretStore,
    internal_user_id: &str,
    profile_id: Option<uuid::Uuid>,
    request: &CreateBrokerPortalRequest,
) -> std::result::Result<CreateBrokerPortalResponse, String> {
    let unlock_ctx =
        BrokerUnlockContext::derive_from_secret_store(store, internal_user_id, profile_id)
            .map_err(|e| e.to_string())?;
    client
        .create_broker_portal_v2(&unlock_ctx, request)
        .await
        .map_err(format_connect_error)
}

/// Disconnect a single brokerage connection (`POST /api/v1/brokerage/connections/{id}/remove`).
pub async fn remove_broker_connection(
    client: &ConnectApiClient,
    store: &dyn SecretStore,
    internal_user_id: &str,
    profile_id: Option<uuid::Uuid>,
    authorization_id: &str,
    operation_id: Option<String>,
) -> std::result::Result<RemoveBrokerConnectionResponse, String> {
    let unlock_ctx =
        BrokerUnlockContext::derive_from_secret_store(store, internal_user_id, profile_id)
            .map_err(|e| e.to_string())?;
    let op_id = operation_id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    client
        .remove_broker_connection_v2(&unlock_ctx, authorization_id, &op_id, None)
        .await
        .map_err(format_connect_error)
}

/// Update `sync_enabled` for an owned brokerage account
/// (`POST /api/v1/brokerage/accounts/{id}/preferences`).
#[allow(clippy::too_many_arguments)]
pub async fn update_broker_account_preferences(
    client: &ConnectApiClient,
    store: &dyn SecretStore,
    internal_user_id: &str,
    profile_id: Option<uuid::Uuid>,
    account_id: &str,
    authorization_id: &str,
    sync_enabled: bool,
    operation_id: Option<String>,
) -> std::result::Result<UpdateAccountPreferencesResponse, String> {
    let unlock_ctx =
        BrokerUnlockContext::derive_from_secret_store(store, internal_user_id, profile_id)
            .map_err(|e| e.to_string())?;
    let op_id = operation_id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    client
        .update_broker_account_preferences_v2(
            &unlock_ctx,
            account_id,
            authorization_id,
            sync_enabled,
            &op_id,
            None,
        )
        .await
        .map_err(format_connect_error)
}

/// Emergency disconnect all brokerages without requiring device trust or an active plan
/// (`POST /api/v1/brokerage/disconnect-all`).
pub async fn emergency_disconnect_all(
    client: &ConnectApiClient,
    operation_id: Option<String>,
) -> std::result::Result<EmergencyDisconnectResponse, String> {
    let op_id = operation_id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    client
        .emergency_disconnect_all_brokerages(&op_id)
        .await
        .map_err(format_connect_error)
}

/// Crash-safe staged recoverable device trust reset (`POST /api/v1/sync/team/keys/reset`
/// with `rekey_broker_vault`).
///
/// 1. Queries `GET /api/v1/brokerage/status` and reconciles any prior interrupted staged reset.
/// 2. Durably stages new root + signing keys in `SecretStore` (leaving active keys intact).
/// 3. Sends signed `rekey_broker_vault` proof using the OLD signing key.
/// 4. On HTTP 200, atomically promotes staged keys to active `SecretStore` entries and clears staging.
/// 5. On ambiguous transport error, reconciles against `GET /api/v1/brokerage/status` before failing.
pub async fn reset_device_trust_recoverable(
    client: &ConnectApiClient,
    store: &dyn SecretStore,
    internal_user_id: &str,
    reason: Option<&str>,
) -> std::result::Result<DeviceTrustResetResponse, String> {
    let local = LocalDeviceTrustSnapshot::read_from_store(store)?;
    let status = client
        .get_broker_status(local.device_id.as_deref())
        .await
        .map_err(format_connect_error)?;

    // First reconcile any previously interrupted staged reset.
    if local.has_staged_trust_reset {
        let server_sig_key_id = status
            .device
            .as_ref()
            .and_then(|d| d.signing_key_id.as_deref());
        if let StagedResetReconciliation::Promoted {
            new_epoch,
            signing_key_id,
        } = reconcile_staged_trust_reset(store, status.current_root_epoch, server_sig_key_id)?
        {
            return Ok(DeviceTrustResetResponse {
                success: true,
                key_version: new_epoch,
                reset_at: None,
                signing_key_id: Some(signing_key_id),
                broker_deletion_status: None,
            });
        }
    }

    if !status.recent_auth_valid {
        return Err(
            "RECENT_AUTH_REQUIRED: Sign in again to complete a recoverable trust reset."
                .to_string(),
        );
    }

    let bundle = stage_recoverable_trust_reset(store, internal_user_id, status.current_root_epoch)?;
    let send_result = client
        .reset_device_trust_recoverable(
            &bundle.staged.meta.device_id,
            &bundle.old_signing_key,
            &bundle.staged.meta.operation_id,
            bundle.old_broker_unlock_key_b64.as_str(),
            bundle.new_broker_unlock_key_b64.as_str(),
            &bundle.new_signing_public_key,
            reason,
        )
        .await;

    match send_result {
        Ok(resp) => {
            promote_staged_trust_reset(store, &bundle.staged)?;
            Ok(resp)
        }
        Err(err) => {
            let err_msg = format_connect_error(err);
            // If Cloud returned a deterministic client refusal (4xx) before committing,
            // clean up staging if it's a permanent conflict; otherwise reconcile via status
            // in case Cloud actually committed and the response was dropped!
            if let Ok(recheck) = client
                .get_broker_status(Some(&bundle.staged.meta.device_id))
                .await
            {
                let server_sig_key_id = recheck
                    .device
                    .as_ref()
                    .and_then(|d| d.signing_key_id.as_deref());
                match reconcile_staged_trust_reset(
                    store,
                    recheck.current_root_epoch,
                    server_sig_key_id,
                ) {
                    Ok(StagedResetReconciliation::Promoted {
                        new_epoch,
                        signing_key_id,
                    }) => {
                        info!(
                            "[BrokerV2] Recoverable reset succeeded remotely despite dropped response; promoted to epoch {}",
                            new_epoch
                        );
                        return Ok(DeviceTrustResetResponse {
                            success: true,
                            key_version: new_epoch,
                            reset_at: None,
                            signing_key_id: Some(signing_key_id),
                            broker_deletion_status: None,
                        });
                    }
                    Ok(StagedResetReconciliation::NotCommittedCanRetry { .. }) => {
                        // Only discard staged keys when Cloud explicitly refused BEFORE
                        // committing (deterministic 4xx client gate). On ambiguous failures
                        // (504, timeout, network drop), KEEP the staged keys so retries reuse
                        // the same operation_id and any late Cloud commit reconciles cleanly.
                        if is_deterministic_precommit_reset_refusal(&err_msg) {
                            let _ = clear_staged_trust_reset(store);
                        }
                    }
                    Ok(StagedResetReconciliation::ConflictDiscarded { .. })
                    | Ok(StagedResetReconciliation::NoStagedReset)
                    | Err(_) => {}
                }
            }
            Err(err_msg)
        }
    }
}

/// Destructive device trust reset (`POST /api/v1/sync/team/keys/reset` with
/// `confirm_broker_vault_reset`). Works when all trusted devices are lost.
pub async fn reset_device_trust_destructive(
    client: &ConnectApiClient,
    reason: Option<&str>,
    expected_vault_id: &str,
    expected_root_epoch: i32,
    expected_vault_revision: i32,
    operation_id: Option<String>,
) -> std::result::Result<DeviceTrustResetResponse, String> {
    let op_id = operation_id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    client
        .reset_device_trust_destructive(
            &op_id,
            expected_vault_id,
            expected_root_epoch,
            expected_vault_revision,
            reason,
        )
        .await
        .map_err(format_connect_error)
}

fn is_deterministic_precommit_reset_refusal(message: &str) -> bool {
    matches!(
        classify_broker_error_code(message),
        Some(
            "RECENT_AUTH_REQUIRED"
                | "VAULT_UNLOCK_KEY_REQUIRED"
                | "VAULT_UNLOCK_KEY_INVALID"
                | "VAULT_DECRYPT_FAILED"
                | "DEVICE_SIGNATURE_REQUIRED"
                | "DEVICE_SIGNATURE_INVALID"
                | "DEVICE_SIGNATURE_EXPIRED"
                | "DEVICE_REVOKED"
                | "DEVICE_NOT_TRUSTED"
                | "BROKER_VAULT_RESET_REQUIRED"
        )
    )
}

fn format_connect_error(error: Error) -> String {
    match error {
        Error::Unexpected(message) => message,
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, VecDeque};
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};
    use std::thread;
    use wealthfolio_core::secrets::{DEVICE_SIGNING_KEY, SYNC_IDENTITY_KEY};
    use wealthfolio_device_sync::crypto::generate_root_key;
    use wealthfolio_device_sync::signing::{load_device_signing_key, DeviceSigningKeyPair};
    use wealthfolio_device_sync::SyncIdentity;

    #[derive(Default)]
    struct MemorySecretStore(Mutex<HashMap<String, String>>);

    impl SecretStore for MemorySecretStore {
        fn set_secret(&self, service: &str, secret: &str) -> wealthfolio_core::errors::Result<()> {
            self.0
                .lock()
                .unwrap()
                .insert(service.to_string(), secret.to_string());
            Ok(())
        }
        fn get_secret(&self, service: &str) -> wealthfolio_core::errors::Result<Option<String>> {
            Ok(self.0.lock().unwrap().get(service).cloned())
        }
        fn delete_secret(&self, service: &str) -> wealthfolio_core::errors::Result<()> {
            self.0.lock().unwrap().remove(service);
            Ok(())
        }
    }

    fn seed_trusted_device(
        store: &MemorySecretStore,
        epoch: i32,
    ) -> (String, String, DeviceSigningKeyPair) {
        let user_id = "11111111-1111-4111-8111-111111111111".to_string();
        let device_id = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb".to_string();
        let kp = DeviceSigningKeyPair::generate();
        let identity = SyncIdentity {
            version: 2,
            device_nonce: Some("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".to_string()),
            device_id: Some(device_id.clone()),
            root_key: Some(generate_root_key()),
            key_version: Some(epoch),
            device_secret_key: None,
            device_public_key: None,
        };
        store
            .set_secret(
                SYNC_IDENTITY_KEY,
                &serde_json::to_string(&identity).unwrap(),
            )
            .unwrap();
        store
            .set_secret(DEVICE_SIGNING_KEY, &kp.seed_b64())
            .unwrap();
        (user_id, device_id, kp)
    }

    fn start_sequence_server(
        responses: Vec<(u16, String)>,
    ) -> (String, Arc<Mutex<Vec<String>>>, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let paths = Arc::new(Mutex::new(Vec::new()));
        let paths_clone = Arc::clone(&paths);
        let queue = VecDeque::from(responses);

        let handle = thread::spawn(move || {
            let mut queue = queue;
            while let Some((status, body)) = queue.pop_front() {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0_u8; 8192];
                let n = stream.read(&mut buf).unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                let line = req.lines().next().unwrap_or_default().to_string();
                paths_clone.lock().unwrap().push(line);

                let resp = format!(
                    "HTTP/1.1 {} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    status,
                    body.len(),
                    body
                );
                stream.write_all(resp.as_bytes()).unwrap();
                stream.flush().unwrap();
            }
        });
        (format!("http://{}", addr), paths, handle)
    }

    #[tokio::test]
    async fn silent_upgrade_runs_in_place_when_trusted_and_recent_auth_valid() {
        let store = MemorySecretStore::default();
        let (user_id, _device_id, kp) = seed_trusted_device(&store, 1);

        let status_json = serde_json::json!({
            "connect_in": "website",
            "vault_schema_version": 1,
            "vault_v2_enabled": true,
            "vault_v2_required": false,
            "upgrade_eligible": true,
            "current_root_epoch": 1,
            "e2ee_enabled": true,
            "trusted_device_count": 1,
            "broker_plan_active": true,
            "active_connection_count": 2,
            "deletion_status": "none",
            "recent_auth_valid": true,
            "device": {
                "trusted": true,
                "signing_key_bound": true,
                "signing_key_id": kp.key_id(),
                "trusted_key_version": 1
            },
            "destructive_reset_confirmation": null
        })
        .to_string();
        let upgrade_json = r#"{"status":"upgraded","root_epoch":1,"revision":1}"#.to_string();

        let (base_url, paths, handle) =
            start_sequence_server(vec![(200, status_json), (200, upgrade_json)]);
        let client = ConnectApiClient::new(&base_url, "jwt_sample").unwrap();

        let transport = resolve_broker_api_transport(client, &store, Some(&user_id), None, true)
            .await
            .unwrap();
        assert!(transport.is_signed());

        let recorded = paths.lock().unwrap().clone();
        assert!(recorded[0].starts_with("GET /api/v1/brokerage/status "));
        assert!(recorded[1].starts_with("POST /api/v1/brokerage/upgrade-vault "));
        handle.join().unwrap();
    }

    #[tokio::test]
    async fn vault_v2_required_fails_closed_without_legacy_fallback() {
        let store = MemorySecretStore::default();
        let (user_id, _device_id, kp) = seed_trusted_device(&store, 1);

        let status_json = serde_json::json!({
            "connect_in": "app",
            "vault_schema_version": 1,
            "vault_v2_enabled": true,
            "vault_v2_required": true,
            "upgrade_eligible": true,
            "current_root_epoch": 1,
            "e2ee_enabled": true,
            "trusted_device_count": 1,
            "broker_plan_active": true,
            "active_connection_count": 1,
            "deletion_status": "none",
            "recent_auth_valid": false,
            "device": {
                "trusted": true,
                "signing_key_bound": true,
                "signing_key_id": kp.key_id(),
                "trusted_key_version": 1
            },
            "destructive_reset_confirmation": null
        })
        .to_string();

        let (base_url, paths, handle) = start_sequence_server(vec![(200, status_json)]);
        let client = ConnectApiClient::new(&base_url, "jwt_sample").unwrap();

        let err = resolve_broker_api_transport(client, &store, Some(&user_id), None, true)
            .await
            .expect_err("must fail closed when vault_v2_required and auth expired");
        assert!(err.contains("RECENT_AUTH_REQUIRED"));
        assert_eq!(paths.lock().unwrap().len(), 1);
        handle.join().unwrap();
    }

    #[tokio::test]
    async fn recoverable_reset_stages_commits_and_promotes_active_identity() {
        let store = MemorySecretStore::default();
        let (user_id, _device_id, old_kp) = seed_trusted_device(&store, 2);

        let status_json = serde_json::json!({
            "connect_in": "app",
            "vault_schema_version": 2,
            "vault_v2_enabled": true,
            "vault_v2_required": false,
            "upgrade_eligible": false,
            "current_root_epoch": 2,
            "e2ee_enabled": true,
            "trusted_device_count": 1,
            "broker_plan_active": true,
            "active_connection_count": 1,
            "deletion_status": "none",
            "recent_auth_valid": true,
            "device": {
                "trusted": true,
                "signing_key_bound": true,
                "signing_key_id": old_kp.key_id(),
                "trusted_key_version": 2
            },
            "destructive_reset_confirmation": null
        })
        .to_string();
        let reset_json = r#"{"success":true,"key_version":3,"reset_at":"2026-12-29T00:00:00Z","signing_key_id":"new_key"}"#.to_string();

        let (base_url, paths, handle) =
            start_sequence_server(vec![(200, status_json), (200, reset_json)]);
        let client = ConnectApiClient::new(&base_url, "jwt_sample").unwrap();

        let res = reset_device_trust_recoverable(&client, &store, &user_id, Some("user_request"))
            .await
            .unwrap();
        assert!(res.success);
        assert_eq!(res.key_version, 3);

        // Active keypair was rotated and staged secrets were removed.
        let new_kp = load_device_signing_key(&store).unwrap().unwrap();
        assert_ne!(new_kp.key_id(), old_kp.key_id());
        assert!(!wealthfolio_device_sync::has_staged_trust_reset(&store));
        let updated_identity: SyncIdentity =
            serde_json::from_str(&store.get_secret(SYNC_IDENTITY_KEY).unwrap().unwrap()).unwrap();
        assert_eq!(updated_identity.key_version, Some(3));

        let recorded = paths.lock().unwrap().clone();
        assert!(recorded[0].starts_with("GET /api/v1/brokerage/status "));
        assert!(recorded[1].starts_with("POST /api/v1/sync/team/keys/reset "));
        handle.join().unwrap();
    }

    #[tokio::test]
    async fn ambiguous_504_reset_failure_retains_staged_keys_for_late_commit_reconciliation() {
        let store = MemorySecretStore::default();
        let (user_id, _device_id, old_kp) = seed_trusted_device(&store, 2);

        let old_status = serde_json::json!({
            "connect_in": "app",
            "vault_schema_version": 2,
            "vault_v2_enabled": true,
            "vault_v2_required": false,
            "upgrade_eligible": false,
            "current_root_epoch": 2,
            "e2ee_enabled": true,
            "trusted_device_count": 1,
            "broker_plan_active": true,
            "active_connection_count": 1,
            "deletion_status": "none",
            "recent_auth_valid": true,
            "device": {
                "trusted": true,
                "signing_key_bound": true,
                "signing_key_id": old_kp.key_id(),
                "trusted_key_version": 2
            },
            "destructive_reset_confirmation": null
        })
        .to_string();

        // 1. Preflight status (old epoch 2), 2. Reset returns 504 Gateway Timeout,
        // 3. Immediate recheck status STILL observes old epoch 2 (late commit in flight).
        let (base_url, _, handle) = start_sequence_server(vec![
            (200, old_status.clone()),
            (504, r#"{"error":"gateway_timeout"}"#.to_string()),
            (200, old_status),
        ]);
        let client = ConnectApiClient::new(&base_url, "jwt_sample").unwrap();

        let err = reset_device_trust_recoverable(&client, &store, &user_id, Some("rotation"))
            .await
            .expect_err("504 must return error");
        assert!(err.contains("504"));

        // Staged keys MUST still be preserved so late Cloud commit can reconcile cleanly.
        let staged = wealthfolio_device_sync::load_staged_trust_reset(&store)
            .unwrap()
            .expect("staged keys must survive ambiguous 504 failure");
        let pending_key_id = staged.meta.pending_signing_key_id.clone();
        let original_op_id = staged.meta.operation_id.clone();
        handle.join().unwrap();

        // Simulate Cloud finishing the commit slightly later (epoch 3 + pending_key_id).
        let committed_status = serde_json::json!({
            "connect_in": "app",
            "vault_schema_version": 2,
            "vault_v2_enabled": true,
            "vault_v2_required": false,
            "upgrade_eligible": false,
            "current_root_epoch": 3,
            "e2ee_enabled": true,
            "trusted_device_count": 1,
            "broker_plan_active": true,
            "active_connection_count": 1,
            "deletion_status": "none",
            "recent_auth_valid": true,
            "device": {
                "trusted": true,
                "signing_key_bound": true,
                "signing_key_id": pending_key_id,
                "trusted_key_version": 3
            },
            "destructive_reset_confirmation": null
        })
        .to_string();

        let (base_url2, _, handle2) = start_sequence_server(vec![(200, committed_status)]);
        let client2 = ConnectApiClient::new(&base_url2, "jwt_sample").unwrap();
        let readiness =
            resolve_broker_readiness(&client2, &store, Some(&user_id), None, false).await;

        assert_eq!(readiness.promoted_reset_epoch, Some(3));
        assert!(!readiness.has_staged_trust_reset);
        assert!(!wealthfolio_device_sync::has_staged_trust_reset(&store));
        assert_eq!(
            load_device_signing_key(&store).unwrap().unwrap().key_id(),
            pending_key_id
        );
        assert!(!original_op_id.is_empty());
        handle2.join().unwrap();
    }

    #[tokio::test]
    async fn deterministic_precommit_rejection_clears_staged_keys() {
        let store = MemorySecretStore::default();
        let (user_id, _device_id, old_kp) = seed_trusted_device(&store, 2);

        let old_status = serde_json::json!({
            "connect_in": "app",
            "vault_schema_version": 2,
            "vault_v2_enabled": true,
            "vault_v2_required": false,
            "upgrade_eligible": false,
            "current_root_epoch": 2,
            "e2ee_enabled": true,
            "trusted_device_count": 1,
            "broker_plan_active": true,
            "active_connection_count": 1,
            "deletion_status": "none",
            "recent_auth_valid": true,
            "device": {
                "trusted": true,
                "signing_key_bound": true,
                "signing_key_id": old_kp.key_id(),
                "trusted_key_version": 2
            },
            "destructive_reset_confirmation": null
        })
        .to_string();

        let (base_url, _, handle) = start_sequence_server(vec![
            (200, old_status.clone()),
            (
                403,
                r#"{"code":"RECENT_AUTH_REQUIRED","message":"Recent sign-in required"}"#
                    .to_string(),
            ),
            (200, old_status),
        ]);
        let client = ConnectApiClient::new(&base_url, "jwt_sample").unwrap();

        let err = reset_device_trust_recoverable(&client, &store, &user_id, None)
            .await
            .expect_err("403 must return error");
        assert!(err.contains("RECENT_AUTH_REQUIRED"));
        assert!(!wealthfolio_device_sync::has_staged_trust_reset(&store));
        handle.join().unwrap();
    }

    #[tokio::test]
    async fn reconciliation_preserves_promoted_epoch_even_when_broker_plan_inactive() {
        let store = MemorySecretStore::default();
        let (user_id, _device_id, _old_kp) = seed_trusted_device(&store, 2);

        let bundle =
            wealthfolio_device_sync::stage_recoverable_trust_reset(&store, &user_id, 2).unwrap();
        let pending_key_id = bundle.staged.meta.pending_signing_key_id.clone();

        // Cloud committed the recoverable reset to epoch 3, but brokerage plan is inactive.
        let committed_no_plan = serde_json::json!({
            "connect_in": "app",
            "vault_schema_version": 2,
            "vault_v2_enabled": true,
            "vault_v2_required": false,
            "upgrade_eligible": false,
            "current_root_epoch": 3,
            "e2ee_enabled": true,
            "trusted_device_count": 1,
            "broker_plan_active": false,
            "active_connection_count": 0,
            "deletion_status": "none",
            "recent_auth_valid": true,
            "device": {
                "trusted": true,
                "signing_key_bound": true,
                "signing_key_id": pending_key_id,
                "trusted_key_version": 3
            },
            "destructive_reset_confirmation": null
        })
        .to_string();

        let (base_url, _, handle) = start_sequence_server(vec![(200, committed_no_plan)]);
        let client = ConnectApiClient::new(&base_url, "jwt_sample").unwrap();

        let resolved = resolve_broker_api_transport_with_reconciliation(
            client,
            &store,
            Some(&user_id),
            None,
            true,
        )
        .await;

        assert_eq!(resolved.promoted_reset_epoch, Some(3));
        assert_eq!(
            resolved.transport.unwrap_err(),
            "SUBSCRIPTION_REQUIRED".to_string()
        );
        assert!(!wealthfolio_device_sync::has_staged_trust_reset(&store));
        handle.join().unwrap();
    }
}
