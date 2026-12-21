//! Institutions in the local database. They are listed and edited without
//! Connect, so these routes are in every build.

use std::sync::Arc;

use crate::{
    error::{ApiError, ApiResult},
    main_lib::AppState,
};
use axum::{
    extract::Path,
    http::StatusCode,
    routing::{get, put},
    Json, Router,
};
use serde::Deserialize;
use tracing::info;
use wealthfolio_connect::platform::visible_platforms;

/// Get all institutions from local database
async fn get_institutions(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<Vec<wealthfolio_connect::Platform>>> {
    info!("Getting institutions from local database...");

    let platforms = state
        .connect_sync_service
        .get_platforms()
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let platforms = visible_platforms(platforms, crate::features::connect_sync_enabled());

    info!("Found {} institutions", platforms.len());
    Ok(Json(platforms))
}

#[derive(Deserialize)]
struct InstitutionBody {
    name: String,
}

/// Create an institution of the user's own (synced to other devices), or
/// return the one with that name.
async fn create_institution(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<InstitutionBody>,
) -> ApiResult<Json<wealthfolio_connect::Platform>> {
    Ok(Json(
        state
            .connect_sync_service
            .create_platform(&body.name)
            .await?,
    ))
}

/// Rename an institution of the user's own.
async fn rename_institution(
    Path(id): Path<String>,
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<InstitutionBody>,
) -> ApiResult<Json<wealthfolio_connect::Platform>> {
    Ok(Json(
        state
            .connect_sync_service
            .rename_platform(&id, &body.name)
            .await?,
    ))
}

/// Delete an institution of the user's own; its accounts stay without one.
async fn delete_institution(
    Path(id): Path<String>,
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<StatusCode> {
    state.connect_sync_service.delete_platform(&id).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub fn router<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route(
            "/institutions",
            get(get_institutions).post(create_institution),
        )
        .route(
            "/institutions/{id}",
            put(rename_institution).delete(delete_institution),
        )
        .route_layer(axum::middleware::from_fn(crate::profiles::admit_connect))
}
