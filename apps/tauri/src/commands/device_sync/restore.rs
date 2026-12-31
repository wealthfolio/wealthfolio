//! Tauri adapter for the profile's restore operation.
//!
//! The shared runtime owns the operation; these ports only map its needs to the
//! existing repository, backup, portfolio and Connect services.

use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use log::{info, warn};
use tauri::AppHandle;
use wealthfolio_core::events::DomainEvent;
use wealthfolio_device_sync::engine::{
    ReplaceLocalOutcome, RestoreFile, RestoreOperation, RestorePorts, TransportError,
};
use wealthfolio_device_sync::{SnapshotDownloadHeaders, SnapshotLatestResponse};
use wealthfolio_storage_sqlite::db;
use wealthfolio_storage_sqlite::sync::SnapshotRestoreOutcome;

use super::engine::{
    run_sync_cycle, transport_err_from_sync, transport_err_permanent, RestoreHost, TauriEnginePorts,
};
use super::{
    clear_min_snapshot_created_at_from_store, create_client, get_access_token,
    get_min_snapshot_created_at_from_store,
};
use crate::context::ServiceContext;
use crate::profiles::ConnectAccess;

const DEVICE_SYNC_RESTORE_EVENT: &str = "device-sync:restore-operation";

impl TauriEnginePorts {
    fn host(&self) -> Result<&RestoreHost, String> {
        self.restore_host
            .as_ref()
            .ok_or_else(|| "Restore services are unavailable.".to_string())
    }
}

#[async_trait]
impl RestorePorts for TauriEnginePorts {
    async fn get_latest_snapshot(
        &self,
        token: &str,
        device_id: &str,
    ) -> Result<Option<SnapshotLatestResponse>, TransportError> {
        match create_client(&self.context)
            .map_err(transport_err_permanent)?
            .get_latest_snapshot_with_cursor_fallback(token, device_id)
            .await
        {
            Ok(snapshot) => Ok(snapshot),
            Err(err) if err.status_code() == Some(404) => Ok(None),
            Err(err) => Err(transport_err_from_sync(err)),
        }
    }

    async fn download_snapshot(
        &self,
        token: &str,
        device_id: &str,
        snapshot_id: &str,
    ) -> Result<Option<(SnapshotDownloadHeaders, Vec<u8>)>, TransportError> {
        match create_client(&self.context)
            .map_err(transport_err_permanent)?
            .download_snapshot(token, device_id, snapshot_id)
            .await
        {
            Ok(snapshot) => Ok(Some(snapshot)),
            Err(err) if err.status_code() == Some(404) => Ok(None),
            Err(err) => Err(transport_err_from_sync(err)),
        }
    }

    fn needs_bootstrap(&self, device_id: &str) -> Result<bool, String> {
        self.context
            .app_sync_repository()
            .needs_bootstrap(device_id)
            .map_err(|e| e.to_string())
    }

    fn is_recovery_restore(&self, device_id: &str) -> Result<bool, String> {
        self.context
            .app_sync_repository()
            .is_recovery_restore(device_id)
            .map_err(|e| e.to_string())
    }

    fn last_cycle_status(&self) -> Result<Option<String>, String> {
        self.context
            .app_sync_repository()
            .get_engine_status()
            .map(|status| status.last_cycle_status)
            .map_err(|e| e.to_string())
    }

    fn local_cursor(&self) -> Result<i64, String> {
        self.context
            .app_sync_repository()
            .get_cursor()
            .map_err(|e| e.to_string())
    }

    fn local_portfolio_generation(&self) -> Result<Option<i32>, String> {
        self.context
            .app_sync_repository()
            .get_portfolio_generation()
            .map_err(|e| e.to_string())
    }

    fn freshness_gate(&self, device_id: &str) -> Option<String> {
        // In memory first, then SQLite, which survives restarts.
        get_min_snapshot_created_at_from_store(&self.context, device_id).or_else(|| {
            self.context
                .app_sync_repository()
                .get_min_snapshot_created_at(device_id)
                .ok()
                .flatten()
        })
    }

    async fn clear_freshness_gate(&self, device_id: &str) {
        clear_min_snapshot_created_at_from_store(&self.context);
        if let Err(err) = self
            .context
            .app_sync_repository()
            .clear_min_snapshot_created_at(device_id.to_string())
            .await
        {
            warn!("[DeviceSync] Failed to clear freshness gate: {}", err);
        }
    }

    async fn snapshot_is_empty(&self, image: Vec<u8>) -> Result<bool, String> {
        tokio::task::spawn_blocking(move || {
            let image = zeroize::Zeroizing::new(image);
            wealthfolio_storage_sqlite::db::cloud_backups::snapshot_is_empty(&image)
                .map_err(|e| e.to_string())
        })
        .await
        .map_err(|e| e.to_string())?
    }

    fn local_rows(&self) -> Result<i64, String> {
        self.context
            .app_sync_repository()
            .get_local_sync_overwrite_risk_summary()
            .map(|summary| summary.total_rows)
            .map_err(|e| e.to_string())
    }

    async fn local_restore_guard(&self) -> Result<(i64, String), String> {
        let context = Arc::clone(&self.context);
        tokio::task::spawn_blocking(move || {
            context
                .app_sync_repository()
                .get_local_restore_guard()
                .map(|guard| (guard.local_rows, guard.revision))
                .map_err(|e| e.to_string())
        })
        .await
        .map_err(|e| e.to_string())?
    }

    fn local_portfolio_rows(&self) -> Result<i64, String> {
        self.context
            .app_sync_repository()
            .get_local_portfolio_data_summary()
            .map(|summary| summary.total_rows)
            .map_err(|e| e.to_string())
    }

    async fn mark_restore_not_needed(
        &self,
        device_id: &str,
        key_version: Option<i32>,
    ) -> Result<(), String> {
        self.context
            .app_sync_repository()
            .reset_and_mark_bootstrap_complete(device_id.to_string(), key_version)
            .await
            .map_err(|e| e.to_string())
    }

    async fn other_trusted_devices_exist(
        &self,
        token: &str,
        current_device_id: &str,
    ) -> Result<bool, TransportError> {
        let devices = create_client(&self.context)
            .map_err(transport_err_permanent)?
            .list_devices(token, Some("my"))
            .await
            .map_err(transport_err_from_sync)?;
        Ok(devices.iter().any(|device| {
            device.id != current_device_id
                && device.trust_state == wealthfolio_device_sync::TrustState::Trusted
        }))
    }

    async fn upload_initial_snapshot(
        &self,
        expected_generation: Option<i32>,
    ) -> Result<i64, String> {
        let handle = self.host().ok().map(|host| &host.handle);
        let (result, exported_max_outbox_rowid) =
            super::snapshot::generate_snapshot_now_with_anchors(
                handle,
                Arc::clone(&self.context),
                expected_generation,
                true,
            )
            .await?;
        if result.status == "uploaded" {
            Ok(exported_max_outbox_rowid)
        } else {
            Err(format!(
                "Initial snapshot upload failed: {}",
                result.message
            ))
        }
    }

    async fn mark_initial_snapshot_complete(
        &self,
        device_id: &str,
        key_version: Option<i32>,
        portfolio_generation: Option<i32>,
        exported_max_outbox_rowid: i64,
    ) -> Result<(), String> {
        self.context
            .app_sync_repository()
            .complete_initial_snapshot_bootstrap(
                device_id.to_string(),
                key_version,
                portfolio_generation,
                exported_max_outbox_rowid,
            )
            .await
            .map_err(|e| e.to_string())
    }

    fn scratch_dir(&self) -> Result<PathBuf, String> {
        db::profile_scratch_dir(&self.context.data_root.to_string_lossy())
            .map_err(|e| format!("Failed to prepare snapshot scratch directory: {e}"))
    }

    async fn backup_before_restore(&self) -> Result<(), String> {
        let runtime = &self.host()?.runtime;
        let access = runtime.access()?;
        let app_data_dir = runtime.app_data_dir().to_string();
        tokio::task::spawn_blocking(move || db::backup_database(&access, &app_data_dir))
            .await
            .map_err(|e| format!("Backup task failed: {e}"))?
            .map_err(|e| e.to_string())?;
        info!("[DeviceSync] Backup saved before restore");
        Ok(())
    }

    async fn replace_local_data(
        &self,
        snapshot: RestoreFile<'_>,
    ) -> Result<ReplaceLocalOutcome, String> {
        match self
            .context
            .app_sync_repository()
            .restore_snapshot_tables_from_file_guarded(
                snapshot.path.to_string_lossy().to_string(),
                snapshot.tables,
                snapshot.oplog_seq,
                snapshot.device_id,
                snapshot.key_version,
                snapshot.portfolio_generation,
                snapshot.expected_local_revision,
            )
            .await
            .map_err(|e| e.to_string())?
        {
            SnapshotRestoreOutcome::Restored => Ok(ReplaceLocalOutcome::Replaced),
            SnapshotRestoreOutcome::LocalDataChanged => Ok(ReplaceLocalOutcome::LocalDataChanged),
        }
    }

    async fn resume_sync(&self, restored: bool) -> Result<(), String> {
        if restored {
            // The snapshot is committed; a failed initial cycle must not prevent
            // the background engine from starting and retrying sync.
            if let Err(error) = run_sync_cycle(Arc::clone(&self.context), true).await {
                warn!("[DeviceSync] Post-restore sync cycle failed: {}", error);
            }
        }
        super::engine::start_background_engine_if_ready(Arc::clone(&self.context)).await?;
        let _ = super::share_backup_access(&self.context).await;
        Ok(())
    }

    fn refresh_portfolio(&self) {
        if let Ok(host) = self.host() {
            let app = host.handle.clone();
            let context = Arc::clone(&self.context);
            tauri::async_runtime::spawn(async move {
                crate::commands::wealthfolio_connect::run_broker_bootstrap(app, context).await;
            });
        }
        // Reuse the queued sync-pull pipeline: it recalculates with restored
        // quotes even when a market provider is unavailable.
        self.context
            .domain_event_sink
            .emit(DomainEvent::device_sync_pull_complete());
    }

    fn publish_restore(&self, operation: &RestoreOperation) {
        if let Ok(host) = self.host() {
            if let Err(err) = crate::events::emit_for_profile(
                &host.handle,
                &self.context,
                DEVICE_SYNC_RESTORE_EVENT,
                operation.clone(),
            ) {
                warn!("[DeviceSync] Failed to publish restore state: {}", err);
            }
        }
    }
}

pub(super) fn restore_ports(
    context: &Arc<ServiceContext>,
    handle: AppHandle,
    state: &ConnectAccess,
) -> Arc<TauriEnginePorts> {
    Arc::new(TauriEnginePorts::for_restore(
        Arc::clone(context),
        handle,
        Arc::clone(&state.0),
    ))
}

/// Receiving device: persist decrypted credentials & confirm Pairing v2 in Rust.
/// Pairing is always trust-first: Device Sync remains off on this device with zero
/// portfolio restoration or DB replacement until the user explicitly opts in.
pub(super) async fn begin_pairing_restore(
    handle_id: String,
    _handle: AppHandle,
    state: ConnectAccess,
) -> Result<Option<RestoreOperation>, String> {
    let context = state.context()?;
    let runtime = context.device_sync_runtime();
    let _in_flight = runtime.begin_pairing_in_flight(&handle_id, false)?;

    // Tear down any active replication, disable Device Sync consent, and
    // invalidate obsolete bootstrap state BEFORE writing new credentials or
    // calling Cloud confirmation so a lost response cannot leave stale
    // replication running under the new key epoch.
    context
        .app_sync_repository()
        .prepare_local_state_for_re_pair()
        .await
        .map_err(|e| format!("Failed preparing local sync state for pairing: {e}"))?;
    clear_min_snapshot_created_at_from_store(&context);
    runtime.stop_replication_and_drain().await;

    let token = get_access_token(&context).await?;
    let client = create_client(&context)?;

    // 1. Key exchange completion (trust-first: independent of Device Sync activation).
    let completed = wealthfolio_device_sync::pairing::complete_claimer_key_exchange(
        &runtime,
        context.secret_store.as_ref(),
        &client,
        &token,
        &handle_id,
    )
    .await?;

    if !runtime.is_pairing_handle_active(&handle_id) {
        return Err(format!(
            "{}: Pairing session was cancelled",
            wealthfolio_core::errors::SYNC_PAIRING_SESSION_INVALID
        ));
    }

    // Record the new trusted device config awaiting bootstrap while preserving local data;
    // Device Sync stays off until the user opts in.
    context
        .app_sync_repository()
        .mark_device_trusted_awaiting_bootstrap(
            completed.device_id.clone(),
            Some(completed.key_version),
        )
        .await
        .map_err(|e| format!("Failed persisting trusted device config after pairing: {e}"))?;
    let _ = super::share_backup_access(&context).await;
    runtime.finish_pairing_handle(&handle_id);
    Ok(None)
}
