use super::*;
use async_trait::async_trait;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;
use tokio::sync::Semaphore;

use crate::{
    ApiRetryClass, ReconcileReadyStateResponse, SnapshotDownloadHeaders, SnapshotLatestResponse,
    SyncCursorResponse, SyncPullResponse, SyncPushRequest, SyncPushResponse, SyncState,
};

const DEVICE_ID: &str = "device-new";

struct FakeSnapshot {
    meta: SnapshotLatestResponse,
    blob: Vec<u8>,
}

fn fake_snapshot(root_key: &str, id: &str, oplog_seq: i64) -> FakeSnapshot {
    let mut image = b"SQLite format 3\0".to_vec();
    image.extend_from_slice(id.as_bytes());
    let blob = crate::snapshot::encode(&image, root_key, 1).unwrap();
    FakeSnapshot {
        meta: SnapshotLatestResponse {
            snapshot_id: id.to_string(),
            schema_version: wealthfolio_core::sync::SNAPSHOT_SCHEMA_VERSION,
            covers_tables: vec!["accounts".to_string(), "activities".to_string()],
            oplog_seq,
            size_bytes: blob.len() as i64,
            checksum: crate::crypto::sha256_checksum(&blob),
            created_at: chrono::Utc::now().to_rfc3339(),
        },
        blob,
    }
}

struct FakePorts {
    root_key: String,
    device_id: StdMutex<String>,
    reconcile_action: StdMutex<String>,
    reconcile_cursor: StdMutex<Option<i64>>,
    reconcile_generation: StdMutex<Option<i32>>,
    reconcile_latest_snapshot_id: StdMutex<Option<String>>,
    reconcile_args: StdMutex<Vec<(Option<i64>, Option<i32>)>>,
    local_cursor_val: AtomicI64,
    local_generation_val: StdMutex<Option<i32>>,
    reconcile_error: StdMutex<Option<TransportError>>,
    last_cycle_status: StdMutex<Option<String>>,
    sync_state: StdMutex<SyncState>,
    snapshots: StdMutex<Vec<FakeSnapshot>>,
    latest: StdMutex<Option<String>>,
    freshness_gate: Option<String>,
    download_gate: Option<Arc<Semaphore>>,
    backup_gate: Option<Arc<Semaphore>>,
    download_failures: AtomicUsize,
    snapshot_missing: AtomicBool,
    local_rows: AtomicI64,
    local_portfolio_rows_fails: AtomicBool,
    local_revision: StdMutex<Option<String>>,
    is_recovery: AtomicBool,
    remote_empty: AtomicBool,
    empty_check_fails: AtomicBool,
    needs_bootstrap: AtomicBool,
    backup_fails: AtomicBool,
    replace_fails: AtomicBool,
    downloads: StdMutex<Vec<String>>,
    backups: AtomicUsize,
    replacements: StdMutex<Vec<(String, i64)>>,
    restored_generations: StdMutex<Vec<Option<i32>>>,
    restored_tables: StdMutex<Vec<String>>,
    portfolio_refreshes: AtomicUsize,
    resumed: AtomicUsize,
    resumed_after_restore: AtomicUsize,
    key_version: StdMutex<i32>,
    other_trusted_devices: AtomicBool,
    initial_snapshot_upload_fails: AtomicBool,
    initial_snapshot_uploads: StdMutex<Vec<Option<i32>>>,
    initial_snapshot_max_rowid: AtomicI64,
    completed_initial_max_rowids: StdMutex<Vec<i64>>,
    published: StdMutex<Vec<RestoreOperation>>,
    /// Schema version the download headers report instead of the listing's.
    header_schema_version: StdMutex<Option<i32>>,
    scratch: PathBuf,
}

impl FakePorts {
    fn new(local_rows: i64) -> Self {
        let root_key = crate::crypto::generate_root_key();
        let snapshot = fake_snapshot(&root_key, "snap-1", 42);
        let scratch = std::env::temp_dir().join(format!("wf-restore-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&scratch).unwrap();
        Self {
            root_key,
            device_id: StdMutex::new(DEVICE_ID.to_string()),
            reconcile_action: StdMutex::new("BOOTSTRAP_SNAPSHOT".to_string()),
            reconcile_cursor: StdMutex::new(Some(42)),
            reconcile_generation: StdMutex::new(Some(1)),
            reconcile_latest_snapshot_id: StdMutex::new(None),
            reconcile_args: StdMutex::new(Vec::new()),
            local_cursor_val: AtomicI64::new(0),
            local_generation_val: StdMutex::new(None),
            reconcile_error: StdMutex::new(None),
            last_cycle_status: StdMutex::new(None),
            sync_state: StdMutex::new(SyncState::Ready),
            snapshots: StdMutex::new(vec![snapshot]),
            latest: StdMutex::new(Some("snap-1".to_string())),
            freshness_gate: None,
            download_gate: None,
            backup_gate: None,
            download_failures: AtomicUsize::new(0),
            snapshot_missing: AtomicBool::new(false),
            local_rows: AtomicI64::new(local_rows),
            local_portfolio_rows_fails: AtomicBool::new(false),
            local_revision: StdMutex::new(None),
            is_recovery: AtomicBool::new(false),
            remote_empty: AtomicBool::new(false),
            empty_check_fails: AtomicBool::new(false),
            needs_bootstrap: AtomicBool::new(true),
            backup_fails: AtomicBool::new(false),
            replace_fails: AtomicBool::new(false),
            downloads: StdMutex::new(Vec::new()),
            backups: AtomicUsize::new(0),
            replacements: StdMutex::new(Vec::new()),
            restored_generations: StdMutex::new(Vec::new()),
            restored_tables: StdMutex::new(Vec::new()),
            portfolio_refreshes: AtomicUsize::new(0),
            resumed: AtomicUsize::new(0),
            resumed_after_restore: AtomicUsize::new(0),
            key_version: StdMutex::new(1),
            other_trusted_devices: AtomicBool::new(false),
            initial_snapshot_upload_fails: AtomicBool::new(false),
            initial_snapshot_uploads: StdMutex::new(Vec::new()),
            initial_snapshot_max_rowid: AtomicI64::new(0),
            completed_initial_max_rowids: StdMutex::new(Vec::new()),
            published: StdMutex::new(Vec::new()),
            header_schema_version: StdMutex::new(None),
            scratch,
        }
    }

    /// Downloads wait until the test adds permits.
    fn gated(mut self) -> Self {
        self.download_gate = Some(Arc::new(Semaphore::new(0)));
        self
    }

    /// Backups wait until the test adds a permit.
    fn gated_backups(mut self) -> Self {
        self.backup_gate = Some(Arc::new(Semaphore::new(0)));
        self
    }

    fn release_downloads(&self, permits: usize) {
        self.download_gate.as_ref().unwrap().add_permits(permits);
    }

    fn add_snapshot(&self, id: &str, oplog_seq: i64) {
        let snapshot = fake_snapshot(&self.root_key, id, oplog_seq);
        self.snapshots.lock().unwrap().push(snapshot);
        *self.latest.lock().unwrap() = Some(id.to_string());
    }

    fn downloads(&self) -> Vec<String> {
        self.downloads.lock().unwrap().clone()
    }

    fn replacements(&self) -> Vec<(String, i64)> {
        self.replacements.lock().unwrap().clone()
    }

    /// Distinct operations that asked the user to approve replacement.
    fn consent_prompts(&self) -> usize {
        let published = self.published.lock().unwrap();
        let mut ids: Vec<&str> = published
            .iter()
            .filter(|op| op.phase == RestorePhase::AwaitingConsent)
            .map(|op| op.operation_id.as_str())
            .collect();
        ids.sort();
        ids.dedup();
        ids.len()
    }

    fn published_phases(&self) -> Vec<RestorePhase> {
        self.published
            .lock()
            .unwrap()
            .iter()
            .map(|op| op.phase.clone())
            .collect()
    }
}

#[async_trait]
impl SyncTransport for FakePorts {
    async fn get_events_cursor(
        &self,
        _token: &str,
        _device_id: &str,
    ) -> Result<SyncCursorResponse, TransportError> {
        Ok(SyncCursorResponse {
            cursor: 0,
            gc_watermark: None,
            latest_snapshot: None,
        })
    }

    async fn push_events(
        &self,
        _token: &str,
        _device_id: &str,
        _request: SyncPushRequest,
    ) -> Result<SyncPushResponse, TransportError> {
        unreachable!("restore never pushes")
    }

    async fn pull_events(
        &self,
        _token: &str,
        _device_id: &str,
        _from_cursor: Option<i64>,
        _limit: Option<i64>,
    ) -> Result<SyncPullResponse, TransportError> {
        unreachable!("restore never pulls")
    }

    async fn get_reconcile_ready_state(
        &self,
        _token: &str,
        _device_id: &str,
    ) -> Result<ReconcileReadyStateResponse, TransportError> {
        if let Some(error) = self.reconcile_error.lock().unwrap().clone() {
            return Err(error);
        }
        let latest_id = self
            .reconcile_latest_snapshot_id
            .lock()
            .unwrap()
            .clone()
            .or_else(|| self.latest.lock().unwrap().clone());
        let latest_snapshot = latest_id.and_then(|id| {
            self.snapshots
                .lock()
                .unwrap()
                .iter()
                .find(|s| s.meta.snapshot_id == id)
                .map(|s| crate::SyncLatestSnapshotRef {
                    snapshot_id: s.meta.snapshot_id.clone(),
                    schema_version: s.meta.schema_version,
                    oplog_seq: s.meta.oplog_seq,
                })
        });
        Ok(ReconcileReadyStateResponse {
            action: self.reconcile_action.lock().unwrap().clone(),
            cursor: *self.reconcile_cursor.lock().unwrap(),
            latest_snapshot,
            generation: *self.reconcile_generation.lock().unwrap(),
            user_id: None,
            team_id: None,
        })
    }

    async fn get_reconcile_ready_state_with_generation(
        &self,
        token: &str,
        device_id: &str,
        since: Option<i64>,
        generation: Option<i32>,
    ) -> Result<ReconcileReadyStateResponse, TransportError> {
        self.reconcile_args
            .lock()
            .unwrap()
            .push((since, generation));
        self.get_reconcile_ready_state(token, device_id).await
    }
}

#[async_trait]
impl CredentialStore for FakePorts {
    fn has_cloud_session(&self) -> Result<bool, String> {
        Ok(true)
    }

    fn get_sync_identity(&self) -> Option<SyncIdentity> {
        Some(SyncIdentity {
            device_id: Some(self.device_id.lock().unwrap().clone()),
            root_key: Some(self.root_key.clone()),
            key_version: Some(*self.key_version.lock().unwrap()),
        })
    }

    async fn get_access_token(&self) -> Result<String, String> {
        Ok("token".to_string())
    }

    async fn get_sync_state(&self) -> Result<SyncState, String> {
        Ok(self.sync_state.lock().unwrap().clone())
    }

    async fn persist_device_config(&self, _identity: &SyncIdentity, _trust_state: &str) {}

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

#[async_trait]
impl RestorePorts for FakePorts {
    async fn get_latest_snapshot(
        &self,
        _token: &str,
        _device_id: &str,
    ) -> Result<Option<SnapshotLatestResponse>, TransportError> {
        let latest = self.latest.lock().unwrap().clone();
        Ok(latest.and_then(|id| {
            self.snapshots
                .lock()
                .unwrap()
                .iter()
                .find(|snapshot| snapshot.meta.snapshot_id == id)
                .map(|snapshot| snapshot.meta.clone())
        }))
    }

    async fn download_snapshot(
        &self,
        _token: &str,
        _device_id: &str,
        snapshot_id: &str,
    ) -> Result<Option<(SnapshotDownloadHeaders, Vec<u8>)>, TransportError> {
        if let Some(gate) = &self.download_gate {
            gate.acquire().await.unwrap().forget();
        }
        self.downloads.lock().unwrap().push(snapshot_id.to_string());
        if self
            .download_failures
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
            .is_ok()
        {
            return Err(TransportError {
                message: "connection reset".to_string(),
                retry_class: ApiRetryClass::Retryable,
                error_code: None,
                details: None,
            });
        }
        if self.snapshot_missing.load(Ordering::SeqCst) {
            return Ok(None);
        }
        let snapshots = self.snapshots.lock().unwrap();
        let snapshot = snapshots
            .iter()
            .find(|snapshot| snapshot.meta.snapshot_id == snapshot_id)
            .expect("known snapshot");
        Ok(Some((
            SnapshotDownloadHeaders {
                schema_version: self
                    .header_schema_version
                    .lock()
                    .unwrap()
                    .unwrap_or(snapshot.meta.schema_version),
                covers_tables: snapshot.meta.covers_tables.clone(),
                checksum: snapshot.meta.checksum.clone(),
            },
            snapshot.blob.clone(),
        )))
    }

    fn local_cursor(&self) -> Result<i64, String> {
        Ok(self.local_cursor_val.load(Ordering::SeqCst))
    }

    fn local_portfolio_generation(&self) -> Result<Option<i32>, String> {
        Ok(*self.local_generation_val.lock().unwrap())
    }

    fn needs_bootstrap(&self, _device_id: &str) -> Result<bool, String> {
        Ok(self.needs_bootstrap.load(Ordering::SeqCst))
    }

    fn last_cycle_status(&self) -> Result<Option<String>, String> {
        Ok(self.last_cycle_status.lock().unwrap().clone())
    }

    fn freshness_gate(&self, _device_id: &str) -> Option<String> {
        self.freshness_gate.clone()
    }

    async fn clear_freshness_gate(&self, _device_id: &str) {}

    async fn snapshot_is_empty(&self, _: Vec<u8>) -> Result<bool, String> {
        if self.empty_check_fails.load(Ordering::SeqCst) {
            return Err("scratch directory unavailable".to_string());
        }
        Ok(self.remote_empty.load(Ordering::SeqCst))
    }

    fn local_rows(&self) -> Result<i64, String> {
        Ok(self.local_rows.load(Ordering::SeqCst))
    }

    fn local_portfolio_rows(&self) -> Result<i64, String> {
        if self.local_portfolio_rows_fails.load(Ordering::SeqCst) {
            return Err("database unreadable".to_string());
        }
        self.local_rows()
    }

    async fn local_restore_guard(&self) -> Result<(i64, String), String> {
        let rows = self.local_rows.load(Ordering::SeqCst);
        let rev = self
            .local_revision
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| format!("rows:{rows}"));
        Ok((rows, rev))
    }

    fn is_recovery_restore(&self, _device_id: &str) -> Result<bool, String> {
        Ok(self.is_recovery.load(Ordering::SeqCst))
    }

    async fn mark_restore_not_needed(
        &self,
        _device_id: &str,
        _key_version: Option<i32>,
    ) -> Result<(), String> {
        self.needs_bootstrap.store(false, Ordering::SeqCst);
        Ok(())
    }

    async fn other_trusted_devices_exist(
        &self,
        _token: &str,
        _current_device_id: &str,
    ) -> Result<bool, TransportError> {
        Ok(self.other_trusted_devices.load(Ordering::SeqCst))
    }

    async fn upload_initial_snapshot(
        &self,
        expected_generation: Option<i32>,
    ) -> Result<i64, String> {
        self.initial_snapshot_uploads
            .lock()
            .unwrap()
            .push(expected_generation);
        if self.initial_snapshot_upload_fails.load(Ordering::SeqCst) {
            return Err("network dropped during initial snapshot upload".to_string());
        }
        Ok(self.initial_snapshot_max_rowid.load(Ordering::SeqCst))
    }

    async fn mark_initial_snapshot_complete(
        &self,
        _device_id: &str,
        _key_version: Option<i32>,
        portfolio_generation: Option<i32>,
        exported_max_outbox_rowid: i64,
    ) -> Result<(), String> {
        *self.local_generation_val.lock().unwrap() = portfolio_generation;
        self.completed_initial_max_rowids
            .lock()
            .unwrap()
            .push(exported_max_outbox_rowid);
        self.needs_bootstrap.store(false, Ordering::SeqCst);
        Ok(())
    }

    fn scratch_dir(&self) -> Result<PathBuf, String> {
        Ok(self.scratch.clone())
    }

    async fn backup_before_restore(&self) -> Result<(), String> {
        self.backups.fetch_add(1, Ordering::SeqCst);
        if let Some(gate) = &self.backup_gate {
            gate.acquire().await.unwrap().forget();
        }
        if self.backup_fails.load(Ordering::SeqCst) {
            return Err("disk full".to_string());
        }
        Ok(())
    }

    async fn replace_local_data(
        &self,
        snapshot: RestoreFile<'_>,
    ) -> Result<ReplaceLocalOutcome, String> {
        let image = std::fs::read(snapshot.path).map_err(|e| e.to_string())?;
        assert!(image.starts_with(b"SQLite format 3\0"));
        if self.replace_fails.load(Ordering::SeqCst) {
            return Err("foreign key violation".to_string());
        }
        if let Some(expected) = snapshot.expected_local_revision.as_deref() {
            let (_rows, current) = self.local_restore_guard().await?;
            if current != expected {
                return Ok(ReplaceLocalOutcome::LocalDataChanged);
            }
        }
        *self.restored_tables.lock().unwrap() = snapshot.tables.to_vec();
        let id = String::from_utf8_lossy(&image[16..]).to_string();
        self.replacements
            .lock()
            .unwrap()
            .push((id, snapshot.oplog_seq));
        self.restored_generations
            .lock()
            .unwrap()
            .push(snapshot.portfolio_generation);
        *self.local_generation_val.lock().unwrap() = snapshot.portfolio_generation;
        self.needs_bootstrap.store(false, Ordering::SeqCst);
        Ok(ReplaceLocalOutcome::Replaced)
    }

    async fn resume_sync(&self, restored: bool) -> Result<(), String> {
        self.resumed.fetch_add(1, Ordering::SeqCst);
        if restored {
            self.resumed_after_restore.fetch_add(1, Ordering::SeqCst);
        }
        Ok(())
    }

    fn refresh_portfolio(&self) {
        self.portfolio_refreshes.fetch_add(1, Ordering::SeqCst);
    }

    fn publish_restore(&self, operation: &RestoreOperation) {
        self.published.lock().unwrap().push(operation.clone());
    }
}

fn runtime() -> Arc<DeviceSyncRuntimeState> {
    Arc::new(DeviceSyncRuntimeState::new())
}

async fn start(
    runtime: &Arc<DeviceSyncRuntimeState>,
    ports: &Arc<FakePorts>,
    request: StartRestore,
) -> RestoreOperation {
    runtime
        .start_restore(Arc::clone(ports), request)
        .await
        .expect("start restore")
        .expect("restore operation")
}

async fn wait_for(
    runtime: &DeviceSyncRuntimeState,
    matches: impl Fn(&RestoreOperation) -> bool,
) -> RestoreOperation {
    for _ in 0..500 {
        if let Some(op) = runtime.restore_operation().unwrap() {
            if matches(&op) {
                return op;
            }
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!(
        "restore did not reach the expected state: {:?}",
        runtime.restore_operation()
    );
}

async fn wait_for_phase(runtime: &DeviceSyncRuntimeState, phase: RestorePhase) -> RestoreOperation {
    wait_for(runtime, |op| op.phase == phase).await
}

// Regression: a pairing confirmation and a recurring sync check used to own
// restoration independently, so both could download and ask for consent.
#[tokio::test]
async fn overlapping_pairing_and_recurring_checks_share_one_operation() {
    let ports = Arc::new(FakePorts::new(12).gated());
    let runtime = runtime();

    // Pairing replaces a check that has not started replacing; the replaced
    // check never downloads. Later requests join the pairing's operation.
    let recurring = start(&runtime, &ports, StartRestore::Recurring).await;
    let pairing = start(&runtime, &ports, StartRestore::Pairing).await;
    let recurring_again = start(&runtime, &ports, StartRestore::Recurring).await;

    assert_ne!(recurring.operation_id, pairing.operation_id);
    assert_eq!(pairing.operation_id, recurring_again.operation_id);

    ports.release_downloads(1);
    let consent = wait_for_phase(&runtime, RestorePhase::AwaitingConsent).await;
    let during_consent = start(&runtime, &ports, StartRestore::Recurring).await;

    assert_eq!(consent.operation_id, pairing.operation_id);
    assert_eq!(consent.operation_id, during_consent.operation_id);
    assert_eq!(during_consent.phase, RestorePhase::AwaitingConsent);
    assert_eq!(ports.downloads(), vec!["snap-1".to_string()]);
    assert_eq!(ports.consent_prompts(), 1);
    assert!(ports.replacements().is_empty());
}

#[tokio::test]
async fn polling_repeated_approval_and_reopening_do_not_repeat_restoration() {
    let ports = Arc::new(FakePorts::new(3));
    let runtime = runtime();
    let op = start(&runtime, &ports, StartRestore::Pairing).await;
    let op = wait_for(&runtime, |current| {
        current.operation_id == op.operation_id && current.phase == RestorePhase::AwaitingConsent
    })
    .await;

    for _ in 0..5 {
        assert_eq!(
            runtime.restore_operation().unwrap().unwrap().operation_id,
            op.operation_id
        );
    }
    runtime
        .approve_restore(
            Arc::clone(&ports),
            &op.operation_id,
            RestoreApproval::ReplaceLocal { backup: false },
            None,
        )
        .unwrap();
    runtime
        .approve_restore(
            Arc::clone(&ports),
            &op.operation_id,
            RestoreApproval::ReplaceLocal { backup: false },
            None,
        )
        .unwrap();
    let ready = wait_for_phase(&runtime, RestorePhase::Ready).await;
    assert!(ready.replaced);

    let reopened = start(&runtime, &ports, StartRestore::Recurring).await;
    assert_eq!(reopened.operation_id, op.operation_id);
    assert_eq!(ports.downloads().len(), 1);
    assert_eq!(ports.replacements(), vec![("snap-1".to_string(), 42)]);
    assert_eq!(ports.portfolio_refreshes.load(Ordering::SeqCst), 1);
}

// Ready as soon as the data is in place and syncing; the portfolio update is
// the app's usual follow-up, triggered without waiting for it.
#[tokio::test]
async fn empty_profile_skips_consent_and_is_ready_once_replaced() {
    let ports = Arc::new(FakePorts::new(0));
    let runtime = runtime();
    start(&runtime, &ports, StartRestore::Pairing).await;

    let ready = wait_for_phase(&runtime, RestorePhase::Ready).await;
    assert!(ready.replaced);
    assert!(ready.error.is_none());
    assert_eq!(ports.consent_prompts(), 0);
    let phases = ports.published_phases();
    assert_eq!(phases.last(), Some(&RestorePhase::Ready));
    assert!(phases.contains(&RestorePhase::Replacing));
    assert_eq!(ports.resumed_after_restore.load(Ordering::SeqCst), 1);
    assert_eq!(ports.portfolio_refreshes.load(Ordering::SeqCst), 1);
}

/// S3: a snapshot is restored only at the app's own schema version. An older
/// or a newer one is refused before anything local changes, whether the
/// listing or the downloaded headers report the version.
#[tokio::test]
async fn snapshots_at_another_schema_version_are_refused_with_local_data_untouched() {
    let current = wealthfolio_core::sync::SNAPSHOT_SCHEMA_VERSION;
    for (version, code) in [
        (current - 1, RestoreErrorCode::SnapshotSchemaOlder),
        (current + 1, RestoreErrorCode::SnapshotSchemaNewer),
    ] {
        // At selection: nothing is downloaded.
        let ports = Arc::new(FakePorts::new(5));
        ports.snapshots.lock().unwrap()[0].meta.schema_version = version;
        let state = runtime();
        start(&state, &ports, StartRestore::Recurring).await;
        let failed = wait_for_phase(&state, RestorePhase::Failed).await;
        let error = failed.error.expect("schema error");
        assert_eq!(error.code, code, "listed version {version}");
        assert_eq!(error.retry, RestoreRetry::NewAttempt);
        assert!(ports.downloads().is_empty());
        assert!(ports.replacements().is_empty());
        assert_eq!(ports.backups.load(Ordering::SeqCst), 0);
        assert!(!failed.replaced);

        // After download, when the headers disagree with the listing.
        let ports = Arc::new(FakePorts::new(5));
        *ports.header_schema_version.lock().unwrap() = Some(version);
        let state = runtime();
        start(&state, &ports, StartRestore::Recurring).await;
        let failed = wait_for_phase(&state, RestorePhase::Failed).await;
        assert_eq!(failed.error.expect("schema error").code, code);
        assert_eq!(ports.downloads(), ["snap-1"]);
        assert!(ports.replacements().is_empty());
        assert_eq!(ports.consent_prompts(), 0);
        assert!(!failed.replaced);
    }
}

#[tokio::test]
async fn approved_backup_runs_before_the_replacement() {
    let ports = Arc::new(FakePorts::new(5));
    let runtime = runtime();
    let op = start(&runtime, &ports, StartRestore::Recurring).await;
    wait_for_phase(&runtime, RestorePhase::AwaitingConsent).await;

    runtime
        .approve_restore(
            Arc::clone(&ports),
            &op.operation_id,
            RestoreApproval::ReplaceLocal { backup: true },
            None,
        )
        .unwrap();
    wait_for_phase(&runtime, RestorePhase::Ready).await;

    assert_eq!(ports.backups.load(Ordering::SeqCst), 1);
    assert_eq!(ports.replacements().len(), 1);
    let phases = ports.published_phases();
    let backing_up = phases.iter().position(|p| *p == RestorePhase::BackingUp);
    let replacing = phases.iter().position(|p| *p == RestorePhase::Replacing);
    assert!(backing_up < replacing);
}

#[tokio::test]
async fn backup_failure_requires_fresh_consent() {
    let ports = Arc::new(FakePorts::new(5));
    ports.backup_fails.store(true, Ordering::SeqCst);
    let runtime = runtime();
    let op = start(&runtime, &ports, StartRestore::Recurring).await;
    wait_for_phase(&runtime, RestorePhase::AwaitingConsent).await;

    runtime
        .approve_restore(
            Arc::clone(&ports),
            &op.operation_id,
            RestoreApproval::ReplaceLocal { backup: true },
            None,
        )
        .unwrap();
    let failed = wait_for_phase(&runtime, RestorePhase::Failed).await;
    let error = failed.error.expect("backup error");
    assert_eq!(error.code, RestoreErrorCode::BackupFailed);
    assert_eq!(error.retry, RestoreRetry::Consent);
    assert!(!failed.replaced);
    assert!(ports.replacements().is_empty());

    // The earlier approval does not carry over to the next attempt.
    let retried = runtime
        .retry_restore(Arc::clone(&ports), &op.operation_id)
        .await
        .unwrap();
    assert_eq!(retried.phase, RestorePhase::AwaitingConsent);

    ports.backup_fails.store(false, Ordering::SeqCst);
    runtime
        .approve_restore(
            Arc::clone(&ports),
            &op.operation_id,
            RestoreApproval::ReplaceLocal { backup: false },
            None,
        )
        .unwrap();
    wait_for_phase(&runtime, RestorePhase::Ready).await;
    assert_eq!(ports.downloads().len(), 1);
    assert_eq!(ports.replacements().len(), 1);
}

#[tokio::test]
async fn download_failure_retry_uses_the_latest_snapshot() {
    let ports = Arc::new(FakePorts::new(5));
    ports.download_failures.store(1, Ordering::SeqCst);
    let runtime = runtime();
    let op = start(&runtime, &ports, StartRestore::Recurring).await;

    let failed = wait_for_phase(&runtime, RestorePhase::Failed).await;
    let error = failed.error.expect("download error");
    assert_eq!(error.code, RestoreErrorCode::TransferFailed);
    assert_eq!(error.retry, RestoreRetry::Transfer);
    assert_eq!(failed.snapshot.as_ref().unwrap().snapshot_id, "snap-1");

    // Nothing was approved yet, so a retry simply takes the newest upload.
    ports.add_snapshot("snap-2", 50);
    runtime
        .retry_restore(Arc::clone(&ports), &op.operation_id)
        .await
        .unwrap();
    let consent = wait_for_phase(&runtime, RestorePhase::AwaitingConsent).await;
    assert_eq!(consent.operation_id, op.operation_id);
    assert_eq!(consent.snapshot.unwrap().snapshot_id, "snap-2");
    assert_eq!(
        ports.downloads(),
        vec!["snap-1".to_string(), "snap-2".to_string()]
    );
}

// Review finding: a snapshot replaced on the server needed a second "Start
// again"; a retry now selects the latest one directly.
#[tokio::test]
async fn unavailable_snapshot_retry_selects_the_latest_one() {
    let ports = Arc::new(FakePorts::new(5));
    ports.snapshot_missing.store(true, Ordering::SeqCst);
    let runtime = runtime();
    let op = start(&runtime, &ports, StartRestore::Recurring).await;

    let failed = wait_for_phase(&runtime, RestorePhase::Failed).await;
    let error = failed.error.clone().expect("unavailable error");
    assert_eq!(error.code, RestoreErrorCode::SnapshotUnavailable);
    assert_eq!(error.retry, RestoreRetry::Transfer);

    // A recurring check reports the failure instead of retrying on its own.
    let recurring = start(&runtime, &ports, StartRestore::Recurring).await;
    assert_eq!(recurring.operation_id, op.operation_id);
    assert_eq!(recurring.phase, RestorePhase::Failed);

    ports.snapshot_missing.store(false, Ordering::SeqCst);
    ports.add_snapshot("snap-2", 50);
    runtime
        .retry_restore(Arc::clone(&ports), &op.operation_id)
        .await
        .unwrap();
    let consent = wait_for_phase(&runtime, RestorePhase::AwaitingConsent).await;
    assert_eq!(consent.operation_id, op.operation_id);
    assert_eq!(consent.snapshot.unwrap().snapshot_id, "snap-2");
}

#[tokio::test]
async fn restore_failure_rolls_back_and_requires_fresh_consent() {
    let ports = Arc::new(FakePorts::new(5));
    ports.replace_fails.store(true, Ordering::SeqCst);
    let runtime = runtime();
    let op = start(&runtime, &ports, StartRestore::Recurring).await;
    wait_for_phase(&runtime, RestorePhase::AwaitingConsent).await;
    runtime
        .approve_restore(
            Arc::clone(&ports),
            &op.operation_id,
            RestoreApproval::ReplaceLocal { backup: false },
            None,
        )
        .unwrap();

    let failed = wait_for_phase(&runtime, RestorePhase::Failed).await;
    let error = failed.error.expect("restore error");
    assert_eq!(error.code, RestoreErrorCode::RestoreFailed);
    assert_eq!(error.retry, RestoreRetry::Consent);
    assert!(!failed.replaced);

    ports.replace_fails.store(false, Ordering::SeqCst);
    let retried = runtime
        .retry_restore(Arc::clone(&ports), &op.operation_id)
        .await
        .unwrap();
    assert_eq!(retried.phase, RestorePhase::AwaitingConsent);
}

#[tokio::test]
async fn cancellation_stops_before_replacement_and_needs_a_new_attempt() {
    let ports = Arc::new(FakePorts::new(5).gated());
    let runtime = runtime();
    let op = start(&runtime, &ports, StartRestore::Recurring).await;

    let cancelled = runtime.cancel_restore(&*ports, &op.operation_id).unwrap();
    assert_eq!(cancelled.phase, RestorePhase::Cancelled);
    ports.release_downloads(1);
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert_eq!(
        runtime.restore_operation().unwrap().unwrap().phase,
        RestorePhase::Cancelled
    );

    // Recurring checks report the cancelled operation instead of prompting again.
    let recurring = start(&runtime, &ports, StartRestore::Recurring).await;
    assert_eq!(recurring.operation_id, op.operation_id);
    assert_eq!(recurring.phase, RestorePhase::Cancelled);

    let next = start(&runtime, &ports, StartRestore::NewAttempt).await;
    assert_ne!(next.operation_id, op.operation_id);
    ports.release_downloads(1);
    wait_for_phase(&runtime, RestorePhase::AwaitingConsent).await;
    assert!(ports.replacements().is_empty());
}

#[tokio::test]
async fn cancelling_consent_ends_the_attempt() {
    let ports = Arc::new(FakePorts::new(5));
    let runtime = runtime();
    let op = start(&runtime, &ports, StartRestore::Recurring).await;
    wait_for_phase(&runtime, RestorePhase::AwaitingConsent).await;

    let cancelled = runtime.cancel_restore(&*ports, &op.operation_id).unwrap();
    assert_eq!(cancelled.phase, RestorePhase::Cancelled);
    assert!(runtime
        .approve_restore(
            Arc::clone(&ports),
            &op.operation_id,
            RestoreApproval::ReplaceLocal { backup: false },
            None,
        )
        .is_err());
}

#[tokio::test]
async fn every_change_is_published_with_increasing_revisions() {
    let ports = Arc::new(FakePorts::new(5));
    let runtime = runtime();
    let op = start(&runtime, &ports, StartRestore::Recurring).await;
    wait_for_phase(&runtime, RestorePhase::AwaitingConsent).await;
    runtime.cancel_restore(&*ports, &op.operation_id).unwrap();

    let published = ports.published.lock().unwrap().clone();
    assert!(published
        .windows(2)
        .all(|pair| pair[0].revision < pair[1].revision));
    assert_eq!(
        published.last().map(|op| op.phase.clone()),
        Some(RestorePhase::Cancelled)
    );
}

#[tokio::test]
async fn committed_restore_is_not_repeated_after_restart() {
    let ports = Arc::new(FakePorts::new(5));
    ports.needs_bootstrap.store(false, Ordering::SeqCst);
    let restarted = runtime();

    let result = restarted
        .start_restore(Arc::clone(&ports), StartRestore::Recurring)
        .await
        .unwrap();
    assert!(result.is_none());
    assert!(ports.downloads().is_empty());
}

#[tokio::test]
async fn unfinished_replacement_after_restart_asks_for_consent_again() {
    let ports = Arc::new(FakePorts::new(5));
    let restarted = runtime();
    start(&restarted, &ports, StartRestore::Recurring).await;
    let consent = wait_for_phase(&restarted, RestorePhase::AwaitingConsent).await;
    assert!(!consent.replaced);
}

#[tokio::test]
async fn sequence_zero_snapshot_is_restored() {
    let ports = Arc::new(FakePorts::new(0));
    ports.add_snapshot("snap-zero", 0);
    let runtime = runtime();
    start(&runtime, &ports, StartRestore::Pairing).await;

    wait_for_phase(&runtime, RestorePhase::Ready).await;
    assert_eq!(ports.replacements(), vec![("snap-zero".to_string(), 0)]);
}

#[tokio::test]
async fn shutdown_cancels_transfer_and_forgets_the_operation() {
    let ports = Arc::new(FakePorts::new(5).gated());
    let runtime = runtime();
    start(&runtime, &ports, StartRestore::Recurring).await;

    runtime.clear_restore().await;
    ports.release_downloads(1);
    tokio::time::sleep(Duration::from_millis(30)).await;

    assert!(runtime.restore_operation().unwrap().is_none());
    assert!(ports.downloads().is_empty());
    assert_eq!(Arc::strong_count(&ports), 1);
}

#[tokio::test]
async fn devices_that_are_not_ready_fail_before_downloading() {
    let ports = Arc::new(FakePorts::new(5));
    *ports.sync_state.lock().unwrap() = SyncState::Registered;
    let runtime = runtime();
    start(&runtime, &ports, StartRestore::Pairing).await;

    let failed = wait_for_phase(&runtime, RestorePhase::Failed).await;
    assert_eq!(failed.error.unwrap().code, RestoreErrorCode::DeviceNotReady);
    assert!(ports.downloads().is_empty());
}

#[tokio::test(start_paused = true)]
async fn waits_for_the_source_upload_before_transferring() {
    let ports = Arc::new(FakePorts::new(0));
    *ports.latest.lock().unwrap() = None;
    let runtime = runtime();
    start(&runtime, &ports, StartRestore::Pairing).await;

    wait_for_phase(&runtime, RestorePhase::WaitingForSnapshot).await;
    ports.add_snapshot("snap-late", 7);
    let ready = wait_for_phase(&runtime, RestorePhase::Ready).await;
    assert_eq!(ready.snapshot.unwrap().snapshot_id, "snap-late");
}

#[tokio::test]
async fn pairing_without_a_required_snapshot_resumes_sync_without_replacing() {
    let ports = Arc::new(FakePorts::new(5));
    ports.needs_bootstrap.store(false, Ordering::SeqCst);
    *ports.reconcile_action.lock().unwrap() = "NOOP".to_string();
    let runtime = runtime();
    start(&runtime, &ports, StartRestore::Pairing).await;

    let ready = wait_for_phase(&runtime, RestorePhase::Ready).await;
    assert!(!ready.replaced);
    assert!(ports.downloads().is_empty());
    assert_eq!(ports.consent_prompts(), 0);
    assert_eq!(ports.resumed.load(Ordering::SeqCst), 1);
    // Nothing was restored, so no post-bootstrap cycle bypasses the engine's guard.
    assert_eq!(ports.resumed_after_restore.load(Ordering::SeqCst), 0);
    assert_eq!(ports.portfolio_refreshes.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn identity_change_before_approval_requires_a_new_attempt() {
    let ports = Arc::new(FakePorts::new(5));
    let runtime = runtime();
    let op = start(&runtime, &ports, StartRestore::Recurring).await;
    wait_for_phase(&runtime, RestorePhase::AwaitingConsent).await;

    *ports.device_id.lock().unwrap() = "device-rebound".to_string();
    runtime
        .approve_restore(
            Arc::clone(&ports),
            &op.operation_id,
            RestoreApproval::ReplaceLocal { backup: false },
            None,
        )
        .unwrap();

    let failed = wait_for_phase(&runtime, RestorePhase::Failed).await;
    let error = failed.error.unwrap();
    assert_eq!(error.code, RestoreErrorCode::DeviceNotReady);
    assert_eq!(error.retry, RestoreRetry::NewAttempt);
    assert!(ports.replacements().is_empty());
}

// Once approved, the backup and the replacement run to the end.
#[tokio::test]
async fn cancelling_after_approval_changes_nothing() {
    let ports = Arc::new(FakePorts::new(5).gated_backups());
    let runtime = runtime();
    let op = start(&runtime, &ports, StartRestore::Recurring).await;
    wait_for_phase(&runtime, RestorePhase::AwaitingConsent).await;

    runtime
        .approve_restore(
            Arc::clone(&ports),
            &op.operation_id,
            RestoreApproval::ReplaceLocal { backup: true },
            None,
        )
        .unwrap();
    let unchanged = runtime.cancel_restore(&*ports, &op.operation_id).unwrap();
    assert_eq!(unchanged.phase, RestorePhase::BackingUp);
    ports.backup_gate.as_ref().unwrap().add_permits(1);

    wait_for_phase(&runtime, RestorePhase::Ready).await;
    assert_eq!(ports.replacements().len(), 1);
}

// Consent was skipped for an empty profile, but data was added while the
// snapshot downloaded (e.g. an import); it must not be replaced unasked.
#[tokio::test]
async fn data_added_before_replacement_requires_consent() {
    let ports = Arc::new(FakePorts::new(0));
    let runtime = runtime();
    let cycle = runtime.cycle_mutex.lock().await;
    let op = start(&runtime, &ports, StartRestore::Pairing).await;
    wait_for_phase(&runtime, RestorePhase::Replacing).await;

    ports.local_rows.store(7, Ordering::SeqCst);
    drop(cycle);

    let consent = wait_for_phase(&runtime, RestorePhase::AwaitingConsent).await;
    assert_eq!(consent.operation_id, op.operation_id);
    assert!(ports.replacements().is_empty());
    assert_eq!(ports.backups.load(Ordering::SeqCst), 0);

    runtime
        .approve_restore(
            Arc::clone(&ports),
            &op.operation_id,
            RestoreApproval::ReplaceLocal { backup: false },
            None,
        )
        .unwrap();
    wait_for_phase(&runtime, RestorePhase::Ready).await;
    assert_eq!(ports.replacements().len(), 1);
}

#[tokio::test]
async fn clearing_for_a_new_identity_still_allows_later_setup() {
    let ports = Arc::new(FakePorts::new(5));
    let runtime = runtime();
    let first = start(&runtime, &ports, StartRestore::Recurring).await;
    wait_for_phase(&runtime, RestorePhase::AwaitingConsent).await;

    runtime.clear_restore().await;
    assert!(runtime.restore_operation().unwrap().is_none());

    let next = start(&runtime, &ports, StartRestore::Pairing).await;
    assert_ne!(next.operation_id, first.operation_id);
}

#[tokio::test]
async fn key_rotation_before_approval_requires_a_new_attempt() {
    let ports = Arc::new(FakePorts::new(5));
    let runtime = runtime();
    let op = start(&runtime, &ports, StartRestore::Recurring).await;
    wait_for_phase(&runtime, RestorePhase::AwaitingConsent).await;

    *ports.key_version.lock().unwrap() = 2;
    runtime
        .approve_restore(
            Arc::clone(&ports),
            &op.operation_id,
            RestoreApproval::ReplaceLocal { backup: false },
            None,
        )
        .unwrap();

    let failed = wait_for_phase(&runtime, RestorePhase::Failed).await;
    assert_eq!(failed.error.unwrap().retry, RestoreRetry::NewAttempt);
    assert!(ports.replacements().is_empty());
}

#[tokio::test]
async fn pairing_after_a_finished_attempt_starts_a_new_one() {
    let ports = Arc::new(FakePorts::new(0));
    let runtime = runtime();
    start(&runtime, &ports, StartRestore::Recurring).await;
    let ready = wait_for_phase(&runtime, RestorePhase::Ready).await;

    let paired = start(&runtime, &ports, StartRestore::Pairing).await;
    assert_ne!(paired.operation_id, ready.operation_id);
    assert!(paired.revision > ready.revision);
    wait_for(&runtime, |op| {
        op.operation_id == paired.operation_id && op.phase == RestorePhase::Ready
    })
    .await;
    assert_eq!(ports.replacements().len(), 2);
}

// Review finding: pairing joined a check that had selected its snapshot before
// the pairing recorded a newer freshness gate.
#[tokio::test]
async fn pairing_replaces_a_check_awaiting_consent() {
    let ports = Arc::new(FakePorts::new(5));
    let runtime = runtime();
    let recurring = start(&runtime, &ports, StartRestore::Recurring).await;
    wait_for_phase(&runtime, RestorePhase::AwaitingConsent).await;

    ports.add_snapshot("snap-2", 50);
    let pairing = start(&runtime, &ports, StartRestore::Pairing).await;
    assert_ne!(pairing.operation_id, recurring.operation_id);
    let consent = wait_for(&runtime, |op| {
        op.operation_id == pairing.operation_id && op.phase == RestorePhase::AwaitingConsent
    })
    .await;
    assert_eq!(consent.snapshot.unwrap().snapshot_id, "snap-2");
    assert!(runtime
        .approve_restore(
            Arc::clone(&ports),
            &recurring.operation_id,
            RestoreApproval::ReplaceLocal { backup: false },
            None,
        )
        .is_err());
}

// Nothing restarts underneath a replacement that is under way.
#[tokio::test]
async fn pairing_during_a_replacement_joins_it() {
    let ports = Arc::new(FakePorts::new(5).gated_backups());
    let runtime = runtime();
    let op = start(&runtime, &ports, StartRestore::Recurring).await;
    wait_for_phase(&runtime, RestorePhase::AwaitingConsent).await;
    runtime
        .approve_restore(
            Arc::clone(&ports),
            &op.operation_id,
            RestoreApproval::ReplaceLocal { backup: true },
            None,
        )
        .unwrap();

    let joined = start(&runtime, &ports, StartRestore::Pairing).await;
    assert_eq!(joined.operation_id, op.operation_id);
    assert_eq!(joined.phase, RestorePhase::BackingUp);

    ports.backup_gate.as_ref().unwrap().add_permits(1);
    wait_for_phase(&runtime, RestorePhase::Ready).await;
    assert_eq!(ports.downloads().len(), 1);
    assert_eq!(ports.replacements().len(), 1);
}

// Review finding: "Check again" after a finished restore returned the old
// operation, so the user could never ask for another attempt.
#[tokio::test]
async fn user_request_starts_a_new_attempt_after_a_finished_one() {
    let ports = Arc::new(FakePorts::new(0));
    let runtime = runtime();
    start(&runtime, &ports, StartRestore::Pairing).await;
    let ready = wait_for_phase(&runtime, RestorePhase::Ready).await;

    // The server asks for a snapshot again, but the committed state does not.
    *ports.last_cycle_status.lock().unwrap() = Some("wait_snapshot".to_string());
    *ports.reconcile_action.lock().unwrap() = "WAIT_SNAPSHOT".to_string();
    let next = start(&runtime, &ports, StartRestore::NewAttempt).await;
    assert_ne!(next.operation_id, ready.operation_id);
    wait_for(&runtime, |op| {
        op.operation_id == next.operation_id && op.phase == RestorePhase::Ready
    })
    .await;
    assert_eq!(ports.replacements().len(), 2);
}

// Review finding: the decrypted image waited in scratch storage while the user
// decided, instead of existing only during replacement.
#[tokio::test]
async fn downloaded_copy_stays_encrypted_until_replacement() {
    let ports = Arc::new(FakePorts::new(5));
    let runtime = runtime();
    let op = start(&runtime, &ports, StartRestore::Recurring).await;
    wait_for_phase(&runtime, RestorePhase::AwaitingConsent).await;
    assert_eq!(std::fs::read_dir(&ports.scratch).unwrap().count(), 0);

    runtime
        .approve_restore(
            Arc::clone(&ports),
            &op.operation_id,
            RestoreApproval::ReplaceLocal { backup: false },
            None,
        )
        .unwrap();
    wait_for_phase(&runtime, RestorePhase::Ready).await;
    // The fake reads and checks the image, so replacement saw a readable file.
    assert_eq!(ports.replacements(), vec![("snap-1".to_string(), 42)]);
    assert_eq!(std::fs::read_dir(&ports.scratch).unwrap().count(), 0);
}

// Regression: after a restore finished, a transient wait_snapshot cycle made
// the recurring check start a no-op attempt that popped up "Ready" again.
#[tokio::test]
async fn finished_restore_is_not_restarted_by_a_transient_cycle_status() {
    let ports = Arc::new(FakePorts::new(0));
    let runtime = runtime();
    start(&runtime, &ports, StartRestore::Pairing).await;
    let ready = wait_for_phase(&runtime, RestorePhase::Ready).await;
    assert!(ready.replaced);

    *ports.last_cycle_status.lock().unwrap() = Some("wait_snapshot".to_string());
    let recurring = start(&runtime, &ports, StartRestore::Recurring).await;
    assert_eq!(recurring.operation_id, ready.operation_id);
    assert_eq!(recurring.phase, RestorePhase::Ready);
    assert_eq!(ports.downloads().len(), 1);

    // A committed state that needs bootstrap again is a distinct requirement.
    ports.needs_bootstrap.store(true, Ordering::SeqCst);
    let next = start(&runtime, &ports, StartRestore::Recurring).await;
    assert_ne!(next.operation_id, ready.operation_id);
}

#[tokio::test]
async fn pairing_waits_for_fresh_broker_data_even_when_the_cursor_is_unchanged() {
    let mut ports = FakePorts::new(0);
    ports.freshness_gate = Some(chrono::Utc::now().to_rfc3339());
    ports.snapshots.lock().unwrap()[0].meta.created_at =
        (chrono::Utc::now() - chrono::Duration::hours(1)).to_rfc3339();
    let ports = Arc::new(ports);
    let runtime = runtime();
    start(&runtime, &ports, StartRestore::Pairing).await;
    wait_for_phase(&runtime, RestorePhase::WaitingForSnapshot).await;
    assert!(ports.downloads().is_empty());
    ports.add_snapshot("fresh-broker-data", 42);
    wait_for_phase(&runtime, RestorePhase::Ready).await;
    assert_eq!(ports.downloads(), vec!["fresh-broker-data"]);
    assert_eq!(ports.replacements()[0].1, 42);
}

#[tokio::test]
async fn pairing_setup_orders_preserve_destructive_consent_and_empty_source_warning() {
    for (local_rows, remote_empty) in [(0, false), (12, true)] {
        let runtime = Arc::new(DeviceSyncRuntimeState::new());
        let ports = Arc::new(FakePorts::new(local_rows));
        ports.remote_empty.store(remote_empty, Ordering::SeqCst);
        runtime
            .start_restore(ports.clone(), StartRestore::Pairing)
            .await
            .unwrap();
        let operation = wait_for_phase(
            &runtime,
            if local_rows > 0 {
                RestorePhase::AwaitingConsent
            } else {
                RestorePhase::Ready
            },
        )
        .await;
        assert_eq!(operation.snapshot.unwrap().is_empty, Some(remote_empty));
        assert_eq!(
            ports.replacements.lock().unwrap().len(),
            usize::from(local_rows == 0)
        );
        if local_rows > 0 {
            assert_eq!(
                ports.backups.load(Ordering::SeqCst),
                0,
                "nothing happens before consent"
            );
        }
    }
}

#[tokio::test]
async fn restore_ignores_plaintext_table_list_when_selecting_local_tables() {
    for tables in [
        vec!["accounts".to_string()],
        vec![],
        vec!["invented".to_string()],
    ] {
        let ports = Arc::new(FakePorts::new(0));
        ports.snapshots.lock().unwrap()[0].meta.covers_tables = tables;
        let runtime = runtime();
        start(&runtime, &ports, StartRestore::Pairing).await;
        let ready = wait_for_phase(&runtime, RestorePhase::Ready).await;
        assert!(ready.replaced);
        assert_eq!(
            *ports.restored_tables.lock().unwrap(),
            wealthfolio_core::sync::APP_SYNC_TABLES
                .iter()
                .map(|table| table.to_string())
                .collect::<Vec<_>>()
        );
    }
}

#[tokio::test]
async fn optional_empty_snapshot_inspection_failure_still_requires_replacement_consent() {
    let runtime = runtime();
    let ports = Arc::new(FakePorts::new(12));
    ports.empty_check_fails.store(true, Ordering::SeqCst);
    start(&runtime, &ports, StartRestore::Pairing).await;
    let operation = wait_for_phase(&runtime, RestorePhase::AwaitingConsent).await;
    assert_eq!(operation.snapshot.unwrap().is_empty, None);
    assert!(ports.replacements().is_empty());
    assert_eq!(ports.backups.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn restore_domain_denials_stop_before_download_or_replacement() {
    for (code, expected, needs_bootstrap, request) in [
        (
            "SUBSCRIPTION_CANCELED",
            RestoreErrorCode::SubscriptionRequired,
            true,
            StartRestore::Recurring,
        ),
        (
            "DEVICE_REVOKED",
            RestoreErrorCode::DeviceNotReady,
            false,
            StartRestore::NewAttempt,
        ),
        (
            "SYNC_KEY_VERSION_MISMATCH",
            RestoreErrorCode::DeviceNotReady,
            false,
            StartRestore::NewAttempt,
        ),
    ] {
        let ports = Arc::new(FakePorts::new(5));
        ports
            .needs_bootstrap
            .store(needs_bootstrap, Ordering::SeqCst);
        *ports.reconcile_error.lock().unwrap() = Some(TransportError {
            message: "Request denied".into(),
            retry_class: ApiRetryClass::Permanent,
            error_code: Some(code.into()),
            details: None,
        });
        let runtime = runtime();
        start(&runtime, &ports, request).await;
        let failed = wait_for_phase(&runtime, RestorePhase::Failed).await;
        assert_eq!(failed.error.unwrap().code, expected);
        assert!(ports.downloads().is_empty());
        assert_eq!(ports.backups.load(Ordering::SeqCst), 0);
        assert!(ports.replacements.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn peer_portfolio_reset_waits_for_gen2_snapshot_instead_of_marking_restore_not_required() {
    let runtime = runtime();
    let ports = Arc::new(FakePorts::new(50));
    ports.needs_bootstrap.store(false, Ordering::SeqCst);
    ports.local_cursor_val.store(50, Ordering::SeqCst);
    *ports.local_generation_val.lock().unwrap() = Some(1);
    *ports.reconcile_action.lock().unwrap() = "NOOP".to_string();
    *ports.reconcile_cursor.lock().unwrap() = Some(0);
    *ports.reconcile_generation.lock().unwrap() = Some(2);
    *ports.latest.lock().unwrap() = None;

    start(&runtime, &ports, StartRestore::NewAttempt).await;
    let operation = wait_for_phase(&runtime, RestorePhase::WaitingForSnapshot).await;
    assert_eq!(operation.phase, RestorePhase::WaitingForSnapshot);
    assert_eq!(
        ports.reconcile_args.lock().unwrap().as_slice(),
        &[(Some(50), Some(1))]
    );
    assert_eq!(ports.resumed.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn restore_persists_selected_generation_even_when_cloud_resets_during_consent() {
    let runtime = runtime();
    let ports = Arc::new(FakePorts::new(50));
    *ports.reconcile_generation.lock().unwrap() = Some(1);

    start(&runtime, &ports, StartRestore::Pairing).await;
    let awaiting = wait_for_phase(&runtime, RestorePhase::AwaitingConsent).await;

    // Simulate another device resetting the portfolio stream to generation 2
    // while this device is waiting on the restore consent dialog.
    *ports.reconcile_generation.lock().unwrap() = Some(2);

    runtime
        .approve_restore(
            Arc::clone(&ports),
            &awaiting.operation_id,
            RestoreApproval::ReplaceLocal { backup: false },
            Some(awaiting.revision),
        )
        .expect("approve restore");
    wait_for_phase(&runtime, RestorePhase::Ready).await;

    // The replacement must record the generation of the snapshot that was
    // actually selected (Some(1)), so the immediate post-restore sync cycle
    // detects Some(1) != Some(2) and fences instead of adopting generation 2.
    assert_eq!(
        ports.restored_generations.lock().unwrap().as_slice(),
        &[Some(1)]
    );
    assert_eq!(*ports.local_generation_val.lock().unwrap(), Some(1));
}

#[tokio::test]
async fn restore_does_not_bind_reconcile_generation_when_latest_snapshot_changes_mid_selection() {
    let runtime = runtime();
    let ports = Arc::new(FakePorts::new(0));
    ports.add_snapshot("snap-2", 0);
    *ports.reconcile_generation.lock().unwrap() = Some(1);
    // Reconcile reports snap-1 (gen 1), while get_latest_snapshot returns snap-2.
    *ports.reconcile_latest_snapshot_id.lock().unwrap() = Some("snap-1".to_string());
    *ports.latest.lock().unwrap() = Some("snap-2".to_string());

    start(&runtime, &ports, StartRestore::Pairing).await;
    wait_for_phase(&runtime, RestorePhase::Ready).await;

    assert_eq!(
        ports.restored_generations.lock().unwrap().as_slice(),
        &[None]
    );
    assert_eq!(*ports.local_generation_val.lock().unwrap(), None);
}

#[tokio::test]
async fn events_without_snapshot_wait_instead_of_skipping_bootstrap() {
    let runtime = runtime();
    let ports = Arc::new(FakePorts::new(0));
    ports.needs_bootstrap.store(true, Ordering::SeqCst);
    *ports.reconcile_action.lock().unwrap() = "PULL_TAIL".to_string();
    *ports.reconcile_cursor.lock().unwrap() = Some(25);
    *ports.latest.lock().unwrap() = None;

    start(&runtime, &ports, StartRestore::NewAttempt).await;
    let op = wait_for_phase(&runtime, RestorePhase::WaitingForSnapshot).await;
    assert_eq!(op.phase, RestorePhase::WaitingForSnapshot);
    assert!(
        ports.needs_bootstrap.load(Ordering::SeqCst),
        "events without a snapshot must never mark bootstrap complete"
    );
    assert!(ports.initial_snapshot_uploads.lock().unwrap().is_empty());
    assert_eq!(ports.resumed.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn empty_stream_single_device_uploads_initial_snapshot_before_marking_bootstrap() {
    let runtime = runtime();
    let ports = Arc::new(FakePorts::new(12));
    ports.needs_bootstrap.store(true, Ordering::SeqCst);
    ports.other_trusted_devices.store(false, Ordering::SeqCst);
    ports.initial_snapshot_max_rowid.store(42, Ordering::SeqCst);
    *ports.reconcile_action.lock().unwrap() = "NOOP".to_string();
    *ports.reconcile_cursor.lock().unwrap() = Some(0);
    *ports.reconcile_generation.lock().unwrap() = Some(1);
    *ports.latest.lock().unwrap() = None;

    start(&runtime, &ports, StartRestore::NewAttempt).await;
    let op = wait_for_phase(&runtime, RestorePhase::Ready).await;
    assert!(!op.replaced);
    assert_eq!(
        ports.initial_snapshot_uploads.lock().unwrap().as_slice(),
        &[Some(1)]
    );
    assert_eq!(
        ports
            .completed_initial_max_rowids
            .lock()
            .unwrap()
            .as_slice(),
        &[42]
    );
    assert!(!ports.needs_bootstrap.load(Ordering::SeqCst));
    assert_eq!(*ports.local_generation_val.lock().unwrap(), Some(1));
    assert_eq!(ports.resumed.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn empty_stream_failed_initial_upload_keeps_bootstrap_incomplete() {
    let runtime = runtime();
    let ports = Arc::new(FakePorts::new(12));
    ports.needs_bootstrap.store(true, Ordering::SeqCst);
    ports.other_trusted_devices.store(false, Ordering::SeqCst);
    ports
        .initial_snapshot_upload_fails
        .store(true, Ordering::SeqCst);
    *ports.reconcile_action.lock().unwrap() = "NOOP".to_string();
    *ports.reconcile_cursor.lock().unwrap() = Some(0);
    *ports.reconcile_generation.lock().unwrap() = Some(1);
    *ports.latest.lock().unwrap() = None;

    start(&runtime, &ports, StartRestore::NewAttempt).await;
    let op = wait_for_phase(&runtime, RestorePhase::Failed).await;
    assert_eq!(op.error.unwrap().code, RestoreErrorCode::TransferFailed);
    assert!(
        ports.needs_bootstrap.load(Ordering::SeqCst),
        "failed initial snapshot upload must not mark bootstrap complete"
    );
    assert_eq!(ports.resumed.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn empty_stream_with_other_trusted_device_requires_source_confirmation() {
    let runtime = runtime();
    let ports = Arc::new(FakePorts::new(12));
    ports.needs_bootstrap.store(true, Ordering::SeqCst);
    ports.other_trusted_devices.store(true, Ordering::SeqCst);
    *ports.reconcile_action.lock().unwrap() = "NOOP".to_string();
    *ports.reconcile_cursor.lock().unwrap() = Some(0);
    *ports.reconcile_generation.lock().unwrap() = Some(1);
    *ports.latest.lock().unwrap() = None;

    start(&runtime, &ports, StartRestore::NewAttempt).await;
    let awaiting = wait_for_phase(&runtime, RestorePhase::AwaitingSourceConfirmation).await;
    assert_eq!(awaiting.local_is_empty, Some(false));
    assert!(ports.initial_snapshot_uploads.lock().unwrap().is_empty());
    assert!(ports.needs_bootstrap.load(Ordering::SeqCst));

    runtime
        .approve_restore(
            Arc::clone(&ports),
            &awaiting.operation_id,
            RestoreApproval::UploadLocalSource,
            Some(awaiting.revision),
        )
        .expect("approve initial source confirmation");
    wait_for_phase(&runtime, RestorePhase::Ready).await;
    assert_eq!(
        ports.initial_snapshot_uploads.lock().unwrap().as_slice(),
        &[Some(1)]
    );
    assert!(!ports.needs_bootstrap.load(Ordering::SeqCst));
}

#[tokio::test]
async fn empty_stream_with_zero_local_rows_marks_source_empty() {
    let runtime = runtime();
    let ports = Arc::new(FakePorts::new(0));
    ports.needs_bootstrap.store(true, Ordering::SeqCst);
    ports.other_trusted_devices.store(true, Ordering::SeqCst);
    *ports.reconcile_action.lock().unwrap() = "NOOP".to_string();
    *ports.reconcile_cursor.lock().unwrap() = Some(0);
    *ports.reconcile_generation.lock().unwrap() = Some(1);
    *ports.latest.lock().unwrap() = None;

    start(&runtime, &ports, StartRestore::NewAttempt).await;
    let awaiting = wait_for_phase(&runtime, RestorePhase::AwaitingSourceConfirmation).await;
    assert_eq!(awaiting.local_is_empty, Some(true));
    assert!(ports.initial_snapshot_uploads.lock().unwrap().is_empty());

    runtime
        .cancel_restore(&*ports, &awaiting.operation_id)
        .expect("cancel empty source confirmation");
    wait_for_phase(&runtime, RestorePhase::Cancelled).await;
    assert!(ports.initial_snapshot_uploads.lock().unwrap().is_empty());
    assert!(ports.needs_bootstrap.load(Ordering::SeqCst));
}

#[tokio::test]
async fn concurrent_peer_snapshot_during_source_confirmation_switches_to_restore() {
    let runtime = runtime();
    let ports = Arc::new(FakePorts::new(12));
    ports.needs_bootstrap.store(true, Ordering::SeqCst);
    ports.other_trusted_devices.store(true, Ordering::SeqCst);
    *ports.reconcile_action.lock().unwrap() = "NOOP".to_string();
    *ports.reconcile_cursor.lock().unwrap() = Some(0);
    *ports.reconcile_generation.lock().unwrap() = Some(1);
    *ports.latest.lock().unwrap() = None;

    start(&runtime, &ports, StartRestore::NewAttempt).await;
    let awaiting = wait_for_phase(&runtime, RestorePhase::AwaitingSourceConfirmation).await;

    // While confirmation was open on Device B, Device A initialized the stream.
    ports.add_snapshot("snap-peer", 0);
    *ports.reconcile_action.lock().unwrap() = "BOOTSTRAP_SNAPSHOT".to_string();

    runtime
        .approve_restore(
            Arc::clone(&ports),
            &awaiting.operation_id,
            RestoreApproval::UploadLocalSource,
            Some(awaiting.revision),
        )
        .expect("approve triggers re-check");
    let consent = wait_for_phase(&runtime, RestorePhase::AwaitingConsent).await;
    assert_eq!(consent.snapshot.unwrap().snapshot_id, "snap-peer");
    assert!(
        ports.initial_snapshot_uploads.lock().unwrap().is_empty(),
        "must not overwrite peer's initial snapshot"
    );

    // Delayed or multi-tab duplicate source confirmation (with old revision OR
    // even without revision) MUST NEVER approve destructive local replacement.
    assert!(runtime
        .approve_restore(
            Arc::clone(&ports),
            &awaiting.operation_id,
            RestoreApproval::UploadLocalSource,
            Some(awaiting.revision),
        )
        .is_err());
    assert!(runtime
        .approve_restore(
            Arc::clone(&ports),
            &awaiting.operation_id,
            RestoreApproval::UploadLocalSource,
            None,
        )
        .is_err());
    // Stale revision on ReplaceLocal must also be rejected.
    assert!(runtime
        .approve_restore(
            Arc::clone(&ports),
            &awaiting.operation_id,
            RestoreApproval::ReplaceLocal { backup: false },
            Some(awaiting.revision),
        )
        .is_err());
    assert!(ports.replacements().is_empty());
    assert_eq!(ports.backups.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn source_confirmation_reprompts_when_stream_generation_changes_before_upload() {
    let runtime = runtime();
    let ports = Arc::new(FakePorts::new(12));
    ports.needs_bootstrap.store(true, Ordering::SeqCst);
    ports.other_trusted_devices.store(true, Ordering::SeqCst);
    *ports.reconcile_action.lock().unwrap() = "NOOP".to_string();
    *ports.reconcile_cursor.lock().unwrap() = Some(0);
    *ports.reconcile_generation.lock().unwrap() = Some(1);
    *ports.latest.lock().unwrap() = None;

    start(&runtime, &ports, StartRestore::NewAttempt).await;
    let first_prompt = wait_for_phase(&runtime, RestorePhase::AwaitingSourceConfirmation).await;

    // Peer resets stream to generation 2 while the confirmation dialog is open.
    *ports.reconcile_generation.lock().unwrap() = Some(2);

    runtime
        .approve_restore(
            Arc::clone(&ports),
            &first_prompt.operation_id,
            RestoreApproval::UploadLocalSource,
            Some(first_prompt.revision),
        )
        .expect("stale confirmation triggers generation re-check");

    let second_prompt = wait_for(&runtime, |op| {
        op.operation_id == first_prompt.operation_id
            && op.phase == RestorePhase::AwaitingSourceConfirmation
            && op.revision > first_prompt.revision + 1
    })
    .await;
    assert!(
        ports.initial_snapshot_uploads.lock().unwrap().is_empty(),
        "must not upload into generation 2 using a generation-1 confirmation"
    );

    // Stale revision from another tab must be rejected.
    assert!(runtime
        .approve_restore(
            Arc::clone(&ports),
            &first_prompt.operation_id,
            RestoreApproval::UploadLocalSource,
            Some(first_prompt.revision),
        )
        .is_err());

    // Fresh confirmation at the new revision uploads cleanly into generation 2.
    runtime
        .approve_restore(
            Arc::clone(&ports),
            &second_prompt.operation_id,
            RestoreApproval::UploadLocalSource,
            Some(second_prompt.revision),
        )
        .expect("fresh confirmation succeeds");
    wait_for_phase(&runtime, RestorePhase::Ready).await;
    assert_eq!(
        ports.initial_snapshot_uploads.lock().unwrap().as_slice(),
        &[Some(2)]
    );
}

#[tokio::test]
async fn conflicting_reconcile_snapshot_waits_instead_of_treating_stream_as_empty() {
    let runtime = runtime();
    let ports = Arc::new(FakePorts::new(12));
    ports.needs_bootstrap.store(true, Ordering::SeqCst);
    ports.other_trusted_devices.store(false, Ordering::SeqCst);
    *ports.reconcile_action.lock().unwrap() = "NOOP".to_string();
    *ports.reconcile_cursor.lock().unwrap() = Some(0);
    *ports.reconcile_generation.lock().unwrap() = Some(1);
    // Reconcile advertises snap-1 while latest-snapshot lookup returns None.
    *ports.reconcile_latest_snapshot_id.lock().unwrap() = Some("snap-1".to_string());
    *ports.latest.lock().unwrap() = None;

    start(&runtime, &ports, StartRestore::NewAttempt).await;
    let op = wait_for_phase(&runtime, RestorePhase::WaitingForSnapshot).await;
    assert_eq!(op.phase, RestorePhase::WaitingForSnapshot);
    assert!(ports.initial_snapshot_uploads.lock().unwrap().is_empty());
    assert!(ports.needs_bootstrap.load(Ordering::SeqCst));
}

#[tokio::test]
async fn restore_records_first_setup_and_recovery_reasons_across_retries() {
    // First-time setup starts with RestoreReason::FirstSetup.
    let runtime_first = runtime();
    let ports_first = Arc::new(FakePorts::new(12));
    ports_first.backup_fails.store(true, Ordering::SeqCst);
    let started = start(&runtime_first, &ports_first, StartRestore::NewAttempt).await;
    assert_eq!(started.reason, Some(RestoreReason::FirstSetup));
    let consent = wait_for_phase(&runtime_first, RestorePhase::AwaitingConsent).await;
    assert_eq!(consent.reason, Some(RestoreReason::FirstSetup));

    // Stale-cursor / established profile starts with RestoreReason::Recovery and
    // preserves it across retry.
    let runtime_recovery = runtime();
    let ports_recovery = Arc::new(FakePorts::new(12));
    ports_recovery.is_recovery.store(true, Ordering::SeqCst);
    ports_recovery.backup_fails.store(true, Ordering::SeqCst);
    let started = start(&runtime_recovery, &ports_recovery, StartRestore::NewAttempt).await;
    assert_eq!(started.reason, Some(RestoreReason::Recovery));
    let consent = wait_for_phase(&runtime_recovery, RestorePhase::AwaitingConsent).await;
    runtime_recovery
        .approve_restore(
            Arc::clone(&ports_recovery),
            &consent.operation_id,
            RestoreApproval::ReplaceLocal { backup: true },
            Some(consent.revision),
        )
        .expect("approve triggers failing backup");
    let failed = wait_for_phase(&runtime_recovery, RestorePhase::Failed).await;
    assert_eq!(failed.reason, Some(RestoreReason::Recovery));

    let retried = runtime_recovery
        .retry_restore(Arc::clone(&ports_recovery), &failed.operation_id)
        .await
        .expect("retry succeeds");
    assert_eq!(retried.phase, RestorePhase::AwaitingConsent);
    assert_eq!(retried.reason, Some(RestoreReason::Recovery));
}

#[tokio::test]
async fn local_change_during_consent_without_backup_requests_fresh_consent() {
    let runtime = runtime();
    let ports = Arc::new(FakePorts::new(5));
    *ports.local_revision.lock().unwrap() = Some("rev-1".to_string());

    start(&runtime, &ports, StartRestore::NewAttempt).await;
    let first_consent = wait_for_phase(&runtime, RestorePhase::AwaitingConsent).await;

    // A local edit commits while the user is reading the consent dialog (even if
    // row count stays the same).
    *ports.local_revision.lock().unwrap() = Some("rev-2".to_string());

    runtime
        .approve_restore(
            Arc::clone(&ports),
            &first_consent.operation_id,
            RestoreApproval::ReplaceLocal { backup: false },
            Some(first_consent.revision),
        )
        .expect("approval triggers guarded replacement");

    let second_consent = wait_for(&runtime, |op| {
        op.operation_id == first_consent.operation_id
            && op.phase == RestorePhase::AwaitingConsent
            && op.revision > first_consent.revision + 1
    })
    .await;
    assert!(ports.replacements().is_empty());

    // Approving again at the fresh revision completes replacement.
    runtime
        .approve_restore(
            Arc::clone(&ports),
            &second_consent.operation_id,
            RestoreApproval::ReplaceLocal { backup: false },
            Some(second_consent.revision),
        )
        .expect("fresh approval succeeds");
    wait_for_phase(&runtime, RestorePhase::Ready).await;
    assert_eq!(ports.replacements().len(), 1);
}

#[tokio::test]
async fn local_change_during_backup_invalidates_approval_and_repeats_backup() {
    let runtime = runtime();
    let ports = Arc::new(FakePorts::new(5).gated_backups());
    *ports.local_revision.lock().unwrap() = Some("rev-1".to_string());

    start(&runtime, &ports, StartRestore::NewAttempt).await;
    let first_consent = wait_for_phase(&runtime, RestorePhase::AwaitingConsent).await;

    runtime
        .approve_restore(
            Arc::clone(&ports),
            &first_consent.operation_id,
            RestoreApproval::ReplaceLocal { backup: true },
            Some(first_consent.revision),
        )
        .expect("approval starts backup");
    wait_for_phase(&runtime, RestorePhase::BackingUp).await;

    // An edit commits while backup is in progress.
    *ports.local_revision.lock().unwrap() = Some("rev-2".to_string());
    ports.backup_gate.as_ref().unwrap().add_permits(1);

    let second_consent = wait_for(&runtime, |op| {
        op.operation_id == first_consent.operation_id
            && op.phase == RestorePhase::AwaitingConsent
            && op.revision > first_consent.revision + 1
    })
    .await;
    assert!(ports.replacements().is_empty());
    assert_eq!(ports.backups.load(Ordering::SeqCst), 1);

    // Second approval runs a fresh backup capturing rev-2 and commits replacement.
    ports.backup_gate.as_ref().unwrap().add_permits(1);
    runtime
        .approve_restore(
            Arc::clone(&ports),
            &second_consent.operation_id,
            RestoreApproval::ReplaceLocal { backup: true },
            Some(second_consent.revision),
        )
        .expect("second approval succeeds");
    wait_for_phase(&runtime, RestorePhase::Ready).await;
    assert_eq!(ports.backups.load(Ordering::SeqCst), 2);
    assert_eq!(ports.replacements().len(), 1);
}

#[tokio::test]
async fn local_revision_change_during_automatic_restore_requests_consent() {
    let runtime1 = runtime();
    let ports = Arc::new(FakePorts::new(0).gated());
    *ports.local_revision.lock().unwrap() = Some("empty-rev-1".to_string());

    start(&runtime1, &ports, StartRestore::NewAttempt).await;
    ports.release_downloads(1);

    wait_for_phase(&runtime1, RestorePhase::Ready).await;
    assert_eq!(ports.replacements().len(), 1);

    // Now test the race explicitly with a revision change triggered during backup-free
    // automatic restore: local_rows becomes >0 and revision changes during download.
    let runtime2 = runtime();
    let ports2 = Arc::new(FakePorts::new(0).gated());
    *ports2.local_revision.lock().unwrap() = Some("rev-before".to_string());
    start(&runtime2, &ports2, StartRestore::NewAttempt).await;
    // Flip revision right after transfer completes by changing local_rows to 0 with a new revision
    // is tested via NoLocalData guard; verify local_rows becoming >0 during download also gates.
    ports2.local_rows.store(1, Ordering::SeqCst);
    *ports2.local_revision.lock().unwrap() = Some("rev-after".to_string());
    ports2.release_downloads(1);
    let awaiting = wait_for_phase(&runtime2, RestorePhase::AwaitingConsent).await;
    assert_eq!(awaiting.phase, RestorePhase::AwaitingConsent);
    assert!(ports2.replacements().is_empty());
}

#[tokio::test]
async fn empty_stream_source_inspection_error_fails_with_retry_instead_of_offering_populated_source(
) {
    let runtime = runtime();
    let ports = Arc::new(FakePorts::new(0));
    ports.needs_bootstrap.store(true, Ordering::SeqCst);
    ports.other_trusted_devices.store(true, Ordering::SeqCst);
    ports
        .local_portfolio_rows_fails
        .store(true, Ordering::SeqCst);
    *ports.reconcile_action.lock().unwrap() = "NOOP".to_string();
    *ports.reconcile_cursor.lock().unwrap() = Some(0);
    *ports.reconcile_generation.lock().unwrap() = Some(1);
    *ports.latest.lock().unwrap() = None;

    start(&runtime, &ports, StartRestore::NewAttempt).await;
    let failed = wait_for_phase(&runtime, RestorePhase::Failed).await;
    let error = failed.error.expect("inspection failure error");
    assert_eq!(error.code, RestoreErrorCode::RestoreFailed);
    assert_eq!(error.retry, RestoreRetry::Transfer);
    assert_eq!(failed.local_is_empty, None);
    assert!(ports.initial_snapshot_uploads.lock().unwrap().is_empty());
}
