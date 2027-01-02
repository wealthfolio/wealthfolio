//! Error types for the device sync crate.

use thiserror::Error;

/// Result type alias for device sync operations.
pub type Result<T> = std::result::Result<T, DeviceSyncError>;

/// Retry policy class for API failures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApiRetryClass {
    Retryable,
    Permanent,
    ReauthRequired,
}

// Known error codes returned by the sync-v2 API.
pub const SYNC_CURSOR_TOO_OLD: &str = "SYNC_CURSOR_TOO_OLD";
/// The next change comes from a newer app; this one must update to read on.
pub const SYNC_UPDATE_REQUIRED: &str = "SYNC_UPDATE_REQUIRED";
pub const SYNC_KEY_VERSION_MISMATCH: &str = "SYNC_KEY_VERSION_MISMATCH";
pub const KEY_VERSION_MISMATCH: &str = "KEY_VERSION_MISMATCH";
pub const SYNC_GENERATION_MISMATCH: &str = "SYNC_GENERATION_MISMATCH";
pub const RECENT_AUTH_REQUIRED: &str = "RECENT_AUTH_REQUIRED";
pub const DEVICE_SIGNATURE_REQUIRED: &str = "DEVICE_SIGNATURE_REQUIRED";
pub const DEVICE_SIGNATURE_INVALID: &str = "DEVICE_SIGNATURE_INVALID";
pub const DEVICE_SIGNATURE_EXPIRED: &str = "DEVICE_SIGNATURE_EXPIRED";
pub const SIGNING_KEY_ALREADY_BOUND: &str = "SIGNING_KEY_ALREADY_BOUND";
pub const SIGNING_KEY_INVALID: &str = "SIGNING_KEY_INVALID";
pub const DEVICE_REVOKED: &str = "DEVICE_REVOKED";
pub const DEVICE_NOT_FOUND: &str = "DEVICE_NOT_FOUND";
pub const DEVICE_NOT_TRUSTED: &str = "DEVICE_NOT_TRUSTED";
pub const BROKER_VAULT_RECOVERY_REQUIRED: &str = "BROKER_VAULT_RECOVERY_REQUIRED";
pub const SYNC_SEGMENT_OBJECT_MISSING: &str = "SYNC_SEGMENT_OBJECT_MISSING";
pub const SYNC_SEGMENT_OFFSET_INVALID: &str = "SYNC_SEGMENT_OFFSET_INVALID";
pub const SYNC_SEGMENT_CHECKSUM_MISMATCH: &str = "SYNC_SEGMENT_CHECKSUM_MISMATCH";
pub const SYNC_SEGMENT_STREAM_MISMATCH: &str = "SYNC_SEGMENT_STREAM_MISMATCH";
pub const SYNC_EVENT_INDEX_MISMATCH: &str = "SYNC_EVENT_INDEX_MISMATCH";
pub const SYNC_SNAPSHOT_OBJECT_MISSING: &str = "SYNC_SNAPSHOT_OBJECT_MISSING";
pub const SYNC_SNAPSHOT_CHECKSUM_MISMATCH: &str = "SYNC_SNAPSHOT_CHECKSUM_MISMATCH";

// Household balance sharing error codes.
pub const HOUSEHOLD_SHARING_DISABLED: &str = "HOUSEHOLD_SHARING_DISABLED";
pub const HOUSEHOLD_SHARING_PLAN_REQUIRED: &str = "HOUSEHOLD_SHARING_PLAN_REQUIRED";
pub const HOUSEHOLD_SHARE_NOT_FOUND: &str = "HOUSEHOLD_SHARE_NOT_FOUND";
pub const HOUSEHOLD_SHARE_NOT_ACTIVE: &str = "HOUSEHOLD_SHARE_NOT_ACTIVE";
pub const HOUSEHOLD_SHARE_ALREADY_EXISTS: &str = "HOUSEHOLD_SHARE_ALREADY_EXISTS";
pub const HOUSEHOLD_SHARE_REVISION_CONFLICT: &str = "HOUSEHOLD_SHARE_REVISION_CONFLICT";
pub const HOUSEHOLD_SHARE_SNAPSHOT_TOO_LARGE: &str = "HOUSEHOLD_SHARE_SNAPSHOT_TOO_LARGE";
pub const HOUSEHOLD_SHARE_DIGEST_MISMATCH: &str = "HOUSEHOLD_SHARE_DIGEST_MISMATCH";
pub const HOUSEHOLD_PAIRING_EXPIRED: &str = "HOUSEHOLD_PAIRING_EXPIRED";
pub const HOUSEHOLD_PAIRING_INVALID_STATE: &str = "HOUSEHOLD_PAIRING_INVALID_STATE";
pub const HOUSEHOLD_PAIRING_MAX_ATTEMPTS: &str = "HOUSEHOLD_PAIRING_MAX_ATTEMPTS";

/// Returns true when the given code indicates an integrity problem.
pub fn is_integrity_code(code: &str) -> bool {
    matches!(
        code,
        SYNC_SEGMENT_OBJECT_MISSING
            | SYNC_SEGMENT_OFFSET_INVALID
            | SYNC_SEGMENT_CHECKSUM_MISMATCH
            | SYNC_SEGMENT_STREAM_MISMATCH
            | SYNC_EVENT_INDEX_MISMATCH
            | SYNC_SNAPSHOT_OBJECT_MISSING
            | SYNC_SNAPSHOT_CHECKSUM_MISMATCH
    )
}

/// Errors that can occur during device sync operations.
#[derive(Debug, Error)]
pub enum DeviceSyncError {
    /// HTTP client error
    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),

    /// JSON serialization/deserialization error
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    /// API error response from the cloud service
    #[error("API error ({status}): {code}: {message}")]
    Api {
        status: u16,
        code: String,
        message: String,
        // Boxed: with serde_json's `preserve_order`, which the app and server
        // builds enable, a `Value` takes 72 bytes, and every `Result` that
        // carries this error grows with it.
        details: Option<Box<serde_json::Value>>,
    },

    /// Invalid request (missing required data, etc.)
    #[error("Invalid request: {0}")]
    InvalidRequest(String),

    /// Keep local backup failures typed for capture scheduling.
    #[error(transparent)]
    Backup(#[from] crate::backups::BackupError),

    /// Authentication error (missing or invalid token)
    #[error("Authentication error: {0}")]
    Auth(String),

    /// Transient local credential-store unavailability (e.g. locked OS keychain).
    #[error("Credential store error: {0}")]
    SecretStore(String),
}

impl DeviceSyncError {
    /// Create an API error from status and message
    pub fn api(status: u16, message: impl Into<String>) -> Self {
        Self::Api {
            status,
            code: String::new(),
            message: message.into(),
            details: None,
        }
    }

    /// Create an API error with structured code and details
    pub fn api_structured(
        status: u16,
        code: impl Into<String>,
        message: impl Into<String>,
        details: Option<serde_json::Value>,
    ) -> Self {
        Self::Api {
            status,
            code: code.into(),
            message: message.into(),
            details: details.map(Box::new),
        }
    }

    /// Create an invalid request error
    pub fn invalid_request(message: impl Into<String>) -> Self {
        Self::InvalidRequest(message.into())
    }

    /// Returns `true` when Cloud rejected key initialization because an existing
    /// Vault v2 broker vault requires explicit recovery with zero trusted devices.
    pub fn is_broker_vault_recovery_required(&self) -> bool {
        matches!(self, Self::Api { code, .. } if code == BROKER_VAULT_RECOVERY_REQUIRED)
    }

    /// Create an auth error
    pub fn auth(message: impl Into<String>) -> Self {
        Self::Auth(message.into())
    }

    /// Create a transient credential-store error
    pub fn secret_store(message: impl Into<String>) -> Self {
        Self::SecretStore(message.into())
    }

    /// HTTP status if this is an API error.
    pub fn status_code(&self) -> Option<u16> {
        match self {
            Self::Api { status, .. } => Some(*status),
            _ => None,
        }
    }

    /// Machine-readable error code, if present.
    pub fn error_code(&self) -> Option<&str> {
        match self {
            Self::Api { code, .. } if !code.is_empty() => Some(code.as_str()),
            _ => None,
        }
    }

    /// Returns true when the error code indicates an integrity problem
    /// (segment/snapshot corruption) that should trigger bootstrap.
    pub fn is_integrity_error(&self) -> bool {
        matches!(
            self.error_code(),
            Some(
                SYNC_SEGMENT_OBJECT_MISSING
                    | SYNC_SEGMENT_OFFSET_INVALID
                    | SYNC_SEGMENT_CHECKSUM_MISMATCH
                    | SYNC_SEGMENT_STREAM_MISMATCH
                    | SYNC_EVENT_INDEX_MISMATCH
                    | SYNC_SNAPSHOT_OBJECT_MISSING
                    | SYNC_SNAPSHOT_CHECKSUM_MISMATCH
            )
        )
    }

    /// Returns true when the local cursor is too old for incremental sync.
    pub fn is_stale_cursor(&self) -> bool {
        self.error_code() == Some(SYNC_CURSOR_TOO_OLD)
    }

    /// Returns true when the cloud indicates a newer app version is required to read the next change.
    pub fn is_update_required(&self) -> bool {
        self.error_code() == Some(SYNC_UPDATE_REQUIRED)
    }

    /// Returns true when the portfolio sync stream generation advanced (e.g. after a portfolio reset).
    pub fn is_generation_mismatch(&self) -> bool {
        self.error_code() == Some(SYNC_GENERATION_MISMATCH)
    }

    /// Returns true when Cloud rejected the request because a bound Ed25519 device signature
    /// was missing, invalid, or outside the clock-skew window.
    pub fn is_device_signature_error(&self) -> bool {
        matches!(
            self.error_code(),
            Some(DEVICE_SIGNATURE_REQUIRED | DEVICE_SIGNATURE_INVALID | DEVICE_SIGNATURE_EXPIRED)
        )
    }

    /// Returns true specifically when Cloud rejected a signed device request because the
    /// device's clock is outside the allowed timestamp window.
    pub fn is_device_signature_expired(&self) -> bool {
        self.error_code() == Some(DEVICE_SIGNATURE_EXPIRED)
    }

    /// Optional server-supplied Retry-After wait in seconds (carried in `details.retryAfterSeconds`).
    pub fn retry_after_seconds(&self) -> Option<u64> {
        match self {
            Self::Api { details, .. } => details
                .as_deref()
                .and_then(|v| v.get("retryAfterSeconds"))
                .and_then(|v| v.as_u64()),
            _ => None,
        }
    }

    /// Domain denials must be handled before generic HTTP status policy.
    pub fn retry_class(&self) -> ApiRetryClass {
        if self.error_code().is_some_and(|code| {
            code.starts_with("SUBSCRIPTION_")
                || code == "PLAN_UPGRADE_REQUIRED"
                || code == "DEVICE_LIMIT_EXCEEDED"
                || code == "BACKUP_SUBSCRIPTION_REQUIRED"
                || code == "BACKUP_READ_GRACE_EXPIRED"
                || code == SYNC_UPDATE_REQUIRED
                || code == SIGNING_KEY_ALREADY_BOUND
                || code == SIGNING_KEY_INVALID
        }) {
            return ApiRetryClass::Permanent;
        }
        if self.error_code() == Some(RECENT_AUTH_REQUIRED) {
            return ApiRetryClass::ReauthRequired;
        }
        if self.error_code().is_some_and(|code| {
            matches!(
                code,
                "TRANSFER_OBJECT_MISSING" | "TRANSFER_ATTEMPT_EXPIRED" | "TRANSFER_PENDING_LIMIT"
            )
        }) {
            return ApiRetryClass::Retryable;
        }
        match self {
            Self::Api { status, .. } => match *status {
                401 | 403 => ApiRetryClass::ReauthRequired,
                402 | 408 | 409 | 412 | 423 | 425 | 429 => ApiRetryClass::Retryable,
                500..=599 => ApiRetryClass::Retryable,
                _ => ApiRetryClass::Permanent,
            },
            Self::Http(_) => ApiRetryClass::Retryable,
            Self::Json(_) => ApiRetryClass::Permanent,
            Self::InvalidRequest(_) => ApiRetryClass::Permanent,
            Self::Backup(crate::backups::BackupError::Io(_)) => ApiRetryClass::Retryable,
            Self::Backup(_) => ApiRetryClass::Permanent,
            Self::Auth(_) => ApiRetryClass::ReauthRequired,
            Self::SecretStore(_) => ApiRetryClass::Retryable,
        }
    }

    /// Returns true when server-side validation rejected snapshotId UUID format.
    pub fn is_snapshot_id_validation_error(&self) -> bool {
        match self {
            Self::Api {
                status,
                code,
                message,
                ..
            } => {
                *status == 400
                    && (message.contains("snapshotId") || code.contains("snapshotId"))
                    && (message.contains("Invalid UUID")
                        || message.contains("invalid_format")
                        || code.contains("invalid_format"))
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_validation_error_detected() {
        let err = DeviceSyncError::api(
            400,
            "Request failed: {\"path\":[\"snapshotId\"],\"message\":\"Invalid UUID\"}",
        );
        assert!(err.is_snapshot_id_validation_error());
    }

    #[test]
    fn domain_denials_are_not_transient_or_credential_refresh_errors() {
        for (status, code) in [
            (403, "SUBSCRIPTION_CANCELED"),
            (403, "PLAN_UPGRADE_REQUIRED"),
            (403, "DEVICE_LIMIT_EXCEEDED"),
            (403, "BACKUP_SUBSCRIPTION_REQUIRED"),
        ] {
            let err = DeviceSyncError::api_structured(status, code, "Denied", None);
            assert_eq!(err.retry_class(), ApiRetryClass::Permanent);
        }
    }

    #[test]
    fn retry_class_for_auth_error_is_reauth() {
        let err = DeviceSyncError::api(401, "unauthorized");
        assert_eq!(err.retry_class(), ApiRetryClass::ReauthRequired);
    }

    #[test]
    fn stale_cursor_detected() {
        let err = DeviceSyncError::api_structured(409, SYNC_CURSOR_TOO_OLD, "Cursor too old", None);
        assert!(err.is_stale_cursor());
        assert!(!err.is_integrity_error());
    }

    #[test]
    fn integrity_error_detected() {
        let err = DeviceSyncError::api_structured(
            409,
            SYNC_SEGMENT_CHECKSUM_MISMATCH,
            "Checksum mismatch",
            None,
        );
        assert!(err.is_integrity_error());
        assert!(!err.is_stale_cursor());
    }

    #[test]
    fn device_signature_and_generation_mismatch_codes_classified() {
        let sig_req =
            DeviceSyncError::api_structured(401, DEVICE_SIGNATURE_REQUIRED, "Sig required", None);
        assert!(sig_req.is_device_signature_error());
        assert_eq!(sig_req.retry_class(), ApiRetryClass::ReauthRequired);

        let sig_inv =
            DeviceSyncError::api_structured(401, DEVICE_SIGNATURE_INVALID, "Sig invalid", None);
        assert!(sig_inv.is_device_signature_error());

        let sig_exp =
            DeviceSyncError::api_structured(401, DEVICE_SIGNATURE_EXPIRED, "Sig expired", None);
        assert!(sig_exp.is_device_signature_error());

        let store_err = DeviceSyncError::secret_store("SECRET_STORE_UNAVAILABLE");
        assert_eq!(store_err.retry_class(), ApiRetryClass::Retryable);

        let gen_err =
            DeviceSyncError::api_structured(409, SYNC_GENERATION_MISMATCH, "Gen mismatch", None);
        assert!(gen_err.is_generation_mismatch());
        assert_eq!(gen_err.retry_class(), ApiRetryClass::Retryable);
    }
}
