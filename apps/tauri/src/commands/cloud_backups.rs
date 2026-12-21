//! Thin, profile-admitted personal backup commands. No sync enrollment is required.
use crate::{
    profiles::{ConnectAccess, ProfileAccess},
    services::cloud_api_base_url,
};
use std::{path::Path, sync::Arc};
use tauri::Manager;
use wealthfolio_device_sync::backups::client::{
    BackupClient, BackupOperation, BackupPoint, BackupSource, CapturePlan,
};
use wealthfolio_storage_sqlite::db;

fn client(
    secret_store: Arc<dyn wealthfolio_core::secrets::SecretStore>,
) -> Result<BackupClient, String> {
    BackupClient::new(&cloud_api_base_url().ok_or("Connect unavailable")?)
        .map(|client| client.with_secret_store(secret_store))
        .map_err(|e| e.to_string())
}
#[tauri::command]
pub async fn cloud_backup_action(
    runtime: ConnectAccess,
    operation: BackupOperation,
) -> Result<serde_json::Value, String> {
    if matches!(operation, BackupOperation::RuntimeStatus) {
        return serde_json::to_value(runtime.backup_scheduler.status()).map_err(|e| e.to_string());
    }
    let cancels_capture = matches!(
        operation,
        BackupOperation::Enable { .. }
            | BackupOperation::Disable
            | BackupOperation::Delete { backup_id: None }
    );
    if cancels_capture {
        runtime.backup_scheduler.wake();
    }
    let context = runtime.context()?;
    let _lifecycle = context.sync_lifecycle.lock().await;
    let token = context.connect_service().get_valid_access_token().await?;
    let result = client(Arc::clone(&runtime.secret_store))?
        .management(&token, runtime.secret_store.as_ref(), &operation)
        .await
        .map_err(|e| e.to_string())?;
    if cancels_capture {
        runtime.backup_scheduler.wake();
    } else if !matches!(operation, BackupOperation::Status) {
        runtime.backup_scheduler.request_check();
    }
    Ok(result)
}
#[tauri::command]
pub async fn cloud_backup_capture(
    runtime: ProfileAccess,
    manual: Option<bool>,
) -> Result<Option<BackupPoint>, String> {
    let result = check_and_capture(&runtime.0, manual.unwrap_or(false)).await?;
    if result.0.is_some() {
        runtime.backup_scheduler.request_check();
    }
    Ok(result.0)
}

// Account admission is held by each API phase; shared logic gates the refresh result.
async fn capture_token(
    runtime: &Arc<crate::database::DatabaseRuntime>,
    generation: u64,
) -> wealthfolio_device_sync::Result<String> {
    BackupClient::capture_token(&runtime.backup_scheduler, generation, || async {
        runtime
            .context()
            .map_err(|e| wealthfolio_device_sync::DeviceSyncError::Auth(e.to_string()))?
            .connect_service()
            .get_valid_access_token()
            .await
            .map_err(wealthfolio_device_sync::DeviceSyncError::Auth)
    })
    .await
}

async fn check_and_capture(
    runtime: &Arc<crate::database::DatabaseRuntime>,
    manual: bool,
) -> Result<(Option<BackupPoint>, Option<std::time::Duration>), String> {
    // Single-flight admission is distinct from lifecycle locks. A competing
    // automatic/manual check observes the active capture instead of failing it.
    let Ok(_permit) = runtime.backup_export_slot.clone().try_acquire_owned() else {
        // A busy slot is a local check; retry soon rather than after the failure fallback.
        return Ok((None, Some(std::time::Duration::from_secs(60))));
    };
    let generation = runtime.backup_scheduler.generation();
    runtime.backup_scheduler.checking(generation);
    if manual {
        runtime.backup_scheduler.early(generation);
    }
    let result = runtime
        .backup_scheduler
        .until_changed(generation, capture_in_phases(runtime, generation, manual))
        .await
        .unwrap_or(Ok((None, None)));
    runtime
        .backup_scheduler
        .finished(generation, result.is_err());
    result
}

async fn capture_in_phases(
    runtime: &Arc<crate::database::DatabaseRuntime>,
    generation: u64,
    manual: bool,
) -> Result<(Option<BackupPoint>, Option<std::time::Duration>), String> {
    if runtime.backup_scheduler.is_paused() {
        return Ok((None, None));
    }
    // Local consent is checked before token refresh or any cloud network request.
    if runtime
        .secret_store
        .get_secret(wealthfolio_core::secrets::CLOUD_BACKUP_CONSENT_KEY)
        .map_err(|_| "Backup consent unavailable")?
        .is_none()
    {
        return Ok((None, None));
    }
    let _connect = runtime
        .connect_transition
        .clone()
        .try_read_owned()
        .map_err(|_| "Connect account change in progress")?;
    let context = runtime.context()?;
    let _lifecycle = context.sync_lifecycle.lock().await;
    let token = context.connect_service().get_valid_access_token().await?;
    let client = client(Arc::clone(&runtime.secret_store))?;
    let source = client
        .source_policy(&token, runtime.secret_store.as_ref())
        .await
        .map_err(|e| e.to_string())?;
    let policy = match source {
        BackupSource::Ready(policy) => policy,
        wait => return Ok((None, wait.wait_delay())),
    };
    let trigger = match policy.capture_plan(manual).map_err(|e| e.to_string())? {
        CapturePlan::Wait(delay) => return Ok((None, Some(delay))),
        CapturePlan::Due(trigger) => {
            runtime.backup_scheduler.due(generation);
            trigger
        }
        CapturePlan::Early => "manual",
    };
    if runtime.backup_scheduler.is_paused() {
        return Ok((None, None));
    }
    let material = client
        .capture_material(&token, runtime.secret_store.as_ref(), &policy)
        .await
        .map_err(|e| {
            runtime.backup_scheduler.capture_error(generation, &e);
            e.to_string()
        })?;
    drop(_lifecycle);
    drop(_connect);
    if !runtime.backup_scheduler.is_current(generation) {
        return Ok((None, None));
    }
    // The due source is an existing retry point for optional key sharing.
    // This runs after releasing lifecycle/account locks and before exporting bytes.
    runtime.backup_scheduler.started(generation);
    #[cfg(feature = "device-sync")]
    crate::commands::device_sync::share_backup_access(&context)
        .await
        .inspect_err(|_| {
            runtime.backup_scheduler.blocked(generation);
        })?;
    if !runtime.backup_scheduler.is_current(generation) {
        return Ok((None, None));
    }
    let access = runtime.access()?;
    let scratch = db::profile_scratch_dir(runtime.app_data_dir()).map_err(|e| e.to_string())?;
    let image = tauri::async_runtime::spawn_blocking(move || {
        db::cloud_backups::portable_reader(&access, &scratch)
    })
    .await
    .map_err(|_| "Backup export task failed")?
    .map_err(|e| {
        if matches!(
            e.downcast_ref::<wealthfolio_device_sync::backups::BackupError>(),
            Some(wealthfolio_device_sync::backups::BackupError::SizeLimit)
        ) {
            runtime.backup_scheduler.blocked(generation);
        }
        e.to_string()
    })?;
    let encoded = BackupClient::encode_capture(
        material,
        image,
        trigger,
        wealthfolio_device_sync::backups::client::BackupMetadata {
            device_name: Some(crate::context::get_device_display_name()),
            profile_name: runtime
                .profile_registry
                .as_ref()
                .and_then(|r| r.profile(runtime.profile_id).ok())
                .map(|p| p.name),
            app_version: Some(env!("CARGO_PKG_VERSION").into()),
        },
    )
    .await
    .map_err(|e| {
        runtime.backup_scheduler.capture_error(generation, &e);
        e.to_string()
    })?;
    let upload = {
        let _connect = runtime
            .connect_transition
            .clone()
            .try_read_owned()
            .map_err(|_| "Connect account change in progress")?;
        runtime.context()?;
        if !runtime.backup_scheduler.is_current(generation) {
            return Ok((None, None));
        }
        client
            .prepare_capture(|| capture_token(runtime, generation), encoded)
            .await
            .map_err(|e| e.to_string())?
    };
    let completion = client.upload_capture(upload).await.map_err(|e| {
        runtime.backup_scheduler.capture_error(generation, &e);
        e.to_string()
    })?;
    let _connect = runtime
        .connect_transition
        .clone()
        .try_read_owned()
        .map_err(|_| "Connect account change in progress")?;
    runtime.context()?;
    if !runtime.backup_scheduler.is_current(generation) {
        return Ok((None, None));
    }
    let point = client
        .complete_capture(|| capture_token(runtime, generation), completion)
        .await
        .map_err(|e| e.to_string())?;
    runtime.backup_scheduler.published(generation);
    let next = point.delay_until_next().map_err(|e| e.to_string())?;
    Ok((Some(point), Some(next)))
}

pub(crate) fn start_scheduler(
    handle: tauri::AppHandle,
    profile_id: uuid::Uuid,
    scheduler: Arc<wealthfolio_device_sync::backups::scheduler::BackupScheduler>,
) -> tauri::async_runtime::JoinHandle<()> {
    #[cfg(mobile)]
    scheduler.set_paused(
        handle
            .state::<crate::profile_startup::ProfileStartup>()
            .backup_suspended
            .load(std::sync::atomic::Ordering::SeqCst),
    );
    tauri::async_runtime::spawn(async move {
        scheduler.run(|| {
            let handle = handle.clone();
            async move {
                let runtime = handle.state::<crate::profiles::NativeProfiles>().active()?;
                let Some(runtime) = runtime.filter(|runtime| runtime.profile_id == profile_id) else {
                    return Ok(None);
                };
                let result = check_and_capture(&runtime, false).await.map(|(_, next)| next);
                if result.is_err() {
                    log::warn!("Cloud backup attempt failed; check the last successful backup in settings");
                }
                result
            }
        }).await;
    })
}
#[tauri::command]
pub async fn cloud_backup_download(
    runtime: ConnectAccess,
    backup_id: String,
) -> Result<super::utilities::PendingExport, String> {
    let _permit = runtime
        .backup_export_slot
        .clone()
        .try_acquire_owned()
        .map_err(|_| "Another backup export is running")?;
    let _access = runtime.access()?;
    super::utilities::check_pending_backup_capacity(Path::new(runtime.app_data_dir()))?;
    let context = runtime.context()?;
    let token = context.connect_service().get_valid_access_token().await?;
    let package = client(Arc::clone(&runtime.secret_store))?
        .package(&token, &backup_id)
        .await
        .map_err(|e| e.to_string())?;
    let filename = format!("wealthfolio-{backup_id}.wfrec");
    let (relative_path, path) = super::utilities::prepare_pending_export_path(
        Path::new(runtime.app_data_dir()),
        &filename,
    )?;
    std::fs::write(path, package).map_err(|_| "Cannot save recovery package")?;
    Ok(super::utilities::PendingExport {
        relative_path,
        filename,
    })
}
#[tauri::command]
pub async fn cloud_backup_restore_preview(
    runtime: ConnectAccess,
    backup_id: String,
    code: Option<String>,
) -> Result<db::imports::ImportPreview, String> {
    if cfg!(mobile) {
        return Err("Cloud backup replacement is not yet available on mobile".into());
    }
    let code = code.map(zeroize::Zeroizing::new);
    let context = runtime.context()?;
    #[cfg(feature = "device-sync")]
    crate::commands::device_sync::share_backup_access(&context).await?;
    let token = context.connect_service().get_valid_access_token().await?;
    let package = client(Arc::clone(&runtime.secret_store))?
        .package(&token, &backup_id)
        .await
        .map_err(|e| e.to_string())?;
    let access = runtime.import_lease()?;
    let reservation = runtime
        .backup_imports
        .reserve()
        .map_err(|e| e.to_string())?;
    let key = runtime.retained_key()?;
    let store = runtime.secret_store.clone();
    let scratch = db::profile_scratch_dir(runtime.app_data_dir()).map_err(|e| e.to_string())?;
    let candidate = tauri::async_runtime::spawn_blocking(move || {
        let _access = access;
        let file = db::cloud_backups::decoded_package(
            package.as_slice(),
            store.as_ref(),
            code.as_deref().map(String::as_str),
            &scratch,
        )?;
        reservation.prepare(file.path(), &scratch, None, key)
    })
    .await
    .map_err(|_| "Cloud recovery inspection failed")?
    .map_err(|e| e.to_string())?;
    runtime
        .backup_imports
        .publish(candidate, "native".into())
        .map_err(|e| e.to_string())
}
