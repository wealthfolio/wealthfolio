//! Orchestrator flows for previewing and resolving broker account relinks.

use std::collections::HashSet;

use chrono::{NaiveDate, Utc};
use log::{error, info, warn};
use wealthfolio_core::accounts::{Account, TrackingMode};
use wealthfolio_core::errors::{Error, Result, ValidationError};

use super::super::models::{BrokerAccount, BrokerConnection};
use super::super::progress::SyncProgressReporter;
use super::super::relink::{
    BrokerAccountReconcileSummary, BrokerRelinkAction, BrokerRelinkPreview,
    PreviewBrokerRelinkRequest, ResolveBrokerRelinkRequest, ResolveBrokerRelinkResponse,
};
use super::super::sync_readiness::{
    resolve_activity_readiness, resolve_holdings_readiness, should_advance_activity_cursor,
    ProviderReadiness,
};
use super::super::traits::{BrokerAccountContext, BrokerApiClient, BrokerTrackingMode};
use super::{AccountSyncJob, HoldingsPhaseContext, SyncOrchestrator};
use crate::broker_ingest::{ImportRunMode, ImportRunStatus, ImportRunSummary};

impl<P: SyncProgressReporter> SyncOrchestrator<P> {
    /// Strictly read-only preview of reconciling a broker account into an existing
    /// permanent Wealthfolio account. Never mutates accounts, assets, activities, or cursors.
    pub async fn preview_relink(
        &self,
        api_client: &dyn BrokerApiClient,
        all_broker_accounts: &[BrokerAccount],
        request: &PreviewBrokerRelinkRequest,
    ) -> Result<BrokerRelinkPreview> {
        let provider_account_id = request.provider_account_id.trim();
        let target_account_id = request.target_account_id.trim();
        if provider_account_id.is_empty() || target_account_id.is_empty() {
            return Err(Error::Validation(ValidationError::InvalidInput(
                "providerAccountId and targetAccountId are required".to_string(),
            )));
        }

        let requested_start_date = parse_optional_start_date(request.start_date.as_deref())?;
        let broker_account = find_broker_account(all_broker_accounts, provider_account_id)?;
        let active_ids = collect_active_provider_ids(all_broker_accounts);
        let target_account = self.sync_service.get_account(target_account_id)?;

        if target_account.tracking_mode == TrackingMode::Holdings {
            let holdings_status = broker_account
                .sync_status
                .as_ref()
                .and_then(|s| s.holdings.as_ref());
            let (provider_ready, readiness_message) =
                match resolve_holdings_readiness(holdings_status) {
                    Ok(ProviderReadiness::Ready(_)) => (true, None),
                    Ok(ProviderReadiness::NotReady(reason)) => (false, Some(reason)),
                    Err(err) => (false, Some(err)),
                };
            return self.sync_service.preview_relink_activities(
                broker_account,
                target_account_id,
                &active_ids,
                &[],
                requested_start_date,
                provider_ready,
                readiness_message,
            );
        }

        let tx_status = broker_account
            .sync_status
            .as_ref()
            .and_then(|s| s.transactions.as_ref());
        let waterline = match resolve_activity_readiness(tx_status) {
            Ok(ProviderReadiness::Ready(date)) => date,
            Ok(ProviderReadiness::NotReady(reason)) => {
                return self.sync_service.preview_relink_activities(
                    broker_account,
                    target_account_id,
                    &active_ids,
                    &[],
                    requested_start_date,
                    false,
                    Some(reason),
                );
            }
            Err(err) => {
                return self.sync_service.preview_relink_activities(
                    broker_account,
                    target_account_id,
                    &active_ids,
                    &[],
                    requested_start_date,
                    false,
                    Some(err),
                );
            }
        };

        let today = Utc::now().date_naive();
        let end_date = waterline.min(today);
        let start_str =
            requested_start_date.map(|d| d.min(end_date).format("%Y-%m-%d").to_string());
        let end_str = end_date.format("%Y-%m-%d").to_string();
        let context = BrokerAccountContext {
            account_type: Some(target_account.account_type.clone()),
            raw_type: broker_account.raw_type.clone(),
            authorization_id: broker_account.brokerage_authorization.clone(),
        };

        let fetched = self
            .fetch_all_account_activities(
                api_client,
                &target_account.id,
                &target_account.name,
                provider_account_id,
                BrokerTrackingMode::Transactions,
                &context,
                start_str.as_deref(),
                Some(&end_str),
                false,
            )
            .await
            .map_err(Error::Unexpected)?;

        self.sync_service.preview_relink_activities(
            broker_account,
            target_account_id,
            &active_ids,
            &fetched.activities,
            requested_start_date,
            true,
            None,
        )
    }

    /// Resolves a pending broker account: link to an existing permanent Wealthfolio
    /// account (rebind + one-time reconciliation sync), create a separate account, or skip.
    pub async fn resolve_relink(
        &self,
        api_client: &dyn BrokerApiClient,
        connections: Vec<BrokerConnection>,
        all_broker_accounts: &[BrokerAccount],
        request: &ResolveBrokerRelinkRequest,
    ) -> Result<ResolveBrokerRelinkResponse> {
        let provider_account_id = request.provider_account_id.trim();
        if provider_account_id.is_empty() {
            return Err(Error::Validation(ValidationError::InvalidInput(
                "providerAccountId is required".to_string(),
            )));
        }

        let requested_start_date = parse_optional_start_date(request.start_date.as_deref())?;
        let broker_account = find_broker_account(all_broker_accounts, provider_account_id)?;
        let active_ids = collect_active_provider_ids(all_broker_accounts);

        match request.action {
            BrokerRelinkAction::Skip => {
                let auth_id = broker_account
                    .brokerage_authorization
                    .as_deref()
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .ok_or_else(|| {
                        Error::Validation(ValidationError::InvalidInput(
                            "Broker account is missing its brokerage authorization ID".to_string(),
                        ))
                    })?;
                api_client
                    .disable_account_sync(provider_account_id, auth_id)
                    .await?;
                Ok(ResolveBrokerRelinkResponse {
                    action: BrokerRelinkAction::Skip,
                    provider_account_id: provider_account_id.to_string(),
                    local_account_id: None,
                    reconciliation: None,
                })
            }
            BrokerRelinkAction::CreateNew => {
                if !connections.is_empty() {
                    if let Err(err) = self.sync_service.sync_connections(connections).await {
                        warn!(
                            "Failed to refresh platforms before creating broker account: {}",
                            err
                        );
                    }
                }
                let created = self
                    .sync_service
                    .create_broker_account_explicitly(broker_account)
                    .await?;
                let reconciliation = if request.sync_after_resolve {
                    self.run_single_account_reconciliation_sync(
                        api_client,
                        &created,
                        broker_account,
                        requested_start_date,
                    )
                    .await?
                } else {
                    None
                };
                Ok(ResolveBrokerRelinkResponse {
                    action: BrokerRelinkAction::CreateNew,
                    provider_account_id: provider_account_id.to_string(),
                    local_account_id: Some(created.id),
                    reconciliation,
                })
            }
            BrokerRelinkAction::LinkExisting => {
                let target_account_id = request
                    .target_account_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .ok_or_else(|| {
                        Error::Validation(ValidationError::InvalidInput(
                            "targetAccountId is required when linking to an existing account"
                                .to_string(),
                        ))
                    })?;
                if requested_start_date.is_some() && request.sync_after_resolve {
                    let target_account = self.sync_service.get_account(target_account_id)?;
                    if target_account.tracking_mode != TrackingMode::Holdings {
                        let tx_status = broker_account
                            .sync_status
                            .as_ref()
                            .and_then(|s| s.transactions.as_ref());
                        if !matches!(
                            resolve_activity_readiness(tx_status),
                            Ok(ProviderReadiness::Ready(_))
                        ) {
                            return Err(Error::Validation(ValidationError::InvalidInput(
                                "Broker data is still preparing for this account. Try connecting with a start date again shortly, or clear the start date to connect now."
                                    .to_string(),
                            )));
                        }
                    }
                }
                if !connections.is_empty() {
                    if let Err(err) = self.sync_service.sync_connections(connections).await {
                        warn!(
                            "Failed to refresh platforms before rebinding broker account: {}",
                            err
                        );
                    }
                }
                let rebound = self
                    .sync_service
                    .rebind_broker_account_to_existing(
                        target_account_id,
                        broker_account,
                        &active_ids,
                        request.reactivate_if_archived,
                        request.replace_existing_binding,
                    )
                    .await?;

                let reconciliation = if request.sync_after_resolve {
                    self.run_single_account_reconciliation_sync(
                        api_client,
                        &rebound,
                        broker_account,
                        requested_start_date,
                    )
                    .await?
                } else {
                    None
                };

                Ok(ResolveBrokerRelinkResponse {
                    action: BrokerRelinkAction::LinkExisting,
                    provider_account_id: provider_account_id.to_string(),
                    local_account_id: Some(rebound.id),
                    reconciliation,
                })
            }
        }
    }

    async fn run_single_account_reconciliation_sync(
        &self,
        api_client: &dyn BrokerApiClient,
        account: &Account,
        broker_account: &BrokerAccount,
        requested_start_date: Option<NaiveDate>,
    ) -> Result<Option<BrokerAccountReconcileSummary>> {
        let Some(job) = AccountSyncJob::from_account(account.clone()) else {
            return Ok(None);
        };

        if job.is_holdings_mode() {
            let holdings_status = broker_account
                .sync_status
                .as_ref()
                .and_then(|s| s.holdings.as_ref());
            let holdings_summary = self
                .sync_holdings_phase(
                    api_client,
                    &job,
                    holdings_status,
                    HoldingsPhaseContext::default(),
                )
                .await;
            let provider_ready =
                holdings_summary.accounts_warned == 0 && holdings_summary.accounts_failed == 0;
            let warning = if holdings_summary.accounts_failed > 0 {
                Some(
                    "Holdings refresh failed after relinking. Retry sync to refresh positions."
                        .to_string(),
                )
            } else if holdings_summary.accounts_warned > 0 {
                Some("Broker holdings are still preparing. They will refresh automatically on the next sync.".to_string())
            } else {
                None
            };
            return Ok(Some(BrokerAccountReconcileSummary {
                provider_ready,
                holdings_updated: holdings_summary.snapshots_upserted > 0
                    || holdings_summary.positions_upserted > 0,
                warning,
                ..Default::default()
            }));
        }

        let tx_status = broker_account
            .sync_status
            .as_ref()
            .and_then(|s| s.transactions.as_ref());
        let waterline = match resolve_activity_readiness(tx_status) {
            Ok(ProviderReadiness::Ready(date)) => date,
            Ok(ProviderReadiness::NotReady(reason)) => {
                let warning = format!("Activity reconciliation deferred: {}", reason);
                let _ = self
                    .sync_service
                    .finalize_activity_sync_needs_review(
                        job.account_id.clone(),
                        warning.clone(),
                        None,
                    )
                    .await;
                return Ok(Some(BrokerAccountReconcileSummary {
                    provider_ready: false,
                    warning: Some(warning),
                    ..Default::default()
                }));
            }
            Err(err) => {
                let _ = self
                    .sync_service
                    .finalize_activity_sync_failure(job.account_id.clone(), err.clone(), None)
                    .await;
                return Ok(Some(BrokerAccountReconcileSummary {
                    provider_ready: false,
                    warning: Some(err),
                    ..Default::default()
                }));
            }
        };

        self.sync_service
            .mark_activity_sync_attempt(job.account_id.clone())
            .await?;

        let import_run = match self
            .sync_service
            .create_import_run(&job.account_id, ImportRunMode::Repair)
            .await
        {
            Ok(run) => Some(run),
            Err(err) => {
                error!(
                    "Failed to create reconciliation import run for '{}': {}",
                    job.account_name, err
                );
                None
            }
        };
        let import_run_id = import_run.as_ref().map(|r| r.id.clone());

        let today = Utc::now().date_naive();
        let end_date = waterline.min(today);
        let start_str =
            requested_start_date.map(|d| d.min(end_date).format("%Y-%m-%d").to_string());
        let end_str = end_date.format("%Y-%m-%d").to_string();

        let fetched = match self
            .fetch_all_account_activities(
                api_client,
                &job.account_id,
                &job.account_name,
                &job.broker_account_id,
                BrokerTrackingMode::Transactions,
                &job.account_context,
                start_str.as_deref(),
                Some(&end_str),
                true,
            )
            .await
        {
            Ok(pages) => pages,
            Err(err) => {
                if let Some(ref run_id) = import_run_id {
                    let _ = self
                        .sync_service
                        .finalize_import_run(
                            run_id,
                            ImportRunSummary::default(),
                            ImportRunStatus::Failed,
                            Some(err.clone()),
                        )
                        .await;
                }
                let _ = self
                    .sync_service
                    .finalize_activity_sync_failure(
                        job.account_id.clone(),
                        err.clone(),
                        import_run_id,
                    )
                    .await;
                return Err(Error::Unexpected(err));
            }
        };

        let fetched_count = fetched.activities.len();
        let (upserted, assets_created, _new_asset_ids, needs_review, counts) = match self
            .sync_service
            .reconcile_and_upsert_account_activities(
                job.account_id.clone(),
                import_run_id.clone(),
                fetched.activities,
            )
            .await
        {
            Ok(res) => res,
            Err(err) => {
                let err_msg = format!("Failed to reconcile activities: {}", err);
                if let Some(ref run_id) = import_run_id {
                    let _ = self
                        .sync_service
                        .finalize_import_run(
                            run_id,
                            ImportRunSummary::default(),
                            ImportRunStatus::Failed,
                            Some(err_msg.clone()),
                        )
                        .await;
                }
                let _ = self
                    .sync_service
                    .finalize_activity_sync_failure(job.account_id.clone(), err_msg, import_run_id)
                    .await;
                return Err(err);
            }
        };

        let should_advance = should_advance_activity_cursor(
            fetched_count,
            false,
            fetched.inconsistent_empty_page,
            tx_status,
        );

        let mut warning = None;
        let mut run_status = if needs_review > 0 {
            ImportRunStatus::NeedsReview
        } else {
            ImportRunStatus::Applied
        };

        if should_advance {
            if let Err(err) = self
                .sync_service
                .finalize_activity_sync_success(
                    job.account_id.clone(),
                    end_str,
                    import_run_id.clone(),
                )
                .await
            {
                error!(
                    "Failed to advance activity sync cursor for '{}': {}",
                    job.account_name, err
                );
            }
        } else {
            let msg = if fetched.inconsistent_empty_page {
                "Activity sync returned an empty page while provider pagination reported more data"
            } else {
                "Initial activity sync returned no rows even though provider reports transactions may exist"
            }
            .to_string();
            let _ = self
                .sync_service
                .finalize_activity_sync_needs_review(
                    job.account_id.clone(),
                    msg.clone(),
                    import_run_id.clone(),
                )
                .await;
            warning = Some(msg);
            run_status = ImportRunStatus::NeedsReview;
        }

        if let Some(ref run_id) = import_run_id {
            let summary = ImportRunSummary {
                fetched: fetched_count as u32,
                inserted: upserted as u32,
                updated: counts.reassociated_existing as u32,
                skipped: counts
                    .matched_existing
                    .saturating_sub(counts.reassociated_existing) as u32,
                warnings: needs_review as u32,
                errors: 0,
                removed: 0,
                assets_created: assets_created as u32,
                description_keys: false,
            };
            let _ = self
                .sync_service
                .finalize_import_run(run_id, summary, run_status, warning.clone())
                .await;
        }

        info!(
            "Completed relink reconciliation for '{}': {} fetched, {} matched, {} new, {} ambiguous",
            job.account_name,
            fetched_count,
            counts.matched_existing,
            counts.new_activities,
            counts.ambiguous_duplicates
        );

        Ok(Some(BrokerAccountReconcileSummary {
            provider_ready: true,
            fetched: fetched_count,
            matched_existing: counts.matched_existing,
            new_inserted: counts.new_activities,
            ambiguous_staged: counts.ambiguous_duplicates,
            preserved_user_edits: counts.preserved_user_edits,
            holdings_updated: false,
            warning,
        }))
    }
}

fn find_broker_account<'a>(
    accounts: &'a [BrokerAccount],
    provider_account_id: &str,
) -> Result<&'a BrokerAccount> {
    accounts
        .iter()
        .find(|acc| acc.id.as_deref().map(str::trim) == Some(provider_account_id))
        .ok_or_else(|| {
            Error::Validation(ValidationError::InvalidInput(format!(
                "Broker account '{}' was not found in active brokerage connections",
                provider_account_id
            )))
        })
}

fn collect_active_provider_ids(accounts: &[BrokerAccount]) -> HashSet<String> {
    accounts
        .iter()
        .filter_map(|acc| {
            acc.id
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_string)
        })
        .collect()
}

fn parse_optional_start_date(raw: Option<&str>) -> Result<Option<NaiveDate>> {
    let Some(text) = raw.map(str::trim).filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    NaiveDate::parse_from_str(text, "%Y-%m-%d")
        .map(Some)
        .map_err(|_| {
            Error::Validation(ValidationError::InvalidInput(format!(
                "Invalid startDate '{}'; expected YYYY-MM-DD",
                text
            )))
        })
}
