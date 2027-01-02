//! Centralized broker sync orchestrator.
//!
//! This module provides a unified sync implementation that can be used
//! by both Tauri (desktop) and Axum (web) platforms.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

mod activity_pagination;
mod activity_phase;
mod holdings_phase;
mod relink_ops;

use log::{debug, info};

use super::models::{
    BrokerConnection, BrokerSyncStatusDetail, NewAccountInfo, SyncActivitiesResponse,
    SyncHoldingsResponse, SyncResult,
};
use super::progress::SyncProgressReporter;
use super::traits::{
    BrokerAccountContext, BrokerApiClient, BrokerSyncServiceTrait, BrokerTrackingMode,
};
use wealthfolio_core::accounts::{Account, TrackingMode};

/// Configuration for sync operations.
#[derive(Debug, Clone)]
pub struct SyncConfig {
    /// Number of activities to fetch per page.
    pub page_limit: i64,
    /// Maximum number of pages to fetch per account (safety limit).
    pub max_pages: usize,
}

impl Default for SyncConfig {
    fn default() -> Self {
        Self {
            page_limit: 1000,
            max_pages: 10_000,
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct AccountSyncJob {
    account_id: String,
    account_name: String,
    broker_account_id: String,
    tracking_mode: BrokerTrackingMode,
    account_context: BrokerAccountContext,
}

impl AccountSyncJob {
    fn from_account(account: Account) -> Option<Self> {
        let tracking_mode = match account.tracking_mode {
            TrackingMode::Holdings => BrokerTrackingMode::Holdings,
            TrackingMode::Transactions => BrokerTrackingMode::Transactions,
            TrackingMode::NotSet => {
                info!(
                    "Skipping sync for account '{}' (trackingMode=NOT_SET)",
                    account.name
                );
                return None;
            }
        };
        Some(Self {
            account_context: BrokerAccountContext::from_account(&account),
            account_id: account.id,
            account_name: account.name,
            broker_account_id: account.provider_account_id?,
            tracking_mode,
        })
    }

    fn is_holdings_mode(&self) -> bool {
        self.tracking_mode == BrokerTrackingMode::Holdings
    }
}

#[derive(Debug, Clone)]
pub(super) struct ActivityQueryWindow {
    start_date: Option<String>,
    end_date: String,
    has_local_cursor: bool,
}

#[derive(Debug, Clone, Default)]
pub(super) struct ActivitySyncOutcome {
    fetched: u32,
    inserted: u32,
    assets_created: u32,
    needs_review: u32,
    new_asset_ids: Vec<String>,
    inconsistent_empty_page: bool,
}

#[derive(Debug, Clone, Default)]
pub(super) struct ActivityPhaseResult {
    summary: SyncActivitiesResponse,
    activity_warning: Option<String>,
    activity_import_run_id: Option<String>,
    continue_account: bool,
}

impl ActivityPhaseResult {
    fn continue_with(summary: SyncActivitiesResponse) -> Self {
        Self {
            summary,
            continue_account: true,
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct HoldingsPhaseContext {
    activity_warning: Option<String>,
    activity_import_run_id: Option<String>,
}

/// Orchestrates broker data synchronization.
///
/// This struct encapsulates the sync logic previously duplicated in
/// Tauri commands and Axum handlers. It handles:
/// - Connection syncing
/// - Account syncing (with sync_enabled filtering)
/// - Activity syncing with full pagination support
/// - Progress reporting via a pluggable reporter trait
///
/// # Example
///
/// ```ignore
/// let reporter = Arc::new(TauriProgressReporter::new(app_handle));
/// let orchestrator = SyncOrchestrator::new(sync_service, reporter, SyncConfig::default());
/// let result = orchestrator.sync_all(&api_client).await?;
/// ```
pub struct SyncOrchestrator<P: SyncProgressReporter> {
    sync_service: Arc<dyn BrokerSyncServiceTrait>,
    progress_reporter: Arc<P>,
    config: SyncConfig,
}

impl<P: SyncProgressReporter> SyncOrchestrator<P> {
    /// Create a new sync orchestrator.
    pub fn new(
        sync_service: Arc<dyn BrokerSyncServiceTrait>,
        progress_reporter: Arc<P>,
        config: SyncConfig,
    ) -> Self {
        Self {
            sync_service,
            progress_reporter,
            config,
        }
    }

    /// Perform a full sync: connections -> accounts -> activities.
    ///
    /// This is the main entry point for broker synchronization.
    /// Always emits sync-start and sync-complete/error events.
    pub async fn sync_all(&self, api_client: &dyn BrokerApiClient) -> Result<SyncResult, String> {
        self.sync_all_with_connections(api_client, None).await
    }

    /// Reuse connections already fetched by the caller for this sync run.
    pub async fn sync_all_with_connections(
        &self,
        api_client: &dyn BrokerApiClient,
        connections: Option<Vec<BrokerConnection>>,
    ) -> Result<SyncResult, String> {
        info!("Starting broker data sync...");
        self.progress_reporter.report_sync_start();

        // Run the sync and ensure we always emit completion event
        let result = self.sync_all_internal(api_client, connections).await;

        match &result {
            Ok(sync_result) => {
                self.progress_reporter.report_sync_complete(sync_result);
            }
            Err(err) => {
                // Create a failed result to emit the error event
                let failed_result = SyncResult {
                    success: false,
                    message: err.clone(),
                    connections_synced: None,
                    accounts_synced: None,
                    activities_synced: None,
                    holdings_synced: None,
                    new_accounts: None,
                };
                self.progress_reporter.report_sync_complete(&failed_result);
            }
        }

        result
    }

    /// Internal sync logic that may fail at any step.
    async fn sync_all_internal(
        &self,
        api_client: &dyn BrokerApiClient,
        connections: Option<Vec<BrokerConnection>>,
    ) -> Result<SyncResult, String> {
        // Step 1: Sync connections (platforms)
        let connections = match connections {
            Some(connections) => connections,
            None => api_client
                .list_connections()
                .await
                .map_err(|e| e.to_string())?,
        };

        let connections_result = self
            .sync_service
            .sync_connections(connections.clone())
            .await
            .map_err(|e| format!("Failed to sync connections: {}", e))?;

        debug!(
            "Connections synced: {} created, {} updated",
            connections_result.platforms_created, connections_result.platforms_updated
        );

        // Step 2: Sync accounts (filter by sync_enabled)
        let authorization_ids: Vec<String> = connections.iter().map(|c| c.id.clone()).collect();
        let all_accounts = api_client
            .list_accounts(if authorization_ids.is_empty() {
                None
            } else {
                Some(authorization_ids)
            })
            .await
            .map_err(|e| e.to_string())?;

        let provider_transaction_statuses: HashMap<String, BrokerSyncStatusDetail> = all_accounts
            .iter()
            .filter_map(|account| {
                Some((
                    account.id.clone()?,
                    account.sync_status.as_ref()?.transactions.clone()?,
                ))
            })
            .collect();
        let provider_holdings_statuses: HashMap<String, BrokerSyncStatusDetail> = all_accounts
            .iter()
            .filter_map(|account| {
                Some((
                    account.id.clone()?,
                    account.sync_status.as_ref()?.holdings.clone()?,
                ))
            })
            .collect();

        // Track all live broker account IDs (including sync-disabled accounts) so
        // actively connected local accounts are never misclassified as orphaned relink candidates.
        let all_live_provider_ids: HashSet<String> = all_accounts
            .iter()
            .filter_map(|a| {
                a.id.as_deref()
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(str::to_string)
            })
            .collect();

        // Track sync-enabled broker IDs for data sync
        let sync_enabled_broker_ids: HashSet<String> = all_accounts
            .iter()
            .filter(|a| a.sync_enabled)
            .filter_map(|a| a.id.clone())
            .collect();

        // Only create/update local accounts for sync-enabled broker accounts
        let accounts: Vec<_> = all_accounts
            .into_iter()
            .filter(|a| a.sync_enabled)
            .collect();

        let accounts_result = self
            .sync_service
            .sync_accounts_with_active_ids(accounts, all_live_provider_ids)
            .await
            .map_err(|e| format!("Failed to sync accounts: {}", e))?;

        info!(
            "Accounts synced: {} created, {} updated, {} skipped",
            accounts_result.created, accounts_result.updated, accounts_result.skipped
        );

        // Step 3: Sync data for all synced accounts based on their tracking mode
        // - TRANSACTIONS mode: sync activities
        // - HOLDINGS mode: sync holdings (positions)
        // - NOT_SET mode: skip (needs user configuration first)
        let (activities_result, holdings_result) = self
            .sync_account_data(
                api_client,
                &sync_enabled_broker_ids,
                &provider_transaction_statuses,
                &provider_holdings_statuses,
            )
            .await?;

        // Build the accounts_needing_setup list - sync-enabled accounts with trackingMode=NOT_SET
        // This ensures the "review" toast appears on every sync until user configures all accounts.
        // Archived accounts are left out: the review page does not list them.
        let mut accounts_needing_setup: Vec<NewAccountInfo> = self
            .sync_service
            .get_synced_accounts()
            .map_err(|e| format!("Failed to get synced accounts: {}", e))?
            .into_iter()
            .filter(|acc| {
                acc.tracking_mode == TrackingMode::NotSet
                    && !acc.is_archived
                    && acc
                        .provider_account_id
                        .as_ref()
                        .is_some_and(|id| sync_enabled_broker_ids.contains(id))
            })
            .map(|acc| NewAccountInfo {
                local_account_id: acc.id.clone(),
                provider_account_id: acc.provider_account_id.unwrap_or_default(),
                default_name: acc.name.clone(),
                currency: acc.currency.clone(),
                institution_name: acc.platform_id.clone(),
            })
            .collect();

        // Accounts this run created are announced once; they already have a tracking mode
        // and stay listed on the Connect page until the user reviews them.
        for created in &accounts_result.new_accounts_info {
            if !accounts_needing_setup
                .iter()
                .any(|acc| acc.local_account_id == created.local_account_id)
            {
                accounts_needing_setup.push(created.clone());
            }
        }

        let new_accounts: Option<Vec<NewAccountInfo>> = if accounts_needing_setup.is_empty() {
            None
        } else {
            Some(accounts_needing_setup)
        };

        let total_failed = activities_result.accounts_failed + holdings_result.accounts_failed;
        let total_warnings = activities_result.accounts_warned + holdings_result.accounts_warned;
        let result = SyncResult {
            success: total_failed == 0,
            message: format!(
                "Sync completed. {} accounts created, {} activities synced, {} holdings synced{}{}",
                accounts_result.created,
                activities_result.activities_upserted,
                holdings_result.positions_upserted,
                if total_failed == 0 {
                    ".".to_string()
                } else {
                    format!(" ({} failed).", total_failed)
                },
                if total_warnings == 0 {
                    "".to_string()
                } else {
                    format!(
                        " ({} warning{}).",
                        total_warnings,
                        if total_warnings == 1 { "" } else { "s" }
                    )
                }
            ),
            connections_synced: Some(connections_result),
            accounts_synced: Some(accounts_result),
            activities_synced: Some(activities_result),
            holdings_synced: Some(holdings_result),
            new_accounts,
        };

        Ok(result)
    }

    /// Sync activities for existing transaction-tracked accounts only.
    /// This is used by legacy activities-only API endpoints that should not sync
    /// connections, accounts, or holdings.
    pub async fn sync_activities_only(
        &self,
        api_client: &dyn BrokerApiClient,
    ) -> Result<SyncActivitiesResponse, String> {
        let all_accounts = api_client
            .list_accounts(None)
            .await
            .map_err(|e| e.to_string())?;
        let sync_enabled_broker_ids: HashSet<String> = all_accounts
            .iter()
            .filter(|a| a.sync_enabled)
            .filter_map(|a| a.id.clone())
            .collect();
        let provider_transaction_statuses: HashMap<String, BrokerSyncStatusDetail> = all_accounts
            .into_iter()
            .filter_map(|account| {
                Some((
                    account.id?,
                    account.sync_status.as_ref()?.transactions.clone()?,
                ))
            })
            .collect();
        let synced_accounts = self
            .sync_service
            .get_synced_accounts()
            .map_err(|e| format!("Failed to get synced accounts: {}", e))?;
        let mut activities_summary = SyncActivitiesResponse::default();

        for account in synced_accounts {
            let Some(job) = AccountSyncJob::from_account(account) else {
                continue;
            };

            if job.tracking_mode != BrokerTrackingMode::Transactions {
                continue;
            }

            if !sync_enabled_broker_ids.contains(&job.broker_account_id) {
                info!(
                    "Skipping activity-only sync for account '{}' (sync disabled)",
                    job.account_name
                );
                continue;
            }

            let activity_result = self
                .sync_activity_phase(
                    api_client,
                    &job,
                    provider_transaction_statuses.get(&job.broker_account_id),
                )
                .await;
            Self::merge_activities_summary(&mut activities_summary, activity_result.summary);
        }

        Ok(activities_summary)
    }

    /// Sync account data for all synced accounts based on their tracking mode.
    /// - TRANSACTIONS mode: sync activities
    /// - HOLDINGS mode: sync holdings (positions)
    /// - NOT_SET mode: skip (needs user configuration first)
    async fn sync_account_data(
        &self,
        api_client: &dyn BrokerApiClient,
        sync_enabled_broker_ids: &HashSet<String>,
        provider_transaction_statuses: &HashMap<String, BrokerSyncStatusDetail>,
        provider_holdings_statuses: &HashMap<String, BrokerSyncStatusDetail>,
    ) -> Result<(SyncActivitiesResponse, SyncHoldingsResponse), String> {
        let synced_accounts = self
            .sync_service
            .get_synced_accounts()
            .map_err(|e| format!("Failed to get synced accounts: {}", e))?;

        let mut activities_summary = SyncActivitiesResponse::default();
        let mut holdings_summary = SyncHoldingsResponse::default();

        for account in synced_accounts {
            let Some(job) = AccountSyncJob::from_account(account) else {
                continue;
            };

            if !sync_enabled_broker_ids.contains(&job.broker_account_id) {
                info!(
                    "Skipping sync for account '{}' (sync disabled)",
                    job.account_name
                );
                continue;
            }

            let activity_result = self
                .sync_activity_phase(
                    api_client,
                    &job,
                    provider_transaction_statuses.get(&job.broker_account_id),
                )
                .await;
            let ActivityPhaseResult {
                summary,
                activity_warning,
                activity_import_run_id,
                continue_account,
            } = activity_result;
            Self::merge_activities_summary(&mut activities_summary, summary);

            if !continue_account || !job.is_holdings_mode() {
                continue;
            }

            let holdings_result = self
                .sync_holdings_phase(
                    api_client,
                    &job,
                    provider_holdings_statuses.get(&job.broker_account_id),
                    HoldingsPhaseContext {
                        activity_warning,
                        activity_import_run_id,
                    },
                )
                .await;
            Self::merge_holdings_summary(&mut holdings_summary, holdings_result);
        }

        Ok((activities_summary, holdings_summary))
    }

    fn merge_activities_summary(total: &mut SyncActivitiesResponse, delta: SyncActivitiesResponse) {
        total.accounts_synced += delta.accounts_synced;
        total.activities_upserted += delta.activities_upserted;
        total.assets_inserted += delta.assets_inserted;
        total.accounts_failed += delta.accounts_failed;
        total.accounts_warned += delta.accounts_warned;
        total.new_asset_ids.extend(delta.new_asset_ids);
    }

    fn merge_holdings_summary(total: &mut SyncHoldingsResponse, delta: SyncHoldingsResponse) {
        total.accounts_synced += delta.accounts_synced;
        total.snapshots_upserted += delta.snapshots_upserted;
        total.positions_upserted += delta.positions_upserted;
        total.assets_inserted += delta.assets_inserted;
        total.accounts_failed += delta.accounts_failed;
        total.accounts_warned += delta.accounts_warned;
        total.new_asset_ids.extend(delta.new_asset_ids);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use chrono::{DateTime, Utc};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Mutex;

    #[test]
    fn test_sync_config_default() {
        let config = SyncConfig::default();
        assert_eq!(config.page_limit, 1000);
        assert_eq!(config.max_pages, 10_000);
    }

    use super::super::models::{
        AccountUniversalActivity, BrokerAccount, BrokerAccountSyncStatus, BrokerBrokerage,
        BrokerConnection, BrokerHoldingsResponse, HoldingsBalance, HoldingsDiff,
        HoldingsOptionPosition, HoldingsPosition, PaginatedUniversalActivity, PaginationDetails,
        SyncAccountsResponse, SyncConnectionsResponse,
    };
    use super::super::progress::NoOpProgressReporter;
    use super::super::traits::BrokerSyncServiceTrait;
    use crate::broker_ingest::{
        BrokerSyncState, ImportRun, ImportRunMode, ImportRunStatus, ImportRunSummary,
        ImportRunType, ReviewMode,
    };
    use wealthfolio_core::accounts::Account;
    use wealthfolio_core::Result;

    #[derive(Default)]
    struct MockBrokerApiClient {
        broker_accounts: Vec<BrokerAccount>,
        connection_calls: Mutex<usize>,
        activity_pages: Mutex<Vec<PaginatedUniversalActivity>>,
        activity_calls: Mutex<Vec<BrokerTrackingMode>>,
        activity_contexts: Mutex<Vec<BrokerAccountContext>>,
        holdings_calls: Mutex<Vec<BrokerTrackingMode>>,
        disabled_accounts: Mutex<Vec<(String, String)>>,
    }

    #[async_trait]
    impl BrokerApiClient for MockBrokerApiClient {
        async fn list_connections(&self) -> Result<Vec<BrokerConnection>> {
            *self.connection_calls.lock().unwrap() += 1;
            Ok(Vec::new())
        }

        async fn list_accounts(
            &self,
            _authorization_ids: Option<Vec<String>>,
        ) -> Result<Vec<BrokerAccount>> {
            Ok(self.broker_accounts.clone())
        }

        async fn list_brokerages(&self) -> Result<Vec<BrokerBrokerage>> {
            Ok(Vec::new())
        }

        async fn get_account_activities(
            &self,
            _account_id: &str,
            tracking_mode: BrokerTrackingMode,
            context: &BrokerAccountContext,
            _start_date: Option<&str>,
            _end_date: Option<&str>,
            _offset: Option<i64>,
            _limit: Option<i64>,
        ) -> Result<PaginatedUniversalActivity> {
            self.activity_calls.lock().unwrap().push(tracking_mode);
            self.activity_contexts.lock().unwrap().push(context.clone());
            let mut pages = self.activity_pages.lock().unwrap();
            if pages.is_empty() {
                return Ok(PaginatedUniversalActivity::default());
            }
            Ok(pages.remove(0))
        }

        async fn get_account_holdings(
            &self,
            _account_id: &str,
            tracking_mode: BrokerTrackingMode,
        ) -> Result<BrokerHoldingsResponse> {
            self.holdings_calls.lock().unwrap().push(tracking_mode);
            Ok(BrokerHoldingsResponse::default())
        }

        async fn disable_account_sync(
            &self,
            account_id: &str,
            authorization_id: &str,
        ) -> Result<()> {
            self.disabled_accounts
                .lock()
                .unwrap()
                .push((account_id.to_string(), authorization_id.to_string()));
            Ok(())
        }
    }

    #[derive(Default)]
    struct MockSyncService {
        accounts: Vec<Account>,
        activity_state: Option<BrokerSyncState>,
        upsert_result: (usize, usize, Vec<String>, usize),
        holdings_result: (HoldingsDiff, usize, Vec<String>),
        created_accounts: Vec<NewAccountInfo>,
        calls: Mutex<MockSyncServiceCalls>,
    }

    #[derive(Default)]
    struct MockSyncServiceCalls {
        activity_successes: Vec<(String, String, Option<String>)>,
        activity_failures: Vec<(String, String, Option<String>)>,
        activity_needs_review: Vec<(String, String, Option<String>)>,
        finalized_import_runs: Vec<(String, ImportRunSummary, ImportRunStatus, Option<String>)>,
        save_holdings_calls: usize,
        active_ids_passed: Vec<HashSet<String>>,
        rebound_targets: Vec<(String, String)>,
        explicit_creates: Vec<String>,
        reconcile_batches: Vec<usize>,
    }

    #[async_trait]
    impl BrokerSyncServiceTrait for MockSyncService {
        async fn sync_connections(
            &self,
            _connections: Vec<BrokerConnection>,
        ) -> Result<SyncConnectionsResponse> {
            Ok(SyncConnectionsResponse {
                synced: 0,
                platforms_created: 0,
                platforms_updated: 0,
            })
        }

        async fn sync_accounts(
            &self,
            _broker_accounts: Vec<BrokerAccount>,
        ) -> Result<SyncAccountsResponse> {
            Ok(SyncAccountsResponse {
                synced: 0,
                created: 0,
                updated: 0,
                skipped: 0,
                created_accounts: Vec::new(),
                new_accounts_info: self.created_accounts.clone(),
                pending_relinks: Vec::new(),
            })
        }

        async fn sync_accounts_with_active_ids(
            &self,
            broker_accounts: Vec<BrokerAccount>,
            active_provider_account_ids: HashSet<String>,
        ) -> Result<SyncAccountsResponse> {
            self.calls
                .lock()
                .unwrap()
                .active_ids_passed
                .push(active_provider_account_ids);
            self.sync_accounts(broker_accounts).await
        }

        fn get_account(&self, account_id: &str) -> Result<Account> {
            self.accounts
                .iter()
                .find(|a| a.id == account_id)
                .cloned()
                .ok_or_else(|| wealthfolio_core::Error::Unexpected(format!("missing {account_id}")))
        }

        async fn create_broker_account_explicitly(
            &self,
            broker_account: &BrokerAccount,
        ) -> Result<Account> {
            let pid = broker_account.id.clone().unwrap_or_default();
            self.calls
                .lock()
                .unwrap()
                .explicit_creates
                .push(pid.clone());
            Ok(synced_account(
                "created-local",
                &pid,
                TrackingMode::Transactions,
            ))
        }

        async fn rebind_broker_account_to_existing(
            &self,
            target_account_id: &str,
            broker_account: &BrokerAccount,
            active_provider_account_ids: &HashSet<String>,
            _reactivate_if_archived: bool,
            replace_existing_binding: bool,
        ) -> Result<Account> {
            let pid = broker_account.id.clone().unwrap_or_default();
            let mut acc = self.get_account(target_account_id)?;
            if acc
                .provider_account_id
                .as_deref()
                .is_some_and(|bound| bound != pid && active_provider_account_ids.contains(bound))
                && !replace_existing_binding
            {
                return Err(wealthfolio_core::Error::Validation(
                    wealthfolio_core::errors::ValidationError::InvalidInput(
                        "Target account is already connected to another active broker feed"
                            .to_string(),
                    ),
                ));
            }
            self.calls
                .lock()
                .unwrap()
                .rebound_targets
                .push((target_account_id.to_string(), pid.clone()));
            acc.provider_account_id = Some(pid);
            Ok(acc)
        }

        fn preview_relink_activities(
            &self,
            broker_account: &BrokerAccount,
            target_account_id: &str,
            _all_active_provider_account_ids: &HashSet<String>,
            incoming_activities: &[AccountUniversalActivity],
            _requested_start_date: Option<chrono::NaiveDate>,
            provider_ready: bool,
            readiness_message: Option<String>,
        ) -> Result<super::super::relink::BrokerRelinkPreview> {
            let target = self.get_account(target_account_id)?;
            Ok(super::super::relink::BrokerRelinkPreview {
                provider_account_id: broker_account.id.clone().unwrap_or_default(),
                target_account_id: target.id,
                target_account_name: target.name,
                tracking_mode: target.tracking_mode,
                provider_ready,
                readiness_message,
                is_archived_target: target.is_archived,
                replaces_active_connection: false,
                fetched_activities_count: incoming_activities.len(),
                matched_existing_count: 0,
                new_activities_count: incoming_activities.len(),
                ambiguous_duplicates_count: 0,
                preserved_user_edits_count: 0,
                retained_older_history_count: 0,
                coverage_gap_warning: None,
                ambiguous_samples: Vec::new(),
            })
        }

        async fn reconcile_and_upsert_account_activities(
            &self,
            _account_id: String,
            _import_run_id: Option<String>,
            activities: Vec<AccountUniversalActivity>,
        ) -> Result<(
            usize,
            usize,
            Vec<String>,
            usize,
            super::super::reconcile::ReconciliationCounts,
        )> {
            let len = activities.len();
            self.calls.lock().unwrap().reconcile_batches.push(len);
            let (upserted, assets, new_assets, needs_review) = self.upsert_result.clone();
            Ok((
                upserted,
                assets,
                new_assets,
                needs_review,
                super::super::reconcile::ReconciliationCounts {
                    new_activities: len,
                    ..Default::default()
                },
            ))
        }

        fn get_synced_accounts(&self) -> Result<Vec<Account>> {
            Ok(self.accounts.clone())
        }

        fn has_broker_imported_holdings_snapshot(&self, _account_id: &str) -> Result<bool> {
            Ok(false)
        }

        fn get_platforms(&self) -> Result<Vec<crate::platform::Platform>> {
            Ok(Vec::new())
        }

        async fn create_platform(&self, _name: &str) -> Result<crate::platform::Platform> {
            unimplemented!("not used by orchestrator tests")
        }

        async fn rename_platform(
            &self,
            _platform_id: &str,
            _name: &str,
        ) -> Result<crate::platform::Platform> {
            unimplemented!("not used by orchestrator tests")
        }

        async fn delete_platform(&self, _platform_id: &str) -> Result<()> {
            unimplemented!("not used by orchestrator tests")
        }

        fn get_activity_sync_state(&self, _account_id: &str) -> Result<Option<BrokerSyncState>> {
            Ok(self.activity_state.clone())
        }

        async fn mark_activity_sync_attempt(&self, _account_id: String) -> Result<()> {
            Ok(())
        }

        async fn upsert_account_activities(
            &self,
            _account_id: String,
            _import_run_id: Option<String>,
            _activities: Vec<AccountUniversalActivity>,
        ) -> Result<(usize, usize, Vec<String>, usize)> {
            Ok(self.upsert_result.clone())
        }

        async fn finalize_activity_sync_success(
            &self,
            account_id: String,
            last_synced_date: String,
            import_run_id: Option<String>,
        ) -> Result<()> {
            self.calls.lock().unwrap().activity_successes.push((
                account_id,
                last_synced_date,
                import_run_id,
            ));
            Ok(())
        }

        async fn finalize_activity_sync_failure(
            &self,
            account_id: String,
            error: String,
            import_run_id: Option<String>,
        ) -> Result<()> {
            self.calls
                .lock()
                .unwrap()
                .activity_failures
                .push((account_id, error, import_run_id));
            Ok(())
        }

        async fn finalize_activity_sync_needs_review(
            &self,
            account_id: String,
            warning: String,
            import_run_id: Option<String>,
        ) -> Result<()> {
            self.calls.lock().unwrap().activity_needs_review.push((
                account_id,
                warning,
                import_run_id,
            ));
            Ok(())
        }

        fn get_all_sync_states(&self) -> Result<Vec<BrokerSyncState>> {
            Ok(Vec::new())
        }

        fn get_import_runs(
            &self,
            _run_type: Option<&str>,
            _limit: i64,
            _offset: i64,
        ) -> Result<Vec<ImportRun>> {
            Ok(Vec::new())
        }

        async fn create_import_run(
            &self,
            account_id: &str,
            mode: ImportRunMode,
        ) -> Result<ImportRun> {
            Ok(ImportRun::new(
                account_id.to_string(),
                "TEST".to_string(),
                ImportRunType::Sync,
                mode,
                ReviewMode::Never,
            ))
        }

        async fn finalize_import_run(
            &self,
            run_id: &str,
            summary: ImportRunSummary,
            status: ImportRunStatus,
            error: Option<String>,
        ) -> Result<()> {
            self.calls.lock().unwrap().finalized_import_runs.push((
                run_id.to_string(),
                summary,
                status,
                error,
            ));
            Ok(())
        }

        async fn save_broker_holdings(
            &self,
            _account_id: String,
            _balances: Vec<HoldingsBalance>,
            _positions: Vec<HoldingsPosition>,
            _option_positions: Vec<HoldingsOptionPosition>,
        ) -> Result<(HoldingsDiff, usize, Vec<String>)> {
            self.calls.lock().unwrap().save_holdings_calls += 1;
            Ok(self.holdings_result.clone())
        }
    }

    fn synced_account(
        account_id: &str,
        broker_account_id: &str,
        tracking_mode: TrackingMode,
    ) -> Account {
        Account {
            id: account_id.to_string(),
            name: "Brokerage".to_string(),
            currency: "USD".to_string(),
            provider_account_id: Some(broker_account_id.to_string()),
            tracking_mode,
            ..Account::default()
        }
    }

    fn ready_status(
        waterline: &str,
        first_transaction_date: Option<&str>,
    ) -> BrokerSyncStatusDetail {
        BrokerSyncStatusDetail {
            initial_sync_completed: Some(true),
            last_successful_sync: Some(waterline.to_string()),
            first_transaction_date: first_transaction_date.map(str::to_string),
        }
    }

    fn broker_account(
        broker_account_id: &str,
        transactions: Option<BrokerSyncStatusDetail>,
        holdings: Option<BrokerSyncStatusDetail>,
    ) -> BrokerAccount {
        BrokerAccount {
            id: Some(broker_account_id.to_string()),
            sync_status: Some(BrokerAccountSyncStatus {
                transactions,
                holdings,
            }),
            sync_enabled: true,
            ..BrokerAccount::default()
        }
    }

    fn sync_state(account_id: &str, last_successful_at: &str) -> BrokerSyncState {
        let mut state = BrokerSyncState::new(account_id.to_string(), "TEST".to_string());
        state.last_successful_at = Some(
            DateTime::parse_from_rfc3339(last_successful_at)
                .unwrap()
                .with_timezone(&Utc),
        );
        state
    }

    fn orchestrator(service: Arc<MockSyncService>) -> SyncOrchestrator<NoOpProgressReporter> {
        SyncOrchestrator::new(
            service,
            Arc::new(NoOpProgressReporter),
            SyncConfig::default(),
        )
    }

    #[tokio::test]
    async fn sync_reuses_connections_from_the_protected_request() {
        let service = Arc::new(MockSyncService::default());
        let api = MockBrokerApiClient::default();
        orchestrator(service.clone())
            .sync_all_with_connections(&api, Some(vec![]))
            .await
            .unwrap();
        assert_eq!(*api.connection_calls.lock().unwrap(), 0);
        orchestrator(service).sync_all(&api).await.unwrap();
        assert_eq!(*api.connection_calls.lock().unwrap(), 1);
    }

    #[tokio::test]
    async fn sync_reports_accounts_created_by_this_run_for_review() {
        let service = Arc::new(MockSyncService {
            created_accounts: vec![NewAccountInfo {
                local_account_id: "local-card".into(),
                provider_account_id: "broker-card".into(),
                default_name: "Credit card".into(),
                currency: "USD".into(),
                institution_name: Some("Citi".into()),
            }],
            ..Default::default()
        });
        let api = MockBrokerApiClient::default();

        let first = orchestrator(service).sync_all(&api).await.unwrap();
        let reported = first.new_accounts.expect("created account is reported");
        assert_eq!(reported.len(), 1);
        assert_eq!(reported[0].local_account_id, "local-card");

        // A later run creates nothing, so an account that already has a tracking
        // mode is not announced again.
        let later = orchestrator(Arc::new(MockSyncService::default()))
            .sync_all(&api)
            .await
            .unwrap();
        assert!(later.new_accounts.is_none());
    }

    #[tokio::test]
    async fn sync_announces_accounts_without_a_tracking_mode_unless_archived() {
        let service = Arc::new(MockSyncService {
            accounts: vec![
                synced_account("local-open", "broker-open", TrackingMode::NotSet),
                Account {
                    is_archived: true,
                    ..synced_account("local-archived", "broker-archived", TrackingMode::NotSet)
                },
            ],
            ..Default::default()
        });
        let api = MockBrokerApiClient {
            broker_accounts: ["broker-open", "broker-archived"]
                .into_iter()
                .map(|id| BrokerAccount {
                    id: Some(id.to_string()),
                    sync_enabled: true,
                    ..BrokerAccount::default()
                })
                .collect(),
            ..MockBrokerApiClient::default()
        };

        let result = orchestrator(service).sync_all(&api).await.unwrap();

        let announced: Vec<_> = result
            .new_accounts
            .expect("the account without a tracking mode is announced")
            .into_iter()
            .map(|account| account.local_account_id)
            .collect();
        assert_eq!(announced, ["local-open"]);
    }

    #[tokio::test]
    async fn cursor_blocked_activity_sync_reports_upserts_without_advancing_cursor() {
        let service = Arc::new(MockSyncService {
            accounts: vec![synced_account(
                "account-1",
                "broker-1",
                TrackingMode::Transactions,
            )],
            upsert_result: (1, 1, vec!["asset-1".to_string()], 0),
            ..MockSyncService::default()
        });
        let api_client = MockBrokerApiClient {
            activity_pages: Mutex::new(vec![
                PaginatedUniversalActivity {
                    data: vec![AccountUniversalActivity {
                        id: Some("activity-1".to_string()),
                        ..AccountUniversalActivity::default()
                    }],
                    pagination: Some(PaginationDetails {
                        has_more: Some(true),
                        total: Some(2),
                        ..PaginationDetails::default()
                    }),
                },
                PaginatedUniversalActivity {
                    data: Vec::new(),
                    pagination: Some(PaginationDetails {
                        has_more: Some(true),
                        total: Some(2),
                        ..PaginationDetails::default()
                    }),
                },
            ]),
            ..MockBrokerApiClient::default()
        };
        let mut provider_statuses = HashMap::new();
        provider_statuses.insert("broker-1".to_string(), ready_status("2026-05-22", None));

        let (activities, holdings) = orchestrator(service.clone())
            .sync_account_data(
                &api_client,
                &HashSet::from(["broker-1".to_string()]),
                &provider_statuses,
                &HashMap::new(),
            )
            .await
            .unwrap();

        assert_eq!(activities.activities_upserted, 1);
        assert_eq!(activities.assets_inserted, 1);
        assert_eq!(activities.new_asset_ids, vec!["asset-1"]);
        assert_eq!(activities.accounts_warned, 1);
        assert_eq!(activities.accounts_synced, 0);
        assert_eq!(holdings.accounts_synced, 0);
        let calls = service.calls.lock().unwrap();
        assert_eq!(calls.activity_successes.len(), 0);
        assert_eq!(calls.activity_needs_review.len(), 1);
    }

    #[tokio::test]
    async fn every_activity_page_receives_the_account_context() {
        let context = BrokerAccountContext {
            account_type: Some("SECURITIES".into()),
            raw_type: Some("TFSA".into()),
            authorization_id: Some("auth-1".into()),
        };
        let account = Account {
            account_type: "SECURITIES".into(),
            meta: Some(r#"{"raw_type":"TFSA","brokerage_authorization":"auth-1"}"#.into()),
            ..synced_account("account-1", "broker-1", TrackingMode::Transactions)
        };
        let service = Arc::new(MockSyncService {
            accounts: vec![account],
            ..MockSyncService::default()
        });
        let api = MockBrokerApiClient {
            activity_pages: Mutex::new(vec![
                PaginatedUniversalActivity {
                    data: vec![AccountUniversalActivity {
                        id: Some("activity-1".into()),
                        ..AccountUniversalActivity::default()
                    }],
                    pagination: Some(PaginationDetails {
                        has_more: Some(true),
                        total: Some(2),
                        ..PaginationDetails::default()
                    }),
                },
                PaginatedUniversalActivity {
                    data: vec![AccountUniversalActivity {
                        id: Some("activity-2".into()),
                        ..AccountUniversalActivity::default()
                    }],
                    pagination: Some(PaginationDetails {
                        has_more: Some(false),
                        total: Some(2),
                        ..PaginationDetails::default()
                    }),
                },
            ]),
            ..MockBrokerApiClient::default()
        };
        orchestrator(service)
            .sync_account_data(
                &api,
                &HashSet::from(["broker-1".into()]),
                &HashMap::from([("broker-1".into(), ready_status("2026-05-22", None))]),
                &HashMap::new(),
            )
            .await
            .unwrap();
        assert_eq!(
            *api.activity_contexts.lock().unwrap(),
            vec![context.clone(), context]
        );
    }

    #[tokio::test]
    async fn holdings_mode_keeps_the_preparing_reason_when_nothing_is_ready() {
        let service = Arc::new(MockSyncService {
            accounts: vec![synced_account(
                "account-1",
                "broker-1",
                TrackingMode::Holdings,
            )],
            ..MockSyncService::default()
        });
        let preparing = || {
            HashMap::from([(
                "broker-1".to_string(),
                BrokerSyncStatusDetail {
                    initial_sync_completed: Some(false),
                    last_successful_sync: None,
                    first_transaction_date: None,
                },
            )])
        };

        orchestrator(service.clone())
            .sync_account_data(
                &MockBrokerApiClient::default(),
                &HashSet::from(["broker-1".to_string()]),
                &preparing(),
                &preparing(),
            )
            .await
            .unwrap();

        let calls = service.calls.lock().unwrap();
        let (_, last_warning, _) = calls.activity_needs_review.last().unwrap();
        assert!(last_warning.contains("still preparing"), "{last_warning}");
    }

    #[tokio::test]
    async fn holdings_mode_continues_holdings_after_activity_warning() {
        let service = Arc::new(MockSyncService {
            accounts: vec![synced_account(
                "account-1",
                "broker-1",
                TrackingMode::Holdings,
            )],
            holdings_result: (
                HoldingsDiff {
                    total_positions: 1,
                    added_positions: 1,
                    snapshot_saved: true,
                    ..HoldingsDiff::default()
                },
                1,
                vec!["asset-1".to_string()],
            ),
            ..MockSyncService::default()
        });
        let mut provider_transaction_statuses = HashMap::new();
        provider_transaction_statuses.insert(
            "broker-1".to_string(),
            BrokerSyncStatusDetail {
                initial_sync_completed: Some(false),
                last_successful_sync: None,
                first_transaction_date: None,
            },
        );
        let mut provider_holdings_statuses = HashMap::new();
        provider_holdings_statuses.insert("broker-1".to_string(), ready_status("2026-05-22", None));

        let api_client = MockBrokerApiClient::default();
        let (activities, holdings) = orchestrator(service.clone())
            .sync_account_data(
                &api_client,
                &HashSet::from(["broker-1".to_string()]),
                &provider_transaction_statuses,
                &provider_holdings_statuses,
            )
            .await
            .unwrap();

        assert_eq!(activities.accounts_warned, 1);
        assert_eq!(holdings.accounts_synced, 1);
        assert_eq!(holdings.positions_upserted, 1);
        assert_eq!(holdings.snapshots_upserted, 1);
        assert_eq!(holdings.assets_inserted, 1);
        let calls = service.calls.lock().unwrap();
        assert_eq!(calls.save_holdings_calls, 1);
        assert!(calls
            .activity_needs_review
            .iter()
            .any(|(_, warning, _)| warning.starts_with("Holdings synced")
                && warning.contains("still preparing")));
        assert_eq!(
            *api_client.holdings_calls.lock().unwrap(),
            vec![BrokerTrackingMode::Holdings]
        );
    }

    #[tokio::test]
    async fn holdings_account_uses_holdings_mode_for_reference_activities_and_holdings() {
        let service = Arc::new(MockSyncService {
            accounts: vec![synced_account(
                "account-1",
                "broker-1",
                TrackingMode::Holdings,
            )],
            ..MockSyncService::default()
        });
        let api_client = MockBrokerApiClient {
            activity_pages: Mutex::new(vec![PaginatedUniversalActivity::default()]),
            ..MockBrokerApiClient::default()
        };
        let provider_statuses =
            HashMap::from([("broker-1".to_string(), ready_status("2026-05-22", None))]);

        orchestrator(service)
            .sync_account_data(
                &api_client,
                &HashSet::from(["broker-1".to_string()]),
                &provider_statuses,
                &provider_statuses,
            )
            .await
            .unwrap();

        assert_eq!(
            *api_client.activity_calls.lock().unwrap(),
            vec![BrokerTrackingMode::Holdings]
        );
        assert_eq!(
            *api_client.holdings_calls.lock().unwrap(),
            vec![BrokerTrackingMode::Holdings]
        );
    }

    #[tokio::test]
    async fn stale_provider_waterline_restores_cursor_without_counting_synced_account() {
        let service = Arc::new(MockSyncService {
            accounts: vec![synced_account(
                "account-1",
                "broker-1",
                TrackingMode::Transactions,
            )],
            activity_state: Some(sync_state("account-1", "2026-05-22T00:00:00Z")),
            ..MockSyncService::default()
        });
        let api_client = MockBrokerApiClient::default();
        let mut provider_statuses = HashMap::new();
        provider_statuses.insert("broker-1".to_string(), ready_status("2026-05-21", None));

        let (activities, _holdings) = orchestrator(service.clone())
            .sync_account_data(
                &api_client,
                &HashSet::from(["broker-1".to_string()]),
                &provider_statuses,
                &HashMap::new(),
            )
            .await
            .unwrap();

        assert_eq!(activities.accounts_synced, 0);
        assert!(api_client.activity_calls.lock().unwrap().is_empty());
        let calls = service.calls.lock().unwrap();
        assert_eq!(calls.activity_successes.len(), 1);
        assert_eq!(calls.activity_successes[0].1, "2026-05-22T00:00:00+00:00");
    }

    #[tokio::test]
    async fn activities_only_sync_uses_shared_activity_phase_for_transaction_accounts() {
        let service = Arc::new(MockSyncService {
            accounts: vec![
                synced_account("account-1", "broker-1", TrackingMode::Transactions),
                synced_account("account-2", "broker-2", TrackingMode::Holdings),
            ],
            upsert_result: (1, 0, Vec::new(), 0),
            ..MockSyncService::default()
        });
        let api_client = MockBrokerApiClient {
            broker_accounts: vec![
                broker_account("broker-1", Some(ready_status("2026-05-22", None)), None),
                broker_account("broker-2", Some(ready_status("2026-05-22", None)), None),
            ],
            activity_pages: Mutex::new(vec![PaginatedUniversalActivity {
                data: vec![AccountUniversalActivity {
                    id: Some("activity-1".to_string()),
                    ..AccountUniversalActivity::default()
                }],
                pagination: Some(PaginationDetails {
                    has_more: Some(false),
                    total: Some(1),
                    ..PaginationDetails::default()
                }),
            }]),
            ..MockBrokerApiClient::default()
        };

        let activities = orchestrator(service.clone())
            .sync_activities_only(&api_client)
            .await
            .unwrap();

        assert_eq!(activities.accounts_synced, 1);
        assert_eq!(activities.activities_upserted, 1);
        assert_eq!(
            *api_client.activity_calls.lock().unwrap(),
            vec![BrokerTrackingMode::Transactions]
        );
        assert_eq!(service.calls.lock().unwrap().save_holdings_calls, 0);
    }

    #[tokio::test]
    async fn activities_only_sync_skips_accounts_with_sync_enabled_false() {
        let service = Arc::new(MockSyncService {
            accounts: vec![
                synced_account(
                    "account-enabled",
                    "broker-enabled",
                    TrackingMode::Transactions,
                ),
                synced_account(
                    "account-disabled",
                    "broker-disabled",
                    TrackingMode::Transactions,
                ),
            ],
            upsert_result: (1, 0, Vec::new(), 0),
            ..MockSyncService::default()
        });
        let mut disabled_broker = broker_account(
            "broker-disabled",
            Some(ready_status("2026-05-22", None)),
            None,
        );
        disabled_broker.sync_enabled = false;
        let api_client = MockBrokerApiClient {
            broker_accounts: vec![
                broker_account(
                    "broker-enabled",
                    Some(ready_status("2026-05-22", None)),
                    None,
                ),
                disabled_broker,
            ],
            activity_pages: Mutex::new(vec![PaginatedUniversalActivity {
                data: vec![AccountUniversalActivity {
                    id: Some("activity-1".to_string()),
                    ..AccountUniversalActivity::default()
                }],
                pagination: Some(PaginationDetails {
                    has_more: Some(false),
                    total: Some(1),
                    ..PaginationDetails::default()
                }),
            }]),
            ..MockBrokerApiClient::default()
        };

        let activities = orchestrator(service.clone())
            .sync_activities_only(&api_client)
            .await
            .unwrap();

        assert_eq!(activities.accounts_synced, 1);
        assert_eq!(api_client.activity_calls.lock().unwrap().len(), 1);
    }

    /// Returns token-1 until the cloud has expired it, then token-2, as the
    /// token lifecycle refreshes a cached token near its expiry.
    struct ExpiringTokenSource {
        token_1_expired: Arc<AtomicBool>,
    }

    #[async_trait]
    impl crate::AccessTokenSource for ExpiringTokenSource {
        async fn access_token(&self) -> Result<String> {
            let expired = self.token_1_expired.load(Ordering::SeqCst);
            Ok(if expired { "token-2" } else { "token-1" }.to_string())
        }
    }

    /// Fake Connect cloud with two activity pages. Token-1 is accepted for one
    /// page and expires right after it; token-2 is always accepted. Records the
    /// bearer token of every request.
    async fn serve_pages_with_expiring_token(
        token_1_expired: Arc<AtomicBool>,
    ) -> (String, Arc<Mutex<Vec<String>>>, tokio::task::JoinHandle<()>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let tokens = Arc::new(Mutex::new(Vec::new()));
        let seen = tokens.clone();
        let server = tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                    assert!(stream.read_buf(&mut request).await.unwrap() > 0);
                }
                let request = String::from_utf8(request).unwrap();
                let token = request
                    .lines()
                    .filter_map(|line| line.split_once(':'))
                    .find(|(name, _)| name.eq_ignore_ascii_case("authorization"))
                    .map(|(_, value)| value.trim().trim_start_matches("Bearer ").to_string())
                    .unwrap_or_default();
                seen.lock().unwrap().push(token.clone());
                let accepted = match token.as_str() {
                    "token-1" => !token_1_expired.swap(true, Ordering::SeqCst),
                    "token-2" => true,
                    _ => false,
                };
                let (status, body) = if !accepted {
                    (
                        401,
                        r#"{"code":"AUTH_UNAUTHORIZED","message":"Authentication required"}"#,
                    )
                } else if request.contains("/activities?offset=0&") {
                    (
                        200,
                        r#"{"data":[{"id":"activity-1"}],"pagination":{"has_more":true,"total":2}}"#,
                    )
                } else {
                    (
                        200,
                        r#"{"data":[{"id":"activity-2"}],"pagination":{"has_more":false,"total":2}}"#,
                    )
                };
                stream.write_all(format!(
                    "HTTP/1.1 {status} Response\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()
                ).as_bytes()).await.unwrap();
            }
        });
        (url, tokens, server)
    }

    #[tokio::test]
    async fn activity_sync_continues_after_its_first_access_token_expires() {
        let token_1_expired = Arc::new(AtomicBool::new(false));
        let (url, tokens, server) = serve_pages_with_expiring_token(token_1_expired.clone()).await;
        let client = crate::ConnectApiClient::with_token_source(
            &url,
            Arc::new(ExpiringTokenSource { token_1_expired }),
        )
        .unwrap();
        let service = Arc::new(MockSyncService {
            accounts: vec![synced_account(
                "account-1",
                "broker-1",
                TrackingMode::Transactions,
            )],
            upsert_result: (1, 0, Vec::new(), 0),
            ..MockSyncService::default()
        });

        let (activities, _) = orchestrator(service.clone())
            .sync_account_data(
                &client,
                &HashSet::from(["broker-1".into()]),
                &HashMap::from([("broker-1".into(), ready_status("2026-05-22", None))]),
                &HashMap::new(),
            )
            .await
            .unwrap();
        server.abort();

        let calls = service.calls.lock().unwrap();
        assert!(
            calls.activity_failures.is_empty(),
            "{:?}",
            calls.activity_failures
        );
        assert_eq!(activities.accounts_synced, 1);
        assert_eq!(activities.activities_upserted, 2);
        assert_eq!(calls.activity_successes.len(), 1);
        assert_eq!(*tokens.lock().unwrap(), vec!["token-1", "token-2"]);
    }

    /// Always returns a token the fake cloud rejects, and counts lookups.
    struct RejectedTokenSource {
        lookups: AtomicUsize,
    }

    #[async_trait]
    impl crate::AccessTokenSource for RejectedTokenSource {
        async fn access_token(&self) -> Result<String> {
            self.lookups.fetch_add(1, Ordering::SeqCst);
            Ok("rejected-token".to_string())
        }
    }

    #[tokio::test]
    async fn rejected_access_token_fails_the_sync_without_a_retry() {
        let (url, tokens, server) =
            serve_pages_with_expiring_token(Arc::new(AtomicBool::new(false))).await;
        let source = Arc::new(RejectedTokenSource {
            lookups: AtomicUsize::new(0),
        });
        let client = crate::ConnectApiClient::with_token_source(&url, source.clone()).unwrap();
        let service = Arc::new(MockSyncService {
            accounts: vec![synced_account(
                "account-1",
                "broker-1",
                TrackingMode::Transactions,
            )],
            ..MockSyncService::default()
        });

        let (activities, _) = orchestrator(service.clone())
            .sync_account_data(
                &client,
                &HashSet::from(["broker-1".into()]),
                &HashMap::from([("broker-1".into(), ready_status("2026-05-22", None))]),
                &HashMap::new(),
            )
            .await
            .unwrap();
        server.abort();

        let calls = service.calls.lock().unwrap();
        assert_eq!(activities.accounts_synced, 0);
        assert_eq!(calls.activity_failures.len(), 1);
        assert!(calls.activity_failures[0]
            .1
            .contains("API error 401: AUTH_UNAUTHORIZED"));
        assert_eq!(*tokens.lock().unwrap(), vec!["rejected-token"]);
        assert_eq!(source.lookups.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn sync_all_passes_all_live_provider_ids_including_sync_disabled() {
        let client = MockBrokerApiClient {
            broker_accounts: vec![
                BrokerAccount {
                    id: Some("prov-disabled".to_string()),
                    sync_enabled: false,
                    ..BrokerAccount::default()
                },
                BrokerAccount {
                    id: Some("prov-enabled".to_string()),
                    sync_enabled: true,
                    ..BrokerAccount::default()
                },
            ],
            ..MockBrokerApiClient::default()
        };
        let service = Arc::new(MockSyncService::default());

        orchestrator(service.clone())
            .sync_all(&client)
            .await
            .unwrap();

        let calls = service.calls.lock().unwrap();
        assert_eq!(calls.active_ids_passed.len(), 1);
        assert!(calls.active_ids_passed[0].contains("prov-disabled"));
        assert!(calls.active_ids_passed[0].contains("prov-enabled"));
    }

    #[tokio::test]
    async fn preview_relink_respects_not_ready_and_holdings_without_fetching_activities() {
        let client = MockBrokerApiClient::default();
        let service = Arc::new(MockSyncService {
            accounts: vec![
                synced_account("acc-tx", "old-tx", TrackingMode::Transactions),
                synced_account("acc-hold", "old-hold", TrackingMode::Holdings),
            ],
            ..MockSyncService::default()
        });
        let broker_accounts = vec![
            BrokerAccount {
                id: Some("new-tx".to_string()),
                sync_enabled: true,
                sync_status: Some(BrokerAccountSyncStatus {
                    transactions: Some(BrokerSyncStatusDetail {
                        initial_sync_completed: Some(false),
                        last_successful_sync: None,
                        first_transaction_date: None,
                    }),
                    holdings: None,
                }),
                ..BrokerAccount::default()
            },
            BrokerAccount {
                id: Some("new-hold".to_string()),
                sync_enabled: true,
                sync_status: Some(BrokerAccountSyncStatus {
                    transactions: None,
                    holdings: Some(ready_status("2026-05-22", None)),
                }),
                ..BrokerAccount::default()
            },
        ];

        let tx_preview = orchestrator(service.clone())
            .preview_relink(
                &client,
                &broker_accounts,
                &super::super::relink::PreviewBrokerRelinkRequest {
                    provider_account_id: "new-tx".to_string(),
                    target_account_id: "acc-tx".to_string(),
                    start_date: None,
                },
            )
            .await
            .unwrap();
        assert!(!tx_preview.provider_ready);
        assert!(client.activity_calls.lock().unwrap().is_empty());

        let hold_preview = orchestrator(service)
            .preview_relink(
                &client,
                &broker_accounts,
                &super::super::relink::PreviewBrokerRelinkRequest {
                    provider_account_id: "new-hold".to_string(),
                    target_account_id: "acc-hold".to_string(),
                    start_date: None,
                },
            )
            .await
            .unwrap();
        assert!(hold_preview.provider_ready);
        assert_eq!(hold_preview.tracking_mode, TrackingMode::Holdings);
        assert!(client.activity_calls.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn resolve_relink_handles_link_create_skip_holdings_and_inconsistent_page_cursor_guard() {
        let broker_accounts = vec![
            BrokerAccount {
                id: Some("new-tx".to_string()),
                brokerage_authorization: Some("auth-1".to_string()),
                sync_enabled: true,
                sync_status: Some(BrokerAccountSyncStatus {
                    transactions: Some(ready_status("2026-05-22", Some("2026-01-01"))),
                    holdings: Some(ready_status("2026-05-22", None)),
                }),
                ..BrokerAccount::default()
            },
            BrokerAccount {
                id: Some("new-hold".to_string()),
                brokerage_authorization: Some("auth-1".to_string()),
                sync_enabled: true,
                sync_status: Some(BrokerAccountSyncStatus {
                    transactions: None,
                    holdings: Some(ready_status("2026-05-22", None)),
                }),
                ..BrokerAccount::default()
            },
        ];

        // 1. LinkExisting in Transactions mode with inconsistent empty page -> cursor MUST NOT advance.
        let client = MockBrokerApiClient {
            activity_pages: Mutex::new(vec![PaginatedUniversalActivity {
                data: Vec::new(),
                pagination: Some(PaginationDetails {
                    offset: Some(0),
                    limit: Some(1000),
                    total: Some(5),
                    has_more: Some(true),
                }),
            }]),
            ..MockBrokerApiClient::default()
        };
        let service = Arc::new(MockSyncService {
            accounts: vec![
                synced_account("acc-tx", "old-tx", TrackingMode::Transactions),
                synced_account("acc-hold", "old-hold", TrackingMode::Holdings),
            ],
            ..MockSyncService::default()
        });

        let link_res = orchestrator(service.clone())
            .resolve_relink(
                &client,
                Vec::new(),
                &broker_accounts,
                &super::super::relink::ResolveBrokerRelinkRequest {
                    provider_account_id: "new-tx".to_string(),
                    action: super::super::relink::BrokerRelinkAction::LinkExisting,
                    target_account_id: Some("acc-tx".to_string()),
                    reactivate_if_archived: false,
                    replace_existing_binding: false,
                    start_date: None,
                    sync_after_resolve: true,
                },
            )
            .await
            .unwrap();
        assert_eq!(link_res.local_account_id.as_deref(), Some("acc-tx"));
        assert!(link_res.reconciliation.unwrap().warning.is_some());
        assert!(service.calls.lock().unwrap().activity_successes.is_empty());
        assert_eq!(service.calls.lock().unwrap().activity_needs_review.len(), 1);

        // 2. LinkExisting in Holdings mode -> refreshes holdings without fetching activities.
        let hold_res = orchestrator(service.clone())
            .resolve_relink(
                &client,
                Vec::new(),
                &broker_accounts,
                &super::super::relink::ResolveBrokerRelinkRequest {
                    provider_account_id: "new-hold".to_string(),
                    action: super::super::relink::BrokerRelinkAction::LinkExisting,
                    target_account_id: Some("acc-hold".to_string()),
                    reactivate_if_archived: false,
                    replace_existing_binding: false,
                    start_date: None,
                    sync_after_resolve: true,
                },
            )
            .await
            .unwrap();
        assert_eq!(hold_res.local_account_id.as_deref(), Some("acc-hold"));
        assert_eq!(client.holdings_calls.lock().unwrap().len(), 1);
        assert_eq!(service.calls.lock().unwrap().save_holdings_calls, 1);

        // 3. CreateNew -> explicit create without relink block.
        let create_res = orchestrator(service.clone())
            .resolve_relink(
                &client,
                Vec::new(),
                &broker_accounts,
                &super::super::relink::ResolveBrokerRelinkRequest {
                    provider_account_id: "new-tx".to_string(),
                    action: super::super::relink::BrokerRelinkAction::CreateNew,
                    target_account_id: None,
                    reactivate_if_archived: false,
                    replace_existing_binding: false,
                    start_date: None,
                    sync_after_resolve: false,
                },
            )
            .await
            .unwrap();
        assert_eq!(
            create_res.local_account_id.as_deref(),
            Some("created-local")
        );
        assert_eq!(
            service.calls.lock().unwrap().explicit_creates,
            vec!["new-tx"]
        );

        // 4. Skip -> calls disable_account_sync with authorization_id.
        let skip_res = orchestrator(service.clone())
            .resolve_relink(
                &client,
                Vec::new(),
                &broker_accounts,
                &super::super::relink::ResolveBrokerRelinkRequest {
                    provider_account_id: "new-tx".to_string(),
                    action: super::super::relink::BrokerRelinkAction::Skip,
                    target_account_id: None,
                    reactivate_if_archived: false,
                    replace_existing_binding: false,
                    start_date: None,
                    sync_after_resolve: false,
                },
            )
            .await
            .unwrap();
        assert_eq!(skip_res.local_account_id, None);
        assert_eq!(
            *client.disabled_accounts.lock().unwrap(),
            vec![("new-tx".to_string(), "auth-1".to_string())]
        );

        // 5. LinkExisting onto a target still actively bound to another live broker account
        // MUST fail with a Validation error when replace_existing_binding is false.
        let live_broker_accounts = vec![
            BrokerAccount {
                id: Some("old-tx".to_string()),
                sync_enabled: true,
                ..BrokerAccount::default()
            },
            BrokerAccount {
                id: Some("new-tx".to_string()),
                sync_enabled: true,
                ..BrokerAccount::default()
            },
        ];
        let blocked = orchestrator(service)
            .resolve_relink(
                &client,
                Vec::new(),
                &live_broker_accounts,
                &super::super::relink::ResolveBrokerRelinkRequest {
                    provider_account_id: "new-tx".to_string(),
                    action: super::super::relink::BrokerRelinkAction::LinkExisting,
                    target_account_id: Some("acc-tx".to_string()),
                    reactivate_if_archived: false,
                    replace_existing_binding: false,
                    start_date: None,
                    sync_after_resolve: false,
                },
            )
            .await;
        assert!(matches!(
            blocked,
            Err(wealthfolio_core::Error::Validation(_))
        ));
    }

    #[tokio::test]
    async fn resolve_relink_refuses_start_date_when_provider_not_ready_without_rebinding() {
        let not_ready_broker = BrokerAccount {
            id: Some("new-not-ready".to_string()),
            brokerage_authorization: Some("auth-1".to_string()),
            sync_enabled: true,
            sync_status: Some(BrokerAccountSyncStatus {
                transactions: Some(BrokerSyncStatusDetail {
                    initial_sync_completed: Some(false),
                    last_successful_sync: None,
                    first_transaction_date: None,
                }),
                holdings: None,
            }),
            ..BrokerAccount::default()
        };
        let broker_accounts = vec![not_ready_broker];
        let client = MockBrokerApiClient::default();
        let service = Arc::new(MockSyncService {
            accounts: vec![synced_account(
                "acc-tx",
                "old-tx",
                TrackingMode::Transactions,
            )],
            ..MockSyncService::default()
        });

        let rejected = orchestrator(service.clone())
            .resolve_relink(
                &client,
                Vec::new(),
                &broker_accounts,
                &super::super::relink::ResolveBrokerRelinkRequest {
                    provider_account_id: "new-not-ready".to_string(),
                    action: super::super::relink::BrokerRelinkAction::LinkExisting,
                    target_account_id: Some("acc-tx".to_string()),
                    reactivate_if_archived: false,
                    replace_existing_binding: false,
                    start_date: Some("2025-01-01".to_string()),
                    sync_after_resolve: true,
                },
            )
            .await;
        assert!(matches!(
            rejected,
            Err(wealthfolio_core::Error::Validation(
                wealthfolio_core::errors::ValidationError::BrokerRelinkStartDateNotReady
            ))
        ));
        assert!(service.calls.lock().unwrap().rebound_targets.is_empty());

        // Without a start date, linking defers reconciliation cleanly while connecting the account
        // with no raw English warning string (the UI renders its localized sync-pending text).
        let deferred = orchestrator(service.clone())
            .resolve_relink(
                &client,
                Vec::new(),
                &broker_accounts,
                &super::super::relink::ResolveBrokerRelinkRequest {
                    provider_account_id: "new-not-ready".to_string(),
                    action: super::super::relink::BrokerRelinkAction::LinkExisting,
                    target_account_id: Some("acc-tx".to_string()),
                    reactivate_if_archived: false,
                    replace_existing_binding: false,
                    start_date: None,
                    sync_after_resolve: true,
                },
            )
            .await
            .unwrap();
        assert_eq!(deferred.local_account_id.as_deref(), Some("acc-tx"));
        let summary = deferred.reconciliation.unwrap();
        assert!(!summary.provider_ready);
        assert!(summary.warning.is_none());
        assert_eq!(service.calls.lock().unwrap().rebound_targets.len(), 1);
    }
}
