use std::sync::Arc;

use axum::{
    extract::{Path, Query, RawQuery},
    routing::{delete, get, post, put},
    Json, Router,
};
use serde::Deserialize;

use crate::{
    error::{ApiError, ApiResult},
    main_lib::AppState,
};
use wealthfolio_core::activities::Activity;
use wealthfolio_spending::activity_assignments::ActivityTaxonomyAssignment;
use wealthfolio_spending::activity_splits::{ActivitySplit, NewActivitySplit};
use wealthfolio_spending::analytics::{
    EventSpendingSummary, EventSummariesRequest, MonthlyReport, ReportRequest,
};
use wealthfolio_spending::budget::{
    BudgetSnapshot, BudgetTarget, BudgetTargetInput, NewBudgetGroup, NewBudgetRolloverSetting,
    NewBudgetTarget, UpdateBudgetGroup,
};
use wealthfolio_spending::cash_activities::{
    AcceptedPayeeSuggestion, AppliedPayeeSuggestion, CashActivity, CashActivityFilter,
    CashActivitySearchRequest, CashActivitySearchResponse, PayeeSuggestion, PayeeUsage,
};
use wealthfolio_spending::categorization_rules::{
    CategorizationRule, CategorizationRunSummary, NewCategorizationRule, RuleOffer, RulePreview,
    UpdateCategorizationRule,
};
use wealthfolio_spending::events::{Event, EventType, NewEvent, NewEventType, UpdateEvent};
use wealthfolio_spending::insight::{SpendingInsight, SpendingInsightRequest};
use wealthfolio_spending::payees::{
    brands::{self, Brand},
    ClearedPayee, NewPayee, PayeeListItem, PayeeMatching, PayeeSummary, UpdatePayee,
};
use wealthfolio_spending::recurring::{
    NewSubscription, Subscription, SubscriptionsOverview, UpdateSubscription,
};
use wealthfolio_spending::settings::{SpendingSettings, SpendingSettingsUpdate};

const MAX_BULK_CATEGORY_ASSIGNMENTS: usize = 1_000;

async fn review_category_merge(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(request): Json<wealthfolio_spending::category_merge::CategoryMergeRequest>,
) -> ApiResult<Json<wealthfolio_spending::category_merge::CategoryMergeReview>> {
    Ok(Json(
        state
            .category_merge_service
            .review(request)
            .await
            .map_err(|error| match error.downcast::<wealthfolio_core::Error>() {
                Ok(error) => ApiError::Core(error),
                Err(error) => ApiError::Anyhow(error),
            })?,
    ))
}

async fn merge_category(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(request): Json<wealthfolio_spending::category_merge::CategoryMergeCommit>,
) -> ApiResult<Json<()>> {
    state
        .category_merge_service
        .commit(request)
        .await
        .map_err(|error| match error.downcast::<wealthfolio_core::Error>() {
            Ok(error) => ApiError::Core(error),
            Err(error) => ApiError::Anyhow(error),
        })?;
    Ok(Json(()))
}

async fn get_spending_settings(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<SpendingSettings>> {
    let s = state.spending_settings_service.get().await?;
    Ok(Json(s))
}

async fn update_spending_settings(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(payload): Json<SpendingSettingsUpdate>,
) -> ApiResult<Json<SpendingSettings>> {
    let (before, after) = state
        .spending_settings_service
        .update_with_previous(payload)
        .await?;

    // Newly-added accounts need a first-time categorize. Toggling `enabled`
    // false → true unfreezes the existing opted-in list, so we re-scan all
    // of it (rerun_all with only_uncategorized=true is idempotent).
    let just_enabled = !before.enabled && after.enabled;
    let to_categorize: Vec<String> = if just_enabled {
        after.account_ids.clone()
    } else if after.enabled {
        let before_set: std::collections::HashSet<&String> = before.account_ids.iter().collect();
        after
            .account_ids
            .iter()
            .filter(|id| !before_set.contains(id))
            .cloned()
            .collect()
    } else {
        Vec::new()
    };
    spawn_auto_categorize(&state, to_categorize, false);
    Ok(Json(after))
}

/// Fire-and-forget auto-categorize for direct (user-initiated) triggers.
/// See the Tauri counterpart in `apps/tauri/src/commands/spending.rs` for the
/// design rationale.
fn spawn_auto_categorize(state: &AppState, account_ids: Vec<String>, after_rule_change: bool) {
    if account_ids.is_empty() {
        return;
    }
    let rules_service = state.categorization_rules_service.clone();
    tokio::spawn(async move {
        let result = match after_rule_change {
            true => rules_service
                .rerun_after_rule_change(&account_ids)
                .await
                .map(Option::unwrap_or_default),
            false => {
                rules_service
                    .rerun_detailed(&account_ids, /* only_uncategorized */ true)
                    .await
            }
        };
        match result {
            // What was written, not what matched: most matches change nothing.
            Ok(summary) if summary.decisions.changed > 0 || summary.payees_changed > 0 => {
                tracing::info!(
                    "Auto-categorization changed {} categories and {} payees",
                    summary.decisions.changed,
                    summary.payees_changed
                );
            }
            Ok(_) => {}
            Err(e) => tracing::warn!("Auto-categorization failed: {}", e),
        }
    });
}

async fn spawn_auto_categorize_for_opted_in_accounts(state: &Arc<AppState>) {
    let settings = match state.spending_settings_service.get().await {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!(
                "Skipping auto-categorization after rule change: failed to load spending settings: {}",
                e
            );
            return;
        }
    };
    if !settings.enabled {
        return;
    }
    spawn_auto_categorize(state, settings.account_ids, true);
}

async fn spending_enabled(state: &Arc<AppState>) -> ApiResult<bool> {
    Ok(state.spending_settings_service.get().await?.enabled)
}

async fn list_cash_activities(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    RawQuery(raw_query): RawQuery,
) -> ApiResult<Json<Vec<CashActivity>>> {
    if !spending_enabled(&state).await? {
        return Ok(Json(Vec::new()));
    }
    let filter = parse_cash_activity_filter(raw_query)?;
    let activities = state.cash_activity_service.list(filter).await?;
    Ok(Json(activities))
}

fn parse_cash_activity_filter(raw_query: Option<String>) -> ApiResult<CashActivityFilter> {
    let Some(qs) = raw_query else {
        return Ok(CashActivityFilter::default());
    };

    let mut filter = CashActivityFilter::default();
    let pairs = serde_urlencoded::from_str::<Vec<(String, String)>>(&qs)
        .map_err(|e| ApiError::BadRequest(format!("Invalid cash activity query: {e}")))?;

    let mut account_ids = Vec::new();
    let mut activity_types = Vec::new();
    for (key, value) in pairs {
        match key.as_str() {
            "accountIds" | "accountIds[]" => account_ids.push(value),
            "activityTypes" | "activityTypes[]" => activity_types.push(value),
            "startDate" => filter.start_date = Some(value),
            "endDate" => filter.end_date = Some(value),
            _ => {}
        }
    }
    if !account_ids.is_empty() {
        filter.account_ids = Some(account_ids);
    }
    if !activity_types.is_empty() {
        filter.activity_types = Some(activity_types);
    }
    Ok(filter)
}

async fn search_cash_activities(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(request): Json<CashActivitySearchRequest>,
) -> ApiResult<Json<CashActivitySearchResponse>> {
    if !spending_enabled(&state).await? {
        return Ok(Json(CashActivitySearchResponse {
            items: Vec::new(),
            total_count: 0,
            net: Some(Default::default()),
            base_currency: None,
        }));
    }
    let base = state.base_currency()?;
    let timezone = state.timezone()?;
    let response = state
        .cash_activity_service
        .search(request, Some(base.as_str()), &timezone)
        .await?;
    Ok(Json(response))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SetEventBody {
    event_id: Option<String>,
}

async fn set_activity_event(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Path(activity_id): Path<String>,
    Json(body): Json<SetEventBody>,
) -> ApiResult<Json<Activity>> {
    let activity = state
        .cash_activity_service
        .set_event(&activity_id, body.event_id)
        .await?;
    Ok(Json(activity))
}

async fn get_activity_assignments(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Path(activity_id): Path<String>,
) -> ApiResult<Json<Vec<ActivityTaxonomyAssignment>>> {
    let rows = state
        .cash_activity_service
        .list_assignments(&activity_id)
        .await?;
    Ok(Json(rows))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AssignBody {
    taxonomy_id: String,
    category_id: String,
}

async fn assign_activity_category(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Path(activity_id): Path<String>,
    Json(body): Json<AssignBody>,
) -> ApiResult<Json<ActivityTaxonomyAssignment>> {
    let row = state
        .cash_activity_service
        .assign_category(&activity_id, &body.taxonomy_id, &body.category_id)
        .await?;
    Ok(Json(row))
}

async fn unassign_activity_category(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Path((activity_id, taxonomy_id)): Path<(String, String)>,
) -> ApiResult<()> {
    state
        .cash_activity_service
        .unassign_category(&activity_id, &taxonomy_id)
        .await?;
    Ok(())
}

async fn get_activity_splits(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Path(activity_id): Path<String>,
) -> ApiResult<Json<Vec<ActivitySplit>>> {
    let rows = state
        .cash_activity_service
        .list_splits(&activity_id)
        .await?;
    Ok(Json(rows))
}

async fn replace_activity_splits(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Path(activity_id): Path<String>,
    Json(body): Json<Vec<NewActivitySplit>>,
) -> ApiResult<Json<Vec<ActivitySplit>>> {
    let rows = state
        .cash_activity_service
        .replace_splits(&activity_id, body)
        .await?;
    Ok(Json(rows))
}

async fn clear_activity_splits(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Path(activity_id): Path<String>,
) -> ApiResult<()> {
    state
        .cash_activity_service
        .clear_splits(&activity_id)
        .await?;
    Ok(())
}

async fn bulk_assign_categories(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(items): Json<Vec<wealthfolio_spending::activity_assignments::BulkCategoryAssignment>>,
) -> ApiResult<Json<Vec<ActivityTaxonomyAssignment>>> {
    if items.len() > MAX_BULK_CATEGORY_ASSIGNMENTS {
        return Err(ApiError::BadRequest(format!(
            "At most {MAX_BULK_CATEGORY_ASSIGNMENTS} category assignments can be submitted at once"
        )));
    }
    let result = state
        .cash_activity_service
        .bulk_assign_categories(&items)
        .await?;
    Ok(Json(result))
}

/// Sets a category by hand on the transactions that still have none. Returns
/// how many it set.
async fn assign_uncategorized(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(items): Json<Vec<wealthfolio_spending::activity_assignments::BulkCategoryAssignment>>,
) -> ApiResult<Json<usize>> {
    if items.len() > MAX_BULK_CATEGORY_ASSIGNMENTS {
        return Err(ApiError::BadRequest(format!(
            "At most {MAX_BULK_CATEGORY_ASSIGNMENTS} category assignments can be submitted at once"
        )));
    }
    let count = state
        .cash_activity_service
        .assign_uncategorized(&items)
        .await?;
    Ok(Json(count))
}

async fn list_categorization_rules(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<Vec<CategorizationRule>>> {
    Ok(Json(state.categorization_rules_service.list().await?))
}

async fn create_categorization_rule(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(payload): Json<NewCategorizationRule>,
) -> ApiResult<Json<CategorizationRule>> {
    let created = state.categorization_rules_service.create(payload).await?;
    spawn_auto_categorize_for_opted_in_accounts(&state).await;
    Ok(Json(created))
}

async fn update_categorization_rule(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Path(id): Path<String>,
    Json(payload): Json<UpdateCategorizationRule>,
) -> ApiResult<Json<CategorizationRule>> {
    let updated = state
        .categorization_rules_service
        .update(&id, payload)
        .await?;
    spawn_auto_categorize_for_opted_in_accounts(&state).await;
    Ok(Json(updated))
}

async fn upsert_categorization_rule(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(payload): Json<NewCategorizationRule>,
) -> ApiResult<Json<CategorizationRule>> {
    let saved = state.categorization_rules_service.upsert(payload).await?;
    spawn_auto_categorize_for_opted_in_accounts(&state).await;
    Ok(Json(saved))
}

async fn delete_categorization_rule(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Path(id): Path<String>,
) -> ApiResult<()> {
    state.categorization_rules_service.delete(&id).await?;
    // The payees the rule set go, or another rule's take their place.
    spawn_auto_categorize_for_opted_in_accounts(&state).await;
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RerunRulesBody {
    #[serde(default)]
    only_uncategorized: bool,
}

async fn rerun_categorization_rules(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<RerunRulesBody>,
) -> ApiResult<Json<usize>> {
    let s = state.spending_settings_service.get().await?;
    if !s.enabled {
        return Ok(Json(0));
    }
    Ok(Json(
        state
            .categorization_rules_service
            .rerun_all(&s.account_ids, body.only_uncategorized)
            .await?,
    ))
}

async fn rerun_categorization_rules_detailed(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<RerunRulesBody>,
) -> ApiResult<Json<CategorizationRunSummary>> {
    let settings = state.spending_settings_service.get().await?;
    if !settings.enabled {
        return Ok(Json(CategorizationRunSummary::default()));
    }
    Ok(Json(
        state
            .categorization_rules_service
            .rerun_detailed(&settings.account_ids, body.only_uncategorized)
            .await?,
    ))
}

/// The rule to offer after the user chose this transaction's category.
async fn get_rule_offer(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Path(activity_id): Path<String>,
) -> ApiResult<Json<Option<RuleOffer>>> {
    let settings = state.spending_settings_service.get().await?;
    if !settings.enabled {
        return Ok(Json(None));
    }
    Ok(Json(
        state
            .categorization_rules_service
            .rule_offer(&settings.account_ids, &activity_id)
            .await?,
    ))
}

/// What a rule not yet saved would match among the spending transactions.
async fn preview_categorization_rule(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(rule): Json<NewCategorizationRule>,
) -> ApiResult<Json<RulePreview>> {
    let settings = state.spending_settings_service.get().await?;
    if !settings.enabled {
        return Ok(Json(RulePreview::default()));
    }
    Ok(Json(
        state
            .categorization_rules_service
            .preview_rule(&settings.account_ids, rule)
            .await?,
    ))
}

#[derive(Deserialize)]
struct PreviewRulesBody {
    rules: Vec<NewCategorizationRule>,
}

/// What each of these rules not yet saved would match, from one read of the
/// spending transactions. Counts only.
async fn preview_categorization_rule_counts(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<PreviewRulesBody>,
) -> ApiResult<Json<Vec<RulePreview>>> {
    let settings = state.spending_settings_service.get().await?;
    if !settings.enabled {
        return Ok(Json(vec![RulePreview::default(); body.rules.len()]));
    }
    Ok(Json(
        state
            .categorization_rules_service
            .preview_rule_counts(&settings.account_ids, body.rules)
            .await?,
    ))
}

async fn list_rule_presets(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<Vec<wealthfolio_spending::categorization_rules::RulePresetSummary>>> {
    if !spending_enabled(&state).await? {
        return Ok(Json(Vec::new()));
    }
    Ok(Json(
        state.categorization_rules_service.list_presets().await?,
    ))
}

async fn remove_rule_preset(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Path(preset_id): Path<String>,
) -> ApiResult<Json<wealthfolio_spending::categorization_rules::RemovePresetResult>> {
    Ok(Json(
        state
            .categorization_rules_service
            .remove_preset(&preset_id)
            .await?,
    ))
}

async fn import_rule_preset(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Path(preset_id): Path<String>,
) -> ApiResult<Json<wealthfolio_spending::categorization_rules::ImportPresetResult>> {
    let taxonomies = state.taxonomy_service.get_taxonomies_with_categories()?;
    let mut resolver: std::collections::HashMap<String, (String, String)> =
        std::collections::HashMap::new();
    for entry in taxonomies.iter().filter(|t| t.taxonomy.scope == "activity") {
        for cat in &entry.categories {
            resolver.insert(cat.key.clone(), (entry.taxonomy.id.clone(), cat.id.clone()));
        }
    }
    let result = state
        .categorization_rules_service
        .import_preset(&preset_id, &resolver)
        .await?;
    spawn_auto_categorize_for_opted_in_accounts(&state).await;
    Ok(Json(result))
}

async fn list_payees(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<Vec<PayeeListItem>>> {
    if !spending_enabled(&state).await? {
        return Ok(Json(Vec::new()));
    }
    Ok(Json(state.payee_service.list().await?))
}

/// The bundled brands a payee can be given, for its logo.
async fn list_payee_brands() -> Json<&'static [Brand]> {
    Json(brands::all())
}

/// Returns the payee that already has this name, else creates it.
async fn create_payee(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(payload): Json<NewPayee>,
) -> ApiResult<Json<PayeeSummary>> {
    Ok(Json(state.payee_service.find_or_create(payload).await?))
}

async fn update_payee(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Path(id): Path<String>,
    Json(patch): Json<UpdatePayee>,
) -> ApiResult<Json<PayeeSummary>> {
    Ok(Json(state.payee_service.update(&id, patch).await?))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MergePayeeBody {
    target_id: String,
}

async fn merge_payee(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<MergePayeeBody>,
) -> ApiResult<()> {
    state.payee_service.merge(&id, &body.target_id).await?;
    Ok(())
}

/// Each payee's transaction count, totals and imported names.
async fn get_payee_usage(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<Vec<PayeeUsage>>> {
    let (base_currency, timezone) = (state.base_currency()?, state.timezone()?);
    Ok(Json(
        state
            .cash_activity_service
            .payee_usage(&base_currency, &timezone)
            .await?,
    ))
}

/// The bank texts that find a payee for new transactions.
async fn get_payee_matching(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Path(id): Path<String>,
) -> ApiResult<Json<PayeeMatching>> {
    Ok(Json(state.payee_service.matching(&id).await?))
}

#[derive(Deserialize)]
struct PayeeIdsBody {
    ids: Vec<String>,
}

/// The bank texts that find each of several payees, by the ID asked for.
async fn get_payees_matching(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<PayeeIdsBody>,
) -> ApiResult<Json<std::collections::HashMap<String, PayeeMatching>>> {
    Ok(Json(state.payee_service.matching_many(&body.ids).await?))
}

/// Groups of payees that look like one.
async fn get_lookalike_payees(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<Vec<Vec<String>>>> {
    Ok(Json(state.payee_service.lookalikes().await?))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ActivityPayeesBody {
    activity_ids: Vec<String>,
    #[serde(default)]
    payee_id: Option<String>,
    /// Whether the payee's rules fill the rows' empty categories; absent is
    /// yes.
    #[serde(default)]
    categorize: Option<bool>,
}

/// Sets the payee of transactions by hand; none clears it by hand.
async fn set_activity_payees(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<ActivityPayeesBody>,
) -> ApiResult<()> {
    wealthfolio_spending::cash_activities::set_activity_payees(
        state.cash_activity_service.as_ref(),
        state.categorization_rules_service.as_ref(),
        &body.activity_ids,
        body.payee_id,
        body.categorize.unwrap_or(true),
    )
    .await?;
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UnresolvedPayeesBody {
    activity_ids: Vec<String>,
    payee_id: String,
}

/// Sets a payee by hand on the transactions that still have none. Returns how
/// many it set.
async fn set_unresolved_payees(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<UnresolvedPayeesBody>,
) -> ApiResult<Json<usize>> {
    let set = state
        .cash_activity_service
        .set_unresolved_payees(&body.activity_ids, body.payee_id)
        .await?;
    // Only those it set: the others keep their payee and category.
    if !set.is_empty() {
        state
            .categorization_rules_service
            .categorize_by_payee(&set)
            .await;
    }
    Ok(Json(set.len()))
}

/// The transactions similar to this one that have no payee yet.
async fn list_similar_activities(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Path(activity_id): Path<String>,
) -> ApiResult<Json<Vec<CashActivity>>> {
    let activities = state
        .cash_activity_service
        .similar_without_payee(&activity_id)
        .await?;
    Ok(Json(activities))
}

/// Finds the payees of transactions again instead of the user's choice.
async fn resume_activity_payees(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<ActivityPayeesBody>,
) -> ApiResult<()> {
    state
        .categorization_rules_service
        .resume_payees(&body.activity_ids)
        .await?;
    Ok(())
}

#[derive(Deserialize)]
struct RestorePayeesBody {
    cleared: Vec<ClearedPayee>,
}

/// Puts back the payees of transactions the user cleared, each with the
/// source it had. Returns how many were put back.
async fn restore_activity_payees(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<RestorePayeesBody>,
) -> ApiResult<Json<usize>> {
    Ok(Json(
        state
            .cash_activity_service
            .restore_cleared_payees(body.cleared)
            .await?,
    ))
}

/// The payees proposed for transactions without one.
async fn get_payee_suggestions(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<Vec<PayeeSuggestion>>> {
    let (base_currency, timezone) = (state.base_currency()?, state.timezone()?);
    Ok(Json(
        state
            .cash_activity_service
            .payee_suggestions(&base_currency, &timezone)
            .await?,
    ))
}

#[derive(Deserialize)]
struct AcceptPayeeSuggestionsBody {
    accepted: Vec<AcceptedPayeeSuggestion>,
}

/// Creates the accepted payees and sets them on the transactions without one.
async fn accept_payee_suggestions(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<AcceptPayeeSuggestionsBody>,
) -> ApiResult<Json<Vec<AppliedPayeeSuggestion>>> {
    Ok(Json(
        state
            .cash_activity_service
            .accept_payee_suggestions(body.accepted)
            .await?,
    ))
}

#[derive(Deserialize)]
struct UndoPayeeSuggestionsBody {
    applied: Vec<AppliedPayeeSuggestion>,
}

/// Undoes accepted payee suggestions.
async fn undo_payee_suggestions(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(body): Json<UndoPayeeSuggestionsBody>,
) -> ApiResult<()> {
    state
        .cash_activity_service
        .undo_payee_suggestions(body.applied)
        .await?;
    Ok(())
}

/// The saved subscriptions, the recurring payments found now, and totals.
async fn get_subscriptions(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<SubscriptionsOverview>> {
    let (base_currency, timezone) = (state.base_currency()?, state.timezone()?);
    Ok(Json(
        state
            .subscription_service
            .overview(&base_currency, &timezone)
            .await?,
    ))
}

/// Confirms or dismisses a recurring payment that was found.
async fn decide_subscription(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(decision): Json<NewSubscription>,
) -> ApiResult<Json<Subscription>> {
    Ok(Json(state.subscription_service.decide(decision).await?))
}

async fn update_subscription(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Path(id): Path<String>,
    Json(patch): Json<UpdateSubscription>,
) -> ApiResult<Json<Subscription>> {
    let timezone = state.timezone()?;
    Ok(Json(
        state
            .subscription_service
            .update(&id, patch, &timezone)
            .await?,
    ))
}

/// Deletes the duplicates of a subscription. Returns the ID of the one kept.
async fn merge_subscription_duplicates(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Path(id): Path<String>,
) -> ApiResult<Json<String>> {
    Ok(Json(
        state.subscription_service.merge_duplicates(&id).await?,
    ))
}

async fn delete_payee(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Path(id): Path<String>,
) -> ApiResult<()> {
    state.payee_service.delete(&id).await?;
    Ok(())
}

async fn list_event_types(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<Vec<EventType>>> {
    if !spending_enabled(&state).await? {
        return Ok(Json(Vec::new()));
    }
    Ok(Json(state.events_service.list_types().await?))
}

async fn create_event_type(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(payload): Json<NewEventType>,
) -> ApiResult<Json<EventType>> {
    Ok(Json(state.events_service.create_type(payload).await?))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateEventTypeBody {
    #[serde(default)]
    name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_optional_color")]
    color: Option<Option<String>>,
}

/// Distinguish missing field (None) from explicit `null` (Some(None)) so callers
/// can clear the color. Mirrors the Tauri `UpdateEventType.color` semantics.
fn deserialize_optional_color<'de, D>(deserializer: D) -> Result<Option<Option<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<String>::deserialize(deserializer).map(Some)
}

async fn update_event_type(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<UpdateEventTypeBody>,
) -> ApiResult<Json<EventType>> {
    Ok(Json(
        state
            .events_service
            .update_type(&id, body.name, body.color)
            .await?,
    ))
}

async fn delete_event_type(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Path(id): Path<String>,
) -> ApiResult<()> {
    state.events_service.delete_type(&id).await?;
    Ok(())
}

async fn list_events(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<Vec<Event>>> {
    if !spending_enabled(&state).await? {
        return Ok(Json(Vec::new()));
    }
    Ok(Json(state.events_service.list_events().await?))
}

async fn create_event(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(payload): Json<NewEvent>,
) -> ApiResult<Json<Event>> {
    Ok(Json(state.events_service.create_event(payload).await?))
}

async fn update_event(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Path(id): Path<String>,
    Json(payload): Json<UpdateEvent>,
) -> ApiResult<Json<Event>> {
    Ok(Json(state.events_service.update_event(&id, payload).await?))
}

async fn delete_event(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Path(id): Path<String>,
) -> ApiResult<()> {
    state.events_service.delete_event(&id).await?;
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BudgetQuery {
    period_key: Option<String>,
}

async fn get_budget(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Query(query): Query<BudgetQuery>,
) -> ApiResult<Json<BudgetSnapshot>> {
    let base = state.base_currency()?;
    let timezone = state.timezone()?;
    Ok(Json(
        state
            .budget_service
            .get(query.period_key, &base, &timezone)
            .await?,
    ))
}

async fn get_budget_readonly(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Query(query): Query<BudgetQuery>,
) -> ApiResult<Json<BudgetSnapshot>> {
    Ok(Json(
        state
            .budget_service
            .get_readonly(
                query.period_key,
                &state.base_currency()?,
                &state.timezone()?,
            )
            .await?,
    ))
}
async fn get_spending_context(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
) -> ApiResult<Json<wealthfolio_spending::cash_activities::SpendingContext>> {
    Ok(Json(state.cash_activity_service.context().await?))
}

async fn upsert_budget_target(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Query(query): Query<BudgetQuery>,
    Json(payload): Json<NewBudgetTarget>,
) -> ApiResult<Json<BudgetSnapshot>> {
    let base = state.base_currency()?;
    let timezone = state.timezone()?;
    Ok(Json(
        state
            .budget_service
            .upsert_target(payload, query.period_key, &base, &timezone)
            .await?,
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SetBudgetTargetsBody {
    period_key: String,
    targets: Vec<BudgetTargetInput>,
}

async fn set_budget_targets(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(payload): Json<SetBudgetTargetsBody>,
) -> ApiResult<Json<Vec<BudgetTarget>>> {
    Ok(Json(
        state
            .budget_service
            .set_targets(&payload.period_key, payload.targets)
            .await
            .map_err(|error| match error.downcast::<wealthfolio_core::Error>() {
                Ok(error) => ApiError::Core(error),
                Err(error) => ApiError::Anyhow(error),
            })?,
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeleteBudgetTargetsBody {
    period_key: String,
    ids: Vec<String>,
}

async fn delete_budget_targets(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(payload): Json<DeleteBudgetTargetsBody>,
) -> ApiResult<()> {
    state
        .budget_service
        .delete_targets(&payload.period_key, payload.ids)
        .await?;
    Ok(())
}

async fn delete_budget_target(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Query(query): Query<BudgetQuery>,
    Path(id): Path<String>,
) -> ApiResult<Json<BudgetSnapshot>> {
    let base = state.base_currency()?;
    let timezone = state.timezone()?;
    Ok(Json(
        state
            .budget_service
            .delete_target(&id, query.period_key, &base, &timezone)
            .await?,
    ))
}

async fn upsert_budget_rollover_setting(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Query(query): Query<BudgetQuery>,
    Json(payload): Json<NewBudgetRolloverSetting>,
) -> ApiResult<Json<BudgetSnapshot>> {
    let base = state.base_currency()?;
    let timezone = state.timezone()?;
    Ok(Json(
        state
            .budget_service
            .upsert_rollover_setting(payload, query.period_key, &base, &timezone)
            .await?,
    ))
}

async fn delete_budget_rollover_setting(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Query(query): Query<BudgetQuery>,
    Path(id): Path<String>,
) -> ApiResult<Json<BudgetSnapshot>> {
    let base = state.base_currency()?;
    let timezone = state.timezone()?;
    Ok(Json(
        state
            .budget_service
            .delete_rollover_setting(&id, query.period_key, &base, &timezone)
            .await?,
    ))
}

async fn create_budget_group(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Query(query): Query<BudgetQuery>,
    Json(payload): Json<NewBudgetGroup>,
) -> ApiResult<Json<BudgetSnapshot>> {
    let base = state.base_currency()?;
    let timezone = state.timezone()?;
    Ok(Json(
        state
            .budget_service
            .create_group(payload, query.period_key, &base, &timezone)
            .await?,
    ))
}

async fn update_budget_group(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Query(query): Query<BudgetQuery>,
    Path(id): Path<String>,
    Json(payload): Json<UpdateBudgetGroup>,
) -> ApiResult<Json<BudgetSnapshot>> {
    let base = state.base_currency()?;
    let timezone = state.timezone()?;
    Ok(Json(
        state
            .budget_service
            .update_group(&id, payload, query.period_key, &base, &timezone)
            .await?,
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeleteBudgetGroupBody {
    reassign_to_group_id: String,
}

async fn delete_budget_group(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Query(query): Query<BudgetQuery>,
    Path(id): Path<String>,
    Json(payload): Json<DeleteBudgetGroupBody>,
) -> ApiResult<Json<BudgetSnapshot>> {
    let base = state.base_currency()?;
    let timezone = state.timezone()?;
    Ok(Json(
        state
            .budget_service
            .delete_group(
                &id,
                &payload.reassign_to_group_id,
                query.period_key,
                &base,
                &timezone,
            )
            .await?,
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AssignCategoryToGroupBody {
    taxonomy_id: Option<String>,
    category_id: String,
    group_id: String,
}

async fn assign_category_to_group(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Query(query): Query<BudgetQuery>,
    Json(payload): Json<AssignCategoryToGroupBody>,
) -> ApiResult<Json<BudgetSnapshot>> {
    let base = state.base_currency()?;
    let timezone = state.timezone()?;
    Ok(Json(
        state
            .budget_service
            .assign_category_to_group(
                payload.taxonomy_id,
                payload.category_id,
                payload.group_id,
                query.period_key,
                &base,
                &timezone,
            )
            .await?,
    ))
}

async fn reset_budget_groups(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Query(query): Query<BudgetQuery>,
) -> ApiResult<Json<BudgetSnapshot>> {
    let base = state.base_currency()?;
    let timezone = state.timezone()?;
    Ok(Json(
        state
            .budget_service
            .reset_groups(query.period_key, &base, &timezone)
            .await?,
    ))
}

async fn get_spending_report(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(payload): Json<ReportRequest>,
) -> ApiResult<Json<MonthlyReport>> {
    let timezone = state.timezone()?;
    let base_currency = state.base_currency()?;
    Ok(Json(
        state
            .spending_analytics_service
            .monthly_report(payload, &timezone, &base_currency)
            .await?,
    ))
}

async fn get_spending_insight(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(payload): Json<SpendingInsightRequest>,
) -> ApiResult<Json<SpendingInsight>> {
    let currency = state.base_currency()?;
    let timezone = state.timezone()?;
    Ok(Json(
        state
            .spending_insight_service
            .compute(payload, &currency, &timezone)
            .await?,
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CopyBudgetTargetsBody {
    source_period_key: String,
    target_period_key: String,
    #[serde(default)]
    overwrite: bool,
}

async fn copy_budget_targets(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(payload): Json<CopyBudgetTargetsBody>,
) -> ApiResult<Json<BudgetSnapshot>> {
    let base = state.base_currency()?;
    let timezone = state.timezone()?;
    Ok(Json(
        state
            .budget_service
            .copy_period_targets(
                &payload.source_period_key,
                &payload.target_period_key,
                payload.overwrite,
                &base,
                &timezone,
            )
            .await?,
    ))
}

async fn get_event_spending_summaries(
    axum::Extension(state): axum::Extension<Arc<AppState>>,
    Json(request): Json<Option<EventSummariesRequest>>,
) -> ApiResult<Json<Vec<EventSpendingSummary>>> {
    let mut req = request.unwrap_or(EventSummariesRequest {
        start_date: None,
        end_date: None,
        payee_ids: None,
        currency: None,
    });
    if req.currency.is_none() {
        req.currency = Some(state.base_currency()?);
    }
    let timezone = state.timezone()?;
    Ok(Json(
        state
            .spending_analytics_service
            .event_spending_summaries(req, &timezone)
            .await?,
    ))
}

pub fn router<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route("/spending/settings", get(get_spending_settings))
        .route("/spending/settings", put(update_spending_settings))
        .route("/spending/cash-activities", get(list_cash_activities))
        .route(
            "/spending/cash-activities/search",
            post(search_cash_activities),
        )
        .route(
            "/spending/cash-activities/{activity_id}/event",
            put(set_activity_event),
        )
        .route(
            "/spending/activities/{activity_id}/assignments",
            get(get_activity_assignments).put(assign_activity_category),
        )
        .route(
            "/spending/activities/{activity_id}/assignments/{taxonomy_id}",
            delete(unassign_activity_category),
        )
        .route(
            "/spending/activities/{activity_id}/splits",
            get(get_activity_splits)
                .put(replace_activity_splits)
                .delete(clear_activity_splits),
        )
        .route("/spending/assignments/bulk", post(bulk_assign_categories))
        .route(
            "/spending/assignments/uncategorized",
            post(assign_uncategorized),
        )
        .route(
            "/spending/rules",
            get(list_categorization_rules).post(create_categorization_rule),
        )
        .route(
            "/spending/rules/{id}",
            put(update_categorization_rule).delete(delete_categorization_rule),
        )
        .route("/spending/rules/upsert", post(upsert_categorization_rule))
        .route("/spending/rules/rerun", post(rerun_categorization_rules))
        .route("/spending/rules/offer/{activity_id}", get(get_rule_offer))
        .route("/spending/rules/preview", post(preview_categorization_rule))
        .route(
            "/spending/rules/preview/counts",
            post(preview_categorization_rule_counts),
        )
        .route(
            "/spending/rules/rerun/detailed",
            post(rerun_categorization_rules_detailed),
        )
        .route("/spending/rule-presets", get(list_rule_presets))
        .route(
            "/spending/rule-presets/{preset_id}/import",
            post(import_rule_preset),
        )
        .route(
            "/spending/rule-presets/{preset_id}",
            delete(remove_rule_preset),
        )
        .route("/spending/payees", get(list_payees).post(create_payee))
        .route(
            "/spending/payees/{id}",
            put(update_payee).delete(delete_payee),
        )
        .route("/spending/payees/{id}/merge", post(merge_payee))
        .route("/spending/payees/matching", post(get_payees_matching))
        .route("/spending/payees/{id}/matching", get(get_payee_matching))
        .route("/spending/payee-brands", get(list_payee_brands))
        .route("/spending/payee-usage", get(get_payee_usage))
        .route("/spending/lookalike-payees", get(get_lookalike_payees))
        .route(
            "/spending/payee-suggestions",
            get(get_payee_suggestions).post(accept_payee_suggestions),
        )
        .route(
            "/spending/payee-suggestions/undo",
            post(undo_payee_suggestions),
        )
        .route(
            "/spending/subscriptions",
            get(get_subscriptions).post(decide_subscription),
        )
        .route("/spending/subscriptions/{id}", put(update_subscription))
        .route(
            "/spending/subscriptions/{id}/merge",
            post(merge_subscription_duplicates),
        )
        .route("/spending/activity-payees", put(set_activity_payees))
        .route(
            "/spending/activity-payees/unresolved",
            put(set_unresolved_payees),
        )
        .route(
            "/spending/activity-payees/restore",
            post(restore_activity_payees),
        )
        .route(
            "/spending/similar-activities/{activity_id}",
            get(list_similar_activities),
        )
        .route(
            "/spending/activity-payees/resume",
            post(resume_activity_payees),
        )
        .route(
            "/spending/event-types",
            get(list_event_types).post(create_event_type),
        )
        .route(
            "/spending/event-types/{id}",
            put(update_event_type).delete(delete_event_type),
        )
        .route("/spending/events", get(list_events).post(create_event))
        .route(
            "/spending/events/{id}",
            put(update_event).delete(delete_event),
        )
        .route("/spending/budget", get(get_budget))
        .route(
            "/spending/categories/merge/review",
            post(review_category_merge),
        )
        .route("/spending/categories/merge", post(merge_category))
        .route("/spending/budget/snapshot", get(get_budget_readonly))
        .route("/spending/context", get(get_spending_context))
        .route("/spending/budget/targets", post(upsert_budget_target))
        .route(
            "/spending/budget/targets/bulk/upsert",
            post(set_budget_targets),
        )
        .route(
            "/spending/budget/targets/bulk/delete",
            post(delete_budget_targets),
        )
        .route(
            "/spending/budget/targets/{id}",
            delete(delete_budget_target),
        )
        .route(
            "/spending/budget/rollovers",
            post(upsert_budget_rollover_setting),
        )
        .route(
            "/spending/budget/rollovers/{id}",
            delete(delete_budget_rollover_setting),
        )
        .route("/spending/budget/groups", post(create_budget_group))
        .route("/spending/budget/groups/reset", post(reset_budget_groups))
        .route(
            "/spending/budget/groups/{id}",
            put(update_budget_group).delete(delete_budget_group),
        )
        .route(
            "/spending/budget/group-assignments",
            post(assign_category_to_group),
        )
        .route("/spending/budget/copy", post(copy_budget_targets))
        .route("/spending/report", post(get_spending_report))
        .route("/spending/insight", post(get_spending_insight))
        .route(
            "/spending/event-spending-summaries",
            post(get_event_spending_summaries),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cash_activity_array_query_filters() {
        let filter = parse_cash_activity_filter(Some(
            "accountIds[]=acc1&accountIds[]=acc2&activityTypes[]=WITHDRAWAL&activityTypes[]=TAX&startDate=2026-01-01T00%3A00%3A00Z&endDate=2026-01-31T23%3A59%3A59Z"
                .to_string(),
        ))
        .unwrap();

        assert_eq!(
            filter.account_ids,
            Some(vec!["acc1".to_string(), "acc2".to_string()])
        );
        assert_eq!(
            filter.activity_types,
            Some(vec!["WITHDRAWAL".to_string(), "TAX".to_string()])
        );
        assert_eq!(filter.start_date.as_deref(), Some("2026-01-01T00:00:00Z"));
        assert_eq!(filter.end_date.as_deref(), Some("2026-01-31T23:59:59Z"));
    }

    #[test]
    fn parses_cash_activity_repeated_query_filters() {
        let filter = parse_cash_activity_filter(Some(
            "accountIds=acc1&accountIds=acc2&activityTypes=DEPOSIT".to_string(),
        ))
        .unwrap();

        assert_eq!(
            filter.account_ids,
            Some(vec!["acc1".to_string(), "acc2".to_string()])
        );
        assert_eq!(filter.activity_types, Some(vec!["DEPOSIT".to_string()]));
    }
}
