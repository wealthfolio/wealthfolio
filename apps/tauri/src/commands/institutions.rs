//! Institutions in the local database. They are listed and edited without
//! Connect, so these commands are in every build.

use crate::profiles::ConnectAccess;
use wealthfolio_connect::{platform::visible_platforms, Platform};

/// Get all institutions
#[tauri::command]
pub async fn get_institutions(state: ConnectAccess) -> Result<Vec<Platform>, String> {
    let context = state.context()?;
    let platforms = context
        .sync_service()
        .get_platforms()
        .map_err(|e| format!("Failed to get institutions: {}", e))?;
    Ok(visible_platforms(platforms, cfg!(feature = "connect-sync")))
}

/// Create an institution of the user's own (synced to other devices), or
/// return the one with that name.
#[tauri::command]
pub async fn create_institution(name: String, state: ConnectAccess) -> Result<Platform, String> {
    let context = state.context()?;
    context
        .sync_service()
        .create_platform(&name)
        .await
        .map_err(|e| e.to_string())
}

/// Rename an institution of the user's own.
#[tauri::command]
pub async fn rename_institution(
    id: String,
    name: String,
    state: ConnectAccess,
) -> Result<Platform, String> {
    let context = state.context()?;
    context
        .sync_service()
        .rename_platform(&id, &name)
        .await
        .map_err(|e| e.to_string())
}

/// Delete an institution of the user's own; its accounts stay without one.
#[tauri::command]
pub async fn delete_institution(id: String, state: ConnectAccess) -> Result<(), String> {
    let context = state.context()?;
    context
        .sync_service()
        .delete_platform(&id)
        .await
        .map_err(|e| e.to_string())
}
