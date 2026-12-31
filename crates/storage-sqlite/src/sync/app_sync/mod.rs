//! SQLite persistence for app-side device sync state and outbox.

pub mod adapters;
mod engine_ports;
mod model;
mod outbox_models;
mod outbox_projector;
mod repository;

pub use engine_ports::SqliteSyncEngineDbPorts;
pub use model::{
    SyncAppliedEventDB, SyncCursorDB, SyncDeviceConfigDB, SyncEngineStateDB, SyncEntityMetadataDB,
    SyncOutboxEventDB, SyncPendingBrokerPatchDB, SyncTableStateDB,
};
pub(crate) use outbox_projector::{flush_projected_outbox, ProjectedChange};
pub(crate) use repository::{
    stamp_category_merge_write, DEVICE_SYNC_HAS_LOCAL_EDITS_SETTING_KEY,
    DEVICE_SYNC_PENDING_RECOVERY_SETTING_KEY,
};
pub use repository::{
    AppSyncRepository, LocalRestoreGuard, OutboxWriteRequest, SnapshotRestoreOutcome,
    SyncLocalDataSummary, SyncTableRowCount,
};
