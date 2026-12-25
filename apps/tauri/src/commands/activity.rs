use crate::profiles::ProfileAccess;
use std::collections::HashMap;

use log::debug;
use wealthfolio_core::activities::{
    Activity, ActivityBulkMutationRequest, ActivityBulkMutationResult, ActivityImport,
    ActivitySearchResponse, ActivitySplitEffect, ActivityUpdate, ConvertToTransferRequest,
    GenericMapperConfig, ImportActivitiesResult, ImportAssetCandidate, ImportAssetPreviewItem,
    ImportMappingData, ImportTemplateData, InternalTransferPairRequest,
    InternalTransferPairResponse, InterpretStatementRequest, InterpretedStatement,
    LinkTransferPairsResult, NewActivity, ParseConfig, ParsedStatement, Sort, SuppressedActivity,
    TransferMatchCandidate, TransferMatchCandidateRequest, TransferMatchReview,
    TransferPairLinkRequest,
};
use wealthfolio_core::health::HealthServiceTrait;
use wealthfolio_core::utils::time_utils::{
    local_date_range_utc_bounds, parse_user_timezone_or_default,
};

#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn search_activities(
    page: i64,                                 // Page number, 0-based
    page_size: i64,                            // Number of items per page
    account_id_filter: Option<Vec<String>>,    // Optional account_id filter
    activity_type_filter: Option<Vec<String>>, // Optional activity_type filter
    asset_id_keyword: Option<String>,          // Optional asset_id keyword for search
    sort: Option<Sort>,
    needs_review_filter: Option<bool>, // Optional needs_review filter for pending review
    date_from: Option<String>,         // Optional start date filter (YYYY-MM-DD, inclusive)
    date_to: Option<String>,           // Optional end date filter (YYYY-MM-DD, inclusive)
    instrument_type_filter: Option<Vec<String>>, // Optional instrument_type filter
    activity_id_filter: Option<Vec<String>>, // Optional exact activity-id filter
    asset_id_filter: Option<Vec<String>>, // Optional exact asset-id filter
    include_cash_balances: Option<bool>, // Cash balance after each row, for one cash account
    state: ProfileAccess,
) -> Result<ActivitySearchResponse, String> {
    let context = state.context()?;
    debug!("Search activities... {}, {}", page, page_size);

    // Parse date strings to NaiveDate
    let date_from_parsed = date_from
        .map(|s| chrono::NaiveDate::parse_from_str(&s, "%Y-%m-%d"))
        .transpose()
        .map_err(|e| format!("Invalid date_from format: {}", e))?;
    let date_to_parsed = date_to
        .map(|s| chrono::NaiveDate::parse_from_str(&s, "%Y-%m-%d"))
        .transpose()
        .map_err(|e| format!("Invalid date_to format: {}", e))?;
    let timezone = context.get_timezone();
    let tz = parse_user_timezone_or_default(&timezone);
    let (date_from_utc, date_to_utc_exclusive) =
        local_date_range_utc_bounds(date_from_parsed, date_to_parsed, tz)
            .map_err(|e| e.to_string())?;

    let activity_service = context.activity_service();
    let mut response = activity_service.search_activities_in_utc_range(
        page,
        page_size,
        account_id_filter,
        activity_type_filter,
        asset_id_keyword,
        sort,
        needs_review_filter,
        date_from_utc,
        date_to_utc_exclusive,
        instrument_type_filter,
        activity_id_filter,
        asset_id_filter,
    )?;
    if include_cash_balances.unwrap_or(false) {
        activity_service.attach_cash_balances(&mut response).await?;
    }
    Ok(response)
}

#[tauri::command]
pub async fn create_activity(
    activity: NewActivity,
    state: ProfileAccess,
) -> Result<Activity, String> {
    let context = state.context()?;
    debug!("Creating activity...");
    // Domain events handle recalculation and asset enrichment automatically
    let created = context
        .activity_service()
        .create_activity(activity)
        .await
        .map_err(String::from)?;
    context.health_service().clear_cache().await;
    Ok(created)
}

#[tauri::command]
pub async fn review_activity_split_effects(
    activities: Vec<ActivityUpdate>,
    state: ProfileAccess,
) -> Result<Vec<Vec<ActivitySplitEffect>>, String> {
    state
        .context()?
        .activity_service()
        .review_activity_split_effects_batch(activities)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn review_internal_transfer_pair_split_effects(
    request: InternalTransferPairRequest,
    state: ProfileAccess,
) -> Result<Vec<ActivitySplitEffect>, String> {
    state
        .context()?
        .activity_service()
        .review_internal_transfer_pair_split_effects(request)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn update_activity(
    activity: ActivityUpdate,
    state: ProfileAccess,
) -> Result<Activity, String> {
    let context = state.context()?;
    debug!("Updating activity...");
    // Domain events handle recalculation and asset enrichment automatically
    let updated = context
        .activity_service()
        .update_activity(activity)
        .await
        .map_err(String::from)?;
    context.health_service().clear_cache().await;
    Ok(updated)
}

#[tauri::command]
pub async fn delete_activity(
    activity_id: String,
    state: ProfileAccess,
) -> Result<Activity, String> {
    let context = state.context()?;
    debug!("Deleting activity...");
    // Domain events handle recalculation automatically
    let deleted = context
        .activity_service()
        .delete_activity(activity_id)
        .await
        .map_err(|e| e.to_string())?;
    context.health_service().clear_cache().await;
    Ok(deleted)
}

#[tauri::command]
pub async fn list_suppressed_activities(
    account_ids: Option<Vec<String>>,
    state: ProfileAccess,
) -> Result<Vec<SuppressedActivity>, String> {
    let context = state.context()?;
    debug!("Listing suppressed activities...");
    context
        .activity_service()
        .list_suppressed_activities(account_ids)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn restore_suppressed_activities(
    deletion_ids: Vec<String>,
    state: ProfileAccess,
) -> Result<Vec<Activity>, String> {
    let context = state.context()?;
    debug!("Restoring suppressed activities...");
    let restored = context
        .activity_service()
        .restore_suppressed_activities(deletion_ids)
        .await
        .map_err(|e| e.to_string())?;
    context.health_service().clear_cache().await;
    Ok(restored)
}

#[tauri::command]
pub async fn get_transfer_pair_for_activity(
    activity_id: String,
    state: ProfileAccess,
) -> Result<Option<InternalTransferPairResponse>, String> {
    let context = state.context()?;
    debug!("Getting transfer pair...");
    context
        .activity_service()
        .get_transfer_pair_for_activity(activity_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn find_transfer_match_candidates(
    request: TransferMatchCandidateRequest,
    state: ProfileAccess,
) -> Result<Vec<TransferMatchCandidate>, String> {
    let context = state.context()?;
    debug!("Finding transfer match candidates...");
    context
        .activity_service()
        .find_transfer_match_candidates(request)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn review_transfer_matches(state: ProfileAccess) -> Result<TransferMatchReview, String> {
    debug!("Reviewing transfer matches...");
    state
        .context()?
        .activity_service()
        .review_transfer_matches()
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn save_internal_transfer_pair(
    request: InternalTransferPairRequest,
    state: ProfileAccess,
) -> Result<InternalTransferPairResponse, String> {
    let context = state.context()?;
    debug!("Saving internal transfer pair...");
    let pair = context
        .activity_service()
        .save_internal_transfer_pair(request)
        .await
        .map_err(String::from)?;
    context.health_service().clear_cache().await;
    Ok(pair)
}

#[tauri::command]
pub async fn review_convert_to_transfer_split_effects(
    request: ConvertToTransferRequest,
    state: ProfileAccess,
) -> Result<Vec<ActivitySplitEffect>, String> {
    state
        .context()?
        .activity_service()
        .review_convert_to_transfer_split_effects(request)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn convert_to_internal_transfer(
    request: ConvertToTransferRequest,
    state: ProfileAccess,
) -> Result<InternalTransferPairResponse, String> {
    let context = state.context()?;
    debug!("Converting activity into an internal transfer...");
    let pair = context
        .activity_service()
        .convert_to_internal_transfer(request)
        .await
        .map_err(String::from)?;
    context.health_service().clear_cache().await;
    Ok(pair)
}

#[tauri::command]
pub async fn link_transfer_activities(
    activity_a_id: String,
    activity_b_id: String,
    state: ProfileAccess,
) -> Result<(Activity, Activity), String> {
    let context = state.context()?;
    debug!("Linking transfer activities...");
    // Domain events handle recalculation automatically
    let pair = context
        .activity_service()
        .link_transfer_activities(activity_a_id, activity_b_id)
        .await
        .map_err(|e| e.to_string())?;
    context.health_service().clear_cache().await;
    Ok(pair)
}

#[tauri::command]
pub async fn link_transfer_pairs(
    pairs: Vec<TransferPairLinkRequest>,
    state: ProfileAccess,
) -> Result<LinkTransferPairsResult, String> {
    let context = state.context()?;
    debug!("Linking transfer pairs...");
    // Domain events handle recalculation automatically
    let result = context
        .activity_service()
        .link_transfer_pairs(pairs)
        .await
        .map_err(|e| e.to_string())?;
    if !result.linked.is_empty() {
        context.health_service().clear_cache().await;
    }
    Ok(result)
}

#[tauri::command]
pub async fn unlink_transfer_activities(
    activity_a_id: String,
    activity_b_id: String,
    state: ProfileAccess,
) -> Result<(Activity, Activity), String> {
    let context = state.context()?;
    debug!("Unlinking transfer activities...");
    // Domain events handle recalculation automatically
    let pair = context
        .activity_service()
        .unlink_transfer_activities(activity_a_id, activity_b_id)
        .await
        .map_err(|e| e.to_string())?;
    context.health_service().clear_cache().await;
    Ok(pair)
}

#[tauri::command]
pub async fn save_activities(
    request: ActivityBulkMutationRequest,
    state: ProfileAccess,
) -> Result<ActivityBulkMutationResult, String> {
    let context = state.context()?;
    let create_count = request.creates.len();
    let update_count = request.updates.len();
    let delete_count = request.delete_ids.len();
    debug!(
        "Bulk activity mutation request: {} creates, {} updates, {} deletes",
        create_count, update_count, delete_count
    );

    // Domain events handle recalculation and asset enrichment automatically
    let result = context
        .activity_service()
        .bulk_mutate_activities(request)
        .await
        .map_err(String::from)?;
    context.health_service().clear_cache().await;
    Ok(result)
}

#[tauri::command]
pub async fn get_account_import_mapping(
    account_id: String,
    context_kind: String,
    state: ProfileAccess,
) -> Result<ImportMappingData, String> {
    let context = state.context()?;
    debug!("Getting import mapping for account: {}", account_id);
    Ok(context
        .activity_service()
        .get_import_mapping(account_id, context_kind)?)
}

#[tauri::command]
pub async fn save_account_import_mapping(
    mapping: ImportMappingData,
    state: ProfileAccess,
) -> Result<ImportMappingData, String> {
    let context = state.context()?;
    debug!("Saving import mapping for account: {}", mapping.account_id);
    context
        .activity_service()
        .save_import_mapping(mapping)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn link_account_template(
    account_id: String,
    template_id: String,
    context_kind: String,
    state: ProfileAccess,
) -> Result<(), String> {
    let context = state.context()?;
    debug!("Linking account {} to template {}", account_id, template_id);
    context
        .activity_service()
        .link_account_template(account_id, template_id, context_kind)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn list_import_templates(
    state: ProfileAccess,
) -> Result<Vec<ImportTemplateData>, String> {
    let context = state.context()?;
    Ok(context.activity_service().list_import_templates()?)
}

#[tauri::command]
pub async fn get_import_template(
    id: String,
    state: ProfileAccess,
) -> Result<ImportTemplateData, String> {
    let context = state.context()?;
    Ok(context.activity_service().get_import_template(id)?)
}

#[tauri::command]
pub async fn save_import_template(
    template: ImportTemplateData,
    state: ProfileAccess,
) -> Result<ImportTemplateData, String> {
    let context = state.context()?;
    context
        .activity_service()
        .save_import_template(template)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn delete_import_template(id: String, state: ProfileAccess) -> Result<(), String> {
    let context = state.context()?;
    context
        .activity_service()
        .delete_import_template(id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn check_activities_import(
    activities: Vec<ActivityImport>,
    state: ProfileAccess,
) -> Result<Vec<ActivityImport>, String> {
    let context = state.context()?;
    debug!("Checking activities import for {} rows", activities.len());
    let result = context
        .activity_service()
        .check_activities_import(activities)
        .await?;
    Ok(result)
}

#[tauri::command]
pub async fn preview_import_assets(
    candidates: Vec<ImportAssetCandidate>,
    state: ProfileAccess,
) -> Result<Vec<ImportAssetPreviewItem>, String> {
    let context = state.context()?;
    let result = context
        .activity_service()
        .preview_import_assets(candidates)
        .await?;
    Ok(result)
}

#[tauri::command]
pub async fn import_activities(
    activities: Vec<ActivityImport>,
    state: ProfileAccess,
) -> Result<ImportActivitiesResult, String> {
    let context = state.context()?;
    debug!("Importing {} activities", activities.len());
    // Domain events handle recalculation and asset enrichment automatically
    let result = context
        .activity_service()
        .import_activities(activities)
        .await
        .map_err(String::from)?;
    context.health_service().clear_cache().await;
    Ok(result)
}

#[tauri::command]
pub async fn check_existing_duplicates(
    idempotency_keys: Vec<String>,
    state: ProfileAccess,
) -> Result<HashMap<String, String>, String> {
    let context = state.context()?;
    debug!(
        "Checking for existing duplicates with {} idempotency keys",
        idempotency_keys.len()
    );
    context
        .activity_service()
        .check_existing_duplicates(idempotency_keys)
        .map_err(|e| e.to_string())
}

/// Interprets a statement file with the import template's mapping, or with
/// the named built-in importer. Reads nothing from the profile and writes
/// nothing.
#[tauri::command]
pub async fn interpret_statement(
    content: Vec<u8>,
    parse_config: ParseConfig,
    mapping: GenericMapperConfig,
    importer: Option<String>,
    timezone: Option<String>,
) -> Result<InterpretedStatement, String> {
    // Parsing a large file would hold an async worker and stall other commands.
    tauri::async_runtime::spawn_blocking(move || {
        wealthfolio_core::activities::interpret_statement(
            &content,
            InterpretStatementRequest {
                parse_config,
                mapping,
                importer,
                timezone,
            },
        )
    })
    .await
    .map_err(|e| format!("Statement interpret task failed: {e}"))?
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn parse_statement(
    content: Vec<u8>,
    config: ParseConfig,
    state: ProfileAccess,
) -> Result<ParsedStatement, String> {
    let context = state.context()?;
    debug!(
        "Parsing CSV with {} bytes, config: {:?}",
        content.len(),
        config
    );
    let activity_service = context.activity_service();
    tauri::async_runtime::spawn_blocking(move || {
        activity_service.parse_statement(&content, &config)
    })
    .await
    .map_err(|e| format!("Statement parse task failed: {e}"))?
    .map_err(|e| {
        debug!("CSV parse error: {}", e);
        String::from(e)
    })
}
