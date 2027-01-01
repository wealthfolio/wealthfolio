//! In-memory doubles for the repositories and services the calculation path
//! depends on. They mirror the storage semantics that affect results (sparse
//! quote seeding, lot sync rules, snapshot overwrite ranges, DB rounding) so
//! the legacy capture harness observes what production observes. Methods the
//! calculation path never calls panic loudly instead of returning fake data.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, RwLock};

use async_trait::async_trait;
use chrono::{DateTime, Duration, NaiveDate, NaiveDateTime, TimeZone, Utc};
use rust_decimal::Decimal;

use crate::accounts::{Account, AccountRepositoryTrait, AccountUpdate, NewAccount};
use crate::activities::*;
use crate::assets::AssetRepositoryTrait;
use crate::assets::{Asset, InstrumentType, NewAsset, ProviderProfile, UpdateAssetProfile};
use crate::constants::DECIMAL_PRECISION;
use crate::errors::{DatabaseError, Error, Result};
use crate::fx::currency::{get_normalization_rule, normalize_currency_code};
use crate::fx::{ExchangeRate, FxRepositoryTrait};
use crate::limits::ContributionActivity;
use crate::lots::{AssetLotView, LotDisposal, LotRecord, LotRepositoryTrait};
use crate::portfolio::snapshot::{
    AccountStateSnapshot, Position, SnapshotRepositoryTrait, SnapshotSource,
};
use crate::portfolio::valuation::{
    DailyAccountValuation, NegativeBalanceInfo, ValuationRepositoryTrait,
};
use crate::quotes::*;
use crate::settings::{Settings, SettingsServiceTrait, SettingsUpdate};

macro_rules! not_needed {
    ($method:literal) => {
        unimplemented!(concat!(
            "in-memory test double: `",
            $method,
            "` is not used by the calculation path"
        ))
    };
}

fn not_found(what: impl Into<String>) -> Error {
    Error::Database(DatabaseError::NotFound(what.into()))
}

fn midnight_utc(day: NaiveDate) -> DateTime<Utc> {
    Utc.from_utc_datetime(&day.and_hms_opt(0, 0, 0).expect("midnight"))
}

// ---------------------------------------------------------------------------
// Accounts
// ---------------------------------------------------------------------------

pub struct InMemoryAccountRepository {
    accounts: RwLock<Vec<Account>>,
}

impl InMemoryAccountRepository {
    pub fn new(accounts: Vec<Account>) -> Self {
        Self {
            accounts: RwLock::new(accounts),
        }
    }

    /// Replaces one account's stored meta, where its accounting settings live.
    pub fn set_meta(&self, account_id: &str, meta: &str) {
        for account in self
            .accounts
            .write()
            .unwrap()
            .iter_mut()
            .filter(|account| account.id == account_id)
        {
            account.meta = Some(meta.to_string());
        }
    }
}

#[async_trait]
impl AccountRepositoryTrait for InMemoryAccountRepository {
    async fn create(&self, _new_account: NewAccount) -> Result<Account> {
        not_needed!("AccountRepositoryTrait::create")
    }

    async fn update(&self, _account_update: AccountUpdate) -> Result<Account> {
        not_needed!("AccountRepositoryTrait::update")
    }

    async fn delete(&self, _account_id: &str) -> Result<usize> {
        not_needed!("AccountRepositoryTrait::delete")
    }

    fn get_by_id(&self, account_id: &str) -> Result<Account> {
        self.accounts
            .read()
            .unwrap()
            .iter()
            .find(|account| account.id == account_id)
            .cloned()
            .ok_or_else(|| not_found(format!("account {account_id}")))
    }

    fn list(
        &self,
        is_active_filter: Option<bool>,
        is_archived_filter: Option<bool>,
        account_ids: Option<&[String]>,
    ) -> Result<Vec<Account>> {
        Ok(self
            .accounts
            .read()
            .unwrap()
            .iter()
            .filter(|account| is_active_filter.is_none_or(|flag| account.is_active == flag))
            .filter(|account| is_archived_filter.is_none_or(|flag| account.is_archived == flag))
            .filter(|account| account_ids.is_none_or(|ids| ids.contains(&account.id)))
            .cloned()
            .collect())
    }
}

// ---------------------------------------------------------------------------
// Assets
// ---------------------------------------------------------------------------

pub struct InMemoryAssetRepository {
    assets: Vec<Asset>,
}

impl InMemoryAssetRepository {
    pub fn new(assets: Vec<Asset>) -> Self {
        Self { assets }
    }
}

#[async_trait]
impl AssetRepositoryTrait for InMemoryAssetRepository {
    async fn create(&self, _new_asset: NewAsset) -> Result<Asset> {
        not_needed!("AssetRepositoryTrait::create")
    }

    async fn create_batch(&self, _new_assets: Vec<NewAsset>) -> Result<Vec<Asset>> {
        not_needed!("AssetRepositoryTrait::create_batch")
    }

    async fn update_profile(&self, _asset_id: &str, _payload: UpdateAssetProfile) -> Result<Asset> {
        not_needed!("AssetRepositoryTrait::update_profile")
    }

    async fn update_quote_mode(&self, _asset_id: &str, _quote_mode: &str) -> Result<Asset> {
        not_needed!("AssetRepositoryTrait::update_quote_mode")
    }

    fn get_by_id(&self, asset_id: &str) -> Result<Asset> {
        self.assets
            .iter()
            .find(|asset| asset.id == asset_id)
            .cloned()
            .ok_or_else(|| not_found(format!("asset {asset_id}")))
    }

    fn list(&self) -> Result<Vec<Asset>> {
        Ok(self.assets.clone())
    }

    fn list_by_asset_ids(&self, asset_ids: &[String]) -> Result<Vec<Asset>> {
        Ok(self
            .assets
            .iter()
            .filter(|asset| asset_ids.contains(&asset.id))
            .cloned()
            .collect())
    }

    async fn delete(&self, _asset_id: &str) -> Result<()> {
        not_needed!("AssetRepositoryTrait::delete")
    }

    fn search_by_symbol(&self, query: &str) -> Result<Vec<Asset>> {
        let query = query.to_ascii_uppercase();
        Ok(self
            .assets
            .iter()
            .filter(|asset| {
                asset
                    .instrument_symbol
                    .as_deref()
                    .is_some_and(|symbol| symbol.to_ascii_uppercase().contains(&query))
            })
            .cloned()
            .collect())
    }

    fn find_by_instrument_key(&self, instrument_key: &str) -> Result<Option<Asset>> {
        Ok(self
            .assets
            .iter()
            .find(|asset| asset.instrument_key.as_deref() == Some(instrument_key))
            .cloned())
    }

    async fn cleanup_legacy_metadata(&self, _asset_id: &str) -> Result<()> {
        not_needed!("AssetRepositoryTrait::cleanup_legacy_metadata")
    }

    async fn deactivate(&self, _asset_id: &str) -> Result<()> {
        not_needed!("AssetRepositoryTrait::deactivate")
    }

    async fn reactivate(&self, _asset_id: &str) -> Result<()> {
        not_needed!("AssetRepositoryTrait::reactivate")
    }

    async fn copy_user_metadata(&self, _source_id: &str, _target_id: &str) -> Result<()> {
        not_needed!("AssetRepositoryTrait::copy_user_metadata")
    }

    async fn deactivate_orphaned_investments(&self) -> Result<Vec<String>> {
        not_needed!("AssetRepositoryTrait::deactivate_orphaned_investments")
    }
}

// ---------------------------------------------------------------------------
// Activities
// ---------------------------------------------------------------------------

/// Rows ordered like the SQLite repository: `activity_date ASC`, ties in
/// insertion order (the scan order the legacy pipeline inherits).
pub struct InMemoryActivityRepository {
    activities: RwLock<Vec<Activity>>,
    archived_accounts: HashSet<String>,
}

impl InMemoryActivityRepository {
    pub fn new(mut activities: Vec<Activity>, archived_accounts: HashSet<String>) -> Self {
        activities.sort_by_key(|activity| activity.activity_date);
        Self {
            activities: RwLock::new(activities),
            archived_accounts,
        }
    }

    /// Applies a lifecycle mutation: replacements by id, removals, appends;
    /// rows are re-sorted by date with ties keeping their insertion order.
    pub fn apply(&self, add: Vec<Activity>, update: Vec<Activity>, remove: &[String]) {
        let mut rows = self.activities.write().unwrap_or_else(|p| p.into_inner());
        for updated in update {
            if let Some(slot) = rows.iter_mut().find(|row| row.id == updated.id) {
                *slot = updated;
            }
        }
        rows.retain(|row| !remove.contains(&row.id));
        rows.extend(add);
        rows.sort_by_key(|activity| activity.activity_date);
    }

    /// Current rows (every account, every status).
    pub fn all(&self) -> Vec<Activity> {
        self.activities
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    fn visible(&self) -> Vec<Activity> {
        self.activities
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .filter(|activity| !self.archived_accounts.contains(&activity.account_id))
            .cloned()
            .collect()
    }
}

#[async_trait]
impl ActivityRepositoryTrait for InMemoryActivityRepository {
    fn get_activity(&self, activity_id: &str) -> Result<Activity> {
        self.all()
            .into_iter()
            .find(|activity| activity.id == activity_id)
            .ok_or_else(|| not_found(format!("activity {activity_id}")))
    }

    fn get_activities(&self) -> Result<Vec<Activity>> {
        Ok(self.visible())
    }

    fn get_activities_including_archived_accounts(&self) -> Result<Vec<Activity>> {
        Ok(self.activities.read().unwrap().clone())
    }

    fn get_activities_by_account_ids_including_archived(
        &self,
        account_ids: &[String],
    ) -> Result<Vec<Activity>> {
        Ok(self
            .activities
            .read()
            .unwrap()
            .iter()
            .filter(|a| account_ids.contains(&a.account_id))
            .cloned()
            .collect())
    }

    fn get_activities_by_source_group_ids(&self, group_ids: &[String]) -> Result<Vec<Activity>> {
        Ok(self
            .activities
            .read()
            .unwrap()
            .iter()
            .filter(|a| {
                a.source_group_id
                    .as_deref()
                    .is_some_and(|g| group_ids.iter().any(|w| w == g))
            })
            .cloned()
            .collect())
    }

    fn get_activities_by_account_id(&self, account_id: &str) -> Result<Vec<Activity>> {
        Ok(self
            .visible()
            .into_iter()
            .filter(|activity| activity.account_id == account_id)
            .collect())
    }

    fn get_activities_by_account_ids(&self, account_ids: &[String]) -> Result<Vec<Activity>> {
        Ok(self
            .visible()
            .into_iter()
            .filter(|activity| account_ids.contains(&activity.account_id))
            .collect())
    }

    fn get_trading_activities(&self) -> Result<Vec<Activity>> {
        Ok(self
            .visible()
            .into_iter()
            .filter(|activity| {
                matches!(
                    activity.effective_type(),
                    ACTIVITY_TYPE_BUY | ACTIVITY_TYPE_SELL
                )
            })
            .collect())
    }

    fn get_income_activities(&self) -> Result<Vec<Activity>> {
        Ok(self
            .visible()
            .into_iter()
            .filter(|activity| {
                matches!(
                    activity.effective_type(),
                    ACTIVITY_TYPE_DIVIDEND | ACTIVITY_TYPE_INTEREST
                )
            })
            .collect())
    }

    fn get_contribution_activities(
        &self,
        _account_ids: &[String],
        _start_utc: DateTime<Utc>,
        _end_exclusive_utc: DateTime<Utc>,
    ) -> Result<Vec<ContributionActivity>> {
        not_needed!("ActivityRepositoryTrait::get_contribution_activities")
    }

    #[allow(clippy::too_many_arguments)]
    fn search_activities(
        &self,
        _page: i64,
        _page_size: i64,
        _account_id_filter: Option<Vec<String>>,
        _activity_type_filter: Option<Vec<String>>,
        _asset_id_keyword: Option<String>,
        _sort: Option<Sort>,
        _needs_review_filter: Option<bool>,
        _date_from: Option<NaiveDate>,
        _date_to: Option<NaiveDate>,
        _instrument_type_filter: Option<Vec<String>>,
        _activity_id_filter: Option<Vec<String>>,
        _asset_id_filter: Option<Vec<String>>,
    ) -> Result<ActivitySearchResponse> {
        not_needed!("ActivityRepositoryTrait::search_activities")
    }

    async fn create_activity(&self, _new_activity: NewActivity) -> Result<Activity> {
        not_needed!("ActivityRepositoryTrait::create_activity")
    }

    async fn update_activity(&self, _activity_update: ActivityUpdate) -> Result<Activity> {
        not_needed!("ActivityRepositoryTrait::update_activity")
    }

    async fn delete_activity(&self, _activity_id: String) -> Result<Activity> {
        not_needed!("ActivityRepositoryTrait::delete_activity")
    }

    async fn link_transfer_activities(
        &self,
        _activity_a_id: String,
        _activity_b_id: String,
    ) -> Result<(Activity, Activity)> {
        not_needed!("ActivityRepositoryTrait::link_transfer_activities")
    }

    async fn unlink_transfer_activities(
        &self,
        _activity_a_id: String,
        _activity_b_id: String,
    ) -> Result<(Activity, Activity)> {
        not_needed!("ActivityRepositoryTrait::unlink_transfer_activities")
    }

    async fn bulk_mutate_activities(
        &self,
        _creates: Vec<NewActivity>,
        _updates: Vec<ActivityUpdate>,
        _delete_ids: Vec<String>,
    ) -> Result<ActivityBulkMutationResult> {
        not_needed!("ActivityRepositoryTrait::bulk_mutate_activities")
    }

    async fn create_activities(&self, _activities: Vec<NewActivity>) -> Result<usize> {
        not_needed!("ActivityRepositoryTrait::create_activities")
    }

    fn get_first_activity_date(
        &self,
        account_ids: Option<&[String]>,
    ) -> Result<Option<DateTime<Utc>>> {
        Ok(self
            .visible()
            .into_iter()
            .filter(|activity| account_ids.is_none_or(|ids| ids.contains(&activity.account_id)))
            .map(|activity| activity.activity_date)
            .min())
    }

    fn get_import_mapping(
        &self,
        _account_id: &str,
        _context_kind: &str,
    ) -> Result<Option<ImportMapping>> {
        not_needed!("ActivityRepositoryTrait::get_import_mapping")
    }

    async fn save_import_mapping(&self, _mapping: &ImportMapping) -> Result<()> {
        not_needed!("ActivityRepositoryTrait::save_import_mapping")
    }

    async fn link_account_template(
        &self,
        _account_id: &str,
        _template_id: &str,
        _context_kind: &str,
    ) -> Result<()> {
        not_needed!("ActivityRepositoryTrait::link_account_template")
    }

    fn list_import_templates(&self) -> Result<Vec<ImportTemplate>> {
        not_needed!("ActivityRepositoryTrait::list_import_templates")
    }

    fn get_import_template(&self, _template_id: &str) -> Result<Option<ImportTemplate>> {
        not_needed!("ActivityRepositoryTrait::get_import_template")
    }

    async fn save_import_template(&self, _template: &ImportTemplate) -> Result<()> {
        not_needed!("ActivityRepositoryTrait::save_import_template")
    }

    async fn delete_import_template(&self, _template_id: &str) -> Result<()> {
        not_needed!("ActivityRepositoryTrait::delete_import_template")
    }

    fn get_broker_sync_profile(
        &self,
        _account_id: &str,
        _source_system: &str,
    ) -> Result<Option<ImportTemplate>> {
        not_needed!("ActivityRepositoryTrait::get_broker_sync_profile")
    }

    async fn save_broker_sync_profile(&self, _template: &ImportTemplate) -> Result<()> {
        not_needed!("ActivityRepositoryTrait::save_broker_sync_profile")
    }

    async fn link_broker_sync_profile(
        &self,
        _account_id: &str,
        _template_id: &str,
        _source_system: &str,
    ) -> Result<()> {
        not_needed!("ActivityRepositoryTrait::link_broker_sync_profile")
    }

    fn get_income_activities_data(
        &self,
        _account_ids: Option<&[String]>,
    ) -> Result<Vec<IncomeData>> {
        not_needed!("ActivityRepositoryTrait::get_income_activities_data")
    }

    fn get_first_activity_date_overall(&self) -> Result<DateTime<Utc>> {
        self.get_first_activity_date(None)?
            .ok_or_else(|| not_found("no activities"))
    }

    #[allow(clippy::type_complexity)]
    fn get_activity_bounds_for_assets(
        &self,
        _asset_ids: &[String],
    ) -> Result<HashMap<String, (Option<NaiveDate>, Option<NaiveDate>)>> {
        not_needed!("ActivityRepositoryTrait::get_activity_bounds_for_assets")
    }

    #[allow(clippy::type_complexity)]
    fn get_holdings_snapshot_bounds_for_assets(
        &self,
        _asset_ids: &[String],
    ) -> Result<HashMap<String, (Option<NaiveDate>, Option<NaiveDate>)>> {
        not_needed!("ActivityRepositoryTrait::get_holdings_snapshot_bounds_for_assets")
    }

    fn check_existing_duplicates(
        &self,
        _idempotency_keys: &[String],
    ) -> Result<HashMap<String, String>> {
        not_needed!("ActivityRepositoryTrait::check_existing_duplicates")
    }

    async fn bulk_upsert(&self, _activities: Vec<ActivityUpsert>) -> Result<BulkUpsertResult> {
        not_needed!("ActivityRepositoryTrait::bulk_upsert")
    }

    async fn reassign_asset(&self, _old_asset_id: &str, _new_asset_id: &str) -> Result<u32> {
        not_needed!("ActivityRepositoryTrait::reassign_asset")
    }

    async fn get_activity_accounts_and_currencies_by_asset_id(
        &self,
        _asset_id: &str,
    ) -> Result<(Vec<String>, Vec<String>)> {
        not_needed!("ActivityRepositoryTrait::get_activity_accounts_and_currencies_by_asset_id")
    }
}

// ---------------------------------------------------------------------------
// Snapshots
// ---------------------------------------------------------------------------

type SnapshotRows = HashMap<String, BTreeMap<NaiveDate, AccountStateSnapshot>>;

/// Keyframe store. Mirrors the SQLite round trip that matters for results:
/// lots are not persisted with positions (the relational `snapshot_positions`
/// table has no lots) and the aggregate scalars are stored at
/// `DECIMAL_PRECISION`.
pub struct InMemorySnapshotRepository {
    rows: Mutex<SnapshotRows>,
    archived_accounts: HashSet<String>,
}

impl InMemorySnapshotRepository {
    pub fn new(archived_accounts: HashSet<String>) -> Self {
        Self {
            rows: Mutex::new(HashMap::new()),
            archived_accounts,
        }
    }

    fn stored(snapshot: &AccountStateSnapshot) -> AccountStateSnapshot {
        let mut stored = snapshot.clone();
        for position in stored.positions.values_mut() {
            position.lots.clear();
        }
        stored.cost_basis = stored.cost_basis.round_dp(DECIMAL_PRECISION);
        stored.net_contribution = stored.net_contribution.round_dp(DECIMAL_PRECISION);
        stored.net_contribution_base = stored.net_contribution_base.round_dp(DECIMAL_PRECISION);
        stored.cash_total_account_currency = stored
            .cash_total_account_currency
            .round_dp(DECIMAL_PRECISION);
        stored.cash_total_base_currency =
            stored.cash_total_base_currency.round_dp(DECIMAL_PRECISION);
        stored
    }

    fn upsert(rows: &mut SnapshotRows, snapshot: &AccountStateSnapshot) {
        rows.entry(snapshot.account_id.clone())
            .or_default()
            .insert(snapshot.snapshot_date, Self::stored(snapshot));
    }

    fn rows(&self) -> std::sync::MutexGuard<'_, SnapshotRows> {
        self.rows
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[async_trait]
impl SnapshotRepositoryTrait for InMemorySnapshotRepository {
    async fn save_snapshots(&self, snapshots: &[AccountStateSnapshot]) -> Result<()> {
        let mut rows = self.rows();
        for snapshot in snapshots {
            Self::upsert(&mut rows, snapshot);
        }
        Ok(())
    }

    fn get_snapshots_by_account(
        &self,
        account_id: &str,
        start_date: Option<NaiveDate>,
        end_date: Option<NaiveDate>,
    ) -> Result<Vec<AccountStateSnapshot>> {
        Ok(self
            .rows()
            .get(account_id)
            .map(|by_date| {
                by_date
                    .values()
                    .filter(|snapshot| {
                        start_date.is_none_or(|start| snapshot.snapshot_date >= start)
                    })
                    .filter(|snapshot| end_date.is_none_or(|end| snapshot.snapshot_date <= end))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default())
    }

    fn get_latest_snapshot_before_date(
        &self,
        account_id: &str,
        date: NaiveDate,
    ) -> Result<Option<AccountStateSnapshot>> {
        Ok(self
            .rows()
            .get(account_id)
            .and_then(|by_date| by_date.range(..=date).next_back().map(|(_, s)| s.clone())))
    }

    fn get_latest_snapshots_before_date(
        &self,
        account_ids: &[String],
        date: NaiveDate,
    ) -> Result<HashMap<String, AccountStateSnapshot>> {
        let mut result = HashMap::new();
        for account_id in account_ids {
            if let Some(snapshot) = self.get_latest_snapshot_before_date(account_id, date)? {
                result.insert(account_id.clone(), snapshot);
            }
        }
        Ok(result)
    }

    fn get_all_latest_snapshots(
        &self,
        account_ids: &[String],
    ) -> Result<HashMap<String, AccountStateSnapshot>> {
        let rows = self.rows();
        Ok(account_ids
            .iter()
            .filter_map(|account_id| {
                rows.get(account_id)
                    .and_then(|by_date| by_date.values().next_back())
                    .map(|snapshot| (account_id.clone(), snapshot.clone()))
            })
            .collect())
    }

    async fn delete_snapshots_by_account_ids(&self, account_ids: &[String]) -> Result<usize> {
        let mut rows = self.rows();
        Ok(account_ids
            .iter()
            .filter_map(|account_id| rows.remove(account_id))
            .map(|by_date| by_date.len())
            .sum())
    }

    async fn delete_snapshots_for_account_and_dates(
        &self,
        account_id: &str,
        dates_to_delete: &[NaiveDate],
    ) -> Result<()> {
        if let Some(by_date) = self.rows().get_mut(account_id) {
            for date in dates_to_delete {
                by_date.remove(date);
            }
        }
        Ok(())
    }

    fn get_all_non_archived_account_snapshots(
        &self,
        start_date: Option<NaiveDate>,
        end_date: Option<NaiveDate>,
    ) -> Result<Vec<AccountStateSnapshot>> {
        let rows = self.rows();
        let mut account_ids: Vec<&String> = rows
            .keys()
            .filter(|account_id| !self.archived_accounts.contains(*account_id))
            .collect();
        account_ids.sort();
        Ok(account_ids
            .into_iter()
            .flat_map(|account_id| rows[account_id].values())
            .filter(|snapshot| start_date.is_none_or(|start| snapshot.snapshot_date >= start))
            .filter(|snapshot| end_date.is_none_or(|end| snapshot.snapshot_date <= end))
            .cloned()
            .collect())
    }

    fn get_earliest_snapshot_date(&self, account_id: &str) -> Result<Option<NaiveDate>> {
        Ok(self
            .rows()
            .get(account_id)
            .and_then(|by_date| by_date.keys().next().copied()))
    }

    async fn overwrite_all_snapshots_for_account(
        &self,
        account_id: &str,
        snapshots_to_save: &[AccountStateSnapshot],
    ) -> Result<()> {
        let mut rows = self.rows();
        // Calculated rows are replaced; observed rows stay (REG-0913).
        if let Some(by_date) = rows.get_mut(account_id) {
            by_date.retain(|_, snapshot| snapshot.source != SnapshotSource::Calculated);
        }
        for snapshot in snapshots_to_save {
            Self::upsert(&mut rows, snapshot);
        }
        Ok(())
    }

    async fn save_or_update_snapshot(&self, snapshot: &AccountStateSnapshot) -> Result<()> {
        Self::upsert(&mut self.rows(), snapshot);
        Ok(())
    }

    fn get_snapshot_positions(&self, snapshot_id: &str) -> Result<HashMap<String, Position>> {
        Ok(self
            .rows()
            .values()
            .flat_map(|by_date| by_date.values())
            .find(|snapshot| snapshot.id == snapshot_id)
            .map(|snapshot| snapshot.positions.clone())
            .unwrap_or_default())
    }

    fn get_snapshot_positions_batch(
        &self,
        snapshot_ids: &[String],
    ) -> Result<HashMap<String, HashMap<String, Position>>> {
        let mut result = HashMap::new();
        for snapshot_id in snapshot_ids {
            let positions = self.get_snapshot_positions(snapshot_id)?;
            if !positions.is_empty() {
                result.insert(snapshot_id.clone(), positions);
            }
        }
        Ok(result)
    }
}

// ---------------------------------------------------------------------------
// Valuations
// ---------------------------------------------------------------------------

type ValuationRows = HashMap<String, BTreeMap<NaiveDate, DailyAccountValuation>>;

/// Dense daily valuation store; every decimal is stored at `DECIMAL_PRECISION`
/// like the SQLite model does.
#[derive(Default)]
pub struct InMemoryValuationRepository {
    rows: Mutex<ValuationRows>,
}

impl InMemoryValuationRepository {
    fn stored(row: &DailyAccountValuation) -> DailyAccountValuation {
        let r = |value: Decimal| value.round_dp(DECIMAL_PRECISION);
        DailyAccountValuation {
            fx_rate_to_base: r(row.fx_rate_to_base),
            cash_balance: r(row.cash_balance),
            investment_market_value: r(row.investment_market_value),
            total_value: r(row.total_value),
            cost_basis: r(row.cost_basis),
            book_basis: r(row.book_basis),
            net_contribution: r(row.net_contribution),
            cash_balance_base: r(row.cash_balance_base),
            investment_market_value_base: r(row.investment_market_value_base),
            total_value_base: r(row.total_value_base),
            cost_basis_base: r(row.cost_basis_base),
            book_basis_base: r(row.book_basis_base),
            net_contribution_base: r(row.net_contribution_base),
            external_inflow_base: r(row.external_inflow_base),
            external_outflow_base: r(row.external_outflow_base),
            performance_eligible_value_base: r(row.performance_eligible_value_base),
            ..row.clone()
        }
    }

    fn rows(&self) -> std::sync::MutexGuard<'_, ValuationRows> {
        self.rows
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn upsert(rows: &mut ValuationRows, row: &DailyAccountValuation) {
        rows.entry(row.account_id.clone())
            .or_default()
            .insert(row.valuation_date, Self::stored(row));
    }
}

#[async_trait]
impl ValuationRepositoryTrait for InMemoryValuationRepository {
    async fn replace_valuations_for_account(
        &self,
        account_id: &str,
        since_date: Option<NaiveDate>,
        valuation_records: &[DailyAccountValuation],
    ) -> Result<()> {
        let mut rows = self.rows();
        match since_date {
            Some(since) => {
                if let Some(by_date) = rows.get_mut(account_id) {
                    by_date.retain(|date, _| *date < since);
                }
            }
            None => {
                rows.remove(account_id);
            }
        }
        for row in valuation_records {
            Self::upsert(&mut rows, row);
        }
        Ok(())
    }

    fn get_historical_valuations(
        &self,
        account_id: &str,
        start_date: Option<NaiveDate>,
        end_date: Option<NaiveDate>,
    ) -> Result<Vec<DailyAccountValuation>> {
        Ok(self
            .rows()
            .get(account_id)
            .map(|by_date| {
                by_date
                    .values()
                    .filter(|row| start_date.is_none_or(|start| row.valuation_date >= start))
                    .filter(|row| end_date.is_none_or(|end| row.valuation_date <= end))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default())
    }

    fn get_historical_valuations_for_accounts(
        &self,
        account_ids: &[String],
        start_date: Option<NaiveDate>,
        end_date: Option<NaiveDate>,
    ) -> Result<Vec<DailyAccountValuation>> {
        let mut rows: Vec<DailyAccountValuation> = account_ids
            .iter()
            .map(|account_id| self.get_historical_valuations(account_id, start_date, end_date))
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .flatten()
            .collect();
        rows.sort_by(|a, b| {
            a.valuation_date
                .cmp(&b.valuation_date)
                .then_with(|| a.account_id.cmp(&b.account_id))
        });
        Ok(rows)
    }

    async fn delete_valuations_for_account(
        &self,
        account_id: &str,
        since_date: Option<NaiveDate>,
    ) -> Result<()> {
        let mut rows = self.rows();
        match since_date {
            Some(since) => {
                if let Some(by_date) = rows.get_mut(account_id) {
                    by_date.retain(|date, _| *date < since);
                }
            }
            None => {
                rows.remove(account_id);
            }
        }
        Ok(())
    }

    fn get_latest_valuations(&self, account_ids: &[String]) -> Result<Vec<DailyAccountValuation>> {
        let rows = self.rows();
        Ok(account_ids
            .iter()
            .filter_map(|account_id| rows.get(account_id))
            .filter_map(|by_date| by_date.values().next_back().cloned())
            .collect())
    }

    fn get_valuations_on_date(
        &self,
        account_ids: &[String],
        date: NaiveDate,
    ) -> Result<Vec<DailyAccountValuation>> {
        let rows = self.rows();
        Ok(account_ids
            .iter()
            .filter_map(|account_id| rows.get(account_id))
            .filter_map(|by_date| by_date.get(&date).cloned())
            .collect())
    }

    fn get_accounts_with_negative_balance(
        &self,
        account_ids: &[String],
    ) -> Result<Vec<NegativeBalanceInfo>> {
        let rows = self.rows();
        Ok(account_ids
            .iter()
            .filter_map(|account_id| {
                rows.get(account_id)?
                    .values()
                    .find(|row| row.cash_balance < Decimal::ZERO || row.total_value < Decimal::ZERO)
                    .map(|row| NegativeBalanceInfo {
                        account_id: account_id.clone(),
                        first_negative_date: row.valuation_date,
                        cash_balance: row.cash_balance,
                        total_value: row.total_value,
                        account_currency: row.account_currency.clone(),
                    })
            })
            .collect())
    }
}

// ---------------------------------------------------------------------------
// Lots
// ---------------------------------------------------------------------------

/// Lot and disposal read models with the SQLite sync rules: open lots are
/// upserted and stale open rows removed, closures flip rows to closed with
/// zero remaining, unknown assets are dropped and unknown opening activities
/// (compiler-generated ids) are nulled.
pub struct InMemoryLotRepository {
    lots: Mutex<BTreeMap<String, LotRecord>>,
    disposals: Mutex<Vec<LotDisposal>>,
    failed_lot_read_accounts: HashSet<String>,
    activity_ids: HashSet<String>,
    asset_ids: HashSet<String>,
}

impl InMemoryLotRepository {
    pub fn new(activity_ids: HashSet<String>, asset_ids: HashSet<String>) -> Self {
        Self {
            lots: Mutex::new(BTreeMap::new()),
            disposals: Mutex::new(Vec::new()),
            failed_lot_read_accounts: HashSet::new(),
            activity_ids,
            asset_ids,
        }
    }

    /// Makes historical lot reads fail for one account without failing its disposal reads.
    pub fn with_failed_lot_reads(mut self, account_id: &str) -> Self {
        self.failed_lot_read_accounts.insert(account_id.to_string());
        self
    }

    fn lots(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, LotRecord>> {
        self.lots
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn disposals(&self) -> std::sync::MutexGuard<'_, Vec<LotDisposal>> {
        self.disposals
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn normalize(&self, mut lot: LotRecord) -> Option<LotRecord> {
        if !self.asset_ids.contains(&lot.asset_id) {
            return None;
        }
        if lot
            .open_activity_id
            .as_deref()
            .is_some_and(|id| !self.activity_ids.contains(id))
        {
            lot.open_activity_id = None;
        }
        Some(lot)
    }

    fn sorted(mut lots: Vec<LotRecord>) -> Vec<LotRecord> {
        lots.sort_by(|a, b| a.open_date.cmp(&b.open_date).then_with(|| a.id.cmp(&b.id)));
        lots
    }
}

#[async_trait]
impl LotRepositoryTrait for InMemoryLotRepository {
    async fn replace_lots_for_account(&self, account_id: &str, lots: &[LotRecord]) -> Result<()> {
        let mut store = self.lots();
        store.retain(|_, lot| lot.account_id != account_id);
        for lot in lots {
            if let Some(lot) = self.normalize(lot.clone()) {
                store.insert(lot.id.clone(), lot);
            }
        }
        Ok(())
    }

    async fn get_open_lots_for_account(&self, account_id: &str) -> Result<Vec<LotRecord>> {
        Ok(Self::sorted(
            self.lots()
                .values()
                .filter(|lot| lot.account_id == account_id && !lot.is_closed)
                .cloned()
                .collect(),
        ))
    }

    async fn get_all_open_lots(&self) -> Result<Vec<LotRecord>> {
        Ok(Self::sorted(
            self.lots()
                .values()
                .filter(|lot| !lot.is_closed)
                .cloned()
                .collect(),
        ))
    }

    /// Returns historical lots unless this fixture explicitly fails the account's lot reads.
    async fn get_all_lots_for_account(&self, account_id: &str) -> Result<Vec<LotRecord>> {
        if self.failed_lot_read_accounts.contains(account_id) {
            return Err(Error::Repository("injected lot read failure".to_string()));
        }
        Ok(Self::sorted(
            self.lots()
                .values()
                .filter(|lot| lot.account_id == account_id)
                .cloned()
                .collect(),
        ))
    }

    async fn get_lots_for_asset(&self, asset_id: &str) -> Result<Vec<LotRecord>> {
        Ok(Self::sorted(
            self.lots()
                .values()
                .filter(|lot| lot.asset_id == asset_id)
                .cloned()
                .collect(),
        ))
    }

    async fn get_asset_lot_view(
        &self,
        _asset_id: &str,
        _include_snapshot_positions: bool,
    ) -> Result<Vec<AssetLotView>> {
        not_needed!("LotRepositoryTrait::get_asset_lot_view")
    }

    async fn get_all_lots(&self) -> Result<Vec<LotRecord>> {
        Ok(Self::sorted(self.lots().values().cloned().collect()))
    }

    async fn sync_lot_disposals_for_account(
        &self,
        account_id: &str,
        affected_activity_ids: &[String],
        disposals: &[LotDisposal],
        replace_all: bool,
    ) -> Result<()> {
        let mut store = self.disposals();
        if replace_all {
            store.retain(|disposal| disposal.account_id != account_id);
        } else if !affected_activity_ids.is_empty() {
            store.retain(|disposal| {
                disposal.account_id != account_id
                    || !affected_activity_ids.contains(&disposal.disposal_activity_id)
            });
        }
        store.extend(disposals.iter().cloned());
        Ok(())
    }

    async fn get_lot_disposals_for_account(&self, account_id: &str) -> Result<Vec<LotDisposal>> {
        let mut rows: Vec<LotDisposal> = self
            .disposals()
            .iter()
            .filter(|disposal| disposal.account_id == account_id)
            .cloned()
            .collect();
        rows.sort_by(|a, b| {
            a.disposal_date
                .cmp(&b.disposal_date)
                .then_with(|| a.disposal_activity_id.cmp(&b.disposal_activity_id))
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(rows)
    }

    fn get_lot_disposals_for_accounts_in_date_range_sync(
        &self,
        account_ids: &[String],
        start_date_exclusive: NaiveDate,
        end_date_inclusive: NaiveDate,
    ) -> Result<Vec<LotDisposal>> {
        let mut rows: Vec<LotDisposal> = self
            .disposals()
            .iter()
            .filter(|disposal| account_ids.contains(&disposal.account_id))
            .filter(|disposal| {
                NaiveDate::parse_from_str(&disposal.disposal_date, "%Y-%m-%d")
                    .is_ok_and(|date| date > start_date_exclusive && date <= end_date_inclusive)
            })
            .cloned()
            .collect();
        rows.sort_by(|a, b| {
            a.disposal_date
                .cmp(&b.disposal_date)
                .then_with(|| a.disposal_activity_id.cmp(&b.disposal_activity_id))
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(rows)
    }

    async fn get_open_position_quantities(&self) -> Result<HashMap<String, Decimal>> {
        let mut quantities: HashMap<String, Decimal> = HashMap::new();
        for lot in self.lots().values().filter(|lot| !lot.is_closed) {
            let remaining = Decimal::from_str(&lot.remaining_quantity).unwrap_or_default();
            let split_ratio = Decimal::from_str(&lot.split_ratio)
                .ok()
                .filter(|ratio| !ratio.is_zero())
                .unwrap_or(Decimal::ONE);
            *quantities.entry(lot.asset_id.clone()).or_default() += remaining * split_ratio;
        }
        Ok(quantities)
    }

    fn count_lots(&self) -> Result<i64> {
        Ok(self.lots().len() as i64)
    }
}

// ---------------------------------------------------------------------------
// Quotes
// ---------------------------------------------------------------------------

/// Quote service over fixture observations. Implements the sparse reads the
/// valuation path uses (in-range keyframes plus one pre-range seed per asset)
/// and the latest-on-or-before lookups. Sync is recorded without using a provider.
pub struct InMemoryQuoteService {
    quotes_by_asset: RwLock<HashMap<String, Vec<Quote>>>,
    assets: HashMap<String, Asset>,
    symbol_fetches: Mutex<Vec<String>>,
    sync_calls: AtomicUsize,
    fail_stored_daily_quotes: AtomicBool,
    pub dividends: Vec<AssetDividends>,
}

impl InMemoryQuoteService {
    /// Persisted quotes of one asset inside the range plus one pre-range seed.
    fn sparse_quotes_for_asset(
        &self,
        asset_id: &str,
        start: NaiveDate,
        end: NaiveDate,
    ) -> Vec<Quote> {
        let mut quotes: Vec<Quote> = self
            .series(asset_id)
            .iter()
            .filter(|quote| {
                let day = quote.timestamp.date_naive();
                day >= start && day <= end
            })
            .cloned()
            .map(|quote| self.reconciled(quote))
            .collect();
        if let Some(seed_day) = start.checked_sub_signed(Duration::days(1)) {
            quotes.extend(self.latest_on_or_before(asset_id, seed_day));
        }
        quotes.sort_by_key(|quote| quote.timestamp);
        quotes.dedup_by(|left, right| left.timestamp.date_naive() == right.timestamp.date_naive());
        quotes
    }

    pub fn new(quotes: Vec<Quote>, assets: Vec<Asset>) -> Self {
        let service = Self {
            quotes_by_asset: RwLock::new(HashMap::new()),
            assets: assets
                .into_iter()
                .map(|asset| (asset.id.clone(), asset))
                .collect(),
            symbol_fetches: Mutex::default(),
            sync_calls: AtomicUsize::default(),
            fail_stored_daily_quotes: AtomicBool::default(),
            dividends: Vec::new(),
        };
        service.add_quotes(quotes);
        service
    }

    /// Adds observations, replacing any existing one for the same asset and day.
    pub fn add_quotes(&self, quotes: Vec<Quote>) {
        let mut store = self
            .quotes_by_asset
            .write()
            .unwrap_or_else(|p| p.into_inner());
        for quote in quotes {
            let series = store.entry(quote.asset_id.clone()).or_default();
            series
                .retain(|existing| existing.timestamp.date_naive() != quote.timestamp.date_naive());
            series.push(quote);
            series.sort_by_key(|quote| quote.timestamp);
        }
    }

    pub fn all_quotes(&self) -> Vec<Quote> {
        self.quotes_by_asset
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .values()
            .flatten()
            .cloned()
            .collect()
    }

    pub fn take_symbol_fetches(&self) -> Vec<String> {
        std::mem::take(
            &mut *self
                .symbol_fetches
                .lock()
                .unwrap_or_else(|p| p.into_inner()),
        )
    }

    pub fn fail_next_stored_daily_quotes(&self) {
        self.fail_stored_daily_quotes.store(true, Ordering::Relaxed);
    }

    pub fn sync_calls(&self) -> usize {
        self.sync_calls.load(Ordering::Relaxed)
    }

    fn series(&self, asset_id: &str) -> Vec<Quote> {
        self.quotes_by_asset
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .get(asset_id)
            .cloned()
            .unwrap_or_default()
    }

    fn latest_on_or_before(&self, asset_id: &str, day: NaiveDate) -> Option<Quote> {
        self.series(asset_id)
            .iter()
            .rev()
            .find(|quote| quote.timestamp.date_naive() <= day)
            .cloned()
            .map(|quote| self.reconciled(quote))
    }

    /// Mirrors `reconcile_quote_currency`: a minor-unit asset code wins over a
    /// major-unit quote code for the same currency; everything else stands.
    fn reconciled(&self, mut quote: Quote) -> Quote {
        if let Some(asset) = self.assets.get(&quote.asset_id) {
            let asset_ccy = asset.quote_ccy.as_str();
            let quote_ccy = quote.currency.as_str();
            let same_major = !asset_ccy.is_empty()
                && !quote_ccy.is_empty()
                && asset_ccy != quote_ccy
                && normalize_currency_code(asset_ccy) == normalize_currency_code(quote_ccy);
            if same_major
                && get_normalization_rule(asset_ccy).is_some()
                && get_normalization_rule(quote_ccy).is_none()
            {
                quote.currency = asset_ccy.to_string();
            }
        }
        quote
    }
}

#[async_trait]
impl QuoteServiceTrait for InMemoryQuoteService {
    fn get_asset_dividends(&self, asset_ids: &[String]) -> Result<Vec<AssetDividends>> {
        Ok(self
            .dividends
            .iter()
            .filter(|kept| asset_ids.contains(&kept.asset_id))
            .cloned()
            .collect())
    }

    fn get_latest_quote(&self, symbol: &str) -> Result<Quote> {
        self.series(symbol)
            .last()
            .cloned()
            .map(|quote| self.reconciled(quote))
            .ok_or_else(|| not_found(format!("quote for {symbol}")))
    }

    fn get_latest_quotes(&self, symbols: &[String]) -> Result<HashMap<String, Quote>> {
        Ok(symbols
            .iter()
            .filter_map(|symbol| {
                self.get_latest_quote(symbol)
                    .ok()
                    .map(|q| (symbol.clone(), q))
            })
            .collect())
    }

    fn get_latest_quotes_as_of(
        &self,
        symbols: &[String],
        as_of: NaiveDate,
    ) -> Result<HashMap<String, Quote>> {
        Ok(symbols
            .iter()
            .filter_map(|symbol| {
                self.latest_on_or_before(symbol, as_of)
                    .map(|quote| (symbol.clone(), quote))
            })
            .collect())
    }

    fn get_quote_bounds_for_assets(
        &self,
        asset_ids: &[String],
    ) -> Result<HashMap<String, (NaiveDate, NaiveDate)>> {
        Ok(asset_ids
            .iter()
            .filter_map(|asset_id| {
                let series = self.series(asset_id);
                let day = |quote: &Quote| quote.timestamp.date_naive();
                Some((
                    asset_id.clone(),
                    (series.first().map(day)?, series.last().map(day)?),
                ))
            })
            .collect())
    }

    fn get_sparse_asset_market_facts(
        &self,
        requests: &[(String, NaiveDate)],
    ) -> Result<SparseAssetMarketFacts> {
        let mut facts = SparseAssetMarketFacts::default();
        for (asset_id, day) in requests {
            if asset_id.is_empty() {
                continue;
            }
            if let Some(asset) = self.assets.get(asset_id) {
                facts
                    .assets_by_id
                    .entry(asset_id.clone())
                    .or_insert_with(|| asset.clone());
            }
            if let Some(mut quote) = self.latest_on_or_before(asset_id, *day) {
                // The store stamps the requested day, not the observation day.
                quote.timestamp = midnight_utc(*day);
                facts
                    .quotes_by_request
                    .insert((asset_id.clone(), *day), quote);
            }
        }
        Ok(facts)
    }

    fn get_latest_quotes_snapshot(
        &self,
        _asset_ids: &[String],
    ) -> Result<HashMap<String, LatestQuoteSnapshot>> {
        not_needed!("QuoteServiceTrait::get_latest_quotes_snapshot")
    }

    fn get_latest_quotes_pair(
        &self,
        symbols: &[String],
    ) -> Result<HashMap<String, LatestQuotePair>> {
        Ok(symbols
            .iter()
            .filter_map(|symbol| {
                let series = self.series(symbol);
                let mut quotes = series.into_iter().rev();
                let latest = self.reconciled(quotes.next()?);
                let previous = quotes.next().map(|quote| self.reconciled(quote));
                Some((symbol.clone(), LatestQuotePair { latest, previous }))
            })
            .collect())
    }

    fn get_historical_quotes(&self, symbol: &str) -> Result<Vec<Quote>> {
        Ok(self
            .series(symbol)
            .iter()
            .cloned()
            .map(|quote| self.reconciled(quote))
            .collect())
    }

    fn get_stored_daily_quotes(
        &self,
        asset_id: &str,
        start: NaiveDate,
        end: NaiveDate,
    ) -> Result<Vec<Quote>> {
        if self.fail_stored_daily_quotes.swap(false, Ordering::Relaxed) {
            return Err(Error::Database(DatabaseError::QueryFailed(
                "synthetic stored quote read failure".into(),
            )));
        }
        Ok(self
            .series(asset_id)
            .into_iter()
            .filter(|quote| (start..=end).contains(&quote.timestamp.date_naive()))
            .collect())
    }

    fn get_all_historical_quotes(&self) -> Result<HashMap<String, Vec<(NaiveDate, Quote)>>> {
        let store = self
            .quotes_by_asset
            .read()
            .unwrap_or_else(|p| p.into_inner());
        Ok(store
            .iter()
            .map(|(asset_id, series)| {
                (
                    asset_id.clone(),
                    series
                        .iter()
                        .cloned()
                        .map(|quote| (quote.timestamp.date_naive(), self.reconciled(quote)))
                        .collect(),
                )
            })
            .collect())
    }

    fn get_quotes_in_range(
        &self,
        symbols: &HashSet<String>,
        start: NaiveDate,
        end: NaiveDate,
    ) -> Result<Vec<Quote>> {
        let mut symbols: Vec<&String> = symbols.iter().collect();
        symbols.sort();
        Ok(symbols
            .into_iter()
            .flat_map(|symbol| self.series(symbol))
            .filter(|quote| {
                let day = quote.timestamp.date_naive();
                day >= start && day <= end
            })
            .map(|quote| self.reconciled(quote))
            .collect())
    }

    fn get_sparse_quotes_in_range(
        &self,
        symbols: &HashSet<String>,
        start: NaiveDate,
        end: NaiveDate,
    ) -> Result<Vec<Quote>> {
        let mut quotes = Vec::new();
        for symbol in symbols {
            quotes.extend(self.sparse_quotes_for_asset(symbol, start, end));
        }
        Ok(quotes)
    }

    fn get_quotes_in_range_filled(
        &self,
        symbols: &HashSet<String>,
        start: NaiveDate,
        end: NaiveDate,
    ) -> Result<Vec<Quote>> {
        let mut symbols: Vec<&String> = symbols.iter().collect();
        symbols.sort();
        let mut filled = Vec::new();
        for symbol in symbols {
            let mut day = start;
            while day <= end {
                if let Some(mut quote) = self.latest_on_or_before(symbol, day) {
                    quote.timestamp = midnight_utc(day);
                    filled.push(quote);
                }
                day = day.succ_opt().expect("date range");
            }
        }
        Ok(filled)
    }

    async fn get_daily_quotes(
        &self,
        _asset_ids: &HashSet<String>,
        _start: NaiveDate,
        _end: NaiveDate,
    ) -> Result<HashMap<NaiveDate, HashMap<String, Quote>>> {
        not_needed!("QuoteServiceTrait::get_daily_quotes")
    }

    async fn add_quote(&self, _quote: &Quote) -> Result<Quote> {
        not_needed!("QuoteServiceTrait::add_quote")
    }

    async fn update_quote(&self, quote: Quote) -> Result<Quote> {
        self.add_quotes(vec![quote.clone()]);
        Ok(quote)
    }

    async fn delete_quote(&self, _quote_id: &str) -> Result<()> {
        not_needed!("QuoteServiceTrait::delete_quote")
    }

    async fn bulk_upsert_quotes(&self, _quotes: Vec<Quote>) -> Result<usize> {
        not_needed!("QuoteServiceTrait::bulk_upsert_quotes")
    }

    async fn search_symbol(&self, _query: &str) -> Result<Vec<SymbolSearchResult>> {
        not_needed!("QuoteServiceTrait::search_symbol")
    }

    async fn search_symbol_with_currency(
        &self,
        _query: &str,
        _account_currency: Option<&str>,
    ) -> Result<Vec<SymbolSearchResult>> {
        not_needed!("QuoteServiceTrait::search_symbol_with_currency")
    }

    async fn get_asset_profile(&self, _asset: &Asset) -> Result<ProviderProfile> {
        not_needed!("QuoteServiceTrait::get_asset_profile")
    }

    async fn fetch_quotes_from_provider(
        &self,
        _asset_id: &str,
        _start: NaiveDate,
        _end: NaiveDate,
    ) -> Result<Vec<Quote>> {
        not_needed!("QuoteServiceTrait::fetch_quotes_from_provider")
    }

    /// The stored quotes of an asset over the range: no provider here.
    async fn fetch_quotes_for_symbol(
        &self,
        asset_id: &str,
        _currency: &str,
        start: NaiveDate,
        end: NaiveDate,
    ) -> Result<Vec<Quote>> {
        self.symbol_fetches
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(asset_id.to_string());
        self.get_quotes_in_range(&HashSet::from([asset_id.to_string()]), start, end)
    }

    async fn sync(&self, _mode: SyncMode, _asset_ids: Option<Vec<String>>) -> Result<SyncResult> {
        self.sync_calls.fetch_add(1, Ordering::Relaxed);
        Ok(SyncResult::default())
    }

    async fn resync(&self, _asset_ids: Option<Vec<String>>) -> Result<SyncResult> {
        not_needed!("QuoteServiceTrait::resync")
    }

    async fn refresh_sync_state(&self) -> Result<()> {
        not_needed!("QuoteServiceTrait::refresh_sync_state")
    }

    fn get_sync_plan(&self) -> Result<Vec<SymbolSyncPlan>> {
        not_needed!("QuoteServiceTrait::get_sync_plan")
    }

    async fn handle_activity_created(
        &self,
        _symbol: &str,
        _activity_date: NaiveDate,
    ) -> Result<()> {
        not_needed!("QuoteServiceTrait::handle_activity_created")
    }

    async fn handle_activity_deleted(&self, _symbol: &str) -> Result<()> {
        not_needed!("QuoteServiceTrait::handle_activity_deleted")
    }

    async fn delete_sync_state(&self, _symbol: &str) -> Result<()> {
        not_needed!("QuoteServiceTrait::delete_sync_state")
    }

    fn get_symbols_needing_sync(&self) -> Result<Vec<QuoteSyncState>> {
        not_needed!("QuoteServiceTrait::get_symbols_needing_sync")
    }

    fn get_sync_state(&self, _symbol: &str) -> Result<Option<QuoteSyncState>> {
        not_needed!("QuoteServiceTrait::get_sync_state")
    }

    async fn mark_profile_enriched(&self, _symbol: &str) -> Result<()> {
        not_needed!("QuoteServiceTrait::mark_profile_enriched")
    }

    fn get_assets_needing_profile_enrichment(&self) -> Result<Vec<QuoteSyncState>> {
        not_needed!("QuoteServiceTrait::get_assets_needing_profile_enrichment")
    }

    fn get_sync_states_with_errors(&self) -> Result<Vec<QuoteSyncState>> {
        // This fixture stores quotes directly; no provider sync has run.
        Ok(Vec::new())
    }

    async fn reset_sync_errors(&self, _asset_ids: &[String]) -> Result<()> {
        not_needed!("QuoteServiceTrait::reset_sync_errors")
    }

    async fn reset_sync_state_for_profile_change(&self, _asset_id: &str) -> Result<()> {
        not_needed!("QuoteServiceTrait::reset_sync_state_for_profile_change")
    }

    async fn update_position_status_from_holdings(
        &self,
        _current_holdings: &HashMap<String, Decimal>,
    ) -> Result<()> {
        // Quote-sync planning state is irrelevant to the calculation path.
        Ok(())
    }

    async fn get_providers_info(&self) -> Result<Vec<ProviderInfo>> {
        not_needed!("QuoteServiceTrait::get_providers_info")
    }

    async fn update_provider_settings(
        &self,
        _provider_id: &str,
        _priority: i32,
        _enabled: bool,
    ) -> Result<()> {
        not_needed!("QuoteServiceTrait::update_provider_settings")
    }

    async fn check_quotes_import(
        &self,
        _content: &[u8],
        _has_header_row: bool,
    ) -> Result<Vec<QuoteImport>> {
        not_needed!("QuoteServiceTrait::check_quotes_import")
    }

    async fn import_quotes(
        &self,
        _quotes: Vec<QuoteImport>,
        _overwrite: bool,
    ) -> Result<Vec<QuoteImport>> {
        not_needed!("QuoteServiceTrait::import_quotes")
    }
}

// ---------------------------------------------------------------------------
// FX rates
// ---------------------------------------------------------------------------

/// FX observation store behind the real `FxService`, so the legacy resolution
/// ladder (converter, inverse, latest-of-any-date fallback) is captured as is.
pub struct InMemoryFxRepository {
    rates: RwLock<Vec<ExchangeRate>>,
}

impl InMemoryFxRepository {
    pub fn new(rates: Vec<ExchangeRate>) -> Self {
        let repository = Self {
            rates: RwLock::new(Vec::new()),
        };
        repository.add_rates(rates);
        repository
    }

    /// Adds observations; the `FxService` converter must be re-initialized
    /// afterwards (the hosts do that at the start of every job).
    pub fn add_rates(&self, rates: Vec<ExchangeRate>) {
        let mut store = self.rates.write().unwrap_or_else(|p| p.into_inner());
        store.extend(rates);
        store.sort_by_key(|rate| rate.timestamp);
    }

    pub fn all_rates(&self) -> Vec<ExchangeRate> {
        self.rates.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    pub fn clear_rates(&self) {
        self.rates.write().unwrap().clear();
    }

    fn latest(&self, from: &str, to: &str) -> Option<ExchangeRate> {
        self.rates
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .rev()
            .find(|rate| rate.from_currency == from && rate.to_currency == to)
            .cloned()
    }

    fn pair_from_symbol(symbol: &str) -> Option<(String, String)> {
        let raw = symbol.strip_prefix("FX:").unwrap_or(symbol);
        if let Some((from, to)) = raw.split_once('/').or_else(|| raw.split_once(':')) {
            return Some((from.to_string(), to.to_string()));
        }
        (raw.len() == 6).then(|| (raw[..3].to_string(), raw[3..].to_string()))
    }
}

#[async_trait]
impl FxRepositoryTrait for InMemoryFxRepository {
    fn get_latest_exchange_rates(&self) -> Result<Vec<ExchangeRate>> {
        let mut latest: BTreeMap<(String, String), ExchangeRate> = BTreeMap::new();
        for rate in self.all_rates().iter() {
            latest.insert(
                (rate.from_currency.clone(), rate.to_currency.clone()),
                rate.clone(),
            );
        }
        Ok(latest.into_values().collect())
    }

    fn get_historical_exchange_rates(&self) -> Result<Vec<ExchangeRate>> {
        Ok(self.all_rates())
    }

    fn get_latest_exchange_rate(&self, from: &str, to: &str) -> Result<Option<ExchangeRate>> {
        Ok(self.latest(from, to))
    }

    fn get_latest_exchange_rate_by_symbol(&self, symbol: &str) -> Result<Option<ExchangeRate>> {
        Ok(Self::pair_from_symbol(symbol).and_then(|(from, to)| self.latest(&from, &to)))
    }

    fn get_historical_quotes(
        &self,
        _symbol: &str,
        _start_date: NaiveDateTime,
        _end_date: NaiveDateTime,
    ) -> Result<Vec<Quote>> {
        not_needed!("FxRepositoryTrait::get_historical_quotes")
    }

    async fn add_quote(
        &self,
        _symbol: String,
        _date: String,
        _rate: Decimal,
        _source: String,
    ) -> Result<Quote> {
        not_needed!("FxRepositoryTrait::add_quote")
    }

    async fn save_exchange_rate(&self, _rate: ExchangeRate) -> Result<ExchangeRate> {
        not_needed!("FxRepositoryTrait::save_exchange_rate")
    }

    async fn update_exchange_rate(&self, _rate: &ExchangeRate) -> Result<ExchangeRate> {
        not_needed!("FxRepositoryTrait::update_exchange_rate")
    }

    async fn delete_exchange_rate(&self, _rate_id: &str) -> Result<()> {
        not_needed!("FxRepositoryTrait::delete_exchange_rate")
    }

    async fn create_fx_asset(
        &self,
        _from_currency: &str,
        _to_currency: &str,
        _source: &str,
    ) -> Result<String> {
        not_needed!("FxRepositoryTrait::create_fx_asset")
    }
}

#[allow(dead_code)]
fn _assert_instrument_type_in_scope(_: Option<InstrumentType>) {}

// ------------------------------------------------------------ projections

use crate::portfolio::projection::{
    ActivityIssue, MarkerScope, ProjectionMarker, ProjectionStoreTrait, RunCompletion, WindowRows,
    GENESIS,
};
use std::sync::Arc;

#[derive(Debug, Clone, Default)]
struct MarkerRow {
    dirty_from: Option<NaiveDate>,
    version: i64,
    activity_issues: Vec<ActivityIssue>,
    failed_version: Option<i64>,
}

/// Projection store over the other doubles (not transactional; tests only).
/// The SQLite store's markers come from triggers; here tests `mark` what
/// they change in the doubles.
pub struct InMemoryProjectionStore {
    markers: RwLock<BTreeMap<String, MarkerRow>>,
    valued: RwLock<HashSet<String>>,
    /// Number of upcoming writes that fail (retry tests).
    failures_to_inject: std::sync::atomic::AtomicUsize,
    /// Fail the final commit after the window snapshots have been saved.
    fail_completion: std::sync::atomic::AtomicBool,
    completion_pause: Mutex<Option<Arc<ProjectionCompletionPause>>>,
    snapshots: Arc<dyn SnapshotRepositoryTrait>,
    lots: Arc<dyn LotRepositoryTrait>,
    valuations: Arc<dyn ValuationRepositoryTrait>,
    holdings_sources: RwLock<Option<InMemoryHoldingsSources>>,
    holdings_read_count: std::sync::atomic::AtomicUsize,
}

pub struct InMemoryHoldingsSources {
    pub accounts: Arc<dyn crate::accounts::AccountRepositoryTrait>,
    pub activities: Arc<dyn crate::activities::ActivityRepositoryTrait>,
    pub assets: Arc<dyn crate::assets::AssetRepositoryTrait>,
    pub fx: Arc<dyn crate::fx::FxRepositoryTrait>,
    pub base_currency: Arc<RwLock<String>>,
    pub timezone: Arc<RwLock<String>>,
}

/// A deterministic reader/writer interleaving at the existing publication boundary.
pub struct ProjectionCompletionPause {
    entered: tokio::sync::Notify,
    resume: tokio::sync::Notify,
}

impl ProjectionCompletionPause {
    pub async fn wait_until_entered(&self) {
        self.entered.notified().await;
    }

    pub fn resume(&self) {
        self.resume.notify_one();
    }
}

impl InMemoryProjectionStore {
    /// Starts like a migrated database: everything stale.
    pub fn new(
        snapshots: Arc<dyn SnapshotRepositoryTrait>,
        lots: Arc<dyn LotRepositoryTrait>,
        valuations: Arc<dyn ValuationRepositoryTrait>,
    ) -> Self {
        let store = Self {
            markers: RwLock::new(BTreeMap::new()),
            valued: RwLock::new(HashSet::new()),
            failures_to_inject: std::sync::atomic::AtomicUsize::new(0),
            fail_completion: std::sync::atomic::AtomicBool::new(false),
            completion_pause: Mutex::new(None),
            snapshots,
            lots,
            valuations,
            holdings_sources: RwLock::new(None),
            holdings_read_count: std::sync::atomic::AtomicUsize::new(0),
        };
        store.mark(MarkerScope::All, GENESIS);
        store
    }

    /// Makes the next `count` writes fail with a storage error.
    pub fn set_holdings_sources(&self, sources: InMemoryHoldingsSources) {
        *self.holdings_sources.write().unwrap() = Some(sources);
    }

    pub fn holdings_read_count(&self) -> usize {
        self.holdings_read_count
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Makes the next `count` writes fail with a storage error.
    pub fn fail_next_persists(&self, count: usize) {
        self.failures_to_inject
            .store(count, std::sync::atomic::Ordering::SeqCst);
    }

    /// Fails the next final commit, leaving earlier window writes intact.
    pub fn fail_next_completion(&self) {
        self.fail_completion
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn pause_next_completion(&self) -> Arc<ProjectionCompletionPause> {
        let pause = Arc::new(ProjectionCompletionPause {
            entered: tokio::sync::Notify::new(),
            resume: tokio::sync::Notify::new(),
        });
        *self.completion_pause.lock().unwrap() = Some(pause.clone());
        pause
    }

    /// What a SQLite trigger records for a fact change.
    pub fn mark(&self, scope: MarkerScope, from: NaiveDate) {
        let mut markers = self.markers.write().unwrap_or_else(|p| p.into_inner());
        let row = markers.entry(scope.key()).or_default();
        row.dirty_from = Some(row.dirty_from.map_or(from, |day| day.min(from)));
        row.version += 1;
    }

    fn injected_failure(&self) -> Result<()> {
        use std::sync::atomic::Ordering;
        let pending = self.failures_to_inject.load(Ordering::SeqCst);
        if pending > 0 {
            self.failures_to_inject.store(pending - 1, Ordering::SeqCst);
            return Err(crate::Error::Unexpected(
                "injected projection persist failure".to_string(),
            ));
        }
        Ok(())
    }
}

fn in_window(day: NaiveDate, start: NaiveDate, end: Option<NaiveDate>) -> bool {
    day >= start && end.is_none_or(|end| day <= end)
}

#[async_trait]
impl ProjectionStoreTrait for InMemoryProjectionStore {
    async fn ensure_calculation_markers(
        &self,
        accounts: &[(String, NaiveDate)],
    ) -> Result<Vec<ProjectionMarker>> {
        let mut markers = self.markers.write().unwrap();
        let mut added = Vec::new();
        for (account, from) in accounts {
            let row = markers.entry(account.clone()).or_default();
            if row.dirty_from.is_some() {
                row.failed_version = None;
                continue;
            }
            row.dirty_from = Some(*from);
            row.version += 1;
            added.push(ProjectionMarker {
                scope: MarkerScope::Account(account.clone()),
                dirty_from: *from,
                version: row.version,
            });
        }
        Ok(added)
    }

    async fn record_failed_calculations(&self, attempted: &[ProjectionMarker]) -> Result<()> {
        let mut rows = self.markers.write().unwrap();
        for marker in attempted {
            if let Some(row) = rows
                .get_mut(&marker.scope.key())
                .filter(|row| row.version == marker.version && row.dirty_from.is_some())
            {
                row.failed_version = Some(marker.version);
            }
        }
        Ok(())
    }

    fn holdings_read(
        &self,
        requested: &[String],
        day: NaiveDate,
        detail_asset: Option<&str>,
    ) -> Result<crate::portfolio::holdings::HoldingsRead> {
        use crate::portfolio::holdings::HoldingsRead;
        self.holdings_read_count
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let sources = self.holdings_sources.read().unwrap();
        let sources = sources
            .as_ref()
            .expect("holdings fixture sources configured");
        let accounts = sources.accounts.list(None, None, None)?;
        let ids: Vec<String> = accounts.iter().map(|a| a.id.clone()).collect();
        let activities = sources.activities.get_activities_by_account_ids(&ids)?;
        let mut snapshots = HashMap::new();
        for account in accounts.iter().filter(|a| requested.contains(&a.id)) {
            if let Some(snapshot) = self
                .snapshots
                .get_snapshots_by_account(&account.id, None, Some(day))?
                .into_iter()
                .filter(|s| HoldingsRead::reads_snapshot(account, s))
                .max_by_key(|s| s.snapshot_date)
            {
                snapshots.insert(account.id.clone(), snapshot);
            }
        }
        let asset_ids: Vec<String> = activities
            .iter()
            .filter_map(|a| a.asset_id.clone())
            .chain(snapshots.values().flat_map(|s| s.positions.keys().cloned()))
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        let mut lots = Vec::new();
        let mut accounts_with_open_lots = HashSet::new();
        let mut disposals = Vec::new();
        for id in requested {
            let open = tokio::runtime::Handle::current()
                .block_on(self.lots.get_open_lots_for_account(id))?;
            if !open.is_empty() {
                accounts_with_open_lots.insert(id.clone());
            }
            lots.extend(
                open.into_iter()
                    .filter(|lot| detail_asset == Some(lot.asset_id.as_str())),
            );
            disposals.extend(
                tokio::runtime::Handle::current()
                    .block_on(self.lots.get_lot_disposals_for_account(id))?,
            );
        }
        let base_currency = sources.base_currency.read().unwrap().clone();
        let timezone = sources.timezone.read().unwrap().clone();
        let failed_accounts = self
            .markers
            .read()
            .unwrap()
            .iter()
            .filter(|(_, row)| row.failed_version == Some(row.version) && row.dirty_from.is_some())
            .map(|(scope, _)| scope.clone())
            .collect();
        Ok(HoldingsRead {
            failed_accounts,
            day,
            accounts,
            snapshots,
            activities,
            lots,
            disposals,
            accounts_with_open_lots,
            unavailable_accounts: HashSet::new(),
            assets: sources
                .assets
                .list_by_asset_ids(&asset_ids)?
                .into_iter()
                .map(|a| (a.id.clone(), a))
                .collect(),
            fx_rates: sources.fx.get_historical_exchange_rates()?,
            markers: self.pending_markers()?,
            issues: self.activity_issues(&ids)?,
            last_valued: self
                .last_valued_days()?
                .into_iter()
                .filter(|(account, _)| requested.contains(account))
                .collect(),
            base_currency,
            timezone,
        })
    }

    fn pending_markers(&self) -> Result<Vec<ProjectionMarker>> {
        let markers = self.markers.read().unwrap_or_else(|p| p.into_inner());
        Ok(markers
            .iter()
            .filter_map(|(key, row)| {
                Some(ProjectionMarker {
                    scope: MarkerScope::parse(key),
                    dirty_from: row.dirty_from?,
                    version: row.version,
                })
            })
            .collect())
    }

    fn last_valued_days(&self) -> Result<HashMap<String, NaiveDate>> {
        let valued: Vec<String> = self
            .valued
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .cloned()
            .collect();
        let mut days = HashMap::new();
        for account in valued {
            if let Some(last) = self
                .valuations
                .get_historical_valuations(&account, None, None)?
                .iter()
                .map(|v| v.valuation_date)
                .max()
            {
                days.insert(account, last);
            }
        }
        Ok(days)
    }

    fn activity_issues(&self, account_ids: &[String]) -> Result<Vec<ActivityIssue>> {
        let markers = self.markers.read().unwrap_or_else(|p| p.into_inner());
        Ok(account_ids
            .iter()
            .filter_map(|id| markers.get(id))
            .flat_map(|row| row.activity_issues.clone())
            .collect())
    }

    async fn write_window(&self, rows: Vec<WindowRows>) -> Result<()> {
        self.injected_failure()?;
        for window in rows {
            let account = window.account_id.clone();
            if let Some(snapshots) = &window.snapshots {
                let stale: Vec<NaiveDate> = self
                    .snapshots
                    .get_snapshots_by_account(&account, None, None)?
                    .into_iter()
                    .filter(|s| {
                        s.source == SnapshotSource::Calculated
                            && in_window(s.snapshot_date, window.start, window.end)
                    })
                    .map(|s| s.snapshot_date)
                    .collect();
                self.snapshots
                    .delete_snapshots_for_account_and_dates(&account, &stale)
                    .await?;
                self.snapshots.save_snapshots(snapshots).await?;
            }
            let mut kept: Vec<_> = self
                .valuations
                .get_historical_valuations(&account, None, None)?
                .into_iter()
                .filter(|v| !in_window(v.valuation_date, window.start, window.end))
                .collect();
            kept.extend(window.valuations);
            self.valuations
                .replace_valuations_for_account(&account, None, &kept)
                .await?;
            self.valued
                .write()
                .unwrap_or_else(|p| p.into_inner())
                .insert(account);
        }
        Ok(())
    }

    async fn complete_run(&self, completion: RunCompletion) -> Result<()> {
        let pause = self.completion_pause.lock().unwrap().take();
        if let Some(pause) = pause {
            pause.entered.notify_one();
            pause.resume.notified().await;
        }
        if self
            .fail_completion
            .swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            return Err(crate::Error::Unexpected(
                "injected projection completion failure".to_string(),
            ));
        }
        self.injected_failure()?;
        for book in completion.lot_books {
            let account = &book.account_id;
            let parse = |raw: &str| raw.parse::<NaiveDate>().ok();
            let mut lots: Vec<LotRecord> = self
                .lots
                .get_all_lots_for_account(account)
                .await?
                .into_iter()
                .filter(|lot| {
                    lot.is_closed
                        && lot
                            .close_date
                            .as_deref()
                            .and_then(parse)
                            .is_some_and(|closed| closed < book.since)
                })
                .collect();
            lots.extend(book.lots);
            self.lots.replace_lots_for_account(account, &lots).await?;
            let mut disposals: Vec<LotDisposal> = self
                .lots
                .get_lot_disposals_for_account(account)
                .await?
                .into_iter()
                .filter(|d| parse(&d.disposal_date).is_some_and(|day| day < book.since))
                .collect();
            disposals.extend(book.disposals);
            self.lots
                .sync_lot_disposals_for_account(account, &[], &disposals, true)
                .await?;
        }
        let mut markers = self.markers.write().unwrap_or_else(|p| p.into_inner());
        for (account, issues) in completion.activity_issues {
            markers.entry(account).or_default().activity_issues = issues;
        }
        for marker in completion.consumed {
            let key = marker.scope.key();
            if markers
                .get(&key)
                .is_some_and(|row| row.version == marker.version)
            {
                match marker.scope {
                    MarkerScope::Account(_) => {
                        if let Some(row) = markers.get_mut(&key) {
                            row.dirty_from = None;
                            row.failed_version = None;
                        }
                    }
                    _ => {
                        markers.remove(&key);
                    }
                }
            }
        }
        Ok(())
    }

    async fn invalidate(&self, scope: MarkerScope, from: NaiveDate) -> Result<()> {
        self.mark(scope, from);
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

/// Settings for performance reads: none are set until a test sets them.
#[derive(Default)]
pub struct InMemorySettings {
    values: Mutex<HashMap<String, String>>,
}

#[async_trait]
impl SettingsServiceTrait for InMemorySettings {
    fn get_settings(&self) -> Result<Settings> {
        let values = self
            .values
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Ok(Settings {
            risk_free_rate_percent: values
                .get(crate::settings::RISK_FREE_RATE_PERCENT_KEY)
                .cloned(),
            risk_free_asset_id: values.get(crate::settings::RISK_FREE_ASSET_ID_KEY).cloned(),
            ..Settings::default()
        })
    }

    async fn update_settings(&self, _new_settings: &SettingsUpdate) -> Result<()> {
        not_needed!("SettingsServiceTrait::update_settings")
    }

    fn get_base_currency(&self) -> Result<Option<String>> {
        not_needed!("SettingsServiceTrait::get_base_currency")
    }

    fn is_auto_update_check_enabled(&self) -> Result<bool> {
        not_needed!("SettingsServiceTrait::is_auto_update_check_enabled")
    }

    fn is_sync_enabled(&self) -> Result<bool> {
        not_needed!("SettingsServiceTrait::is_sync_enabled")
    }

    fn get_setting_value(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .values
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(key)
            .cloned())
    }

    async fn set_setting_value(&self, key: &str, value: &str) -> Result<()> {
        self.values
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(key.to_string(), value.to_string());
        Ok(())
    }
}
