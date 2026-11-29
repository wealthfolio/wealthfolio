use crate::profiles::ProfileAccess;
use wealthfolio_core::assets::{AssetLogo, AssetLogoSummary, UpsertAssetLogo};

#[tauri::command]
pub async fn get_asset_logo(
    asset_id: String,
    state: ProfileAccess,
) -> Result<Option<AssetLogo>, String> {
    let context = state.context()?;
    context
        .entity_image_service()
        .get_asset_logo(&asset_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn list_asset_logos(state: ProfileAccess) -> Result<Vec<AssetLogoSummary>, String> {
    let context = state.context()?;
    context
        .entity_image_service()
        .list_asset_logos()
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn upsert_asset_logo(
    asset_id: String,
    payload: UpsertAssetLogo,
    state: ProfileAccess,
) -> Result<AssetLogo, String> {
    let context = state.context()?;
    context
        .entity_image_service()
        .upsert_asset_logo(&asset_id, payload)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn delete_asset_logo(asset_id: String, state: ProfileAccess) -> Result<(), String> {
    let context = state.context()?;
    context
        .entity_image_service()
        .delete_asset_logo(&asset_id)
        .await
        .map_err(|e| e.to_string())
}
