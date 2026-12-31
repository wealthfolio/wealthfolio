//! Device Enroll Service
//!
//! High-level service that orchestrates device enrollment and E2EE setup.
//! Accepts a SecretStore via dependency injection for cross-platform compatibility.

use log::{debug, info, warn};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::sync::{Arc, OnceLock};
use tokio::sync::Mutex;
use tokio::time::{sleep, Duration};
use zeroize::Zeroizing;

use wealthfolio_core::secrets::{SecretStore, SYNC_IDENTITY_KEY};

use crate::{
    crypto, signing, BindSigningKeyRequest, BindSigningKeyResponse, CommitInitializeKeysRequest,
    DevicePlatform, DeviceSyncClient, DeviceSyncError, EnrollDeviceResponse, InitializeKeysResult,
    RegisterDeviceRequest, TrustState, TrustedDeviceSummary,
};

// ─────────────────────────────────────────────────────────────────────────────
// Constants
// ─────────────────────────────────────────────────────────────────────────────

const RESET_REASON_REINITIALIZE: &str = "reinitialize";

static ENROLL_OPERATION_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

pub(crate) fn enroll_operation_lock() -> &'static Mutex<()> {
    ENROLL_OPERATION_LOCK.get_or_init(|| Mutex::new(()))
}

// ─────────────────────────────────────────────────────────────────────────────
// Types
// ─────────────────────────────────────────────────────────────────────────────

/// Sync identity stored in secret store
#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SyncIdentity {
    /// Storage format version (defaults to 0 for old data without version field)
    #[serde(default)]
    pub version: i32,
    pub device_nonce: Option<String>,
    pub device_id: Option<String>,
    pub root_key: Option<String>,
    pub key_version: Option<i32>,
    pub device_secret_key: Option<String>,
    pub device_public_key: Option<String>,
}

impl fmt::Debug for SyncIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SyncIdentity")
            .field("version", &self.version)
            .field(
                "device_nonce",
                &self.device_nonce.as_ref().map(|_| "[REDACTED]"),
            )
            .field("device_id", &self.device_id)
            .field("root_key", &self.root_key.as_ref().map(|_| "[REDACTED]"))
            .field("key_version", &self.key_version)
            .field(
                "device_secret_key",
                &self.device_secret_key.as_ref().map(|_| "[REDACTED]"),
            )
            .field("device_public_key", &self.device_public_key)
            .finish()
    }
}

/// Sanitized local sync identity status safe to return across IPC/HTTP boundaries.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct SyncIdentityStatus {
    pub device_id: Option<String>,
    pub has_root_key: bool,
    pub key_version: Option<i32>,
}

/// Enrollment identity snapshot captured before a multi-step operation
/// (pairing or remote reset) so local state changes fail closed if the device
/// re-enrolled or switched accounts mid-flight.
#[derive(Clone, PartialEq, Eq)]
pub struct EnrollmentBinding {
    pub device_id: String,
    pub device_nonce: Zeroizing<String>,
}

impl fmt::Debug for EnrollmentBinding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EnrollmentBinding")
            .field("device_id", &self.device_id)
            .field("device_nonce", &"[REDACTED]")
            .finish()
    }
}

/// Controls whether local sync cleanup runs unconditionally or only when the
/// stored enrollment still matches the binding captured before an async reset.
#[derive(Debug, Clone, Copy)]
pub enum EnrollmentClearGuard<'a> {
    /// Unconditional local reset (`clear_device_sync_data`).
    Unconditional,
    /// Only clear if the current enrollment still matches the captured binding
    /// (`None` means no device was enrolled when the reset began).
    IfMatches(Option<&'a EnrollmentBinding>),
}

/// Capture the current `(device_id, device_nonce)` under the shared enrollment lock.
pub async fn read_enrollment_binding(
    store: &dyn SecretStore,
) -> std::result::Result<Option<EnrollmentBinding>, String> {
    let _guard = enroll_operation_lock().lock().await;
    let Some(json) = store
        .get_secret(SYNC_IDENTITY_KEY)
        .map_err(|e| e.public_error().error_code)?
        .map(Zeroizing::new)
    else {
        return Ok(None);
    };
    let identity: SyncIdentity =
        serde_json::from_str(&json).map_err(|_| "Invalid stored sync identity".to_string())?;
    let (Some(device_id), Some(device_nonce)) = (
        identity.device_id.filter(|id| !id.is_empty()),
        identity.device_nonce.filter(|n| !n.is_empty()),
    ) else {
        return Ok(None);
    };
    Ok(Some(EnrollmentBinding {
        device_id,
        device_nonce: Zeroizing::new(device_nonce),
    }))
}

/// Read non-secret sync identity status from `SecretStore`.
pub fn read_sync_identity_status(
    store: &dyn SecretStore,
) -> std::result::Result<SyncIdentityStatus, String> {
    let Some(json) = store
        .get_secret(SYNC_IDENTITY_KEY)
        .map_err(|e| e.public_error().error_code)?
        .map(Zeroizing::new)
    else {
        return Ok(SyncIdentityStatus::default());
    };
    let identity = match serde_json::from_str::<SyncIdentity>(&json) {
        Ok(identity) => identity,
        Err(err) => {
            warn!("[DeviceSync] Failed to parse stored sync identity: {}", err);
            return Ok(SyncIdentityStatus::default());
        }
    };
    if identity.version < 2 && identity.device_nonce.is_none() {
        return Ok(SyncIdentityStatus::default());
    }
    Ok(SyncIdentityStatus {
        device_id: identity.device_id.filter(|id| !id.is_empty()),
        has_root_key: identity.root_key.as_deref().is_some_and(|k| !k.is_empty()),
        key_version: identity.key_version,
    })
}

/// Current sync state
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SyncState {
    /// No device nonce - never enrolled
    Fresh,
    /// Enrolled but no E2EE keys (needs pairing or bootstrap)
    Registered,
    /// Fully operational with E2EE keys
    Ready,
    /// Local keys out of date
    Stale,
    /// Device was revoked or removed
    Recovery,
    /// Keys exist on server but no trusted devices to pair with
    Orphaned,
}

/// Result from get_sync_state
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncStateResult {
    pub state: SyncState,
    pub device_id: Option<String>,
    pub device_name: Option<String>,
    pub key_version: Option<i32>,
    pub server_key_version: Option<i32>,
    pub is_trusted: bool,
    pub trusted_devices: Vec<TrustedDeviceSummary>,
}

/// Result from enable_sync
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnableSyncResult {
    pub device_id: String,
    pub state: SyncState,
    pub key_version: Option<i32>,
    pub server_key_version: Option<i32>,
    pub needs_pairing: bool,
    pub trusted_devices: Vec<TrustedDeviceSummary>,
}

/// Service error
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnrollServiceError {
    pub code: String,
    pub message: String,
}

enum KeyInitializationOutcome {
    Initialized {
        key_version: i32,
    },
    PairingRequired {
        server_key_version: i32,
        trusted_devices: Vec<TrustedDeviceSummary>,
    },
    Orphaned,
}

impl std::fmt::Display for EnrollServiceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for EnrollServiceError {}

impl From<String> for EnrollServiceError {
    fn from(message: String) -> Self {
        let prefix = message.split(':').next().unwrap_or_default();
        let code = if matches!(prefix, "SECRET_STORE_UNAVAILABLE" | "SECRET_TOO_LARGE") {
            prefix.to_string()
        } else {
            "SYNC_ERROR".to_string()
        };
        Self { code, message }
    }
}

fn enroll_err_from_client(err: DeviceSyncError) -> EnrollServiceError {
    let code = err.error_code().unwrap_or("SYNC_ERROR").to_string();
    EnrollServiceError {
        code,
        message: err.to_string(),
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Device Enroll Service
// ─────────────────────────────────────────────────────────────────────────────

/// Service for managing device enrollment and E2EE setup.
///
/// Uses dependency injection for the secret store, allowing it to work with
/// different backends (keyring on desktop, file-based on web).
pub struct DeviceEnrollService {
    secret_store: Arc<dyn SecretStore>,
    client: DeviceSyncClient,
    device_display_name: String,
    app_version: Option<String>,
}

impl DeviceEnrollService {
    /// Create a new DeviceEnrollService with the given secret store and API base URL.
    pub fn new(
        secret_store: Arc<dyn SecretStore>,
        base_url: &str,
        device_display_name: String,
        app_version: Option<String>,
    ) -> Self {
        Self {
            client: DeviceSyncClient::new(base_url).with_secret_store(Arc::clone(&secret_store)),
            secret_store,
            device_display_name,
            app_version,
        }
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // PUBLIC API
    // ═══════════════════════════════════════════════════════════════════════════

    /// Get the current sync state.
    /// Reads from secret store and optionally verifies with server.
    pub async fn get_sync_state(&self, token: &str) -> Result<SyncStateResult, EnrollServiceError> {
        // Read identity from secret store
        let identity = self.read_identity()?;

        // No identity or no nonce = FRESH
        if identity.device_nonce.is_none() {
            return Ok(SyncStateResult {
                state: SyncState::Fresh,
                device_id: None,
                device_name: None,
                key_version: None,
                server_key_version: None,
                is_trusted: false,
                trusted_devices: vec![],
            });
        }

        // Have nonce but no device ID = FRESH (enrollment incomplete)
        let device_id = match &identity.device_id {
            Some(id) => id.clone(),
            None => {
                return Ok(SyncStateResult {
                    state: SyncState::Fresh,
                    device_id: None,
                    device_name: None,
                    key_version: None,
                    server_key_version: None,
                    is_trusted: false,
                    trusted_devices: vec![],
                });
            }
        };

        // Verify device on server
        let device = match self.client.get_device(token, &device_id).await {
            Ok(d) => d,
            Err(e) => {
                // Device not found = RECOVERY
                let err_str = e.to_string();
                if err_str.contains("404") || err_str.contains("not found") {
                    warn!("[DeviceEnrollService] State: RECOVERY (device not found)");
                    return Ok(SyncStateResult {
                        state: SyncState::Recovery,
                        device_id: Some(device_id),
                        device_name: None,
                        key_version: identity.key_version,
                        server_key_version: None,
                        is_trusted: false,
                        trusted_devices: vec![],
                    });
                }
                return Err(format!("Failed to get device: {}", e).into());
            }
        };

        // Check if device was revoked
        if device.trust_state == TrustState::Revoked {
            warn!("[DeviceEnrollService] State: RECOVERY (device revoked)");
            return Ok(SyncStateResult {
                state: SyncState::Recovery,
                device_id: Some(device_id),
                device_name: Some(device.display_name),
                key_version: identity.key_version,
                server_key_version: device.trusted_key_version.map(|v| v as i32),
                is_trusted: false,
                trusted_devices: vec![],
            });
        }

        let server_key_version = device.trusted_key_version.map(|v| v as i32);
        let is_trusted = device.trust_state == TrustState::Trusted;

        // Check E2EE credentials
        let has_root_key = identity.root_key.is_some();
        let has_key_version = identity.key_version.is_some();

        if !has_root_key || !has_key_version {
            // REGISTERED or ORPHANED: local E2EE credentials are incomplete.
            return self
                .build_registered_or_orphaned_state(
                    token,
                    &device_id,
                    &device.display_name,
                    server_key_version,
                    is_trusted,
                )
                .await;
        }

        if !is_trusted {
            return self
                .build_registered_or_orphaned_state(
                    token,
                    &device_id,
                    &device.display_name,
                    server_key_version,
                    is_trusted,
                )
                .await;
        }

        // Check key version match
        if let (Some(local_version), Some(server_version)) =
            (identity.key_version, server_key_version)
        {
            if local_version != server_version {
                warn!(
                    "[DeviceEnrollService] State: STALE (version mismatch: local={}, server={})",
                    local_version, server_version
                );
                let trusted_devices = self.get_trusted_devices(token).await?;
                return Ok(SyncStateResult {
                    state: SyncState::Stale,
                    device_id: Some(device_id),
                    device_name: Some(device.display_name),
                    key_version: identity.key_version,
                    server_key_version,
                    is_trusted,
                    trusted_devices,
                });
            }
        }

        // All checks passed = READY
        Ok(SyncStateResult {
            state: SyncState::Ready,
            device_id: Some(device_id),
            device_name: Some(device.display_name),
            key_version: identity.key_version,
            server_key_version,
            is_trusted,
            trusted_devices: vec![],
        })
    }

    /// Enable device sync - full flow from FRESH to READY (if bootstrap) or REGISTERED (if pairing needed).
    ///
    /// This does:
    /// 1. Generate device nonce
    /// 2. Enroll device with server
    /// 3. If BOOTSTRAP mode: initialize E2EE keys
    /// 4. Save all credentials to secret store
    pub async fn enable_sync(&self, token: &str) -> Result<EnableSyncResult, EnrollServiceError> {
        let _guard = enroll_operation_lock().lock().await;
        self.enable_sync_inner(token).await
    }

    async fn enable_sync_inner(&self, token: &str) -> Result<EnableSyncResult, EnrollServiceError> {
        info!("[DeviceEnrollService] Enabling sync...");

        let mut existing_identity = self.read_identity()?;
        let device_nonce = self.ensure_device_nonce(&mut existing_identity)?;
        if let Some(result) = self
            .try_resume_existing_sync(token, &existing_identity)
            .await?
        {
            return Ok(result);
        }

        let platform = DevicePlatform::detect().to_string();
        info!(
            "[DeviceEnrollService] Enrolling device: {} ({})",
            self.device_display_name, platform
        );

        let enroll_result = self
            .client
            .enroll_device(
                token,
                RegisterDeviceRequest {
                    device_nonce: device_nonce.clone(),
                    display_name: self.device_display_name.clone(),
                    platform,
                    os_version: None,
                    app_version: self.app_version.clone(),
                },
            )
            .await
            .map_err(enroll_err_from_client)?;

        match enroll_result {
            EnrollDeviceResponse::Bootstrap {
                device_id,
                e2ee_key_version,
            } => {
                info!(
                    "[DeviceEnrollService] Device enrolled: {} (mode: BOOTSTRAP, server_key_version: {:?})",
                    device_id,
                    Some(e2ee_key_version)
                );
                self.save_enrolled_identity(&device_nonce, &device_id)?;
                let outcome = self.initialize_e2ee_keys(token, &device_id).await?;
                Ok(self.enable_result_from_key_init_outcome(device_id, outcome))
            }
            EnrollDeviceResponse::Pair {
                device_id,
                e2ee_key_version,
                trusted_devices,
                ..
            } => {
                info!(
                    "[DeviceEnrollService] Device enrolled: {} (mode: PAIR, server_key_version: {:?})",
                    device_id,
                    Some(e2ee_key_version)
                );
                self.save_enrolled_identity(&device_nonce, &device_id)?;
                if trusted_devices.is_empty() {
                    info!(
                        "[DeviceEnrollService] PAIR mode with no trusted devices - probing key initialization state..."
                    );
                    let outcome = self.initialize_e2ee_keys(token, &device_id).await?;
                    return Ok(self.enable_result_from_key_init_outcome(device_id, outcome));
                }
                Ok(EnableSyncResult {
                    device_id,
                    state: SyncState::Registered,
                    key_version: None,
                    server_key_version: Some(e2ee_key_version),
                    needs_pairing: true,
                    trusted_devices,
                })
            }
            EnrollDeviceResponse::Ready {
                device_id,
                e2ee_key_version,
                ..
            } => {
                info!(
                    "[DeviceEnrollService] Device enrolled: {} (mode: READY, server_key_version: {:?})",
                    device_id,
                    Some(e2ee_key_version)
                );
                self.save_enrolled_identity(&device_nonce, &device_id)?;
                let outcome = self.initialize_e2ee_keys(token, &device_id).await?;
                Ok(self.enable_result_from_key_init_outcome(device_id, outcome))
            }
        }
    }

    /// Clear all sync data and return to FRESH state.
    pub async fn clear_sync_data(&self) -> Result<(), EnrollServiceError> {
        let _ = self
            .clear_sync_data_with_guard(EnrollmentClearGuard::Unconditional)
            .await?;
        Ok(())
    }

    /// Clear local sync credentials only when `guard` permits it. Returns `true`
    /// if cleared, or `false` if the stored enrollment changed concurrently.
    pub async fn clear_sync_data_with_guard(
        &self,
        guard: EnrollmentClearGuard<'_>,
    ) -> Result<bool, EnrollServiceError> {
        let _guard = enroll_operation_lock().lock().await;
        info!("[DeviceEnrollService] Clearing sync data...");
        let existing_identity = self.read_identity()?;
        match guard {
            EnrollmentClearGuard::Unconditional => {}
            EnrollmentClearGuard::IfMatches(Some(expected)) => {
                if existing_identity.device_id.as_deref() != Some(expected.device_id.as_str())
                    || existing_identity.device_nonce.as_deref()
                        != Some(expected.device_nonce.as_str())
                {
                    warn!(
                        "[DeviceEnrollService] Skipping local sync clear because enrollment changed"
                    );
                    return Ok(false);
                }
            }
            EnrollmentClearGuard::IfMatches(None) => {
                if existing_identity.device_id.is_some() {
                    warn!(
                        "[DeviceEnrollService] Skipping local sync clear because a new device enrolled"
                    );
                    return Ok(false);
                }
            }
        }
        let preserved_nonce = existing_identity.device_nonce;
        signing::clear_device_signing_key(self.secret_store.as_ref())?;
        crate::trust_reset::clear_staged_trust_reset(self.secret_store.as_ref())?;
        self.save_identity(&SyncIdentity {
            version: 2,
            device_nonce: preserved_nonce,
            ..Default::default()
        })?;
        Ok(true)
    }

    /// Bind an Ed25519 signing key to an already-trusted legacy device via a
    /// single-use server challenge (requires recent interactive auth on Cloud).
    /// Preserves local credentials on any error (e.g. `RECENT_AUTH_REQUIRED`).
    pub async fn bind_legacy_device_signing_key(
        &self,
        token: &str,
    ) -> Result<BindSigningKeyResponse, EnrollServiceError> {
        let _guard = enroll_operation_lock().lock().await;
        let identity = self.read_identity()?;
        let device_id = identity
            .device_id
            .filter(|id| !id.is_empty())
            .ok_or_else(|| EnrollServiceError {
                code: "NO_DEVICE".to_string(),
                message: "Enroll this device before binding a signing key".to_string(),
            })?;
        if identity.root_key.as_deref().is_none_or(str::is_empty) {
            return Err(EnrollServiceError {
                code: "ROOT_KEY_NOT_FOUND".to_string(),
                message: "Device must complete E2EE setup before binding a signing key".to_string(),
            });
        }

        let existing_kp = signing::load_device_signing_key(self.secret_store.as_ref())?;

        let challenge = match self
            .client
            .request_signing_key_challenge(token, &device_id)
            .await
        {
            Ok(challenge) => challenge,
            Err(err) if err.error_code() == Some(crate::error::SIGNING_KEY_ALREADY_BOUND) => {
                // Lost-response recovery: if our local signing key already matches the
                // key bound on Cloud for this device, treat the retry as idempotent success.
                if let Some(local_kp) = &existing_kp {
                    if let Ok(device) = self.client.get_device(token, &device_id).await {
                        if device.signing_public_key.as_deref()
                            == Some(local_kp.public_key_b64().as_str())
                        {
                            return Ok(BindSigningKeyResponse {
                                success: true,
                                already_bound: true,
                                key_version: device
                                    .trusted_key_version
                                    .map(|v| v as i32)
                                    .or(identity.key_version)
                                    .unwrap_or(1),
                            });
                        }
                    }
                }
                return Err(enroll_err_from_client(err));
            }
            Err(err) => return Err(enroll_err_from_client(err)),
        };

        let (signing_kp, created_fresh) = match existing_kp {
            Some(kp) => (kp, false),
            None => (
                signing::load_or_create_device_signing_key(self.secret_store.as_ref())?,
                true,
            ),
        };
        let signing_public_key = signing_kp.public_key_b64();
        let msg = signing::build_device_bind_message(&signing::DeviceBindParams {
            purpose: signing::DeviceBindPurpose::BindSigningKey,
            team_id: &challenge.team_id,
            user_id: &challenge.user_id,
            device_id: &device_id,
            key_version: challenge.key_version,
            challenge: &challenge.challenge,
            nonce: &challenge.nonce,
            signing_public_key: &signing_public_key,
        });
        let signature = signing_kp.sign_b64(&msg);

        match self
            .client
            .bind_signing_key(
                token,
                &device_id,
                BindSigningKeyRequest {
                    signing_public_key: signing_public_key.clone(),
                    signature,
                },
            )
            .await
        {
            Ok(resp) => Ok(resp),
            Err(err) => {
                if created_fresh {
                    if err
                        .status_code()
                        .is_some_and(|status| (400..500).contains(&status))
                    {
                        // Any 4xx refusal proves Cloud did not persist this key; roll back
                        // immediately so the device is never stranded with an unbound key.
                        let _ = signing::clear_device_signing_key(self.secret_store.as_ref());
                    } else if let Ok(device) = self.client.get_device(token, &device_id).await {
                        if device.signing_public_key.as_deref() == Some(signing_public_key.as_str())
                        {
                            // Lost-response recovery: Cloud committed the bind before the error.
                            return Ok(BindSigningKeyResponse {
                                success: true,
                                already_bound: true,
                                key_version: device
                                    .trusted_key_version
                                    .map(|v| v as i32)
                                    .or(identity.key_version)
                                    .unwrap_or(challenge.key_version),
                            });
                        }
                        if device.signing_public_key.is_none() {
                            // Confirmed uncommitted on Cloud after a 5xx/transport error.
                            let _ = signing::clear_device_signing_key(self.secret_store.as_ref());
                        }
                    }
                }
                Err(enroll_err_from_client(err))
            }
        }
    }

    /// Pure local check: true when this device has a root key, has no local Ed25519
    /// signing key yet, and has not already attempted auto-binding in this runtime session.
    pub fn needs_legacy_signing_key_auto_bind(
        &self,
        runtime: &crate::engine::DeviceSyncRuntimeState,
    ) -> bool {
        if runtime.legacy_signing_bind_attempted() {
            return false;
        }
        let has_ready_identity = match read_sync_identity_status(self.secret_store.as_ref()) {
            Ok(status) => status.device_id.is_some() && status.has_root_key,
            Err(_) => false,
        };
        if !has_ready_identity {
            return false;
        }
        matches!(
            signing::load_device_signing_key(self.secret_store.as_ref()),
            Ok(None)
        )
    }

    /// Best-effort automatic Ed25519 signing-key binding for upgraded v3.14 devices.
    /// Runs at most once per runtime session (re-armed on fresh interactive login) so
    /// `RECENT_AUTH_REQUIRED` or transient errors never loop or disturb background sync.
    pub async fn try_auto_bind_legacy_signing_key<F, Fut>(
        &self,
        runtime: &crate::engine::DeviceSyncRuntimeState,
        get_token: F,
    ) -> bool
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = std::result::Result<String, String>>,
    {
        if !self.needs_legacy_signing_key_auto_bind(runtime) {
            return false;
        }
        if !runtime.claim_legacy_signing_bind_attempt() {
            return false;
        }
        let token = match get_token().await {
            Ok(token) => token,
            Err(err) => {
                debug!(
                    "[DeviceEnrollService] Skipping legacy signing-key auto-bind (no token): {}",
                    err
                );
                return false;
            }
        };
        // Serialize against background sync cycles (locking cycle_mutex before
        // enroll_operation_lock, matching reset_portfolio_sync_data) so a concurrent
        // cycle never signs requests with a freshly generated key before Cloud commits it.
        let _cycle_guard = runtime.lock_cycle_for_snapshot().await;
        match self.bind_legacy_device_signing_key(&token).await {
            Ok(resp) => {
                info!(
                    "[DeviceEnrollService] Legacy device signing key bound (already_bound={})",
                    resp.already_bound
                );
                true
            }
            Err(err) => {
                debug!(
                    "[DeviceEnrollService] Legacy signing-key auto-bind deferred ({}): {}",
                    err.code, err.message
                );
                false
            }
        }
    }

    /// Reinitialize sync - reset server data and enable sync in one operation.
    /// Used when sync is in orphaned state (keys exist but no devices).
    pub async fn reinitialize_sync(
        &self,
        token: &str,
    ) -> Result<EnableSyncResult, EnrollServiceError> {
        let _guard = enroll_operation_lock().lock().await;
        info!("[DeviceEnrollService] Reinitializing sync...");

        let existing_identity = self.read_identity()?;
        let preserved_nonce = existing_identity
            .device_nonce
            .unwrap_or_else(crypto::generate_device_id);
        self.reset_team_sync_checked(token, RESET_REASON_REINITIALIZE)
            .await?;
        signing::clear_device_signing_key(self.secret_store.as_ref())?;
        self.save_identity(&SyncIdentity {
            version: 2,
            device_nonce: Some(preserved_nonce),
            ..Default::default()
        })?;

        self.enable_sync_inner(token).await
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // INTERNAL: E2EE KEY INITIALIZATION
    // ═══════════════════════════════════════════════════════════════════════════

    async fn initialize_e2ee_keys(
        &self,
        token: &str,
        device_id: &str,
    ) -> Result<KeyInitializationOutcome, EnrollServiceError> {
        // Phase 1: Get challenge from server
        let init_result = match self.client.initialize_team_keys(token, device_id).await {
            Ok(result) => result,
            Err(err) if err.is_broker_vault_recovery_required() => {
                warn!(
                    "[DeviceEnrollService] initialize_team_keys rejected with BROKER_VAULT_RECOVERY_REQUIRED; entering ORPHANED state"
                );
                return Ok(KeyInitializationOutcome::Orphaned);
            }
            Err(e) => return Err(format!("Failed to initialize keys: {}", e).into()),
        };

        let (challenge, nonce, key_version, team_id, user_id) = match init_result {
            InitializeKeysResult::Bootstrap {
                challenge,
                nonce,
                key_version,
                team_id,
                user_id,
            } => (challenge, nonce, key_version, team_id, user_id),
            InitializeKeysResult::PairingRequired {
                e2ee_key_version,
                trusted_devices,
                ..
            } => {
                return Ok(KeyInitializationOutcome::PairingRequired {
                    server_key_version: e2ee_key_version,
                    trusted_devices: trusted_devices
                        .into_iter()
                        .filter(|d| d.id != device_id)
                        .collect(),
                });
            }
            InitializeKeysResult::Ready { e2ee_key_version } => {
                // Server reports this device as ready at current key version.
                // If local key material is missing, treat as pairing-required
                // recovery for this client.
                return Ok(KeyInitializationOutcome::PairingRequired {
                    server_key_version: e2ee_key_version,
                    trusted_devices: self.get_trusted_devices(token).await?,
                });
            }
        };

        debug!("[DeviceEnrollService] Got challenge, generating keys...");

        // Generate root key
        let root_key = crypto::generate_root_key();

        // Generate device keypair for E2EE
        let device_keypair = crypto::generate_ephemeral_keypair();

        // Create device key envelope (encrypted root key for this device)
        let envelope_key = crypto::derive_session_key(&root_key, "envelope")
            .map_err(|e| format!("Failed to derive envelope key: {}", e))?;
        let device_key_envelope = crypto::encrypt(&envelope_key, &root_key)
            .map_err(|e| format!("Failed to create device key envelope: {}", e))?;

        // HMAC-keyed with root_key for cryptographic binding. The cloud API currently
        // ignores this field, but the signature is ready for server-side enforcement.
        let signature_data = format!("{}:{}:{}", challenge, key_version, device_key_envelope);
        let signature = crypto::hmac_sha256(&root_key, &signature_data)
            .map_err(|e| format!("Failed to compute bootstrap signature: {}", e))?;

        // Create challenge response (raw hash, no normalization)
        let challenge_response_data = format!("{}:{}", challenge, nonce);
        let challenge_response = crypto::hash_sha256(&challenge_response_data);

        // Bind a per-device Ed25519 signing key during bootstrap when Cloud supplies
        // authoritative team_id/user_id (cleanly falls back to None against older Cloud).
        let (signing_public_key, signing_key_proof) = match (team_id.as_deref(), user_id.as_deref())
        {
            (Some(team_id), Some(user_id)) => {
                let signing_kp =
                    signing::load_or_create_device_signing_key(self.secret_store.as_ref())?;
                let pub_b64 = signing_kp.public_key_b64();
                let bind_msg = signing::build_device_bind_message(&signing::DeviceBindParams {
                    purpose: signing::DeviceBindPurpose::Bootstrap,
                    team_id,
                    user_id,
                    device_id,
                    key_version,
                    challenge: &challenge,
                    nonce: &nonce,
                    signing_public_key: &pub_b64,
                });
                let proof = signing_kp.sign_b64(&bind_msg);
                (Some(pub_b64), Some(proof))
            }
            _ => (None, None),
        };

        debug!("[DeviceEnrollService] Committing keys...");

        // Phase 2: Commit the keys
        let commit_result = self
            .client
            .commit_initialize_team_keys(
                token,
                CommitInitializeKeysRequest {
                    device_id: device_id.to_string(),
                    key_version,
                    device_key_envelope,
                    signature,
                    challenge_response: Some(challenge_response),
                    recovery_envelope: None,
                    signing_public_key,
                    signing_key_proof,
                },
            )
            .await
            .map_err(|e| format!("Failed to commit keys: {}", e))?;

        if !commit_result.success {
            return Err("Server rejected key commitment".to_string().into());
        }

        // Save E2EE credentials to secret store
        let mut identity = self.read_identity()?;
        identity.root_key = Some(root_key);
        identity.key_version = Some(key_version);
        identity.device_secret_key = Some((*device_keypair.secret_key).clone());
        identity.device_public_key = Some(device_keypair.public_key);
        self.save_identity(&identity)?;

        info!(
            "[DeviceEnrollService] E2EE keys initialized (version: {})",
            key_version
        );
        Ok(KeyInitializationOutcome::Initialized { key_version })
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // INTERNAL: SECRET STORE OPERATIONS
    // ═══════════════════════════════════════════════════════════════════════════

    fn read_identity(&self) -> Result<SyncIdentity, EnrollServiceError> {
        match self.secret_store.get_secret(SYNC_IDENTITY_KEY) {
            Ok(Some(json)) => {
                let json = Zeroizing::new(json);
                debug!("[DeviceEnrollService] Read identity from secret store");
                serde_json::from_str(&json)
                    .map_err(|e| format!("Failed to parse identity: {}", e).into())
            }
            Ok(None) => {
                debug!("[DeviceEnrollService] No identity in secret store");
                Ok(SyncIdentity::default())
            }
            Err(e) => Err(format!("Failed to read identity: {}", e).into()),
        }
    }

    fn save_identity(&self, identity: &SyncIdentity) -> Result<(), EnrollServiceError> {
        let json = Zeroizing::new(
            serde_json::to_string(identity)
                .map_err(|e| format!("Failed to serialize identity: {}", e))?,
        );
        self.secret_store
            .set_secret(SYNC_IDENTITY_KEY, &json)
            .map_err(|e| format!("Failed to save identity: {}", e).into())
    }

    fn ensure_device_nonce(
        &self,
        identity: &mut SyncIdentity,
    ) -> Result<String, EnrollServiceError> {
        let device_nonce = identity
            .device_nonce
            .clone()
            .unwrap_or_else(crypto::generate_device_id);
        if identity.device_nonce.is_none() {
            identity.version = 2;
            identity.device_nonce = Some(device_nonce.clone());
            self.save_identity(identity)?;
        }
        Ok(device_nonce)
    }

    fn save_enrolled_identity(
        &self,
        device_nonce: &str,
        device_id: &str,
    ) -> Result<(), EnrollServiceError> {
        self.save_identity(&SyncIdentity {
            version: 2,
            device_nonce: Some(device_nonce.to_string()),
            device_id: Some(device_id.to_string()),
            ..Default::default()
        })
    }

    async fn try_resume_existing_sync(
        &self,
        token: &str,
        identity: &SyncIdentity,
    ) -> Result<Option<EnableSyncResult>, EnrollServiceError> {
        if identity.device_id.is_none() {
            return Ok(None);
        }

        let state = self.get_sync_state(token).await?;
        match state.state {
            SyncState::Ready | SyncState::Registered | SyncState::Stale | SyncState::Orphaned => {
                self.enable_result_from_state(state).map(Some)
            }
            SyncState::Fresh | SyncState::Recovery => Ok(None),
        }
    }

    async fn build_registered_or_orphaned_state(
        &self,
        token: &str,
        device_id: &str,
        device_name: &str,
        server_key_version: Option<i32>,
        is_trusted: bool,
    ) -> Result<SyncStateResult, EnrollServiceError> {
        // Cloud trust does not prove that this installation still holds keys.
        let trusted_devices = self.get_trusted_devices(token).await?;
        let orphaned = self
            .detect_orphaned_without_trusted_devices(
                token,
                device_id,
                server_key_version,
                &trusted_devices,
            )
            .await;
        Ok(SyncStateResult {
            state: if orphaned {
                SyncState::Orphaned
            } else {
                SyncState::Registered
            },
            device_id: Some(device_id.to_string()),
            device_name: Some(device_name.to_string()),
            key_version: None,
            server_key_version,
            is_trusted,
            trusted_devices,
        })
    }

    async fn reset_team_sync_checked(
        &self,
        token: &str,
        reason: &str,
    ) -> Result<(), EnrollServiceError> {
        let reset_result = self
            .client
            .reset_team_sync(token, Some(reason))
            .await
            .map_err(|e| format!("Failed to reset team sync: {}", e))?;
        if !reset_result.success {
            return Err(
                "Team sync reset was not accepted. Please verify account permissions and try again."
                    .to_string()
                    .into(),
            );
        }
        sleep(Duration::from_millis(350)).await;
        Ok(())
    }

    async fn get_trusted_devices(
        &self,
        token: &str,
    ) -> Result<Vec<TrustedDeviceSummary>, EnrollServiceError> {
        let devices = self
            .client
            .list_devices(token, Some("my"))
            .await
            .map_err(|error| format!("Failed to list trusted devices: {error}"))?;
        let own_id = self.read_identity()?.device_id;
        Ok(devices
            .into_iter()
            .filter(|d| d.trust_state == TrustState::Trusted && Some(&d.id) != own_id.as_ref())
            .map(|d| TrustedDeviceSummary {
                id: d.id,
                name: d.display_name,
                platform: d.platform,
                last_seen_at: d.last_seen_at,
            })
            .collect())
    }

    async fn detect_orphaned_without_trusted_devices(
        &self,
        token: &str,
        device_id: &str,
        server_key_version: Option<i32>,
        trusted_devices: &[TrustedDeviceSummary],
    ) -> bool {
        if !trusted_devices.is_empty() {
            return false;
        }

        let mut orphaned = server_key_version.map(|v| v > 0).unwrap_or(false);
        if orphaned {
            return true;
        }

        // Some server responses omit key version for untrusted devices.
        // In that case, probe key-init state to distinguish REGISTERED vs ORPHANED.
        match self.client.initialize_team_keys(token, device_id).await {
            Ok(InitializeKeysResult::PairingRequired {
                e2ee_key_version,
                trusted_devices: pairing_trusted_devices,
                ..
            }) => {
                orphaned = e2ee_key_version > 0
                    && pairing_trusted_devices.iter().all(|d| d.id == device_id);
            }
            Ok(_) => {}
            Err(err) if err.is_broker_vault_recovery_required() => {
                orphaned = true;
            }
            Err(err) => {
                debug!(
                    "[DeviceEnrollService] initialize_team_keys probe failed while resolving REGISTERED/ORPHANED: {}",
                    err
                );
            }
        }
        orphaned
    }

    fn enable_result_from_state(
        &self,
        state: SyncStateResult,
    ) -> Result<EnableSyncResult, EnrollServiceError> {
        let SyncStateResult {
            state,
            device_id,
            key_version,
            server_key_version,
            trusted_devices,
            ..
        } = state;
        let device_id = device_id.ok_or_else(|| "Missing device ID in sync state".to_string())?;
        let needs_pairing = matches!(state, SyncState::Registered | SyncState::Stale);

        Ok(EnableSyncResult {
            device_id,
            needs_pairing,
            state,
            key_version,
            server_key_version,
            trusted_devices,
        })
    }

    fn enable_result_from_key_init_outcome(
        &self,
        device_id: String,
        outcome: KeyInitializationOutcome,
    ) -> EnableSyncResult {
        match outcome {
            KeyInitializationOutcome::Initialized { key_version } => EnableSyncResult {
                device_id,
                state: SyncState::Ready,
                key_version: Some(key_version),
                server_key_version: Some(key_version),
                needs_pairing: false,
                trusted_devices: vec![],
            },
            KeyInitializationOutcome::PairingRequired {
                server_key_version,
                trusted_devices,
            } => {
                let orphaned = trusted_devices.is_empty() && server_key_version > 0;
                EnableSyncResult {
                    device_id,
                    state: if orphaned {
                        SyncState::Orphaned
                    } else {
                        SyncState::Registered
                    },
                    key_version: None,
                    server_key_version: Some(server_key_version),
                    needs_pairing: !orphaned,
                    trusted_devices,
                }
            }
            KeyInitializationOutcome::Orphaned => EnableSyncResult {
                device_id,
                state: SyncState::Orphaned,
                key_version: None,
                server_key_version: None,
                needs_pairing: false,
                trusted_devices: vec![],
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use wealthfolio_core::secrets::LEGACY_SYNC_DEVICE_ID_KEY;

    #[derive(Default)]
    struct MemorySecrets(std::sync::Mutex<HashMap<String, String>>);

    impl SecretStore for MemorySecrets {
        fn get_secret(&self, key: &str) -> wealthfolio_core::errors::Result<Option<String>> {
            Ok(self.0.lock().unwrap().get(key).cloned())
        }
        fn set_secret(&self, key: &str, value: &str) -> wealthfolio_core::errors::Result<()> {
            self.0.lock().unwrap().insert(key.into(), value.into());
            Ok(())
        }
        fn delete_secret(&self, key: &str) -> wealthfolio_core::errors::Result<()> {
            self.0.lock().unwrap().remove(key);
            Ok(())
        }
    }

    #[tokio::test]
    async fn restored_device_never_pairs_with_its_former_self() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        for another in [false, true] {
            let store = Arc::new(MemorySecrets::default());
            let id = crypto::generate_device_id();
            let nonce = crypto::generate_device_id();
            let identity = SyncIdentity {
                version: 2,
                device_nonce: Some(nonce.clone()),
                device_id: Some(id.clone()),
                ..Default::default()
            };
            store
                .set_secret(
                    SYNC_IDENTITY_KEY,
                    &serde_json::to_string(&identity).unwrap(),
                )
                .unwrap();
            let device = serde_json::json!({"id": id, "userId": "user", "displayName": "Restored computer", "platform": "mac", "trustState": "trusted", "trustedKeyVersion": 5, "createdAt": "2026-01-01T00:00:00Z"});
            let mut devices = vec![device.clone()];
            if another {
                let mut other = device.clone();
                other["id"] = serde_json::json!(crypto::generate_device_id());
                devices.push(other);
            }
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            let server = tokio::spawn(async move {
                loop {
                    let (mut socket, _) = listener.accept().await.unwrap();
                    let mut buffer = [0; 8192];
                    let n = socket.read(&mut buffer).await.unwrap();
                    let request = String::from_utf8_lossy(&buffer[..n]);
                    assert!(
                        request.starts_with("GET "),
                        "state detection must not enroll or reset"
                    );
                    let body = if request.starts_with("GET /api/v1/sync/team/devices?scope=my ") {
                        serde_json::to_string(&devices).unwrap()
                    } else {
                        serde_json::to_string(&device).unwrap()
                    };
                    socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).as_bytes()).await.unwrap();
                }
            });
            let service = DeviceEnrollService::new(store.clone(), &url, "test".into(), None);
            let state = service.get_sync_state("test-token").await.unwrap();
            assert_eq!(
                state.state,
                if another {
                    SyncState::Registered
                } else {
                    SyncState::Orphaned
                }
            );
            assert_eq!(state.trusted_devices.len(), usize::from(another));
            assert!(state.trusted_devices.iter().all(|d| d.id != id));
            let resumed = service.enable_sync("test-token").await.unwrap();
            assert_eq!(resumed.state, state.state);
            assert_eq!(resumed.device_id, id);
            assert_eq!(resumed.needs_pairing, another);
            assert!(resumed.trusted_devices.iter().all(|d| d.id != id));
            assert_eq!(service.read_identity().unwrap().device_nonce, Some(nonce));
            server.abort();
        }
    }

    #[tokio::test]
    async fn replacement_device_with_broker_vault_recovery_required_is_orphaned() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let store = Arc::new(MemorySecrets::default());
        let device_id = crypto::generate_device_id();
        let enrolled_device = serde_json::json!({
            "id": device_id,
            "userId": "user-1",
            "displayName": "Replacement Mac",
            "platform": "macos",
            "trustState": "untrusted",
            "trustedKeyVersion": null,
            "createdAt": "2026-01-01T00:00:00Z"
        });
        let enroll_body = serde_json::json!({
            "mode": "BOOTSTRAP",
            "device_id": device_id,
            "e2ee_key_version": 0,
            "trusted_devices": []
        })
        .to_string();
        let devices_body = serde_json::to_string(&vec![enrolled_device.clone()]).unwrap();
        let device_body = serde_json::to_string(&enrolled_device).unwrap();
        let recovery_err_body = serde_json::json!({
            "code": "BROKER_VAULT_RECOVERY_REQUIRED",
            "message": "Existing broker vault requires explicit recovery"
        })
        .to_string();

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut buffer = [0; 8192];
                let n = socket.read(&mut buffer).await.unwrap();
                let request = String::from_utf8_lossy(&buffer[..n]);
                let (status, body) = if request.starts_with("POST /api/v1/sync/team/devices ") {
                    ("200 OK", enroll_body.as_str())
                } else if request.starts_with("POST /api/v1/sync/team/keys/initialize ") {
                    ("409 Conflict", recovery_err_body.as_str())
                } else if request.starts_with("GET /api/v1/sync/team/devices?scope=my ") {
                    ("200 OK", devices_body.as_str())
                } else {
                    ("200 OK", device_body.as_str())
                };
                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                socket.write_all(response.as_bytes()).await.unwrap();
            }
        });

        let service = DeviceEnrollService::new(store.clone(), &url, "test".into(), None);

        // Initial enrollment on replacement device hits BROKER_VAULT_RECOVERY_REQUIRED -> ORPHANED.
        let enrolled = service.enable_sync("test-token").await.unwrap();
        assert_eq!(enrolled.state, SyncState::Orphaned);
        assert_eq!(enrolled.device_id, device_id);
        assert!(!enrolled.needs_pairing);
        assert!(enrolled.trusted_devices.is_empty());

        // Subsequent state detection also resolves ORPHANED (not REGISTERED with nobody to pair with).
        let detected = service.get_sync_state("test-token").await.unwrap();
        assert_eq!(detected.state, SyncState::Orphaned);
        assert!(detected.trusted_devices.is_empty());

        server.abort();
    }

    #[tokio::test]
    async fn legacy_only_installations_require_enrollment() {
        let store = Arc::new(MemorySecrets::default());
        store
            .set_secret(LEGACY_SYNC_DEVICE_ID_KEY, "old-device")
            .unwrap();
        let service = DeviceEnrollService::new(store, "http://127.0.0.1:1", "test".into(), None);
        let state = service.get_sync_state("test-token").await.unwrap();
        assert_eq!(state.state, SyncState::Fresh);
        assert!(state.device_id.is_none());
    }

    #[tokio::test]
    async fn trusted_device_lookup_failure_is_not_an_empty_device_list() {
        let store = Arc::new(MemorySecrets::default());
        let service = DeviceEnrollService::new(store, "http://127.0.0.1:1", "test".into(), None);
        let error = service.get_trusted_devices("test-token").await.unwrap_err();
        assert!(error.message.contains("Failed to list trusted devices"));
    }

    #[tokio::test]
    async fn guarded_clear_skips_when_device_or_nonce_changed_and_clears_on_match() {
        let store = Arc::new(MemorySecrets::default());
        let service =
            DeviceEnrollService::new(store.clone(), "http://127.0.0.1:1", "test".into(), None);

        let initial = SyncIdentity {
            version: 2,
            device_id: Some("dev-1".to_string()),
            device_nonce: Some("nonce-1".to_string()),
            root_key: Some("root-key-1".to_string()),
            key_version: Some(1),
            ..Default::default()
        };
        service.save_identity(&initial).unwrap();
        let captured = read_enrollment_binding(store.as_ref())
            .await
            .unwrap()
            .expect("captured binding");

        // Nonce-only replacement must block guarded clear.
        service
            .save_identity(&SyncIdentity {
                device_nonce: Some("nonce-2".to_string()),
                ..initial.clone()
            })
            .unwrap();
        assert!(!service
            .clear_sync_data_with_guard(EnrollmentClearGuard::IfMatches(Some(&captured)))
            .await
            .unwrap());
        assert_eq!(
            service.read_identity().unwrap().root_key.as_deref(),
            Some("root-key-1")
        );

        // Device-id replacement must block guarded clear.
        service
            .save_identity(&SyncIdentity {
                device_id: Some("dev-2".to_string()),
                ..initial.clone()
            })
            .unwrap();
        assert!(!service
            .clear_sync_data_with_guard(EnrollmentClearGuard::IfMatches(Some(&captured)))
            .await
            .unwrap());
        assert_eq!(
            service.read_identity().unwrap().device_id.as_deref(),
            Some("dev-2")
        );

        // Reset started with no local device must not wipe a concurrently enrolled device.
        assert!(!service
            .clear_sync_data_with_guard(EnrollmentClearGuard::IfMatches(None))
            .await
            .unwrap());
        assert_eq!(
            service.read_identity().unwrap().device_id.as_deref(),
            Some("dev-2")
        );

        // Exact match clears root_key, device_id, and signing key while preserving nonce.
        service.save_identity(&initial).unwrap();
        let _ = signing::load_or_create_device_signing_key(store.as_ref()).unwrap();
        assert!(signing::load_device_signing_key(store.as_ref())
            .unwrap()
            .is_some());
        assert!(service
            .clear_sync_data_with_guard(EnrollmentClearGuard::IfMatches(Some(&captured)))
            .await
            .unwrap());
        let after = service.read_identity().unwrap();
        assert!(after.device_id.is_none());
        assert!(after.root_key.is_none());
        assert_eq!(after.device_nonce.as_deref(), Some("nonce-1"));
        assert!(signing::load_device_signing_key(store.as_ref())
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn signed_bootstrap_and_legacy_bind_produce_verifiable_ed25519_proofs() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let store = Arc::new(MemorySecrets::default());
        let team_id = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
        let user_id = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
        let device_id = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
        let challenge = "chal-bootstrap-1";
        let nonce = "nonce-bootstrap-1";

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let captured_commit = Arc::new(std::sync::Mutex::new(None::<serde_json::Value>));
        let captured_bind = Arc::new(std::sync::Mutex::new(None::<serde_json::Value>));
        let commit_ref = Arc::clone(&captured_commit);
        let bind_ref = Arc::clone(&captured_bind);

        let server = tokio::spawn(async move {
            let expected_routes = [
                "POST /api/v1/sync/team/devices".to_string(),
                "POST /api/v1/sync/team/keys/initialize".to_string(),
                "POST /api/v1/sync/team/keys/initialize/commit".to_string(),
                format!("POST /api/v1/sync/team/devices/{device_id}/signing-key/challenge"),
                format!("POST /api/v1/sync/team/devices/{device_id}/signing-key/bind"),
            ];
            for (step, expected_route) in expected_routes.iter().enumerate() {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut buffer = [0u8; 8192];
                let n = socket.read(&mut buffer).await.unwrap();
                let raw = String::from_utf8_lossy(&buffer[..n]).to_string();
                let request_line = raw.lines().next().unwrap_or("");
                let method_and_path: String = request_line
                    .split_whitespace()
                    .take(2)
                    .collect::<Vec<_>>()
                    .join(" ");
                assert_eq!(
                    &method_and_path, expected_route,
                    "unexpected HTTP route at step {step}"
                );
                let body_str = raw.split("\r\n\r\n").nth(1).unwrap_or("");
                let body_json: serde_json::Value =
                    serde_json::from_str(body_str).unwrap_or(serde_json::Value::Null);

                let (status, resp_body) = match step {
                    0 => (
                        "200 OK",
                        serde_json::json!({
                            "mode": "BOOTSTRAP",
                            "device_id": device_id,
                            "e2ee_key_version": 1
                        })
                        .to_string(),
                    ),
                    1 => (
                        "200 OK",
                        serde_json::json!({
                            "mode": "BOOTSTRAP",
                            "challenge": challenge,
                            "nonce": nonce,
                            "key_version": 1,
                            "team_id": team_id,
                            "user_id": user_id
                        })
                        .to_string(),
                    ),
                    2 => {
                        *commit_ref.lock().unwrap() = Some(body_json);
                        (
                            "200 OK",
                            serde_json::json!({
                                "success": true,
                                "key_state": "ACTIVE"
                            })
                            .to_string(),
                        )
                    }
                    3 => (
                        "200 OK",
                        serde_json::json!({
                            "challenge": "chal-legacy-2",
                            "nonce": "nonce-legacy-2",
                            "key_version": 1,
                            "team_id": team_id,
                            "user_id": user_id
                        })
                        .to_string(),
                    ),
                    _ => {
                        *bind_ref.lock().unwrap() = Some(body_json);
                        (
                            "200 OK",
                            serde_json::json!({
                                "success": true,
                                "already_bound": false,
                                "key_version": 1
                            })
                            .to_string(),
                        )
                    }
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                    resp_body.len()
                );
                socket.write_all(resp.as_bytes()).await.unwrap();
            }
        });

        let service = DeviceEnrollService::new(store.clone(), &url, "MacBook".into(), None);
        let enabled = service.enable_sync("tok").await.unwrap();
        assert_eq!(enabled.state, SyncState::Ready);

        let commit = captured_commit
            .lock()
            .unwrap()
            .clone()
            .expect("commit body");
        let pub_key = commit["signing_public_key"]
            .as_str()
            .expect("signing_public_key");
        let proof = commit["signing_key_proof"]
            .as_str()
            .expect("signing_key_proof");
        let expected_msg = signing::build_device_bind_message(&signing::DeviceBindParams {
            purpose: signing::DeviceBindPurpose::Bootstrap,
            team_id,
            user_id,
            device_id,
            key_version: 1,
            challenge,
            nonce,
            signing_public_key: pub_key,
        });
        signing::verify_ed25519_signature(pub_key, &expected_msg, proof)
            .expect("valid bootstrap signing proof");

        // Now verify bind_legacy_device_signing_key hits /signing-key/bind and signs cleanly.
        let bound = service.bind_legacy_device_signing_key("tok").await.unwrap();
        assert!(bound.success);
        assert!(!bound.already_bound);
        let bind_body = captured_bind.lock().unwrap().clone().expect("bind body");
        assert_eq!(bind_body["signing_public_key"].as_str(), Some(pub_key));
        let bind_sig = bind_body["signature"].as_str().expect("bind signature");
        let bind_msg = signing::build_device_bind_message(&signing::DeviceBindParams {
            purpose: signing::DeviceBindPurpose::BindSigningKey,
            team_id,
            user_id,
            device_id,
            key_version: 1,
            challenge: "chal-legacy-2",
            nonce: "nonce-legacy-2",
            signing_public_key: pub_key,
        });
        signing::verify_ed25519_signature(pub_key, &bind_msg, bind_sig)
            .expect("valid legacy bind proof");

        server.await.unwrap();
    }

    #[tokio::test]
    async fn bind_legacy_device_signing_key_recovers_from_lost_response_409() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let store = Arc::new(MemorySecrets::default());
        let device_id = "dddddddd-dddd-4ddd-8ddd-dddddddddddd";
        let local_kp = signing::load_or_create_device_signing_key(store.as_ref()).unwrap();
        let local_pub = local_kp.public_key_b64();

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let pub_for_server = local_pub.clone();

        let server = tokio::spawn(async move {
            let expected = [
                format!("POST /api/v1/sync/team/devices/{device_id}/signing-key/challenge"),
                format!("GET /api/v1/sync/team/devices/{device_id}"),
            ];
            for (step, expected_route) in expected.iter().enumerate() {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut buffer = [0u8; 8192];
                let n = socket.read(&mut buffer).await.unwrap();
                let raw = String::from_utf8_lossy(&buffer[..n]);
                let method_and_path: String = raw
                    .lines()
                    .next()
                    .unwrap_or("")
                    .split_whitespace()
                    .take(2)
                    .collect::<Vec<_>>()
                    .join(" ");
                assert_eq!(&method_and_path, expected_route);

                let (status, resp_body) = if step == 0 {
                    (
                        "409 Conflict",
                        serde_json::json!({
                            "error": "SIGNING_KEY_ALREADY_BOUND",
                            "message": "Signing key is already bound"
                        })
                        .to_string(),
                    )
                } else {
                    (
                        "200 OK",
                        serde_json::json!({
                            "id": device_id,
                            "user_id": "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
                            "display_name": "MacBook",
                            "platform": "mac",
                            "device_public_key": null,
                            "signing_public_key": pub_for_server,
                            "trust_state": "trusted",
                            "trusted_key_version": 2,
                            "os_version": "macOS",
                            "app_version": "3.15.0",
                            "last_seen_at": null,
                            "created_at": "2026-01-01T00:00:00Z"
                        })
                        .to_string(),
                    )
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                    resp_body.len()
                );
                socket.write_all(resp.as_bytes()).await.unwrap();
            }
        });

        let service = DeviceEnrollService::new(store.clone(), &url, "MacBook".into(), None);
        service
            .save_identity(&SyncIdentity {
                version: 2,
                device_id: Some(device_id.to_string()),
                device_nonce: Some("nonce-lost-resp".to_string()),
                root_key: Some("root-key-1".to_string()),
                key_version: Some(2),
                ..Default::default()
            })
            .unwrap();

        let bound = service
            .bind_legacy_device_signing_key("tok")
            .await
            .expect("idempotent lost-response recovery");
        assert!(bound.success);
        assert!(bound.already_bound);
        assert_eq!(bound.key_version, 2);
        assert_eq!(
            signing::load_device_signing_key(store.as_ref())
                .unwrap()
                .map(|k| k.public_key_b64()),
            Some(local_pub)
        );
        server.await.unwrap();
    }

    #[tokio::test]
    async fn bind_legacy_device_signing_key_rolls_back_fresh_key_on_recent_auth_failure() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let store = Arc::new(MemorySecrets::default());
        let device_id = "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee";

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());

        let server = tokio::spawn(async move {
            let expected = [
                format!("POST /api/v1/sync/team/devices/{device_id}/signing-key/challenge"),
                format!("POST /api/v1/sync/team/devices/{device_id}/signing-key/bind"),
            ];
            for (step, expected_route) in expected.iter().enumerate() {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut buffer = [0u8; 8192];
                let n = socket.read(&mut buffer).await.unwrap();
                let raw = String::from_utf8_lossy(&buffer[..n]);
                let method_and_path: String = raw
                    .lines()
                    .next()
                    .unwrap_or("")
                    .split_whitespace()
                    .take(2)
                    .collect::<Vec<_>>()
                    .join(" ");
                assert_eq!(&method_and_path, expected_route);

                let (status, resp_body) = if step == 0 {
                    (
                        "200 OK",
                        serde_json::json!({
                            "challenge": "chal-rollback-1",
                            "nonce": "nonce-rollback-1",
                            "key_version": 1,
                            "team_id": "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
                            "user_id": "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb"
                        })
                        .to_string(),
                    )
                } else {
                    (
                        "403 Forbidden",
                        serde_json::json!({
                            "error": "RECENT_AUTH_REQUIRED",
                            "message": "Recent sign-in required"
                        })
                        .to_string(),
                    )
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                    resp_body.len()
                );
                socket.write_all(resp.as_bytes()).await.unwrap();
            }
        });

        let service = DeviceEnrollService::new(store.clone(), &url, "MacBook".into(), None);
        service
            .save_identity(&SyncIdentity {
                version: 2,
                device_id: Some(device_id.to_string()),
                device_nonce: Some("nonce-rollback".to_string()),
                root_key: Some("root-key-1".to_string()),
                key_version: Some(1),
                ..Default::default()
            })
            .unwrap();
        assert!(signing::load_device_signing_key(store.as_ref())
            .unwrap()
            .is_none());

        let err = service
            .bind_legacy_device_signing_key("tok")
            .await
            .expect_err("must fail with RECENT_AUTH_REQUIRED");
        assert_eq!(err.code, "RECENT_AUTH_REQUIRED");
        // Freshly created local signing key must be rolled back so the device does not
        // send signatures for an unbound key on subsequent requests.
        assert!(signing::load_device_signing_key(store.as_ref())
            .unwrap()
            .is_none());
        server.await.unwrap();
    }

    #[tokio::test]
    async fn try_auto_bind_legacy_signing_key_gates_on_session_and_retries_after_fresh_login() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let request_count = Arc::new(AtomicUsize::new(0));
        let server_requests = Arc::clone(&request_count);
        let server = tokio::spawn(async move {
            // Attempt 1: challenge OK, bind returns RECENT_AUTH_REQUIRED (2 HTTP calls).
            // Attempt 2 (after reset_legacy_signing_bind_attempt): challenge OK, bind OK (2 HTTP calls).
            for step in 0..4 {
                let (mut stream, _) = listener.accept().await.unwrap();
                server_requests.fetch_add(1, Ordering::SeqCst);
                let mut buf = vec![0u8; 8192];
                let n = stream.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                let (status, body) = match step {
                    0 | 2 => {
                        assert!(req.contains("/signing-key/challenge"));
                        (
                            "200 OK",
                            r#"{"challenge":"chal-auto","nonce":"nonce-auto","expires_at":"2099-01-01T00:00:00Z","team_id":"11111111-1111-7111-8111-111111111111","user_id":"22222222-2222-7222-8222-222222222222","key_version":1}"#,
                        )
                    }
                    1 => {
                        assert!(req.contains("/signing-key/bind"));
                        (
                            "403 Forbidden",
                            r#"{"code":"RECENT_AUTH_REQUIRED","message":"Recent interactive sign-in required"}"#,
                        )
                    }
                    _ => {
                        assert!(req.contains("/signing-key/bind"));
                        (
                            "200 OK",
                            r#"{"success":true,"already_bound":false,"key_version":1}"#,
                        )
                    }
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(resp.as_bytes()).await.unwrap();
            }
        });

        let store = Arc::new(MemorySecrets::default());
        let service = DeviceEnrollService::new(
            store.clone(),
            &format!("http://{addr}"),
            "Legacy Mac".to_string(),
            Some("3.15.0".to_string()),
        );
        let runtime = crate::engine::DeviceSyncRuntimeState::new();
        let token_calls = Arc::new(AtomicUsize::new(0));

        // 1. Fresh (unenrolled) device: zero token lookups, zero network calls.
        let tc = Arc::clone(&token_calls);
        assert!(
            !service
                .try_auto_bind_legacy_signing_key(&runtime, || async move {
                    tc.fetch_add(1, Ordering::SeqCst);
                    Ok("tok".to_string())
                })
                .await
        );
        assert_eq!(token_calls.load(Ordering::SeqCst), 0);
        assert!(!runtime.legacy_signing_bind_attempted());

        // Seed legacy v3.14 identity (has root key, no signing key).
        service
            .save_identity(&SyncIdentity {
                version: 2,
                device_id: Some("33333333-3333-7333-8333-333333333333".to_string()),
                device_nonce: Some("nonce-auto-dev".to_string()),
                root_key: Some("root-key-1".to_string()),
                key_version: Some(1),
                ..Default::default()
            })
            .unwrap();

        // 2. Startup with stale auth hits RECENT_AUTH_REQUIRED -> rolls back key & marks attempted.
        let tc = Arc::clone(&token_calls);
        assert!(
            !service
                .try_auto_bind_legacy_signing_key(&runtime, || async move {
                    tc.fetch_add(1, Ordering::SeqCst);
                    Ok("stale-tok".to_string())
                })
                .await
        );
        assert_eq!(token_calls.load(Ordering::SeqCst), 1);
        assert!(runtime.legacy_signing_bind_attempted());
        assert!(signing::load_device_signing_key(store.as_ref())
            .unwrap()
            .is_none());

        // 3. Subsequent startup/resume in the same session does NOT loop or mint tokens.
        let tc = Arc::clone(&token_calls);
        assert!(
            !service
                .try_auto_bind_legacy_signing_key(&runtime, || async move {
                    tc.fetch_add(1, Ordering::SeqCst);
                    Ok("stale-tok-2".to_string())
                })
                .await
        );
        assert_eq!(token_calls.load(Ordering::SeqCst), 1);

        // 4. Fresh interactive sign-in re-arms auto-bind and succeeds cleanly.
        runtime.reset_legacy_signing_bind_attempt();
        let tc = Arc::clone(&token_calls);
        assert!(
            service
                .try_auto_bind_legacy_signing_key(&runtime, || async move {
                    tc.fetch_add(1, Ordering::SeqCst);
                    Ok("fresh-tok".to_string())
                })
                .await
        );
        assert_eq!(token_calls.load(Ordering::SeqCst), 2);
        assert!(signing::load_device_signing_key(store.as_ref())
            .unwrap()
            .is_some());

        // 5. Once bound, even after a reset/re-login, zero token lookups or network calls occur.
        runtime.reset_legacy_signing_bind_attempt();
        let tc = Arc::clone(&token_calls);
        assert!(
            !service
                .try_auto_bind_legacy_signing_key(&runtime, || async move {
                    tc.fetch_add(1, Ordering::SeqCst);
                    Ok("unused-tok".to_string())
                })
                .await
        );
        assert_eq!(token_calls.load(Ordering::SeqCst), 2);
        assert_eq!(request_count.load(Ordering::SeqCst), 4);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn bind_legacy_signing_key_rolls_back_on_any_4xx_and_uncommitted_5xx() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            // Case 1: challenge OK, bind returns 429 Too Many Requests -> rolled back.
            // Case 2: challenge OK, bind returns 503 Service Unavailable, GET /devices/{id}
            //         shows signing_public_key: null -> rolled back.
            for step in 0..5 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 8192];
                let n = stream.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                let (status, body) = match step {
                    0 | 2 => {
                        assert!(req.contains("/signing-key/challenge"));
                        (
                            "200 OK",
                            r#"{"challenge":"chal-rb","nonce":"nonce-rb","expires_at":"2099-01-01T00:00:00Z","team_id":"11111111-1111-7111-8111-111111111111","user_id":"22222222-2222-7222-8222-222222222222","key_version":1}"#,
                        )
                    }
                    1 => {
                        assert!(req.contains("/signing-key/bind"));
                        (
                            "429 Too Many Requests",
                            r#"{"code":"RATE_LIMITED","message":"Slow down"}"#,
                        )
                    }
                    3 => {
                        assert!(req.contains("/signing-key/bind"));
                        (
                            "503 Service Unavailable",
                            r#"{"code":"INTERNAL","message":"Temporary outage"}"#,
                        )
                    }
                    _ => {
                        assert!(req.contains(
                            "GET /api/v1/sync/team/devices/33333333-3333-7333-8333-333333333333"
                        ));
                        (
                            "200 OK",
                            r#"{"id":"33333333-3333-7333-8333-333333333333","user_id":"22222222-2222-7222-8222-222222222222","display_name":"Legacy Mac","platform":"macos","device_public_key":null,"signing_public_key":null,"trust_state":"trusted","trusted_key_version":1,"os_version":null,"app_version":"3.15.0","last_seen_at":null,"created_at":"2026-01-01T00:00:00Z"}"#,
                        )
                    }
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(resp.as_bytes()).await.unwrap();
            }
        });

        let store = Arc::new(MemorySecrets::default());
        let service = DeviceEnrollService::new(
            store.clone(),
            &format!("http://{addr}"),
            "Legacy Mac".to_string(),
            Some("3.15.0".to_string()),
        );
        service
            .save_identity(&SyncIdentity {
                version: 2,
                device_id: Some("33333333-3333-7333-8333-333333333333".to_string()),
                device_nonce: Some("nonce-rb-dev".to_string()),
                root_key: Some("root-key-1".to_string()),
                key_version: Some(1),
                ..Default::default()
            })
            .unwrap();

        // 429 must roll back fresh key.
        let err = service
            .bind_legacy_device_signing_key("tok")
            .await
            .expect_err("429 should fail");
        assert_eq!(err.code, "RATE_LIMITED");
        assert!(signing::load_device_signing_key(store.as_ref())
            .unwrap()
            .is_none());

        // 503 confirmed uncommitted via GET /devices/{id} must also roll back fresh key.
        let err = service
            .bind_legacy_device_signing_key("tok")
            .await
            .expect_err("503 should fail");
        assert_eq!(err.code, "INTERNAL");
        assert!(signing::load_device_signing_key(store.as_ref())
            .unwrap()
            .is_none());
        server.await.unwrap();
    }

    #[tokio::test]
    async fn enable_sync_preserves_device_limit_exceeded_code() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 8192];
            let n = stream.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]);
            assert!(
                req.contains("POST /api/v1/sync/team/devices "),
                "unexpected request: {req}"
            );
            let body = r#"{"code":"DEVICE_LIMIT_EXCEEDED","message":"Device limit reached (6)"}"#;
            let resp = format!(
                "HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(resp.as_bytes()).await.unwrap();
        });

        let store = Arc::new(MemorySecrets::default());
        let service = DeviceEnrollService::new(
            store,
            &format!("http://{addr}"),
            "Test Mac".to_string(),
            Some("3.15.0".to_string()),
        );

        let err = service
            .enable_sync("tok")
            .await
            .expect_err("device limit refusal should fail");
        assert_eq!(err.code, "DEVICE_LIMIT_EXCEEDED");
        assert!(
            err.message
                .starts_with("API error (403): DEVICE_LIMIT_EXCEEDED:"),
            "unexpected enrollment error message: {}",
            err.message
        );
        server.await.unwrap();
    }
}
