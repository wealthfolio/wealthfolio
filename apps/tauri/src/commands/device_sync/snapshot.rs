//! Snapshot generation and upload. Restoration is owned by the restore operation.

use chrono::Utc;
use log::{debug, info};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tauri::AppHandle;
use uuid::Uuid;

use crate::context::ServiceContext;
use wealthfolio_core::sync::{APP_SYNC_TABLES, SNAPSHOT_SCHEMA_VERSION};

use super::{
    create_client, encrypt_sync_payload, get_access_token, get_sync_identity_from_store,
    sha256_checksum, SyncPairingSourceStatusResult, SyncSnapshotUploadResult,
    SYNC_SOURCE_RESTORE_REQUIRED_CODE,
};

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct SnapshotUploadProgressEvent {
    stage: String,
    progress: u8,
    message: String,
}

const DEVICE_SYNC_SNAPSHOT_UPLOAD_PROGRESS_EVENT: &str = "device-sync:snapshot-upload-progress";

fn sync_source_restore_required_error() -> String {
    format!(
        "{SYNC_SOURCE_RESTORE_REQUIRED_CODE}: This device needs to set up sync again before you add another device."
    )
}

pub async fn get_pairing_source_status_internal(
    context: Arc<ServiceContext>,
) -> Result<SyncPairingSourceStatusResult, String> {
    let identity = get_sync_identity_from_store(&context)
        .ok_or_else(|| "No sync identity configured. Please enable sync first.".to_string())?;
    let device_id = identity
        .device_id
        .clone()
        .ok_or_else(|| "No device ID configured".to_string())?;
    let token = get_access_token(&context).await?;
    let client = create_client(&context)?;
    let sync_state = client
        .get_device(&token, &device_id)
        .await
        .map_err(|e| e.to_string())?;
    if sync_state.trust_state != wealthfolio_device_sync::TrustState::Trusted {
        return Err("Current device is not ready to connect another device yet.".to_string());
    }

    let local_cursor = context
        .app_sync_repository()
        .get_cursor()
        .map_err(|e| e.to_string())?;
    let server_cursor = client
        .get_events_cursor(&token, &device_id)
        .await
        .map_err(|e| e.to_string())?
        .cursor;

    if local_cursor > server_cursor {
        return Ok(SyncPairingSourceStatusResult {
            status: "restore_required".to_string(),
            message: "This device needs to set up sync again before you add another device."
                .to_string(),
            local_cursor,
            server_cursor,
        });
    }

    Ok(SyncPairingSourceStatusResult {
        status: "ready".to_string(),
        message: "This device is ready to connect another device.".to_string(),
        local_cursor,
        server_cursor,
    })
}

fn emit_snapshot_upload_progress(
    context: &ServiceContext,
    handle: Option<&AppHandle>,
    stage: &str,
    progress: u8,
    message: &str,
) {
    if let Some(handle) = handle {
        let payload = SnapshotUploadProgressEvent {
            stage: stage.to_string(),
            progress,
            message: message.to_string(),
        };
        let _ = crate::events::emit_for_profile(
            handle,
            context,
            DEVICE_SYNC_SNAPSHOT_UPLOAD_PROGRESS_EVENT,
            payload,
        );
    }
}

fn snapshot_upload_cancelled_result(message: &str) -> SyncSnapshotUploadResult {
    SyncSnapshotUploadResult {
        status: "cancelled".to_string(),
        snapshot_id: None,
        oplog_seq: None,
        message: message.to_string(),
    }
}

pub async fn generate_snapshot_now_internal(
    handle: Option<&AppHandle>,
    context: Arc<ServiceContext>,
) -> Result<SyncSnapshotUploadResult, String> {
    let (result, _) = generate_snapshot_now_with_anchors(handle, context, None, false).await?;
    Ok(result)
}

pub async fn generate_snapshot_now_with_anchors(
    handle: Option<&AppHandle>,
    context: Arc<ServiceContext>,
    expected_generation_override: Option<i32>,
    allow_unbootstrapped_initial: bool,
) -> Result<(SyncSnapshotUploadResult, i64), String> {
    if !context
        .app_sync_repository()
        .is_portfolio_sync_enabled()
        .unwrap_or(false)
    {
        return Ok((
            SyncSnapshotUploadResult {
                status: "skipped".to_string(),
                snapshot_id: None,
                oplog_seq: None,
                message: "Portfolio sync is disabled on this device".to_string(),
            },
            0,
        ));
    }
    context
        .device_sync_runtime()
        .snapshot_upload_cancelled
        .store(false, Ordering::Relaxed);
    emit_snapshot_upload_progress(&context, handle, "start", 5, "Preparing snapshot export");

    let identity = get_sync_identity_from_store(&context)
        .ok_or_else(|| "No sync identity configured. Please enable sync first.".to_string())?;
    let device_id = identity
        .device_id
        .clone()
        .ok_or_else(|| "No device ID configured".to_string())?;
    if !allow_unbootstrapped_initial
        && context
            .app_sync_repository()
            .needs_bootstrap(&device_id)
            .unwrap_or(true)
    {
        return Err(sync_source_restore_required_error());
    }
    let key_version = identity.key_version.unwrap_or(1).max(1);
    let token = get_access_token(&context).await?;

    let sync_state = create_client(&context)?
        .get_device(&token, &device_id)
        .await
        .map_err(|e| e.to_string())?;
    debug!(
        "[DeviceSync] Snapshot upload eligibility: device_id={} trust_state={:?}",
        device_id, sync_state.trust_state
    );
    if sync_state.trust_state != wealthfolio_device_sync::TrustState::Trusted {
        return Ok((
            SyncSnapshotUploadResult {
                status: "skipped".to_string(),
                snapshot_id: None,
                oplog_seq: None,
                message: "Current device is not trusted".to_string(),
            },
            0,
        ));
    }
    if context
        .device_sync_runtime()
        .snapshot_upload_cancelled
        .load(Ordering::Relaxed)
    {
        emit_snapshot_upload_progress(
            &context,
            handle,
            "cancelled",
            0,
            "Snapshot upload cancelled",
        );
        return Ok((
            snapshot_upload_cancelled_result("Snapshot upload cancelled before export"),
            0,
        ));
    }

    // Broker holdings and provider quotes can change without an outbox event.
    // A matching event cursor cannot prove that a remote snapshot is current.
    let sync_tables = APP_SYNC_TABLES
        .iter()
        .map(|value| value.to_string())
        .collect::<Vec<_>>();
    // Serialize against sync cycles and read sync_cursor + max outbox rowid inside
    // the same IMMEDIATE transaction as the snapshot export so cursor, image, and
    // post-export outbox boundary can never drift.
    let (sqlite_bytes, exported_cursor, exported_generation, exported_max_outbox_rowid) = {
        let sync_runtime = context.device_sync_runtime();
        let _cycle_guard = sync_runtime.lock_cycle_for_snapshot().await;
        if !context
            .app_sync_repository()
            .is_portfolio_sync_enabled()
            .unwrap_or(false)
        {
            return Ok((
                SyncSnapshotUploadResult {
                    status: "skipped".to_string(),
                    snapshot_id: None,
                    oplog_seq: None,
                    message: "Portfolio sync is disabled on this device".to_string(),
                },
                0,
            ));
        }
        if sync_runtime
            .snapshot_upload_cancelled
            .load(Ordering::Relaxed)
        {
            emit_snapshot_upload_progress(
                &context,
                handle,
                "cancelled",
                0,
                "Snapshot upload cancelled",
            );
            return Ok((
                snapshot_upload_cancelled_result("Snapshot upload cancelled before export"),
                0,
            ));
        }
        context
            .app_sync_repository()
            .validate_snapshot_upload_integrity(sync_tables.clone())
            .await
            .map_err(|e| format!("Cannot upload snapshot: {}", e))?;

        context
            .app_sync_repository()
            .export_snapshot_sqlite_image_with_anchors(sync_tables)
            .await
            .map_err(|e| format!("Failed to export snapshot SQLite image: {}", e))?
    };
    let server_cursor = create_client(&context)?
        .get_events_cursor(&token, &device_id)
        .await
        .map_err(|e| e.to_string())?
        .cursor;
    let local_cursor = Some(exported_cursor);
    if exported_cursor > server_cursor {
        return Err(sync_source_restore_required_error());
    }
    emit_snapshot_upload_progress(&context, handle, "exported", 35, "Snapshot exported");
    if context
        .device_sync_runtime()
        .snapshot_upload_cancelled
        .load(Ordering::Relaxed)
    {
        emit_snapshot_upload_progress(
            &context,
            handle,
            "cancelled",
            0,
            "Snapshot upload cancelled",
        );
        return Ok((
            snapshot_upload_cancelled_result("Snapshot upload cancelled after export"),
            0,
        ));
    }

    let payload = wealthfolio_device_sync::snapshot::encode(
        &sqlite_bytes,
        identity
            .root_key
            .as_deref()
            .ok_or("Missing sync root key")?,
        key_version,
    )?;
    drop(sqlite_bytes);
    let checksum = sha256_checksum(&payload);
    let metadata_payload = encrypt_sync_payload(
        &serde_json::json!({
            "schemaVersion": SNAPSHOT_SCHEMA_VERSION,
            "coversTables": APP_SYNC_TABLES,
            "generatedAt": Utc::now().to_rfc3339(),
        })
        .to_string(),
        &identity,
        key_version,
    )?;

    let base_seq = local_cursor;
    debug!(
        "[DeviceSync] Snapshot upload cursor anchor local_cursor={:?} server_cursor={} base_seq={:?}",
        local_cursor, server_cursor, base_seq
    );
    let upload_headers = wealthfolio_device_sync::SnapshotUploadHeaders {
        event_id: Some(Uuid::now_v7().to_string()),
        schema_version: SNAPSHOT_SCHEMA_VERSION,
        size_bytes: payload.len() as i64,
        checksum,
        metadata_payload,
        payload_key_version: key_version,
        base_seq,
        generation: exported_generation.or(expected_generation_override),
    };
    let checksum_prefix = upload_headers
        .checksum
        .strip_prefix("sha256:")
        .unwrap_or(upload_headers.checksum.as_str());
    let checksum_prefix = &checksum_prefix[..checksum_prefix.len().min(12)];
    emit_snapshot_upload_progress(&context, handle, "uploading", 70, "Uploading snapshot");
    info!(
        "[DeviceSync] Snapshot upload start device_id={} size_bytes={} key_version={} checksum=sha256:{}",
        device_id,
        upload_headers.size_bytes,
        upload_headers.payload_key_version,
        checksum_prefix
    );

    let runtime = context.device_sync_runtime();
    if !context
        .app_sync_repository()
        .is_portfolio_sync_enabled()
        .unwrap_or(false)
    {
        return Ok((
            SyncSnapshotUploadResult {
                status: "skipped".to_string(),
                snapshot_id: None,
                oplog_seq: None,
                message: "Portfolio sync is disabled on this device".to_string(),
            },
            0,
        ));
    }
    let upload_result = create_client(&context)?
        .upload_snapshot_with_cancel_flag(
            || async {
                get_access_token(&context)
                    .await
                    .map_err(wealthfolio_device_sync::DeviceSyncError::Auth)
            },
            &device_id,
            upload_headers,
            payload,
            Some(&runtime.snapshot_upload_cancelled),
        )
        .await;
    let response = match upload_result {
        Ok(value) => value,
        Err(err) => {
            let message = err.to_string();
            if message.to_ascii_lowercase().contains("cancelled") {
                emit_snapshot_upload_progress(
                    &context,
                    handle,
                    "cancelled",
                    0,
                    "Snapshot upload cancelled during transfer",
                );
                return Ok((
                    snapshot_upload_cancelled_result("Snapshot upload cancelled during transfer"),
                    0,
                ));
            }

            return Err(message);
        }
    };
    info!(
        "[DeviceSync] Snapshot upload success snapshot_id={} oplog_seq={} r2_key={}",
        response.snapshot_id, response.oplog_seq, response.r2_key
    );
    emit_snapshot_upload_progress(
        &context,
        handle,
        "complete",
        100,
        "Snapshot upload complete",
    );

    Ok((
        SyncSnapshotUploadResult {
            status: "uploaded".to_string(),
            snapshot_id: Some(response.snapshot_id),
            oplog_seq: Some(response.oplog_seq),
            message: "Snapshot uploaded".to_string(),
        },
        exported_max_outbox_rowid,
    ))
}
