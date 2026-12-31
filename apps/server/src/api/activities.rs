use std::collections::HashMap;
use std::sync::Arc;

use crate::{error::ApiResult, main_lib::AppState};
use axum::{
    extract::{DefaultBodyLimit, Multipart, Path, Query},
    routing::{delete, get, post},
    Json, Router,
};
use wealthfolio_core::activities::{
    import_type, Activity, ActivityBulkMutationRequest, ActivityBulkMutationResult, ActivityImport,
    ActivitySearchResponse, ActivitySplitEffect, ActivityUpdate, ConvertToTransferRequest,
    ImportActivitiesResult, ImportAssetCandidate, ImportAssetPreviewItem, ImportMappingData,
    ImportTemplateData, InternalTransferPairRequest, InternalTransferPairResponse,
    InterpretStatementRequest, InterpretedStatement, LinkTransferPairsResult, NewActivity,
    ParseConfig, ParsedStatement, SuppressedActivity, TransferMatchCandidate,
    TransferMatchCandidateRequest, TransferMatchReview, TransferPairLinkRequest,
};
use wealthfolio_core::utils::time_utils::{
    local_date_range_utc_bounds, parse_user_timezone_or_default,
};

use super::shared::parse_date_optional;

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum SortWrapper {
    One(wealthfolio_core::activities::Sort),
    Many(Vec<wealthfolio_core::activities::Sort>),
}

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum StringOrVec {
    One(String),
    Many(Vec<String>),
}

#[derive(serde::Deserialize)]
struct ActivitySearchBody {
    page: i64,
    #[serde(rename = "pageSize")]
    page_size: i64,
    #[serde(rename = "accountIdFilter")]
    account_id_filter: Option<StringOrVec>,
    #[serde(rename = "activityTypeFilter")]
    activity_type_filter: Option<StringOrVec>,
    #[serde(rename = "assetIdKeyword")]
    asset_id_keyword: Option<String>,
    // Allow addons to pass either a single sort or an array (we pick the first)
    sort: Option<SortWrapper>,
    #[serde(rename = "needsReviewFilter")]
    needs_review_filter: Option<bool>,
    #[serde(rename = "dateFrom")]
    date_from: Option<String>, // YYYY-MM-DD format
    #[serde(rename = "dateTo")]
    date_to: Option<String>, // YYYY-MM-DD format
    #[serde(rename = "instrumentTypeFilter")]
    instrument_type_filter: Option<StringOrVec>,
    #[serde(rename = "activityIdFilter")]
    activity_id_filter: Option<StringOrVec>,
    #[serde(rename = "assetIdFilter")]
    asset_id_filter: Option<StringOrVec>,
    /// Cash balance after each row, for one cash or credit-card account.
    #[serde(rename = "includeCashBalances")]
    include_cash_balances: Option<bool>,
}

async fn search_activities(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<ActivitySearchBody>,
) -> ApiResult<Json<ActivitySearchResponse>> {
    // Normalize sort to a single value if provided
    let sort_normalized: Option<wealthfolio_core::activities::Sort> = match body.sort {
        Some(SortWrapper::One(s)) => Some(s),
        Some(SortWrapper::Many(v)) => v.into_iter().next(),
        None => None,
    };
    let account_ids: Option<Vec<String>> = match body.account_id_filter {
        Some(StringOrVec::One(s)) => Some(vec![s]),
        Some(StringOrVec::Many(v)) => Some(v),
        None => None,
    };
    let types: Option<Vec<String>> = match body.activity_type_filter {
        Some(StringOrVec::One(s)) => Some(vec![s]),
        Some(StringOrVec::Many(v)) => Some(v),
        None => None,
    };
    let instrument_types: Option<Vec<String>> = match body.instrument_type_filter {
        Some(StringOrVec::One(s)) => Some(vec![s]),
        Some(StringOrVec::Many(v)) => Some(v),
        None => None,
    };
    let activity_ids: Option<Vec<String>> = match body.activity_id_filter {
        Some(StringOrVec::One(s)) => Some(vec![s]),
        Some(StringOrVec::Many(v)) => Some(v),
        None => None,
    };
    let asset_ids: Option<Vec<String>> = match body.asset_id_filter {
        Some(StringOrVec::One(s)) => Some(vec![s]),
        Some(StringOrVec::Many(v)) => Some(v),
        None => None,
    };
    // Parse date filters
    let date_from_parsed = parse_date_optional(body.date_from, "dateFrom")?;
    let date_to_parsed = parse_date_optional(body.date_to, "dateTo")?;
    let timezone = state
        .timezone
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    let tz = parse_user_timezone_or_default(&timezone);
    let (date_from_utc, date_to_utc_exclusive) =
        local_date_range_utc_bounds(date_from_parsed, date_to_parsed, tz)?;

    let mut resp = state.activity_service.search_activities_in_utc_range(
        body.page,
        body.page_size,
        account_ids,
        types,
        body.asset_id_keyword,
        sort_normalized,
        body.needs_review_filter,
        date_from_utc,
        date_to_utc_exclusive,
        instrument_types,
        activity_ids,
        asset_ids,
    )?;
    if body.include_cash_balances.unwrap_or(false) {
        state
            .activity_service
            .attach_cash_balances(&mut resp)
            .await?;
    }
    Ok(Json(resp))
}

async fn create_activity(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(activity): Json<NewActivity>,
) -> ApiResult<Json<Activity>> {
    let created = state.activity_service.create_activity(activity).await?;
    state.health_service.clear_cache().await;

    // Domain events handle asset enrichment and portfolio recalculation
    Ok(Json(created))
}

async fn review_activity_split_effects(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(activities): Json<Vec<ActivityUpdate>>,
) -> ApiResult<Json<Vec<Vec<ActivitySplitEffect>>>> {
    Ok(Json(
        state
            .activity_service
            .review_activity_split_effects_batch(activities)?,
    ))
}

async fn review_internal_transfer_pair_split_effects(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(request): Json<InternalTransferPairRequest>,
) -> ApiResult<Json<Vec<ActivitySplitEffect>>> {
    Ok(Json(
        state
            .activity_service
            .review_internal_transfer_pair_split_effects(request)
            .await?,
    ))
}

async fn update_activity(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(activity): Json<ActivityUpdate>,
) -> ApiResult<Json<Activity>> {
    let updated = state.activity_service.update_activity(activity).await?;
    state.health_service.clear_cache().await;
    // Domain events handle asset enrichment and portfolio recalculation
    Ok(Json(updated))
}

async fn save_activities(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(request): Json<ActivityBulkMutationRequest>,
) -> ApiResult<Json<ActivityBulkMutationResult>> {
    let result = state
        .activity_service
        .bulk_mutate_activities(request)
        .await?;
    state.health_service.clear_cache().await;
    // Domain events handle asset enrichment and portfolio recalculation
    Ok(Json(result))
}

async fn delete_activity(
    Path(id): Path<String>,
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<Activity>> {
    let deleted = state.activity_service.delete_activity(id).await?;
    state.health_service.clear_cache().await;
    // Domain events handle portfolio recalculation
    Ok(Json(deleted))
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct SuppressedActivityQuery {
    account_ids: Option<String>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct RestoreSuppressedActivitiesRequest {
    deletion_ids: Vec<String>,
}

async fn list_suppressed_activities(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Query(query): Query<SuppressedActivityQuery>,
) -> ApiResult<Json<Vec<SuppressedActivity>>> {
    let account_ids = query.account_ids.map(|ids| {
        ids.split(',')
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_string)
            .collect::<Vec<_>>()
    });
    let suppressed = state
        .activity_service
        .list_suppressed_activities(account_ids)?;
    Ok(Json(suppressed))
}

async fn restore_suppressed_activities(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(request): Json<RestoreSuppressedActivitiesRequest>,
) -> ApiResult<Json<Vec<Activity>>> {
    let restored = state
        .activity_service
        .restore_suppressed_activities(request.deletion_ids)
        .await?;
    state.health_service.clear_cache().await;
    Ok(Json(restored))
}

async fn get_transfer_pair_for_activity(
    Path(id): Path<String>,
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<Option<InternalTransferPairResponse>>> {
    let pair = state.activity_service.get_transfer_pair_for_activity(id)?;
    Ok(Json(pair))
}

async fn find_transfer_match_candidates(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(request): Json<TransferMatchCandidateRequest>,
) -> ApiResult<Json<Vec<TransferMatchCandidate>>> {
    let candidates = state
        .activity_service
        .find_transfer_match_candidates(request)?;
    Ok(Json(candidates))
}

async fn review_transfer_matches(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<TransferMatchReview>> {
    Ok(Json(
        state.activity_service.review_transfer_matches().await?,
    ))
}

async fn save_internal_transfer_pair(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(request): Json<InternalTransferPairRequest>,
) -> ApiResult<Json<InternalTransferPairResponse>> {
    let pair = state
        .activity_service
        .save_internal_transfer_pair(request)
        .await?;
    state.health_service.clear_cache().await;
    Ok(Json(pair))
}

async fn review_convert_to_transfer_split_effects(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(request): Json<ConvertToTransferRequest>,
) -> ApiResult<Json<Vec<ActivitySplitEffect>>> {
    Ok(Json(
        state
            .activity_service
            .review_convert_to_transfer_split_effects(request)
            .await?,
    ))
}

async fn convert_to_internal_transfer(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(request): Json<ConvertToTransferRequest>,
) -> ApiResult<Json<InternalTransferPairResponse>> {
    let pair = state
        .activity_service
        .convert_to_internal_transfer(request)
        .await?;
    state.health_service.clear_cache().await;
    Ok(Json(pair))
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct LinkTransferActivitiesBody {
    activity_a_id: String,
    activity_b_id: String,
}

async fn link_transfer_activities(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<LinkTransferActivitiesBody>,
) -> ApiResult<Json<(Activity, Activity)>> {
    let pair = state
        .activity_service
        .link_transfer_activities(body.activity_a_id, body.activity_b_id)
        .await?;
    state.health_service.clear_cache().await;
    // Domain events handle portfolio recalculation
    Ok(Json(pair))
}

#[derive(serde::Deserialize)]
struct LinkTransferPairsBody {
    pairs: Vec<TransferPairLinkRequest>,
}

async fn link_transfer_pairs(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<LinkTransferPairsBody>,
) -> ApiResult<Json<LinkTransferPairsResult>> {
    let result = state
        .activity_service
        .link_transfer_pairs(body.pairs)
        .await?;
    if !result.linked.is_empty() {
        state.health_service.clear_cache().await;
    }
    // Domain events handle portfolio recalculation
    Ok(Json(result))
}

async fn unlink_transfer_activities(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<LinkTransferActivitiesBody>,
) -> ApiResult<Json<(Activity, Activity)>> {
    let pair = state
        .activity_service
        .unlink_transfer_activities(body.activity_a_id, body.activity_b_id)
        .await?;
    state.health_service.clear_cache().await;
    // Domain events handle portfolio recalculation
    Ok(Json(pair))
}

#[derive(serde::Deserialize)]
struct ImportCheckBody {
    activities: Vec<ActivityImport>,
}

async fn check_activities_import(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<ImportCheckBody>,
) -> ApiResult<Json<Vec<ActivityImport>>> {
    let res = state
        .activity_service
        .check_activities_import(body.activities)
        .await?;
    Ok(Json(res))
}

#[derive(serde::Deserialize)]
struct ImportBody {
    activities: Vec<ActivityImport>,
}

async fn import_activities(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<ImportBody>,
) -> ApiResult<Json<ImportActivitiesResult>> {
    let result = state
        .activity_service
        .import_activities(body.activities)
        .await?;
    state.health_service.clear_cache().await;
    // Domain events handle asset enrichment and portfolio recalculation
    Ok(Json(result))
}

#[derive(serde::Deserialize)]
struct AssetPreviewBody {
    candidates: Vec<ImportAssetCandidate>,
}

async fn preview_import_assets(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<AssetPreviewBody>,
) -> ApiResult<Json<Vec<ImportAssetPreviewItem>>> {
    let result = state
        .activity_service
        .preview_import_assets(body.candidates)
        .await?;
    Ok(Json(result))
}

#[derive(serde::Deserialize)]
struct MappingQuery {
    #[serde(rename = "accountId")]
    account_id: String,
    #[serde(rename = "contextKind", default = "default_activity_context_kind")]
    context_kind: String,
}

fn default_activity_context_kind() -> String {
    import_type::ACTIVITY.to_string()
}

async fn get_account_import_mapping(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Query(q): Query<MappingQuery>,
) -> ApiResult<Json<ImportMappingData>> {
    let res = state
        .activity_service
        .get_import_mapping(q.account_id, q.context_kind)?;
    Ok(Json(res))
}

#[derive(serde::Deserialize)]
struct SaveMappingBody {
    mapping: ImportMappingData,
}

async fn save_account_import_mapping(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<SaveMappingBody>,
) -> ApiResult<Json<ImportMappingData>> {
    let res = state
        .activity_service
        .save_import_mapping(body.mapping)
        .await?;
    Ok(Json(res))
}

async fn list_import_templates(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<Vec<ImportTemplateData>>> {
    Ok(Json(state.activity_service.list_import_templates()?))
}

#[derive(serde::Deserialize)]
struct ImportTemplateQuery {
    id: String,
}

async fn get_import_template(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Query(q): Query<ImportTemplateQuery>,
) -> ApiResult<Json<ImportTemplateData>> {
    Ok(Json(state.activity_service.get_import_template(q.id)?))
}

#[derive(serde::Deserialize)]
struct SaveImportTemplateBody {
    template: ImportTemplateData,
}

async fn save_import_template(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<SaveImportTemplateBody>,
) -> ApiResult<Json<ImportTemplateData>> {
    let result = state
        .activity_service
        .save_import_template(body.template)
        .await?;
    Ok(Json(result))
}

async fn delete_import_template(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Query(q): Query<ImportTemplateQuery>,
) -> ApiResult<Json<serde_json::Value>> {
    state.activity_service.delete_import_template(q.id).await?;
    Ok(Json(serde_json::json!({ "success": true })))
}

#[derive(serde::Deserialize)]
struct LinkAccountTemplateBody {
    #[serde(rename = "accountId")]
    account_id: String,
    #[serde(rename = "templateId")]
    template_id: String,
    #[serde(rename = "contextKind", default = "default_activity_context_kind")]
    context_kind: String,
}

async fn link_account_template(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<LinkAccountTemplateBody>,
) -> ApiResult<Json<serde_json::Value>> {
    state
        .activity_service
        .link_account_template(body.account_id, body.template_id, body.context_kind)
        .await?;
    Ok(Json(serde_json::json!({ "success": true })))
}

#[derive(serde::Deserialize)]
struct CheckDuplicatesBody {
    #[serde(rename = "idempotencyKeys")]
    idempotency_keys: Vec<String>,
}

#[derive(serde::Serialize)]
struct CheckDuplicatesResponse {
    duplicates: HashMap<String, String>,
}

async fn check_existing_duplicates(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<CheckDuplicatesBody>,
) -> ApiResult<Json<CheckDuplicatesResponse>> {
    let duplicates = state
        .activity_service
        .check_existing_duplicates(body.idempotency_keys)?;
    Ok(Json(CheckDuplicatesResponse { duplicates }))
}

async fn parse_statement_endpoint(
    axum::Extension(_state): axum::Extension<Arc<AppState>>,
    mut multipart: Multipart,
) -> ApiResult<Json<ParsedStatement>> {
    let mut file_content: Option<Vec<u8>> = None;
    let mut config = ParseConfig::default();

    while let Some(field) = multipart.next_field().await.map_err(|e| {
        crate::error::ApiError::BadRequest(format!("Failed to read multipart field: {}", e))
    })? {
        let name = field.name().unwrap_or("").to_string();
        match name.as_str() {
            "file" => {
                file_content = Some(
                    field
                        .bytes()
                        .await
                        .map_err(|e| {
                            crate::error::ApiError::BadRequest(format!(
                                "Failed to read file content: {}",
                                e
                            ))
                        })?
                        .to_vec(),
                );
            }
            "config" => {
                let config_bytes = field.bytes().await.map_err(|e| {
                    crate::error::ApiError::BadRequest(format!("Failed to read config: {}", e))
                })?;
                config = serde_json::from_slice(&config_bytes).map_err(|e| {
                    crate::error::ApiError::BadRequest(format!("Invalid config JSON: {}", e))
                })?;
            }
            _ => {}
        }
    }

    let content = file_content.ok_or_else(|| {
        crate::error::ApiError::BadRequest("Missing file in multipart request".to_string())
    })?;

    // Parsing a large file would hold an async worker and stall other requests.
    let result = tokio::task::spawn_blocking(move || {
        wealthfolio_core::activities::parse_statement(&content, &config)
    })
    .await
    .map_err(|e| anyhow::anyhow!("Statement parse task failed: {}", e))??;
    Ok(Json(result))
}

/// Multipart, as `parse_statement_endpoint`: the statement in `file`, and the
/// rest of the request as JSON in `request`.
async fn interpret_statement_endpoint(
    mut multipart: Multipart,
) -> ApiResult<Json<InterpretedStatement>> {
    let bad_request = |message: String| crate::error::ApiError::BadRequest(message);
    let mut content: Option<Vec<u8>> = None;
    let mut request: Option<InterpretStatementRequest> = None;

    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| bad_request(format!("Failed to read multipart field: {}", e)))?
    {
        let name = field.name().unwrap_or("").to_string();
        let bytes = field
            .bytes()
            .await
            .map_err(|e| bad_request(format!("Failed to read field {}: {}", name, e)))?;
        match name.as_str() {
            "file" => content = Some(bytes.to_vec()),
            "request" => {
                request = Some(
                    serde_json::from_slice(&bytes)
                        .map_err(|e| bad_request(format!("Invalid request JSON: {}", e)))?,
                );
            }
            _ => {}
        }
    }

    let content =
        content.ok_or_else(|| bad_request("Missing file in multipart request".to_string()))?;
    let request =
        request.ok_or_else(|| bad_request("Missing request in multipart request".to_string()))?;
    let result = tokio::task::spawn_blocking(move || {
        wealthfolio_core::activities::interpret_statement(&content, request)
    })
    .await
    .map_err(|e| anyhow::anyhow!("Statement interpret task failed: {}", e))??;
    Ok(Json(result))
}

/// Imports send every row of a CSV in one request; axum's 2 MB default rejects
/// a few thousand rows with 413 Payload Too Large.
const IMPORT_BODY_LIMIT: usize = 64 * 1024 * 1024;

pub fn router<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route("/activities/search", post(search_activities))
        .route("/activities", post(create_activity).put(update_activity))
        .route("/activities/bulk", post(save_activities))
        .route(
            "/activities/split-effects",
            post(review_activity_split_effects),
        )
        .route(
            "/activities/transfer-pair/split-effects",
            post(review_internal_transfer_pair_split_effects),
        )
        .route("/activities/{id}", delete(delete_activity))
        .route("/activities/suppressed", get(list_suppressed_activities))
        .route(
            "/activities/suppressed/restore",
            post(restore_suppressed_activities),
        )
        .route(
            "/activities/{id}/transfer-pair",
            get(get_transfer_pair_for_activity),
        )
        .route(
            "/activities/transfer-pair",
            post(save_internal_transfer_pair),
        )
        .route(
            "/activities/convert-to-transfer",
            post(convert_to_internal_transfer),
        )
        .route(
            "/activities/convert-to-transfer/split-effects",
            post(review_convert_to_transfer_split_effects),
        )
        .route(
            "/activities/transfer-match-candidates",
            post(find_transfer_match_candidates),
        )
        .route("/activities/transfer-review", get(review_transfer_matches))
        .route("/activities/link", post(link_transfer_activities))
        .route("/activities/link-pairs", post(link_transfer_pairs))
        .route("/activities/unlink", post(unlink_transfer_activities))
        .route(
            "/activities/import/check",
            post(check_activities_import).layer(DefaultBodyLimit::max(IMPORT_BODY_LIMIT)),
        )
        .route(
            "/activities/import/assets/preview",
            post(preview_import_assets),
        )
        .route(
            "/activities/import",
            post(import_activities).layer(DefaultBodyLimit::max(IMPORT_BODY_LIMIT)),
        )
        .route(
            "/activities/import/parse",
            post(parse_statement_endpoint).layer(DefaultBodyLimit::max(IMPORT_BODY_LIMIT)),
        )
        .route(
            "/activities/import/interpret",
            post(interpret_statement_endpoint).layer(DefaultBodyLimit::max(IMPORT_BODY_LIMIT)),
        )
        .route(
            "/activities/import/mapping",
            get(get_account_import_mapping).post(save_account_import_mapping),
        )
        .route(
            "/activities/import/templates",
            get(list_import_templates)
                .post(save_import_template)
                .delete(delete_import_template),
        )
        .route(
            "/activities/import/templates/item",
            get(get_import_template),
        )
        .route(
            "/activities/import/templates/link",
            post(link_account_template),
        )
        .route(
            "/activities/import/check-duplicates",
            post(check_existing_duplicates),
        )
}
