//! Domain and DTO types for encrypted household balance sharing (v1).

use serde::{Deserialize, Serialize};
use wealthfolio_device_sync::{
    HouseholdMemberStatus, SharedAccountOwnership, SharedAccountValuationStatus,
};

pub const HOUSEHOLD_SHARE_CONFIG_KEY_PREFIX: &str = "household_share_config:";
pub const STALE_SNAPSHOT_HOURS: i64 = 48;

/// Format the profile-local `app_settings` key for a publisher's grant selection.
pub fn publisher_config_key(grant_id: &str) -> String {
    format!("{HOUSEHOLD_SHARE_CONFIG_KEY_PREFIX}{}", grant_id.trim())
}

/// Direction of a household balance sharing grant relative to the current user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HouseholdGrantDirection {
    Outgoing,
    Incoming,
}

/// User-selected local account to share in an outgoing grant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedAccountSelectionInput {
    pub local_account_id: String,
    pub label: String,
    pub ownership: SharedAccountOwnership,
}

/// Persisted profile-local publisher mapping for one shared account.
/// Never synced via Device Sync; only opaque `shared_account_id` is published in snapshots.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublisherAccountConfig {
    pub local_account_id: String,
    pub shared_account_id: String,
    pub label: String,
    pub ownership: SharedAccountOwnership,
}

/// Profile-local publisher configuration for an outgoing grant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublisherGrantConfig {
    pub grant_id: String,
    pub owner_device_id: String,
    pub team_id: String,
    pub owner_user_id: String,
    pub recipient_user_id: String,
    pub accounts: Vec<PublisherAccountConfig>,
    #[serde(default)]
    pub pending_invalidation: bool,
    #[serde(default)]
    pub last_published_revision: i64,
}

/// Active local account eligible to be selected for household balance sharing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EligibleShareAccountDto {
    pub id: String,
    pub name: String,
    pub account_type: String,
    pub currency: String,
    pub group: Option<String>,
    pub is_broker_connected: bool,
    pub suggested_from_legacy: bool,
    pub current_net_value: Option<String>,
    pub valuation_status: SharedAccountValuationStatus,
    pub valued_at: String,
    pub source_as_of: Option<String>,
}

/// Returned when the owner starts partner pairing for an outgoing share.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HouseholdPairingStartResult {
    pub grant_id: String,
    pub session_id: String,
    pub invite_token: String,
    pub expires_at: String,
    pub recipient_name: Option<String>,
    pub recipient_email: Option<String>,
}

/// Returned when the recipient claims an out-of-band pairing token.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HouseholdPairingClaimResult {
    pub grant_id: String,
    pub session_id: String,
    pub owner_user_id: String,
    pub owner_name: Option<String>,
    pub owner_email: Option<String>,
    pub status: String,
    pub expires_at: String,
}

/// Returned when polling a pairing session from either side.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HouseholdPairingPollResult {
    pub grant_id: String,
    pub session_id: String,
    pub status: String,
    pub grant_state: String,
    pub activated: bool,
    pub peer_name: Option<String>,
    pub peer_email: Option<String>,
    pub peer_device_name: Option<String>,
    pub peer_device_platform: Option<String>,
    pub expires_at: String,
}

/// Decrypted shared account row rendered in Shared Net Worth (in memory only).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HouseholdConvertedAccountView {
    pub grant_id: String,
    pub direction: HouseholdGrantDirection,
    pub owner_user_id: String,
    pub owner_name: Option<String>,
    pub shared_account_id: String,
    pub label: String,
    pub account_type: String,
    pub ownership: SharedAccountOwnership,
    pub currency: String,
    pub native_net_value: Option<String>,
    pub converted_net_value: Option<String>,
    pub display_currency: String,
    pub fx_unavailable: bool,
    pub valuation_status: SharedAccountValuationStatus,
    pub valued_at: String,
    pub source_as_of: Option<String>,
    pub is_stale: bool,
}

/// Status and decrypted accounts for a single directional grant.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HouseholdGrantView {
    pub grant_id: String,
    pub direction: HouseholdGrantDirection,
    pub state: String,
    pub peer_user_id: String,
    pub peer_name: Option<String>,
    pub peer_email: Option<String>,
    pub is_current_device_bound: bool,
    pub current_revision: i64,
    pub has_snapshot: bool,
    pub last_published_at: Option<String>,
    pub is_stale: bool,
    pub awaiting_first_publish: bool,
    pub missing_key: bool,
    pub decryption_error: Option<String>,
    pub configured_accounts: Vec<PublisherAccountConfig>,
    pub accounts: Vec<HouseholdConvertedAccountView>,
    pub pairing_session_id: Option<String>,
    pub pairing_status: Option<String>,
    pub pairing_expires_at: Option<String>,
}

/// Top-level in-memory Shared Net Worth & household sharing overview.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HouseholdSharedNetWorthView {
    pub enabled: bool,
    pub eligible_plan: bool,
    pub household_id: String,
    pub current_user_id: String,
    pub current_device_id: Option<String>,
    pub is_device_trusted: bool,
    pub display_currency: String,
    pub total_shared_net_worth: Option<String>,
    pub own_shared_subtotal: Option<String>,
    pub partner_shared_subtotal: Option<String>,
    pub joint_shared_subtotal: Option<String>,
    pub has_partial_values: bool,
    pub has_missing_fx: bool,
    pub members: Vec<HouseholdMemberStatus>,
    pub outgoing_grants: Vec<HouseholdGrantView>,
    pub incoming_grants: Vec<HouseholdGrantView>,
    pub eligible_accounts: Vec<EligibleShareAccountDto>,
}

/// Result of publishing or updating shared accounts on an outgoing grant.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishHouseholdBalancesResult {
    pub grant_id: String,
    pub revision: i64,
    pub published_at: String,
    pub account_count: usize,
}
