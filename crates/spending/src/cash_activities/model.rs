use serde::{Deserialize, Serialize};

use crate::activity_assignments::ActivityTaxonomyAssignment;
use crate::activity_splits::ActivitySplit;
use crate::payees::{PayeeLinkState, PayeeSummary};
use wealthfolio_core::activities::Activity;

/// Filter for listing cash activities. All fields optional.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CashActivityFilter {
    /// Restrict to specific accounts (intersected with the spending account list).
    /// If None, all spending accounts are queried.
    pub account_ids: Option<Vec<String>>,
    /// Restrict to a date window (RFC3339 strings on either side; both inclusive).
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    /// Restrict to specific activity_types. If None, defaults to CASH_ACTIVITY_TYPES.
    pub activity_types: Option<Vec<String>>,
}

/// Status filter for cash-activity search.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum CashActivityStatusFilter {
    #[default]
    All,
    NeedsReview,
    Uncategorized,
    Categorized,
    /// Spending and income whose payee was not found yet. One the user cleared
    /// is not here.
    NoPayee,
    /// What needs the user: to review, uncategorized, or, once there are
    /// payees, spending without one while another such row has the same text.
    ToReview,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum CashActivitySortField {
    #[default]
    Date,
    Amount,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum SortDirection {
    Asc,
    #[default]
    Desc,
}

/// Search request for cash activities. Powers the spending Transactions page.
/// All filters optional. Server-side: filters → sort → paginate → join assignments.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CashActivitySearchRequest {
    /// Free-text search over the notes, the description, the payee's name and
    /// its imported name. Case-insensitive contains-match.
    pub search: Option<String>,
    /// Explicit rows, still intersected with eligible Spending accounts and other filters.
    pub activity_ids: Option<Vec<String>>,
    /// Restrict to these accounts (intersected with the spending account list).
    pub account_ids: Option<Vec<String>>,
    /// Restrict to specific activity_types. If None, defaults to CASH_ACTIVITY_TYPES.
    pub activity_types: Option<Vec<String>>,
    /// Filter to activities assigned to any of these top-level categories
    /// (caller is responsible for expanding subcategories).
    pub category_ids: Option<Vec<String>>,
    /// Filter to activities assigned to specific (sub)category ids.
    pub subcategory_ids: Option<Vec<String>>,
    /// Filter to activities tagged with these events (uses Activity.event_id).
    pub event_ids: Option<Vec<String>>,
    /// Filter to activities with any of these payees. `__none__` is those
    /// without one.
    pub payee_ids: Option<Vec<String>>,
    /// Filter to activities in any of these buckets.
    #[serde(default)]
    pub cash_flow_buckets: Option<Vec<CashFlowBucket>>,
    #[serde(default)]
    pub status: CashActivityStatusFilter,
    /// Date window — RFC3339 strings, inclusive.
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    /// Absolute amount range (operates on |amount|), in the base currency
    /// when the search has one. Each amount is converted at its transaction's
    /// date; a row without a rate is kept.
    pub min_amount: Option<f64>,
    pub max_amount: Option<f64>,
    /// Sort. Amounts are compared in the base currency, like the range above;
    /// rows without a rate come last.
    #[serde(default)]
    pub sort_by: CashActivitySortField,
    #[serde(default)]
    pub sort_dir: SortDirection,
    /// Pagination.
    #[serde(default)]
    pub offset: usize,
    #[serde(default = "default_limit")]
    pub limit: usize,
    /// Ask for the cash balance after each row. Filled only when the search
    /// covers exactly one cash or credit-card account that holds no securities.
    #[serde(default)]
    pub include_cash_balances: bool,
}

fn default_limit() -> usize {
    50
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CashFlowBucket {
    Spending,
    Income,
    Saving,
    Neutral,
}

impl CashFlowBucket {
    /// Categories label the economic bucket; they cannot change it.
    pub fn taxonomy_id(self) -> Option<&'static str> {
        match self {
            Self::Spending => Some("spending_categories"),
            Self::Income => Some("income_sources"),
            Self::Saving => Some("savings_categories"),
            Self::Neutral => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferLinkStatus {
    Linked,
    Unlinked,
    Invalid,
}

/// Canonical cash-activity row, returned by every spending read path
/// (`list()` and `search()`). Flattens the portfolio-wide `Activity` and
/// adds the spending-domain enrichments — single-select category assignment
/// and the optional event tag — so callers always get the full shape in one
/// round-trip.
///
/// Why this exists vs `Activity`: the core `Activity` struct is shared with
/// the portfolio/investments path and stays free of spending-domain
/// coupling. The enrichment fields live on the join tables
/// (`activity_taxonomy_assignments`, `activity_events`) and only the
/// spending feature's API surface joins them in.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CashActivity {
    #[serde(flatten)]
    pub activity: Activity,
    /// Accounting bucket for this activity. Categories label the bucket; they do
    /// not move the activity between Spending, Income, Saving, and Neutral.
    pub cash_flow_bucket: CashFlowBucket,
    /// Activity-scope assignments for this row. Typically 0 or 1 (single-select).
    pub assignments: Vec<ActivityTaxonomyAssignment>,
    /// Exact category allocations. When present, these replace the single
    /// assignment for budget/report actuals.
    #[serde(default)]
    pub splits: Vec<ActivitySplit>,
    /// Spending event tag from the `activity_events` join. `None` when untagged.
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event_id: Option<String>,
    /// The payee to show: merges are followed, and a payee this device does
    /// not have is none.
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub payee: Option<PayeeSummary>,
    /// What the bank or file called the other party, which the user cannot
    /// edit. Rules and search read it; it is not shown as the payee.
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub imported_payee: Option<String>,
    /// True when the user set or cleared the payee by hand.
    #[serde(default)]
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub payee_by_hand: bool,
    /// The payee row as stored, none without one: what to send back to put
    /// the payee back after the user cleared it.
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub payee_link: Option<PayeeLinkState>,
    /// The payee name proposed from the bank text, while no payee was found:
    /// as a payee that already has it writes it, else as the text gives it.
    /// Nothing creates it until the user picks it.
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggested_payee_name: Option<String>,
    /// Transfer link state for TRANSFER_IN / TRANSFER_OUT rows. Distinguishes
    /// valid pairs from orphaned or malformed source groups.
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transfer_link_status: Option<TransferLinkStatus>,
    /// Signed cash movement in this row's own currency: positive when money
    /// entered the account, negative when it left, zero when the row moves no
    /// cash (an unposted row, for instance).
    ///
    /// Produced by the same resolver that builds account cash balances, so a
    /// client can sum these directly rather than re-deriving a sign, and the
    /// figures it shows agree with the account page by construction.
    pub net_amount: f64,
    /// `net_amount` in the caller's base currency, converted at this row's own
    /// date. `None` when the caller asked for no conversion, or when this row's
    /// currency has no rate at all.
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub net_amount_base: Option<f64>,
    /// Signed contribution of this row to spending totals, in the row's own
    /// currency: the spending-bucket amount (positive for charges, negative
    /// for refunds) with the portions allocated to excluded categories
    /// removed. Zero for non-spending rows and for rows whose every
    /// allocation is excluded; uncategorized spend is never excluded.
    /// Computed with the same allocator and `ExclusionIndex` as the
    /// insight/report aggregates, so visuals built client-side from rows
    /// agree with the server headline without re-deriving either rule.
    #[serde(default)]
    pub visible_spending_amount: f64,
    /// The cash of this row's account after the row, in
    /// `cash_balance_currency`: filled only when the search asked for balances
    /// and covers exactly one cash or credit-card account that holds no
    /// securities. Taken from the account's whole history, before any filter.
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cash_balance: Option<String>,
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cash_balance_currency: Option<String>,
}

/// What a payee's transactions add up to, in the caller's base currency, each
/// converted at its own date.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PayeeUsage {
    pub payee_id: String,
    pub transaction_count: usize,
    /// Spending less refunds, without excluded categories.
    pub spent: f64,
    pub income: f64,
    /// The date of the newest transaction, RFC3339.
    pub last_date: String,
    /// The names sources gave this payee, most frequent first.
    pub imported_names: Vec<String>,
    /// True when an amount has no exchange rate and is left out.
    pub missing_rates: bool,
}

/// A payee proposed for transactions that have none, grouped by the name
/// their bank text gives.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PayeeSuggestion {
    /// What groups the transactions. Sent back to accept the suggestion.
    pub key: String,
    pub name: String,
    /// The shown payee that already has this name.
    pub payee_id: Option<String>,
    pub transaction_count: usize,
    /// The amounts, without their sign, in the caller's base currency, each
    /// converted at its own date.
    pub total: f64,
    /// True when an amount has no exchange rate and is left out.
    pub missing_rates: bool,
    /// The bank texts, most frequent first, at most three.
    pub texts: Vec<String>,
    /// True when one of its texts says money was moved: what it names may be
    /// one of the user's own accounts, so it is not preselected.
    pub transfer: bool,
    /// The transactions it covers, newest first.
    pub activity_ids: Vec<String>,
}

/// A suggestion the user accepted, maybe with another name.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AcceptedPayeeSuggestion {
    pub key: String,
    pub name: String,
}

/// The payee an accepted suggestion set, and on which transactions. Sent back
/// to undo it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AppliedPayeeSuggestion {
    pub payee_id: String,
    /// True when accepting created the payee.
    pub created: bool,
    pub activity_ids: Vec<String>,
}

/// A signed net in one currency.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CurrencyNet {
    pub currency: String,
    pub amount: f64,
}

/// The net of a filtered set, summed before pagination so it describes the
/// filter rather than the page.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NetSummary {
    /// Always populated. Uses no exchange rates, so it cannot be wrong.
    /// Currencies that net to nothing are omitted.
    pub by_currency: Vec<CurrencyNet>,
    /// One figure in the base currency, for readers who want a single number.
    ///
    /// `None` when there is nothing to convert (a single currency contributes,
    /// so `by_currency` already is the total) or when any contributing currency
    /// has no rate at all — a converted total that silently omitted those rows
    /// would be worse than no total.
    pub converted: Option<CurrencyNet>,
}

/// Paginated response for cash-activity search.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CashActivitySearchResponse {
    pub items: Vec<CashActivity>,
    /// Total rows matching the filters (for pagination UI).
    pub total_count: usize,
    /// Net over the whole filtered set.
    ///
    /// Only the first page carries it (`None` afterwards): clients refetch page
    /// one on every filter change, so later pages would only recompute the same
    /// answer.
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub net: Option<NetSummary>,
    /// Currency that `net_amount_base` on each row — and `net.converted` — are
    /// denominated in. `None` when no conversion was requested.
    ///
    /// Reported rather than left to the client to infer from its own settings:
    /// a cached response outlives a settings change, and labelling those amounts
    /// with the new currency would state a figure in a currency it is not in.
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_currency: Option<String>,
}

/// Effective Spending enrollment; reading it never enables or enrolls accounts.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpendingContext {
    pub enabled: bool,
    pub account_ids: Vec<String>,
    pub excluded_category_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EffectiveCategoryAllocation {
    pub taxonomy_id: String,
    pub category_id: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub amount: rust_decimal::Decimal,
}

impl CashActivity {
    /// Canonical allocations used by Spending calculations: matching splits win
    /// over any legacy single assignment. Amounts are in the transaction currency.
    pub fn effective_allocations(&self) -> Vec<EffectiveCategoryAllocation> {
        let Some(taxonomy_id) = self.cash_flow_bucket.taxonomy_id() else {
            return Vec::new();
        };
        let amount = crate::activity_classification::activity_abs_amount(&self.activity);
        let bucket_amount =
            if self.cash_flow_bucket == CashFlowBucket::Spending && self.net_amount > 0.0 {
                -amount
            } else {
                amount
            };
        crate::activity_allocations::allocations_for_taxonomy(
            &self.activity.id,
            taxonomy_id,
            bucket_amount,
            &crate::activity_allocations::group_assignments(self.assignments.clone()),
            &crate::activity_allocations::group_splits(self.splits.clone()),
        )
        .into_iter()
        .map(|allocation| EffectiveCategoryAllocation {
            taxonomy_id: taxonomy_id.to_string(),
            category_id: allocation.category_id,
            amount: allocation.amount,
        })
        .collect()
    }

    pub fn has_hidden_assignment(&self) -> bool {
        self.cash_flow_bucket.taxonomy_id().is_some_and(|taxonomy| {
            self.splits
                .iter()
                .any(|split| split.taxonomy_id == taxonomy)
                && self
                    .assignments
                    .iter()
                    .any(|assignment| assignment.taxonomy_id == taxonomy)
        })
    }
}
