//! Domain events → portfolio jobs, and job progress → the Swift listener.
//!
//! Mirrors the desktop queue worker (`apps/tauri/src/domain_events`): events
//! are debounced into batches, new assets are enriched, then the portfolio job
//! the batch calls for runs through the coordinator. The planning rules are
//! the core's (`wealthfolio_core::events::plan_portfolio_job`).

use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use tokio::sync::mpsc;
use wealthfolio_core::assets::AssetServiceTrait;
use wealthfolio_core::events::{plan_asset_enrichment, plan_portfolio_job, DomainEvent};
use wealthfolio_core::fx::FxServiceTrait;
use wealthfolio_core::goals::{summary_refresh_error_kind, GoalServiceTrait};
use wealthfolio_core::portfolio::coordinator::{AccountFailure, JobObserver, RetryPolicy};
use wealthfolio_core::quotes::{MarketSyncMode, SyncResult};

use crate::context::CoreContext;

const DEBOUNCE: Duration = Duration::from_millis(500);
const MAX_BATCH_WAIT: Duration = Duration::from_secs(5);
const ENRICHMENT_CHUNK: usize = 5;
const ENRICHMENT_TIMEOUT: Duration = Duration::from_secs(30);

/// Progress the app shows (a sync indicator) and reacts to (reload data).
/// Carries codes and ids only: no amounts, names or provider messages.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum CoreEvent {
    MarketSyncStarted,
    MarketSyncCompleted {
        failed_asset_count: u32,
    },
    MarketSyncFailed,
    PortfolioUpdateStarted,
    PortfolioUpdateFailed {
        account_id: Option<String>,
        code: String,
    },
    /// Stored valuations changed: reload what is on screen.
    PortfolioUpdateCompleted,
}

/// Implemented in Swift. Called on a background thread.
#[uniffi::export(with_foreign)]
pub trait CoreEventListener: Send + Sync {
    fn on_event(&self, event: CoreEvent);
}

#[derive(Default)]
pub(crate) struct ListenerSlot(RwLock<Option<Arc<dyn CoreEventListener>>>);

impl ListenerSlot {
    pub(crate) fn set(&self, listener: Option<Arc<dyn CoreEventListener>>) {
        if let Ok(mut slot) = self.0.write() {
            *slot = listener;
        }
    }

    fn send(&self, event: CoreEvent) {
        let listener = self.0.read().ok().and_then(|slot| slot.clone());
        if let Some(listener) = listener {
            listener.on_event(event);
        }
    }
}

/// Reports job progress to Swift, and runs what desktop runs after a job
/// (`apps/tauri/src/portfolio_jobs.rs`). Health is not built here, so there
/// is no health cache to clear.
pub(crate) struct ListenerObserver {
    listener: Arc<ListenerSlot>,
    goal_service: Arc<dyn GoalServiceTrait>,
}

impl ListenerObserver {
    pub(crate) fn new(listener: Arc<ListenerSlot>, context: &CoreContext) -> Self {
        Self {
            listener,
            goal_service: context.goal_service.clone(),
        }
    }
}

#[async_trait::async_trait]
impl JobObserver for ListenerObserver {
    fn market_sync_started(&self) {
        self.listener.send(CoreEvent::MarketSyncStarted);
    }
    fn market_sync_completed(&self, result: &SyncResult) {
        self.listener.send(CoreEvent::MarketSyncCompleted {
            failed_asset_count: u32::try_from(result.failures.len()).unwrap_or(u32::MAX),
        });
    }
    fn market_sync_failed(&self, _message: &str) {
        self.listener.send(CoreEvent::MarketSyncFailed);
    }
    fn update_started(&self) {
        self.listener.send(CoreEvent::PortfolioUpdateStarted);
    }
    fn update_failed(&self, failure: &AccountFailure) {
        self.listener.send(CoreEvent::PortfolioUpdateFailed {
            account_id: (!failure.account_id.is_empty()).then(|| failure.account_id.clone()),
            code: failure.code.clone(),
        });
    }
    async fn update_completed(&self) {
        // Goal progress is stored, so it is refreshed before the app reloads.
        if let Err(error) = self.goal_service.refresh_all_goal_summaries().await {
            log::warn!(
                "Goal summary batch refresh failed ({})",
                summary_refresh_error_kind(&error)
            );
        }
        self.listener.send(CoreEvent::PortfolioUpdateCompleted);
    }
}

pub(crate) async fn run_event_worker(
    mut events: mpsc::UnboundedReceiver<DomainEvent>,
    context: Arc<CoreContext>,
    listener: Arc<ListenerSlot>,
    market_data: bool,
) {
    while let Some(first) = events.recv().await {
        let mut batch = vec![first];
        let started = Instant::now();
        loop {
            let remaining = MAX_BATCH_WAIT.saturating_sub(started.elapsed());
            if remaining.is_zero() {
                break;
            }
            match tokio::time::timeout(DEBOUNCE.min(remaining), events.recv()).await {
                Ok(Some(event)) => batch.push(event),
                Ok(None) | Err(_) => break,
            }
        }
        process_batch(&batch, &context, &listener, market_data).await;
    }
}

async fn process_batch(
    batch: &[DomainEvent],
    context: &CoreContext,
    listener: &Arc<ListenerSlot>,
    market_data: bool,
) {
    if market_data {
        for chunk in plan_asset_enrichment(batch).chunks(ENRICHMENT_CHUNK) {
            match tokio::time::timeout(
                ENRICHMENT_TIMEOUT,
                context.asset_service.enrich_assets(chunk.to_vec()),
            )
            .await
            {
                Ok(Ok(_)) => {}
                Ok(Err(_)) | Err(_) => {
                    log::warn!("Asset enrichment failed for {} asset(s)", chunk.len())
                }
            }
        }
    }

    let Some(mut request) = plan_portfolio_job(batch) else {
        return;
    };
    if !market_data {
        request.market_sync = MarketSyncMode::None;
    }
    if batch
        .iter()
        .any(|event| matches!(event, DomainEvent::PriceHistoryChanged))
    {
        // Saved prices changed: reload the in-memory FX rates first, as desktop does.
        if context.fx_service.initialize().is_err() {
            listener.send(CoreEvent::PortfolioUpdateFailed {
                account_id: None,
                code: "FX_RELOAD_FAILED".to_string(),
            });
            return;
        }
    }
    let observer = ListenerObserver::new(listener.clone(), context);
    if let Err(error) = context
        .portfolio_coordinator
        .run_job_with_retry(request, &observer, RetryPolicy::default())
        .await
    {
        log::error!("Portfolio job failed: {}", error);
    }
}
