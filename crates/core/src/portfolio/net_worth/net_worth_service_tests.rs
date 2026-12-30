//! Unit tests for net worth service.

use super::*;
use crate::accounts::{account_types, Account, AccountRepositoryTrait, AccountUpdate, NewAccount};
use crate::assets::{
    Asset, AssetKind, AssetRepositoryTrait, InstrumentType, NewAsset, ProviderProfile, QuoteMode,
    UpdateAssetProfile,
};
use crate::errors::Result;
use crate::fx::{ExchangeRate, FxServiceTrait, NewExchangeRate};
use crate::portfolio::economic_events::BasisStatus;
use crate::portfolio::snapshot::SnapshotService;
use crate::portfolio::snapshot::{
    AccountStateSnapshot, Position, SnapshotRepositoryTrait, SnapshotSource,
};
use crate::portfolio::valuation::{
    DailyAccountValuation, ExternalFlowSource, NegativeBalanceInfo, ValuationRepositoryTrait,
    ValuationStatus,
};
use crate::quotes::{
    LatestQuotePair, LatestQuoteSnapshot, ProviderInfo, Quote, QuoteImport, QuoteServiceTrait,
    QuoteSyncState, SymbolSearchResult, SymbolSyncPlan, SyncResult,
};
use crate::test_support::in_memory::InMemoryActivityRepository;
use async_trait::async_trait;
use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use serde_json::json;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, RwLock};

// ============================================================================
// Mock Implementations
// ============================================================================

struct MockAccountRepository {
    accounts: Vec<Account>,
}

impl MockAccountRepository {
    fn new(accounts: Vec<Account>) -> Self {
        Self { accounts }
    }
}

#[async_trait]
impl AccountRepositoryTrait for MockAccountRepository {
    async fn create(&self, _new_account: NewAccount) -> Result<Account> {
        unimplemented!()
    }

    async fn update(&self, _account_update: AccountUpdate) -> Result<Account> {
        unimplemented!()
    }

    async fn delete(&self, _account_id: &str) -> Result<usize> {
        unimplemented!()
    }

    fn get_by_id(&self, account_id: &str) -> Result<Account> {
        self.accounts
            .iter()
            .find(|a| a.id == account_id)
            .cloned()
            .ok_or_else(|| {
                crate::errors::Error::Repository(format!("Account {} not found", account_id))
            })
    }

    fn list(
        &self,
        is_active_filter: Option<bool>,
        is_archived_filter: Option<bool>,
        _account_ids: Option<&[String]>,
    ) -> Result<Vec<Account>> {
        let accounts: Vec<Account> = self
            .accounts
            .iter()
            .filter(|a| is_active_filter.is_none_or(|active| a.is_active == active))
            .filter(|a| is_archived_filter.is_none_or(|archived| a.is_archived == archived))
            .cloned()
            .collect();
        Ok(accounts)
    }
}

struct MockAssetRepository {
    assets: Vec<Asset>,
}

impl MockAssetRepository {
    fn new(assets: Vec<Asset>) -> Self {
        Self { assets }
    }
}

#[async_trait]
impl AssetRepositoryTrait for MockAssetRepository {
    async fn create(&self, _new_asset: NewAsset) -> Result<Asset> {
        unimplemented!()
    }

    async fn create_batch(&self, _new_assets: Vec<NewAsset>) -> Result<Vec<Asset>> {
        unimplemented!()
    }

    async fn update_profile(&self, _asset_id: &str, _payload: UpdateAssetProfile) -> Result<Asset> {
        unimplemented!()
    }

    async fn update_quote_mode(&self, _asset_id: &str, _quote_mode: &str) -> Result<Asset> {
        unimplemented!()
    }

    fn find_by_instrument_key(&self, _instrument_key: &str) -> Result<Option<Asset>> {
        Ok(None)
    }

    fn get_by_id(&self, asset_id: &str) -> Result<Asset> {
        self.assets
            .iter()
            .find(|a| a.id == asset_id)
            .cloned()
            .ok_or_else(|| {
                crate::errors::Error::Repository(format!("Asset {} not found", asset_id))
            })
    }

    fn list(&self) -> Result<Vec<Asset>> {
        Ok(self.assets.clone())
    }

    fn list_by_asset_ids(&self, asset_ids: &[String]) -> Result<Vec<Asset>> {
        Ok(self
            .assets
            .iter()
            .filter(|a| asset_ids.contains(&a.id))
            .cloned()
            .collect())
    }

    async fn delete(&self, _asset_id: &str) -> Result<()> {
        unimplemented!()
    }

    fn search_by_symbol(&self, _query: &str) -> Result<Vec<Asset>> {
        Ok(Vec::new())
    }

    async fn cleanup_legacy_metadata(&self, _asset_id: &str) -> Result<()> {
        Ok(())
    }

    async fn deactivate(&self, _asset_id: &str) -> Result<()> {
        Ok(())
    }

    async fn reactivate(&self, _asset_id: &str) -> Result<()> {
        Ok(())
    }

    async fn copy_user_metadata(&self, _source_id: &str, _target_id: &str) -> Result<()> {
        Ok(())
    }

    async fn deactivate_orphaned_investments(&self) -> Result<Vec<String>> {
        Ok(vec![])
    }
}

struct MockSnapshotRepository {
    snapshots: HashMap<String, AccountStateSnapshot>,
}

impl MockSnapshotRepository {
    fn new(snapshots: Vec<AccountStateSnapshot>) -> Self {
        let map = snapshots
            .into_iter()
            .map(|s| (s.account_id.clone(), s))
            .collect();
        Self { snapshots: map }
    }
}

#[async_trait]
impl SnapshotRepositoryTrait for MockSnapshotRepository {
    async fn save_snapshots(&self, _snapshots: &[AccountStateSnapshot]) -> Result<()> {
        unimplemented!()
    }

    fn get_snapshots_by_account(
        &self,
        _account_id: &str,
        _start_date: Option<NaiveDate>,
        _end_date: Option<NaiveDate>,
    ) -> Result<Vec<AccountStateSnapshot>> {
        unimplemented!()
    }

    fn get_latest_snapshot_before_date(
        &self,
        account_id: &str,
        _date: NaiveDate,
    ) -> Result<Option<AccountStateSnapshot>> {
        Ok(self.snapshots.get(account_id).cloned())
    }

    fn get_latest_snapshots_before_date(
        &self,
        account_ids: &[String],
        _date: NaiveDate,
    ) -> Result<HashMap<String, AccountStateSnapshot>> {
        let result = account_ids
            .iter()
            .filter_map(|id| self.snapshots.get(id).map(|s| (id.clone(), s.clone())))
            .collect();
        Ok(result)
    }

    fn get_all_latest_snapshots(
        &self,
        account_ids: &[String],
    ) -> Result<HashMap<String, AccountStateSnapshot>> {
        let result = account_ids
            .iter()
            .filter_map(|id| self.snapshots.get(id).map(|s| (id.clone(), s.clone())))
            .collect();
        Ok(result)
    }

    async fn delete_snapshots_by_account_ids(&self, _account_ids: &[String]) -> Result<usize> {
        unimplemented!()
    }

    async fn delete_snapshots_for_account_and_dates(
        &self,
        _account_id: &str,
        _dates_to_delete: &[NaiveDate],
    ) -> Result<()> {
        unimplemented!()
    }

    fn get_all_non_archived_account_snapshots(
        &self,
        _start_date: Option<NaiveDate>,
        _end_date: Option<NaiveDate>,
    ) -> Result<Vec<AccountStateSnapshot>> {
        unimplemented!()
    }

    fn get_earliest_snapshot_date(&self, _account_id: &str) -> Result<Option<NaiveDate>> {
        unimplemented!()
    }

    async fn overwrite_all_snapshots_for_account(
        &self,
        _account_id: &str,
        _snapshots_to_save: &[AccountStateSnapshot],
    ) -> Result<()> {
        unimplemented!()
    }

    async fn save_or_update_snapshot(&self, _snapshot: &AccountStateSnapshot) -> Result<()> {
        unimplemented!()
    }

    fn get_snapshot_positions(&self, _snapshot_id: &str) -> Result<HashMap<String, Position>> {
        Ok(HashMap::new())
    }

    fn get_snapshot_positions_batch(
        &self,
        _snapshot_ids: &[String],
    ) -> Result<HashMap<String, HashMap<String, Position>>> {
        Ok(HashMap::new())
    }
}

struct MockMarketDataRepository {
    quotes: Vec<Quote>,
}

impl MockMarketDataRepository {
    fn new(quotes: Vec<Quote>) -> Self {
        Self { quotes }
    }
}

#[async_trait]
impl QuoteServiceTrait for MockMarketDataRepository {
    // =========================================================================
    // Quote CRUD Operations
    // =========================================================================

    fn get_latest_quote(&self, symbol: &str) -> Result<Quote> {
        self.quotes
            .iter()
            .filter(|q| q.asset_id == symbol)
            .max_by_key(|q| q.timestamp)
            .cloned()
            .ok_or_else(|| {
                crate::errors::Error::Repository(format!("Quote not found for {}", symbol))
            })
    }

    fn get_latest_quotes(&self, symbols: &[String]) -> Result<HashMap<String, Quote>> {
        let mut result = HashMap::new();
        for symbol in symbols {
            if let Some(quote) = self
                .quotes
                .iter()
                .filter(|q| &q.asset_id == symbol)
                .max_by_key(|q| q.timestamp)
            {
                result.insert(symbol.clone(), quote.clone());
            }
        }
        Ok(result)
    }

    fn get_latest_quotes_as_of(
        &self,
        _symbols: &[String],
        _as_of: chrono::NaiveDate,
    ) -> Result<HashMap<String, Quote>> {
        Ok(HashMap::new())
    }

    fn get_sparse_asset_market_facts(
        &self,
        _requests: &[(String, NaiveDate)],
    ) -> Result<crate::quotes::SparseAssetMarketFacts> {
        Err(crate::errors::Error::Unexpected(
            "MockMarketDataRepository::get_sparse_asset_market_facts should not be called"
                .to_string(),
        ))
    }

    fn get_latest_quotes_snapshot(
        &self,
        asset_ids: &[String],
    ) -> Result<HashMap<String, LatestQuoteSnapshot>> {
        let today = Utc::now().date_naive();
        let quotes = self.get_latest_quotes(asset_ids)?;
        Ok(quotes
            .into_iter()
            .map(|(asset_id, quote)| {
                let quote_day = quote.timestamp.date_naive();
                (
                    asset_id,
                    LatestQuoteSnapshot {
                        quote: Some(quote),
                        is_stale: quote_day < today,
                        effective_market_date: today.to_string(),
                        quote_date: Some(quote_day.to_string()),
                        no_quote_reason: None,
                    },
                )
            })
            .collect())
    }

    fn get_latest_quotes_pair(
        &self,
        _symbols: &[String],
    ) -> Result<HashMap<String, LatestQuotePair>> {
        unimplemented!()
    }

    fn get_historical_quotes(&self, symbol: &str) -> Result<Vec<Quote>> {
        Ok(self
            .quotes
            .iter()
            .filter(|q| q.asset_id == symbol)
            .cloned()
            .collect())
    }

    fn get_all_historical_quotes(&self) -> Result<HashMap<String, Vec<(NaiveDate, Quote)>>> {
        let mut result: HashMap<String, Vec<(NaiveDate, Quote)>> = HashMap::new();
        for quote in &self.quotes {
            let date = quote.timestamp.date_naive();
            result
                .entry(quote.asset_id.clone())
                .or_default()
                .push((date, quote.clone()));
        }
        Ok(result)
    }

    fn get_quotes_in_range(
        &self,
        symbols: &HashSet<String>,
        start: NaiveDate,
        end: NaiveDate,
    ) -> Result<Vec<Quote>> {
        Ok(self
            .quotes
            .iter()
            .filter(|q| {
                let date = q.timestamp.date_naive();
                symbols.contains(&q.asset_id) && date >= start && date <= end
            })
            .cloned()
            .collect())
    }

    fn get_quotes_in_range_filled(
        &self,
        symbols: &HashSet<String>,
        start: NaiveDate,
        end: NaiveDate,
    ) -> Result<Vec<Quote>> {
        // For testing, just return the raw quotes in range
        // The actual implementation would fill gaps
        self.get_quotes_in_range(symbols, start, end)
    }

    async fn get_daily_quotes(
        &self,
        _asset_ids: &HashSet<String>,
        _start: NaiveDate,
        _end: NaiveDate,
    ) -> Result<HashMap<NaiveDate, HashMap<String, Quote>>> {
        unimplemented!()
    }

    async fn add_quote(&self, _quote: &Quote) -> Result<Quote> {
        unimplemented!()
    }

    async fn update_quote(&self, _quote: Quote) -> Result<Quote> {
        unimplemented!()
    }

    async fn delete_quote(&self, _quote_id: &str) -> Result<()> {
        unimplemented!()
    }

    async fn bulk_upsert_quotes(&self, _quotes: Vec<Quote>) -> Result<usize> {
        unimplemented!()
    }

    // =========================================================================
    // Provider Operations
    // =========================================================================

    async fn search_symbol(&self, _query: &str) -> Result<Vec<SymbolSearchResult>> {
        unimplemented!()
    }

    async fn search_symbol_with_currency(
        &self,
        _query: &str,
        _account_currency: Option<&str>,
    ) -> Result<Vec<SymbolSearchResult>> {
        unimplemented!()
    }

    async fn get_asset_profile(&self, _asset: &Asset) -> Result<ProviderProfile> {
        unimplemented!()
    }

    async fn fetch_quotes_from_provider(
        &self,
        _asset_id: &str,
        _start: NaiveDate,
        _end: NaiveDate,
    ) -> Result<Vec<Quote>> {
        unimplemented!()
    }

    async fn fetch_quotes_for_symbol(
        &self,
        _symbol: &str,
        _currency: &str,
        _start: NaiveDate,
        _end: NaiveDate,
    ) -> Result<Vec<Quote>> {
        unimplemented!()
    }

    // =========================================================================
    // Sync Operations
    // =========================================================================

    async fn sync(
        &self,
        _mode: crate::quotes::SyncMode,
        _asset_ids: Option<Vec<String>>,
    ) -> Result<SyncResult> {
        unimplemented!()
    }

    async fn resync(&self, _asset_ids: Option<Vec<String>>) -> Result<SyncResult> {
        unimplemented!()
    }

    async fn refresh_sync_state(&self) -> Result<()> {
        Ok(())
    }

    fn get_sync_plan(&self) -> Result<Vec<SymbolSyncPlan>> {
        Ok(Vec::new())
    }

    async fn handle_activity_created(
        &self,
        _symbol: &str,
        _activity_date: NaiveDate,
    ) -> Result<()> {
        Ok(())
    }

    async fn handle_activity_deleted(&self, _symbol: &str) -> Result<()> {
        Ok(())
    }

    async fn delete_sync_state(&self, _symbol: &str) -> Result<()> {
        Ok(())
    }

    fn get_symbols_needing_sync(&self) -> Result<Vec<QuoteSyncState>> {
        Ok(Vec::new())
    }

    fn get_sync_state(&self, _symbol: &str) -> Result<Option<QuoteSyncState>> {
        Ok(None)
    }

    async fn mark_profile_enriched(&self, _symbol: &str) -> Result<()> {
        Ok(())
    }

    fn get_assets_needing_profile_enrichment(&self) -> Result<Vec<QuoteSyncState>> {
        Ok(Vec::new())
    }

    async fn update_position_status_from_holdings(
        &self,
        _current_holdings: &std::collections::HashMap<String, rust_decimal::Decimal>,
    ) -> Result<()> {
        Ok(())
    }

    fn get_sync_states_with_errors(&self) -> Result<Vec<QuoteSyncState>> {
        Ok(Vec::new())
    }

    async fn reset_sync_errors(&self, _asset_ids: &[String]) -> Result<()> {
        Ok(())
    }

    async fn reset_sync_state_for_profile_change(&self, _asset_id: &str) -> Result<()> {
        Ok(())
    }

    // =========================================================================
    // Provider Settings
    // =========================================================================

    async fn get_providers_info(&self) -> Result<Vec<ProviderInfo>> {
        unimplemented!()
    }

    async fn update_provider_settings(
        &self,
        _provider_id: &str,
        _priority: i32,
        _enabled: bool,
    ) -> Result<()> {
        unimplemented!()
    }

    // =========================================================================
    // Quote Import
    // =========================================================================

    async fn check_quotes_import(
        &self,
        _content: &[u8],
        _has_header_row: bool,
    ) -> Result<Vec<QuoteImport>> {
        unimplemented!()
    }

    async fn import_quotes(
        &self,
        _quotes: Vec<QuoteImport>,
        _overwrite: bool,
    ) -> Result<Vec<QuoteImport>> {
        unimplemented!()
    }
}

struct MockFxService {
    dated_rates: HashMap<NaiveDate, Decimal>,
    /// Rates for one direction of a pair, checked before `dated_rates`.
    pair_rates: HashMap<(String, String), Decimal>,
    failed_dates: HashSet<NaiveDate>,
    database_failed_dates: HashSet<NaiveDate>,
    missing_pairs: RwLock<HashSet<(String, String)>>,
    conversion_calls: std::sync::Mutex<Vec<(String, String, NaiveDate)>>,
    #[allow(dead_code)]
    base_currency: String,
}

impl MockFxService {
    fn new(base_currency: &str) -> Self {
        Self {
            base_currency: base_currency.to_string(),
            dated_rates: HashMap::new(),
            pair_rates: HashMap::new(),
            failed_dates: HashSet::new(),
            database_failed_dates: HashSet::new(),
            missing_pairs: RwLock::new(HashSet::new()),
            conversion_calls: std::sync::Mutex::new(Vec::new()),
        }
    }
}

#[async_trait]
impl FxServiceTrait for MockFxService {
    fn initialize(&self) -> Result<()> {
        Ok(())
    }

    fn get_historical_rates(
        &self,
        _from_currency: &str,
        _to_currency: &str,
        _days: i64,
    ) -> Result<Vec<ExchangeRate>> {
        Ok(vec![])
    }

    fn get_latest_exchange_rate(
        &self,
        _from_currency: &str,
        _to_currency: &str,
    ) -> Result<Decimal> {
        Ok(dec!(1.0))
    }

    fn get_exchange_rate_for_date(
        &self,
        _from_currency: &str,
        _to_currency: &str,
        _date: NaiveDate,
    ) -> Result<Decimal> {
        Ok(dec!(1.0))
    }

    fn convert_currency(
        &self,
        amount: Decimal,
        from_currency: &str,
        to_currency: &str,
    ) -> Result<Decimal> {
        if from_currency == to_currency {
            return Ok(amount);
        }
        // For testing, use 1:1 conversion
        Ok(amount)
    }

    fn convert_currency_for_date(
        &self,
        amount: Decimal,
        from_currency: &str,
        to_currency: &str,
        date: NaiveDate,
    ) -> Result<Decimal> {
        self.conversion_calls.lock().unwrap().push((
            from_currency.to_string(),
            to_currency.to_string(),
            date,
        ));
        if from_currency == to_currency {
            return Ok(amount);
        }
        if self.database_failed_dates.contains(&date) {
            return Err(
                crate::errors::DatabaseError::QueryFailed("injected failure".into()).into(),
            );
        }
        if self
            .missing_pairs
            .read()
            .unwrap()
            .contains(&(from_currency.to_string(), to_currency.to_string()))
        {
            return Err(crate::fx::FxError::RateNotFound("injected missing pair".into()).into());
        }
        if self.failed_dates.contains(&date) {
            return Err(crate::fx::FxError::ConversionError("injected failure".into()).into());
        }
        if let Some(rate) = self
            .pair_rates
            .get(&(from_currency.to_string(), to_currency.to_string()))
        {
            return Ok(amount * rate);
        }
        Ok(amount * self.dated_rates.get(&date).copied().unwrap_or(dec!(1)))
    }

    fn get_latest_exchange_rates(&self) -> Result<Vec<ExchangeRate>> {
        Ok(vec![])
    }

    async fn add_exchange_rate(&self, _new_rate: NewExchangeRate) -> Result<ExchangeRate> {
        unimplemented!()
    }

    async fn update_exchange_rate(
        &self,
        _from_currency: &str,
        _to_currency: &str,
        _rate: Decimal,
    ) -> Result<ExchangeRate> {
        unimplemented!()
    }

    async fn delete_exchange_rate(&self, _rate_id: &str) -> Result<()> {
        unimplemented!()
    }

    async fn register_currency_pair(&self, _from_currency: &str, _to_currency: &str) -> Result<()> {
        Ok(())
    }

    async fn register_currency_pair_manual(
        &self,
        _from_currency: &str,
        _to_currency: &str,
    ) -> Result<()> {
        Ok(())
    }

    async fn ensure_fx_pairs(&self, _pairs: Vec<(String, String)>) -> Result<()> {
        Ok(())
    }
}

struct MockValuationRepository {
    valuations: Vec<DailyAccountValuation>,
    /// Threads that read stored valuations.
    readers: std::sync::Mutex<Vec<std::thread::ThreadId>>,
}

impl MockValuationRepository {
    fn new(valuations: Vec<DailyAccountValuation>) -> Self {
        Self {
            valuations,
            readers: std::sync::Mutex::new(Vec::new()),
        }
    }
}

#[async_trait]
impl ValuationRepositoryTrait for MockValuationRepository {
    async fn replace_valuations_for_account(
        &self,
        _account_id: &str,
        _since_date: Option<NaiveDate>,
        _valuation_records: &[DailyAccountValuation],
    ) -> Result<()> {
        Ok(())
    }

    fn get_historical_valuations(
        &self,
        account_id: &str,
        start_date: Option<NaiveDate>,
        end_date: Option<NaiveDate>,
    ) -> Result<Vec<DailyAccountValuation>> {
        self.readers
            .lock()
            .unwrap()
            .push(std::thread::current().id());
        let filtered: Vec<_> = self
            .valuations
            .iter()
            .filter(|v| v.account_id == account_id)
            .filter(|v| start_date.map(|sd| v.valuation_date >= sd).unwrap_or(true))
            .filter(|v| end_date.map(|ed| v.valuation_date <= ed).unwrap_or(true))
            .cloned()
            .collect();
        Ok(filtered)
    }

    fn get_historical_valuations_for_accounts(
        &self,
        account_ids: &[String],
        start_date: Option<NaiveDate>,
        end_date: Option<NaiveDate>,
    ) -> Result<Vec<DailyAccountValuation>> {
        let filtered: Vec<_> = self
            .valuations
            .iter()
            .filter(|v| account_ids.contains(&v.account_id))
            .filter(|v| start_date.map(|sd| v.valuation_date >= sd).unwrap_or(true))
            .filter(|v| end_date.map(|ed| v.valuation_date <= ed).unwrap_or(true))
            .cloned()
            .collect();
        Ok(filtered)
    }

    async fn delete_valuations_for_account(
        &self,
        _account_id: &str,
        _since_date: Option<NaiveDate>,
    ) -> Result<()> {
        Ok(())
    }

    fn get_latest_valuations(&self, account_ids: &[String]) -> Result<Vec<DailyAccountValuation>> {
        let mut result = vec![];
        for account_id in account_ids {
            if let Some(val) = self
                .valuations
                .iter()
                .filter(|v| &v.account_id == account_id)
                .max_by_key(|v| v.valuation_date)
            {
                result.push(val.clone());
            }
        }
        Ok(result)
    }

    fn get_valuations_on_date(
        &self,
        account_ids: &[String],
        date: NaiveDate,
    ) -> Result<Vec<DailyAccountValuation>> {
        self.readers
            .lock()
            .unwrap()
            .push(std::thread::current().id());
        let filtered: Vec<_> = self
            .valuations
            .iter()
            .filter(|v| account_ids.contains(&v.account_id) && v.valuation_date == date)
            .cloned()
            .collect();
        Ok(filtered)
    }

    fn get_accounts_with_negative_balance(
        &self,
        account_ids: &[String],
    ) -> Result<Vec<NegativeBalanceInfo>> {
        Ok(account_ids
            .iter()
            .filter_map(|account_id| {
                let first = self
                    .valuations
                    .iter()
                    .filter(|v| &v.account_id == account_id)
                    .filter(|v| v.cash_balance < Decimal::ZERO || v.total_value < Decimal::ZERO)
                    .min_by_key(|v| v.valuation_date)?;
                Some(NegativeBalanceInfo {
                    account_id: account_id.clone(),
                    first_negative_date: first.valuation_date,
                    cash_balance: first.cash_balance,
                    total_value: first.total_value,
                    account_currency: first.account_currency.clone(),
                })
            })
            .collect())
    }
}

// ============================================================================
// Helper Functions
// ============================================================================

fn create_test_account(id: &str, account_type: &str, currency: &str) -> Account {
    let now = Utc::now().naive_utc();
    Account {
        id: id.to_string(),
        name: format!("Test Account {}", id),
        account_type: account_type.to_string(),
        group: None,
        currency: currency.to_string(),
        is_default: false,
        is_active: true,
        created_at: now,
        updated_at: now,
        platform_id: None,
        account_number: None,
        meta: None,
        provider: None,
        provider_account_id: None,
        is_archived: false,
        tracking_mode: crate::accounts::TrackingMode::NotSet,
    }
}

fn create_test_asset(id: &str, kind: AssetKind, currency: &str) -> Asset {
    let now = Utc::now().naive_utc();
    Asset {
        id: id.to_string(),
        name: Some(format!("Asset {}", id)),
        display_code: Some(id.to_string()),
        notes: None,
        created_at: now,
        updated_at: now,
        quote_ccy: currency.to_string(),
        kind,
        instrument_type: None,
        instrument_symbol: None,
        instrument_exchange_mic: None,
        instrument_key: None,
        exchange_name: None,
        quote_mode: QuoteMode::Market,
        provider_config: None,
        is_active: true,
        metadata: None,
    }
}

fn create_test_position(
    account_id: &str,
    asset_id: &str,
    quantity: Decimal,
    cost_basis: Decimal,
    currency: &str,
) -> Position {
    Position {
        id: format!("POS-{}-{}", asset_id, account_id),
        account_id: account_id.to_string(),
        asset_id: asset_id.to_string(),
        quantity,
        average_cost: if quantity > Decimal::ZERO {
            cost_basis / quantity
        } else {
            Decimal::ZERO
        },
        total_cost_basis: cost_basis,
        currency: currency.to_string(),
        inception_date: Utc::now(),
        lots: VecDeque::new(),
        created_at: Utc::now(),
        last_updated: Utc::now(),
        is_alternative: false,
        contract_multiplier: Decimal::ONE,
        cost_basis_account: None,
        cost_basis_base: None,
    }
}

fn create_test_snapshot(
    account_id: &str,
    positions: Vec<Position>,
    cash: HashMap<String, Decimal>,
) -> AccountStateSnapshot {
    let mut positions_map = HashMap::new();
    for pos in positions {
        positions_map.insert(pos.asset_id.clone(), pos);
    }

    AccountStateSnapshot {
        id: format!("{}_2024-01-15", account_id),
        account_id: account_id.to_string(),
        snapshot_date: NaiveDate::from_ymd_opt(2024, 1, 15).unwrap(),
        currency: "USD".to_string(),
        positions: positions_map,
        cash_balances: cash,
        cost_basis: Decimal::ZERO,
        net_contribution: Decimal::ZERO,
        net_contribution_base: Decimal::ZERO,
        cash_total_account_currency: Decimal::ZERO,
        cash_total_base_currency: Decimal::ZERO,
        calculated_at: Utc::now().naive_utc(),
        base_currency: None,
        source: SnapshotSource::Calculated,
    }
}

fn create_test_quote(symbol: &str, price: Decimal, date: NaiveDate, currency: &str) -> Quote {
    Quote {
        id: format!("{}-{}", symbol, date),
        asset_id: symbol.to_string(),
        timestamp: DateTime::from_naive_utc_and_offset(date.and_hms_opt(16, 0, 0).unwrap(), Utc),
        open: price,
        high: price,
        low: price,
        close: price,
        adjclose: price,
        volume: dec!(0),
        currency: currency.to_string(),
        data_source: "MANUAL".to_string(),
        created_at: Utc::now(),
        notes: None,
    }
}

fn create_net_worth_service(
    accounts: Vec<Account>,
    assets: Vec<Asset>,
    snapshots: Vec<AccountStateSnapshot>,
    quotes: Vec<Quote>,
) -> NetWorthService {
    create_net_worth_service_with_valuations(accounts, assets, snapshots, quotes, vec![])
}

fn create_net_worth_service_with_valuations(
    accounts: Vec<Account>,
    assets: Vec<Asset>,
    snapshots: Vec<AccountStateSnapshot>,
    quotes: Vec<Quote>,
    valuations: Vec<DailyAccountValuation>,
) -> NetWorthService {
    create_net_worth_service_with_fx(
        accounts,
        assets,
        snapshots,
        quotes,
        valuations,
        Arc::new(MockFxService::new("USD")),
    )
}

fn create_net_worth_service_with_fx(
    accounts: Vec<Account>,
    assets: Vec<Asset>,
    snapshots: Vec<AccountStateSnapshot>,
    quotes: Vec<Quote>,
    valuations: Vec<DailyAccountValuation>,
    fx_service: Arc<dyn FxServiceTrait>,
) -> NetWorthService {
    let base_currency = Arc::new(RwLock::new("USD".to_string()));
    let effective_accounts = if accounts.is_empty() && !valuations.is_empty() {
        valuations
            .iter()
            .map(|valuation| valuation.account_id.clone())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .map(|account_id| create_test_account(&account_id, account_types::SECURITIES, "USD"))
            .collect()
    } else {
        accounts
    };
    let account_repo = Arc::new(MockAccountRepository::new(effective_accounts));
    let asset_repo = Arc::new(MockAssetRepository::new(assets));
    let snapshot_repo = Arc::new(MockSnapshotRepository::new(snapshots));
    let market_data_repo = Arc::new(MockMarketDataRepository::new(quotes));
    let valuation_repo = Arc::new(MockValuationRepository::new(valuations));

    let snapshot_service = Arc::new(SnapshotService::new(
        Arc::new(RwLock::new("UTC".to_string())),
        account_repo.clone(),
        snapshot_repo,
        Arc::new(InMemoryActivityRepository::new(Vec::new(), HashSet::new())),
    ));

    NetWorthService::new(
        base_currency,
        account_repo,
        asset_repo,
        snapshot_service,
        market_data_repo,
        valuation_repo,
        fx_service,
    )
}

fn create_total_valuation(
    date: NaiveDate,
    total_value: Decimal,
    net_contribution: Decimal,
) -> DailyAccountValuation {
    DailyAccountValuation {
        account_performance: None,
        id: format!("account-1_{}", date),
        account_id: "account-1".to_string(),
        valuation_date: date,
        account_currency: "USD".to_string(),
        base_currency: "USD".to_string(),
        fx_rate_to_base: dec!(1),
        cash_balance: Decimal::ZERO,
        investment_market_value: total_value,
        total_value,
        cost_basis: net_contribution,
        book_basis: net_contribution,
        net_contribution,
        cash_balance_base: Decimal::ZERO,
        investment_market_value_base: total_value,
        total_value_base: total_value,
        cost_basis_base: net_contribution,
        book_basis_base: net_contribution,
        net_contribution_base: net_contribution,
        external_inflow_base: Decimal::ZERO,
        external_outflow_base: Decimal::ZERO,
        external_flow_source: ExternalFlowSource::Unknown,
        performance_eligible_value_base: total_value,
        value_status: ValuationStatus::Complete,
        basis_status: if total_value.is_zero() {
            BasisStatus::NotApplicable
        } else {
            BasisStatus::Complete
        },
        calculated_at: Utc::now(),
    }
}

fn create_account_valuation(
    account_id: &str,
    date: NaiveDate,
    total_value: Decimal,
) -> DailyAccountValuation {
    DailyAccountValuation {
        account_performance: None,
        id: format!("{}_{}", account_id, date),
        account_id: account_id.to_string(),
        valuation_date: date,
        account_currency: "USD".to_string(),
        base_currency: "USD".to_string(),
        fx_rate_to_base: dec!(1),
        cash_balance: total_value,
        investment_market_value: Decimal::ZERO,
        total_value,
        cost_basis: Decimal::ZERO,
        book_basis: total_value,
        net_contribution: Decimal::ZERO,
        cash_balance_base: total_value,
        investment_market_value_base: Decimal::ZERO,
        total_value_base: total_value,
        cost_basis_base: Decimal::ZERO,
        book_basis_base: total_value,
        net_contribution_base: Decimal::ZERO,
        external_inflow_base: Decimal::ZERO,
        external_outflow_base: Decimal::ZERO,
        external_flow_source: ExternalFlowSource::Unknown,
        performance_eligible_value_base: total_value,
        value_status: ValuationStatus::Complete,
        basis_status: BasisStatus::NotApplicable,
        calculated_at: Utc::now(),
    }
}

// Helper to get category value from breakdown
fn get_category_value(response: &NetWorthResponse, category: &str) -> Decimal {
    response
        .assets
        .breakdown
        .iter()
        .find(|b| b.category == category)
        .map(|b| b.value)
        .unwrap_or(Decimal::ZERO)
}

// ============================================================================
// Tests
// ============================================================================

#[tokio::test]
async fn test_empty_accounts_returns_zero_net_worth() {
    let service = create_net_worth_service(vec![], vec![], vec![], vec![]);

    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    let result = service.get_net_worth(date).await.unwrap();

    assert_eq!(result.net_worth, Decimal::ZERO);
    assert_eq!(result.assets.total, Decimal::ZERO);
    assert_eq!(result.liabilities.total, Decimal::ZERO);
    assert_eq!(result.currency, "USD");
}

#[tokio::test]
async fn test_alternative_assets_count_without_accounts() {
    // A household that only tracks a home and its mortgage has no accounts.
    let property = create_test_asset("PROP-home", AssetKind::Property, "USD");
    let mortgage = create_test_asset("LIAB-mortgage", AssetKind::Liability, "USD");
    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    let quotes = vec![
        create_test_quote("PROP-home", dec!(450000), date, "USD"),
        create_test_quote("LIAB-mortgage", dec!(300000), date, "USD"),
    ];
    let service = create_net_worth_service(vec![], vec![property, mortgage], vec![], quotes);

    let result = service.get_net_worth(date).await.unwrap();

    assert_eq!(get_category_value(&result, "properties"), dec!(450000));
    assert_eq!(result.liabilities.total, dec!(300000));
    assert_eq!(result.net_worth, dec!(150000));
}

#[tokio::test]
async fn test_single_investment_account() {
    let account = create_test_account("acc1", "SECURITIES", "USD");
    let asset = create_test_asset("AAPL", AssetKind::Investment, "USD");
    let position = create_test_position("acc1", "AAPL", dec!(100), dec!(15000), "USD");
    let snapshot = create_test_snapshot("acc1", vec![position], HashMap::new());
    let quote = create_test_quote(
        "AAPL",
        dec!(185),
        NaiveDate::from_ymd_opt(2024, 1, 15).unwrap(),
        "USD",
    );

    let service = create_net_worth_service(vec![account], vec![asset], vec![snapshot], vec![quote]);

    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    let result = service.get_net_worth(date).await.unwrap();

    // 100 shares * $185 = $18,500
    assert_eq!(result.net_worth, dec!(18500));
    assert_eq!(result.assets.total, dec!(18500));
    assert_eq!(result.liabilities.total, Decimal::ZERO);
    assert_eq!(get_category_value(&result, "investments"), dec!(18500));
}

#[tokio::test]
async fn test_net_worth_uses_stored_investment_valuation_and_keeps_alternatives() {
    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    let account = create_test_account("account-1", "SECURITIES", "USD");
    let asset = create_test_asset("NFLX", AssetKind::Investment, "USD");
    let property_asset = create_test_asset("PROP-1", AssetKind::Property, "USD");
    let position = create_test_position("account-1", "NFLX", dec!(20), dec!(200), "USD");
    let property_position = create_test_position("account-1", "PROP-1", dec!(1), dec!(5000), "USD");
    let snapshot = create_test_snapshot(
        "account-1",
        vec![position, property_position],
        HashMap::new(),
    );
    let quote = create_test_quote("NFLX", dec!(100), date, "USD");
    let property_quote = create_test_quote("PROP-1", dec!(5000), date, "USD");

    let service = create_net_worth_service_with_valuations(
        vec![account],
        vec![asset, property_asset],
        vec![snapshot],
        vec![quote, property_quote],
        vec![create_total_valuation(date, dec!(20000), Decimal::ZERO)],
    );

    let result = service.get_net_worth(date).await.unwrap();

    assert_eq!(result.net_worth, dec!(25000));
    assert_eq!(result.assets.total, dec!(25000));
    assert_eq!(get_category_value(&result, "investments"), dec!(20000));
    assert_eq!(get_category_value(&result, "properties"), dec!(5000));
}

#[tokio::test]
async fn test_net_worth_lists_negative_cash_as_borrowing() {
    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    for cash_balances in [
        vec![dec!(-10000)],
        vec![dec!(-15000), dec!(5000)],
        vec![dec!(-5000), dec!(15000)],
        vec![dec!(-5000), dec!(5000)],
    ] {
        for use_stored_valuations in [false, true] {
            let mut accounts = Vec::new();
            let mut snapshots = Vec::new();
            let mut valuations = Vec::new();
            for (index, cash) in cash_balances.iter().enumerate() {
                let id = format!("account-{index}");
                accounts.push(create_test_account(&id, "SECURITIES", "USD"));
                let investment = if index == 0 { dec!(50000) } else { dec!(0) };
                let positions = if index == 0 {
                    vec![create_test_position(
                        &id,
                        "AAPL",
                        dec!(1),
                        investment,
                        "USD",
                    )]
                } else {
                    vec![]
                };
                snapshots.push(create_test_snapshot(
                    &id,
                    positions,
                    HashMap::from([("USD".to_string(), *cash)]),
                ));
                let mut valuation = create_account_valuation(&id, date, investment + *cash);
                valuation.cash_balance = *cash;
                valuation.cash_balance_base = *cash;
                valuation.investment_market_value = investment;
                valuation.investment_market_value_base = investment;
                valuations.push(valuation);
            }
            let service = create_net_worth_service_with_valuations(
                accounts,
                vec![create_test_asset("AAPL", AssetKind::Investment, "USD")],
                snapshots,
                vec![create_test_quote("AAPL", dec!(50000), date, "USD")],
                if use_stored_valuations {
                    valuations
                } else {
                    vec![]
                },
            );
            let result = service.get_net_worth(date).await.unwrap();
            let cash_total: Decimal = cash_balances.iter().sum();
            let positive_cash: Decimal = cash_balances.iter().filter(|c| **c > dec!(0)).sum();
            let borrowed: Decimal = -cash_balances
                .iter()
                .filter(|c| **c < dec!(0))
                .sum::<Decimal>();
            // Net worth is unchanged; cash below zero moves from Cash to Liabilities.
            assert_eq!(result.net_worth, dec!(50000) + cash_total);
            assert_eq!(result.liabilities.total, borrowed);
            assert_eq!(result.assets.total, result.net_worth + borrowed);
            // One row per account on both paths, keyed like the history.
            let borrowing_key = "BORROWING:account-0".to_string();
            assert_eq!(result.liabilities.breakdown.len(), 1);
            assert_eq!(
                result.liabilities.breakdown[0].asset_id.as_deref(),
                Some(borrowing_key.as_str())
            );
            assert_eq!(result.liabilities.breakdown[0].value, borrowed);
            let cash = result
                .assets
                .breakdown
                .iter()
                .find(|item| item.category == "cash");
            if positive_cash.is_zero() {
                assert!(cash.is_none());
            } else {
                let cash = cash.unwrap();
                assert_eq!(cash.value, positive_cash);
                assert_eq!(cash.children.len(), cash_balances.len() - 1);
                assert!(cash.children.iter().all(|item| item.value > dec!(0)));
            }
        }
    }
}

#[tokio::test]
async fn test_net_worth_with_liability() {
    // Investment account
    let inv_account = create_test_account("inv1", "SECURITIES", "USD");
    let asset = create_test_asset("AAPL", AssetKind::Investment, "USD");
    let position = create_test_position("inv1", "AAPL", dec!(100), dec!(15000), "USD");
    let inv_snapshot = create_test_snapshot("inv1", vec![position], HashMap::new());
    let quote = create_test_quote(
        "AAPL",
        dec!(200),
        NaiveDate::from_ymd_opt(2024, 1, 15).unwrap(),
        "USD",
    );

    // Liability account
    let liab_account = create_test_account("liab1", "LIABILITY", "USD");
    let liab_asset = create_test_asset("LIAB-12345", AssetKind::Liability, "USD");
    let liab_position = create_test_position("liab1", "LIAB-12345", dec!(1), dec!(50000), "USD");
    let liab_snapshot = create_test_snapshot("liab1", vec![liab_position], HashMap::new());
    let liab_quote = create_test_quote(
        "LIAB-12345",
        dec!(50000),
        NaiveDate::from_ymd_opt(2024, 1, 15).unwrap(),
        "USD",
    );

    let service = create_net_worth_service(
        vec![inv_account, liab_account],
        vec![asset, liab_asset],
        vec![inv_snapshot, liab_snapshot],
        vec![quote, liab_quote],
    );

    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    let result = service.get_net_worth(date).await.unwrap();

    // Assets: 100 * $200 = $20,000
    // Liabilities: $50,000
    // Net Worth: $20,000 - $50,000 = -$30,000
    assert_eq!(result.assets.total, dec!(20000));
    assert_eq!(result.liabilities.total, dec!(50000));
    assert_eq!(result.net_worth, dec!(-30000));
    assert_eq!(get_category_value(&result, "investments"), dec!(20000));
}

#[tokio::test]
async fn test_property_breakdown() {
    let account = create_test_account("prop1", "PROPERTY", "USD");
    let asset = create_test_asset("PROP-abc123", AssetKind::Property, "USD");
    let position = create_test_position("prop1", "PROP-abc123", dec!(1), dec!(400000), "USD");
    let snapshot = create_test_snapshot("prop1", vec![position], HashMap::new());
    let quote = create_test_quote(
        "PROP-abc123",
        dec!(450000),
        NaiveDate::from_ymd_opt(2024, 1, 15).unwrap(),
        "USD",
    );

    let service = create_net_worth_service(vec![account], vec![asset], vec![snapshot], vec![quote]);

    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    let result = service.get_net_worth(date).await.unwrap();

    assert_eq!(result.net_worth, dec!(450000));
    assert_eq!(get_category_value(&result, "properties"), dec!(450000));
    assert_eq!(get_category_value(&result, "investments"), Decimal::ZERO);
}

#[tokio::test]
async fn test_property_ownership_percentage_discounts_net_worth() {
    let account = create_test_account("prop1", "PROPERTY", "USD");
    let mut asset = create_test_asset("PROP-shared", AssetKind::Property, "USD");
    asset.metadata = Some(json!({ "ownership_pct": "50" }));
    let position = create_test_position("prop1", "PROP-shared", dec!(1), dec!(400000), "USD");
    let snapshot = create_test_snapshot("prop1", vec![position], HashMap::new());
    let quote = create_test_quote(
        "PROP-shared",
        dec!(500000),
        NaiveDate::from_ymd_opt(2024, 1, 15).unwrap(),
        "USD",
    );

    let service = create_net_worth_service(vec![account], vec![asset], vec![snapshot], vec![quote]);

    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    let result = service.get_net_worth(date).await.unwrap();

    // Full market value is $500,000, but only 50% ownership counts toward net worth.
    assert_eq!(result.net_worth, dec!(250000));
    assert_eq!(get_category_value(&result, "properties"), dec!(250000));

    let category_item = result
        .assets
        .breakdown
        .iter()
        .find(|b| b.category == "properties")
        .expect("expected a properties category row");
    // The frontend replaces the category name with a translated label, so the
    // share is only shown on the asset rows.
    assert_eq!(category_item.name, "Properties");

    let property_item = category_item
        .children
        .first()
        .expect("expected a property breakdown child");
    assert_eq!(property_item.value, dec!(250000));
    assert!(
        property_item.name.contains("(50%)"),
        "expected name to include ownership suffix, got: {}",
        property_item.name
    );
}

#[tokio::test]
async fn test_ownership_suffix_labels_only_partially_owned_items() {
    // Two properties with different ownership percentages in the same category:
    // each row shows its own share and fully-owned rows get no suffix.
    let account1 = create_test_account("prop1", "PROPERTY", "USD");
    let mut asset1 = create_test_asset("PROP-a", AssetKind::Property, "USD");
    asset1.metadata = Some(json!({ "ownership_pct": "50" }));
    let position1 = create_test_position("prop1", "PROP-a", dec!(1), dec!(200000), "USD");
    let snapshot1 = create_test_snapshot("prop1", vec![position1], HashMap::new());
    let quote1 = create_test_quote(
        "PROP-a",
        dec!(200000),
        NaiveDate::from_ymd_opt(2024, 1, 15).unwrap(),
        "USD",
    );

    let account2 = create_test_account("prop2", "PROPERTY", "USD");
    let asset2 = create_test_asset("PROP-b", AssetKind::Property, "USD"); // fully owned (100%)
    let position2 = create_test_position("prop2", "PROP-b", dec!(1), dec!(100000), "USD");
    let snapshot2 = create_test_snapshot("prop2", vec![position2], HashMap::new());
    let quote2 = create_test_quote(
        "PROP-b",
        dec!(100000),
        NaiveDate::from_ymd_opt(2024, 1, 15).unwrap(),
        "USD",
    );

    let service = create_net_worth_service(
        vec![account1, account2],
        vec![asset1, asset2],
        vec![snapshot1, snapshot2],
        vec![quote1, quote2],
    );

    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    let result = service.get_net_worth(date).await.unwrap();

    let category_item = result
        .assets
        .breakdown
        .iter()
        .find(|b| b.category == "properties")
        .expect("expected a properties category row");
    assert_eq!(category_item.name, "Properties");

    let a_item = category_item
        .children
        .iter()
        .find(|c| c.asset_id.as_deref() == Some("PROP-a"))
        .expect("expected PROP-a child");
    assert!(a_item.name.contains("(50%)"));

    let b_item = category_item
        .children
        .iter()
        .find(|c| c.asset_id.as_deref() == Some("PROP-b"))
        .expect("expected PROP-b child");
    assert!(!b_item.name.contains('%'));
}

#[tokio::test]
async fn test_cash_included_in_investments() {
    let account = create_test_account("acc1", "SECURITIES", "USD");
    let mut cash = HashMap::new();
    cash.insert("USD".to_string(), dec!(10000));
    let snapshot = create_test_snapshot("acc1", vec![], cash);

    let service = create_net_worth_service(vec![account], vec![], vec![snapshot], vec![]);

    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    let result = service.get_net_worth(date).await.unwrap();

    assert_eq!(result.net_worth, dec!(10000));
    // Cash is in the cash category
    assert_eq!(get_category_value(&result, "cash"), dec!(10000));
}

#[tokio::test]
async fn test_credit_card_negative_balance_is_liability() {
    let account = create_test_account("card1", "CREDIT_CARD", "USD");
    let mut cash = HashMap::new();
    cash.insert("USD".to_string(), dec!(-1250));
    let snapshot = create_test_snapshot("card1", vec![], cash);

    let service = create_net_worth_service(vec![account], vec![], vec![snapshot], vec![]);

    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    let result = service.get_net_worth(date).await.unwrap();

    assert_eq!(result.assets.total, Decimal::ZERO);
    assert_eq!(result.liabilities.total, dec!(1250));
    assert_eq!(result.net_worth, dec!(-1250));
    assert_eq!(result.stale_assets.len(), 0);
}

#[tokio::test]
async fn test_credit_card_liability_carries_its_first_balance_date() {
    // Owed in January 2023, paid off in March 2023, charged again in 2024. The row
    // is dated by the first balance, not by the latest return from zero.
    let first_owed = NaiveDate::from_ymd_opt(2023, 1, 10).unwrap();
    let paid_off = NaiveDate::from_ymd_opt(2023, 3, 1).unwrap();
    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    let card = create_test_account("card1", "CREDIT_CARD", "USD");
    let mut cash = HashMap::new();
    cash.insert("USD".to_string(), dec!(-300));
    let snapshot = create_test_snapshot("card1", vec![], cash);

    let service = create_net_worth_service_with_valuations(
        vec![card],
        vec![],
        vec![snapshot],
        vec![],
        vec![
            create_account_valuation("card1", first_owed, dec!(-500)),
            create_account_valuation("card1", paid_off, Decimal::ZERO),
            create_account_valuation("card1", date, dec!(-300)),
        ],
    );

    let result = service.get_net_worth(date).await.unwrap();

    let row = &result.liabilities.breakdown[0];
    assert_eq!(row.asset_id.as_deref(), Some("CREDIT_CARD:card1"));
    assert_eq!(row.first_value_date, Some(first_owed));
    assert_eq!(
        serde_json::to_value(row).unwrap()["firstValueDate"],
        json!("2023-01-10")
    );
}

#[tokio::test]
async fn test_credit_card_positive_balance_is_cash() {
    let account = create_test_account("card1", "CREDIT_CARD", "USD");
    let mut cash = HashMap::new();
    cash.insert("USD".to_string(), dec!(25));
    let snapshot = create_test_snapshot("card1", vec![], cash);

    let service = create_net_worth_service(vec![account], vec![], vec![snapshot], vec![]);

    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    let result = service.get_net_worth(date).await.unwrap();

    assert_eq!(result.assets.total, dec!(25));
    assert_eq!(result.liabilities.total, Decimal::ZERO);
    assert_eq!(result.net_worth, dec!(25));
    assert_eq!(get_category_value(&result, "cash"), dec!(25));
}

#[tokio::test]
async fn test_credit_card_multi_currency_nets_before_liability_split() {
    let account = create_test_account("card1", "CREDIT_CARD", "USD");
    let mut cash = HashMap::new();
    cash.insert("USD".to_string(), dec!(-500));
    cash.insert("EUR".to_string(), dec!(200));
    let snapshot = create_test_snapshot("card1", vec![], cash);
    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();

    let service = create_net_worth_service_with_valuations(
        vec![account],
        vec![],
        vec![snapshot],
        vec![],
        vec![create_account_valuation("card1", date, dec!(-300))],
    );

    let result = service.get_net_worth(date).await.unwrap();
    assert_eq!(result.assets.total, Decimal::ZERO);
    assert_eq!(result.liabilities.total, dec!(300));
    assert_eq!(result.net_worth, dec!(-300));
    assert_eq!(get_category_value(&result, "cash"), Decimal::ZERO);

    let history = service.get_net_worth_history(date, date).await.unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].total_assets, Decimal::ZERO);
    assert_eq!(history[0].total_liabilities, dec!(300));
    assert_eq!(history[0].net_worth, dec!(-300));
}

#[tokio::test]
async fn test_mixed_currency_cash_is_classified_by_netted_balance_on_both_paths() {
    // USD +1,000 and EUR -500 net to +500: no borrowing, whether or not a valuation is stored.
    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    for use_stored_valuation in [false, true] {
        let account = create_test_account("acc1", "SECURITIES", "USD");
        let mut cash = HashMap::new();
        cash.insert("USD".to_string(), dec!(1000));
        cash.insert("EUR".to_string(), dec!(-500));
        let snapshot = create_test_snapshot("acc1", vec![], cash);
        let mut valuation = create_account_valuation("acc1", date, dec!(500));
        valuation.cash_balance = dec!(500);
        valuation.cash_balance_base = dec!(500);
        let service = create_net_worth_service_with_valuations(
            vec![account],
            vec![],
            vec![snapshot],
            vec![],
            if use_stored_valuation {
                vec![valuation]
            } else {
                vec![]
            },
        );

        let result = service.get_net_worth(date).await.unwrap();
        assert_eq!(result.net_worth, dec!(500), "stored={use_stored_valuation}");
        assert_eq!(
            result.liabilities.total,
            Decimal::ZERO,
            "stored={use_stored_valuation}"
        );
        assert_eq!(
            get_category_value(&result, "cash"),
            dec!(500),
            "stored={use_stored_valuation}"
        );
    }
}

#[tokio::test]
async fn test_mixed_currency_borrowing_is_one_row_per_account() {
    // USD -1,000 and EUR +400 net to -600 borrowed, under the history's key.
    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    let account = create_test_account("acc1", "SECURITIES", "USD");
    let mut cash = HashMap::new();
    cash.insert("USD".to_string(), dec!(-1000));
    cash.insert("EUR".to_string(), dec!(400));
    let service = create_net_worth_service(
        vec![account],
        vec![],
        vec![create_test_snapshot("acc1", vec![], cash)],
        vec![],
    );

    let result = service.get_net_worth(date).await.unwrap();
    assert_eq!(result.net_worth, dec!(-600));
    assert_eq!(result.liabilities.total, dec!(600));
    assert_eq!(result.liabilities.breakdown.len(), 1);
    assert_eq!(
        result.liabilities.breakdown[0].asset_id.as_deref(),
        Some("BORROWING:acc1")
    );
    assert_eq!(get_category_value(&result, "cash"), Decimal::ZERO);
}

#[tokio::test]
async fn test_snapshot_rounds_the_account_cash_total_once() {
    // EUR -0.1 and GBP +0.1 in a USD account whose rates differ in the eighth decimal:
    // rounding each row first would leave a borrowing of 0.00000001; the stored
    // valuation rounds the account total, which is zero.
    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    let mut fx = MockFxService::new("USD");
    fx.pair_rates = HashMap::from([
        (("EUR".to_string(), "USD".to_string()), dec!(1.00000006)),
        (("GBP".to_string(), "USD".to_string()), dec!(1.00000004)),
    ]);
    let cash = HashMap::from([
        ("EUR".to_string(), dec!(-0.1)),
        ("GBP".to_string(), dec!(0.1)),
    ]);
    let service = create_net_worth_service_with_fx(
        vec![create_test_account("acc1", "SECURITIES", "USD")],
        vec![],
        vec![create_test_snapshot("acc1", vec![], cash)],
        vec![],
        vec![],
        Arc::new(fx),
    );

    let result = service.get_net_worth(date).await.unwrap();
    assert_eq!(result.liabilities.total, Decimal::ZERO);
}

#[tokio::test]
async fn test_unvalued_position_does_not_confirm_snapshot_borrowing() {
    // A USD account with cash -100 and a EUR position without a EUR rate: the daily
    // valuation marks the day unavailable, so the snapshot must not confirm borrowing
    // either.
    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    let fx = MockFxService::new("USD");
    *fx.missing_pairs.write().unwrap() = [("EUR".to_string(), "USD".to_string())]
        .into_iter()
        .collect();
    let service = create_net_worth_service_with_fx(
        vec![create_test_account("acc1", "SECURITIES", "USD")],
        vec![create_test_asset("SAP", AssetKind::Investment, "EUR")],
        vec![create_test_snapshot(
            "acc1",
            vec![create_test_position(
                "acc1",
                "SAP",
                dec!(1),
                dec!(50),
                "EUR",
            )],
            HashMap::from([("USD".to_string(), dec!(-100))]),
        )],
        vec![create_test_quote("SAP", dec!(50), date, "EUR")],
        vec![],
        Arc::new(fx),
    );

    let result = service.get_net_worth(date).await.unwrap();
    assert!(!result.missing_fx.is_empty());
    assert_eq!(result.liabilities.total, Decimal::ZERO);
}

#[tokio::test]
async fn test_unavailable_stored_valuation_does_not_confirm_borrowing() {
    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    let mut valuation = create_account_valuation("acc1", date, dec!(-100));
    valuation.cash_balance = dec!(-100);
    valuation.cash_balance_base = dec!(-100);
    valuation.investment_market_value = Decimal::ZERO;
    valuation.investment_market_value_base = Decimal::ZERO;
    valuation.value_status = ValuationStatus::Unavailable;
    let service = create_net_worth_service_with_valuations(
        vec![create_test_account("acc1", "SECURITIES", "USD")],
        vec![],
        vec![create_test_snapshot(
            "acc1",
            vec![],
            HashMap::from([("USD".to_string(), dec!(-100))]),
        )],
        vec![],
        vec![valuation],
    );

    let result = service.get_net_worth(date).await.unwrap();
    assert_eq!(result.liabilities.total, Decimal::ZERO);
    assert_ne!(result.value_status, ValuationStatus::Complete);
    let history = service.get_net_worth_history(date, date).await.unwrap();
    assert!(history[0]
        .breakdown
        .keys()
        .all(|key| !key.starts_with("BORROWING:")));
}

#[tokio::test]
async fn test_cash_with_a_missing_rate_is_not_classified_as_borrowing() {
    // USD -100 and EUR +200 with no EUR rate: the account's net sign is unknown.
    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    let account = create_test_account("acc1", "SECURITIES", "USD");
    let mut cash = HashMap::new();
    cash.insert("USD".to_string(), dec!(-100));
    cash.insert("EUR".to_string(), dec!(200));
    let fx = MockFxService::new("USD");
    *fx.missing_pairs.write().unwrap() = [("EUR".to_string(), "USD".to_string())]
        .into_iter()
        .collect();
    let service = create_net_worth_service_with_fx(
        vec![account],
        vec![],
        vec![create_test_snapshot("acc1", vec![], cash)],
        vec![],
        vec![],
        Arc::new(fx),
    );

    let result = service.get_net_worth(date).await.unwrap();
    assert_eq!(result.liabilities.total, Decimal::ZERO);
    assert!(result.liabilities.breakdown.iter().all(|item| !item
        .asset_id
        .as_deref()
        .unwrap_or("")
        .starts_with("BORROWING:")));
    assert!(!result.missing_fx.is_empty());
}

#[tokio::test]
async fn test_dust_cash_balance_excluded_from_cash_breakdown() {
    let dusty = create_test_account("acc1", "SECURITIES", "USD");
    let funded = create_test_account("acc2", "SECURITIES", "USD");
    let mut dust = HashMap::new();
    dust.insert("USD".to_string(), dec!(0.000000000000001));
    let mut funds = HashMap::new();
    funds.insert("USD".to_string(), dec!(2500));

    let service = create_net_worth_service(
        vec![dusty, funded],
        vec![],
        vec![
            create_test_snapshot("acc1", vec![], dust),
            create_test_snapshot("acc2", vec![], funds),
        ],
        vec![],
    );

    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    let result = service.get_net_worth(date).await.unwrap();

    assert_eq!(get_category_value(&result, "cash"), dec!(2500));

    // The dusty account must not appear as a $0 row in the Cash drill-down.
    let cash = result
        .assets
        .breakdown
        .iter()
        .find(|b| b.category == "cash")
        .unwrap();
    assert_eq!(cash.children.len(), 1);
    assert_eq!(cash.children[0].name, "Test Account acc2 (USD)");
}

#[tokio::test]
async fn test_real_small_cash_balance_still_included() {
    let account = create_test_account("acc1", "SECURITIES", "USD");
    let mut cash = HashMap::new();
    cash.insert("USD".to_string(), dec!(0.02));
    let snapshot = create_test_snapshot("acc1", vec![], cash);

    let service = create_net_worth_service(vec![account], vec![], vec![snapshot], vec![]);

    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    let result = service.get_net_worth(date).await.unwrap();

    assert_eq!(get_category_value(&result, "cash"), dec!(0.02));
}

#[tokio::test]
async fn test_dust_stored_valuation_cash_excluded_from_cash_breakdown() {
    let dusty = create_test_account("acc1", "SECURITIES", "USD");
    let funded = create_test_account("acc2", "SECURITIES", "USD");
    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();

    let service = create_net_worth_service_with_valuations(
        vec![dusty, funded],
        vec![],
        vec![
            create_test_snapshot("acc1", vec![], HashMap::new()),
            create_test_snapshot("acc2", vec![], HashMap::new()),
        ],
        vec![],
        vec![
            create_account_valuation("acc1", date, dec!(0.000000000000001)),
            create_account_valuation("acc2", date, dec!(2500)),
        ],
    );

    let result = service.get_net_worth(date).await.unwrap();

    assert_eq!(get_category_value(&result, "cash"), dec!(2500));

    let cash = result
        .assets
        .breakdown
        .iter()
        .find(|b| b.category == "cash")
        .unwrap();
    assert_eq!(cash.children.len(), 1);
    assert_eq!(cash.children[0].name, "Test Account acc2");
}

#[tokio::test]
async fn test_dust_credit_card_balance_produces_no_liability_row() {
    let account = create_test_account("card1", "CREDIT_CARD", "USD");
    let mut cash = HashMap::new();
    cash.insert("USD".to_string(), dec!(-0.000000000000001));
    let snapshot = create_test_snapshot("card1", vec![], cash);

    let service = create_net_worth_service(vec![account], vec![], vec![snapshot], vec![]);

    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    let result = service.get_net_worth(date).await.unwrap();

    assert!(result.liabilities.breakdown.is_empty());
    assert_eq!(result.liabilities.total, Decimal::ZERO);
    assert_eq!(result.net_worth, Decimal::ZERO);
}

#[tokio::test]
async fn test_staleness_detection() {
    let account = create_test_account("acc1", "SECURITIES", "USD");
    let asset = create_test_asset("AAPL", AssetKind::Investment, "USD");
    let position = create_test_position("acc1", "AAPL", dec!(100), dec!(15000), "USD");
    let snapshot = create_test_snapshot("acc1", vec![position], HashMap::new());

    // Quote from 100 days ago
    let old_date = NaiveDate::from_ymd_opt(2023, 10, 7).unwrap();
    let quote = create_test_quote("AAPL", dec!(150), old_date, "USD");

    let service = create_net_worth_service(vec![account], vec![asset], vec![snapshot], vec![quote]);

    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    let result = service.get_net_worth(date).await.unwrap();

    // Should detect stale asset (>90 days)
    assert_eq!(result.stale_assets.len(), 1);
    assert_eq!(result.stale_assets[0].asset_id, "AAPL");
    assert!(result.stale_assets[0].days_stale > 90);
    assert_eq!(result.oldest_valuation_date, Some(old_date));
}

#[tokio::test]
async fn test_expired_option_excluded_from_stale_valuations() {
    let account = create_test_account("acc1", "SECURITIES", "USD");
    let stock = create_test_asset("AAPL", AssetKind::Investment, "USD");
    let mut option = create_test_asset("TSLA200117C00397500", AssetKind::Investment, "USD");
    option.instrument_type = Some(InstrumentType::Option);
    option.instrument_symbol = Some("TSLA200117C00397500".to_string());
    option.metadata = Some(json!({
        "option": {
            "expiration": "2020-01-17"
        }
    }));

    let stock_position = create_test_position("acc1", "AAPL", dec!(100), dec!(15000), "USD");
    let option_position =
        create_test_position("acc1", "TSLA200117C00397500", dec!(1), dec!(500), "USD");
    let snapshot = create_test_snapshot(
        "acc1",
        vec![stock_position, option_position],
        HashMap::new(),
    );

    let old_date = NaiveDate::from_ymd_opt(2023, 10, 7).unwrap();
    let stock_quote = create_test_quote("AAPL", dec!(150), old_date, "USD");
    let option_quote = create_test_quote("TSLA200117C00397500", dec!(25), old_date, "USD");

    let service = create_net_worth_service(
        vec![account],
        vec![stock, option],
        vec![snapshot],
        vec![stock_quote, option_quote],
    );

    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    let result = service.get_net_worth(date).await.unwrap();

    assert_eq!(result.assets.total, dec!(15000));
    assert_eq!(result.stale_assets.len(), 1);
    assert_eq!(result.stale_assets[0].asset_id, "AAPL");
    assert_eq!(result.oldest_valuation_date, Some(old_date));
}

#[tokio::test]
async fn test_zero_value_liability_not_stale() {
    // A paid-off liability sitting at $0 has nothing to update, so an old
    // zero-value valuation must not be flagged as stale.
    let liab_asset = create_test_asset("LIAB-mortgage", AssetKind::Liability, "USD");

    // Old quote (100 days ago) priced at zero → market value of zero.
    let old_date = NaiveDate::from_ymd_opt(2023, 10, 7).unwrap();
    let quote = create_test_quote("LIAB-mortgage", dec!(0), old_date, "USD");

    let service = create_net_worth_service(vec![], vec![liab_asset], vec![], vec![quote]);

    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    let result = service.get_net_worth(date).await.unwrap();

    // Zero-value liability is excluded from staleness even though it is >90 days old.
    assert_eq!(result.stale_assets.len(), 0);
    // It is also excluded from the oldest-valuation-date signal the widget uses,
    // so the "stale valuations" banner stays hidden.
    assert_eq!(result.oldest_valuation_date, None);
}

#[tokio::test]
async fn test_zero_value_investment_still_stale() {
    // A zero value on a non-liability asset is more likely a data issue (e.g. a
    // bad quote), so it must still be flagged as stale to prompt a refresh.
    let account = create_test_account("acc1", "SECURITIES", "USD");
    let asset = create_test_asset("AAPL", AssetKind::Investment, "USD");
    let position = create_test_position("acc1", "AAPL", dec!(100), dec!(15000), "USD");
    let snapshot = create_test_snapshot("acc1", vec![position], HashMap::new());

    // Old quote (100 days ago) priced at zero → market value of zero.
    let old_date = NaiveDate::from_ymd_opt(2023, 10, 7).unwrap();
    let quote = create_test_quote("AAPL", dec!(0), old_date, "USD");

    let service = create_net_worth_service(vec![account], vec![asset], vec![snapshot], vec![quote]);

    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    let result = service.get_net_worth(date).await.unwrap();

    assert_eq!(result.stale_assets.len(), 1);
    assert_eq!(result.stale_assets[0].asset_id, "AAPL");
}

#[tokio::test]
async fn test_multiple_asset_categories() {
    // Securities account
    let sec_account = create_test_account("sec1", "SECURITIES", "USD");
    let sec_asset = create_test_asset("AAPL", AssetKind::Investment, "USD");
    let sec_position = create_test_position("sec1", "AAPL", dec!(50), dec!(7500), "USD");
    let sec_snapshot = create_test_snapshot("sec1", vec![sec_position], HashMap::new());
    let sec_quote = create_test_quote(
        "AAPL",
        dec!(200),
        NaiveDate::from_ymd_opt(2024, 1, 15).unwrap(),
        "USD",
    );

    // Property account
    let prop_account = create_test_account("prop1", "PROPERTY", "USD");
    let prop_asset = create_test_asset("PROP-house", AssetKind::Property, "USD");
    let prop_position = create_test_position("prop1", "PROP-house", dec!(1), dec!(300000), "USD");
    let prop_snapshot = create_test_snapshot("prop1", vec![prop_position], HashMap::new());
    let prop_quote = create_test_quote(
        "PROP-house",
        dec!(350000),
        NaiveDate::from_ymd_opt(2024, 1, 15).unwrap(),
        "USD",
    );

    // Vehicle account
    let veh_account = create_test_account("veh1", "VEHICLE", "USD");
    let veh_asset = create_test_asset("VEH-car", AssetKind::Vehicle, "USD");
    let veh_position = create_test_position("veh1", "VEH-car", dec!(1), dec!(35000), "USD");
    let veh_snapshot = create_test_snapshot("veh1", vec![veh_position], HashMap::new());
    let veh_quote = create_test_quote(
        "VEH-car",
        dec!(30000),
        NaiveDate::from_ymd_opt(2024, 1, 15).unwrap(),
        "USD",
    );

    // Liability account
    let liab_account = create_test_account("liab1", "LIABILITY", "USD");
    let liab_asset = create_test_asset("LIAB-mortgage", AssetKind::Liability, "USD");
    let liab_position =
        create_test_position("liab1", "LIAB-mortgage", dec!(1), dec!(200000), "USD");
    let liab_snapshot = create_test_snapshot("liab1", vec![liab_position], HashMap::new());
    let liab_quote = create_test_quote(
        "LIAB-mortgage",
        dec!(200000),
        NaiveDate::from_ymd_opt(2024, 1, 15).unwrap(),
        "USD",
    );

    let service = create_net_worth_service(
        vec![sec_account, prop_account, veh_account, liab_account],
        vec![sec_asset, prop_asset, veh_asset, liab_asset],
        vec![sec_snapshot, prop_snapshot, veh_snapshot, liab_snapshot],
        vec![sec_quote, prop_quote, veh_quote, liab_quote],
    );

    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    let result = service.get_net_worth(date).await.unwrap();

    // Investments: 50 * $200 = $10,000
    // Properties: $350,000
    // Vehicles: $30,000
    // Liabilities: $200,000
    // Total Assets: $10,000 + $350,000 + $30,000 = $390,000
    // Net Worth: $390,000 - $200,000 = $190,000

    assert_eq!(get_category_value(&result, "investments"), dec!(10000));
    assert_eq!(get_category_value(&result, "properties"), dec!(350000));
    assert_eq!(get_category_value(&result, "vehicles"), dec!(30000));
    assert_eq!(result.assets.total, dec!(390000));
    assert_eq!(result.liabilities.total, dec!(200000));
    assert_eq!(result.net_worth, dec!(190000));
}

#[tokio::test]
async fn test_precious_metals_category() {
    let account = create_test_account("prec1", "PRECIOUS", "USD");
    let asset = create_test_asset("PREC-gold", AssetKind::PreciousMetal, "USD");
    // 10 oz of gold
    let position = create_test_position("prec1", "PREC-gold", dec!(10), dec!(18000), "USD");
    let snapshot = create_test_snapshot("prec1", vec![position], HashMap::new());
    // Gold at $2000/oz
    let quote = create_test_quote(
        "PREC-gold",
        dec!(2000),
        NaiveDate::from_ymd_opt(2024, 1, 15).unwrap(),
        "USD",
    );

    let service = create_net_worth_service(vec![account], vec![asset], vec![snapshot], vec![quote]);

    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    let result = service.get_net_worth(date).await.unwrap();

    // 10 oz * $2000 = $20,000
    assert_eq!(result.net_worth, dec!(20000));
    assert_eq!(get_category_value(&result, "preciousMetals"), dec!(20000));
}

#[tokio::test]
async fn test_collectibles_category() {
    let account = create_test_account("coll1", "COLLECTIBLE", "USD");
    let asset = create_test_asset("COLL-art", AssetKind::Collectible, "USD");
    let position = create_test_position("coll1", "COLL-art", dec!(1), dec!(50000), "USD");
    let snapshot = create_test_snapshot("coll1", vec![position], HashMap::new());
    let quote = create_test_quote(
        "COLL-art",
        dec!(75000),
        NaiveDate::from_ymd_opt(2024, 1, 15).unwrap(),
        "USD",
    );

    let service = create_net_worth_service(vec![account], vec![asset], vec![snapshot], vec![quote]);

    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    let result = service.get_net_worth(date).await.unwrap();

    assert_eq!(result.net_worth, dec!(75000));
    assert_eq!(get_category_value(&result, "collectibles"), dec!(75000));
}

#[tokio::test]
async fn test_no_quote_falls_back_to_cost_basis() {
    let account = create_test_account("acc1", "SECURITIES", "USD");
    let asset = create_test_asset("NEWSTOCK", AssetKind::Investment, "USD");
    // Position with $10,000 cost basis, 100 shares -> implied price $100/share
    let position = create_test_position("acc1", "NEWSTOCK", dec!(100), dec!(10000), "USD");
    let snapshot = create_test_snapshot("acc1", vec![position], HashMap::new());
    // No quotes available

    let service = create_net_worth_service(
        vec![account],
        vec![asset],
        vec![snapshot],
        vec![], // Empty quotes
    );

    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    let result = service.get_net_worth(date).await.unwrap();

    // Should use cost basis: 100 * ($10,000/100) = $10,000
    assert_eq!(result.net_worth, dec!(10000));
}

// ============================================================================
// Net Worth History Tests
// ============================================================================

#[tokio::test]
async fn test_history_basic_portfolio_with_alt_assets() {
    // Setup: Portfolio + Property + Liability over 5 days
    let d1 = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let d2 = NaiveDate::from_ymd_opt(2024, 1, 2).unwrap();
    let d3 = NaiveDate::from_ymd_opt(2024, 1, 3).unwrap();
    let d4 = NaiveDate::from_ymd_opt(2024, 1, 4).unwrap();
    let d5 = NaiveDate::from_ymd_opt(2024, 1, 5).unwrap();

    // Portfolio valuations
    let valuations = vec![
        create_total_valuation(d1, dec!(100000), dec!(95000)), // $5K gain
        create_total_valuation(d2, dec!(101000), dec!(95000)), // $6K gain
        create_total_valuation(d3, dec!(102000), dec!(96000)), // $6K gain (deposited $1K)
        create_total_valuation(d4, dec!(103000), dec!(96000)), // $7K gain
        create_total_valuation(d5, dec!(104000), dec!(96000)), // $8K gain
    ];

    // Property asset
    let property = create_test_asset("PROP-house", AssetKind::Property, "USD");
    let property_quotes = vec![
        create_test_quote("PROP-house", dec!(500000), d1, "USD"),
        create_test_quote("PROP-house", dec!(505000), d5, "USD"), // Appreciated
    ];

    // Liability asset
    let liability = create_test_asset("LIAB-mortgage", AssetKind::Liability, "USD");
    let liability_quotes = vec![
        create_test_quote("LIAB-mortgage", dec!(300000), d1, "USD"),
        create_test_quote("LIAB-mortgage", dec!(298000), d5, "USD"), // Paid down
    ];

    let all_quotes = [property_quotes, liability_quotes].concat();

    let service = create_net_worth_service_with_valuations(
        vec![],
        vec![property, liability],
        vec![],
        all_quotes,
        valuations,
    );

    let history = service.get_net_worth_history(d1, d5).await.unwrap();

    assert_eq!(history.len(), 5, "Should have 5 data points");

    // Day 1: Portfolio 100K + Property 500K - Liability 300K = 300K
    assert_eq!(history[0].date, d1);
    assert_eq!(history[0].portfolio_value, dec!(100000));
    assert_eq!(history[0].alternative_assets_value, dec!(500000));
    assert_eq!(history[0].total_liabilities, dec!(300000));
    assert_eq!(history[0].net_worth, dec!(300000));
    assert_eq!(history[0].net_contribution, dec!(95000));
    assert_eq!(history[0].breakdown.get("investments"), Some(&dec!(100000)));
    assert_eq!(history[0].breakdown.get("properties"), Some(&dec!(500000)));
    assert_eq!(
        history[0].breakdown.get("LIAB-mortgage"),
        Some(&dec!(300000))
    );

    // Day 5: Portfolio 104K + Property 505K - Liability 298K = 311K
    let last = &history[4];
    assert_eq!(last.date, d5);
    assert_eq!(last.portfolio_value, dec!(104000));
    assert_eq!(last.alternative_assets_value, dec!(505000));
    assert_eq!(last.total_liabilities, dec!(298000));
    assert_eq!(last.net_worth, dec!(311000));
    assert_eq!(last.net_contribution, dec!(96000));
    assert_eq!(last.breakdown.get("investments"), Some(&dec!(104000)));
    assert_eq!(last.breakdown.get("properties"), Some(&dec!(505000)));
    assert_eq!(last.breakdown.get("LIAB-mortgage"), Some(&dec!(298000)));

    // Verify gain calculation would work correctly:
    // Portfolio gain = (104000 - 96000) - (100000 - 95000) = 8000 - 5000 = 3000
    // Alt asset gain = 505000 - 500000 = 5000
    // Liability reduction = 300000 - 298000 = 2000
    // Total gain = 3000 + 5000 + 2000 = 10000
    let first = &history[0];
    let portfolio_gain = (last.portfolio_value - last.net_contribution)
        - (first.portfolio_value - first.net_contribution);
    let alt_asset_gain = last.alternative_assets_value - first.alternative_assets_value;
    let liability_reduction = first.total_liabilities - last.total_liabilities;
    let total_gain = portfolio_gain + alt_asset_gain + liability_reduction;
    assert_eq!(total_gain, dec!(10000));
}

#[tokio::test]
async fn test_history_portfolio_only_no_alt_assets() {
    let d1 = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let d2 = NaiveDate::from_ymd_opt(2024, 1, 2).unwrap();
    let d3 = NaiveDate::from_ymd_opt(2024, 1, 3).unwrap();

    let valuations = vec![
        create_total_valuation(d1, dec!(50000), dec!(48000)),
        create_total_valuation(d2, dec!(51000), dec!(48000)),
        create_total_valuation(d3, dec!(52000), dec!(48000)),
    ];

    let service = create_net_worth_service_with_valuations(
        vec![],
        vec![], // No alternative assets
        vec![],
        vec![], // No quotes
        valuations,
    );

    let history = service.get_net_worth_history(d1, d3).await.unwrap();

    assert_eq!(history.len(), 3);
    assert_eq!(history[0].portfolio_value, dec!(50000));
    assert_eq!(history[0].alternative_assets_value, Decimal::ZERO);
    assert_eq!(history[0].total_liabilities, Decimal::ZERO);
    assert_eq!(history[0].net_worth, dec!(50000));

    assert_eq!(history[2].net_worth, dec!(52000));
}

#[tokio::test]
async fn test_history_credit_card_balance_is_split_to_liabilities() {
    let d1 = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();

    let valuations = vec![
        create_total_valuation(d1, dec!(100000), dec!(100000)),
        create_account_valuation("card1", d1, dec!(-1250)),
    ];
    let portfolio_account = create_test_account("account-1", "SECURITIES", "USD");
    let card = create_test_account("card1", "CREDIT_CARD", "USD");

    let service = create_net_worth_service_with_valuations(
        vec![portfolio_account, card],
        vec![],
        vec![],
        vec![],
        valuations,
    );

    let history = service.get_net_worth_history(d1, d1).await.unwrap();

    assert_eq!(history.len(), 1);
    assert_eq!(history[0].portfolio_value, dec!(100000));
    assert_eq!(history[0].total_assets, dec!(100000));
    assert_eq!(history[0].total_liabilities, dec!(1250));
    assert_eq!(history[0].net_worth, dec!(98750));
    assert_eq!(history[0].breakdown.get("investments"), Some(&dec!(100000)));
    assert_eq!(
        history[0].breakdown.get("CREDIT_CARD:card1"),
        Some(&dec!(1250))
    );
}

#[tokio::test]
async fn test_history_credit_card_balance_before_first_portfolio_date_is_seeded() {
    let start = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let card_date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    let first_portfolio_date = NaiveDate::from_ymd_opt(2024, 2, 1).unwrap();

    let valuations = vec![
        create_total_valuation(first_portfolio_date, dec!(100000), dec!(100000)),
        create_account_valuation("card1", card_date, dec!(-500)),
    ];
    let portfolio_account = create_test_account("account-1", "SECURITIES", "USD");
    let card = create_test_account("card1", "CREDIT_CARD", "USD");

    let service = create_net_worth_service_with_valuations(
        vec![portfolio_account, card],
        vec![],
        vec![],
        vec![],
        valuations,
    );

    let history = service
        .get_net_worth_history(start, first_portfolio_date)
        .await
        .unwrap();

    assert_eq!(history.len(), 1);
    assert_eq!(history[0].date, first_portfolio_date);
    assert_eq!(history[0].portfolio_value, dec!(100000));
    assert_eq!(history[0].total_liabilities, dec!(500));
    assert_eq!(history[0].net_worth, dec!(99500));
}

#[tokio::test]
async fn test_history_credit_card_without_total_stays_liability_only() {
    let d1 = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();

    let account = create_test_account("card1", "CREDIT_CARD", "USD");
    let valuations = vec![create_account_valuation("card1", d1, dec!(-500))];

    let service =
        create_net_worth_service_with_valuations(vec![account], vec![], vec![], vec![], valuations);

    let history = service.get_net_worth_history(d1, d1).await.unwrap();

    assert_eq!(history.len(), 1);
    assert_eq!(history[0].total_assets, Decimal::ZERO);
    assert_eq!(history[0].total_liabilities, dec!(500));
    assert_eq!(history[0].net_worth, dec!(-500));
}

#[tokio::test]
async fn test_history_credit_card_positive_balance_without_total_is_cash_asset() {
    let d1 = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();

    let account = create_test_account("card1", "CREDIT_CARD", "USD");
    let valuations = vec![create_account_valuation("card1", d1, dec!(25))];

    let service =
        create_net_worth_service_with_valuations(vec![account], vec![], vec![], vec![], valuations);

    let history = service.get_net_worth_history(d1, d1).await.unwrap();

    assert_eq!(history.len(), 1);
    assert_eq!(history[0].total_assets, dec!(25));
    assert_eq!(history[0].total_liabilities, Decimal::ZERO);
    assert_eq!(history[0].net_worth, dec!(25));
}

#[tokio::test]
async fn test_history_credit_card_liability_carries_forward_between_dates() {
    let d1 = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let d2 = NaiveDate::from_ymd_opt(2024, 1, 2).unwrap();
    let d3 = NaiveDate::from_ymd_opt(2024, 1, 3).unwrap();

    // Portfolio holds steady at $100K. Card balance changes on d1 and d2, then
    // has no valuation on d3 (the balance should carry forward from d2).
    let valuations = vec![
        create_total_valuation(d1, dec!(100000), dec!(100000)),
        create_total_valuation(d2, dec!(100000), dec!(100000)),
        create_total_valuation(d3, dec!(100000), dec!(100000)),
        create_account_valuation("card1", d1, dec!(-500)),
        create_account_valuation("card1", d2, dec!(-1200)),
    ];
    let portfolio_account = create_test_account("account-1", "SECURITIES", "USD");
    let card = create_test_account("card1", "CREDIT_CARD", "USD");

    let service = create_net_worth_service_with_valuations(
        vec![portfolio_account, card],
        vec![],
        vec![],
        vec![],
        valuations,
    );

    let history = service.get_net_worth_history(d1, d3).await.unwrap();

    assert_eq!(history.len(), 3);

    assert_eq!(history[0].date, d1);
    assert_eq!(history[0].portfolio_value, dec!(100000));
    assert_eq!(history[0].total_liabilities, dec!(500));
    assert_eq!(history[0].net_worth, dec!(99500));

    assert_eq!(history[1].date, d2);
    assert_eq!(history[1].total_liabilities, dec!(1200));
    assert_eq!(history[1].net_worth, dec!(98800));

    // d3 has no new card valuation: liability carries forward from d2.
    assert_eq!(history[2].date, d3);
    assert_eq!(history[2].portfolio_value, dec!(100000));
    assert_eq!(history[2].total_liabilities, dec!(1200));
    assert_eq!(history[2].net_worth, dec!(98800));
}

#[tokio::test]
async fn test_history_mixed_securities_cash_and_credit_card() {
    let d1 = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();

    // Securities ($100K) + cash ($5K) both count toward portfolio_value; the
    // credit card ($1,250 owed) is the only account treated as a liability.
    let valuations = vec![
        create_total_valuation(d1, dec!(100000), dec!(100000)),
        create_account_valuation("cash-1", d1, dec!(5000)),
        create_account_valuation("card1", d1, dec!(-1250)),
    ];
    let securities = create_test_account("account-1", "SECURITIES", "USD");
    let cash = create_test_account("cash-1", "CASH", "USD");
    let card = create_test_account("card1", "CREDIT_CARD", "USD");

    let service = create_net_worth_service_with_valuations(
        vec![securities, cash, card],
        vec![],
        vec![],
        vec![],
        valuations,
    );

    let history = service.get_net_worth_history(d1, d1).await.unwrap();

    assert_eq!(history.len(), 1);
    assert_eq!(history[0].portfolio_value, dec!(105000));
    assert_eq!(history[0].total_assets, dec!(105000));
    assert_eq!(history[0].total_liabilities, dec!(1250));
    assert_eq!(history[0].net_worth, dec!(103750));
    assert_eq!(history[0].breakdown.get("investments"), Some(&dec!(100000)));
    assert_eq!(history[0].breakdown.get("cash"), Some(&dec!(5000)));
    assert_eq!(
        history[0].breakdown.get("CREDIT_CARD:card1"),
        Some(&dec!(1250))
    );
}

#[tokio::test]
async fn test_history_lists_negative_cash_as_borrowing() {
    let d1 = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let d2 = NaiveDate::from_ymd_opt(2024, 1, 2).unwrap();

    // A margin account: $10K of stock bought with $2K borrowed (cash -2K), then repaid.
    let mut borrowed = create_account_valuation("margin-1", d1, dec!(8000));
    borrowed.cash_balance = dec!(-2000);
    borrowed.cash_balance_base = dec!(-2000);
    borrowed.investment_market_value = dec!(10000);
    borrowed.investment_market_value_base = dec!(10000);
    let mut repaid = create_account_valuation("margin-1", d2, dec!(10500));
    repaid.cash_balance = dec!(500);
    repaid.cash_balance_base = dec!(500);
    repaid.investment_market_value = dec!(10000);
    repaid.investment_market_value_base = dec!(10000);

    let service = create_net_worth_service_with_valuations(
        vec![create_test_account("margin-1", "SECURITIES", "USD")],
        vec![],
        vec![],
        vec![],
        vec![borrowed, repaid],
    );

    let history = service.get_net_worth_history(d1, d2).await.unwrap();

    assert_eq!(history.len(), 2);
    assert_eq!(history[0].net_worth, dec!(8000));
    assert_eq!(history[0].total_assets, dec!(10000));
    assert_eq!(history[0].total_liabilities, dec!(2000));
    assert_eq!(history[0].breakdown.get("investments"), Some(&dec!(10000)));
    assert_eq!(history[0].breakdown.get("cash"), None);
    assert_eq!(
        history[0].breakdown.get("BORROWING:margin-1"),
        Some(&dec!(2000))
    );

    assert_eq!(history[1].net_worth, dec!(10500));
    assert_eq!(history[1].total_liabilities, Decimal::ZERO);
    assert_eq!(history[1].breakdown.get("cash"), Some(&dec!(500)));
    assert_eq!(history[1].breakdown.get("BORROWING:margin-1"), None);
}

#[tokio::test]
async fn test_history_alt_asset_quote_after_range_start_before_first_portfolio_date_seeds_first_point(
) {
    let start = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let quote_date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    let first_portfolio_date = NaiveDate::from_ymd_opt(2024, 2, 1).unwrap();

    let property = create_test_asset("PROP-house", AssetKind::Property, "USD");
    let valuations = vec![create_total_valuation(
        first_portfolio_date,
        dec!(100000),
        dec!(100000),
    )];
    let quotes = vec![create_test_quote(
        "PROP-house",
        dec!(450000),
        quote_date,
        "USD",
    )];

    let service = create_net_worth_service_with_valuations(
        vec![],
        vec![property],
        vec![],
        quotes,
        valuations,
    );

    let history = service
        .get_net_worth_history(start, first_portfolio_date)
        .await
        .unwrap();

    assert_eq!(history.len(), 1);
    assert_eq!(history[0].date, first_portfolio_date);
    assert_eq!(history[0].portfolio_value, dec!(100000));
    assert_eq!(history[0].alternative_assets_value, dec!(450000));
    assert_eq!(history[0].net_worth, dec!(550000));
}

#[tokio::test]
async fn test_history_includes_closed_non_archived_accounts() {
    let d1 = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let closed_account =
        create_test_account_with_archive_state("closed-1", "SECURITIES", "USD", false, false);
    let mut valuation = create_total_valuation(d1, dec!(50000), dec!(48000));
    valuation.id = "closed-1_2024-01-01".to_string();
    valuation.account_id = "closed-1".to_string();

    let service = create_net_worth_service_with_valuations(
        vec![closed_account],
        vec![],
        vec![],
        vec![],
        vec![valuation],
    );

    let history = service.get_net_worth_history(d1, d1).await.unwrap();

    assert_eq!(history.len(), 1);
    assert_eq!(history[0].portfolio_value, dec!(50000));
    assert_eq!(history[0].net_worth, dec!(50000));
}

#[tokio::test]
async fn test_history_alt_assets_only_no_portfolio() {
    // Edge case: user only has alternative assets, no portfolio
    let d1 = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let d2 = NaiveDate::from_ymd_opt(2024, 1, 2).unwrap();

    let property = create_test_asset("PROP-house", AssetKind::Property, "USD");
    let quotes = vec![
        create_test_quote("PROP-house", dec!(400000), d1, "USD"),
        create_test_quote("PROP-house", dec!(410000), d2, "USD"),
    ];

    let service = create_net_worth_service_with_valuations(
        vec![],
        vec![property],
        vec![],
        quotes,
        vec![], // No portfolio valuations
    );

    let history = service.get_net_worth_history(d1, d2).await.unwrap();

    assert_eq!(history.len(), 2);
    assert_eq!(history[0].portfolio_value, Decimal::ZERO);
    assert_eq!(history[0].alternative_assets_value, dec!(400000));
    assert_eq!(history[0].net_worth, dec!(400000));
    assert_eq!(history[0].net_contribution, Decimal::ZERO);

    assert_eq!(history[1].alternative_assets_value, dec!(410000));
    assert_eq!(history[1].net_worth, dec!(410000));
}

#[tokio::test]
async fn test_history_ownership_percentage_discounts_alt_assets_and_liabilities() {
    // A 50%-owned property valued by quotes (seed value on d1, quote path on d2)
    // and a 50%-owned mortgage valued from its unconfirmed principal. History
    // must count only the user's share and match the point-in-time totals.
    let d1 = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let d2 = NaiveDate::from_ymd_opt(2024, 1, 2).unwrap();

    let mut property = create_test_asset("PROP-shared", AssetKind::Property, "USD");
    property.metadata = Some(json!({ "ownership_pct": "50" }));
    let mut mortgage = create_test_asset("LIAB-shared", AssetKind::Liability, "USD");
    mortgage.metadata = Some(json!({
        "original_amount": "300000",
        "origination_date": d1.to_string(),
        "ownership_pct": "50",
    }));
    let quotes = vec![
        create_test_quote("PROP-shared", dec!(400000), d1, "USD"),
        create_test_quote("PROP-shared", dec!(410000), d2, "USD"),
    ];

    let service = create_net_worth_service_with_valuations(
        vec![],
        vec![property, mortgage],
        vec![],
        quotes,
        vec![], // No portfolio valuations
    );

    let history = service.get_net_worth_history(d1, d2).await.unwrap();

    assert_eq!(history.len(), 2);
    assert_eq!(history[0].alternative_assets_value, dec!(200000));
    assert_eq!(history[0].total_liabilities, dec!(150000));
    assert_eq!(history[0].net_worth, dec!(50000));
    assert_eq!(history[0].breakdown.get("properties"), Some(&dec!(200000)));
    assert_eq!(history[0].breakdown.get("LIAB-shared"), Some(&dec!(150000)));

    assert_eq!(history[1].alternative_assets_value, dec!(205000));
    assert_eq!(history[1].net_worth, dec!(55000));

    for point in &history {
        let at_date = service.get_net_worth(point.date).await.unwrap();
        assert_eq!(at_date.net_worth, point.net_worth);
        assert_eq!(at_date.liabilities.total, point.total_liabilities);
    }
}

#[tokio::test]
async fn test_history_ownership_percentage_applies_to_each_days_converted_value() {
    // The home keeps one value while the rate moves: every day counts the
    // user's share of that day's converted value, as the point-in-time does.
    let d1 = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let d2 = NaiveDate::from_ymd_opt(2024, 1, 2).unwrap();

    let mut home = create_test_asset("PROP-eur", AssetKind::Property, "EUR");
    home.metadata = Some(json!({ "ownership_pct": "50" }));
    let quotes = vec![
        create_test_quote("PROP-eur", dec!(100000), d1, "EUR"),
        create_test_quote("PROP-eur", dec!(100000), d2, "EUR"),
    ];
    let mut fx = MockFxService::new("USD");
    fx.dated_rates = HashMap::from([(d1, dec!(1.10)), (d2, dec!(1.20))]);
    let service =
        create_net_worth_service_with_fx(vec![], vec![home], vec![], quotes, vec![], Arc::new(fx));

    let history = service.get_net_worth_history(d1, d2).await.unwrap();

    let totals: Vec<_> = history.iter().map(|point| point.net_worth).collect();
    assert_eq!(totals, vec![dec!(55000), dec!(60000)]);
    for point in &history {
        let at_date = service.get_net_worth(point.date).await.unwrap();
        assert_eq!(at_date.net_worth, point.net_worth);
    }
}

#[tokio::test]
async fn test_history_and_point_in_time_round_owned_shares_alike() {
    // Each home is worth 400.0000000056 at the user's share: rounding before
    // the share, or only the sum, gives a different eighth decimal.
    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    let ids = ["PROP-a", "PROP-b"];
    let homes: Vec<Asset> = ids
        .iter()
        .map(|id| {
            let mut home = create_test_asset(id, AssetKind::Property, "EUR");
            home.metadata = Some(json!({ "ownership_pct": "40" }));
            home
        })
        .collect();
    let quotes: Vec<Quote> = ids
        .iter()
        .map(|id| create_test_quote(id, dec!(1000), date, "EUR"))
        .collect();
    let fx = || {
        let mut fx = MockFxService::new("USD");
        fx.dated_rates = HashMap::from([(date, dec!(1.000000000014))]);
        Arc::new(fx)
    };
    let service = create_net_worth_service_with_fx(
        vec![],
        homes.clone(),
        vec![],
        quotes.clone(),
        vec![],
        fx(),
    );

    let history = service.get_net_worth_history(date, date).await.unwrap();
    let at_date = service.get_net_worth(date).await.unwrap();
    assert_eq!(at_date.net_worth, dec!(800.00000002));
    assert_eq!(history[0].net_worth, at_date.net_worth);

    // The same homes held as account positions round the same way.
    let positions = ids
        .iter()
        .map(|id| create_test_position("prop1", id, dec!(1), dec!(1000), "EUR"))
        .collect();
    let held = create_net_worth_service_with_fx(
        vec![create_test_account("prop1", "PROPERTY", "USD")],
        homes,
        vec![create_test_snapshot("prop1", positions, HashMap::new())],
        quotes,
        vec![],
        fx(),
    );
    assert_eq!(
        held.get_net_worth(date).await.unwrap().net_worth,
        at_date.net_worth
    );
}

#[tokio::test]
async fn test_ownership_suffix_shows_the_share_that_is_applied() {
    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    let mut loan = create_test_asset("LIAB-a", AssetKind::Liability, "USD");
    loan.metadata = Some(json!({ "ownership_pct": "-10" }));
    let quote = create_test_quote("LIAB-a", dec!(1000), date, "USD");

    let service = create_net_worth_service(vec![], vec![loan], vec![], vec![quote]);
    let result = service.get_net_worth(date).await.unwrap();

    let row = &result.liabilities.breakdown[0];
    assert_eq!(row.value, Decimal::ZERO);
    assert!(row.name.ends_with("(0%)"), "got: {}", row.name);
}

#[tokio::test]
async fn test_asset_and_linked_liability_shares_apply_independently() {
    // Owning half of a property does not mean owing half of its mortgage: a
    // linked liability without its own share counts in full.
    let d1 = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();

    let mut property = create_test_asset("PROP-shared", AssetKind::Property, "USD");
    property.metadata = Some(json!({ "ownership_pct": "50" }));
    let mut mortgage = create_test_asset("LIAB-own", AssetKind::Liability, "USD");
    mortgage.metadata = Some(json!({
        "original_amount": "300000",
        "origination_date": d1.to_string(),
        "linked_asset_id": "PROP-shared",
    }));
    let quotes = vec![create_test_quote("PROP-shared", dec!(400000), d1, "USD")];

    let service = create_net_worth_service_with_valuations(
        vec![],
        vec![property, mortgage],
        vec![],
        quotes,
        vec![],
    );

    let history = service.get_net_worth_history(d1, d1).await.unwrap();
    assert_eq!(history[0].alternative_assets_value, dec!(200000));
    assert_eq!(history[0].total_liabilities, dec!(300000));
    assert_eq!(history[0].net_worth, dec!(-100000));

    let at_date = service.get_net_worth(d1).await.unwrap();
    assert_eq!(at_date.net_worth, dec!(-100000));
    assert_eq!(at_date.liabilities.total, dec!(300000));
}

#[tokio::test]
async fn test_history_forward_fill_alt_assets() {
    // Alt asset has quote on day 1 and day 5 only
    // Days 2-4 should forward-fill from day 1
    let d1 = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let d2 = NaiveDate::from_ymd_opt(2024, 1, 2).unwrap();
    let d3 = NaiveDate::from_ymd_opt(2024, 1, 3).unwrap();
    let d4 = NaiveDate::from_ymd_opt(2024, 1, 4).unwrap();
    let d5 = NaiveDate::from_ymd_opt(2024, 1, 5).unwrap();

    // Portfolio has data every day
    let valuations = vec![
        create_total_valuation(d1, dec!(10000), dec!(10000)),
        create_total_valuation(d2, dec!(10100), dec!(10000)),
        create_total_valuation(d3, dec!(10200), dec!(10000)),
        create_total_valuation(d4, dec!(10300), dec!(10000)),
        create_total_valuation(d5, dec!(10400), dec!(10000)),
    ];

    let property = create_test_asset("PROP-house", AssetKind::Property, "USD");
    // Only quotes on d1 and d5
    let quotes = vec![
        create_test_quote("PROP-house", dec!(200000), d1, "USD"),
        create_test_quote("PROP-house", dec!(210000), d5, "USD"),
    ];

    let service = create_net_worth_service_with_valuations(
        vec![],
        vec![property],
        vec![],
        quotes,
        valuations,
    );

    let history = service.get_net_worth_history(d1, d5).await.unwrap();

    assert_eq!(history.len(), 5);

    // Days 2-4 should have forward-filled property value of 200000
    assert_eq!(history[1].alternative_assets_value, dec!(200000));
    assert_eq!(history[2].alternative_assets_value, dec!(200000));
    assert_eq!(history[3].alternative_assets_value, dec!(200000));

    // Day 5 should have updated property value
    assert_eq!(history[4].alternative_assets_value, dec!(210000));
}

#[tokio::test]
async fn test_history_starts_from_first_portfolio_date() {
    // Alt assets have data before portfolio starts
    // History should only start from first portfolio date
    let d_before = NaiveDate::from_ymd_opt(2023, 12, 1).unwrap();
    let d1 = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let d2 = NaiveDate::from_ymd_opt(2024, 1, 2).unwrap();

    // Portfolio only starts on d1
    let valuations = vec![
        create_total_valuation(d1, dec!(50000), dec!(50000)),
        create_total_valuation(d2, dec!(51000), dec!(50000)),
    ];

    let property = create_test_asset("PROP-house", AssetKind::Property, "USD");
    // Property has quote before portfolio started
    let quotes = vec![
        create_test_quote("PROP-house", dec!(300000), d_before, "USD"),
        create_test_quote("PROP-house", dec!(310000), d2, "USD"),
    ];

    let service = create_net_worth_service_with_valuations(
        vec![],
        vec![property],
        vec![],
        quotes,
        valuations,
    );

    // Query includes d_before, but history should start from d1
    let history = service.get_net_worth_history(d_before, d2).await.unwrap();

    // Should only have 2 points (d1 and d2), not 3
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].date, d1);

    // d1 should use forward-filled property value from d_before
    assert_eq!(history[0].portfolio_value, dec!(50000));
    assert_eq!(history[0].alternative_assets_value, dec!(300000));
    assert_eq!(history[0].net_worth, dec!(350000));
}

#[tokio::test]
async fn test_history_empty_range() {
    // Query range before any data exists
    let d1 = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let d2 = NaiveDate::from_ymd_opt(2024, 1, 5).unwrap();
    let d_after = NaiveDate::from_ymd_opt(2024, 2, 1).unwrap();

    let valuations = vec![create_total_valuation(d_after, dec!(50000), dec!(50000))];

    let service =
        create_net_worth_service_with_valuations(vec![], vec![], vec![], vec![], valuations);

    // Query before any data
    let history = service.get_net_worth_history(d1, d2).await.unwrap();

    assert!(history.is_empty(), "Should return empty history");
}

#[tokio::test]
async fn test_history_single_day() {
    let d1 = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();

    let valuations = vec![create_total_valuation(d1, dec!(100000), dec!(90000))];

    let property = create_test_asset("PROP-house", AssetKind::Property, "USD");
    let quotes = vec![create_test_quote("PROP-house", dec!(500000), d1, "USD")];

    let service = create_net_worth_service_with_valuations(
        vec![],
        vec![property],
        vec![],
        quotes,
        valuations,
    );

    let history = service.get_net_worth_history(d1, d1).await.unwrap();

    assert_eq!(history.len(), 1);
    assert_eq!(history[0].date, d1);
    assert_eq!(history[0].portfolio_value, dec!(100000));
    assert_eq!(history[0].alternative_assets_value, dec!(500000));
    assert_eq!(history[0].net_worth, dec!(600000));
    assert_eq!(history[0].net_contribution, dec!(90000));
}

#[tokio::test]
async fn test_history_liability_reduction_is_positive_gain() {
    // Test that paying down debt shows as positive contribution to net worth
    let d1 = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let d2 = NaiveDate::from_ymd_opt(2024, 1, 31).unwrap();

    let valuations = vec![
        create_total_valuation(d1, dec!(50000), dec!(50000)), // No portfolio gain
        create_total_valuation(d2, dec!(50000), dec!(50000)),
    ];

    let liability = create_test_asset("LIAB-mortgage", AssetKind::Liability, "USD");
    let quotes = vec![
        create_test_quote("LIAB-mortgage", dec!(200000), d1, "USD"),
        create_test_quote("LIAB-mortgage", dec!(195000), d2, "USD"), // Paid $5K
    ];

    let service = create_net_worth_service_with_valuations(
        vec![],
        vec![liability],
        vec![],
        quotes,
        valuations,
    );

    let history = service.get_net_worth_history(d1, d2).await.unwrap();

    assert_eq!(history.len(), 2);

    // Day 1: Net worth = 50K - 200K = -150K
    assert_eq!(history[0].net_worth, dec!(-150000));

    // Day 31: Net worth = 50K - 195K = -145K
    assert_eq!(history[1].net_worth, dec!(-145000));

    // Gain from liability reduction
    let liability_reduction = history[0].total_liabilities - history[1].total_liabilities;
    assert_eq!(liability_reduction, dec!(5000));
}

#[tokio::test]
async fn test_history_contribution_adjusted_gain() {
    // Verify that deposits don't count as gain
    let d1 = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let d2 = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();

    // Day 1: 100K portfolio, 95K contributed (5K gain)
    // Day 15: 150K portfolio, 140K contributed (10K gain)
    // User deposited 45K, market gained 5K
    let valuations = vec![
        create_total_valuation(d1, dec!(100000), dec!(95000)),
        create_total_valuation(d2, dec!(150000), dec!(140000)),
    ];

    let service =
        create_net_worth_service_with_valuations(vec![], vec![], vec![], vec![], valuations);

    let history = service.get_net_worth_history(d1, d2).await.unwrap();

    assert_eq!(history.len(), 2);

    let first = &history[0];
    let last = &history[1];

    // Net worth increased by 50K
    let net_worth_change = last.net_worth - first.net_worth;
    assert_eq!(net_worth_change, dec!(50000));

    // But contribution-adjusted gain is only 5K
    let portfolio_gain = (last.portfolio_value - last.net_contribution)
        - (first.portfolio_value - first.net_contribution);
    assert_eq!(portfolio_gain, dec!(5000));
}

#[tokio::test]
async fn test_history_multiple_alt_assets() {
    // Multiple alternative assets, each with different update schedules
    let d1 = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let d2 = NaiveDate::from_ymd_opt(2024, 1, 2).unwrap();
    let d3 = NaiveDate::from_ymd_opt(2024, 1, 3).unwrap();

    let valuations = vec![
        create_total_valuation(d1, dec!(10000), dec!(10000)),
        create_total_valuation(d2, dec!(10000), dec!(10000)),
        create_total_valuation(d3, dec!(10000), dec!(10000)),
    ];

    let property = create_test_asset("PROP-house", AssetKind::Property, "USD");
    let gold = create_test_asset("PREC-gold", AssetKind::PreciousMetal, "USD");
    let mortgage = create_test_asset("LIAB-mortgage", AssetKind::Liability, "USD");

    let quotes = vec![
        // Property: updates d1 and d3
        create_test_quote("PROP-house", dec!(500000), d1, "USD"),
        create_test_quote("PROP-house", dec!(510000), d3, "USD"),
        // Gold: updates d1 and d2
        create_test_quote("PREC-gold", dec!(5000), d1, "USD"),
        create_test_quote("PREC-gold", dec!(5500), d2, "USD"),
        // Mortgage: only d1
        create_test_quote("LIAB-mortgage", dec!(200000), d1, "USD"),
    ];

    let service = create_net_worth_service_with_valuations(
        vec![],
        vec![property, gold, mortgage],
        vec![],
        quotes,
        valuations,
    );

    let history = service.get_net_worth_history(d1, d3).await.unwrap();

    assert_eq!(history.len(), 3);

    // Day 1: 10K + 500K + 5K - 200K = 315K
    assert_eq!(history[0].portfolio_value, dec!(10000));
    assert_eq!(history[0].alternative_assets_value, dec!(505000)); // 500K + 5K
    assert_eq!(history[0].total_liabilities, dec!(200000));
    assert_eq!(history[0].net_worth, dec!(315000));
    assert_eq!(history[0].breakdown.get("investments"), Some(&dec!(10000)));
    assert_eq!(history[0].breakdown.get("properties"), Some(&dec!(500000)));
    assert_eq!(
        history[0].breakdown.get("preciousMetals"),
        Some(&dec!(5000))
    );
    assert_eq!(
        history[0].breakdown.get("LIAB-mortgage"),
        Some(&dec!(200000))
    );

    // Day 2: 10K + 500K + 5.5K - 200K = 315.5K (gold updated, property forward-filled)
    assert_eq!(history[1].alternative_assets_value, dec!(505500)); // 500K + 5.5K
    assert_eq!(history[1].net_worth, dec!(315500));

    // Day 3: 10K + 510K + 5.5K - 200K = 325.5K (property updated, gold forward-filled)
    assert_eq!(history[2].alternative_assets_value, dec!(515500)); // 510K + 5.5K
    assert_eq!(history[2].net_worth, dec!(325500));
    assert_eq!(history[2].breakdown.get("properties"), Some(&dec!(510000)));
    assert_eq!(
        history[2].breakdown.get("preciousMetals"),
        Some(&dec!(5500))
    );
}

/// The history reads every account's stored rows. `#[tokio::test]` runs a
/// current-thread runtime, which polls tasks on the test's thread, so a read
/// there would hold the runtime (and a synchronous desktop command would hold
/// the UI thread).
#[tokio::test]
async fn test_history_reads_valuations_off_the_async_worker() {
    let d1 = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let account_repo = Arc::new(MockAccountRepository::new(vec![create_test_account(
        "account-1",
        account_types::SECURITIES,
        "USD",
    )]));
    let valuations = Arc::new(MockValuationRepository::new(vec![create_total_valuation(
        d1,
        dec!(100),
        dec!(100),
    )]));
    let service = NetWorthService::new(
        Arc::new(RwLock::new("USD".to_string())),
        account_repo.clone(),
        Arc::new(MockAssetRepository::new(vec![])),
        Arc::new(SnapshotService::new(
            Arc::new(RwLock::new("UTC".to_string())),
            account_repo,
            Arc::new(MockSnapshotRepository::new(vec![])),
            Arc::new(InMemoryActivityRepository::new(Vec::new(), HashSet::new())),
        )),
        Arc::new(MockMarketDataRepository::new(vec![])),
        valuations.clone(),
        Arc::new(MockFxService::new("USD")),
    );

    let history = service.get_net_worth_history(d1, d1).await.unwrap();

    assert_eq!(history.len(), 1);
    let readers = valuations.readers.lock().unwrap();
    assert!(!readers.is_empty(), "the history must read valuations");
    assert!(
        !readers.contains(&std::thread::current().id()),
        "the history read valuations on the async worker"
    );
}

/// Net worth on a date reads stored valuations and every asset's quote
/// history, so like the history it must not run on the async worker (Health
/// Center's full check calls it too).
#[tokio::test]
async fn test_net_worth_reads_valuations_off_the_async_worker() {
    let d1 = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let account_repo = Arc::new(MockAccountRepository::new(vec![create_test_account(
        "account-1",
        account_types::SECURITIES,
        "USD",
    )]));
    let valuations = Arc::new(MockValuationRepository::new(vec![create_total_valuation(
        d1,
        dec!(100),
        dec!(100),
    )]));
    let service = NetWorthService::new(
        Arc::new(RwLock::new("USD".to_string())),
        account_repo.clone(),
        Arc::new(MockAssetRepository::new(vec![])),
        Arc::new(SnapshotService::new(
            Arc::new(RwLock::new("UTC".to_string())),
            account_repo,
            Arc::new(MockSnapshotRepository::new(vec![])),
            Arc::new(InMemoryActivityRepository::new(Vec::new(), HashSet::new())),
        )),
        Arc::new(MockMarketDataRepository::new(vec![])),
        valuations.clone(),
        Arc::new(MockFxService::new("USD")),
    );

    service.get_net_worth(d1).await.unwrap();

    let readers = valuations.readers.lock().unwrap();
    assert!(!readers.is_empty(), "net worth must read valuations");
    assert!(
        !readers.contains(&std::thread::current().id()),
        "net worth read valuations on the async worker"
    );
}

// ============================================================================
// Archive Behavior Tests
// ============================================================================

fn create_test_account_with_archive_state(
    id: &str,
    account_type: &str,
    currency: &str,
    is_active: bool,
    is_archived: bool,
) -> Account {
    let now = Utc::now().naive_utc();
    Account {
        id: id.to_string(),
        name: format!("Test Account {}", id),
        account_type: account_type.to_string(),
        group: None,
        currency: currency.to_string(),
        is_default: false,
        is_active,
        created_at: now,
        updated_at: now,
        platform_id: None,
        account_number: None,
        meta: None,
        provider: None,
        provider_account_id: None,
        is_archived,
        tracking_mode: crate::accounts::TrackingMode::NotSet,
    }
}

#[tokio::test]
async fn test_closed_account_in_net_worth_when_not_archived() {
    // Account is closed (is_active=false) but NOT archived (is_archived=false)
    // Should be included in net worth calculations
    let account =
        create_test_account_with_archive_state("closed_acc", "SECURITIES", "USD", false, false);
    let asset = create_test_asset("AAPL", AssetKind::Investment, "USD");
    let position = create_test_position("closed_acc", "AAPL", dec!(100), dec!(15000), "USD");
    let snapshot = create_test_snapshot("closed_acc", vec![position], HashMap::new());
    let quote = create_test_quote(
        "AAPL",
        dec!(200),
        NaiveDate::from_ymd_opt(2024, 1, 15).unwrap(),
        "USD",
    );

    let service = create_net_worth_service(vec![account], vec![asset], vec![snapshot], vec![quote]);

    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    let result = service.get_net_worth(date).await.unwrap();

    // Closed but non-archived account should be included
    // 100 shares * $200 = $20,000
    assert_eq!(result.net_worth, dec!(20000));
    assert_eq!(result.assets.total, dec!(20000));
}

#[tokio::test]
async fn test_archived_account_excluded_from_net_worth() {
    // Account is archived (is_archived=true)
    // Should be excluded from net worth calculations
    let account =
        create_test_account_with_archive_state("archived_acc", "SECURITIES", "USD", true, true);
    let asset = create_test_asset("AAPL", AssetKind::Investment, "USD");
    let position = create_test_position("archived_acc", "AAPL", dec!(100), dec!(15000), "USD");
    let snapshot = create_test_snapshot("archived_acc", vec![position], HashMap::new());
    let quote = create_test_quote(
        "AAPL",
        dec!(200),
        NaiveDate::from_ymd_opt(2024, 1, 15).unwrap(),
        "USD",
    );

    let service = create_net_worth_service(vec![account], vec![asset], vec![snapshot], vec![quote]);

    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    let result = service.get_net_worth(date).await.unwrap();

    // Archived account should be excluded - net worth should be zero
    assert_eq!(result.net_worth, Decimal::ZERO);
    assert_eq!(result.assets.total, Decimal::ZERO);
}

#[tokio::test]
async fn test_net_worth_with_mixed_account_states() {
    // Setup:
    //   - Account A: is_active=true, is_archived=false (active) - $10,000
    //   - Account B: is_active=false, is_archived=false (closed but not archived) - $5,000
    //   - Account C: is_active=true, is_archived=true (active but archived) - $15,000
    //   - Account D: is_active=false, is_archived=true (closed and archived) - $20,000
    // Expected: Only A ($10K) and B ($5K) contribute = $15K total

    let acc_a = create_test_account_with_archive_state("acc_a", "SECURITIES", "USD", true, false);
    let acc_b = create_test_account_with_archive_state("acc_b", "SECURITIES", "USD", false, false);
    let acc_c = create_test_account_with_archive_state("acc_c", "SECURITIES", "USD", true, true);
    let acc_d = create_test_account_with_archive_state("acc_d", "SECURITIES", "USD", false, true);

    let asset_a = create_test_asset("ASSET_A", AssetKind::Investment, "USD");
    let asset_b = create_test_asset("ASSET_B", AssetKind::Investment, "USD");
    let asset_c = create_test_asset("ASSET_C", AssetKind::Investment, "USD");
    let asset_d = create_test_asset("ASSET_D", AssetKind::Investment, "USD");

    let pos_a = create_test_position("acc_a", "ASSET_A", dec!(100), dec!(10000), "USD");
    let pos_b = create_test_position("acc_b", "ASSET_B", dec!(50), dec!(5000), "USD");
    let pos_c = create_test_position("acc_c", "ASSET_C", dec!(150), dec!(15000), "USD");
    let pos_d = create_test_position("acc_d", "ASSET_D", dec!(200), dec!(20000), "USD");

    let snap_a = create_test_snapshot("acc_a", vec![pos_a], HashMap::new());
    let snap_b = create_test_snapshot("acc_b", vec![pos_b], HashMap::new());
    let snap_c = create_test_snapshot("acc_c", vec![pos_c], HashMap::new());
    let snap_d = create_test_snapshot("acc_d", vec![pos_d], HashMap::new());

    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    let quote_a = create_test_quote("ASSET_A", dec!(100), date, "USD"); // $100 * 100 = $10K
    let quote_b = create_test_quote("ASSET_B", dec!(100), date, "USD"); // $100 * 50 = $5K
    let quote_c = create_test_quote("ASSET_C", dec!(100), date, "USD"); // $100 * 150 = $15K (excluded)
    let quote_d = create_test_quote("ASSET_D", dec!(100), date, "USD"); // $100 * 200 = $20K (excluded)

    let service = create_net_worth_service(
        vec![acc_a, acc_b, acc_c, acc_d],
        vec![asset_a, asset_b, asset_c, asset_d],
        vec![snap_a, snap_b, snap_c, snap_d],
        vec![quote_a, quote_b, quote_c, quote_d],
    );

    let result = service.get_net_worth(date).await.unwrap();

    // Only non-archived accounts (A and B) should be included
    // A: $10K + B: $5K = $15K total
    assert_eq!(result.net_worth, dec!(15000));
    assert_eq!(result.assets.total, dec!(15000));
}

#[tokio::test]
async fn test_all_accounts_archived_returns_zero_net_worth() {
    // All accounts are archived - net worth should be zero
    let acc1 = create_test_account_with_archive_state("archived1", "SECURITIES", "USD", true, true);
    let acc2 =
        create_test_account_with_archive_state("archived2", "SECURITIES", "USD", false, true);

    let asset1 = create_test_asset("ASSET_1", AssetKind::Investment, "USD");
    let asset2 = create_test_asset("ASSET_2", AssetKind::Investment, "USD");

    let pos1 = create_test_position("archived1", "ASSET_1", dec!(100), dec!(10000), "USD");
    let pos2 = create_test_position("archived2", "ASSET_2", dec!(200), dec!(20000), "USD");

    let snap1 = create_test_snapshot("archived1", vec![pos1], HashMap::new());
    let snap2 = create_test_snapshot("archived2", vec![pos2], HashMap::new());

    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    let quote1 = create_test_quote("ASSET_1", dec!(150), date, "USD");
    let quote2 = create_test_quote("ASSET_2", dec!(150), date, "USD");

    let service = create_net_worth_service(
        vec![acc1, acc2],
        vec![asset1, asset2],
        vec![snap1, snap2],
        vec![quote1, quote2],
    );

    let result = service.get_net_worth(date).await.unwrap();

    // All accounts are archived - should return zero
    assert_eq!(result.net_worth, Decimal::ZERO);
    assert_eq!(result.assets.total, Decimal::ZERO);
}

#[tokio::test]
async fn test_newly_created_account_has_default_archive_values_net_worth() {
    // Verify default values for newly created accounts
    let account = Account::default();
    assert!(
        !account.is_archived,
        "New accounts should not be archived by default"
    );

    let account = create_test_account("new_acc", "SECURITIES", "USD");
    assert!(
        !account.is_archived,
        "Test helper should create non-archived accounts"
    );
    assert!(
        account.is_active,
        "Test helper should create active accounts"
    );
}

// ============================================================================
// Regression Tests
// ============================================================================

/// Regression: a liability that has a future-dated $0 quote (e.g. a mortgage planned
/// payoff date) must NOT appear as fully paid-off when computing net worth today.
/// The `get_latest_quote_as_of` logic filters quotes to those on or before the
/// requested date, so the future $0 row should be ignored and the most-recent
/// past balance ($180,000) should be used instead.
#[tokio::test]
async fn test_liability_with_future_zero_quote_is_included_at_past_balance() {
    let valuation_date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();

    // A mortgage LIABILITY account and asset
    let liab_account = create_test_account("liab-mortgage", "LIABILITY", "USD");
    let liab_asset = create_test_asset("LIAB-mortgage-reg", AssetKind::Liability, "USD");

    // The position records the outstanding balance as quantity=1, cost-basis=180_000
    let liab_position = create_test_position(
        "liab-mortgage",
        "LIAB-mortgage-reg",
        dec!(1),
        dec!(180000),
        "USD",
    );
    let liab_snapshot = create_test_snapshot("liab-mortgage", vec![liab_position], HashMap::new());

    // Two quotes for the same liability:
    //   • 2024-01-10: current outstanding balance = $180,000
    //   • 2041-01-01: planned payoff date recorded as $0 (future-dated)
    let past_quote = create_test_quote(
        "LIAB-mortgage-reg",
        dec!(180000),
        NaiveDate::from_ymd_opt(2024, 1, 10).unwrap(),
        "USD",
    );
    let future_zero_quote = create_test_quote(
        "LIAB-mortgage-reg",
        dec!(0),
        NaiveDate::from_ymd_opt(2041, 1, 1).unwrap(),
        "USD",
    );

    let service = create_net_worth_service(
        vec![liab_account],
        vec![liab_asset],
        vec![liab_snapshot],
        vec![past_quote, future_zero_quote],
    );

    let result = service.get_net_worth(valuation_date).await.unwrap();

    // The future $0 quote must be excluded; the liability must appear at $180,000.
    assert_eq!(
        result.liabilities.total,
        dec!(180000),
        "liability with a future-dated $0 quote should be valued at the most-recent past quote"
    );
    // Net worth = assets (0) - liabilities (180_000) = -180_000
    assert_eq!(result.net_worth, dec!(-180000));
}

#[tokio::test]
async fn automated_loan_net_worth_and_history_use_the_same_as_of_balance() {
    let start = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
    let end = NaiveDate::from_ymd_opt(2026, 4, 15).unwrap();
    let mut asset = create_test_asset("LIAB-automatic", AssetKind::Liability, "USD");
    asset.metadata = Some(serde_json::json!({
        "loan_projection": {"version": 1,"annualRate":0,"paymentAmount":100,"frequency":"monthly","firstPaymentDate":"2026-02-01","amortizationEndDate":"2027-01-01"},
        "loan_events": [{"type":"extra_repayment","effectiveDate":"2026-04-10","amount":200}]
    }));
    let service = create_net_worth_service(
        vec![],
        vec![asset],
        vec![],
        vec![create_test_quote(
            "LIAB-automatic",
            dec!(1200),
            start,
            "USD",
        )],
    );
    let current = service.get_net_worth(end).await.unwrap();
    let history = service.get_net_worth_history(start, end).await.unwrap();
    assert_eq!(current.liabilities.total, dec!(700));
    assert_eq!(history.last().unwrap().total_liabilities, dec!(700));
    assert_eq!(
        history
            .iter()
            .find(|p| p.date == NaiveDate::from_ymd_opt(2026, 3, 1).unwrap())
            .unwrap()
            .total_liabilities,
        dec!(1000)
    );
}

/// An automatic loan is valued on the as-of date, so only a manual one goes stale.
#[tokio::test]
async fn automated_loan_is_never_stale_but_a_manual_one_is() {
    let recorded = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
    let as_of = NaiveDate::from_ymd_opt(2026, 6, 1).unwrap();
    let mut automatic = create_test_asset("LIAB-automatic", AssetKind::Liability, "USD");
    automatic.metadata = Some(serde_json::json!({
        "loan_projection": {"version": 1,"annualRate":0,"paymentAmount":100,"frequency":"monthly","firstPaymentDate":"2026-02-01","amortizationEndDate":"2027-01-01"}
    }));
    let manual = create_test_asset("LIAB-manual", AssetKind::Liability, "USD");
    let service = create_net_worth_service(
        vec![],
        vec![automatic, manual],
        vec![],
        vec![
            create_test_quote("LIAB-automatic", dec!(1200), recorded, "USD"),
            create_test_quote("LIAB-manual", dec!(5000), recorded, "USD"),
        ],
    );

    let result = service.get_net_worth(as_of).await.unwrap();

    assert_eq!(result.liabilities.total, dec!(5700));
    let stale: Vec<_> = result
        .stale_assets
        .iter()
        .map(|asset| asset.asset_id.as_str())
        .collect();
    assert_eq!(stale, vec!["LIAB-manual"]);
}

#[tokio::test]
async fn loan_history_before_first_confirmation_matches_point_in_time() {
    let start = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
    let as_of = NaiveDate::from_ymd_opt(2026, 2, 15).unwrap();
    let confirmation = NaiveDate::from_ymd_opt(2026, 4, 1).unwrap();
    let mut asset = create_test_asset("LIAB-history", AssetKind::Liability, "USD");
    asset.metadata = Some(serde_json::json!({
        "original_amount":"1200", "origination_date":"2026-01-01",
        "loan_projection":{"version": 1,"annualRate":0,"paymentAmount":100,"frequency":"monthly","firstPaymentDate":"2026-02-01","amortizationEndDate":"2027-01-01"}
    }));
    let service = create_net_worth_service(
        vec![],
        vec![asset],
        vec![],
        vec![create_test_quote(
            "LIAB-history",
            dec!(950),
            confirmation,
            "USD",
        )],
    );
    assert_eq!(
        service
            .get_net_worth(as_of)
            .await
            .unwrap()
            .liabilities
            .total,
        dec!(1100)
    );
    assert_eq!(
        service
            .get_net_worth_history(start, as_of)
            .await
            .unwrap()
            .last()
            .unwrap()
            .total_liabilities,
        dec!(1100)
    );
}

/// Loan payments for net worth, as the account repository would read them.
struct TaggedPayments(HashMap<String, Vec<crate::assets::loan::StoredPayment>>);

#[async_trait]
impl crate::assets::AlternativeAssetRepositoryTrait for TaggedPayments {
    async fn delete_alternative_asset(&self, _: &str) -> Result<Vec<crate::activities::Activity>> {
        unimplemented!("not used by net worth")
    }
    async fn update_asset_metadata(&self, _: &str, _: Option<serde_json::Value>) -> Result<()> {
        unimplemented!("not used by net worth")
    }
    fn find_liabilities_linked_to(&self, _: &str) -> Result<Vec<String>> {
        unimplemented!("not used by net worth")
    }
    async fn update_asset_details(
        &self,
        _: &str,
        _: Option<&str>,
        _: Option<&str>,
        _: Option<serde_json::Value>,
        _: Option<&str>,
    ) -> Result<()> {
        unimplemented!("not used by net worth")
    }
    fn loan_payments(
        &self,
        loan_ids: &[String],
    ) -> Result<HashMap<String, Vec<crate::assets::loan::StoredPayment>>> {
        Ok(self
            .0
            .iter()
            .filter(|(id, _)| loan_ids.contains(id))
            .map(|(id, payments)| (id.clone(), payments.clone()))
            .collect())
    }
    async fn update_loan(
        &self,
        _: &str,
        _: crate::assets::LoanChange,
    ) -> Result<crate::assets::loan::LoanUpdate> {
        unimplemented!("not used by net worth")
    }
    async fn update_payment_tag(
        &self,
        _: &str,
        _: Option<&str>,
        _: crate::assets::PaymentTagChange,
    ) -> Result<Option<crate::activities::Activity>> {
        unimplemented!("not used by net worth")
    }
}

#[tokio::test]
async fn tagged_loan_payments_count_in_net_worth_and_its_history() {
    let start = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
    let end = NaiveDate::from_ymd_opt(2026, 4, 15).unwrap();
    let mut asset = create_test_asset("LIAB-paid", AssetKind::Liability, "USD");
    asset.metadata = Some(serde_json::json!({
        "loan_projection": {"version": 1,"annualRate":0,"paymentAmount":100,"frequency":"monthly","firstPaymentDate":"2026-02-01","amortizationEndDate":"2027-01-01"}
    }));
    // 10 pm on April 15 in Toronto, already April 16 in UTC.
    let payment = crate::assets::loan::StoredPayment {
        activity_id: "extra".into(),
        account_id: "chequing".into(),
        paid_at: "2026-04-16T02:00:00Z".parse().unwrap(),
        amount: 200.0,
        escrow: 0.0,
        applies_to: Some(crate::assets::loan::PaymentTarget::Extra),
    };
    let service = create_net_worth_service(
        vec![],
        vec![asset],
        vec![],
        vec![create_test_quote("LIAB-paid", dec!(1200), start, "USD")],
    )
    .with_loan_payments(
        Arc::new(TaggedPayments(HashMap::from([(
            "LIAB-paid".to_string(),
            vec![payment],
        )]))),
        Arc::new(RwLock::new("America/Toronto".to_string())),
    );
    // The same figures as a recorded extra repayment of 200 on April 15.
    let current = service.get_net_worth(end).await.unwrap();
    let history = service.get_net_worth_history(start, end).await.unwrap();
    assert_eq!(current.liabilities.total, dec!(700));
    assert_eq!(history.last().unwrap().total_liabilities, dec!(700));
}

#[tokio::test]
async fn manual_mortgage_with_a_recorded_balance_does_not_backfill_original_principal() {
    let origin = NaiveDate::from_ymd_opt(2016, 1, 1).unwrap();
    let confirmation = NaiveDate::from_ymd_opt(2026, 10, 13).unwrap();
    let before_confirmation = confirmation.pred_opt().unwrap();
    for balance in [dec!(150000), Decimal::ZERO] {
        let mut mortgage = create_test_asset("LIAB-mortgage", AssetKind::Liability, "USD");
        mortgage.metadata = Some(json!({
            "original_amount":"300000", "origination_date":origin.to_string(),
            "tracking_mode":"manual"
        }));
        let property = create_test_asset("PROP-home", AssetKind::Property, "USD");
        let service = create_net_worth_service(
            vec![],
            vec![mortgage, property],
            vec![],
            vec![
                create_test_quote("PROP-home", dec!(500000), origin, "USD"),
                create_test_quote("LIAB-mortgage", balance, confirmation, "USD"),
            ],
        );
        for date in [origin, before_confirmation] {
            assert_eq!(
                service.get_net_worth(date).await.unwrap().liabilities.total,
                Decimal::ZERO,
                "a later recorded balance must not invent debt before it"
            );
        }
        let earlier = service
            .get_net_worth_history(origin, before_confirmation)
            .await
            .unwrap();
        assert!(!earlier.is_empty());
        assert!(earlier
            .iter()
            .all(|point| point.total_liabilities.is_zero()));
        let history = service
            .get_net_worth_history(origin, confirmation)
            .await
            .unwrap();
        assert_eq!(history.first().unwrap().net_worth, dec!(500000));
        assert_eq!(history.last().unwrap().net_worth, dec!(500000) - balance);
        for point in history {
            let expected = if point.date < confirmation {
                Decimal::ZERO
            } else {
                balance
            };
            assert_eq!(point.total_liabilities, expected);
            assert_eq!(
                service
                    .get_net_worth(point.date)
                    .await
                    .unwrap()
                    .liabilities
                    .total,
                expected
            );
        }
    }
}

#[tokio::test]
async fn manual_loan_principal_matches_net_worth_history_and_dated_quotes() {
    let origin = NaiveDate::from_ymd_opt(2022, 6, 5).unwrap();
    let confirmation = origin + chrono::Days::new(10);
    let end = origin + chrono::Days::new(20);
    for recorded in [None, Some(dec!(25)), Some(dec!(0))] {
        let mut asset = create_test_asset("LIAB-manual", AssetKind::Liability, "USD");
        asset.metadata = Some(
            json!({"original_amount":"100", "origination_date":origin.to_string(), "tracking_mode":"manual"}),
        );
        let quotes = recorded
            .map(|value| vec![create_test_quote("LIAB-manual", value, confirmation, "USD")])
            .unwrap_or_default();
        let service = create_net_worth_service(vec![], vec![asset], vec![], quotes);
        assert_eq!(
            service
                .get_net_worth(origin.pred_opt().unwrap())
                .await
                .unwrap()
                .liabilities
                .total,
            dec!(0)
        );
        let history = service.get_net_worth_history(origin, end).await.unwrap();
        assert_eq!(
            history.first().unwrap().date,
            if recorded.is_some() {
                confirmation
            } else {
                origin
            }
        );
        assert_eq!(
            history.first().unwrap().total_liabilities,
            recorded.unwrap_or(dec!(100))
        );
        assert_eq!(
            history.last().unwrap().date,
            if recorded.is_some() {
                confirmation
            } else {
                end
            }
        );
        assert_eq!(
            history.last().unwrap().total_liabilities,
            recorded.unwrap_or(dec!(100))
        );
        for point in history {
            assert_eq!(
                service
                    .get_net_worth(point.date)
                    .await
                    .unwrap()
                    .liabilities
                    .total,
                point.total_liabilities
            );
        }
        let after_origin = origin + chrono::Days::new(2);
        let before_confirmation = service
            .get_net_worth_history(after_origin, after_origin)
            .await
            .unwrap();
        if recorded.is_some() {
            assert!(before_confirmation.is_empty());
        } else {
            assert_eq!(
                before_confirmation.last().unwrap().total_liabilities,
                dec!(100)
            );
        }
        assert_eq!(
            service
                .get_net_worth(after_origin)
                .await
                .unwrap()
                .liabilities
                .total,
            if recorded.is_some() {
                Decimal::ZERO
            } else {
                dec!(100)
            }
        );
    }
}

#[tokio::test]
async fn undated_manual_principal_keeps_its_creation_anchor_as_today_advances() {
    let _clock = crate::utils::clock::freeze("2026-10-13T12:00:00Z".parse().unwrap());
    let created = NaiveDate::from_ymd_opt(2026, 10, 1).unwrap();
    let mut asset = create_test_asset("LIAB-undated", AssetKind::Liability, "USD");
    asset.created_at = created.and_hms_opt(12, 0, 0).unwrap();
    asset.metadata = Some(json!({"original_amount":"9000", "tracking_mode":"manual"}));
    let property = create_test_asset("PROP-home", AssetKind::Property, "USD");
    let service = create_net_worth_service(
        vec![],
        vec![asset, property],
        vec![],
        vec![create_test_quote("PROP-home", dec!(10000), created, "USD")],
    );
    assert_eq!(
        service
            .get_net_worth(created.pred_opt().unwrap())
            .await
            .unwrap()
            .liabilities
            .total,
        dec!(0)
    );
    for now in ["2026-10-13T12:00:00Z", "2026-10-14T12:00:00Z"] {
        let instant: chrono::DateTime<Utc> = now.parse().unwrap();
        crate::utils::clock::set_frozen(instant);
        let today = instant.date_naive();
        let history = service.get_net_worth_history(created, today).await.unwrap();
        assert_eq!(history.first().unwrap().date, created);
        assert_eq!(history.last().unwrap().date, today);
        for point in history {
            assert_eq!(point.total_liabilities, dec!(9000));
            assert_eq!(point.net_worth, dec!(1000));
        }
        // A range beginning after creation must retain debt on its first point,
        // rather than introducing the same drop again on each new current day.
        let yesterday = today.pred_opt().unwrap();
        let recent = service
            .get_net_worth_history(yesterday, today)
            .await
            .unwrap();
        assert_eq!(recent.first().unwrap().date, yesterday);
        assert_eq!(recent.first().unwrap().total_liabilities, dec!(9000));
        assert_eq!(
            recent.last().unwrap().net_worth,
            recent.first().unwrap().net_worth
        );
        for date in [created, yesterday, today] {
            assert_eq!(
                service.get_net_worth(date).await.unwrap().liabilities.total,
                dec!(9000)
            );
        }
    }
}

#[tokio::test]
async fn manual_principal_history_revalues_foreign_currency_on_each_date() {
    let origin = NaiveDate::from_ymd_opt(2022, 6, 5).unwrap();
    let end = origin + chrono::Days::new(20);
    let mut asset = create_test_asset("LIAB-cad", AssetKind::Liability, "CAD");
    asset.metadata = Some(json!({"original_amount":"100", "origination_date":origin.to_string()}));
    let mut fx = MockFxService::new("USD");
    fx.dated_rates = [(origin, dec!(0.75)), (end, dec!(0.80))]
        .into_iter()
        .collect();
    let service =
        create_net_worth_service_with_fx(vec![], vec![asset], vec![], vec![], vec![], Arc::new(fx));
    let history = service.get_net_worth_history(origin, end).await.unwrap();
    assert_eq!(history.first().unwrap().total_liabilities, dec!(75));
    assert_eq!(history.last().unwrap().total_liabilities, dec!(80));
    for point in history {
        assert_eq!(
            service
                .get_net_worth(point.date)
                .await
                .unwrap()
                .liabilities
                .total,
            point.total_liabilities
        );
    }
}

#[tokio::test]
async fn undated_manual_principal_uses_the_settings_timezone() {
    let _clock = crate::utils::clock::freeze("2026-10-13T01:00:00Z".parse().unwrap());
    let created = NaiveDate::from_ymd_opt(2026, 10, 2).unwrap();
    let mut asset = create_test_asset("LIAB-undated", AssetKind::Liability, "USD");
    asset.created_at = "2026-10-03T01:00:00Z"
        .parse::<chrono::DateTime<Utc>>()
        .unwrap()
        .naive_utc();
    asset.metadata = Some(json!({"original_amount":"100"}));
    let service = create_net_worth_service(vec![], vec![asset], vec![], vec![]).with_loan_payments(
        Arc::new(TaggedPayments(HashMap::new())),
        Arc::new(RwLock::new("America/Toronto".into())),
    );
    assert_eq!(
        service
            .get_net_worth(created.pred_opt().unwrap())
            .await
            .unwrap()
            .liabilities
            .total,
        dec!(0)
    );
    assert_eq!(
        service
            .get_net_worth(created)
            .await
            .unwrap()
            .liabilities
            .total,
        dec!(100)
    );
    assert_eq!(
        service
            .get_net_worth_history(created, created)
            .await
            .unwrap()
            .last()
            .unwrap()
            .total_liabilities,
        dec!(100)
    );
}

// Independent synthetic review probes. No production changes.
use crate::fx::FxService;
use crate::test_support::in_memory::{InMemoryFxRepository, InMemoryQuoteService};

fn dates() -> [NaiveDate; 3] {
    [15, 16, 17].map(|day| NaiveDate::from_ymd_opt(2024, 1, day).unwrap())
}
fn rate(from: &str, to: &str, value: Decimal, date: NaiveDate) -> ExchangeRate {
    ExchangeRate {
        id: format!("{from}-{to}-{date}"),
        from_currency: from.into(),
        to_currency: to.into(),
        rate: value,
        source: "MANUAL".into(),
        timestamp: date.and_hms_opt(0, 0, 0).unwrap().and_utc(),
    }
}
fn real_fx() -> (Arc<InMemoryFxRepository>, Arc<FxService>) {
    let repo = Arc::new(InMemoryFxRepository::new(vec![]));
    let fx = Arc::new(FxService::new(repo.clone()));
    fx.initialize().unwrap();
    (repo, fx)
}
fn aed_service(
    accounts: Vec<Account>,
    assets: Vec<Asset>,
    snapshots: Vec<AccountStateSnapshot>,
    quotes: Vec<Quote>,
    vals: Vec<DailyAccountValuation>,
    fx: Arc<dyn FxServiceTrait>,
) -> NetWorthService {
    let account_repo = Arc::new(MockAccountRepository::new(accounts));
    let asset_repo = Arc::new(MockAssetRepository::new(assets.clone()));
    let snapshot_service = Arc::new(SnapshotService::new(
        Arc::new(RwLock::new("UTC".into())),
        account_repo.clone(),
        Arc::new(MockSnapshotRepository::new(snapshots)),
        Arc::new(InMemoryActivityRepository::new(vec![], HashSet::new())),
    ));
    NetWorthService::new(
        Arc::new(RwLock::new("AED".into())),
        account_repo,
        asset_repo,
        snapshot_service,
        Arc::new(InMemoryQuoteService::new(quotes, assets)),
        Arc::new(MockValuationRepository::new(vals)),
        fx,
    )
}

#[tokio::test]
async fn net_worth_history_memoizes_missing_pairs_only_within_each_request() {
    let [d1, d2, d3] = dates();
    let mut fx = MockFxService::new("AED");
    fx.dated_rates = HashMap::from([(d1, dec!(0.001)), (d2, dec!(0.002)), (d3, dec!(0.003))]);
    *fx.missing_pairs.write().unwrap() =
        HashSet::from([("COP".into(), "AED".into()), ("JPY".into(), "AED".into())]);
    let fx = Arc::new(fx);
    let mut loan = create_test_asset("loan", AssetKind::Liability, "COP");
    loan.metadata = Some(json!({"original_amount":"50000","origination_date":d1.to_string()}));
    let service = aed_service(
        vec![],
        vec![
            create_test_asset("home", AssetKind::Property, "COP"),
            create_test_asset("car", AssetKind::Vehicle, "COP"),
            create_test_asset("other", AssetKind::Property, "JPY"),
            create_test_asset("healthy", AssetKind::Property, "EUR"),
            create_test_asset("local", AssetKind::Property, "AED"),
            loan,
        ],
        vec![],
        vec![
            create_test_quote("home", dec!(100000), d1, "COP"),
            create_test_quote("car", dec!(200000), d1, "COP"),
            create_test_quote("other", dec!(300000), d1, "JPY"),
            create_test_quote("healthy", dec!(100000), d1, "EUR"),
            create_test_quote("local", dec!(1000), d1, "AED"),
        ],
        vec![],
        fx.clone(),
    );

    // Each request looks up each missing pair once, shared across items and days.
    for _ in 0..2 {
        fx.conversion_calls.lock().unwrap().clear();
        let history = service.get_net_worth_history(d1, d3).await.unwrap();
        assert_eq!(history.len(), 3);
        for (index, point) in history.iter().enumerate() {
            assert_eq!(point.value_status, ValuationStatus::Unavailable);
            assert_eq!(
                point.net_worth,
                dec!(1100) + dec!(100) * Decimal::from(index)
            );
            assert_eq!(
                point
                    .missing_fx
                    .iter()
                    .map(|issue| issue.item_id.as_str())
                    .collect::<HashSet<_>>(),
                HashSet::from(["home", "car", "other", "loan"])
            );
        }
        let calls = fx.conversion_calls.lock().unwrap();
        assert_eq!(calls.len(), 5);
        for (currency, expected) in [("COP", 1), ("JPY", 1), ("EUR", 3)] {
            assert_eq!(
                calls
                    .iter()
                    .filter(|(from, to, _)| from == currency && to == "AED")
                    .count(),
                expected,
                "{currency}"
            );
        }
    }

    // Newly available rates are used on the next request, on each point's date.
    fx.missing_pairs.write().unwrap().clear();
    fx.conversion_calls.lock().unwrap().clear();
    let history = service.get_net_worth_history(d1, d3).await.unwrap();
    assert_eq!(fx.conversion_calls.lock().unwrap().len(), 15);
    for (index, point) in history.iter().enumerate() {
        assert_eq!(point.value_status, ValuationStatus::Complete);
        assert!(point.missing_fx.is_empty());
        assert_eq!(
            point.net_worth,
            dec!(1650) + dec!(650) * Decimal::from(index)
        );
    }
}

#[tokio::test]
async fn net_worth_history_retries_database_errors_on_later_dates() {
    let [d1, d2, d3] = dates();
    let mut fx = MockFxService::new("AED");
    fx.database_failed_dates.insert(d1);
    fx.dated_rates = HashMap::from([(d2, dec!(0.002)), (d3, dec!(0.003))]);
    let fx = Arc::new(fx);
    let service = aed_service(
        vec![],
        vec![create_test_asset("home", AssetKind::Property, "COP")],
        vec![],
        vec![create_test_quote("home", dec!(100000), d1, "COP")],
        vec![],
        fx.clone(),
    );

    let history = service.get_net_worth_history(d1, d3).await.unwrap();
    assert_eq!(fx.conversion_calls.lock().unwrap().len(), 3);
    assert_eq!(history[0].value_status, ValuationStatus::Unavailable);
    assert_eq!(history[0].missing_fx.len(), 1);
    for (point, expected) in history[1..].iter().zip([dec!(200), dec!(300)]) {
        assert_eq!(point.net_worth, expected);
        assert_eq!(point.value_status, ValuationStatus::Complete);
        assert!(point.missing_fx.is_empty());
    }
}

#[tokio::test]
async fn net_worth_history_zero_values_do_not_require_even_a_known_missing_pair() {
    let [d1, d2, d3] = dates();
    let fx = Arc::new(MockFxService::new("AED"));
    fx.missing_pairs
        .write()
        .unwrap()
        .insert(("COP".into(), "AED".into()));
    let service = aed_service(
        vec![],
        vec![create_test_asset("home", AssetKind::Property, "COP")],
        vec![],
        vec![
            create_test_quote("home", dec!(0), d1, "COP"),
            create_test_quote("home", dec!(100000), d2, "COP"),
            create_test_quote("home", dec!(0), d3, "COP"),
        ],
        vec![],
        fx.clone(),
    );

    let history = service.get_net_worth_history(d1, d3).await.unwrap();
    assert_eq!(history.len(), 3);
    assert_eq!(fx.conversion_calls.lock().unwrap().len(), 1);
    assert_eq!(history[1].value_status, ValuationStatus::Unavailable);
    for point in [&history[0], &history[2]] {
        assert_eq!(point.net_worth, dec!(0));
        assert_eq!(point.value_status, ValuationStatus::Complete);
        assert!(point.missing_fx.is_empty());
    }
}

#[tokio::test]
async fn missing_fx_real_converter_property_missing_then_recovery() {
    let [d1, _, d3] = dates();
    let (repo, fx) = real_fx();
    let service = aed_service(
        vec![],
        vec![
            create_test_asset("home", AssetKind::Property, "COP"),
            create_test_asset("local", AssetKind::Property, "AED"),
        ],
        vec![],
        vec![
            create_test_quote("home", dec!(330000000), d1, "COP"),
            create_test_quote("local", dec!(1000), d1, "AED"),
        ],
        vec![],
        fx.clone(),
    );
    let missing = service.get_net_worth(d3).await.unwrap();
    assert_eq!(missing.value_status, ValuationStatus::Unavailable);
    assert_eq!(missing.missing_fx[0].from_currency, "COP");
    assert_eq!(missing.net_worth, dec!(1000));
    let history = service.get_net_worth_history(d1, d3).await.unwrap();
    assert_eq!(history.len(), 3);
    assert!(history.iter().all(|p| p.net_worth == dec!(1000)));
    // Restore stored USD legs, exercising the existing converter independently of #2702.
    repo.add_rates(vec![
        rate("COP", "USD", dec!(0.00025), d1),
        rate("USD", "AED", dec!(4), d1),
    ]);
    fx.initialize().unwrap();
    let restored = service.get_net_worth(d3).await.unwrap();
    let recovered_history = service.get_net_worth_history(d1, d3).await.unwrap();
    assert_eq!(restored.net_worth, dec!(331000));
    assert!(recovered_history
        .iter()
        .all(|p| p.net_worth == dec!(331000)));
}

#[tokio::test]
async fn missing_fx_real_converter_cash_positions_cards_and_loans() {
    let [date, _, _] = dates();
    let mut omissions_correct = true;
    for case in [
        "cash",
        "position",
        "card",
        "recorded-loan",
        "manual-loan",
        "automatic-loan",
    ] {
        let (repo, fx) = real_fx();
        let mut accounts = vec![];
        let mut assets = vec![create_test_asset("local", AssetKind::Property, "AED")];
        let mut snapshots = vec![];
        let mut quotes = vec![create_test_quote("local", dec!(1000), date, "AED")];
        let value = if case == "card" {
            dec!(-100000)
        } else {
            dec!(100000)
        };
        if ["cash", "position", "card"].contains(&case) {
            accounts.push(create_test_account(
                "account",
                if case == "card" {
                    account_types::CREDIT_CARD
                } else {
                    account_types::SECURITIES
                },
                "COP",
            ));
            let positions = if case == "position" {
                assets.push(create_test_asset("stock", AssetKind::Investment, "COP"));
                quotes.push(create_test_quote("stock", dec!(10000), date, "COP"));
                vec![create_test_position(
                    "account",
                    "stock",
                    dec!(10),
                    dec!(100000),
                    "COP",
                )]
            } else {
                vec![]
            };
            let cash = if case == "position" {
                HashMap::new()
            } else {
                HashMap::from([("COP".into(), value), ("AED".into(), dec!(20))])
            };
            snapshots.push(create_test_snapshot("account", positions, cash));
        } else {
            let mut loan = create_test_asset("loan", AssetKind::Liability, "COP");
            if case == "recorded-loan" {
                quotes.push(create_test_quote("loan", value, date, "COP"));
            } else {
                loan.metadata =
                    Some(json!({"original_amount":"100000","origination_date":date.to_string()}));
                if case == "automatic-loan" {
                    loan.metadata.as_mut().unwrap()["loan_projection"] = json!({"version":1,"annualRate":0,"paymentAmount":100,"frequency":"monthly","firstPaymentDate":"2024-02-01","amortizationEndDate":"2025-01-01"});
                }
            }
            assets.push(loan);
        }
        let service = aed_service(accounts, assets, snapshots, quotes, vec![], fx.clone());
        let missing = service.get_net_worth(date).await.unwrap();
        assert_eq!(missing.value_status, ValuationStatus::Unavailable, "{case}");
        assert!(!missing.missing_fx.is_empty(), "{case}");
        omissions_correct &= missing.net_worth
            == if case == "cash" {
                dec!(1020)
            } else {
                dec!(1000)
            };
        if case.contains("loan") {
            let h = service.get_net_worth_history(date, date).await.unwrap();
            omissions_correct &= h[0].net_worth == dec!(1000);
        }
        repo.add_rates(vec![rate("COP", "AED", dec!(0.001), date)]);
        fx.initialize().unwrap();
        let restored = service.get_net_worth(date).await.unwrap();
        assert_eq!(restored.value_status, ValuationStatus::Complete, "{case}");
        assert!(restored.missing_fx.is_empty(), "{case}");
        let expected = match case {
            "cash" => dec!(1120),
            "position" => dec!(1100),
            "card" => dec!(920),
            _ => dec!(900),
        };
        assert_eq!(restored.net_worth, expected, "{case}");
        if case.contains("loan") {
            let history = service.get_net_worth_history(date, date).await.unwrap();
            assert_eq!(history[0].net_worth, expected, "{case} history");
        }
    }
    assert!(
        omissions_correct,
        "all missing currencies should be omitted"
    );
}

#[tokio::test]
async fn missing_fx_failed_dates_mark_history_and_current_unavailable_then_recover() {
    let [d1, d2, d3] = dates();
    let mut failures_correct = true;
    for kind in ["property", "recorded-loan", "manual-loan", "automatic-loan"] {
        let mut fx = MockFxService::new("AED");
        fx.dated_rates = HashMap::from([(d1, dec!(0.001)), (d3, dec!(0.002))]);
        fx.failed_dates.insert(d2);
        let mut asset = create_test_asset(
            "foreign",
            if kind == "property" {
                AssetKind::Property
            } else {
                AssetKind::Liability
            },
            "COP",
        );
        let mut quotes = vec![create_test_quote("local", dec!(1000), d1, "AED")];
        if kind == "property" || kind == "recorded-loan" {
            quotes.extend([
                create_test_quote("foreign", dec!(100000), d1, "COP"),
                create_test_quote("foreign", dec!(200000), d2, "COP"),
            ]);
        } else {
            asset.metadata =
                Some(json!({"original_amount":"100000","origination_date":d1.to_string()}));
            if kind == "automatic-loan" {
                asset.metadata.as_mut().unwrap()["loan_projection"] = json!({"version":1,"annualRate":0,"paymentAmount":100,"frequency":"monthly","firstPaymentDate":"2024-02-01","amortizationEndDate":"2025-01-01"});
            }
        }
        let service = aed_service(
            vec![],
            vec![
                asset,
                create_test_asset("local", AssetKind::Property, "AED"),
            ],
            vec![],
            quotes,
            vec![],
            Arc::new(fx),
        );
        let history = service.get_net_worth_history(d1, d3).await.unwrap();
        let sign = if kind == "property" {
            dec!(1)
        } else {
            dec!(-1)
        };
        let end = if kind == "property" || kind == "recorded-loan" {
            dec!(400)
        } else {
            dec!(200)
        };
        failures_correct &= history.iter().map(|p| p.net_worth).collect::<Vec<_>>()
            == vec![
                dec!(1000) + sign * dec!(100),
                dec!(1000),
                dec!(1000) + sign * end,
            ];
        failures_correct &= service.get_net_worth(d2).await.unwrap().net_worth == dec!(1000);
        assert_eq!(history[1].value_status, ValuationStatus::Unavailable);
        assert_eq!(history[0].value_status, ValuationStatus::Complete);
        assert_eq!(history[2].value_status, ValuationStatus::Complete);
        assert_eq!(
            service.get_net_worth(d3).await.unwrap().net_worth,
            dec!(1000) + sign * end
        );
    }
    assert!(failures_correct, "failed-date behavior");
}

#[tokio::test]
async fn missing_fx_stored_unavailable_account_valuations_bypass_conversion() {
    let [d1, _, d3] = dates();
    let (repo, fx) = real_fx();
    let mut vals = vec![];
    for date in dates() {
        let mut v = create_account_valuation("account", date, dec!(0));
        v.account_currency = "COP".into();
        v.base_currency = "AED".into();
        v.cash_balance = dec!(100000);
        v.total_value = dec!(100000);
        v.value_status = ValuationStatus::Unavailable;
        v.fx_rate_to_base = dec!(0);
        vals.push(v);
    }
    let service = aed_service(
        vec![create_test_account("account", account_types::CASH, "COP")],
        vec![],
        vec![create_test_snapshot(
            "account",
            vec![],
            HashMap::from([("COP".into(), dec!(100000))]),
        )],
        vec![],
        vals,
        fx.clone(),
    );
    assert_eq!(service.get_net_worth(d3).await.unwrap().net_worth, dec!(0));
    repo.add_rates(vec![rate("COP", "AED", dec!(0.001), d1)]);
    fx.initialize().unwrap();
    let current = service.get_net_worth(d3).await.unwrap();
    let history = service.get_net_worth_history(d1, d3).await.unwrap();
    assert_eq!(current.net_worth, dec!(0));
    assert!(history.iter().all(|p| p.net_worth == dec!(0)));
}

#[tokio::test]
async fn missing_fx_preserves_quote_age_without_adding_unconverted_values() {
    let quoted = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    for kind in [AssetKind::Property, AssetKind::Liability] {
        for age in [50, 200] {
            let (_, fx) = real_fx();
            let service = aed_service(
                vec![],
                vec![create_test_asset("foreign", kind.clone(), "COP")],
                vec![],
                vec![create_test_quote("foreign", dec!(330000000), quoted, "COP")],
                vec![],
                fx,
            );
            let result = service
                .get_net_worth(quoted + chrono::Duration::days(age))
                .await
                .unwrap();
            assert_eq!(result.value_status, ValuationStatus::Unavailable);
            assert_eq!(result.net_worth, Decimal::ZERO);
            assert_eq!(result.oldest_valuation_date, Some(quoted));
            assert_eq!(
                result.stale_assets.len(),
                usize::from(age > STALENESS_THRESHOLD_DAYS)
            );
            if age > STALENESS_THRESHOLD_DAYS {
                assert_eq!(result.stale_assets[0].asset_id, "foreign");
                assert_eq!(result.stale_assets[0].days_stale, age);
            }
        }
    }
}

fn account_left_out_of_net_worth(id: &str) -> Account {
    let mut account = create_test_account(id, "SECURITIES", "USD");
    account.meta = Some(r#"{"includeIn":{"netWorth":false}}"#.to_string());
    account
}

#[tokio::test]
async fn test_net_worth_skips_accounts_left_out_of_net_worth() {
    let counted = create_test_account("acc-counted", "SECURITIES", "USD");
    let left_out = account_left_out_of_net_worth("acc-left-out");
    let mut counted_cash = HashMap::new();
    counted_cash.insert("USD".to_string(), dec!(1000));
    let mut left_out_cash = HashMap::new();
    left_out_cash.insert("USD".to_string(), dec!(500));

    let service = create_net_worth_service(
        vec![counted, left_out],
        vec![],
        vec![
            create_test_snapshot("acc-counted", vec![], counted_cash),
            create_test_snapshot("acc-left-out", vec![], left_out_cash),
        ],
        vec![],
    );

    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    let result = service.get_net_worth(date).await.unwrap();

    assert_eq!(result.net_worth, dec!(1000));
    assert_eq!(get_category_value(&result, "cash"), dec!(1000));
}

#[tokio::test]
async fn test_net_worth_history_skips_accounts_left_out_of_net_worth() {
    let d1 = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let d2 = NaiveDate::from_ymd_opt(2024, 1, 2).unwrap();
    let service = create_net_worth_service_with_valuations(
        vec![
            create_test_account("acc-counted", "SECURITIES", "USD"),
            account_left_out_of_net_worth("acc-left-out"),
        ],
        vec![],
        vec![],
        vec![],
        vec![
            create_account_valuation("acc-counted", d1, dec!(1000)),
            create_account_valuation("acc-counted", d2, dec!(1100)),
            create_account_valuation("acc-left-out", d1, dec!(500)),
            create_account_valuation("acc-left-out", d2, dec!(600)),
        ],
    );

    let history = service.get_net_worth_history(d1, d2).await.unwrap();

    assert_eq!(history.len(), 2);
    assert_eq!(history[0].portfolio_value, dec!(1000));
    assert_eq!(history[1].portfolio_value, dec!(1100));
}
