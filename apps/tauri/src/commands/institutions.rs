//! Institutions in the local database. They are listed and created without
//! Connect, so these commands are in every build.

use crate::profiles::ConnectAccess;
use wealthfolio_connect::{platform::USER_INSTITUTION_KIND, Platform};

/// Get all institutions
#[tauri::command]
pub async fn get_institutions(state: ConnectAccess) -> Result<Vec<Platform>, String> {
    let context = state.context()?;
    let mut platforms = context
        .sync_service()
        .get_platforms()
        .map_err(|e| format!("Failed to get institutions: {}", e))?;
    // Without Connect, only the institutions the user created are listed.
    if !cfg!(feature = "connect-sync") {
        platforms.retain(|platform| platform.kind == USER_INSTITUTION_KIND);
    }
    Ok(platforms)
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
