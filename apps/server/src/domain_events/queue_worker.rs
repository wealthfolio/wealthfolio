//! Event queue worker for processing domain events.
//!
//! Receives events from an mpsc channel, debounces them with a 500ms window,
//! then processes the batch to trigger portfolio recalculation, asset enrichment,
//! and broker sync.

use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc;
use wealthfolio_connect::{acquire_broker_sync_guard, BrokerSyncServiceTrait, TokenLifecycleState};
use wealthfolio_core::{
    assets::AssetServiceTrait,
    events::{DeviceSyncPullSummary, DomainEvent},
    goals::GoalServiceTrait,
    secrets::SecretStore,
};

use super::planner::{
    plan_asset_classification_change, plan_asset_enrichment, plan_broker_sync,
    plan_categorization_job, plan_portfolio_job,
};
use crate::api::connect::ConnectTokenSource;
use crate::events::EventBus;

/// Debounce window for collecting events before processing.
const DEBOUNCE_DURATION: Duration = Duration::from_millis(1000);
/// A batch is processed at most this long after its first event.
const MAX_BATCH_WAIT: Duration = Duration::from_millis(5000);

/// Dependencies needed by the queue worker for processing events.
pub struct QueueWorkerDeps {
    pub settings_service: Arc<dyn wealthfolio_core::settings::SettingsServiceTrait>,
    pub asset_service: Arc<dyn AssetServiceTrait + Send + Sync>,
    pub connect_sync_service: Arc<dyn BrokerSyncServiceTrait + Send + Sync>,
    pub event_bus: EventBus,
    pub broker_sync_running: Arc<AtomicBool>,
    pub health_service: Arc<dyn wealthfolio_core::health::HealthServiceTrait + Send + Sync>,
    // We need a way to enqueue portfolio jobs. Since AppState is not easily cloneable,
    // we pass what we need for enqueue_portfolio_job (which spawns its own async task).
    // The shared.rs enqueue_portfolio_job needs Arc<AppState>, so we'll need to pass
    // a callback or restructure slightly. For now, we'll store what we need.
    pub portfolio_coordinator: Arc<wealthfolio_core::portfolio::coordinator::PortfolioCoordinator>,
    pub goal_service: Arc<dyn GoalServiceTrait + Send + Sync>,
    pub fx_service: Arc<dyn wealthfolio_core::fx::FxServiceTrait + Send + Sync>,
    /// Secret store for accessing credentials (e.g., refresh tokens for broker sync)
    pub secret_store: Arc<dyn SecretStore>,
    /// Shared token lifecycle state; must be the same instance used by API handlers.
    pub token_lifecycle: Arc<TokenLifecycleState>,
    pub profile_binding:
        Arc<std::sync::OnceLock<(Arc<wealthfolio_core::profiles::ProfileRegistry>, uuid::Uuid)>>,
    /// Spending settings — used to filter ActivitiesChanged events to opted-in accounts.
    pub spending_settings_service: Arc<wealthfolio_spending::settings::SpendingSettingsService>,
    /// Categorization rules service — auto-runs rules against newly-changed activities.
    pub categorization_rules_service:
        Arc<wealthfolio_spending::categorization_rules::CategorizationRulesService>,
}

/// Runs the event queue worker.
///
/// Receives events from the channel, debounces with a 500ms window,
/// and processes batches to trigger appropriate actions.
///
/// Uses an `is_processing` guard to prevent new batches from being processed
/// while a previous batch (e.g., broker sync or portfolio recalc) is still running.
pub async fn event_queue_worker(
    mut rx: mpsc::UnboundedReceiver<DomainEvent>,
    deps: Arc<QueueWorkerDeps>,
) {
    tracing::info!("Domain event queue worker started");

    let mut pending_events: Vec<DomainEvent> = Vec::new();
    let mut batch_started: Option<std::time::Instant> = None;
    let mut in_flight: Option<tokio::task::JoinHandle<()>> = None;
    let mut channel_closed = false;

    loop {
        // When a previous batch is still processing, keep polling `rx.recv()`
        // so immediate UI events (like `DeviceSyncPullComplete`) are never
        // blocked behind a slow portfolio or quote sync job.
        if let Some(handle) = in_flight.as_mut() {
            if channel_closed {
                if let Some(handle) = in_flight.take() {
                    let _ = handle.await;
                }
            } else {
                tokio::select! {
                    maybe = rx.recv() => {
                        match maybe {
                            Some(event) => {
                                if matches!(event, DomainEvent::DeviceSyncPullComplete { .. }) {
                                    // Notify the UI immediately (0ms wait) when a sync pull or
                                    // restore commits rows, even while a portfolio/quote job runs.
                                    deps.event_bus.publish(crate::events::ServerEvent::new(
                                        crate::events::DEVICE_SYNC_PULL_COMPLETE,
                                    ));
                                }
                                pending_events.push(event);
                                batch_started.get_or_insert_with(std::time::Instant::now);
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

        // Wait for the first event, then debounce; a sustained event stream
        // never postpones the batch beyond MAX_BATCH_WAIT (architecture §3.3).
        if !channel_closed {
            let maybe_event = if pending_events.is_empty() {
                rx.recv().await
            } else {
                let wait = batch_started
                    .map(|started| MAX_BATCH_WAIT.saturating_sub(started.elapsed()))
                    .unwrap_or(DEBOUNCE_DURATION)
                    .min(DEBOUNCE_DURATION);
                if wait.is_zero() {
                    None
                } else {
                    tokio::select! {
                        event = rx.recv() => {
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
                        deps.event_bus.publish(crate::events::ServerEvent::new(
                            crate::events::DEVICE_SYNC_PULL_COMPLETE,
                        ));
                    }
                    pending_events.push(event);
                    let started = *batch_started.get_or_insert_with(std::time::Instant::now);
                    if started.elapsed() < MAX_BATCH_WAIT {
                        continue;
                    }
                }
                None if pending_events.is_empty() => {
                    tracing::info!("Domain event queue worker shutting down");
                    return;
                }
                None => {}
            }
        } else if pending_events.is_empty() {
            tracing::info!("Domain event queue worker shutting down");
            return;
        }

        let batch = std::mem::take(&mut pending_events);
        batch_started = None;
        let deps_clone = deps.clone();
        in_flight = Some(tokio::spawn(async move {
            process_event_batch(&batch, deps_clone).await;
        }));
    }
}

/// Processes a batch of domain events.
async fn process_event_batch(events: &[DomainEvent], deps: Arc<QueueWorkerDeps>) {
    tracing::info!("Processing batch of {} domain event(s)", events.len());

    if let Some(plan) = plan_asset_classification_change(events) {
        deps.event_bus
            .publish(crate::events::ServerEvent::with_payload(
                crate::events::ASSET_CLASSIFICATIONS_CHANGED,
                serde_json::json!({
                    "assetIds": plan.asset_ids,
                    "taxonomyIds": plan.taxonomy_ids,
                }),
            ));
    }

    // 1. Plan and run asset enrichment FIRST so that bond metadata (coupon rate,
    //    maturity date, etc.) is available before the portfolio job tries to
    //    sync quotes and calculate snapshots.
    let enrichment_assets = plan_asset_enrichment(events);
    if !enrichment_assets.is_empty() {
        tracing::info!(
            "Triggering asset enrichment for {} asset(s)",
            enrichment_assets.len()
        );

        let total = enrichment_assets.len();
        deps.event_bus
            .publish(crate::events::ServerEvent::with_payload(
                crate::events::ASSET_ENRICHMENT_START,
                serde_json::json!({ "total": total }),
            ));

        let mut total_enriched: usize = 0;
        let mut total_skipped: usize = 0;
        let mut total_failed: usize = 0;

        let chunk_size = 5;

        for chunk in enrichment_assets.chunks(chunk_size) {
            match tokio::time::timeout(
                Duration::from_secs(30),
                deps.asset_service.enrich_assets(chunk.to_vec()),
            )
            .await
            {
                Ok(Ok((enriched, skipped, failed))) => {
                    total_enriched += enriched;
                    total_skipped += skipped;
                    total_failed += failed;
                }
                Ok(Err(e)) => {
                    tracing::warn!("Asset enrichment chunk failed: {}", e);
                    total_failed += chunk.len();
                }
                Err(_) => {
                    tracing::warn!(
                        "Asset enrichment chunk timed out ({} asset(s))",
                        chunk.len()
                    );
                    total_failed += chunk.len();
                }
            }

            let completed = total_enriched + total_skipped + total_failed;
            deps.event_bus
                .publish(crate::events::ServerEvent::with_payload(
                    crate::events::ASSET_ENRICHMENT_PROGRESS,
                    serde_json::json!({
                        "completed": completed,
                        "total": total,
                    }),
                ));
        }

        deps.event_bus
            .publish(crate::events::ServerEvent::with_payload(
                crate::events::ASSET_ENRICHMENT_COMPLETE,
                serde_json::json!({
                    "enriched": total_enriched,
                    "skipped": total_skipped,
                    "failed": total_failed,
                }),
            ));
    }

    // 2. Plan and trigger portfolio job
    let planned_portfolio_job = plan_portfolio_job(events);
    let ran_portfolio_job = planned_portfolio_job.is_some();
    if let Some(config) = planned_portfolio_job {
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
            deps.health_service.clear_cache().await;
            // Saved prices changed: reload the in-memory FX converter so every
            // later read sees the new rates, as the job's facts will.
            if let Err(error) = deps.fx_service.initialize() {
                deps.event_bus
                    .publish(crate::events::ServerEvent::with_payload(
                        crate::events::PORTFOLIO_UPDATE_ERROR,
                        serde_json::json!(error.to_string()),
                    ));
                return;
            }
        }
        tracing::info!(
            "Triggering portfolio job for accounts: {:?}, market_sync: {:?}",
            config.account_ids,
            config.market_sync_mode
        );

        // Run the portfolio job directly (not spawned) so that is_processing
        // guard properly tracks completion and prevents concurrent jobs
        run_portfolio_job(deps.clone(), config).await;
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
        match deps.goal_service.refresh_all_goal_summaries().await {
            Ok(goals) => {
                crate::api::goals::emit_goal_summaries_updated(&deps.event_bus, &goals, false)
            }
            Err(error) => tracing::warn!(
                "Failed to refresh goal summaries after device sync pull: {}",
                error
            ),
        }
    }

    // 2b. Auto-categorize newly-changed activities on opted-in spending accounts.
    spawn_auto_categorize_for_batch(events, deps.clone()).await;

    // 3. Plan and trigger broker sync
    let sync_accounts = plan_broker_sync(events);
    if !sync_accounts.is_empty() {
        tracing::info!(
            "Broker sync needed for {} account(s): {:?}",
            sync_accounts.len(),
            sync_accounts
        );

        // Spawn broker sync as a background task
        let connect_sync_service = deps.connect_sync_service.clone();
        let event_bus = deps.event_bus.clone();
        let token_source = ConnectTokenSource::new(
            deps.settings_service.clone(),
            deps.secret_store.clone(),
            deps.token_lifecycle.clone(),
            deps.profile_binding.clone(),
        );
        let broker_sync_running = deps.broker_sync_running.clone();

        tokio::spawn(async move {
            let Some(_guard) = acquire_broker_sync_guard(&broker_sync_running) else {
                tracing::info!(
                    "Broker sync skipped after tracking mode change: sync already running"
                );
                return;
            };

            match perform_broker_sync(connect_sync_service, event_bus, token_source).await {
                Ok(result) => {
                    tracing::info!(
                        "Broker sync completed after tracking mode change: success={}, message={}",
                        result.success,
                        result.message
                    );
                }
                Err(e) if wealthfolio_connect::is_subscription_denial(&e) => {
                    tracing::debug!("Broker sync skipped after tracking mode change: {}", e);
                }
                Err(e) => {
                    tracing::warn!("Broker sync failed after tracking mode change: {}", e);
                }
            }
        });
    }
}

/// Runs a portfolio job through the coordinator (not spawned, so the
/// `is_processing` guard tracks completion).
async fn run_portfolio_job(
    deps: Arc<QueueWorkerDeps>,
    config: crate::api::shared::PortfolioJobConfig,
) {
    let observer = crate::api::shared::ServerJobObserver::with_parts(
        deps.event_bus.clone(),
        deps.health_service.clone(),
        deps.goal_service.clone(),
    );
    if let Err(err) = deps
        .portfolio_coordinator
        .run_job_with_retry(
            config.into_request(),
            &observer,
            wealthfolio_core::portfolio::coordinator::RetryPolicy::default(),
        )
        .await
    {
        tracing::error!("Portfolio job failed: {}", err);
    }
}

/// Plans and spawns auto-categorization for this batch's spending-account
/// activity changes. Loads `SpendingSettings` once per batch; no-op when
/// spending tracking is disabled or no opted-in account was touched.
///
/// Fire-and-forget by design — categorization writes are idempotent and
/// the originating mutation has already returned to the API caller.
async fn spawn_auto_categorize_for_batch(events: &[DomainEvent], deps: Arc<QueueWorkerDeps>) {
    let settings = match deps.spending_settings_service.get().await {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!(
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
    tracing::info!(
        "Triggering auto-categorization for {} account(s)",
        account_ids.len()
    );
    let rules_service = deps.categorization_rules_service.clone();
    tokio::spawn(async move {
        match rules_service
            .rerun_all(&account_ids, /* only_uncategorized */ true)
            .await
        {
            Ok(count) if count > 0 => {
                tracing::info!("Auto-categorization wrote {} assignment(s)", count);
            }
            Ok(_) => {}
            Err(e) => tracing::warn!("Auto-categorization failed: {}", e),
        }
    });
}

// ─────────────────────────────────────────────────────────────────────────────
// Broker Sync
// ─────────────────────────────────────────────────────────────────────────────

/// Progress reporter that publishes events to the EventBus for SSE delivery.
struct EventBusProgressReporter {
    event_bus: EventBus,
}

impl EventBusProgressReporter {
    fn new(event_bus: EventBus) -> Self {
        Self { event_bus }
    }
}

impl wealthfolio_connect::SyncProgressReporter for EventBusProgressReporter {
    fn report_progress(&self, payload: wealthfolio_connect::SyncProgressPayload) {
        use crate::events::ServerEvent;
        self.event_bus.publish(ServerEvent::with_payload(
            "sync-progress",
            serde_json::to_value(&payload).unwrap_or_default(),
        ));
    }

    fn report_sync_start(&self) {
        use crate::events::{ServerEvent, BROKER_SYNC_START};
        self.event_bus.publish(ServerEvent::new(BROKER_SYNC_START));
    }

    fn report_sync_complete(&self, result: &wealthfolio_connect::SyncResult) {
        use crate::events::{ServerEvent, BROKER_SYNC_COMPLETE, BROKER_SYNC_ERROR};
        if result.success {
            self.event_bus.publish(ServerEvent::with_payload(
                BROKER_SYNC_COMPLETE,
                serde_json::to_value(result).unwrap_or_default(),
            ));
        } else {
            self.event_bus.publish(ServerEvent::with_payload(
                BROKER_SYNC_ERROR,
                result.error_event_payload(),
            ));
        }
    }
}

/// Core broker sync logic - syncs connections, accounts, and activities from cloud to local DB.
/// Uses the centralized SyncOrchestrator for full pagination support.
/// Asset enrichment is handled automatically via domain events (AssetsCreated).
async fn perform_broker_sync(
    connect_sync_service: Arc<dyn BrokerSyncServiceTrait + Send + Sync>,
    event_bus: EventBus,
    token_source: ConnectTokenSource,
) -> Result<wealthfolio_connect::SyncResult, String> {
    if !crate::features::connect_sync_enabled() {
        return Err("Connect sync feature is disabled in this build.".to_string());
    }

    // Use the v2-aware broker transport (signed POST for v2, legacy only while v1 coexistence applies).
    let transport = token_source
        .broker_transport(true)
        .await
        .map_err(|e| e.to_string())?;

    perform_broker_sync_with_client(connect_sync_service, event_bus, &transport).await
}

pub(crate) async fn perform_broker_sync_with_client(
    connect_sync_service: Arc<dyn BrokerSyncServiceTrait + Send + Sync>,
    event_bus: EventBus,
    client: &dyn wealthfolio_connect::BrokerApiClient,
) -> Result<wealthfolio_connect::SyncResult, String> {
    use wealthfolio_connect::{SyncConfig, SyncOrchestrator};

    // A denied automatic sync is a quiet skip before any progress events.
    let connections = client.list_connections().await.map_err(|e| e.to_string())?;

    // Create progress reporter and orchestrator
    let reporter = Arc::new(EventBusProgressReporter::new(event_bus));
    let orchestrator = SyncOrchestrator::new(
        connect_sync_service.clone(),
        reporter,
        SyncConfig::default(),
    );

    // Run the sync via the centralized orchestrator
    // Note: Asset enrichment is handled automatically via domain events (AssetsCreated)
    orchestrator
        .sync_all_with_connections(client, Some(connections))
        .await
}
