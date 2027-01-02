//! Wealthfolio Device Sync - Cloud-based device synchronization for Wealthfolio.
//!
//! This crate provides the API client and types for device enrollment, pairing,
//! and E2EE synchronization via the Wealthfolio Connect cloud service.
//!
//! # Usage
//!
//! ```rust,ignore
//! use wealthfolio_device_sync::{DeviceSyncClient, RegisterDeviceRequest, EnrollDeviceResponse};
//!
//! let client = DeviceSyncClient::new("https://api.wealthfolio.app");
//! let result = client.enroll_device(
//!     "access_token",
//!     RegisterDeviceRequest {
//!         device_nonce: "random-device-nonce".to_string(),
//!         display_name: "My Device".to_string(),
//!         platform: "mac".to_string(),
//!         os_version: Some("15.2".to_string()),
//!         app_version: Some("3.0.0".to_string()),
//!     },
//! ).await?;
//!
//! // Handle the enrollment result
//! match result {
//!     EnrollDeviceResponse::Bootstrap { device_id, .. } => {
//!         // First device - initialize team keys
//!     }
//!     EnrollDeviceResponse::Pair { device_id, trusted_devices, .. } => {
//!         // Device needs to pair with an existing trusted device
//!     }
//!     EnrollDeviceResponse::Ready { device_id, .. } => {
//!         // Device is already trusted
//!     }
//! }
//! ```

pub mod backups;
mod client;
pub mod crypto;
pub mod engine;
mod enroll_service;
mod error;
pub mod event_envelope;
pub mod household_client;
pub mod household_crypto;
pub mod limits;
pub mod pairing;
pub mod signing;
pub mod snapshot;
mod time;
pub mod transfer;
pub mod trust_reset;
mod types;

pub use client::DeviceSyncClient;
pub use enroll_service::{
    read_enrollment_binding, read_sync_identity_status, DeviceEnrollService, EnableSyncResult,
    EnrollServiceError, EnrollmentBinding, EnrollmentClearGuard, SyncIdentity, SyncIdentityStatus,
    SyncState, SyncStateResult,
};
pub use error::{
    ApiRetryClass, DeviceSyncError, Result, HOUSEHOLD_PAIRING_EXPIRED,
    HOUSEHOLD_PAIRING_INVALID_STATE, HOUSEHOLD_PAIRING_MAX_ATTEMPTS,
    HOUSEHOLD_SHARE_ALREADY_EXISTS, HOUSEHOLD_SHARE_DIGEST_MISMATCH, HOUSEHOLD_SHARE_NOT_ACTIVE,
    HOUSEHOLD_SHARE_NOT_FOUND, HOUSEHOLD_SHARE_REVISION_CONFLICT,
    HOUSEHOLD_SHARE_SNAPSHOT_TOO_LARGE, HOUSEHOLD_SHARING_DISABLED,
    HOUSEHOLD_SHARING_PLAN_REQUIRED,
};
pub use household_client::{
    ActivateHouseholdGrantResponse, ClaimHouseholdPairingResponse, CreateHouseholdPairingResponse,
    HouseholdMemberStatus, HouseholdPairingStatusResponse, HouseholdPairingSummaryDto,
    HouseholdShareGrantDto, HouseholdSharingOverviewResponse, HouseholdSnapshotCiphertextDto,
    HouseholdSnapshotEnvelopeResponse, InvalidateHouseholdSnapshotResponse,
    PublishHouseholdSnapshotRequest, PublishHouseholdSnapshotResponse,
    RevokeHouseholdGrantResponse, SendHouseholdWrappedKeyResponse,
    SubmitHouseholdPairingReceiptResponse,
};
pub use household_crypto::{
    compute_household_pairing_receipt, decrypt_household_balance_snapshot,
    derive_household_share_key, encrypt_household_balance_snapshot,
    generate_household_invite_token, parse_household_invite_token, unwrap_household_share_key,
    verify_household_pairing_receipt, wrap_household_share_key, HouseholdInviteToken,
    HouseholdPairingContext, HouseholdSharedAccountSnapshot, HouseholdSnapshotPayload,
    SharedAccountOwnership, SharedAccountValuationStatus, HOUSEHOLD_INVITE_TOKEN_PREFIX,
    HOUSEHOLD_MAX_SHARED_ACCOUNTS, HOUSEHOLD_MAX_SNAPSHOT_CIPHERTEXT_BYTES,
    HOUSEHOLD_SNAPSHOT_FORMAT_VERSION,
};
pub use pairing::{
    ClaimedPairingSession, PolledPairingKeys, PolledPairingSession, StartedPairingSession,
};
pub use time::{normalize_sync_datetime, parse_sync_datetime_to_utc};
pub use trust_reset::{
    clear_staged_trust_reset, has_staged_trust_reset, load_staged_trust_reset,
    promote_staged_trust_reset, reconcile_staged_trust_reset, stage_recoverable_trust_reset,
    StagedRecoverableResetBundle, StagedResetReconciliation, StagedTrustReset,
    StagedTrustResetMeta,
};
pub use types::*;
