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

/// Get all institutions from local database
async fn get_institutions(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<Vec<wealthfolio_connect::Platform>>> {
    info!("Getting institutions from local database...");

    let mut platforms = state
        .connect_sync_service
        .get_platforms()
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    // Without Connect, only the institutions the user created are listed.
    if !crate::features::connect_sync_enabled() {
        platforms.retain(|platform| platform.kind == USER_INSTITUTION_KIND);
    }

    info!("Found {} institutions", platforms.len());
    Ok(Json(platforms))
}

#[derive(Deserialize)]
struct CreateInstitutionBody {
    name: String,
}

/// Create an institution of the user's own (synced to other devices), or
/// return the one with that name.
async fn create_institution(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<CreateInstitutionBody>,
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
            "/institutions",
            get(get_institutions).post(create_institution),
        )
        .route_layer(axum::middleware::from_fn(crate::profiles::admit_connect))
}
