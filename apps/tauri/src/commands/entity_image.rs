use crate::profiles::ProfileAccess;
use wealthfolio_core::entity_images::{
    EntityImage, EntityImageKey, EntityImageSummary, SetEntityImage,
};

#[tauri::command]
pub async fn list_entity_images(state: ProfileAccess) -> Result<Vec<EntityImageSummary>, String> {
    let context = state.context()?;
    context
        .entity_image_service()
        .list_images()
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn get_entity_image(
    entity_type: String,
    entity_id: String,
    role: String,
    state: ProfileAccess,
) -> Result<Option<EntityImage>, String> {
    let context = state.context()?;
    let key = EntityImageKey::parse(&entity_type, &entity_id, &role).map_err(|e| e.to_string())?;
    context
        .entity_image_service()
        .get_image(&key)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn set_entity_image(
    entity_type: String,
    entity_id: String,
    role: String,
    payload: SetEntityImage,
    state: ProfileAccess,
) -> Result<EntityImage, String> {
    let context = state.context()?;
    let key = EntityImageKey::parse(&entity_type, &entity_id, &role).map_err(|e| e.to_string())?;
    context
        .entity_image_service()
        .set_image(&key, payload)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn delete_entity_image(
    entity_type: String,
    entity_id: String,
    role: String,
    state: ProfileAccess,
) -> Result<(), String> {
    let context = state.context()?;
    let key = EntityImageKey::parse(&entity_type, &entity_id, &role).map_err(|e| e.to_string())?;
    context
        .entity_image_service()
        .delete_image(&key)
        .await
        .map_err(|e| e.to_string())
}
