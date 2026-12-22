//! Event queue worker that processes domain events with debouncing.
//!
//! Receives events via an mpsc channel, debounces them within a 500ms window,
//! and then processes the batch to trigger platform-specific actions.

use std::sync::Arc;
use std::time::{Duration, Instant};

use log::{info, warn};
use tauri::AppHandle;
use tokio::sync::mpsc;
use wealthfolio_core::events::{DeviceSyncPullSummary, DomainEvent};
use wealthfolio_core::health::HealthServiceTrait;

#[cfg(feature = "connect-sync")]
use super::planner::plan_broker_sync;
use super::planner::{
    plan_asset_classification_change, plan_asset_enrichment, plan_categorization_job,
    plan_portfolio_job,
};
#[cfg(feature = "connect-sync")]
use crate::commands::brokers_sync::perform_broker_sync;
use crate::context::ServiceContext;
use crate::events::{
    PortfolioRequestPayload, ASSET_CLASSIFICATIONS_CHANGED, ASSET_ENRICHMENT_COMPLETE,
    ASSET_ENRICHMENT_PROGRESS, ASSET_ENRICHMENT_START, DEVICE_SYNC_PULL_COMPLETE,
    PORTFOLIO_UPDATE_ERROR,
};

/// Debounce window duration in milliseconds.
const DEBOUNCE_MS: u64 = 1000;
/// A batch is processed at most this long after its first event, however
/// many events keep arriving.
const MAX_BATCH_WAIT_MS: u64 = 5000;

/// Runs the event queue worker that processes domain events with debouncing.
///
/// This function:
/// 1. Receives events from the mpsc channel
/// 2. Collects events until a 500ms debounce window expires
/// 3. Processes the batch of events by calling planner functions
/// 4. Triggers appropriate actions (portfolio recalc, enrichment, broker sync)
///
/// Uses an `is_processing` guard to prevent new batches from being processed
/// while a previous batch (e.g., broker sync or portfolio recalc) is still running.
pub async fn event_queue_worker(
    mut receiver: mpsc::UnboundedReceiver<DomainEvent>,
    app_handle: AppHandle,
    context: Arc<ServiceContext>,
) {
    let debounce_duration = Duration::from_millis(DEBOUNCE_MS);
    let max_batch_wait = Duration::from_millis(MAX_BATCH_WAIT_MS);
    let mut event_buffer: Vec<DomainEvent> = Vec::new();
    let mut batch_started: Option<Instant> = None;
    let mut in_flight: Option<tauri::async_runtime::JoinHandle<()>> = None;
    let mut channel_closed = false;

    loop {
        // While a previous batch is still processing, keep polling `receiver.recv()`
        // so immediate UI events (like `DeviceSyncPullComplete`) are never
        // blocked behind a slow portfolio or quote sync job.
        if let Some(handle) = in_flight.as_mut() {
            if channel_closed {
                if let Some(handle) = in_flight.take() {
                    let _ = handle.await;
                }
            } else {
                tokio::select! {
                    maybe = receiver.recv() => {
                        match maybe {
                            Some(event) => {
                                if matches!(event, DomainEvent::DeviceSyncPullComplete { .. }) {
                                    // Notify the UI immediately (0ms wait) when a sync pull or
                                    // restore commits rows, even while a portfolio/quote job runs.
                                    let _ = crate::events::emit_for_profile(
                                        &app_handle,
                                        &context,
                                        DEVICE_SYNC_PULL_COMPLETE,
                                        serde_json::json!({}),
                                    );
                                }
                                event_buffer.push(event);
                                batch_started.get_or_insert_with(Instant::now);
                            }
                            None => {
                                channel_closed = true;
                            }
                        }
                        continue;
                    }
                    _ = handle => {
                        in_flight = None;
                    }
                }
            }
        }

        // If buffer is empty, wait indefinitely for the first event.
        if !channel_closed {
            let maybe_event = if event_buffer.is_empty() {
                receiver.recv().await
            } else {
                let wait = batch_started
                    .map(|started| max_batch_wait.saturating_sub(started.elapsed()))
                    .unwrap_or(debounce_duration)
                    .min(debounce_duration);
                if wait.is_zero() {
                    None
                } else {
                    tokio::select! {
                        event = receiver.recv() => {
                            if event.is_none() {
                                channel_closed = true;
                            }
                            event
                        }
                        _ = tokio::time::sleep(wait) => None,
                    }
                }
            };

            match maybe_event {
                Some(event) => {
                    if matches!(event, DomainEvent::DeviceSyncPullComplete { .. }) {
                        // Notify the UI immediately (0ms wait) when a sync pull or restore
                        // commits rows.
                        let _ = crate::events::emit_for_profile(
                            &app_handle,
                            &context,
                            DEVICE_SYNC_PULL_COMPLETE,
                            serde_json::json!({}),
                        );
                    }
                    event_buffer.push(event);
                    let started = *batch_started.get_or_insert_with(Instant::now);
                    if started.elapsed() < max_batch_wait {
                        continue;
                    }
                }
                None if event_buffer.is_empty() => {
                    info!("Domain event queue worker shutting down");
                    break;
                }
                None => {}
            }
        } else if event_buffer.is_empty() {
            info!("Domain event queue worker shutting down");
            break;
        }

        // Debounce expired, the batch is overdue, or the channel closed with
        // buffered events: spawn the batch while continuing to accept incoming events.
        let events = std::mem::take(&mut event_buffer);
        batch_started = None;
        let app_handle_clone = app_handle.clone();
        let context_clone = Arc::clone(&context);
        in_flight = Some(tauri::async_runtime::spawn(async move {
            process_event_batch(&events, &app_handle_clone, &context_clone).await;
        }));
    }
}

/// Processes a batch of domain events by planning and triggering actions.
///
/// Enrichment runs FIRST (awaited) so that bond metadata, instrument type, etc.
/// are available before the portfolio job tries to sync quotes and calculate
/// snapshots. This matches the server queue_worker ordering.
async fn process_event_batch(
    events: &[DomainEvent],
    app_handle: &AppHandle,
    context: &Arc<ServiceContext>,
) {
    if events.is_empty() {
        return;
    }

    info!("Processing batch of {} domain events", events.len());

    if let Some(plan) = plan_asset_classification_change(events) {
        let _ = crate::events::emit_for_profile(
            app_handle,
            context,
            ASSET_CLASSIFICATIONS_CHANGED,
            serde_json::json!({
                "assetIds": plan.asset_ids,
                "taxonomyIds": plan.taxonomy_ids,
            }),
        );
    }

    // 1. Plan and run asset enrichment FIRST so that bond metadata (coupon rate,
    //    maturity date, etc.) is available before the portfolio job tries to
    //    sync quotes and calculate snapshots.
    let enrichment_asset_ids = plan_asset_enrichment(events);
    if !enrichment_asset_ids.is_empty() {
        info!(
            "Triggering asset enrichment for {} asset(s)",
            enrichment_asset_ids.len()
        );

        let total = enrichment_asset_ids.len();
        let _ = crate::events::emit_for_profile(
            app_handle,
            context,
            ASSET_ENRICHMENT_START,
            serde_json::json!({ "total": total }),
        );

        let asset_service = context.asset_service();
        let mut total_enriched: usize = 0;
        let mut total_skipped: usize = 0;
        let mut total_failed: usize = 0;

        let chunk_size = 5;

        for chunk in enrichment_asset_ids.chunks(chunk_size) {
            match tokio::time::timeout(
                Duration::from_secs(30),
                asset_service.enrich_assets(chunk.to_vec()),
            )
            .await
            {
                Ok(Ok((enriched, skipped, failed))) => {
                    total_enriched += enriched;
                    total_skipped += skipped;
                    total_failed += failed;
                }
                Ok(Err(e)) => {
                    warn!("Asset enrichment chunk failed: {}", e);
                    total_failed += chunk.len();
                }
                Err(_) => {
                    warn!(
                        "Asset enrichment chunk timed out ({} asset(s))",
                        chunk.len()
                    );
                    total_failed += chunk.len();
                }
            }

            let completed = total_enriched + total_skipped + total_failed;
            let _ = crate::events::emit_for_profile(
                app_handle,
                context,
                ASSET_ENRICHMENT_PROGRESS,
                serde_json::json!({
                    "completed": completed,
                    "total": total,
                }),
            );
        }

        let _ = crate::events::emit_for_profile(
            app_handle,
            context,
            ASSET_ENRICHMENT_COMPLETE,
            serde_json::json!({
                "enriched": total_enriched,
                "skipped": total_skipped,
                "failed": total_failed,
            }),
        );
    }

    // 2. Plan and run portfolio job directly (not via event emission)
    // This ensures the is_processing guard properly tracks completion
    let planned_portfolio_job = plan_portfolio_job(events);
    let ran_portfolio_job = planned_portfolio_job.is_some();
    if let Some(payload) = planned_portfolio_job {
        let prices_changed = events.iter().any(|event| {
            matches!(
                event,
                DomainEvent::PriceHistoryChanged
                    | DomainEvent::DeviceSyncPullComplete {
                        summary: DeviceSyncPullSummary {
                            quotes_changed: true,
                            ..
                        }
                    }
            )
        });
        if prices_changed {
            context.health_service().clear_cache().await;
            // Saved prices changed: reload the in-memory FX converter so every
            // later read sees the new rates, as the job's facts will.
            if let Err(error) = context.fx_service().initialize() {
                let _ = crate::events::emit_for_profile(
                    app_handle,
                    context,
                    PORTFOLIO_UPDATE_ERROR,
                    error.to_string(),
                );
                return;
            }
        }
        run_portfolio_job(app_handle, context, payload).await;
    }

    // 2a. If synced goal rows changed without needing a portfolio recalculation,
    //     still refresh cached goal summaries so goal views stay accurate.
    let synced_goals_changed = events.iter().any(|event| {
        matches!(
            event,
            DomainEvent::DeviceSyncPullComplete {
                summary: DeviceSyncPullSummary {
                    goals_changed: true,
                    ..
                }
            }
        )
    });
    if synced_goals_changed && !ran_portfolio_job {
        match context.goal_service().refresh_all_goal_summaries().await {
            Ok(goals) => crate::portfolio_jobs::emit_goal_summaries_updated(
                app_handle, context, &goals, false,
            ),
            Err(error) => warn!(
                "Failed to refresh goal summaries after device sync pull: {}",
                error
            ),
        }
    }

    // 3. Auto-categorize newly-changed activities on opted-in spending accounts.
    // Fire-and-forget — the activity command has already returned to the user;
    // the dashboard will pick up new assignments on its next React Query refetch.
    spawn_auto_categorize_for_batch(events, context).await;

    #[cfg(feature = "connect-sync")]
    {
        // 3. Plan and trigger broker sync for eligible tracking mode changes
        let sync_account_ids = plan_broker_sync(events);
        if !sync_account_ids.is_empty() {
            info!(
                "Triggering broker sync for {} accounts (tracking mode changed)",
                sync_account_ids.len()
            );

            // Spawn broker sync as a background task
            let context_clone = context.clone();
            let app_handle_clone = app_handle.clone();

            tokio::spawn(async move {
                match perform_broker_sync(&context_clone, Some(&app_handle_clone)).await {
                    Ok(result) => {
                        info!(
                            "Broker sync completed after tracking mode change: success={}, message={}",
                            result.success, result.message
                        );
                    }
                    Err(e) if wealthfolio_connect::is_subscription_denial(&e) => {
                        log::debug!("Broker sync skipped after tracking mode change: {}", e);
                    }
                    Err(e) => {
                        warn!("Broker sync failed after tracking mode change: {}", e);
                    }
                }
            });
        }
    }
}

/// Plans and spawns auto-categorization for this batch's spending-account
/// activity changes. Loads `SpendingSettings` once per batch; no-op when
/// spending tracking is disabled or no opted-in account was touched.
///
/// Fire-and-forget by design — categorization writes are idempotent and
/// the user has already been told the activity was created/updated.
async fn spawn_auto_categorize_for_batch(events: &[DomainEvent], context: &Arc<ServiceContext>) {
    let settings = match context.spending_settings_service().get().await {
        Ok(s) => s,
        Err(e) => {
            warn!(
                "Skipping auto-categorization: failed to load spending settings: {}",
                e
            );
            return;
        }
    };
    if !settings.enabled || settings.account_ids.is_empty() {
        return;
    }
    let opted_in: std::collections::HashSet<String> =
        settings.account_ids.iter().cloned().collect();
    let account_ids = plan_categorization_job(events, &opted_in);
    if account_ids.is_empty() {
        return;
    }
    info!(
        "Triggering auto-categorization for {} account(s)",
        account_ids.len()
    );
    let context = Arc::clone(context);
    tokio::spawn(async move {
        match context
            .categorization_rules_service()
            .rerun_all(&account_ids, /* only_uncategorized */ true)
            .await
        {
            Ok(count) if count > 0 => {
                info!("Auto-categorization wrote {} assignment(s)", count);
            }
            Ok(_) => {}
            Err(e) => warn!("Auto-categorization failed: {}", e),
        }
    });
}

/// Runs a portfolio job through the coordinator.
async fn run_portfolio_job(
    app_handle: &AppHandle,
    context: &Arc<ServiceContext>,
    payload: PortfolioRequestPayload,
) {
    crate::portfolio_jobs::run_portfolio_request(app_handle, context, payload).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_debounce_constant() {
        // Ensure debounce is set to 1000ms (1 second)
        assert_eq!(DEBOUNCE_MS, 1000);
    }
}
