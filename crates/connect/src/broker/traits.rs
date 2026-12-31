//! Traits defining the contract for sync operations.

use async_trait::async_trait;
use std::collections::HashSet;

use super::models::{
    AccountUniversalActivity, BrokerAccount, BrokerBrokerage, BrokerConnection,
    BrokerHoldingsResponse, HoldingsBalance, HoldingsDiff, HoldingsOptionPosition,
    HoldingsPosition, PaginatedUniversalActivity, SyncAccountsResponse, SyncConnectionsResponse,
    BROKERAGE_AUTHORIZATION_META_KEY, RAW_TYPE_META_KEY,
};
use super::reconcile::ReconciliationCounts;
use super::relink::{BrokerRelinkPreview, PendingBrokerRelink};
use crate::broker_ingest::BrokerSyncState;
use crate::broker_ingest::{ImportRun, ImportRunMode, ImportRunStatus, ImportRunSummary};
use crate::platform::Platform;
use wealthfolio_core::accounts::{account_types, Account};
use wealthfolio_core::errors::{Error, Result, ValidationError};

/// Account tracking modes accepted by Wealthfolio Connect account-scoped endpoints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrokerTrackingMode {
    Holdings,
    Transactions,
}

impl BrokerTrackingMode {
    pub const fn as_header_value(self) -> &'static str {
        match self {
            Self::Holdings => "holdings",
            Self::Transactions => "transactions",
        }
    }
}

/// Local account classification, the original provider label and the provider connection
/// the account belongs to. Hints for Connect's mapping and diagnostics, never access.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BrokerAccountContext {
    pub account_type: Option<String>,
    pub raw_type: Option<String>,
    /// The provider connection (SnapTrade brokerage authorization) the account was synced from.
    pub authorization_id: Option<String>,
}

impl BrokerAccountContext {
    pub fn from_account(account: &Account) -> Self {
        let meta = account
            .meta
            .as_deref()
            .and_then(|value| serde_json::from_str::<serde_json::Value>(value).ok());
        let meta_string = |key: &str| {
            meta.as_ref()?
                .get(key)
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(String::from)
        };
        // Broker sync has always stored the provider label under `raw_type`, and the
        // connection under `brokerage_authorization`, when it created the account.
        let raw_type = meta_string(RAW_TYPE_META_KEY);
        let authorization_id = meta_string(BROKERAGE_AUTHORIZATION_META_KEY);
        let account_type = match account.account_type.as_str() {
            account_types::SECURITIES
            | account_types::CASH
            | account_types::CREDIT_CARD
            | account_types::CRYPTOCURRENCY => Some(account.account_type.clone()),
            _ => None,
        };
        Self {
            account_type,
            raw_type,
            authorization_id,
        }
    }
}

/// Trait for fetching data from the cloud broker API
#[async_trait]
pub trait BrokerApiClient: Send + Sync {
    /// Fetch all broker connections (authorizations) for the user
    async fn list_connections(&self) -> Result<Vec<BrokerConnection>>;

    /// Fetch all broker accounts for the user
    async fn list_accounts(
        &self,
        authorization_ids: Option<Vec<String>>,
    ) -> Result<Vec<BrokerAccount>>;

    /// Fetch all available brokerages
    async fn list_brokerages(&self) -> Result<Vec<BrokerBrokerage>>;

    /// Fetch account activities with pagination.
    ///
    /// # Arguments
    ///
    /// * `account_id` - The broker account ID (provider's ID)
    /// * `start_date` - Optional start date filter (YYYY-MM-DD)
    /// * `end_date` - Optional end date filter (YYYY-MM-DD)
    /// * `offset` - Pagination offset
    /// * `limit` - Maximum number of results per page
    #[allow(clippy::too_many_arguments)]
    async fn get_account_activities(
        &self,
        account_id: &str,
        tracking_mode: BrokerTrackingMode,
        account_context: &BrokerAccountContext,
        start_date: Option<&str>,
        end_date: Option<&str>,
        offset: Option<i64>,
        limit: Option<i64>,
    ) -> Result<PaginatedUniversalActivity>;

    /// Fetch current holdings for a broker account.
    ///
    /// # Arguments
    ///
    /// * `account_id` - The broker account ID (provider's ID)
    ///
    /// Returns cash balances, stock/ETF positions, and option positions.
    async fn get_account_holdings(
        &self,
        account_id: &str,
        tracking_mode: BrokerTrackingMode,
    ) -> Result<BrokerHoldingsResponse>;

    /// Disable sync for a broker account on Connect (`sync_enabled = false`).
    /// Supported on device-authorized Vault v2 transports; legacy website-managed
    /// transports return a validation error instructing the user to manage it on the website.
    async fn disable_account_sync(&self, account_id: &str, authorization_id: &str) -> Result<()> {
        let _ = (account_id, authorization_id);
        Err(Error::Validation(ValidationError::InvalidInput(
            "Skipping broker accounts requires device-authorized brokerage management".to_string(),
        )))
    }
}

/// Trait for platform repository operations
#[async_trait]
pub trait PlatformRepositoryTrait: Send + Sync {
    fn get_by_id(&self, platform_id: &str) -> Result<Option<Platform>>;
    fn get_by_external_id(&self, external_id: &str) -> Result<Option<Platform>>;
    fn list(&self) -> Result<Vec<Platform>>;
    async fn upsert(&self, platform: Platform) -> Result<Platform>;
    async fn delete(&self, platform_id: &str) -> Result<usize>;
}

/// Trait for the sync service operations
#[async_trait]
pub trait BrokerSyncServiceTrait: Send + Sync {
    /// Sync connections from the broker API to local platforms table
    async fn sync_connections(
        &self,
        connections: Vec<BrokerConnection>,
    ) -> Result<SyncConnectionsResponse>;

    /// Sync accounts from the broker API to local accounts table
    async fn sync_accounts(
        &self,
        broker_accounts: Vec<BrokerAccount>,
    ) -> Result<SyncAccountsResponse>;

    /// Sync accounts using the full set of live broker account IDs (including
    /// sync-disabled accounts) so actively connected local accounts are never
    /// misclassified as orphaned relink candidates.
    async fn sync_accounts_with_active_ids(
        &self,
        broker_accounts: Vec<BrokerAccount>,
        active_provider_account_ids: HashSet<String>,
    ) -> Result<SyncAccountsResponse> {
        let _ = active_provider_account_ids;
        self.sync_accounts(broker_accounts).await
    }

    /// Computes pending relink candidates live from the current broker accounts list
    /// without mutating local storage.
    fn list_relink_candidates(
        &self,
        all_broker_accounts: &[BrokerAccount],
    ) -> Result<Vec<PendingBrokerRelink>> {
        let _ = all_broker_accounts;
        Ok(Vec::new())
    }

    /// Loads a local account by permanent ID.
    fn get_account(&self, account_id: &str) -> Result<Account> {
        let _ = account_id;
        Err(Error::Unexpected(
            "BrokerSyncService does not implement get_account".to_string(),
        ))
    }

    /// Explicitly creates a new local broker account even if relink candidates exist
    /// (when the user chooses "Create a separate account").
    async fn create_broker_account_explicitly(
        &self,
        broker_account: &BrokerAccount,
    ) -> Result<Account> {
        let _ = broker_account;
        Err(Error::Unexpected(
            "BrokerSyncService does not implement create_broker_account_explicitly".to_string(),
        ))
    }

    /// Rebinds an existing permanent local account to a broker account, preserving
    /// permanent account ID, history, and user customizations, and clearing stale cursors.
    async fn rebind_broker_account_to_existing(
        &self,
        target_account_id: &str,
        broker_account: &BrokerAccount,
        active_provider_account_ids: &HashSet<String>,
        reactivate_if_archived: bool,
        replace_existing_binding: bool,
    ) -> Result<Account> {
        let _ = (
            target_account_id,
            broker_account,
            active_provider_account_ids,
            reactivate_if_archived,
            replace_existing_binding,
        );
        Err(Error::Unexpected(
            "BrokerSyncService does not implement rebind_broker_account_to_existing".to_string(),
        ))
    }

    /// Strictly read-only preview of reconciling `incoming_activities` into `target_account_id`.
    #[allow(clippy::too_many_arguments)]
    fn preview_relink_activities(
        &self,
        broker_account: &BrokerAccount,
        target_account_id: &str,
        all_active_provider_account_ids: &HashSet<String>,
        incoming_activities: &[AccountUniversalActivity],
        requested_start_date: Option<chrono::NaiveDate>,
        provider_ready: bool,
        readiness_message: Option<String>,
    ) -> Result<BrokerRelinkPreview> {
        let _ = (
            broker_account,
            target_account_id,
            all_active_provider_account_ids,
            incoming_activities,
            requested_start_date,
            provider_ready,
            readiness_message,
        );
        Err(Error::Unexpected(
            "BrokerSyncService does not implement preview_relink_activities".to_string(),
        ))
    }

    /// Reconciles and upserts a full activity batch for `account_id`, reassociating
    /// matched existing rows locally and staging ambiguous duplicates as `DRAFT`.
    /// Returns `(upserted, assets_created, new_asset_ids, needs_review_count, counts)`.
    async fn reconcile_and_upsert_account_activities(
        &self,
        account_id: String,
        import_run_id: Option<String>,
        activities: Vec<AccountUniversalActivity>,
    ) -> Result<(usize, usize, Vec<String>, usize, ReconciliationCounts)> {
        let (upserted, assets, new_asset_ids, needs_review) = self
            .upsert_account_activities(account_id, import_run_id, activities)
            .await?;
        Ok((
            upserted,
            assets,
            new_asset_ids,
            needs_review,
            ReconciliationCounts {
                new_activities: upserted,
                ..Default::default()
            },
        ))
    }

    /// Get all synced accounts (accounts with provider_account_id set)
    fn get_synced_accounts(&self) -> Result<Vec<Account>>;

    /// Whether the account already has a broker-imported holdings snapshot.
    fn has_broker_imported_holdings_snapshot(&self, account_id: &str) -> Result<bool>;

    /// Get all platforms
    fn get_platforms(&self) -> Result<Vec<Platform>>;

    /// Creates an institution of the user's own, or returns the one they
    /// already have with that name. It has a UUID id and no broker id, so
    /// device sync carries it; Connect platforms stay per device.
    async fn create_platform(&self, name: &str) -> Result<Platform>;

    /// Rename an institution the user created.
    async fn rename_platform(&self, platform_id: &str, name: &str) -> Result<Platform>;

    /// Delete an institution the user created; its accounts stay without one.
    async fn delete_platform(&self, platform_id: &str) -> Result<()>;

    /// Whether the account already has any persisted local activities (used to
    /// decide whether an initial/rebound full fetch needs deterministic reconciliation).
    fn has_local_activities(&self, account_id: &str) -> Result<bool> {
        let _ = account_id;
        Ok(false)
    }

    /// Get the stored activity sync state for an account, if any.
    fn get_activity_sync_state(&self, account_id: &str) -> Result<Option<BrokerSyncState>>;

    /// Record an activity sync attempt for an account.
    async fn mark_activity_sync_attempt(&self, account_id: String) -> Result<()>;

    /// Upsert a batch/page of broker activities for a local account.
    /// Returns (activities_upserted, assets_inserted, new_asset_ids, needs_review_count).
    async fn upsert_account_activities(
        &self,
        account_id: String,
        import_run_id: Option<String>,
        activities: Vec<AccountUniversalActivity>,
    ) -> Result<(usize, usize, Vec<String>, usize)>;

    /// Finalize an activity sync as successful for an account.
    async fn finalize_activity_sync_success(
        &self,
        account_id: String,
        last_synced_date: String,
        import_run_id: Option<String>,
    ) -> Result<()>;

    /// Finalize an activity sync as failed for an account.
    async fn finalize_activity_sync_failure(
        &self,
        account_id: String,
        error: String,
        import_run_id: Option<String>,
    ) -> Result<()>;

    /// Finalize an activity sync as needs-review (partial success) for an account.
    async fn finalize_activity_sync_needs_review(
        &self,
        account_id: String,
        warning: String,
        import_run_id: Option<String>,
    ) -> Result<()>;

    /// Get all broker sync states.
    fn get_all_sync_states(&self) -> Result<Vec<BrokerSyncState>>;

    /// Get import runs by type (SYNC or IMPORT) with pagination.
    fn get_import_runs(
        &self,
        run_type: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<ImportRun>>;

    /// Create a new import run for broker sync.
    async fn create_import_run(&self, account_id: &str, mode: ImportRunMode) -> Result<ImportRun>;

    /// Finalize an import run with summary and status.
    async fn finalize_import_run(
        &self,
        run_id: &str,
        summary: ImportRunSummary,
        status: ImportRunStatus,
        error: Option<String>,
    ) -> Result<()>;

    /// Save broker holdings as a snapshot with source=BROKER_IMPORTED.
    /// Returns (position_diff, assets_created, new_asset_ids).
    async fn save_broker_holdings(
        &self,
        account_id: String,
        balances: Vec<HoldingsBalance>,
        positions: Vec<HoldingsPosition>,
        option_positions: Vec<HoldingsOptionPosition>,
    ) -> Result<(HoldingsDiff, usize, Vec<String>)>;
}

#[cfg(test)]
mod account_context_tests {
    use super::*;

    #[test]
    fn account_context_uses_local_type_and_provider_label() {
        // Metadata as broker sync writes it: the API's canonical type plus the provider label.
        let account = Account {
            account_type: "CASH".into(),
            meta: BrokerAccount {
                account_type: Some("SECURITIES".into()),
                raw_type: Some("TFSA".into()),
                brokerage_authorization: Some("8f0c2a4e-1b2c-4d3e-9f40-5a6b7c8d9e0f".into()),
                ..BrokerAccount::default()
            }
            .to_meta_json(),
            ..Account::default()
        };
        let context = BrokerAccountContext::from_account(&account);
        assert_eq!(context.account_type.as_deref(), Some("CASH"));
        assert_eq!(context.raw_type.as_deref(), Some("TFSA"));
        assert_eq!(
            context.authorization_id.as_deref(),
            Some("8f0c2a4e-1b2c-4d3e-9f40-5a6b7c8d9e0f")
        );
    }

    #[test]
    fn account_context_reads_authorization_id_and_omits_missing_or_malformed_metadata() {
        for (meta, expected) in [
            (
                Some(r#"{"brokerage_authorization":" auth-1 "}"#),
                Some("auth-1"),
            ),
            (Some(r#"{"brokerage_authorization":"  "}"#), None),
            (Some(r#"{"brokerage_authorization":null}"#), None),
            (Some(r#"{"brokerage_authorization":42}"#), None),
            // A brokerage (platform) ID is not a connection.
            (Some(r#"{"brokerage_id":"brokerage-1"}"#), None),
            (Some("invalid json"), None),
            (None, None),
        ] {
            let account = Account {
                meta: meta.map(str::to_owned),
                ..Account::default()
            };
            let context = BrokerAccountContext::from_account(&account);
            assert_eq!(context.authorization_id.as_deref(), expected, "{meta:?}");
        }
    }

    #[test]
    fn account_context_trims_raw_type_and_omits_missing_or_malformed_metadata() {
        for (meta, expected) in [
            (Some(r#"{"raw_type":" RRSP "}"#), Some("RRSP")),
            (Some(r#"{"raw_type":"  "}"#), None),
            (Some(r#"{"raw_type":4}"#), None),
            // The API's canonical type is not a provider label.
            (
                Some(r#"{"broker_account_type":"SECURITIES","raw_type":null}"#),
                None,
            ),
            (Some("invalid json"), None),
            (None, None),
        ] {
            let account = Account {
                account_type: "unknown".into(),
                meta: meta.map(str::to_owned),
                ..Account::default()
            };
            let context = BrokerAccountContext::from_account(&account);
            assert_eq!(context.raw_type.as_deref(), expected);
            assert!(context.account_type.is_none());
        }
    }
}
