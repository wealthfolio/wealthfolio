//! Quote sync state models and traits.
//!
//! This module contains the domain models for tracking quote synchronization state,
//! including sync categories, sync plans, and the repository trait for persistence.

use async_trait::async_trait;
use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

use crate::errors::Result;

// =============================================================================
// Sync Mode
// =============================================================================

/// Mode for quote synchronization - determines date window calculation.
///
/// This is a per-request parameter, NOT a persisted setting. Each sync call
/// can specify a different mode based on the caller's needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SyncMode {
    /// Continue from last_quote_date with overlap, fill gaps to activity_min_date.
    /// This is the default mode for regular sync operations.
    /// - Uses last_quote_date - OVERLAP_DAYS as start (to heal provider corrections)
    /// - Falls back to first_activity_date - BUFFER_DAYS if no quotes exist
    #[default]
    Incremental,

    /// Refetch recent window regardless of existing quotes.
    /// Useful for forcing a refresh of recent data without full history rebuild.
    /// - Start: today - days
    /// - End: today
    RefetchRecent {
        /// Number of days to look back from today
        days: i64,
    },

    /// Refetch and merge full history from activity start.
    /// Used for manual resync or when history needs to be rebuilt.
    /// - Start: first_activity_date - BUFFER_DAYS (or today - days as fallback)
    /// - End: today
    BackfillHistory {
        /// Fallback days if no activity date exists
        days: i64,
    },

    /// An incremental sync the app starts by itself: only the holdings due now.
    Scheduled(ScheduledPass),
}

/// The holdings a run of the periodic sync looks at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScheduledPass {
    /// Every holding.
    Full,
    /// Only holdings whose market is open, or closed since their last sync.
    OpenMarkets,
}

// =============================================================================
// Market Sync Mode (for portfolio jobs)
// =============================================================================

/// Controls market data sync behavior for portfolio jobs.
///
/// This is a per-job parameter that determines whether and how market data
/// should be synchronized before portfolio recalculation. Non-market changes
/// (goals, limits, manual FX rates) should use `None` to skip market sync.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MarketSyncMode {
    /// No market sync - recalculation only.
    /// Use for changes that don't require fresh market data:
    /// - Goals/limits updates
    /// - Manual exchange rate CRUD
    /// - UI-driven recalculations with existing data
    #[default]
    None,

    /// Incremental sync for specified assets (or all if asset_ids is None).
    /// This is the typical mode for activity changes and manual portfolio updates.
    Incremental {
        /// Optional list of asset IDs to sync. None means sync all relevant assets.
        #[serde(default)]
        asset_ids: Option<Vec<String>>,
    },

    /// Refetch recent history window.
    /// Use for forcing a refresh of recent data without full history rebuild.
    RefetchRecent {
        /// Optional list of asset IDs to sync. None means sync all relevant assets.
        #[serde(default)]
        asset_ids: Option<Vec<String>>,
        /// Number of days to look back from today.
        days: i64,
    },

    /// Full history rebuild from activity start.
    /// Use for manual resync when history needs to be rebuilt.
    BackfillHistory {
        /// Optional list of asset IDs to sync. None means sync all relevant assets.
        #[serde(default)]
        asset_ids: Option<Vec<String>>,
        /// Fallback days if no activity date exists.
        days: i64,
    },

    /// The periodic sync, which reports no progress. Never part of a request.
    #[serde(skip)]
    Scheduled(ScheduledPass),
}

impl MarketSyncMode {
    /// Returns true if this mode requires market data synchronization.
    pub fn requires_sync(&self) -> bool {
        !matches!(self, MarketSyncMode::None)
    }

    /// Extracts the asset_ids from this mode, if any.
    pub fn asset_ids(&self) -> Option<&Vec<String>> {
        match self {
            MarketSyncMode::None | MarketSyncMode::Scheduled(_) => None,
            MarketSyncMode::Incremental { asset_ids } => asset_ids.as_ref(),
            MarketSyncMode::RefetchRecent { asset_ids, .. } => asset_ids.as_ref(),
            MarketSyncMode::BackfillHistory { asset_ids, .. } => asset_ids.as_ref(),
        }
    }

    /// Converts this MarketSyncMode to the corresponding SyncMode for the quote service.
    /// Returns None if this mode doesn't require sync.
    pub fn to_sync_mode(&self) -> Option<SyncMode> {
        match self {
            MarketSyncMode::None => None,
            MarketSyncMode::Incremental { .. } => Some(SyncMode::Incremental),
            MarketSyncMode::RefetchRecent { days, .. } => {
                Some(SyncMode::RefetchRecent { days: *days })
            }
            MarketSyncMode::BackfillHistory { days, .. } => {
                Some(SyncMode::BackfillHistory { days: *days })
            }
            MarketSyncMode::Scheduled(pass) => Some(SyncMode::Scheduled(*pass)),
        }
    }
}

impl std::fmt::Display for SyncMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SyncMode::Incremental => write!(f, "Incremental"),
            SyncMode::RefetchRecent { days } => write!(f, "RefetchRecent({}d)", days),
            SyncMode::BackfillHistory { days } => write!(f, "BackfillHistory({}d)", days),
            SyncMode::Scheduled(pass) => write!(f, "Scheduled({:?})", pass),
        }
    }
}

/// Sync category determines how a symbol should be synced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncCategory {
    /// Active position - sync from last_quote_date to today
    Active,
    /// New symbol - needs full history from first_activity_date - buffer days
    New,
    /// Activity date moved to past - needs quotes before earliest_quote_date
    NeedsBackfill,
    /// Closed within grace period - continue syncing for N days after close
    RecentlyClosed,
    /// Closed beyond grace period - skip syncing
    Closed,
}

impl SyncCategory {
    /// Get the default priority for this category.
    pub fn default_priority(&self) -> i32 {
        match self {
            SyncCategory::Active => 100,
            SyncCategory::NeedsBackfill => 90,
            SyncCategory::New => 80,
            SyncCategory::RecentlyClosed => 50,
            SyncCategory::Closed => 0,
        }
    }
}

// =============================================================================
// Sync Planning (Explicit Inputs)
// =============================================================================

use super::constants::{
    BACKFILL_TOLERANCE_DAYS, CLOSED_POSITION_GRACE_PERIOD_DAYS, MIN_SYNC_LOOKBACK_DAYS,
    OVERLAP_DAYS, QUOTE_HISTORY_BUFFER_DAYS,
};

/// Inputs for sync planning, computed on-the-fly from operational tables.
///
/// These values are NOT cached in the sync_state table. They are computed
/// fresh at plan time to ensure correctness.
#[derive(Debug, Clone)]
pub struct SyncPlanningInputs {
    /// Is this an active position (has open holdings)?
    pub is_active: bool,
    /// When the position was closed (if applicable)
    pub position_closed_date: Option<NaiveDate>,
    /// Earliest activity date for this asset (computed from activities table)
    pub activity_min: Option<NaiveDate>,
    /// Latest activity date for this asset (computed from activities table)
    pub activity_max: Option<NaiveDate>,
    /// Earliest quote date for this asset+provider (computed from quotes table)
    pub quote_min: Option<NaiveDate>,
    /// Latest quote date for this asset+provider (computed from quotes table)
    pub quote_max: Option<NaiveDate>,
}

/// Whether the earliest quote starts too late to cover an activity on `activity_date`.
pub(super) fn needs_backfill(activity_date: NaiveDate, earliest_quote: NaiveDate) -> bool {
    let latest_acceptable_start =
        activity_date - Duration::days(QUOTE_HISTORY_BUFFER_DAYS - BACKFILL_TOLERANCE_DAYS);
    earliest_quote > latest_acceptable_start
}

/// Determines the sync category based on explicit planning inputs.
///
/// This is a pure function that takes all required inputs explicitly,
/// making it easy to test and reason about.
pub fn determine_sync_category(
    inputs: &SyncPlanningInputs,
    grace_period_days: i64,
    today: NaiveDate,
) -> SyncCategory {
    // FIRST: Check for NEW assets - has activities but no quotes yet
    if inputs.activity_min.is_some() && inputs.quote_min.is_none() {
        return SyncCategory::New;
    }

    // Check if the earliest quote leaves a gap before the first activity
    if let (Some(activity_min), Some(quote_min)) = (inputs.activity_min, inputs.quote_min) {
        if needs_backfill(activity_min, quote_min) {
            return SyncCategory::NeedsBackfill;
        }
    }

    // Check if symbol has open position
    if inputs.is_active {
        return SyncCategory::Active;
    }

    // Position is closed - check grace period
    if let Some(closed_date) = inputs.position_closed_date {
        let days_since_close = (today - closed_date).num_days();
        if days_since_close <= grace_period_days {
            return SyncCategory::RecentlyClosed;
        }
    }

    // Fallback: check activity_max for recently closed without explicit closed_date
    if let Some(activity_max) = inputs.activity_max {
        let days_since_activity = (today - activity_max).num_days();
        if days_since_activity <= grace_period_days {
            return SyncCategory::RecentlyClosed;
        }
    }

    SyncCategory::Closed
}

/// Calculates the sync date window based on category and inputs.
///
/// Returns (start_date, end_date) for the sync operation.
/// Returns None if the asset should not be synced.
pub fn calculate_sync_window(
    category: &SyncCategory,
    inputs: &SyncPlanningInputs,
    today: NaiveDate,
) -> Option<(NaiveDate, NaiveDate)> {
    match category {
        SyncCategory::Closed => None,

        SyncCategory::Active | SyncCategory::RecentlyClosed => {
            // Continue from last quote with overlap, or start from activity if no quotes
            let start = inputs
                .quote_max
                .map(|d| d - Duration::days(OVERLAP_DAYS))
                .or_else(|| {
                    inputs
                        .activity_min
                        .map(|d| d - Duration::days(QUOTE_HISTORY_BUFFER_DAYS))
                })
                .unwrap_or_else(|| today - Duration::days(QUOTE_HISTORY_BUFFER_DAYS));

            // Ensure minimum lookback
            let start = if start >= today {
                today - Duration::days(MIN_SYNC_LOOKBACK_DAYS)
            } else {
                start
            };

            Some((start, today))
        }

        SyncCategory::New => {
            // Full history from activity start
            let start = inputs
                .activity_min
                .map(|d| d - Duration::days(QUOTE_HISTORY_BUFFER_DAYS))
                .unwrap_or_else(|| today - Duration::days(QUOTE_HISTORY_BUFFER_DAYS));

            // For already-closed historical positions, avoid fetching years of post-close quotes
            let end = if inputs.is_active {
                today
            } else {
                inputs
                    .position_closed_date
                    .or(inputs.activity_max)
                    .map(|closed| {
                        (closed + Duration::days(CLOSED_POSITION_GRACE_PERIOD_DAYS)).min(today)
                    })
                    .unwrap_or(today)
            };

            Some((start, end))
        }

        SyncCategory::NeedsBackfill => {
            // Fill gap before earliest quote
            // Start where a first load would, which is earlier than detection requires, so a
            // filled gap is not detected again
            let start = inputs
                .activity_min
                .map(|d| d - Duration::days(QUOTE_HISTORY_BUFFER_DAYS))
                .unwrap_or(today);

            // End at quote_min - 1 to avoid refetching existing data. A detected gap is
            // longer than BACKFILL_TOLERANCE_DAYS, so this never shrinks to a weekend.
            let end = inputs
                .quote_min
                .map(|d| d - Duration::days(1))
                .unwrap_or(today);

            Some((start, end))
        }
    }
}

/// Plan for syncing a specific asset.
#[derive(Debug, Clone)]
pub struct SymbolSyncPlan {
    pub asset_id: String,
    pub category: SyncCategory,
    pub start_date: NaiveDate,
    pub end_date: NaiveDate,
    pub priority: i32,
    pub data_source: String,
    /// Provider-specific symbol for quote fetching (may differ from canonical symbol).
    pub quote_symbol: Option<String>,
    pub currency: String,
    /// When true, tolerate provider "no data" style failures for closed positions.
    /// Broad history jobs use this to keep old closed/delisted assets best-effort;
    /// targeted user requests keep errors visible.
    pub suppress_closed_fetch_errors: bool,
}

/// Domain model for quote sync state.
///
/// This table tracks sync coordination state per asset. It is NOT a cache of
/// operational data. Activity dates and quote bounds are computed on-the-fly
/// from the activities and quotes tables at sync planning time.
///
/// Note: `is_active` is derived from `position_closed_date`:
/// - `position_closed_date IS NULL` → active position
/// - `position_closed_date IS NOT NULL` → closed position
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuoteSyncState {
    pub asset_id: String,
    /// Whether this asset has an open position.
    /// DERIVED: true if position_closed_date is None, false otherwise.
    /// Not stored in database - computed on read.
    pub is_active: bool,
    /// When the position was closed (if applicable).
    /// NULL = active position, NOT NULL = closed position.
    pub position_closed_date: Option<NaiveDate>,
    /// When the last sync was attempted
    pub last_synced_at: Option<DateTime<Utc>>,
    /// Which provider to use for this asset
    pub data_source: String,
    /// Priority for sync ordering
    pub sync_priority: i32,
    /// Number of consecutive sync failures
    pub error_count: i32,
    /// Last sync error message
    pub last_error: Option<String>,
    /// Timestamp when asset profile was last enriched from provider.
    /// NULL means the asset needs profile enrichment.
    pub profile_enriched_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl QuoteSyncState {
    /// Create a new sync state for an asset.
    pub fn new(asset_id: String, data_source: String) -> Self {
        let now = Utc::now();
        QuoteSyncState {
            asset_id,
            is_active: true,
            position_closed_date: None,
            last_synced_at: None,
            data_source,
            sync_priority: SyncCategory::New.default_priority(),
            error_count: 0,
            last_error: None,
            profile_enriched_at: None,
            created_at: now,
            updated_at: now,
        }
    }

    /// Returns true if the asset profile needs enrichment (profile_enriched_at is None).
    pub fn needs_profile_enrichment(&self) -> bool {
        self.profile_enriched_at.is_none()
    }

    /// Mark profile as enriched.
    pub fn mark_profile_enriched(&mut self) {
        self.profile_enriched_at = Some(Utc::now());
        self.updated_at = Utc::now();
    }

    /// Mark as synced successfully.
    pub fn mark_synced(&mut self) {
        self.last_synced_at = Some(Utc::now());
        self.error_count = 0;
        self.last_error = None;
        self.updated_at = Utc::now();
    }

    /// Mark sync as failed.
    pub fn mark_sync_failed(&mut self, error: String) {
        self.error_count += 1;
        self.last_error = Some(error);
        self.updated_at = Utc::now();
    }

    /// Mark position as closed.
    /// Sets position_closed_date which derives is_active = false.
    pub fn mark_closed(&mut self, closed_date: NaiveDate) {
        self.position_closed_date = Some(closed_date);
        self.is_active = false; // Derived from position_closed_date
        self.sync_priority = SyncCategory::RecentlyClosed.default_priority();
        self.updated_at = Utc::now();
    }

    /// Mark position as active (reopened or new).
    /// Clears position_closed_date which derives is_active = true.
    pub fn mark_active(&mut self) {
        self.position_closed_date = None;
        self.is_active = true; // Derived from position_closed_date
        self.sync_priority = SyncCategory::Active.default_priority();
        self.updated_at = Utc::now();
    }
}

/// Update payload for partial updates to sync state.
/// Note: is_active is derived from position_closed_date, not directly settable.
#[derive(Debug, Clone, Default)]
pub struct QuoteSyncStateUpdate {
    pub position_closed_date: Option<Option<NaiveDate>>,
    pub last_synced_at: Option<Option<DateTime<Utc>>>,
    pub sync_priority: Option<i32>,
    pub error_count: Option<i32>,
    pub last_error: Option<Option<String>>,
    pub profile_enriched_at: Option<Option<DateTime<Utc>>>,
    pub updated_at: Option<DateTime<Utc>>,
}

/// Aggregated sync statistics for a data provider.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProviderSyncStats {
    /// Provider ID (data_source)
    pub provider_id: String,
    /// Number of assets synced by this provider
    pub asset_count: i64,
    /// Number of assets with errors
    pub error_count: i64,
    /// Most recent sync timestamp
    pub last_synced_at: Option<DateTime<Utc>>,
    /// Most recent error message (if any)
    pub last_error: Option<String>,
    /// All unique error messages for this provider
    pub unique_errors: Vec<String>,
}

/// Trait for quote sync state storage operations.
#[async_trait]
pub trait SyncStateStore: Send + Sync {
    /// Get sync statistics aggregated by provider (data_source).
    fn get_provider_sync_stats(&self) -> Result<Vec<ProviderSyncStats>>;

    /// Get all sync states.
    fn get_all(&self) -> Result<Vec<QuoteSyncState>>;

    /// Get sync state by asset ID.
    fn get_by_asset_id(&self, asset_id: &str) -> Result<Option<QuoteSyncState>>;

    /// Get sync states for multiple asset IDs.
    fn get_by_asset_ids(&self, asset_ids: &[String]) -> Result<HashMap<String, QuoteSyncState>>;

    /// Get all active assets (is_active = true).
    fn get_active_assets(&self) -> Result<Vec<QuoteSyncState>>;

    /// Get assets that need syncing (active or recently closed).
    fn get_assets_needing_sync(&self, grace_period_days: i64) -> Result<Vec<QuoteSyncState>>;

    /// Upsert a sync state (insert or update).
    async fn upsert(&self, state: &QuoteSyncState) -> Result<QuoteSyncState>;

    /// Upsert multiple sync states.
    async fn upsert_batch(&self, states: &[QuoteSyncState]) -> Result<usize>;

    /// Update sync state after successful sync.
    async fn update_after_sync(&self, asset_id: &str) -> Result<()>;

    /// Update sync state after sync failure.
    async fn update_after_failure(&self, asset_id: &str, error: &str) -> Result<()>;

    /// Mark asset as inactive (position closed).
    async fn mark_inactive(&self, asset_id: &str, closed_date: NaiveDate) -> Result<()>;

    /// Mark multiple assets as inactive (position closed).
    async fn mark_inactive_batch(
        &self,
        asset_ids: &[String],
        closed_date: NaiveDate,
    ) -> Result<()> {
        for asset_id in asset_ids {
            self.mark_inactive(asset_id, closed_date).await?;
        }
        Ok(())
    }

    /// Mark asset as active.
    async fn mark_active(&self, asset_id: &str) -> Result<()>;

    /// Mark multiple assets as active.
    async fn mark_active_batch(&self, asset_ids: &[String]) -> Result<()> {
        for asset_id in asset_ids {
            self.mark_active(asset_id).await?;
        }
        Ok(())
    }

    /// Delete sync state for an asset.
    async fn delete(&self, asset_id: &str) -> Result<()>;

    /// Delete all sync states (used for reset).
    async fn delete_all(&self) -> Result<usize>;

    /// Delete the sync states whose asset no longer exists, returning how many.
    async fn delete_orphaned(&self) -> Result<usize>;

    /// Mark asset profile as enriched (sets profile_enriched_at timestamp).
    async fn mark_profile_enriched(&self, asset_id: &str) -> Result<()>;

    /// Get assets that need profile enrichment (profile_enriched_at is NULL).
    fn get_assets_needing_profile_enrichment(&self) -> Result<Vec<QuoteSyncState>>;

    /// Get sync states with errors (error_count > 0).
    fn get_with_errors(&self) -> Result<Vec<QuoteSyncState>>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create_inputs(
        is_active: bool,
        position_closed_date: Option<NaiveDate>,
        activity_min: Option<NaiveDate>,
        activity_max: Option<NaiveDate>,
        quote_min: Option<NaiveDate>,
        quote_max: Option<NaiveDate>,
    ) -> SyncPlanningInputs {
        SyncPlanningInputs {
            is_active,
            position_closed_date,
            activity_min,
            activity_max,
            quote_min,
            quote_max,
        }
    }

    #[test]
    fn test_new_asset_with_activity_but_no_quotes() {
        let today = Utc::now().date_naive();
        let inputs = create_inputs(
            false,
            None,
            Some(today), // has activity
            Some(today),
            None, // no quotes
            None,
        );

        let category = determine_sync_category(&inputs, 30, today);
        assert_eq!(
            category,
            SyncCategory::New,
            "Asset with activities but no quotes should be categorized as New"
        );
    }

    #[test]
    fn test_active_position_with_quotes() {
        let today = Utc::now().date_naive();
        let inputs = create_inputs(
            true,
            None,
            Some(today - Duration::days(10)),
            Some(today - Duration::days(1)),
            // quote_min must be at least (10 + buffer + margin) = 62 days before activity_min
            Some(today - Duration::days(70)),
            Some(today - Duration::days(1)),
        );

        let category = determine_sync_category(&inputs, 30, today);
        assert_eq!(category, SyncCategory::Active);
    }

    #[test]
    fn test_needs_backfill_activity_before_quotes() {
        let today = Utc::now().date_naive();
        let inputs = create_inputs(
            true,
            None,
            Some(today - Duration::days(60)), // activity started 60 days ago
            Some(today - Duration::days(1)),
            Some(today - Duration::days(20)), // but quotes only go back 20 days
            Some(today - Duration::days(1)),
        );

        let category = determine_sync_category(&inputs, 30, today);
        assert_eq!(
            category,
            SyncCategory::NeedsBackfill,
            "Should need backfill when activity_min - buffer < quote_min"
        );
    }

    #[test]
    fn test_recently_closed_within_grace_period() {
        let today = Utc::now().date_naive();
        let inputs = create_inputs(
            false,
            Some(today - Duration::days(5)), // closed 5 days ago
            Some(today - Duration::days(100)),
            Some(today - Duration::days(5)),
            Some(today - Duration::days(160)), // enough history to avoid NeedsBackfill
            Some(today - Duration::days(5)),
        );

        let category = determine_sync_category(&inputs, 30, today);
        assert_eq!(
            category,
            SyncCategory::RecentlyClosed,
            "Position closed 5 days ago should be RecentlyClosed (within 30 day grace)"
        );
    }

    #[test]
    fn test_recently_closed_fallback_to_last_activity() {
        let today = Utc::now().date_naive();
        let inputs = create_inputs(
            false,
            None, // no explicit closed date
            Some(today - Duration::days(100)),
            Some(today - Duration::days(10)), // last activity 10 days ago
            Some(today - Duration::days(160)),
            Some(today - Duration::days(10)),
        );

        let category = determine_sync_category(&inputs, 30, today);
        assert_eq!(
            category,
            SyncCategory::RecentlyClosed,
            "Should fallback to activity_max when position_closed_date is None"
        );
    }

    #[test]
    fn test_closed_beyond_grace_period() {
        let today = Utc::now().date_naive();
        let inputs = create_inputs(
            false,
            Some(today - Duration::days(50)), // closed 50 days ago
            Some(today - Duration::days(100)),
            Some(today - Duration::days(50)),
            Some(today - Duration::days(160)),
            Some(today - Duration::days(50)),
        );

        let category = determine_sync_category(&inputs, 30, today);
        assert_eq!(
            category,
            SyncCategory::Closed,
            "Position closed 50 days ago should be Closed (beyond 30 day grace)"
        );
    }

    #[test]
    fn test_needs_backfill_even_when_not_active() {
        let today = Utc::now().date_naive();
        let inputs = create_inputs(
            false,
            None,
            Some(today - Duration::days(100)), // activity started 100 days ago
            Some(today - Duration::days(50)),
            Some(today - Duration::days(50)), // quotes only go back 50 days
            Some(today - Duration::days(1)),
        );

        let category = determine_sync_category(&inputs, 30, today);
        assert_eq!(
            category,
            SyncCategory::NeedsBackfill,
            "Should detect backfill need regardless of is_active status"
        );
    }

    #[test]
    fn test_category_priorities() {
        assert!(
            SyncCategory::Active.default_priority()
                > SyncCategory::NeedsBackfill.default_priority()
        );
        assert!(
            SyncCategory::NeedsBackfill.default_priority() > SyncCategory::New.default_priority()
        );
        assert!(
            SyncCategory::New.default_priority() > SyncCategory::RecentlyClosed.default_priority()
        );
        assert!(
            SyncCategory::RecentlyClosed.default_priority()
                > SyncCategory::Closed.default_priority()
        );
    }

    #[test]
    fn test_mark_synced() {
        let mut state = QuoteSyncState::new("TEST".to_string(), "YAHOO".to_string());
        state.error_count = 3;
        state.last_error = Some("Previous error".to_string());

        state.mark_synced();

        assert!(state.last_synced_at.is_some());
        assert_eq!(state.error_count, 0);
        assert!(state.last_error.is_none());
    }

    #[test]
    fn test_mark_sync_failed() {
        let mut state = QuoteSyncState::new("TEST".to_string(), "YAHOO".to_string());
        assert_eq!(state.error_count, 0);

        state.mark_sync_failed("Connection timeout".to_string());
        assert_eq!(state.error_count, 1);
        assert_eq!(state.last_error, Some("Connection timeout".to_string()));

        state.mark_sync_failed("Rate limited".to_string());
        assert_eq!(state.error_count, 2);
        assert_eq!(state.last_error, Some("Rate limited".to_string()));
    }

    // =========================================================================
    // calculate_sync_window Tests for NeedsBackfill
    // =========================================================================

    #[test]
    fn test_backfill_detection_and_window() {
        let today = NaiveDate::from_ymd_opt(2026, 2, 14).unwrap();
        let activity = NaiveDate::from_ymd_opt(2025, 7, 4).unwrap();
        let first_load_start = activity - Duration::days(45);

        // (earliest quote's distance before the first activity, backfill expected)
        for (days_before, expected) in [
            (60, false),
            (45, false), // first load landed on its first requested day
            (42, false), // first load started on a weekend
            (38, false),
            (37, true),
            (0, true),
            (-400, true), // activity added long before the first one
        ] {
            let quote_min = activity - Duration::days(days_before);
            let inputs = create_inputs(
                true,
                None,
                Some(activity),
                Some(today),
                Some(quote_min),
                Some(today),
            );
            let category = determine_sync_category(&inputs, 30, today);
            assert_eq!(
                category == SyncCategory::NeedsBackfill,
                expected,
                "earliest quote {days_before} days before the activity"
            );
            if expected {
                let window = calculate_sync_window(&category, &inputs, today).unwrap();
                assert_eq!(window, (first_load_start, quote_min - Duration::days(1)));
                assert!((window.1 - window.0).num_days() >= MIN_SYNC_LOOKBACK_DAYS);
            }
        }
    }

    #[test]
    fn test_issue_586_repro_backfill_start_can_precede_asset_inception() {
        // Reproduces GH-586:
        // For newer assets, NEEDS_BACKFILL may request a start date earlier than
        // the first available market date (asset inception), causing provider errors.
        let today = NaiveDate::from_ymd_opt(2026, 2, 14).unwrap();

        // Example from issue description shape:
        // - activity_min near inception (buy happened shortly after listing)
        // - earliest available quote (quote_min) effectively represents inception
        let activity_min = NaiveDate::from_ymd_opt(2025, 7, 4).unwrap();
        let quote_min = NaiveDate::from_ymd_opt(2025, 6, 1).unwrap();

        let inputs = create_inputs(
            true,
            None,
            Some(activity_min),
            Some(activity_min),
            Some(quote_min),
            Some(today),
        );

        let category = determine_sync_category(&inputs, 30, today);
        assert_eq!(category, SyncCategory::NeedsBackfill);

        let (start, _end) = calculate_sync_window(&category, &inputs, today).unwrap();

        // Repro detail: planner can request start before quote_min/inception proxy.
        // Runtime sync layer now handles resulting provider boundary errors as non-fatal.
        assert!(
            start < quote_min,
            "expected start ({}) to be before quote_min/inception ({}) for repro",
            start,
            quote_min
        );
    }

    #[test]
    fn test_active_category_window_always_ends_at_today() {
        // Active assets should always sync to today
        let today = Utc::now().date_naive();

        let inputs = create_inputs(
            true,
            None,
            Some(today - Duration::days(30)),
            Some(today - Duration::days(1)),
            Some(today - Duration::days(100)),
            Some(today - Duration::days(5)),
        );

        let category = determine_sync_category(&inputs, 30, today);
        assert_eq!(category, SyncCategory::Active);

        let window = calculate_sync_window(&category, &inputs, today);
        let (_, end) = window.unwrap();

        assert_eq!(end, today, "Active category should always end at today");
    }

    #[test]
    fn test_new_category_window_always_ends_at_today() {
        // New assets (no quotes) should sync to today
        let today = Utc::now().date_naive();

        let inputs = create_inputs(
            true,
            None,
            Some(today - Duration::days(30)),
            Some(today - Duration::days(1)),
            None, // No quotes
            None,
        );

        let category = determine_sync_category(&inputs, 30, today);
        assert_eq!(category, SyncCategory::New);

        let window = calculate_sync_window(&category, &inputs, today);
        let (_, end) = window.unwrap();

        assert_eq!(end, today, "New category should always end at today");
    }

    #[test]
    fn test_new_category_window_caps_end_for_closed_historical_position() {
        let today = NaiveDate::from_ymd_opt(2026, 6, 1).unwrap();
        let opened = NaiveDate::from_ymd_opt(2022, 1, 10).unwrap();
        let closed = NaiveDate::from_ymd_opt(2023, 5, 10).unwrap();

        let inputs = create_inputs(false, Some(closed), Some(opened), Some(closed), None, None);

        let category = determine_sync_category(&inputs, 30, today);
        assert_eq!(category, SyncCategory::New);

        let (start, end) = calculate_sync_window(&category, &inputs, today).unwrap();
        assert_eq!(start, opened - Duration::days(QUOTE_HISTORY_BUFFER_DAYS));
        assert_eq!(
            end,
            closed + Duration::days(CLOSED_POSITION_GRACE_PERIOD_DAYS)
        );

        // Recently closed position still clamps to today
        let recent_close = today - Duration::days(5);
        let recent_inputs = create_inputs(
            false,
            Some(recent_close),
            Some(today - Duration::days(60)),
            Some(recent_close),
            None,
            None,
        );
        let (_, recent_end) =
            calculate_sync_window(&SyncCategory::New, &recent_inputs, today).unwrap();
        assert_eq!(recent_end, today);
    }

    #[test]
    fn test_new_category_window_does_not_extend_end_into_future() {
        let today = NaiveDate::from_ymd_opt(2026, 6, 1).unwrap();
        let future_activity = today + Duration::days(QUOTE_HISTORY_BUFFER_DAYS + 15);

        let inputs = create_inputs(
            true,
            None,
            Some(future_activity),
            Some(future_activity),
            None,
            None,
        );

        let category = determine_sync_category(&inputs, 30, today);
        assert_eq!(category, SyncCategory::New);

        let (start, end) = calculate_sync_window(&category, &inputs, today).unwrap();
        assert_eq!(start, today + Duration::days(15));
        assert_eq!(end, today);
        assert!(start > end);
    }
}
