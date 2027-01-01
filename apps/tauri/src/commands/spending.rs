use crate::profiles::ProfileAccess;
use std::sync::Arc;

use crate::context::ServiceContext;
use log::{debug, info, warn};
use serde::Deserialize;
use wealthfolio_core::activities::Activity;
use wealthfolio_spending::activity_assignments::{
    ActivityTaxonomyAssignment, BulkCategoryAssignment,
};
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
    CategorizationRule, CategorizationRunSummary, ImportPresetResult, NewCategorizationRule,
    RemovePresetResult, RuleOffer, RulePresetSummary, RulePreview, UpdateCategorizationRule,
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

#[tauri::command]
pub async fn review_category_merge(
    state: ProfileAccess,
    request: wealthfolio_spending::category_merge::CategoryMergeRequest,
) -> Result<wealthfolio_spending::category_merge::CategoryMergeReview, String> {
    let context = state.context()?;
    context
        .category_merge_service()
        .review(request)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn merge_category(
    state: ProfileAccess,
    request: wealthfolio_spending::category_merge::CategoryMergeCommit,
) -> Result<(), String> {
    let context = state.context()?;
    context
        .category_merge_service()
        .commit(request)
        .await
        .map_err(|e| e.to_string())
}

/// Fire-and-forget auto-categorize for direct (user-initiated) triggers:
/// settings changes that broaden the spending scope, and rule mutations that
/// could re-classify existing uncategorized activities. `only_uncategorized=true`
/// preserves any manual / rule / ai / history assignments already in place.
///
/// Errors are logged, never propagated — the originating command (e.g. saving
/// settings) succeeds independently of the background categorize.
///
/// After a rule change, a run already waiting covers this one too, so many
/// rules created at once run the rules once more, not once each.
fn spawn_auto_categorize(
    context: Arc<ServiceContext>,
    account_ids: Vec<String>,
    after_rule_change: bool,
) {
    if account_ids.is_empty() {
        return;
    }
    tauri::async_runtime::spawn(async move {
        // Keep the context alive so database maintenance can see this job.
        let rules = context.categorization_rules_service();
        let result = match after_rule_change {
            true => rules
                .rerun_after_rule_change(&account_ids)
                .await
                .map(Option::unwrap_or_default),
            false => {
                rules
                    .rerun_detailed(&account_ids, /* only_uncategorized */ true)
                    .await
            }
        };
        match result {
            // What was written, not what matched: most matches change nothing.
            Ok(summary) if summary.decisions.changed > 0 || summary.payees_changed > 0 => {
                info!(
                    "Auto-categorization changed {} categories and {} payees",
                    summary.decisions.changed, summary.payees_changed
                );
            }
            Ok(_) => {}
            Err(e) => warn!("Auto-categorization failed: {}", e),
        }
    });
}

/// Convenience wrapper: load the opted-in spending account list and fan out
/// an auto-categorize pass. Used by rule mutations / preset imports where the
/// scope is "every spending account, not just one diff". No-op if spending is
/// disabled or no accounts are opted in.
async fn spawn_auto_categorize_for_opted_in_accounts(state: &Arc<ServiceContext>) {
    let settings = match state.spending_settings_service().get().await {
        Ok(s) => s,
        Err(e) => {
            warn!(
                "Skipping auto-categorization after rule change: failed to load spending settings: {}",
                e
            );
            return;
        }
    };
    if !settings.enabled {
        return;
    }
    spawn_auto_categorize(Arc::clone(state), settings.account_ids, true);
}

async fn spending_enabled(state: &Arc<ServiceContext>) -> Result<bool, String> {
    state
        .spending_settings_service()
        .get()
        .await
        .map(|settings| settings.enabled)
        .map_err(|e| format!("Failed to load spending settings: {}", e))
}

#[tauri::command]
pub async fn get_spending_settings(state: ProfileAccess) -> Result<SpendingSettings, String> {
    let context = state.context()?;
    debug!("Fetching spending settings...");
    context
        .spending_settings_service()
        .get()
        .await
        .map_err(|e| format!("Failed to load spending settings: {}", e))
}

#[tauri::command]
pub async fn update_spending_settings(
    update: SpendingSettingsUpdate,
    state: ProfileAccess,
) -> Result<SpendingSettings, String> {
    let context = state.context()?;
    debug!("Updating spending settings...");
    let settings_service = context.spending_settings_service();
    let (before, after) = settings_service
        .update_with_previous(update)
        .await
        .map_err(|e| format!("Failed to update spending settings: {}", e))?;

    // Newly-added accounts need a first-time categorize. Toggling `enabled`
    // from false → true unfreezes the existing opted-in list, so we re-scan
    // all of it (cheap: rerun_all + only_uncategorized=true is idempotent).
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
    spawn_auto_categorize(Arc::clone(&context), to_categorize, false);
    Ok(after)
}

#[tauri::command]
pub async fn list_cash_activities(
    filter: Option<CashActivityFilter>,
    state: ProfileAccess,
) -> Result<Vec<CashActivity>, String> {
    let context = state.context()?;
    debug!("Listing cash activities...");
    if !spending_enabled(&context).await? {
        return Ok(Vec::new());
    }
    context
        .cash_activity_service()
        .list(filter.unwrap_or_default())
        .await
        .map_err(|e| format!("Failed to list cash activities: {}", e))
}

#[tauri::command]
pub async fn search_cash_activities(
    request: Option<CashActivitySearchRequest>,
    state: ProfileAccess,
) -> Result<CashActivitySearchResponse, String> {
    let context = state.context()?;
    debug!("Searching cash activities...");
    if !spending_enabled(&context).await? {
        return Ok(CashActivitySearchResponse {
            items: Vec::new(),
            total_count: 0,
            net: Some(Default::default()),
            base_currency: None,
        });
    }
    let base_currency = context.get_base_currency();
    let timezone = context.get_timezone();
    context
        .cash_activity_service()
        .search(
            request.unwrap_or_default(),
            Some(base_currency.as_str()),
            &timezone,
        )
        .await
        .map_err(|e| format!("Failed to search cash activities: {}", e))
}

#[tauri::command]
pub async fn set_activity_event(
    activity_id: String,
    event_id: Option<String>,
    state: ProfileAccess,
) -> Result<Activity, String> {
    let context = state.context()?;
    context
        .cash_activity_service()
        .set_event(&activity_id, event_id)
        .await
        .map_err(|e| format!("Failed to set activity event: {}", e))
}

#[tauri::command]
pub async fn get_activity_assignments(
    activity_id: String,
    state: ProfileAccess,
) -> Result<Vec<ActivityTaxonomyAssignment>, String> {
    let context = state.context()?;
    context
        .cash_activity_service()
        .list_assignments(&activity_id)
        .await
        .map_err(|e| format!("Failed to load activity assignments: {}", e))
}

#[tauri::command]
pub async fn assign_activity_category(
    activity_id: String,
    taxonomy_id: String,
    category_id: String,
    state: ProfileAccess,
) -> Result<ActivityTaxonomyAssignment, String> {
    let context = state.context()?;
    context
        .cash_activity_service()
        .assign_category(&activity_id, &taxonomy_id, &category_id)
        .await
        .map_err(|e| format!("Failed to assign activity category: {}", e))
}

#[tauri::command]
pub async fn unassign_activity_category(
    activity_id: String,
    taxonomy_id: String,
    state: ProfileAccess,
) -> Result<(), String> {
    let context = state.context()?;
    context
        .cash_activity_service()
        .unassign_category(&activity_id, &taxonomy_id)
        .await
        .map_err(|e| format!("Failed to clear activity category: {}", e))
}

#[tauri::command]
pub async fn get_activity_splits(
    activity_id: String,
    state: ProfileAccess,
) -> Result<Vec<ActivitySplit>, String> {
    let context = state.context()?;
    context
        .cash_activity_service()
        .list_splits(&activity_id)
        .await
        .map_err(|e| format!("Failed to load activity splits: {}", e))
}

#[tauri::command]
pub async fn replace_activity_splits(
    activity_id: String,
    splits: Vec<NewActivitySplit>,
    state: ProfileAccess,
) -> Result<Vec<ActivitySplit>, String> {
    let context = state.context()?;
    context
        .cash_activity_service()
        .replace_splits(&activity_id, splits)
        .await
        .map_err(|e| format!("Failed to replace activity splits: {}", e))
}

#[tauri::command]
pub async fn clear_activity_splits(
    activity_id: String,
    state: ProfileAccess,
) -> Result<(), String> {
    let context = state.context()?;
    context
        .cash_activity_service()
        .clear_splits(&activity_id)
        .await
        .map_err(|e| format!("Failed to clear activity splits: {}", e))
}

/// Atomic batch assign — used by bulk-categorize on the transactions page and
/// by the AI proposal widget. Each item replaces any existing single-select
/// assignment for its (activity_id, taxonomy_id) pair.
#[tauri::command]
pub async fn bulk_assign_categories(
    items: Vec<BulkCategoryAssignment>,
    state: ProfileAccess,
) -> Result<Vec<ActivityTaxonomyAssignment>, String> {
    let context = state.context()?;
    if items.len() > MAX_BULK_CATEGORY_ASSIGNMENTS {
        return Err(format!(
            "At most {MAX_BULK_CATEGORY_ASSIGNMENTS} category assignments can be submitted at once"
        ));
    }
    context
        .cash_activity_service()
        .bulk_assign_categories(&items)
        .await
        .map_err(|e| format!("Failed to bulk assign categories: {}", e))
}

/// Sets a category by hand on the transactions that still have none. Returns
/// how many it set.
#[tauri::command]
pub async fn assign_uncategorized(
    items: Vec<BulkCategoryAssignment>,
    state: ProfileAccess,
) -> Result<usize, String> {
    let context = state.context()?;
    if items.len() > MAX_BULK_CATEGORY_ASSIGNMENTS {
        return Err(format!(
            "At most {MAX_BULK_CATEGORY_ASSIGNMENTS} category assignments can be submitted at once"
        ));
    }
    context
        .cash_activity_service()
        .assign_uncategorized(&items)
        .await
        .map_err(|e| format!("Failed to assign categories: {}", e))
}

#[tauri::command]
pub async fn list_categorization_rules(
    state: ProfileAccess,
) -> Result<Vec<CategorizationRule>, String> {
    let context = state.context()?;
    context
        .categorization_rules_service()
        .list()
        .await
        .map_err(|e| format!("Failed to list rules: {}", e))
}

#[tauri::command]
pub async fn create_categorization_rule(
    rule: NewCategorizationRule,
    state: ProfileAccess,
) -> Result<CategorizationRule, String> {
    let context = state.context()?;
    let created = context
        .categorization_rules_service()
        .create(rule)
        .await
        .map_err(|e| format!("Failed to create rule: {}", e))?;
    spawn_auto_categorize_for_opted_in_accounts(&context).await;
    Ok(created)
}

#[tauri::command]
pub async fn update_categorization_rule(
    id: String,
    patch: UpdateCategorizationRule,
    state: ProfileAccess,
) -> Result<CategorizationRule, String> {
    let context = state.context()?;
    let updated = context
        .categorization_rules_service()
        .update(&id, patch)
        .await
        .map_err(|e| format!("Failed to update rule: {}", e))?;
    spawn_auto_categorize_for_opted_in_accounts(&context).await;
    Ok(updated)
}

/// Atomically create-or-update the rule identified by `rule.id` (required).
/// Used by the addon bridge's `spending.saveRule`, which derives a stable id
/// up front so repeat saves of the same logical rule land on the same row
/// instead of racing a separate list-then-create-or-update probe.
#[tauri::command]
pub async fn upsert_categorization_rule(
    rule: NewCategorizationRule,
    state: ProfileAccess,
) -> Result<CategorizationRule, String> {
    let context = state.context()?;
    let saved = context
        .categorization_rules_service()
        .upsert(rule)
        .await
        .map_err(|e| format!("Failed to save rule: {}", e))?;
    spawn_auto_categorize_for_opted_in_accounts(&context).await;
    Ok(saved)
}

#[tauri::command]
pub async fn delete_categorization_rule(id: String, state: ProfileAccess) -> Result<(), String> {
    let context = state.context()?;
    context
        .categorization_rules_service()
        .delete(&id)
        .await
        .map_err(|e| format!("Failed to delete rule: {}", e))?;
    // The payees the rule set go, or another rule's take their place.
    spawn_auto_categorize_for_opted_in_accounts(&context).await;
    Ok(())
}

#[tauri::command]
pub async fn rerun_categorization_rules(
    only_uncategorized: bool,
    state: ProfileAccess,
) -> Result<usize, String> {
    let context = state.context()?;
    let s = context
        .spending_settings_service()
        .get()
        .await
        .map_err(|e| format!("Failed to load spending settings: {}", e))?;
    if !s.enabled {
        return Ok(0);
    }
    context
        .categorization_rules_service()
        .rerun_all(&s.account_ids, only_uncategorized)
        .await
        .map_err(|e| format!("Failed to re-run rules: {}", e))
}

#[tauri::command]
pub async fn rerun_categorization_rules_detailed(
    only_uncategorized: bool,
    state: ProfileAccess,
) -> Result<CategorizationRunSummary, String> {
    let context = state.context()?;
    let settings = context
        .spending_settings_service()
        .get()
        .await
        .map_err(|e| format!("Failed to load spending settings: {}", e))?;
    if !settings.enabled {
        return Ok(CategorizationRunSummary::default());
    }
    context
        .categorization_rules_service()
        .rerun_detailed(&settings.account_ids, only_uncategorized)
        .await
        .map_err(|e| format!("Failed to re-run rules: {}", e))
}

/// The rule to offer after the user chose this transaction's category.
#[tauri::command]
pub async fn get_rule_offer(
    activity_id: String,
    state: ProfileAccess,
) -> Result<Option<RuleOffer>, String> {
    let context = state.context()?;
    let settings = context
        .spending_settings_service()
        .get()
        .await
        .map_err(|e| format!("Failed to load spending settings: {}", e))?;
    if !settings.enabled {
        return Ok(None);
    }
    context
        .categorization_rules_service()
        .rule_offer(&settings.account_ids, &activity_id)
        .await
        .map_err(|e| format!("Failed to find a rule to offer: {}", e))
}

/// What a rule not yet saved would match among the spending transactions.
#[tauri::command]
pub async fn preview_categorization_rule(
    rule: NewCategorizationRule,
    state: ProfileAccess,
) -> Result<RulePreview, String> {
    let context = state.context()?;
    let settings = context
        .spending_settings_service()
        .get()
        .await
        .map_err(|e| format!("Failed to load spending settings: {}", e))?;
    if !settings.enabled {
        return Ok(RulePreview::default());
    }
    context
        .categorization_rules_service()
        .preview_rule(&settings.account_ids, rule)
        .await
        .map_err(|e| format!("Failed to preview rule: {}", e))
}

/// What each of these rules not yet saved would match, from one read of the
/// spending transactions. Counts only.
#[tauri::command]
pub async fn preview_categorization_rule_counts(
    rules: Vec<NewCategorizationRule>,
    state: ProfileAccess,
) -> Result<Vec<RulePreview>, String> {
    let context = state.context()?;
    let settings = context
        .spending_settings_service()
        .get()
        .await
        .map_err(|e| format!("Failed to load spending settings: {}", e))?;
    if !settings.enabled {
        return Ok(vec![RulePreview::default(); rules.len()]);
    }
    context
        .categorization_rules_service()
        .preview_rule_counts(&settings.account_ids, rules)
        .await
        .map_err(|e| format!("Failed to preview rules: {}", e))
}

#[tauri::command]
pub async fn list_rule_presets(state: ProfileAccess) -> Result<Vec<RulePresetSummary>, String> {
    let context = state.context()?;
    if !spending_enabled(&context).await? {
        return Ok(Vec::new());
    }
    context
        .categorization_rules_service()
        .list_presets()
        .await
        .map_err(|e| format!("Failed to list rule presets: {}", e))
}

#[tauri::command]
pub async fn import_rule_preset(
    preset_id: String,
    state: ProfileAccess,
) -> Result<ImportPresetResult, String> {
    let context = state.context()?;
    // Build the categoryKey → (taxonomy_id, category_id) resolver from the
    // activity-scope taxonomies (spending_categories + income_sources).
    let taxonomies = context
        .taxonomy_service()
        .get_taxonomies_with_categories()
        .map_err(|e| format!("Failed to load taxonomies: {}", e))?;

    let mut resolver: std::collections::HashMap<String, (String, String)> =
        std::collections::HashMap::new();
    for entry in taxonomies.iter().filter(|t| t.taxonomy.scope == "activity") {
        for cat in &entry.categories {
            resolver.insert(cat.key.clone(), (entry.taxonomy.id.clone(), cat.id.clone()));
        }
    }

    let result = context
        .categorization_rules_service()
        .import_preset(&preset_id, &resolver)
        .await
        .map_err(|e| format!("Failed to import rule preset: {}", e))?;
    spawn_auto_categorize_for_opted_in_accounts(&context).await;
    Ok(result)
}

#[tauri::command]
pub async fn remove_rule_preset(
    preset_id: String,
    state: ProfileAccess,
) -> Result<RemovePresetResult, String> {
    let context = state.context()?;
    context
        .categorization_rules_service()
        .remove_preset(&preset_id)
        .await
        .map_err(|e| format!("Failed to remove rule preset: {}", e))
}

#[tauri::command]
pub async fn list_payees(state: ProfileAccess) -> Result<Vec<PayeeListItem>, String> {
    let context = state.context()?;
    if !spending_enabled(&context).await? {
        return Ok(Vec::new());
    }
    context
        .payee_service()
        .list()
        .await
        .map_err(|e| format!("Failed to list payees: {}", e))
}

/// The bundled brands a payee can be given, for its logo.
#[tauri::command]
pub async fn list_payee_brands() -> Result<&'static [Brand], String> {
    Ok(brands::all())
}

/// Returns the payee that already has this name, else creates it.
#[tauri::command]
pub async fn create_payee(
    new_payee: NewPayee,
    state: ProfileAccess,
) -> Result<PayeeSummary, String> {
    let context = state.context()?;
    context
        .payee_service()
        .find_or_create(new_payee)
        .await
        .map_err(|e| format!("Failed to create payee: {}", e))
}

#[tauri::command]
pub async fn update_payee(
    id: String,
    patch: UpdatePayee,
    state: ProfileAccess,
) -> Result<PayeeSummary, String> {
    let context = state.context()?;
    context
        .payee_service()
        .update(&id, patch)
        .await
        .map_err(|e| format!("Failed to update payee: {}", e))
}

#[tauri::command]
pub async fn merge_payee(
    id: String,
    target_id: String,
    state: ProfileAccess,
) -> Result<(), String> {
    let context = state.context()?;
    context
        .payee_service()
        .merge(&id, &target_id)
        .await
        .map_err(|e| format!("Failed to merge payee: {}", e))
}

/// Each payee's transaction count, totals and imported names.
#[tauri::command]
pub async fn get_payee_usage(state: ProfileAccess) -> Result<Vec<PayeeUsage>, String> {
    let context = state.context()?;
    context
        .cash_activity_service()
        .payee_usage(&context.get_base_currency(), &context.get_timezone())
        .await
        .map_err(|e| format!("Failed to load payee usage: {}", e))
}

/// The bank texts that find a payee for new transactions.
#[tauri::command]
pub async fn get_payee_matching(id: String, state: ProfileAccess) -> Result<PayeeMatching, String> {
    state
        .context()?
        .payee_service()
        .matching(&id)
        .await
        .map_err(|e| format!("Failed to load payee matching: {}", e))
}

/// The bank texts that find each of several payees, by the ID asked for.
#[tauri::command]
pub async fn get_payees_matching(
    ids: Vec<String>,
    state: ProfileAccess,
) -> Result<std::collections::HashMap<String, PayeeMatching>, String> {
    state
        .context()?
        .payee_service()
        .matching_many(&ids)
        .await
        .map_err(|e| format!("Failed to load payee matching: {}", e))
}

/// Groups of payees that look like one.
#[tauri::command]
pub async fn get_lookalike_payees(state: ProfileAccess) -> Result<Vec<Vec<String>>, String> {
    state
        .context()?
        .payee_service()
        .lookalikes()
        .await
        .map_err(|e| format!("Failed to find look-alike payees: {}", e))
}

/// Sets the payee of transactions by hand; none clears it by hand.
#[tauri::command]
pub async fn set_activity_payees(
    activity_ids: Vec<String>,
    payee_id: Option<String>,
    // Whether the payee's rules fill the rows' empty categories; absent is yes.
    categorize: Option<bool>,
    state: ProfileAccess,
) -> Result<(), String> {
    let context = state.context()?;
    wealthfolio_spending::cash_activities::set_activity_payees(
        context.cash_activity_service().as_ref(),
        context.categorization_rules_service().as_ref(),
        &activity_ids,
        payee_id,
        categorize.unwrap_or(true),
    )
    .await
    .map_err(|e| format!("Failed to set payee: {}", e))
}

/// Sets a payee by hand on the transactions that still have none. Returns how
/// many it set.
#[tauri::command]
pub async fn set_unresolved_payees(
    activity_ids: Vec<String>,
    payee_id: String,
    state: ProfileAccess,
) -> Result<usize, String> {
    let context = state.context()?;
    let set = context
        .cash_activity_service()
        .set_unresolved_payees(&activity_ids, payee_id)
        .await
        .map_err(|e| format!("Failed to set payee: {}", e))?;
    // Only those it set: the others keep their payee and category.
    if !set.is_empty() {
        context
            .categorization_rules_service()
            .categorize_by_payee(&set)
            .await;
    }
    Ok(set.len())
}

/// The transactions similar to this one that have no payee yet.
#[tauri::command]
pub async fn list_similar_activities(
    activity_id: String,
    state: ProfileAccess,
) -> Result<Vec<CashActivity>, String> {
    let context = state.context()?;
    context
        .cash_activity_service()
        .similar_without_payee(&activity_id)
        .await
        .map_err(|e| format!("Failed to find similar transactions: {}", e))
}

/// Finds the payees of transactions again instead of the user's choice.
#[tauri::command]
pub async fn resume_activity_payees(
    activity_ids: Vec<String>,
    state: ProfileAccess,
) -> Result<(), String> {
    let context = state.context()?;
    context
        .categorization_rules_service()
        .resume_payees(&activity_ids)
        .await
        .map_err(|e| format!("Failed to resume automatic payees: {}", e))
}

/// Puts back the payees of transactions the user cleared, each with the
/// source it had. Returns how many were put back.
#[tauri::command]
pub async fn restore_activity_payees(
    cleared: Vec<ClearedPayee>,
    state: ProfileAccess,
) -> Result<usize, String> {
    let context = state.context()?;
    context
        .cash_activity_service()
        .restore_cleared_payees(cleared)
        .await
        .map_err(|e| format!("Failed to restore payees: {}", e))
}

/// The payees proposed for transactions without one.
#[tauri::command]
pub async fn get_payee_suggestions(state: ProfileAccess) -> Result<Vec<PayeeSuggestion>, String> {
    let context = state.context()?;
    context
        .cash_activity_service()
        .payee_suggestions(&context.get_base_currency(), &context.get_timezone())
        .await
        .map_err(|e| format!("Failed to suggest payees: {}", e))
}

/// Creates the accepted payees and sets them on the transactions without one.
#[tauri::command]
pub async fn accept_payee_suggestions(
    accepted: Vec<AcceptedPayeeSuggestion>,
    state: ProfileAccess,
) -> Result<Vec<AppliedPayeeSuggestion>, String> {
    let context = state.context()?;
    context
        .cash_activity_service()
        .accept_payee_suggestions(accepted)
        .await
        .map_err(|e| format!("Failed to accept payee suggestions: {}", e))
}

/// Undoes accepted payee suggestions.
#[tauri::command]
pub async fn undo_payee_suggestions(
    applied: Vec<AppliedPayeeSuggestion>,
    state: ProfileAccess,
) -> Result<(), String> {
    let context = state.context()?;
    context
        .cash_activity_service()
        .undo_payee_suggestions(applied)
        .await
        .map_err(|e| format!("Failed to undo payee suggestions: {}", e))
}

/// The saved subscriptions, the recurring payments found now, and totals.
#[tauri::command]
pub async fn get_subscriptions(state: ProfileAccess) -> Result<SubscriptionsOverview, String> {
    let context = state.context()?;
    context
        .subscription_service()
        .overview(&context.get_base_currency(), &context.get_timezone())
        .await
        .map_err(|e| format!("Failed to load subscriptions: {}", e))
}

/// Confirms or dismisses a recurring payment that was found.
#[tauri::command]
pub async fn decide_subscription(
    decision: NewSubscription,
    state: ProfileAccess,
) -> Result<Subscription, String> {
    let context = state.context()?;
    context
        .subscription_service()
        .decide(decision)
        .await
        .map_err(|e| format!("Failed to save subscription: {}", e))
}

#[tauri::command]
pub async fn update_subscription(
    id: String,
    patch: UpdateSubscription,
    state: ProfileAccess,
) -> Result<Subscription, String> {
    let context = state.context()?;
    context
        .subscription_service()
        .update(&id, patch, &context.get_timezone())
        .await
        .map_err(|e| format!("Failed to update subscription: {}", e))
}

/// Deletes the duplicates of a subscription. Returns the ID of the one kept.
#[tauri::command]
pub async fn merge_subscription_duplicates(
    id: String,
    state: ProfileAccess,
) -> Result<String, String> {
    let context = state.context()?;
    context
        .subscription_service()
        .merge_duplicates(&id)
        .await
        .map_err(|e| format!("Failed to merge subscriptions: {}", e))
}

#[tauri::command]
pub async fn delete_payee(id: String, state: ProfileAccess) -> Result<(), String> {
    let context = state.context()?;
    context
        .payee_service()
        .delete(&id)
        .await
        .map_err(|e| format!("Failed to delete payee: {}", e))
}

#[tauri::command]
pub async fn list_event_types(state: ProfileAccess) -> Result<Vec<EventType>, String> {
    let context = state.context()?;
    if !spending_enabled(&context).await? {
        return Ok(Vec::new());
    }
    context
        .events_service()
        .list_types()
        .await
        .map_err(|e| format!("Failed to list event types: {}", e))
}

#[tauri::command]
pub async fn create_event_type(
    new_type: NewEventType,
    state: ProfileAccess,
) -> Result<EventType, String> {
    let context = state.context()?;
    context
        .events_service()
        .create_type(new_type)
        .await
        .map_err(|e| format!("Failed to create event type: {}", e))
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateEventType {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_optional_color")]
    pub color: Option<Option<String>>,
}

fn deserialize_optional_color<'de, D>(deserializer: D) -> Result<Option<Option<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<String>::deserialize(deserializer).map(Some)
}

#[tauri::command]
pub async fn update_event_type(
    id: String,
    patch: UpdateEventType,
    state: ProfileAccess,
) -> Result<EventType, String> {
    let context = state.context()?;
    context
        .events_service()
        .update_type(&id, patch.name, patch.color)
        .await
        .map_err(|e| format!("Failed to update event type: {}", e))
}

#[tauri::command]
pub async fn delete_event_type(id: String, state: ProfileAccess) -> Result<(), String> {
    let context = state.context()?;
    context
        .events_service()
        .delete_type(&id)
        .await
        .map_err(|e| format!("Failed to delete event type: {}", e))
}

#[tauri::command]
pub async fn list_events(state: ProfileAccess) -> Result<Vec<Event>, String> {
    let context = state.context()?;
    if !spending_enabled(&context).await? {
        return Ok(Vec::new());
    }
    context
        .events_service()
        .list_events()
        .await
        .map_err(|e| format!("Failed to list events: {}", e))
}

#[tauri::command]
pub async fn create_event(event: NewEvent, state: ProfileAccess) -> Result<Event, String> {
    let context = state.context()?;
    context
        .events_service()
        .create_event(event)
        .await
        .map_err(|e| format!("Failed to create event: {}", e))
}

#[tauri::command]
pub async fn update_event(
    id: String,
    patch: UpdateEvent,
    state: ProfileAccess,
) -> Result<Event, String> {
    let context = state.context()?;
    context
        .events_service()
        .update_event(&id, patch)
        .await
        .map_err(|e| format!("Failed to update event: {}", e))
}

#[tauri::command]
pub async fn delete_event(id: String, state: ProfileAccess) -> Result<(), String> {
    let context = state.context()?;
    context
        .events_service()
        .delete_event(&id)
        .await
        .map_err(|e| format!("Failed to delete event: {}", e))
}

#[tauri::command]
pub async fn get_budget(
    period_key: Option<String>,
    state: ProfileAccess,
) -> Result<BudgetSnapshot, String> {
    let context = state.context()?;
    let base_currency = context.get_base_currency();
    let timezone = context.get_timezone();
    context
        .budget_service()
        .get(period_key, &base_currency, &timezone)
        .await
        .map_err(|e| format!("Failed to load budget: {}", e))
}

#[tauri::command]
pub async fn get_budget_readonly(
    period_key: Option<String>,
    state: ProfileAccess,
) -> Result<BudgetSnapshot, String> {
    let context = state.context()?;
    context
        .budget_service()
        .get_readonly(
            period_key,
            &context.get_base_currency(),
            &context.get_timezone(),
        )
        .await
        .map_err(|_| "Failed to load budget snapshot".into())
}
#[tauri::command]
pub async fn get_spending_context(
    state: ProfileAccess,
) -> Result<wealthfolio_spending::cash_activities::SpendingContext, String> {
    state
        .context()?
        .cash_activity_service()
        .context()
        .await
        .map_err(|_| "Failed to load Spending context".into())
}

#[tauri::command]
pub async fn upsert_budget_target(
    target: NewBudgetTarget,
    period_key: Option<String>,
    state: ProfileAccess,
) -> Result<BudgetSnapshot, String> {
    let context = state.context()?;
    let base_currency = context.get_base_currency();
    let timezone = context.get_timezone();
    context
        .budget_service()
        .upsert_target(target, period_key, &base_currency, &timezone)
        .await
        .map_err(|e| format!("Failed to save budget target: {}", e))
}

#[tauri::command]
pub async fn set_budget_targets(
    period_key: String,
    targets: Vec<BudgetTargetInput>,
    state: ProfileAccess,
) -> Result<Vec<BudgetTarget>, String> {
    let context = state.context()?;
    context
        .budget_service()
        .set_targets(&period_key, targets)
        .await
        .map_err(|e| format!("Failed to save budget targets: {}", e))
}

#[tauri::command]
pub async fn delete_budget_targets(
    period_key: String,
    ids: Vec<String>,
    state: ProfileAccess,
) -> Result<(), String> {
    let context = state.context()?;
    context
        .budget_service()
        .delete_targets(&period_key, ids)
        .await
        .map_err(|e| format!("Failed to delete budget targets: {}", e))
}

#[tauri::command]
pub async fn delete_budget_target(
    id: String,
    period_key: Option<String>,
    state: ProfileAccess,
) -> Result<BudgetSnapshot, String> {
    let context = state.context()?;
    let base_currency = context.get_base_currency();
    let timezone = context.get_timezone();
    context
        .budget_service()
        .delete_target(&id, period_key, &base_currency, &timezone)
        .await
        .map_err(|e| format!("Failed to delete budget target: {}", e))
}

#[tauri::command]
pub async fn upsert_budget_rollover_setting(
    setting: NewBudgetRolloverSetting,
    period_key: Option<String>,
    state: ProfileAccess,
) -> Result<BudgetSnapshot, String> {
    let context = state.context()?;
    let base_currency = context.get_base_currency();
    let timezone = context.get_timezone();
    context
        .budget_service()
        .upsert_rollover_setting(setting, period_key, &base_currency, &timezone)
        .await
        .map_err(|e| format!("Failed to save budget rollover setting: {}", e))
}

#[tauri::command]
pub async fn delete_budget_rollover_setting(
    id: String,
    period_key: Option<String>,
    state: ProfileAccess,
) -> Result<BudgetSnapshot, String> {
    let context = state.context()?;
    let base_currency = context.get_base_currency();
    let timezone = context.get_timezone();
    context
        .budget_service()
        .delete_rollover_setting(&id, period_key, &base_currency, &timezone)
        .await
        .map_err(|e| format!("Failed to delete budget rollover setting: {}", e))
}

#[tauri::command]
pub async fn create_budget_group(
    group: NewBudgetGroup,
    period_key: Option<String>,
    state: ProfileAccess,
) -> Result<BudgetSnapshot, String> {
    let context = state.context()?;
    let base_currency = context.get_base_currency();
    let timezone = context.get_timezone();
    context
        .budget_service()
        .create_group(group, period_key, &base_currency, &timezone)
        .await
        .map_err(|e| format!("Failed to create budget group: {}", e))
}

#[tauri::command]
pub async fn update_budget_group(
    id: String,
    patch: UpdateBudgetGroup,
    period_key: Option<String>,
    state: ProfileAccess,
) -> Result<BudgetSnapshot, String> {
    let context = state.context()?;
    let base_currency = context.get_base_currency();
    let timezone = context.get_timezone();
    context
        .budget_service()
        .update_group(&id, patch, period_key, &base_currency, &timezone)
        .await
        .map_err(|e| format!("Failed to update budget group: {}", e))
}

#[tauri::command]
pub async fn delete_budget_group(
    id: String,
    reassign_to_group_id: String,
    period_key: Option<String>,
    state: ProfileAccess,
) -> Result<BudgetSnapshot, String> {
    let context = state.context()?;
    let base_currency = context.get_base_currency();
    let timezone = context.get_timezone();
    context
        .budget_service()
        .delete_group(
            &id,
            &reassign_to_group_id,
            period_key,
            &base_currency,
            &timezone,
        )
        .await
        .map_err(|e| format!("Failed to delete budget group: {}", e))
}

#[tauri::command]
pub async fn assign_category_to_group(
    taxonomy_id: Option<String>,
    category_id: String,
    group_id: String,
    period_key: Option<String>,
    state: ProfileAccess,
) -> Result<BudgetSnapshot, String> {
    let context = state.context()?;
    let base_currency = context.get_base_currency();
    let timezone = context.get_timezone();
    context
        .budget_service()
        .assign_category_to_group(
            taxonomy_id,
            category_id,
            group_id,
            period_key,
            &base_currency,
            &timezone,
        )
        .await
        .map_err(|e| format!("Failed to assign category to group: {}", e))
}

#[tauri::command]
pub async fn reset_budget_groups(
    period_key: Option<String>,
    state: ProfileAccess,
) -> Result<BudgetSnapshot, String> {
    let context = state.context()?;
    let base_currency = context.get_base_currency();
    let timezone = context.get_timezone();
    context
        .budget_service()
        .reset_groups(period_key, &base_currency, &timezone)
        .await
        .map_err(|e| format!("Failed to reset budget groups: {}", e))
}

#[tauri::command]
pub async fn copy_budget_targets(
    source_period_key: String,
    target_period_key: String,
    overwrite: bool,
    state: ProfileAccess,
) -> Result<BudgetSnapshot, String> {
    let context = state.context()?;
    let base_currency = context.get_base_currency();
    let timezone = context.get_timezone();
    context
        .budget_service()
        .copy_period_targets(
            &source_period_key,
            &target_period_key,
            overwrite,
            &base_currency,
            &timezone,
        )
        .await
        .map_err(|e| format!("Failed to copy budget targets: {}", e))
}

#[tauri::command]
pub async fn get_spending_report(
    request: ReportRequest,
    state: ProfileAccess,
) -> Result<MonthlyReport, String> {
    let context = state.context()?;
    let timezone = context.get_timezone();
    let base_currency = context.get_base_currency();
    context
        .spending_analytics_service()
        .monthly_report(request, &timezone, &base_currency)
        .await
        .map_err(|e| format!("Failed to compute spending report: {}", e))
}

#[tauri::command]
pub async fn get_spending_insight(
    request: SpendingInsightRequest,
    state: ProfileAccess,
) -> Result<SpendingInsight, String> {
    let context = state.context()?;
    let currency = context.get_base_currency();
    let timezone = context.get_timezone();
    context
        .spending_insight_service()
        .compute(request, &currency, &timezone)
        .await
        .map_err(|e| format!("Failed to compute spending insight: {}", e))
}

#[tauri::command]
pub async fn get_event_spending_summaries(
    request: Option<EventSummariesRequest>,
    state: ProfileAccess,
) -> Result<Vec<EventSpendingSummary>, String> {
    let context = state.context()?;
    let mut req = request.unwrap_or(EventSummariesRequest {
        start_date: None,
        end_date: None,
        payee_ids: None,
        currency: None,
    });
    if req.currency.is_none() {
        req.currency = Some(context.get_base_currency());
    }
    let timezone = context.get_timezone();
    context
        .spending_analytics_service()
        .event_spending_summaries(req, &timezone)
        .await
        .map_err(|e| format!("Failed to compute event spending summaries: {}", e))
}
