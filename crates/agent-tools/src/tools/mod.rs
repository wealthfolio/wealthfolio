//! Tool implementations.
//!
//! Tools migrate here from `wealthfolio-ai` one at a time; each keeps its
//! existing name, schema, and output shape (guarded by the parity
//! snapshots in `crates/ai/tests/`).

pub mod account_changes;
pub(crate) mod account_scope;
pub mod accounts;
pub mod activities;
pub mod activity_deletions;
pub mod activity_import;
pub mod activity_updates;
pub mod allocation;
pub mod allocation_drift;
pub mod allocation_targets;
pub mod alternative_assets;
pub mod asset_classification;
pub mod asset_lookup;
pub mod asset_market_data;
pub mod asset_taxonomies;
pub mod asset_update;
pub mod cash_balances;
pub mod categorization_context;
pub mod categorization_rules;
pub mod commit_activity;
pub mod commit_asset_classification;
pub mod commit_categorization_rule;
pub mod commit_transaction_categories;
pub mod contribution_limits;
pub mod create_categorization_rule;
mod custom_providers;
pub(crate) mod date_bounds;
pub mod exchange_rates;
pub mod goals;
pub mod health;
pub mod holdings;
pub mod holdings_snapshots;
pub mod income;
pub mod net_worth;
pub mod performance;
pub mod portfolios;
pub mod propose_categories;
pub mod quote_import;
pub mod record_activities;
pub mod record_activity;
pub mod refresh_market_data;
pub mod spending_budgets;
pub mod spending_events;
pub mod spending_import_metadata;
pub mod spending_payees;
pub mod spending_reads;
pub mod spending_recurring;
pub mod spending_rule_management;
pub mod spending_splits;
#[cfg(test)]
pub(crate) mod test_support;
pub mod transaction_categories;
pub mod transfer_links;
pub mod valuation;

pub use accounts::{AccountDto, GetAccounts, GetAccountsArgs, GetAccountsOutput};
pub use activities::{ActivityDto, SearchActivities, SearchActivitiesArgs, SearchActivitiesOutput};
// `allocation::HoldingDto` is intentionally not re-exported here: it would
// collide with `holdings::HoldingDto`. Reach it as `allocation::HoldingDto`.
pub use allocation::{
    AllocationDto, GetAssetAllocation, GetAssetAllocationArgs, GetAssetAllocationOutput,
};
pub use allocation_drift::{
    DriftCategoryDto, DriftHoldingDto, FailedTargetDto, GetAllocationDrift, GetAllocationDriftArgs,
    GetAllocationDriftOutput, TargetDriftDto,
};
pub use allocation_targets::{
    AllocationTargetDto, GetAllocationTargets, GetAllocationTargetsArgs,
    GetAllocationTargetsOutput, TargetCategoryDto, UntargetedCategoryDto,
};
pub use alternative_assets::ListAlternativeAssets;
pub use asset_lookup::ResolvedAssetDto;
pub use asset_taxonomies::{
    AssetTaxonomyAssignmentDto, AssetTaxonomyCategoryDto, AssetTaxonomyDto,
    GetAssetTaxonomyAssignments, GetAssetTaxonomyAssignmentsArgs,
    GetAssetTaxonomyAssignmentsOutput, ListAssetTaxonomies, ListAssetTaxonomiesArgs,
    ListAssetTaxonomiesOutput,
};
pub use cash_balances::{
    AccountCashSummary, CashBalanceEntry, GetCashBalances, GetCashBalancesArgs,
    GetCashBalancesOutput,
};
pub use categorization_context::{
    CategoryExample, CategoryOption, ContextSummary, ListCategorizationContext,
    ListCategorizationContextArgs, ListCategorizationContextOutput, Proposal, TaxonomySummary,
    UnproposedActivity,
};
pub use contribution_limits::{
    ContributionLimitDto, GetContributionLimits, GetContributionLimitsArgs,
    GetContributionLimitsOutput,
};
pub use goals::{GetGoals, GetGoalsArgs, GetGoalsOutput, GoalDto};
pub use health::{GetHealthStatus, GetHealthStatusArgs, GetHealthStatusOutput, HealthIssueDto};
pub use holdings::{GetHoldings, GetHoldingsArgs, GetHoldingsOutput, HoldingDto};
pub use income::{GetIncome, GetIncomeArgs, GetIncomeOutput, TopAssetDto};
pub use net_worth::{
    GetNetWorth, GetNetWorthArgs, GetNetWorthOutput, NetWorthHistoryPointDto, NetWorthLineDto,
};
pub use performance::{
    GetPerformance, GetPerformanceArgs, GetPerformanceOutput, PerformanceAttributionOutput,
    PerformanceDataQualityOutput, PerformanceReturnsOutput, PerformanceRiskOutput,
};
pub use portfolios::{GetPortfolios, GetPortfoliosArgs, GetPortfoliosOutput, PortfolioDto};
pub use valuation::{
    GetValuationHistory, GetValuationHistoryArgs, GetValuationHistoryOutput, ValuationPointDto,
};

// Draft/suggest tools migrated from `wealthfolio-ai`.
pub use asset_classification::{
    AssignmentPreviewDto, CandidateAssignmentPreviewDto, ClassificationChangesDto,
    PrepareAssetClassification, PrepareAssetClassificationArgs, PrepareAssetClassificationOutput,
    PreparedAssignmentInput, PreparedTaxonomyDto,
};
pub use create_categorization_rule::{
    CreateCategorizationRule, CreateCategorizationRuleArgs, CreateCategorizationRuleOutput,
};
pub use propose_categories::{
    AiProposal, ProposalSummary, ProposeCategories, ProposeCategoriesArgs, ProposeCategoriesOutput,
};
pub use record_activities::{
    ActivityDraftRow, BatchValidationSummary, RecordActivities, RecordActivitiesArgs,
    RecordActivitiesOutput,
};
pub use record_activity::{
    AccountOption, ActivityDraft, RecordActivity, RecordActivityArgs, RecordActivityOutput,
    ResolvedAsset, SubtypeOption, ValidationError, ValidationResult,
};

// MCP-only commit tools.
pub use commit_activity::{
    CommitActivityDraft, CommitActivityDraftOutput, CommitActivityDrafts, CommitActivityDraftsArgs,
    CommitActivityDraftsOutput, CommitError, CommittedActivity,
};
pub use commit_asset_classification::{
    CommitAssetClassificationAssignmentInput, CommitAssetClassificationDraft,
    CommitAssetClassificationDraftArgs, CommitAssetClassificationDraftOutput,
    CommittedAssetClassificationAssignment,
};
pub use commit_categorization_rule::{
    CommitCategorizationRule, CommitCategorizationRuleArgs, CommitCategorizationRuleOutput,
};
pub use commit_transaction_categories::{
    CommitTransactionCategories, CommitTransactionCategoriesArgs, CommitTransactionCategoriesOutput,
};

// MCP-only categorization rule tools.
pub use categorization_rules::{
    CategorizationRuleDto, ListCategorizationRules, ListCategorizationRulesArgs,
    ListCategorizationRulesOutput, RerunCategorizationRules, RerunCategorizationRulesArgs,
    RerunCategorizationRulesOutput,
};

// MCP-only transfer linking tools.
pub use transfer_links::{
    FindTransferMatches, FindTransferMatchesArgs, FindTransferMatchesOutput,
    LinkTransferActivities, LinkTransfersOutput, TransferCandidateDto, TransferDto,
    TransferPairDto, TransferPairError, UnlinkTransferActivities, UnlinkTransfersOutput,
    UnlinkedTransferDto,
};

// MCP-only quote import tools.
pub use quote_import::{
    CommitQuoteImport, CommitQuoteImportOutput, PrepareQuoteImport, PrepareQuoteImportOutput,
    QuoteImportArgs, QuoteImportInput, QuoteImportSummary, QuoteRowResult,
};

// MCP-only activity update tools (preview, then apply in place).
pub use activity_updates::{
    ActivityUpdateError, ActivityUpdatePreviewRow, ActivityUpdatePreviewSummary,
    CommitActivityUpdates, CommitActivityUpdatesOutput, FieldChange, PrepareActivityUpdates,
    PrepareActivityUpdatesOutput, StoredChange, UpdatedActivity,
};

pub use transaction_categories::{
    CommitTransactionCategory, CommitTransactionCategoryArgs, ListTransactionCategories,
    ListTransactionCategoriesArgs, PrepareTransactionCategory, PrepareTransactionCategoryArgs,
    TransactionCategoryDraft,
};

// MCP-only activity deletion tools (preview, then delete).
pub use activity_deletions::{
    ActivityDeletionError, ActivityDeletionPreviewRow, ActivityDeletionPreviewSummary,
    CommitActivityDeletions, CommitActivityDeletionsOutput, DeletedActivity,
    PrepareActivityDeletions, PrepareActivityDeletionsOutput,
};

// MCP-only CSV import tools (validate + dedup-safe import pipeline).
pub use activity_import::{
    ActivityImportArgs, ActivityImportRow, CommitActivityImport, CommitActivityImportOutput,
    GetImportMapping, GetImportMappingArgs, ImportPreviewSummary, ImportRowResult,
    PrepareActivityImport, PrepareActivityImportOutput,
};

use std::sync::Arc;

use crate::tool::AgentTool;

/// The v1 read-only tool set, in catalog (and LLM-visible) order — the
/// read tools keep their historical relative order, but all of them are
/// now registered before the assistant's write tools (previously the two
/// kinds were interleaved).
pub fn v1_read_tools() -> Vec<Arc<dyn AgentTool>> {
    vec![
        Arc::new(GetHoldings),
        Arc::new(GetAccounts),
        Arc::new(GetCashBalances),
        Arc::new(SearchActivities),
        Arc::new(GetGoals),
        Arc::new(GetValuationHistory),
        Arc::new(GetIncome),
        Arc::new(GetAssetAllocation),
        Arc::new(GetPerformance),
        Arc::new(GetHealthStatus),
        Arc::new(ListCategorizationContext),
        Arc::new(ListAssetTaxonomies),
        Arc::new(GetAssetTaxonomyAssignments),
        Arc::new(GetPortfolios),
        Arc::new(GetNetWorth),
        Arc::new(GetContributionLimits),
        Arc::new(GetAllocationDrift),
        Arc::new(GetAllocationTargets),
        Arc::new(ListAlternativeAssets),
    ]
}

/// The draft/suggest tools, in catalog (and LLM-visible) order. These prepare
/// drafts or proposals for user review — they never mutate data themselves.
pub fn draft_suggest_tools() -> Vec<Arc<dyn AgentTool>> {
    vec![
        Arc::new(RecordActivity),
        Arc::new(RecordActivities),
        Arc::new(ProposeCategories),
        Arc::new(CreateCategorizationRule),
        Arc::new(PrepareAssetClassification),
    ]
}

/// The MCP-only commit tools that persist reviewed drafts. Never exposed to the
/// in-app assistant (which writes through its confirmation widget instead).
pub fn commit_tools() -> Vec<Arc<dyn AgentTool>> {
    vec![
        Arc::new(CommitActivityDraft),
        Arc::new(CommitActivityDrafts),
        Arc::new(CommitAssetClassificationDraft),
        Arc::new(CommitCategorizationRule),
        Arc::new(CommitTransactionCategories),
    ]
}

/// The MCP-only categorization rule tools: list the saved rules, then re-apply
/// them to the spending accounts. Not exposed to the in-app assistant, whose
/// categorization flow applies rules through list_categorization_context.
pub fn categorization_rule_tools() -> Vec<Arc<dyn AgentTool>> {
    vec![
        Arc::new(ListCategorizationRules),
        Arc::new(RerunCategorizationRules),
        Arc::new(categorization_rules::PreviewCategorizationRules),
        Arc::new(spending_rule_management::PrepareCategorizationRuleChange),
        Arc::new(spending_rule_management::CommitCategorizationRuleChange),
        Arc::new(spending_rule_management::ListCategorizationPresets),
        Arc::new(spending_rule_management::PrepareCategorizationPreset),
        Arc::new(spending_rule_management::CommitCategorizationPreset),
    ]
}

/// The MCP-only CSV import tools: fetch an account's mapping, preview rows
/// (validate + duplicate detection), and import through the real pipeline.
/// Not exposed to the in-app assistant (which has its own `import_csv` flow).
pub fn import_tools() -> Vec<Arc<dyn AgentTool>> {
    vec![
        Arc::new(GetImportMapping),
        Arc::new(PrepareActivityImport),
        Arc::new(CommitActivityImport),
    ]
}

/// The MCP-only transfer linking tools: find unlinked transfers with their
/// candidates, then link or unlink pairs. Not exposed to the in-app assistant,
/// which links through the Link Transfer dialog.
pub fn transfer_link_tools() -> Vec<Arc<dyn AgentTool>> {
    vec![
        Arc::new(FindTransferMatches),
        Arc::new(LinkTransferActivities),
        Arc::new(UnlinkTransferActivities),
    ]
}

/// The MCP-only quote import tools: preview reviewed closing prices for
/// existing assets, then save them as manual quotes. Not exposed to the in-app
/// assistant, which has no confirmation card for quotes.
pub fn quote_import_tools() -> Vec<Arc<dyn AgentTool>> {
    vec![Arc::new(PrepareQuoteImport), Arc::new(CommitQuoteImport)]
}

/// The MCP-only activity update tools: preview corrections (or a void) to
/// existing activities, then apply them in place; and preview deletions, then
/// delete. Not exposed to the in-app assistant, which has no confirmation step
/// for them; users edit and delete in the activity grid.
pub fn activity_update_tools() -> Vec<Arc<dyn AgentTool>> {
    vec![
        Arc::new(PrepareActivityUpdates),
        Arc::new(CommitActivityUpdates),
        Arc::new(PrepareActivityDeletions),
        Arc::new(CommitActivityDeletions),
    ]
}

/// The read-only Spending tools, shared by the in-app assistant and MCP.
pub fn spending_read_tools() -> Vec<Arc<dyn AgentTool>> {
    vec![
        Arc::new(spending_reads::GetSpendingContext),
        Arc::new(spending_reads::SearchSpendingTransactions),
        Arc::new(spending_reads::GetBudget),
        Arc::new(spending_reads::ListSpendingEvents),
        Arc::new(spending_reads::GetSpendingReport),
        Arc::new(spending_reads::GetSpendingInsight),
        Arc::new(spending_reads::GetEventSpendingSummaries),
        Arc::new(spending_payees::ListPayees),
        Arc::new(spending_recurring::GetRecurringPayments),
    ]
}

/// The Spending reviews the in-app assistant shows as confirmation cards:
/// each returns a draft and saves nothing. The card saves the draft through
/// the app's own mutations; their commit tools stay MCP-only.
pub fn spending_review_tools() -> Vec<Arc<dyn AgentTool>> {
    vec![
        Arc::new(spending_payees::PreparePayeeChange),
        Arc::new(spending_payees::PrepareTransactionPayees),
        Arc::new(spending_recurring::PrepareRecurringPaymentChange),
    ]
}

/// Spending reads plus the reviewed Spending workflows. Apart from
/// [`spending_review_tools`], the workflows remain MCP-only until assistant
/// review cards support them. Every tool declares its own read/write scopes.
pub fn spending_access_tools() -> Vec<Arc<dyn AgentTool>> {
    let mut tools = spending_read_tools();
    tools.extend(spending_review_tools());
    tools.extend::<[Arc<dyn AgentTool>; 16]>([
        Arc::new(spending_splits::PrepareSpendingSplits),
        Arc::new(spending_splits::CommitSpendingSplits),
        Arc::new(spending_splits::PrepareSpendingAllocationClear),
        Arc::new(spending_splits::CommitSpendingAllocationClear),
        Arc::new(spending_budgets::PrepareBudgetChange),
        Arc::new(spending_budgets::CommitBudgetChange),
        Arc::new(spending_events::PrepareSpendingEvent),
        Arc::new(spending_events::CommitSpendingEvent),
        Arc::new(spending_events::PrepareSpendingEventTag),
        Arc::new(spending_events::CommitSpendingEventTag),
        Arc::new(spending_import_metadata::PrepareSpendingImportMetadata),
        Arc::new(spending_payees::GetPayeeSuggestions),
        Arc::new(spending_payees::CommitTransactionPayees),
        Arc::new(spending_payees::CommitPayeeSuggestions),
        Arc::new(spending_payees::CommitPayeeChange),
        Arc::new(spending_recurring::CommitRecurringPaymentChange),
    ]);
    tools
}

/// MCP-only category discovery and creation; the assistant has no category
/// creation confirmation widget.
pub fn transaction_category_tools() -> Vec<Arc<dyn AgentTool>> {
    vec![
        Arc::new(ListTransactionCategories),
        Arc::new(PrepareTransactionCategory),
        Arc::new(CommitTransactionCategory),
        Arc::new(transaction_categories::PrepareTransactionCategoryChange),
        Arc::new(transaction_categories::CommitTransactionCategoryChange),
    ]
}

/// MCP-only asset and market-data tools: one asset's market-data setup and
/// price state, its stored quotes, the providers, price refreshes, and fixes
/// to an asset's listing, currency or provider. Not
/// exposed to the in-app assistant, which has no confirmation step for them.
pub fn asset_market_data_tools() -> Vec<Arc<dyn AgentTool>> {
    vec![
        Arc::new(asset_market_data::GetAsset),
        Arc::new(asset_market_data::GetQuoteHistory),
        Arc::new(asset_market_data::GetMarketDataProviders),
        Arc::new(refresh_market_data::RefreshMarketData),
        Arc::new(asset_update::PrepareAssetUpdate),
        Arc::new(asset_update::CommitAssetUpdate),
        Arc::new(custom_providers::CustomProviderTool::Create),
        Arc::new(custom_providers::CustomProviderTool::Update),
        Arc::new(custom_providers::CustomProviderTool::Test),
    ]
}

/// The MCP-only portfolio setup tools: preview and save account creates and
/// updates, read, preview and save holdings snapshots, read exchange rates,
/// and preview and create alternative assets and liabilities. Not exposed to the
/// in-app assistant, which has no confirmation card for them; users manage
/// accounts in Settings and holdings in the holdings editor.
pub fn portfolio_setup_tools() -> Vec<Arc<dyn AgentTool>> {
    vec![
        Arc::new(account_changes::PrepareAccountChange),
        Arc::new(account_changes::CommitAccountChange),
        Arc::new(holdings_snapshots::GetHoldingsSnapshots),
        Arc::new(holdings_snapshots::PrepareHoldingsSnapshot),
        Arc::new(holdings_snapshots::CommitHoldingsSnapshot),
        Arc::new(exchange_rates::GetExchangeRates),
        Arc::new(alternative_assets::PrepareAlternativeAsset),
        Arc::new(alternative_assets::CommitAlternativeAsset),
    ]
}

/// A currency code as core reads it: letters only, any length (USDT is one
/// too). A minor unit such as GBp or ZAc keeps its spelling, since GBp
/// (pence) and GBP (pounds) differ a hundredfold; any other code is
/// uppercased. `None` when the code is empty or not letters.
pub(crate) fn currency_code(code: &str) -> Option<String> {
    let code = code.trim();
    if code.is_empty() || !code.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    Some(
        if wealthfolio_core::fx::currency::get_normalization_rule(code).is_some() {
            code.to_string()
        } else {
            code.to_ascii_uppercase()
        },
    )
}

/// A short fingerprint of a reviewed change, returned by a prepare tool as
/// `reviewId`. Its commit tool takes the change and this ID back and refuses a
/// change that hashes otherwise, so what is saved is what was reviewed.
/// `change` is a typed struct, whose fields serialize in a fixed order; a
/// `Value`'s keys keep their input order under `preserve_order`. Not a secret:
/// it binds the commit to the draft, it doesn't authenticate the caller.
pub(crate) fn review_id<T: serde::Serialize>(change: &T) -> String {
    use sha2::{Digest, Sha256};
    let json = serde_json::to_vec(change).expect("a reviewed change is a plain struct");
    hex::encode(&Sha256::digest(&json)[..8])
}

/// Refuses a commit without a `reviewId`, or whose change doesn't hash to
/// the `reviewId` it came with.
pub(crate) fn check_review_id(
    change_review_id: String,
    given: Option<&str>,
) -> Result<(), crate::tool::AgentToolError> {
    let refuse = |message: &str| Err(crate::tool::AgentToolError::InvalidInput(message.into()));
    match given {
        None => refuse("reviewId is required; pass the one the prepare tool returned with this change"),
        Some(id) if id != change_review_id => refuse(
            "This change differs from the one reviewed; prepare it again and commit the change and reviewId it returns",
        ),
        Some(_) => Ok(()),
    }
}

/// A field that is either left out (keep the stored value) or sent, possibly
/// as null (clear it).
pub(crate) fn present<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de>,
{
    <Option<T> as serde::Deserialize>::deserialize(deserializer).map(Some)
}

/// The result of a commit that saves each row on its own. When every row
/// failed it says `committed: false`, as a refused commit does.
pub(crate) fn batch_result(
    output: impl serde::Serialize,
    saved: usize,
    failed: usize,
) -> Result<crate::tool::AgentToolResult, crate::tool::AgentToolError> {
    let mut content = serde_json::to_value(output)?;
    if saved == 0 && failed > 0 {
        content["committed"] = serde_json::json!(false);
    }
    Ok(crate::tool::AgentToolResult { content })
}

/// After a stored price or snapshot is removed, do what the app's delete
/// actions do: drop cached health results and queue a recalculation from the
/// stored prices. The rows it affects are already marked for a revalue by the
/// removal itself, so a job that cannot start only delays the new valuations.
pub(crate) async fn recalculate_after_removal(env: &dyn crate::env::AgentEnvironment) {
    env.health_service().clear_cache().await;
    if let Err(error) = env
        .request_portfolio_job(wealthfolio_core::quotes::MarketSyncMode::None)
        .await
    {
        log::warn!("Could not queue a recalculation after a removal: {error}");
    }
}

/// Nullable destructive choices must be explicit: missing is not an instruction
/// to delete or clear, even when a client bypasses JSON Schema validation.
pub(crate) fn required_nullable<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de>,
{
    <Option<T> as serde::Deserialize>::deserialize(deserializer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spending_workflow_audits_omit_private_payloads_even_when_malformed() {
        let mut tools = spending_access_tools();
        tools.extend(categorization_rule_tools());
        tools.extend(transaction_category_tools());
        tools.extend([
            Arc::new(categorization_context::ListCategorizationContext) as Arc<dyn AgentTool>,
            Arc::new(propose_categories::ProposeCategories),
            Arc::new(activities::SearchActivities),
        ]);
        let args = serde_json::json!({"query":"private-financial-detail","symbol":"private-financial-detail","notes":"private-financial-detail","pattern":"private-financial-detail",
            "aiProposals":[{"reason":"private-financial-detail"}],"unexpected-private-financial-detail":"private-financial-detail"});
        for tool in tools {
            assert!(
                !tool
                    .sanitize_args_for_audit(&args)
                    .to_string()
                    .contains("private-financial-detail"),
                "{}",
                tool.name()
            );
        }
    }

    /// The catalog order is LLM-visible (tool listing) and mirrors the
    /// read tools' historical relative order — append-only.
    #[test]
    fn a_batch_is_refused_only_when_every_row_failed() {
        let committed = |saved, failed| {
            batch_result(serde_json::json!({}), saved, failed)
                .unwrap()
                .content
                .get("committed")
                .cloned()
        };
        assert_eq!(committed(0, 2), Some(serde_json::json!(false)));
        assert_eq!(committed(1, 1), None);
        assert_eq!(committed(0, 0), None);
    }

    #[test]
    fn v1_read_tools_names_and_order_are_stable() {
        let names: Vec<&str> = v1_read_tools().iter().map(|tool| tool.name()).collect();
        assert_eq!(
            names,
            vec![
                "get_holdings",
                "get_accounts",
                "get_cash_balances",
                "search_activities",
                "get_goals",
                "get_valuation_history",
                "get_income",
                "get_asset_allocation",
                "get_performance",
                "get_health_status",
                "list_categorization_context",
                "list_asset_taxonomies",
                "get_asset_taxonomy_assignments",
                "get_portfolios",
                "get_net_worth",
                "get_contribution_limits",
                "get_allocation_drift",
                "get_allocation_targets",
                "list_alternative_assets",
            ]
        );
    }
}
