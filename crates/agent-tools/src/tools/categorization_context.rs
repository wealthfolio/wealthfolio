//! List Categorization Context tool — prerequisite for `propose_transaction_categories`.
//!
//! Returns the data the agent needs to reason about uncategorized rows:
//! taxonomies, recent few-shot examples, and the list of rows that need
//! AI/manual judgement (already filtered by rules + same-payee history). The
//! widget for this tool is a one-line compact summary; the full review widget
//! comes from `propose_transaction_categories` (which stays in
//! `wealthfolio-ai` and shares [`compute_categorization_state`]).

use chrono::{DateTime, Utc};
use log::debug;
use rust_decimal::prelude::ToPrimitive;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::env::AgentEnvironment;
use crate::scope::AgentScope;
use crate::tool::{AgentTool, AgentToolAccess, AgentToolError, AgentToolResult};
use crate::tools::date_bounds::{optional_date_bound, Bound, DATE_BOUND_DESCRIPTION};
use wealthfolio_core::accounts::account_types;
use wealthfolio_spending::cash_activities::model::CashFlowBucket;
use wealthfolio_spending::cash_activities::{
    CashActivity, CashActivitySearchRequest, CashActivityStatusFilter,
};
use wealthfolio_spending::categorization_rules::matcher::{
    compile_rules, match_compiled_for_taxonomy, RuleSubject,
};
use wealthfolio_spending::payees::normalize_payee;

const DEFAULT_LIMIT: usize = 100;
/// Max rows per categorization call; also caps explicit `activityIds`.
pub const MAX_LIMIT: usize = 100;
const HISTORY_FETCH_LIMIT: usize = 400;
const EXAMPLES_PER_CATEGORY: usize = 3;
const MAX_TOTAL_EXAMPLES: usize = 80;
/// Most payees listed for the model.
const MAX_PAYEES: usize = 200;
/// Max characters of a transaction's notes surfaced to the model.
pub const MAX_NOTES_LEN: usize = 100;

/// Truncate notes to [`MAX_NOTES_LEN`] characters, appending an ellipsis.
pub fn truncate_notes(s: &str) -> String {
    // Use char count consistently — byte len would spuriously truncate UTF-8 strings
    // with multi-byte characters that have fewer than MAX_NOTES_LEN characters.
    if s.chars().count() <= MAX_NOTES_LEN {
        s.to_string()
    } else {
        let mut out = s.chars().take(MAX_NOTES_LEN).collect::<String>();
        out.push('…');
        out
    }
}

/// The payee shown, or without one, the name its source gave. That name is
/// not the payee, which the user may have cleared or deleted.
fn payee_texts(row: &CashActivity) -> (Option<String>, Option<String>) {
    match &row.payee {
        Some(payee) => (Some(truncate_notes(&payee.name)), None),
        None => (None, row.imported_payee.as_deref().map(truncate_notes)),
    }
}

/// The text a row's history is keyed by: the name its source gave the payee
/// when there is one, else the description, else the notes.
fn history_text(row: &CashActivity) -> Option<&str> {
    let activity = &row.activity;
    [
        row.imported_payee.as_deref(),
        activity.description.as_deref(),
    ]
    .into_iter()
    .flatten()
    .find(|text| !text.trim().is_empty())
    .or(activity.notes.as_deref())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryOption {
    pub category_id: String,
    pub key: String,
    pub name: String,
    pub path: String,
    pub color: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PayeeOption {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaxonomySummary {
    pub taxonomy_id: String,
    pub taxonomy_name: String,
    pub categories: Vec<CategoryOption>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryExample {
    pub category_id: String,
    pub category_path: String,
    pub notes: String,
    /// The source's statement text, when the row has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payee: Option<String>,
    /// The name its source gave, when the row has no payee.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imported_payee: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Proposal {
    pub activity_id: String,
    pub activity_date: String,
    pub amount: f64,
    pub currency: String,
    pub notes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payee: Option<String>,
    /// The name its source gave, when the row has no payee.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imported_payee: Option<String>,
    pub taxonomy_id: String,
    pub category_id: String,
    pub category_path: String,
    pub confidence: f32,
    /// "rule" | "history" | "ai"
    pub source: String,
    pub explanation: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnproposedActivity {
    pub activity_id: String,
    pub activity_date: String,
    pub amount: f64,
    pub currency: String,
    pub notes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payee: Option<String>,
    /// The name its source gave, when the row has no payee.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imported_payee: Option<String>,
    pub reason: String,
    /// Only this taxonomy is compatible with the current cash-flow bucket.
    #[serde(default)]
    pub allowed_taxonomy_id: Option<String>,
}

/// Filters shared by `list_categorization_context` and
/// `propose_transaction_categories`.
#[derive(Debug, Default)]
pub struct CategorizationFilters {
    pub activity_ids: Option<Vec<String>>,
    pub account_ids: Option<Vec<String>>,
    pub status: Option<String>,
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    pub limit: Option<u32>,
}

/// Result of the shared deterministic categorization pass.
pub struct CategorizationState {
    pub is_empty: bool,
    pub total: usize,
    pub protected_splits: usize,
    pub proposals: Vec<Proposal>,
    pub unproposed: Vec<UnproposedActivity>,
    pub taxonomies: Vec<TaxonomySummary>,
    pub examples: Vec<CategoryExample>,
    /// (taxonomy_id, category_key) -> (taxonomy_id, category_id, path). Used to
    /// resolve agent-supplied category keys back to live IDs.
    pub key_lookup: HashMap<(String, String), (String, String, String)>,
}

/// Rows one categorization call reads: the requested limit, capped at
/// `MAX_LIMIT`, or `DEFAULT_LIMIT`.
fn effective_limit(limit: Option<u32>) -> usize {
    limit
        .map(|n| (n as usize).min(MAX_LIMIT))
        .unwrap_or(DEFAULT_LIMIT)
        .max(1)
}

/// Shared deterministic pass — fetches activities + taxonomies + history, runs
/// rules + same-payee match, returns the full state. Used by both
/// `propose_transaction_categories` (which then merges agent aiProposals) and
/// `list_categorization_context` (which exposes the agent-facing context only).
pub async fn compute_categorization_state(
    env: &dyn AgentEnvironment,
    mut filters: CategorizationFilters,
) -> Result<CategorizationState, AgentToolError> {
    filters.start_date =
        optional_date_bound(env, "startDate", filters.start_date.take(), Bound::Start)?;
    filters.end_date = optional_date_bound(env, "endDate", filters.end_date.take(), Bound::End)?;
    let limit = effective_limit(filters.limit);

    let status = match filters.status.as_deref() {
        Some("all") => CashActivityStatusFilter::All,
        Some("needs_review") => CashActivityStatusFilter::NeedsReview,
        _ => CashActivityStatusFilter::Uncategorized,
    };

    let cash = env.cash_activity_service();
    let mut targets = if let Some(ids) = filters.activity_ids.as_ref() {
        validate_explicit_activity_ids(ids)?;
        let mut targets = cash
            .get_by_activity_ids(ids)
            .await
            .map_err(|e| AgentToolError::ExecutionFailed(e.to_string()))?;
        let account_type_by_id = account_types_for_targets(env, &targets)?;
        retain_explicit_targets(&mut targets, &filters, status, &account_type_by_id)?;
        targets.truncate(limit);
        targets
    } else {
        let target_request = CashActivitySearchRequest {
            account_ids: filters.account_ids.clone(),
            status,
            start_date: filters.start_date.clone(),
            end_date: filters.end_date.clone(),
            limit,
            ..Default::default()
        };
        cash.search(target_request)
            .await
            .map_err(|e| AgentToolError::ExecutionFailed(e.to_string()))?
            .items
    };
    let protected_splits = targets.iter().filter(|row| !row.splits.is_empty()).count();
    targets.retain(|row| row.splits.is_empty());
    if targets.is_empty() {
        return Ok(CategorizationState {
            is_empty: true,
            total: 0,
            protected_splits,
            proposals: Vec::new(),
            unproposed: Vec::new(),
            // Keep the categories so "nothing matched" never reads as
            // "nothing configured".
            taxonomies: load_activity_taxonomies(env)?.summaries,
            examples: Vec::new(),
            key_lookup: HashMap::new(),
        });
    }
    let history_account_ids = filters.account_ids.clone().or_else(|| {
        filters.activity_ids.as_ref().map(|_| {
            let mut ids = targets
                .iter()
                .map(|item| item.activity.account_id.clone())
                .collect::<Vec<_>>();
            ids.sort();
            ids.dedup();
            ids
        })
    });

    let TaxonomyCatalog {
        summaries: taxonomy_summaries,
        category_lookup,
        key_lookup,
    } = load_activity_taxonomies(env)?;

    let history_request = CashActivitySearchRequest {
        account_ids: history_account_ids,
        status: CashActivityStatusFilter::Categorized,
        limit: HISTORY_FETCH_LIMIT,
        ..Default::default()
    };
    let history_response = cash
        .search(history_request)
        .await
        .map_err(|e| AgentToolError::ExecutionFailed(e.to_string()))?;

    let mut payee_map: HashMap<(String, String), HashMap<(String, String), usize>> = HashMap::new();
    for item in &history_response.items {
        let Some(text) = history_text(item) else {
            continue;
        };
        let payee_key = normalize_payee(text);
        if payee_key.is_empty() {
            continue;
        }
        let key = (payee_key, item.activity.effective_type().to_string());
        for asg in &item.assignments {
            payee_map
                .entry(key.clone())
                .or_default()
                .entry((asg.taxonomy_id.clone(), asg.category_id.clone()))
                .and_modify(|c| *c += 1)
                .or_insert(1);
        }
    }

    let mut per_cat_count: HashMap<String, usize> = HashMap::new();
    let mut examples = Vec::new();
    for item in &history_response.items {
        if examples.len() >= MAX_TOTAL_EXAMPLES {
            break;
        }
        if history_text(item).is_none() {
            continue;
        }
        let notes = item.activity.notes.as_deref().unwrap_or("");
        for asg in &item.assignments {
            let count = per_cat_count.entry(asg.category_id.clone()).or_insert(0);
            if *count >= EXAMPLES_PER_CATEGORY {
                continue;
            }
            let Some((_tax_id, _tax_name, _cat_name, path, _color)) =
                category_lookup.get(&asg.category_id)
            else {
                continue;
            };
            let (payee, imported_payee) = payee_texts(item);
            examples.push(CategoryExample {
                category_id: asg.category_id.clone(),
                category_path: path.clone(),
                notes: truncate_notes(notes),
                description: item.activity.description.as_deref().map(truncate_notes),
                payee,
                imported_payee,
            });
            *count += 1;
            break;
        }
    }

    let rules_service = env.categorization_rules_service();
    let all_rules = rules_service
        .list()
        .await
        .map_err(|e| AgentToolError::ExecutionFailed(e.to_string()))?;
    let payees = cash
        .payee_directory()
        .await
        .map_err(|e| AgentToolError::ExecutionFailed(e.to_string()))?;
    let compiled_rules = compile_rules(&all_rules, &payees);

    let total = targets.len();
    let mut proposals = Vec::new();
    let mut unproposed = Vec::new();
    for target in &targets {
        let Some(expected_taxonomy) = target.cash_flow_bucket.taxonomy_id() else {
            continue;
        };
        let act = &target.activity;
        let amount = act.amount.and_then(|d| d.to_f64()).unwrap_or(0.0);
        let date = act.activity_date.format("%Y-%m-%d").to_string();
        let notes_trimmed = act.notes.as_deref().map(truncate_notes);
        let description_trimmed = act.description.as_deref().map(truncate_notes);
        let (payee, imported_payee) = payee_texts(target);

        let subject = RuleSubject::new(
            act,
            target.imported_payee.as_deref(),
            target.payee.as_ref().map(|payee| payee.id.as_str()),
        );
        let rule_match =
            match_compiled_for_taxonomy(&compiled_rules, Some(expected_taxonomy), &subject);
        if let Some(m) = rule_match {
            if let (Some(tax_id), Some(cat_id)) =
                (m.rule.taxonomy_id.clone(), m.rule.category_id.clone())
            {
                if let Some((_, _, _, path, _)) = category_lookup
                    .get(&cat_id)
                    .filter(|(actual_tax, ..)| tax_id == expected_taxonomy && *actual_tax == tax_id)
                {
                    proposals.push(Proposal {
                        activity_id: act.id.clone(),
                        activity_date: date.clone(),
                        amount,
                        currency: act.currency.clone(),
                        notes: notes_trimmed.clone(),
                        description: description_trimmed.clone(),
                        payee: payee.clone(),
                        imported_payee: imported_payee.clone(),
                        taxonomy_id: tax_id,
                        category_id: cat_id,
                        category_path: path.clone(),
                        confidence: 0.95,
                        source: "rule".to_string(),
                        explanation: format!("Matched rule \"{}\".", m.rule.name),
                    });
                    continue;
                }
            }
        }

        let history_match = history_text(target)
            .map(normalize_payee)
            .filter(|k| !k.is_empty())
            .and_then(|key| {
                payee_map
                    .get(&(key, act.effective_type().to_string()))
                    .cloned()
            })
            .and_then(|by_cat| {
                by_cat
                    .into_iter()
                    .max_by_key(|(_, count)| *count)
                    .map(|((tax_id, cat_id), count)| (tax_id, cat_id, count))
            });

        if let Some((tax_id, cat_id, count)) = history_match {
            if let Some((_, _, _, path, _)) = category_lookup
                .get(&cat_id)
                .filter(|(actual_tax, ..)| tax_id == expected_taxonomy && *actual_tax == tax_id)
            {
                let confidence = if count >= 3 {
                    0.92
                } else if count == 2 {
                    0.82
                } else {
                    0.7
                };
                proposals.push(Proposal {
                    activity_id: act.id.clone(),
                    activity_date: date,
                    amount,
                    currency: act.currency.clone(),
                    notes: notes_trimmed,
                    description: description_trimmed,
                    payee,
                    imported_payee,
                    taxonomy_id: tax_id,
                    category_id: cat_id,
                    category_path: path.clone(),
                    confidence,
                    source: "history".to_string(),
                    explanation: format!("Matched same payee in {} prior transaction(s).", count),
                });
                continue;
            }
        }

        unproposed.push(UnproposedActivity {
            activity_id: act.id.clone(),
            activity_date: date,
            amount,
            currency: act.currency.clone(),
            notes: notes_trimmed,
            description: description_trimmed,
            payee,
            imported_payee,
            reason: "No rule or history match — needs AI or manual judgement.".to_string(),
            allowed_taxonomy_id: Some(expected_taxonomy.to_string()),
        });
    }

    Ok(CategorizationState {
        is_empty: false,
        total,
        protected_splits,
        proposals,
        unproposed,
        taxonomies: taxonomy_summaries,
        examples,
        key_lookup,
    })
}

/// Reject explicit `activityIds` lists larger than [`MAX_LIMIT`].
pub fn validate_explicit_activity_ids(ids: &[String]) -> Result<(), AgentToolError> {
    if ids.len() > MAX_LIMIT {
        return Err(AgentToolError::InvalidInput(format!(
            "activityIds supports at most {MAX_LIMIT} ids"
        )));
    }
    Ok(())
}

/// category_id -> (taxonomy_id, taxonomy_name, category_name, path, color)
type CategoryInfo = (String, String, String, String, String);

/// The activity-scope taxonomies and the lookups built from them.
struct TaxonomyCatalog {
    summaries: Vec<TaxonomySummary>,
    category_lookup: HashMap<String, CategoryInfo>,
    key_lookup: HashMap<(String, String), (String, String, String)>,
}

fn load_activity_taxonomies(env: &dyn AgentEnvironment) -> Result<TaxonomyCatalog, AgentToolError> {
    let all_taxonomies = env
        .taxonomy_service()
        .get_taxonomies_with_categories()
        .map_err(|e| AgentToolError::ExecutionFailed(e.to_string()))?;
    let activity_taxonomies: Vec<_> = all_taxonomies
        .into_iter()
        .filter(|t| {
            t.taxonomy.scope == "activity"
                && wealthfolio_core::taxonomies::TRANSACTION_CATEGORY_TAXONOMY_IDS
                    .contains(&t.taxonomy.id.as_str())
        })
        .collect();

    let mut category_lookup: HashMap<String, CategoryInfo> = HashMap::new();
    let mut key_lookup: HashMap<(String, String), (String, String, String)> = HashMap::new();
    let mut taxonomy_summaries = Vec::with_capacity(activity_taxonomies.len());
    for entry in &activity_taxonomies {
        let cats_by_id: HashMap<&str, &_> = entry
            .categories
            .iter()
            .map(|c| (c.id.as_str(), c))
            .collect();
        let mut options = Vec::with_capacity(entry.categories.len());
        for cat in &entry.categories {
            let path = build_category_path(cat, &cats_by_id);
            category_lookup.insert(
                cat.id.clone(),
                (
                    entry.taxonomy.id.clone(),
                    entry.taxonomy.name.clone(),
                    cat.name.clone(),
                    path.clone(),
                    cat.color.clone(),
                ),
            );
            key_lookup.insert(
                (entry.taxonomy.id.clone(), cat.key.clone()),
                (entry.taxonomy.id.clone(), cat.id.clone(), path.clone()),
            );
            options.push(CategoryOption {
                category_id: cat.id.clone(),
                key: cat.key.clone(),
                name: cat.name.clone(),
                path,
                color: cat.color.clone(),
            });
        }
        taxonomy_summaries.push(TaxonomySummary {
            taxonomy_id: entry.taxonomy.id.clone(),
            taxonomy_name: entry.taxonomy.name.clone(),
            categories: options,
        });
    }
    Ok(TaxonomyCatalog {
        summaries: taxonomy_summaries,
        category_lookup,
        key_lookup,
    })
}

/// Apply account/date/status filters to explicitly-requested targets,
/// mirroring what the search path enforces server-side.
pub fn retain_explicit_targets(
    targets: &mut Vec<CashActivity>,
    filters: &CategorizationFilters,
    status: CashActivityStatusFilter,
    account_type_by_id: &HashMap<String, String>,
) -> Result<(), AgentToolError> {
    let allowed_accounts: Option<HashSet<String>> = filters
        .account_ids
        .as_ref()
        .filter(|ids| !ids.is_empty())
        .map(|ids| ids.iter().cloned().collect());
    let start = parse_filter_datetime("startDate", filters.start_date.as_deref())?;
    let end = parse_filter_datetime("endDate", filters.end_date.as_deref())?;

    targets.retain(|item| {
        if let Some(account_ids) = &allowed_accounts {
            if !account_ids.contains(&item.activity.account_id) {
                return false;
            }
        }
        if let Some(start) = start.as_ref() {
            if &item.activity.activity_date < start {
                return false;
            }
        }
        if let Some(end) = end.as_ref() {
            if &item.activity.activity_date > end {
                return false;
            }
        }

        let has_category = is_neutral_visible_target(item, account_type_by_id)
            || !item.assignments.is_empty()
            || !item.splits.is_empty();
        match status {
            CashActivityStatusFilter::All => true,
            CashActivityStatusFilter::NeedsReview => item.activity.needs_review,
            CashActivityStatusFilter::Uncategorized => !has_category,
            CashActivityStatusFilter::Categorized => has_category,
            // Not offered by these tools.
            CashActivityStatusFilter::NoPayee | CashActivityStatusFilter::ToReview => false,
        }
    });

    Ok(())
}

fn account_types_for_targets(
    env: &dyn AgentEnvironment,
    targets: &[CashActivity],
) -> Result<HashMap<String, String>, AgentToolError> {
    let account_ids = targets
        .iter()
        .map(|item| item.activity.account_id.clone())
        .collect::<HashSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    if account_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let accounts = env
        .account_service()
        .get_accounts_by_ids(&account_ids)
        .map_err(|e| AgentToolError::ExecutionFailed(e.to_string()))?;
    Ok(accounts
        .into_iter()
        .map(|account| (account.id, account.account_type))
        .collect())
}

fn is_neutral_visible_target(
    item: &CashActivity,
    account_type_by_id: &HashMap<String, String>,
) -> bool {
    account_type_by_id
        .get(&item.activity.account_id)
        .is_some_and(|account_type| {
            account_type == account_types::CREDIT_CARD
                && matches!(
                    item.activity.effective_type(),
                    "TRANSFER_IN" | "TRANSFER_OUT"
                )
                && item.activity.source_group_id.is_some()
                // A card transfer out to an investing account is a saving and
                // still needs a savings category.
                && item.cash_flow_bucket == CashFlowBucket::Neutral
        })
}

fn parse_filter_datetime(
    field: &str,
    value: Option<&str>,
) -> Result<Option<DateTime<Utc>>, AgentToolError> {
    value
        .map(|value| DateTime::parse_from_rfc3339(value).map(|date| date.with_timezone(&Utc)))
        .transpose()
        .map_err(|e| AgentToolError::InvalidInput(format!("Invalid {field}: {e}")))
}

/// Build "Parent / Child" path for a category, capped at depth 8 to survive
/// accidental cycles.
pub fn build_category_path(
    cat: &wealthfolio_core::taxonomies::Category,
    cats_by_id: &HashMap<&str, &wealthfolio_core::taxonomies::Category>,
) -> String {
    let mut parts = vec![cat.name.clone()];
    let mut current_parent = cat.parent_id.as_deref();
    let mut depth = 0;
    while let Some(pid) = current_parent {
        if depth > 8 {
            break;
        }
        if let Some(parent) = cats_by_id.get(pid) {
            parts.push(parent.name.clone());
            current_parent = parent.parent_id.as_deref();
        } else {
            break;
        }
        depth += 1;
    }
    parts.reverse();
    parts.join(" / ")
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListCategorizationContextArgs {
    pub activity_ids: Option<Vec<String>>,
    pub account_ids: Option<Vec<String>>,
    pub status: Option<String>,
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextSummary {
    pub total: usize,
    /// Rows pre-matched by rules or same-payee history. The agent doesn't need
    /// AI proposals for these, but they are not applied until the review widget
    /// is rendered and confirmed.
    pub deterministically_proposed: usize,
    /// Rows the agent should propose categories for via
    /// `propose_transaction_categories(aiProposals: [...])`.
    pub needs_ai_judgement: usize,
    pub protected_splits: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListCategorizationContextOutput {
    /// Activity-scope taxonomies — the universe of `categoryKey`s the agent may pick from.
    pub taxonomies: Vec<TaxonomySummary>,
    /// Recent user-confirmed categorizations (few-shot signal).
    pub examples: Vec<CategoryExample>,
    /// Rows the agent should infer categories for.
    pub unproposed: Vec<UnproposedActivity>,
    /// The user's payees by name, at most [`MAX_PAYEES`] of them. None while
    /// Spending is off.
    #[serde(default)]
    pub payees: Vec<PayeeOption>,
    /// How many payees there are.
    #[serde(default)]
    pub payee_count: usize,
    pub summary: ContextSummary,
    /// Instructional state for the chat agent. This is intentionally explicit
    /// because "0 need AI judgement" still requires a proposal widget when
    /// deterministic rule/history matches exist.
    pub next_step: String,
}

/// Tool returning the categorization context (taxonomies, examples,
/// unproposed rows) the agent needs before proposing categories.
pub struct ListCategorizationContext;

#[async_trait::async_trait]
impl AgentTool for ListCategorizationContext {
    fn name(&self) -> &'static str {
        "list_categorization_context"
    }

    fn description(&self) -> &'static str {
        "Prerequisite for `propose_transaction_categories`. Returns the activity-scope \
         taxonomies, recent few-shot examples, and the list of cash transactions that \
         need AI categorization (rows pre-matched by rules or same-payee history \
         are excluded from `unproposed` but are NOT applied). Also lists the user's \
         `payees` (at most 200 of `payeeCount`, by name), whose ids rules can set or \
         match. After receiving this result, \
         call `propose_transaction_categories` with the SAME filters to render the review \
         widget whenever `summary.total > 0`. If `unproposed` is empty / \
         `needsAiJudgement` is 0, call it with `aiProposals: []`; otherwise infer the best \
         `taxonomyId` + `categoryKey` pair for each `unproposed` row from `taxonomies` \
         using `examples` + merchant-name knowledge, then pass those as `aiProposals`. \
         Never tell the user categories were applied from this context result alone. \
         Do NOT pass `accountIds` for generic mentions like 'credit card' — the \
         spending settings already restrict to opted-in accounts."
    }

    fn input_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "activityIds": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Optional explicit set of activity IDs."
                },
                "accountIds": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "OMIT unless the user names a specific account by exact name or ID."
                },
                "status": {
                    "type": "string",
                    "enum": ["uncategorized", "all", "needs_review"],
                    "description": "Default: uncategorized."
                },
                "startDate": { "type": "string", "description": DATE_BOUND_DESCRIPTION },
                "endDate":   { "type": "string", "description": DATE_BOUND_DESCRIPTION },
                "limit": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": 100,
                    "description": "Max rows. Default 100."
                }
            }
        })
    }

    fn required_scopes(&self) -> &'static [AgentScope] {
        &[AgentScope::SpendingRead]
    }

    fn access_level(&self) -> AgentToolAccess {
        AgentToolAccess::Read
    }

    fn sanitize_args_for_audit(&self, _: &serde_json::Value) -> serde_json::Value {
        serde_json::json!({"categorizationArguments":"[redacted]"})
    }

    async fn call(
        &self,
        env: Arc<dyn AgentEnvironment>,
        args: serde_json::Value,
    ) -> Result<AgentToolResult, AgentToolError> {
        debug!("list_categorization_context called");
        let args: ListCategorizationContextArgs = serde_json::from_value(args).map_err(|_| {
            AgentToolError::InvalidInput(
                "Invalid categorization arguments; see the input schema".into(),
            )
        })?;
        let same_filters = repeat_filters(&args);
        // Both a search and an explicit id list read at most `limit` rows; an id
        // list no longer than the limit is read whole.
        let limit = effective_limit(args.limit);
        let may_be_cut_short = args
            .activity_ids
            .as_ref()
            .is_none_or(|ids| ids.len() > limit);

        let state = compute_categorization_state(
            env.as_ref(),
            CategorizationFilters {
                activity_ids: args.activity_ids,
                account_ids: args.account_ids,
                status: args.status,
                start_date: args.start_date,
                end_date: args.end_date,
                limit: args.limit,
            },
        )
        .await?;

        let summary = ContextSummary {
            total: state.total,
            deterministically_proposed: state.proposals.len(),
            needs_ai_judgement: state.unproposed.len(),
            protected_splits: state.protected_splits,
        };
        let full_batch = (may_be_cut_short && summary.total + summary.protected_splits >= limit)
            .then_some(limit);
        let next_step = next_step_instruction(&summary, full_batch, &same_filters);

        let cash = env.cash_activity_service();
        let spending = cash
            .context()
            .await
            .map_err(|e| AgentToolError::ExecutionFailed(e.to_string()))?;
        let directory = if spending.enabled {
            cash.payee_directory()
                .await
                .map_err(|e| AgentToolError::ExecutionFailed(e.to_string()))?
        } else {
            Default::default()
        };
        let mut payees: Vec<PayeeOption> = directory
            .shown()
            .map(|payee| PayeeOption {
                id: payee.id.clone(),
                name: payee.name.clone(),
            })
            .collect();
        payees.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
        let payee_count = payees.len();
        payees.truncate(MAX_PAYEES);

        let output = ListCategorizationContextOutput {
            taxonomies: state.taxonomies,
            examples: state.examples,
            unproposed: state.unproposed,
            payees,
            payee_count,
            summary,
            next_step,
        };
        Ok(AgentToolResult {
            content: serde_json::to_value(output)?,
        })
    }
}

/// Names the filter arguments the follow-up `propose_transaction_categories`
/// call must repeat. Dropping one (such as `status`) proposes a different set
/// of rows.
fn repeat_filters(args: &ListCategorizationContextArgs) -> String {
    let mut filters = serde_json::Map::new();
    let mut put = |key: &str, value: serde_json::Value| {
        if !value.is_null() {
            filters.insert(key.to_string(), value);
        }
    };
    put("activityIds", serde_json::json!(args.activity_ids));
    put("accountIds", serde_json::json!(args.account_ids));
    put("status", serde_json::json!(args.status));
    put("startDate", serde_json::json!(args.start_date));
    put("endDate", serde_json::json!(args.end_date));
    put("limit", serde_json::json!(args.limit));
    if filters.is_empty() {
        "no filters".to_string()
    } else {
        format!("the same filters {}", serde_json::Value::Object(filters))
    }
}

/// `full_batch` is the limit when the call filled it, so later matches were
/// not read.
fn next_step_instruction(
    summary: &ContextSummary,
    full_batch: Option<usize>,
    same_filters: &str,
) -> String {
    // Split rows are left as they are and neutral transfers take no category,
    // so neither appears in either list.
    let nothing_to_propose =
        summary.deterministically_proposed == 0 && summary.needs_ai_judgement == 0;
    if let Some(limit) = full_batch.filter(|_| nothing_to_propose) {
        return format!(
            "None of the first {limit} matching transactions needs a category: {} are split transactions, which keep their split categories, and the rest are transfers, which take none. Later matches were not checked. There is no categorization widget to render. Tell the user only the first {limit} were checked and suggest a narrower date range.",
            summary.protected_splits
        );
    }

    if summary.total == 0 {
        return "No matching transactions were found; there is no categorization widget to render."
            .to_string();
    }

    if nothing_to_propose {
        return "None of the matching transactions takes a category; there is no categorization widget to render."
            .to_string();
    }

    if summary.needs_ai_judgement == 0 {
        return format!(
            "Call propose_transaction_categories with aiProposals: [] and {same_filters} to render the review widget. Rule/history matches are draft proposals, not applied categories."
        );
    }

    format!(
        "Infer categories for the {} unproposed row(s), then call propose_transaction_categories with those aiProposals and {same_filters} to render the review widget.",
        summary.needs_ai_judgement
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{DateTime, NaiveDateTime, Utc};
    use rust_decimal::Decimal;
    use wealthfolio_core::activities::{Activity, ActivityStatus};
    use wealthfolio_core::taxonomies::Category;

    // ----- truncate_notes --------------------------------------------------

    #[test]
    fn truncate_notes_short_unchanged() {
        let s = "hello world";
        assert_eq!(truncate_notes(s), s);
    }

    #[test]
    fn truncate_notes_exactly_max_unchanged() {
        let s: String = "a".repeat(MAX_NOTES_LEN);
        assert_eq!(truncate_notes(&s), s);
    }

    #[test]
    fn truncate_notes_long_gets_ellipsis() {
        let s: String = "a".repeat(MAX_NOTES_LEN + 50);
        let out = truncate_notes(&s);
        assert!(out.ends_with('…'));
        // First MAX_NOTES_LEN chars + ellipsis.
        assert_eq!(out.chars().count(), MAX_NOTES_LEN + 1);
    }

    #[test]
    fn truncate_notes_multibyte_truncates_by_char_not_byte() {
        // Each emoji is multi-byte UTF-8 (4 bytes). MAX_NOTES_LEN+10 emojis
        // exceed MAX_NOTES_LEN by char count and would be far over by byte count.
        let s: String = "🍕".repeat(MAX_NOTES_LEN + 10);
        let out = truncate_notes(&s);
        assert!(out.ends_with('…'));
        // Should have exactly MAX_NOTES_LEN pizza chars + 1 ellipsis.
        assert_eq!(out.chars().count(), MAX_NOTES_LEN + 1);
        // And every leading char should be the pizza emoji.
        let pizzas = out
            .chars()
            .take(MAX_NOTES_LEN)
            .filter(|c| *c == '🍕')
            .count();
        assert_eq!(pizzas, MAX_NOTES_LEN);
    }

    #[test]
    fn truncate_notes_multibyte_under_byte_limit_unchanged() {
        // 50 ascii chars ≤ MAX_NOTES_LEN by char, so should be unchanged.
        let s: String = "a".repeat(50);
        assert_eq!(truncate_notes(&s), s);
    }

    // ----- build_category_path --------------------------------------------

    fn make_cat(id: &str, name: &str, parent: Option<&str>) -> Category {
        let now: NaiveDateTime = "2024-01-01T00:00:00"
            .parse()
            .expect("valid timestamp literal");
        Category {
            id: id.to_string(),
            taxonomy_id: "tax1".to_string(),
            parent_id: parent.map(str::to_string),
            name: name.to_string(),
            key: id.to_string(),
            color: "#000000".to_string(),
            description: None,
            sort_order: 0,
            created_at: now,
            updated_at: now,
            icon: None,
        }
    }

    fn make_cash_activity(
        id: &str,
        account_id: &str,
        activity_date: &str,
        needs_review: bool,
        assigned: bool,
    ) -> CashActivity {
        let now = DateTime::parse_from_rfc3339("2024-01-01T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let activity_date = DateTime::parse_from_rfc3339(activity_date)
            .unwrap()
            .with_timezone(&Utc);
        let assignments = if assigned {
            vec![
                wealthfolio_spending::activity_assignments::ActivityTaxonomyAssignment {
                    id: format!("{id}-asg"),
                    activity_id: id.to_string(),
                    taxonomy_id: "spending_categories".to_string(),
                    category_id: "cat-1".to_string(),
                    weight: 10_000,
                    source: "manual".to_string(),
                    created_at: now.naive_utc(),
                    updated_at: now.naive_utc(),
                },
            ]
        } else {
            Vec::new()
        };
        CashActivity {
            activity: Activity {
                description: None,
                id: id.to_string(),
                account_id: account_id.to_string(),
                asset_id: None,
                activity_type: "WITHDRAWAL".to_string(),
                activity_type_override: None,
                source_type: None,
                subtype: None,
                status: ActivityStatus::Posted,
                activity_date,
                settlement_date: None,
                quantity: None,
                unit_price: None,
                amount: Some(Decimal::new(1000, 2)),
                fee: None,
                tax: None,
                currency: "USD".to_string(),
                fx_rate: None,
                notes: Some("test".to_string()),
                metadata: None,
                source_system: None,
                source_record_id: None,
                source_group_id: None,
                idempotency_key: None,
                import_run_id: None,
                is_user_modified: false,
                needs_review,
                created_at: now,
                updated_at: now,
            },
            cash_flow_bucket: CashFlowBucket::Spending,
            assignments,
            splits: Vec::new(),
            event_id: None,
            payee: None,
            imported_payee: None,
            payee_by_hand: false,
            payee_link: None,
            suggested_payee_name: None,
            transfer_link_status: None,
            net_amount: -10.0,
            net_amount_base: None,
            visible_spending_amount: 0.0,
            visible_income_amount: Default::default(),
            cash_balance: None,
            cash_balance_currency: None,
        }
    }

    #[test]
    fn history_is_keyed_by_the_imported_payee_then_the_description_then_the_notes() {
        let mut row = make_cash_activity("row", "acct-1", "2024-06-15T00:00:00Z", false, false);
        row.activity.notes = Some("Lunch".to_string());
        assert_eq!(history_text(&row), Some("Lunch"));
        row.activity.description = Some("CARD 3021".to_string());
        assert_eq!(history_text(&row), Some("CARD 3021"));
        row.imported_payee = Some(" ".to_string());
        assert_eq!(history_text(&row), Some("CARD 3021"));
        row.imported_payee = Some("Cafe Nero".to_string());
        assert_eq!(history_text(&row), Some("Cafe Nero"));
    }

    #[test]
    fn explicit_activity_ids_reject_over_max_limit() {
        let ids = (0..150)
            .map(|i| format!("activity-{i}"))
            .collect::<Vec<_>>();

        let err = validate_explicit_activity_ids(&ids).unwrap_err();

        assert!(matches!(err, AgentToolError::InvalidInput(_)));
    }

    #[test]
    fn explicit_activity_ids_accept_max_limit() {
        let ids = (0..MAX_LIMIT)
            .map(|i| format!("activity-{i}"))
            .collect::<Vec<_>>();

        validate_explicit_activity_ids(&ids).unwrap();
    }

    #[test]
    fn explicit_targets_intersect_account_status_and_date_filters() {
        let mut targets = vec![
            make_cash_activity("keep", "acct-1", "2024-06-15T00:00:00Z", true, false),
            make_cash_activity(
                "wrong-account",
                "acct-2",
                "2024-06-15T00:00:00Z",
                true,
                false,
            ),
            make_cash_activity(
                "wrong-status",
                "acct-1",
                "2024-06-15T00:00:00Z",
                false,
                false,
            ),
            make_cash_activity("too-early", "acct-1", "2024-05-31T23:59:59Z", true, false),
            make_cash_activity("too-late", "acct-1", "2024-07-01T00:00:01Z", true, false),
        ];
        let filters = CategorizationFilters {
            account_ids: Some(vec!["acct-1".to_string()]),
            start_date: Some("2024-06-01T00:00:00Z".to_string()),
            end_date: Some("2024-07-01T00:00:00Z".to_string()),
            ..Default::default()
        };

        retain_explicit_targets(
            &mut targets,
            &filters,
            CashActivityStatusFilter::NeedsReview,
            &HashMap::new(),
        )
        .unwrap();

        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].activity.id, "keep");
    }

    #[test]
    fn explicit_split_targets_are_already_categorized() {
        let mut split = make_cash_activity("split", "acct-1", "2024-06-15T00:00:00Z", false, false);
        let now = chrono::Utc::now().naive_utc();
        split
            .splits
            .push(wealthfolio_spending::activity_splits::ActivitySplit {
                id: "split-1".to_string(),
                activity_id: "split".to_string(),
                taxonomy_id: "spending_categories".to_string(),
                category_id: "cat_groceries".to_string(),
                amount: rust_decimal::Decimal::TEN,
                note: None,
                sort_order: 0,
                created_at: now,
                updated_at: now,
            });
        let mut uncategorized = vec![split.clone()];
        retain_explicit_targets(
            &mut uncategorized,
            &CategorizationFilters::default(),
            CashActivityStatusFilter::Uncategorized,
            &HashMap::new(),
        )
        .unwrap();
        assert!(uncategorized.is_empty());

        let mut categorized = vec![split];
        retain_explicit_targets(
            &mut categorized,
            &CategorizationFilters::default(),
            CashActivityStatusFilter::Categorized,
            &HashMap::new(),
        )
        .unwrap();
        assert_eq!(categorized.len(), 1);
    }

    #[test]
    fn explicit_targets_apply_categorized_status_filter() {
        let mut targets = vec![
            make_cash_activity("assigned", "acct-1", "2024-06-15T00:00:00Z", false, true),
            make_cash_activity("unassigned", "acct-1", "2024-06-15T00:00:00Z", false, false),
        ];

        retain_explicit_targets(
            &mut targets,
            &CategorizationFilters::default(),
            CashActivityStatusFilter::Categorized,
            &HashMap::new(),
        )
        .unwrap();

        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].activity.id, "assigned");
    }

    #[test]
    fn explicit_targets_treat_credit_card_payments_as_categorized() {
        let mut payment =
            make_cash_activity("payment", "card-1", "2024-06-15T00:00:00Z", false, false);
        payment.activity.activity_type = "TRANSFER_IN".to_string();
        payment.activity.source_group_id = Some("payment-group".to_string());
        payment.cash_flow_bucket = CashFlowBucket::Neutral;
        let mut targets = vec![payment];
        let account_type_by_id = HashMap::from([(
            "card-1".to_string(),
            wealthfolio_core::accounts::account_types::CREDIT_CARD.to_string(),
        )]);

        retain_explicit_targets(
            &mut targets,
            &CategorizationFilters::default(),
            CashActivityStatusFilter::Uncategorized,
            &account_type_by_id,
        )
        .unwrap();

        assert!(targets.is_empty());
    }

    #[test]
    fn explicit_targets_treat_linked_credit_card_transfers_out_as_categorized() {
        let mut balance_transfer = make_cash_activity(
            "balance-transfer",
            "card-1",
            "2024-06-15T00:00:00Z",
            false,
            false,
        );
        balance_transfer.activity.activity_type = "TRANSFER_OUT".to_string();
        balance_transfer.activity.source_group_id = Some("balance-transfer-group".to_string());
        balance_transfer.cash_flow_bucket = CashFlowBucket::Neutral;
        // A card transfer out to an investing account is a saving: it still
        // needs a savings category.
        let mut invested =
            make_cash_activity("invested", "card-1", "2024-06-16T00:00:00Z", false, false);
        invested.activity.activity_type = "TRANSFER_OUT".to_string();
        invested.activity.source_group_id = Some("invest-group".to_string());
        invested.cash_flow_bucket = CashFlowBucket::Saving;
        let mut targets = vec![balance_transfer, invested];
        let account_type_by_id = HashMap::from([(
            "card-1".to_string(),
            wealthfolio_core::accounts::account_types::CREDIT_CARD.to_string(),
        )]);

        retain_explicit_targets(
            &mut targets,
            &CategorizationFilters::default(),
            CashActivityStatusFilter::Uncategorized,
            &account_type_by_id,
        )
        .unwrap();

        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].activity.id, "invested");
    }

    #[test]
    fn explicit_targets_do_not_treat_unlinked_credit_card_transfer_as_categorized() {
        let mut payment =
            make_cash_activity("payment", "card-1", "2024-06-15T00:00:00Z", false, false);
        payment.activity.activity_type = "TRANSFER_IN".to_string();
        let mut targets = vec![payment];
        let account_type_by_id = HashMap::from([(
            "card-1".to_string(),
            wealthfolio_core::accounts::account_types::CREDIT_CARD.to_string(),
        )]);

        retain_explicit_targets(
            &mut targets,
            &CategorizationFilters::default(),
            CashActivityStatusFilter::Uncategorized,
            &account_type_by_id,
        )
        .unwrap();

        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].activity.id, "payment");
    }

    #[test]
    fn build_category_path_root() {
        let cat = make_cat("root", "Food", None);
        let map: HashMap<&str, &Category> = HashMap::new();
        assert_eq!(build_category_path(&cat, &map), "Food");
    }

    #[test]
    fn build_category_path_one_level() {
        let parent = make_cat("p", "Parent", None);
        let child = make_cat("c", "Child", Some("p"));
        let map: HashMap<&str, &Category> = [("p", &parent)].into_iter().collect();
        assert_eq!(build_category_path(&child, &map), "Parent / Child");
    }

    #[test]
    fn build_category_path_two_levels() {
        let gp = make_cat("gp", "Grandparent", None);
        let p = make_cat("p", "Parent", Some("gp"));
        let c = make_cat("c", "Child", Some("p"));
        let map: HashMap<&str, &Category> = [("gp", &gp), ("p", &p)].into_iter().collect();
        assert_eq!(
            build_category_path(&c, &map),
            "Grandparent / Parent / Child"
        );
    }

    #[test]
    fn build_category_path_cycle_does_not_loop() {
        // Self-cycle: cat A's parent is A.
        let a = make_cat("a", "A", Some("a"));
        let map: HashMap<&str, &Category> = [("a", &a)].into_iter().collect();
        // If this returns, we passed (no infinite loop). Depth cap is >8.
        let path = build_category_path(&a, &map);
        assert!(path.contains("A"));
        // Total segments capped: starting name + at most 9 parent walks.
        let segments: Vec<&str> = path.split(" / ").collect();
        assert!(segments.len() <= 10, "got {} segments", segments.len());
    }
}
