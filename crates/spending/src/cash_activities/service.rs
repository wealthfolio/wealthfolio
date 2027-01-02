use std::collections::{hash_map::Entry, HashMap, HashSet};
use std::sync::Arc;

use anyhow::Result;
use chrono::{DateTime, Days, NaiveDate, Utc};
use chrono_tz::Tz;
use rust_decimal::Decimal;
use wealthfolio_core::accounts::{
    account_supports_purpose, account_types, Account, AccountPurpose, AccountRepositoryTrait,
};
use wealthfolio_core::activities::{
    application_order, running_cash_balances, shows_running_cash_balance, Activity,
    ActivityCashBalance, ActivityError, ActivityRepositoryTrait, CashLedgerActivity,
    TransferPairResolution, ACTIVITY_TYPE_TRANSFER_IN, ACTIVITY_TYPE_TRANSFER_OUT,
};
use wealthfolio_core::errors::Error as CoreError;
use wealthfolio_core::taxonomies::TaxonomyServiceTrait;
use wealthfolio_core::utils::time_utils::{activity_date_in_tz, parse_user_timezone_or_default};

use super::{
    model::{
        AcceptedPayeeSuggestion, AppliedPayeeSuggestion, CashActivity, CashActivityFilter,
        CashActivitySearchRequest, CashActivitySearchResponse, CashActivitySortField,
        CashActivityStatusFilter, CashFlowBucket, CurrencyNet, NetSummary, PayeeSuggestion,
        PayeeUsage, SortDirection, TransferLinkStatus,
    },
    CASH_ACTIVITY_TYPES,
};
use crate::activity_allocations::{
    group_assignments as group_assignments_owned, group_splits as group_splits_owned,
    AssignmentsByActivity, SplitsByActivity,
};
use crate::activity_assignments::{
    ActivityTaxonomyAssignment, ActivityTaxonomyAssignmentService, BulkCategoryAssignment,
};
use crate::activity_classification::{
    activity_abs_amount, classify_activity, classify_activity_for_aggregation, decimal_to_f64,
    net_amount, neutral_transfer_groups, SpendingClassification,
};
use crate::activity_splits::{ActivitySplit, ActivitySplitRepositoryTrait, NewActivitySplit};
use crate::category_exclusions::{excluded_spending_native, ExclusionIndex};
use crate::error::SpendingError;
use crate::events::EventsService;
use crate::payees::{
    bank_text, is_transfer_text, normalize_payee, suggested_payee, validate_payee_name,
    ActivityPayees, ClearedPayee, NewPayee, PayeeDirectory, PayeeRepositoryTrait, PayeeSummary,
    SuggestedPayee, MIN_SUGGESTED_TRANSACTIONS, PAYEE_SOURCE_MANUAL,
};
use crate::recurring::{PayeePayment, Payment, PaymentDirection, RecurringPayments};
use crate::settings::{SpendingSettings, SpendingSettingsService};

const SPENDING_TAXONOMY: &str = "spending_categories";
const INCOME_TAXONOMY: &str = "income_sources";
const SAVINGS_TAXONOMY: &str = "savings_categories";
const MAX_CASH_ACTIVITY_SEARCH_LIMIT: usize = 1_000;
const MAX_PAYEE_BATCH: usize = 1_000;

/// Service for listing/searching activities scoped to the user's spending accounts.
/// Mutation (create/update/delete) goes through the existing core ActivityService;
/// categorization goes through ActivityTaxonomyAssignmentService.
pub struct CashActivityService {
    activity_repo: Arc<dyn ActivityRepositoryTrait>,
    account_repo: Arc<dyn AccountRepositoryTrait>,
    settings: Arc<SpendingSettingsService>,
    assignments: Arc<ActivityTaxonomyAssignmentService>,
    splits: Arc<dyn ActivitySplitRepositoryTrait>,
    activity_events: Arc<dyn crate::activity_events::ActivityEventsRepositoryTrait>,
    events: Arc<EventsService>,
    fx: Arc<dyn wealthfolio_core::fx::FxServiceTrait>,
    taxonomy_service: Arc<dyn TaxonomyServiceTrait>,
    payees: Arc<dyn PayeeRepositoryTrait>,
}

/// Accounts in scope for a spending query, with the two lookups callers need.
/// A named struct rather than a tuple: `types` and `currencies` are both
/// `HashMap<String, String>` and would be silently transposable by position.
/// Running per-currency net while summarising a filtered set.
struct CurrencyTally {
    currency: String,
    native: Decimal,
    /// `None` once a row in this currency could not be converted.
    converted: Option<Decimal>,
}

struct TargetAccounts {
    ids: Vec<String>,
    types: HashMap<String, String>,
    currencies: HashMap<String, String>,
}

/// What a category's cash-flow bucket check reads: the Spending accounts'
/// types, and the groups neutral within or across the Spending boundary.
struct BucketContext {
    account_types: HashMap<String, String>,
    transfer_groups: HashSet<String>,
}

impl CashActivityService {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        activity_repo: Arc<dyn ActivityRepositoryTrait>,
        account_repo: Arc<dyn AccountRepositoryTrait>,
        settings: Arc<SpendingSettingsService>,
        assignments: Arc<ActivityTaxonomyAssignmentService>,
        splits: Arc<dyn ActivitySplitRepositoryTrait>,
        activity_events: Arc<dyn crate::activity_events::ActivityEventsRepositoryTrait>,
        events: Arc<EventsService>,
        fx: Arc<dyn wealthfolio_core::fx::FxServiceTrait>,
        taxonomy_service: Arc<dyn TaxonomyServiceTrait>,
        payees: Arc<dyn PayeeRepositoryTrait>,
    ) -> Self {
        Self {
            activity_repo,
            account_repo,
            settings,
            assignments,
            splits,
            activity_events,
            events,
            fx,
            taxonomy_service,
            payees,
        }
    }

    pub async fn payee_directory(&self) -> Result<PayeeDirectory> {
        self.payees.directory().await
    }

    async fn payees_of(
        &self,
        activity_ids: impl Iterator<Item = &String>,
    ) -> Result<ActivityPayees> {
        let ids: Vec<String> = activity_ids.cloned().collect();
        ActivityPayees::load(self.payees.as_ref(), &ids).await
    }

    /// Fills each row's payee and imported name.
    async fn with_payees(&self, mut items: Vec<CashActivity>) -> Result<Vec<CashActivity>> {
        let payees = self
            .payees_of(items.iter().map(|item| &item.activity.id))
            .await?;
        for item in &mut items {
            let id = &item.activity.id;
            item.payee = payees.payee(id).map(PayeeSummary::from);
            item.imported_payee = payees.imported_name(id).map(str::to_string);
            item.payee_by_hand = payees.by_hand(id);
            item.payee_link = payees.stored(id);
            item.suggested_payee_name = proposed_payee_name(item, &payees);
        }
        Ok(items)
    }

    /// Sets the payee of these transactions by hand, or clears it by hand when
    /// none is given.
    pub async fn set_payee(&self, activity_ids: &[String], payee_id: Option<String>) -> Result<()> {
        self.ensure_payee_batch(activity_ids).await?;
        self.payees.set_manual(activity_ids, payee_id).await
    }

    /// Sets the payee by hand on those of these transactions that still have
    /// none, whatever happened since they were offered, and returns them.
    pub async fn set_unresolved_payees(
        &self,
        activity_ids: &[String],
        payee_id: String,
    ) -> Result<Vec<String>> {
        self.ensure_payee_batch(activity_ids).await?;
        self.payees
            .set_manual_if_unresolved(activity_ids, payee_id)
            .await
    }

    /// The transactions whose payee was not found yet, that go in the same
    /// direction as this one and have a similar description, or note for those
    /// without one. Newest first.
    pub async fn similar_without_payee(&self, activity_id: &str) -> Result<Vec<CashActivity>> {
        self.ensure_activity_in_spending_scope(activity_id).await?;
        let mut rows = self
            .list_without_payees(CashActivityFilter::default())
            .await?;
        let Some((bucket, text)) = rows
            .iter()
            .find(|row| row.activity.id == activity_id)
            .filter(|row| row.cash_flow_bucket != CashFlowBucket::Neutral)
            .and_then(|row| Some((row.cash_flow_bucket, similar_text(&row.activity)?)))
        else {
            return Ok(Vec::new());
        };
        rows.retain(|row| {
            row.activity.id != activity_id
                && row.cash_flow_bucket == bucket
                && similar_text(&row.activity).as_ref() == Some(&text)
        });
        let payees = self
            .payees_of(rows.iter().map(|row| &row.activity.id))
            .await?;
        rows.retain(|row| payees.is_unresolved(&row.activity.id));
        rows.truncate(MAX_PAYEE_BATCH);
        Ok(rows)
    }

    /// The payees proposed for transactions without one, by the money they
    /// cover. Nothing is stored: each call works them out again.
    pub async fn payee_suggestions(
        &self,
        base: &str,
        timezone: &str,
    ) -> Result<Vec<PayeeSuggestion>> {
        let timezone = parse_user_timezone_or_default(timezone);
        let rows = self
            .list_without_payees(CashActivityFilter::default())
            .await?;
        let payees = self
            .payees_of(rows.iter().map(|row| &row.activity.id))
            .await?;
        let groups = suggestion_groups(&rows, &payees, MIN_SUGGESTED_TRANSACTIONS);
        if groups.is_empty() {
            return Ok(Vec::new());
        }
        let accounts = self
            .settings
            .get()
            .await
            .and_then(|s| self.resolve_target_accounts(None, &s.account_ids))?;
        let mut suggestions: Vec<PayeeSuggestion> = groups
            .into_iter()
            .map(|(key, group)| {
                let mut total = Decimal::ZERO;
                let mut missing_rates = false;
                for row in &group.rows {
                    let Some(amount) = Decimal::from_f64_retain(row.net_amount.abs())
                        .filter(|amount| !amount.is_zero())
                    else {
                        continue;
                    };
                    let account = accounts
                        .currencies
                        .get(&row.activity.account_id)
                        .map(String::as_str);
                    match self.net_amount_in_base(&row.activity, amount, base, account, timezone) {
                        Some(amount) => total += amount,
                        None => missing_rates = true,
                    }
                }
                let name = group.name();
                PayeeSuggestion {
                    payee_id: payees.directory.find_by_name(&name).map(|p| p.id.clone()),
                    transaction_count: group.rows.len(),
                    total: decimal_to_f64(total.abs()),
                    missing_rates,
                    texts: group.texts(),
                    transfer: group.texts.keys().any(|text| is_transfer_text(text)),
                    activity_ids: group
                        .rows
                        .iter()
                        .map(|row| row.activity.id.clone())
                        .collect(),
                    name,
                    key,
                }
            })
            .collect();
        suggestions.sort_by(|a, b| {
            b.total
                .total_cmp(&a.total)
                .then(b.transaction_count.cmp(&a.transaction_count))
                .then_with(|| a.key.cmp(&b.key))
        });
        Ok(suggestions)
    }

    /// Creates the payees of the accepted suggestions and sets them by hand on
    /// the transactions of each that still have none, as a bulk set by the
    /// user does. A suggestion whose transactions all got a payee since is
    /// left out; one with fewer left is still set. Each suggestion is written
    /// on its own.
    pub async fn accept_payee_suggestions(
        &self,
        accepted: Vec<AcceptedPayeeSuggestion>,
    ) -> Result<Vec<AppliedPayeeSuggestion>> {
        let names = accepted
            .iter()
            .map(|suggestion| validate_payee_name(&suggestion.name))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let mut keys = HashSet::new();
        if !accepted
            .iter()
            .all(|suggestion| keys.insert(&suggestion.key))
        {
            return Err(SpendingError::InvalidInput {
                message: "A payee suggestion can be accepted only once".into(),
            }
            .into());
        }
        let rows = self
            .list_without_payees(CashActivityFilter::default())
            .await?;
        let payees = self
            .payees_of(rows.iter().map(|row| &row.activity.id))
            .await?;
        let groups = suggestion_groups(&rows, &payees, 1);
        let mut applied: Vec<AppliedPayeeSuggestion> = Vec::new();
        for (suggestion, name) in accepted.iter().zip(names) {
            let Some(group) = groups.get(&suggestion.key) else {
                continue;
            };
            let payee = self
                .payees
                .find_or_create(NewPayee {
                    name,
                    ..NewPayee::default()
                })
                .await?;
            let created = payees.directory.get(&payee.id).is_none()
                && !applied.iter().any(|done| done.payee_id == payee.id);
            let activity_ids: Vec<String> = group
                .rows
                .iter()
                .map(|row| row.activity.id.clone())
                .collect();
            for chunk in activity_ids.chunks(MAX_PAYEE_BATCH) {
                self.payees
                    .set_manual_if_unresolved(chunk, payee.id.clone())
                    .await?;
            }
            applied.push(AppliedPayeeSuggestion {
                payee_id: payee.id,
                created,
                activity_ids,
            });
        }
        Ok(applied)
    }

    /// Undoes accepted suggestions: the transactions that still have the
    /// payee they were given by hand find theirs automatically again, and a
    /// payee accepting created is deleted once nothing names it.
    pub async fn undo_payee_suggestions(&self, applied: Vec<AppliedPayeeSuggestion>) -> Result<()> {
        let in_scope: HashSet<String> = self
            .list_without_payees(CashActivityFilter::default())
            .await?
            .into_iter()
            .map(|row| row.activity.id)
            .collect();
        let mut deletable = Vec::new();
        for suggestion in &applied {
            let ids: Vec<String> = suggestion
                .activity_ids
                .iter()
                .filter(|id| in_scope.contains(*id))
                .cloned()
                .collect();
            let links = self.payees.links_for_activities(&ids).await?;
            let unchanged: Vec<String> = ids
                .into_iter()
                .filter(|id| {
                    links.get(id).is_some_and(|link| {
                        link.source == PAYEE_SOURCE_MANUAL
                            && link.payee_id.as_deref() == Some(suggestion.payee_id.as_str())
                    })
                })
                .collect();
            for chunk in unchanged.chunks(MAX_PAYEE_BATCH) {
                self.payees.resume_automatic(chunk).await?;
            }
            if suggestion.created && unchanged.len() == suggestion.activity_ids.len() {
                deletable.push(suggestion.payee_id.as_str());
            }
        }
        // One the user merged, or that a transaction, rule or recurring
        // payment has meanwhile, is theirs now and stays.
        for payee_id in deletable {
            self.payees.delete_if_unused(payee_id).await?;
        }
        Ok(())
    }

    /// Puts back the payees of transactions the user cleared, each with the
    /// source it had, so one a rule or an import found is automatic again and
    /// no correction. A row whose payee was chosen again since keeps that
    /// choice. Returns how many were put back.
    pub async fn restore_cleared_payees(&self, cleared: Vec<ClearedPayee>) -> Result<usize> {
        let ids: Vec<String> = cleared
            .iter()
            .map(|cleared| cleared.activity_id.clone())
            .collect();
        self.ensure_payee_batch(&ids).await?;
        for link in cleared.iter().filter_map(|cleared| cleared.link.as_ref()) {
            link.validate()?;
        }
        self.payees.restore_cleared(cleared).await
    }

    /// The accounts of transactions whose payees may all be changed.
    async fn ensure_payee_batch(&self, activity_ids: &[String]) -> Result<Vec<String>> {
        if activity_ids.len() > MAX_PAYEE_BATCH {
            return Err(SpendingError::InvalidInput {
                message: format!(
                    "Payees can be changed for at most {MAX_PAYEE_BATCH} transactions at a time"
                ),
            }
            .into());
        }
        if activity_ids.is_empty() {
            return Ok(Vec::new());
        }
        // The settings and each account are read once for the batch.
        let settings = self.spending_scope().await?;
        let mut accounts: HashMap<String, Account> = HashMap::new();
        let mut account_ids = Vec::new();
        for id in activity_ids {
            let activity = self.scoped_activity(id, &settings, &mut accounts)?;
            if !account_ids.contains(&activity.account_id) {
                account_ids.push(activity.account_id);
            }
        }
        Ok(account_ids)
    }

    /// The accounts of these transactions, when their payees may all be
    /// changed.
    pub(super) async fn payee_accounts(&self, activity_ids: &[String]) -> Result<Vec<String>> {
        self.ensure_payee_batch(activity_ids).await
    }

    /// Makes the transactions' payees automatic again and returns their
    /// accounts. The rule service finds the payees afterwards.
    pub(super) async fn resume_payees(&self, activity_ids: &[String]) -> Result<Vec<String>> {
        let account_ids = self.ensure_payee_batch(activity_ids).await?;
        self.payees.resume_automatic(activity_ids).await?;
        Ok(account_ids)
    }

    /// How each payee is used over all Spending transactions. A payee without
    /// any is left out.
    pub async fn payee_usage(&self, base: &str, timezone: &str) -> Result<Vec<PayeeUsage>> {
        let timezone = parse_user_timezone_or_default(timezone);
        let accounts = self
            .settings
            .get()
            .await
            .and_then(|s| self.resolve_target_accounts(None, &s.account_ids))?;
        let mut usage: HashMap<String, PayeeUsage> = HashMap::new();
        let mut names: HashMap<String, HashMap<String, usize>> = HashMap::new();
        // Newest first, so a payee's first row has its newest date.
        for row in self.list(CashActivityFilter::default()).await? {
            // What Insights leaves out is no payee's business either, even when
            // it kept the payee it had before: transfers between the user's
            // accounts, money back from savings and ignored rows.
            if row.cash_flow_bucket == CashFlowBucket::Neutral {
                continue;
            }
            let Some(payee) = row.payee else {
                continue;
            };
            let entry = usage.entry(payee.id.clone()).or_insert_with(|| PayeeUsage {
                payee_id: payee.id.clone(),
                last_date: row.activity.activity_date.to_rfc3339(),
                ..PayeeUsage::default()
            });
            entry.transaction_count += 1;
            if let Some(name) = row.imported_payee {
                *names.entry(payee.id).or_default().entry(name).or_default() += 1;
            }
            let income = match row.cash_flow_bucket {
                CashFlowBucket::Income => row.net_amount,
                _ => 0.0,
            };
            for (amount, total) in [
                (row.visible_spending_amount, &mut entry.spent),
                (income, &mut entry.income),
            ] {
                if amount == 0.0 {
                    continue;
                }
                let account = accounts.currencies.get(&row.activity.account_id);
                let converted = Decimal::from_f64_retain(amount).and_then(|amount| {
                    let account = account.map(String::as_str);
                    self.net_amount_in_base(&row.activity, amount, base, account, timezone)
                });
                match converted {
                    Some(amount) => *total += decimal_to_f64(amount),
                    None => entry.missing_rates = true,
                }
            }
        }
        for (payee_id, counts) in names {
            let mut counts: Vec<(String, usize)> = counts.into_iter().collect();
            counts.sort_by(|a, b| (b.1, &a.0).cmp(&(a.1, &b.0)));
            if let Some(entry) = usage.get_mut(&payee_id) {
                entry.imported_names = counts.into_iter().map(|(name, _)| name).collect();
            }
        }
        let mut usage: Vec<PayeeUsage> = usage.into_values().collect();
        usage.sort_by(|a, b| a.payee_id.cmp(&b.payee_id));
        Ok(usage)
    }

    /// The posted payments of these days, both included, that have a payee:
    /// spending without refunds, and income. Rows are classified with every
    /// transfer, also those outside the days.
    pub(crate) async fn recurring_payments(
        &self,
        since: NaiveDate,
        until: NaiveDate,
        timezone: Tz,
    ) -> Result<RecurringPayments> {
        let settings = self.settings.get().await?;
        let accounts = self.resolve_target_accounts(None, &settings.account_ids)?;
        // A day more, as `since` starts earlier where the user is east of UTC.
        let start = since.checked_sub_days(Days::new(1)).unwrap_or(since);
        let rows = self
            .list_without_payees(CashActivityFilter {
                start_date: Some(format!("{start}T00:00:00Z")),
                ..CashActivityFilter::default()
            })
            .await?;
        let payees = self
            .payees_of(rows.iter().map(|row| &row.activity.id))
            .await?;
        let mut found = RecurringPayments::default();
        for row in rows {
            let date = activity_date_in_tz(row.activity.activity_date, timezone);
            if date < since || date > until || !row.activity.is_posted() {
                continue;
            }
            let account_id = &row.activity.account_id;
            let newest = found
                .newest_by_account
                .entry(account_id.clone())
                .or_insert(date);
            *newest = date.max(*newest);

            let amount = net_amount(&row.activity, &accounts.types);
            let direction = match row.cash_flow_bucket {
                CashFlowBucket::Spending if amount < Decimal::ZERO => PaymentDirection::Outflow,
                CashFlowBucket::Income if amount > Decimal::ZERO => PaymentDirection::Inflow,
                _ => continue,
            };
            let payee = payees.payee(&row.activity.id).map(PayeeSummary::from);
            let subscription_id = payees.subscription_id(&row.activity.id);
            if payee.is_none() && subscription_id.is_none() {
                continue;
            }
            let category_id = row
                .effective_allocations()
                .into_iter()
                .max_by(|a, b| a.amount.abs().cmp(&b.amount.abs()))
                .map(|allocation| allocation.category_id);
            found.payments.push(PayeePayment {
                payee,
                direction,
                currency: row.activity.currency,
                payment: Payment {
                    activity_id: row.activity.id,
                    account_id: row.activity.account_id,
                    date,
                    amount: amount.abs(),
                    // Only spending can be excluded. In part, it still shows.
                    excluded: direction == PaymentDirection::Outflow
                        && row.visible_spending_amount == 0.0,
                    category_id,
                    subscription_id: subscription_id.map(str::to_string),
                },
            });
        }
        Ok(found)
    }

    /// Resolved exclusion set for `visible_spending_amount`. Only touches the
    /// taxonomy when something is excluded, so the default (empty) setting
    /// costs no extra read on the list/search paths.
    fn spending_exclusions(&self, excluded_category_ids: &[String]) -> Result<ExclusionIndex> {
        if excluded_category_ids.is_empty() {
            return Ok(ExclusionIndex::empty());
        }
        let categories = self
            .taxonomy_service
            .get_taxonomy(SPENDING_TAXONOMY)?
            .map(|taxonomy| taxonomy.categories)
            .unwrap_or_default();
        Ok(ExclusionIndex::from_parent_pairs(
            excluded_category_ids,
            categories
                .iter()
                .map(|c| (c.id.as_str(), c.parent_id.as_deref())),
        ))
    }

    /// Accounts opted in to spending tracking; empty when tracking is disabled.
    /// The same scope the rerun command passes to `rerun_all`.
    pub async fn spending_account_ids(&self) -> Result<Vec<String>> {
        Ok(self.context().await?.account_ids)
    }

    /// Read availability and effective enrollment without exposing other accounts.
    pub async fn context(&self) -> Result<super::model::SpendingContext> {
        let settings = self.settings.get().await?;
        let account_ids = if settings.enabled {
            self.resolve_target_accounts(None, &settings.account_ids)?
                .ids
        } else {
            Vec::new()
        };
        Ok(super::model::SpendingContext {
            enabled: settings.enabled,
            account_ids,
            excluded_category_ids: settings.excluded_category_ids,
        })
    }

    /// List cash activities matching the (legacy) filter, scoped to opted-in
    /// spending accounts. Returns empty vec if spending tracking is disabled
    /// or no accounts opted in.
    ///
    /// Returns `CashActivity` (same shape as `search()` items)
    /// so consumers get the activity row, its category assignments, and its
    /// event tag in a single round-trip. Before the activity_events
    /// refactor, `Activity` carried `event_id` directly; we now JOIN it in
    /// here so the frontend doesn't need a second query (and so a single
    /// regression on either path can't diverge from the other — `list()`
    /// previously missed the event-tag enrichment `search()` got).
    pub async fn list(&self, filter: CashActivityFilter) -> Result<Vec<CashActivity>> {
        let items = self.list_without_payees(filter).await?;
        self.with_payees(items).await
    }

    /// The rows for a rule run, which reads their payees itself: a failure
    /// there must not keep the rows from being categorized.
    pub(super) async fn list_without_payees(
        &self,
        filter: CashActivityFilter,
    ) -> Result<Vec<CashActivity>> {
        let s = self.settings.get().await?;
        if !s.enabled || s.account_ids.is_empty() {
            return Ok(Vec::new());
        }

        let TargetAccounts {
            ids: all_spending_accounts,
            types: account_types,
            ..
        } = self.resolve_target_accounts(None, &s.account_ids)?;
        if all_spending_accounts.is_empty() {
            return Ok(Vec::new());
        }
        let all_spending_account_ids: HashSet<&str> =
            all_spending_accounts.iter().map(String::as_str).collect();
        let requested_accounts = filter
            .account_ids
            .unwrap_or_else(|| all_spending_accounts.clone());
        let target_accounts: HashSet<String> = requested_accounts
            .into_iter()
            .filter(|id| all_spending_account_ids.contains(id.as_str()))
            .collect();
        if target_accounts.is_empty() {
            return Ok(Vec::new());
        }

        let mut activities = self
            .activity_repo
            .get_activities_by_account_ids(&all_spending_accounts)
            .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        let transfer_link_resolution = self.transfer_link_resolution()?;
        let transfer_context_acts: Vec<&Activity> = activities.iter().collect();
        let transfer_groups = neutral_transfer_groups(
            &transfer_context_acts,
            &account_types,
            self.activity_repo.as_ref(),
            self.account_repo.as_ref(),
        )?;
        activities.retain(|a| target_accounts.contains(&a.account_id));

        let allowed_types: Vec<String> = filter
            .activity_types
            .unwrap_or_else(|| CASH_ACTIVITY_TYPES.iter().map(|s| s.to_string()).collect());
        activities.retain(|a| allowed_types.iter().any(|t| t == a.effective_type()));
        retain_classified_cash_activities(&mut activities, &account_types);

        retain_by_date_range(
            &mut activities,
            filter.start_date.as_deref(),
            filter.end_date.as_deref(),
        )?;

        activities.sort_by_key(|a| std::cmp::Reverse(a.activity_date));

        // Batch-enrich with assignments + event tags. Mirrors the tail of
        // `search()`. The ids list is the *retained* rows, so we never fetch
        // joins for activities we've already filtered out.
        let ids: Vec<String> = activities.iter().map(|a| a.id.clone()).collect();
        let asgs = self.assignments.list_for_activities(&ids).await?;
        let mut by_activity = group_assignments_owned(asgs);
        let splits = self.splits.list_for_activities(&ids).await?;
        let mut splits_by_activity = group_splits_owned(splits);
        let mut tag_map = self.activity_events.list_for_activities(&ids).await?;
        let exclusions = self.spending_exclusions(&s.excluded_category_ids)?;
        let items: Vec<CashActivity> = activities
            .into_iter()
            .map(|a| {
                let visible_spending_amount = visible_spending_amount(
                    &a,
                    &account_types,
                    &transfer_groups,
                    &by_activity,
                    &splits_by_activity,
                    &exclusions,
                );
                let assignments = by_activity.remove(&a.id).unwrap_or_default();
                let splits = splits_by_activity.remove(&a.id).unwrap_or_default();
                let event_id = tag_map.remove(&a.id);
                let cash_flow_bucket = cash_flow_bucket_for(&a, &account_types, &transfer_groups);
                let transfer_link_status = transfer_link_status_for(&a, &transfer_link_resolution);
                let net_amount = decimal_to_f64(net_amount(&a, &account_types));
                CashActivity {
                    activity: a,
                    cash_flow_bucket,
                    assignments,
                    splits,
                    event_id,
                    payee: None,
                    imported_payee: None,
                    payee_by_hand: false,
                    payee_link: None,
                    suggested_payee_name: None,
                    transfer_link_status,
                    net_amount,
                    net_amount_base: None,
                    visible_spending_amount,
                    cash_balance: None,
                    cash_balance_currency: None,
                }
            })
            .collect();
        Ok(items)
    }

    /// `net_amount` in `base`, converted at the activity's own date.
    ///
    /// A transaction list reports what a row cost at the time, so each row uses
    /// its own date rather than one snapshot rate for the whole set — see the
    /// note on [`crate::fx::convert`]. That date is resolved in the user's
    /// timezone, matching how the row is grouped on screen and how the holdings
    /// engine picks an acquisition-date rate.
    ///
    /// A rate stored on the activity wins over a lookup, matching how lots
    /// prefer their stored acquisition FX: it is the rate actually applied to
    /// this transaction, not a market rate for the day. It converts into the
    /// *account's* currency though, so it only answers this question when the
    /// account is denominated in the base currency; otherwise it would need
    /// chaining and the lookup is the simpler truth.
    fn net_amount_in_base(
        &self,
        activity: &Activity,
        net: Decimal,
        base: &str,
        account_currency: Option<&str>,
        timezone: Tz,
    ) -> Option<Decimal> {
        if let Some(rate) = stored_base_rate(activity, base, account_currency) {
            return Some(net * rate);
        }
        crate::fx::convert(
            self.fx.as_ref(),
            net,
            &activity.currency,
            base,
            // The user's day, not UTC: a late-evening activity is displayed
            // under — and valued by the holdings engine on — its local date, so
            // taking `.date_naive()` here would price it a day out for anything
            // either side of midnight.
            activity_date_in_tz(activity.activity_date, timezone),
        )
    }

    /// The size of a row's amount in `base`, so that rows in different
    /// currencies can be compared. `None` when there is no rate for it. Without
    /// a `base` the amount is left in its own currency.
    ///
    /// `without_rate` collects the currencies that failed to convert. A lookup
    /// falls back to the latest rate, so one that fails will fail on any date;
    /// asking again for every row would only repeat the queries and the warning.
    fn comparable_amount(
        &self,
        activity: &Activity,
        base: Option<&str>,
        account_currencies: &HashMap<String, String>,
        timezone: Tz,
        without_rate: &mut HashSet<String>,
    ) -> Option<Decimal> {
        let amount = activity.amount.unwrap_or_default().abs();
        let Some(base) = base else {
            return Some(amount);
        };
        // Nothing is nothing in any currency, with or without a rate.
        if amount.is_zero() {
            return Some(amount);
        }
        let account_currency = account_currencies
            .get(&activity.account_id)
            .map(String::as_str);
        if without_rate.contains(&activity.currency)
            && stored_base_rate(activity, base, account_currency).is_none()
        {
            return None;
        }
        let converted = self.net_amount_in_base(activity, amount, base, account_currency, timezone);
        if converted.is_none() {
            without_rate.insert(activity.currency.clone());
        }
        converted
    }

    /// Nets `activities` per currency, and adds a single converted figure when
    /// one is both useful and trustworthy.
    ///
    /// Rows that move no cash contribute nothing and never introduce a currency
    /// of their own. Currencies that net to nothing are dropped.
    fn net_summary(
        &self,
        activities: &[Activity],
        account_types: &HashMap<String, String>,
        account_currencies: &HashMap<String, String>,
        base_currency: Option<&str>,
        timezone: Tz,
    ) -> NetSummary {
        // One pass, tallied per currency: the resolver runs once per activity and
        // the conversion reuses that result rather than recomputing it.
        let mut tallies: Vec<CurrencyTally> = Vec::new();

        for activity in activities {
            let net = net_amount(activity, account_types);
            if net.is_zero() {
                continue;
            }

            let index = match tallies
                .iter()
                .position(|tally| tally.currency == activity.currency)
            {
                Some(index) => index,
                None => {
                    tallies.push(CurrencyTally {
                        currency: activity.currency.clone(),
                        native: Decimal::ZERO,
                        converted: Some(Decimal::ZERO),
                    });
                    tallies.len() - 1
                }
            };
            tallies[index].native += net;

            // Once a currency has failed to convert the answer cannot change, so
            // stop asking: every further attempt is a repository round-trip and a
            // warning for a figure already known to be unavailable.
            if let (Some(base), Some(running)) = (base_currency, tallies[index].converted) {
                let account_currency = account_currencies
                    .get(&activity.account_id)
                    .map(String::as_str);
                tallies[index].converted = self
                    .net_amount_in_base(activity, net, base, account_currency, timezone)
                    .map(|converted| running + converted);
            }
        }

        // A currency whose rows cancel out is not reported, and must not reach
        // the converted total either: converting each row at its own date leaves
        // a residual when the rate moved between them, which would put movement
        // into the headline that appears in no pill.
        let contributing: Vec<&CurrencyTally> = tallies
            .iter()
            .filter(|tally| !tally.native.is_zero())
            .collect();

        let by_currency: Vec<CurrencyNet> = contributing
            .iter()
            .map(|tally| CurrencyNet {
                currency: tally.currency.clone(),
                amount: decimal_to_f64(tally.native),
            })
            .collect();

        // Withheld when a single currency contributes — `by_currency` already is
        // the total, and converting it would only introduce FX drift into a
        // figure that has an exact answer. Withheld when any contributing
        // currency has no rate, since the total would silently omit its rows;
        // `Sum for Option` collapses to `None` if any tally failed.
        let converted = match base_currency {
            Some(base) if contributing.len() > 1 => contributing
                .iter()
                .map(|tally| tally.converted)
                .sum::<Option<Decimal>>()
                .map(|amount| CurrencyNet {
                    currency: base.to_string(),
                    amount: decimal_to_f64(amount),
                }),
            _ => None,
        };

        NetSummary {
            by_currency,
            converted,
        }
    }

    /// Search/filter/paginate cash activities. Powers the spending Transactions page.
    /// Server-side pipeline: filters → sort → paginate → join assignments for the page slice.
    /// `base_currency` is the currency the converted net is denominated in.
    /// Injected by the app-level callers and never sent by the client; `None`
    /// asks for the per-currency breakdown only.
    pub async fn search(
        &self,
        req: CashActivitySearchRequest,
        base_currency: Option<&str>,
        timezone: &str,
    ) -> Result<CashActivitySearchResponse> {
        let timezone = parse_user_timezone_or_default(timezone);
        let s = self.settings.get().await?;
        if !s.enabled || s.account_ids.is_empty() {
            return Ok(CashActivitySearchResponse {
                items: Vec::new(),
                total_count: 0,
                net: Some(NetSummary::default()),
                base_currency: base_currency.map(str::to_string),
            });
        }

        let TargetAccounts {
            ids: all_spending_accounts,
            types: account_types,
            currencies: account_currencies,
        } = self.resolve_target_accounts(None, &s.account_ids)?;
        if all_spending_accounts.is_empty() {
            return Ok(CashActivitySearchResponse {
                items: Vec::new(),
                total_count: 0,
                net: Some(NetSummary::default()),
                base_currency: base_currency.map(str::to_string),
            });
        }
        let all_spending_account_ids: HashSet<&str> =
            all_spending_accounts.iter().map(String::as_str).collect();
        let requested_accounts = req
            .account_ids
            .unwrap_or_else(|| all_spending_accounts.clone());
        let target_accounts: HashSet<String> = requested_accounts
            .into_iter()
            .filter(|id| all_spending_account_ids.contains(id.as_str()))
            .collect();
        if target_accounts.is_empty() {
            return Ok(CashActivitySearchResponse {
                items: Vec::new(),
                total_count: 0,
                net: Some(NetSummary::default()),
                base_currency: base_currency.map(str::to_string),
            });
        }

        let mut activities = self
            .activity_repo
            .get_activities_by_account_ids(&all_spending_accounts)
            .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        let transfer_link_resolution = self.transfer_link_resolution()?;
        let transfer_context_acts: Vec<&Activity> = activities.iter().collect();
        let transfer_groups = neutral_transfer_groups(
            &transfer_context_acts,
            &account_types,
            self.activity_repo.as_ref(),
            self.account_repo.as_ref(),
        )?;
        // Without a payee, a transaction is to review only when its text
        // recurs among all Spending transactions, whatever the filters: one
        // seen once is left to the user.
        let recurring_without_payee = if req.status == CashActivityStatusFilter::ToReview {
            let mut spending: Vec<Activity> = activities
                .iter()
                .filter(|a| CASH_ACTIVITY_TYPES.contains(&a.effective_type()))
                .cloned()
                .collect();
            retain_classified_cash_activities(&mut spending, &account_types);
            let payees = self.payees_of(spending.iter().map(|a| &a.id)).await?;
            recurring_without_payee(&spending, &payees, |a| {
                cash_flow_bucket_for(a, &account_types, &transfer_groups)
            })
        } else {
            HashSet::new()
        };
        activities.retain(|a| target_accounts.contains(&a.account_id));
        // A row's balance counts every earlier row of the account, so it is
        // taken here, before the filters below narrow the list.
        let cash_balances = if req.include_cash_balances {
            self.cash_balances_for(&target_accounts, &activities)?
        } else {
            None
        };

        let allowed_types: Vec<String> = req
            .activity_types
            .unwrap_or_else(|| CASH_ACTIVITY_TYPES.iter().map(|s| s.to_string()).collect());
        activities.retain(|a| allowed_types.iter().any(|t| t == a.effective_type()));
        retain_classified_cash_activities(&mut activities, &account_types);

        retain_by_date_range(
            &mut activities,
            req.start_date.as_deref(),
            req.end_date.as_deref(),
        )?;

        if let Some(events) = req.event_ids.as_deref() {
            if !events.is_empty() {
                // Load per-activity tags from the join table once, then
                // filter in-memory. Mirrors the analytics services' pattern.
                let activity_ids: Vec<String> = activities.iter().map(|a| a.id.clone()).collect();
                let tag_map = self
                    .activity_events
                    .list_for_activities(&activity_ids)
                    .await?;
                activities.retain(|a| {
                    tag_map
                        .get(&a.id)
                        .map(|tag| events.iter().any(|e| e == tag))
                        .unwrap_or(false)
                });
            }
        }

        if let Some(ids) = req.activity_ids.as_ref() {
            let ids: HashSet<&str> = ids.iter().map(String::as_str).collect();
            activities.retain(|activity| ids.contains(activity.id.as_str()));
        }

        let mut without_rate: HashSet<String> = HashSet::new();
        if req.min_amount.is_some() || req.max_amount.is_some() {
            activities.retain(|a| {
                if a.amount.is_none() {
                    return false;
                }
                // A row without a rate can't be compared. It stays, so that a
                // missing rate never hides a transaction.
                self.comparable_amount(
                    a,
                    base_currency,
                    &account_currencies,
                    timezone,
                    &mut without_rate,
                )
                .map(decimal_to_f64)
                .is_none_or(|amount| {
                    req.min_amount.is_none_or(|min| amount >= min)
                        && req.max_amount.is_none_or(|max| amount <= max)
                })
            });
        }

        if let Some(needle) = req.search.as_deref() {
            let needle = needle.trim().to_lowercase();
            if !needle.is_empty() {
                let payees = self.payees_of(activities.iter().map(|a| &a.id)).await?;
                // All of a row's texts are searched alike.
                activities.retain(|a| {
                    [
                        a.notes.as_deref(),
                        a.description.as_deref(),
                        payees.imported_name(&a.id),
                        payees.payee(&a.id).map(|payee| payee.name.as_str()),
                    ]
                    .into_iter()
                    .flatten()
                    .any(|text| text.to_lowercase().contains(&needle))
                });
            }
        }

        if let Some(filter) = req.payee_ids.as_deref().filter(|ids| !ids.is_empty()) {
            let payees = self.payees_of(activities.iter().map(|a| &a.id)).await?;
            activities.retain(|a| payees.matches(&a.id, filter));
        }

        if let Some(buckets) = req.cash_flow_buckets.as_deref().filter(|b| !b.is_empty()) {
            activities.retain(|a| {
                buckets.contains(&cash_flow_bucket_for(a, &account_types, &transfer_groups))
            });
        }

        // Status / category filters need assignments; fetch in batch first.
        let needs_assignments_for_filter = req.status != CashActivityStatusFilter::All
            || req
                .category_ids
                .as_ref()
                .map(|v| !v.is_empty())
                .unwrap_or(false)
            || req
                .subcategory_ids
                .as_ref()
                .map(|v| !v.is_empty())
                .unwrap_or(false);

        if needs_assignments_for_filter {
            let ids: Vec<String> = activities.iter().map(|a| a.id.clone()).collect();
            let assignments = self.assignments.list_for_activities(&ids).await?;
            let by_activity = group_assignments(&assignments);
            let splits = self.splits.list_for_activities(&ids).await?;
            let splits_by_activity = group_splits(&splits);
            let payees = match req.status {
                CashActivityStatusFilter::NoPayee | CashActivityStatusFilter::ToReview => {
                    Some(self.payees_of(ids.iter()).await?)
                }
                _ => None,
            };
            let lacks_payee = |id: &str, bucket: CashFlowBucket| {
                matches!(bucket, CashFlowBucket::Spending | CashFlowBucket::Income)
                    && payees.as_ref().is_some_and(|p| p.is_unresolved(id))
            };
            let has_payees = payees
                .as_ref()
                .is_some_and(|payees| payees.directory.shown().next().is_some());

            activities.retain(|a| {
                let asgs = by_activity.get(a.id.as_str());
                let activity_splits = splits_by_activity.get(a.id.as_str());
                let bucket = cash_flow_bucket_for(a, &account_types, &transfer_groups);
                let expected_taxonomy = bucket.taxonomy_id();
                let has_category =
                    expected_taxonomy.map_or(bucket == CashFlowBucket::Neutral, |taxonomy_id| {
                        asgs.map(|v| v.iter().any(|asg| asg.taxonomy_id == taxonomy_id))
                            .unwrap_or(false)
                            || activity_splits
                                .map(|v| v.iter().any(|split| split.taxonomy_id == taxonomy_id))
                                .unwrap_or(false)
                    });

                match req.status {
                    CashActivityStatusFilter::All => {}
                    CashActivityStatusFilter::NeedsReview => {
                        if !a.needs_review {
                            return false;
                        }
                    }
                    CashActivityStatusFilter::Uncategorized => {
                        if has_category {
                            return false;
                        }
                    }
                    CashActivityStatusFilter::Categorized => {
                        if !has_category {
                            return false;
                        }
                    }
                    CashActivityStatusFilter::NoPayee => {
                        if !lacks_payee(&a.id, bucket) {
                            return false;
                        }
                    }
                    CashActivityStatusFilter::ToReview => {
                        if !a.needs_review
                            && has_category
                            && !(has_payees
                                && lacks_payee(&a.id, bucket)
                                && recurring_without_payee.contains(&a.id))
                        {
                            return false;
                        }
                    }
                }

                if let Some(cats) = req.category_ids.as_deref() {
                    if !cats.is_empty() {
                        let any = asgs
                            .map(|v| {
                                v.iter().any(|asg| {
                                    expected_taxonomy == Some(asg.taxonomy_id.as_str())
                                        && cats.iter().any(|c| c == &asg.category_id)
                                })
                            })
                            .unwrap_or(false)
                            || activity_splits
                                .map(|v| {
                                    v.iter().any(|split| {
                                        expected_taxonomy == Some(split.taxonomy_id.as_str())
                                            && cats.iter().any(|c| c == &split.category_id)
                                    })
                                })
                                .unwrap_or(false);
                        if !any {
                            return false;
                        }
                    }
                }
                if let Some(subs) = req.subcategory_ids.as_deref() {
                    if !subs.is_empty() {
                        let any = asgs
                            .map(|v| {
                                v.iter().any(|asg| {
                                    expected_taxonomy == Some(asg.taxonomy_id.as_str())
                                        && subs.iter().any(|c| c == &asg.category_id)
                                })
                            })
                            .unwrap_or(false)
                            || activity_splits
                                .map(|v| {
                                    v.iter().any(|split| {
                                        expected_taxonomy == Some(split.taxonomy_id.as_str())
                                            && subs.iter().any(|c| c == &split.category_id)
                                    })
                                })
                                .unwrap_or(false);
                        if !any {
                            return false;
                        }
                    }
                }

                true
            });
        }

        // Sort
        match req.sort_by {
            // Same-instant rows (date-only imports) in the order they apply,
            // so a row never sits above one applied after it.
            CashActivitySortField::Date => match req.sort_dir {
                SortDirection::Desc => activities.sort_by(|a, b| application_order(b, a)),
                SortDirection::Asc => activities.sort_by(application_order),
            },
            CashActivitySortField::Amount => {
                // Rows without a rate have no place among the others, so they
                // come last in both directions.
                activities.sort_by_cached_key(|a| {
                    let amount = self.comparable_amount(
                        a,
                        base_currency,
                        &account_currencies,
                        timezone,
                        &mut without_rate,
                    );
                    let rank = amount.map(|d| match req.sort_dir {
                        SortDirection::Desc => -d,
                        SortDirection::Asc => d,
                    });
                    (rank.is_none(), rank)
                });
            }
        }

        let total_count = activities.len();

        // Net the FULL filtered set before paginating, so the figure covers every
        // matching row rather than the page about to be sliced out. Only the
        // first page carries it — clients refetch page one whenever the filter
        // changes, so recomputing it for later pages would answer the same
        // question twice.
        let net = (req.offset == 0).then(|| {
            self.net_summary(
                &activities,
                &account_types,
                &account_currencies,
                base_currency,
                timezone,
            )
        });

        // Paginate
        let offset = req.offset.min(total_count);
        let limit = req.limit.min(MAX_CASH_ACTIVITY_SEARCH_LIMIT);
        let end = offset.saturating_add(limit).min(total_count);
        let page: Vec<Activity> = activities.drain(offset..end).collect();
        // Drop the rest — we no longer need them.
        drop(activities);
        let mut cash_balances = cash_balances.unwrap_or_default();

        // Batch-fetch assignments + event tags for the paginated slice.
        // (Always — clients use both for display.)
        let page_ids: Vec<String> = page.iter().map(|a| a.id.clone()).collect();
        let asgs = self.assignments.list_for_activities(&page_ids).await?;
        let mut by_activity = group_assignments_owned(asgs);
        let splits = self.splits.list_for_activities(&page_ids).await?;
        let mut splits_by_activity = group_splits_owned(splits);
        let mut tag_map = self.activity_events.list_for_activities(&page_ids).await?;
        let exclusions = self.spending_exclusions(&s.excluded_category_ids)?;

        let items: Vec<CashActivity> = page
            .into_iter()
            .map(|a| {
                let visible_spending_amount = visible_spending_amount(
                    &a,
                    &account_types,
                    &transfer_groups,
                    &by_activity,
                    &splits_by_activity,
                    &exclusions,
                );
                let assignments = by_activity.remove(&a.id).unwrap_or_default();
                let splits = splits_by_activity.remove(&a.id).unwrap_or_default();
                let event_id = tag_map.remove(&a.id);
                let cash_flow_bucket = cash_flow_bucket_for(&a, &account_types, &transfer_groups);
                let transfer_link_status = transfer_link_status_for(&a, &transfer_link_resolution);
                let net = net_amount(&a, &account_types);
                let cash_balance = cash_balances.remove(&a.id);
                let net_amount_base = base_currency
                    .and_then(|base| {
                        let account_currency =
                            account_currencies.get(&a.account_id).map(String::as_str);
                        self.net_amount_in_base(&a, net, base, account_currency, timezone)
                    })
                    .map(decimal_to_f64);
                CashActivity {
                    activity: a,
                    cash_flow_bucket,
                    assignments,
                    splits,
                    event_id,
                    payee: None,
                    imported_payee: None,
                    payee_by_hand: false,
                    payee_link: None,
                    suggested_payee_name: None,
                    transfer_link_status,
                    net_amount: decimal_to_f64(net),
                    net_amount_base,
                    visible_spending_amount,
                    cash_balance_currency: cash_balance
                        .as_ref()
                        .map(|balance| balance.currency.clone()),
                    cash_balance: cash_balance.map(|balance| balance.balance.to_string()),
                }
            })
            .collect();

        Ok(CashActivitySearchResponse {
            items: self.with_payees(items).await?,
            total_count,
            net,
            base_currency: base_currency.map(str::to_string),
        })
    }

    /// The balance after each row of the one account the search covers, when
    /// it covers exactly one cash or credit-card account that holds no
    /// securities.
    fn cash_balances_for(
        &self,
        target_accounts: &HashSet<String>,
        activities: &[Activity],
    ) -> Result<Option<HashMap<String, ActivityCashBalance>>> {
        let mut ids = target_accounts.iter();
        let (Some(account_id), None) = (ids.next(), ids.next()) else {
            return Ok(None);
        };
        let account = self
            .account_repo
            .get_by_id(account_id)
            .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        if !shows_running_cash_balance(&account) {
            return Ok(None);
        }
        let ledger: Vec<CashLedgerActivity> = activities
            .iter()
            .filter(|activity| activity.account_id == account.id)
            .map(CashLedgerActivity::from)
            .collect();
        Ok(running_cash_balances(&account, &ledger))
    }

    /// Fetch explicit activity ids without applying the normal status/date/limit
    /// search filters. Still respects the user's spending account opt-in.
    pub async fn get_by_activity_ids(&self, activity_ids: &[String]) -> Result<Vec<CashActivity>> {
        if activity_ids.is_empty() {
            return Ok(Vec::new());
        }
        let s = self.settings.get().await?;
        if !s.enabled || s.account_ids.is_empty() {
            return Ok(Vec::new());
        }

        let TargetAccounts {
            ids: target_accounts,
            types: account_types,
            ..
        } = self.resolve_target_accounts(None, &s.account_ids)?;
        if target_accounts.is_empty() {
            return Ok(Vec::new());
        }

        let allowed_accounts: HashSet<&str> = target_accounts.iter().map(String::as_str).collect();
        let context_activities = self
            .activity_repo
            .get_activities_by_account_ids(&target_accounts)
            .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        let transfer_link_resolution = self.transfer_link_resolution()?;
        let transfer_context_acts: Vec<&Activity> = context_activities.iter().collect();
        let transfer_groups = neutral_transfer_groups(
            &transfer_context_acts,
            &account_types,
            self.activity_repo.as_ref(),
            self.account_repo.as_ref(),
        )?;
        let requested_ids: HashSet<&str> = activity_ids.iter().map(String::as_str).collect();
        let mut activities = context_activities
            .into_iter()
            .filter(|activity| requested_ids.contains(activity.id.as_str()))
            .filter(|activity| allowed_accounts.contains(activity.account_id.as_str()))
            .collect::<Vec<_>>();
        retain_classified_cash_activities(&mut activities, &account_types);

        let ids: Vec<String> = activities.iter().map(|a| a.id.clone()).collect();
        let asgs = self.assignments.list_for_activities(&ids).await?;
        let mut by_activity = group_assignments_owned(asgs);
        let splits = self.splits.list_for_activities(&ids).await?;
        let mut splits_by_activity = group_splits_owned(splits);
        let mut tag_map = self.activity_events.list_for_activities(&ids).await?;
        let exclusions = self.spending_exclusions(&s.excluded_category_ids)?;
        let items = activities
            .into_iter()
            .map(|activity| {
                let visible_spending_amount = visible_spending_amount(
                    &activity,
                    &account_types,
                    &transfer_groups,
                    &by_activity,
                    &splits_by_activity,
                    &exclusions,
                );
                let assignments = by_activity.remove(&activity.id).unwrap_or_default();
                let splits = splits_by_activity.remove(&activity.id).unwrap_or_default();
                let event_id = tag_map.remove(&activity.id);
                let cash_flow_bucket =
                    cash_flow_bucket_for(&activity, &account_types, &transfer_groups);
                let transfer_link_status =
                    transfer_link_status_for(&activity, &transfer_link_resolution);
                let net_amount = decimal_to_f64(net_amount(&activity, &account_types));
                CashActivity {
                    activity,
                    cash_flow_bucket,
                    assignments,
                    splits,
                    event_id,
                    payee: None,
                    imported_payee: None,
                    payee_by_hand: false,
                    payee_link: None,
                    suggested_payee_name: None,
                    transfer_link_status,
                    net_amount,
                    net_amount_base: None,
                    visible_spending_amount,
                    cash_balance: None,
                    cash_balance_currency: None,
                }
            })
            .collect();
        self.with_payees(items).await
    }

    pub async fn list_assignments(
        &self,
        activity_id: &str,
    ) -> Result<Vec<ActivityTaxonomyAssignment>> {
        self.ensure_activity_in_spending_scope(activity_id).await?;
        self.assignments.list_for_activity(activity_id).await
    }

    pub async fn assign_category(
        &self,
        activity_id: &str,
        taxonomy_id: &str,
        category_id: &str,
    ) -> Result<ActivityTaxonomyAssignment> {
        self.bulk_assign_categories(&[BulkCategoryAssignment {
            activity_id: activity_id.to_string(),
            taxonomy_id: taxonomy_id.to_string(),
            category_id: category_id.to_string(),
            expected_splits: None,
        }])
        .await?
        .pop()
        .ok_or_else(|| anyhow::anyhow!("assignment write returned no row"))
    }

    pub async fn unassign_category(&self, activity_id: &str, taxonomy_id: &str) -> Result<()> {
        self.ensure_activity_assignment_allowed(activity_id, taxonomy_id)
            .await?;
        self.assignments.unassign(activity_id, taxonomy_id).await
    }

    pub async fn bulk_assign_categories(
        &self,
        items: &[BulkCategoryAssignment],
    ) -> Result<Vec<ActivityTaxonomyAssignment>> {
        self.ensure_category_batch(items).await?;
        self.assignments
            .assign_many_single_select_clearing_splits(items)
            .await
    }

    /// Sets a category by hand on those of these transactions that still have
    /// neither one nor splits, whatever happened since they were offered, and
    /// returns how many.
    pub async fn assign_uncategorized(&self, items: &[BulkCategoryAssignment]) -> Result<usize> {
        self.ensure_category_batch(items).await?;
        self.assignments.assign_uncategorized(items).await
    }

    async fn ensure_category_batch(&self, items: &[BulkCategoryAssignment]) -> Result<()> {
        let mut activity_ids = HashSet::new();
        let mut categories_by_taxonomy: HashMap<String, Vec<String>> = HashMap::new();
        // Read at most once for the whole batch, when the first row gets this
        // far: it loads every activity on the Spending accounts, which costs
        // too much to repeat for each row.
        let mut bucket_context = None;
        for item in items {
            if !activity_ids.insert(&item.activity_id) {
                return Err(SpendingError::InvalidInput {
                    message: "Category batch repeats an activity".to_string(),
                }
                .into());
            }
            let activity = self
                .ensure_activity_assignment_allowed(&item.activity_id, &item.taxonomy_id)
                .await?;
            let context = match &bucket_context {
                Some(context) => context,
                None => bucket_context.insert(self.bucket_context().await?),
            };
            ensure_assignment_bucket(&activity, &item.taxonomy_id, context)?;
            categories_by_taxonomy
                .entry(item.taxonomy_id.clone())
                .or_default()
                .push(item.category_id.clone());
        }
        for (taxonomy_id, mut category_ids) in categories_by_taxonomy {
            category_ids.sort();
            category_ids.dedup();
            if !self
                .splits
                .categories_belong_to_taxonomy(&taxonomy_id, &category_ids)
                .await?
            {
                return Err(SpendingError::InvalidInput {
                    message: "Category does not belong to the selected cash-flow taxonomy"
                        .to_string(),
                }
                .into());
            }
        }
        Ok(())
    }

    pub async fn list_splits(&self, activity_id: &str) -> Result<Vec<ActivitySplit>> {
        self.ensure_activity_in_spending_scope(activity_id).await?;
        self.splits.list_for_activity(activity_id).await
    }

    pub async fn replace_splits(
        &self,
        activity_id: &str,
        splits: Vec<NewActivitySplit>,
    ) -> Result<Vec<ActivitySplit>> {
        let taxonomy = self.validate_splits(activity_id, &splits).await?;
        self.splits
            .replace_for_activity_clearing_assignment(activity_id, taxonomy, splits)
            .await
    }

    pub async fn replace_splits_reviewed(
        &self,
        expected: crate::activity_splits::SplitReviewState,
        splits: Vec<NewActivitySplit>,
    ) -> Result<Vec<ActivitySplit>> {
        let taxonomy = self.validate_splits(&expected.activity.id, &splits).await?;
        self.splits
            .replace_reviewed(expected, taxonomy, splits)
            .await
    }

    pub async fn clear_allocations_reviewed(
        &self,
        expected: crate::activity_splits::SplitReviewState,
        taxonomy_id: &str,
    ) -> Result<()> {
        self.ensure_activity_assignment_allowed(&expected.activity.id, taxonomy_id)
            .await?;
        self.splits
            .replace_reviewed(expected, taxonomy_id, Vec::new())
            .await?;
        Ok(())
    }

    pub async fn validate_splits(
        &self,
        activity_id: &str,
        splits: &[NewActivitySplit],
    ) -> Result<&'static str> {
        let (activity, expected_taxonomy) = self.ensure_activity_split_allowed(activity_id).await?;
        if splits.is_empty() {
            return Err(SpendingError::InvalidInput {
                message: "Split transactions require at least one line".to_string(),
            }
            .into());
        }

        let mut sum = Decimal::ZERO;
        let mut category_ids = Vec::with_capacity(splits.len());
        for split in splits {
            if split.taxonomy_id != expected_taxonomy {
                return Err(SpendingError::InvalidInput {
                    message: "Split line taxonomy must match the activity cash-flow bucket"
                        .to_string(),
                }
                .into());
            }
            if split.amount <= Decimal::ZERO {
                return Err(SpendingError::InvalidInput {
                    message: "Split line amounts must be positive".to_string(),
                }
                .into());
            }
            category_ids.push(split.category_id.clone());
            sum += split.amount;
        }

        if !self
            .splits
            .categories_belong_to_taxonomy(expected_taxonomy, &category_ids)
            .await?
        {
            return Err(SpendingError::InvalidInput {
                message: "Split line categories must belong to the activity cash-flow taxonomy"
                    .to_string(),
            }
            .into());
        }

        let expected_total = activity_abs_amount(&activity);
        if sum != expected_total {
            return Err(SpendingError::InvalidInput {
                message: format!(
                    "Split line total must equal the transaction amount ({})",
                    expected_total
                ),
            }
            .into());
        }

        Ok(expected_taxonomy)
    }

    pub async fn clear_splits(&self, activity_id: &str) -> Result<()> {
        self.ensure_activity_in_spending_scope(activity_id).await?;
        self.splits.clear_for_activity(activity_id).await
    }

    /// Set or clear the spending-event tag on an activity. Pass `None` to clear.
    /// Event date ranges describe reporting periods; they do not restrict
    /// manual tagging. This allows pre-event spending like flights or deposits
    /// to stay attached to the event they belong to.
    ///
    /// **Return contract**: returns the underlying `Activity` row, which does
    /// **not** carry the new tag — `event_id` lives on the `activity_events`
    /// join table, not on the activity row itself. Callers that need to read
    /// the post-write tag back must round-trip through `search()` / `list()`
    /// (which JOIN the tag in via `CashActivity`). The existing frontend
    /// caller (`useCashActivities`) discards this return value and refetches
    /// via the spending caches, which is the intended pattern.
    pub async fn set_event(&self, activity_id: &str, event_id: Option<String>) -> Result<Activity> {
        let activity = self.ensure_activity_in_spending_scope(activity_id).await?;
        if let Some(ref event_id) = event_id {
            self.events
                .get_event(event_id)
                .await?
                .ok_or_else(|| SpendingError::NotFound {
                    entity: "Spending event",
                    id: event_id.clone(),
                })?;
        }
        self.activity_events
            .set_activity_event_tag(activity_id, event_id)
            .await?;
        Ok(activity)
    }

    pub async fn set_event_reviewed(
        &self,
        activity_id: &str,
        expected: Option<String>,
        event_id: Option<String>,
    ) -> Result<()> {
        self.ensure_activity_in_spending_scope(activity_id).await?;
        if let Some(id) = &event_id {
            if self.events.get_event(id).await?.is_none() {
                return Err(SpendingError::InvalidInput {
                    message: "Spending event not found".into(),
                }
                .into());
            }
        }
        self.activity_events
            .set_event_reviewed(activity_id, expected, event_id)
            .await
    }

    fn resolve_target_accounts(
        &self,
        requested: Option<Vec<String>>,
        opted_in: &[String],
    ) -> Result<TargetAccounts> {
        let target_accounts: Vec<String> = match requested {
            Some(ids) => ids.into_iter().filter(|id| opted_in.contains(id)).collect(),
            None => opted_in.to_vec(),
        };
        if target_accounts.is_empty() {
            return Ok(TargetAccounts {
                ids: target_accounts,
                types: HashMap::new(),
                currencies: HashMap::new(),
            });
        }

        let accounts = self
            .account_repo
            .list(None, Some(false), Some(&target_accounts))
            .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        let spending_accounts: Vec<_> = accounts
            .into_iter()
            .filter(|account| {
                account_supports_purpose(&account.account_type, AccountPurpose::Spending)
            })
            .collect();
        let currencies: HashMap<String, String> = spending_accounts
            .iter()
            .map(|account| (account.id.clone(), account.currency.clone()))
            .collect();
        let types: HashMap<String, String> = spending_accounts
            .into_iter()
            .map(|account| (account.id, account.account_type))
            .collect();

        let ids = target_accounts
            .into_iter()
            .filter(|id| types.contains_key(id))
            .collect();

        Ok(TargetAccounts {
            ids,
            types,
            currencies,
        })
    }

    fn transfer_link_resolution(&self) -> Result<TransferPairResolution> {
        let activities = self
            .activity_repo
            .get_activities()
            .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        Ok(TransferPairResolution::from_activities(&activities))
    }

    async fn ensure_activity_assignment_allowed(
        &self,
        activity_id: &str,
        taxonomy_id: &str,
    ) -> Result<Activity> {
        if taxonomy_id != SPENDING_TAXONOMY
            && taxonomy_id != INCOME_TAXONOMY
            && taxonomy_id != SAVINGS_TAXONOMY
        {
            return Err(SpendingError::InvalidInput {
                message: "Taxonomy is not assignable to spending activities".to_string(),
            }
            .into());
        }
        self.ensure_activity_in_spending_scope(activity_id).await
    }

    async fn bucket_context(&self) -> Result<BucketContext> {
        let s = self.settings.get().await?;
        let TargetAccounts {
            ids: target_accounts,
            types: account_types,
            ..
        } = self.resolve_target_accounts(None, &s.account_ids)?;
        let context_activities = self
            .activity_repo
            .get_activities_by_account_ids(&target_accounts)
            .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        let transfer_context_acts: Vec<&Activity> = context_activities.iter().collect();
        let transfer_groups = neutral_transfer_groups(
            &transfer_context_acts,
            &account_types,
            self.activity_repo.as_ref(),
            self.account_repo.as_ref(),
        )?;
        Ok(BucketContext {
            account_types,
            transfer_groups,
        })
    }

    async fn ensure_activity_split_allowed(
        &self,
        activity_id: &str,
    ) -> Result<(Activity, &'static str)> {
        let activity = self.ensure_activity_in_spending_scope(activity_id).await?;
        let s = self.settings.get().await?;
        let TargetAccounts {
            ids: target_accounts,
            types: account_types,
            ..
        } = self.resolve_target_accounts(None, &s.account_ids)?;
        let Some(account_type) = account_types.get(&activity.account_id) else {
            return Err(SpendingError::InvalidInput {
                message: "Activity account does not support spending tracking".to_string(),
            }
            .into());
        };
        let context_activities = self
            .activity_repo
            .get_activities_by_account_ids(&target_accounts)
            .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        let transfer_context_acts: Vec<&Activity> = context_activities.iter().collect();
        let transfer_groups = neutral_transfer_groups(
            &transfer_context_acts,
            &account_types,
            self.activity_repo.as_ref(),
            self.account_repo.as_ref(),
        )?;
        let bucket = cash_flow_bucket_from_classification(classify_activity_for_aggregation(
            &activity,
            account_type,
            &transfer_groups,
        ));
        let Some(expected_taxonomy) = bucket.taxonomy_id() else {
            return Err(SpendingError::InvalidInput {
                message: "Neutral activities cannot be split. Change the type or subtype, or unlink a transfer, if it should count as spending.".to_string(),
            }
            .into());
        };
        if activity_abs_amount(&activity) <= Decimal::ZERO {
            return Err(SpendingError::InvalidInput {
                message: "Split transactions require a non-zero activity amount".to_string(),
            }
            .into());
        }
        Ok((activity, expected_taxonomy))
    }

    async fn ensure_activity_in_spending_scope(&self, activity_id: &str) -> Result<Activity> {
        let settings = self.spending_scope().await?;
        self.scoped_activity(activity_id, &settings, &mut HashMap::new())
    }

    /// The Spending settings, when Spending is on.
    async fn spending_scope(&self) -> Result<SpendingSettings> {
        let s = self.settings.get().await?;
        if !s.enabled {
            return Err(SpendingError::InvalidInput {
                message: "Spending tracking is disabled".to_string(),
            }
            .into());
        }
        Ok(s)
    }

    /// The activity, when it is a Spending transaction of an opted-in
    /// account. Accounts already read are taken from `accounts`.
    fn scoped_activity(
        &self,
        activity_id: &str,
        s: &SpendingSettings,
        accounts: &mut HashMap<String, Account>,
    ) -> Result<Activity> {
        let activity = self
            .activity_repo
            .get_activity(activity_id)
            .map_err(|e| match e {
                CoreError::Activity(ActivityError::NotFound(_)) => {
                    anyhow::Error::from(SpendingError::ActivityNotFound)
                }
                other => anyhow::anyhow!(other.to_string()),
            })?;
        if !s.account_ids.iter().any(|id| id == &activity.account_id) {
            return Err(SpendingError::InvalidInput {
                message: "Activity account is not opted into spending tracking".to_string(),
            }
            .into());
        }

        let account = match accounts.entry(activity.account_id.clone()) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(
                self.account_repo
                    .get_by_id(&activity.account_id)
                    .map_err(|e| anyhow::anyhow!(e.to_string()))?,
            ),
        };
        if account.is_archived
            || !account_supports_purpose(&account.account_type, AccountPurpose::Spending)
        {
            return Err(SpendingError::InvalidInput {
                message: "Activity account does not support spending tracking".to_string(),
            }
            .into());
        }

        if !is_visible_cash_activity(&activity, &account.account_type) {
            return Err(SpendingError::InvalidInput {
                message: "Activity is not an eligible Spending cash transaction".into(),
            }
            .into());
        }
        Ok(activity)
    }
}

/// Categories label an activity's cash-flow bucket, so the taxonomy must be
/// the bucket's own.
fn ensure_assignment_bucket(
    activity: &Activity,
    taxonomy_id: &str,
    context: &BucketContext,
) -> Result<()> {
    let Some(account_type) = context.account_types.get(&activity.account_id) else {
        return Err(SpendingError::InvalidInput {
            message: "Activity account does not support spending tracking".to_string(),
        }
        .into());
    };
    let bucket = cash_flow_bucket_from_classification(classify_activity_for_aggregation(
        activity,
        account_type,
        &context.transfer_groups,
    ));
    let Some(expected_taxonomy) = bucket.taxonomy_id() else {
        return Err(SpendingError::InvalidInput {
            message: "Neutral activities cannot be categorized. Change the type or subtype, or unlink a transfer, if it should count as spending.".to_string(),
        }
        .into());
    };
    if expected_taxonomy != taxonomy_id {
        return Err(SpendingError::InvalidInput {
            message: format!(
                "{} activities can only use {} categories. Categories label the cash-flow bucket; they do not change it.",
                bucket.label(),
                bucket.taxonomy_label(),
            ),
        }
        .into());
    }
    Ok(())
}

/// The rate stored on the activity, when it converts into `base`.
fn stored_base_rate(
    activity: &Activity,
    base: &str,
    account_currency: Option<&str>,
) -> Option<Decimal> {
    activity.fx_rate.filter(|rate| {
        !rate.is_zero() && account_currency == Some(base) && activity.currency != base
    })
}

fn retain_classified_cash_activities(
    activities: &mut Vec<Activity>,
    account_types: &HashMap<String, String>,
) {
    activities.retain(|activity| {
        account_types
            .get(&activity.account_id)
            .is_some_and(|account_type| is_visible_cash_activity(activity, account_type))
    });
}

fn cash_flow_bucket_for(
    activity: &Activity,
    account_types: &HashMap<String, String>,
    transfer_groups: &HashSet<String>,
) -> CashFlowBucket {
    account_types
        .get(&activity.account_id)
        .map(|account_type| {
            cash_flow_bucket_from_classification(classify_activity_for_aggregation(
                activity,
                account_type,
                transfer_groups,
            ))
        })
        .unwrap_or(CashFlowBucket::Neutral)
}

/// `CashActivity::visible_spending_amount`: the spending bucket less the
/// excluded-category portion, using the same classification as
/// `cash_flow_bucket_for` and the same allocator as the report aggregates.
fn visible_spending_amount(
    activity: &Activity,
    account_types: &HashMap<String, String>,
    transfer_groups: &HashSet<String>,
    assignments_by_activity: &AssignmentsByActivity,
    splits_by_activity: &SplitsByActivity,
    exclusions: &ExclusionIndex,
) -> f64 {
    let Some(account_type) = account_types.get(&activity.account_id) else {
        return 0.0;
    };
    let bucket = classify_activity_for_aggregation(activity, account_type, transfer_groups)
        .spending_amount(activity_abs_amount(activity));
    let excluded = excluded_spending_native(
        &activity.id,
        SPENDING_TAXONOMY,
        bucket,
        assignments_by_activity,
        splits_by_activity,
        exclusions,
    );
    decimal_to_f64(bucket - excluded)
}

fn cash_flow_bucket_from_classification(classification: SpendingClassification) -> CashFlowBucket {
    match classification {
        SpendingClassification::Income => CashFlowBucket::Income,
        SpendingClassification::Expense | SpendingClassification::ExpenseRefund => {
            CashFlowBucket::Spending
        }
        SpendingClassification::Saving => CashFlowBucket::Saving,
        // Money brought back from savings offsets the saving total, but it takes
        // no category: the report shows it as one "From savings" figure. As a
        // neutral row it can't be categorized or split.
        SpendingClassification::FromSavings
        | SpendingClassification::InternalTransfer
        | SpendingClassification::Ignored => CashFlowBucket::Neutral,
    }
}

fn transfer_link_status_for(
    activity: &Activity,
    resolution: &TransferPairResolution,
) -> Option<TransferLinkStatus> {
    if !matches!(
        activity.effective_type(),
        ACTIVITY_TYPE_TRANSFER_IN | ACTIVITY_TYPE_TRANSFER_OUT
    ) {
        return None;
    }
    if resolution.pair_for_activity(&activity.id).is_some() {
        return Some(TransferLinkStatus::Linked);
    }
    if activity
        .source_group_id
        .as_deref()
        .map(str::trim)
        .is_some_and(|group_id| !group_id.is_empty())
    {
        return Some(TransferLinkStatus::Invalid);
    }
    Some(TransferLinkStatus::Unlinked)
}

impl CashFlowBucket {
    fn label(self) -> &'static str {
        match self {
            CashFlowBucket::Spending => "Spending",
            CashFlowBucket::Income => "Income",
            CashFlowBucket::Saving => "Saving",
            CashFlowBucket::Neutral => "Neutral",
        }
    }

    fn taxonomy_label(self) -> &'static str {
        match self {
            CashFlowBucket::Spending => "spending",
            CashFlowBucket::Income => "income",
            CashFlowBucket::Saving => "savings",
            CashFlowBucket::Neutral => "no",
        }
    }
}

fn is_visible_cash_activity(activity: &Activity, account_type: &str) -> bool {
    matches!(
        classify_activity(activity, account_type),
        SpendingClassification::Income
            | SpendingClassification::Saving
            | SpendingClassification::Expense
            | SpendingClassification::ExpenseRefund
    ) || is_neutral_visible_cash_activity(activity, account_type)
}

fn is_neutral_visible_cash_activity(activity: &Activity, account_type: &str) -> bool {
    // Cash credits affect the balance even when their subtype gives them no
    // income/spending classification. Keep them accessible in the ledger.
    if account_type == account_types::CASH && activity.effective_type() == "CREDIT" {
        return true;
    }

    // Transfers on a spending account — card payments, balance transfers and
    // cash advances, savings moves to investing accounts, internal moves.
    // Always shown in the ledger (we never hide an account's transactions);
    // the totals layer decides saving vs neutral via
    // classify_activity_for_aggregation.
    matches!(activity.effective_type(), "TRANSFER_IN" | "TRANSFER_OUT")
        && account_supports_purpose(account_type, AccountPurpose::Spending)
}

fn group_assignments(
    assignments: &[ActivityTaxonomyAssignment],
) -> HashMap<&str, Vec<&ActivityTaxonomyAssignment>> {
    let mut map: HashMap<&str, Vec<&ActivityTaxonomyAssignment>> = HashMap::new();
    for a in assignments {
        map.entry(a.activity_id.as_str()).or_default().push(a);
    }
    map
}

fn group_splits(splits: &[ActivitySplit]) -> HashMap<&str, Vec<&ActivitySplit>> {
    let mut map: HashMap<&str, Vec<&ActivitySplit>> = HashMap::new();
    for split in splits {
        map.entry(split.activity_id.as_str())
            .or_default()
            .push(split);
    }
    map
}

/// The transactions of a payee suggestion, which have no payee yet.
struct SuggestionGroup<'a> {
    names: HashMap<String, usize>,
    texts: HashMap<&'a str, usize>,
    rows: Vec<&'a CashActivity>,
}

impl SuggestionGroup<'_> {
    /// The name most of its texts give.
    fn name(&self) -> String {
        most_frequent(&self.names)
            .next()
            .unwrap_or_default()
            .to_string()
    }

    fn texts(&self) -> Vec<String> {
        most_frequent(&self.texts)
            .take(3)
            .map(str::to_string)
            .collect()
    }
}

/// Most frequent first, then in order.
fn most_frequent<K: AsRef<str> + Ord>(counts: &HashMap<K, usize>) -> impl Iterator<Item = &str> {
    let mut counts: Vec<(&K, &usize)> = counts.iter().collect();
    counts.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
    counts.into_iter().map(|(key, _)| key.as_ref())
}

/// Spending whose payee was not found yet, grouped by the payee
/// their bank text names. Groups of fewer than `min` rows are left out.
fn suggestion_groups<'a>(
    rows: &'a [CashActivity],
    payees: &'a ActivityPayees,
    min: usize,
) -> HashMap<String, SuggestionGroup<'a>> {
    let mut groups: HashMap<String, SuggestionGroup<'a>> = HashMap::new();
    // Income may have a payee, but is not asked for one.
    for row in rows
        .iter()
        .filter(|row| row.cash_flow_bucket == CashFlowBucket::Spending)
    {
        let Some((text, SuggestedPayee { name, key, .. })) = proposed_payee(row, payees) else {
            continue;
        };
        let group = groups.entry(key).or_insert_with(|| SuggestionGroup {
            names: HashMap::new(),
            texts: HashMap::new(),
            rows: Vec::new(),
        });
        *group.names.entry(name).or_default() += 1;
        *group.texts.entry(text).or_default() += 1;
        group.rows.push(row);
    }
    groups.retain(|_, group| group.rows.len() >= min);
    groups
}

/// The spending without a payee whose text at least
/// [`MIN_SUGGESTED_TRANSACTIONS`] of them share: the payee it names, else the
/// text as similar rows compare it. Income may have a payee, but one without
/// is never to review.
fn recurring_without_payee(
    activities: &[Activity],
    payees: &ActivityPayees,
    bucket: impl Fn(&Activity) -> CashFlowBucket,
) -> HashSet<String> {
    let mut by_text: HashMap<String, Vec<&str>> = HashMap::new();
    for activity in activities {
        if bucket(activity) != CashFlowBucket::Spending || !payees.is_unresolved(&activity.id) {
            continue;
        }
        let Some(text) = payee_text(activity, payees)
            .map(|text| {
                suggested_payee(text)
                    .map(|payee| payee.key)
                    .unwrap_or_else(|| normalize_payee(text))
            })
            .filter(|text| !text.is_empty())
        else {
            continue;
        };
        by_text.entry(text).or_default().push(&activity.id);
    }
    by_text
        .into_values()
        .filter(|ids| ids.len() >= MIN_SUGGESTED_TRANSACTIONS)
        .flatten()
        .map(str::to_string)
        .collect()
}

/// Whether a transaction is spending or income whose payee was not found yet.
fn lacks_payee(row: &CashActivity, payees: &ActivityPayees) -> bool {
    matches!(
        row.cash_flow_bucket,
        CashFlowBucket::Spending | CashFlowBucket::Income
    ) && payees.is_unresolved(&row.activity.id)
}

/// The bank text of a transaction without a payee, and the payee proposed
/// from it.
fn proposed_payee<'a>(
    row: &'a CashActivity,
    payees: &'a ActivityPayees,
) -> Option<(&'a str, SuggestedPayee)> {
    if !lacks_payee(row, payees) {
        return None;
    }
    let text = payee_text(&row.activity, payees)?;
    Some((text, suggested_payee(text)?))
}

/// The payee name proposed for a transaction without one: the name of the
/// payee that already has it, as written there, else the bank text's.
fn proposed_payee_name(row: &CashActivity, payees: &ActivityPayees) -> Option<String> {
    let (_, proposed) = proposed_payee(row, payees)?;
    Some(
        payees
            .directory
            .find_by_name(&proposed.name)
            .map_or(proposed.name, |payee| payee.name.clone()),
    )
}

/// The text a transaction's payee is proposed from.
fn payee_text<'a>(activity: &'a Activity, payees: &'a ActivityPayees) -> Option<&'a str> {
    bank_text(
        payees.imported_name(&activity.id),
        activity.description.as_deref(),
        activity.notes.as_deref(),
    )
}

/// The text similar transactions share: the description, or the note.
fn similar_text(activity: &Activity) -> Option<String> {
    [&activity.description, &activity.notes]
        .into_iter()
        .flatten()
        .map(|text| normalize_payee(text))
        .find(|text| !text.is_empty())
}

fn retain_by_date_range(
    activities: &mut Vec<Activity>,
    start_date: Option<&str>,
    end_date: Option<&str>,
) -> Result<()> {
    let start = parse_filter_datetime(start_date)?;
    let end = parse_filter_datetime(end_date)?;

    if start.is_some() || end.is_some() {
        activities
            .retain(|a| activity_date_in_range(&a.activity_date, start.as_ref(), end.as_ref()));
    }

    Ok(())
}

fn parse_filter_datetime(value: Option<&str>) -> Result<Option<DateTime<Utc>>> {
    value
        .map(|value| DateTime::parse_from_rfc3339(value).map(|date| date.with_timezone(&Utc)))
        .transpose()
        .map_err(Into::into)
}

fn activity_date_in_range(
    activity_date: &DateTime<Utc>,
    start: Option<&DateTime<Utc>>,
    end: Option<&DateTime<Utc>>,
) -> bool {
    start.is_none_or(|start| activity_date >= start) && end.is_none_or(|end| activity_date <= end)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    use async_trait::async_trait;
    use chrono::{NaiveDate, NaiveDateTime};
    use rust_decimal::Decimal;
    use wealthfolio_core::accounts::{
        account_types, Account, AccountRepositoryTrait, AccountUpdate, NewAccount, TrackingMode,
    };
    use wealthfolio_core::activities::{
        ActivityBulkMutationResult, ActivitySearchResponse, ActivityStatus, ActivityUpdate,
        ActivityUpsert, BulkUpsertResult, ImportMapping, ImportTemplate, IncomeData, NewActivity,
        Sort,
    };
    use wealthfolio_core::limits::ContributionActivity;

    use super::*;
    use crate::activity_assignments::NewActivityTaxonomyAssignment;
    use crate::budget::model::{
        BudgetGroup, BudgetGroupAssignment, BudgetRolloverSetting, BudgetTarget, NewBudgetGroup,
        NewBudgetGroupAssignment, NewBudgetRolloverSetting, NewBudgetTarget, UpdateBudgetGroup,
    };
    use crate::events::{Event, EventType, NewEvent, NewEventType, UpdateEvent};
    use crate::settings::{
        SpendingSettingsRepositoryTrait, SETTING_KEY_ENABLED, SETTING_KEY_EXCLUDED_CATEGORY_IDS,
    };
    use wealthfolio_core::taxonomies::{
        AssetTaxonomyAssignment, Category, NewAssetTaxonomyAssignment, NewCategory, NewTaxonomy,
        Taxonomy, TaxonomyWithCategories,
    };

    fn now_naive() -> NaiveDateTime {
        Utc::now().naive_utc()
    }

    fn activity(activity_type: &str) -> Activity {
        Activity {
            description: None,
            id: "activity-1".to_string(),
            account_id: "account-1".to_string(),
            asset_id: None,
            activity_type: activity_type.to_string(),
            activity_type_override: None,
            source_type: None,
            subtype: None,
            status: ActivityStatus::Posted,
            activity_date: Utc::now(),
            settlement_date: None,
            quantity: None,
            unit_price: None,
            amount: Some(Decimal::new(100, 0)),
            fee: None,
            tax: None,
            currency: "USD".to_string(),
            fx_rate: None,
            notes: None,
            metadata: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
            is_user_modified: false,
            needs_review: false,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    #[derive(Default)]
    struct MockSettingsRepo {
        account_ids: Option<Vec<String>>,
        excluded_category_ids: Vec<String>,
        disabled: bool,
    }

    #[async_trait]
    impl SpendingSettingsRepositoryTrait for MockSettingsRepo {
        async fn get_setting(&self, key: &str) -> Result<Option<String>> {
            match key {
                SETTING_KEY_ENABLED => Ok(Some((!self.disabled).to_string())),
                SETTING_KEY_EXCLUDED_CATEGORY_IDS => {
                    Ok(Some(serde_json::to_string(&self.excluded_category_ids)?))
                }
                _ => Ok(None),
            }
        }

        async fn included_account_ids(&self) -> Result<Vec<String>> {
            Ok(self
                .account_ids
                .clone()
                .unwrap_or_else(|| vec!["account-1".to_string()]))
        }

        async fn save(&self, _: Vec<(String, String)>, _: Option<Vec<String>>) -> Result<()> {
            unimplemented!()
        }
    }

    struct MockAccountRepo {
        accounts: Vec<Account>,
    }

    #[async_trait]
    impl AccountRepositoryTrait for MockAccountRepo {
        async fn create(&self, _: NewAccount) -> wealthfolio_core::Result<Account> {
            unimplemented!()
        }

        async fn update(&self, _: AccountUpdate) -> wealthfolio_core::Result<Account> {
            unimplemented!()
        }

        async fn delete(&self, _: &str) -> wealthfolio_core::Result<usize> {
            unimplemented!()
        }

        fn get_by_id(&self, account_id: &str) -> wealthfolio_core::Result<Account> {
            self.accounts
                .iter()
                .find(|account| account.id == account_id)
                .cloned()
                .ok_or_else(|| {
                    wealthfolio_core::errors::Error::Validation(
                        wealthfolio_core::errors::ValidationError::InvalidInput("not found".into()),
                    )
                })
        }

        fn list(
            &self,
            is_active_filter: Option<bool>,
            is_archived_filter: Option<bool>,
            account_ids: Option<&[String]>,
        ) -> wealthfolio_core::Result<Vec<Account>> {
            Ok(self
                .accounts
                .iter()
                .filter(|account| {
                    account_ids.is_none_or(|ids| ids.contains(&account.id))
                        && is_active_filter.is_none_or(|active| active == account.is_active)
                        && is_archived_filter.is_none_or(|archived| archived == account.is_archived)
                })
                .cloned()
                .collect())
        }
    }

    /// An id whose lookup fails with a database error, not a missing row.
    const UNREADABLE_ACTIVITY: &str = "unreadable";

    struct MockActivityRepo {
        activities: Vec<Activity>,
        /// Calls to `get_activities_by_account_ids`, the full-history read.
        account_loads: AtomicUsize,
    }

    #[async_trait]
    impl ActivityRepositoryTrait for MockActivityRepo {
        /// Fails like the SQLite repository: a missing row is `NotFound`, and
        /// any other read error (the `UNREADABLE_ACTIVITY` id) is not.
        fn get_activity(&self, activity_id: &str) -> wealthfolio_core::Result<Activity> {
            if activity_id == UNREADABLE_ACTIVITY {
                return Err(ActivityError::DatabaseError("disk I/O error".to_string()).into());
            }
            self.activities
                .iter()
                .find(|activity| activity.id == activity_id)
                .cloned()
                .ok_or_else(|| ActivityError::NotFound("Record not found".to_string()).into())
        }

        fn get_activities(&self) -> wealthfolio_core::Result<Vec<Activity>> {
            Ok(self.activities.clone())
        }

        fn get_activities_including_archived_accounts(
            &self,
        ) -> wealthfolio_core::Result<Vec<Activity>> {
            Ok(self.activities.clone())
        }

        fn get_activities_by_account_id(
            &self,
            account_id: &str,
        ) -> wealthfolio_core::Result<Vec<Activity>> {
            Ok(self
                .activities
                .iter()
                .filter(|activity| activity.account_id == account_id)
                .cloned()
                .collect())
        }

        fn get_activities_by_account_ids(
            &self,
            account_ids: &[String],
        ) -> wealthfolio_core::Result<Vec<Activity>> {
            self.account_loads.fetch_add(1, Ordering::SeqCst);
            Ok(self
                .activities
                .iter()
                .filter(|activity| account_ids.iter().any(|id| id == &activity.account_id))
                .cloned()
                .collect())
        }

        fn get_trading_activities(&self) -> wealthfolio_core::Result<Vec<Activity>> {
            unimplemented!()
        }

        fn get_income_activities(&self) -> wealthfolio_core::Result<Vec<Activity>> {
            unimplemented!()
        }

        fn get_contribution_activities(
            &self,
            _: &[String],
            _: DateTime<Utc>,
            _: DateTime<Utc>,
        ) -> wealthfolio_core::Result<Vec<ContributionActivity>> {
            unimplemented!()
        }

        fn search_activities(
            &self,
            _: i64,
            _: i64,
            _: Option<Vec<String>>,
            _: Option<Vec<String>>,
            _: Option<String>,
            _: Option<Sort>,
            _: Option<bool>,
            _: Option<chrono::NaiveDate>,
            _: Option<chrono::NaiveDate>,
            _: Option<Vec<String>>,
            _: Option<Vec<String>>,
            _: Option<Vec<String>>,
        ) -> wealthfolio_core::Result<ActivitySearchResponse> {
            unimplemented!()
        }

        async fn create_activity(&self, _: NewActivity) -> wealthfolio_core::Result<Activity> {
            unimplemented!()
        }

        async fn update_activity(&self, _: ActivityUpdate) -> wealthfolio_core::Result<Activity> {
            unimplemented!()
        }

        async fn delete_activity(&self, _: String) -> wealthfolio_core::Result<Activity> {
            unimplemented!()
        }

        async fn link_transfer_activities(
            &self,
            _: String,
            _: String,
        ) -> wealthfolio_core::Result<(Activity, Activity)> {
            unimplemented!()
        }

        async fn unlink_transfer_activities(
            &self,
            _: String,
            _: String,
        ) -> wealthfolio_core::Result<(Activity, Activity)> {
            unimplemented!()
        }

        async fn bulk_mutate_activities(
            &self,
            _: Vec<NewActivity>,
            _: Vec<ActivityUpdate>,
            _: Vec<String>,
        ) -> wealthfolio_core::Result<ActivityBulkMutationResult> {
            unimplemented!()
        }

        async fn create_activities(&self, _: Vec<NewActivity>) -> wealthfolio_core::Result<usize> {
            unimplemented!()
        }

        fn get_first_activity_date(
            &self,
            _: Option<&[String]>,
        ) -> wealthfolio_core::Result<Option<DateTime<Utc>>> {
            unimplemented!()
        }

        fn get_import_mapping(
            &self,
            _: &str,
            _: &str,
        ) -> wealthfolio_core::Result<Option<ImportMapping>> {
            unimplemented!()
        }

        async fn save_import_mapping(&self, _: &ImportMapping) -> wealthfolio_core::Result<()> {
            unimplemented!()
        }

        async fn link_account_template(
            &self,
            _: &str,
            _: &str,
            _: &str,
        ) -> wealthfolio_core::Result<()> {
            unimplemented!()
        }

        fn list_import_templates(&self) -> wealthfolio_core::Result<Vec<ImportTemplate>> {
            unimplemented!()
        }

        fn get_import_template(&self, _: &str) -> wealthfolio_core::Result<Option<ImportTemplate>> {
            unimplemented!()
        }

        async fn save_import_template(&self, _: &ImportTemplate) -> wealthfolio_core::Result<()> {
            unimplemented!()
        }

        async fn delete_import_template(&self, _: &str) -> wealthfolio_core::Result<()> {
            unimplemented!()
        }

        fn get_broker_sync_profile(
            &self,
            _: &str,
            _: &str,
        ) -> wealthfolio_core::Result<Option<ImportTemplate>> {
            unimplemented!()
        }

        async fn save_broker_sync_profile(
            &self,
            _: &ImportTemplate,
        ) -> wealthfolio_core::Result<()> {
            unimplemented!()
        }

        async fn link_broker_sync_profile(
            &self,
            _: &str,
            _: &str,
            _: &str,
        ) -> wealthfolio_core::Result<()> {
            unimplemented!()
        }

        fn get_income_activities_data(
            &self,
            _: Option<&[String]>,
        ) -> wealthfolio_core::Result<Vec<IncomeData>> {
            unimplemented!()
        }

        fn get_first_activity_date_overall(&self) -> wealthfolio_core::Result<DateTime<Utc>> {
            unimplemented!()
        }

        fn get_activity_bounds_for_assets(
            &self,
            _: &[String],
        ) -> wealthfolio_core::Result<
            std::collections::HashMap<
                String,
                (Option<chrono::NaiveDate>, Option<chrono::NaiveDate>),
            >,
        > {
            unimplemented!()
        }

        fn get_holdings_snapshot_bounds_for_assets(
            &self,
            _: &[String],
        ) -> wealthfolio_core::Result<
            std::collections::HashMap<
                String,
                (Option<chrono::NaiveDate>, Option<chrono::NaiveDate>),
            >,
        > {
            unimplemented!()
        }

        fn check_existing_duplicates(
            &self,
            _: &[String],
        ) -> wealthfolio_core::Result<std::collections::HashMap<String, String>> {
            unimplemented!()
        }

        async fn bulk_upsert(
            &self,
            _: Vec<ActivityUpsert>,
        ) -> wealthfolio_core::Result<BulkUpsertResult> {
            unimplemented!()
        }

        async fn reassign_asset(&self, _: &str, _: &str) -> wealthfolio_core::Result<u32> {
            unimplemented!()
        }

        async fn get_activity_accounts_and_currencies_by_asset_id(
            &self,
            _: &str,
        ) -> wealthfolio_core::Result<(Vec<String>, Vec<String>)> {
            unimplemented!()
        }
    }

    #[derive(Default)]
    struct MockAssignmentRepo {
        cleared: Mutex<Vec<(String, String)>>,
        assignments: Mutex<Vec<ActivityTaxonomyAssignment>>,
    }

    #[async_trait]
    impl crate::activity_assignments::ActivityTaxonomyAssignmentRepositoryTrait for MockAssignmentRepo {
        async fn list_for_activity(&self, _: &str) -> Result<Vec<ActivityTaxonomyAssignment>> {
            Ok(Vec::new())
        }

        async fn list_for_activities(
            &self,
            ids: &[String],
        ) -> Result<Vec<ActivityTaxonomyAssignment>> {
            Ok(self
                .assignments
                .lock()
                .unwrap()
                .iter()
                .filter(|a| ids.contains(&a.activity_id))
                .cloned()
                .collect())
        }

        async fn upsert(
            &self,
            _: NewActivityTaxonomyAssignment,
        ) -> Result<ActivityTaxonomyAssignment> {
            unimplemented!()
        }

        async fn assign_many_single_select(
            &self,
            _: Vec<NewActivityTaxonomyAssignment>,
        ) -> Result<Vec<ActivityTaxonomyAssignment>> {
            unimplemented!()
        }

        async fn assign_many_single_select_clearing_splits(
            &self,
            items: Vec<NewActivityTaxonomyAssignment>,
            _: std::collections::HashMap<String, Vec<crate::activity_splits::ActivitySplit>>,
        ) -> Result<Vec<ActivityTaxonomyAssignment>> {
            let rows: Vec<ActivityTaxonomyAssignment> = items
                .into_iter()
                .map(|item| ActivityTaxonomyAssignment {
                    id: format!("asg-{}", item.activity_id),
                    activity_id: item.activity_id,
                    taxonomy_id: item.taxonomy_id,
                    category_id: item.category_id,
                    weight: item.weight,
                    source: item.source,
                    created_at: now_naive(),
                    updated_at: now_naive(),
                })
                .collect();
            self.assignments.lock().unwrap().extend(rows.clone());
            Ok(rows)
        }

        async fn assign_rule_many_single_select(
            &self,
            _: Vec<NewActivityTaxonomyAssignment>,
            _: bool,
        ) -> Result<Vec<ActivityTaxonomyAssignment>> {
            unimplemented!()
        }

        async fn delete(&self, _: &str) -> Result<()> {
            unimplemented!()
        }

        async fn clear_for_taxonomy(&self, activity_id: &str, taxonomy_id: &str) -> Result<()> {
            self.cleared
                .lock()
                .unwrap()
                .push((activity_id.to_string(), taxonomy_id.to_string()));
            Ok(())
        }
    }

    #[derive(Default)]
    struct MockSplitRepo {
        replaced: Mutex<Vec<(String, Vec<NewActivitySplit>)>>,
        assignment_clears: Mutex<Vec<(String, String)>>,
        cleared: Mutex<Vec<String>>,
        categories_valid: Mutex<bool>,
        splits: Mutex<Vec<ActivitySplit>>,
    }

    #[async_trait]
    impl ActivitySplitRepositoryTrait for MockSplitRepo {
        async fn replace_reviewed(
            &self,
            _: crate::activity_splits::SplitReviewState,
            _: &str,
            _: Vec<NewActivitySplit>,
        ) -> Result<Vec<ActivitySplit>> {
            unimplemented!("reviewed MCP path")
        }

        async fn list_for_activity(&self, _: &str) -> Result<Vec<ActivitySplit>> {
            Ok(Vec::new())
        }

        async fn list_for_activities(&self, ids: &[String]) -> Result<Vec<ActivitySplit>> {
            Ok(self
                .splits
                .lock()
                .unwrap()
                .iter()
                .filter(|s| ids.contains(&s.activity_id))
                .cloned()
                .collect())
        }

        async fn categories_belong_to_taxonomy(&self, _: &str, _: &[String]) -> Result<bool> {
            Ok(*self.categories_valid.lock().unwrap())
        }

        async fn replace_for_activity(
            &self,
            activity_id: &str,
            splits: Vec<NewActivitySplit>,
        ) -> Result<Vec<ActivitySplit>> {
            self.replaced
                .lock()
                .unwrap()
                .push((activity_id.to_string(), splits.clone()));
            Ok(splits
                .into_iter()
                .enumerate()
                .map(|(index, split)| ActivitySplit {
                    id: format!("split-{index}"),
                    activity_id: activity_id.to_string(),
                    taxonomy_id: split.taxonomy_id,
                    category_id: split.category_id,
                    amount: split.amount,
                    note: split.note,
                    sort_order: split.sort_order.unwrap_or(index as i32),
                    created_at: now_naive(),
                    updated_at: now_naive(),
                })
                .collect())
        }

        async fn replace_for_activity_clearing_assignment(
            &self,
            activity_id: &str,
            taxonomy_id: &str,
            splits: Vec<NewActivitySplit>,
        ) -> Result<Vec<ActivitySplit>> {
            self.assignment_clears
                .lock()
                .unwrap()
                .push((activity_id.to_string(), taxonomy_id.to_string()));
            self.replace_for_activity(activity_id, splits).await
        }

        async fn clear_for_activity(&self, activity_id: &str) -> Result<()> {
            self.cleared.lock().unwrap().push(activity_id.to_string());
            Ok(())
        }
    }

    #[derive(Default)]
    struct MockActivityEventsRepo;

    #[async_trait]
    impl crate::activity_events::ActivityEventsRepositoryTrait for MockActivityEventsRepo {
        async fn set_event_reviewed(
            &self,
            _: &str,
            _: Option<String>,
            _: Option<String>,
        ) -> Result<()> {
            unimplemented!("reviewed tags")
        }

        async fn list_for_activities(
            &self,
            _: &[String],
        ) -> Result<std::collections::HashMap<String, String>> {
            Ok(std::collections::HashMap::new())
        }

        async fn list_for_event(&self, _: &str) -> Result<Vec<String>> {
            Ok(Vec::new())
        }

        async fn set_activity_event_tag(&self, _: &str, _: Option<String>) -> Result<()> {
            Ok(())
        }

        async fn delete_by_event(&self, _: &str) -> Result<usize> {
            Ok(0)
        }

        async fn list_all(&self) -> Result<Vec<crate::activity_events::ActivityEvent>> {
            Ok(Vec::new())
        }
    }

    #[derive(Default)]
    struct MockEventTypesRepo;

    #[async_trait]
    impl crate::events::EventTypesRepositoryTrait for MockEventTypesRepo {
        async fn list(&self) -> Result<Vec<EventType>> {
            Ok(Vec::new())
        }

        async fn create(&self, _: NewEventType) -> Result<EventType> {
            unimplemented!()
        }

        async fn update(
            &self,
            _: &str,
            _: Option<String>,
            _: Option<Option<String>>,
        ) -> Result<EventType> {
            unimplemented!()
        }

        async fn delete(&self, _: &str) -> Result<()> {
            unimplemented!()
        }
    }

    #[derive(Default)]
    struct MockEventsRepo;

    #[async_trait]
    impl crate::events::EventsRepositoryTrait for MockEventsRepo {
        async fn update_reviewed(&self, _: Event, _: crate::events::UpdateEvent) -> Result<Event> {
            unimplemented!("reviewed events")
        }
        async fn delete_reviewed(&self, _: Event, _: usize) -> Result<()> {
            unimplemented!("reviewed events")
        }

        async fn list(&self) -> Result<Vec<Event>> {
            Ok(Vec::new())
        }

        async fn get(&self, _: &str) -> Result<Option<Event>> {
            Ok(None)
        }

        async fn create(&self, _: NewEvent) -> Result<Event> {
            unimplemented!()
        }

        async fn update(&self, _: &str, _: UpdateEvent) -> Result<Event> {
            unimplemented!()
        }

        async fn delete(&self, _: &str) -> Result<()> {
            unimplemented!()
        }

        async fn count_by_type(&self, _: &str) -> Result<usize> {
            Ok(0)
        }
    }

    fn account(account_type: &str) -> Account {
        Account {
            id: "account-1".to_string(),
            name: "Checking".to_string(),
            account_type: account_type.to_string(),
            group: None,
            currency: "USD".to_string(),
            is_default: false,
            is_active: true,
            created_at: now_naive(),
            updated_at: now_naive(),
            platform_id: None,
            account_number: None,
            meta: None,
            provider: None,
            provider_account_id: None,
            is_archived: false,
            tracking_mode: TrackingMode::Transactions,
        }
    }

    fn split(category_id: &str, amount: i64, taxonomy_id: &str) -> NewActivitySplit {
        NewActivitySplit {
            taxonomy_id: taxonomy_id.to_string(),
            category_id: category_id.to_string(),
            amount: Decimal::new(amount, 0),
            note: None,
            sort_order: None,
        }
    }

    /// Records the dates conversions were requested for, so a test can assert
    /// which day's rate a row was priced at.
    #[derive(Default)]
    struct DateCapturingFx {
        dates: std::sync::Mutex<Vec<chrono::NaiveDate>>,
    }

    #[async_trait]
    impl wealthfolio_core::fx::FxServiceTrait for DateCapturingFx {
        fn initialize(&self) -> wealthfolio_core::Result<()> {
            Ok(())
        }
        fn get_historical_rates(
            &self,
            _: &str,
            _: &str,
            _: i64,
        ) -> wealthfolio_core::Result<Vec<wealthfolio_core::fx::ExchangeRate>> {
            Ok(vec![])
        }
        fn get_latest_exchange_rate(&self, _: &str, _: &str) -> wealthfolio_core::Result<Decimal> {
            Ok(Decimal::ONE)
        }
        fn get_exchange_rate_for_date(
            &self,
            _: &str,
            _: &str,
            date: chrono::NaiveDate,
        ) -> wealthfolio_core::Result<Decimal> {
            self.dates.lock().unwrap().push(date);
            Ok(Decimal::ONE)
        }
        fn convert_currency(
            &self,
            amount: Decimal,
            _: &str,
            _: &str,
        ) -> wealthfolio_core::Result<Decimal> {
            Ok(amount)
        }
        fn convert_currency_for_date(
            &self,
            amount: Decimal,
            _: &str,
            _: &str,
            date: chrono::NaiveDate,
        ) -> wealthfolio_core::Result<Decimal> {
            self.dates.lock().unwrap().push(date);
            Ok(amount)
        }
        fn get_latest_exchange_rates(
            &self,
        ) -> wealthfolio_core::Result<Vec<wealthfolio_core::fx::ExchangeRate>> {
            Ok(vec![])
        }
        async fn add_exchange_rate(
            &self,
            _: wealthfolio_core::fx::NewExchangeRate,
        ) -> wealthfolio_core::Result<wealthfolio_core::fx::ExchangeRate> {
            unimplemented!("read-only")
        }
        async fn update_exchange_rate(
            &self,
            _: &str,
            _: &str,
            _: Decimal,
        ) -> wealthfolio_core::Result<wealthfolio_core::fx::ExchangeRate> {
            unimplemented!("read-only")
        }
        async fn delete_exchange_rate(&self, _: &str) -> wealthfolio_core::Result<()> {
            Ok(())
        }
        async fn register_currency_pair(&self, _: &str, _: &str) -> wealthfolio_core::Result<()> {
            Ok(())
        }
        async fn register_currency_pair_manual(
            &self,
            _: &str,
            _: &str,
        ) -> wealthfolio_core::Result<()> {
            Ok(())
        }
        async fn ensure_fx_pairs(&self, _: Vec<(String, String)>) -> wealthfolio_core::Result<()> {
            Ok(())
        }
    }

    /// FX stub keyed by source currency. A currency absent from the map has no
    /// rate at all, which is the only way `convert` fails once the real service
    /// has exhausted its nearest-date and latest-rate fallbacks.
    struct MockFx {
        rates: HashMap<String, Decimal>,
        lookups: std::sync::atomic::AtomicUsize,
    }

    impl MockFx {
        fn none() -> Arc<Self> {
            Arc::new(Self {
                rates: HashMap::new(),
                lookups: Default::default(),
            })
        }

        fn with(pairs: &[(&str, i64, u32)]) -> Arc<Self> {
            Arc::new(Self {
                rates: pairs
                    .iter()
                    .map(|(currency, mantissa, scale)| {
                        (currency.to_string(), Decimal::new(*mantissa, *scale))
                    })
                    .collect(),
                lookups: Default::default(),
            })
        }

        fn rate(&self, from: &str) -> wealthfolio_core::Result<Decimal> {
            self.lookups
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.rates.get(from).copied().ok_or_else(|| {
                wealthfolio_core::errors::Error::Validation(
                    wealthfolio_core::errors::ValidationError::InvalidInput(format!(
                        "no rate for {from}"
                    )),
                )
            })
        }
    }

    #[async_trait]
    impl wealthfolio_core::fx::FxServiceTrait for MockFx {
        fn initialize(&self) -> wealthfolio_core::Result<()> {
            Ok(())
        }
        fn get_historical_rates(
            &self,
            _: &str,
            _: &str,
            _: i64,
        ) -> wealthfolio_core::Result<Vec<wealthfolio_core::fx::ExchangeRate>> {
            Ok(vec![])
        }
        fn get_latest_exchange_rate(
            &self,
            from: &str,
            _: &str,
        ) -> wealthfolio_core::Result<Decimal> {
            self.rate(from)
        }
        fn get_exchange_rate_for_date(
            &self,
            from: &str,
            _: &str,
            _: chrono::NaiveDate,
        ) -> wealthfolio_core::Result<Decimal> {
            self.rate(from)
        }
        fn convert_currency(
            &self,
            amount: Decimal,
            from: &str,
            _: &str,
        ) -> wealthfolio_core::Result<Decimal> {
            Ok(amount * self.rate(from)?)
        }
        fn convert_currency_for_date(
            &self,
            amount: Decimal,
            from: &str,
            _: &str,
            _: chrono::NaiveDate,
        ) -> wealthfolio_core::Result<Decimal> {
            Ok(amount * self.rate(from)?)
        }
        fn get_latest_exchange_rates(
            &self,
        ) -> wealthfolio_core::Result<Vec<wealthfolio_core::fx::ExchangeRate>> {
            Ok(vec![])
        }
        async fn add_exchange_rate(
            &self,
            _: wealthfolio_core::fx::NewExchangeRate,
        ) -> wealthfolio_core::Result<wealthfolio_core::fx::ExchangeRate> {
            unimplemented!("MockFx is read-only")
        }
        async fn update_exchange_rate(
            &self,
            _: &str,
            _: &str,
            _: Decimal,
        ) -> wealthfolio_core::Result<wealthfolio_core::fx::ExchangeRate> {
            unimplemented!("MockFx is read-only")
        }
        async fn delete_exchange_rate(&self, _: &str) -> wealthfolio_core::Result<()> {
            Ok(())
        }
        async fn register_currency_pair(&self, _: &str, _: &str) -> wealthfolio_core::Result<()> {
            Ok(())
        }
        async fn register_currency_pair_manual(
            &self,
            _: &str,
            _: &str,
        ) -> wealthfolio_core::Result<()> {
            Ok(())
        }
        async fn ensure_fx_pairs(&self, _: Vec<(String, String)>) -> wealthfolio_core::Result<()> {
            Ok(())
        }
    }

    /// An empty batch reads nothing, so it passes also with Spending off; a
    /// transaction is then refused.
    #[tokio::test]
    async fn an_empty_payee_batch_needs_no_spending() {
        let (mut cash, _, _) = make_service(activity("WITHDRAWAL"));
        cash.settings = Arc::new(SpendingSettingsService::new(Arc::new(MockSettingsRepo {
            disabled: true,
            ..Default::default()
        })));
        assert!(cash.payee_accounts(&[]).await.unwrap().is_empty());
        let refused = cash.payee_accounts(&["activity-1".to_string()]).await;
        assert!(refused.unwrap_err().to_string().contains("disabled"));
    }

    fn make_service(
        activity: Activity,
    ) -> (
        CashActivityService,
        Arc<MockAssignmentRepo>,
        Arc<MockSplitRepo>,
    ) {
        make_service_with_fx(vec![activity], MockFx::none())
    }

    fn make_service_with(
        activities: Vec<Activity>,
    ) -> (
        CashActivityService,
        Arc<MockAssignmentRepo>,
        Arc<MockSplitRepo>,
    ) {
        make_service_with_fx(activities, MockFx::none())
    }

    fn make_service_with_fx(
        activities: Vec<Activity>,
        fx: Arc<dyn wealthfolio_core::fx::FxServiceTrait>,
    ) -> (
        CashActivityService,
        Arc<MockAssignmentRepo>,
        Arc<MockSplitRepo>,
    ) {
        make_service_full(activities, fx, Vec::new(), Vec::new())
    }

    /// Spending taxonomy stub: only `get_taxonomy` is exercised by the
    /// service (to resolve excluded descendants).
    struct MockTaxonomyService {
        categories: Vec<Category>,
    }

    #[async_trait]
    impl TaxonomyServiceTrait for MockTaxonomyService {
        async fn update_category_reviewed(
            &self,
            _: wealthfolio_core::taxonomies::Category,
            _: wealthfolio_core::taxonomies::Category,
        ) -> wealthfolio_core::Result<wealthfolio_core::taxonomies::Category> {
            unimplemented!("reviewed categories are not used by this fixture")
        }
        async fn delete_category_reviewed(
            &self,
            _: wealthfolio_core::taxonomies::Category,
        ) -> wealthfolio_core::Result<usize> {
            unimplemented!("reviewed categories are not used by this fixture")
        }

        fn get_category_references(
            &self,
            _: &str,
            _: &str,
        ) -> wealthfolio_core::Result<wealthfolio_core::taxonomies::CategoryReferences> {
            unimplemented!("category references are not used by this fixture")
        }

        fn get_taxonomies(&self) -> wealthfolio_core::Result<Vec<Taxonomy>> {
            unimplemented!()
        }
        fn get_taxonomy(
            &self,
            id: &str,
        ) -> wealthfolio_core::Result<Option<TaxonomyWithCategories>> {
            if !matches!(id, SPENDING_TAXONOMY | INCOME_TAXONOMY | SAVINGS_TAXONOMY) {
                return Ok(None);
            }
            Ok(Some(TaxonomyWithCategories {
                taxonomy: Taxonomy {
                    id: id.to_string(),
                    name: "Spending".to_string(),
                    color: "#000".to_string(),
                    description: None,
                    is_system: true,
                    is_single_select: true,
                    sort_order: 0,
                    created_at: now_naive(),
                    updated_at: now_naive(),
                    scope: "activity".to_string(),
                },
                categories: self
                    .categories
                    .iter()
                    .filter(|c| c.taxonomy_id == id)
                    .cloned()
                    .collect(),
            }))
        }
        fn get_taxonomies_with_categories(
            &self,
        ) -> wealthfolio_core::Result<Vec<TaxonomyWithCategories>> {
            unimplemented!()
        }
        async fn create_taxonomy(&self, _: NewTaxonomy) -> wealthfolio_core::Result<Taxonomy> {
            unimplemented!()
        }
        async fn update_taxonomy(&self, _: Taxonomy) -> wealthfolio_core::Result<Taxonomy> {
            unimplemented!()
        }
        async fn delete_taxonomy(&self, _: &str) -> wealthfolio_core::Result<usize> {
            unimplemented!()
        }
        async fn create_category(&self, _: NewCategory) -> wealthfolio_core::Result<Category> {
            unimplemented!()
        }
        async fn update_category(&self, _: Category) -> wealthfolio_core::Result<Category> {
            unimplemented!()
        }
        async fn delete_category(&self, _: &str, _: &str) -> wealthfolio_core::Result<usize> {
            unimplemented!()
        }
        async fn move_category(
            &self,
            _: &str,
            _: &str,
            _: Option<String>,
            _: i32,
        ) -> wealthfolio_core::Result<Category> {
            unimplemented!()
        }
        async fn import_taxonomy_json(&self, _: &str) -> wealthfolio_core::Result<Taxonomy> {
            unimplemented!()
        }
        fn export_taxonomy_json(&self, _: &str) -> wealthfolio_core::Result<String> {
            unimplemented!()
        }
        fn get_asset_assignments(
            &self,
            _: &str,
        ) -> wealthfolio_core::Result<Vec<AssetTaxonomyAssignment>> {
            unimplemented!()
        }
        fn get_category_assignments(
            &self,
            _: &str,
            _: &str,
        ) -> wealthfolio_core::Result<Vec<AssetTaxonomyAssignment>> {
            unimplemented!()
        }
        async fn assign_asset_to_category(
            &self,
            _: NewAssetTaxonomyAssignment,
        ) -> wealthfolio_core::Result<AssetTaxonomyAssignment> {
            unimplemented!()
        }
        async fn replace_asset_taxonomy_assignments(
            &self,
            _: &str,
            _: &str,
            _: Vec<NewAssetTaxonomyAssignment>,
        ) -> wealthfolio_core::Result<Vec<AssetTaxonomyAssignment>> {
            unimplemented!()
        }
        async fn remove_asset_assignment(&self, _: &str) -> wealthfolio_core::Result<usize> {
            unimplemented!()
        }
    }

    fn make_service_full(
        activities: Vec<Activity>,
        fx: Arc<dyn wealthfolio_core::fx::FxServiceTrait>,
        excluded_category_ids: Vec<String>,
        categories: Vec<Category>,
    ) -> (
        CashActivityService,
        Arc<MockAssignmentRepo>,
        Arc<MockSplitRepo>,
    ) {
        let activity_repo = Arc::new(MockActivityRepo {
            activities,
            account_loads: AtomicUsize::new(0),
        });
        make_service_from_repo(activity_repo, fx, excluded_category_ids, categories)
    }

    fn make_service_from_repo(
        activity_repo: Arc<MockActivityRepo>,
        fx: Arc<dyn wealthfolio_core::fx::FxServiceTrait>,
        excluded_category_ids: Vec<String>,
        categories: Vec<Category>,
    ) -> (
        CashActivityService,
        Arc<MockAssignmentRepo>,
        Arc<MockSplitRepo>,
    ) {
        let account_repo = Arc::new(MockAccountRepo {
            accounts: vec![account(account_types::CASH)],
        });
        let settings = Arc::new(SpendingSettingsService::new(Arc::new(MockSettingsRepo {
            excluded_category_ids,
            ..Default::default()
        })));
        let assignment_repo = Arc::new(MockAssignmentRepo::default());
        let assignment_service = Arc::new(ActivityTaxonomyAssignmentService::new(
            assignment_repo.clone()
                as Arc<dyn crate::activity_assignments::ActivityTaxonomyAssignmentRepositoryTrait>,
        ));
        let split_repo = Arc::new(MockSplitRepo::default());
        *split_repo.categories_valid.lock().unwrap() = true;
        let activity_events = Arc::new(MockActivityEventsRepo);
        let events = Arc::new(EventsService::new(
            Arc::new(MockEventTypesRepo),
            Arc::new(MockEventsRepo),
            activity_repo.clone() as Arc<dyn ActivityRepositoryTrait>,
            activity_events.clone(),
        ));
        let service = CashActivityService::new(
            activity_repo as Arc<dyn ActivityRepositoryTrait>,
            account_repo,
            settings,
            assignment_service,
            split_repo.clone(),
            activity_events,
            events,
            fx,
            Arc::new(MockTaxonomyService { categories }),
            Arc::new(crate::payees::testing::MemoryPayees::default()),
        );
        (service, assignment_repo, split_repo)
    }

    fn spending_category(id: &str, parent_id: Option<&str>) -> Category {
        Category {
            id: id.to_string(),
            taxonomy_id: SPENDING_TAXONOMY.to_string(),
            parent_id: parent_id.map(str::to_string),
            name: id.to_string(),
            key: id.to_string(),
            color: "#000".to_string(),
            description: None,
            sort_order: 0,
            created_at: now_naive(),
            updated_at: now_naive(),
            icon: None,
        }
    }

    fn spending_assignment(activity_id: &str, category_id: &str) -> ActivityTaxonomyAssignment {
        ActivityTaxonomyAssignment {
            id: format!("asg-{activity_id}"),
            activity_id: activity_id.to_string(),
            taxonomy_id: SPENDING_TAXONOMY.to_string(),
            category_id: category_id.to_string(),
            weight: 10_000,
            source: "manual".to_string(),
            created_at: now_naive(),
            updated_at: now_naive(),
        }
    }

    fn spending_split(activity_id: &str, category_id: &str, amount: i64) -> ActivitySplit {
        ActivitySplit {
            id: format!("split-{activity_id}-{category_id}"),
            activity_id: activity_id.to_string(),
            taxonomy_id: SPENDING_TAXONOMY.to_string(),
            category_id: category_id.to_string(),
            amount: Decimal::new(amount, 0),
            note: None,
            sort_order: 0,
            created_at: now_naive(),
            updated_at: now_naive(),
        }
    }

    /// `visible_spending_amount` applies the same exclusion rules as the
    /// report aggregates: excluded descendants and split lines drop out,
    /// uncategorized spend never does, and non-spending rows stay zero.
    #[tokio::test]
    async fn rows_carry_visible_spending_net_of_excluded_categories() {
        let rows = vec![
            cash_row("flights", "WITHDRAWAL", 100, "USD"),
            cash_row("groceries", "WITHDRAWAL", 50, "USD"),
            cash_row("mixed", "WITHDRAWAL", 120, "USD"),
            cash_row("uncategorized", "WITHDRAWAL", 25, "USD"),
            cash_row("salary", "DEPOSIT", 1000, "USD"),
        ];
        let categories = vec![
            spending_category("cat_travel", None),
            spending_category("cat_flights", Some("cat_travel")),
            spending_category("cat_groceries", None),
        ];
        let (service, assignment_repo, split_repo) = make_service_full(
            rows,
            MockFx::none(),
            vec!["cat_travel".to_string()],
            categories,
        );
        *assignment_repo.assignments.lock().unwrap() = vec![
            spending_assignment("flights", "cat_flights"),
            spending_assignment("groceries", "cat_groceries"),
        ];
        *split_repo.splits.lock().unwrap() = vec![
            spending_split("mixed", "cat_groceries", 80),
            spending_split("mixed", "cat_travel", 40),
        ];

        let items = service.list(CashActivityFilter::default()).await.unwrap();
        let visible = |id: &str| {
            items
                .iter()
                .find(|i| i.activity.id == id)
                .unwrap()
                .visible_spending_amount
        };
        // Excluded via the parent: the whole bucket drops.
        assert_eq!(visible("flights"), 0.0);
        assert_eq!(visible("groceries"), 50.0);
        // Only the excluded split line leaves.
        assert_eq!(visible("mixed"), 80.0);
        assert_eq!(visible("uncategorized"), 25.0);
        assert_eq!(visible("salary"), 0.0);
    }

    #[tokio::test]
    async fn visible_spending_is_the_full_bucket_when_nothing_is_excluded() {
        let (service, assignment_repo, _) =
            make_service_with(vec![cash_row("flights", "WITHDRAWAL", 100, "USD")]);
        *assignment_repo.assignments.lock().unwrap() =
            vec![spending_assignment("flights", "cat_flights")];

        let items = service.list(CashActivityFilter::default()).await.unwrap();
        assert_eq!(items[0].visible_spending_amount, 100.0);
    }

    async fn search_net(service: &CashActivityService, base: Option<&str>) -> NetSummary {
        service
            .search(
                CashActivitySearchRequest {
                    limit: 50,
                    ..Default::default()
                },
                base,
                "UTC",
            )
            .await
            .unwrap()
            .net
            .unwrap()
    }

    /// Distinct ids keep the repo's rows separable; amounts drive the nets.
    fn cash_row(id: &str, activity_type: &str, amount: i64, currency: &str) -> Activity {
        Activity {
            id: id.to_string(),
            amount: Some(Decimal::new(amount, 0)),
            currency: currency.to_string(),
            ..activity(activity_type)
        }
    }

    #[tokio::test]
    async fn keyword_search_reads_the_note_and_the_description() {
        let mut described = cash_row("described", "WITHDRAWAL", 12, "USD");
        described.notes = None;
        described.description = Some("CARD TESCO STORES".to_string());
        let mut noted = cash_row("noted", "WITHDRAWAL", 30, "USD");
        noted.notes = Some("Tesco click and collect".to_string());
        let other = cash_row("other", "WITHDRAWAL", 5, "USD");
        let (service, _, _) = make_service_with(vec![described, noted, other]);

        let response = service
            .search(
                CashActivitySearchRequest {
                    limit: 50,
                    search: Some("tesco".to_string()),
                    ..Default::default()
                },
                None,
                "UTC",
            )
            .await
            .unwrap();

        let mut ids: Vec<&str> = response
            .items
            .iter()
            .map(|item| item.activity.id.as_str())
            .collect();
        ids.sort();
        assert_eq!(ids, ["described", "noted"]);
    }

    /// Every read gives the payee to show and the imported name, and a search
    /// reads both. A merged payee is the one it was merged into; a payee this
    /// device does not have is none, under any name.
    #[tokio::test]
    async fn reads_and_search_use_the_payee_shown_and_the_imported_name() {
        let payees = Arc::new(crate::payees::testing::MemoryPayees::default());
        payees.add_payee("Old Cafe");
        payees.add_payee("Cafe Nero");
        payees
            .merges
            .lock()
            .unwrap()
            .push(crate::payees::PayeeMerge {
                source_id: "Old Cafe".into(),
                target_id: "Cafe Nero".into(),
            });
        payees.set_link("merged", Some("Old Cafe"), Some("CFE*3021"), "import");
        payees.set_link("missing", Some("gone"), Some("CFE*7"), "rule");
        let (mut service, _, _) = make_service_with(
            ["merged", "missing", "plain"]
                .map(|id| cash_row(id, "WITHDRAWAL", 5, "USD"))
                .to_vec(),
        );
        service.payees = payees;
        let shown = |rows: Vec<CashActivity>| {
            let mut shown: Vec<_> = rows
                .into_iter()
                .map(|row| {
                    let payee = row.payee.map(|payee| payee.name);
                    (row.activity.id, payee, row.imported_payee)
                })
                .collect();
            shown.sort();
            shown
        };
        let some = |text: &str| Some(text.to_string());
        let merged = ("merged".to_string(), some("Cafe Nero"), some("CFE*3021"));
        let missing = ("missing".to_string(), None, some("CFE*7"));
        let plain = ("plain".to_string(), None, None);
        let all = [merged.clone(), missing.clone(), plain];

        let listed = service.list(CashActivityFilter::default()).await.unwrap();
        assert_eq!(shown(listed), all);
        let ids = ["merged", "missing", "plain"].map(str::to_string);
        let explicit = service.get_by_activity_ids(&ids).await.unwrap();
        assert_eq!(shown(explicit), all);

        for (text, found) in [
            ("", all.to_vec()),
            ("cafe nero", vec![merged.clone()]),
            ("old cafe", vec![]),
            ("cfe*", vec![merged.clone(), missing.clone()]),
            ("gone", vec![]),
        ] {
            let request = CashActivitySearchRequest {
                limit: 50,
                search: some(text),
                ..Default::default()
            };
            let response = service.search(request, None, "UTC").await.unwrap();
            assert_eq!(shown(response.items), found, "{text:?}");
        }
    }

    fn described(id: &str, activity_type: &str, amount: i64, text: Option<&str>) -> Activity {
        Activity {
            description: text.map(str::to_string),
            ..cash_row(id, activity_type, amount, "USD")
        }
    }

    fn with_payees(
        activities: Vec<Activity>,
        payees: &Arc<crate::payees::testing::MemoryPayees>,
    ) -> (CashActivityService, Arc<MockAssignmentRepo>) {
        let (mut service, assignments, _) = make_service_with(activities);
        service.payees = payees.clone();
        (service, assignments)
    }

    fn payee_names(payees: &crate::payees::testing::MemoryPayees) -> Vec<String> {
        let mut names: Vec<String> = payees
            .payees
            .lock()
            .unwrap()
            .iter()
            .map(|payee| payee.name.clone())
            .collect();
        names.sort();
        names
    }

    /// A name one text gives as a transfer's may be the user's own account,
    /// so its suggestion is flagged even when other texts give the name alone.
    #[tokio::test]
    async fn a_payee_suggestion_with_a_transfer_text_is_flagged() {
        let payees = Arc::new(crate::payees::testing::MemoryPayees::default());
        let (service, _) = with_payees(
            vec![
                described(
                    "t1",
                    "WITHDRAWAL",
                    300,
                    Some("TRANSFERENCIA A FAVOR DE JUAN PEREZ GARCIA"),
                ),
                described("t2", "WITHDRAWAL", 300, Some("JUAN PEREZ GARCIA")),
                described("c1", "WITHDRAWAL", 5, Some("CORNER CAFE 12")),
                described("c2", "WITHDRAWAL", 6, Some("CORNER CAFE 13")),
            ],
            &payees,
        );

        let suggestions = service.payee_suggestions("USD", "UTC").await.unwrap();
        let found: Vec<_> = suggestions
            .iter()
            .map(|s| (s.name.as_str(), s.transfer))
            .collect();
        assert_eq!(found, [("Juan Perez Garcia", true), ("Corner Cafe", false)]);
    }

    /// Spending and income still without a payee are grouped by the name their
    /// bank text gives, by money. Rows the user cleared, rows naming a payee
    /// this device does not have, texts seen once and aggregators without a
    /// merchant are left out.
    #[tokio::test]
    async fn payee_suggestions_group_rows_without_a_payee_by_their_name() {
        let payees = Arc::new(crate::payees::testing::MemoryPayees::default());
        payees.add_payee("Acme Payroll");
        payees.add_payee("Starbucks");
        payees.set_link("cleared", None, None, "manual");
        payees.set_link("deleted", Some("gone"), None, "import");
        payees.set_link("imported", None, Some("STARBUCKS #77"), "import");
        payees.set_link("has-one", Some("Starbucks"), None, "import");
        let (service, _) = with_payees(
            vec![
                described("s1", "WITHDRAWAL", 5, Some("STARBUCKS STORE 04287")),
                described("s2", "WITHDRAWAL", 7, Some("STARBUCKS 1123 TORONTO ON")),
                described("cleared", "WITHDRAWAL", 50, Some("STARBUCKS STORE 9")),
                described("deleted", "WITHDRAWAL", 50, Some("STARBUCKS STORE 9")),
                described("imported", "WITHDRAWAL", 3, None),
                described("has-one", "WITHDRAWAL", 40, Some("STARBUCKS")),
                described("once", "WITHDRAWAL", 500, Some("LONELY DINER 1")),
                described("pp1", "WITHDRAWAL", 100, Some("PAYPAL *")),
                described("pp2", "WITHDRAWAL", 100, Some("PAYPAL *")),
                described("sq1", "WITHDRAWAL", 4, Some("SQ *MORNING OWL #1")),
                described("sq2", "WITHDRAWAL", 6, Some("SQ *MORNING OWL #2")),
                described("d1", "DEPOSIT", 900, Some("ACME PAYROLL")),
                described("d2", "DEPOSIT", 900, Some("ACME PAYROLL")),
            ],
            &payees,
        );

        let suggestions = service.payee_suggestions("USD", "UTC").await.unwrap();
        let found: Vec<_> = suggestions
            .iter()
            .map(|s| {
                let payee = s.payee_id.as_deref();
                (
                    s.key.as_str(),
                    s.name.as_str(),
                    s.transaction_count,
                    s.total,
                    payee,
                )
            })
            .collect();
        // Income may have a payee, but none is proposed for it.
        assert_eq!(
            found,
            [
                ("starbucks", "Starbucks", 3, 15.0, Some("Starbucks")),
                ("morning owl", "Morning Owl", 2, 10.0, None),
            ]
        );
        assert_eq!(
            suggestions[0].texts,
            [
                "STARBUCKS #77",
                "STARBUCKS 1123 TORONTO ON",
                "STARBUCKS STORE 04287"
            ]
        );
        // Each says which transactions it covers.
        let mut covered = suggestions[0].activity_ids.clone();
        covered.sort();
        assert_eq!(covered, ["imported", "s1", "s2"]);
        assert!(payees.writes.load(std::sync::atomic::Ordering::SeqCst) == 0);
        assert_eq!(payee_names(&payees), ["Acme Payroll", "Starbucks"]);
    }

    /// A cleared payee is put back with the source its row had, which must be
    /// one the app writes, on transactions Spending covers.
    #[tokio::test]
    async fn a_cleared_payee_is_put_back_with_a_known_source_only() {
        use crate::payees::{ClearedPayee, PayeeLinkState};
        let payees = Arc::new(crate::payees::testing::MemoryPayees::default());
        payees.add_payee("Starbucks");
        payees.set_link("s1", None, Some("STARBUCKS #77"), "manual");
        let (service, _) = with_payees(
            vec![described("s1", "WITHDRAWAL", 5, Some("STARBUCKS #77"))],
            &payees,
        );
        let cleared = |activity: &str, source: &str| ClearedPayee {
            activity_id: activity.into(),
            link: Some(PayeeLinkState {
                payee_id: Some("Starbucks".into()),
                source: source.into(),
            }),
        };
        let restore = |cleared| service.restore_cleared_payees(vec![cleared]);

        assert!(restore(cleared("s1", "admin")).await.is_err());
        assert!(restore(cleared("not-spending", "rule")).await.is_err());
        let untouched = payees.links.lock().unwrap()["s1"].clone();
        assert_eq!(
            (untouched.payee_id, untouched.source.as_str()),
            (None, "manual")
        );

        assert_eq!(restore(cleared("s1", "rule")).await.unwrap(), 1);
        let rows = service.list(CashActivityFilter::default()).await.unwrap();
        assert!(!rows[0].payee_by_hand);
        assert_eq!(rows[0].payee_link, cleared("s1", "rule").link);
        assert_eq!(restore(cleared("s1", "rule")).await.unwrap(), 0);
    }

    /// Two merchants whose names start alike are two suggestions, and
    /// accepting both as proposed makes two payees.
    #[tokio::test]
    async fn merchants_that_start_alike_become_two_payees() {
        let payees = Arc::new(crate::payees::testing::MemoryPayees::default());
        let (service, _) = with_payees(
            vec![
                described(
                    "h1",
                    "WITHDRAWAL",
                    5,
                    Some("NORTH COUNTY ANIMAL HOSPITAL #12"),
                ),
                described(
                    "h2",
                    "WITHDRAWAL",
                    7,
                    Some("NORTH COUNTY ANIMAL HOSPITAL #13"),
                ),
                described(
                    "p1",
                    "WITHDRAWAL",
                    4,
                    Some("NORTH COUNTY ANIMAL PHARMACY #34"),
                ),
                described(
                    "p2",
                    "WITHDRAWAL",
                    6,
                    Some("NORTH COUNTY ANIMAL PHARMACY #35"),
                ),
            ],
            &payees,
        );
        let accepted: Vec<AcceptedPayeeSuggestion> = service
            .payee_suggestions("USD", "UTC")
            .await
            .unwrap()
            .into_iter()
            .map(|suggestion| AcceptedPayeeSuggestion {
                key: suggestion.key,
                name: suggestion.name,
            })
            .collect();
        assert_eq!(accepted.len(), 2);
        let applied = service.accept_payee_suggestions(accepted).await.unwrap();
        assert_eq!(applied.len(), 2);
        assert_ne!(applied[0].payee_id, applied[1].payee_id);
        assert_eq!(
            payee_names(&payees),
            [
                "North County Animal Hospital",
                "North County Animal Pharmacy"
            ]
        );
    }

    /// Accepting sets the payees by hand on the rows still without one,
    /// creating those that do not exist. Undoing makes untouched rows
    /// automatic again and deletes a created payee nothing has any more; a
    /// row the user changed since keeps its payee, and so does its payee.
    #[tokio::test]
    async fn accepted_payee_suggestions_are_set_by_hand_and_can_be_undone() {
        let payees = Arc::new(crate::payees::testing::MemoryPayees::default());
        payees.add_payee("Acme Payroll");
        payees.set_link("s3", None, Some("STARBUCKS #77"), "import");
        let (service, _) = with_payees(
            vec![
                described("s1", "WITHDRAWAL", 5, Some("STARBUCKS STORE 04287")),
                described("s2", "WITHDRAWAL", 7, Some("STARBUCKS 1123 TORONTO ON")),
                described("s3", "WITHDRAWAL", 3, None),
                described("sq1", "WITHDRAWAL", 4, Some("SQ *MORNING OWL #1")),
                described("sq2", "WITHDRAWAL", 6, Some("SQ *MORNING OWL #2")),
                described("d1", "DEPOSIT", 900, Some("ACME PAYROLL")),
                described("d2", "DEPOSIT", 900, Some("ACME PAYROLL")),
            ],
            &payees,
        );
        let accept = |key: &str, name: &str| AcceptedPayeeSuggestion {
            key: key.into(),
            name: name.into(),
        };

        let invalid = service
            .accept_payee_suggestions(vec![
                accept("starbucks", "Starbucks"),
                accept("acme payroll", " "),
            ])
            .await;
        assert!(invalid.is_err());
        let twice = service
            .accept_payee_suggestions(vec![
                accept("starbucks", "Starbucks"),
                accept("starbucks", "Starbucks Coffee"),
            ])
            .await;
        assert!(twice.is_err());
        assert_eq!(payee_names(&payees), ["Acme Payroll"], "nothing is written");

        // One of a reviewed pair gets a payee meanwhile; the other is still set.
        payees.set_link("sq1", Some("Acme Payroll"), None, "manual");

        let mut applied = service
            .accept_payee_suggestions(vec![
                accept("starbucks", "Starbucks"),
                accept("morning owl", "Morning Owl Café"),
                accept("acme payroll", "Acme Payroll"),
                accept("no-such-group", "Nobody"),
            ])
            .await
            .unwrap();
        for suggestion in &mut applied {
            suggestion.activity_ids.sort();
        }
        let summary: Vec<_> = applied
            .iter()
            .map(|a| (a.payee_id.as_str(), a.created, a.activity_ids.join(",")))
            .collect();
        assert_eq!(
            summary,
            [
                ("Starbucks", true, "s1,s2,s3".to_string()),
                ("Morning Owl Café", true, "sq2".to_string()),
            ],
            "income is never suggested, so it is not accepted either"
        );
        let manual = |payee: &str| Some((Some(payee.to_string()), "manual".to_string()));
        assert_eq!(payees.link("s1"), manual("Starbucks"));
        assert_eq!(payees.link("s3"), manual("Starbucks"));
        assert_eq!(payees.link("sq2"), manual("Morning Owl Café"));
        assert_eq!(payees.link("d1"), None);
        assert!(service
            .payee_suggestions("USD", "UTC")
            .await
            .unwrap()
            .is_empty());

        // The user changes one row before undoing.
        payees.set_link("s1", Some("Acme Payroll"), None, "manual");
        service.undo_payee_suggestions(applied).await.unwrap();

        assert_eq!(payees.link("s1"), manual("Acme Payroll"));
        assert_eq!(payees.link("s2"), None);
        assert_eq!(payees.link("s3"), Some((None, "import".to_string())));
        assert_eq!(payees.link("sq1"), manual("Acme Payroll"));
        assert_eq!(payees.link("sq2"), None);
        assert_eq!(payees.link("d2"), None);
        assert_eq!(payee_names(&payees), ["Acme Payroll", "Starbucks"]);
    }

    /// Undone in batches, a created payee is deleted with the last of them.
    #[tokio::test]
    async fn a_created_payee_goes_with_the_last_undo_batch() {
        let payees = Arc::new(crate::payees::testing::MemoryPayees::default());
        let (service, _) = with_payees(
            vec![
                described("b1", "WITHDRAWAL", 5, Some("COBS BREAD 1")),
                described("b2", "WITHDRAWAL", 5, Some("COBS BREAD 2")),
            ],
            &payees,
        );
        let applied = service
            .accept_payee_suggestions(vec![AcceptedPayeeSuggestion {
                key: "cobs bread".into(),
                name: "Cobs".into(),
            }])
            .await
            .unwrap();
        let [suggestion] = applied.as_slice() else {
            panic!("one suggestion applied: {applied:?}");
        };
        for (id, left) in [("b1", vec!["Cobs".to_string()]), ("b2", vec![])] {
            let batch = AppliedPayeeSuggestion {
                activity_ids: vec![id.to_string()],
                ..suggestion.clone()
            };
            service.undo_payee_suggestions(vec![batch]).await.unwrap();
            assert_eq!(payee_names(&payees), left, "after {id}");
        }
    }

    /// A transfer between the user's accounts that kept its payee does not
    /// count for that payee, as Insights leaves it out too.
    #[tokio::test]
    async fn payee_usage_leaves_out_transfers_between_own_accounts() {
        let payees = Arc::new(crate::payees::testing::MemoryPayees::default());
        payees.add_payee("Cafe");
        let mut out = described("t-out", "TRANSFER_OUT", 50, None);
        let mut back = described("t-in", "TRANSFER_IN", 50, None);
        out.source_group_id = Some("g1".into());
        back.source_group_id = Some("g1".into());
        let (service, _) = with_payees(
            vec![described("spend", "WITHDRAWAL", 5, None), out, back],
            &payees,
        );
        for id in ["spend", "t-out", "t-in"] {
            payees.set_link(id, Some("Cafe"), None, "manual");
        }

        let usage = service.payee_usage("USD", "UTC").await.unwrap();

        let counts: Vec<_> = usage
            .iter()
            .map(|payee| (payee.payee_id.as_str(), payee.transaction_count))
            .collect();
        assert_eq!(counts, [("Cafe", 1)]);
    }

    /// A payee merged before the undo is the user's now: the rows still find
    /// theirs again, and the payee stays.
    #[tokio::test]
    async fn an_undo_keeps_a_created_payee_that_was_merged_meanwhile() {
        let payees = Arc::new(crate::payees::testing::MemoryPayees::default());
        payees.add_payee("Bakery");
        let (service, _) = with_payees(
            vec![
                described("b1", "WITHDRAWAL", 5, Some("COBS BREAD 1")),
                described("b2", "WITHDRAWAL", 5, Some("COBS BREAD 2")),
            ],
            &payees,
        );
        let applied = service
            .accept_payee_suggestions(vec![AcceptedPayeeSuggestion {
                key: "cobs bread".into(),
                name: "Cobs".into(),
            }])
            .await
            .unwrap();
        payees
            .merges
            .lock()
            .unwrap()
            .push(crate::payees::PayeeMerge {
                source_id: "Cobs".into(),
                target_id: "Bakery".into(),
            });

        service.undo_payee_suggestions(applied).await.unwrap();

        assert_eq!(payees.link("b1"), None);
        assert_eq!(payees.link("b2"), None);
        assert_eq!(payee_names(&payees), ["Bakery", "Cobs"]);
    }

    /// Once there are payees, a row without one is to review only when its
    /// text recurs among rows without one, over all dates.
    #[tokio::test]
    async fn rows_without_a_payee_are_to_review_only_when_their_text_recurs() {
        let payees = Arc::new(crate::payees::testing::MemoryPayees::default());
        payees.add_payee("Starbucks");
        let mut old = described("old", "WITHDRAWAL", 5, Some("COBS BREAD 1"));
        old.activity_date = chrono::TimeZone::with_ymd_and_hms(&Utc, 2026, 1, 1, 0, 0, 0).unwrap();
        let (service, assignments) = with_payees(
            vec![
                old,
                described("new", "WITHDRAWAL", 5, Some("COBS BREAD 2")),
                described("once", "WITHDRAWAL", 5, Some("LONELY DINER")),
                described("hydro", "WITHDRAWAL", 5, Some("ONLINE BILL PAYMENT HYDRO")),
                described("telco", "WITHDRAWAL", 5, Some("ONLINE BILL PAYMENT TELCO")),
                described("fee", "FEE", 5, Some("ACME STORE 1")),
                described("charge", "WITHDRAWAL", 5, Some("ACME STORE 2")),
                described("pay1", "DEPOSIT", 5, Some("ACME PAYROLL")),
                described("pay2", "DEPOSIT", 5, Some("ACME PAYROLL")),
            ],
            &payees,
        );
        let mut categorized: Vec<_> = ["old", "new", "once", "hydro", "telco", "charge", "fee"]
            .map(|id| spending_assignment(id, "cat_food"))
            .to_vec();
        categorized.extend(["pay1", "pay2"].map(|id| ActivityTaxonomyAssignment {
            taxonomy_id: INCOME_TAXONOMY.to_string(),
            ..spending_assignment(id, "inc_salary")
        }));
        *assignments.assignments.lock().unwrap() = categorized;
        let found = |status, start: Option<&str>, types: Option<&str>| {
            let service = &service;
            let request = CashActivitySearchRequest {
                status,
                start_date: start.map(str::to_string),
                activity_types: types.map(|kind| vec![kind.to_string()]),
                limit: 50,
                ..Default::default()
            };
            async move {
                let response = service.search(request, None, "UTC").await.unwrap();
                let mut ids: Vec<String> = response
                    .items
                    .into_iter()
                    .map(|row| row.activity.id)
                    .collect();
                ids.sort();
                ids
            }
        };
        use CashActivityStatusFilter::{NoPayee, ToReview};
        // Two payees behind the same first words do not recur, and income
        // without a payee is never to review.
        assert_eq!(
            found(ToReview, None, None).await,
            ["charge", "fee", "new", "old"]
        );
        assert_eq!(
            found(ToReview, Some("2026-06-01T00:00:00Z"), None).await,
            ["charge", "fee", "new"]
        );
        // Filtered to one type, a row still recurs through one of another.
        assert_eq!(
            found(ToReview, None, Some("WITHDRAWAL")).await,
            ["charge", "new", "old"]
        );
        assert_eq!(
            found(NoPayee, None, None).await,
            ["charge", "fee", "hydro", "new", "old", "once", "pay1", "pay2", "telco"]
        );
    }

    /// A row without a payee carries the name proposed from its text, as the
    /// payee that has it writes it, and a row the user set or cleared says so.
    #[tokio::test]
    async fn rows_say_their_proposed_payee_and_whether_it_was_set_by_hand() {
        let payees = Arc::new(crate::payees::testing::MemoryPayees::default());
        payees.set_link("cleared", None, None, "manual");
        payees.add_payee("maple-bakery");
        let (service, _) = with_payees(
            vec![
                described("open", "WITHDRAWAL", 5, Some("COBS BREAD 1")),
                described("cleared", "WITHDRAWAL", 5, Some("COBS BREAD 2")),
                described("aggregator", "WITHDRAWAL", 5, Some("PAYPAL *")),
                described("named", "WITHDRAWAL", 5, Some("MAPLE BAKERY 7")),
            ],
            &payees,
        );
        let mut rows: Vec<_> = service
            .list(CashActivityFilter::default())
            .await
            .unwrap()
            .into_iter()
            .map(|row| (row.activity.id, row.suggested_payee_name, row.payee_by_hand))
            .collect();
        rows.sort();
        assert_eq!(
            rows,
            [
                ("aggregator".to_string(), None, false),
                ("cleared".to_string(), None, true),
                ("named".to_string(), Some("maple-bakery".to_string()), false),
                ("open".to_string(), Some("Cobs Bread".to_string()), false),
            ]
        );
    }

    #[tokio::test]
    async fn search_nets_the_filtered_set_in_its_own_currency() {
        let (service, _, _) = make_service_with(vec![
            cash_row("a", "DEPOSIT", 1000, "USD"),
            cash_row("b", "WITHDRAWAL", 400, "USD"),
        ]);

        let response = service
            .search(
                CashActivitySearchRequest {
                    limit: 50,
                    ..Default::default()
                },
                None,
                "UTC",
            )
            .await
            .unwrap();

        assert_eq!(
            response.net.clone().unwrap().by_currency,
            vec![CurrencyNet {
                currency: "USD".to_string(),
                amount: 600.0,
            }]
        );
    }

    /// A bucket filter keeps the rows of those buckets, and no filter keeps all.
    #[tokio::test]
    async fn search_filters_by_cash_flow_bucket() {
        let (service, _, _) = make_service_with(vec![
            cash_row("pay", "DEPOSIT", 900, "USD"),
            cash_row("shop", "WITHDRAWAL", 250, "USD"),
        ]);
        for (buckets, expected) in [
            (Some(vec![CashFlowBucket::Income]), vec!["pay"]),
            (Some(vec![CashFlowBucket::Spending]), vec!["shop"]),
            (Some(vec![]), vec!["pay", "shop"]),
            (None, vec!["pay", "shop"]),
        ] {
            let response = service
                .search(
                    CashActivitySearchRequest {
                        cash_flow_buckets: buckets.clone(),
                        limit: 50,
                        ..Default::default()
                    },
                    None,
                    "UTC",
                )
                .await
                .unwrap();
            let mut ids: Vec<_> = response
                .items
                .iter()
                .map(|row| row.activity.id.as_str())
                .collect();
            ids.sort();
            assert_eq!(ids, expected, "{buckets:?}");
        }
    }

    /// The reported case: a transfer filter used to answer with nothing,
    /// because transfers were treated as neither income nor expense.
    #[tokio::test]
    async fn search_nets_transfers_by_direction() {
        let (service, _, _) = make_service_with(vec![
            cash_row("a", "TRANSFER_IN", 900, "USD"),
            cash_row("b", "TRANSFER_OUT", 250, "USD"),
        ]);

        let response = service
            .search(
                CashActivitySearchRequest {
                    limit: 50,
                    ..Default::default()
                },
                None,
                "UTC",
            )
            .await
            .unwrap();

        assert_eq!(
            response.net.clone().unwrap().by_currency,
            vec![CurrencyNet {
                currency: "USD".to_string(),
                amount: 650.0,
            }]
        );
    }

    #[tokio::test]
    async fn search_reports_each_currency_separately_without_converting() {
        let (service, _, _) = make_service_with(vec![
            cash_row("a", "WITHDRAWAL", 60, "USD"),
            cash_row("b", "DEPOSIT", 100, "EUR"),
            cash_row("c", "WITHDRAWAL", 40, "EUR"),
        ]);

        let response = service
            .search(
                CashActivitySearchRequest {
                    limit: 50,
                    ..Default::default()
                },
                None,
                "UTC",
            )
            .await
            .unwrap();

        let mut nets = response.net.unwrap().by_currency;
        nets.sort_by(|a, b| a.currency.cmp(&b.currency));
        assert_eq!(
            nets,
            vec![
                CurrencyNet {
                    currency: "EUR".to_string(),
                    amount: 60.0,
                },
                CurrencyNet {
                    currency: "USD".to_string(),
                    amount: -60.0,
                },
            ]
        );
    }

    #[tokio::test]
    async fn search_excludes_unposted_rows_from_the_net_and_the_row_figure() {
        let mut draft = cash_row("a", "WITHDRAWAL", 500, "USD");
        draft.status = ActivityStatus::Draft;
        let (service, _, _) =
            make_service_with(vec![draft, cash_row("b", "WITHDRAWAL", 60, "USD")]);

        let response = service
            .search(
                CashActivitySearchRequest {
                    limit: 50,
                    ..Default::default()
                },
                None,
                "UTC",
            )
            .await
            .unwrap();

        assert_eq!(
            response.net.clone().unwrap().by_currency,
            vec![CurrencyNet {
                currency: "USD".to_string(),
                amount: -60.0,
            }]
        );
        let drafted = response
            .items
            .iter()
            .find(|i| i.activity.id == "a")
            .unwrap();
        assert_eq!(drafted.net_amount, 0.0);
    }

    fn dated(mut activity: Activity, date: &str, created_at: &str) -> Activity {
        activity.activity_date = date.parse().unwrap();
        activity.created_at = created_at.parse().unwrap();
        activity
    }

    fn balances_request(
        activity_types: Option<Vec<String>>,
        offset: usize,
        limit: usize,
    ) -> CashActivitySearchRequest {
        CashActivitySearchRequest {
            activity_types,
            offset,
            limit,
            include_cash_balances: true,
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn search_balances_a_page_from_the_whole_history_before_filters() {
        let created = "2026-04-01T00:00:00Z";
        let (service, _, _) = make_service_with(vec![
            dated(
                cash_row("opening", "DEPOSIT", 1000, "USD"),
                "2026-04-01T00:00:00Z",
                created,
            ),
            dated(
                cash_row("rent", "WITHDRAWAL", 100, "USD"),
                "2026-04-02T00:00:00Z",
                created,
            ),
            dated(
                cash_row("coffee", "WITHDRAWAL", 50, "USD"),
                "2026-04-03T00:00:00Z",
                created,
            ),
            dated(
                cash_row("lunch", "WITHDRAWAL", 25, "USD"),
                "2026-04-04T00:00:00Z",
                created,
            ),
        ]);

        // Withdrawals only, second page of one: the opening deposit is filtered
        // out and the newer lunch is on the first page, yet both count.
        let response = service
            .search(
                balances_request(Some(vec!["WITHDRAWAL".to_string()]), 1, 1),
                None,
                "UTC",
            )
            .await
            .unwrap();

        assert_eq!(response.items.len(), 1);
        let coffee = &response.items[0];
        assert_eq!(coffee.activity.id, "coffee");
        assert_eq!(coffee.cash_balance.as_deref(), Some("850"));
        assert_eq!(coffee.cash_balance_currency.as_deref(), Some("USD"));
    }

    #[tokio::test]
    async fn search_leaves_balances_out_unless_asked() {
        let (service, _, _) = make_service_with(vec![cash_row("a", "DEPOSIT", 10, "USD")]);

        let response = service
            .search(
                CashActivitySearchRequest {
                    limit: 50,
                    ..Default::default()
                },
                None,
                "UTC",
            )
            .await
            .unwrap();

        assert!(response.items[0].cash_balance.is_none());
        let json = serde_json::to_value(&response.items[0]).unwrap();
        assert!(json.get("cashBalance").is_none());
        assert!(json.get("cashBalanceCurrency").is_none());
    }

    #[tokio::test]
    async fn search_leaves_balances_out_for_an_account_holding_securities() {
        let mut trade = cash_row("trade", "BUY", 50, "USD");
        trade.asset_id = Some("AAPL".to_string());
        let (service, _, _) =
            make_service_with(vec![cash_row("deposit", "DEPOSIT", 100, "USD"), trade]);

        let response = service
            .search(balances_request(None, 0, 50), None, "UTC")
            .await
            .unwrap();

        assert!(response
            .items
            .iter()
            .all(|item| item.cash_balance.is_none()));
    }

    #[tokio::test]
    async fn search_lists_same_instant_rows_in_the_order_they_apply() {
        let day = "2026-04-02T00:00:00Z";
        let (service, _, _) = make_service_with(vec![
            dated(
                cash_row("gas", "WITHDRAWAL", 30, "USD"),
                day,
                "2026-04-05T00:00:03Z",
            ),
            dated(
                cash_row("opening", "DEPOSIT", 100, "USD"),
                day,
                "2026-04-05T00:00:01Z",
            ),
            dated(
                cash_row("coffee", "WITHDRAWAL", 5, "USD"),
                day,
                "2026-04-05T00:00:02Z",
            ),
        ]);

        let response = service
            .search(balances_request(None, 0, 50), None, "UTC")
            .await
            .unwrap();

        let ids: Vec<&str> = response
            .items
            .iter()
            .map(|item| item.activity.id.as_str())
            .collect();
        assert_eq!(ids, vec!["gas", "coffee", "opening"]);
        let balances: Vec<Option<&str>> = response
            .items
            .iter()
            .map(|item| item.cash_balance.as_deref())
            .collect();
        assert_eq!(balances, vec![Some("65"), Some("95"), Some("100")]);
    }

    /// A single currency already is the total, so converting it would only add
    /// FX drift to a figure that has an exact answer.
    /// The rate actually applied to the transaction beats a market lookup — but
    /// only when the account is denominated in the base currency, since that is
    /// what the stored rate converts into.
    #[tokio::test]
    async fn search_prefers_a_rate_stored_on_the_activity() {
        let mut row = cash_row("a", "WITHDRAWAL", 60, "EUR");
        row.fx_rate = Some(Decimal::new(15, 1));
        // The lookup would say 2.0; the stored rate says 1.5 and must win.
        let (service, _, _) = make_service_with_fx(vec![row], MockFx::with(&[("EUR", 2, 0)]));

        let response = service
            .search(
                CashActivitySearchRequest {
                    limit: 50,
                    ..Default::default()
                },
                // MockAccountRepo's account is USD, matching the base currency.
                Some("USD"),
                "UTC",
            )
            .await
            .unwrap();

        assert_eq!(response.items[0].net_amount_base, Some(-90.0));
    }

    /// The ids a search returns for `rows`, with one EUR worth 24 CZK.
    async fn ids_for(
        rows: Vec<Activity>,
        request: CashActivitySearchRequest,
        base_currency: Option<&str>,
    ) -> Vec<String> {
        let (service, _, _) = make_service_with_fx(rows, MockFx::with(&[("EUR", 24, 0)]));
        service
            .search(
                CashActivitySearchRequest {
                    limit: 50,
                    ..request
                },
                base_currency,
                "UTC",
            )
            .await
            .unwrap()
            .items
            .into_iter()
            .map(|item| item.activity.id)
            .collect()
    }

    /// 500 EUR is 12,000 CZK and 50 EUR is 1,200 CZK. JPY has no rate.
    fn rows_in_several_currencies() -> Vec<Activity> {
        let mut without_amount = cash_row("blank", "WITHDRAWAL", 0, "CZK");
        without_amount.amount = None;
        vec![
            cash_row("czk-100", "WITHDRAWAL", 100, "CZK"),
            cash_row("eur-500", "WITHDRAWAL", 500, "EUR"),
            cash_row("jpy-900", "WITHDRAWAL", 900, "JPY"),
            cash_row("czk-1600", "WITHDRAWAL", 1600, "CZK"),
            cash_row("eur-50", "WITHDRAWAL", 50, "EUR"),
            without_amount,
        ]
    }

    #[tokio::test]
    async fn search_reads_the_amount_range_in_the_base_currency() {
        for (min, max, expected) in [
            (Some(1500.0), None, vec!["czk-1600", "eur-500", "jpy-900"]),
            (None, Some(1500.0), vec!["czk-100", "eur-50", "jpy-900"]),
            // Both ends belong to the range.
            (
                Some(1200.0),
                Some(1600.0),
                vec!["czk-1600", "eur-50", "jpy-900"],
            ),
        ] {
            let mut ids = ids_for(
                rows_in_several_currencies(),
                CashActivitySearchRequest {
                    min_amount: min,
                    max_amount: max,
                    ..Default::default()
                },
                Some("CZK"),
            )
            .await;
            ids.sort();
            assert_eq!(ids, expected, "{min:?} to {max:?}");
        }
    }

    #[tokio::test]
    async fn search_sorts_amounts_in_the_base_currency() {
        let mut rows = rows_in_several_currencies();
        rows.retain(|row| row.amount.is_some());
        for (sort_dir, expected) in [
            (
                SortDirection::Desc,
                ["eur-500", "czk-1600", "eur-50", "czk-100", "jpy-900"],
            ),
            (
                SortDirection::Asc,
                ["czk-100", "eur-50", "czk-1600", "eur-500", "jpy-900"],
            ),
        ] {
            let ids = ids_for(
                rows.clone(),
                CashActivitySearchRequest {
                    sort_by: CashActivitySortField::Amount,
                    sort_dir,
                    ..Default::default()
                },
                Some("CZK"),
            )
            .await;
            assert_eq!(ids, expected, "{sort_dir:?}");
        }
    }

    /// The assistant's search asks for no conversion.
    #[tokio::test]
    async fn search_compares_plain_amounts_without_a_base_currency() {
        let ids = ids_for(
            rows_in_several_currencies(),
            CashActivitySearchRequest {
                min_amount: Some(500.0),
                sort_by: CashActivitySortField::Amount,
                sort_dir: SortDirection::Asc,
                ..Default::default()
            },
            None,
        )
        .await;
        assert_eq!(ids, ["eur-500", "jpy-900", "czk-1600"]);
    }

    /// The filter and the converted amount on the row must agree, just under,
    /// at and just over the limit, for a looked-up and for a stored rate.
    #[tokio::test]
    async fn search_filters_by_the_converted_amount_of_the_row() {
        let mut stored = cash_row("stored", "WITHDRAWAL", 60, "EUR");
        stored.fx_rate = Some(Decimal::new(15, 1));
        // A negative amount counts by its size.
        let negative = cash_row("negative", "WITHDRAWAL", -60, "EUR");
        for (row, in_base) in [
            (stored, 90.0),
            (negative, 1440.0),
            (cash_row("looked-up", "WITHDRAWAL", 60, "EUR"), 1440.0),
        ] {
            let id = row.id.clone();
            let (service, _, _) =
                make_service_with_fx(vec![row.clone()], MockFx::with(&[("EUR", 24, 0)]));
            let item = service
                .search(
                    CashActivitySearchRequest {
                        limit: 50,
                        ..Default::default()
                    },
                    Some("USD"),
                    "UTC",
                )
                .await
                .unwrap()
                .items
                .remove(0);
            assert_eq!(item.net_amount_base.map(f64::abs), Some(in_base), "{id}");

            for (limit, over_min, under_max) in [
                (in_base - 0.01, true, false),
                (in_base, true, true),
                (in_base + 0.01, false, true),
            ] {
                for (min, max, kept) in [
                    (Some(limit), None, over_min),
                    (None, Some(limit), under_max),
                ] {
                    let ids = ids_for(
                        vec![row.clone()],
                        CashActivitySearchRequest {
                            min_amount: min,
                            max_amount: max,
                            ..Default::default()
                        },
                        Some("USD"),
                    )
                    .await;
                    assert_eq!(ids.len() == 1, kept, "{id}: {min:?} to {max:?}");
                }
            }
        }
    }

    /// A long history in a currency without a rate must not repeat the lookup
    /// for every row, and must not lose the rows that carry their own rate.
    #[tokio::test]
    async fn search_asks_once_for_a_currency_without_a_rate() {
        let mut rows: Vec<Activity> = (0..100)
            .map(|i| cash_row(&format!("jpy-{i}"), "WITHDRAWAL", 900, "JPY"))
            .collect();
        let mut stored = cash_row("stored", "WITHDRAWAL", 900, "JPY");
        stored.fx_rate = Some(Decimal::new(1, 2));
        rows.push(stored);
        let fx = MockFx::none();
        let (service, _, _) = make_service_with_fx(rows, fx.clone());

        let response = service
            .search(
                CashActivitySearchRequest {
                    min_amount: Some(10.0),
                    sort_by: CashActivitySortField::Amount,
                    limit: 1,
                    offset: 1,
                    ..Default::default()
                },
                Some("USD"),
                "UTC",
            )
            .await
            .unwrap();

        // 900 JPY at the stored 0.01 is 9 USD, so that row is out.
        assert_eq!(response.total_count, 100);
        // One for the filter and the sort together, one for the row returned.
        assert_eq!(fx.lookups.load(std::sync::atomic::Ordering::Relaxed), 2);
    }

    /// Whichever row of the currency without a rate comes first.
    #[tokio::test]
    async fn search_compares_a_zero_amount_without_a_rate() {
        let rows = vec![
            cash_row("jpy-900", "WITHDRAWAL", 900, "JPY"),
            cash_row("jpy-0", "WITHDRAWAL", 0, "JPY"),
            cash_row("czk-100", "WITHDRAWAL", 100, "CZK"),
        ];
        let over_ten = CashActivitySearchRequest {
            min_amount: Some(10.0),
            sort_by: CashActivitySortField::Amount,
            sort_dir: SortDirection::Asc,
            ..Default::default()
        };
        let ids = ids_for(rows.clone(), over_ten, Some("CZK")).await;
        assert_eq!(ids, ["czk-100", "jpy-900"]);

        let by_amount = CashActivitySearchRequest {
            sort_by: CashActivitySortField::Amount,
            sort_dir: SortDirection::Asc,
            ..Default::default()
        };
        let ids = ids_for(rows, by_amount, Some("CZK")).await;
        assert_eq!(ids, ["jpy-0", "czk-100", "jpy-900"]);
    }

    /// The same rate as the row's converted amount.
    #[tokio::test]
    async fn search_filters_by_a_rate_stored_on_the_activity() {
        let mut row = cash_row("a", "WITHDRAWAL", 60, "EUR");
        // The account is USD: 90 USD at the stored rate, 1,440 at the lookup's.
        row.fx_rate = Some(Decimal::new(15, 1));
        let ids = ids_for(
            vec![row],
            CashActivitySearchRequest {
                max_amount: Some(100.0),
                ..Default::default()
            },
            Some("USD"),
        )
        .await;
        assert_eq!(ids, ["a"]);
    }

    #[tokio::test]
    async fn search_ignores_a_zero_stored_rate() {
        let mut row = cash_row("a", "WITHDRAWAL", 60, "EUR");
        row.fx_rate = Some(Decimal::ZERO);
        let (service, _, _) = make_service_with_fx(vec![row], MockFx::with(&[("EUR", 2, 0)]));

        let response = service
            .search(
                CashActivitySearchRequest {
                    limit: 50,
                    ..Default::default()
                },
                Some("USD"),
                "UTC",
            )
            .await
            .unwrap();

        assert_eq!(response.items[0].net_amount_base, Some(-120.0));
    }

    #[tokio::test]
    async fn search_withholds_a_converted_net_when_one_currency_contributes() {
        let (service, _, _) = make_service_with_fx(
            vec![
                cash_row("a", "WITHDRAWAL", 60, "EUR"),
                cash_row("b", "WITHDRAWAL", 40, "EUR"),
            ],
            MockFx::with(&[("EUR", 11, 1)]),
        );

        let net = search_net(&service, Some("USD")).await;

        assert_eq!(net.by_currency.len(), 1);
        assert!(net.converted.is_none());
    }

    #[tokio::test]
    async fn search_converts_a_mixed_set_at_each_row_own_date() {
        let (service, _, _) = make_service_with_fx(
            vec![
                cash_row("a", "WITHDRAWAL", 60, "USD"),
                cash_row("b", "WITHDRAWAL", 40, "EUR"),
            ],
            // USD is the base, so it passes through untouched; EUR doubles.
            MockFx::with(&[("USD", 1, 0), ("EUR", 2, 0)]),
        );

        let net = search_net(&service, Some("USD")).await;

        assert_eq!(
            net.converted,
            Some(CurrencyNet {
                currency: "USD".to_string(),
                amount: -140.0,
            })
        );
        assert_eq!(net.by_currency.len(), 2);
    }

    /// The total would silently omit the unconvertible rows, so it is withheld
    /// rather than reported short.
    #[tokio::test]
    async fn search_withholds_a_converted_net_when_a_currency_has_no_rate() {
        let (service, _, _) = make_service_with_fx(
            vec![
                cash_row("a", "WITHDRAWAL", 60, "USD"),
                cash_row("b", "WITHDRAWAL", 40, "JPY"),
            ],
            MockFx::with(&[("USD", 1, 0)]),
        );

        let net = search_net(&service, Some("USD")).await;

        assert!(net.converted.is_none());
        assert_eq!(net.by_currency.len(), 2);
    }

    #[tokio::test]
    async fn search_omits_row_conversions_when_no_base_currency_is_asked_for() {
        let (service, _, _) = make_service_with_fx(
            vec![cash_row("a", "WITHDRAWAL", 60, "EUR")],
            MockFx::with(&[("EUR", 2, 0)]),
        );

        let response = service
            .search(
                CashActivitySearchRequest {
                    limit: 50,
                    ..Default::default()
                },
                None,
                "UTC",
            )
            .await
            .unwrap();

        assert_eq!(response.items[0].net_amount, -60.0);
        assert!(response.items[0].net_amount_base.is_none());
    }

    // Reuse the cash-read fixtures to check the monetary contract across both APIs.
    #[tokio::test]
    async fn spending_reads_label_the_currency_used_for_conversion() {
        let row = cash_row("a", "WITHDRAWAL", 60, "EUR");
        let date = row.activity_date.to_rfc3339();
        let (cash, assignments, _) =
            make_service_with_fx(vec![row], MockFx::with(&[("EUR", 2, 0)]));
        let analytics = crate::analytics::AnalyticsService::new(
            cash.activity_repo.clone(),
            cash.account_repo.clone(),
            assignments,
            cash.splits.clone(),
            cash.settings.clone(),
            cash.taxonomy_service.clone(),
            cash.events.clone(),
            cash.fx.clone(),
            cash.activity_events.clone(),
            cash.payees.clone(),
        );
        for (account_ids, expected_outflow) in [(None, 120.0), (Some(vec![]), 0.0)] {
            let report = analytics
                .monthly_report(
                    crate::analytics::ReportRequest {
                        start_date: date.clone(),
                        end_date: date.clone(),
                        account_ids,
                    },
                    "UTC",
                    "CAD",
                )
                .await
                .unwrap();
            assert_eq!(report.current.outflow, expected_outflow);
            let json = serde_json::to_value(report).unwrap();
            assert_eq!(json["baseCurrency"], "CAD");
        }
        let page = cash
            .search(
                CashActivitySearchRequest {
                    limit: 50,
                    ..Default::default()
                },
                Some("CAD"),
                "UTC",
            )
            .await
            .unwrap();
        assert_eq!(page.base_currency.as_deref(), Some("CAD"));
        assert_eq!(page.items[0].net_amount, -60.0);
        assert_eq!(page.items[0].net_amount_base, Some(-120.0));
    }

    fn dated_leg(
        id: &str,
        activity_type: &str,
        amount: i64,
        group: Option<&str>,
        account_id: &str,
        date: &str,
    ) -> Activity {
        Activity {
            account_id: account_id.to_string(),
            source_group_id: group.map(str::to_string),
            activity_date: DateTime::parse_from_rfc3339(date).unwrap().into(),
            ..cash_row(id, activity_type, amount, "USD")
        }
    }

    async fn assert_linked_transfer_behavior(
        current_type: &str,
        counterpart_type: &str,
        activity_type: &str,
        track_counterpart: bool,
        archive_counterpart: bool,
        expected_saved: f64,
        expected_withdrawal: f64,
    ) {
        let date = "2024-03-15T12:00:00Z";
        let rows = vec![
            dated_leg(
                "card",
                activity_type,
                1000,
                Some("balance-transfer"),
                "account-1",
                date,
            ),
            // Use a different month to ensure counterpart resolution is not window-scoped.
            dated_leg(
                "other",
                if activity_type == "TRANSFER_OUT" {
                    "TRANSFER_IN"
                } else {
                    "TRANSFER_OUT"
                },
                1000,
                Some("balance-transfer"),
                "other-account",
                "2024-02-28T12:00:00Z",
            ),
        ];
        let (mut cash, assignments, _) = make_service_with(rows);
        cash.account_repo = Arc::new(MockAccountRepo {
            accounts: vec![
                account(current_type),
                Account {
                    id: "other-account".to_string(),
                    is_archived: archive_counterpart,
                    ..account(counterpart_type)
                },
            ],
        });
        let mut enrolled = vec!["account-1".to_string()];
        if track_counterpart {
            enrolled.push("other-account".to_string());
        }
        cash.settings = Arc::new(SpendingSettingsService::new(Arc::new(MockSettingsRepo {
            account_ids: Some(enrolled),
            ..Default::default()
        })));
        let analytics = crate::analytics::AnalyticsService::new(
            cash.activity_repo.clone(),
            cash.account_repo.clone(),
            assignments.clone(),
            cash.splits.clone(),
            cash.settings.clone(),
            cash.taxonomy_service.clone(),
            cash.events.clone(),
            cash.fx.clone(),
            cash.activity_events.clone(),
            cash.payees.clone(),
        );
        let report = analytics
            .monthly_report(
                crate::analytics::ReportRequest {
                    start_date: "2024-03-01T00:00:00Z".to_string(),
                    end_date: "2024-03-31T23:59:59Z".to_string(),
                    account_ids: Some(vec!["account-1".to_string()]),
                },
                "UTC",
                "USD",
            )
            .await
            .unwrap();
        assert_eq!(
            report.current.saved, expected_saved,
            "saved: {current_type} {activity_type} {counterpart_type}"
        );
        assert_eq!(report.current.from_savings, expected_withdrawal);
        assert_eq!(report.current.income, 0.0);
        assert_eq!(report.current.outflow, 0.0);
        assert_eq!(report.current.net, expected_withdrawal - expected_saved);
        assert_eq!(
            report
                .savings_breakdown
                .iter()
                .map(|row| row.amount)
                .sum::<f64>(),
            expected_saved
        );
        assert!(report.spending_breakdown.is_empty());
        assert!(report.income_breakdown.is_empty());

        let listed = cash
            .list(CashActivityFilter {
                account_ids: Some(vec!["account-1".to_string()]),
                ..Default::default()
            })
            .await
            .unwrap();
        let searched = cash
            .search(
                CashActivitySearchRequest {
                    account_ids: Some(vec!["account-1".to_string()]),
                    limit: 50,
                    ..Default::default()
                },
                None,
                "UTC",
            )
            .await
            .unwrap();
        let fetched = cash
            .get_by_activity_ids(&["card".to_string(), "other".to_string()])
            .await
            .unwrap();
        let expected_bucket = if expected_saved > 0.0 {
            CashFlowBucket::Saving
        } else {
            CashFlowBucket::Neutral
        };
        for rows in [&listed, &searched.items, &fetched] {
            let row = rows.iter().find(|row| row.activity.id == "card").unwrap();
            assert_eq!(row.cash_flow_bucket, expected_bucket);
            assert_eq!(row.visible_spending_amount, 0.0);
            assert_eq!(
                row.net_amount,
                if activity_type == "TRANSFER_OUT" {
                    -1000.0
                } else {
                    1000.0
                }
            );
        }
        if !track_counterpart {
            assert_eq!(fetched.len(), 1, "counterpart must stay outside Spending");
        }
        let category = cash
            .assign_category("card", SAVINGS_TAXONOMY, "retirement")
            .await;
        if expected_bucket == CashFlowBucket::Neutral {
            assert!(category
                .unwrap_err()
                .to_string()
                .contains("Neutral activities cannot be categorized"));
            assert!(cash
                .validate_splits("card", &[])
                .await
                .unwrap_err()
                .to_string()
                .contains("Neutral activities cannot be split"));
            assert!(assignments.assignments.lock().unwrap().is_empty());
        } else {
            assert!(category.is_ok());
        }
    }

    #[tokio::test]
    async fn monthly_report_ignores_voids_in_both_windows_and_card_counterparts() {
        let march = "2024-03-15T12:00:00Z";
        let feb = "2024-02-20T12:00:00Z";
        let charge = dated_leg("charge", "WITHDRAWAL", 25, None, "account-1", march);
        let mut duplicate = dated_leg("duplicate", "WITHDRAWAL", 25, None, "account-1", march);
        duplicate.status = ActivityStatus::Void;
        let mut prior = dated_leg("prior", "WITHDRAWAL", 50, None, "account-1", feb);
        prior.status = ActivityStatus::Void;
        let out = dated_leg("out", "TRANSFER_OUT", 40, Some("pair"), "account-1", march);
        // Outside Spending, this leg is only loaded by the liability group lookup.
        let mut other = dated_leg("in", "TRANSFER_IN", 40, Some("pair"), "other-card", feb);
        other.status = ActivityStatus::Void;

        let (mut cash, assignments, _) =
            make_service_with(vec![charge, duplicate, prior, out, other]);
        cash.account_repo = Arc::new(MockAccountRepo {
            accounts: vec![
                account(account_types::CREDIT_CARD),
                Account {
                    id: "other-card".to_string(),
                    ..account(account_types::CREDIT_CARD)
                },
            ],
        });
        let analytics = crate::analytics::AnalyticsService::new(
            cash.activity_repo.clone(),
            cash.account_repo.clone(),
            assignments,
            cash.splits.clone(),
            cash.settings.clone(),
            cash.taxonomy_service.clone(),
            cash.events.clone(),
            cash.fx.clone(),
            cash.activity_events.clone(),
            cash.payees.clone(),
        );
        let report = analytics
            .monthly_report(
                crate::analytics::ReportRequest {
                    start_date: "2024-03-01T00:00:00Z".to_string(),
                    end_date: "2024-03-31T23:59:59Z".to_string(),
                    account_ids: None,
                },
                "UTC",
                "USD",
            )
            .await
            .unwrap();

        assert_eq!(report.current.outflow, 25.0);
        assert_eq!(report.current.saved, 40.0);
        assert_eq!(report.current.net, -65.0);
        assert_eq!(report.current.count, 2);
        assert_eq!(report.prior.count, 0);
        assert_eq!(report.by_day.len(), 1);
        assert_eq!(report.by_day[0].outflow, 25.0);
        assert_eq!(report.spending_breakdown.len(), 1);
        assert_eq!(report.spending_breakdown[0].amount, 25.0);
        assert_eq!(report.spending_breakdown[0].count, 1);
    }

    /// No budget set up: Insight and Budgets fall back to the default group.
    struct EmptyBudgetRepo;

    #[async_trait]
    impl crate::budget::BudgetRepositoryTrait for EmptyBudgetRepo {
        async fn apply_reviewed(
            &self,
            _: crate::budget::model::BudgetSnapshotState,
            _: crate::budget::model::BudgetOperation,
        ) -> Result<()> {
            unimplemented!()
        }
        async fn list_groups(&self) -> Result<Vec<BudgetGroup>> {
            Ok(Vec::new())
        }
        async fn create_group(&self, _: NewBudgetGroup) -> Result<BudgetGroup> {
            unimplemented!()
        }
        async fn update_group(&self, _: &str, _: UpdateBudgetGroup) -> Result<BudgetGroup> {
            unimplemented!()
        }
        async fn delete_group(&self, _: &str) -> Result<()> {
            unimplemented!()
        }
        async fn delete_group_and_reassign(&self, _: &str, _: &str) -> Result<()> {
            unimplemented!()
        }
        async fn upsert_system_groups(&self, _: Vec<NewBudgetGroup>) -> Result<Vec<BudgetGroup>> {
            unimplemented!()
        }
        async fn reset_groups(&self) -> Result<()> {
            unimplemented!()
        }
        async fn list_group_assignments(&self) -> Result<Vec<BudgetGroupAssignment>> {
            Ok(Vec::new())
        }
        async fn upsert_group_assignment(
            &self,
            _: NewBudgetGroupAssignment,
        ) -> Result<BudgetGroupAssignment> {
            unimplemented!()
        }
        async fn upsert_group_assignments(
            &self,
            _: Vec<NewBudgetGroupAssignment>,
        ) -> Result<Vec<BudgetGroupAssignment>> {
            unimplemented!()
        }
        async fn upsert_system_group_assignments(
            &self,
            _: Vec<NewBudgetGroupAssignment>,
        ) -> Result<Vec<BudgetGroupAssignment>> {
            unimplemented!()
        }
        async fn list_targets(&self) -> Result<Vec<BudgetTarget>> {
            Ok(Vec::new())
        }
        async fn upsert_target(&self, _: NewBudgetTarget) -> Result<BudgetTarget> {
            unimplemented!()
        }
        async fn delete_target(&self, _: &str) -> Result<()> {
            unimplemented!()
        }
        async fn list_rollover_settings(&self) -> Result<Vec<BudgetRolloverSetting>> {
            Ok(Vec::new())
        }
        async fn upsert_rollover_setting(
            &self,
            _: NewBudgetRolloverSetting,
        ) -> Result<BudgetRolloverSetting> {
            unimplemented!()
        }
        async fn delete_rollover_setting(&self, _: &str) -> Result<()> {
            unimplemented!()
        }
        async fn disable_category_rollovers(
            &self,
            _: &str,
            _: &[String],
        ) -> Result<Vec<BudgetRolloverSetting>> {
            unimplemented!()
        }
        async fn copy_period_targets(
            &self,
            _: &str,
            _: &str,
            _: bool,
        ) -> Result<Vec<BudgetTarget>> {
            unimplemented!()
        }
    }

    #[tokio::test]
    async fn card_rewards_refunds_and_manual_savings_agree_across_reports_and_budget() {
        let day = "2024-03-15T12:00:00Z";
        let row = |id, kind, amount| dated_leg(id, kind, amount, None, "account-1", day);
        let mut reward = row("reward", "CREDIT", 25);
        reward.subtype = Some("BONUS".into());
        let mut refund = row("refund", "CREDIT", 10);
        refund.subtype = Some("REFUND".into());
        let savings = |id, kind, amount| Activity {
            metadata: Some(serde_json::json!({"manual_saving": true, "flow":{"is_external":true}})),
            ..dated_leg(id, kind, amount, None, "bank", day)
        };
        let (mut cash, assignments, _) = make_service_full(
            vec![
                row("purchase", "WITHDRAWAL", 100),
                refund,
                reward,
                row("payment", "TRANSFER_IN", 65),
                savings("withdrawal", "WITHDRAWAL", 40),
                savings("transfer", "TRANSFER_OUT", 60),
            ],
            MockFx::none(),
            Vec::new(),
            vec![
                spending_category("food", None),
                Category {
                    taxonomy_id: SAVINGS_TAXONOMY.into(),
                    ..spending_category("cat_savings", None)
                },
                Category {
                    taxonomy_id: SAVINGS_TAXONOMY.into(),
                    ..spending_category("emergency", Some("cat_savings"))
                },
                Category {
                    taxonomy_id: INCOME_TAXONOMY.into(),
                    ..spending_category("rewards", None)
                },
            ],
        );
        cash.account_repo = Arc::new(MockAccountRepo {
            accounts: vec![
                account(account_types::CREDIT_CARD),
                Account {
                    id: "bank".into(),
                    ..account(account_types::CASH)
                },
            ],
        });
        cash.settings = Arc::new(SpendingSettingsService::new(Arc::new(MockSettingsRepo {
            account_ids: Some(vec!["account-1".into(), "bank".into()]),
            ..Default::default()
        })));
        for (id, amount) in [("withdrawal", 40), ("transfer", 60)] {
            cash.assign_category(id, SAVINGS_TAXONOMY, "emergency")
                .await
                .unwrap();
            assert!(cash
                .assign_category(id, SPENDING_TAXONOMY, "food")
                .await
                .is_err());
            cash.validate_splits(id, &[split("emergency", amount, SAVINGS_TAXONOMY)])
                .await
                .unwrap();
            assert!(cash
                .validate_splits(id, &[split("food", amount, SPENDING_TAXONOMY)])
                .await
                .is_err());
        }
        let saved = cash
            .search(
                CashActivitySearchRequest {
                    cash_flow_buckets: Some(vec![CashFlowBucket::Saving]),
                    limit: 50,
                    ..Default::default()
                },
                None,
                "UTC",
            )
            .await
            .unwrap();
        assert_eq!(saved.items.len(), 2);
        assert_eq!(
            saved.items.iter().map(|row| row.net_amount).sum::<f64>(),
            -100.0
        );
        assert!(saved
            .items
            .iter()
            .all(|row| row.visible_spending_amount == 0.0));
        for id in ["purchase", "refund"] {
            cash.assign_category(id, SPENDING_TAXONOMY, "food")
                .await
                .unwrap();
        }
        assert!(cash
            .assign_category("reward", SPENDING_TAXONOMY, "food")
            .await
            .is_err());
        assert!(cash
            .assign_category("refund", INCOME_TAXONOMY, "rewards")
            .await
            .is_err());
        cash.assign_category("reward", INCOME_TAXONOMY, "rewards")
            .await
            .unwrap();
        assert!(cash
            .validate_splits("reward", &[split("food", 25, SPENDING_TAXONOMY)])
            .await
            .is_err());
        cash.validate_splits("reward", &[split("rewards", 25, INCOME_TAXONOMY)])
            .await
            .unwrap();

        let analytics = crate::analytics::AnalyticsService::new(
            cash.activity_repo.clone(),
            cash.account_repo.clone(),
            assignments.clone(),
            cash.splits.clone(),
            cash.settings.clone(),
            cash.taxonomy_service.clone(),
            cash.events.clone(),
            cash.fx.clone(),
            cash.activity_events.clone(),
            cash.payees.clone(),
        );
        let report = analytics
            .monthly_report(
                crate::analytics::ReportRequest {
                    start_date: "2024-03-01T00:00:00Z".to_string(),
                    end_date: "2024-03-31T23:59:59Z".to_string(),
                    account_ids: None,
                },
                "UTC",
                "USD",
            )
            .await
            .unwrap();

        assert_eq!(report.current.income, 25.0);
        assert_eq!(report.current.outflow, 90.0);
        assert_eq!(report.current.saved, 100.0);
        assert_eq!(report.current.net, -165.0);
        assert_eq!(report.savings_breakdown[0].amount, 100.0);
        assert_eq!(report.by_day[0].income, 25.0);
        assert_eq!(report.by_day[0].outflow, 90.0);
        assert_eq!(report.income_breakdown[0].category_id, "rewards");
        assert_eq!(report.income_breakdown[0].amount, 25.0);
        assert_eq!(report.spending_breakdown[0].category_id, "food");
        assert_eq!(report.spending_breakdown[0].amount, 90.0);

        let insight = crate::insight::InsightService::new(
            Arc::new(EmptyBudgetRepo),
            cash.activity_repo.clone(),
            cash.account_repo.clone(),
            assignments.clone(),
            cash.splits.clone(),
            cash.settings.clone(),
            cash.taxonomy_service.clone(),
            cash.fx.clone(),
            cash.payees.clone(),
        )
        .compute(
            crate::insight::SpendingInsightRequest {
                start_date: "2024-03-01T00:00:00Z".to_string(),
                end_date: "2024-03-31T23:59:59Z".to_string(),
                compare_start_date: None,
                compare_end_date: None,
                account_ids: None,
                payee_ids: None,
                compare: None,
            },
            "USD",
            "UTC",
        )
        .await
        .unwrap();
        assert_eq!(insight.headline.spent, 90.0);
        assert_eq!(insight.headline.income, 25.0);
        assert_eq!(insight.headline.saved, 100.0);

        let budget = crate::budget::BudgetService::new(
            Arc::new(EmptyBudgetRepo),
            cash.activity_repo.clone(),
            cash.account_repo.clone(),
            assignments,
            cash.splits.clone(),
            cash.settings.clone(),
            cash.taxonomy_service.clone(),
            cash.fx.clone(),
        )
        .get_readonly(Some("2024-03".to_string()), "USD", "UTC")
        .await
        .unwrap();
        assert_eq!(budget.computed.totals.spending_actual, 90.0);
        assert_eq!(budget.computed.totals.income_actual, 25.0);
        assert_eq!(budget.computed.totals.savings_actual, 100.0);
    }

    #[tokio::test]
    async fn insight_and_budget_ignore_voids_and_voided_card_transfers() {
        let march = "2024-03-15T12:00:00Z";
        let charge = dated_leg("charge", "WITHDRAWAL", 25, None, "account-1", march);
        let mut duplicate = dated_leg("duplicate", "WITHDRAWAL", 25, None, "account-1", march);
        duplicate.status = ActivityStatus::Void;
        // Voiding a linked transfer voids both legs; the other card is outside Spending.
        let mut out = dated_leg("out", "TRANSFER_OUT", 40, Some("pair"), "account-1", march);
        out.status = ActivityStatus::Void;
        let mut other = dated_leg("in", "TRANSFER_IN", 40, Some("pair"), "other-card", march);
        other.status = ActivityStatus::Void;

        let (mut cash, assignments, _) = make_service_full(
            vec![charge, duplicate, out, other],
            MockFx::none(),
            Vec::new(),
            vec![spending_category("food", None)],
        );
        cash.account_repo = Arc::new(MockAccountRepo {
            accounts: vec![
                account(account_types::CREDIT_CARD),
                Account {
                    id: "other-card".to_string(),
                    ..account(account_types::CREDIT_CARD)
                },
            ],
        });
        for id in ["charge", "duplicate"] {
            cash.assign_category(id, SPENDING_TAXONOMY, "food")
                .await
                .unwrap();
        }

        let insight = crate::insight::InsightService::new(
            Arc::new(EmptyBudgetRepo),
            cash.activity_repo.clone(),
            cash.account_repo.clone(),
            assignments.clone(),
            cash.splits.clone(),
            cash.settings.clone(),
            cash.taxonomy_service.clone(),
            cash.fx.clone(),
            cash.payees.clone(),
        )
        .compute(
            crate::insight::SpendingInsightRequest {
                start_date: "2024-03-01T00:00:00Z".to_string(),
                end_date: "2024-03-31T23:59:59Z".to_string(),
                compare_start_date: None,
                compare_end_date: None,
                account_ids: None,
                payee_ids: None,
                compare: None,
            },
            "USD",
            "UTC",
        )
        .await
        .unwrap();
        assert_eq!(insight.headline.spent, 25.0);
        assert_eq!(insight.headline.saved, 0.0);

        let budget = crate::budget::BudgetService::new(
            Arc::new(EmptyBudgetRepo),
            cash.activity_repo.clone(),
            cash.account_repo.clone(),
            assignments,
            cash.splits.clone(),
            cash.settings.clone(),
            cash.taxonomy_service.clone(),
            cash.fx.clone(),
        )
        .get_readonly(Some("2024-03".to_string()), "USD", "UTC")
        .await
        .unwrap();
        assert_eq!(budget.computed.totals.spending_actual, 25.0);
    }

    #[tokio::test]
    async fn liability_balance_transfer_across_spending_boundary_is_neutral() {
        for activity_type in ["TRANSFER_OUT", "TRANSFER_IN"] {
            for archived in [false, true] {
                assert_linked_transfer_behavior(
                    account_types::CREDIT_CARD,
                    account_types::CREDIT_CARD,
                    activity_type,
                    false,
                    archived,
                    0.0,
                    0.0,
                )
                .await;
            }
        }
    }

    #[tokio::test]
    async fn liability_balance_transfer_within_spending_is_neutral() {
        for activity_type in ["TRANSFER_OUT", "TRANSFER_IN"] {
            assert_linked_transfer_behavior(
                account_types::CREDIT_CARD,
                account_types::CREDIT_CARD,
                activity_type,
                true,
                false,
                0.0,
                0.0,
            )
            .await;
        }
    }

    #[tokio::test]
    async fn card_investment_transfer_preserves_saving_and_withdrawal() {
        for investment in [account_types::SECURITIES, account_types::CRYPTOCURRENCY] {
            assert_linked_transfer_behavior(
                account_types::CREDIT_CARD,
                investment,
                "TRANSFER_OUT",
                false,
                false,
                1000.0,
                0.0,
            )
            .await;
            assert_linked_transfer_behavior(
                account_types::CREDIT_CARD,
                investment,
                "TRANSFER_IN",
                false,
                false,
                0.0,
                1000.0,
            )
            .await;
        }
    }

    #[tokio::test]
    async fn cash_liability_repayment_keeps_existing_spending_boundary_behavior() {
        assert_linked_transfer_behavior(
            account_types::CASH,
            account_types::CREDIT_CARD,
            "TRANSFER_OUT",
            false,
            false,
            1000.0,
            0.0,
        )
        .await;
        assert_linked_transfer_behavior(
            account_types::CASH,
            account_types::CREDIT_CARD,
            "TRANSFER_OUT",
            true,
            false,
            0.0,
            0.0,
        )
        .await;
        assert_linked_transfer_behavior(
            account_types::CREDIT_CARD,
            account_types::CASH,
            "TRANSFER_IN",
            false,
            false,
            0.0,
            1000.0,
        )
        .await;
    }

    /// Money moved to an account outside spending and brought back: the
    /// outbound leg is saving, the inbound leg offsets it, and a transfer
    /// with both legs inside spending stays neutral — across windows too.
    #[tokio::test]
    async fn monthly_report_offsets_saving_with_money_brought_back() {
        let march = "2024-03-15T12:00:00Z";
        let rows = vec![
            dated_leg("salary", "DEPOSIT", 2000, None, "account-1", march),
            dated_leg("rent", "WITHDRAWAL", 1400, None, "account-1", march),
            // To savings this month, categorized, and its brokerage leg.
            dated_leg(
                "out-now",
                "TRANSFER_OUT",
                1000,
                Some("g-now"),
                "account-1",
                march,
            ),
            dated_leg(
                "out-now-b",
                "TRANSFER_IN",
                1000,
                Some("g-now"),
                "brokerage",
                march,
            ),
            // Brought back this month from money saved last month.
            dated_leg(
                "out-prior",
                "TRANSFER_OUT",
                700,
                Some("g-prior"),
                "account-1",
                "2024-02-20T12:00:00Z",
            ),
            dated_leg(
                "back",
                "TRANSFER_IN",
                400,
                Some("g-back"),
                "account-1",
                march,
            ),
            dated_leg(
                "back-b",
                "TRANSFER_OUT",
                400,
                Some("g-back"),
                "brokerage",
                march,
            ),
            // Both legs inside spending, split across the window boundary.
            dated_leg(
                "fx-out",
                "TRANSFER_OUT",
                300,
                Some("g-internal"),
                "account-1",
                "2024-02-29T23:00:00Z",
            ),
            dated_leg(
                "fx-in",
                "TRANSFER_IN",
                300,
                Some("g-internal"),
                "account-1",
                "2024-03-01T01:00:00Z",
            ),
        ];
        let (cash, assignments, _) = make_service_with_fx(rows, MockFx::none());
        assignments
            .assignments
            .lock()
            .unwrap()
            .push(ActivityTaxonomyAssignment {
                taxonomy_id: SAVINGS_TAXONOMY.to_string(),
                ..spending_assignment("out-now", "retirement")
            });
        let analytics = crate::analytics::AnalyticsService::new(
            cash.activity_repo.clone(),
            cash.account_repo.clone(),
            assignments,
            cash.splits.clone(),
            cash.settings.clone(),
            cash.taxonomy_service.clone(),
            cash.events.clone(),
            cash.fx.clone(),
            cash.activity_events.clone(),
            cash.payees.clone(),
        );

        let report = analytics
            .monthly_report(
                crate::analytics::ReportRequest {
                    start_date: "2024-03-01T00:00:00Z".to_string(),
                    end_date: "2024-03-31T23:59:59Z".to_string(),
                    account_ids: None,
                },
                "UTC",
                "USD",
            )
            .await
            .unwrap();

        let current = &report.current;
        assert_eq!(current.income, 2000.0);
        assert_eq!(current.outflow, 1400.0);
        assert_eq!(current.saved, 1000.0);
        assert_eq!(current.from_savings, 400.0);
        // Equals the change in cash: +2000 − 1400 − 1000 + 400 (+300 moved
        // within spending, which nets out with its other leg).
        assert_eq!(current.net, 0.0);
        assert_eq!(current.count, 4);
        // The breakdown stays gross: only money moved to savings is in it.
        let breakdown: f64 = report.savings_breakdown.iter().map(|row| row.amount).sum();
        assert_eq!(breakdown, current.saved);
        assert_eq!(report.savings_breakdown[0].category_id, "retirement");

        assert_eq!(report.prior.saved, 700.0);
        assert_eq!(report.prior.from_savings, 0.0);
        assert_eq!(report.prior.net, -700.0);
    }

    #[tokio::test]
    async fn money_brought_back_from_savings_stays_neutral_and_uncategorizable() {
        let mut transfer = activity("TRANSFER_IN");
        transfer.source_group_id = Some("group-1".to_string());
        let (service, assignment_repo, _) = make_service(transfer);

        let rows = service
            .get_by_activity_ids(&["activity-1".to_string()])
            .await
            .unwrap();
        assert_eq!(rows[0].cash_flow_bucket, CashFlowBucket::Neutral);

        let err = service
            .assign_category("activity-1", SAVINGS_TAXONOMY, "retirement")
            .await
            .unwrap_err();
        assert!(err
            .to_string()
            .contains("Neutral activities cannot be categorized"));
        assert!(assignment_repo.assignments.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn search_converts_each_row_into_the_base_currency() {
        let (service, _, _) = make_service_with_fx(
            vec![cash_row("a", "WITHDRAWAL", 60, "EUR")],
            MockFx::with(&[("EUR", 2, 0)]),
        );

        let response = service
            .search(
                CashActivitySearchRequest {
                    limit: 50,
                    ..Default::default()
                },
                Some("USD"),
                "UTC",
            )
            .await
            .unwrap();

        assert_eq!(response.items[0].net_amount, -60.0);
        assert_eq!(response.items[0].net_amount_base, Some(-120.0));
    }

    /// A currency whose rows cancel out is absent from the breakdown, so its
    /// per-date conversion residual must not leak into the headline either.
    #[tokio::test]
    async fn search_keeps_a_cancelled_currency_out_of_the_converted_total() {
        let (service, _, _) = make_service_with_fx(
            vec![
                cash_row("a", "TRANSFER_IN", 900, "CAD"),
                cash_row("b", "TRANSFER_OUT", 900, "CAD"),
                cash_row("c", "WITHDRAWAL", 60, "USD"),
                cash_row("d", "WITHDRAWAL", 40, "EUR"),
            ],
            MockFx::with(&[("CAD", 5, 1), ("USD", 1, 0), ("EUR", 2, 0)]),
        );

        let net = search_net(&service, Some("USD")).await;

        // CAD nets to zero and is not reported, so only USD and EUR count.
        assert_eq!(net.by_currency.len(), 2);
        assert_eq!(
            net.converted,
            Some(CurrencyNet {
                currency: "USD".to_string(),
                amount: -140.0,
            })
        );
    }

    /// A currency that cannot convert but contributes nothing must not block a
    /// headline the remaining currencies can support.
    #[tokio::test]
    async fn search_converts_despite_an_unrated_currency_that_cancels_out() {
        let (service, _, _) = make_service_with_fx(
            vec![
                cash_row("a", "TRANSFER_IN", 900, "JPY"),
                cash_row("b", "TRANSFER_OUT", 900, "JPY"),
                cash_row("c", "WITHDRAWAL", 60, "USD"),
                cash_row("d", "WITHDRAWAL", 40, "EUR"),
            ],
            MockFx::with(&[("USD", 1, 0), ("EUR", 2, 0)]),
        );

        let net = search_net(&service, Some("USD")).await;

        assert_eq!(
            net.converted,
            Some(CurrencyNet {
                currency: "USD".to_string(),
                amount: -140.0,
            })
        );
    }

    /// The client labels `net_amount_base` with this, rather than its own
    /// setting, so a cached response cannot be relabelled by a later change.
    #[tokio::test]
    async fn search_reports_the_currency_it_converted_into() {
        let (service, _, _) = make_service_with_fx(
            vec![cash_row("a", "WITHDRAWAL", 60, "EUR")],
            MockFx::with(&[("EUR", 2, 0)]),
        );

        let converted = service
            .search(
                CashActivitySearchRequest {
                    limit: 50,
                    ..Default::default()
                },
                Some("CAD"),
                "UTC",
            )
            .await
            .unwrap();
        assert_eq!(converted.base_currency.as_deref(), Some("CAD"));

        let unconverted = service
            .search(
                CashActivitySearchRequest {
                    limit: 50,
                    ..Default::default()
                },
                None,
                "UTC",
            )
            .await
            .unwrap();
        assert!(unconverted.base_currency.is_none());
    }

    /// The row is displayed under its local day and the holdings engine values
    /// it on that day, so the rate must be picked for the same one. Taking the
    /// UTC date instead priced anything either side of midnight a day out.
    #[tokio::test]
    async fn search_dates_the_rate_in_the_user_timezone() {
        // 02:00 UTC on Jun 7 is still Jun 6 in New York.
        let mut row = cash_row("a", "WITHDRAWAL", 60, "EUR");
        row.activity_date = DateTime::parse_from_rfc3339("2026-06-07T02:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let fx = Arc::new(DateCapturingFx::default());
        let (service, _, _) = make_service_with_fx(vec![row], fx.clone());

        service
            .search(
                CashActivitySearchRequest {
                    limit: 50,
                    ..Default::default()
                },
                Some("USD"),
                "America/New_York",
            )
            .await
            .unwrap();

        assert_eq!(
            *fx.dates.lock().unwrap().first().unwrap(),
            NaiveDate::from_ymd_opt(2026, 6, 6).unwrap()
        );
    }

    #[tokio::test]
    async fn search_nets_only_on_the_first_page() {
        let (service, _, _) = make_service_with(vec![
            cash_row("a", "WITHDRAWAL", 60, "USD"),
            cash_row("b", "WITHDRAWAL", 40, "USD"),
        ]);

        let later_page = service
            .search(
                CashActivitySearchRequest {
                    offset: 1,
                    limit: 50,
                    ..Default::default()
                },
                None,
                "UTC",
            )
            .await
            .unwrap();

        assert!(later_page.net.is_none());
    }

    #[tokio::test]
    async fn search_signs_each_row_so_the_rows_add_up_to_the_net() {
        let (service, _, _) = make_service_with(vec![
            cash_row("a", "DEPOSIT", 1000, "USD"),
            cash_row("b", "WITHDRAWAL", 400, "USD"),
            cash_row("c", "TRANSFER_OUT", 250, "USD"),
        ]);

        let response = service
            .search(
                CashActivitySearchRequest {
                    limit: 50,
                    ..Default::default()
                },
                None,
                "UTC",
            )
            .await
            .unwrap();

        let summed: f64 = response.items.iter().map(|i| i.net_amount).sum();
        let net = response.net.clone().unwrap().by_currency[0].amount;
        assert_eq!(summed, net);
        assert_eq!(summed, 350.0);
    }

    #[test]
    fn activity_date_filter_compares_instants_not_rfc3339_strings() {
        let activity_date = DateTime::parse_from_rfc3339("2024-01-01T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let same_start = parse_filter_datetime(Some("2024-01-01T00:00:00.000Z"))
            .unwrap()
            .unwrap();
        let same_end = parse_filter_datetime(Some("2024-01-01T00:00:00.000Z"))
            .unwrap()
            .unwrap();
        let after_end = DateTime::parse_from_rfc3339("2024-01-01T00:00:01Z")
            .unwrap()
            .with_timezone(&Utc);

        assert!(activity_date_in_range(
            &activity_date,
            Some(&same_start),
            Some(&same_end)
        ));
        assert!(!activity_date_in_range(&after_end, None, Some(&same_end)));
    }

    #[tokio::test]
    async fn cash_credits_without_reporting_subtypes_remain_visible() {
        for subtype in [
            None,
            Some(""),
            Some(" "),
            Some("ADJUSTMENT"),
            Some("refund"),
        ] {
            let mut credit = activity("CREDIT");
            credit.subtype = subtype.map(str::to_string);
            credit.metadata = Some(serde_json::json!({"flow": {"is_external": false}}));
            let (service, _, _) = make_service(credit.clone());

            let listed = service.list(CashActivityFilter::default()).await.unwrap();
            assert_eq!(listed.len(), 1, "subtype {subtype:?}");
            let searched = service
                .search(
                    CashActivitySearchRequest {
                        activity_types: Some(vec!["CREDIT".to_string()]),
                        include_cash_balances: true,
                        limit: 50,
                        ..Default::default()
                    },
                    None,
                    "UTC",
                )
                .await
                .unwrap();
            assert_eq!(searched.total_count, 1);
            assert_eq!(searched.items[0].cash_balance.as_deref(), Some("100"));
            assert_eq!(searched.net.unwrap().by_currency[0].amount, 100.0);
            let explicit = service
                .get_by_activity_ids(std::slice::from_ref(&credit.id))
                .await
                .unwrap();
            assert_eq!(explicit.len(), 1);
            for row in listed.iter().chain(&searched.items).chain(&explicit) {
                assert_eq!(row.cash_flow_bucket, CashFlowBucket::Neutral);
                assert_eq!(row.net_amount, 100.0);
                assert_eq!(row.visible_spending_amount, 0.0);
                assert_eq!(row.activity.subtype, credit.subtype);
                assert_eq!(row.activity.metadata, credit.metadata);
            }
        }
    }

    #[tokio::test]
    async fn neutral_cash_credits_follow_neutral_status_filters() {
        let mut credit = activity("CREDIT");
        credit.needs_review = true;
        let (service, _, _) = make_service(credit);
        for (status, expected_count) in [
            (CashActivityStatusFilter::All, 1),
            (CashActivityStatusFilter::Categorized, 1),
            (CashActivityStatusFilter::Uncategorized, 0),
            (CashActivityStatusFilter::NeedsReview, 1),
        ] {
            let response = service
                .search(
                    CashActivitySearchRequest {
                        status,
                        ..Default::default()
                    },
                    None,
                    "UTC",
                )
                .await
                .unwrap();
            assert_eq!(response.total_count, expected_count);
        }
    }

    /// Each row's bucket check needs every activity on the Spending accounts.
    /// A batch reads that history at most once, not once per row (#2509),
    /// still checks every row against it, and skips the read when no row
    /// reaches the bucket check.
    #[tokio::test]
    async fn bulk_assignment_reads_the_spending_history_once_per_batch() {
        let activity_repo = Arc::new(MockActivityRepo {
            activities: vec![
                cash_row("a", "WITHDRAWAL", 10, "USD"),
                cash_row("b", "WITHDRAWAL", 20, "USD"),
                cash_row("c", "WITHDRAWAL", 30, "USD"),
                cash_row("neutral", "CREDIT", 40, "USD"),
            ],
            account_loads: AtomicUsize::new(0),
        });
        let (service, assignments, _) = make_service_from_repo(
            activity_repo.clone(),
            MockFx::none(),
            Vec::new(),
            Vec::new(),
        );
        let batch = |ids: &[&str]| -> Vec<BulkCategoryAssignment> {
            ids.iter()
                .map(|id| BulkCategoryAssignment {
                    activity_id: id.to_string(),
                    taxonomy_id: SPENDING_TAXONOMY.to_string(),
                    category_id: "groceries".to_string(),
                    expected_splits: None,
                })
                .collect()
        };

        assert!(service
            .bulk_assign_categories(&[])
            .await
            .unwrap()
            .is_empty());
        let mut wrong_taxonomy = batch(&["a", "b"]);
        wrong_taxonomy[0].taxonomy_id = "not_a_taxonomy".to_string();
        let error = service
            .bulk_assign_categories(&wrong_taxonomy)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("not assignable"));
        assert_eq!(activity_repo.account_loads.load(Ordering::SeqCst), 0);

        let error = service
            .bulk_assign_categories(&batch(&["a", "neutral", "b"]))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("cannot be categorized"));
        assert!(assignments.assignments.lock().unwrap().is_empty());
        assert_eq!(activity_repo.account_loads.load(Ordering::SeqCst), 1);

        let written = service
            .bulk_assign_categories(&batch(&["a", "b", "c"]))
            .await
            .unwrap();
        assert_eq!(written.len(), 3);
        assert_eq!(activity_repo.account_loads.load(Ordering::SeqCst), 2);
    }

    /// An activity id the client got wrong is a "not found" the client can act
    /// on, not a server fault. Reads that fail for other reasons stay faults.
    /// The message leaves the id out: MCP tool errors go to the audit log.
    #[tokio::test]
    async fn unknown_activity_is_not_found_and_other_read_errors_are_not() {
        let (service, assignments, _) = make_service(activity("WITHDRAWAL"));
        let assert_not_found = |error: anyhow::Error| {
            assert!(
                matches!(
                    error.downcast_ref::<SpendingError>(),
                    Some(SpendingError::ActivityNotFound)
                ),
                "expected ActivityNotFound, got {error}"
            );
            assert!(!error.to_string().contains("missing"), "{error}");
        };

        let error = service
            .assign_category("missing", SPENDING_TAXONOMY, "groceries")
            .await
            .unwrap_err();
        assert_not_found(error);
        let error = service
            .unassign_category("missing", SPENDING_TAXONOMY)
            .await
            .unwrap_err();
        assert_not_found(error);
        let error = service.list_splits("missing").await.unwrap_err();
        assert_not_found(error);
        let error = service
            .bulk_assign_categories(&[
                BulkCategoryAssignment {
                    activity_id: "activity-1".to_string(),
                    taxonomy_id: SPENDING_TAXONOMY.to_string(),
                    category_id: "groceries".to_string(),
                    expected_splits: None,
                },
                BulkCategoryAssignment {
                    activity_id: "missing".to_string(),
                    taxonomy_id: SPENDING_TAXONOMY.to_string(),
                    category_id: "groceries".to_string(),
                    expected_splits: None,
                },
            ])
            .await
            .unwrap_err();
        assert_not_found(error);
        assert!(assignments.assignments.lock().unwrap().is_empty());

        let error = service
            .assign_category(UNREADABLE_ACTIVITY, SPENDING_TAXONOMY, "groceries")
            .await
            .unwrap_err();
        assert!(error.downcast_ref::<SpendingError>().is_none());
        assert!(error.to_string().contains("disk I/O error"));
    }

    #[tokio::test]
    async fn neutral_cash_credits_allow_cleanup_but_reject_new_allocations() {
        let (service, assignments, splits) = make_service(activity("CREDIT"));
        let error = service
            .assign_category("activity-1", SPENDING_TAXONOMY, "groceries")
            .await
            .unwrap_err();
        assert!(error.to_string().contains("cannot be categorized"));
        let error = service
            .replace_splits(
                "activity-1",
                vec![split("groceries", 100, SPENDING_TAXONOMY)],
            )
            .await
            .unwrap_err();
        assert!(error.to_string().contains("cannot be split"));
        assert!(splits.replaced.lock().unwrap().is_empty());

        service
            .unassign_category("activity-1", SPENDING_TAXONOMY)
            .await
            .unwrap();
        assert_eq!(assignments.cleared.lock().unwrap().len(), 1);
        service.clear_splits("activity-1").await.unwrap();
        assert_eq!(splits.cleared.lock().unwrap().as_slice(), &["activity-1"]);
        service.set_event("activity-1", None).await.unwrap();
    }

    #[test]
    fn cash_credit_visibility_respects_type_overrides_and_account_scope() {
        let mut overridden = activity("DEPOSIT");
        overridden.activity_type_override = Some("CREDIT".to_string());
        assert!(is_visible_cash_activity(&overridden, account_types::CASH));
        assert!(!is_visible_cash_activity(
            &overridden,
            account_types::SECURITIES
        ));

        overridden.activity_type = "CREDIT".to_string();
        overridden.activity_type_override = Some("BUY".to_string());
        assert!(!is_visible_cash_activity(&overridden, account_types::CASH));
    }

    #[test]
    fn credit_card_payment_is_visible_as_neutral_cash_activity() {
        let mut linked_payment = activity("TRANSFER_IN");
        linked_payment.source_group_id = Some("payment-group".to_string());

        assert!(is_visible_cash_activity(
            &linked_payment,
            account_types::CREDIT_CARD
        ));
        assert!(is_visible_cash_activity(
            &activity("TRANSFER_IN"),
            account_types::CREDIT_CARD
        ));
        assert!(!is_visible_cash_activity(
            &activity("DEPOSIT"),
            account_types::CREDIT_CARD
        ));
    }

    #[test]
    fn credit_card_transfer_out_is_visible_as_neutral_cash_activity() {
        // A balance transfer or cash advance moves the card balance, so the
        // ledger shows it whether or not its other leg is linked (#1227).
        let mut linked = activity("TRANSFER_OUT");
        linked.source_group_id = Some("pair-card".to_string());

        assert!(is_visible_cash_activity(
            &linked,
            account_types::CREDIT_CARD
        ));
        assert!(is_visible_cash_activity(
            &activity("TRANSFER_OUT"),
            account_types::CREDIT_CARD
        ));
        assert!(!is_visible_cash_activity(
            &linked,
            account_types::SECURITIES
        ));
    }

    #[tokio::test]
    async fn replace_splits_accepts_exact_total_and_clears_single_assignment() {
        let (service, assignment_repo, split_repo) = make_service(activity("WITHDRAWAL"));

        let splits = service
            .replace_splits(
                "activity-1",
                vec![
                    split("groceries", 80, SPENDING_TAXONOMY),
                    split("household", 20, SPENDING_TAXONOMY),
                ],
            )
            .await
            .unwrap();

        assert_eq!(splits.len(), 2);
        assert!(assignment_repo.cleared.lock().unwrap().is_empty());
        assert_eq!(
            split_repo.assignment_clears.lock().unwrap().as_slice(),
            &[("activity-1".to_string(), SPENDING_TAXONOMY.to_string())]
        );
        assert_eq!(split_repo.replaced.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn replace_splits_rejects_over_total_without_writing() {
        let (service, assignment_repo, split_repo) = make_service(activity("WITHDRAWAL"));

        let err = service
            .replace_splits(
                "activity-1",
                vec![
                    split("groceries", 80, SPENDING_TAXONOMY),
                    split("household", 25, SPENDING_TAXONOMY),
                ],
            )
            .await
            .unwrap_err();

        assert!(err.to_string().contains("must equal"));
        assert!(assignment_repo.cleared.lock().unwrap().is_empty());
        assert!(split_repo.replaced.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn replace_splits_rejects_wrong_taxonomy_without_writing() {
        let (service, assignment_repo, split_repo) = make_service(activity("WITHDRAWAL"));

        let err = service
            .replace_splits("activity-1", vec![split("salary", 100, INCOME_TAXONOMY)])
            .await
            .unwrap_err();

        assert!(err.to_string().contains("taxonomy must match"));
        assert!(assignment_repo.cleared.lock().unwrap().is_empty());
        assert!(split_repo.replaced.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn replace_splits_rejects_wrong_category_taxonomy_without_writing() {
        let (service, assignment_repo, split_repo) = make_service(activity("WITHDRAWAL"));
        *split_repo.categories_valid.lock().unwrap() = false;

        let err = service
            .replace_splits("activity-1", vec![split("salary", 100, SPENDING_TAXONOMY)])
            .await
            .unwrap_err();

        assert!(err.to_string().contains("categories must belong"));
        assert!(assignment_repo.cleared.lock().unwrap().is_empty());
        assert!(split_repo.replaced.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn replace_splits_rejects_neutral_transfer_without_writing() {
        let mut transfer = activity("TRANSFER_IN");
        transfer.source_group_id = Some("group-1".to_string());
        let (service, assignment_repo, split_repo) = make_service(transfer);

        let err = service
            .replace_splits(
                "activity-1",
                vec![split("groceries", 100, SPENDING_TAXONOMY)],
            )
            .await
            .unwrap_err();

        assert!(err
            .to_string()
            .contains("Neutral activities cannot be split"));
        assert!(assignment_repo.cleared.lock().unwrap().is_empty());
        assert!(split_repo.replaced.lock().unwrap().is_empty());
    }
}
