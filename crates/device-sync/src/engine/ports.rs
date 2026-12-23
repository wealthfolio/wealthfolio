use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use wealthfolio_core::events::DeviceSyncPullSummary;
use wealthfolio_core::sync::{SyncEngineStatus, SyncEntity, SyncOperation, SyncOutboxEvent};

use crate::{
    ApiRetryClass, ReconcileReadyStateResponse, SyncCursorResponse, SyncPullResponse,
    SyncPushRequest, SyncPushResponse, SyncState,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncIdentity {
    pub device_id: Option<String>,
    pub root_key: Option<String>,
    pub key_version: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncCycleResult {
    pub status: String,
    pub lock_version: i64,
    pub pushed_count: usize,
    pub pulled_count: usize,
    pub cursor: i64,
    pub needs_bootstrap: bool,
    #[serde(default)]
    pub bootstrap_snapshot_id: Option<String>,
    #[serde(default)]
    pub bootstrap_snapshot_seq: Option<i64>,
    /// Number of outbox events dead-lettered during this cycle (e.g. key version mismatch).
    #[serde(default)]
    pub dead_letter_count: usize,
}

#[derive(Debug, Clone)]
pub struct ReplayEvent {
    pub entity: SyncEntity,
    pub entity_id: String,
    pub op: SyncOperation,
    pub event_id: String,
    pub client_timestamp: String,
    pub seq: i64,
    pub payload: serde_json::Value,
}

#[derive(Debug, Clone)]
pub struct TransportError {
    pub message: String,
    pub retry_class: ApiRetryClass,
    pub error_code: Option<String>,
    pub details: Option<serde_json::Value>,
}

impl TransportError {
    pub fn is_subscription_blocked(&self) -> bool {
        self.error_code.as_deref().is_some_and(|code| {
            code.starts_with("SUBSCRIPTION_") || code == "PLAN_UPGRADE_REQUIRED"
        })
    }

    pub fn is_update_required(&self) -> bool {
        self.error_code.as_deref() == Some(crate::error::SYNC_UPDATE_REQUIRED)
    }

    pub fn is_device_revoked(&self) -> bool {
        matches!(
            self.error_code.as_deref(),
            Some(crate::error::DEVICE_REVOKED | crate::error::DEVICE_NOT_FOUND)
        )
    }

    pub fn is_device_not_ready(&self) -> bool {
        matches!(
            self.error_code.as_deref(),
            Some(
                crate::error::DEVICE_REVOKED
                    | crate::error::DEVICE_NOT_FOUND
                    | crate::error::DEVICE_NOT_TRUSTED
            )
        )
    }

    pub fn is_key_version_mismatch(&self) -> bool {
        matches!(
            self.error_code.as_deref(),
            Some(crate::error::KEY_VERSION_MISMATCH | crate::error::SYNC_KEY_VERSION_MISMATCH)
        ) || self.message.contains("KEY_VERSION_MISMATCH")
    }

    pub fn is_generation_mismatch(&self) -> bool {
        self.error_code.as_deref() == Some(crate::error::SYNC_GENERATION_MISMATCH)
    }

    pub fn is_device_signature_error(&self) -> bool {
        matches!(
            self.error_code.as_deref(),
            Some(
                crate::error::DEVICE_SIGNATURE_REQUIRED
                    | crate::error::DEVICE_SIGNATURE_INVALID
                    | crate::error::DEVICE_SIGNATURE_EXPIRED
            )
        )
    }

    pub fn is_device_signature_expired(&self) -> bool {
        self.error_code.as_deref() == Some(crate::error::DEVICE_SIGNATURE_EXPIRED)
    }

    pub fn retry_after_seconds(&self) -> Option<i64> {
        self.details
            .as_ref()
            .and_then(|v| v.get("retryAfterSeconds"))
            .and_then(|v| v.as_u64())
            .map(|secs| secs as i64)
    }
}

impl std::fmt::Display for TransportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for TransportError {}

#[async_trait]
pub trait OutboxStore: Send + Sync {
    async fn list_pending_outbox(&self, limit: i64) -> Result<Vec<SyncOutboxEvent>, String>;
    async fn mark_outbox_dead(
        &self,
        event_ids: Vec<String>,
        error_message: Option<String>,
        error_code: Option<String>,
    ) -> Result<(), String>;
    async fn mark_outbox_sent(&self, event_ids: Vec<String>) -> Result<(), String>;
    async fn schedule_outbox_retry(
        &self,
        event_ids: Vec<String>,
        delay_seconds: i64,
        error_message: Option<String>,
        error_code: Option<String>,
    ) -> Result<(), String>;
    async fn mark_push_completed(&self) -> Result<(), String>;
    async fn has_pending_outbox(&self) -> Result<bool, String>;
    /// Earliest retry deadline among unsent pending rows, including rows still in backoff.
    async fn next_outbox_retry_at(&self) -> Result<Option<String>, String>;
    /// Subset of `event_ids` still present in the local outbox.
    /// Self-originated events absent from the outbox (e.g. after restoring an
    /// older snapshot) must still be replayed instead of skipped.
    async fn known_outbox_event_ids(
        &self,
        event_ids: Vec<String>,
    ) -> Result<std::collections::HashSet<String>, String>;
}

#[async_trait]
pub trait ReplayStore: Send + Sync {
    async fn acquire_cycle_lock(&self) -> Result<i64, String>;
    async fn verify_cycle_lock(&self, lock_version: i64) -> Result<bool, String>;
    async fn get_cursor(&self) -> Result<i64, String>;
    async fn set_cursor(&self, cursor: i64) -> Result<(), String>;
    async fn get_portfolio_generation(&self) -> Result<Option<i32>, String> {
        Ok(None)
    }
    async fn set_portfolio_generation(&self, _generation: Option<i32>) -> Result<(), String> {
        Ok(())
    }
    async fn apply_remote_events_lww_batch(
        &self,
        events: Vec<ReplayEvent>,
    ) -> Result<usize, String>;
    async fn apply_remote_event_lww(&self, event: ReplayEvent) -> Result<bool, String>;
    async fn mark_pull_completed(&self) -> Result<(), String>;
    async fn mark_cycle_outcome(
        &self,
        status: String,
        duration_ms: i64,
        next_retry_at: Option<String>,
    ) -> Result<(), String>;
    async fn mark_engine_error(&self, message: String) -> Result<(), String>;
    async fn prune_sync_outbox(
        &self,
        sent_before: chrono::DateTime<chrono::Utc>,
        dead_before: chrono::DateTime<chrono::Utc>,
    ) -> Result<usize, String>;
    async fn prune_applied_events_up_to_seq(&self, seq: i64) -> Result<(), String>;
    async fn get_engine_status(&self) -> Result<SyncEngineStatus, String>;
    async fn is_sync_paused(&self) -> Result<bool, String> {
        Ok(false)
    }
    async fn is_portfolio_sync_enabled(&self) -> Result<bool, String> {
        Ok(true)
    }
    /// Called after a sync cycle completes with pulled changes.
    /// Implementations can use the summary to invalidate UI caches immediately
    /// and scope any follow-up portfolio recalculation or market sync.
    async fn on_pull_complete(
        &self,
        _pulled_count: usize,
        _summary: DeviceSyncPullSummary,
    ) -> Result<(), String> {
        Ok(())
    }
}

#[async_trait]
pub trait SyncTransport: Send + Sync {
    async fn get_events_cursor(
        &self,
        token: &str,
        device_id: &str,
    ) -> Result<SyncCursorResponse, TransportError>;
    async fn push_events(
        &self,
        token: &str,
        device_id: &str,
        request: SyncPushRequest,
    ) -> Result<SyncPushResponse, TransportError>;
    /// Direct-R2 push with stream binding and generation fencing; defaults to `push_events` for test doubles.
    async fn push_events_with_stream(
        &self,
        token: &str,
        device_id: &str,
        request: SyncPushRequest,
        _stream_ids: Option<(&str, &str)>,
        _generation: Option<i32>,
    ) -> Result<SyncPushResponse, TransportError> {
        self.push_events(token, device_id, request).await
    }
    async fn pull_events(
        &self,
        token: &str,
        device_id: &str,
        from_cursor: Option<i64>,
        limit: Option<i64>,
    ) -> Result<SyncPullResponse, TransportError>;
    /// Pull events with an optional hint to prefer 1-RTT inline pull for small
    /// steady-state gaps; defaults to `pull_events` for test doubles.
    async fn pull_events_with_hint(
        &self,
        token: &str,
        device_id: &str,
        from_cursor: Option<i64>,
        limit: Option<i64>,
        _prefer_inline: bool,
    ) -> Result<SyncPullResponse, TransportError> {
        self.pull_events(token, device_id, from_cursor, limit).await
    }
    async fn get_reconcile_ready_state(
        &self,
        token: &str,
        device_id: &str,
    ) -> Result<ReconcileReadyStateResponse, TransportError>;
    /// Read-only reconcile declaring local cursor and optional local portfolio generation;
    /// defaults to `get_reconcile_ready_state_since` for older test doubles.
    async fn get_reconcile_ready_state_with_generation(
        &self,
        token: &str,
        device_id: &str,
        since: Option<i64>,
        _generation: Option<i32>,
    ) -> Result<ReconcileReadyStateResponse, TransportError> {
        self.get_reconcile_ready_state_since(token, device_id, since)
            .await
    }
    async fn get_reconcile_ready_state_since(
        &self,
        token: &str,
        device_id: &str,
        _since: Option<i64>,
    ) -> Result<ReconcileReadyStateResponse, TransportError> {
        self.get_reconcile_ready_state(token, device_id).await
    }
    /// Acknowledge explicitly applied cursor after local SQLite commit.
    async fn ack_events(
        &self,
        _token: &str,
        _device_id: &str,
        _applied_seq: i64,
        _generation: Option<i32>,
    ) -> Result<(), TransportError> {
        Ok(())
    }
}

#[async_trait]
pub trait CredentialStore: Send + Sync {
    fn has_cloud_session(&self) -> Result<bool, String>;
    fn get_sync_identity(&self) -> Option<SyncIdentity>;
    // Keep token waits cancellable: logout may hold the token mutex while joining this worker.
    async fn get_access_token(&self) -> Result<String, String>;
    async fn get_sync_state(&self) -> Result<SyncState, String>;
    /// Steady-state cycle readiness check. Defaults to `get_sync_state()`, while
    /// runtimes may skip the extra `GET /devices/{id}` round-trip when local E2EE
    /// credentials are complete because `run_sync_cycle` immediately validates
    /// trust, revocation, key epoch, and subscription via `reconcile-ready-state`.
    async fn get_sync_state_for_cycle(&self) -> Result<SyncState, String> {
        self.get_sync_state().await
    }
    async fn persist_device_config(&self, identity: &SyncIdentity, trust_state: &str);
    /// Cloud API base URL (e.g. `https://api.wealthfolio.app`) for the realtime
    /// WebSocket poke listener. Returns `None` in tests or builds without realtime.
    fn realtime_api_base_url(&self) -> Option<String> {
        None
    }
    /// Load the device's bound Ed25519 signing keypair for signing WebSocket
    /// upgrade requests, if present.
    fn load_realtime_signing_key(
        &self,
    ) -> Result<Option<crate::signing::DeviceSigningKeyPair>, String> {
        Ok(None)
    }
    fn encrypt_sync_payload(
        &self,
        plaintext_payload: &str,
        identity: &SyncIdentity,
        aad: &crate::event_envelope::EventEnvelopeAad<'_>,
    ) -> Result<String, String> {
        let root_key = identity
            .root_key
            .as_deref()
            .ok_or_else(|| "Sync root key is not configured".to_string())?;
        crate::event_envelope::encrypt_event_payload_v2(root_key, aad, plaintext_payload)
    }
    fn decrypt_sync_payload(
        &self,
        event: &crate::SyncEvent,
        identity: &SyncIdentity,
    ) -> Result<crate::event_envelope::DecryptedEventPayload, String> {
        let root_key = identity
            .root_key
            .as_deref()
            .ok_or_else(|| "Sync root key is not configured".to_string())?;
        let aad = crate::event_envelope::EventEnvelopeAad::from_sync_event(event);
        crate::event_envelope::decrypt_event_payload_verified(root_key, &aad, &event.payload)
    }
}
