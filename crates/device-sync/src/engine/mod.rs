use chrono::Utc;
use log::{debug, info, warn};
use std::sync::Arc;
use std::time::Duration;
use wealthfolio_core::events::DeviceSyncPullSummary;
use wealthfolio_core::sync::{SyncEntity, SyncOperation, SNAPSHOT_SCHEMA_VERSION};

use crate::{
    sync_entity_from_remote, ApiRetryClass, SyncPushEventRequest, SyncPushRequest, SyncState,
};

pub mod ports;
mod realtime;
mod restore;
#[cfg(test)]
mod restore_tests;
mod runtime;

pub use ports::{
    CredentialStore, OutboxStore, ReplayEvent, ReplayStore, SyncCycleResult, SyncIdentity,
    SyncTransport, TransportError,
};
pub use restore::{
    ReplaceLocalOutcome, RestoreApproval, RestoreError, RestoreErrorCode, RestoreFile,
    RestoreOperation, RestorePhase, RestorePorts, RestoreReason, RestoreRetry, RestoreSnapshotRef,
    StartRestore,
};
pub use runtime::{DeviceSyncRuntimeState, DeviceSyncWakeHandle, SyncCycleReportEntry};

/// Default periodic sync cadence for the background engine when realtime WS is disconnected.
pub const DEVICE_SYNC_PERIODIC_INTERVAL_SECS: u64 = 5 * 60;
/// Safety-net periodic sync cadence while the realtime WebSocket poke listener is connected.
pub const DEVICE_SYNC_REALTIME_SAFETY_POLL_SECS: u64 = 15 * 60;
/// Maximum jitter (seconds) added to periodic cycle intervals.
pub const DEVICE_SYNC_INTERVAL_JITTER_SECS: u64 = 5;
/// Quiet period after a local wake signal before the next cycle starts.
pub const DEVICE_SYNC_WAKE_DEBOUNCE_MS: u64 = 200;
/// Quiet period after a remote WebSocket poke wake before pulling.
/// Remote pokes arrive after the sender already debounced its batch.
pub const DEVICE_SYNC_REMOTE_WAKE_DEBOUNCE_MS: u64 = 100;
/// Maximum time a continuous write stream can keep delaying a wake-triggered cycle.
pub const DEVICE_SYNC_WAKE_DEBOUNCE_MAX_WAIT_MS: u64 = 30_000;
/// Number of repeated not_ready/config_error cycles before extending the periodic delay.
pub const DEVICE_SYNC_NOT_READY_BACKOFF_AFTER: u32 = 5;
/// Maximum repeated not_ready/config_error background delay.
pub const DEVICE_SYNC_NOT_READY_BACKOFF_CAP_SECS: u64 = 60 * 60;
/// Cadence for local sync outbox hygiene while the background engine stays alive.
pub const DEVICE_SYNC_OUTBOX_PRUNE_INTERVAL_SECS: u64 = 24 * 60 * 60;
pub const DEVICE_SYNC_SENT_OUTBOX_RETENTION_DAYS: i64 = 7;
pub const DEVICE_SYNC_DEAD_OUTBOX_RETENTION_DAYS: i64 = 30;
/// Upper bound on the summed encrypted payload chars in one push request.
/// The relay rejects batches over 8,000,000 chars with a 400 that dead-letters
/// the whole batch; large rows (asset logos) can reach that within 500 events.
const MAX_PUSH_BATCH_CHARS: usize = 7_000_000;
/// Idle wait after the cloud answers that this app must update: as long as
/// `replay_blocked`'s. A local edit still starts a cycle, which uploads it.
const UPDATE_REQUIRED_RETRY_SECS: i64 = 6 * 60 * 60;

/// Exponential backoff in seconds with cap.
pub fn backoff_seconds(consecutive_failures: i32) -> i64 {
    const MAX_EXPONENT: i32 = 8;
    const BASE_DELAY_SECONDS: i64 = 5;

    let capped = i64::from(consecutive_failures.clamp(0, MAX_EXPONENT));
    2_i64.pow(capped as u32) * BASE_DELAY_SECONDS
}

fn remote_entity_id_is_valid(_entity: &SyncEntity, entity_id: &str) -> bool {
    wealthfolio_core::sync::is_sync_entity_id(entity_id)
}

fn sync_entity_name(entity: &SyncEntity) -> &'static str {
    match entity {
        SyncEntity::Account => "account",
        SyncEntity::Asset => "asset",
        SyncEntity::Quote => "quote",
        SyncEntity::AssetTaxonomyAssignment => "asset_taxonomy_assignment",
        SyncEntity::Activity => "activity",
        SyncEntity::BrokerActivityUserPatch => "broker_activity_user_patch",
        SyncEntity::ActivityImportProfile => "activity_import_profile",
        SyncEntity::ImportTemplate => "import_template",
        SyncEntity::Goal => "goal",
        SyncEntity::GoalPlan => "goal_plan",
        SyncEntity::GoalsAllocation => "goals_allocation",
        SyncEntity::AiThread => "ai_thread",
        SyncEntity::AiMessage => "ai_message",
        SyncEntity::AiThreadTag => "ai_thread_tag",
        SyncEntity::ContributionLimit => "contribution_limit",
        SyncEntity::ContributionLimitV2 => "contribution_limit_v2",
        SyncEntity::Platform => "platform",
        SyncEntity::Snapshot => "snapshot",
        SyncEntity::CustomProvider => "custom_provider",
        SyncEntity::CustomTaxonomy => "custom_taxonomy",
        SyncEntity::ImportRun => "import_run",
        SyncEntity::Portfolio => "portfolio",
        SyncEntity::PortfolioAccount => "portfolio_account",
        SyncEntity::AllocationTarget => "allocation_target",
        SyncEntity::AllocationTargetWeight => "allocation_target_weight",
        SyncEntity::AllocationTargetConstraint => "allocation_target_constraint",
        SyncEntity::SpendingSetting => "spending_setting",
        SyncEntity::AppPreference => "app_preference",
        SyncEntity::ActivityTaxonomyAssignment => "activity_taxonomy_assignment",
        SyncEntity::SpendingActivitySplit => "spending_activity_split",
        SyncEntity::SpendingActivityEvent => "spending_activity_event",
        SyncEntity::SpendingCategorizationRule => "spending_categorization_rule",
        SyncEntity::SpendingPresetRuleDeletion => "spending_preset_rule_deletion",
        SyncEntity::SpendingEvent => "spending_event",
        SyncEntity::SpendingEventType => "spending_event_type",
        SyncEntity::SpendingPayee => "spending_payee",
        SyncEntity::SpendingActivityPayee => "spending_activity_payee",
        SyncEntity::SpendingPayeeMerge => "spending_payee_merge",
        SyncEntity::SpendingSubscription => "spending_subscription",
        SyncEntity::BudgetGroup => "budget_group",
        SyncEntity::BudgetGroupAssignment => "budget_group_assignment",
        SyncEntity::BudgetTarget => "budget_target",
        SyncEntity::BudgetRolloverSetting => "budget_rollover_setting",
        SyncEntity::AddonStorage => "addon_storage",
        SyncEntity::AssetLogo => "asset_logo",
        SyncEntity::EntityImage => "entity_image",
    }
}

fn sync_operation_name(op: &SyncOperation) -> &'static str {
    match op {
        SyncOperation::Create => "create",
        SyncOperation::Update => "update",
        SyncOperation::Delete => "delete",
    }
}

fn retry_class_code(class: ApiRetryClass) -> &'static str {
    match class {
        ApiRetryClass::Retryable => "retryable",
        ApiRetryClass::Permanent => "permanent",
        ApiRetryClass::ReauthRequired => "reauth_required",
    }
}

fn parse_event_operation(event_type: &str) -> Option<SyncOperation> {
    let mut parts = event_type.split('.');
    let _entity = parts.next()?;
    match parts.next()? {
        "create" => Some(SyncOperation::Create),
        "update" => Some(SyncOperation::Update),
        "delete" => Some(SyncOperation::Delete),
        _ => None,
    }
}

/// Authenticated plaintext framing for atomic category-merge receipts. Legacy
/// engines require plain JSON and stop at payload decoding before permissive
/// storage replay can skip the receipt. The relay and E2EE format are unchanged.
const CATEGORY_MERGE_PAYLOAD_HEADER: &str = "wealthfolio-sync:category-merge:v1\n";

fn framed_sync_payload(
    event: &wealthfolio_core::sync::SyncOutboxEvent,
) -> Result<String, serde_json::Error> {
    if event.entity == SyncEntity::CustomTaxonomy
        && event
            .entity
            .requires_atomic_replay(&serde_json::from_str(&event.payload)?)
    {
        Ok(format!("{CATEGORY_MERGE_PAYLOAD_HEADER}{}", event.payload))
    } else {
        Ok(event.payload.clone())
    }
}

fn sync_identity_is_revoked(identity: Option<SyncIdentity>) -> bool {
    identity
        .as_ref()
        .is_some_and(|identity| identity.root_key.is_none() && identity.device_id.is_some())
}

fn sync_identity_can_run_background(identity: Option<SyncIdentity>) -> bool {
    identity
        .as_ref()
        .is_some_and(|identity| identity.device_id.is_some() && identity.root_key.is_some())
}

fn millis_until_rfc3339(target: &str) -> Option<u64> {
    let target = chrono::DateTime::parse_from_rfc3339(target).ok()?;
    let now = chrono::Utc::now();
    let diff = target.with_timezone(&chrono::Utc) - now;
    if diff <= chrono::Duration::zero() {
        return Some(0);
    }
    Some(diff.num_milliseconds() as u64)
}

fn extract_bootstrap_hints(details: &Option<serde_json::Value>) -> (Option<String>, Option<i64>) {
    let Some(details) = details.as_ref() else {
        return (None, None);
    };
    let snap_id = details
        .get("latestSnapshotId")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let snap_seq = details.get("latestSnapshotSeq").and_then(|v| v.as_i64());
    (snap_id, snap_seq)
}

struct CycleContext<'a, R: ReplayStore + ?Sized> {
    replay_store: &'a R,
    started_at: std::time::Instant,
    lock_version: i64,
    local_cursor: i64,
    pushed_count: usize,
    pulled_count: usize,
}

impl<'a, R: ReplayStore + ?Sized> CycleContext<'a, R> {
    async fn fail(
        &self,
        status: &str,
        message: String,
        retry_secs: Option<i64>,
    ) -> Result<SyncCycleResult, String> {
        self.replay_store
            .mark_engine_error(message)
            .await
            .map_err(|e| e.to_string())?;
        let retry_at = retry_secs.map(|s| (Utc::now() + chrono::Duration::seconds(s)).to_rfc3339());
        self.replay_store
            .mark_cycle_outcome(
                status.to_string(),
                self.started_at.elapsed().as_millis() as i64,
                retry_at,
            )
            .await
            .map_err(|e| e.to_string())?;
        Ok(SyncCycleResult {
            status: status.to_string(),
            lock_version: self.lock_version,
            pushed_count: self.pushed_count,
            pulled_count: self.pulled_count,
            cursor: self.local_cursor,
            needs_bootstrap: status == "stale_cursor",
            bootstrap_snapshot_id: None,
            bootstrap_snapshot_seq: None,
            dead_letter_count: 0,
        })
    }

    async fn fail_terminal(&self, status: &str, message: String) -> SyncCycleResult {
        if let Err(err) = self.replay_store.mark_engine_error(message).await {
            warn!(
                "[DeviceSync] Failed to record engine error for terminal status {}: {}",
                status, err
            );
        }
        if let Err(err) = self
            .replay_store
            .mark_cycle_outcome(
                status.to_string(),
                self.started_at.elapsed().as_millis() as i64,
                None,
            )
            .await
        {
            warn!(
                "[DeviceSync] Failed to record cycle outcome for terminal status {}: {}",
                status, err
            );
        }
        SyncCycleResult {
            status: status.to_string(),
            lock_version: self.lock_version,
            pushed_count: self.pushed_count,
            pulled_count: self.pulled_count,
            cursor: self.local_cursor,
            needs_bootstrap: false,
            bootstrap_snapshot_id: None,
            bootstrap_snapshot_seq: None,
            dead_letter_count: 0,
        }
    }
}

pub async fn run_sync_cycle<P>(ports: &P, post_bootstrap: bool) -> Result<SyncCycleResult, String>
where
    P: OutboxStore + ReplayStore + SyncTransport + CredentialStore + Send + Sync,
{
    let cycle_started_at = std::time::Instant::now();

    let mut ctx = CycleContext {
        replay_store: ports,
        started_at: cycle_started_at,
        lock_version: 0,
        local_cursor: ports.get_cursor().await.unwrap_or(0),
        pushed_count: 0,
        pulled_count: 0,
    };

    match ports.is_portfolio_sync_enabled().await {
        Ok(false) => {
            return Ok(SyncCycleResult {
                status: "disabled".to_string(),
                lock_version: 0,
                pushed_count: 0,
                pulled_count: 0,
                cursor: ctx.local_cursor,
                needs_bootstrap: false,
                bootstrap_snapshot_id: None,
                bootstrap_snapshot_seq: None,
                dead_letter_count: 0,
            });
        }
        Ok(true) => {}
        Err(err) => {
            return ctx
                .fail(
                    "state_error",
                    format!("Failed to read Device Sync consent state: {}", err),
                    Some(15),
                )
                .await;
        }
    }

    match ports.is_sync_paused().await {
        Ok(true) => {
            return Ok(SyncCycleResult {
                status: "paused".to_string(),
                lock_version: 0,
                pushed_count: 0,
                pulled_count: 0,
                cursor: ctx.local_cursor,
                needs_bootstrap: false,
                bootstrap_snapshot_id: None,
                bootstrap_snapshot_seq: None,
                dead_letter_count: 0,
            });
        }
        Ok(false) => {}
        Err(err) => {
            return ctx
                .fail(
                    "state_error",
                    format!("Failed to read sync pause state: {}", err),
                    Some(15),
                )
                .await;
        }
    }

    let identity = match ports.get_sync_identity() {
        Some(value) => value,
        None => {
            return ctx
                .fail(
                    "config_error",
                    "No sync identity configured. Please enable sync first.".to_string(),
                    None,
                )
                .await;
        }
    };
    let device_id = match identity.device_id.clone() {
        Some(value) => value,
        None => {
            ports
                .mark_cycle_outcome(
                    "not_ready".to_string(),
                    cycle_started_at.elapsed().as_millis() as i64,
                    None,
                )
                .await
                .map_err(|e| e.to_string())?;
            return Ok(SyncCycleResult {
                status: "not_ready".to_string(),
                lock_version: 0,
                pushed_count: 0,
                pulled_count: 0,
                cursor: ctx.local_cursor,
                needs_bootstrap: false,
                bootstrap_snapshot_id: None,
                bootstrap_snapshot_seq: None,
                dead_letter_count: 0,
            });
        }
    };

    let runtime_state = match ports.get_sync_state_for_cycle().await {
        Ok(value) => value,
        Err(err) => {
            return ctx
                .fail(
                    "state_error",
                    format!("Failed to read sync state: {}", err),
                    Some(15),
                )
                .await;
        }
    };
    if runtime_state != SyncState::Ready {
        ports.persist_device_config(&identity, "untrusted").await;
        ports
            .mark_cycle_outcome(
                "not_ready".to_string(),
                cycle_started_at.elapsed().as_millis() as i64,
                None,
            )
            .await
            .map_err(|e| e.to_string())?;
        return Ok(SyncCycleResult {
            status: "not_ready".to_string(),
            lock_version: 0,
            pushed_count: 0,
            pulled_count: 0,
            cursor: ctx.local_cursor,
            needs_bootstrap: false,
            bootstrap_snapshot_id: None,
            bootstrap_snapshot_seq: None,
            dead_letter_count: 0,
        });
    }

    let token = match ports.get_access_token().await {
        Ok(value) => value,
        Err(err) => {
            return ctx
                .fail("auth_error", format!("Auth error: {}", err), Some(30))
                .await;
        }
    };

    let local_generation = match ports.get_portfolio_generation().await {
        Ok(value) => value,
        Err(err) => {
            return ctx
                .fail(
                    "state_error",
                    format!("Failed to read local portfolio generation: {}", err),
                    Some(15),
                )
                .await;
        }
    };

    // Reconcile-first: ask server what action this device should take (1-RTT read-only on idle).
    let reconcile = match ports
        .get_reconcile_ready_state_with_generation(
            &token,
            &device_id,
            Some(ctx.local_cursor),
            local_generation,
        )
        .await
    {
        Ok(response) => response,
        Err(err) => {
            if err.is_subscription_blocked() {
                let wait = err.retry_after_seconds().unwrap_or(300).max(300);
                return ctx
                    .fail("subscription_required", err.to_string(), Some(wait))
                    .await;
            }
            if err.is_update_required() {
                return ctx
                    .fail(
                        "update_required",
                        "Update Wealthfolio to continue syncing".to_string(),
                        Some(6 * 60 * 60),
                    )
                    .await;
            }
            if err.is_device_revoked() {
                ports.persist_device_config(&identity, "untrusted").await;
                return Ok(ctx.fail_terminal("device_revoked", err.to_string()).await);
            }
            if err.is_device_not_ready() {
                ports.persist_device_config(&identity, "untrusted").await;
                return ctx.fail("not_ready", err.to_string(), None).await;
            }
            if err.is_device_signature_error() {
                return ctx
                    .fail(
                        signature_error_cycle_status(&err),
                        err.to_string(),
                        Some(300),
                    )
                    .await;
            }
            if err.is_key_version_mismatch() {
                return ctx
                    .fail(
                        "key_version_mismatch",
                        "Key version mismatch — re-pairing required".to_string(),
                        Some(900),
                    )
                    .await;
            }
            let wait = err.retry_after_seconds().unwrap_or(10).max(10);
            return ctx
                .fail(
                    "reconcile_error",
                    format!("Reconcile ready state failed: {}", err),
                    Some(wait),
                )
                .await;
        }
    };
    let should_persist_trusted = ports
        .get_engine_status()
        .await
        .ok()
        .is_none_or(|status| status.last_cycle_status.as_deref() != Some("ok"));
    if should_persist_trusted {
        ports.persist_device_config(&identity, "trusted").await;
    }
    let stream_ids = match (reconcile.team_id.as_deref(), reconcile.user_id.as_deref()) {
        (Some(team_id), Some(user_id)) => Some((team_id, user_id)),
        _ => None,
    };
    let stream_generation = reconcile.generation;

    // Cross-generation peer reset fence (defense-in-depth alongside Cloud reconcileReadyState):
    // if another trusted device reset the portfolio stream (bumping portfolio_generation or
    // resetting the stream cursor behind our local cursor while local_generation is unset),
    // never silently adopt the new generation or push stale outbox rows from the old stream.
    let reset_fence_triggered = match (local_generation, stream_generation) {
        (Some(local_gen), Some(remote_gen)) => local_gen != remote_gen,
        (None, Some(_)) => {
            reconcile.cursor.is_some_and(|c| c < ctx.local_cursor)
                && (post_bootstrap
                    || reconcile.action != "NOOP"
                    || ports.has_pending_outbox().await.unwrap_or(false))
        }
        _ => false,
    };
    if reset_fence_triggered {
        warn!(
            "[DeviceSync] Local stream state (gen={:?}, cursor={}) is fenced against Cloud stream (gen={:?}, cursor={:?}); bootstrap required without revoking device trust",
            local_generation, ctx.local_cursor, stream_generation, reconcile.cursor
        );
        if let Some(snapshot) = reconcile.latest_snapshot.as_ref() {
            ports
                .mark_cycle_outcome(
                    "stale_cursor".to_string(),
                    ctx.started_at.elapsed().as_millis() as i64,
                    None,
                )
                .await
                .map_err(|e| e.to_string())?;
            return Ok(SyncCycleResult {
                status: "stale_cursor".to_string(),
                lock_version: 0,
                pushed_count: 0,
                pulled_count: 0,
                cursor: ctx.local_cursor,
                needs_bootstrap: true,
                bootstrap_snapshot_id: Some(snapshot.snapshot_id.clone()),
                bootstrap_snapshot_seq: Some(snapshot.oplog_seq),
                dead_letter_count: 0,
            });
        }
        ports
            .mark_cycle_outcome(
                "wait_snapshot".to_string(),
                ctx.started_at.elapsed().as_millis() as i64,
                Some((Utc::now() + chrono::Duration::seconds(30)).to_rfc3339()),
            )
            .await
            .map_err(|e| e.to_string())?;
        return Ok(SyncCycleResult {
            status: "wait_snapshot".to_string(),
            lock_version: 0,
            pushed_count: 0,
            pulled_count: 0,
            cursor: ctx.local_cursor,
            needs_bootstrap: false,
            bootstrap_snapshot_id: None,
            bootstrap_snapshot_seq: None,
            dead_letter_count: 0,
        });
    }

    let can_adopt_generation = local_generation.is_none()
        && stream_generation.is_some()
        && reconcile.cursor.is_none_or(|c| c >= ctx.local_cursor)
        && (matches!(reconcile.action.as_str(), "NOOP" | "PULL_TAIL")
            || (post_bootstrap && reconcile.action == "BOOTSTRAP_SNAPSHOT"));
    if can_adopt_generation {
        ports
            .set_portfolio_generation(stream_generation)
            .await
            .map_err(|e| e.to_string())?;
    }

    debug!(
        "[DeviceSync] Reconcile action={}, cursor={:?}",
        reconcile.action, reconcile.cursor
    );
    let has_pending = ports.has_pending_outbox().await.unwrap_or(false);
    match reconcile.action.as_str() {
        "NOOP" => {
            // The server's device cursor can advance before incoming changes are applied locally.
            let has_remote_changes = reconcile.cursor.is_some_and(|c| c > ctx.local_cursor);
            if !has_pending && !has_remote_changes {
                debug!(
                    "[DeviceSync] Reconcile action=NOOP and no pending outbox, skipping push+pull"
                );
                ports
                    .mark_cycle_outcome(
                        "ok".to_string(),
                        ctx.started_at.elapsed().as_millis() as i64,
                        None,
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                return Ok(SyncCycleResult {
                    status: "ok".to_string(),
                    lock_version: 0,
                    pushed_count: 0,
                    pulled_count: 0,
                    cursor: ctx.local_cursor,
                    needs_bootstrap: false,
                    bootstrap_snapshot_id: None,
                    bootstrap_snapshot_seq: None,
                    dead_letter_count: 0,
                });
            }
            debug!("[DeviceSync] Reconcile action=NOOP but has pending outbox or remote changes, proceeding with push+pull");
        }
        "BOOTSTRAP_SNAPSHOT" => {
            if post_bootstrap {
                // Bootstrap was just applied by the caller (e.g. run_ready_reconcile_state
                // or a pairing flow). The server doesn't know our updated cursor yet
                // because no push/pull has happened. Fall through to push+pull so the
                // server learns our actual cursor. If the cursor is genuinely stale,
                // the pull error handler will catch SYNC_CURSOR_TOO_OLD and return
                // stale_cursor at that point.
                debug!(
                    "[DeviceSync] Reconcile action=BOOTSTRAP_SNAPSHOT but post_bootstrap=true (cursor {}), proceeding with push+pull",
                    ctx.local_cursor
                );
            } else {
                ports
                    .mark_cycle_outcome(
                        "stale_cursor".to_string(),
                        ctx.started_at.elapsed().as_millis() as i64,
                        None,
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                return Ok(SyncCycleResult {
                    status: "stale_cursor".to_string(),
                    lock_version: 0,
                    pushed_count: 0,
                    pulled_count: 0,
                    cursor: ctx.local_cursor,
                    needs_bootstrap: true,
                    bootstrap_snapshot_id: reconcile
                        .latest_snapshot
                        .as_ref()
                        .map(|s| s.snapshot_id.clone()),
                    bootstrap_snapshot_seq: reconcile.latest_snapshot.as_ref().map(|s| s.oplog_seq),
                    dead_letter_count: 0,
                });
            }
        }
        "WAIT_SNAPSHOT" => {
            ports
                .mark_cycle_outcome(
                    "wait_snapshot".to_string(),
                    ctx.started_at.elapsed().as_millis() as i64,
                    Some((Utc::now() + chrono::Duration::seconds(30)).to_rfc3339()),
                )
                .await
                .map_err(|e| e.to_string())?;
            return Ok(SyncCycleResult {
                status: "wait_snapshot".to_string(),
                lock_version: 0,
                pushed_count: 0,
                pulled_count: 0,
                cursor: ctx.local_cursor,
                needs_bootstrap: false,
                bootstrap_snapshot_id: None,
                bootstrap_snapshot_seq: None,
                dead_letter_count: 0,
            });
        }
        "PULL_TAIL" => {
            // Proceed with normal push+pull flow
        }
        other => {
            log::warn!(
                "[DeviceSync] Unknown reconcile action '{}', proceeding with push+pull flow",
                other
            );
        }
    }

    ctx.lock_version = ports
        .acquire_cycle_lock()
        .await
        .map_err(|e| e.to_string())?;
    // Re-check consent at the outbound mutation boundary after async token
    // acquisition and reconciliation so turning Device Sync off mid-cycle
    // can never push edits queued after opt-out.
    match ports.is_portfolio_sync_enabled().await {
        Ok(false) => {
            return Ok(SyncCycleResult {
                status: "disabled".to_string(),
                lock_version: ctx.lock_version,
                pushed_count: 0,
                pulled_count: 0,
                cursor: ctx.local_cursor,
                needs_bootstrap: false,
                bootstrap_snapshot_id: None,
                bootstrap_snapshot_seq: None,
                dead_letter_count: 0,
            });
        }
        Ok(true) => {}
        Err(err) => {
            return ctx
                .fail(
                    "state_error",
                    format!("Failed to read Device Sync consent state: {}", err),
                    Some(15),
                )
                .await;
        }
    }
    ctx.local_cursor = ports.get_cursor().await.map_err(|e| e.to_string())?;
    debug!("[DeviceSync] Local cursor: {}", ctx.local_cursor);
    let lock_version = ctx.lock_version;
    let mut local_cursor = ctx.local_cursor;
    let mut server_cursor = match reconcile.cursor {
        Some(c) => c,
        None => {
            log::warn!(
                "[DeviceSync] Reconcile action '{}' returned no cursor, defaulting to 0",
                reconcile.action
            );
            0
        }
    };

    let pending = ports
        .list_pending_outbox(500)
        .await
        .map_err(|e| e.to_string())?;
    debug!(
        "[DeviceSync] Retrieved {} pending outbox events",
        pending.len()
    );
    let mut push_events = Vec::new();
    let mut push_event_ids = Vec::new();
    let mut invalid_entity_id_event_ids = Vec::new();
    let mut max_retry_count = 0;
    let current_key_version = identity.key_version.unwrap_or(1).max(1);
    let mut stale_key_version_event_ids = Vec::new();
    let mut future_key_version_event_ids = Vec::new();
    let mut push_batch_chars = 0usize;

    for event in pending {
        if !remote_entity_id_is_valid(&event.entity, &event.entity_id) {
            warn!(
                "[DeviceSync] Marking outbox event dead due to invalid entity_id (event_id={}, entity={:?}, entity_id={})",
                event.event_id,
                event.entity,
                event.entity_id
            );
            invalid_entity_id_event_ids.push(event.event_id.clone());
            continue;
        }
        let payload_key_version = event.payload_key_version.max(1);
        let plaintext_payload = match framed_sync_payload(&event) {
            Ok(value) => value,
            Err(err) => {
                return ctx
                    .fail(
                        "push_prepare_error",
                        format!("Sync payload decode failed: {err}"),
                        Some(15),
                    )
                    .await
            }
        };
        // The version tells the cloud which apps can read this change.
        let entity_name = sync_entity_name(&event.entity);
        let event_type = format!(
            "{}.{}.v{}",
            entity_name,
            sync_operation_name(&event.op),
            SNAPSHOT_SCHEMA_VERSION
        );
        let aad = crate::event_envelope::EventEnvelopeAad {
            event_id: &event.event_id,
            device_id: &device_id,
            event_type: &event_type,
            entity: entity_name,
            entity_id: &event.entity_id,
            client_timestamp: &event.client_timestamp,
            payload_key_version,
        };
        let encrypted_payload =
            match ports.encrypt_sync_payload(&plaintext_payload, &identity, &aad) {
                Ok(payload) => payload,
                Err(err) => {
                    return ctx
                        .fail(
                            "push_prepare_error",
                            format!("Push payload encryption failed: {}", err),
                            Some(15),
                        )
                        .await;
                }
            };
        // Byte-aware batching: stop before the relay batch cap; the remaining
        // events stay pending for the next cycle. A single oversized event
        // still goes alone so it can be rejected individually, not as a batch.
        if push_batch_chars + encrypted_payload.len() > MAX_PUSH_BATCH_CHARS
            && !push_events.is_empty()
        {
            debug!(
                "[DeviceSync] Push batch reached {} chars after {} events; deferring the rest",
                push_batch_chars,
                push_events.len()
            );
            break;
        }
        push_batch_chars += encrypted_payload.len();
        max_retry_count = max_retry_count.max(event.retry_count);
        push_event_ids.push(event.event_id.clone());
        if payload_key_version < current_key_version {
            stale_key_version_event_ids.push(event.event_id.clone());
        } else if payload_key_version > current_key_version {
            future_key_version_event_ids.push(event.event_id.clone());
        }
        push_events.push(SyncPushEventRequest {
            event_id: event.event_id,
            device_id: device_id.clone(),
            event_type,
            entity: event.entity,
            entity_id: event.entity_id,
            client_timestamp: event.client_timestamp,
            payload: encrypted_payload,
            payload_key_version,
        });
    }

    if !invalid_entity_id_event_ids.is_empty() {
        ports
            .mark_outbox_dead(
                invalid_entity_id_event_ids,
                Some("Remote sync requires a valid entity_id".to_string()),
                Some("invalid_entity_id".to_string()),
            )
            .await
            .map_err(|e| e.to_string())?;
    }

    let mut pushed_count = 0usize;
    let mut retryable_push_failure = None;
    let mut pushed_committed_range: Option<(i64, i64)> = None;
    if !push_events.is_empty() {
        // Final outbound consent gate immediately before pushing encrypted outbox
        // events so opt-out between outbox read and HTTP push cannot upload edits.
        if matches!(ports.is_portfolio_sync_enabled().await, Ok(false)) {
            return Ok(SyncCycleResult {
                status: "disabled".to_string(),
                lock_version,
                pushed_count: 0,
                pulled_count: 0,
                cursor: local_cursor,
                needs_bootstrap: false,
                bootstrap_snapshot_id: None,
                bootstrap_snapshot_seq: None,
                dead_letter_count: 0,
            });
        }
        match ports
            .push_events_with_stream(
                &token,
                &device_id,
                SyncPushRequest {
                    events: push_events,
                },
                stream_ids,
                stream_generation,
            )
            .await
        {
            Ok(push_response) => {
                if let (Some(from), Some(to)) =
                    (push_response.committed_from, push_response.committed_to)
                {
                    if from > 0 && to >= from {
                        pushed_committed_range = Some((from, to));
                    }
                }
                let mut sent_ids: Vec<String> = push_response
                    .accepted
                    .into_iter()
                    .map(|item| item.event_id)
                    .collect();
                sent_ids.extend(
                    push_response
                        .duplicate
                        .into_iter()
                        .map(|item| item.event_id),
                );
                pushed_count = sent_ids.len();
                ports
                    .mark_outbox_sent(sent_ids)
                    .await
                    .map_err(|e| e.to_string())?;
                ports
                    .mark_push_completed()
                    .await
                    .map_err(|e| e.to_string())?;
                server_cursor = server_cursor.max(push_response.server_cursor);
            }
            Err(err) => {
                if err.is_subscription_blocked() {
                    let wait = err.retry_after_seconds().unwrap_or(300).max(300);
                    return ctx
                        .fail("subscription_required", err.to_string(), Some(wait))
                        .await;
                }
                if err.is_update_required() {
                    return ctx
                        .fail(
                            "update_required",
                            "Update Wealthfolio to continue syncing".to_string(),
                            Some(6 * 60 * 60),
                        )
                        .await;
                }
                if err.is_device_revoked() {
                    ports.persist_device_config(&identity, "untrusted").await;
                    return Ok(ctx.fail_terminal("device_revoked", err.to_string()).await);
                }
                if err.is_device_not_ready() {
                    ports.persist_device_config(&identity, "untrusted").await;
                    return ctx.fail("not_ready", err.to_string(), None).await;
                }
                if err.is_device_signature_error() {
                    return ctx
                        .fail(
                            signature_error_cycle_status(&err),
                            err.to_string(),
                            Some(300),
                        )
                        .await;
                }
                if err.is_generation_mismatch() {
                    warn!(
                        "[DeviceSync] Portfolio stream generation mismatch during push; re-reconciling next cycle without revoking device trust"
                    );
                    return ctx
                        .fail("generation_mismatch", err.to_string(), Some(5))
                        .await;
                }
                let err_str = err.to_string();

                if err.is_key_version_mismatch() {
                    if !stale_key_version_event_ids.is_empty()
                        && future_key_version_event_ids.is_empty()
                    {
                        ports
                            .mark_outbox_dead(
                                stale_key_version_event_ids.clone(),
                                Some(err_str.clone()),
                                Some("key_version_mismatch".to_string()),
                            )
                            .await
                            .map_err(|e| e.to_string())?;

                        warn!(
                            "[DeviceSync] Dropped {} stale outbox events after key version mismatch (current_key_version={})",
                            stale_key_version_event_ids.len(),
                            current_key_version,
                        );
                        ports
                            .mark_cycle_outcome(
                                "ok".to_string(),
                                ctx.started_at.elapsed().as_millis() as i64,
                                None,
                            )
                            .await
                            .map_err(|e| e.to_string())?;
                        let dropped = stale_key_version_event_ids.len();
                        return Ok(SyncCycleResult {
                            status: "ok".to_string(),
                            lock_version,
                            pushed_count: 0,
                            pulled_count: 0,
                            cursor: local_cursor,
                            needs_bootstrap: false,
                            bootstrap_snapshot_id: None,
                            bootstrap_snapshot_seq: None,
                            dead_letter_count: dropped,
                        });
                    }

                    // Server key epoch rotated ahead of this device: preserve local
                    // pending outbox edits instead of dead-lettering them so they are
                    // not lost before re-pairing.
                    return ctx
                        .fail(
                            "key_version_mismatch",
                            "Key version mismatch — re-pairing required".to_string(),
                            Some(900),
                        )
                        .await;
                }

                let backoff =
                    backoff_seconds(max_retry_count).max(err.retry_after_seconds().unwrap_or(0));
                let retry_class = err.retry_class;
                match retry_class {
                    ApiRetryClass::ReauthRequired => {
                        ports
                            .schedule_outbox_retry(
                                push_event_ids,
                                30,
                                Some(err_str.clone()),
                                Some(retry_class_code(retry_class).to_string()),
                            )
                            .await
                            .map_err(|e| e.to_string())?;
                        warn!("[DeviceSync] Auth error during push — token may need refresh");
                        return ctx
                            .fail(
                                "auth_error",
                                "Authentication required".to_string(),
                                Some(30),
                            )
                            .await;
                    }
                    ApiRetryClass::Retryable => {
                        ports
                            .schedule_outbox_retry(
                                push_event_ids,
                                backoff,
                                Some(err_str),
                                Some(retry_class_code(retry_class).to_string()),
                            )
                            .await
                            .map_err(|e| e.to_string())?;
                        // Keep the original deadline while incoming changes arrive.
                        let retry_at =
                            (Utc::now() + chrono::Duration::seconds(backoff)).to_rfc3339();
                        retryable_push_failure = Some((format!("Push failed: {}", err), retry_at));
                    }
                    ApiRetryClass::Permanent => {
                        ports
                            .mark_outbox_dead(
                                push_event_ids,
                                Some(err_str),
                                Some(retry_class_code(retry_class).to_string()),
                            )
                            .await
                            .map_err(|e| e.to_string())?;
                        return ctx
                            .fail("push_error", format!("Push failed: {}", err), Some(backoff))
                            .await;
                    }
                }
            }
        }
    }

    ctx.pushed_count = pushed_count;

    if matches!(ports.is_portfolio_sync_enabled().await, Ok(false)) {
        return Ok(SyncCycleResult {
            status: "disabled".to_string(),
            lock_version,
            pushed_count,
            pulled_count: 0,
            cursor: local_cursor,
            needs_bootstrap: false,
            bootstrap_snapshot_id: None,
            bootstrap_snapshot_seq: None,
            dead_letter_count: 0,
        });
    }

    if !ports
        .verify_cycle_lock(lock_version)
        .await
        .map_err(|e| e.to_string())?
    {
        let _ = ports
            .mark_cycle_outcome(
                "preempted".to_string(),
                cycle_started_at.elapsed().as_millis() as i64,
                None,
            )
            .await;
        return Ok(SyncCycleResult {
            status: "preempted".to_string(),
            lock_version,
            pushed_count,
            pulled_count: 0,
            cursor: local_cursor,
            needs_bootstrap: false,
            bootstrap_snapshot_id: None,
            bootstrap_snapshot_seq: None,
            dead_letter_count: 0,
        });
    }

    if let (Some((committed_from, committed_to)), Some(expected_gen)) =
        (pushed_committed_range, stream_generation)
    {
        // When Cloud confirms our push occupied the exact contiguous range
        // immediately after `local_cursor`, no peer committed between our last
        // cursor and this push. Advance local cursor + ACK directly instead of
        // pulling and discarding our own just-pushed events.
        if committed_from == local_cursor + 1 && committed_to >= committed_from {
            local_cursor = committed_to;
            ctx.local_cursor = local_cursor;
            ports
                .set_cursor(local_cursor)
                .await
                .map_err(|e| e.to_string())?;
            if let Err(ack_err) = ports
                .ack_events(&token, &device_id, local_cursor, Some(expected_gen))
                .await
            {
                if ack_err.is_generation_mismatch() {
                    warn!(
                        "[DeviceSync] Portfolio stream generation changed during post-push ack; stopping cycle to re-reconcile"
                    );
                    return ctx
                        .fail("generation_mismatch", ack_err.to_string(), Some(5))
                        .await;
                }
                debug!(
                    "[DeviceSync] Non-fatal post-push ack_events error: {}",
                    ack_err
                );
            }
        }
    }

    let mut pulled_count = 0usize;
    let mut pull_summary = DeviceSyncPullSummary::default();
    let mut notified_pull_complete = false;
    if server_cursor > local_cursor {
        loop {
            if matches!(ports.is_portfolio_sync_enabled().await, Ok(false)) {
                if pulled_count > 0 && !notified_pull_complete {
                    let _ = ports.on_pull_complete(pulled_count, pull_summary).await;
                }
                return Ok(SyncCycleResult {
                    status: "disabled".to_string(),
                    lock_version,
                    pushed_count,
                    pulled_count,
                    cursor: local_cursor,
                    needs_bootstrap: false,
                    bootstrap_snapshot_id: None,
                    bootstrap_snapshot_seq: None,
                    dead_letter_count: 0,
                });
            }
            ctx.local_cursor = local_cursor;
            ctx.pulled_count = pulled_count;
            let prefer_inline = server_cursor.saturating_sub(local_cursor)
                <= crate::client::INLINE_EVENT_PULL_MAX_GAP;
            let pull_response = match ports
                .pull_events_with_hint(
                    &token,
                    &device_id,
                    Some(local_cursor),
                    Some(500),
                    prefer_inline,
                )
                .await
            {
                Ok(value) => value,
                Err(err) => {
                    if err.is_subscription_blocked() {
                        let wait = err.retry_after_seconds().unwrap_or(300).max(300);
                        return ctx
                            .fail("subscription_required", err.to_string(), Some(wait))
                            .await;
                    }
                    if err.is_device_revoked() {
                        ports.persist_device_config(&identity, "untrusted").await;
                        return Ok(ctx.fail_terminal("device_revoked", err.to_string()).await);
                    }
                    if err.is_device_not_ready() {
                        ports.persist_device_config(&identity, "untrusted").await;
                        return ctx.fail("not_ready", err.to_string(), None).await;
                    }
                    if err.is_device_signature_error() {
                        if pulled_count > 0 {
                            let _ = ports.on_pull_complete(pulled_count, pull_summary).await;
                        }
                        return ctx
                            .fail(
                                signature_error_cycle_status(&err),
                                err.to_string(),
                                Some(300),
                            )
                            .await;
                    }
                    if err.is_generation_mismatch() {
                        if pulled_count > 0 {
                            let _ = ports.on_pull_complete(pulled_count, pull_summary).await;
                        }
                        return ctx
                            .fail("generation_mismatch", err.to_string(), Some(5))
                            .await;
                    }
                    if err.retry_class == ApiRetryClass::ReauthRequired {
                        warn!("[DeviceSync] Auth error during pull — token may need refresh");
                        return ctx
                            .fail(
                                "auth_error",
                                "Authentication required".to_string(),
                                Some(30),
                            )
                            .await;
                    }
                    // The next change is from a newer app. Wait at it, keeping the
                    // cursor, rather than skip it; uploads above still went out.
                    // Pages applied before it still get their follow-up work.
                    if err.is_update_required() {
                        if pulled_count > 0 {
                            ports
                                .on_pull_complete(pulled_count, pull_summary)
                                .await
                                .map_err(|e| e.to_string())?;
                        }
                        return ctx
                            .fail(
                                "update_required",
                                "Update this app to receive changes from your other devices"
                                    .to_string(),
                                Some(UPDATE_REQUIRED_RETRY_SECS),
                            )
                            .await;
                    }
                    // Check for SYNC_CURSOR_TOO_OLD or integrity errors — trigger bootstrap
                    if let Some(code) = err.error_code.as_deref() {
                        if code == crate::error::SYNC_CURSOR_TOO_OLD
                            || crate::error::is_integrity_code(code)
                        {
                            warn!("[DeviceSync] Pull error code {} — bootstrap required", code);
                            let _ = ctx
                                .replay_store
                                .mark_engine_error(format!("Pull failed: {}", err))
                                .await;
                            let _ = ctx
                                .replay_store
                                .mark_cycle_outcome(
                                    "stale_cursor".to_string(),
                                    ctx.started_at.elapsed().as_millis() as i64,
                                    None,
                                )
                                .await;
                            // Extract bootstrap hints from details if available
                            let (snap_id, snap_seq) = extract_bootstrap_hints(&err.details);
                            return Ok(SyncCycleResult {
                                status: "stale_cursor".to_string(),
                                lock_version: ctx.lock_version,
                                pushed_count: ctx.pushed_count,
                                pulled_count: ctx.pulled_count,
                                cursor: ctx.local_cursor,
                                needs_bootstrap: true,
                                bootstrap_snapshot_id: snap_id,
                                bootstrap_snapshot_seq: snap_seq,
                                dead_letter_count: 0,
                            });
                        }
                    }
                    let wait = err.retry_after_seconds().unwrap_or(10).max(10);
                    return ctx
                        .fail("pull_error", format!("Pull failed: {}", err), Some(wait))
                        .await;
                }
            };

            if let (Some(expected_gen), Some(page_gen)) =
                (stream_generation, pull_response.generation)
            {
                if page_gen != expected_gen {
                    warn!(
                        "[DeviceSync] Portfolio stream generation changed mid-pull ({} -> {}); aborting pull to re-reconcile",
                        expected_gen, page_gen
                    );
                    if pulled_count > 0 {
                        ports
                            .on_pull_complete(pulled_count, pull_summary)
                            .await
                            .map_err(|e| e.to_string())?;
                    }
                    return ctx
                        .fail(
                            "generation_mismatch",
                            format!(
                                "Portfolio generation changed mid-pull ({} -> {})",
                                expected_gen, page_gen
                            ),
                            Some(5),
                        )
                        .await;
                }
            }

            if let Some(gc_watermark) = pull_response.gc_watermark {
                if local_cursor < gc_watermark {
                    return ctx
                        .fail(
                            "stale_cursor",
                            format!(
                                "Cursor {} is older than pull GC watermark {}",
                                local_cursor, gc_watermark
                            ),
                            None,
                        )
                        .await;
                }
            }

            let self_event_ids: Vec<String> = pull_response
                .events
                .iter()
                .filter(|event| event.device_id == device_id)
                .map(|event| event.event_id.clone())
                .collect();
            let known_self_event_ids = if self_event_ids.is_empty() {
                std::collections::HashSet::new()
            } else {
                match ports.known_outbox_event_ids(self_event_ids).await {
                    Ok(ids) => ids,
                    Err(err) => {
                        return ctx
                            .fail(
                                "replay_error",
                                format!("Failed to check local outbox for self events: {err}"),
                                Some(10),
                            )
                            .await;
                    }
                }
            };

            let mut decoded_events: Vec<ReplayEvent> =
                Vec::with_capacity(pull_response.events.len());
            for remote_event in pull_response.events {
                // Authenticate and decrypt BEFORE interpreting event metadata
                // (`device_id`, `entity`, `event_type`). For `wf-ev2:` envelopes, this
                // cryptographically binds every metadata field to the ciphertext so a
                // tampered event cannot spoof a self-originated, unknown-entity, or
                // snapshot control skip; stripping `wf-ev2:` also fails Poly1305 verification.
                let decrypted = match ports.decrypt_sync_payload(&remote_event, &identity) {
                    Ok(payload) => payload,
                    Err(err) => {
                        if pulled_count > 0 {
                            let _ = ports.on_pull_complete(pulled_count, pull_summary).await;
                        }
                        if err == crate::event_envelope::UNSUPPORTED_EVENT_ENVELOPE_VERSION {
                            return ctx
                                .fail(
                                    "update_required",
                                    "Update this app to receive changes from your other devices"
                                        .to_string(),
                                    Some(UPDATE_REQUIRED_RETRY_SECS),
                                )
                                .await;
                        }
                        let message = if uuid::Uuid::parse_str(&remote_event.event_id).is_ok() {
                            format!(
                                "Replay decrypt failed for event {}: {}",
                                remote_event.event_id, err
                            )
                        } else {
                            format!("Replay decrypt failed: {}", err)
                        };
                        return ctx.fail("replay_error", message, Some(10)).await;
                    }
                };
                if remote_event.device_id == device_id
                    && known_self_event_ids.contains(&remote_event.event_id)
                {
                    continue;
                }
                let local_entity = match sync_entity_from_remote(&remote_event.entity) {
                    Some(entity) => entity,
                    None => {
                        warn!(
                            "[DeviceSync] Skipping unknown remote sync entity: entity={} event_id={} seq={}",
                            remote_event.entity, remote_event.event_id, remote_event.seq
                        );
                        continue;
                    }
                };
                let local_op = match parse_event_operation(&remote_event.event_type) {
                    Some(op) => op,
                    None => {
                        if local_entity == SyncEntity::Snapshot {
                            debug!(
                                "[DeviceSync] Skipping snapshot control event during replay: event_id={} event_type={} seq={}",
                                remote_event.event_id, remote_event.event_type, remote_event.seq
                            );
                            continue;
                        }
                        warn!(
                            "[DeviceSync] Replay blocked: unsupported event type '{}' for event {}",
                            remote_event.event_type, remote_event.event_id
                        );
                        return ctx
                            .fail(
                                "replay_blocked",
                                format!(
                                    "Replay blocked: unsupported event type '{}' for event {}",
                                    remote_event.event_type, remote_event.event_id
                                ),
                                Some(6 * 60 * 60),
                            )
                            .await;
                    }
                };
                let decoded_payload = decrypted
                    .plaintext
                    .strip_prefix(CATEGORY_MERGE_PAYLOAD_HEADER)
                    .unwrap_or(&decrypted.plaintext);
                let payload_json: serde_json::Value = match serde_json::from_str(decoded_payload) {
                    Ok(payload) => payload,
                    Err(err) => {
                        return ctx
                            .fail(
                                "replay_error",
                                format!(
                                    "Replay payload decode failed for event {}: {}",
                                    remote_event.event_id, err
                                ),
                                Some(10),
                            )
                            .await;
                    }
                };

                // For `wf-ev2:` events, forward the exact canonical UTC millisecond timestamp
                // authenticated in the AAD so LWW never observes non-RFC3339 offsets (e.g.
                // `+02`/`+0200`) that would trigger lexical fallback. Legacy `v1` events keep
                // their wire timestamp unchanged.
                let client_timestamp = decrypted
                    .authenticated_client_timestamp
                    .unwrap_or(remote_event.client_timestamp);

                decoded_events.push(ReplayEvent {
                    entity: local_entity,
                    entity_id: remote_event.entity_id,
                    op: local_op,
                    event_id: remote_event.event_id,
                    client_timestamp,
                    seq: remote_event.seq,
                    payload: payload_json,
                });
            }

            // Re-check consent immediately before applying downloaded events
            // so turning Device Sync off during a pull page stops before local apply.
            if matches!(ports.is_portfolio_sync_enabled().await, Ok(false)) {
                if pulled_count > 0 && !notified_pull_complete {
                    let _ = ports.on_pull_complete(pulled_count, pull_summary).await;
                }
                return Ok(SyncCycleResult {
                    status: "disabled".to_string(),
                    lock_version,
                    pushed_count,
                    pulled_count,
                    cursor: local_cursor,
                    needs_bootstrap: false,
                    bootstrap_snapshot_id: None,
                    bootstrap_snapshot_seq: None,
                    dead_letter_count: 0,
                });
            }

            let applied_count = match ports
                .apply_remote_events_lww_batch(decoded_events.clone())
                .await
            {
                Ok(applied) => {
                    if applied > 0 {
                        for event in &decoded_events {
                            pull_summary.record_applied(event.entity, &event.entity_id, event.op);
                        }
                    }
                    applied
                }
                Err(err) => {
                    if decoded_events
                        .iter()
                        .any(|event| event.entity.requires_atomic_replay(&event.payload))
                    {
                        if pulled_count > 0 {
                            let _ = ports.on_pull_complete(pulled_count, pull_summary).await;
                        }
                        return ctx
                            .fail(
                                "replay_blocked",
                                format!("Category merge replay blocked: {err}"),
                                Some(10),
                            )
                            .await;
                    }
                    // Transient SQLite / OS failures (SQLITE_BUSY, disk full, I/O error)
                    // must NOT advance the cursor or park healthy events.
                    if is_transient_storage_error(&err) {
                        if pulled_count > 0 {
                            let _ = ports.on_pull_complete(pulled_count, pull_summary).await;
                        }
                        return ctx
                            .fail(
                                "replay_error",
                                format!("Batch replay apply failed: {err}"),
                                Some(10),
                            )
                            .await;
                    }
                    // Non-transient batch failure (for example a pre-existing orphan FK
                    // violation in the local DB that no event in this page wrote): fall back
                    // one event at a time so healthy events still apply and any individual
                    // failing event is parked instead of permanently wedging sync.
                    warn!(
                        "[DeviceSync] Non-transient batch replay failed ({err}); falling back to per-event replay"
                    );
                    let mut fallback_applied = 0usize;
                    for event in decoded_events {
                        match ports.apply_remote_event_lww(event.clone()).await {
                            Ok(applied) => {
                                if applied {
                                    fallback_applied += 1;
                                    pull_summary.record_applied(
                                        event.entity,
                                        &event.entity_id,
                                        event.op,
                                    );
                                }
                            }
                            Err(single_err) if is_transient_storage_error(&single_err) => {
                                if pulled_count + fallback_applied > 0 {
                                    let _ = ports
                                        .on_pull_complete(
                                            pulled_count + fallback_applied,
                                            pull_summary,
                                        )
                                        .await;
                                }
                                return ctx
                                    .fail(
                                        "replay_error",
                                        format!("Per-event replay apply failed: {single_err}"),
                                        Some(10),
                                    )
                                    .await;
                            }
                            Err(single_err) => {
                                warn!(
                                    "[DeviceSync] Skipping per-event replay failure: entity={:?} entity_id={} event_id={} seq={} error={}",
                                    event.entity,
                                    event.entity_id,
                                    event.event_id,
                                    event.seq,
                                    single_err
                                );
                            }
                        }
                    }
                    fallback_applied
                }
            };
            pulled_count += applied_count;

            if pull_response.next_cursor < local_cursor {
                return Err(format!(
                    "Server returned non-monotonic cursor ({} < {})",
                    pull_response.next_cursor, local_cursor
                ));
            }
            local_cursor = pull_response.next_cursor;
            ports
                .set_cursor(local_cursor)
                .await
                .map_err(|e| e.to_string())?;
            // Notify UI immediately once the final page commits locally so it
            // does not block behind the server ACK round-trip.
            if !pull_response.has_more && pulled_count > 0 && !notified_pull_complete {
                ports
                    .on_pull_complete(pulled_count, pull_summary.clone())
                    .await
                    .map_err(|e| e.to_string())?;
                notified_pull_complete = true;
            }
            // Confirm explicitly applied progress to the server after local SQLite commit.
            if let Err(ack_err) = ports
                .ack_events(&token, &device_id, local_cursor, stream_generation)
                .await
            {
                if ack_err.is_generation_mismatch() {
                    warn!(
                        "[DeviceSync] Portfolio stream generation changed during ack; stopping pull loop to re-reconcile"
                    );
                    ctx.local_cursor = local_cursor;
                    ctx.pulled_count = pulled_count;
                    if pulled_count > 0 && !notified_pull_complete {
                        ports
                            .on_pull_complete(pulled_count, pull_summary)
                            .await
                            .map_err(|e| e.to_string())?;
                    }
                    return ctx
                        .fail("generation_mismatch", ack_err.to_string(), Some(5))
                        .await;
                }
                debug!("[DeviceSync] Non-fatal ack_events error: {}", ack_err);
            }

            if !pull_response.has_more {
                break;
            }
        }
        ports
            .mark_pull_completed()
            .await
            .map_err(|e| e.to_string())?;
    }

    if local_cursor > 20_000 {
        let prune_seq = local_cursor - 10_000;
        let _ = ports.prune_applied_events_up_to_seq(prune_seq).await;
    }

    let (status, next_retry_at) = if let Some((message, retry_at)) = retryable_push_failure {
        ports
            .mark_engine_error(message)
            .await
            .map_err(|e| e.to_string())?;
        ("push_error", Some(retry_at))
    } else {
        ("ok", None)
    };
    let duration_ms = cycle_started_at.elapsed().as_millis() as i64;
    ports
        .mark_cycle_outcome(status.to_string(), duration_ms, next_retry_at)
        .await
        .map_err(|e| e.to_string())?;

    if pulled_count > 0 && !notified_pull_complete {
        ports
            .on_pull_complete(pulled_count, pull_summary)
            .await
            .map_err(|e| e.to_string())?;
    }

    info!(
        "[DeviceSync] Cycle status={} pushed={} pulled={} cursor={} duration_ms={}",
        status, pushed_count, pulled_count, local_cursor, duration_ms
    );

    Ok(SyncCycleResult {
        status: status.to_string(),
        lock_version,
        pushed_count,
        pulled_count,
        cursor: local_cursor,
        needs_bootstrap: false,
        bootstrap_snapshot_id: None,
        bootstrap_snapshot_seq: None,
        dead_letter_count: 0,
    })
}

fn is_transient_storage_error(err: &str) -> bool {
    let lower = err.to_ascii_lowercase();
    lower.contains("database is locked")
        || lower.contains("database is busy")
        || lower.contains("sqlite_busy")
        || lower.contains("sqlite_locked")
        || lower.contains("database table is locked")
        || lower.contains("disk i/o")
        || lower.contains("i/o error")
        || lower.contains("disk full")
        || lower.contains("no space left")
}

fn signature_error_cycle_status(err: &TransportError) -> &'static str {
    if err.is_device_signature_expired() {
        "clock_skew"
    } else {
        "device_signature_error"
    }
}

fn compute_jitter_ms() -> u64 {
    let jitter_bound = DEVICE_SYNC_INTERVAL_JITTER_SECS.saturating_mul(1000);
    if jitter_bound > 0 {
        Utc::now().timestamp_millis().unsigned_abs() % jitter_bound
    } else {
        0
    }
}

#[cfg(test)]
async fn compute_cycle_delay_ms<P>(ports: &P, jitter_ms: u64) -> u64
where
    P: OutboxStore + ReplayStore + Send + Sync,
{
    compute_cycle_delay_ms_with_realtime(ports, jitter_ms, false).await
}

async fn compute_cycle_delay_ms_with_realtime<P>(
    ports: &P,
    jitter_ms: u64,
    realtime_connected: bool,
) -> u64
where
    P: OutboxStore + ReplayStore + Send + Sync,
{
    let base_interval_secs = if realtime_connected {
        DEVICE_SYNC_REALTIME_SAFETY_POLL_SECS
    } else {
        DEVICE_SYNC_PERIODIC_INTERVAL_SECS
    };
    let mut delay_ms = base_interval_secs.saturating_mul(1000) + jitter_ms;
    let mut pause_outbox_short_circuit = false;

    if let Ok(engine_status) = ports.get_engine_status().await {
        pause_outbox_short_circuit = matches!(
            engine_status.last_cycle_status.as_deref(),
            Some(
                "subscription_required"
                    | "subscription_check_error"
                    | "update_required"
                    | "key_version_mismatch"
                    | "not_ready"
                    | "reconcile_error"
                    | "clock_skew"
                    | "device_signature_error"
                    | "wait_snapshot"
                    | "stale_cursor"
                    | "generation_mismatch"
            )
        );
        if let Some(next_retry_at) = engine_status.next_retry_at.as_deref() {
            if let Some(wait_ms) = millis_until_rfc3339(next_retry_at) {
                delay_ms = wait_ms.saturating_add(jitter_ms).max(1_000);
            }
        }
    }

    if !pause_outbox_short_circuit {
        if ports.has_pending_outbox().await.unwrap_or(false) {
            delay_ms = delay_ms.min(2_000 + (jitter_ms % 500));
        } else if let Ok(Some(retry_at)) = ports.next_outbox_retry_at().await {
            // Waiting uploads need a wake even if a download changed the cycle deadline.
            if let Some(wait_ms) = millis_until_rfc3339(&retry_at) {
                delay_ms = delay_ms.min(wait_ms.saturating_add(jitter_ms).max(1_000));
            }
        }
    }

    delay_ms
}

fn not_ready_backoff_ms(consecutive_not_ready: u32) -> u64 {
    if consecutive_not_ready <= DEVICE_SYNC_NOT_READY_BACKOFF_AFTER {
        return 0;
    }

    let exponent = (consecutive_not_ready - DEVICE_SYNC_NOT_READY_BACKOFF_AFTER).min(4);
    let delay_secs = DEVICE_SYNC_PERIODIC_INTERVAL_SECS
        .saturating_mul(1_u64 << exponent)
        .min(DEVICE_SYNC_NOT_READY_BACKOFF_CAP_SECS);
    delay_secs.saturating_mul(1000)
}

async fn prune_sync_outbox_if_due<P>(ports: &P, next_prune_at: &mut tokio::time::Instant)
where
    P: ReplayStore + Send + Sync,
{
    let now_instant = tokio::time::Instant::now();
    if now_instant < *next_prune_at {
        return;
    }

    *next_prune_at = now_instant + Duration::from_secs(DEVICE_SYNC_OUTBOX_PRUNE_INTERVAL_SECS);
    let now = Utc::now();
    match ports
        .prune_sync_outbox(
            now - chrono::Duration::days(DEVICE_SYNC_SENT_OUTBOX_RETENTION_DAYS),
            now - chrono::Duration::days(DEVICE_SYNC_DEAD_OUTBOX_RETENTION_DAYS),
        )
        .await
    {
        Ok(deleted) if deleted > 0 => {
            debug!("[DeviceSync] Pruned {} old sync outbox row(s)", deleted);
        }
        Ok(_) => {}
        Err(err) => warn!("[DeviceSync] Failed to prune sync outbox: {}", err),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WakeKind {
    Local,
    Remote,
}

async fn wait_for_wake_debounce(runtime: &DeviceSyncRuntimeState, kind: WakeKind) {
    let quiet_ms = match kind {
        WakeKind::Local => DEVICE_SYNC_WAKE_DEBOUNCE_MS,
        WakeKind::Remote => DEVICE_SYNC_REMOTE_WAKE_DEBOUNCE_MS,
    };
    wait_for_wake_debounce_with_limits(
        runtime,
        Duration::from_millis(quiet_ms),
        Duration::from_millis(DEVICE_SYNC_WAKE_DEBOUNCE_MAX_WAIT_MS),
    )
    .await;
}

async fn should_allow_remote_wakes<P>(ports: &P, not_ready_delay_ms: u64) -> bool
where
    P: ReplayStore + Send + Sync,
{
    if not_ready_delay_ms > 0 {
        return false;
    }
    let Ok(engine_status) = ports.get_engine_status().await else {
        return true;
    };
    !matches!(
        engine_status.last_cycle_status.as_deref(),
        Some(
            "update_required"
                | "replay_blocked"
                | "subscription_required"
                | "subscription_check_error"
                | "key_version_mismatch"
                | "not_ready"
                | "config_error"
                | "clock_skew"
                | "device_signature_error"
                | "stale_cursor"
        )
    )
}

async fn wait_for_next_cycle_with_check<F, Fut>(
    runtime: &DeviceSyncRuntimeState,
    delay_ms: u64,
    disconnected_delay_ms: u64,
    mut allow_remote_wake: F,
) -> Option<WakeKind>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let sleep_started = tokio::time::Instant::now();
    let sleep = tokio::time::sleep(Duration::from_millis(delay_ms));
    tokio::pin!(sleep);
    let mut rt_rx = runtime.subscribe_realtime_connected();
    let mut was_connected = *rt_rx.borrow_and_update();

    loop {
        tokio::select! {
            _ = &mut sleep => return None,
            _ = runtime.wait_for_sync_work() => return Some(WakeKind::Local),
            _ = runtime.wait_for_remote_sync_work() => {
                // Re-evaluate hold state dynamically when a poke arrives so that
                // a restore or external cycle clearing `stale_cursor` /
                // `update_required` immediately re-enables realtime pokes.
                if allow_remote_wake().await {
                    return Some(WakeKind::Remote);
                }
            }
            changed = rt_rx.changed() => {
                if changed.is_err() {
                    return None;
                }
                let now_connected = *rt_rx.borrow_and_update();
                if was_connected && !now_connected {
                    // Realtime dropped while sleeping on the extended connected cadence:
                    // tighten the remaining sleep to the disconnected fallback without
                    // firing an immediate cycle (and without shortening explicit backoffs).
                    let fallback_deadline =
                        sleep_started + Duration::from_millis(disconnected_delay_ms);
                    if fallback_deadline < sleep.deadline() {
                        sleep.as_mut().reset(fallback_deadline);
                    }
                }
                was_connected = now_connected;
            }
        }
    }
}

#[cfg(test)]
async fn wait_for_next_cycle(
    runtime: &DeviceSyncRuntimeState,
    delay_ms: u64,
    disconnected_delay_ms: u64,
    allow_remote_wake: bool,
) -> Option<WakeKind> {
    wait_for_next_cycle_with_check(runtime, delay_ms, disconnected_delay_ms, || async move {
        allow_remote_wake
    })
    .await
}

async fn wait_for_wake_debounce_with_limits(
    runtime: &DeviceSyncRuntimeState,
    quiet_for: Duration,
    max_wait: Duration,
) {
    let quiet_sleep = tokio::time::sleep(quiet_for);
    let max_sleep = tokio::time::sleep(max_wait);
    tokio::pin!(quiet_sleep);
    tokio::pin!(max_sleep);

    loop {
        tokio::select! {
            _ = &mut max_sleep => break,
            _ = &mut quiet_sleep => break,
            _ = runtime.wait_for_sync_work() => {
                quiet_sleep.as_mut().reset(tokio::time::Instant::now() + quiet_for);
            }
            _ = runtime.wait_for_remote_sync_work() => {
                quiet_sleep.as_mut().reset(tokio::time::Instant::now() + quiet_for);
            }
        }
    }
}

pub async fn run_background_loop<P>(runtime: Arc<DeviceSyncRuntimeState>, ports: Arc<P>)
where
    P: OutboxStore + ReplayStore + SyncTransport + CredentialStore + Send + Sync,
{
    let mut consecutive_not_ready: u32 = 0;
    let mut next_prune_at =
        tokio::time::Instant::now() + Duration::from_secs(DEVICE_SYNC_OUTBOX_PRUNE_INTERVAL_SECS);
    loop {
        // A wake can race logout's startup check. Never keep a worker alive
        // without a session, even if it was spawned just after shutdown.
        match ports.has_cloud_session() {
            Ok(true) => {}
            Ok(false) => break,
            Err(err) => {
                warn!(
                    "[DeviceSync] Could not read cloud session; retrying: {}",
                    err
                );
                tokio::time::sleep(Duration::from_secs(60)).await;
                continue;
            }
        }
        let identity = ports.get_sync_identity();
        if !sync_identity_can_run_background(identity.clone()) {
            if sync_identity_is_revoked(identity) {
                info!("[DeviceSync] Device appears revoked. Stopping background engine.");
            } else {
                debug!("[DeviceSync] Sync identity is not configured. Stopping background engine.");
            }
            break;
        }

        if !ports.is_portfolio_sync_enabled().await.unwrap_or(false) {
            info!(
                "[DeviceSync] Device Sync is disabled on this device. Stopping background engine."
            );
            break;
        }

        if ports.is_sync_paused().await.unwrap_or(false) {
            let _ = tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(DEVICE_SYNC_PERIODIC_INTERVAL_SECS)) => false,
                _ = runtime.wait_for_sync_work() => true,
            };
            continue;
        }

        let cycle_result = runtime.run_cycle_serialized(ports.as_ref(), false).await;
        if let Err(err) = &cycle_result {
            warn!("[DeviceSync] Background cycle failed: {}", err);
            consecutive_not_ready = 0;
        }
        if let Ok(result) = &cycle_result {
            debug!(
                "[DeviceSync] Cycle complete status={} needs_bootstrap={} cursor={} pushed={} pulled={}",
                result.status,
                result.needs_bootstrap,
                result.cursor,
                result.pushed_count,
                result.pulled_count
            );
            if result.status == "device_revoked" {
                info!("[DeviceSync] Device revoked on server. Stopping background engine.");
                break;
            }
            if result.status == "not_ready" || result.status == "config_error" {
                consecutive_not_ready += 1;
                if sync_identity_is_revoked(ports.get_sync_identity()) {
                    info!("[DeviceSync] Device appears revoked. Stopping background engine.");
                    break;
                }
                if consecutive_not_ready == 5 {
                    info!(
                        "[DeviceSync] {} consecutive not_ready/config_error cycles. Keeping background engine alive.",
                        consecutive_not_ready
                    );
                }
            } else {
                consecutive_not_ready = 0;
            }
        }

        prune_sync_outbox_if_due(ports.as_ref(), &mut next_prune_at).await;

        let jitter_ms = compute_jitter_ms();
        let connected = runtime.is_realtime_connected();
        let mut delay_ms =
            compute_cycle_delay_ms_with_realtime(ports.as_ref(), jitter_ms, connected).await;
        let mut disconnected_delay_ms = if connected {
            compute_cycle_delay_ms_with_realtime(ports.as_ref(), jitter_ms, false).await
        } else {
            delay_ms
        };
        let not_ready_delay_ms = not_ready_backoff_ms(consecutive_not_ready);
        if not_ready_delay_ms > 0 {
            delay_ms = delay_ms.max(not_ready_delay_ms);
            disconnected_delay_ms = disconnected_delay_ms.max(not_ready_delay_ms);
        }
        if let Some(wake_kind) =
            wait_for_next_cycle_with_check(&runtime, delay_ms, disconnected_delay_ms, || {
                should_allow_remote_wakes(ports.as_ref(), not_ready_delay_ms)
            })
            .await
        {
            wait_for_wake_debounce(&runtime, wake_kind).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Arc;
    use tokio::sync::Mutex;
    use wealthfolio_core::sync::SyncEngineStatus;

    type AckCallsLog = Arc<Mutex<Vec<(i64, Option<i32>)>>>;

    #[derive(Clone)]
    struct TestPorts {
        has_cloud_session: bool,
        session_read_results: Arc<std::sync::Mutex<VecDeque<Result<bool, String>>>>,
        reconcile_error: Option<TransportError>,
        token_lookup_gate: Option<(Arc<Mutex<()>>, Arc<tokio::sync::Notify>)>,
        cursor: i64,
        portfolio_generation: Arc<Mutex<Option<i32>>>,
        reconcile_generations: Arc<Mutex<Vec<Option<i32>>>>,
        identity: Option<SyncIdentity>,
        sync_state: Result<SyncState, String>,
        fail_mark_cycle_outcome: bool,
        pending_outbox: Arc<Mutex<Vec<wealthfolio_core::sync::SyncOutboxEvent>>>,
        dead_outbox_batches: Arc<Mutex<Vec<Vec<String>>>>,
        pull_responses: Arc<Mutex<VecDeque<crate::SyncPullResponse>>>,
        pull_cursors: Arc<Mutex<Vec<Option<i64>>>>,
        pull_inline_hints: Arc<Mutex<Vec<bool>>>,
        set_cursor_calls: Arc<Mutex<Vec<i64>>>,
        ack_calls: AckCallsLog,
        ack_error: Option<TransportError>,
        call_order: Arc<Mutex<Vec<String>>>,
        applied_events: Arc<Mutex<Vec<ReplayEvent>>>,
        fail_batch_replay: bool,
        per_event_apply_calls: Arc<AtomicUsize>,
        pull_complete_counts: Arc<Mutex<Vec<usize>>>,
        pull_complete_summaries: Arc<Mutex<Vec<DeviceSyncPullSummary>>>,
        push_error: Option<TransportError>,
        push_batches: Arc<Mutex<Vec<Vec<String>>>>,
        pushed_events: Arc<Mutex<Vec<SyncPushEventRequest>>>,
        pushed_event_types: Arc<Mutex<Vec<String>>>,
        push_server_cursor: Option<i64>,
        push_committed_range: Option<(i64, i64)>,
        pull_error: Option<TransportError>,
        reconcile_response: crate::ReconcileReadyStateResponse,
        persisted_trust_states: Arc<Mutex<Vec<String>>>,
        cycle_outcomes: Arc<Mutex<Vec<String>>>,
        last_cycle_retry_at: Arc<Mutex<Option<String>>>,
        engine_errors: Arc<Mutex<Vec<String>>>,
        prune_calls: Arc<AtomicUsize>,
        reconcile_delay_ms: u64,
        active_reconcile_count: Arc<AtomicUsize>,
        max_active_reconcile_count: Arc<AtomicUsize>,
        portfolio_sync_enabled: Arc<AtomicBool>,
        disable_on_outbox_read: Arc<AtomicBool>,
        disable_on_pull: Arc<AtomicBool>,
    }

    impl TestPorts {
        fn new(identity: Option<SyncIdentity>, sync_state: Result<SyncState, String>) -> Self {
            Self {
                has_cloud_session: true,
                session_read_results: Arc::new(std::sync::Mutex::new(VecDeque::new())),
                reconcile_error: None,
                token_lookup_gate: None,
                cursor: 0,
                portfolio_generation: Arc::new(Mutex::new(None)),
                reconcile_generations: Arc::new(Mutex::new(Vec::new())),
                identity,
                sync_state,
                fail_mark_cycle_outcome: false,
                pending_outbox: Arc::new(Mutex::new(Vec::new())),
                dead_outbox_batches: Arc::new(Mutex::new(Vec::new())),
                pull_responses: Arc::new(Mutex::new(VecDeque::new())),
                pull_cursors: Arc::new(Mutex::new(Vec::new())),
                pull_inline_hints: Arc::new(Mutex::new(Vec::new())),
                set_cursor_calls: Arc::new(Mutex::new(Vec::new())),
                ack_calls: Arc::new(Mutex::new(Vec::new())),
                ack_error: None,
                call_order: Arc::new(Mutex::new(Vec::new())),
                applied_events: Arc::new(Mutex::new(Vec::new())),
                fail_batch_replay: false,
                per_event_apply_calls: Arc::new(AtomicUsize::new(0)),
                pull_complete_counts: Arc::new(Mutex::new(Vec::new())),
                pull_complete_summaries: Arc::new(Mutex::new(Vec::new())),
                push_error: None,
                push_batches: Arc::new(Mutex::new(Vec::new())),
                pushed_events: Arc::new(Mutex::new(Vec::new())),
                pushed_event_types: Arc::new(Mutex::new(Vec::new())),
                push_server_cursor: None,
                push_committed_range: None,
                pull_error: None,
                reconcile_response: crate::ReconcileReadyStateResponse {
                    action: "NOOP".to_string(),
                    cursor: Some(0),
                    latest_snapshot: None,
                    generation: Some(1),
                    user_id: None,
                    team_id: None,
                },
                persisted_trust_states: Arc::new(Mutex::new(Vec::new())),
                cycle_outcomes: Arc::new(Mutex::new(Vec::new())),
                last_cycle_retry_at: Arc::new(Mutex::new(None)),
                engine_errors: Arc::new(Mutex::new(Vec::new())),
                prune_calls: Arc::new(AtomicUsize::new(0)),
                reconcile_delay_ms: 0,
                active_reconcile_count: Arc::new(AtomicUsize::new(0)),
                max_active_reconcile_count: Arc::new(AtomicUsize::new(0)),
                portfolio_sync_enabled: Arc::new(AtomicBool::new(true)),
                disable_on_outbox_read: Arc::new(AtomicBool::new(false)),
                disable_on_pull: Arc::new(AtomicBool::new(false)),
            }
        }

        fn with_reconcile_delay_ms(mut self, delay_ms: u64) -> Self {
            self.reconcile_delay_ms = delay_ms;
            self
        }
    }

    #[async_trait]
    impl OutboxStore for TestPorts {
        async fn list_pending_outbox(
            &self,
            limit: i64,
        ) -> Result<Vec<wealthfolio_core::sync::SyncOutboxEvent>, String> {
            if self.disable_on_outbox_read.swap(false, Ordering::SeqCst) {
                self.portfolio_sync_enabled.store(false, Ordering::SeqCst);
            }
            let pending = self.pending_outbox.lock().await.clone();
            let max = usize::try_from(limit.max(0)).unwrap_or(usize::MAX);
            let now = Utc::now().to_rfc3339();
            Ok(pending
                .into_iter()
                .filter(|event| {
                    !event.sent
                        && event.status == wealthfolio_core::sync::SyncOutboxStatus::Pending
                        && event
                            .next_retry_at
                            .as_deref()
                            .is_none_or(|retry_at| retry_at <= now.as_str())
                })
                .take(max)
                .collect())
        }

        async fn mark_outbox_dead(
            &self,
            event_ids: Vec<String>,
            _error_message: Option<String>,
            _error_code: Option<String>,
        ) -> Result<(), String> {
            if !event_ids.is_empty() {
                self.dead_outbox_batches
                    .lock()
                    .await
                    .push(event_ids.clone());
                let mut pending = self.pending_outbox.lock().await;
                pending.retain(|event| !event_ids.iter().any(|id| id == &event.event_id));
            }
            Ok(())
        }

        async fn mark_outbox_sent(&self, event_ids: Vec<String>) -> Result<(), String> {
            for event in self.pending_outbox.lock().await.iter_mut() {
                if event_ids.contains(&event.event_id) {
                    event.sent = true;
                    event.status = wealthfolio_core::sync::SyncOutboxStatus::Sent;
                }
            }
            Ok(())
        }

        async fn schedule_outbox_retry(
            &self,
            event_ids: Vec<String>,
            delay_seconds: i64,
            error_message: Option<String>,
            error_code: Option<String>,
        ) -> Result<(), String> {
            let retry_at = (Utc::now() + chrono::Duration::seconds(delay_seconds)).to_rfc3339();
            for event in self.pending_outbox.lock().await.iter_mut() {
                if event_ids.contains(&event.event_id) {
                    event.retry_count += 1;
                    event.next_retry_at = Some(retry_at.clone());
                    event.last_error = error_message.clone();
                    event.last_error_code = error_code.clone();
                }
            }
            Ok(())
        }

        async fn mark_push_completed(&self) -> Result<(), String> {
            Ok(())
        }

        async fn has_pending_outbox(&self) -> Result<bool, String> {
            Ok(!self.list_pending_outbox(1).await?.is_empty())
        }

        async fn next_outbox_retry_at(&self) -> Result<Option<String>, String> {
            Ok(self
                .pending_outbox
                .lock()
                .await
                .iter()
                .filter(|event| {
                    !event.sent && event.status == wealthfolio_core::sync::SyncOutboxStatus::Pending
                })
                .filter_map(|event| event.next_retry_at.clone())
                .min())
        }

        async fn known_outbox_event_ids(
            &self,
            event_ids: Vec<String>,
        ) -> Result<std::collections::HashSet<String>, String> {
            let outbox = self.pending_outbox.lock().await;
            let known: std::collections::HashSet<&str> =
                outbox.iter().map(|event| event.event_id.as_str()).collect();
            Ok(event_ids
                .into_iter()
                .filter(|id| known.contains(id.as_str()))
                .collect())
        }
    }

    #[async_trait]
    impl ReplayStore for TestPorts {
        async fn acquire_cycle_lock(&self) -> Result<i64, String> {
            Ok(1)
        }

        async fn verify_cycle_lock(&self, _lock_version: i64) -> Result<bool, String> {
            Ok(true)
        }

        async fn get_cursor(&self) -> Result<i64, String> {
            Ok(self.cursor)
        }

        async fn set_cursor(&self, _cursor: i64) -> Result<(), String> {
            self.set_cursor_calls.lock().await.push(_cursor);
            Ok(())
        }

        async fn get_portfolio_generation(&self) -> Result<Option<i32>, String> {
            Ok(*self.portfolio_generation.lock().await)
        }

        async fn set_portfolio_generation(&self, generation: Option<i32>) -> Result<(), String> {
            *self.portfolio_generation.lock().await = generation;
            Ok(())
        }

        async fn apply_remote_events_lww_batch(
            &self,
            events: Vec<ReplayEvent>,
        ) -> Result<usize, String> {
            if self.fail_batch_replay {
                return Err("peer configuration conflicts with category merge".into());
            }
            let applied = events.len();
            self.applied_events.lock().await.extend(events);
            Ok(applied)
        }

        async fn apply_remote_event_lww(&self, _event: ReplayEvent) -> Result<bool, String> {
            self.per_event_apply_calls.fetch_add(1, Ordering::SeqCst);
            Ok(false)
        }

        async fn mark_pull_completed(&self) -> Result<(), String> {
            // Match the real store, which clears the previous error and retry time.
            self.engine_errors.lock().await.clear();
            *self.last_cycle_retry_at.lock().await = None;
            Ok(())
        }

        async fn mark_cycle_outcome(
            &self,
            status: String,
            _duration_ms: i64,
            next_retry_at: Option<String>,
        ) -> Result<(), String> {
            self.cycle_outcomes.lock().await.push(status);
            *self.last_cycle_retry_at.lock().await = next_retry_at;
            if self.fail_mark_cycle_outcome {
                return Err("forced cycle_outcome failure".to_string());
            }
            Ok(())
        }

        async fn mark_engine_error(&self, message: String) -> Result<(), String> {
            self.engine_errors.lock().await.push(message);
            Ok(())
        }

        async fn prune_sync_outbox(
            &self,
            _sent_before: chrono::DateTime<chrono::Utc>,
            _dead_before: chrono::DateTime<chrono::Utc>,
        ) -> Result<usize, String> {
            self.prune_calls.fetch_add(1, Ordering::SeqCst);
            Ok(0)
        }

        async fn prune_applied_events_up_to_seq(&self, _seq: i64) -> Result<(), String> {
            Ok(())
        }

        async fn get_engine_status(&self) -> Result<SyncEngineStatus, String> {
            Ok(SyncEngineStatus {
                cursor: self.cursor,
                last_push_at: None,
                last_pull_at: None,
                last_error: None,
                consecutive_failures: 0,
                next_retry_at: self.last_cycle_retry_at.lock().await.clone(),
                last_cycle_status: self.cycle_outcomes.lock().await.last().cloned(),
                last_cycle_duration_ms: None,
                last_successful_check_at: None,
                waiting_to_send: 0,
                unresolved_outgoing: 0,
                update_needed: false,
                paused: false,
                portfolio_sync_enabled: self.portfolio_sync_enabled.load(Ordering::SeqCst),
            })
        }

        async fn is_portfolio_sync_enabled(&self) -> Result<bool, String> {
            Ok(self.portfolio_sync_enabled.load(Ordering::SeqCst))
        }

        async fn on_pull_complete(
            &self,
            pulled_count: usize,
            summary: DeviceSyncPullSummary,
        ) -> Result<(), String> {
            self.call_order
                .lock()
                .await
                .push("on_pull_complete".to_string());
            self.pull_complete_counts.lock().await.push(pulled_count);
            self.pull_complete_summaries.lock().await.push(summary);
            Ok(())
        }
    }

    #[async_trait]
    impl SyncTransport for TestPorts {
        async fn get_events_cursor(
            &self,
            _token: &str,
            _device_id: &str,
        ) -> Result<crate::SyncCursorResponse, TransportError> {
            unreachable!("not used by these tests")
        }

        async fn push_events(
            &self,
            _token: &str,
            _device_id: &str,
            request: SyncPushRequest,
        ) -> Result<crate::SyncPushResponse, TransportError> {
            self.push_batches.lock().await.push(
                request
                    .events
                    .iter()
                    .map(|event| event.event_id.clone())
                    .collect(),
            );
            self.pushed_events
                .lock()
                .await
                .extend(request.events.iter().cloned());
            self.pushed_event_types
                .lock()
                .await
                .extend(request.events.iter().map(|event| event.event_type.clone()));
            if let Some(err) = &self.push_error {
                return Err(err.clone());
            }
            let (committed_from, committed_to) = match self.push_committed_range {
                Some((from, to)) => (Some(from), Some(to)),
                None => (None, None),
            };
            let accepted = match self.push_committed_range {
                Some((from, _)) => request
                    .events
                    .iter()
                    .enumerate()
                    .map(|(idx, event)| crate::SyncPushResultItem {
                        event_id: event.event_id.clone(),
                        seq: from + idx as i64,
                    })
                    .collect(),
                None => Vec::new(),
            };
            Ok(crate::SyncPushResponse {
                accepted,
                duplicate: Vec::new(),
                server_cursor: self.push_server_cursor.unwrap_or(self.cursor),
                committed_from,
                committed_to,
            })
        }

        async fn pull_events_with_hint(
            &self,
            token: &str,
            device_id: &str,
            from_cursor: Option<i64>,
            limit: Option<i64>,
            prefer_inline: bool,
        ) -> Result<crate::SyncPullResponse, TransportError> {
            self.pull_inline_hints.lock().await.push(prefer_inline);
            self.pull_events(token, device_id, from_cursor, limit).await
        }

        async fn ack_events(
            &self,
            _token: &str,
            _device_id: &str,
            applied_seq: i64,
            generation: Option<i32>,
        ) -> Result<(), TransportError> {
            self.call_order.lock().await.push("ack_events".to_string());
            self.ack_calls.lock().await.push((applied_seq, generation));
            if let Some(err) = &self.ack_error {
                return Err(err.clone());
            }
            Ok(())
        }

        async fn pull_events(
            &self,
            _token: &str,
            _device_id: &str,
            from_cursor: Option<i64>,
            _limit: Option<i64>,
        ) -> Result<crate::SyncPullResponse, TransportError> {
            self.pull_cursors.lock().await.push(from_cursor);
            let next = self.pull_responses.lock().await.pop_front();
            if self.disable_on_pull.swap(false, Ordering::SeqCst) {
                self.portfolio_sync_enabled.store(false, Ordering::SeqCst);
            }
            if let (None, Some(err)) = (&next, &self.pull_error) {
                return Err(err.clone());
            }
            next.ok_or_else(|| TransportError {
                message: "missing pull response".to_string(),
                retry_class: ApiRetryClass::Permanent,
                error_code: None,
                details: None,
            })
        }

        async fn get_reconcile_ready_state(
            &self,
            _token: &str,
            _device_id: &str,
        ) -> Result<crate::ReconcileReadyStateResponse, TransportError> {
            if let Some(error) = &self.reconcile_error {
                return Err(error.clone());
            }
            let active = self.active_reconcile_count.fetch_add(1, Ordering::SeqCst) + 1;
            loop {
                let current_max = self.max_active_reconcile_count.load(Ordering::SeqCst);
                if active <= current_max {
                    break;
                }
                if self
                    .max_active_reconcile_count
                    .compare_exchange(current_max, active, Ordering::SeqCst, Ordering::SeqCst)
                    .is_ok()
                {
                    break;
                }
            }
            if self.reconcile_delay_ms > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(self.reconcile_delay_ms)).await;
            }
            self.active_reconcile_count.fetch_sub(1, Ordering::SeqCst);
            Ok(self.reconcile_response.clone())
        }

        async fn get_reconcile_ready_state_with_generation(
            &self,
            token: &str,
            device_id: &str,
            since: Option<i64>,
            generation: Option<i32>,
        ) -> Result<crate::ReconcileReadyStateResponse, TransportError> {
            self.reconcile_generations.lock().await.push(generation);
            self.get_reconcile_ready_state_since(token, device_id, since)
                .await
        }
    }

    #[async_trait]
    impl CredentialStore for TestPorts {
        fn has_cloud_session(&self) -> Result<bool, String> {
            self.session_read_results
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or(Ok(self.has_cloud_session))
        }

        fn get_sync_identity(&self) -> Option<SyncIdentity> {
            self.identity.clone()
        }

        async fn get_access_token(&self) -> Result<String, String> {
            if let Some((mutex, waiting)) = &self.token_lookup_gate {
                waiting.notify_one();
                let _guard = mutex.lock().await;
            }
            Ok("token".to_string())
        }

        async fn get_sync_state(&self) -> Result<SyncState, String> {
            self.sync_state.clone()
        }

        async fn persist_device_config(&self, _identity: &SyncIdentity, trust_state: &str) {
            self.persisted_trust_states
                .lock()
                .await
                .push(trust_state.to_string());
        }

        fn encrypt_sync_payload(
            &self,
            plaintext_payload: &str,
            _identity: &SyncIdentity,
            _aad: &crate::event_envelope::EventEnvelopeAad<'_>,
        ) -> Result<String, String> {
            Ok(plaintext_payload.to_string())
        }

        fn decrypt_sync_payload(
            &self,
            event: &crate::SyncEvent,
            _identity: &SyncIdentity,
        ) -> Result<crate::event_envelope::DecryptedEventPayload, String> {
            Ok(crate::event_envelope::DecryptedEventPayload {
                plaintext: event.payload.clone(),
                authenticated_client_timestamp: None,
            })
        }
    }

    #[tokio::test]
    async fn run_sync_cycle_reports_config_error_when_identity_missing() {
        let ports = TestPorts::new(None, Ok(SyncState::Ready));

        let result = run_sync_cycle(&ports, false)
            .await
            .expect("cycle should return a status");

        assert_eq!(result.status, "config_error");
        assert_eq!(ports.engine_errors.lock().await.len(), 1);
        assert_eq!(
            ports.cycle_outcomes.lock().await.as_slice(),
            ["config_error"]
        );
    }

    async fn wait_for_cycle_outcomes(ports: &TestPorts, count: usize, timeout_ms: u64) {
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(timeout_ms);
        loop {
            if ports.cycle_outcomes.lock().await.len() >= count {
                return;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for {count} cycle outcomes"
            );
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
    }

    async fn wait_for_active_reconcile(ports: &TestPorts, timeout_ms: u64) {
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(timeout_ms);
        loop {
            if ports.active_reconcile_count.load(Ordering::SeqCst) > 0 {
                return;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for active reconcile"
            );
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }

    async fn wait_for_background_stopped(runtime: &DeviceSyncRuntimeState, timeout_ms: u64) {
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(timeout_ms);
        loop {
            if !runtime.is_background_running().await {
                return;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for background loop to stop"
            );
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
    }

    #[tokio::test]
    async fn inactive_subscription_preserves_pending_changes_and_resumes() {
        let mut ports = TestPorts::new(Some(ready_identity()), Ok(SyncState::Ready));
        ports.reconcile_error = Some(TransportError {
            message: "Subscription required".into(),
            retry_class: ApiRetryClass::Permanent,
            error_code: Some("SUBSCRIPTION_REQUIRED".into()),
            details: None,
        });
        ports.pending_outbox.lock().await.push(outbox_event(
            "event-1",
            "019cb093-06a8-7534-8677-546317b17957",
            1,
        ));
        let paused = run_sync_cycle(&ports, false).await.unwrap();
        assert_eq!(paused.status, "subscription_required");
        assert_eq!(ports.pending_outbox.lock().await.len(), 1);
        assert_eq!(ports.max_active_reconcile_count.load(Ordering::SeqCst), 0);
        assert!((299_000..=300_000).contains(&compute_cycle_delay_ms(&ports, 0).await));
        ports.reconcile_error = None;
        let resumed = run_sync_cycle(&ports, false).await.unwrap();
        assert_eq!(resumed.status, "ok");
        assert_eq!(ports.push_batches.lock().await.len(), 1);
    }

    #[tokio::test]
    async fn subscription_denied_during_push_preserves_pending_changes() {
        let mut ports = TestPorts::new(Some(ready_identity()), Ok(SyncState::Ready));
        ports.push_error = Some(TransportError {
            message: "Subscription required".to_string(),
            retry_class: ApiRetryClass::Permanent,
            error_code: Some("SUBSCRIPTION_REQUIRED".to_string()),
            details: None,
        });
        ports.pending_outbox.lock().await.push(outbox_event(
            "event-1",
            "019cb093-06a8-7534-8677-546317b17957",
            1,
        ));
        assert_eq!(
            run_sync_cycle(&ports, false).await.unwrap().status,
            "subscription_required"
        );
        assert_eq!(ports.pending_outbox.lock().await.len(), 1);
        assert!(ports.dead_outbox_batches.lock().await.is_empty());
        ports.push_error = None;
        assert_eq!(run_sync_cycle(&ports, false).await.unwrap().status, "ok");
        assert_eq!(
            *ports.push_batches.lock().await,
            vec![vec!["event-1".to_string()], vec!["event-1".to_string()]]
        );
    }

    #[tokio::test]
    async fn reconcile_failure_cannot_push_or_pull() {
        let mut ports = TestPorts::new(Some(ready_identity()), Ok(SyncState::Ready));
        ports.reconcile_error = Some(TransportError {
            message: "service unavailable".into(),
            retry_class: ApiRetryClass::Retryable,
            error_code: None,
            details: None,
        });
        assert_eq!(
            run_sync_cycle(&ports, false).await.unwrap().status,
            "reconcile_error"
        );
        assert!(ports.push_batches.lock().await.is_empty());
        assert!(ports.applied_events.lock().await.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn background_recovers_from_session_read_error_without_a_wake() {
        let ports = Arc::new(TestPorts::new(Some(ready_identity()), Ok(SyncState::Ready)));
        ports
            .session_read_results
            .lock()
            .unwrap()
            .push_back(Err("storage unavailable".into()));
        let runtime = Arc::new(DeviceSyncRuntimeState::new());
        runtime.ensure_background_started(Arc::clone(&ports)).await;
        tokio::task::yield_now().await;
        assert!(runtime.is_background_running().await);
        assert!(ports.cycle_outcomes.lock().await.is_empty());
        tokio::time::advance(Duration::from_secs(59)).await;
        assert!(ports.cycle_outcomes.lock().await.is_empty());
        tokio::time::advance(Duration::from_secs(1)).await;
        wait_for_cycle_outcomes(&ports, 1, 1_000).await;
        assert_eq!(ports.cycle_outcomes.lock().await[0], "ok");
        runtime.ensure_background_stopped().await;
    }

    #[tokio::test(start_paused = true)]
    async fn background_stops_if_session_is_missing_after_read_error() {
        let ports = Arc::new(TestPorts::new(Some(ready_identity()), Ok(SyncState::Ready)));
        ports
            .session_read_results
            .lock()
            .unwrap()
            .extend([Err("storage unavailable".into()), Ok(false)]);
        let runtime = Arc::new(DeviceSyncRuntimeState::new());
        runtime.ensure_background_started(Arc::clone(&ports)).await;
        tokio::task::yield_now().await;
        tokio::time::advance(Duration::from_secs(60)).await;
        wait_for_background_stopped(&runtime, 1_000).await;
        assert!(ports.cycle_outcomes.lock().await.is_empty());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn background_shutdown_cancels_pending_token_lookup() {
        let token_mutex = Arc::new(Mutex::new(()));
        let waiting = Arc::new(tokio::sync::Notify::new());
        let mut ports = TestPorts::new(Some(ready_identity()), Ok(SyncState::Ready));
        ports.token_lookup_gate = Some((token_mutex.clone(), waiting.clone()));
        let ports = Arc::new(ports);
        let runtime = Arc::new(DeviceSyncRuntimeState::new());

        // Logout retains the token mutex until worker shutdown finishes.
        let logout_guard = token_mutex.lock().await;
        runtime.ensure_background_started(ports.clone()).await;
        tokio::time::timeout(Duration::from_secs(2), waiting.notified())
            .await
            .expect("worker must reach token lookup");
        let stopped =
            tokio::time::timeout(Duration::from_secs(2), runtime.ensure_background_stopped()).await;
        drop(logout_guard);
        stopped.expect("shutdown must cancel lookup without waiting for the token mutex");
        assert!(!runtime.is_background_running().await);
        assert_eq!(Arc::strong_count(&ports), 1);
        assert_eq!(ports.max_active_reconcile_count.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn background_wake_without_session_exits_without_cloud_requests() {
        let mut ports = TestPorts::new(Some(ready_identity()), Ok(SyncState::Ready));
        ports.has_cloud_session = false;
        let ports = Arc::new(ports);
        let runtime = Arc::new(DeviceSyncRuntimeState::new());
        for _ in 0..2 {
            runtime.ensure_background_started(Arc::clone(&ports)).await;
            runtime.notify_sync_work_available();
            wait_for_background_stopped(&runtime, 1_000).await;
        }
        assert!(ports.cycle_outcomes.lock().await.is_empty());
        assert_eq!(ports.max_active_reconcile_count.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn background_loop_wakes_from_long_delay_when_notified() {
        let identity = SyncIdentity {
            device_id: Some("019cb093-06a8-7534-8677-546317b17957".to_string()),
            root_key: Some("root-key".to_string()),
            key_version: Some(1),
        };
        let ports = Arc::new(TestPorts::new(Some(identity), Ok(SyncState::Ready)));
        let runtime = Arc::new(DeviceSyncRuntimeState::new());

        runtime.ensure_background_started(Arc::clone(&ports)).await;
        wait_for_cycle_outcomes(ports.as_ref(), 1, 1_000).await;

        runtime.notify_sync_work_available();
        wait_for_cycle_outcomes(ports.as_ref(), 2, 3_000).await;
        runtime.ensure_background_stopped().await;
    }

    #[tokio::test]
    async fn repeated_wake_notifications_are_debounced() {
        let identity = SyncIdentity {
            device_id: Some("019cb093-06a8-7534-8677-546317b17957".to_string()),
            root_key: Some("root-key".to_string()),
            key_version: Some(1),
        };
        let ports = Arc::new(TestPorts::new(Some(identity), Ok(SyncState::Ready)));
        let runtime = Arc::new(DeviceSyncRuntimeState::new());

        runtime.ensure_background_started(Arc::clone(&ports)).await;
        wait_for_cycle_outcomes(ports.as_ref(), 1, 1_000).await;

        runtime.notify_sync_work_available();
        runtime.notify_sync_work_available();
        runtime.notify_sync_work_available();

        wait_for_cycle_outcomes(ports.as_ref(), 2, 3_000).await;
        tokio::time::sleep(std::time::Duration::from_millis(1_300)).await;
        assert_eq!(ports.cycle_outcomes.lock().await.len(), 2);
        runtime.ensure_background_stopped().await;
    }

    #[tokio::test]
    async fn wake_debounce_has_max_wait_even_when_writes_continue() {
        let runtime = Arc::new(DeviceSyncRuntimeState::new());
        let notifier = Arc::clone(&runtime);
        let spammer = tokio::spawn(async move {
            loop {
                notifier.notify_sync_work_available();
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        });
        tokio::task::yield_now().await;

        let started = tokio::time::Instant::now();
        tokio::time::timeout(
            std::time::Duration::from_millis(300),
            wait_for_wake_debounce_with_limits(
                runtime.as_ref(),
                std::time::Duration::from_millis(50),
                std::time::Duration::from_millis(120),
            ),
        )
        .await
        .expect("debounce should stop at max wait");
        spammer.abort();

        assert!(
            started.elapsed() >= std::time::Duration::from_millis(100),
            "continuous wake stream should be capped by max wait, not quiet sleep"
        );
    }

    #[tokio::test]
    async fn wake_during_active_cycle_is_not_lost() {
        let identity = SyncIdentity {
            device_id: Some("019cb093-06a8-7534-8677-546317b17957".to_string()),
            root_key: Some("root-key".to_string()),
            key_version: Some(1),
        };
        let ports = Arc::new(
            TestPorts::new(Some(identity), Ok(SyncState::Ready)).with_reconcile_delay_ms(100),
        );
        let runtime = Arc::new(DeviceSyncRuntimeState::new());

        runtime.ensure_background_started(Arc::clone(&ports)).await;
        wait_for_active_reconcile(ports.as_ref(), 1_000).await;
        runtime.notify_sync_work_available();

        wait_for_cycle_outcomes(ports.as_ref(), 2, 3_000).await;
        runtime.ensure_background_stopped().await;
    }

    #[tokio::test]
    async fn manual_and_background_cycles_do_not_overlap() {
        let identity = SyncIdentity {
            device_id: Some("019cb093-06a8-7534-8677-546317b17957".to_string()),
            root_key: Some("root-key".to_string()),
            key_version: Some(1),
        };
        let ports = Arc::new(
            TestPorts::new(Some(identity), Ok(SyncState::Ready)).with_reconcile_delay_ms(100),
        );
        let runtime = Arc::new(DeviceSyncRuntimeState::new());

        runtime.ensure_background_started(Arc::clone(&ports)).await;
        wait_for_active_reconcile(ports.as_ref(), 1_000).await;

        let manual = {
            let runtime = Arc::clone(&runtime);
            let ports = Arc::clone(&ports);
            tokio::spawn(async move { runtime.run_cycle_serialized(ports.as_ref(), false).await })
        };

        wait_for_cycle_outcomes(ports.as_ref(), 2, 3_000).await;
        manual.await.expect("manual join").expect("manual cycle");
        runtime.ensure_background_stopped().await;

        assert_eq!(ports.max_active_reconcile_count.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn background_loop_continues_after_repeated_not_ready_when_not_revoked() {
        let identity = SyncIdentity {
            device_id: Some("019cb093-06a8-7534-8677-546317b17957".to_string()),
            root_key: Some("root-key".to_string()),
            key_version: Some(1),
        };
        let ports = Arc::new(TestPorts::new(Some(identity), Ok(SyncState::Registered)));
        let runtime = Arc::new(DeviceSyncRuntimeState::new());

        runtime.ensure_background_started(Arc::clone(&ports)).await;
        for expected_count in 1..=5 {
            wait_for_cycle_outcomes(ports.as_ref(), expected_count, 3_000).await;
            if expected_count < 5 {
                runtime.notify_sync_work_available();
            }
        }

        assert!(runtime.is_background_running().await);
        runtime.ensure_background_stopped().await;
    }

    #[tokio::test]
    async fn background_loop_exits_when_identity_is_revoked() {
        let identity = SyncIdentity {
            device_id: Some("019cb093-06a8-7534-8677-546317b17957".to_string()),
            root_key: None,
            key_version: Some(1),
        };
        let ports = Arc::new(TestPorts::new(Some(identity), Ok(SyncState::Registered)));
        let runtime = Arc::new(DeviceSyncRuntimeState::new());

        runtime.ensure_background_started(Arc::clone(&ports)).await;
        wait_for_background_stopped(runtime.as_ref(), 1_000).await;
        assert!(ports.cycle_outcomes.lock().await.is_empty());
    }

    #[tokio::test]
    async fn background_loop_exits_when_identity_is_not_configured() {
        let identity = SyncIdentity {
            device_id: None,
            root_key: None,
            key_version: Some(0),
        };
        let ports = Arc::new(TestPorts::new(Some(identity), Ok(SyncState::Ready)));
        let runtime = Arc::new(DeviceSyncRuntimeState::new());

        runtime.ensure_background_started(Arc::clone(&ports)).await;
        wait_for_background_stopped(runtime.as_ref(), 1_000).await;
        assert!(ports.cycle_outcomes.lock().await.is_empty());
    }

    #[test]
    fn revoked_identity_requires_device_id_without_root_key() {
        assert!(!sync_identity_is_revoked(None));
        assert!(!sync_identity_is_revoked(Some(SyncIdentity {
            device_id: None,
            root_key: None,
            key_version: None,
        })));
        assert!(!sync_identity_is_revoked(Some(SyncIdentity {
            device_id: Some("device-1".to_string()),
            root_key: Some("root-key".to_string()),
            key_version: None,
        })));
        assert!(sync_identity_is_revoked(Some(SyncIdentity {
            device_id: Some("device-1".to_string()),
            root_key: None,
            key_version: None,
        })));
    }

    #[test]
    fn background_runnable_identity_requires_device_id_and_root_key() {
        assert!(!sync_identity_can_run_background(None));
        assert!(!sync_identity_can_run_background(Some(SyncIdentity {
            device_id: None,
            root_key: None,
            key_version: None,
        })));
        assert!(!sync_identity_can_run_background(Some(SyncIdentity {
            device_id: Some("device-1".to_string()),
            root_key: None,
            key_version: None,
        })));
        assert!(!sync_identity_can_run_background(Some(SyncIdentity {
            device_id: None,
            root_key: Some("root-key".to_string()),
            key_version: None,
        })));
        assert!(sync_identity_can_run_background(Some(SyncIdentity {
            device_id: Some("device-1".to_string()),
            root_key: Some("root-key".to_string()),
            key_version: None,
        })));
    }

    #[test]
    fn not_ready_backoff_starts_after_threshold_and_caps() {
        assert_eq!(not_ready_backoff_ms(0), 0);
        assert_eq!(not_ready_backoff_ms(DEVICE_SYNC_NOT_READY_BACKOFF_AFTER), 0);
        assert_eq!(
            not_ready_backoff_ms(DEVICE_SYNC_NOT_READY_BACKOFF_AFTER + 1),
            DEVICE_SYNC_PERIODIC_INTERVAL_SECS * 2 * 1000
        );
        assert_eq!(
            not_ready_backoff_ms(DEVICE_SYNC_NOT_READY_BACKOFF_AFTER + 20),
            DEVICE_SYNC_NOT_READY_BACKOFF_CAP_SECS * 1000
        );
    }

    #[test]
    fn remote_entity_id_validation_allows_bounded_safe_keys() {
        let accepted_ids = [
            "019cb093-06a8-7534-8677-546317b17957",
            "spending.enabled",
            "spending.excluded_category_ids",
            "custom_groups",
            "spending_categories",
            "income_sources",
            "activity_taxonomy_assignment:36:019cb093-06a8-7534-8677-546317b17957:13:custom_groups",
            "budget_target:category:7:2026-05:19:spending_categories:11:cat_housing",
            "budget_rollover_setting:group:36:019cb093-06a8-7534-8677-546317b17957",
            "spending_categorization_rule:preset:9:groceries:6:rule_1",
        ];
        for entity_id in accepted_ids {
            assert!(
                remote_entity_id_is_valid(&SyncEntity::Account, entity_id),
                "expected entity_id to be valid: {entity_id}"
            );
        }

        let mut rejected_ids = vec![
            "".to_string(),
            "has space".to_string(),
            "path/with/slash".to_string(),
            "tab\tchar".to_string(),
            "emoji😀".to_string(),
        ];
        rejected_ids.push("a".repeat(wealthfolio_core::sync::MAX_SYNC_ENTITY_ID_LEN + 1));

        for entity_id in rejected_ids {
            assert!(
                !remote_entity_id_is_valid(&SyncEntity::Account, &entity_id),
                "expected entity_id to be invalid: {entity_id}"
            );
        }
    }

    #[tokio::test]
    async fn prune_sync_outbox_runs_only_when_due() {
        let ports = TestPorts::new(None, Ok(SyncState::Ready));
        let mut next_prune_at = tokio::time::Instant::now() - std::time::Duration::from_millis(1);

        prune_sync_outbox_if_due(&ports, &mut next_prune_at).await;
        assert_eq!(ports.prune_calls.load(Ordering::SeqCst), 1);

        prune_sync_outbox_if_due(&ports, &mut next_prune_at).await;
        assert_eq!(ports.prune_calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn run_sync_cycle_with_identity_missing_device_id_is_not_ready() {
        let identity = SyncIdentity {
            device_id: None,
            root_key: None,
            key_version: Some(0),
        };
        let ports = TestPorts::new(Some(identity), Ok(SyncState::Ready));

        let result = run_sync_cycle(&ports, false)
            .await
            .expect("cycle should return a status");

        assert_eq!(result.status, "not_ready");
        assert!(ports.engine_errors.lock().await.is_empty());
        assert_eq!(ports.cycle_outcomes.lock().await.as_slice(), ["not_ready"]);
    }

    #[tokio::test]
    async fn run_sync_cycle_marks_not_ready_and_persists_untrusted_config() {
        let identity = SyncIdentity {
            device_id: Some("device-1".to_string()),
            root_key: Some("root-key".to_string()),
            key_version: Some(1),
        };
        let ports = TestPorts::new(Some(identity), Ok(SyncState::Registered));

        let result = run_sync_cycle(&ports, false)
            .await
            .expect("cycle should return a status");

        assert_eq!(result.status, "not_ready");
        assert_eq!(
            ports.persisted_trust_states.lock().await.as_slice(),
            ["untrusted"]
        );
        assert_eq!(ports.cycle_outcomes.lock().await.as_slice(), ["not_ready"]);
    }

    #[tokio::test]
    async fn run_sync_cycle_propagates_not_ready_outcome_persist_failures() {
        let identity = SyncIdentity {
            device_id: Some("device-1".to_string()),
            root_key: Some("root-key".to_string()),
            key_version: Some(1),
        };
        let mut ports = TestPorts::new(Some(identity), Ok(SyncState::Registered));
        ports.fail_mark_cycle_outcome = true;

        let error = run_sync_cycle(&ports, false)
            .await
            .expect_err("cycle should fail when status persistence fails");

        assert!(error.contains("forced cycle_outcome failure"));
    }

    fn outbox_event(
        event_id: &str,
        entity_id: &str,
        payload_key_version: i32,
    ) -> wealthfolio_core::sync::SyncOutboxEvent {
        wealthfolio_core::sync::SyncOutboxEvent {
            event_id: event_id.to_string(),
            entity: SyncEntity::Account,
            entity_id: entity_id.to_string(),
            op: SyncOperation::Update,
            client_timestamp: "2026-03-02T00:00:00Z".to_string(),
            payload: "{}".to_string(),
            payload_key_version,
            sent: false,
            status: wealthfolio_core::sync::SyncOutboxStatus::Pending,
            retry_count: 0,
            next_retry_at: None,
            last_error: None,
            last_error_code: None,
            created_at: "2026-03-02T00:00:00Z".to_string(),
        }
    }

    fn ready_identity() -> SyncIdentity {
        SyncIdentity {
            device_id: Some("device-local".to_string()),
            root_key: Some("root-key".to_string()),
            key_version: Some(1),
        }
    }

    /// Outbox event whose (identity-encrypted) payload is `payload_len` chars.
    fn sized_outbox_event(
        event_id: &str,
        payload_len: usize,
    ) -> wealthfolio_core::sync::SyncOutboxEvent {
        let mut event = outbox_event(event_id, "019cb093-06a8-7534-8677-546317b17957", 1);
        event.entity = SyncEntity::EntityImage;
        event.payload = "x".repeat(payload_len);
        event
    }

    /// Removes already-pushed events from the fake outbox (the real store does
    /// this through `mark_outbox_sent`).
    async fn drop_pushed_from_pending(ports: &TestPorts, pushed: &[String]) {
        let mut pending = ports.pending_outbox.lock().await;
        pending.retain(|event| !pushed.contains(&event.event_id));
    }

    /// A max-size image row (~205 KB base64) encrypts to exactly this many
    /// base64 chars; pinned by `max_size_image_event_fits_relay_per_event_cap`.
    const MAX_LOGO_EVENT_CHARS: usize = 274_188;

    /// Worst-case `entity_images` outbox row (column names, no renames: a
    /// goal cover with the longest id), encrypted with the real DEK path, must
    /// fit the relay per-event payload cap of 350,000 base64 chars
    /// (wealthfolio-cloud apps/api/src/schemas/sync.ts,
    /// `payload: z.string().max(350000)`). The storage crate checks the same
    /// cap with the real row type.
    #[test]
    fn max_size_image_event_fits_relay_per_event_cap() {
        const RELAY_MAX_EVENT_PAYLOAD_CHARS: usize = 350_000;
        // MAX_ENTITY_IMAGE_BYTES (150 KiB) canonical-base64 encodes to exactly 204,800 chars.
        let data =
            "A".repeat(wealthfolio_core::entity_images::MAX_ENTITY_IMAGE_BYTES.div_ceil(3) * 4);
        assert_eq!(data.len(), 204_800);
        let entity_id = "g".repeat(wealthfolio_core::sync::MAX_SYNC_ENTITY_ID_LEN - 11);
        let row = serde_json::json!({
            "id": format!("goal:{entity_id}:cover"),
            "entity_type": "goal",
            "entity_id": entity_id,
            "role": "cover",
            "mime_type": "image/jpeg",
            "data": data,
            "sha256": "0".repeat(64),
            "width": 1400,
            "height": 580,
            "created_at": "2026-11-29T21:56:26.440073123+00:00",
            "updated_at": "2026-11-29T21:56:26.440073123+00:00",
        });
        let plaintext = serde_json::to_string(&row).expect("serialize row");
        let root_key = crate::crypto::generate_root_key();
        let dek = crate::crypto::derive_dek(&root_key, 1).expect("dek");
        let encrypted_v1 = crate::crypto::encrypt(&dek, &plaintext).expect("encrypt v1");
        assert_eq!(encrypted_v1.len(), MAX_LOGO_EVENT_CHARS);
        assert!(encrypted_v1.len() <= RELAY_MAX_EVENT_PAYLOAD_CHARS);

        let aad = crate::event_envelope::EventEnvelopeAad {
            event_id: "019b606a-e90b-76a3-94ef-f719b67faa90",
            device_id: "019b606a-e90b-76a3-94ef-f719b67faa91",
            event_type: "entity_image.update.v8",
            entity: "entity_image",
            entity_id: &entity_id,
            client_timestamp: "2026-11-29T21:56:26.440073123+00:00",
            payload_key_version: 1,
        };
        let encrypted_v2 =
            crate::event_envelope::encrypt_event_payload_v2(&root_key, &aad, &plaintext)
                .expect("encrypt wf-ev2");
        assert_eq!(
            encrypted_v2.len(),
            MAX_LOGO_EVENT_CHARS + crate::event_envelope::EVENT_ENVELOPE_V2_PREFIX.len()
        );
        assert!(encrypted_v2.len() <= RELAY_MAX_EVENT_PAYLOAD_CHARS);
    }

    #[tokio::test]
    async fn push_splits_max_size_logo_events_across_cycles() {
        let ports = TestPorts::new(Some(ready_identity()), Ok(SyncState::Ready));
        {
            let mut pending = ports.pending_outbox.lock().await;
            for i in 0..30 {
                pending.push(sized_outbox_event(
                    &format!("evt-logo-{i:02}"),
                    MAX_LOGO_EVENT_CHARS,
                ));
            }
        }

        let first = run_sync_cycle(&ports, false).await.expect("first cycle");
        assert_eq!(first.status, "ok");
        let batches = ports.push_batches.lock().await.clone();
        assert_eq!(batches.len(), 1);
        let expected_first = MAX_PUSH_BATCH_CHARS / MAX_LOGO_EVENT_CHARS;
        assert_eq!(batches[0].len(), expected_first);
        assert!(batches[0].len() * MAX_LOGO_EVENT_CHARS <= MAX_PUSH_BATCH_CHARS);
        assert_eq!(batches[0][0], "evt-logo-00");
        assert!(ports.dead_outbox_batches.lock().await.is_empty());

        drop_pushed_from_pending(&ports, &batches[0]).await;
        let second = run_sync_cycle(&ports, false).await.expect("second cycle");
        assert_eq!(second.status, "ok");
        let batches = ports.push_batches.lock().await.clone();
        assert_eq!(batches.len(), 2);
        assert_eq!(batches[1].len(), 30 - expected_first);
        assert_eq!(batches[1][0], format!("evt-logo-{expected_first:02}"));
        assert!(ports.dead_outbox_batches.lock().await.is_empty());
    }

    #[tokio::test]
    async fn push_mixed_batch_defers_events_after_budget_in_outbox_order() {
        let ports = TestPorts::new(Some(ready_identity()), Ok(SyncState::Ready));
        let big_count = MAX_PUSH_BATCH_CHARS / MAX_LOGO_EVENT_CHARS + 1;
        {
            let mut pending = ports.pending_outbox.lock().await;
            for i in 0..big_count {
                pending.push(sized_outbox_event(
                    &format!("evt-logo-{i:02}"),
                    MAX_LOGO_EVENT_CHARS,
                ));
            }
            for i in 0..50 {
                pending.push(outbox_event(
                    &format!("evt-small-{i:02}"),
                    "019cb093-06a8-7534-8677-546317b17957",
                    1,
                ));
            }
        }

        let first = run_sync_cycle(&ports, false).await.expect("first cycle");
        assert_eq!(first.status, "ok");
        let batches = ports.push_batches.lock().await.clone();
        assert_eq!(batches.len(), 1);
        // Everything up to the budget goes; the last logo and every small
        // event behind it wait (outbox order is preserved, never reordered).
        assert_eq!(batches[0].len(), big_count - 1);
        assert!(batches[0].iter().all(|id| id.starts_with("evt-logo-")));

        drop_pushed_from_pending(&ports, &batches[0]).await;
        let second = run_sync_cycle(&ports, false).await.expect("second cycle");
        assert_eq!(second.status, "ok");
        let batches = ports.push_batches.lock().await.clone();
        assert_eq!(batches.len(), 2);
        assert_eq!(batches[1].len(), 1 + 50);
        assert_eq!(batches[1][0], format!("evt-logo-{:02}", big_count - 1));
        assert!(batches[1][1..]
            .iter()
            .all(|id| id.starts_with("evt-small-")));
        assert!(ports.dead_outbox_batches.lock().await.is_empty());
    }

    #[tokio::test]
    async fn push_single_event_over_batch_budget_still_pushes_alone() {
        let ports = TestPorts::new(Some(ready_identity()), Ok(SyncState::Ready));
        {
            let mut pending = ports.pending_outbox.lock().await;
            pending.push(sized_outbox_event("evt-huge", MAX_PUSH_BATCH_CHARS + 1));
            pending.push(sized_outbox_event("evt-next", 10));
        }

        let result = run_sync_cycle(&ports, false).await.expect("cycle");
        assert_eq!(result.status, "ok");
        let batches = ports.push_batches.lock().await.clone();
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0], vec!["evt-huge".to_string()]);
        assert!(ports.dead_outbox_batches.lock().await.is_empty());
    }

    fn pull_event(
        event_id: &str,
        entity: &str,
        event_type: &str,
        entity_id: &str,
        seq: i64,
        payload: &str,
    ) -> crate::SyncEvent {
        crate::SyncEvent {
            event_id: event_id.to_string(),
            device_id: "device-remote".to_string(),
            event_type: event_type.to_string(),
            entity: entity.to_string(),
            entity_id: entity_id.to_string(),
            client_timestamp: "2026-05-25T00:00:00Z".to_string(),
            payload: payload.to_string(),
            payload_key_version: 1,
            seq,
            user_id: "user-1".to_string(),
            team_id: "team-1".to_string(),
            server_timestamp: "2026-05-25T00:00:01Z".to_string(),
        }
    }

    fn single_event_pull_response(
        next_cursor: i64,
        event: crate::SyncEvent,
    ) -> crate::SyncPullResponse {
        crate::SyncPullResponse {
            from: 0,
            to: next_cursor,
            next_cursor,
            has_more: false,
            events: vec![event],
            gc_watermark: None,
            latest_snapshot_seq: None,
            generation: None,
        }
    }

    #[test]
    fn merge_receipts_frame_plaintext_before_encryption_to_block_legacy_decoding() {
        let mut event = outbox_event("merge", "spending_categories", 1);
        event.entity = SyncEntity::CustomTaxonomy;
        for payload in [
            r#"{"merge_operation":true,"category_merges":[{}]}"#,
            r#"{"category_merges":[{}]}"#,
        ] {
            event.payload = payload.into();
            let framed = framed_sync_payload(&event).expect("valid payload");
            assert!(
                serde_json::from_str::<serde_json::Value>(&framed).is_err(),
                "legacy engines must stop before storage replay"
            );
            assert_eq!(
                framed.strip_prefix(CATEGORY_MERGE_PAYLOAD_HEADER),
                Some(payload)
            );
        }
        event.payload = r#"{"categories":[]}"#.into();
        assert_eq!(
            framed_sync_payload(&event).expect("valid payload"),
            event.payload
        );
    }

    #[tokio::test]
    async fn unknown_or_malformed_payload_header_keeps_cursor_before_batch_apply() {
        for payload in [
            "wealthfolio-sync:category-merge:v999\n{}",
            "wealthfolio-sync:category-merge:v1\n{broken",
        ] {
            let mut ports = TestPorts::new(Some(ready_identity()), Ok(SyncState::Ready));
            ports.cursor = 5;
            ports.reconcile_response.cursor = Some(8);
            ports
                .pull_responses
                .lock()
                .await
                .push_back(single_event_pull_response(
                    8,
                    pull_event(
                        "merge",
                        "custom_taxonomy",
                        "custom_taxonomy.update.v1",
                        "spending_categories",
                        8,
                        payload,
                    ),
                ));
            let result = run_sync_cycle(&ports, false).await.expect("blocked cycle");
            assert_eq!(result.status, "replay_error");
            assert_eq!(result.cursor, 5);
            assert!(ports.set_cursor_calls.lock().await.is_empty());
            assert!(ports.applied_events.lock().await.is_empty());
            assert_eq!(ports.per_event_apply_calls.load(Ordering::SeqCst), 0);
        }
    }

    #[tokio::test]
    async fn merge_conflict_keeps_cursor_without_fallback_and_retries_after_resolution() {
        let mut ports = TestPorts::new(Some(ready_identity()), Ok(SyncState::Ready));
        ports.cursor = 5;
        ports.reconcile_response.cursor = Some(8);
        ports.fail_batch_replay = true;
        let response = single_event_pull_response(
            8,
            pull_event(
                "merge-remote",
                "custom_taxonomy",
                "custom_taxonomy.update.v1",
                "spending_categories",
                8,
                r#"{"category_merges":[{"source_id":"s","destination_id":"d"}],"merge_operation":true}"#,
            ),
        );
        let mut response = response;
        response.events[0].payload = format!(
            "{CATEGORY_MERGE_PAYLOAD_HEADER}{}",
            response.events[0].payload
        );
        ports
            .pull_responses
            .lock()
            .await
            .push_back(response.clone());
        let result = run_sync_cycle(&ports, false).await.expect("blocked cycle");
        assert_eq!(result.status, "replay_blocked");
        assert_eq!(result.cursor, 5);
        assert!(ports.set_cursor_calls.lock().await.is_empty());
        assert!(ports.applied_events.lock().await.is_empty());
        assert_eq!(ports.per_event_apply_calls.load(Ordering::SeqCst), 0);
        assert!(ports.pull_complete_counts.lock().await.is_empty());
        // An explicit local resolution allows the same receipt to be retried.
        ports.fail_batch_replay = false;
        ports.pull_responses.lock().await.push_back(response);
        let result = run_sync_cycle(&ports, false).await.expect("resolved cycle");
        assert_eq!(result.status, "ok");
        assert_eq!(result.cursor, 8);
        assert_eq!(ports.set_cursor_calls.lock().await.as_slice(), [8]);
        assert_eq!(ports.applied_events.lock().await.len(), 1);
        assert_eq!(
            ports.pull_cursors.lock().await.as_slice(),
            [Some(5), Some(5)]
        );
    }

    #[tokio::test]
    async fn retryable_push_failure_downloads_without_clearing_upload_error_or_backoff() {
        for (retry_count, delay_seconds) in [(0, 5), (3, 40), (12, 1280)] {
            for has_incoming in [true, false] {
                let mut ports = TestPorts::new(Some(ready_identity()), Ok(SyncState::Ready));
                ports.cursor = 5;
                ports.reconcile_response.cursor = Some(if has_incoming { 8 } else { 5 });
                ports.push_error = Some(TransportError {
                    message: "503 Service Unavailable".to_string(),
                    retry_class: ApiRetryClass::Retryable,
                    error_code: None,
                    details: None,
                });
                let mut event = outbox_event("evt-local", "account-local", 1);
                event.retry_count = retry_count;
                ports.pending_outbox.lock().await.push(event);
                if has_incoming {
                    ports
                        .pull_responses
                        .lock()
                        .await
                        .push_back(single_event_pull_response(
                            8,
                            pull_event(
                                "evt-remote",
                                "account",
                                "account.update.v1",
                                "account-remote",
                                8,
                                r#"{"id":"account-remote","name":"Checking"}"#,
                            ),
                        ));
                }
                let before = Utc::now();

                let result = run_sync_cycle(&ports, false).await.expect("cycle");

                assert_eq!(result.status, "push_error");
                assert_eq!(result.pushed_count, 0);
                assert_eq!(result.pulled_count, usize::from(has_incoming));
                assert_eq!(result.cursor, if has_incoming { 8 } else { 5 });
                assert_eq!(
                    ports.push_batches.lock().await.as_slice(),
                    [vec!["evt-local".to_string()]]
                );
                assert_eq!(
                    ports.applied_events.lock().await.len(),
                    usize::from(has_incoming)
                );
                if has_incoming {
                    assert_eq!(ports.pull_cursors.lock().await.as_slice(), [Some(5)]);
                    assert_eq!(ports.set_cursor_calls.lock().await.as_slice(), [8]);
                    assert_eq!(ports.pull_complete_counts.lock().await.as_slice(), [1]);
                } else {
                    assert!(ports.pull_cursors.lock().await.is_empty());
                    assert!(ports.set_cursor_calls.lock().await.is_empty());
                    assert!(ports.pull_complete_counts.lock().await.is_empty());
                }
                assert!(ports.dead_outbox_batches.lock().await.is_empty());
                assert_eq!(ports.cycle_outcomes.lock().await.as_slice(), ["push_error"]);
                assert_eq!(
                    ports.engine_errors.lock().await.as_slice(),
                    ["Push failed: 503 Service Unavailable"]
                );
                let pending = ports.pending_outbox.lock().await;
                assert_eq!(pending.len(), 1);
                assert!(!pending[0].sent);
                assert_eq!(
                    pending[0].status,
                    wealthfolio_core::sync::SyncOutboxStatus::Pending
                );
                assert_eq!(pending[0].retry_count, retry_count + 1);
                assert_eq!(
                    pending[0].last_error.as_deref(),
                    Some("503 Service Unavailable")
                );
                assert_eq!(pending[0].last_error_code.as_deref(), Some("retryable"));
                for retry_at in [
                    pending[0].next_retry_at.clone(),
                    ports.last_cycle_retry_at.lock().await.clone(),
                ] {
                    let retry_at =
                        chrono::DateTime::parse_from_rfc3339(&retry_at.expect("retry time"))
                            .expect("valid retry time");
                    assert!(retry_at >= before + chrono::Duration::seconds(delay_seconds));
                    assert!(retry_at <= Utc::now() + chrono::Duration::seconds(delay_seconds));
                }
            }
        }
    }

    #[tokio::test]
    async fn retryable_push_failure_does_not_extend_retry_deadline_while_downloading() {
        let mut ports = TestPorts::new(Some(ready_identity()), Ok(SyncState::Ready));
        ports.cursor = 5;
        ports.reconcile_response.cursor = Some(8);
        ports.push_error = Some(TransportError {
            message: "503 Service Unavailable".to_string(),
            retry_class: ApiRetryClass::Retryable,
            error_code: None,
            details: None,
        });
        let mut event = outbox_event("evt-local", "account-local", 1);
        event.retry_count = 3; // Existing backoff: 40 seconds.
        ports.pending_outbox.lock().await.push(event);

        // Hold the response to pause the download after the upload retry is scheduled.
        let mut responses = ports.pull_responses.lock().await;
        responses.push_back(single_event_pull_response(
            8,
            pull_event(
                "evt-remote",
                "account",
                "account.update.v1",
                "account-remote",
                8,
                r#"{"id":"account-remote","name":"Checking"}"#,
            ),
        ));
        let cycle_ports = ports.clone();
        let cycle = tokio::spawn(async move { run_sync_cycle(&cycle_ports, false).await });
        tokio::time::timeout(Duration::from_secs(5), async {
            while ports.pull_cursors.lock().await.is_empty() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("cycle should reach the download");
        let latest_original_deadline = Utc::now() + chrono::Duration::seconds(40);
        tokio::time::sleep(Duration::from_millis(25)).await;
        drop(responses);

        let result = cycle.await.expect("cycle task").expect("cycle");

        assert_eq!(result.status, "push_error");
        assert_eq!(result.cursor, 8);
        assert_eq!(result.pulled_count, 1);
        let retry_at = ports
            .last_cycle_retry_at
            .lock()
            .await
            .clone()
            .expect("retry time");
        let retry_at = chrono::DateTime::parse_from_rfc3339(&retry_at).expect("valid retry time");
        assert!(
            retry_at <= latest_original_deadline,
            "download extended the upload retry deadline"
        );
    }

    #[tokio::test]
    async fn uploads_carry_the_apps_sync_version() {
        let ports = TestPorts::new(Some(ready_identity()), Ok(SyncState::Ready));
        ports
            .pending_outbox
            .lock()
            .await
            .push(outbox_event("evt-local", "account-local", 1));

        run_sync_cycle(&ports, false).await.expect("cycle");

        assert_eq!(
            ports.pushed_event_types.lock().await.as_slice(),
            [format!("account.update.v{SNAPSHOT_SCHEMA_VERSION}")]
        );
    }

    /// The cloud stops this device before a change from a newer app. The device
    /// waits there: it keeps its cursor and its uploads, and asks again later.
    #[tokio::test]
    async fn update_required_keeps_the_cursor_and_still_uploads() {
        let mut ports = TestPorts::new(Some(ready_identity()), Ok(SyncState::Ready));
        ports.cursor = 5;
        ports.reconcile_response.cursor = Some(8);
        ports.push_server_cursor = Some(9);
        ports.pull_error = Some(TransportError {
            message: "409 Conflict".to_string(),
            retry_class: ApiRetryClass::Retryable,
            error_code: Some(crate::error::SYNC_UPDATE_REQUIRED.to_string()),
            details: None,
        });
        ports
            .pending_outbox
            .lock()
            .await
            .push(outbox_event("evt-local", "account-local", 1));

        let result = run_sync_cycle(&ports, false).await.expect("cycle");

        assert_eq!(result.status, "update_required");
        assert!(!result.needs_bootstrap);
        assert_eq!(result.cursor, 5);
        assert_eq!(
            ports.push_batches.lock().await.as_slice(),
            [vec!["evt-local".to_string()]]
        );
        assert_eq!(ports.pull_cursors.lock().await.as_slice(), [Some(5)]);
        assert!(ports.dead_outbox_batches.lock().await.is_empty());
        assert!(ports.set_cursor_calls.lock().await.is_empty());
        assert!(ports.applied_events.lock().await.is_empty());
        assert_eq!(
            ports.cycle_outcomes.lock().await.as_slice(),
            ["update_required"]
        );
        let retry_at = ports
            .last_cycle_retry_at
            .lock()
            .await
            .clone()
            .expect("retry time");
        let retry_at = chrono::DateTime::parse_from_rfc3339(&retry_at).expect("valid retry time");
        let wait = retry_at.with_timezone(&Utc) - Utc::now();
        assert!(wait > chrono::Duration::hours(5) && wait <= chrono::Duration::hours(6));
    }

    /// The cloud ends a page before a newer app's change, then answers update
    /// required: the page is applied and its follow-up work still runs.
    #[tokio::test]
    async fn update_required_after_a_page_still_finishes_that_page() {
        let mut ports = TestPorts::new(Some(ready_identity()), Ok(SyncState::Ready));
        ports.cursor = 5;
        ports.reconcile_response.cursor = Some(9);
        ports.pull_error = Some(TransportError {
            message: "409 Conflict".to_string(),
            retry_class: ApiRetryClass::Retryable,
            error_code: Some(crate::error::SYNC_UPDATE_REQUIRED.to_string()),
            details: None,
        });
        let mut page = single_event_pull_response(
            8,
            pull_event(
                "evt-remote",
                "account",
                "account.update.v1",
                "account-remote",
                8,
                r#"{"id":"account-remote","name":"Checking"}"#,
            ),
        );
        page.has_more = true;
        ports.pull_responses.lock().await.push_back(page);

        let result = run_sync_cycle(&ports, false).await.expect("cycle");

        assert_eq!(result.status, "update_required");
        assert_eq!(result.cursor, 8);
        assert_eq!(result.pulled_count, 1);
        assert_eq!(
            ports.pull_cursors.lock().await.as_slice(),
            [Some(5), Some(8)]
        );
        assert_eq!(ports.set_cursor_calls.lock().await.as_slice(), [8]);
        assert_eq!(ports.applied_events.lock().await.len(), 1);
        assert_eq!(ports.pull_complete_counts.lock().await.as_slice(), [1]);
    }

    #[tokio::test]
    async fn retryable_push_failure_preserves_upload_retry_when_download_also_fails() {
        let mut ports = TestPorts::new(Some(ready_identity()), Ok(SyncState::Ready));
        ports.cursor = 5;
        ports.reconcile_response.cursor = Some(8);
        ports.push_error = Some(TransportError {
            message: "503 Service Unavailable".to_string(),
            retry_class: ApiRetryClass::Retryable,
            error_code: None,
            details: None,
        });
        ports
            .pending_outbox
            .lock()
            .await
            .push(outbox_event("evt-local", "account-local", 1));
        // With no queued response, the transport fails the download.

        let result = run_sync_cycle(&ports, false).await.expect("cycle");

        assert_eq!(result.status, "pull_error");
        assert_eq!(result.cursor, 5);
        assert_eq!(result.pushed_count, 0);
        assert_eq!(result.pulled_count, 0);
        assert_eq!(ports.pull_cursors.lock().await.as_slice(), [Some(5)]);
        assert!(ports.applied_events.lock().await.is_empty());
        assert!(ports.set_cursor_calls.lock().await.is_empty());
        assert!(ports.pull_complete_counts.lock().await.is_empty());
        assert_eq!(ports.cycle_outcomes.lock().await.as_slice(), ["pull_error"]);
        let pending = ports.pending_outbox.lock().await;
        assert_eq!(pending.len(), 1);
        assert!(!pending[0].sent);
        assert_eq!(pending[0].retry_count, 1);
        assert!(pending[0].next_retry_at.is_some());
        assert_eq!(
            pending[0].last_error.as_deref(),
            Some("503 Service Unavailable")
        );
    }

    #[tokio::test]
    async fn upload_retry_wakes_after_download_recovers_during_backoff() {
        let mut ports = TestPorts::new(Some(ready_identity()), Ok(SyncState::Ready));
        ports.cursor = 5;
        ports.reconcile_response.cursor = Some(8);
        ports.push_error = Some(TransportError {
            message: "503 Service Unavailable".to_string(),
            retry_class: ApiRetryClass::Retryable,
            error_code: None,
            details: None,
        });
        let mut event = outbox_event("evt-local", "account-local", 1);
        event.retry_count = 3; // Existing backoff: 40 seconds.
        ports.pending_outbox.lock().await.push(event);

        // No response: the first download fails and schedules a 10-second retry.
        let failed = run_sync_cycle(&ports, false).await.expect("failed cycle");
        assert_eq!(failed.status, "pull_error");
        let download_delay = compute_cycle_delay_ms(&ports, 0).await;
        assert!((1_000..=10_000).contains(&download_delay));
        let upload_retry_at = ports.pending_outbox.lock().await[0]
            .next_retry_at
            .clone()
            .expect("upload retry deadline");

        // Run the recovery cycle before the upload becomes eligible again.
        ports
            .pull_responses
            .lock()
            .await
            .push_back(single_event_pull_response(
                8,
                pull_event(
                    "evt-remote",
                    "account",
                    "account.update.v1",
                    "account-remote",
                    8,
                    r#"{"id":"account-remote","name":"Checking"}"#,
                ),
            ));
        let recovered = run_sync_cycle(&ports, false).await.expect("recovery cycle");
        assert_eq!(recovered.status, "ok");
        assert_eq!(recovered.cursor, 8);
        assert_eq!(recovered.pulled_count, 1);
        assert_eq!(ports.push_batches.lock().await.len(), 1);
        assert!(ports.last_cycle_retry_at.lock().await.is_none());
        assert!(!ports.has_pending_outbox().await.expect("ready uploads"));
        assert_eq!(
            ports.pending_outbox.lock().await[0]
                .next_retry_at
                .as_deref(),
            Some(upload_retry_at.as_str())
        );
        let remaining_ms = millis_until_rfc3339(&upload_retry_at).expect("retry time");
        let delay_ms = compute_cycle_delay_ms(&ports, 0).await;
        assert!(
            (1_000..=remaining_ms).contains(&delay_ms),
            "upload retry was delayed until the periodic cycle: {delay_ms} ms"
        );
    }

    #[tokio::test]
    async fn upload_retry_wakes_before_unsupported_download_backoff() {
        let mut ports = TestPorts::new(Some(ready_identity()), Ok(SyncState::Ready));
        ports.cursor = 5;
        ports.reconcile_response.cursor = Some(8);
        ports.push_error = Some(TransportError {
            message: "503 Service Unavailable".to_string(),
            retry_class: ApiRetryClass::Retryable,
            error_code: None,
            details: None,
        });
        let mut event = outbox_event("evt-local", "account-local", 1);
        event.retry_count = 3;
        ports.pending_outbox.lock().await.push(event);
        ports
            .pull_responses
            .lock()
            .await
            .push_back(single_event_pull_response(
                8,
                pull_event(
                    "evt-remote",
                    "account",
                    "account.future.v1",
                    "account-remote",
                    8,
                    "{}",
                ),
            ));

        let result = run_sync_cycle(&ports, false).await.expect("cycle");
        assert_eq!(result.status, "replay_blocked");
        assert_eq!(result.cursor, 5);
        assert!(ports.applied_events.lock().await.is_empty());
        let cycle_retry_at = ports
            .last_cycle_retry_at
            .lock()
            .await
            .clone()
            .expect("replay retry");
        assert!(millis_until_rfc3339(&cycle_retry_at).expect("retry time") > 21_000_000);
        let upload_retry_at = ports.pending_outbox.lock().await[0]
            .next_retry_at
            .clone()
            .expect("upload retry deadline");
        let remaining_ms = millis_until_rfc3339(&upload_retry_at).expect("retry time");
        let delay_ms = compute_cycle_delay_ms(&ports, 0).await;
        assert!(
            (1_000..=remaining_ms).contains(&delay_ms),
            "upload retry was delayed by the replay backoff: {delay_ms} ms"
        );
        assert_eq!(ports.push_batches.lock().await.len(), 1);
    }

    #[tokio::test]
    async fn upload_retry_does_not_shorten_subscription_pause() {
        for (status, seconds) in [
            ("subscription_required", 300),
            ("subscription_check_error", 60),
        ] {
            let ports = TestPorts::new(Some(ready_identity()), Ok(SyncState::Ready));
            let mut event = outbox_event("evt-local", "account-local", 1);
            event.next_retry_at = Some((Utc::now() + chrono::Duration::seconds(40)).to_rfc3339());
            ports.pending_outbox.lock().await.push(event);
            ports
                .mark_cycle_outcome(
                    status.to_string(),
                    0,
                    Some((Utc::now() + chrono::Duration::seconds(seconds)).to_rfc3339()),
                )
                .await
                .expect("subscription pause");
            assert!(compute_cycle_delay_ms(&ports, 0).await > 40_000);
            assert!(ports.push_batches.lock().await.is_empty());
            assert!(ports.pull_cursors.lock().await.is_empty());
        }
    }

    #[tokio::test]
    async fn other_push_failures_still_stop_before_downloading() {
        for (retry_class, code, message, status) in [
            (
                ApiRetryClass::Permanent,
                None,
                "400 Bad Request",
                "push_error",
            ),
            (
                ApiRetryClass::ReauthRequired,
                None,
                "401 Unauthorized",
                "auth_error",
            ),
            (
                ApiRetryClass::Retryable,
                Some("SUBSCRIPTION_REQUIRED"),
                "Subscription required",
                "subscription_required",
            ),
            (
                ApiRetryClass::Retryable,
                Some("SYNC_KEY_VERSION_MISMATCH"),
                "KEY_VERSION_MISMATCH",
                "key_version_mismatch",
            ),
        ] {
            let mut ports = TestPorts::new(Some(ready_identity()), Ok(SyncState::Ready));
            ports.reconcile_response.cursor = Some(8);
            ports.push_error = Some(TransportError {
                message: message.to_string(),
                retry_class,
                error_code: code.map(str::to_string),
                details: None,
            });
            ports
                .pending_outbox
                .lock()
                .await
                .push(outbox_event("evt-local", "account-local", 1));

            let result = run_sync_cycle(&ports, false).await.expect("cycle");

            assert_eq!(result.status, status);
            assert_eq!(result.cursor, 0);
            assert!(ports.pull_cursors.lock().await.is_empty());
            assert!(ports.applied_events.lock().await.is_empty());
            assert!(ports.set_cursor_calls.lock().await.is_empty());
            assert!(ports.pull_complete_counts.lock().await.is_empty());
        }
    }

    #[tokio::test]
    async fn run_sync_cycle_noop_pulls_when_server_cursor_is_ahead() {
        let mut ports = TestPorts::new(Some(ready_identity()), Ok(SyncState::Ready));
        ports.cursor = 5;
        ports.reconcile_response.cursor = Some(8);
        ports
            .pull_responses
            .lock()
            .await
            .push_back(single_event_pull_response(
                8,
                pull_event(
                    "evt-account-1",
                    "account",
                    "account.update.v1",
                    "account-1",
                    8,
                    r#"{"id":"account-1","name":"Checking"}"#,
                ),
            ));

        let result = run_sync_cycle(&ports, false).await.expect("cycle");

        assert_eq!(result.status, "ok");
        assert_eq!(result.cursor, 8);
        assert_eq!(result.pulled_count, 1);
        assert_eq!(ports.pull_cursors.lock().await.as_slice(), [Some(5)]);
        assert_eq!(ports.set_cursor_calls.lock().await.as_slice(), [8]);
        let applied_events = ports.applied_events.lock().await;
        assert_eq!(applied_events.len(), 1);
        assert_eq!(applied_events[0].event_id, "evt-account-1");
        assert!(ports.push_batches.lock().await.is_empty());
        assert!(ports.engine_errors.lock().await.is_empty());
    }

    #[tokio::test]
    async fn run_sync_cycle_noop_skips_pull_when_server_cursor_is_not_ahead() {
        for server_cursor in [Some(5), Some(4), None] {
            let mut ports = TestPorts::new(Some(ready_identity()), Ok(SyncState::Ready));
            ports.cursor = 5;
            ports.reconcile_response.cursor = server_cursor;

            let result = run_sync_cycle(&ports, false).await.expect("cycle");

            assert_eq!(result.status, "ok");
            assert_eq!(result.cursor, 5);
            assert_eq!(result.lock_version, 0);
            assert_eq!(result.pulled_count, 0);
            assert!(ports.pull_cursors.lock().await.is_empty());
            assert!(ports.set_cursor_calls.lock().await.is_empty());
            assert!(ports.applied_events.lock().await.is_empty());
            assert!(ports.push_batches.lock().await.is_empty());
        }
    }

    #[tokio::test]
    async fn run_sync_cycle_noop_reports_pull_failure_when_server_cursor_is_ahead() {
        let mut ports = TestPorts::new(Some(ready_identity()), Ok(SyncState::Ready));
        ports.cursor = 5;
        ports.reconcile_response.cursor = Some(8);
        // With no queued response, the transport fails the pull.

        let result = run_sync_cycle(&ports, false).await.expect("cycle");

        assert_eq!(result.status, "pull_error");
        assert_eq!(result.cursor, 5);
        assert_eq!(ports.pull_cursors.lock().await.as_slice(), [Some(5)]);
        assert!(ports.set_cursor_calls.lock().await.is_empty());
        assert!(ports.applied_events.lock().await.is_empty());
        assert!(ports.push_batches.lock().await.is_empty());
        assert_eq!(ports.engine_errors.lock().await.len(), 1);
        assert_eq!(ports.cycle_outcomes.lock().await.as_slice(), ["pull_error"]);
    }

    #[tokio::test]
    async fn run_sync_cycle_skips_unknown_remote_entity_and_advances_cursor() {
        let mut ports = TestPorts::new(Some(ready_identity()), Ok(SyncState::Ready));
        ports.reconcile_response.action = "PULL_TAIL".to_string();
        ports.reconcile_response.cursor = Some(7);
        ports
            .pull_responses
            .lock()
            .await
            .push_back(single_event_pull_response(
                7,
                pull_event(
                    "evt-future-1",
                    "future_entity",
                    "future_entity.create.v1",
                    "future-1",
                    7,
                    "not-json",
                ),
            ));

        let result = run_sync_cycle(&ports, false)
            .await
            .expect("cycle should skip unknown remote entities");

        assert_eq!(result.status, "ok");
        assert_eq!(result.cursor, 7);
        assert_eq!(result.pulled_count, 0);
        assert!(ports.applied_events.lock().await.is_empty());
        assert_eq!(ports.set_cursor_calls.lock().await.as_slice(), [7]);
        assert!(ports.engine_errors.lock().await.is_empty());
    }

    #[tokio::test]
    async fn run_sync_cycle_replays_known_remote_entity_normally() {
        let mut ports = TestPorts::new(Some(ready_identity()), Ok(SyncState::Ready));
        ports.reconcile_response.action = "PULL_TAIL".to_string();
        ports.reconcile_response.cursor = Some(8);
        ports
            .pull_responses
            .lock()
            .await
            .push_back(single_event_pull_response(
                8,
                pull_event(
                    "evt-account-1",
                    sync_entity_name(&SyncEntity::Account),
                    "account.update.v1",
                    "account-1",
                    8,
                    r#"{"id":"account-1","name":"Checking"}"#,
                ),
            ));

        let result = run_sync_cycle(&ports, false)
            .await
            .expect("cycle should replay known remote entities");

        assert_eq!(result.status, "ok");
        assert_eq!(result.cursor, 8);
        assert_eq!(result.pulled_count, 1);
        assert_eq!(ports.set_cursor_calls.lock().await.as_slice(), [8]);

        let applied_events = ports.applied_events.lock().await;
        assert_eq!(applied_events.len(), 1);
        assert_eq!(applied_events[0].entity, SyncEntity::Account);
        assert_eq!(applied_events[0].entity_id, "account-1");
        assert_eq!(applied_events[0].op, SyncOperation::Update);
        assert_eq!(applied_events[0].event_id, "evt-account-1");
    }

    #[tokio::test]
    async fn run_sync_cycle_key_version_mismatch_drops_only_stale_outbox_events() {
        let identity = SyncIdentity {
            device_id: Some("019cb093-06a8-7534-8677-546317b17957".to_string()),
            root_key: Some("root-key".to_string()),
            key_version: Some(40),
        };
        let mut ports = TestPorts::new(Some(identity), Ok(SyncState::Ready));
        ports.push_error = Some(TransportError {
            message: "SYNC_KEY_VERSION_MISMATCH".to_string(),
            retry_class: ApiRetryClass::Permanent,
            error_code: Some("SYNC_KEY_VERSION_MISMATCH".to_string()),
            details: None,
        });
        {
            let mut pending = ports.pending_outbox.lock().await;
            pending.push(outbox_event(
                "evt-stale",
                "019cb093-06a8-7534-8677-546317b17957",
                38,
            ));
            pending.push(outbox_event(
                "evt-current",
                "019cb093-06a8-7534-8677-546317b17957",
                40,
            ));
        }

        let result = run_sync_cycle(&ports, false)
            .await
            .expect("cycle should self-heal stale key version mismatch");

        assert_eq!(result.status, "ok");
        let dead_batches = ports.dead_outbox_batches.lock().await.clone();
        assert_eq!(dead_batches.len(), 1);
        assert_eq!(dead_batches[0], vec!["evt-stale".to_string()]);
        let remaining_ids = ports
            .pending_outbox
            .lock()
            .await
            .iter()
            .map(|event| event.event_id.clone())
            .collect::<Vec<_>>();
        assert_eq!(remaining_ids, vec!["evt-current".to_string()]);
        assert!(ports.engine_errors.lock().await.is_empty());
    }

    #[tokio::test]
    async fn run_sync_cycle_key_version_mismatch_without_stale_events_fails() {
        let identity = SyncIdentity {
            device_id: Some("019cb093-06a8-7534-8677-546317b17957".to_string()),
            root_key: Some("root-key".to_string()),
            key_version: Some(40),
        };
        let mut ports = TestPorts::new(Some(identity), Ok(SyncState::Ready));
        ports.push_error = Some(TransportError {
            message: "SYNC_KEY_VERSION_MISMATCH".to_string(),
            retry_class: ApiRetryClass::Permanent,
            error_code: Some("SYNC_KEY_VERSION_MISMATCH".to_string()),
            details: None,
        });
        {
            let mut pending = ports.pending_outbox.lock().await;
            pending.push(outbox_event(
                "evt-current",
                "019cb093-06a8-7534-8677-546317b17957",
                40,
            ));
        }

        let result = run_sync_cycle(&ports, false)
            .await
            .expect("cycle should return a key version mismatch status");

        assert_eq!(result.status, "key_version_mismatch");
        let dead_batches = ports.dead_outbox_batches.lock().await.clone();
        assert!(
            dead_batches.is_empty(),
            "current-epoch outbox rows must stay pending across key rotation until re-pairing"
        );
        assert_eq!(ports.engine_errors.lock().await.len(), 1);
        assert_eq!(
            ports.cycle_outcomes.lock().await.last().map(String::as_str),
            Some("key_version_mismatch")
        );
    }

    #[tokio::test]
    async fn run_sync_cycle_handles_409_update_required_without_moving_cursor() {
        let identity = SyncIdentity {
            device_id: Some("019cb093-06a8-7534-8677-546317b17957".to_string()),
            root_key: Some("root-key".to_string()),
            key_version: Some(1),
        };
        let mut ports = TestPorts::new(Some(identity), Ok(SyncState::Ready));
        ports.cursor = 42;
        ports.reconcile_response = crate::ReconcileReadyStateResponse {
            action: "PULL_TAIL".to_string(),
            cursor: Some(50),
            latest_snapshot: None,
            generation: Some(1),
            user_id: None,
            team_id: None,
        };
        // Inject a 409 SYNC_UPDATE_REQUIRED error on pull via pull_error
        let err_ports = UpdateRequiredPorts(ports);
        let result = run_sync_cycle(&err_ports, false)
            .await
            .expect("cycle returns update_required");
        assert_eq!(result.status, "update_required");
        assert_eq!(result.cursor, 42);
        assert!(err_ports.0.set_cursor_calls.lock().await.is_empty());
        let retry_at = err_ports.0.last_cycle_retry_at.lock().await.clone();
        assert!(retry_at.is_some());
    }

    #[derive(Clone)]
    struct UpdateRequiredPorts(TestPorts);

    #[async_trait]
    impl OutboxStore for UpdateRequiredPorts {
        async fn list_pending_outbox(
            &self,
            limit: i64,
        ) -> Result<Vec<wealthfolio_core::sync::SyncOutboxEvent>, String> {
            self.0.list_pending_outbox(limit).await
        }
        async fn mark_outbox_dead(
            &self,
            event_ids: Vec<String>,
            error_message: Option<String>,
            error_code: Option<String>,
        ) -> Result<(), String> {
            self.0
                .mark_outbox_dead(event_ids, error_message, error_code)
                .await
        }
        async fn mark_outbox_sent(&self, event_ids: Vec<String>) -> Result<(), String> {
            self.0.mark_outbox_sent(event_ids).await
        }
        async fn schedule_outbox_retry(
            &self,
            event_ids: Vec<String>,
            delay_seconds: i64,
            error_message: Option<String>,
            error_code: Option<String>,
        ) -> Result<(), String> {
            self.0
                .schedule_outbox_retry(event_ids, delay_seconds, error_message, error_code)
                .await
        }
        async fn mark_push_completed(&self) -> Result<(), String> {
            self.0.mark_push_completed().await
        }
        async fn has_pending_outbox(&self) -> Result<bool, String> {
            self.0.has_pending_outbox().await
        }
        async fn next_outbox_retry_at(&self) -> Result<Option<String>, String> {
            self.0.next_outbox_retry_at().await
        }
        async fn known_outbox_event_ids(
            &self,
            event_ids: Vec<String>,
        ) -> Result<std::collections::HashSet<String>, String> {
            self.0.known_outbox_event_ids(event_ids).await
        }
    }

    #[async_trait]
    impl ReplayStore for UpdateRequiredPorts {
        async fn acquire_cycle_lock(&self) -> Result<i64, String> {
            self.0.acquire_cycle_lock().await
        }
        async fn verify_cycle_lock(&self, lock_version: i64) -> Result<bool, String> {
            self.0.verify_cycle_lock(lock_version).await
        }
        async fn get_cursor(&self) -> Result<i64, String> {
            self.0.get_cursor().await
        }
        async fn set_cursor(&self, cursor: i64) -> Result<(), String> {
            self.0.set_cursor(cursor).await
        }
        async fn apply_remote_events_lww_batch(
            &self,
            events: Vec<ReplayEvent>,
        ) -> Result<usize, String> {
            self.0.apply_remote_events_lww_batch(events).await
        }
        async fn apply_remote_event_lww(&self, event: ReplayEvent) -> Result<bool, String> {
            self.0.apply_remote_event_lww(event).await
        }
        async fn mark_pull_completed(&self) -> Result<(), String> {
            self.0.mark_pull_completed().await
        }
        async fn mark_cycle_outcome(
            &self,
            status: String,
            duration_ms: i64,
            next_retry_at: Option<String>,
        ) -> Result<(), String> {
            self.0
                .mark_cycle_outcome(status, duration_ms, next_retry_at)
                .await
        }
        async fn mark_engine_error(&self, message: String) -> Result<(), String> {
            self.0.mark_engine_error(message).await
        }
        async fn prune_sync_outbox(
            &self,
            sent_before: chrono::DateTime<chrono::Utc>,
            dead_before: chrono::DateTime<chrono::Utc>,
        ) -> Result<usize, String> {
            self.0.prune_sync_outbox(sent_before, dead_before).await
        }
        async fn prune_applied_events_up_to_seq(&self, seq: i64) -> Result<(), String> {
            self.0.prune_applied_events_up_to_seq(seq).await
        }
        async fn get_engine_status(
            &self,
        ) -> Result<wealthfolio_core::sync::SyncEngineStatus, String> {
            self.0.get_engine_status().await
        }
    }

    #[async_trait]
    impl SyncTransport for UpdateRequiredPorts {
        async fn get_events_cursor(
            &self,
            token: &str,
            device_id: &str,
        ) -> Result<crate::SyncCursorResponse, TransportError> {
            self.0.get_events_cursor(token, device_id).await
        }
        async fn push_events(
            &self,
            token: &str,
            device_id: &str,
            request: SyncPushRequest,
        ) -> Result<crate::SyncPushResponse, TransportError> {
            self.0.push_events(token, device_id, request).await
        }
        async fn pull_events(
            &self,
            _token: &str,
            _device_id: &str,
            _from_cursor: Option<i64>,
            _limit: Option<i64>,
        ) -> Result<crate::SyncPullResponse, TransportError> {
            Err(TransportError {
                message: "SYNC_UPDATE_REQUIRED".to_string(),
                retry_class: ApiRetryClass::Permanent,
                error_code: Some(crate::error::SYNC_UPDATE_REQUIRED.to_string()),
                details: None,
            })
        }
        async fn get_reconcile_ready_state(
            &self,
            token: &str,
            device_id: &str,
        ) -> Result<crate::ReconcileReadyStateResponse, TransportError> {
            self.0.get_reconcile_ready_state(token, device_id).await
        }
    }

    #[async_trait]
    impl CredentialStore for UpdateRequiredPorts {
        fn has_cloud_session(&self) -> Result<bool, String> {
            self.0.has_cloud_session()
        }
        fn get_sync_identity(&self) -> Option<SyncIdentity> {
            self.0.get_sync_identity()
        }
        async fn get_access_token(&self) -> Result<String, String> {
            self.0.get_access_token().await
        }
        async fn get_sync_state(&self) -> Result<SyncState, String> {
            self.0.get_sync_state().await
        }
        async fn get_sync_state_for_cycle(&self) -> Result<SyncState, String> {
            self.0.get_sync_state_for_cycle().await
        }
        async fn persist_device_config(&self, identity: &SyncIdentity, trust_state: &str) {
            self.0.persist_device_config(identity, trust_state).await
        }
        fn encrypt_sync_payload(
            &self,
            plaintext_payload: &str,
            identity: &SyncIdentity,
            aad: &crate::event_envelope::EventEnvelopeAad<'_>,
        ) -> Result<String, String> {
            self.0
                .encrypt_sync_payload(plaintext_payload, identity, aad)
        }
        fn decrypt_sync_payload(
            &self,
            event: &crate::SyncEvent,
            identity: &SyncIdentity,
        ) -> Result<crate::event_envelope::DecryptedEventPayload, String> {
            self.0.decrypt_sync_payload(event, identity)
        }
    }

    struct BatchFallbackPorts {
        inner: TestPorts,
        batch_error: String,
        fail_event_id: Option<String>,
    }

    #[async_trait]
    impl OutboxStore for BatchFallbackPorts {
        async fn list_pending_outbox(
            &self,
            limit: i64,
        ) -> Result<Vec<wealthfolio_core::sync::SyncOutboxEvent>, String> {
            self.inner.list_pending_outbox(limit).await
        }
        async fn mark_outbox_dead(
            &self,
            event_ids: Vec<String>,
            error_message: Option<String>,
            error_code: Option<String>,
        ) -> Result<(), String> {
            self.inner
                .mark_outbox_dead(event_ids, error_message, error_code)
                .await
        }
        async fn mark_outbox_sent(&self, event_ids: Vec<String>) -> Result<(), String> {
            self.inner.mark_outbox_sent(event_ids).await
        }
        async fn schedule_outbox_retry(
            &self,
            event_ids: Vec<String>,
            delay_seconds: i64,
            error_message: Option<String>,
            error_code: Option<String>,
        ) -> Result<(), String> {
            self.inner
                .schedule_outbox_retry(event_ids, delay_seconds, error_message, error_code)
                .await
        }
        async fn mark_push_completed(&self) -> Result<(), String> {
            self.inner.mark_push_completed().await
        }
        async fn has_pending_outbox(&self) -> Result<bool, String> {
            self.inner.has_pending_outbox().await
        }
        async fn next_outbox_retry_at(&self) -> Result<Option<String>, String> {
            self.inner.next_outbox_retry_at().await
        }
        async fn known_outbox_event_ids(
            &self,
            event_ids: Vec<String>,
        ) -> Result<std::collections::HashSet<String>, String> {
            self.inner.known_outbox_event_ids(event_ids).await
        }
    }

    #[async_trait]
    impl ReplayStore for BatchFallbackPorts {
        async fn acquire_cycle_lock(&self) -> Result<i64, String> {
            self.inner.acquire_cycle_lock().await
        }
        async fn verify_cycle_lock(&self, lock_version: i64) -> Result<bool, String> {
            self.inner.verify_cycle_lock(lock_version).await
        }
        async fn get_cursor(&self) -> Result<i64, String> {
            self.inner.get_cursor().await
        }
        async fn set_cursor(&self, cursor: i64) -> Result<(), String> {
            self.inner.set_cursor(cursor).await
        }
        async fn apply_remote_events_lww_batch(
            &self,
            _events: Vec<ReplayEvent>,
        ) -> Result<usize, String> {
            Err(self.batch_error.clone())
        }
        async fn apply_remote_event_lww(&self, event: ReplayEvent) -> Result<bool, String> {
            self.inner
                .per_event_apply_calls
                .fetch_add(1, Ordering::SeqCst);
            if self.fail_event_id.as_deref() == Some(event.event_id.as_str()) {
                return Err("FOREIGN KEY constraint failed".to_string());
            }
            self.inner.applied_events.lock().await.push(event);
            Ok(true)
        }
        async fn mark_pull_completed(&self) -> Result<(), String> {
            self.inner.mark_pull_completed().await
        }
        async fn mark_cycle_outcome(
            &self,
            status: String,
            duration_ms: i64,
            next_retry_at: Option<String>,
        ) -> Result<(), String> {
            self.inner
                .mark_cycle_outcome(status, duration_ms, next_retry_at)
                .await
        }
        async fn mark_engine_error(&self, message: String) -> Result<(), String> {
            self.inner.mark_engine_error(message).await
        }
        async fn prune_sync_outbox(
            &self,
            sent_before: chrono::DateTime<chrono::Utc>,
            dead_before: chrono::DateTime<chrono::Utc>,
        ) -> Result<usize, String> {
            self.inner.prune_sync_outbox(sent_before, dead_before).await
        }
        async fn prune_applied_events_up_to_seq(&self, seq: i64) -> Result<(), String> {
            self.inner.prune_applied_events_up_to_seq(seq).await
        }
        async fn get_engine_status(
            &self,
        ) -> Result<wealthfolio_core::sync::SyncEngineStatus, String> {
            self.inner.get_engine_status().await
        }
    }

    #[async_trait]
    impl SyncTransport for BatchFallbackPorts {
        async fn get_events_cursor(
            &self,
            token: &str,
            device_id: &str,
        ) -> Result<crate::SyncCursorResponse, TransportError> {
            self.inner.get_events_cursor(token, device_id).await
        }
        async fn push_events(
            &self,
            token: &str,
            device_id: &str,
            request: SyncPushRequest,
        ) -> Result<crate::SyncPushResponse, TransportError> {
            self.inner.push_events(token, device_id, request).await
        }
        async fn pull_events(
            &self,
            token: &str,
            device_id: &str,
            from_cursor: Option<i64>,
            limit: Option<i64>,
        ) -> Result<crate::SyncPullResponse, TransportError> {
            self.inner
                .pull_events(token, device_id, from_cursor, limit)
                .await
        }
        async fn get_reconcile_ready_state(
            &self,
            token: &str,
            device_id: &str,
        ) -> Result<crate::ReconcileReadyStateResponse, TransportError> {
            self.inner.get_reconcile_ready_state(token, device_id).await
        }
    }

    #[async_trait]
    impl CredentialStore for BatchFallbackPorts {
        fn has_cloud_session(&self) -> Result<bool, String> {
            self.inner.has_cloud_session()
        }
        fn get_sync_identity(&self) -> Option<SyncIdentity> {
            self.inner.get_sync_identity()
        }
        async fn get_access_token(&self) -> Result<String, String> {
            self.inner.get_access_token().await
        }
        async fn get_sync_state(&self) -> Result<SyncState, String> {
            self.inner.get_sync_state().await
        }
        async fn persist_device_config(&self, identity: &SyncIdentity, trust_state: &str) {
            self.inner
                .persist_device_config(identity, trust_state)
                .await
        }
        fn encrypt_sync_payload(
            &self,
            plaintext_payload: &str,
            identity: &SyncIdentity,
            aad: &crate::event_envelope::EventEnvelopeAad<'_>,
        ) -> Result<String, String> {
            self.inner
                .encrypt_sync_payload(plaintext_payload, identity, aad)
        }
        fn decrypt_sync_payload(
            &self,
            event: &crate::SyncEvent,
            identity: &SyncIdentity,
        ) -> Result<crate::event_envelope::DecryptedEventPayload, String> {
            self.inner.decrypt_sync_payload(event, identity)
        }
    }

    #[tokio::test]
    async fn non_transient_batch_replay_error_falls_back_per_event_and_parks_culprit() {
        let mut inner = TestPorts::new(Some(ready_identity()), Ok(SyncState::Ready));
        inner.reconcile_response.action = "PULL_TAIL".to_string();
        inner.reconcile_response.cursor = Some(12);
        inner
            .pull_responses
            .lock()
            .await
            .push_back(crate::SyncPullResponse {
                from: 0,
                to: 12,
                next_cursor: 12,
                has_more: false,
                gc_watermark: None,
                latest_snapshot_seq: None,
                generation: None,
                events: vec![
                    pull_event(
                        "evt-healthy-11",
                        "account",
                        "account.create.v1",
                        "acc-11",
                        11,
                        "{\"id\":\"acc-11\"}",
                    ),
                    pull_event(
                        "evt-bad-12",
                        "account",
                        "account.create.v1",
                        "acc-12",
                        12,
                        "{\"id\":\"acc-12\"}",
                    ),
                ],
            });

        let ports = BatchFallbackPorts {
            inner,
            batch_error: "Local data has foreign key violations (pre-existing orphan)".to_string(),
            fail_event_id: Some("evt-bad-12".to_string()),
        };

        let result = run_sync_cycle(&ports, false).await.expect("cycle succeeds");
        assert_eq!(result.status, "ok");
        assert_eq!(result.cursor, 12);
        assert_eq!(result.pulled_count, 1);
        assert_eq!(ports.inner.applied_events.lock().await.len(), 1);
        assert_eq!(
            ports.inner.applied_events.lock().await[0].event_id,
            "evt-healthy-11"
        );
    }

    #[tokio::test]
    async fn transient_batch_replay_error_aborts_without_advancing_cursor() {
        let mut inner = TestPorts::new(Some(ready_identity()), Ok(SyncState::Ready));
        inner.reconcile_response.action = "PULL_TAIL".to_string();
        inner.reconcile_response.cursor = Some(12);
        inner
            .pull_responses
            .lock()
            .await
            .push_back(single_event_pull_response(
                12,
                pull_event(
                    "evt-busy-11",
                    "account",
                    "account.create.v1",
                    "acc-11",
                    11,
                    "{\"id\":\"acc-11\"}",
                ),
            ));

        let ports = BatchFallbackPorts {
            inner,
            batch_error: "database is locked (SQLITE_BUSY)".to_string(),
            fail_event_id: None,
        };

        let result = run_sync_cycle(&ports, false)
            .await
            .expect("cycle returns replay_error");
        assert_eq!(result.status, "replay_error");
        assert_eq!(result.cursor, 0);
        assert!(ports.inner.set_cursor_calls.lock().await.is_empty());
    }

    #[tokio::test]
    async fn background_loop_stops_when_server_reports_device_revoked() {
        let mut ports = TestPorts::new(Some(ready_identity()), Ok(SyncState::Ready));
        ports.reconcile_error = Some(TransportError {
            message: "Device has been revoked".to_string(),
            retry_class: ApiRetryClass::Permanent,
            error_code: Some(crate::error::DEVICE_REVOKED.to_string()),
            details: None,
        });
        let ports = Arc::new(ports);
        let runtime = Arc::new(DeviceSyncRuntimeState::new());

        runtime.ensure_background_started(Arc::clone(&ports)).await;
        wait_for_background_stopped(runtime.as_ref(), 2_000).await;

        assert_eq!(
            ports.cycle_outcomes.lock().await.as_slice(),
            ["device_revoked"]
        );
        assert_eq!(
            ports.persisted_trust_states.lock().await.as_slice(),
            ["untrusted"]
        );
    }

    #[tokio::test]
    async fn background_loop_stops_on_device_revoked_even_when_outcome_persist_fails() {
        let mut ports = TestPorts::new(Some(ready_identity()), Ok(SyncState::Ready));
        ports.fail_mark_cycle_outcome = true;
        ports.reconcile_error = Some(TransportError {
            message: "Device has been revoked".to_string(),
            retry_class: ApiRetryClass::Permanent,
            error_code: Some(crate::error::DEVICE_REVOKED.to_string()),
            details: None,
        });
        let ports = Arc::new(ports);
        let runtime = Arc::new(DeviceSyncRuntimeState::new());

        runtime.ensure_background_started(Arc::clone(&ports)).await;
        wait_for_background_stopped(runtime.as_ref(), 2_000).await;

        assert_eq!(
            ports.persisted_trust_states.lock().await.as_slice(),
            ["untrusted"]
        );
    }

    #[tokio::test]
    async fn replays_self_originated_events_missing_from_local_outbox_and_skips_known_ones() {
        let mut ports = TestPorts::new(Some(ready_identity()), Ok(SyncState::Ready));
        ports.cursor = 100;
        ports.reconcile_response.action = "PULL_TAIL".to_string();
        ports.reconcile_response.cursor = Some(102);

        // Simulate one event still in local outbox (normal cycle) and one absent
        // (lost when restoring an older snapshot at seq 100).
        let mut known_sent = outbox_event("evt-self-known", "acc-known", 1);
        known_sent.sent = true;
        known_sent.status = wealthfolio_core::sync::SyncOutboxStatus::Sent;
        ports.pending_outbox.lock().await.push(known_sent);

        let mut self_known_remote = pull_event(
            "evt-self-known",
            "account",
            "account.update.v8",
            "acc-known",
            101,
            r#"{"id":"acc-known","name":"Already local"}"#,
        );
        self_known_remote.device_id = "device-local".to_string();

        let mut self_after_restore = pull_event(
            "evt-self-lost",
            "account",
            "account.update.v8",
            "acc-lost",
            102,
            r#"{"id":"acc-lost","name":"Recovered after restore"}"#,
        );
        self_after_restore.device_id = "device-local".to_string();

        ports
            .pull_responses
            .lock()
            .await
            .push_back(crate::SyncPullResponse {
                from: 100,
                to: 102,
                next_cursor: 102,
                has_more: false,
                events: vec![self_known_remote, self_after_restore],
                gc_watermark: Some(0),
                latest_snapshot_seq: Some(100),
                generation: None,
            });

        let result = run_sync_cycle(&ports, false).await.expect("cycle");
        assert_eq!(result.status, "ok");
        assert_eq!(result.cursor, 102);
        assert_eq!(result.pulled_count, 1);

        let applied = ports.applied_events.lock().await;
        assert_eq!(applied.len(), 1);
        assert_eq!(applied[0].event_id, "evt-self-lost");
    }

    fn real_crypto_identity() -> (SyncIdentity, String) {
        let root_key = crate::crypto::generate_root_key();
        (
            SyncIdentity {
                device_id: Some("device-local".to_string()),
                root_key: Some(root_key.clone()),
                key_version: Some(1),
            },
            root_key,
        )
    }

    /// Test wrapper that delegates storage and transport to `TestPorts` while
    /// intentionally inheriting the production `CredentialStore::encrypt_sync_payload`
    /// and `CredentialStore::decrypt_sync_payload` default implementations directly.
    struct RealCryptoPorts(TestPorts);

    #[async_trait]
    impl OutboxStore for RealCryptoPorts {
        async fn list_pending_outbox(
            &self,
            limit: i64,
        ) -> Result<Vec<wealthfolio_core::sync::SyncOutboxEvent>, String> {
            self.0.list_pending_outbox(limit).await
        }
        async fn mark_outbox_dead(
            &self,
            event_ids: Vec<String>,
            error_message: Option<String>,
            error_code: Option<String>,
        ) -> Result<(), String> {
            self.0
                .mark_outbox_dead(event_ids, error_message, error_code)
                .await
        }
        async fn mark_outbox_sent(&self, event_ids: Vec<String>) -> Result<(), String> {
            self.0.mark_outbox_sent(event_ids).await
        }
        async fn schedule_outbox_retry(
            &self,
            event_ids: Vec<String>,
            delay_seconds: i64,
            error_message: Option<String>,
            error_code: Option<String>,
        ) -> Result<(), String> {
            self.0
                .schedule_outbox_retry(event_ids, delay_seconds, error_message, error_code)
                .await
        }
        async fn mark_push_completed(&self) -> Result<(), String> {
            self.0.mark_push_completed().await
        }
        async fn has_pending_outbox(&self) -> Result<bool, String> {
            self.0.has_pending_outbox().await
        }
        async fn next_outbox_retry_at(&self) -> Result<Option<String>, String> {
            self.0.next_outbox_retry_at().await
        }
        async fn known_outbox_event_ids(
            &self,
            event_ids: Vec<String>,
        ) -> Result<std::collections::HashSet<String>, String> {
            self.0.known_outbox_event_ids(event_ids).await
        }
    }

    #[async_trait]
    impl ReplayStore for RealCryptoPorts {
        async fn acquire_cycle_lock(&self) -> Result<i64, String> {
            self.0.acquire_cycle_lock().await
        }
        async fn verify_cycle_lock(&self, lock_version: i64) -> Result<bool, String> {
            self.0.verify_cycle_lock(lock_version).await
        }
        async fn get_cursor(&self) -> Result<i64, String> {
            self.0.get_cursor().await
        }
        async fn set_cursor(&self, cursor: i64) -> Result<(), String> {
            self.0.set_cursor(cursor).await
        }
        async fn apply_remote_events_lww_batch(
            &self,
            events: Vec<ReplayEvent>,
        ) -> Result<usize, String> {
            self.0.apply_remote_events_lww_batch(events).await
        }
        async fn apply_remote_event_lww(&self, event: ReplayEvent) -> Result<bool, String> {
            self.0.apply_remote_event_lww(event).await
        }
        async fn mark_pull_completed(&self) -> Result<(), String> {
            self.0.mark_pull_completed().await
        }
        async fn mark_cycle_outcome(
            &self,
            status: String,
            duration_ms: i64,
            next_retry_at: Option<String>,
        ) -> Result<(), String> {
            self.0
                .mark_cycle_outcome(status, duration_ms, next_retry_at)
                .await
        }
        async fn mark_engine_error(&self, message: String) -> Result<(), String> {
            self.0.mark_engine_error(message).await
        }
        async fn prune_sync_outbox(
            &self,
            sent_before: chrono::DateTime<chrono::Utc>,
            dead_before: chrono::DateTime<chrono::Utc>,
        ) -> Result<usize, String> {
            self.0.prune_sync_outbox(sent_before, dead_before).await
        }
        async fn prune_applied_events_up_to_seq(&self, seq: i64) -> Result<(), String> {
            self.0.prune_applied_events_up_to_seq(seq).await
        }
        async fn get_engine_status(&self) -> Result<SyncEngineStatus, String> {
            self.0.get_engine_status().await
        }
        async fn on_pull_complete(
            &self,
            pulled_count: usize,
            summary: DeviceSyncPullSummary,
        ) -> Result<(), String> {
            self.0.on_pull_complete(pulled_count, summary).await
        }
    }

    #[async_trait]
    impl SyncTransport for RealCryptoPorts {
        async fn get_events_cursor(
            &self,
            token: &str,
            device_id: &str,
        ) -> Result<crate::SyncCursorResponse, TransportError> {
            self.0.get_events_cursor(token, device_id).await
        }
        async fn push_events(
            &self,
            token: &str,
            device_id: &str,
            request: SyncPushRequest,
        ) -> Result<crate::SyncPushResponse, TransportError> {
            self.0.push_events(token, device_id, request).await
        }
        async fn pull_events(
            &self,
            token: &str,
            device_id: &str,
            from_cursor: Option<i64>,
            limit: Option<i64>,
        ) -> Result<crate::SyncPullResponse, TransportError> {
            self.0
                .pull_events(token, device_id, from_cursor, limit)
                .await
        }
        async fn get_reconcile_ready_state(
            &self,
            token: &str,
            device_id: &str,
        ) -> Result<crate::ReconcileReadyStateResponse, TransportError> {
            self.0.get_reconcile_ready_state(token, device_id).await
        }
    }

    #[async_trait]
    impl CredentialStore for RealCryptoPorts {
        fn has_cloud_session(&self) -> Result<bool, String> {
            self.0.has_cloud_session()
        }
        fn get_sync_identity(&self) -> Option<SyncIdentity> {
            self.0.get_sync_identity()
        }
        async fn get_access_token(&self) -> Result<String, String> {
            self.0.get_access_token().await
        }
        async fn get_sync_state(&self) -> Result<SyncState, String> {
            self.0.get_sync_state().await
        }
        async fn persist_device_config(&self, identity: &SyncIdentity, trust_state: &str) {
            self.0.persist_device_config(identity, trust_state).await
        }
    }

    fn seal_pull_event_v1(root_key: &str, mut event: crate::SyncEvent) -> crate::SyncEvent {
        event.payload = crate::event_envelope::encrypt_event_payload_v1(
            root_key,
            event.payload_key_version,
            &event.payload,
        )
        .expect("v1 seal");
        event
    }

    fn seal_pull_event_v2(root_key: &str, mut event: crate::SyncEvent) -> crate::SyncEvent {
        let aad = crate::event_envelope::EventEnvelopeAad::from_sync_event(&event);
        event.payload =
            crate::event_envelope::encrypt_event_payload_v2(root_key, &aad, &event.payload)
                .expect("v2 seal");
        event
    }

    #[tokio::test]
    async fn real_crypto_dual_read_applies_mixed_v1_and_wf_ev2_with_cloud_timestamp_normalization()
    {
        let (identity, root_key) = real_crypto_identity();
        let mut inner = TestPorts::new(Some(identity), Ok(SyncState::Ready));
        inner.reconcile_response.action = "PULL_TAIL".to_string();
        inner.reconcile_response.cursor = Some(2);

        let v1_event = seal_pull_event_v1(
            &root_key,
            pull_event(
                "evt-v1",
                "account",
                "account.update.v8",
                "acc-v1",
                1,
                r#"{"id":"acc-v1","name":"Legacy V1"}"#,
            ),
        );

        // Encrypt wf-ev2 using Rust's nanosecond `+00:00` timestamp, then deliver
        // Cloud's normalized UTC millisecond `...sssZ` timestamp on pull.
        let mut v2_producer = pull_event(
            "evt-v2",
            "account",
            "account.update.v8",
            "acc-v2",
            2,
            r#"{"id":"acc-v2","name":"Authenticated V2"}"#,
        );
        v2_producer.client_timestamp = "2026-04-29T12:00:00.123999999+00:00".to_string();
        let mut v2_delivered = seal_pull_event_v2(&root_key, v2_producer);
        v2_delivered.client_timestamp = "2026-04-29T12:00:00.123Z".to_string();

        inner
            .pull_responses
            .lock()
            .await
            .push_back(crate::SyncPullResponse {
                from: 0,
                to: 2,
                next_cursor: 2,
                has_more: false,
                events: vec![v1_event, v2_delivered],
                gc_watermark: Some(0),
                latest_snapshot_seq: None,
                generation: None,
            });

        let ports = RealCryptoPorts(inner);
        let result = run_sync_cycle(&ports, false).await.expect("cycle");
        assert_eq!(result.status, "ok");
        assert_eq!(result.cursor, 2);
        assert_eq!(result.pulled_count, 2);
        assert_eq!(ports.0.set_cursor_calls.lock().await.as_slice(), [2]);

        let applied = ports.0.applied_events.lock().await;
        assert_eq!(applied.len(), 2);
        assert_eq!(applied[0].event_id, "evt-v1");
        assert_eq!(applied[1].event_id, "evt-v2");
        assert_eq!(applied[1].client_timestamp, "2026-04-29T12:00:00.123Z");
        assert_eq!(applied[1].payload["name"], "Authenticated V2");
    }

    #[tokio::test]
    async fn real_crypto_wf_ev2_lww_uses_authenticated_canonical_timestamp() {
        let (identity, root_key) = real_crypto_identity();
        let local_timestamp = "2026-04-29T13:00:00Z";
        let local_event_id = "evt-local";

        let mut producer = pull_event(
            "evt-remote-v2",
            "account",
            "account.update.v8",
            "acc-lww",
            1,
            r#"{"id":"acc-lww","name":"Older Remote Edit"}"#,
        );
        producer.client_timestamp = "2026-04-29T12:00:00.123Z".to_string();
        let sealed = seal_pull_event_v2(&root_key, producer);

        // All four representations denote 12:00:00.123Z (1 hour older than local 13:00:00Z).
        // Without forwarding the canonical authenticated timestamp into ReplayEvent, `+02` and
        // `+0200` fail strict RFC3339 parsing in `should_apply_lww` and win via lexical fallback.
        for delivered_ts in [
            "2026-04-29T12:00:00.123Z",
            "2026-04-29T14:00:00.123+02:00",
            "2026-04-29T14:00:00.123+02",
            "2026-04-29T14:00:00.123+0200",
        ] {
            let mut inner = TestPorts::new(Some(identity.clone()), Ok(SyncState::Ready));
            inner.reconcile_response.action = "PULL_TAIL".to_string();
            inner.reconcile_response.cursor = Some(1);

            let mut delivered = sealed.clone();
            delivered.client_timestamp = delivered_ts.to_string();
            inner
                .pull_responses
                .lock()
                .await
                .push_back(single_event_pull_response(1, delivered));

            let ports = RealCryptoPorts(inner);
            let result = run_sync_cycle(&ports, false).await.expect("cycle");
            assert_eq!(result.status, "ok", "timestamp {delivered_ts}");

            let applied = ports.0.applied_events.lock().await;
            assert_eq!(applied.len(), 1);
            assert_eq!(
                applied[0].client_timestamp, "2026-04-29T12:00:00.123Z",
                "wf-ev2 replay must forward canonical UTC millis for {delivered_ts}"
            );
            assert!(
                !wealthfolio_core::sync::should_apply_lww(
                    local_timestamp,
                    local_event_id,
                    &applied[0].client_timestamp,
                    &applied[0].event_id,
                ),
                "older authenticated remote edit must not beat newer local edit for {delivered_ts}"
            );
        }
    }

    #[tokio::test]
    async fn real_crypto_wf_ev2_invalid_timestamp_error_does_not_echo_untrusted_input() {
        let (identity, root_key) = real_crypto_identity();
        let mut inner = TestPorts::new(Some(identity.clone()), Ok(SyncState::Ready));
        inner.reconcile_response.action = "PULL_TAIL".to_string();
        inner.reconcile_response.cursor = Some(1);

        let mut event = seal_pull_event_v2(
            &root_key,
            pull_event(
                "evt-bad-ts",
                "account",
                "account.update.v8",
                "acc-1",
                1,
                r#"{"id":"acc-1","name":"Checking"}"#,
            ),
        );
        event.client_timestamp = "UNTRUSTED_REMOTE_MARKER_98765".to_string();
        inner
            .pull_responses
            .lock()
            .await
            .push_back(single_event_pull_response(1, event));

        let ports = RealCryptoPorts(inner);
        let result = run_sync_cycle(&ports, false).await.expect("cycle");
        assert_eq!(result.status, "replay_error");
        assert_eq!(result.cursor, 0);

        let errors = ports.0.engine_errors.lock().await;
        assert_eq!(errors.len(), 1);
        assert!(
            !errors[0].contains("UNTRUSTED_REMOTE_MARKER_98765"),
            "engine error must not persist arbitrary remote timestamp input: {}",
            errors[0]
        );
        assert!(
            !errors[0].contains("evt-bad-ts"),
            "engine error must not persist non-UUID remote event_id: {}",
            errors[0]
        );

        // Valid UUID event IDs are still included for diagnostics.
        let valid_uuid = "019b606a-e90b-76a3-94ef-f719b67faa90";
        let mut inner_uuid = TestPorts::new(Some(identity), Ok(SyncState::Ready));
        inner_uuid.reconcile_response.action = "PULL_TAIL".to_string();
        inner_uuid.reconcile_response.cursor = Some(1);
        let mut uuid_event = seal_pull_event_v2(
            &root_key,
            pull_event(
                valid_uuid,
                "account",
                "account.update.v8",
                "acc-1",
                1,
                r#"{"id":"acc-1","name":"Checking"}"#,
            ),
        );
        uuid_event.entity_id = "acc-tampered".to_string();
        inner_uuid
            .pull_responses
            .lock()
            .await
            .push_back(single_event_pull_response(1, uuid_event));

        let ports_uuid = RealCryptoPorts(inner_uuid);
        let res = run_sync_cycle(&ports_uuid, false).await.expect("cycle");
        assert_eq!(res.status, "replay_error");
        let uuid_errors = ports_uuid.0.engine_errors.lock().await;
        assert!(uuid_errors[0].contains(valid_uuid), "{}", uuid_errors[0]);
    }

    #[tokio::test]
    async fn real_crypto_unsupported_wf_ev_version_triggers_update_required_without_moving_cursor()
    {
        let (identity, root_key) = real_crypto_identity();
        let mut inner = TestPorts::new(Some(identity), Ok(SyncState::Ready));
        inner.reconcile_response.action = "PULL_TAIL".to_string();
        inner.reconcile_response.cursor = Some(2);

        let page1_valid = seal_pull_event_v2(
            &root_key,
            pull_event(
                "019b606a-e90b-76a3-94ef-f719b67faa91",
                "account",
                "account.update.v8",
                "acc-p1",
                1,
                r#"{"id":"acc-p1","name":"Page 1"}"#,
            ),
        );
        let page2_future_envelope = pull_event(
            "019b606a-e90b-76a3-94ef-f719b67faa92",
            "account",
            "account.update.v8",
            "acc-p2",
            2,
            "wf-ev3:AAAA",
        );

        {
            let mut responses = inner.pull_responses.lock().await;
            responses.push_back(crate::SyncPullResponse {
                from: 0,
                to: 1,
                next_cursor: 1,
                has_more: true,
                events: vec![page1_valid],
                gc_watermark: Some(0),
                latest_snapshot_seq: None,
                generation: None,
            });
            responses.push_back(crate::SyncPullResponse {
                from: 1,
                to: 2,
                next_cursor: 2,
                has_more: false,
                events: vec![page2_future_envelope],
                gc_watermark: Some(0),
                latest_snapshot_seq: None,
                generation: None,
            });
        }

        let ports = RealCryptoPorts(inner);
        let result = run_sync_cycle(&ports, false).await.expect("cycle");
        assert_eq!(result.status, "update_required");
        assert_eq!(result.cursor, 1);
        assert_eq!(result.pulled_count, 1);
        assert_eq!(ports.0.set_cursor_calls.lock().await.as_slice(), [1]);
        assert_eq!(ports.0.pull_complete_counts.lock().await.as_slice(), [1]);

        let retry_at = ports
            .0
            .last_cycle_retry_at
            .lock()
            .await
            .clone()
            .expect("update_required retry_at");
        let wait_ms = millis_until_rfc3339(&retry_at).expect("valid retry_at");
        assert!(
            wait_ms > (UPDATE_REQUIRED_RETRY_SECS as u64 - 60) * 1000,
            "expected ~6h update_required retry, got {}ms",
            wait_ms
        );
    }

    #[tokio::test]
    async fn real_crypto_wf_ev2_authenticates_before_self_event_skip() {
        let (identity, root_key) = real_crypto_identity();
        let mut inner = TestPorts::new(Some(identity), Ok(SyncState::Ready));
        inner.cursor = 10;
        inner.reconcile_response.action = "PULL_TAIL".to_string();
        inner.reconcile_response.cursor = Some(11);

        // Local device knows `evt-known` in its outbox.
        let mut known_sent = outbox_event("evt-known", "acc-known", 1);
        known_sent.sent = true;
        known_sent.status = wealthfolio_core::sync::SyncOutboxStatus::Sent;
        inner.pending_outbox.lock().await.push(known_sent);

        // Peer authored a genuine wf-ev2 event under `device-remote` / `evt-peer`.
        let mut peer_event = seal_pull_event_v2(
            &root_key,
            pull_event(
                "evt-peer",
                "account",
                "account.update.v8",
                "acc-peer",
                11,
                r#"{"id":"acc-peer","name":"Peer Edit"}"#,
            ),
        );
        // Compromised server rewrites device_id + event_id to trick local device into
        // skipping it as a known self-originated event.
        peer_event.device_id = "device-local".to_string();
        peer_event.event_id = "evt-known".to_string();

        inner
            .pull_responses
            .lock()
            .await
            .push_back(single_event_pull_response(11, peer_event));

        let ports = RealCryptoPorts(inner);
        let result = run_sync_cycle(&ports, false).await.expect("cycle");
        assert_eq!(result.status, "replay_error");
        assert_eq!(result.cursor, 10);
        assert!(ports.0.applied_events.lock().await.is_empty());
        assert!(ports.0.set_cursor_calls.lock().await.is_empty());
    }

    #[tokio::test]
    async fn real_crypto_stripped_wf_ev2_prefix_cannot_bypass_via_self_event_skip() {
        let (identity, root_key) = real_crypto_identity();
        let mut inner = TestPorts::new(Some(identity), Ok(SyncState::Ready));
        inner.cursor = 10;
        inner.reconcile_response.action = "PULL_TAIL".to_string();
        inner.reconcile_response.cursor = Some(11);

        let mut known_sent = outbox_event("evt-known", "acc-known", 1);
        known_sent.sent = true;
        known_sent.status = wealthfolio_core::sync::SyncOutboxStatus::Sent;
        inner.pending_outbox.lock().await.push(known_sent);

        let mut peer_event = seal_pull_event_v2(
            &root_key,
            pull_event(
                "evt-peer",
                "account",
                "account.update.v8",
                "acc-peer",
                11,
                r#"{"id":"acc-peer","name":"Peer Edit"}"#,
            ),
        );
        // Attacker strips `wf-ev2:` AND spoofs `(device_id, event_id)` to a known self event.
        peer_event.payload = peer_event
            .payload
            .strip_prefix(crate::event_envelope::EVENT_ENVELOPE_V2_PREFIX)
            .expect("v2 prefix")
            .to_string();
        peer_event.device_id = "device-local".to_string();
        peer_event.event_id = "evt-known".to_string();

        inner
            .pull_responses
            .lock()
            .await
            .push_back(single_event_pull_response(11, peer_event));

        let ports = RealCryptoPorts(inner);
        let result = run_sync_cycle(&ports, false).await.expect("cycle");
        assert_eq!(result.status, "replay_error");
        assert_eq!(result.cursor, 10);
        assert!(ports.0.set_cursor_calls.lock().await.is_empty());
    }

    #[tokio::test]
    async fn real_crypto_wf_ev2_authenticates_before_unknown_entity_and_snapshot_skips() {
        let (identity, root_key) = real_crypto_identity();

        // 1. Valid wf-ev2 unknown-entity event authenticates and skips cleanly.
        let mut inner_valid = TestPorts::new(Some(identity.clone()), Ok(SyncState::Ready));
        inner_valid.reconcile_response.action = "PULL_TAIL".to_string();
        inner_valid.reconcile_response.cursor = Some(1);
        let valid_unknown = seal_pull_event_v2(
            &root_key,
            pull_event(
                "evt-future",
                "future_entity",
                "future_entity.create.v8",
                "future-1",
                1,
                "not-json-future-format",
            ),
        );
        inner_valid
            .pull_responses
            .lock()
            .await
            .push_back(single_event_pull_response(1, valid_unknown));

        let ports_valid = RealCryptoPorts(inner_valid);
        let res = run_sync_cycle(&ports_valid, false).await.expect("cycle");
        assert_eq!(res.status, "ok");
        assert_eq!(res.cursor, 1);
        assert_eq!(res.pulled_count, 0);

        // 2. Tampered wf-ev2 event relabeled as unknown entity MUST fail (no silent skip).
        let mut inner_spoof_unknown = TestPorts::new(Some(identity.clone()), Ok(SyncState::Ready));
        inner_spoof_unknown.reconcile_response.action = "PULL_TAIL".to_string();
        inner_spoof_unknown.reconcile_response.cursor = Some(2);
        let mut spoofed_unknown = seal_pull_event_v2(
            &root_key,
            pull_event(
                "evt-real",
                "account",
                "account.update.v8",
                "acc-1",
                2,
                r#"{"id":"acc-1","name":"Checking"}"#,
            ),
        );
        spoofed_unknown.entity = "future_entity".to_string();
        inner_spoof_unknown
            .pull_responses
            .lock()
            .await
            .push_back(single_event_pull_response(2, spoofed_unknown));

        let ports_spoof_unknown = RealCryptoPorts(inner_spoof_unknown);
        let res = run_sync_cycle(&ports_spoof_unknown, false)
            .await
            .expect("cycle");
        assert_eq!(res.status, "replay_error");
        assert_eq!(res.cursor, 0);
        assert!(ports_spoof_unknown
            .0
            .set_cursor_calls
            .lock()
            .await
            .is_empty());

        // 3. Tampered wf-ev2 event relabeled as snapshot control event MUST fail.
        let mut inner_spoof_snap = TestPorts::new(Some(identity), Ok(SyncState::Ready));
        inner_spoof_snap.reconcile_response.action = "PULL_TAIL".to_string();
        inner_spoof_snap.reconcile_response.cursor = Some(3);
        let mut spoofed_snap = seal_pull_event_v2(
            &root_key,
            pull_event(
                "evt-real-2",
                "account",
                "account.update.v8",
                "acc-2",
                3,
                r#"{"id":"acc-2","name":"Savings"}"#,
            ),
        );
        spoofed_snap.entity = "snapshot".to_string();
        spoofed_snap.event_type = "snapshot.created.v1".to_string();
        inner_spoof_snap
            .pull_responses
            .lock()
            .await
            .push_back(single_event_pull_response(3, spoofed_snap));

        let ports_spoof_snap = RealCryptoPorts(inner_spoof_snap);
        let res = run_sync_cycle(&ports_spoof_snap, false)
            .await
            .expect("cycle");
        assert_eq!(res.status, "replay_error");
        assert_eq!(res.cursor, 0);
        assert!(ports_spoof_snap.0.set_cursor_calls.lock().await.is_empty());
    }

    #[tokio::test]
    async fn real_crypto_valid_self_wf_ev2_skips_known_and_replays_missing_outbox() {
        let (identity, root_key) = real_crypto_identity();
        let mut inner = TestPorts::new(Some(identity), Ok(SyncState::Ready));
        inner.cursor = 50;
        inner.reconcile_response.action = "PULL_TAIL".to_string();
        inner.reconcile_response.cursor = Some(52);

        let mut known_sent = outbox_event("evt-self-v2-known", "acc-known", 1);
        known_sent.sent = true;
        known_sent.status = wealthfolio_core::sync::SyncOutboxStatus::Sent;
        inner.pending_outbox.lock().await.push(known_sent);

        let mut self_known = pull_event(
            "evt-self-v2-known",
            "account",
            "account.update.v8",
            "acc-known",
            51,
            r#"{"id":"acc-known","name":"Already local"}"#,
        );
        self_known.device_id = "device-local".to_string();
        let self_known = seal_pull_event_v2(&root_key, self_known);

        let mut self_lost = pull_event(
            "evt-self-v2-lost",
            "account",
            "account.update.v8",
            "acc-lost",
            52,
            r#"{"id":"acc-lost","name":"Recovered after restore"}"#,
        );
        self_lost.device_id = "device-local".to_string();
        let self_lost = seal_pull_event_v2(&root_key, self_lost);

        inner
            .pull_responses
            .lock()
            .await
            .push_back(crate::SyncPullResponse {
                from: 50,
                to: 52,
                next_cursor: 52,
                has_more: false,
                events: vec![self_known, self_lost],
                gc_watermark: Some(0),
                latest_snapshot_seq: Some(50),
                generation: None,
            });

        let ports = RealCryptoPorts(inner);
        let result = run_sync_cycle(&ports, false).await.expect("cycle");
        assert_eq!(result.status, "ok");
        assert_eq!(result.cursor, 52);
        assert_eq!(result.pulled_count, 1);

        let applied = ports.0.applied_events.lock().await;
        assert_eq!(applied.len(), 1);
        assert_eq!(applied[0].event_id, "evt-self-v2-lost");
    }

    #[tokio::test]
    async fn real_crypto_tampered_wf_ev2_aborts_entire_page_without_advancing_cursor() {
        let (identity, root_key) = real_crypto_identity();
        let mut inner = TestPorts::new(Some(identity), Ok(SyncState::Ready));
        inner.cursor = 20;
        inner.reconcile_response.action = "PULL_TAIL".to_string();
        inner.reconcile_response.cursor = Some(22);

        let valid = seal_pull_event_v2(
            &root_key,
            pull_event(
                "evt-ok",
                "account",
                "account.update.v8",
                "acc-ok",
                21,
                r#"{"id":"acc-ok","name":"Valid"}"#,
            ),
        );
        let mut tampered = seal_pull_event_v2(
            &root_key,
            pull_event(
                "evt-bad",
                "account",
                "account.update.v8",
                "acc-bad",
                22,
                r#"{"id":"acc-bad","name":"Tampered"}"#,
            ),
        );
        // Server tampers with client_timestamp to manipulate LWW ordering.
        tampered.client_timestamp = "2099-01-01T00:00:00.000Z".to_string();

        inner
            .pull_responses
            .lock()
            .await
            .push_back(crate::SyncPullResponse {
                from: 20,
                to: 22,
                next_cursor: 22,
                has_more: false,
                events: vec![valid, tampered],
                gc_watermark: Some(0),
                latest_snapshot_seq: None,
                generation: None,
            });

        let ports = RealCryptoPorts(inner);
        let result = run_sync_cycle(&ports, false).await.expect("cycle");
        assert_eq!(result.status, "replay_error");
        assert_eq!(result.cursor, 20);
        assert!(ports.0.applied_events.lock().await.is_empty());
        assert!(ports.0.set_cursor_calls.lock().await.is_empty());
    }

    #[tokio::test]
    async fn real_crypto_push_writes_wf_ev2_and_roundtrips_through_cloud_normalization() {
        let (sender_identity, root_key) = real_crypto_identity();
        let sender_inner = TestPorts::new(Some(sender_identity), Ok(SyncState::Ready));
        let mut event = outbox_event("019b606a-e90b-76a3-94ef-f719b67faa90", "acc-push-1", 1);
        // Match real SQLite outbox format (`Utc::now().to_rfc3339()` nanoseconds + `+00:00`).
        event.client_timestamp = "2026-04-29T12:00:00.123999999+00:00".to_string();
        event.payload = r#"{"id":"acc-push-1","name":"Checking"}"#.to_string();
        sender_inner.pending_outbox.lock().await.push(event);

        let sender = RealCryptoPorts(sender_inner);
        let push_result = run_sync_cycle(&sender, false).await.expect("push cycle");
        assert_eq!(push_result.status, "ok");

        let pushed = sender.0.pushed_events.lock().await.clone();
        assert_eq!(pushed.len(), 1);
        let wire_pushed = &pushed[0];
        assert!(
            wire_pushed
                .payload
                .starts_with(crate::event_envelope::EVENT_ENVELOPE_V2_PREFIX),
            "push must emit wf-ev2 authenticated payloads"
        );
        // Empty-AAD legacy decryption must fail even if the prefix is stripped.
        let dek = crate::crypto::derive_dek(&root_key, 1).expect("dek");
        let stripped = wire_pushed
            .payload
            .strip_prefix(crate::event_envelope::EVENT_ENVELOPE_V2_PREFIX)
            .expect("wf-ev2 prefix");
        assert!(crate::crypto::decrypt(&dek, stripped).is_err());

        // Simulate Cloud normalizing `client_timestamp` via JS `Date.toISOString()`
        // and delivering the pushed event to a peer device on the same root key.
        let cloud_delivered = crate::SyncEvent {
            event_id: wire_pushed.event_id.clone(),
            device_id: wire_pushed.device_id.clone(),
            event_type: wire_pushed.event_type.clone(),
            entity: serde_json::to_string(&wire_pushed.entity)
                .expect("serialize entity")
                .trim_matches('"')
                .to_string(),
            entity_id: wire_pushed.entity_id.clone(),
            client_timestamp: "2026-04-29T12:00:00.123Z".to_string(),
            payload: wire_pushed.payload.clone(),
            payload_key_version: wire_pushed.payload_key_version,
            seq: 1,
            user_id: "user-1".to_string(),
            team_id: "team-1".to_string(),
            server_timestamp: "2026-04-29T12:00:01.000Z".to_string(),
        };

        let peer_identity = SyncIdentity {
            device_id: Some("019b606a-e90b-76a3-94ef-f719b67faa99".to_string()),
            root_key: Some(root_key.clone()),
            key_version: Some(1),
        };
        let mut peer_inner = TestPorts::new(Some(peer_identity.clone()), Ok(SyncState::Ready));
        peer_inner.reconcile_response.action = "PULL_TAIL".to_string();
        peer_inner.reconcile_response.cursor = Some(1);
        peer_inner
            .pull_responses
            .lock()
            .await
            .push_back(single_event_pull_response(1, cloud_delivered.clone()));

        let peer = RealCryptoPorts(peer_inner);
        let pull_result = run_sync_cycle(&peer, false).await.expect("pull cycle");
        assert_eq!(pull_result.status, "ok");
        assert_eq!(pull_result.cursor, 1);
        assert_eq!(pull_result.pulled_count, 1);
        let applied = peer.0.applied_events.lock().await;
        assert_eq!(applied.len(), 1);
        assert_eq!(applied[0].event_id, wire_pushed.event_id);
        assert_eq!(applied[0].client_timestamp, "2026-04-29T12:00:00.123Z");
        assert_eq!(applied[0].payload["name"], "Checking");

        // Tampering with metadata on the pushed event must fail authentication on the peer.
        let mut tampered = cloud_delivered;
        tampered.entity_id = "acc-hijacked".to_string();
        let mut tampered_inner = TestPorts::new(Some(peer_identity), Ok(SyncState::Ready));
        tampered_inner.reconcile_response.action = "PULL_TAIL".to_string();
        tampered_inner.reconcile_response.cursor = Some(1);
        tampered_inner
            .pull_responses
            .lock()
            .await
            .push_back(single_event_pull_response(1, tampered));

        let tampered_peer = RealCryptoPorts(tampered_inner);
        let tampered_result = run_sync_cycle(&tampered_peer, false)
            .await
            .expect("tampered cycle");
        assert_eq!(tampered_result.status, "replay_error");
        assert_eq!(tampered_result.cursor, 0);
    }

    #[test]
    fn sync_entity_name_matches_serde_wire_name_for_aad_parity() {
        // Direct-R2 push serializes `SyncEntity` via serde while AAD uses `sync_entity_name`.
        // Verify they match identically so pushed segments and pulled manifests always verify.
        let entities = [
            SyncEntity::Account,
            SyncEntity::Asset,
            SyncEntity::Quote,
            SyncEntity::AssetTaxonomyAssignment,
            SyncEntity::Activity,
            SyncEntity::BrokerActivityUserPatch,
            SyncEntity::ActivityImportProfile,
            SyncEntity::ImportTemplate,
            SyncEntity::Goal,
            SyncEntity::GoalPlan,
            SyncEntity::GoalsAllocation,
            SyncEntity::AiThread,
            SyncEntity::AiMessage,
            SyncEntity::AiThreadTag,
            SyncEntity::ContributionLimit,
            SyncEntity::ContributionLimitV2,
            SyncEntity::Platform,
            SyncEntity::Snapshot,
            SyncEntity::CustomProvider,
            SyncEntity::CustomTaxonomy,
            SyncEntity::ImportRun,
            SyncEntity::Portfolio,
            SyncEntity::PortfolioAccount,
            SyncEntity::AllocationTarget,
            SyncEntity::AllocationTargetWeight,
            SyncEntity::AllocationTargetConstraint,
            SyncEntity::SpendingSetting,
            SyncEntity::AppPreference,
            SyncEntity::ActivityTaxonomyAssignment,
            SyncEntity::SpendingActivitySplit,
            SyncEntity::SpendingActivityEvent,
            SyncEntity::SpendingCategorizationRule,
            SyncEntity::SpendingPresetRuleDeletion,
            SyncEntity::SpendingEvent,
            SyncEntity::SpendingEventType,
            SyncEntity::SpendingPayee,
            SyncEntity::SpendingActivityPayee,
            SyncEntity::SpendingPayeeMerge,
            SyncEntity::SpendingSubscription,
            SyncEntity::BudgetGroup,
            SyncEntity::BudgetGroupAssignment,
            SyncEntity::BudgetTarget,
            SyncEntity::BudgetRolloverSetting,
            SyncEntity::AddonStorage,
            SyncEntity::AssetLogo,
            SyncEntity::EntityImage,
        ];
        for entity in entities {
            let wire_name = sync_entity_name(&entity);
            let serde_name = serde_json::to_string(&entity).expect("serialize entity");
            assert_eq!(serde_name.trim_matches('"'), wire_name);
            assert_eq!(sync_entity_from_remote(wire_name), Some(entity));
        }
    }

    #[tokio::test]
    async fn real_crypto_page_two_tamper_preserves_page_one_cursor_and_notifies_pull_complete() {
        let (identity, root_key) = real_crypto_identity();
        let mut inner = TestPorts::new(Some(identity), Ok(SyncState::Ready));
        inner.reconcile_response.action = "PULL_TAIL".to_string();
        inner.reconcile_response.cursor = Some(2);

        let page1_valid = seal_pull_event_v2(
            &root_key,
            pull_event(
                "evt-p1",
                "account",
                "account.update.v8",
                "acc-p1",
                1,
                r#"{"id":"acc-p1","name":"Page 1"}"#,
            ),
        );
        let mut page2_tampered = seal_pull_event_v2(
            &root_key,
            pull_event(
                "evt-p2",
                "account",
                "account.update.v8",
                "acc-p2",
                2,
                r#"{"id":"acc-p2","name":"Page 2"}"#,
            ),
        );
        page2_tampered.entity_id = "acc-hijacked".to_string();

        {
            let mut responses = inner.pull_responses.lock().await;
            responses.push_back(crate::SyncPullResponse {
                from: 0,
                to: 1,
                next_cursor: 1,
                has_more: true,
                events: vec![page1_valid],
                gc_watermark: Some(0),
                latest_snapshot_seq: None,
                generation: None,
            });
            responses.push_back(crate::SyncPullResponse {
                from: 1,
                to: 2,
                next_cursor: 2,
                has_more: false,
                events: vec![page2_tampered],
                gc_watermark: Some(0),
                latest_snapshot_seq: None,
                generation: None,
            });
        }

        let ports = RealCryptoPorts(inner);
        let result = run_sync_cycle(&ports, false).await.expect("cycle");
        assert_eq!(result.status, "replay_error");
        assert_eq!(result.cursor, 1);
        assert_eq!(result.pulled_count, 1);
        assert_eq!(ports.0.set_cursor_calls.lock().await.as_slice(), [1]);
        assert_eq!(ports.0.pull_complete_counts.lock().await.as_slice(), [1]);
    }

    #[tokio::test]
    async fn generation_mismatch_on_push_preserves_trust_and_outbox_for_reconcile() {
        let identity = SyncIdentity {
            device_id: Some("019cb093-06a8-7534-8677-546317b17957".to_string()),
            root_key: Some("root-key".to_string()),
            key_version: Some(1),
        };
        let mut ports = TestPorts::new(Some(identity), Ok(SyncState::Ready));
        ports.pending_outbox.lock().await.push(outbox_event(
            "evt-gen-1",
            "019cb093-06a8-7534-8677-546317b17957",
            1,
        ));
        ports.push_error = Some(TransportError {
            message: "Portfolio generation mismatch".to_string(),
            retry_class: ApiRetryClass::Retryable,
            error_code: Some(crate::error::SYNC_GENERATION_MISMATCH.to_string()),
            details: None,
        });

        let result = run_sync_cycle(&ports, false).await.expect("cycle");
        assert_eq!(result.status, "generation_mismatch");
        assert_eq!(result.dead_letter_count, 0);
        assert!(ports.dead_outbox_batches.lock().await.is_empty());
        assert_eq!(ports.pending_outbox.lock().await.len(), 1);
        assert!(ports
            .persisted_trust_states
            .lock()
            .await
            .iter()
            .all(|state| state != "untrusted"));
    }

    #[tokio::test]
    async fn peer_portfolio_reset_generation_mismatch_blocks_stale_outbox_push() {
        let identity = SyncIdentity {
            device_id: Some("019cb093-06a8-7534-8677-546317b17957".to_string()),
            root_key: Some("root-key".to_string()),
            key_version: Some(1),
        };
        let mut ports = TestPorts::new(Some(identity), Ok(SyncState::Ready));
        ports.cursor = 500;
        ports.reconcile_response = crate::ReconcileReadyStateResponse {
            action: "NOOP".to_string(),
            cursor: Some(500),
            latest_snapshot: None,
            generation: Some(1),
            user_id: None,
            team_id: None,
        };

        // Cycle 1: healthy stream at generation 1 persists local portfolio_generation = Some(1).
        let cycle1 = run_sync_cycle(&ports, false).await.expect("cycle 1");
        assert_eq!(cycle1.status, "ok");
        assert_eq!(*ports.portfolio_generation.lock().await, Some(1));

        // Peer device resets portfolio stream -> generation 2 with cursor 0 and no snapshot yet.
        // Local device still has a pending outbox row from generation 1.
        ports.pending_outbox.lock().await.push(outbox_event(
            "evt-stale-gen1",
            "019cb093-06a8-7534-8677-546317b17957",
            1,
        ));
        ports.reconcile_response = crate::ReconcileReadyStateResponse {
            action: "NOOP".to_string(),
            cursor: Some(0),
            latest_snapshot: None,
            generation: Some(2),
            user_id: None,
            team_id: None,
        };
        let cycle2 = run_sync_cycle(&ports, false).await.expect("cycle 2");
        assert_eq!(cycle2.status, "wait_snapshot");
        assert!(!cycle2.needs_bootstrap);
        assert!(ports.push_batches.lock().await.is_empty());
        assert_eq!(*ports.portfolio_generation.lock().await, Some(1));
        assert_eq!(
            ports.reconcile_generations.lock().await.as_slice(),
            [None, Some(1)]
        );

        // Once the resetting peer publishes a fresh generation-2 snapshot, this peer enters
        // stale_cursor (needs_bootstrap = true) without revoking trust or pushing gen-1 edits.
        ports.reconcile_response.latest_snapshot = Some(crate::SyncLatestSnapshotRef {
            snapshot_id: "snap-gen-2".to_string(),
            schema_version: 8,
            oplog_seq: 0,
        });
        let cycle3 = run_sync_cycle(&ports, false).await.expect("cycle 3");
        assert_eq!(cycle3.status, "stale_cursor");
        assert!(cycle3.needs_bootstrap);
        assert_eq!(cycle3.bootstrap_snapshot_id.as_deref(), Some("snap-gen-2"));
        assert!(ports.push_batches.lock().await.is_empty());
        assert!(ports
            .persisted_trust_states
            .lock()
            .await
            .iter()
            .all(|state| state != "untrusted"));
    }

    #[tokio::test]
    async fn mid_pull_generation_change_aborts_after_applying_previous_page() {
        let identity = SyncIdentity {
            device_id: Some("019cb093-06a8-7534-8677-546317b17957".to_string()),
            root_key: Some("root-key".to_string()),
            key_version: Some(1),
        };
        let mut ports = TestPorts::new(Some(identity), Ok(SyncState::Ready));
        ports.reconcile_response = crate::ReconcileReadyStateResponse {
            action: "PULL_TAIL".to_string(),
            cursor: Some(2),
            latest_snapshot: None,
            generation: Some(1),
            user_id: None,
            team_id: None,
        };
        {
            let mut responses = ports.pull_responses.lock().await;
            responses.push_back(crate::SyncPullResponse {
                from: 0,
                to: 1,
                next_cursor: 1,
                has_more: true,
                events: vec![pull_event(
                    "evt-page1",
                    "account",
                    "account.update.v8",
                    "acc-1",
                    1,
                    r#"{"id":"acc-1"}"#,
                )],
                gc_watermark: Some(0),
                latest_snapshot_seq: None,
                generation: Some(1),
            });
            responses.push_back(crate::SyncPullResponse {
                from: 1,
                to: 2,
                next_cursor: 2,
                has_more: false,
                events: vec![pull_event(
                    "evt-page2-gen2",
                    "account",
                    "account.update.v8",
                    "acc-2",
                    2,
                    r#"{"id":"acc-2"}"#,
                )],
                gc_watermark: Some(0),
                latest_snapshot_seq: None,
                generation: Some(2),
            });
        }

        let result = run_sync_cycle(&ports, false).await.expect("cycle");
        assert_eq!(result.status, "generation_mismatch");
        assert_eq!(result.pulled_count, 1);
        assert_eq!(result.cursor, 1);
        assert_eq!(ports.set_cursor_calls.lock().await.as_slice(), [1]);
        assert_eq!(ports.pull_complete_counts.lock().await.as_slice(), [1]);
    }

    #[tokio::test]
    async fn device_signature_error_backs_off_without_revoking_or_dead_lettering() {
        let identity = SyncIdentity {
            device_id: Some("019cb093-06a8-7534-8677-546317b17957".to_string()),
            root_key: Some("root-key".to_string()),
            key_version: Some(1),
        };
        for (error_code, expected_status) in [
            (crate::error::DEVICE_SIGNATURE_EXPIRED, "clock_skew"),
            (
                crate::error::DEVICE_SIGNATURE_INVALID,
                "device_signature_error",
            ),
            (
                crate::error::DEVICE_SIGNATURE_REQUIRED,
                "device_signature_error",
            ),
        ] {
            let mut ports = TestPorts::new(Some(identity.clone()), Ok(SyncState::Ready));
            ports.pending_outbox.lock().await.push(outbox_event(
                "evt-sig-1",
                "019cb093-06a8-7534-8677-546317b17957",
                1,
            ));
            ports.push_error = Some(TransportError {
                message: format!("API error (401): {error_code}: Signature rejected"),
                retry_class: ApiRetryClass::ReauthRequired,
                error_code: Some(error_code.to_string()),
                details: None,
            });

            let result = run_sync_cycle(&ports, false).await.expect("cycle");
            assert_eq!(result.status, expected_status);
            assert_eq!(result.dead_letter_count, 0);
            assert!(ports.dead_outbox_batches.lock().await.is_empty());
            assert_eq!(ports.pending_outbox.lock().await.len(), 1);
            assert!(ports
                .persisted_trust_states
                .lock()
                .await
                .iter()
                .all(|state| state != "untrusted"));
        }
    }

    #[tokio::test]
    async fn post_bootstrap_cycle_fences_peer_reset_when_local_generation_unset() {
        let identity = SyncIdentity {
            device_id: Some("019cb093-06a8-7534-8677-546317b17957".to_string()),
            root_key: Some("root-key".to_string()),
            key_version: Some(1),
        };
        let mut ports = TestPorts::new(Some(identity), Ok(SyncState::Ready));
        // Snapshot replace just completed at cursor 50 and cleared local portfolio_generation = None,
        // then a peer reset the portfolio stream to generation 2 (cursor 10) before post_bootstrap ran.
        ports.cursor = 50;
        ports.pending_outbox.lock().await.push(outbox_event(
            "evt-post-boot-stale",
            "019cb093-06a8-7534-8677-546317b17957",
            1,
        ));
        ports.reconcile_response = crate::ReconcileReadyStateResponse {
            action: "BOOTSTRAP_SNAPSHOT".to_string(),
            cursor: Some(10),
            latest_snapshot: Some(crate::SyncLatestSnapshotRef {
                snapshot_id: "snap-gen-2".to_string(),
                schema_version: 8,
                oplog_seq: 10,
            }),
            generation: Some(2),
            user_id: None,
            team_id: None,
        };

        let result = run_sync_cycle(&ports, true)
            .await
            .expect("post_bootstrap cycle");
        assert_eq!(result.status, "stale_cursor");
        assert!(result.needs_bootstrap);
        assert_eq!(result.bootstrap_snapshot_id.as_deref(), Some("snap-gen-2"));
        assert!(ports.push_batches.lock().await.is_empty());
        assert_eq!(*ports.portfolio_generation.lock().await, None);
    }

    #[tokio::test]
    async fn post_bootstrap_cycle_fences_restored_generation_even_when_reset_stream_cursor_caught_up(
    ) {
        let identity = SyncIdentity {
            device_id: Some("019cb093-06a8-7534-8677-546317b17957".to_string()),
            root_key: Some("root-key".to_string()),
            key_version: Some(1),
        };
        let mut ports = TestPorts::new(Some(identity), Ok(SyncState::Ready));
        // Snapshot restore persisted cursor 42 and generation 1 atomically, while
        // Cloud reset to generation 2 and already advanced past cursor 42 (cursor 100).
        ports.cursor = 42;
        *ports.portfolio_generation.lock().await = Some(1);
        ports.reconcile_response = crate::ReconcileReadyStateResponse {
            action: "PULL_TAIL".to_string(),
            cursor: Some(100),
            latest_snapshot: Some(crate::SyncLatestSnapshotRef {
                snapshot_id: "snap-gen-2".to_string(),
                schema_version: 8,
                oplog_seq: 100,
            }),
            generation: Some(2),
            user_id: None,
            team_id: None,
        };

        let result = run_sync_cycle(&ports, true)
            .await
            .expect("post_bootstrap cycle");
        assert_eq!(result.status, "stale_cursor");
        assert!(result.needs_bootstrap);
        assert_eq!(result.bootstrap_snapshot_id.as_deref(), Some("snap-gen-2"));
        assert_eq!(result.pulled_count, 0);
        assert_eq!(result.pushed_count, 0);
        assert_eq!(*ports.portfolio_generation.lock().await, Some(1));
        assert_eq!(
            ports.reconcile_generations.lock().await.as_slice(),
            [Some(1)]
        );
    }

    #[tokio::test]
    async fn compute_cycle_delay_honors_backoff_for_signature_and_wait_snapshot_with_pending_outbox(
    ) {
        let identity = SyncIdentity {
            device_id: Some("019cb093-06a8-7534-8677-546317b17957".to_string()),
            root_key: Some("root-key".to_string()),
            key_version: Some(1),
        };
        for (status, retry_secs, min_expected_ms) in [
            ("clock_skew", 300_i64, 250_000_u64),
            ("device_signature_error", 300_i64, 250_000_u64),
            ("wait_snapshot", 30_i64, 20_000_u64),
            ("stale_cursor", 60_i64, 45_000_u64),
        ] {
            let ports = TestPorts::new(Some(identity.clone()), Ok(SyncState::Ready));
            ports.pending_outbox.lock().await.push(outbox_event(
                "evt-pending-backoff",
                "019cb093-06a8-7534-8677-546317b17957",
                1,
            ));
            ports.cycle_outcomes.lock().await.push(status.to_string());
            *ports.last_cycle_retry_at.lock().await =
                Some((Utc::now() + chrono::Duration::seconds(retry_secs)).to_rfc3339());

            let delay_ms = compute_cycle_delay_ms(&ports, 0).await;
            assert!(
                delay_ms >= min_expected_ms,
                "status={status} expected delay >= {min_expected_ms}ms, got {delay_ms}ms"
            );
        }
    }

    #[tokio::test]
    async fn compute_cycle_delay_extends_idle_poll_when_realtime_connected() {
        let identity = SyncIdentity {
            device_id: Some("019cb093-06a8-7534-8677-546317b17957".to_string()),
            root_key: Some("root-key".to_string()),
            key_version: Some(1),
        };
        let ports = TestPorts::new(Some(identity), Ok(SyncState::Ready));

        let disconnected_ms = compute_cycle_delay_ms_with_realtime(&ports, 0, false).await;
        let connected_ms = compute_cycle_delay_ms_with_realtime(&ports, 0, true).await;

        assert_eq!(disconnected_ms, DEVICE_SYNC_PERIODIC_INTERVAL_SECS * 1000);
        assert_eq!(connected_ms, DEVICE_SYNC_REALTIME_SAFETY_POLL_SECS * 1000);
        assert!(connected_ms > disconnected_ms);
    }

    #[tokio::test]
    async fn remote_wakes_respect_update_required_and_backoff_holds_while_local_wakes_interrupt() {
        let identity = SyncIdentity {
            device_id: Some("019cb093-06a8-7534-8677-546317b17957".to_string()),
            root_key: Some("root-key".to_string()),
            key_version: Some(1),
        };
        for blocked_status in [
            "update_required",
            "replay_blocked",
            "key_version_mismatch",
            "not_ready",
            "clock_skew",
            "device_signature_error",
        ] {
            let ports = TestPorts::new(Some(identity.clone()), Ok(SyncState::Ready));
            ports
                .cycle_outcomes
                .lock()
                .await
                .push(blocked_status.to_string());
            assert!(
                !should_allow_remote_wakes(&ports, 0).await,
                "{blocked_status} must suppress remote pokes"
            );
        }
        for allowed_status in ["ok", "wait_snapshot", "generation_mismatch"] {
            let ports = TestPorts::new(Some(identity.clone()), Ok(SyncState::Ready));
            ports
                .cycle_outcomes
                .lock()
                .await
                .push(allowed_status.to_string());
            assert!(
                should_allow_remote_wakes(&ports, 0).await,
                "{allowed_status} should allow remote pokes"
            );
        }

        // Verify wait_for_next_cycle ignores remote wakes when disallowed, but local wakes interrupt.
        let runtime = Arc::new(DeviceSyncRuntimeState::new());
        let rt_wait = Arc::clone(&runtime);
        let handle =
            tokio::spawn(async move { wait_for_next_cycle(&rt_wait, 10_000, 10_000, false).await });
        tokio::time::sleep(Duration::from_millis(20)).await;
        runtime.notify_remote_sync_work_available();
        tokio::time::sleep(Duration::from_millis(40)).await;
        assert!(
            !handle.is_finished(),
            "remote poke must not interrupt update_required/backoff hold"
        );
        runtime.notify_sync_work_available();
        let woke = tokio::time::timeout(Duration::from_secs(1), handle)
            .await
            .expect("local edit wake must interrupt hold")
            .unwrap();
        assert_eq!(woke, Some(WakeKind::Local));
    }

    #[tokio::test]
    async fn realtime_disconnect_tightens_connected_sleep_to_fallback_without_immediate_wake() {
        let runtime = Arc::new(DeviceSyncRuntimeState::new());
        runtime.set_realtime_connected(true);

        let started = std::time::Instant::now();
        let rt_wait = Arc::clone(&runtime);
        let handle = tokio::spawn(async move {
            // Simulate 10s connected sleep with 120ms disconnected fallback.
            wait_for_next_cycle(&rt_wait, 10_000, 120, true).await
        });

        tokio::time::sleep(Duration::from_millis(30)).await;
        runtime.set_realtime_connected(false);

        let woke = tokio::time::timeout(Duration::from_secs(1), handle)
            .await
            .expect("disconnect must shorten connected sleep to fallback deadline")
            .unwrap();
        assert_eq!(
            woke, None,
            "disconnect must tighten sleep, not trigger a wake"
        );
        assert!(
            started.elapsed() >= Duration::from_millis(100),
            "must wait until fallback deadline instead of firing immediately"
        );
    }

    #[tokio::test]
    async fn push_skips_self_pull_when_committed_range_is_contiguous_after_local_cursor() {
        let device_id = "019cb093-06a8-7534-8677-546317b17957".to_string();
        let identity = SyncIdentity {
            device_id: Some(device_id.clone()),
            root_key: Some("root-key".to_string()),
            key_version: Some(1),
        };
        let mut ports = TestPorts::new(Some(identity), Ok(SyncState::Ready));
        ports.cursor = 100;
        *ports.portfolio_generation.lock().await = Some(1);
        ports.reconcile_response.action = "NOOP".to_string();
        ports.reconcile_response.cursor = Some(100);
        ports.reconcile_response.generation = Some(1);
        ports.push_server_cursor = Some(101);
        ports.push_committed_range = Some((101, 101));
        ports
            .pending_outbox
            .lock()
            .await
            .push(wealthfolio_core::sync::SyncOutboxEvent {
                event_id: "019cb093-06a8-7534-8677-546317b10101".to_string(),
                entity: SyncEntity::ContributionLimit,
                entity_id: "limit-1".to_string(),
                op: SyncOperation::Create,
                client_timestamp: "2026-12-22T00:00:00.000Z".to_string(),
                payload: r#"{"id":"limit-1"}"#.to_string(),
                payload_key_version: 1,
                sent: false,
                status: wealthfolio_core::sync::SyncOutboxStatus::Pending,
                retry_count: 0,
                next_retry_at: None,
                last_error: None,
                last_error_code: None,
                created_at: "2026-12-22T00:00:00.000Z".to_string(),
            });

        let result = run_sync_cycle(&ports, false)
            .await
            .expect("contiguous push should succeed without self-pull");
        assert_eq!(result.status, "ok");
        assert_eq!(result.pushed_count, 1);
        assert_eq!(result.pulled_count, 0);
        assert_eq!(result.cursor, 101);
        assert!(
            ports.pull_cursors.lock().await.is_empty(),
            "must skip self-pull when committed_from == local_cursor + 1"
        );
        assert_eq!(ports.set_cursor_calls.lock().await.as_slice(), &[101]);
        assert_eq!(ports.ack_calls.lock().await.as_slice(), &[(101, Some(1))]);
    }

    #[tokio::test]
    async fn push_does_not_skip_pull_when_peer_committed_between_local_cursor_and_push() {
        let local_device_id = "019cb093-06a8-7534-8677-546317b17957".to_string();
        let peer_device_id = "019cb093-06a8-7534-8677-546317b17999".to_string();
        let local_event_id = "019cb093-06a8-7534-8677-546317b10102".to_string();
        let identity = SyncIdentity {
            device_id: Some(local_device_id.clone()),
            root_key: Some("root-key".to_string()),
            key_version: Some(1),
        };
        let mut ports = TestPorts::new(Some(identity), Ok(SyncState::Ready));
        ports.cursor = 100;
        *ports.portfolio_generation.lock().await = Some(1);
        ports.reconcile_response.action = "NOOP".to_string();
        ports.reconcile_response.cursor = Some(100);
        ports.reconcile_response.generation = Some(1);
        // Peer committed seq 101 concurrently before our push landed at seq 102.
        ports.push_server_cursor = Some(102);
        ports.push_committed_range = Some((102, 102));
        ports
            .pending_outbox
            .lock()
            .await
            .push(wealthfolio_core::sync::SyncOutboxEvent {
                event_id: local_event_id.clone(),
                entity: SyncEntity::ContributionLimit,
                entity_id: "limit-local".to_string(),
                op: SyncOperation::Create,
                client_timestamp: "2026-12-22T00:00:02.000Z".to_string(),
                payload: r#"{"id":"limit-local"}"#.to_string(),
                payload_key_version: 1,
                sent: false,
                status: wealthfolio_core::sync::SyncOutboxStatus::Pending,
                retry_count: 0,
                next_retry_at: None,
                last_error: None,
                last_error_code: None,
                created_at: "2026-12-22T00:00:02.000Z".to_string(),
            });
        ports
            .pull_responses
            .lock()
            .await
            .push_back(crate::SyncPullResponse {
                from: 100,
                to: 102,
                next_cursor: 102,
                has_more: false,
                events: vec![
                    crate::SyncEvent {
                        event_id: "019cb093-06a8-7534-8677-546317b10101".to_string(),
                        device_id: peer_device_id,
                        event_type: "contribution_limit.create.v1".to_string(),
                        entity: "contribution_limit".to_string(),
                        entity_id: "limit-peer".to_string(),
                        client_timestamp: "2026-12-22T00:00:01.000Z".to_string(),
                        payload: r#"{"id":"limit-peer"}"#.to_string(),
                        payload_key_version: 1,
                        seq: 101,
                        user_id: "user-1".to_string(),
                        team_id: "team-1".to_string(),
                        server_timestamp: "2026-12-22T00:00:01.000Z".to_string(),
                    },
                    crate::SyncEvent {
                        event_id: local_event_id,
                        device_id: local_device_id,
                        event_type: "contribution_limit.create.v1".to_string(),
                        entity: "contribution_limit".to_string(),
                        entity_id: "limit-local".to_string(),
                        client_timestamp: "2026-12-22T00:00:02.000Z".to_string(),
                        payload: r#"{"id":"limit-local"}"#.to_string(),
                        payload_key_version: 1,
                        seq: 102,
                        user_id: "user-1".to_string(),
                        team_id: "team-1".to_string(),
                        server_timestamp: "2026-12-22T00:00:02.000Z".to_string(),
                    },
                ],
                gc_watermark: Some(0),
                latest_snapshot_seq: None,
                generation: Some(1),
            });

        let result = run_sync_cycle(&ports, false)
            .await
            .expect("concurrent push+pull should succeed");
        assert_eq!(result.status, "ok");
        assert_eq!(result.pushed_count, 1);
        assert_eq!(result.pulled_count, 1);
        assert_eq!(result.cursor, 102);
        assert_eq!(ports.pull_cursors.lock().await.as_slice(), &[Some(100)]);
        assert_eq!(ports.pull_inline_hints.lock().await.as_slice(), &[true]);
        let applied = ports.applied_events.lock().await;
        assert_eq!(applied.len(), 1);
        assert_eq!(applied[0].entity_id, "limit-peer");
    }

    #[tokio::test]
    async fn pull_notifies_ui_once_before_ack_even_when_ack_sees_generation_mismatch() {
        let local_device_id = "019cb093-06a8-7534-8677-546317b17957".to_string();
        let peer_device_id = "019cb093-06a8-7534-8677-546317b17999".to_string();
        let identity = SyncIdentity {
            device_id: Some(local_device_id),
            root_key: Some("root-key".to_string()),
            key_version: Some(1),
        };
        let mut ports = TestPorts::new(Some(identity), Ok(SyncState::Ready));
        ports.cursor = 10;
        *ports.portfolio_generation.lock().await = Some(1);
        ports.reconcile_response.action = "PULL_TAIL".to_string();
        ports.reconcile_response.cursor = Some(20);
        ports.reconcile_response.generation = Some(1);
        ports.ack_error = Some(TransportError {
            message: "generation mismatch".to_string(),
            retry_class: ApiRetryClass::Retryable,
            error_code: Some(crate::error::SYNC_GENERATION_MISMATCH.to_string()),
            details: None,
        });
        ports
            .pull_responses
            .lock()
            .await
            .push_back(crate::SyncPullResponse {
                from: 10,
                to: 20,
                next_cursor: 20,
                has_more: false,
                events: vec![crate::SyncEvent {
                    event_id: "019cb093-06a8-7534-8677-546317b10020".to_string(),
                    device_id: peer_device_id,
                    event_type: "contribution_limit.create.v1".to_string(),
                    entity: "contribution_limit".to_string(),
                    entity_id: "limit-20".to_string(),
                    client_timestamp: "2026-12-22T00:00:01.000Z".to_string(),
                    payload: r#"{"id":"limit-20"}"#.to_string(),
                    payload_key_version: 1,
                    seq: 20,
                    user_id: "user-1".to_string(),
                    team_id: "team-1".to_string(),
                    server_timestamp: "2026-12-22T00:00:01.000Z".to_string(),
                }],
                gc_watermark: Some(0),
                latest_snapshot_seq: None,
                generation: Some(1),
            });

        let result = run_sync_cycle(&ports, false)
            .await
            .expect("ack generation mismatch returns generation_mismatch status");
        assert_eq!(result.status, "generation_mismatch");
        // Gap is 20 - 10 = 10 (> INLINE_EVENT_PULL_MAX_GAP), so direct-R2 pull is selected.
        assert_eq!(ports.pull_inline_hints.lock().await.as_slice(), &[false]);
        // UI notification must fire BEFORE ack_events and must not duplicate on ack failure.
        assert_eq!(ports.pull_complete_counts.lock().await.as_slice(), &[1]);
        assert_eq!(
            ports.call_order.lock().await.as_slice(),
            &["on_pull_complete".to_string(), "ack_events".to_string()]
        );
    }

    #[tokio::test]
    async fn remote_poke_rechecks_hold_state_so_restore_or_external_cycle_reenables_live_wakes() {
        let runtime = Arc::new(DeviceSyncRuntimeState::new());
        let ports = Arc::new(TestPorts::new(None, Ok(SyncState::Ready)));
        // Enter sleep while held on `stale_cursor` (or `update_required`).
        ports
            .cycle_outcomes
            .lock()
            .await
            .push("stale_cursor".to_string());

        let rt_wait = Arc::clone(&runtime);
        let ports_wait = Arc::clone(&ports);
        let handle = tokio::spawn(async move {
            wait_for_next_cycle_with_check(&rt_wait, 10_000, 10_000, || {
                should_allow_remote_wakes(ports_wait.as_ref(), 0)
            })
            .await
        });

        tokio::time::sleep(Duration::from_millis(20)).await;
        // First poke while still held must be ignored without waking.
        runtime.notify_remote_sync_work_available();
        tokio::time::sleep(Duration::from_millis(40)).await;
        assert!(
            !handle.is_finished(),
            "remote poke must remain suppressed while stale_cursor hold is still active"
        );

        // Simulate a restore or external cycle clearing the hold back to "ok".
        ports.cycle_outcomes.lock().await.push("ok".to_string());
        runtime.notify_remote_sync_work_available();

        let woke = tokio::time::timeout(Duration::from_secs(1), handle)
            .await
            .expect("remote poke must wake immediately once hold clears")
            .unwrap();
        assert_eq!(woke, Some(WakeKind::Remote));
    }

    #[tokio::test]
    async fn run_cycle_returns_disabled_without_network_when_portfolio_sync_consent_is_off() {
        let ports = TestPorts::new(
            Some(SyncIdentity {
                device_id: Some("dev-1".to_string()),
                root_key: Some(crate::crypto::generate_root_key()),
                key_version: Some(1),
            }),
            Ok(SyncState::Ready),
        );
        ports.portfolio_sync_enabled.store(false, Ordering::SeqCst);

        let result = run_sync_cycle(&ports, false)
            .await
            .expect("disabled cycle returns Ok");
        assert_eq!(result.status, "disabled");
        assert_eq!(result.pushed_count, 0);
        assert_eq!(result.pulled_count, 0);
        assert!(ports.reconcile_generations.lock().await.is_empty());
        assert!(ports.pushed_events.lock().await.is_empty());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn manual_cycle_aborts_without_pushing_when_disabled_mid_token_acquisition_and_drain_waits(
    ) {
        let token_mutex = Arc::new(Mutex::new(()));
        let waiting = Arc::new(tokio::sync::Notify::new());
        let mut ports = TestPorts::new(Some(ready_identity()), Ok(SyncState::Ready));
        ports.token_lookup_gate = Some((token_mutex.clone(), waiting.clone()));
        let ports = Arc::new(ports);
        let runtime = Arc::new(DeviceSyncRuntimeState::new());

        // Pause the manual sync cycle inside async token acquisition.
        let gate_guard = token_mutex.lock().await;
        let rt_cycle = Arc::clone(&runtime);
        let ports_cycle = Arc::clone(&ports);
        let cycle_handle =
            tokio::spawn(async move { rt_cycle.run_cycle(&*ports_cycle, false).await });

        tokio::time::timeout(Duration::from_secs(2), waiting.notified())
            .await
            .expect("manual cycle reached token lookup");

        // User disables Device Sync and edits local data while the cycle is paused.
        ports.portfolio_sync_enabled.store(false, Ordering::SeqCst);
        ports
            .pending_outbox
            .lock()
            .await
            .push(wealthfolio_core::sync::SyncOutboxEvent {
                event_id: "019cb093-06a8-7534-8677-546317b19999".to_string(),
                entity: SyncEntity::Goal,
                entity_id: "goal-after-opt-out".to_string(),
                op: SyncOperation::Create,
                payload: r#"{"id":"goal-after-opt-out"}"#.to_string(),
                payload_key_version: 1,
                client_timestamp: "2026-12-24T00:00:00.000Z".to_string(),
                sent: false,
                retry_count: 0,
                next_retry_at: None,
                status: wealthfolio_core::sync::SyncOutboxStatus::Pending,
                last_error: None,
                last_error_code: None,
                created_at: "2026-12-24T00:00:00.000Z".to_string(),
            });

        // Opt-out teardown must wait for the in-flight manual cycle to drain.
        let rt_drain = Arc::clone(&runtime);
        let drain_handle = tokio::spawn(async move {
            rt_drain.stop_replication_and_drain().await;
        });
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(
            !drain_handle.is_finished(),
            "stop_replication_and_drain must wait while manual cycle holds cycle_mutex"
        );

        // Release token acquisition; cycle must observe opt-out before pushing.
        drop(gate_guard);
        let result = tokio::time::timeout(Duration::from_secs(2), cycle_handle)
            .await
            .expect("cycle finishes")
            .unwrap()
            .expect("cycle returns Ok");
        tokio::time::timeout(Duration::from_secs(2), drain_handle)
            .await
            .expect("drain finishes once cycle exits")
            .unwrap();

        assert_eq!(result.status, "disabled");
        assert_eq!(result.pushed_count, 0);
        assert!(
            ports.pushed_events.lock().await.is_empty(),
            "post-opt-out edit must never be pushed by an in-flight manual cycle"
        );
    }

    #[tokio::test]
    async fn opt_out_during_outbox_collection_aborts_before_push() {
        let ports = TestPorts::new(Some(ready_identity()), Ok(SyncState::Ready));
        ports.pending_outbox.lock().await.push(outbox_event(
            "019cb093-06a8-7534-8677-546317b19991",
            "acct-1",
            1,
        ));
        ports.disable_on_outbox_read.store(true, Ordering::SeqCst);

        let result = run_sync_cycle(&ports, false)
            .await
            .expect("opt-out before push returns disabled");
        assert_eq!(result.status, "disabled");
        assert_eq!(result.pushed_count, 0);
        assert!(
            ports.pushed_events.lock().await.is_empty(),
            "batch collected concurrently with opt-out must not be uploaded"
        );
    }

    #[tokio::test]
    async fn opt_out_during_pull_stops_before_applying_or_fetching_next_page() {
        let peer_device_id = "019cb093-06a8-7534-8677-546317b17999".to_string();
        let mut ports = TestPorts::new(Some(ready_identity()), Ok(SyncState::Ready));
        ports.cursor = 0;
        ports.reconcile_response.action = "PULL_TAIL".to_string();
        ports.reconcile_response.cursor = Some(2);
        ports.disable_on_pull.store(true, Ordering::SeqCst);
        let mut pages = ports.pull_responses.lock().await;
        pages.push_back(crate::SyncPullResponse {
            from: 0,
            to: 1,
            next_cursor: 1,
            has_more: true,
            events: vec![crate::SyncEvent {
                event_id: "019cb093-06a8-7534-8677-546317b10101".to_string(),
                device_id: peer_device_id.clone(),
                event_type: "goal.create.v1".to_string(),
                entity: "goal".to_string(),
                entity_id: "goal-page-1".to_string(),
                client_timestamp: "2026-12-24T00:00:01.000Z".to_string(),
                payload: r#"{"id":"goal-page-1"}"#.to_string(),
                payload_key_version: 1,
                seq: 1,
                user_id: "user-1".to_string(),
                team_id: "team-1".to_string(),
                server_timestamp: "2026-12-24T00:00:01.000Z".to_string(),
            }],
            gc_watermark: Some(0),
            latest_snapshot_seq: None,
            generation: Some(1),
        });
        pages.push_back(crate::SyncPullResponse {
            from: 1,
            to: 2,
            next_cursor: 2,
            has_more: false,
            events: vec![crate::SyncEvent {
                event_id: "019cb093-06a8-7534-8677-546317b10102".to_string(),
                device_id: peer_device_id,
                event_type: "goal.create.v1".to_string(),
                entity: "goal".to_string(),
                entity_id: "goal-page-2".to_string(),
                client_timestamp: "2026-12-24T00:00:02.000Z".to_string(),
                payload: r#"{"id":"goal-page-2"}"#.to_string(),
                payload_key_version: 1,
                seq: 2,
                user_id: "user-1".to_string(),
                team_id: "team-1".to_string(),
                server_timestamp: "2026-12-24T00:00:02.000Z".to_string(),
            }],
            gc_watermark: Some(0),
            latest_snapshot_seq: None,
            generation: Some(1),
        });
        drop(pages);

        let result = run_sync_cycle(&ports, false)
            .await
            .expect("opt-out during pull returns disabled");
        assert_eq!(result.status, "disabled");
        assert_eq!(result.pulled_count, 0);
        assert!(
            ports.applied_events.lock().await.is_empty(),
            "events downloaded during opt-out must not be applied locally"
        );
        assert_eq!(
            ports.pull_cursors.lock().await.len(),
            1,
            "must not fetch subsequent pull pages after opt-out"
        );
    }
}
