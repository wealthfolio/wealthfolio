use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::Mutex;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use super::{
    run_background_loop, run_sync_cycle, CredentialStore, OutboxStore, ReplayStore,
    SyncCycleResult, SyncTransport,
};

const MAX_CYCLE_HISTORY_ENTRIES: usize = 20;

/// Allowlisted, privacy-safe summary of one sync cycle for diagnostics ("Copy Sync Report").
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncCycleReportEntry {
    pub finished_at: String,
    pub status: String,
    pub pushed_count: usize,
    pub pulled_count: usize,
    pub cursor: i64,
    pub duration_ms: i64,
}

#[derive(Debug, Clone)]
pub struct DeviceSyncWakeHandle {
    notify: Arc<Notify>,
}

impl DeviceSyncWakeHandle {
    pub fn new() -> Self {
        Self {
            notify: Arc::new(Notify::new()),
        }
    }

    pub fn notify_work_available(&self) {
        self.notify.notify_one();
    }

    pub async fn wait_for_work(&self) {
        self.notify.notified().await;
    }
}

impl Default for DeviceSyncWakeHandle {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug)]
pub struct DeviceSyncRuntimeState {
    pub(super) cycle_mutex: Mutex<()>,
    background_task: Mutex<Option<JoinHandle<()>>>,
    wake_handle: DeviceSyncWakeHandle,
    pub snapshot_upload_cancelled: AtomicBool,
    busy: AtomicBool,
    legacy_signing_bind_attempted: AtomicBool,
    cycle_history: std::sync::Mutex<VecDeque<SyncCycleReportEntry>>,
    /// The profile's single restore operation; see `restore.rs`.
    pub(super) restore: std::sync::Mutex<super::restore::RestoreSlot>,
    /// The profile's single active pairing session; see `pairing.rs`.
    pub(crate) pairing: std::sync::Mutex<crate::pairing::PairingSlot>,
}

impl DeviceSyncRuntimeState {
    pub fn new() -> Self {
        Self::with_wake_handle(DeviceSyncWakeHandle::new())
    }

    pub fn with_wake_handle(wake_handle: DeviceSyncWakeHandle) -> Self {
        Self {
            cycle_mutex: Mutex::new(()),
            background_task: Mutex::new(None),
            wake_handle,
            snapshot_upload_cancelled: AtomicBool::new(false),
            busy: AtomicBool::new(false),
            legacy_signing_bind_attempted: AtomicBool::new(false),
            cycle_history: std::sync::Mutex::new(VecDeque::with_capacity(
                MAX_CYCLE_HISTORY_ENTRIES,
            )),
            restore: std::sync::Mutex::new(Default::default()),
            pairing: std::sync::Mutex::new(Default::default()),
        }
    }

    /// True while a sync cycle is actively running under `cycle_mutex`.
    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::Relaxed)
    }

    /// True after this runtime session has already attempted automatic legacy
    /// Ed25519 signing-key binding (reset on fresh interactive sign-in or sync reset).
    pub fn legacy_signing_bind_attempted(&self) -> bool {
        self.legacy_signing_bind_attempted.load(Ordering::Acquire)
    }

    /// Atomically claim the one-shot legacy signing-key bind attempt for this session.
    pub fn claim_legacy_signing_bind_attempt(&self) -> bool {
        !self
            .legacy_signing_bind_attempted
            .swap(true, Ordering::AcqRel)
    }

    /// Re-arm automatic legacy signing-key binding (e.g. after interactive sign-in or disconnect).
    pub fn reset_legacy_signing_bind_attempt(&self) {
        self.legacy_signing_bind_attempted
            .store(false, Ordering::Release);
    }

    /// Lock the cycle mutex for an exclusive snapshot export so cursor and data stay consistent.
    pub async fn lock_cycle_for_snapshot(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.cycle_mutex.lock().await
    }

    /// Recent allowlisted cycle summaries (up to 20) for Copy Sync Report.
    pub fn recent_cycle_history(&self) -> Vec<SyncCycleReportEntry> {
        self.cycle_history
            .lock()
            .map(|q| q.iter().cloned().collect())
            .unwrap_or_default()
    }

    fn record_cycle_history(&self, entry: SyncCycleReportEntry) {
        if let Ok(mut guard) = self.cycle_history.lock() {
            if guard.len() >= MAX_CYCLE_HISTORY_ENTRIES {
                guard.pop_front();
            }
            guard.push_back(entry);
        }
    }
}

impl Default for DeviceSyncRuntimeState {
    fn default() -> Self {
        Self::new()
    }
}

impl DeviceSyncRuntimeState {
    pub async fn run_cycle_serialized<P>(
        &self,
        ports: &P,
        post_bootstrap: bool,
    ) -> Result<SyncCycleResult, String>
    where
        P: OutboxStore + ReplayStore + SyncTransport + CredentialStore + Send + Sync,
    {
        let _cycle_guard = self.cycle_mutex.lock().await;
        self.busy.store(true, Ordering::Relaxed);
        struct BusyReset<'a>(&'a AtomicBool);
        impl Drop for BusyReset<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Relaxed);
            }
        }
        let _busy_reset = BusyReset(&self.busy);
        let started = std::time::Instant::now();
        let result = run_sync_cycle(ports, post_bootstrap).await;
        let duration_ms = started.elapsed().as_millis() as i64;
        if let Ok(ref cycle) = result {
            self.record_cycle_history(SyncCycleReportEntry {
                finished_at: chrono::Utc::now().to_rfc3339(),
                status: cycle.status.clone(),
                pushed_count: cycle.pushed_count,
                pulled_count: cycle.pulled_count,
                cursor: cycle.cursor,
                duration_ms,
            });
        }
        result
    }

    pub async fn run_cycle<P>(
        &self,
        ports: &P,
        post_bootstrap: bool,
    ) -> Result<SyncCycleResult, String>
    where
        P: OutboxStore + ReplayStore + SyncTransport + CredentialStore + Send + Sync,
    {
        self.run_cycle_serialized(ports, post_bootstrap).await
    }

    pub fn notify_sync_work_available(&self) {
        self.wake_handle.notify_work_available();
    }

    pub(crate) async fn wait_for_sync_work(&self) {
        self.wake_handle.wait_for_work().await;
    }

    pub async fn ensure_background_started<P>(self: &Arc<Self>, ports: Arc<P>)
    where
        P: OutboxStore + ReplayStore + SyncTransport + CredentialStore + Send + Sync + 'static,
    {
        let mut guard = self.background_task.lock().await;
        if let Some(handle) = guard.as_ref() {
            if !handle.is_finished() {
                return;
            }
            guard.take();
        }

        let runtime = Arc::clone(self);
        let handle = tokio::spawn(async move {
            run_background_loop(runtime, ports).await;
        });
        *guard = Some(handle);
    }

    pub async fn ensure_background_stopped(&self) {
        let mut guard = self.background_task.lock().await;
        if let Some(handle) = guard.take() {
            handle.abort();
            let _ = handle.await;
        }
    }

    pub async fn is_background_running(&self) -> bool {
        let guard = self.background_task.lock().await;
        guard.as_ref().is_some_and(|handle| !handle.is_finished())
    }
}

#[cfg(test)]
mod shutdown_tests {
    use super::*;

    #[tokio::test]
    async fn stopping_background_waits_for_captured_resources_to_drop() {
        let runtime = DeviceSyncRuntimeState::new();
        let resource = Arc::new(());
        let captured = resource.clone();
        let (started, ready) = tokio::sync::oneshot::channel();
        *runtime.background_task.lock().await = Some(tokio::spawn(async move {
            let _resource = captured;
            let _ = started.send(());
            std::future::pending::<()>().await;
        }));
        ready.await.unwrap();
        runtime.ensure_background_stopped().await;
        assert_eq!(Arc::strong_count(&resource), 1);
        assert!(!runtime.is_background_running().await);
        runtime.ensure_background_stopped().await;
    }
}
