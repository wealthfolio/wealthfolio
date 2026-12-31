use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use wealthfolio_core::secrets::SYNC_IDENTITY_KEY;
use wealthfolio_core::settings::SettingsServiceTrait;

use async_trait::async_trait;
use chrono::Utc;
use uuid::Uuid;

use crate::main_lib::AppState;
use wealthfolio_core::events::DomainEvent;
use wealthfolio_core::sync::{APP_SYNC_TABLES, SNAPSHOT_SCHEMA_VERSION};
use wealthfolio_device_sync::engine::{
    self, CredentialStore, OutboxStore, ReplaceLocalOutcome, ReplayEvent, ReplayStore, RestoreFile,
    RestoreOperation, RestorePorts, StartRestore, SyncIdentity, SyncTransport, TransportError,
};
use wealthfolio_device_sync::{
    DeviceSyncClient, ReconcileReadyStateResponse, SyncPullResponse, SyncPushRequest,
    SyncPushResponse, SyncState,
};
use wealthfolio_storage_sqlite::sync::{SnapshotRestoreOutcome, SqliteSyncEngineDbPorts};

fn transport_err_from_sync(e: wealthfolio_device_sync::DeviceSyncError) -> TransportError {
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

/// Pairing freshness gates kept in memory beside their SQLite copies.
#[derive(Default)]
pub struct SyncApprovals {
    min_snapshot: Mutex<HashMap<String, String>>,
}
impl SyncApprovals {
    pub(crate) fn clear(&self) -> Result<(), String> {
        self.min_snapshot
            .lock()
            .map_err(|_| "Sync approval state unavailable")?
            .clear();
        Ok(())
    }
}

const SYNC_SOURCE_RESTORE_REQUIRED_CODE: &str = "SYNC_SOURCE_RESTORE_REQUIRED";

#[derive(Debug, Clone)]
pub struct SyncEngineStatusResult {
    pub cursor: i64,
    pub last_push_at: Option<String>,
    pub last_pull_at: Option<String>,
    pub last_error: Option<String>,
    pub consecutive_failures: i32,
    pub next_retry_at: Option<String>,
    pub last_cycle_status: Option<String>,
    pub last_cycle_duration_ms: Option<i64>,
    pub background_running: bool,
    pub bootstrap_required: bool,
    pub busy: bool,
    pub last_successful_check_at: Option<String>,
    pub waiting_to_send: i64,
    pub unresolved_outgoing: i64,
    pub update_needed: bool,
    pub paused: bool,
    pub portfolio_sync_enabled: bool,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncUnresolvedActionResult {
    pub outgoing_retried: usize,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncDiagnosticReport {
    pub generated_at: String,
    pub app_version: String,
    pub os: String,
    pub sync_schema_version: i32,
    pub device_id_prefix: Option<String>,
    pub paused: bool,
    pub portfolio_sync_enabled: bool,
    pub busy: bool,
    pub background_running: bool,
    pub bootstrap_required: bool,
    pub cursor: i64,
    pub waiting_to_send: i64,
    pub unresolved_outgoing: i64,
    pub update_needed: bool,
    pub consecutive_failures: i32,
    pub last_cycle_status: Option<String>,
    pub last_successful_check_at: Option<String>,
    pub last_push_at: Option<String>,
    pub last_pull_at: Option<String>,
    pub next_retry_at: Option<String>,
    pub recent_cycles: Vec<wealthfolio_device_sync::engine::SyncCycleReportEntry>,
}

#[derive(Debug, Clone)]
pub struct SyncPairingSourceStatusResult {
    pub status: String,
    pub message: String,
    pub local_cursor: i64,
    pub server_cursor: i64,
}

#[derive(Debug, Clone)]
pub struct SyncSnapshotUploadResult {
    pub status: String,
    pub snapshot_id: Option<String>,
    pub oplog_seq: Option<i64>,
    pub message: String,
}

fn cloud_api_base_url() -> String {
    crate::features::cloud_api_base_url().unwrap_or_default()
}

fn ensure_device_sync_enabled() -> Result<(), String> {
    if crate::features::device_sync_enabled() {
        Ok(())
    } else {
        Err("Device sync feature is disabled in this build.".to_string())
    }
}

fn create_client(state: &AppState) -> DeviceSyncClient {
    DeviceSyncClient::new(&cloud_api_base_url()).with_secret_store(Arc::clone(&state.secret_store))
}

pub(crate) fn get_sync_identity_from_store(state: &AppState) -> Option<SyncIdentity> {
    let raw = state
        .secret_store
        .get_secret(SYNC_IDENTITY_KEY)
        .ok()
        .flatten()?;
    let identity: wealthfolio_device_sync::SyncIdentity = serde_json::from_str(&raw).ok()?;
    Some(SyncIdentity {
        device_id: identity.device_id,
        root_key: identity.root_key,
        key_version: identity.key_version,
    })
}

pub(crate) fn sync_identity_can_run_background(identity: &SyncIdentity) -> bool {
    identity.device_id.is_some() && identity.root_key.is_some()
}

pub fn clear_min_snapshot_created_at_from_store(state: &AppState) {
    if let Ok(mut guard) = state.sync_approvals.min_snapshot.lock() {
        guard.clear();
    }
}

fn get_min_snapshot_created_at_from_store(state: &AppState, device_id: &str) -> Option<String> {
    state
        .sync_approvals
        .min_snapshot
        .lock()
        .ok()
        .and_then(|map| map.get(device_id).cloned())
}

async fn persist_device_config_from_identity(
    state: &AppState,
    identity: &SyncIdentity,
    trust_state: &str,
) {
    if let Some(device_id) = &identity.device_id {
        let _ = state
            .app_sync_repository
            .upsert_device_config(
                device_id.clone(),
                identity.key_version,
                trust_state.to_string(),
            )
            .await;
    }
}

fn encrypt_sync_payload(
    plaintext_payload: &str,
    identity: &SyncIdentity,
    payload_key_version: i32,
) -> Result<String, String> {
    let root_key = identity
        .root_key
        .as_deref()
        .ok_or_else(|| "Sync root key is not configured".to_string())?;
    wealthfolio_device_sync::event_envelope::encrypt_event_payload_v1(
        root_key,
        payload_key_version,
        plaintext_payload,
    )
}

fn sha256_checksum(bytes: &[u8]) -> String {
    wealthfolio_device_sync::crypto::sha256_checksum(bytes)
}

struct ServerEnginePorts {
    state: Arc<AppState>,
    db: SqliteSyncEngineDbPorts,
}

impl ServerEnginePorts {
    fn new(state: Arc<AppState>) -> Self {
        let db = SqliteSyncEngineDbPorts::new(Arc::clone(&state.app_sync_repository));
        Self { state, db }
    }
}

#[async_trait]
impl OutboxStore for ServerEnginePorts {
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
impl ReplayStore for ServerEnginePorts {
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
            self.state
                .domain_event_sink
                .emit(DomainEvent::device_sync_pull_complete_with_summary(summary));
        }
        Ok(())
    }
}

#[async_trait]
impl SyncTransport for ServerEnginePorts {
    async fn get_events_cursor(
        &self,
        token: &str,
        device_id: &str,
    ) -> Result<wealthfolio_device_sync::SyncCursorResponse, TransportError> {
        create_client(&self.state)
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
        create_client(&self.state)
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
        create_client(&self.state)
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
        create_client(&self.state)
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
        create_client(&self.state)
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
        create_client(&self.state)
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
        create_client(&self.state)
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
        create_client(&self.state)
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
impl CredentialStore for ServerEnginePorts {
    fn has_cloud_session(&self) -> Result<bool, String> {
        if self
            .state
            .settings_service
            .requires_cloud_reconnect()
            .map_err(|e| e.to_string())?
        {
            return Ok(false);
        }
        self.state
            .token_lifecycle
            .is_session_configured(self.state.secret_store.as_ref())
            .map_err(|err| err.to_string())
    }

    fn get_sync_identity(&self) -> Option<SyncIdentity> {
        get_sync_identity_from_store(&self.state)
    }

    async fn get_access_token(&self) -> Result<String, String> {
        crate::api::connect::mint_access_token(&self.state)
            .await
            .map_err(|e| e.to_string())
    }

    async fn get_sync_state(&self) -> Result<SyncState, String> {
        let token = crate::api::connect::mint_access_token(&self.state)
            .await
            .map_err(|e| e.to_string())?;
        self.state
            .device_enroll_service
            .get_sync_state(&token)
            .await
            .map(|value| value.state)
            .map_err(|err| err.message)
    }

    async fn get_sync_state_for_cycle(&self) -> Result<SyncState, String> {
        if let Some(identity) = get_sync_identity_from_store(&self.state) {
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
        persist_device_config_from_identity(&self.state, identity, trust_state).await;
    }

    fn realtime_api_base_url(&self) -> Option<String> {
        crate::features::cloud_api_base_url().filter(|url| !url.trim().is_empty())
    }

    fn load_realtime_signing_key(
        &self,
    ) -> Result<Option<wealthfolio_device_sync::signing::DeviceSigningKeyPair>, String> {
        wealthfolio_device_sync::signing::load_device_signing_key(self.state.secret_store.as_ref())
    }
}

pub async fn get_engine_status(state: &Arc<AppState>) -> Result<SyncEngineStatusResult, String> {
    ensure_device_sync_enabled()?;
    let status = state
        .app_sync_repository
        .get_engine_status()
        .map_err(|e| e.to_string())?;
    let bootstrap_required = match get_sync_identity_from_store(state).and_then(|i| i.device_id) {
        Some(device_id) => state
            .app_sync_repository
            .needs_bootstrap(&device_id)
            .map_err(|e| e.to_string())?,
        None => true,
    };
    let background_running = state.device_sync_runtime.is_background_running().await;
    let busy = state.device_sync_runtime.is_busy();

    Ok(SyncEngineStatusResult {
        cursor: status.cursor,
        last_push_at: status.last_push_at,
        last_pull_at: status.last_pull_at,
        last_error: status.last_error,
        consecutive_failures: status.consecutive_failures,
        next_retry_at: status.next_retry_at,
        last_cycle_status: status.last_cycle_status,
        last_cycle_duration_ms: status.last_cycle_duration_ms,
        background_running,
        bootstrap_required,
        busy,
        last_successful_check_at: status.last_successful_check_at,
        waiting_to_send: status.waiting_to_send,
        unresolved_outgoing: status.unresolved_outgoing,
        update_needed: status.update_needed,
        paused: status.paused,
        portfolio_sync_enabled: status.portfolio_sync_enabled,
    })
}

pub async fn set_sync_paused(
    state: Arc<AppState>,
    paused: bool,
) -> Result<SyncEngineStatusResult, String> {
    ensure_device_sync_enabled()?;
    state
        .app_sync_repository
        .set_sync_paused(paused)
        .await
        .map_err(|e| e.to_string())?;
    if paused {
        ensure_background_engine_stopped(Arc::clone(&state)).await?;
    } else if state
        .app_sync_repository
        .is_portfolio_sync_enabled()
        .unwrap_or(false)
    {
        let _ = ensure_background_engine_started(Arc::clone(&state)).await;
        state.device_sync_runtime.notify_sync_work_available();
    }
    get_engine_status(&state).await
}

pub async fn set_portfolio_sync_enabled(
    state: Arc<AppState>,
    enabled: bool,
) -> Result<SyncEngineStatusResult, String> {
    ensure_device_sync_enabled()?;
    state
        .app_sync_repository
        .set_portfolio_sync_enabled(enabled)
        .await
        .map_err(|e| e.to_string())?;
    if !enabled {
        state.device_sync_runtime.stop_replication_and_drain().await;
    } else if !state.app_sync_repository.is_sync_paused().unwrap_or(false) {
        let _ = ensure_background_engine_started(Arc::clone(&state)).await;
        state.device_sync_runtime.notify_sync_work_available();
    }
    get_engine_status(&state).await
}

pub async fn retry_unresolved(state: Arc<AppState>) -> Result<SyncUnresolvedActionResult, String> {
    ensure_device_sync_enabled()?;
    let outgoing_retried = state
        .app_sync_repository
        .retry_unresolved_outgoing()
        .await
        .map_err(|e| e.to_string())?;
    if !state.app_sync_repository.is_sync_paused().unwrap_or(false) {
        state.device_sync_runtime.notify_sync_work_available();
    }
    Ok(SyncUnresolvedActionResult { outgoing_retried })
}

pub async fn dismiss_unresolved(state: Arc<AppState>) -> Result<usize, String> {
    ensure_device_sync_enabled()?;
    state
        .app_sync_repository
        .dismiss_unresolved()
        .await
        .map_err(|e| e.to_string())
}

pub async fn get_diagnostic_report(state: &Arc<AppState>) -> Result<SyncDiagnosticReport, String> {
    let status = get_engine_status(state).await?;
    let device_id_prefix = get_sync_identity_from_store(state)
        .and_then(|i| i.device_id)
        .map(|id| id.chars().take(8).collect::<String>());
    let recent_cycles = state.device_sync_runtime.recent_cycle_history();
    Ok(SyncDiagnosticReport {
        generated_at: Utc::now().to_rfc3339(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        os: std::env::consts::OS.to_string(),
        sync_schema_version: SNAPSHOT_SCHEMA_VERSION,
        device_id_prefix,
        paused: status.paused,
        portfolio_sync_enabled: status.portfolio_sync_enabled,
        busy: status.busy,
        background_running: status.background_running,
        bootstrap_required: status.bootstrap_required,
        cursor: status.cursor,
        waiting_to_send: status.waiting_to_send,
        unresolved_outgoing: status.unresolved_outgoing,
        update_needed: status.update_needed,
        consecutive_failures: status.consecutive_failures,
        last_cycle_status: status.last_cycle_status,
        last_successful_check_at: status.last_successful_check_at,
        last_push_at: status.last_push_at,
        last_pull_at: status.last_pull_at,
        next_retry_at: status.next_retry_at,
        recent_cycles,
    })
}

pub async fn get_pairing_source_status(
    state: &Arc<AppState>,
) -> Result<SyncPairingSourceStatusResult, String> {
    ensure_device_sync_enabled()?;
    let identity = get_sync_identity_from_store(state)
        .ok_or_else(|| "No sync identity configured. Please enable sync first.".to_string())?;
    let device_id = identity
        .device_id
        .clone()
        .ok_or_else(|| "No device ID configured".to_string())?;
    let token = crate::api::connect::mint_access_token(state)
        .await
        .map_err(|e| e.to_string())?;
    let client = create_client(state);
    let sync_state = client
        .get_device(&token, &device_id)
        .await
        .map_err(|e| e.to_string())?;
    if sync_state.trust_state != wealthfolio_device_sync::TrustState::Trusted {
        return Err("Current device is not ready to connect another device yet.".to_string());
    }

    let local_cursor = state
        .app_sync_repository
        .get_cursor()
        .map_err(|e| e.to_string())?;
    let server_cursor = client
        .get_events_cursor(&token, &device_id)
        .await
        .map_err(|e| e.to_string())?
        .cursor;

    if local_cursor > server_cursor {
        return Ok(SyncPairingSourceStatusResult {
            status: "restore_required".to_string(),
            message: "This device needs to set up sync again before you add another device."
                .to_string(),
            local_cursor,
            server_cursor,
        });
    }

    Ok(SyncPairingSourceStatusResult {
        status: "ready".to_string(),
        message: "This device is ready to connect another device.".to_string(),
        local_cursor,
        server_cursor,
    })
}

pub async fn run_sync_cycle(
    state: Arc<AppState>,
    post_bootstrap: bool,
) -> Result<engine::SyncCycleResult, String> {
    ensure_device_sync_enabled()?;
    if !state
        .app_sync_repository
        .is_portfolio_sync_enabled()
        .unwrap_or(false)
    {
        let cursor = state.app_sync_repository.get_cursor().unwrap_or(0);
        return Ok(engine::SyncCycleResult {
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
            get_sync_identity_from_store(&state).and_then(|identity| identity.device_id)
        {
            if state
                .app_sync_repository
                .needs_bootstrap(&device_id)
                .unwrap_or(true)
            {
                let cursor = state.app_sync_repository.get_cursor().unwrap_or(0);
                return Ok(wealthfolio_device_sync::engine::SyncCycleResult {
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
    let ports = ServerEnginePorts::new(Arc::clone(&state));
    let result = state
        .device_sync_runtime
        .run_cycle(&ports, post_bootstrap)
        .await?;

    // Note: on_pull_complete is now called by the engine itself via ReplayStore trait

    Ok(result)
}

pub(crate) async fn share_backup_access(state: &Arc<AppState>) -> Result<(), String> {
    if !get_sync_identity_from_store(state).is_some_and(|i| sync_identity_can_run_background(&i)) {
        return Ok(());
    }
    if let (Some(url), Ok(token)) = (
        crate::features::cloud_api_base_url(),
        crate::api::connect::mint_access_token(state).await,
    ) {
        if let Ok(client) = wealthfolio_device_sync::backups::client::BackupClient::new(&url)
            .map(|client| client.with_secret_store(Arc::clone(&state.secret_store)))
        {
            let result = async {
                let policy = client.policy(&token).await?;
                let material = {
                    let _guard = state.profile_lifecycle.lock().await;
                    if !get_sync_identity_from_store(state)
                        .is_some_and(|i| sync_identity_can_run_background(&i))
                    {
                        return Ok(());
                    }
                    wealthfolio_device_sync::backups::client::BackupClient::access_material(
                        state.secret_store.as_ref(),
                        &policy,
                    )?
                };
                let resolved = client.resolve_access(&token, material).await?;
                let gained_access = resolved.restores_local_access();
                let _guard = state.profile_lifecycle.lock().await;
                if let Some((registry, id)) = state.profile_binding.get() {
                    if registry.profile(*id).is_err() {
                        return Ok(());
                    }
                }
                resolved.apply(state.secret_store.as_ref())?;
                if gained_access {
                    state.backup_scheduler.request_check();
                }
                Ok::<(), wealthfolio_device_sync::DeviceSyncError>(())
            }
            .await;
            if result.is_err() {
                if let Err(error) = result {
                    if wealthfolio_device_sync::backups::client::BackupClient::is_key_conflict(
                        &error,
                    ) {
                        return Err(error.to_string());
                    }
                }
                tracing::warn!("Backup access sharing unavailable; retry on a linked device");
            }
        }
    }
    Ok(())
}

pub async fn ensure_background_engine_started(state: Arc<AppState>) -> Result<(), String> {
    if start_background_engine_if_ready(Arc::clone(&state)).await? {
        let _ = state
            .device_enroll_service
            .try_auto_bind_legacy_signing_key(&state.device_sync_runtime, || async {
                crate::api::connect::mint_access_token(&state)
                    .await
                    .map_err(|err| format!("{err:?}"))
            })
            .await;
        let _ = share_backup_access(&state).await;
    }
    Ok(())
}

async fn start_background_engine_if_ready(state: Arc<AppState>) -> Result<bool, String> {
    let _lifecycle = state.profile_lifecycle.lock().await;
    if let Some((registry, id)) = state.profile_binding.get() {
        registry.profile(*id).map_err(|e| e.to_string())?;
    }
    ensure_device_sync_enabled()?;
    if !state
        .app_sync_repository
        .is_portfolio_sync_enabled()
        .unwrap_or(false)
    {
        return Ok(false);
    }
    if state.app_sync_repository.is_sync_paused().unwrap_or(false) {
        return Ok(false);
    }
    if state
        .settings_service
        .requires_cloud_reconnect()
        .map_err(|e| e.to_string())?
    {
        return Ok(false);
    }
    let has_session = state
        .token_lifecycle
        .is_session_configured(state.secret_store.as_ref())
        .map_err(|err| err.to_string())?;
    if !has_session {
        return Ok(false);
    }
    let Some(identity) = get_sync_identity_from_store(&state) else {
        return Ok(false);
    };
    if !sync_identity_can_run_background(&identity) {
        return Ok(false);
    }
    if let Some(device_id) = identity.device_id.as_deref() {
        if state
            .app_sync_repository
            .needs_bootstrap(device_id)
            .unwrap_or(true)
        {
            return Ok(false);
        }
    }
    let starting = !state.device_sync_runtime.is_background_running().await;
    let ports = Arc::new(ServerEnginePorts::new(Arc::clone(&state)));
    state
        .device_sync_runtime
        .ensure_background_started(ports)
        .await;
    drop(_lifecycle);
    Ok(starting)
}

pub async fn ensure_background_engine_stopped(state: Arc<AppState>) -> Result<(), String> {
    ensure_device_sync_enabled()?;
    state.device_sync_runtime.ensure_background_stopped().await;
    Ok(())
}

fn snapshot_upload_cancelled_result(message: &str) -> SyncSnapshotUploadResult {
    SyncSnapshotUploadResult {
        status: "cancelled".to_string(),
        snapshot_id: None,
        oplog_seq: None,
        message: message.to_string(),
    }
}

fn sync_source_restore_required_error() -> String {
    format!(
        "{SYNC_SOURCE_RESTORE_REQUIRED_CODE}: This device needs to set up sync again before you add another device."
    )
}

pub async fn generate_snapshot_now(
    state: Arc<AppState>,
) -> Result<SyncSnapshotUploadResult, String> {
    let (result, _) = generate_snapshot_now_with_anchors(state, None, false).await?;
    Ok(result)
}

pub async fn generate_snapshot_now_with_anchors(
    state: Arc<AppState>,
    expected_generation_override: Option<i32>,
    allow_unbootstrapped_initial: bool,
) -> Result<(SyncSnapshotUploadResult, i64), String> {
    ensure_device_sync_enabled()?;
    if !state
        .app_sync_repository
        .is_portfolio_sync_enabled()
        .unwrap_or(false)
    {
        return Ok((
            SyncSnapshotUploadResult {
                status: "skipped".to_string(),
                snapshot_id: None,
                oplog_seq: None,
                message: "Portfolio sync is disabled on this device".to_string(),
            },
            0,
        ));
    }
    state
        .device_sync_runtime
        .snapshot_upload_cancelled
        .store(false, Ordering::Relaxed);

    let identity = get_sync_identity_from_store(&state)
        .ok_or_else(|| "No sync identity configured. Please enable sync first.".to_string())?;
    let device_id = identity
        .device_id
        .clone()
        .ok_or_else(|| "No device ID configured".to_string())?;
    if !allow_unbootstrapped_initial
        && state
            .app_sync_repository
            .needs_bootstrap(&device_id)
            .unwrap_or(true)
    {
        return Err(sync_source_restore_required_error());
    }
    let key_version = identity.key_version.unwrap_or(1).max(1);
    let token = crate::api::connect::mint_access_token(&state)
        .await
        .map_err(|e| e.to_string())?;

    let sync_state = create_client(&state)
        .get_device(&token, &device_id)
        .await
        .map_err(|e| e.to_string())?;
    if sync_state.trust_state != wealthfolio_device_sync::TrustState::Trusted {
        return Ok((
            SyncSnapshotUploadResult {
                status: "skipped".to_string(),
                snapshot_id: None,
                oplog_seq: None,
                message: "Current device is not trusted".to_string(),
            },
            0,
        ));
    }
    if state
        .device_sync_runtime
        .snapshot_upload_cancelled
        .load(Ordering::Relaxed)
    {
        return Ok((
            snapshot_upload_cancelled_result("Snapshot upload cancelled before export"),
            0,
        ));
    }

    // Broker holdings and provider quotes can change without an outbox event.
    // A matching event cursor cannot prove that a remote snapshot is current.
    let sync_tables = APP_SYNC_TABLES
        .iter()
        .map(|value| value.to_string())
        .collect::<Vec<_>>();
    let (sqlite_bytes, exported_cursor, exported_generation, exported_max_outbox_rowid) = {
        let _cycle_guard = state.device_sync_runtime.lock_cycle_for_snapshot().await;
        if !state
            .app_sync_repository
            .is_portfolio_sync_enabled()
            .unwrap_or(false)
        {
            return Ok((
                SyncSnapshotUploadResult {
                    status: "skipped".to_string(),
                    snapshot_id: None,
                    oplog_seq: None,
                    message: "Portfolio sync is disabled on this device".to_string(),
                },
                0,
            ));
        }
        if state
            .device_sync_runtime
            .snapshot_upload_cancelled
            .load(Ordering::Relaxed)
        {
            return Ok((
                snapshot_upload_cancelled_result("Snapshot upload cancelled before export"),
                0,
            ));
        }
        state
            .app_sync_repository
            .validate_snapshot_upload_integrity(sync_tables.clone())
            .await
            .map_err(|e| format!("Cannot upload snapshot: {}", e))?;

        state
            .app_sync_repository
            .export_snapshot_sqlite_image_with_anchors(sync_tables)
            .await
            .map_err(|e| format!("Failed to export snapshot SQLite image: {}", e))?
    };
    let server_cursor = create_client(&state)
        .get_events_cursor(&token, &device_id)
        .await
        .map_err(|e| e.to_string())?
        .cursor;
    let local_cursor = Some(exported_cursor);
    if exported_cursor > server_cursor {
        return Err(sync_source_restore_required_error());
    }
    if state
        .device_sync_runtime
        .snapshot_upload_cancelled
        .load(Ordering::Relaxed)
    {
        return Ok((
            snapshot_upload_cancelled_result("Snapshot upload cancelled after export"),
            0,
        ));
    }

    let payload = wealthfolio_device_sync::snapshot::encode(
        &sqlite_bytes,
        identity
            .root_key
            .as_deref()
            .ok_or("Missing sync root key")?,
        key_version,
    )?;
    drop(sqlite_bytes);
    let checksum = sha256_checksum(&payload);
    let metadata_payload = encrypt_sync_payload(
        &serde_json::json!({
            "schemaVersion": SNAPSHOT_SCHEMA_VERSION,
            "coversTables": APP_SYNC_TABLES,
            "generatedAt": Utc::now().to_rfc3339(),
        })
        .to_string(),
        &identity,
        key_version,
    )?;

    let base_seq = local_cursor;
    tracing::debug!(
        "[DeviceSync] Snapshot upload cursor anchor local_cursor={:?} server_cursor={} base_seq={:?}",
        local_cursor,
        server_cursor,
        base_seq
    );
    let upload_headers = wealthfolio_device_sync::SnapshotUploadHeaders {
        event_id: Some(Uuid::now_v7().to_string()),
        schema_version: SNAPSHOT_SCHEMA_VERSION,
        size_bytes: payload.len() as i64,
        checksum,
        metadata_payload,
        payload_key_version: key_version,
        base_seq,
        generation: exported_generation.or(expected_generation_override),
    };

    if !state
        .app_sync_repository
        .is_portfolio_sync_enabled()
        .unwrap_or(false)
    {
        return Ok((
            SyncSnapshotUploadResult {
                status: "skipped".to_string(),
                snapshot_id: None,
                oplog_seq: None,
                message: "Portfolio sync is disabled on this device".to_string(),
            },
            0,
        ));
    }

    let upload_result = create_client(&state)
        .upload_snapshot_with_cancel_flag(
            || async {
                crate::api::connect::mint_access_token(&state)
                    .await
                    .map_err(|e| e.to_string())
                    .map_err(wealthfolio_device_sync::DeviceSyncError::Auth)
            },
            &device_id,
            upload_headers,
            payload,
            Some(&state.device_sync_runtime.snapshot_upload_cancelled),
        )
        .await;
    let response = match upload_result {
        Ok(value) => value,
        Err(err) => {
            let message = err.to_string();
            if message.to_ascii_lowercase().contains("cancelled") {
                return Ok((
                    snapshot_upload_cancelled_result("Snapshot upload cancelled during transfer"),
                    0,
                ));
            }

            return Err(message);
        }
    };

    Ok((
        SyncSnapshotUploadResult {
            status: "uploaded".to_string(),
            snapshot_id: Some(response.snapshot_id),
            oplog_seq: Some(response.oplog_seq),
            message: "Snapshot uploaded".to_string(),
        },
        exported_max_outbox_rowid,
    ))
}

// ─────────────────────────────────────────────────────────────────────────────
// Composite Pairing Endpoints
// ─────────────────────────────────────────────────────────────────────────────

/// Issuer: Approve Pairing v2 → share backup envelope → transfer personal root key.
/// Pairing is trust-first and never uploads a portfolio snapshot.
pub async fn complete_pairing_with_transfer(
    state: Arc<AppState>,
    handle_id: String,
) -> Result<(), String> {
    ensure_device_sync_enabled()?;
    let runtime = Arc::clone(&state.device_sync_runtime);
    let _in_flight = runtime.begin_pairing_in_flight(&handle_id, true)?;

    let token = crate::api::connect::mint_access_token(&state)
        .await
        .map_err(|e| e.to_string())?;
    let client = create_client(&state);

    // 1. Approve pairing (idempotent on retry; detects lost-response completion).
    tracing::info!("[DeviceSync] complete_pairing_with_transfer: approving pairing");
    let approved = wealthfolio_device_sync::pairing::approve_issuer_pairing(
        &runtime, &client, &token, &handle_id,
    )
    .await?;

    if !approved.already_completed {
        let _ = share_backup_access(&state).await;

        // 2. Key-only transfer phase.
        tracing::info!(
            "[DeviceSync] complete_pairing_with_transfer: completing Pairing v2 key transfer"
        );
        wealthfolio_device_sync::pairing::prepare_and_send_issuer_key_bundle(
            &runtime,
            state.secret_store.as_ref(),
            &client,
            || async {
                crate::api::connect::mint_access_token(&state)
                    .await
                    .map_err(|e| e.to_string())
                    .map_err(wealthfolio_device_sync::DeviceSyncError::Auth)
            },
            &handle_id,
        )
        .await?;
    }

    // 3. Ensure background engine is running if Device Sync is enabled & bootstrapped here.
    let engine_state = Arc::clone(&state);
    tokio::spawn(async move {
        if let Err(err) = ensure_background_engine_started(engine_state).await {
            tracing::warn!("[DeviceSync] Post-pairing engine start failed: {}", err);
        }
    });

    Ok(())
}

// ─────────────────────────────────────────────────────────────────────────────
// Restore Operation
// ─────────────────────────────────────────────────────────────────────────────

const DEVICE_SYNC_RESTORE_EVENT: &str = "device-sync:restore-operation";

#[async_trait]
impl RestorePorts for ServerEnginePorts {
    async fn get_latest_snapshot(
        &self,
        token: &str,
        device_id: &str,
    ) -> Result<Option<wealthfolio_device_sync::SnapshotLatestResponse>, TransportError> {
        match create_client(&self.state)
            .get_latest_snapshot_with_cursor_fallback(token, device_id)
            .await
        {
            Ok(snapshot) => Ok(snapshot),
            Err(err) if err.status_code() == Some(404) => Ok(None),
            Err(err) => Err(transport_err_from_sync(err)),
        }
    }

    async fn download_snapshot(
        &self,
        token: &str,
        device_id: &str,
        snapshot_id: &str,
    ) -> Result<Option<(wealthfolio_device_sync::SnapshotDownloadHeaders, Vec<u8>)>, TransportError>
    {
        match create_client(&self.state)
            .download_snapshot(token, device_id, snapshot_id)
            .await
        {
            Ok(snapshot) => Ok(Some(snapshot)),
            Err(err) if err.status_code() == Some(404) => Ok(None),
            Err(err) => Err(transport_err_from_sync(err)),
        }
    }

    fn needs_bootstrap(&self, device_id: &str) -> Result<bool, String> {
        self.state
            .app_sync_repository
            .needs_bootstrap(device_id)
            .map_err(|e| e.to_string())
    }

    fn is_recovery_restore(&self, device_id: &str) -> Result<bool, String> {
        self.state
            .app_sync_repository
            .is_recovery_restore(device_id)
            .map_err(|e| e.to_string())
    }

    fn last_cycle_status(&self) -> Result<Option<String>, String> {
        self.state
            .app_sync_repository
            .get_engine_status()
            .map(|status| status.last_cycle_status)
            .map_err(|e| e.to_string())
    }

    fn local_cursor(&self) -> Result<i64, String> {
        self.state
            .app_sync_repository
            .get_cursor()
            .map_err(|e| e.to_string())
    }

    fn local_portfolio_generation(&self) -> Result<Option<i32>, String> {
        self.state
            .app_sync_repository
            .get_portfolio_generation()
            .map_err(|e| e.to_string())
    }

    fn freshness_gate(&self, device_id: &str) -> Option<String> {
        // In memory first, then SQLite, which survives restarts.
        get_min_snapshot_created_at_from_store(&self.state, device_id).or_else(|| {
            self.state
                .app_sync_repository
                .get_min_snapshot_created_at(device_id)
                .ok()
                .flatten()
        })
    }

    async fn clear_freshness_gate(&self, device_id: &str) {
        clear_min_snapshot_created_at_from_store(&self.state);
        if let Err(err) = self
            .state
            .app_sync_repository
            .clear_min_snapshot_created_at(device_id.to_string())
            .await
        {
            tracing::warn!("[DeviceSync] Failed to clear freshness gate: {}", err);
        }
    }

    async fn snapshot_is_empty(&self, image: Vec<u8>) -> Result<bool, String> {
        tokio::task::spawn_blocking(move || {
            let image = zeroize::Zeroizing::new(image);
            wealthfolio_storage_sqlite::db::cloud_backups::snapshot_is_empty(&image)
                .map_err(|e| e.to_string())
        })
        .await
        .map_err(|e| e.to_string())?
    }

    fn local_rows(&self) -> Result<i64, String> {
        self.state
            .app_sync_repository
            .get_local_sync_overwrite_risk_summary()
            .map(|summary| summary.total_rows)
            .map_err(|e| e.to_string())
    }

    async fn local_restore_guard(&self) -> Result<(i64, String), String> {
        let state = Arc::clone(&self.state);
        tokio::task::spawn_blocking(move || {
            state
                .app_sync_repository
                .get_local_restore_guard()
                .map(|guard| (guard.local_rows, guard.revision))
                .map_err(|e| e.to_string())
        })
        .await
        .map_err(|e| e.to_string())?
    }

    fn local_portfolio_rows(&self) -> Result<i64, String> {
        self.state
            .app_sync_repository
            .get_local_portfolio_data_summary()
            .map(|summary| summary.total_rows)
            .map_err(|e| e.to_string())
    }

    async fn mark_restore_not_needed(
        &self,
        device_id: &str,
        key_version: Option<i32>,
    ) -> Result<(), String> {
        self.state
            .app_sync_repository
            .reset_and_mark_bootstrap_complete(device_id.to_string(), key_version)
            .await
            .map_err(|e| e.to_string())
    }

    async fn other_trusted_devices_exist(
        &self,
        token: &str,
        current_device_id: &str,
    ) -> Result<bool, TransportError> {
        let devices = create_client(&self.state)
            .list_devices(token, Some("my"))
            .await
            .map_err(transport_err_from_sync)?;
        Ok(devices.iter().any(|device| {
            device.id != current_device_id
                && device.trust_state == wealthfolio_device_sync::TrustState::Trusted
        }))
    }

    async fn upload_initial_snapshot(
        &self,
        expected_generation: Option<i32>,
    ) -> Result<i64, String> {
        let (result, exported_max_outbox_rowid) =
            generate_snapshot_now_with_anchors(Arc::clone(&self.state), expected_generation, true)
                .await?;
        if result.status == "uploaded" {
            Ok(exported_max_outbox_rowid)
        } else {
            Err(format!(
                "Initial snapshot upload failed: {}",
                result.message
            ))
        }
    }

    async fn mark_initial_snapshot_complete(
        &self,
        device_id: &str,
        key_version: Option<i32>,
        portfolio_generation: Option<i32>,
        exported_max_outbox_rowid: i64,
    ) -> Result<(), String> {
        self.state
            .app_sync_repository
            .complete_initial_snapshot_bootstrap(
                device_id.to_string(),
                key_version,
                portfolio_generation,
                exported_max_outbox_rowid,
            )
            .await
            .map_err(|e| e.to_string())
    }

    fn scratch_dir(&self) -> Result<std::path::PathBuf, String> {
        wealthfolio_storage_sqlite::db::profile_scratch_dir(&self.state.data_root)
            .map_err(|e| format!("Failed to prepare the snapshot scratch directory: {e}"))
    }

    async fn backup_before_restore(&self) -> Result<(), String> {
        let access = self.state.db_access.clone();
        let data_root = self.state.data_root.clone();
        let owner = self.state._database_owner.clone();
        tokio::task::spawn_blocking(move || {
            let _owner = owner;
            wealthfolio_storage_sqlite::db::backup_database(&access, &data_root)
        })
        .await
        .map_err(|e| format!("Backup task failed: {e}"))?
        .map_err(|e| e.to_string())?;
        tracing::info!("[DeviceSync] Backup saved before restore");
        Ok(())
    }

    async fn replace_local_data(
        &self,
        snapshot: RestoreFile<'_>,
    ) -> Result<ReplaceLocalOutcome, String> {
        match self
            .state
            .app_sync_repository
            .restore_snapshot_tables_from_file_guarded(
                snapshot.path.to_string_lossy().to_string(),
                snapshot.tables,
                snapshot.oplog_seq,
                snapshot.device_id,
                snapshot.key_version,
                snapshot.portfolio_generation,
                snapshot.expected_local_revision,
            )
            .await
            .map_err(|e| e.to_string())?
        {
            SnapshotRestoreOutcome::Restored => Ok(ReplaceLocalOutcome::Replaced),
            SnapshotRestoreOutcome::LocalDataChanged => Ok(ReplaceLocalOutcome::LocalDataChanged),
        }
    }

    async fn resume_sync(&self, restored: bool) -> Result<(), String> {
        if restored {
            // The snapshot is committed; a failed initial cycle must not prevent
            // the background engine from starting and retrying sync.
            if let Err(error) = run_sync_cycle(Arc::clone(&self.state), true).await {
                tracing::warn!("[DeviceSync] Post-restore sync cycle failed: {}", error);
            }
        }
        start_background_engine_if_ready(Arc::clone(&self.state)).await?;
        let _ = share_backup_access(&self.state).await;
        Ok(())
    }

    fn refresh_portfolio(&self) {
        let state = Arc::clone(&self.state);
        tokio::spawn(async move {
            super::connect::run_broker_bootstrap(state).await;
        });
        // The same signal a sync pull sends: the portfolio pipeline recalculates
        // and reports its own progress and errors.
        self.state
            .domain_event_sink
            .emit(DomainEvent::device_sync_pull_complete());
    }

    fn publish_restore(&self, operation: &RestoreOperation) {
        match serde_json::to_value(operation) {
            Ok(payload) => self
                .state
                .event_bus
                .publish(crate::events::ServerEvent::with_payload(
                    DEVICE_SYNC_RESTORE_EVENT,
                    payload,
                )),
            Err(err) => tracing::warn!("[DeviceSync] Failed to publish restore state: {}", err),
        }
    }
}

fn restore_ports(state: &Arc<AppState>) -> Arc<ServerEnginePorts> {
    Arc::new(ServerEnginePorts::new(Arc::clone(state)))
}

pub async fn start_restore(
    state: Arc<AppState>,
    request: StartRestore,
) -> Result<Option<RestoreOperation>, String> {
    ensure_device_sync_enabled()?;
    if !state
        .app_sync_repository
        .is_portfolio_sync_enabled()
        .unwrap_or(false)
    {
        return Ok(None);
    }
    state
        .device_sync_runtime
        .start_restore(restore_ports(&state), request)
        .await
}

/// Read-only: polling never starts or advances restoration.
pub fn get_restore(state: &AppState) -> Result<Option<RestoreOperation>, String> {
    ensure_device_sync_enabled()?;
    state.device_sync_runtime.restore_operation()
}

pub fn approve_restore(
    state: Arc<AppState>,
    operation_id: &str,
    approval: wealthfolio_device_sync::engine::RestoreApproval,
    expected_revision: Option<u64>,
) -> Result<RestoreOperation, String> {
    ensure_device_sync_enabled()?;
    state.device_sync_runtime.approve_restore(
        restore_ports(&state),
        operation_id,
        approval,
        expected_revision,
    )
}

pub async fn retry_restore(
    state: Arc<AppState>,
    operation_id: &str,
) -> Result<RestoreOperation, String> {
    ensure_device_sync_enabled()?;
    state
        .device_sync_runtime
        .retry_restore(restore_ports(&state), operation_id)
        .await
}

pub fn cancel_restore(
    state: Arc<AppState>,
    operation_id: &str,
) -> Result<RestoreOperation, String> {
    ensure_device_sync_enabled()?;
    state
        .device_sync_runtime
        .cancel_restore(&*restore_ports(&state), operation_id)
}

/// Receiving device: persist decrypted credentials & confirm Pairing v2 in Rust.
/// Pairing is always trust-first: Device Sync remains off on this device with zero
/// portfolio restoration or DB replacement until the user explicitly opts in.
pub async fn begin_pairing_restore(
    state: Arc<AppState>,
    handle_id: String,
) -> Result<Option<RestoreOperation>, String> {
    ensure_device_sync_enabled()?;
    let runtime = Arc::clone(&state.device_sync_runtime);
    let _in_flight = runtime.begin_pairing_in_flight(&handle_id, false)?;

    // Tear down any active replication, disable Device Sync consent, and
    // invalidate obsolete bootstrap state BEFORE writing new credentials or
    // calling Cloud confirmation so a lost response cannot leave stale
    // replication running under the new key epoch.
    state
        .app_sync_repository
        .prepare_local_state_for_re_pair()
        .await
        .map_err(|e| format!("Failed preparing local sync state for pairing: {e}"))?;
    clear_min_snapshot_created_at_from_store(&state);
    runtime.stop_replication_and_drain().await;

    let token = crate::api::connect::mint_access_token(&state)
        .await
        .map_err(|e| e.to_string())?;
    let client = create_client(&state);

    // 1. Key exchange completion (trust-first: independent of Device Sync activation).
    let completed = wealthfolio_device_sync::pairing::complete_claimer_key_exchange(
        &runtime,
        state.secret_store.as_ref(),
        &client,
        &token,
        &handle_id,
    )
    .await?;

    if !runtime.is_pairing_handle_active(&handle_id) {
        return Err(format!(
            "{}: Pairing session was cancelled",
            wealthfolio_core::errors::SYNC_PAIRING_SESSION_INVALID
        ));
    }

    // Record the new trusted device config awaiting bootstrap while preserving local data;
    // Device Sync stays off until the user opts in.
    state
        .app_sync_repository
        .mark_device_trusted_awaiting_bootstrap(
            completed.device_id.clone(),
            Some(completed.key_version),
        )
        .await
        .map_err(|e| format!("Failed persisting trusted device config after pairing: {e}"))?;
    let _ = share_backup_access(&state).await;
    runtime.finish_pairing_handle(&handle_id);
    Ok(None)
}

pub async fn cancel_snapshot_upload(state: Arc<AppState>) {
    if !crate::features::device_sync_enabled() {
        return;
    }
    state
        .device_sync_runtime
        .snapshot_upload_cancelled
        .store(true, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use wealthfolio_device_sync::pairing::is_pairing_already_approved_error;

    #[test]
    fn pairing_already_approved_error_is_detected() {
        let err = wealthfolio_device_sync::DeviceSyncError::api_structured(
            409,
            "PAIRING_ALREADY_APPROVED",
            "Pairing already approved",
            None,
        );

        assert!(is_pairing_already_approved_error(&err));
    }

    #[test]
    fn pairing_invalid_approval_error_is_not_detected_as_idempotent() {
        let err = wealthfolio_device_sync::DeviceSyncError::api_structured(
            400,
            "PAIRING_INVALID_STATE",
            "Pairing cannot be approved from this state",
            None,
        );

        assert!(!is_pairing_already_approved_error(&err));
    }
}
