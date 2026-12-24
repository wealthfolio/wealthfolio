use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::{watch, Mutex, Notify};
use tokio::task::JoinHandle;

use super::{
    realtime::run_realtime_loop, run_background_loop, run_sync_cycle, CredentialStore, OutboxStore,
    ReplayStore, SyncCycleResult, SyncTransport,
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

#[derive(Debug, Default)]
struct BackgroundTasks {
    worker: Option<JoinHandle<()>>,
    realtime: Option<JoinHandle<()>>,
}

#[derive(Debug)]
pub struct DeviceSyncRuntimeState {
    pub(super) cycle_mutex: Mutex<()>,
    tasks: Mutex<BackgroundTasks>,
    realtime_connected_tx: watch::Sender<bool>,
    wake_handle: DeviceSyncWakeHandle,
    remote_wake_handle: DeviceSyncWakeHandle,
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
        let (realtime_connected_tx, _rx) = watch::channel(false);
        Self {
            cycle_mutex: Mutex::new(()),
            tasks: Mutex::new(BackgroundTasks::default()),
            realtime_connected_tx,
            wake_handle,
            remote_wake_handle: DeviceSyncWakeHandle::new(),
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

    /// True while the realtime WebSocket poke connection is established.
    pub fn is_realtime_connected(&self) -> bool {
        *self.realtime_connected_tx.borrow()
    }

    pub(super) fn set_realtime_connected(&self, connected: bool) {
        self.realtime_connected_tx.send_if_modified(|current| {
            if *current == connected {
                false
            } else {
                *current = connected;
                true
            }
        });
    }

    pub(super) fn subscribe_realtime_connected(&self) -> watch::Receiver<bool> {
        self.realtime_connected_tx.subscribe()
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

    /// Wake the background sync worker for a remote signal (WebSocket poke or
    /// reconnect catch-up). Unlike `notify_sync_work_available()`, remote wakes
    /// do not interrupt local backoff/hold timers such as `update_required` or
    /// `not_ready` backoff.
    pub fn notify_remote_sync_work_available(&self) {
        self.remote_wake_handle.notify_work_available();
    }

    pub(crate) async fn wait_for_remote_sync_work(&self) {
        self.remote_wake_handle.wait_for_work().await;
    }

    pub async fn ensure_background_started<P>(self: &Arc<Self>, ports: Arc<P>)
    where
        P: OutboxStore + ReplayStore + SyncTransport + CredentialStore + Send + Sync + 'static,
    {
        let mut tasks = self.tasks.lock().await;
        if tasks
            .worker
            .as_ref()
            .is_some_and(|handle| !handle.is_finished())
        {
            return;
        }
        tasks.worker.take();

        // Clean up any lingering realtime handle from an earlier worker exit
        // before spawning the new paired tasks.
        if let Some(realtime_handle) = tasks.realtime.take() {
            realtime_handle.abort();
            let _ = realtime_handle.await;
        }
        self.set_realtime_connected(false);

        // Dropping `cancel_tx` when the worker exits (normally, via panic, or
        // via abort) stops `realtime` promptly without acquiring `self.tasks`.
        let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel::<()>();

        let worker_runtime = Arc::clone(self);
        let worker_ports = Arc::clone(&ports);
        tasks.worker = Some(tokio::spawn(async move {
            let _realtime_cancel_guard = cancel_tx;
            run_background_loop(worker_runtime, worker_ports).await;
        }));

        if ports.realtime_api_base_url().is_some() {
            let rt_runtime = Arc::clone(self);
            tasks.realtime = Some(tokio::spawn(async move {
                run_realtime_loop(rt_runtime, ports, cancel_rx).await;
            }));
        }
    }

    pub async fn ensure_background_stopped(&self) {
        let mut tasks = self.tasks.lock().await;
        let worker = tasks.worker.take();
        let realtime = tasks.realtime.take();
        if let Some(handle) = worker {
            handle.abort();
            let _ = handle.await;
        }
        if let Some(handle) = realtime {
            handle.abort();
            let _ = handle.await;
        }
        self.set_realtime_connected(false);
    }

    /// Stop all active portfolio replication work on this runtime:
    /// cancel in-flight snapshot uploads, clear any active restore operation
    /// (without touching active pairing handles), stop background tasks, and
    /// drain any in-flight manual/foreground cycle holding `cycle_mutex`.
    ///
    /// Callers must persist `portfolio_sync_enabled = false` before calling this
    /// so any waiting cycle or upload observes opt-out before sending data.
    pub async fn stop_replication_and_drain(&self) {
        self.snapshot_upload_cancelled
            .store(true, Ordering::Relaxed);
        self.clear_restore_only().await;
        self.ensure_background_stopped().await;
        let _cycle_guard = self.cycle_mutex.lock().await;
    }

    pub async fn is_background_running(&self) -> bool {
        let tasks = self.tasks.lock().await;
        tasks
            .worker
            .as_ref()
            .is_some_and(|handle| !handle.is_finished())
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
        runtime.tasks.lock().await.worker = Some(tokio::spawn(async move {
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

    #[tokio::test]
    async fn stopping_background_also_stops_realtime_task_and_clears_connected_flag() {
        let runtime = DeviceSyncRuntimeState::new();
        let resource = Arc::new(());
        let captured = resource.clone();
        let (started, ready) = tokio::sync::oneshot::channel();
        runtime.set_realtime_connected(true);
        runtime.tasks.lock().await.realtime = Some(tokio::spawn(async move {
            let _resource = captured;
            let _ = started.send(());
            std::future::pending::<()>().await;
        }));
        ready.await.unwrap();
        assert!(runtime.is_realtime_connected());
        runtime.ensure_background_stopped().await;
        assert_eq!(Arc::strong_count(&resource), 1);
        assert!(!runtime.is_realtime_connected());
    }
}
