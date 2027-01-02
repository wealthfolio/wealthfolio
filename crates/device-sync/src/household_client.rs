//! Cloud API client methods for directional encrypted household balance sharing
//! (`/api/v1/household-shares/*`).

use reqwest::Method;
use serde::{Deserialize, Serialize};

use crate::client::DeviceSyncClient;
use crate::error::Result;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HouseholdMemberStatus {
    pub id: String,
    pub full_name: Option<String>,
    pub email: Option<String>,
    pub avatar_url: Option<String>,
    pub team_role: Option<String>,
    pub is_current_user: bool,
    pub has_trusted_device: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HouseholdPairingSummaryDto {
    pub session_id: String,
    pub status: String,
    pub expires_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HouseholdShareGrantDto {
    pub id: String,
    pub team_id: String,
    pub owner_user_id: String,
    pub recipient_user_id: String,
    pub owner_device_id: Option<String>,
    pub recipient_device_id: Option<String>,
    pub owner_name: Option<String>,
    pub owner_email: Option<String>,
    pub recipient_name: Option<String>,
    pub recipient_email: Option<String>,
    pub state: String,
    pub current_revision: i64,
    pub activated_at: Option<String>,
    pub revoked_at: Option<String>,
    pub revoked_reason: Option<String>,
    pub has_snapshot: bool,
    pub last_published_at: Option<String>,
    pub is_current_device_bound: bool,
    pub pairing: Option<HouseholdPairingSummaryDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HouseholdSharingOverviewResponse {
    pub enabled: bool,
    pub eligible_plan: bool,
    pub household_id: String,
    pub current_user_id: String,
    pub members: Vec<HouseholdMemberStatus>,
    pub outgoing: Vec<HouseholdShareGrantDto>,
    pub incoming: Vec<HouseholdShareGrantDto>,
    pub legacy_shared_broker_account_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct CreateHouseholdPairingBody<'a> {
    recipient_user_id: &'a str,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateHouseholdPairingResponse {
    pub grant_id: String,
    pub session_id: String,
    pub team_id: String,
    pub owner_user_id: String,
    pub recipient_user_id: String,
    pub owner_device_id: String,
    pub recipient_name: Option<String>,
    pub recipient_email: Option<String>,
    pub status: String,
    pub expires_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaimHouseholdPairingResponse {
    pub grant_id: String,
    pub session_id: String,
    pub team_id: String,
    pub owner_user_id: String,
    pub recipient_user_id: String,
    pub owner_device_id: String,
    pub recipient_device_id: String,
    pub owner_name: Option<String>,
    pub owner_email: Option<String>,
    pub status: String,
    pub expires_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HouseholdPairingStatusResponse {
    pub grant_id: String,
    pub session_id: String,
    pub team_id: String,
    pub owner_user_id: String,
    pub recipient_user_id: String,
    pub owner_device_id: String,
    pub recipient_device_id: Option<String>,
    pub grant_state: String,
    pub status: String,
    pub expires_at: String,
    pub peer_name: Option<String>,
    pub peer_email: Option<String>,
    pub peer_device_name: Option<String>,
    pub peer_device_platform: Option<String>,
    pub wrapped_share_key_base64: Option<String>,
    pub recipient_receipt_base64: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct SendHouseholdWrappedKeyBody<'a> {
    wrapped_share_key_base64: &'a str,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendHouseholdWrappedKeyResponse {
    pub session_id: String,
    pub grant_id: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct SubmitHouseholdPairingReceiptBody<'a> {
    receipt_base64: &'a str,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubmitHouseholdPairingReceiptResponse {
    pub session_id: String,
    pub grant_id: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivateHouseholdGrantResponse {
    pub grant_id: String,
    pub state: String,
    pub current_revision: i64,
    pub activated_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HouseholdSnapshotCiphertextDto {
    pub format_version: u32,
    pub revision: i64,
    pub ciphertext_base64: String,
    pub ciphertext_digest: String,
    pub published_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HouseholdSnapshotEnvelopeResponse {
    pub grant_id: String,
    pub team_id: String,
    pub owner_user_id: String,
    pub recipient_user_id: String,
    pub state: String,
    pub current_revision: i64,
    pub snapshot: Option<HouseholdSnapshotCiphertextDto>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishHouseholdSnapshotRequest {
    pub expected_revision: i64,
    pub request_id: String,
    pub format_version: u32,
    pub ciphertext_base64: String,
    pub ciphertext_digest: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishHouseholdSnapshotResponse {
    pub grant_id: String,
    pub revision: i64,
    pub published_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InvalidateHouseholdSnapshotResponse {
    pub grant_id: String,
    pub revision: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct RevokeHouseholdGrantBody<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<&'a str>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RevokeHouseholdGrantResponse {
    pub grant_id: String,
    pub state: String,
    pub current_revision: i64,
    pub revoked_at: Option<String>,
}

impl DeviceSyncClient {
    /// `GET /api/v1/household-shares`
    pub async fn get_household_sharing_overview(
        &self,
        token: &str,
        device_id: Option<&str>,
    ) -> Result<HouseholdSharingOverviewResponse> {
        self.send_json_no_body(
            Method::GET,
            "/api/v1/household-shares".to_string(),
            token,
            device_id,
        )
        .await
    }

    /// `POST /api/v1/household-shares/pairings`
    pub async fn create_household_pairing(
        &self,
        token: &str,
        device_id: &str,
        recipient_user_id: &str,
    ) -> Result<CreateHouseholdPairingResponse> {
        self.send_json_body(
            Method::POST,
            "/api/v1/household-shares/pairings".to_string(),
            token,
            Some(device_id),
            &CreateHouseholdPairingBody { recipient_user_id },
        )
        .await
    }

    /// `POST /api/v1/household-shares/pairings/:sessionId/claim`
    pub async fn claim_household_pairing(
        &self,
        token: &str,
        device_id: &str,
        session_id: &str,
    ) -> Result<ClaimHouseholdPairingResponse> {
        self.send_json_no_body(
            Method::POST,
            format!("/api/v1/household-shares/pairings/{session_id}/claim"),
            token,
            Some(device_id),
        )
        .await
    }

    /// `GET /api/v1/household-shares/pairings/:sessionId`
    pub async fn get_household_pairing_status(
        &self,
        token: &str,
        device_id: &str,
        session_id: &str,
    ) -> Result<HouseholdPairingStatusResponse> {
        self.send_json_no_body(
            Method::GET,
            format!("/api/v1/household-shares/pairings/{session_id}"),
            token,
            Some(device_id),
        )
        .await
    }

    /// `POST /api/v1/household-shares/pairings/:sessionId/key`
    pub async fn send_household_wrapped_key(
        &self,
        token: &str,
        device_id: &str,
        session_id: &str,
        wrapped_share_key_base64: &str,
    ) -> Result<SendHouseholdWrappedKeyResponse> {
        self.send_json_body(
            Method::POST,
            format!("/api/v1/household-shares/pairings/{session_id}/key"),
            token,
            Some(device_id),
            &SendHouseholdWrappedKeyBody {
                wrapped_share_key_base64,
            },
        )
        .await
    }

    /// `POST /api/v1/household-shares/pairings/:sessionId/receipt`
    pub async fn submit_household_pairing_receipt(
        &self,
        token: &str,
        device_id: &str,
        session_id: &str,
        receipt_base64: &str,
    ) -> Result<SubmitHouseholdPairingReceiptResponse> {
        self.send_json_body(
            Method::POST,
            format!("/api/v1/household-shares/pairings/{session_id}/receipt"),
            token,
            Some(device_id),
            &SubmitHouseholdPairingReceiptBody { receipt_base64 },
        )
        .await
    }

    /// `POST /api/v1/household-shares/pairings/:sessionId/activate`
    pub async fn activate_household_grant(
        &self,
        token: &str,
        device_id: &str,
        session_id: &str,
    ) -> Result<ActivateHouseholdGrantResponse> {
        self.send_json_no_body(
            Method::POST,
            format!("/api/v1/household-shares/pairings/{session_id}/activate"),
            token,
            Some(device_id),
        )
        .await
    }

    /// `GET /api/v1/household-shares/:grantId/snapshot`
    pub async fn get_household_snapshot(
        &self,
        token: &str,
        device_id: &str,
        grant_id: &str,
    ) -> Result<HouseholdSnapshotEnvelopeResponse> {
        self.send_json_no_body(
            Method::GET,
            format!("/api/v1/household-shares/{grant_id}/snapshot"),
            token,
            Some(device_id),
        )
        .await
    }

    /// `PUT /api/v1/household-shares/:grantId/snapshot`
    pub async fn publish_household_snapshot(
        &self,
        token: &str,
        device_id: &str,
        grant_id: &str,
        request: &PublishHouseholdSnapshotRequest,
    ) -> Result<PublishHouseholdSnapshotResponse> {
        self.send_json_body(
            Method::PUT,
            format!("/api/v1/household-shares/{grant_id}/snapshot"),
            token,
            Some(device_id),
            request,
        )
        .await
    }

    /// `DELETE /api/v1/household-shares/:grantId/snapshot?expectedRevision=...`
    pub async fn invalidate_household_snapshot(
        &self,
        token: &str,
        device_id: &str,
        grant_id: &str,
        expected_revision: i64,
    ) -> Result<InvalidateHouseholdSnapshotResponse> {
        self.send_json_no_body(
            Method::DELETE,
            format!(
                "/api/v1/household-shares/{grant_id}/snapshot?expectedRevision={expected_revision}"
            ),
            token,
            Some(device_id),
        )
        .await
    }

    /// `POST /api/v1/household-shares/:grantId/revoke`
    pub async fn revoke_household_grant(
        &self,
        token: &str,
        device_id: Option<&str>,
        grant_id: &str,
        reason: Option<&str>,
    ) -> Result<RevokeHouseholdGrantResponse> {
        self.send_json_body(
            Method::POST,
            format!("/api/v1/household-shares/{grant_id}/revoke"),
            token,
            device_id,
            &RevokeHouseholdGrantBody { reason },
        )
        .await
    }
}
