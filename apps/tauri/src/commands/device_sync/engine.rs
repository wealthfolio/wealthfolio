//! Tauri adapter for device sync engine orchestration.

use std::sync::Arc;

use async_trait::async_trait;
use tauri::AppHandle;

use crate::context::ServiceContext;
use crate::database::DatabaseRuntime;
use wealthfolio_core::events::DomainEvent;
use wealthfolio_device_sync::engine::{
    CredentialStore, OutboxStore, ReplayEvent, ReplayStore, SyncIdentity, SyncTransport,
    TransportError,
};
use wealthfolio_device_sync::{
    ReconcileReadyStateResponse, SyncPullResponse, SyncPushRequest, SyncPushResponse, SyncState,
};
use wealthfolio_storage_sqlite::sync::SqliteSyncEngineDbPorts;

pub(super) fn transport_err_from_sync(
    e: wealthfolio_device_sync::DeviceSyncError,
) -> TransportError {
    TransportError {
        message: e.to_string(),
        retry_class: e.retry_class(),
        error_code: e.error_code().map(|s| s.to_string()),
        details: match &e {
            wealthfolio_device_sync::DeviceSyncError::Api { details, .. } => {
                details.as_deref().cloned()
            }
            _ => None,
        },
    }
}

pub(super) fn transport_err_permanent(message: String) -> TransportError {
    TransportError {
        message,
        retry_class: wealthfolio_device_sync::ApiRetryClass::Permanent,
        error_code: None,
        details: None,
    }
}

use super::{
    create_client, get_sync_identity_from_store, persist_device_config_from_identity,
    sync_identity_can_run_background, SyncCycleResult,
};

pub(super) struct TauriEnginePorts {
    pub(super) context: Arc<ServiceContext>,
    db: SqliteSyncEngineDbPorts,
    /// Present when these ports drive a restore operation.
    pub(super) restore_host: Option<RestoreHost>,
}

/// What a restore needs beyond the engine: events, backups and Connect admission.
pub(super) struct RestoreHost {
    pub(super) handle: AppHandle,
    pub(super) runtime: Arc<DatabaseRuntime>,
}

impl TauriEnginePorts {
    fn new(context: Arc<ServiceContext>) -> Self {
        let db = SqliteSyncEngineDbPorts::new(context.app_sync_repository());
        Self {
            context,
            db,
            restore_host: None,
        }
    }

    pub(super) fn for_restore(
        context: Arc<ServiceContext>,
        handle: AppHandle,
        runtime: Arc<DatabaseRuntime>,
    ) -> Self {
        Self {
            restore_host: Some(RestoreHost { handle, runtime }),
            ..Self::new(context)
        }
    }

    fn to_parent_identity(identity: &SyncIdentity) -> super::SyncIdentity {
        super::SyncIdentity {
            device_id: identity.device_id.clone(),
            root_key: identity.root_key.clone(),
            key_version: identity.key_version,
        }
    }
}

#[async_trait]
impl OutboxStore for TauriEnginePorts {
    async fn list_pending_outbox(
        &self,
        limit: i64,
    ) -> Result<Vec<wealthfolio_core::sync::SyncOutboxEvent>, String> {
        self.db.list_pending_outbox(limit).await
    }

    async fn mark_outbox_dead(
        &self,
        event_ids: Vec<String>,
        error_message: Option<String>,
        error_code: Option<String>,
    ) -> Result<(), String> {
        self.db
            .mark_outbox_dead(event_ids, error_message, error_code)
            .await
    }

    async fn mark_outbox_sent(&self, event_ids: Vec<String>) -> Result<(), String> {
        self.db.mark_outbox_sent(event_ids).await
    }

    async fn schedule_outbox_retry(
        &self,
        event_ids: Vec<String>,
        delay_seconds: i64,
        error_message: Option<String>,
        error_code: Option<String>,
    ) -> Result<(), String> {
        self.db
            .schedule_outbox_retry(event_ids, delay_seconds, error_message, error_code)
            .await
    }

    async fn mark_push_completed(&self) -> Result<(), String> {
        self.db.mark_push_completed().await
    }

    async fn has_pending_outbox(&self) -> Result<bool, String> {
        self.db.has_pending_outbox().await
    }

    async fn next_outbox_retry_at(&self) -> Result<Option<String>, String> {
        self.db.next_outbox_retry_at().await
    }

    async fn known_outbox_event_ids(
        &self,
        event_ids: Vec<String>,
    ) -> Result<std::collections::HashSet<String>, String> {
        self.db.known_outbox_event_ids(event_ids).await
    }
}

#[async_trait]
impl ReplayStore for TauriEnginePorts {
    async fn acquire_cycle_lock(&self) -> Result<i64, String> {
        self.db.acquire_cycle_lock().await
    }

    async fn verify_cycle_lock(&self, lock_version: i64) -> Result<bool, String> {
        self.db.verify_cycle_lock(lock_version).await
    }

    async fn get_cursor(&self) -> Result<i64, String> {
        self.db.get_cursor().await
    }

    async fn set_cursor(&self, cursor: i64) -> Result<(), String> {
        self.db.set_cursor(cursor).await
    }

    async fn get_portfolio_generation(&self) -> Result<Option<i32>, String> {
        self.db.get_portfolio_generation().await
    }

    async fn set_portfolio_generation(&self, generation: Option<i32>) -> Result<(), String> {
        self.db.set_portfolio_generation(generation).await
    }

    async fn apply_remote_events_lww_batch(
        &self,
        events: Vec<ReplayEvent>,
    ) -> Result<usize, String> {
        self.db.apply_remote_events_lww_batch(events).await
    }

    async fn apply_remote_event_lww(&self, event: ReplayEvent) -> Result<bool, String> {
        self.db.apply_remote_event_lww(event).await
    }

    async fn mark_pull_completed(&self) -> Result<(), String> {
        self.db.mark_pull_completed().await
    }

    async fn mark_cycle_outcome(
        &self,
        status: String,
        duration_ms: i64,
        next_retry_at: Option<String>,
    ) -> Result<(), String> {
        self.db
            .mark_cycle_outcome(status, duration_ms, next_retry_at)
            .await
    }

    async fn mark_engine_error(&self, message: String) -> Result<(), String> {
        self.db.mark_engine_error(message).await
    }

    async fn prune_sync_outbox(
        &self,
        sent_before: chrono::DateTime<chrono::Utc>,
        dead_before: chrono::DateTime<chrono::Utc>,
    ) -> Result<usize, String> {
        self.db.prune_sync_outbox(sent_before, dead_before).await
    }

    async fn prune_applied_events_up_to_seq(&self, seq: i64) -> Result<(), String> {
        self.db.prune_applied_events_up_to_seq(seq).await
    }

    async fn get_engine_status(&self) -> Result<wealthfolio_core::sync::SyncEngineStatus, String> {
        self.db.get_engine_status().await
    }

    async fn is_sync_paused(&self) -> Result<bool, String> {
        self.db.is_sync_paused().await
    }

    async fn is_portfolio_sync_enabled(&self) -> Result<bool, String> {
        self.db.is_portfolio_sync_enabled().await
    }

    async fn on_pull_complete(
        &self,
        pulled_count: usize,
        summary: wealthfolio_core::events::DeviceSyncPullSummary,
    ) -> Result<(), String> {
        if pulled_count > 0 {
            self.context
                .domain_event_sink
                .emit(DomainEvent::device_sync_pull_complete_with_summary(summary));
        }
        Ok(())
    }
}

#[async_trait]
impl SyncTransport for TauriEnginePorts {
    async fn get_events_cursor(
        &self,
        token: &str,
        device_id: &str,
    ) -> Result<wealthfolio_device_sync::SyncCursorResponse, TransportError> {
        create_client(&self.context)
            .map_err(transport_err_permanent)?
            .get_events_cursor(token, device_id)
            .await
            .map_err(transport_err_from_sync)
    }

    async fn push_events(
        &self,
        token: &str,
        device_id: &str,
        request: SyncPushRequest,
    ) -> Result<SyncPushResponse, TransportError> {
        create_client(&self.context)
            .map_err(transport_err_permanent)?
            .push_events(token, device_id, request)
            .await
            .map_err(transport_err_from_sync)
    }

    async fn push_events_with_stream(
        &self,
        token: &str,
        device_id: &str,
        request: SyncPushRequest,
        stream_ids: Option<(&str, &str)>,
        generation: Option<i32>,
    ) -> Result<SyncPushResponse, TransportError> {
        create_client(&self.context)
            .map_err(transport_err_permanent)?
            .push_events_direct_or_legacy(token, device_id, request, stream_ids, generation)
            .await
            .map_err(transport_err_from_sync)
    }

    async fn pull_events(
        &self,
        token: &str,
        device_id: &str,
        from_cursor: Option<i64>,
        limit: Option<i64>,
    ) -> Result<SyncPullResponse, TransportError> {
        self.pull_events_with_hint(token, device_id, from_cursor, limit, false)
            .await
    }

    async fn pull_events_with_hint(
        &self,
        token: &str,
        device_id: &str,
        from_cursor: Option<i64>,
        limit: Option<i64>,
        prefer_inline: bool,
    ) -> Result<SyncPullResponse, TransportError> {
        create_client(&self.context)
            .map_err(transport_err_permanent)?
            .pull_events_preferred(
                token,
                device_id,
                from_cursor,
                limit.map(|value| value as i32),
                prefer_inline,
            )
            .await
            .map_err(transport_err_from_sync)
    }

    async fn get_reconcile_ready_state(
        &self,
        token: &str,
        device_id: &str,
    ) -> Result<ReconcileReadyStateResponse, TransportError> {
        create_client(&self.context)
            .map_err(transport_err_permanent)?
            .get_reconcile_ready_state(token, device_id)
            .await
            .map_err(transport_err_from_sync)
    }

    async fn get_reconcile_ready_state_since(
        &self,
        token: &str,
        device_id: &str,
        since: Option<i64>,
    ) -> Result<ReconcileReadyStateResponse, TransportError> {
        create_client(&self.context)
            .map_err(transport_err_permanent)?
            .get_reconcile_ready_state_since(token, device_id, since)
            .await
            .map_err(transport_err_from_sync)
    }

    async fn get_reconcile_ready_state_with_generation(
        &self,
        token: &str,
        device_id: &str,
        since: Option<i64>,
        generation: Option<i32>,
    ) -> Result<ReconcileReadyStateResponse, TransportError> {
        create_client(&self.context)
            .map_err(transport_err_permanent)?
            .get_reconcile_ready_state_with_generation(token, device_id, since, generation)
            .await
            .map_err(transport_err_from_sync)
    }

    async fn ack_events(
        &self,
        token: &str,
        device_id: &str,
        applied_seq: i64,
        generation: Option<i32>,
    ) -> Result<(), TransportError> {
        create_client(&self.context)
            .map_err(transport_err_permanent)?
            .ack_events(
                token,
                device_id,
                wealthfolio_device_sync::SyncEventsAckRequest {
                    applied_seq,
                    generation,
                },
            )
            .await
            .map(|_| ())
            .map_err(transport_err_from_sync)
    }
}

#[async_trait]
impl CredentialStore for TauriEnginePorts {
    fn has_cloud_session(&self) -> Result<bool, String> {
        self.context.connect_service().is_session_configured()
    }

    fn get_sync_identity(&self) -> Option<SyncIdentity> {
        get_sync_identity_from_store(&self.context).map(|identity| SyncIdentity {
            device_id: identity.device_id,
            root_key: identity.root_key,
            key_version: identity.key_version,
        })
    }

    async fn get_access_token(&self) -> Result<String, String> {
        self.context
            .connect_service()
            .get_valid_access_token()
            .await
    }

    async fn get_sync_state(&self) -> Result<SyncState, String> {
        let token = self
            .context
            .connect_service()
            .get_valid_access_token()
            .await?;
        self.context
            .device_enroll_service()
            .get_sync_state(&token)
            .await
            .map(|value| value.state)
            .map_err(|err| err.message)
    }

    async fn get_sync_state_for_cycle(&self) -> Result<SyncState, String> {
        // 1-RTT idle check: when local E2EE credentials are complete, trust
        // reconcile-ready-state / event endpoints to validate device trust,
        // revocation, key epoch, and subscription in one round-trip instead of
        // calling GET /devices/{id} before every cycle.
        if let Some(identity) = get_sync_identity_from_store(&self.context) {
            if identity.device_id.is_some()
                && identity.root_key.is_some()
                && identity.key_version.unwrap_or(0) > 0
            {
                return Ok(SyncState::Ready);
            }
        }
        self.get_sync_state().await
    }

    async fn persist_device_config(&self, identity: &SyncIdentity, trust_state: &str) {
        let identity = Self::to_parent_identity(identity);
        persist_device_config_from_identity(self.context.as_ref(), &identity, trust_state).await;
    }

    fn realtime_api_base_url(&self) -> Option<String> {
        crate::services::cloud_api_base_url()
    }

    fn load_realtime_signing_key(
        &self,
    ) -> Result<Option<wealthfolio_device_sync::signing::DeviceSigningKeyPair>, String> {
        wealthfolio_device_sync::signing::load_device_signing_key(
            self.context.secret_store.as_ref(),
        )
    }
}

pub(super) async fn run_sync_cycle(
    context: Arc<ServiceContext>,
    post_bootstrap: bool,
) -> Result<SyncCycleResult, String> {
    if !context
        .app_sync_repository()
        .is_portfolio_sync_enabled()
        .unwrap_or(false)
    {
        let cursor = context.app_sync_repository().get_cursor().unwrap_or(0);
        return Ok(SyncCycleResult {
            status: "disabled".to_string(),
            lock_version: 0,
            pushed_count: 0,
            pulled_count: 0,
            cursor,
            needs_bootstrap: false,
            bootstrap_snapshot_id: None,
            bootstrap_snapshot_seq: None,
            dead_letter_count: 0,
        });
    }
    if !post_bootstrap {
        if let Some(device_id) =
            get_sync_identity_from_store(&context).and_then(|identity| identity.device_id)
        {
            if context
                .app_sync_repository()
                .needs_bootstrap(&device_id)
                .unwrap_or(true)
            {
                let cursor = context.app_sync_repository().get_cursor().unwrap_or(0);
                return Ok(SyncCycleResult {
                    status: "bootstrap_required".to_string(),
                    lock_version: 0,
                    pushed_count: 0,
                    pulled_count: 0,
                    cursor,
                    needs_bootstrap: true,
                    bootstrap_snapshot_id: None,
                    bootstrap_snapshot_seq: None,
                    dead_letter_count: 0,
                });
            }
        }
    }
    let runtime = context.device_sync_runtime();
    let ports = TauriEnginePorts::new(Arc::clone(&context));
    let result = runtime.run_cycle(&ports, post_bootstrap).await?;

    // Note: on_pull_complete is now called by the engine itself via ReplayStore trait

    Ok(SyncCycleResult {
        status: result.status,
        lock_version: result.lock_version,
        pushed_count: result.pushed_count,
        pulled_count: result.pulled_count,
        cursor: result.cursor,
        needs_bootstrap: result.needs_bootstrap,
        bootstrap_snapshot_id: result.bootstrap_snapshot_id,
        bootstrap_snapshot_seq: result.bootstrap_snapshot_seq,
        dead_letter_count: result.dead_letter_count,
    })
}

pub async fn ensure_background_engine_started(context: Arc<ServiceContext>) -> Result<(), String> {
    if start_background_engine_if_ready(Arc::clone(&context)).await? {
        let _ = context
            .device_enroll_service()
            .try_auto_bind_legacy_signing_key(&context.device_sync_runtime(), || async {
                context
                    .connect_service()
                    .get_valid_access_token()
                    .await
                    .map_err(|err| err.to_string())
            })
            .await;
        let _ = super::share_backup_access(&context).await;
    }
    Ok(())
}

/// Separate engine admission from optional key access so restore can share once
/// even when the engine was already running during bootstrap.
pub(super) async fn start_background_engine_if_ready(
    context: Arc<ServiceContext>,
) -> Result<bool, String> {
    let _guard = context.sync_lifecycle.lock().await;
    if !context.is_active() {
        return Err("PROFILE_LOCKED".into());
    }
    let has_session = context.connect_service().is_session_configured()?;
    if !has_session {
        return Ok(false);
    }
    let Some(identity) = get_sync_identity_from_store(&context) else {
        return Ok(false);
    };
    if !sync_identity_can_run_background(&identity) {
        return Ok(false);
    }
    if !context
        .app_sync_repository()
        .is_portfolio_sync_enabled()
        .unwrap_or(false)
    {
        return Ok(false);
    }
    if context
        .app_sync_repository()
        .is_sync_paused()
        .unwrap_or(false)
    {
        return Ok(false);
    }
    if let Some(device_id) = identity.device_id.as_deref() {
        if context
            .app_sync_repository()
            .needs_bootstrap(device_id)
            .unwrap_or(true)
        {
            return Ok(false);
        }
    }

    let runtime = context.device_sync_runtime();
    let starting = !runtime.is_background_running().await;
    let ports = Arc::new(TauriEnginePorts::new(context.clone()));
    runtime.ensure_background_started(ports).await;
    drop(_guard);
    Ok(starting)
}

pub async fn ensure_background_engine_stopped(context: Arc<ServiceContext>) -> Result<(), String> {
    let runtime = context.device_sync_runtime();
    runtime.ensure_background_stopped().await;
    Ok(())
}
