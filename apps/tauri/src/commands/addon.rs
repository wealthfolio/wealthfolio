use crate::profiles::ProfileAccess;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use std::sync::Arc;
use tauri::AppHandle;

// Import addon modules
use crate::context::ServiceContext;
use wealthfolio_core::addons::{
    self, AddonManifest, AddonService, AddonServiceTrait, AddonUpdateCheckResult, AddonUpdateInfo,
    ExtractedAddon, InstalledAddon,
};
use wealthfolio_core::errors::PublicError;

/// Refusals with a reviewed code, such as the package refusals the add-on
/// screens explain (no manifest, no main file, a newer Wealthfolio needed) or a
/// network host the user has not approved, are sent as that code alone.
pub(crate) fn addon_error(error: String) -> String {
    PublicError::from_control_message(&error).map_or(error, |public| public.error_code)
}

fn addon_service(
    _app_handle: &AppHandle,
    state: &ServiceContext,
) -> Result<Arc<AddonService>, String> {
    Ok(Arc::clone(&state.addon_service))
}

/// The frontend sends add-on zips as base64: a JSON array with one number per
/// byte takes gigabytes of memory to send and parse for a zip of a few MiB.
/// Takes the text by value so it is freed before the zip is processed.
fn decode_zip_data(zip_data_b64: String) -> Result<Vec<u8>, String> {
    BASE64
        .decode(zip_data_b64)
        .map_err(|error| format!("Invalid add-on zip data: {error}"))
}

#[tauri::command]
pub async fn install_addon_zip(
    app_handle: AppHandle,
    zip_data_b64: String,
    enable_after_install: Option<bool>,
    approved_network_hosts: Option<Vec<String>>,
    state: ProfileAccess,
) -> Result<AddonManifest, String> {
    let context = state.context()?;
    let zip_data = decode_zip_data(zip_data_b64)?;
    addon_service(&app_handle, &context)?
        .install_addon_zip(
            zip_data,
            enable_after_install.unwrap_or(true),
            approved_network_hosts.unwrap_or_default(),
        )
        .await
        .map_err(addon_error)
}

#[tauri::command]
pub async fn list_installed_addons(
    app_handle: AppHandle,
    state: ProfileAccess,
) -> Result<Vec<InstalledAddon>, String> {
    let context = state.context()?;
    addon_service(&app_handle, &context)?.list_installed_addons()
}

#[tauri::command]
pub async fn toggle_addon(
    app_handle: AppHandle,
    addon_id: String,
    enabled: bool,
    state: ProfileAccess,
) -> Result<(), String> {
    let context = state.context()?;
    addon_service(&app_handle, &context)?
        .toggle_addon(&addon_id, enabled)
        .map_err(addon_error)
}

#[tauri::command]
pub async fn uninstall_addon(
    app_handle: AppHandle,
    addon_id: String,
    state: ProfileAccess,
) -> Result<(), String> {
    let context = state.context()?;
    addon_service(&app_handle, &context)?
        .uninstall_addon(&addon_id)
        .await
}

#[tauri::command]
pub async fn load_addon_for_runtime(
    app_handle: AppHandle,
    addon_id: String,
    state: ProfileAccess,
) -> Result<ExtractedAddon, String> {
    let context = state.context()?;
    addon_service(&app_handle, &context)?.load_addon_for_runtime(&addon_id)
}

#[tauri::command]
pub async fn load_addon_asset(
    app_handle: AppHandle,
    addon_id: String,
    asset_id: String,
    state: ProfileAccess,
) -> Result<tauri::ipc::Response, String> {
    let context = state.context()?;
    let addon_service = addon_service(&app_handle, &context)?;
    let asset = tokio::task::spawn_blocking(move || {
        let result = addon_service.load_addon_asset(&addon_id, &asset_id);
        drop(addon_service);
        drop(context);
        result
    })
    .await
    .map_err(|error| format!("Addon asset task failed: {error}"))??;
    Ok(tauri::ipc::Response::new(asset.bytes))
}

#[tauri::command]
pub async fn get_enabled_addons_on_startup(
    app_handle: AppHandle,
    state: ProfileAccess,
) -> Result<Vec<ExtractedAddon>, String> {
    let context = state.context()?;
    addon_service(&app_handle, &context)?.get_enabled_addons_on_startup()
}

// Legacy function for backward compatibility
#[tauri::command]
pub async fn extract_addon_zip(
    _app_handle: AppHandle,
    zip_data_b64: String,
) -> Result<ExtractedAddon, String> {
    addons::extract_addon_zip_internal(decode_zip_data(zip_data_b64)?).map_err(addon_error)
}

/// Check for updates for a specific addon from the addon store
#[tauri::command]
pub async fn check_addon_update(
    addon_id: String,
    current_version: String,
) -> Result<AddonUpdateCheckResult, String> {
    // Check for updates from addon store
    match addons::check_addon_update_from_api(&addon_id, &current_version).await {
        Ok(update_check_result) => {
            // The API already provides the complete result, just return it
            Ok(update_check_result)
        }
        Err(error) => {
            log::error!(
                "Failed to fetch addon store info for {}: {}",
                addon_id,
                error
            );
            Ok(AddonUpdateCheckResult {
                addon_id,
                update_info: AddonUpdateInfo {
                    current_version,
                    latest_version: "unknown".to_string(),
                    update_available: false,
                    download_url: None,
                    sha256: None,
                    release_notes: None,
                    release_date: None,
                    changelog_url: None,
                    is_critical: None,
                    has_breaking_changes: None,
                    min_wealthfolio_version: None,
                    release_url: None,
                },
                rating: None,
                error: Some(error),
            })
        }
    }
}

/// Check for updates for all installed addons
#[tauri::command]
pub async fn check_all_addon_updates(
    app_handle: AppHandle,
    state: ProfileAccess,
) -> Result<Vec<AddonUpdateCheckResult>, String> {
    let context = state.context()?;
    let mut results = Vec::new();
    let installed_addons = addon_service(&app_handle, &context)?.list_installed_addons()?;

    for addon in installed_addons {
        match addons::check_addon_update_from_api(&addon.metadata.id, &addon.metadata.version).await
        {
            Ok(result) => results.push(result),
            Err(error) => {
                log::error!(
                    "Failed to check update for addon {}: {}",
                    addon.metadata.id,
                    error
                );
                // Create a fallback result with error
                results.push(AddonUpdateCheckResult {
                    addon_id: addon.metadata.id,
                    update_info: AddonUpdateInfo {
                        current_version: addon.metadata.version,
                        latest_version: "unknown".to_string(),
                        update_available: false,
                        download_url: None,
                        sha256: None,
                        release_notes: None,
                        release_date: None,
                        changelog_url: None,
                        is_critical: None,
                        has_breaking_changes: None,
                        min_wealthfolio_version: None,
                        release_url: None,
                    },
                    rating: None,
                    error: Some(error),
                });
            }
        }
    }

    Ok(results)
}

/// Download and update an addon from the store by ID
#[tauri::command]
pub async fn update_addon_from_store_by_id(
    app_handle: AppHandle,
    addon_id: String,
    state: ProfileAccess,
) -> Result<AddonManifest, String> {
    let context = state.context()?;
    addon_service(&app_handle, &context)?
        .update_addon_from_store(&addon_id)
        .await
        .map_err(addon_error)
}

/// Fetch available addons from the store
#[tauri::command]
pub async fn fetch_addon_store_listings(
    _state: ProfileAccess,
) -> Result<Vec<serde_json::Value>, String> {
    addons::fetch_addon_store_listings().await
}

/// Download addon to staging directory for permission review
#[tauri::command]
pub async fn download_addon_to_staging(
    app_handle: AppHandle,
    addon_id: String,
    state: ProfileAccess,
) -> Result<ExtractedAddon, String> {
    let context = state.context()?;
    addon_service(&app_handle, &context)?
        .download_addon_to_staging(&addon_id)
        .await
        .map_err(addon_error)
}

/// Install addon from staging directory after permission approval
#[tauri::command]
pub async fn install_addon_from_staging(
    app_handle: AppHandle,
    addon_id: String,
    enable_after_install: Option<bool>,
    approved_network_hosts: Option<Vec<String>>,
    state: ProfileAccess,
) -> Result<AddonManifest, String> {
    let context = state.context()?;
    addon_service(&app_handle, &context)?
        .install_addon_from_staging(
            &addon_id,
            enable_after_install.unwrap_or(true),
            approved_network_hosts.unwrap_or_default(),
        )
        .await
        .map_err(addon_error)
}

#[tauri::command]
pub async fn update_addon_network_approvals(
    app_handle: AppHandle,
    addon_id: String,
    approved_network_hosts: Vec<String>,
    state: ProfileAccess,
) -> Result<AddonManifest, String> {
    let context = state.context()?;
    addon_service(&app_handle, &context)?
        .update_addon_network_approvals(&addon_id, approved_network_hosts)
}

/// Clear specific addon from staging or entire staging directory
#[tauri::command]
pub async fn clear_addon_staging(
    app_handle: AppHandle,
    addon_id: Option<String>,
    state: ProfileAccess,
) -> Result<(), String> {
    let context = state.context()?;
    addon_service(&app_handle, &context)?.clear_staging(addon_id.as_deref())
}

/// Submit or update a rating for an addon
#[tauri::command]
pub async fn submit_addon_rating(
    addon_id: String,
    rating: u8,
    review: Option<String>,
    state: ProfileAccess,
) -> Result<serde_json::Value, String> {
    let context = state.context()?;
    let rating_instance_id = context.rating_instance_id.as_str();
    addons::submit_addon_rating(&addon_id, rating, review, rating_instance_id).await
}

/// Get a value from the addon's persistent key-value storage
#[tauri::command]
pub async fn get_addon_storage_item(
    app_handle: AppHandle,
    addon_id: String,
    key: String,
    state: ProfileAccess,
) -> Result<Option<String>, String> {
    let context = state.context()?;
    addon_service(&app_handle, &context)?
        .get_addon_storage_item(&addon_id, &key)
        .await
}

/// Set a value in the addon's persistent key-value storage
#[tauri::command]
pub async fn set_addon_storage_item(
    app_handle: AppHandle,
    addon_id: String,
    key: String,
    value: String,
    state: ProfileAccess,
) -> Result<(), String> {
    let context = state.context()?;
    addon_service(&app_handle, &context)?
        .set_addon_storage_item(&addon_id, &key, &value)
        .await
}

/// Delete a value from the addon's persistent key-value storage
#[tauri::command]
pub async fn delete_addon_storage_item(
    app_handle: AppHandle,
    addon_id: String,
    key: String,
    state: ProfileAccess,
) -> Result<(), String> {
    let context = state.context()?;
    addon_service(&app_handle, &context)?
        .delete_addon_storage_item(&addon_id, &key)
        .await
}

#[cfg(test)]
mod tests {
    use super::decode_zip_data;

    #[test]
    fn decodes_base64_zip_data() {
        assert_eq!(
            decode_zip_data("UEsDBA==".to_string()).unwrap(),
            b"PK\x03\x04"
        );
    }

    #[test]
    fn rejects_invalid_base64_zip_data() {
        assert!(decode_zip_data("not base64!".to_string()).is_err());
    }
}
