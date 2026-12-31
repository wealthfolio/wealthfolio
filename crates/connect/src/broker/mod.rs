pub mod auth;
pub mod mapping;
mod models;
pub mod orchestrator;
pub mod progress;
pub mod readiness;
pub mod reconcile;
pub mod relink;
mod service;
pub mod sync_readiness;
mod traits;
pub mod ui_state;
pub mod v2_service;

pub use auth::{BrokerAuthError, BrokerUnlockContext, ProfileBindingSnapshot};
pub use models::*;
pub use orchestrator::{SyncConfig, SyncOrchestrator};
pub use progress::{NoOpProgressReporter, SyncProgressPayload, SyncProgressReporter, SyncStatus};
pub use readiness::{
    classify_broker_error_code, evaluate_broker_readiness, is_quiet_broker_pause_error,
    readiness_from_error, should_use_signed_broker_api, BrokerConnectIn, BrokerDeletionStatus,
    BrokerReadiness, BrokerReadinessResponse, BrokerRecentAuthReason, BrokerStatusDevice,
    BrokerageStatusResponse, CreateBrokerPortalRequest, CreateBrokerPortalResponse,
    DestructiveResetConfirmation, DeviceTrustResetResponse, EmergencyDisconnectResponse,
    LocalDeviceTrustSnapshot, RemoveBrokerConnectionResponse, UpdateAccountPreferencesResponse,
    UpgradeVaultResponse,
};
pub use reconcile::{
    attach_relink_candidate_metadata, compute_coverage_gap_warning, reconcile_activities,
    ReconcileDecision, ReconcileIncomingActivity, ReconciliationCounts, ReconciliationPlan,
};
pub use relink::{
    account_numbers_match, build_pending_broker_relink, find_relink_candidates,
    recommended_candidate_id, BrokerAccountReconcileSummary, BrokerRelinkAction,
    BrokerRelinkCandidate, BrokerRelinkMatchConfidence, BrokerRelinkMatchReason,
    BrokerRelinkPreview, PendingBrokerRelink, PreviewBrokerRelinkRequest,
    ReconcileAmbiguousPreview, ResolveAmbiguousRelinkActivityRequest, ResolveBrokerRelinkRequest,
    ResolveBrokerRelinkResponse,
};
pub use service::BrokerSyncService;
pub use sync_readiness::{
    provider_waterline_precedes_local_cursor, resolve_activity_readiness,
    resolve_holdings_readiness, should_advance_activity_cursor, ProviderReadiness,
};
pub use traits::*;
pub use ui_state::{
    broker_ui_state, BrokerConnectAction, BrokerLaunchPrompt, BrokerManagedIn, BrokerUiMessage,
    BrokerUiState,
};
pub use v2_service::{BrokerClientTransport, ResolvedBrokerTransport};
