//! Institutions in the local database. They are listed and created without
//! Connect, so these routes are in every build.

use std::sync::Arc;

use crate::{
    error::{ApiError, ApiResult},
    main_lib::AppState,
};
use axum::{routing::get, Json, Router};
use serde::Deserialize;
use tracing::info;
use wealthfolio_connect::platform::USER_INSTITUTION_KIND;

/// Get all platforms from local database
async fn get_platforms(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<Vec<wealthfolio_connect::Platform>>> {
    info!("[Connect] Getting platforms from local database...");

    let mut platforms = state
        .connect_sync_service
        .get_platforms()
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    // Without Connect, only the institutions the user created are listed.
    if !crate::features::connect_sync_enabled() {
        platforms.retain(|platform| platform.kind == USER_INSTITUTION_KIND);
    }

    info!("[Connect] Found {} platforms", platforms.len());
    Ok(Json(platforms))
}

#[derive(Deserialize)]
struct CreatePlatformBody {
    name: String,
}

/// Create an institution of the user's own (synced to other devices), or
/// return the one with that name.
async fn create_platform(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<CreatePlatformBody>,
) -> ApiResult<Json<wealthfolio_connect::Platform>> {
    Ok(Json(
        state
            .connect_sync_service
            .create_platform(&body.name)
            .await?,
    ))
}

pub fn router<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route(
            "/connect/platforms",
            get(get_platforms).post(create_platform),
        )
        .route_layer(axum::middleware::from_fn(crate::profiles::admit_connect))
}
