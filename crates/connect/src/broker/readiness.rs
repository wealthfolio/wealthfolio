//! Brokerage Vault v2 status DTOs, readiness state machine, and fail-closed routing rules.
//!
//! `GET /api/v1/brokerage/status` returns strictly non-secret owner metadata without
//! requiring device trust, an active broker plan, or a replay nonce. This module turns
//! that server state + local `SecretStore` snapshot into a single typed `BrokerReadiness`
//! value that both desktop (Tauri) and web/headless (Axum) runtimes share.

use super::ui_state::BrokerUiState;
use serde::{Deserialize, Serialize};
use wealthfolio_core::secrets::SecretStore;
use wealthfolio_device_sync::read_sync_identity_status;
use wealthfolio_device_sync::signing::load_device_signing_key;
use wealthfolio_device_sync::trust_reset::has_staged_trust_reset;

/// Durable brokerage provider deletion lifecycle status reported by Cloud.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum BrokerDeletionStatus {
    #[default]
    None,
    Pending,
    Requested,
    Confirmed,
    Failed,
}

impl BrokerDeletionStatus {
    pub fn is_blocking(self) -> bool {
        matches!(self, Self::Pending | Self::Requested | Self::Failed)
    }
}

/// Server-reported status for the calling device (`x-wf-device-id`), if supplied.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BrokerStatusDevice {
    pub trusted: bool,
    pub signing_key_bound: bool,
    pub signing_key_id: Option<String>,
    pub trusted_key_version: Option<i32>,
}

/// Vault identity snapshot required to confirm a destructive trust reset.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DestructiveResetConfirmation {
    pub expected_vault_id: String,
    pub expected_root_epoch: i32,
    pub expected_vault_revision: i32,
}

/// Where Cloud says this person connects and manages their brokerages.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BrokerConnectIn {
    App,
    Website,
}

/// Response payload from `GET /api/v1/brokerage/status`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BrokerageStatusResponse {
    pub connect_in: BrokerConnectIn,
    pub vault_schema_version: u8,
    pub vault_v2_enabled: bool,
    /// Optional mandatory cutoff flag (defaults to `false` until Cloud enables enforcement).
    #[serde(default)]
    pub vault_v2_required: bool,
    pub upgrade_eligible: bool,
    pub current_root_epoch: i32,
    pub e2ee_enabled: bool,
    pub trusted_device_count: i32,
    pub broker_plan_active: bool,
    pub active_connection_count: i32,
    pub deletion_status: BrokerDeletionStatus,
    pub recent_auth_valid: bool,
    pub device: Option<BrokerStatusDevice>,
    pub destructive_reset_confirmation: Option<DestructiveResetConfirmation>,
}

/// Response from `POST /api/v1/brokerage/upgrade-vault`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UpgradeVaultResponse {
    pub status: String,
    pub root_epoch: i32,
    pub revision: i32,
}

/// Input for creating a Connect or Reconnect brokerage portal session.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CreateBrokerPortalRequest {
    #[serde(default)]
    pub broker_slug: Option<String>,
    #[serde(default)]
    pub reconnect_authorization_id: Option<String>,
    #[serde(default)]
    pub dark_mode: Option<bool>,
    #[serde(default)]
    pub redirect_url: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
}

/// Response from `POST /api/v1/brokerage/portal`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CreateBrokerPortalResponse {
    #[serde(alias = "redirect_url")]
    pub redirect_url: String,
    #[serde(default, alias = "session_id")]
    pub session_id: Option<String>,
}

/// Response from `POST /api/v1/brokerage/connections/{authorizationId}/remove`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoveBrokerConnectionResponse {
    pub success: bool,
    #[serde(alias = "authorization_id")]
    pub authorization_id: String,
}

/// Response from `POST /api/v1/brokerage/accounts/{accountId}/preferences`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UpdateAccountPreferencesResponse {
    #[serde(alias = "account_id")]
    pub account_id: String,
    #[serde(alias = "authorization_id")]
    pub authorization_id: String,
    #[serde(alias = "sync_enabled")]
    pub sync_enabled: bool,
}

/// Response from `POST /api/v1/brokerage/disconnect-all`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EmergencyDisconnectResponse {
    pub success: bool,
    #[serde(alias = "deletion_status")]
    pub deletion_status: BrokerDeletionStatus,
}

/// Response from `POST /api/v1/sync/team/keys/reset` (recoverable or destructive mode).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DeviceTrustResetResponse {
    pub success: bool,
    #[serde(alias = "key_version")]
    pub key_version: i32,
    #[serde(default, alias = "reset_at")]
    pub reset_at: Option<String>,
    #[serde(default, alias = "signing_key_id")]
    pub signing_key_id: Option<String>,
    #[serde(default, alias = "broker_deletion_status")]
    pub broker_deletion_status: Option<BrokerDeletionStatus>,
}

/// Reason interactive re-authentication (`< 10 min`) is required.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BrokerRecentAuthReason {
    /// First brokerage on a device that was trusted before devices had signing keys.
    DeviceTrust,
    VaultUpgrade,
    RecoverableTrustReset,
    DestructiveTrustReset,
    EmergencyDisconnect,
}

/// Canonical brokerage readiness state surfaced to desktop and web frontends.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum BrokerReadiness {
    Ready {
        vault_schema_version: u8,
        current_root_epoch: i32,
        active_connection_count: i32,
    },
    Unconfigured,
    TrustRequired {
        mandatory: bool,
        vault_schema_version: u8,
        active_connection_count: i32,
    },
    RecentAuthRequired {
        reason: BrokerRecentAuthReason,
        mandatory: bool,
    },
    UpgradeAvailable {
        mandatory: bool,
        active_connection_count: i32,
    },
    PendingDeletion {
        status: BrokerDeletionStatus,
    },
    RootEpochMismatch {
        local_epoch: Option<i32>,
        server_epoch: i32,
    },
    DeviceRevoked,
    /// Cloud trusts this device but its signing key is gone from local storage. Cloud never
    /// replaces a bound key, so the device has to be unpaired and paired again, or fully reset.
    SigningKeyMissing {
        can_pair_again: bool,
    },
    PlanUnavailable,
    Offline,
    ProviderFailure {
        code: String,
        retryable: bool,
    },
}

/// Combined non-secret readiness response safe to return over Tauri IPC and Axum HTTP.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BrokerReadinessResponse {
    pub readiness: BrokerReadiness,
    pub ui_state: BrokerUiState,
    pub status: Option<BrokerageStatusResponse>,
    pub has_local_device_trust: bool,
    pub has_staged_trust_reset: bool,
    pub silent_upgrade_completed: bool,
    /// Present when this readiness check reconciled and promoted an interrupted
    /// staged recoverable trust reset to a new root key epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub promoted_reset_epoch: Option<i32>,
}

/// Strictly non-secret snapshot of local device trust state read from `SecretStore`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocalDeviceTrustSnapshot {
    pub device_id: Option<String>,
    pub has_root_key: bool,
    pub has_signing_key: bool,
    pub local_key_version: Option<i32>,
    pub has_staged_trust_reset: bool,
}

impl LocalDeviceTrustSnapshot {
    pub fn read_from_store(store: &dyn SecretStore) -> Result<Self, String> {
        let status = read_sync_identity_status(store)?;
        let has_signing_key = load_device_signing_key(store)?.is_some();
        Ok(Self {
            device_id: status.device_id,
            has_root_key: status.has_root_key,
            has_signing_key,
            local_key_version: status.key_version,
            has_staged_trust_reset: has_staged_trust_reset(store),
        })
    }

    pub fn has_complete_local_trust(&self) -> bool {
        self.device_id.is_some() && self.has_root_key && self.has_signing_key
    }
}

/// Returns `true` when this user MUST use the signed `/api/v1/brokerage/*` API and
/// must NEVER fall back to legacy unsigned `GET /api/v1/sync/brokerage/*`.
pub fn should_use_signed_broker_api(status: &BrokerageStatusResponse) -> bool {
    status.connect_in == BrokerConnectIn::App
}

/// Pure, deterministic evaluation of `BrokerReadiness` from Cloud status metadata and
/// local non-secret device trust state.
pub fn evaluate_broker_readiness(
    status: &BrokerageStatusResponse,
    local: &LocalDeviceTrustSnapshot,
) -> BrokerReadiness {
    // 1. Active or failed durable provider deletion blocks normal brokerage operations.
    if status.deletion_status.is_blocking() {
        return BrokerReadiness::PendingDeletion {
            status: status.deletion_status,
        };
    }

    // 2. Plan entitlement gate (metadata in `status` still permits emergency disconnect / reset).
    if !status.broker_plan_active {
        return BrokerReadiness::PlanUnavailable;
    }

    let mandatory = status.vault_v2_required;

    // 3. Evaluate device trust state whenever v2 is active, required, or upgrade-eligible.
    let device_is_enrolled = local.device_id.is_some();
    let server_device = status.device.as_ref();

    // Helper closure for checking whether the local device is revoked, mismatched, or untrusted.
    let check_device_trust = |mandatory_flag: bool| -> Option<BrokerReadiness> {
        if !device_is_enrolled {
            return Some(BrokerReadiness::TrustRequired {
                mandatory: mandatory_flag,
                vault_schema_version: status.vault_schema_version,
                active_connection_count: status.active_connection_count,
            });
        }

        match server_device {
            None => {
                // Local device has a stored device_id, but Cloud no longer recognizes it.
                if local.has_root_key {
                    return Some(BrokerReadiness::DeviceRevoked);
                }
                return Some(BrokerReadiness::TrustRequired {
                    mandatory: mandatory_flag,
                    vault_schema_version: status.vault_schema_version,
                    active_connection_count: status.active_connection_count,
                });
            }
            Some(dev) => {
                if !dev.trusted {
                    if local.has_root_key {
                        return Some(BrokerReadiness::DeviceRevoked);
                    }
                    return Some(BrokerReadiness::TrustRequired {
                        mandatory: mandatory_flag,
                        vault_schema_version: status.vault_schema_version,
                        active_connection_count: status.active_connection_count,
                    });
                }

                if local.has_root_key && !local.has_signing_key && dev.signing_key_bound {
                    return Some(BrokerReadiness::SigningKeyMissing {
                        // The count includes this device, which Cloud still trusts.
                        can_pair_again: status.trusted_device_count > 1,
                    });
                }

                if !local.has_root_key || !local.has_signing_key || !dev.signing_key_bound {
                    // Existing v3.14 trusted device (has root key) whose signing key is not bound yet:
                    // if interactive auth is stale, guide directly to re-authentication instead of
                    // telling the user to set up an already-trusted device.
                    if local.has_root_key && !status.recent_auth_valid {
                        return Some(BrokerReadiness::RecentAuthRequired {
                            reason: if status.vault_schema_version == 0 {
                                BrokerRecentAuthReason::DeviceTrust
                            } else {
                                BrokerRecentAuthReason::VaultUpgrade
                            },
                            mandatory: mandatory_flag,
                        });
                    }
                    return Some(BrokerReadiness::TrustRequired {
                        mandatory: mandatory_flag,
                        vault_schema_version: status.vault_schema_version,
                        active_connection_count: status.active_connection_count,
                    });
                }

                if status.current_root_epoch > 0
                    && local.local_key_version != Some(status.current_root_epoch)
                {
                    return Some(BrokerReadiness::RootEpochMismatch {
                        local_epoch: local.local_key_version,
                        server_epoch: status.current_root_epoch,
                    });
                }
            }
        }
        None
    };

    match status.vault_schema_version {
        // No broker vault provisioned yet, so there is nothing that must be upgraded.
        0 => {
            if should_use_signed_broker_api(status) {
                if let Some(blocker) = check_device_trust(false) {
                    return blocker;
                }
            }
            BrokerReadiness::Unconfigured
        }

        // Legacy v1 vault.
        1 => {
            if !status.upgrade_eligible && !mandatory {
                // Rollout flag is off and cutoff is not enforced: legacy coexistence continues.
                return BrokerReadiness::Ready {
                    vault_schema_version: 1,
                    current_root_epoch: status.current_root_epoch,
                    active_connection_count: status.active_connection_count,
                };
            }

            if let Some(blocker) = check_device_trust(mandatory) {
                return blocker;
            }

            if !status.recent_auth_valid {
                return BrokerReadiness::RecentAuthRequired {
                    reason: BrokerRecentAuthReason::VaultUpgrade,
                    mandatory,
                };
            }

            BrokerReadiness::UpgradeAvailable {
                mandatory,
                active_connection_count: status.active_connection_count,
            }
        }

        // Vault v2 active.
        _ => {
            if let Some(blocker) = check_device_trust(true) {
                return blocker;
            }
            BrokerReadiness::Ready {
                vault_schema_version: status.vault_schema_version,
                current_root_epoch: status.current_root_epoch,
                active_connection_count: status.active_connection_count,
            }
        }
    }
}

/// Extract a known brokerage/device-trust control code from a formatted Cloud error string.
pub fn classify_broker_error_code(message: &str) -> Option<&'static str> {
    const KNOWN_CODES: &[&str] = &[
        "BROKER_VAULT_V2_REQUIRED",
        "BROKER_VAULT_V2_DISABLED",
        "BROKER_VAULT_RESET_REQUIRED",
        "BROKER_VAULT_RECOVERY_REQUIRED",
        "BROKER_DELETION_PENDING",
        "BROKER_DELETION_FAILED",
        "RECENT_AUTH_REQUIRED",
        "ROOT_EPOCH_MISMATCH",
        "DEVICE_REVOKED",
        "DEVICE_NOT_TRUSTED",
        "DEVICE_SIGNATURE_REQUIRED",
        "DEVICE_SIGNATURE_INVALID",
        "DEVICE_SIGNATURE_EXPIRED",
        "DEVICE_SIGNATURE_REPLAYED",
        "VAULT_UNLOCK_KEY_REQUIRED",
        "VAULT_UNLOCK_KEY_INVALID",
        "VAULT_DECRYPT_FAILED",
        "VAULT_CONFLICT",
        "IDEMPOTENCY_KEY_CONFLICT",
        "PLAN_UPGRADE_REQUIRED",
        "SUBSCRIPTION_REQUIRED",
    ];
    for code in KNOWN_CODES {
        if message.contains(code) {
            return Some(code);
        }
    }
    if crate::is_subscription_denial(message) {
        return Some("SUBSCRIPTION_REQUIRED");
    }
    None
}

/// Returns `true` when an automatic background sync or post-login bootstrap should pause
/// cleanly without retrying in a loop or showing an alarmist error toast.
pub fn is_quiet_broker_pause_error(message: &str) -> bool {
    matches!(
        classify_broker_error_code(message),
        Some(
            "BROKER_VAULT_V2_REQUIRED"
                | "RECENT_AUTH_REQUIRED"
                | "DEVICE_NOT_TRUSTED"
                | "DEVICE_SIGNATURE_REQUIRED"
                | "DEVICE_REVOKED"
                | "ROOT_EPOCH_MISMATCH"
                | "BROKER_DELETION_PENDING"
                | "BROKER_DELETION_FAILED"
                | "BROKER_VAULT_RECOVERY_REQUIRED"
                | "PLAN_UPGRADE_REQUIRED"
                | "SUBSCRIPTION_REQUIRED"
        )
    )
}

/// Convert a Cloud error from a brokerage request into a `BrokerReadiness` state when
/// `GET /api/v1/brokerage/status` itself fails or a direct operation hits a terminal gate.
pub fn readiness_from_error(message: &str) -> BrokerReadiness {
    match classify_broker_error_code(message) {
        Some("BROKER_VAULT_V2_REQUIRED") => BrokerReadiness::UpgradeAvailable {
            mandatory: true,
            active_connection_count: 0,
        },
        Some("RECENT_AUTH_REQUIRED") => BrokerReadiness::RecentAuthRequired {
            reason: BrokerRecentAuthReason::VaultUpgrade,
            mandatory: false,
        },
        Some("DEVICE_REVOKED") => BrokerReadiness::DeviceRevoked,
        Some("DEVICE_NOT_TRUSTED" | "DEVICE_SIGNATURE_REQUIRED") => {
            BrokerReadiness::TrustRequired {
                mandatory: true,
                vault_schema_version: 2,
                active_connection_count: 0,
            }
        }
        Some("ROOT_EPOCH_MISMATCH") => BrokerReadiness::RootEpochMismatch {
            local_epoch: None,
            server_epoch: 0,
        },
        Some("BROKER_DELETION_PENDING") => BrokerReadiness::PendingDeletion {
            status: BrokerDeletionStatus::Pending,
        },
        Some("BROKER_DELETION_FAILED") => BrokerReadiness::PendingDeletion {
            status: BrokerDeletionStatus::Failed,
        },
        Some("PLAN_UPGRADE_REQUIRED" | "SUBSCRIPTION_REQUIRED") => BrokerReadiness::PlanUnavailable,
        Some(code) => BrokerReadiness::ProviderFailure {
            code: code.to_string(),
            retryable: matches!(
                code,
                "VAULT_CONFLICT" | "DEVICE_SIGNATURE_EXPIRED" | "DEVICE_SIGNATURE_REPLAYED"
            ),
        },
        None => {
            if message.contains("Request failed:")
                || message.contains("dns error")
                || message.contains("timed out")
                || message.contains("connection")
            {
                BrokerReadiness::Offline
            } else {
                BrokerReadiness::ProviderFailure {
                    code: "BROKER_UNAVAILABLE".to_string(),
                    retryable: true,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_status() -> BrokerageStatusResponse {
        BrokerageStatusResponse {
            connect_in: BrokerConnectIn::App,
            vault_schema_version: 2,
            vault_v2_enabled: true,
            vault_v2_required: false,
            upgrade_eligible: false,
            current_root_epoch: 2,
            e2ee_enabled: true,
            trusted_device_count: 1,
            broker_plan_active: true,
            active_connection_count: 2,
            deletion_status: BrokerDeletionStatus::None,
            recent_auth_valid: true,
            device: Some(BrokerStatusDevice {
                trusted: true,
                signing_key_bound: true,
                signing_key_id: Some("key-id-1".to_string()),
                trusted_key_version: Some(2),
            }),
            destructive_reset_confirmation: None,
        }
    }

    fn trusted_local(epoch: i32) -> LocalDeviceTrustSnapshot {
        LocalDeviceTrustSnapshot {
            device_id: Some("bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb".to_string()),
            has_root_key: true,
            has_signing_key: true,
            local_key_version: Some(epoch),
            has_staged_trust_reset: false,
        }
    }

    #[test]
    fn legacy_v1_user_coexists_when_rollout_disabled() {
        let mut status = base_status();
        status.connect_in = BrokerConnectIn::Website;
        status.vault_schema_version = 1;
        status.vault_v2_enabled = false;
        status.upgrade_eligible = false;
        status.vault_v2_required = false;
        status.device = None;

        let local = LocalDeviceTrustSnapshot::default();
        assert!(!should_use_signed_broker_api(&status));
        assert_eq!(
            evaluate_broker_readiness(&status, &local),
            BrokerReadiness::Ready {
                vault_schema_version: 1,
                current_root_epoch: 2,
                active_connection_count: 2,
            }
        );
    }

    #[test]
    fn v1_upgrade_eligible_with_fresh_auth_allows_silent_upgrade() {
        let mut status = base_status();
        status.connect_in = BrokerConnectIn::Website;
        status.vault_schema_version = 1;
        status.upgrade_eligible = true;
        status.recent_auth_valid = true;

        assert_eq!(
            evaluate_broker_readiness(&status, &trusted_local(2)),
            BrokerReadiness::UpgradeAvailable {
                mandatory: false,
                active_connection_count: 2,
            }
        );
    }

    #[test]
    fn v1_upgrade_eligible_with_expired_auth_pauses_cleanly_and_marks_mandatory_on_cutoff() {
        let mut status = base_status();
        status.connect_in = BrokerConnectIn::Website;
        status.vault_schema_version = 1;
        status.upgrade_eligible = true;
        status.recent_auth_valid = false;
        status.vault_v2_required = false;

        assert_eq!(
            evaluate_broker_readiness(&status, &trusted_local(2)),
            BrokerReadiness::RecentAuthRequired {
                reason: BrokerRecentAuthReason::VaultUpgrade,
                mandatory: false,
            }
        );

        status.connect_in = BrokerConnectIn::App;
        status.vault_v2_required = true;
        assert!(should_use_signed_broker_api(&status));
        assert_eq!(
            evaluate_broker_readiness(&status, &trusted_local(2)),
            BrokerReadiness::RecentAuthRequired {
                reason: BrokerRecentAuthReason::VaultUpgrade,
                mandatory: true,
            }
        );
    }

    #[test]
    fn v1_untrusted_device_surfaces_trust_required_with_mandatory_flag() {
        let mut status = base_status();
        status.connect_in = BrokerConnectIn::Website;
        status.vault_schema_version = 1;
        status.upgrade_eligible = true;
        status.device = None;

        let local = LocalDeviceTrustSnapshot::default();
        assert_eq!(
            evaluate_broker_readiness(&status, &local),
            BrokerReadiness::TrustRequired {
                mandatory: false,
                vault_schema_version: 1,
                active_connection_count: 2,
            }
        );

        status.connect_in = BrokerConnectIn::App;
        status.vault_v2_required = true;
        assert_eq!(
            evaluate_broker_readiness(&status, &local),
            BrokerReadiness::TrustRequired {
                mandatory: true,
                vault_schema_version: 1,
                active_connection_count: 2,
            }
        );
    }

    #[test]
    fn existing_trusted_device_without_signing_key_and_stale_auth_requests_reauth() {
        let mut status = base_status();
        status.connect_in = BrokerConnectIn::Website;
        status.vault_schema_version = 1;
        status.upgrade_eligible = true;
        status.recent_auth_valid = false;
        status.device = Some(BrokerStatusDevice {
            trusted: true,
            signing_key_bound: false,
            signing_key_id: None,
            trusted_key_version: Some(2),
        });

        let mut local = trusted_local(2);
        local.has_signing_key = false;

        assert_eq!(
            evaluate_broker_readiness(&status, &local),
            BrokerReadiness::RecentAuthRequired {
                reason: BrokerRecentAuthReason::VaultUpgrade,
                mandatory: false,
            }
        );

        status.connect_in = BrokerConnectIn::App;
        status.vault_v2_required = true;
        assert_eq!(
            evaluate_broker_readiness(&status, &local),
            BrokerReadiness::RecentAuthRequired {
                reason: BrokerRecentAuthReason::VaultUpgrade,
                mandatory: true,
            }
        );
    }

    #[test]
    fn v2_detects_revoked_device_epoch_mismatch_and_pending_deletion() {
        let mut status = base_status();
        assert!(should_use_signed_broker_api(&status));
        assert_eq!(
            evaluate_broker_readiness(&status, &trusted_local(2)),
            BrokerReadiness::Ready {
                vault_schema_version: 2,
                current_root_epoch: 2,
                active_connection_count: 2,
            }
        );

        // Epoch mismatch
        assert_eq!(
            evaluate_broker_readiness(&status, &trusted_local(1)),
            BrokerReadiness::RootEpochMismatch {
                local_epoch: Some(1),
                server_epoch: 2,
            }
        );

        // Revoked device
        status.device = Some(BrokerStatusDevice {
            trusted: false,
            signing_key_bound: true,
            signing_key_id: Some("key-id-1".to_string()),
            trusted_key_version: Some(1),
        });
        assert_eq!(
            evaluate_broker_readiness(&status, &trusted_local(2)),
            BrokerReadiness::DeviceRevoked
        );

        // Pending / failed deletion takes highest priority
        status.deletion_status = BrokerDeletionStatus::Failed;
        assert_eq!(
            evaluate_broker_readiness(&status, &trusted_local(2)),
            BrokerReadiness::PendingDeletion {
                status: BrokerDeletionStatus::Failed,
            }
        );
    }

    #[test]
    fn vault_v2_required_defaults_false_when_omitted_by_cloud() {
        let raw = r#"{
            "connect_in": "website",
            "vault_schema_version": 1,
            "vault_v2_enabled": true,
            "upgrade_eligible": true,
            "current_root_epoch": 1,
            "e2ee_enabled": true,
            "trusted_device_count": 1,
            "broker_plan_active": true,
            "active_connection_count": 1,
            "deletion_status": "none",
            "recent_auth_valid": true,
            "device": null,
            "destructive_reset_confirmation": null
        }"#;
        let parsed: BrokerageStatusResponse = serde_json::from_str(raw).unwrap();
        assert!(!parsed.vault_v2_required);
    }

    #[test]
    fn error_403_vault_v2_required_maps_to_mandatory_upgrade_readiness() {
        let readiness = readiness_from_error(
            "API error 403: BROKER_VAULT_V2_REQUIRED: Upgrade required (request_id=r1)",
        );
        assert_eq!(
            readiness,
            BrokerReadiness::UpgradeAvailable {
                mandatory: true,
                active_connection_count: 0,
            }
        );
        assert!(is_quiet_broker_pause_error(
            "API error 403: BROKER_VAULT_V2_REQUIRED: Upgrade required"
        ));
        assert!(is_quiet_broker_pause_error(
            "API error 403: RECENT_AUTH_REQUIRED: Re-auth needed"
        ));
    }
}
