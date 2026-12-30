//! What the app shows and allows for brokerages, decided once for every screen.
//!
//! Cloud decides where brokerages are managed (`connect_in`), `evaluate_broker_readiness`
//! decides what this device can do, and `broker_ui_state` turns both into the answers the
//! screens need. Screens display this and must not derive it again from the raw status.

use super::readiness::{
    BrokerConnectIn, BrokerDeletionStatus, BrokerReadiness, BrokerageStatusResponse,
};
use serde::{Deserialize, Serialize};

/// Where this person connects and manages their brokerages.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BrokerManagedIn {
    App,
    Website,
    /// Cloud could not be asked, so neither the app's controls nor website links are offered.
    Unknown,
}

/// What pressing "Connect broker" in the app does.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BrokerConnectAction {
    OpenPortal,
    SetUpTrust,
    SignInAgain,
    /// This device lost its signing key and another trusted device can pair it again.
    PairAgain,
    /// This device lost its signing key and there is no other trusted device to pair with.
    Reset,
    Blocked,
}

/// The one message shown above the brokerages.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BrokerUiMessage {
    None,
    StatusUnavailable,
    Disconnecting,
    DisconnectFailed,
    Upgrade,
    SignInToUpgrade,
    SetUpTrust,
    SigningKeyMissing,
    DeviceRevoked,
    KeyOutdated,
}

/// The security upgrade prompt shown once per launch.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BrokerLaunchPrompt {
    None,
    Optional,
    Required,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BrokerUiState {
    pub managed_in: BrokerManagedIn,
    /// Applies when `managed_in` is `App`.
    pub connect_action: BrokerConnectAction,
    /// Reconnect, disconnect and per-account sync. Applies when `managed_in` is `App`.
    pub can_manage_connections: bool,
    pub message: BrokerUiMessage,
    /// Brokerages stop syncing until the message is dealt with.
    pub message_required: bool,
    pub launch_prompt: BrokerLaunchPrompt,
    pub needs_attention: bool,
}

pub fn broker_ui_state(
    readiness: &BrokerReadiness,
    status: Option<&BrokerageStatusResponse>,
) -> BrokerUiState {
    let managed_in = match status.map(|s| s.connect_in) {
        Some(BrokerConnectIn::App) => BrokerManagedIn::App,
        Some(BrokerConnectIn::Website) => BrokerManagedIn::Website,
        None => BrokerManagedIn::Unknown,
    };
    let vault_schema_version = status.map(|s| s.vault_schema_version);
    // Someone who has never connected a brokerage has nothing to upgrade: they are guided when
    // they press Connect instead.
    let first_connection = vault_schema_version == Some(0);

    let blocked = BrokerUiState {
        managed_in,
        connect_action: BrokerConnectAction::Blocked,
        can_manage_connections: false,
        message: BrokerUiMessage::None,
        message_required: false,
        launch_prompt: BrokerLaunchPrompt::None,
        needs_attention: false,
    };
    let attention = |message, required| BrokerUiState {
        message,
        message_required: required,
        needs_attention: true,
        ..blocked
    };
    let prompt = |required| {
        if required {
            BrokerLaunchPrompt::Required
        } else {
            BrokerLaunchPrompt::Optional
        }
    };

    match *readiness {
        // Without a plan the portal request itself is refused with a clear reason.
        BrokerReadiness::Ready { .. }
        | BrokerReadiness::Unconfigured
        | BrokerReadiness::PlanUnavailable => BrokerUiState {
            connect_action: BrokerConnectAction::OpenPortal,
            can_manage_connections: true,
            ..blocked
        },
        BrokerReadiness::PendingDeletion { status } => attention(
            if status == BrokerDeletionStatus::Failed {
                BrokerUiMessage::DisconnectFailed
            } else {
                BrokerUiMessage::Disconnecting
            },
            false,
        ),
        BrokerReadiness::TrustRequired { .. } if first_connection => BrokerUiState {
            connect_action: BrokerConnectAction::SetUpTrust,
            ..blocked
        },
        BrokerReadiness::TrustRequired {
            mandatory,
            active_connection_count,
            ..
        } => {
            let connect_action = BrokerConnectAction::SetUpTrust;
            if !mandatory && active_connection_count == 0 {
                return BrokerUiState {
                    connect_action,
                    ..blocked
                };
            }
            BrokerUiState {
                connect_action,
                launch_prompt: if vault_schema_version == Some(1) {
                    prompt(mandatory)
                } else {
                    BrokerLaunchPrompt::None
                },
                ..attention(BrokerUiMessage::SetUpTrust, mandatory)
            }
        }
        BrokerReadiness::RecentAuthRequired { .. } if first_connection => BrokerUiState {
            connect_action: BrokerConnectAction::SignInAgain,
            ..blocked
        },
        BrokerReadiness::RecentAuthRequired { mandatory, .. } => BrokerUiState {
            connect_action: BrokerConnectAction::SignInAgain,
            launch_prompt: prompt(mandatory),
            ..attention(BrokerUiMessage::SignInToUpgrade, mandatory)
        },
        BrokerReadiness::UpgradeAvailable { mandatory, .. } => BrokerUiState {
            launch_prompt: prompt(mandatory),
            ..attention(BrokerUiMessage::Upgrade, mandatory)
        },
        BrokerReadiness::SigningKeyMissing { can_pair_again } => BrokerUiState {
            connect_action: if can_pair_again {
                BrokerConnectAction::PairAgain
            } else {
                BrokerConnectAction::Reset
            },
            ..attention(
                BrokerUiMessage::SigningKeyMissing,
                managed_in == BrokerManagedIn::App,
            )
        },
        BrokerReadiness::RootEpochMismatch { .. } => attention(BrokerUiMessage::KeyOutdated, true),
        BrokerReadiness::DeviceRevoked => attention(BrokerUiMessage::DeviceRevoked, true),
        BrokerReadiness::Offline | BrokerReadiness::ProviderFailure { .. } => BrokerUiState {
            message: BrokerUiMessage::StatusUnavailable,
            ..blocked
        },
    }
}

#[cfg(test)]
mod tests {
    use super::super::readiness::{
        evaluate_broker_readiness, readiness_from_error, BrokerStatusDevice,
        LocalDeviceTrustSnapshot,
    };
    use super::*;
    use BrokerConnectAction as Connect;
    use BrokerLaunchPrompt as Prompt;
    use BrokerManagedIn::{App, Unknown, Website};
    use BrokerUiMessage as Message;

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Rollout {
        Off,
        Optional,
        Required,
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Device {
        /// Never set up.
        New,
        Trusted,
        /// Trusted by an older app version, before devices had signing keys.
        TrustedNoKeyYet,
        KeyLost {
            other_devices: i32,
        },
        Revoked,
        OldEpoch,
    }

    const DEVICES: [Device; 7] = [
        Device::New,
        Device::Trusted,
        Device::TrustedNoKeyYet,
        Device::KeyLost { other_devices: 1 },
        Device::KeyLost { other_devices: 0 },
        Device::Revoked,
        Device::OldEpoch,
    ];
    const ROLLOUTS: [Rollout; 3] = [Rollout::Off, Rollout::Optional, Rollout::Required];
    const DELETIONS: [BrokerDeletionStatus; 5] = [
        BrokerDeletionStatus::None,
        BrokerDeletionStatus::Pending,
        BrokerDeletionStatus::Requested,
        BrokerDeletionStatus::Confirmed,
        BrokerDeletionStatus::Failed,
    ];

    /// Mirrors the rule Cloud applies, covered by its own test there.
    fn cloud_connect_in(vault: u8, rollout: Rollout) -> BrokerConnectIn {
        match (vault, rollout) {
            (2, _) | (_, Rollout::Required) | (0, Rollout::Optional) => BrokerConnectIn::App,
            _ => BrokerConnectIn::Website,
        }
    }

    fn evaluate(
        vault: u8,
        rollout: Rollout,
        device: Device,
        recent_auth_valid: bool,
        deletion_status: BrokerDeletionStatus,
    ) -> BrokerUiState {
        let other_devices = match device {
            Device::KeyLost { other_devices } => other_devices,
            _ => 1,
        };
        let status = BrokerageStatusResponse {
            connect_in: cloud_connect_in(vault, rollout),
            vault_schema_version: vault,
            vault_v2_enabled: rollout != Rollout::Off,
            vault_v2_required: rollout == Rollout::Required,
            upgrade_eligible: vault == 1 && rollout != Rollout::Off,
            current_root_epoch: 2,
            e2ee_enabled: true,
            trusted_device_count: other_devices + 1,
            broker_plan_active: true,
            active_connection_count: i32::from(vault > 0),
            deletion_status,
            recent_auth_valid,
            device: (device != Device::New).then(|| BrokerStatusDevice {
                trusted: device != Device::Revoked,
                signing_key_bound: device != Device::TrustedNoKeyYet,
                signing_key_id: None,
                trusted_key_version: Some(2),
            }),
            destructive_reset_confirmation: None,
        };
        let local = if device == Device::New {
            LocalDeviceTrustSnapshot::default()
        } else {
            LocalDeviceTrustSnapshot {
                device_id: Some("device-1".to_string()),
                has_root_key: true,
                has_signing_key: !matches!(
                    device,
                    Device::TrustedNoKeyYet | Device::KeyLost { .. }
                ),
                local_key_version: Some(if device == Device::OldEpoch { 1 } else { 2 }),
                has_staged_trust_reset: false,
            }
        };
        broker_ui_state(&evaluate_broker_readiness(&status, &local), Some(&status))
    }

    /// Every combination of vault, rollout and device, signed in recently or not, with nothing
    /// being disconnected. Columns: where, connect, message, required, prompt, attention.
    #[allow(clippy::type_complexity)]
    fn expected(
        vault: u8,
        rollout: Rollout,
        device: Device,
        recent_auth: bool,
    ) -> (BrokerManagedIn, Connect, Message, bool, Prompt, bool) {
        let required = rollout == Rollout::Required;
        let prompt = if required {
            Prompt::Required
        } else {
            Prompt::Optional
        };
        let reset_or_pair = |other_devices| {
            if other_devices > 0 {
                Connect::PairAgain
            } else {
                Connect::Reset
            }
        };
        match (vault, rollout, device, recent_auth) {
            // v2 not rolled out: v1 and new users stay on the website, whatever the device.
            (0 | 1, Rollout::Off, _, _) => (
                Website,
                Connect::OpenPortal,
                Message::None,
                false,
                Prompt::None,
                false,
            ),

            // First brokerage: no warnings, guided by the Connect button.
            (0, _, Device::New, _) | (0, _, Device::TrustedNoKeyYet, true) => (
                App,
                Connect::SetUpTrust,
                Message::None,
                false,
                Prompt::None,
                false,
            ),
            (0, _, Device::TrustedNoKeyYet, false) => (
                App,
                Connect::SignInAgain,
                Message::None,
                false,
                Prompt::None,
                false,
            ),
            (0 | 2, _, Device::Trusted, _) => (
                App,
                Connect::OpenPortal,
                Message::None,
                false,
                Prompt::None,
                false,
            ),

            // v1 with v2 rolled out: offered while optional, needed once required.
            (1, _, Device::New, _) | (1, _, Device::TrustedNoKeyYet, true) => (
                if required { App } else { Website },
                Connect::SetUpTrust,
                Message::SetUpTrust,
                required,
                prompt,
                true,
            ),
            (1, _, Device::Trusted | Device::TrustedNoKeyYet, false) => (
                if required { App } else { Website },
                Connect::SignInAgain,
                Message::SignInToUpgrade,
                required,
                prompt,
                true,
            ),
            (1, _, Device::Trusted, true) => (
                if required { App } else { Website },
                Connect::Blocked,
                Message::Upgrade,
                required,
                prompt,
                true,
            ),

            (2, _, Device::New, _) | (2, _, Device::TrustedNoKeyYet, true) => (
                App,
                Connect::SetUpTrust,
                Message::SetUpTrust,
                true,
                Prompt::None,
                true,
            ),
            (2, _, Device::TrustedNoKeyYet, false) => (
                App,
                Connect::SignInAgain,
                Message::SignInToUpgrade,
                true,
                Prompt::Required,
                true,
            ),

            // Broken devices, for every vault once v2 is rolled out.
            (_, _, Device::KeyLost { other_devices }, _) => {
                let managed_in = if vault == 1 && !required {
                    Website
                } else {
                    App
                };
                (
                    managed_in,
                    reset_or_pair(other_devices),
                    Message::SigningKeyMissing,
                    managed_in == App,
                    Prompt::None,
                    true,
                )
            }
            (_, _, Device::Revoked | Device::OldEpoch, _) => (
                if vault == 1 && !required {
                    Website
                } else {
                    App
                },
                Connect::Blocked,
                if device == Device::Revoked {
                    Message::DeviceRevoked
                } else {
                    Message::KeyOutdated
                },
                true,
                Prompt::None,
                true,
            ),
            _ => unreachable!("vault versions are 0, 1 and 2"),
        }
    }

    #[test]
    fn every_combination_has_one_answer() {
        for vault in 0..=2 {
            for rollout in ROLLOUTS {
                for device in DEVICES {
                    for recent_auth in [true, false] {
                        for deletion in DELETIONS {
                            let case = format!(
                                "vault {vault}, {rollout:?}, {device:?}, recent auth {recent_auth}, deletion {deletion:?}"
                            );
                            let ui = evaluate(vault, rollout, device, recent_auth, deletion);
                            let (managed_in, connect, message, required, prompt, attention) =
                                expected(vault, rollout, device, recent_auth);
                            assert_eq!(ui.managed_in, managed_in, "{case}");

                            // An unfinished disconnection comes before everything else.
                            if deletion.is_blocking() {
                                let message = if deletion == BrokerDeletionStatus::Failed {
                                    Message::DisconnectFailed
                                } else {
                                    Message::Disconnecting
                                };
                                assert_eq!(ui.message, message, "{case}");
                                assert_eq!(ui.connect_action, Connect::Blocked, "{case}");
                                assert_eq!(ui.launch_prompt, Prompt::None, "{case}");
                                assert!(!ui.can_manage_connections, "{case}");
                                assert!(ui.needs_attention, "{case}");
                                continue;
                            }

                            assert_eq!(ui.connect_action, connect, "{case}");
                            assert_eq!(ui.message, message, "{case}");
                            assert_eq!(ui.message_required, required, "{case}");
                            assert_eq!(ui.launch_prompt, prompt, "{case}");
                            assert_eq!(ui.needs_attention, attention, "{case}");
                            assert_eq!(
                                ui.can_manage_connections,
                                connect == Connect::OpenPortal,
                                "{case}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn offers_nothing_when_cloud_could_not_be_asked() {
        for error in [
            "Request failed: dns error",
            "API error 500: something broke",
            "missing field `connect_in`",
        ] {
            let ui = broker_ui_state(&readiness_from_error(error), None);
            assert_eq!(ui.managed_in, Unknown, "{error}");
            assert_eq!(ui.connect_action, Connect::Blocked, "{error}");
            assert_eq!(ui.message, Message::StatusUnavailable, "{error}");
            assert!(!ui.can_manage_connections, "{error}");
            assert!(!ui.needs_attention, "{error}");
        }
    }

    #[test]
    fn serializes_for_the_frontend() {
        let ui = evaluate(
            2,
            Rollout::Optional,
            Device::KeyLost { other_devices: 1 },
            true,
            BrokerDeletionStatus::None,
        );
        assert_eq!(
            serde_json::to_value(ui).unwrap(),
            serde_json::json!({
                "managedIn": "app",
                "connectAction": "pair_again",
                "canManageConnections": false,
                "message": "signing_key_missing",
                "messageRequired": true,
                "launchPrompt": "none",
                "needsAttention": true,
            })
        );
    }
}
