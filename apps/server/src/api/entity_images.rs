use std::sync::Arc;

use crate::{error::ApiResult, main_lib::AppState};
use axum::{extract::Path, http::StatusCode, routing::get, Json, Router};
use wealthfolio_core::entity_images::{
    EntityImage, EntityImageKey, EntityImageSummary, SetEntityImage,
};

async fn list_entity_images(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<Vec<EntityImageSummary>>> {
    Ok(Json(state.entity_image_service.list_images()?))
}

async fn get_entity_image(
    Path((entity_type, role, entity_id)): Path<(String, String, String)>,
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<Option<EntityImage>>> {
    let key = EntityImageKey::parse(&entity_type, &entity_id, &role)?;
    Ok(Json(state.entity_image_service.get_image(&key)?))
}

async fn set_entity_image(
    Path((entity_type, role, entity_id)): Path<(String, String, String)>,
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(payload): Json<SetEntityImage>,
) -> ApiResult<Json<EntityImage>> {
    let key = EntityImageKey::parse(&entity_type, &entity_id, &role)?;
    Ok(Json(
        state.entity_image_service.set_image(&key, payload).await?,
    ))
}

async fn delete_entity_image(
    Path((entity_type, role, entity_id)): Path<(String, String, String)>,
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<StatusCode> {
    let key = EntityImageKey::parse(&entity_type, &entity_id, &role)?;
    state.entity_image_service.delete_image(&key).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub fn router<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route("/entity-images", get(list_entity_images))
        .route(
            "/entity-images/{entity_type}/{role}/{entity_id}",
            get(get_entity_image)
                .put(set_entity_image)
                .delete(delete_entity_image),
        )
}
