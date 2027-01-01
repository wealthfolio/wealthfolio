use super::activities_constants::{ACTIVITY_TYPE_TRANSFER_IN, ACTIVITY_TYPE_TRANSFER_OUT};
use super::activities_model::*;
use super::cash_balances::CashLedgerActivity;
use crate::limits::ContributionActivity;
use crate::Result;
use async_trait::async_trait;
use chrono::{DateTime, NaiveDate, Utc};
use std::collections::{HashMap, HashSet};

/// Trait defining the contract for Activity repository operations.
#[async_trait]
pub trait ActivityRepositoryTrait: Send + Sync {
    fn has_spending_splits(&self, _activity_id: &str) -> Result<bool> {
        Err(crate::activities::ActivityError::InvalidData("Split review unavailable".into()).into())
    }
    fn preview_split_effect(&self, _update: &ActivityUpdate) -> Result<ActivitySplitEffect> {
        Err(crate::activities::ActivityError::InvalidData("Split review unavailable".into()).into())
    }
    /// Review an unlink-only counterpart without projecting a financial edit.
    fn preview_unchanged_split_effect(&self, _activity_id: &str) -> Result<ActivitySplitEffect> {
        Err(crate::activities::ActivityError::InvalidData("Split review unavailable".into()).into())
    }
    fn get_activity(&self, activity_id: &str) -> Result<Activity>;
    fn get_activities(&self) -> Result<Vec<Activity>>;
    fn get_activities_by_ids(&self, activity_ids: &[String]) -> Result<Vec<Activity>> {
        if activity_ids.is_empty() {
            return Ok(Vec::new());
        }

        let requested: HashSet<&str> = activity_ids.iter().map(String::as_str).collect();
        let mut activities = self.get_activities()?;
        activities.retain(|activity| requested.contains(activity.id.as_str()));
        Ok(activities)
    }
    /// Reads an opaque persisted group ID verbatim; whitespace is not canonicalized.
    fn get_activities_by_source_group_id(&self, source_group_id: &str) -> Result<Vec<Activity>> {
        let group_id = source_group_id;
        if group_id.trim().is_empty() {
            return Ok(Vec::new());
        }

        let mut activities = self.get_activities()?;
        activities.retain(|activity| activity.source_group_id.as_deref() == Some(group_id));
        Ok(activities)
    }
    fn get_activities_by_account_id(&self, account_id: &str) -> Result<Vec<Activity>>;
    /// Activities of the accounts, archived accounts included (the kernel
    /// pairs transfers against archived counterparties).
    fn get_activities_by_account_ids_including_archived(
        &self,
        account_ids: &[String],
    ) -> Result<Vec<Activity>> {
        let requested: HashSet<&str> = account_ids.iter().map(String::as_str).collect();
        let mut activities = self.get_activities_including_archived_accounts()?;
        activities.retain(|activity| requested.contains(activity.account_id.as_str()));
        Ok(activities)
    }
    /// Returns true if the account has at least one persisted activity row,
    /// archived accounts included (without loading the account's full history).
    fn has_activities_for_account(&self, account_id: &str) -> Result<bool> {
        Ok(!self
            .get_activities_by_account_ids_including_archived(&[account_id.to_string()])?
            .is_empty())
    }
    /// Returns only staged `DRAFT` review rows for `account_id`, archived
    /// accounts included, so incremental sync avoids scanning full history.
    fn get_staged_relink_drafts_by_account_id(&self, account_id: &str) -> Result<Vec<Activity>> {
        let mut rows =
            self.get_activities_by_account_ids_including_archived(&[account_id.to_string()])?;
        rows.retain(|activity| activity.status == ActivityStatus::Draft && activity.needs_review);
        Ok(rows)
    }
    /// Every activity of the transfer groups, archived accounts included.
    fn get_activities_by_source_group_ids(&self, group_ids: &[String]) -> Result<Vec<Activity>> {
        let wanted: HashSet<&str> = group_ids.iter().map(String::as_str).collect();
        if wanted.is_empty() {
            return Ok(Vec::new());
        }
        let mut activities = self.get_activities_including_archived_accounts()?;
        activities.retain(|activity| {
            activity
                .source_group_id
                .as_deref()
                .is_some_and(|g| wanted.contains(g))
        });
        Ok(activities)
    }
    fn get_activities_by_account_ids(&self, account_ids: &[String]) -> Result<Vec<Activity>>;
    /// The ledger's fields of the activities `get_activities_by_account_ids`
    /// returns. Storage reads only those columns; the default converts whole
    /// activities.
    fn get_cash_ledger_activities(
        &self,
        account_ids: &[String],
    ) -> Result<Vec<CashLedgerActivity>> {
        Ok(self
            .get_activities_by_account_ids(account_ids)?
            .iter()
            .map(CashLedgerActivity::from)
            .collect())
    }
    fn get_activities_by_account_ids_in_date_range(
        &self,
        account_ids: &[String],
        start_utc: DateTime<Utc>,
        end_utc: DateTime<Utc>,
    ) -> Result<Vec<Activity>> {
        let requested_accounts: HashSet<&str> = account_ids.iter().map(String::as_str).collect();
        let mut activities = self.get_activities()?;
        activities.retain(|activity| {
            requested_accounts.contains(activity.account_id.as_str())
                && activity.activity_date >= start_utc
                && activity.activity_date <= end_utc
        });
        Ok(activities)
    }
    fn get_transfer_activities_touching_account_ids_in_date_range(
        &self,
        account_ids: &[String],
        start_utc: Option<DateTime<Utc>>,
        end_exclusive_utc: Option<DateTime<Utc>>,
    ) -> Result<Vec<Activity>> {
        if account_ids.is_empty() {
            return Ok(Vec::new());
        }

        let requested_accounts: HashSet<&str> = account_ids.iter().map(String::as_str).collect();
        let mut scoped_transfers = self.get_activities()?;
        scoped_transfers.retain(|activity| {
            requested_accounts.contains(activity.account_id.as_str())
                && activity.is_posted()
                && matches!(
                    activity.effective_type(),
                    ACTIVITY_TYPE_TRANSFER_IN | ACTIVITY_TYPE_TRANSFER_OUT
                )
                && start_utc
                    .map(|start| activity.activity_date >= start)
                    .unwrap_or(true)
                && end_exclusive_utc
                    .map(|end| activity.activity_date < end)
                    .unwrap_or(true)
        });

        let group_ids: HashSet<String> = scoped_transfers
            .iter()
            .filter_map(|activity| activity.source_group_id.clone())
            .collect();
        let mut by_id: HashMap<String, Activity> = scoped_transfers
            .into_iter()
            .map(|activity| (activity.id.clone(), activity))
            .collect();

        if !group_ids.is_empty() {
            for activity in self.get_activities()? {
                if !activity.is_posted()
                    || !matches!(
                        activity.effective_type(),
                        ACTIVITY_TYPE_TRANSFER_IN | ACTIVITY_TYPE_TRANSFER_OUT
                    )
                {
                    continue;
                }
                if activity
                    .source_group_id
                    .as_ref()
                    .is_some_and(|group_id| group_ids.contains(group_id))
                {
                    by_id.entry(activity.id.clone()).or_insert(activity);
                }
            }
        }

        let mut activities: Vec<Activity> = by_id.into_values().collect();
        activities.sort_by_key(|activity| activity.activity_date);
        Ok(activities)
    }
    fn get_trading_activities(&self) -> Result<Vec<Activity>>;
    fn get_income_activities(&self) -> Result<Vec<Activity>>;
    /// Fetches contribution-eligible activities (DEPOSIT, TRANSFER_IN, TRANSFER_OUT, CREDIT)
    /// for the given accounts within the date range. Filtering logic applied in service layer.
    fn get_contribution_activities(
        &self,
        account_ids: &[String],
        start_utc: DateTime<Utc>,
        end_exclusive_utc: DateTime<Utc>,
    ) -> Result<Vec<ContributionActivity>>;
    #[allow(clippy::too_many_arguments)]
    fn search_activities(
        &self,
        page: i64,
        page_size: i64,
        account_id_filter: Option<Vec<String>>,
        activity_type_filter: Option<Vec<String>>,
        asset_id_keyword: Option<String>,
        sort: Option<Sort>,
        needs_review_filter: Option<bool>,
        date_from: Option<NaiveDate>,
        date_to: Option<NaiveDate>,
        instrument_type_filter: Option<Vec<String>>,
        activity_id_filter: Option<Vec<String>>,
        asset_id_filter: Option<Vec<String>>,
    ) -> Result<ActivitySearchResponse>;
    #[allow(clippy::too_many_arguments)]
    fn search_activities_in_utc_range(
        &self,
        page: i64,
        page_size: i64,
        account_id_filter: Option<Vec<String>>,
        activity_type_filter: Option<Vec<String>>,
        asset_id_keyword: Option<String>,
        sort: Option<Sort>,
        needs_review_filter: Option<bool>,
        date_from_utc: Option<DateTime<Utc>>,
        date_to_utc_exclusive: Option<DateTime<Utc>>,
        instrument_type_filter: Option<Vec<String>>,
        activity_id_filter: Option<Vec<String>>,
        asset_id_filter: Option<Vec<String>>,
    ) -> Result<ActivitySearchResponse> {
        let date_from = date_from_utc.map(|dt| dt.date_naive());
        let date_to =
            date_to_utc_exclusive.map(|dt| (dt - chrono::Duration::seconds(1)).date_naive());

        self.search_activities(
            page,
            page_size,
            account_id_filter,
            activity_type_filter,
            asset_id_keyword,
            sort,
            needs_review_filter,
            date_from,
            date_to,
            instrument_type_filter,
            activity_id_filter,
            asset_id_filter,
        )
    }
    /// Every activity for a data export, newest first, within an exact UTC
    /// window. Unlike `search_activities`, rows of archived accounts are
    /// included when `include_archived` is set.
    fn export_activities(
        &self,
        _include_archived: bool,
        _date_from_utc: Option<DateTime<Utc>>,
        _date_to_utc_exclusive: Option<DateTime<Utc>>,
    ) -> Result<ActivitySearchResponse> {
        Err(crate::Error::Unexpected(
            "This activity repository does not support data exports".to_string(),
        ))
    }
    async fn create_activity(&self, new_activity: NewActivity) -> Result<Activity>;
    async fn update_activity(&self, activity_update: ActivityUpdate) -> Result<Activity>;
    async fn delete_activity(&self, activity_id: String) -> Result<Activity>;
    /// Deletes the reviewed rows only if their stored groups contain no other
    /// rows. The check and deletion must share the writer transaction.
    async fn delete_activities_checked(&self, _activity_ids: Vec<String>) -> Result<Vec<Activity>> {
        Err(crate::Error::Unexpected(
            "Checked activity deletion is unavailable".into(),
        ))
    }
    /// Pairs two existing transfer activities by writing a shared `source_group_id`
    /// and clearing `metadata.flow.is_external` on both. Order of `activity_a_id` /
    /// `activity_b_id` is irrelevant; the impl resolves which is IN vs OUT.
    async fn link_transfer_activities(
        &self,
        activity_a_id: String,
        activity_b_id: String,
    ) -> Result<(Activity, Activity)>;
    /// Unpairs two linked transfer activities by clearing their shared `source_group_id`
    /// and marking `metadata.flow.is_external` as true on both rows.
    async fn unlink_transfer_activities(
        &self,
        activity_a_id: String,
        activity_b_id: String,
    ) -> Result<(Activity, Activity)>;
    async fn bulk_mutate_activities(
        &self,
        creates: Vec<NewActivity>,
        updates: Vec<ActivityUpdate>,
        delete_ids: Vec<String>,
    ) -> Result<ActivityBulkMutationResult>;
    /// Applies `creates` and `updates`, drops the spending and income
    /// categories of both legs, then links `activity_id` with `counterpart_id`
    /// (the first created activity when `None`), in one transaction: a failed
    /// link leaves none of the writes behind. Returns `(transfer_in,
    /// transfer_out)` like `link_transfer_activities`.
    async fn mutate_and_link_transfer(
        &self,
        _creates: Vec<NewActivity>,
        _updates: Vec<ActivityUpdate>,
        _activity_id: String,
        _counterpart_id: Option<String>,
    ) -> Result<(Activity, Activity)> {
        Err(crate::Error::Unexpected(
            "Activity repository does not support linking in the same transaction".into(),
        ))
    }
    async fn create_activities(&self, activities: Vec<NewActivity>) -> Result<usize>;
    /// Same insert policy/atomicity as create_activities, returning actual saved
    /// rows in input order. Never infer persisted IDs from review UUIDs.
    async fn create_activities_returning(
        &self,
        _activities: Vec<NewActivity>,
    ) -> Result<Vec<Activity>> {
        Err(crate::Error::Unexpected(
            "Activity repository does not support returning inserted rows".into(),
        ))
    }

    /// Returns activities from both active and archived accounts.
    fn get_activities_including_archived_accounts(&self) -> Result<Vec<Activity>> {
        Err(crate::Error::Unexpected(
            "Activity repository does not support archived-account activity reads".to_string(),
        ))
    }
    /// SPLIT activities (effective type) of the given assets in every account,
    /// archived ones included: a split belongs to the asset, so it tells how
    /// every holder's quotes read, whichever account recorded it.
    fn get_split_activities_by_asset_ids(&self, asset_ids: &[String]) -> Result<Vec<Activity>> {
        if asset_ids.is_empty() {
            return Ok(Vec::new());
        }
        let requested: HashSet<&str> = asset_ids.iter().map(String::as_str).collect();
        let mut activities = self.get_activities_including_archived_accounts()?;
        activities.retain(|activity| {
            activity.effective_type() == "SPLIT"
                && activity
                    .asset_id
                    .as_deref()
                    .is_some_and(|asset| requested.contains(asset))
        });
        Ok(activities)
    }
    async fn update_activities_for_final_cash_migration(
        &self,
        updates: Vec<ActivityFinalCashMigrationUpdate>,
    ) -> Result<ActivityFinalCashMigrationWriteResult> {
        let _ = updates;
        Err(crate::Error::Unexpected(
            "Activity repository does not support the final-cash migration".to_string(),
        ))
    }
    fn get_first_activity_date(
        &self,
        account_ids: Option<&[String]>,
    ) -> Result<Option<DateTime<Utc>>>;
    fn get_import_mapping(
        &self,
        account_id: &str,
        context_kind: &str,
    ) -> Result<Option<ImportMapping>>;
    async fn save_import_mapping(&self, mapping: &ImportMapping) -> Result<()>;
    async fn link_account_template(
        &self,
        account_id: &str,
        template_id: &str,
        context_kind: &str,
    ) -> Result<()>;
    fn list_import_templates(&self) -> Result<Vec<ImportTemplate>>;
    fn get_import_template(&self, template_id: &str) -> Result<Option<ImportTemplate>>;
    async fn save_import_template(&self, template: &ImportTemplate) -> Result<()>;
    async fn delete_import_template(&self, template_id: &str) -> Result<()>;
    fn get_broker_sync_profile(
        &self,
        account_id: &str,
        source_system: &str,
    ) -> Result<Option<ImportTemplate>>;
    async fn save_broker_sync_profile(&self, template: &ImportTemplate) -> Result<()>;
    async fn link_broker_sync_profile(
        &self,
        account_id: &str,
        template_id: &str,
        source_system: &str,
    ) -> Result<()>;
    fn get_income_activities_data(&self, account_ids: Option<&[String]>)
        -> Result<Vec<IncomeData>>;
    fn get_first_activity_date_overall(&self) -> Result<DateTime<Utc>>;

    /// Gets the first and last activity dates for each asset in the provided list.
    ///
    /// This is useful for sync planning to determine the date range needed for quotes.
    /// The implementation should chunk the query if asset_ids.len() exceeds SQLite parameter limits.
    ///
    /// # Returns
    ///
    /// A map from asset_id to a tuple of (first_activity_date, last_activity_date).
    /// Both dates may be None if no activities exist for the asset.
    #[allow(clippy::type_complexity)]
    fn get_activity_bounds_for_assets(
        &self,
        asset_ids: &[String],
    ) -> Result<HashMap<String, (Option<NaiveDate>, Option<NaiveDate>)>>;

    /// Gets the first and last non-archived holdings snapshot dates where each
    /// asset appears.
    ///
    /// Holdings-mode assets can have historical valuation exposure without any
    /// activity rows, so quote planning must include these bounds too.
    #[allow(clippy::type_complexity)]
    fn get_holdings_snapshot_bounds_for_assets(
        &self,
        asset_ids: &[String],
    ) -> Result<HashMap<String, (Option<NaiveDate>, Option<NaiveDate>)>>;

    /// Checks for existing activities with the given idempotency keys.
    ///
    /// Returns a map of {idempotency_key: existing_activity_id} for keys that already exist.
    fn check_existing_duplicates(
        &self,
        idempotency_keys: &[String],
    ) -> Result<HashMap<String, String>>;

    /// Of the given activities, the CSV imports keyed before activities had a
    /// description: their keys hashed the text column the import mapped
    /// first, which may have been a notes column. Decided by the row's import
    /// run, which records `description_keys` since then and travels with the
    /// row; no edit changes it. Older imports linked no run, so a row without
    /// one counts. A repository without that history has none.
    fn imported_before_description(&self, activity_ids: &[String]) -> Result<HashSet<String>> {
        let _ = activity_ids;
        Ok(HashSet::new())
    }

    /// The payee names the given activities' sources gave, by activity. They
    /// are part of an imported row's key but not of the activity. A repository
    /// that stores none has none.
    fn imported_payee_names(&self, activity_ids: &[String]) -> Result<HashMap<String, String>> {
        let _ = activity_ids;
        Ok(HashMap::new())
    }

    /// Upserts multiple activities (insert or update on conflict by ID or idempotency_key).
    /// Respects is_user_modified flag - skips updates to user-modified activities.
    ///
    /// Returns statistics about the operation.
    async fn bulk_upsert(
        &self,
        activities: Vec<super::ActivityUpsert>,
    ) -> Result<super::BulkUpsertResult>;

    /// Locally reassociates `(source_system, source_record_id, idempotency_key)` onto
    /// existing permanent activities after a broker reconnection without emitting sync
    /// outbox events or overwriting user edits.
    async fn reassociate_broker_activity_sources(
        &self,
        reassociations: Vec<BrokerActivitySourceReassociation>,
    ) -> Result<usize> {
        let _ = reassociations;
        Err(crate::Error::Unexpected(
            "Activity repository does not support broker source reassociation".to_string(),
        ))
    }

    /// Resolves a staged ambiguous broker-relink `DRAFT` activity (`KeepBoth` or `DiscardDuplicate`).
    async fn resolve_ambiguous_relink_activity(
        &self,
        activity_id: &str,
        resolution: AmbiguousRelinkActivityResolution,
    ) -> Result<Activity> {
        let _ = (activity_id, resolution);
        Err(crate::Error::Unexpected(
            "Activity repository does not support ambiguous relink activity resolution".to_string(),
        ))
    }

    /// Reassigns all activities from one asset to another.
    /// Used when merging UNKNOWN assets into resolved ones.
    /// Returns the number of activities updated.
    async fn reassign_asset(&self, old_asset_id: &str, new_asset_id: &str) -> Result<u32>;

    /// Returns distinct account_ids and currencies for activities with the given asset_id.
    /// Used to plan recalculations after asset merges.
    async fn get_activity_accounts_and_currencies_by_asset_id(
        &self,
        asset_id: &str,
    ) -> Result<(Vec<String>, Vec<String>)>;
}

/// Trait defining the contract for Activity service operations.
#[async_trait]
pub trait ActivityServiceTrait: Send + Sync {
    fn get_activity(&self, activity_id: &str) -> Result<Activity>;
    fn get_activities(&self) -> Result<Vec<Activity>>;
    /// Returns activities from both active and archived accounts.
    fn get_activities_including_archived_accounts(&self) -> Result<Vec<Activity>>;
    fn get_activities_by_account_id(&self, account_id: &str) -> Result<Vec<Activity>>;
    fn get_activities_by_account_ids(&self, account_ids: &[String]) -> Result<Vec<Activity>>;
    fn get_trading_activities(&self) -> Result<Vec<Activity>>;
    fn get_income_activities(&self) -> Result<Vec<Activity>>;
    #[allow(clippy::too_many_arguments)]
    fn search_activities(
        &self,
        page: i64,
        page_size: i64,
        account_id_filter: Option<Vec<String>>,
        activity_type_filter: Option<Vec<String>>,
        asset_id_keyword: Option<String>,
        sort: Option<Sort>,
        needs_review_filter: Option<bool>,
        date_from: Option<NaiveDate>,
        date_to: Option<NaiveDate>,
        instrument_type_filter: Option<Vec<String>>,
        activity_id_filter: Option<Vec<String>>,
        asset_id_filter: Option<Vec<String>>,
    ) -> Result<ActivitySearchResponse>;
    #[allow(clippy::too_many_arguments)]
    fn search_activities_in_utc_range(
        &self,
        page: i64,
        page_size: i64,
        account_id_filter: Option<Vec<String>>,
        activity_type_filter: Option<Vec<String>>,
        asset_id_keyword: Option<String>,
        sort: Option<Sort>,
        needs_review_filter: Option<bool>,
        date_from_utc: Option<DateTime<Utc>>,
        date_to_utc_exclusive: Option<DateTime<Utc>>,
        instrument_type_filter: Option<Vec<String>>,
        activity_id_filter: Option<Vec<String>>,
        asset_id_filter: Option<Vec<String>>,
    ) -> Result<ActivitySearchResponse> {
        let date_from = date_from_utc.map(|dt| dt.date_naive());
        let date_to =
            date_to_utc_exclusive.map(|dt| (dt - chrono::Duration::seconds(1)).date_naive());

        self.search_activities(
            page,
            page_size,
            account_id_filter,
            activity_type_filter,
            asset_id_keyword,
            sort,
            needs_review_filter,
            date_from,
            date_to,
            instrument_type_filter,
            activity_id_filter,
            asset_id_filter,
        )
    }
    /// Every activity for a data export, newest first, within an exact UTC
    /// window, optionally including the rows of archived accounts.
    fn export_activities(
        &self,
        _include_archived: bool,
        _date_from_utc: Option<DateTime<Utc>>,
        _date_to_utc_exclusive: Option<DateTime<Utc>>,
    ) -> Result<ActivitySearchResponse> {
        Err(crate::Error::Unexpected(
            "This activity service does not support data exports".to_string(),
        ))
    }
    /// Fills each row's cash balance: the cash after the row for cash or
    /// credit-card accounts that hold no securities, the cash at the end of
    /// the row's day for other accounts whose holdings come from activities.
    /// The default leaves the rows without balances.
    async fn attach_cash_balances(&self, _response: &mut ActivitySearchResponse) -> Result<()> {
        Ok(())
    }
    fn get_first_activity_date(
        &self,
        account_ids: Option<&[String]>,
    ) -> Result<Option<DateTime<Utc>>>;
    fn get_import_mapping(
        &self,
        account_id: String,
        context_kind: String,
    ) -> Result<ImportMappingData>;
    /// The mapping saved for the account, or `None` where `get_import_mapping`
    /// fills in the default.
    fn get_saved_import_mapping(
        &self,
        account_id: String,
        context_kind: String,
    ) -> Result<Option<ImportMappingData>>;
    fn list_import_templates(&self) -> Result<Vec<ImportTemplateData>>;
    fn get_import_template(&self, template_id: String) -> Result<ImportTemplateData>;
    async fn create_activity(&self, activity: NewActivity) -> Result<Activity>;
    async fn update_activity(&self, activity: ActivityUpdate) -> Result<Activity>;
    /// Runs `update_activity`'s validation and returns what it would write,
    /// for the activity and a linked transfer leg, without writing anything.
    /// The asset may only be named by id: resolving a symbol may create one.
    fn preview_activity_update(&self, activity: ActivityUpdate) -> Result<ActivityUpdatePreview>;
    fn review_activity_split_effects_batch(
        &self,
        activities: Vec<ActivityUpdate>,
    ) -> Result<Vec<Vec<ActivitySplitEffect>>> {
        activities
            .into_iter()
            .map(|activity| self.review_activity_split_effects(activity))
            .collect()
    }
    fn review_activity_split_effects(
        &self,
        _activity: ActivityUpdate,
    ) -> Result<Vec<ActivitySplitEffect>> {
        Err(crate::activities::ActivityError::InvalidData("Split review unavailable".into()).into())
    }
    async fn review_internal_transfer_pair_split_effects(
        &self,
        _request: InternalTransferPairRequest,
    ) -> Result<Vec<ActivitySplitEffect>> {
        Err(crate::activities::ActivityError::InvalidData("Split review unavailable".into()).into())
    }
    /// Split effects of the rows `convert_to_internal_transfer` would retype.
    async fn review_convert_to_transfer_split_effects(
        &self,
        _request: ConvertToTransferRequest,
    ) -> Result<Vec<ActivitySplitEffect>> {
        Err(crate::activities::ActivityError::InvalidData("Split review unavailable".into()).into())
    }
    async fn delete_activity(&self, activity_id: String) -> Result<Activity>;
    /// Deletes exactly the reviewed rows, rejecting newly linked/grouped rows
    /// atomically, and returns every deleted record.
    async fn delete_activities_checked(&self, _activity_ids: Vec<String>) -> Result<Vec<Activity>> {
        Err(crate::Error::Unexpected(
            "Checked activity deletion is unavailable".into(),
        ))
    }
    /// Every id the stored source-group deletion cascade would remove.
    fn get_activity_deletion_ids(&self, _activity_id: &str) -> Result<Vec<String>> {
        Err(crate::Error::Unexpected(
            "Activity deletion preview is unavailable".into(),
        ))
    }
    /// Returns the internal transfer pair for the activity, or `None` when the
    /// activity exists but is not part of a valid internal transfer pair.
    fn get_transfer_pair_for_activity(
        &self,
        activity_id: String,
    ) -> Result<Option<InternalTransferPairResponse>>;
    fn find_transfer_match_candidates(
        &self,
        request: TransferMatchCandidateRequest,
    ) -> Result<Vec<TransferMatchCandidate>>;
    /// Posted transfers in scope with no linked other side, newest first, each
    /// with its link state and best candidates, in the accounts the Health
    /// Center checks. One read of the activities serves the scan, which runs
    /// off the async workers.
    async fn find_unlinked_transfers(
        &self,
        request: UnlinkedTransfersRequest,
    ) -> Result<UnlinkedTransfers>;
    /// The Match transfers review over the transfers the Health Center
    /// reports: pairs certain enough to link together, and the rest with
    /// their candidates. Runs off the async workers.
    async fn review_transfer_matches(&self) -> Result<TransferMatchReview>;
    async fn save_internal_transfer_pair(
        &self,
        request: InternalTransferPairRequest,
    ) -> Result<InternalTransferPairResponse>;
    async fn convert_to_internal_transfer(
        &self,
        request: ConvertToTransferRequest,
    ) -> Result<InternalTransferPairResponse>;
    async fn link_transfer_activities(
        &self,
        activity_a_id: String,
        activity_b_id: String,
    ) -> Result<(Activity, Activity)>;
    /// Links each posted pair as `link_transfer_activities` does, on its own:
    /// a failing pair is reported and the others still go through. One
    /// activities-changed event covers every linked pair.
    async fn link_transfer_pairs(
        &self,
        pairs: Vec<TransferPairLinkRequest>,
    ) -> Result<LinkTransferPairsResult>;
    async fn unlink_transfer_activities(
        &self,
        activity_a_id: String,
        activity_b_id: String,
    ) -> Result<(Activity, Activity)>;
    async fn bulk_mutate_activities(
        &self,
        request: ActivityBulkMutationRequest,
    ) -> Result<ActivityBulkMutationResult>;
    async fn check_activities_import(
        &self,
        activities: Vec<ActivityImport>,
    ) -> Result<Vec<ActivityImport>>;
    async fn preview_import_assets(
        &self,
        candidates: Vec<ImportAssetCandidate>,
    ) -> Result<Vec<ImportAssetPreviewItem>>;
    async fn import_activities(
        &self,
        activities: Vec<ActivityImport>,
    ) -> Result<ImportActivitiesResult>;
    async fn link_account_template(
        &self,
        account_id: String,
        template_id: String,
        context_kind: String,
    ) -> Result<()>;
    async fn save_import_mapping(
        &self,
        mapping_data: ImportMappingData,
    ) -> Result<ImportMappingData>;
    async fn save_import_template(
        &self,
        template_data: ImportTemplateData,
    ) -> Result<ImportTemplateData>;
    async fn delete_import_template(&self, template_id: String) -> Result<()>;

    /// Checks for existing activities with the given idempotency keys.
    ///
    /// Returns a map of {idempotency_key: existing_activity_id} for keys that already exist.
    fn check_existing_duplicates(
        &self,
        idempotency_keys: Vec<String>,
    ) -> Result<HashMap<String, String>>;

    /// Parses CSV content with the given configuration.
    fn parse_statement(
        &self,
        content: &[u8],
        config: &super::csv_parser::ParseConfig,
    ) -> Result<super::csv_parser::ParsedStatement>;

    /// Upserts multiple activities (insert or update on conflict).
    /// Used by broker sync to efficiently sync activities.
    /// Emits a single aggregated ActivitiesChanged event for all upserted activities.
    async fn upsert_activities_bulk(
        &self,
        activities: Vec<super::ActivityUpsert>,
    ) -> Result<super::BulkUpsertResult>;

    /// Resolves a staged ambiguous broker-relink `DRAFT` activity (`KeepBoth` or `DiscardDuplicate`)
    /// and emits portfolio recalculation events when a draft is promoted to `POSTED`.
    async fn resolve_ambiguous_relink_activity(
        &self,
        activity_id: &str,
        resolution: AmbiguousRelinkActivityResolution,
    ) -> Result<Activity> {
        let _ = (activity_id, resolution);
        Err(crate::Error::Unexpected(
            "Activity service does not support ambiguous relink activity resolution".to_string(),
        ))
    }

    /// Prepares activities for normal save/create flows.
    /// Uses only payload metadata (no live symbol/provider resolution).
    ///
    /// Steps:
    /// 1. Build canonical asset specs from payload data
    /// 2. Compute canonical asset IDs
    /// 3. Ensure all assets exist (batch)
    /// 4. Register FX pairs (batch)
    /// 5. Validate each activity
    ///
    async fn prepare_activities_for_save(
        &self,
        activities: Vec<NewActivity>,
        account: &crate::accounts::Account,
    ) -> Result<PrepareActivitiesResult>;

    /// Prepares activities for import apply flows.
    /// Uses only pre-validated payload metadata (no live resolution).
    async fn prepare_activities_for_import(
        &self,
        activities: Vec<NewActivity>,
        account: &crate::accounts::Account,
    ) -> Result<PrepareActivitiesResult>;

    /// Prepares activities for automated broker sync.
    /// Live symbol/provider resolution is allowed because no user review step exists.
    async fn prepare_activities_for_sync(
        &self,
        activities: Vec<NewActivity>,
        account: &crate::accounts::Account,
    ) -> Result<PrepareActivitiesResult>;

    fn get_broker_sync_profile(
        &self,
        account_id: String,
        source_system: String,
    ) -> Result<BrokerSyncProfileData>;
    async fn save_broker_sync_profile_rules(
        &self,
        request: SaveBrokerSyncProfileRulesRequest,
    ) -> Result<BrokerSyncProfileData>;
}
