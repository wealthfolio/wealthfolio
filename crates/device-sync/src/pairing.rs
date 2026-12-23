//! Rust-owned pairing session state and E2EE key exchange orchestration.
//!
//! Keeps all pairing secrets (`ephemeral_secret_key`, `session_key`, `root_key`, `device_nonce`)
//! strictly inside Rust memory (wrapped in `Zeroizing` and redacted from `Debug`),
//! exposing only opaque session handles and display fields (`code`, `sas`) to UI runtimes.

use std::fmt;
use std::future::Future;

use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use chrono::{DateTime, Utc};
use log::{debug, info, warn};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zeroize::Zeroizing;

use wealthfolio_core::errors::{
    SYNC_IDENTITY_CHANGED, SYNC_PAIRING_SESSION_EXPIRED, SYNC_PAIRING_SESSION_INVALID,
};
use wealthfolio_core::secrets::{update_existing_sync_identity, SecretStore, SYNC_IDENTITY_KEY};

use crate::crypto;
use crate::engine::DeviceSyncRuntimeState;
use crate::enroll_service::{enroll_operation_lock, EnrollmentBinding, SyncIdentity};
use crate::error::DeviceSyncError;
use crate::signing;
use crate::time::parse_sync_datetime_to_utc;
use crate::{
    ClaimPairingRequest, CompletePairingRequest, ConfirmPairingRequest, CreatePairingRequest,
    DeviceSyncClient, PairingStatus, SuccessResponse,
};

const RK_TRANSFER_V1_PAYLOAD_TYPE: &str = "rk_transfer_v1";
const RK_TRANSFER_V2_PAYLOAD_TYPE: &str = "rk_transfer_v2";

fn err_invalid_session(detail: &str) -> String {
    format!("{SYNC_PAIRING_SESSION_INVALID}: {detail}")
}

fn err_expired_session(detail: &str) -> String {
    format!("{SYNC_PAIRING_SESSION_EXPIRED}: {detail}")
}

fn err_identity_changed(detail: &str) -> String {
    format!("{SYNC_IDENTITY_CHANGED}: {detail}")
}

fn err_pairing_update_required(detail: &str) -> String {
    format!("PAIRING_UPDATE_REQUIRED: {detail}")
}

fn err_pairing_signing_key_required(detail: &str) -> String {
    format!("PAIRING_SIGNING_KEY_REQUIRED: {detail}")
}

fn map_client_error(err: DeviceSyncError) -> String {
    match err {
        DeviceSyncError::InvalidRequest(msg)
            if msg.starts_with(SYNC_PAIRING_SESSION_INVALID)
                || msg.starts_with(SYNC_PAIRING_SESSION_EXPIRED) =>
        {
            msg
        }
        other => other.to_string(),
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Sanitized Public Types (Zero Secret Fields)
// ─────────────────────────────────────────────────────────────────────────────

/// Returned when the trusted device opens a pairing session.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StartedPairingSession {
    pub handle_id: String,
    pub pairing_id: String,
    pub code: String,
    pub key_version: i32,
    pub expires_at: String,
    pub require_sas: bool,
}

/// Returned when polling an issuer pairing session.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PolledPairingSession {
    pub status: PairingStatus,
    pub claimed: bool,
    pub claimer_device_id: Option<String>,
    pub sas: Option<String>,
}

/// Returned when the new device claims a pairing session with a code.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ClaimedPairingSession {
    pub handle_id: String,
    pub pairing_id: String,
    pub sas: String,
    pub e2ee_key_version: i32,
    pub require_sas: bool,
    pub expires_at: String,
}

/// Returned when the new device polls for the encrypted key bundle.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PolledPairingKeys {
    pub received: bool,
    pub status: PairingStatus,
    pub key_version: Option<i32>,
}

/// Internal result of approving an issuer pairing session on Cloud.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApproveIssuerOutcome {
    pub pairing_id: String,
    pub already_completed: bool,
}

/// Internal result of claimer key-only exchange (credential persistence + cloud confirm).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletedClaimerKeyExchange {
    pub device_id: String,
    pub key_version: i32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct KeyBundleSerializeRef<'a> {
    version: i32,
    root_key: &'a str,
    key_version: i32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct KeyBundleDeserialize {
    #[serde(default = "default_key_bundle_version")]
    _version: i32,
    root_key: String,
    key_version: i32,
}

#[derive(Deserialize)]
struct PairingV2BundleEnvelope {
    v: u32,
    encrypted_key_bundle: String,
    signature: String,
}

fn default_key_bundle_version() -> i32 {
    1
}

// ─────────────────────────────────────────────────────────────────────────────
// Minimal Per-Profile Session Slot (Generation-Gated, Zeroized, Debug-Redacted)
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Default)]
pub(crate) struct PairingSlot {
    /// Bumped on every clear, cancel, or replacement so late start/claim responses
    /// cannot resurrect cleared sessions or overwrite newer ones.
    generation: u64,
    entry: Option<PairingSlotEntry>,
}

impl fmt::Debug for PairingSlot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PairingSlot")
            .field("generation", &self.generation)
            .field("entry", &self.entry)
            .finish()
    }
}

enum PairingSlotEntry {
    Active(Box<ActivePairingSession>),
    /// Secret-free tombstone retained after issuer completion so a lost IPC/HTTP
    /// response back to JS can still resolve `status: Completed` via `poll_issuer_session`.
    CompletedIssuer {
        handle_id: String,
    },
}

impl fmt::Debug for PairingSlotEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Active(session) => f.debug_tuple("Active").field(session).finish(),
            Self::CompletedIssuer { handle_id } => f
                .debug_struct("CompletedIssuer")
                .field("handle_id", handle_id)
                .finish(),
        }
    }
}

struct ActivePairingSession {
    handle_id: String,
    pairing_id: String,
    enrollment: EnrollmentBinding,
    ephemeral_secret_key: Zeroizing<String>,
    ephemeral_public_key: String,
    expires_at: DateTime<Utc>,
    in_flight: bool,
    role: PairingRoleState,
}

impl fmt::Debug for ActivePairingSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ActivePairingSession")
            .field("handle_id", &self.handle_id)
            .field("pairing_id", &self.pairing_id)
            .field("enrollment", &self.enrollment)
            .field("ephemeral_secret_key", &"[REDACTED]")
            .field("ephemeral_public_key", &self.ephemeral_public_key)
            .field("expires_at", &self.expires_at)
            .field("in_flight", &self.in_flight)
            .field("role", &self.role)
            .finish()
    }
}

enum PairingRoleState {
    Issuer(IssuerSessionState),
    Claimer(ClaimerSessionState),
}

impl fmt::Debug for PairingRoleState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Issuer(s) => f.debug_tuple("Issuer").field(s).finish(),
            Self::Claimer(s) => f.debug_tuple("Claimer").field(s).finish(),
        }
    }
}

struct IssuerSessionState {
    key_version: i32,
    issuer_signing_pub: String,
    claimer_device_id: Option<String>,
    claimer_public_key: Option<String>,
    v2_transcript: Option<String>,
    session_key: Option<Zeroizing<String>>,
    sas: Option<String>,
}

impl fmt::Debug for IssuerSessionState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IssuerSessionState")
            .field("key_version", &self.key_version)
            .field("issuer_signing_pub", &self.issuer_signing_pub)
            .field("claimer_device_id", &self.claimer_device_id)
            .field("claimer_public_key", &self.claimer_public_key)
            .field("is_v2", &self.v2_transcript.is_some())
            .field(
                "session_key",
                &self.session_key.as_ref().map(|_| "[REDACTED]"),
            )
            .field("sas", &self.sas.as_ref().map(|_| "[PRESENT]"))
            .finish()
    }
}

#[derive(Debug, Clone)]
struct ClaimerV2Context {
    issuer_signing_pub: String,
    claimer_signing_pub: String,
    transcript: String,
    key_version: i32,
}

struct ClaimerSessionState {
    session_key: Zeroizing<String>,
    v2: ClaimerV2Context,
    received_keys: Option<ClaimerReceivedKeys>,
}

impl fmt::Debug for ClaimerSessionState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClaimerSessionState")
            .field("session_key", &"[REDACTED]")
            .field("is_v2", &true)
            .field("received_keys", &self.received_keys)
            .finish()
    }
}

struct ClaimerReceivedKeys {
    root_key: Zeroizing<String>,
    key_version: i32,
}

impl fmt::Debug for ClaimerReceivedKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClaimerReceivedKeys")
            .field("root_key", &"[REDACTED]")
            .field("key_version", &self.key_version)
            .finish()
    }
}

impl PairingSlot {
    fn clear(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.entry = None;
    }

    /// Look up an active, non-expired session matching `handle_id`.
    /// Immediately drops and zeroizes any expired session before returning `SYNC_PAIRING_SESSION_EXPIRED`.
    fn active_checked_mut(&mut self, handle_id: &str) -> Result<&mut ActivePairingSession, String> {
        let is_expired_match = matches!(
            &self.entry,
            Some(PairingSlotEntry::Active(s)) if s.handle_id == handle_id && Utc::now() > s.expires_at
        );
        if is_expired_match {
            self.clear();
            return Err(err_expired_session("Pairing session expired"));
        }
        match self.entry.as_mut() {
            Some(PairingSlotEntry::Active(s)) if s.handle_id == handle_id => Ok(s),
            _ => Err(err_invalid_session("Pairing session is no longer active")),
        }
    }
}

/// RAII guard that clears `in_flight` if a completion/restore call returns or is cancelled.
pub struct PairingInFlightGuard<'a> {
    runtime: &'a DeviceSyncRuntimeState,
    handle_id: String,
}

impl Drop for PairingInFlightGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut slot) = self.runtime.pairing.lock() {
            if let Some(PairingSlotEntry::Active(session)) = slot.entry.as_mut() {
                if session.handle_id == self.handle_id {
                    session.in_flight = false;
                }
            }
        }
    }
}

impl DeviceSyncRuntimeState {
    /// Drop and zeroize any active pairing session and invalidate in-flight start/claim calls.
    pub fn clear_pairing_sessions(&self) {
        if let Ok(mut slot) = self.pairing.lock() {
            slot.clear();
        }
    }

    /// True if `handle_id` is still the active, non-expired pairing handle.
    pub fn is_pairing_handle_active(&self, handle_id: &str) -> bool {
        let Ok(mut slot) = self.pairing.lock() else {
            return false;
        };
        slot.active_checked_mut(handle_id).is_ok()
    }

    /// Remove and zeroize `handle_id` after successful claimer handoff or terminal status.
    ///
    /// Unlike `clear_pairing_sessions()`, finishing an already-terminated handle is not a
    /// profile teardown, so it drops the entry without bumping `generation`—avoiding a race
    /// where a late poll for an expired code invalidates a newly requested code.
    pub fn finish_pairing_handle(&self, handle_id: &str) {
        if let Ok(mut slot) = self.pairing.lock() {
            let matches = match &slot.entry {
                Some(PairingSlotEntry::Active(s)) => s.handle_id == handle_id,
                Some(PairingSlotEntry::CompletedIssuer { handle_id: id }) => id == handle_id,
                None => false,
            };
            if matches {
                slot.entry = None;
            }
        }
    }

    /// Replace an active issuer session with a secret-free completion tombstone so
    /// lost IPC/HTTP responses can still resolve `status: Completed` via `poll_issuer_session`.
    fn mark_issuer_completed(&self, handle_id: &str) {
        if let Ok(mut slot) = self.pairing.lock() {
            if matches!(
                &slot.entry,
                Some(PairingSlotEntry::Active(s)) if s.handle_id == handle_id
            ) {
                slot.generation = slot.generation.wrapping_add(1);
                slot.entry = Some(PairingSlotEntry::CompletedIssuer {
                    handle_id: handle_id.to_string(),
                });
            }
        }
    }

    /// Acquire exclusive in-flight ownership for an active, non-expired completion flow.
    pub fn begin_pairing_in_flight(
        &self,
        handle_id: &str,
        expect_issuer: bool,
    ) -> Result<PairingInFlightGuard<'_>, String> {
        let mut slot = self
            .pairing
            .lock()
            .map_err(|_| "Pairing session state unavailable".to_string())?;
        let session = slot.active_checked_mut(handle_id)?;
        let role_matches = matches!(
            (&session.role, expect_issuer),
            (PairingRoleState::Issuer(_), true) | (PairingRoleState::Claimer(_), false)
        );
        if !role_matches {
            return Err(err_invalid_session("Pairing handle role mismatch"));
        }
        if session.in_flight {
            return Err(err_invalid_session(
                "Pairing completion is already in progress",
            ));
        }
        session.in_flight = true;
        Ok(PairingInFlightGuard {
            runtime: self,
            handle_id: handle_id.to_string(),
        })
    }

    #[doc(hidden)]
    pub fn pairing_generation(&self) -> Result<u64, String> {
        self.pairing
            .lock()
            .map(|slot| slot.generation)
            .map_err(|_| "Pairing session state unavailable".to_string())
    }

    /// Install a newly created/claimed session only if no teardown or newer session
    /// advanced the slot generation while awaiting Cloud.
    fn install_pairing_if_generation(
        &self,
        expected_generation: u64,
        session: ActivePairingSession,
    ) -> Result<(), String> {
        let mut slot = self
            .pairing
            .lock()
            .map_err(|_| "Pairing session state unavailable".to_string())?;
        if slot.generation != expected_generation {
            return Err(err_invalid_session("Pairing session was invalidated"));
        }
        slot.generation = slot.generation.wrapping_add(1);
        slot.entry = Some(PairingSlotEntry::Active(Box::new(session)));
        Ok(())
    }

    /// Immediately take and zeroize the matching active session, returning `(device_id, pairing_id)`.
    fn take_pairing_if_matches(&self, handle_id: &str) -> Result<Option<(String, String)>, String> {
        let mut slot = self
            .pairing
            .lock()
            .map_err(|_| "Pairing session state unavailable".to_string())?;
        let matches_active = matches!(
            &slot.entry,
            Some(PairingSlotEntry::Active(s)) if s.handle_id == handle_id
        );
        if matches_active {
            slot.generation = slot.generation.wrapping_add(1);
            if let Some(PairingSlotEntry::Active(session)) = slot.entry.take() {
                return Ok(Some((session.enrollment.device_id, session.pairing_id)));
            }
        }
        if matches!(
            &slot.entry,
            Some(PairingSlotEntry::CompletedIssuer { handle_id: id }) if id == handle_id
        ) {
            slot.clear();
        }
        Ok(None)
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Idempotent Cloud Error Classification
// ─────────────────────────────────────────────────────────────────────────────

pub fn is_pairing_already_approved_error(err: &DeviceSyncError) -> bool {
    match err {
        DeviceSyncError::Api {
            status,
            code,
            message,
            ..
        } if matches!(*status, 400 | 409) => {
            let code = code.to_ascii_lowercase();
            let message = message.to_ascii_lowercase();
            code.contains("already_approved")
                || message.contains("already approved")
                || message.contains("already completed")
        }
        _ => false,
    }
}

pub fn is_pairing_already_confirmed_error(err: &DeviceSyncError) -> bool {
    match err {
        DeviceSyncError::Api {
            status,
            code,
            message,
            ..
        } if matches!(*status, 400 | 409) => {
            let code = code.to_ascii_lowercase();
            let message = message.to_ascii_lowercase();
            code.contains("already_confirmed")
                || message.contains("already confirmed")
                || message.contains("already completed")
        }
        _ => false,
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Helpers for Synchronized Identity Reads
// ─────────────────────────────────────────────────────────────────────────────

/// Read the stored sync identity, preserving transient storage failures (e.g.
/// `SECRET_STORE_UNAVAILABLE`) as distinct from a missing (`Ok(None)`) identity.
fn read_identity_opt(store: &dyn SecretStore) -> Result<Option<SyncIdentity>, String> {
    let Some(json) = store
        .get_secret(SYNC_IDENTITY_KEY)
        .map_err(|e| e.public_error().error_code)?
        .map(Zeroizing::new)
    else {
        return Ok(None);
    };
    serde_json::from_str::<SyncIdentity>(&json)
        .map(Some)
        .map_err(|e| format!("Invalid stored sync identity: {}", e))
}

async fn read_identity_synchronized(store: &dyn SecretStore) -> Result<SyncIdentity, String> {
    let _guard = enroll_operation_lock().lock().await;
    read_identity_opt(store)?
        .ok_or_else(|| "NO_DEVICE: Enroll this device before pairing".to_string())
}

async fn read_existing_identity_synchronized(
    store: &dyn SecretStore,
) -> Result<SyncIdentity, String> {
    let _guard = enroll_operation_lock().lock().await;
    read_identity_opt(store)?
        .ok_or_else(|| err_identity_changed("Device enrollment changed. Start sync setup again."))
}

fn enrollment_from_identity(identity: &SyncIdentity) -> Result<EnrollmentBinding, String> {
    let device_id = identity
        .device_id
        .clone()
        .filter(|id| !id.is_empty())
        .ok_or_else(|| "NO_DEVICE: Enroll this device before pairing".to_string())?;
    let device_nonce = identity
        .device_nonce
        .clone()
        .filter(|n| !n.is_empty())
        .ok_or_else(|| "NO_DEVICE: Enroll this device before pairing".to_string())?;
    Ok(EnrollmentBinding {
        device_id,
        device_nonce: Zeroizing::new(device_nonce),
    })
}

fn identity_matches_enrollment(identity: &SyncIdentity, expected: &EnrollmentBinding) -> bool {
    identity.device_id.as_deref() == Some(expected.device_id.as_str())
        && identity.device_nonce.as_deref() == Some(expected.device_nonce.as_str())
}

// ─────────────────────────────────────────────────────────────────────────────
// Issuer Pairing Operations (Trusted Device)
// ─────────────────────────────────────────────────────────────────────────────

/// Create a new pairing session on Cloud and store its ephemeral secrets inside `runtime`.
///
/// Captures the runtime pairing generation *before* identity lookup or async token acquisition,
/// so a logout, profile switch, or clear during token refresh never creates or installs a session.
pub async fn start_issuer_session<F, Fut>(
    runtime: &DeviceSyncRuntimeState,
    store: &dyn SecretStore,
    client: &DeviceSyncClient,
    token_provider: F,
) -> Result<StartedPairingSession, String>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<String, String>>,
{
    let expected_generation = runtime.pairing_generation()?;
    let identity = read_identity_synchronized(store).await?;
    let enrollment = enrollment_from_identity(&identity)?;
    if identity.root_key.as_deref().is_none_or(str::is_empty) {
        return Err("ROOT_KEY_NOT_FOUND: Root key not found".to_string());
    }

    let token = token_provider().await?;
    if runtime.pairing_generation()? != expected_generation {
        return Err(err_invalid_session("Pairing session was invalidated"));
    }

    let code = crypto::generate_pairing_code();
    let code_hash = crypto::hash_pairing_code(&code);
    let keypair = crypto::generate_ephemeral_keypair();

    let response = client
        .create_pairing(
            &token,
            &enrollment.device_id,
            CreatePairingRequest {
                code_hash,
                ephemeral_public_key: keypair.public_key.clone(),
            },
        )
        .await
        .map_err(map_client_error)?;

    let expires_at = parse_sync_datetime_to_utc(&response.expires_at)
        .map_err(|e| format!("Invalid pairing expiry timestamp: {}", e))?;
    let handle_id = Uuid::new_v4().to_string();

    let device_id_for_cancel = enrollment.device_id.clone();
    let pairing_id = response.pairing_id.clone();

    // Pairing v2 requires a bound Ed25519 signing key on the issuer device.
    let Some(cloud_pub) = response.issuer_signing_pub.clone() else {
        let _ = client
            .cancel_pairing(&token, &device_id_for_cancel, &pairing_id)
            .await;
        return Err(err_pairing_signing_key_required(
            "Sign in again on this device to finish security setup before pairing.",
        ));
    };
    let local_kp = match signing::load_device_signing_key(store) {
        Ok(kp) => kp,
        Err(err) => {
            let _ = client
                .cancel_pairing(&token, &device_id_for_cancel, &pairing_id)
                .await;
            return Err(err);
        }
    };
    let local_matches = local_kp.is_some_and(|kp| kp.public_key_b64() == cloud_pub);
    if !local_matches {
        let _ = client
            .cancel_pairing(&token, &device_id_for_cancel, &pairing_id)
            .await;
        return Err(err_identity_changed(
            "Local device signing key does not match cloud registration",
        ));
    }
    let issuer_signing_pub = cloud_pub;

    if let Err(err) = runtime.install_pairing_if_generation(
        expected_generation,
        ActivePairingSession {
            handle_id: handle_id.clone(),
            pairing_id: pairing_id.clone(),
            enrollment,
            ephemeral_secret_key: keypair.secret_key,
            ephemeral_public_key: keypair.public_key,
            expires_at,
            in_flight: false,
            role: PairingRoleState::Issuer(IssuerSessionState {
                key_version: response.key_version,
                issuer_signing_pub,
                claimer_device_id: None,
                claimer_public_key: None,
                v2_transcript: None,
                session_key: None,
                sas: None,
            }),
        },
    ) {
        let _ = client
            .cancel_pairing(&token, &device_id_for_cancel, &pairing_id)
            .await;
        return Err(err);
    }

    debug!(
        "[DeviceSync] Created issuer pairing session pairing_id={}",
        pairing_id
    );

    Ok(StartedPairingSession {
        handle_id,
        pairing_id,
        code,
        key_version: response.key_version,
        expires_at: response.expires_at,
        require_sas: response.require_sas,
    })
}

/// Poll Cloud for claimer connection and derive the session key + SAS inside Rust.
///
/// Also supports lost-response recovery:
/// - If Rust already completed this handle and left a secret-free tombstone, consumes
///   the tombstone and immediately returns `status: Completed`.
/// - If Cloud already reports `Completed`, clears the local handle and returns `status: Completed`.
pub async fn poll_issuer_session(
    runtime: &DeviceSyncRuntimeState,
    client: &DeviceSyncClient,
    token: &str,
    handle_id: &str,
) -> Result<PolledPairingSession, String> {
    let (
        pairing_id,
        device_id,
        ephemeral_secret_key,
        ephemeral_public_key,
        issuer_key_version,
        issuer_signing_pub,
        expires_at,
    ) = {
        let mut slot = runtime
            .pairing
            .lock()
            .map_err(|_| "Pairing session state unavailable".to_string())?;
        if matches!(
            &slot.entry,
            Some(PairingSlotEntry::CompletedIssuer { handle_id: id }) if id == handle_id
        ) {
            slot.clear();
            return Ok(PolledPairingSession {
                status: PairingStatus::Completed,
                claimed: false,
                claimer_device_id: None,
                sas: None,
            });
        }
        match slot.entry.as_ref() {
            Some(PairingSlotEntry::Active(session)) if session.handle_id == handle_id => {
                match &session.role {
                    PairingRoleState::Issuer(issuer) => (
                        session.pairing_id.clone(),
                        session.enrollment.device_id.clone(),
                        session.ephemeral_secret_key.clone(),
                        session.ephemeral_public_key.clone(),
                        issuer.key_version,
                        issuer.issuer_signing_pub.clone(),
                        session.expires_at,
                    ),
                    PairingRoleState::Claimer(_) => {
                        return Err(err_invalid_session("Pairing handle role mismatch"));
                    }
                }
            }
            _ => {
                return Err(err_invalid_session("Pairing session is no longer active"));
            }
        }
    };

    let response = match client.get_pairing(token, &device_id, &pairing_id).await {
        Ok(response) => response,
        Err(err) => {
            if Utc::now() > expires_at {
                runtime.finish_pairing_handle(handle_id);
                return Ok(PolledPairingSession {
                    status: PairingStatus::Expired,
                    claimed: false,
                    claimer_device_id: None,
                    sas: None,
                });
            }
            return Err(map_client_error(err));
        }
    };

    if matches!(
        response.status,
        PairingStatus::Completed | PairingStatus::Cancelled | PairingStatus::Expired
    ) {
        runtime.finish_pairing_handle(handle_id);
        return Ok(PolledPairingSession {
            status: response.status,
            claimed: false,
            claimer_device_id: response.claimer_device_id,
            sas: None,
        });
    }

    if Utc::now() > expires_at {
        runtime.finish_pairing_handle(handle_id);
        return Ok(PolledPairingSession {
            status: PairingStatus::Expired,
            claimed: false,
            claimer_device_id: response.claimer_device_id,
            sas: None,
        });
    }

    if let (Some(claimer_pub), Some(claimer_device_id)) = (
        response.claimer_ephemeral_pub.clone(),
        response.claimer_device_id.clone(),
    ) {
        let is_v2 = response.protocol_version == Some(2) && response.claimer_signing_pub.is_some();
        if !is_v2 {
            // Reject legacy v1 claimers before approval so the session is cancelled on Cloud.
            let _ = client.cancel_pairing(token, &device_id, &pairing_id).await;
            runtime.finish_pairing_handle(handle_id);
            return Err(err_pairing_update_required(
                "Update Wealthfolio on the other device before pairing.",
            ));
        }
        let shared_secret = Zeroizing::new(crypto::compute_shared_secret(
            &ephemeral_secret_key,
            &claimer_pub,
        )?);
        let session_key = Zeroizing::new(crypto::derive_session_key(&shared_secret, "pairing")?);
        let claimer_sig_pub = response
            .claimer_signing_pub
            .as_deref()
            .ok_or_else(|| err_invalid_session("Pairing v2 missing claimer signing public key"))?;
        signing::validate_ed25519_public_key(claimer_sig_pub)
            .map_err(|_| err_invalid_session("Invalid claimer Ed25519 signing public key"))?;
        let transcript =
            signing::build_pairing_v2_transcript(&signing::PairingV2TranscriptParams {
                session_id: &pairing_id,
                key_version: issuer_key_version,
                issuer_device_id: &device_id,
                claimer_device_id: &claimer_device_id,
                issuer_eph_pub: &ephemeral_public_key,
                claimer_eph_pub: &claimer_pub,
                issuer_signing_pub: &issuer_signing_pub,
                claimer_signing_pub: claimer_sig_pub,
            });
        let sas = crypto::compute_sas_v2(&shared_secret, &transcript)?;

        let mut slot = runtime
            .pairing
            .lock()
            .map_err(|_| "Pairing session state unavailable".to_string())?;
        let session = slot.active_checked_mut(handle_id)?;
        if let PairingRoleState::Issuer(issuer) = &mut session.role {
            issuer.claimer_device_id = Some(claimer_device_id.clone());
            issuer.claimer_public_key = Some(claimer_pub);
            issuer.v2_transcript = Some(transcript);
            issuer.session_key = Some(session_key);
            issuer.sas = Some(sas.clone());
        }

        return Ok(PolledPairingSession {
            status: response.status,
            claimed: true,
            claimer_device_id: Some(claimer_device_id),
            sas: Some(sas),
        });
    }

    Ok(PolledPairingSession {
        status: response.status,
        claimed: false,
        claimer_device_id: None,
        sas: None,
    })
}

/// Issuer step 1: validate active claimed handle and approve pairing on Cloud (idempotent on retry).
pub async fn approve_issuer_pairing(
    runtime: &DeviceSyncRuntimeState,
    client: &DeviceSyncClient,
    token: &str,
    handle_id: &str,
) -> Result<ApproveIssuerOutcome, String> {
    let (pairing_id, device_id) = {
        let mut slot = runtime
            .pairing
            .lock()
            .map_err(|_| "Pairing session state unavailable".to_string())?;
        let session = slot.active_checked_mut(handle_id)?;
        match &session.role {
            PairingRoleState::Issuer(issuer) => {
                if issuer.claimer_public_key.is_none()
                    || issuer.session_key.is_none()
                    || issuer.v2_transcript.is_none()
                {
                    return Err(err_invalid_session("Session not ready for key transfer"));
                }
                (
                    session.pairing_id.clone(),
                    session.enrollment.device_id.clone(),
                )
            }
            PairingRoleState::Claimer(_) => {
                return Err(err_invalid_session("Pairing handle role mismatch"));
            }
        }
    };

    match client.approve_pairing(token, &device_id, &pairing_id).await {
        Ok(_) => Ok(ApproveIssuerOutcome {
            pairing_id,
            already_completed: false,
        }),
        Err(err) => {
            if let Ok(session) = client.get_pairing(token, &device_id, &pairing_id).await {
                if session.status == PairingStatus::Completed {
                    info!(
                        "[DeviceSync] Pairing {} already completed on server",
                        pairing_id
                    );
                    runtime.mark_issuer_completed(handle_id);
                    return Ok(ApproveIssuerOutcome {
                        pairing_id,
                        already_completed: true,
                    });
                }
                if session.status == PairingStatus::Approved {
                    info!(
                        "[DeviceSync] approve_pairing already done, continuing: {}",
                        err
                    );
                    return Ok(ApproveIssuerOutcome {
                        pairing_id,
                        already_completed: false,
                    });
                }
            }
            if is_pairing_already_approved_error(&err) {
                info!(
                    "[DeviceSync] approve_pairing already done, continuing: {}",
                    err
                );
                return Ok(ApproveIssuerOutcome {
                    pairing_id,
                    already_completed: false,
                });
            }
            Err(err.to_string())
        }
    }
}

/// Issuer key-only completion: encrypt `rootKey` under the derived pairing session key,
/// compute SAS proof + HMAC signature, and send the `rk_transfer_v1` bundle to Cloud.
///
/// Re-verifies handle validity *after* `token_provider().await` immediately before
/// dispatching the HTTP request, and replaces secrets with a secret-free tombstone on success.
pub async fn prepare_and_send_issuer_key_bundle<F, Fut>(
    runtime: &DeviceSyncRuntimeState,
    store: &dyn SecretStore,
    client: &DeviceSyncClient,
    token_provider: F,
    handle_id: &str,
) -> Result<(), String>
where
    F: Fn() -> Fut,
    Fut: Future<Output = crate::Result<String>>,
{
    let (
        pairing_id,
        enrollment,
        session_key,
        sas,
        issuer_key_version,
        issuer_signing_pub,
        v2_transcript,
    ) = {
        let mut slot = runtime
            .pairing
            .lock()
            .map_err(|_| "Pairing session state unavailable".to_string())?;
        let session = slot.active_checked_mut(handle_id)?;
        match &session.role {
            PairingRoleState::Issuer(issuer) => {
                let session_key = issuer
                    .session_key
                    .clone()
                    .ok_or_else(|| err_invalid_session("Session not ready for key transfer"))?;
                let sas = issuer
                    .sas
                    .clone()
                    .ok_or_else(|| err_invalid_session("Session SAS not computed"))?;
                (
                    session.pairing_id.clone(),
                    session.enrollment.clone(),
                    session_key,
                    sas,
                    issuer.key_version,
                    issuer.issuer_signing_pub.clone(),
                    issuer.v2_transcript.clone(),
                )
            }
            PairingRoleState::Claimer(_) => {
                return Err(err_invalid_session("Pairing handle role mismatch"));
            }
        }
    };

    let identity = read_existing_identity_synchronized(store).await?;
    if !identity_matches_enrollment(&identity, &enrollment) {
        return Err(err_identity_changed(
            "Device enrollment changed. Start sync setup again.",
        ));
    }
    let root_key = Zeroizing::new(
        identity
            .root_key
            .filter(|k| !k.is_empty())
            .ok_or_else(|| "ROOT_KEY_NOT_FOUND: Root key not found".to_string())?,
    );
    let key_version = identity.key_version.unwrap_or(1);
    let transcript = v2_transcript
        .ok_or_else(|| err_invalid_session("Pairing v2 transcript missing for key transfer"))?;
    if identity.key_version != Some(issuer_key_version) {
        return Err(err_identity_changed(
            "Local key version changed during pairing. Start sync setup again.",
        ));
    }

    let key_bundle_json = Zeroizing::new(
        serde_json::to_string(&KeyBundleSerializeRef {
            version: 1,
            root_key: &root_key,
            key_version,
        })
        .map_err(|e| format!("Failed to serialize key bundle: {}", e))?,
    );
    let signing_kp = signing::load_device_signing_key(store)?
        .ok_or_else(|| err_identity_changed("Local device signing key is missing"))?;
    if signing_kp.public_key_b64() != issuer_signing_pub {
        return Err(err_identity_changed(
            "Local device signing key changed during pairing",
        ));
    }
    let encrypted_bytes = crypto::encrypt_bytes_with_aad(
        &session_key,
        key_bundle_json.as_bytes(),
        transcript.as_bytes(),
    )?;
    let issuer_msg = signing::build_pairing_v2_issuer_bundle_message(&transcript, &encrypted_bytes);
    let signature = signing_kp.sign_b64(&issuer_msg);
    let encrypted_key_bundle = BASE64.encode(&encrypted_bytes);
    let payload_type = Some(RK_TRANSFER_V2_PAYLOAD_TYPE.to_string());

    if !runtime.is_pairing_handle_active(handle_id) {
        return Err(err_invalid_session("Pairing session was cancelled"));
    }

    // Re-check handle validity *after* async token acquisition immediately before sending.
    client
        .complete_pairing(
            || async {
                let token = token_provider().await?;
                if !runtime.is_pairing_handle_active(handle_id) {
                    return Err(DeviceSyncError::InvalidRequest(err_invalid_session(
                        "Pairing session was cancelled",
                    )));
                }
                Ok(token)
            },
            &enrollment.device_id,
            &pairing_id,
            CompletePairingRequest {
                encrypted_key_bundle,
                sas_proof: serde_json::Value::String(sas),
                signature,
                payload_type,
            },
        )
        .await
        .map_err(map_client_error)?;

    // Drop & zeroize all secrets, retaining only a secret-free completion tombstone
    // so lost IPC/HTTP responses back to JS can still resolve `status: Completed`.
    runtime.mark_issuer_completed(handle_id);
    Ok(())
}

// ─────────────────────────────────────────────────────────────────────────────
// Claimer Pairing Operations (New Device)
// ─────────────────────────────────────────────────────────────────────────────

/// Claim a pairing session with the issuer's code and compute the session key + SAS inside Rust.
///
/// Captures the runtime pairing generation *before* identity lookup or async token acquisition,
/// so a logout, profile switch, or clear during token refresh never claims or installs a session.
pub async fn claim_pairing_session<F, Fut>(
    runtime: &DeviceSyncRuntimeState,
    store: &dyn SecretStore,
    client: &DeviceSyncClient,
    token_provider: F,
    code: String,
) -> Result<ClaimedPairingSession, String>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<String, String>>,
{
    let expected_generation = runtime.pairing_generation()?;
    let token = token_provider().await?;
    let (enrollment, claimer_signing_pub) = {
        let _enroll_guard = enroll_operation_lock().lock().await;
        if runtime.pairing_generation()? != expected_generation {
            return Err(err_invalid_session("Pairing session was invalidated"));
        }
        let identity = read_identity_opt(store)?
            .ok_or_else(|| "NO_DEVICE: Enroll this device before pairing".to_string())?;
        let enrollment = enrollment_from_identity(&identity)?;
        let claimer_signing_kp = signing::load_or_create_device_signing_key(store)?;
        (enrollment, claimer_signing_kp.public_key_b64())
    };

    let keypair = crypto::generate_ephemeral_keypair();
    let response = client
        .claim_pairing(
            &token,
            &enrollment.device_id,
            ClaimPairingRequest {
                code,
                ephemeral_public_key: keypair.public_key.clone(),
                signing_public_key: Some(claimer_signing_pub.clone()),
            },
        )
        .await
        .map_err(map_client_error)?;

    let device_id_for_cancel = enrollment.device_id.clone();
    let pairing_id = response.session_id.clone();

    let validation_result: Result<_, String> = (|| {
        if response.protocol_version != Some(2) {
            if response.issuer_signing_pub.is_some() {
                return Err(err_invalid_session(
                    "Unexpected downgrade from signed Pairing v2 to v1",
                ));
            }
            return Err(err_pairing_update_required(
                "Update Wealthfolio on the other device before pairing.",
            ));
        }
        let shared_secret = Zeroizing::new(crypto::compute_shared_secret(
            &keypair.secret_key,
            &response.issuer_ephemeral_pub,
        )?);
        let session_key = Zeroizing::new(crypto::derive_session_key(&shared_secret, "pairing")?);
        let issuer_device_id = response
            .issuer_device_id
            .as_deref()
            .ok_or_else(|| err_invalid_session("Pairing v2 response missing issuer device ID"))?;
        let issuer_signing_pub = response.issuer_signing_pub.clone().ok_or_else(|| {
            err_invalid_session("Pairing v2 response missing issuer signing public key")
        })?;
        signing::validate_ed25519_public_key(&issuer_signing_pub)
            .map_err(|_| err_invalid_session("Invalid issuer Ed25519 signing public key"))?;
        let transcript =
            signing::build_pairing_v2_transcript(&signing::PairingV2TranscriptParams {
                session_id: &response.session_id,
                key_version: response.e2ee_key_version,
                issuer_device_id,
                claimer_device_id: &enrollment.device_id,
                issuer_eph_pub: &response.issuer_ephemeral_pub,
                claimer_eph_pub: &keypair.public_key,
                issuer_signing_pub: &issuer_signing_pub,
                claimer_signing_pub: &claimer_signing_pub,
            });
        let sas = crypto::compute_sas_v2(&shared_secret, &transcript)?;
        let v2_ctx = ClaimerV2Context {
            issuer_signing_pub,
            claimer_signing_pub,
            transcript,
            key_version: response.e2ee_key_version,
        };
        let expires_at = parse_sync_datetime_to_utc(&response.expires_at)
            .map_err(|e| format!("Invalid pairing expiry timestamp: {}", e))?;
        Ok((session_key, sas, v2_ctx, expires_at))
    })();

    let (session_key, sas, v2_ctx, expires_at) = match validation_result {
        Ok(values) => values,
        Err(err) => {
            // Cancel the session on Cloud immediately so a legacy v1 issuer cannot approve
            // or start uploading a snapshot after we reject the downgrade.
            let _ = client
                .cancel_pairing(&token, &device_id_for_cancel, &pairing_id)
                .await;
            return Err(err);
        }
    };
    let handle_id = Uuid::new_v4().to_string();
    if let Err(err) = runtime.install_pairing_if_generation(
        expected_generation,
        ActivePairingSession {
            handle_id: handle_id.clone(),
            pairing_id: pairing_id.clone(),
            enrollment,
            ephemeral_secret_key: keypair.secret_key,
            ephemeral_public_key: keypair.public_key,
            expires_at,
            in_flight: false,
            role: PairingRoleState::Claimer(ClaimerSessionState {
                session_key,
                v2: v2_ctx,
                received_keys: None,
            }),
        },
    ) {
        let _ = client
            .cancel_pairing(&token, &device_id_for_cancel, &pairing_id)
            .await;
        return Err(err);
    }

    info!(
        "[DeviceSync] Claimed Pairing v2 session pairing_id={}",
        pairing_id
    );

    Ok(ClaimedPairingSession {
        handle_id,
        pairing_id,
        sas,
        e2ee_key_version: response.e2ee_key_version,
        require_sas: response.require_sas,
        expires_at: response.expires_at,
    })
}

/// Poll Cloud for the issuer's encrypted `rk_transfer_v1` message and decrypt it inside Rust.
pub async fn poll_claimer_keys(
    runtime: &DeviceSyncRuntimeState,
    client: &DeviceSyncClient,
    token: &str,
    handle_id: &str,
) -> Result<PolledPairingKeys, String> {
    let (pairing_id, device_id, session_key, v2_ctx, expires_at) = {
        let mut slot = runtime
            .pairing
            .lock()
            .map_err(|_| "Pairing session state unavailable".to_string())?;
        let session = slot.active_checked_mut(handle_id)?;
        match &session.role {
            PairingRoleState::Claimer(claimer) => (
                session.pairing_id.clone(),
                session.enrollment.device_id.clone(),
                claimer.session_key.clone(),
                claimer.v2.clone(),
                session.expires_at,
            ),
            PairingRoleState::Issuer(_) => {
                return Err(err_invalid_session("Pairing handle role mismatch"));
            }
        }
    };

    let response = match client
        .get_pairing_messages(token, &device_id, &pairing_id)
        .await
    {
        Ok(response) => response,
        Err(err) => {
            if Utc::now() > expires_at {
                runtime.finish_pairing_handle(handle_id);
                return Ok(PolledPairingKeys {
                    received: false,
                    status: PairingStatus::Expired,
                    key_version: None,
                });
            }
            return Err(map_client_error(err));
        }
    };

    if matches!(
        response.session_status,
        PairingStatus::Cancelled | PairingStatus::Expired
    ) {
        runtime.finish_pairing_handle(handle_id);
        return Ok(PolledPairingKeys {
            received: false,
            status: response.session_status,
            key_version: None,
        });
    }

    if response
        .messages
        .iter()
        .any(|m| m.payload_type == RK_TRANSFER_V1_PAYLOAD_TYPE)
    {
        warn!("[DeviceSync] Rejected unsigned rk_transfer_v1 message on Pairing v2 session");
        return Err(err_invalid_session(
            "Downgrade to unsigned pairing key bundle rejected",
        ));
    }
    let decrypted_bundle = if let Some(msg) = response
        .messages
        .iter()
        .find(|m| m.payload_type == RK_TRANSFER_V2_PAYLOAD_TYPE)
    {
        let envelope_bytes = BASE64
            .decode(&msg.payload)
            .map_err(|_| err_invalid_session("Invalid Pairing v2 envelope encoding"))?;
        let envelope: PairingV2BundleEnvelope = serde_json::from_slice(&envelope_bytes)
            .map_err(|_| err_invalid_session("Invalid Pairing v2 envelope JSON"))?;
        if envelope.v != 2 {
            return Err(err_invalid_session(
                "Unsupported Pairing v2 envelope version",
            ));
        }
        let raw_bundle_bytes = BASE64
            .decode(&envelope.encrypted_key_bundle)
            .map_err(|_| err_invalid_session("Invalid Pairing v2 encrypted bundle encoding"))?;
        let issuer_msg =
            signing::build_pairing_v2_issuer_bundle_message(&v2_ctx.transcript, &raw_bundle_bytes);
        // Verify issuer Ed25519 signature strictly BEFORE attempting decryption.
        signing::verify_ed25519_signature(
            &v2_ctx.issuer_signing_pub,
            &issuer_msg,
            &envelope.signature,
        )
        .map_err(|_| {
            warn!("[DeviceSync] Pairing v2 issuer bundle signature verification failed");
            err_invalid_session("Invalid issuer pairing signature")
        })?;
        let mut plaintext_bytes = Zeroizing::new(
            crypto::decrypt_bytes_with_aad(
                &session_key,
                &raw_bundle_bytes,
                v2_ctx.transcript.as_bytes(),
            )
            .map_err(|err| {
                warn!(
                    "[DeviceSync] Failed to decrypt Pairing v2 key bundle: {}",
                    err
                );
                err_invalid_session("Failed to decrypt key bundle")
            })?,
        );
        let decrypted = Zeroizing::new(
            String::from_utf8(std::mem::take(&mut *plaintext_bytes))
                .map_err(|_| err_invalid_session("Invalid key bundle UTF-8"))?,
        );
        Some(decrypted)
    } else {
        None
    };

    if let Some(decrypted) = decrypted_bundle {
        let parsed: KeyBundleDeserialize = serde_json::from_str(&decrypted).map_err(|err| {
            warn!("[DeviceSync] Invalid key bundle JSON: {}", err);
            err_invalid_session("Failed to decrypt key bundle")
        })?;
        if parsed.root_key.is_empty() || parsed.key_version <= 0 {
            return Err(err_invalid_session("Invalid key bundle structure"));
        }
        if parsed.key_version != v2_ctx.key_version {
            return Err(err_invalid_session(
                "Pairing v2 key bundle version does not match signed transcript",
            ));
        }

        let key_version = parsed.key_version;
        let received = ClaimerReceivedKeys {
            root_key: Zeroizing::new(parsed.root_key),
            key_version,
        };

        let mut slot = runtime
            .pairing
            .lock()
            .map_err(|_| "Pairing session state unavailable".to_string())?;
        let session = slot.active_checked_mut(handle_id)?;
        if let PairingRoleState::Claimer(claimer) = &mut session.role {
            claimer.received_keys = Some(received);
        }

        return Ok(PolledPairingKeys {
            received: true,
            status: response.session_status,
            key_version: Some(key_version),
        });
    }

    Ok(PolledPairingKeys {
        received: false,
        status: response.session_status,
        key_version: None,
    })
}

/// Claimer key-only completion: persist decrypted E2EE credentials atomically with
/// handle validation under `enroll_operation_lock()`, compute HMAC proof, confirm on Cloud,
/// and re-validate the handle before permitting portfolio restoration.
pub async fn complete_claimer_key_exchange(
    runtime: &DeviceSyncRuntimeState,
    store: &dyn SecretStore,
    client: &DeviceSyncClient,
    token: &str,
    handle_id: &str,
) -> Result<CompletedClaimerKeyExchange, String> {
    let (
        pairing_id,
        enrollment,
        ephemeral_secret_key,
        ephemeral_public_key,
        session_key,
        v2_ctx,
        root_key,
        key_version,
    ) = {
        let mut slot = runtime
            .pairing
            .lock()
            .map_err(|_| "Pairing session state unavailable".to_string())?;
        let session = slot.active_checked_mut(handle_id)?;
        match &session.role {
            PairingRoleState::Claimer(claimer) => {
                let received = claimer.received_keys.as_ref().ok_or_else(|| {
                    err_invalid_session("Pairing keys have not been received yet")
                })?;
                (
                    session.pairing_id.clone(),
                    session.enrollment.clone(),
                    session.ephemeral_secret_key.clone(),
                    session.ephemeral_public_key.clone(),
                    claimer.session_key.clone(),
                    claimer.v2.clone(),
                    received.root_key.clone(),
                    received.key_version,
                )
            }
            PairingRoleState::Issuer(_) => {
                return Err(err_invalid_session("Pairing handle role mismatch"));
            }
        }
    };

    // Coordinate handle validation, signing-key verification, and credential persistence
    // atomically under (enroll_operation_lock, pairing.lock()) — no `.await` while holding `pairing.lock()`.
    let confirm_signature = {
        let _enroll_guard = enroll_operation_lock().lock().await;
        let mut slot = runtime
            .pairing
            .lock()
            .map_err(|_| "Pairing session state unavailable".to_string())?;
        let _ = slot.active_checked_mut(handle_id)?;

        let mut current = read_identity_opt(store)?
            .ok_or_else(|| err_identity_changed("Restart device sync setup."))?;
        if !identity_matches_enrollment(&current, &enrollment) {
            return Err(err_identity_changed("Restart device sync setup."));
        }
        let signing_kp = signing::load_device_signing_key(store)?
            .ok_or_else(|| err_identity_changed("Local device signing key is missing"))?;
        if signing_kp.public_key_b64() != v2_ctx.claimer_signing_pub {
            return Err(err_identity_changed(
                "Local device signing key changed during pairing",
            ));
        }
        let confirm_msg = signing::build_pairing_v2_claimer_confirm_message(&v2_ctx.transcript);
        let confirm_sig = Some(signing_kp.sign_b64(&confirm_msg));

        current.version = current.version.max(2);
        current.root_key = Some((*root_key).clone());
        current.key_version = Some(key_version);
        current.device_secret_key = Some((*ephemeral_secret_key).clone());
        current.device_public_key = Some(ephemeral_public_key);
        let updated_json = Zeroizing::new(
            serde_json::to_string(&current)
                .map_err(|e| format!("Failed to serialize sync identity: {}", e))?,
        );
        update_existing_sync_identity(store, &updated_json)?;
        confirm_sig
    };

    let proof_data = format!("confirm:{}:{}", pairing_id, key_version);
    let proof = crypto::hmac_sha256(&session_key, &proof_data)?;

    if !runtime.is_pairing_handle_active(handle_id) {
        return Err(err_invalid_session("Pairing session was cancelled"));
    }

    match client
        .confirm_pairing(
            token,
            &enrollment.device_id,
            &pairing_id,
            ConfirmPairingRequest {
                proof: Some(proof),
                confirm_signature,
            },
        )
        .await
    {
        Ok(_) => {}
        Err(err) if is_pairing_already_confirmed_error(&err) => {
            info!("[DeviceSync] Pairing already confirmed, continuing");
        }
        Err(err) => return Err(err.to_string()),
    }

    // Re-check handle validity after confirm_pairing before finishing trust setup.
    if !runtime.is_pairing_handle_active(handle_id) {
        return Err(err_invalid_session("Pairing session was cancelled"));
    }

    Ok(CompletedClaimerKeyExchange {
        device_id: enrollment.device_id,
        key_version,
    })
}

// ─────────────────────────────────────────────────────────────────────────────
// Cancel Pairing Session (Both Roles)
// ─────────────────────────────────────────────────────────────────────────────

/// Immediately invalidate & zeroize the local handle BEFORE acquiring an access token
/// or contacting Cloud, so a token-refresh or network failure never leaves secrets active.
pub async fn cancel_pairing_session<F, Fut>(
    runtime: &DeviceSyncRuntimeState,
    client: &DeviceSyncClient,
    token_provider: F,
    handle_id: &str,
) -> Result<SuccessResponse, String>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<String, String>>,
{
    let Some((device_id, pairing_id)) = runtime.take_pairing_if_matches(handle_id)? else {
        return Ok(SuccessResponse { success: true });
    };

    let token = token_provider().await?;
    client
        .cancel_pairing(&token, &device_id, &pairing_id)
        .await
        .map_err(|e| e.to_string())
}

// ─────────────────────────────────────────────────────────────────────────────
// Regression Tests
// ─────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[derive(Default)]
    struct MemorySecrets(Mutex<HashMap<String, String>>);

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

    struct FlakyMemorySecrets {
        inner: MemorySecrets,
        fail_reads: std::sync::atomic::AtomicBool,
    }

    impl SecretStore for FlakyMemorySecrets {
        fn get_secret(&self, key: &str) -> wealthfolio_core::errors::Result<Option<String>> {
            if self.fail_reads.load(std::sync::atomic::Ordering::SeqCst) {
                return Err(wealthfolio_core::errors::Error::SecretStoreUnavailable);
            }
            self.inner.get_secret(key)
        }
        fn set_secret(&self, key: &str, value: &str) -> wealthfolio_core::errors::Result<()> {
            self.inner.set_secret(key, value)
        }
        fn delete_secret(&self, key: &str) -> wealthfolio_core::errors::Result<()> {
            self.inner.delete_secret(key)
        }
    }

    fn test_issuer_signing_key() -> signing::DeviceSigningKeyPair {
        signing::DeviceSigningKeyPair::from_seed_bytes(&[0x42u8; 32])
    }

    #[derive(Default)]
    struct MockRelayState {
        pairing_id: String,
        code_hash: String,
        issuer_device_id: String,
        issuer_eph_pub: String,
        claimer_device_id: Option<String>,
        claimer_eph_pub: Option<String>,
        claimer_signing_pub: Option<String>,
        status: String,
        encrypted_key_bundle: Option<String>,
        sas_proof: Option<serde_json::Value>,
        complete_signature: Option<String>,
        confirm_proof: Option<String>,
        confirm_signature: Option<String>,
        key_bundle_created_at: String,
        fail_approve_once_already_approved: bool,
        fail_approve_once_cloud_403_approved: bool,
        fail_complete_after_commit: bool,
        fail_confirm_once_already_confirmed: bool,
        return_404_on_get_pairing: bool,
        create_requests: usize,
        claim_requests: usize,
        confirm_requests: usize,
        delay_create_ms: u64,
        delay_confirm_ms: u64,
        canceled: bool,
    }

    async fn spawn_mock_relay(
        state: Arc<Mutex<MockRelayState>>,
    ) -> (String, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let state = Arc::clone(&state);
                tokio::spawn(async move {
                    let mut raw = Vec::new();
                    let mut tmp = [0u8; 4096];
                    let mut header_end = None;
                    let mut content_length = 0usize;
                    loop {
                        let n = socket.read(&mut tmp).await.unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        raw.extend_from_slice(&tmp[..n]);
                        if header_end.is_none() {
                            if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                                header_end = Some(pos + 4);
                                let headers = String::from_utf8_lossy(&raw[..pos]);
                                for line in headers.lines() {
                                    if let Some((k, v)) = line.split_once(':') {
                                        if k.eq_ignore_ascii_case("content-length") {
                                            content_length = v.trim().parse().unwrap_or(0);
                                        }
                                    }
                                }
                            }
                        }
                        if let Some(end) = header_end {
                            if raw.len() >= end + content_length {
                                break;
                            }
                        }
                    }
                    if raw.is_empty() {
                        return;
                    }
                    let req = String::from_utf8_lossy(&raw).to_string();
                    let first_line = req.lines().next().unwrap_or("");
                    let mut parts = first_line.split_whitespace();
                    let method = parts.next().unwrap_or("");
                    let path = parts.next().unwrap_or("");
                    let body_str = req.split("\r\n\r\n").nth(1).unwrap_or("");
                    let body_json: serde_json::Value =
                        serde_json::from_str(body_str).unwrap_or(serde_json::Value::Null);
                    let path_device_id = path
                        .strip_prefix("/api/v1/sync/team/devices/")
                        .and_then(|rest| rest.split('/').next())
                        .unwrap_or("")
                        .to_string();

                    let pre_delay_ms = {
                        let st = state.lock().unwrap();
                        if method == "POST" && path.ends_with("/pairings") {
                            st.delay_create_ms
                        } else if method == "POST" && path.ends_with("/pairings/pair-123/confirm") {
                            st.delay_confirm_ms
                        } else {
                            0
                        }
                    };
                    if pre_delay_ms > 0 {
                        tokio::time::sleep(std::time::Duration::from_millis(pre_delay_ms)).await;
                    }

                    let (status_line, resp_body) = {
                        let mut st = state.lock().unwrap();
                        if method == "POST" && path.ends_with("/pairings") {
                            st.create_requests += 1;
                            st.pairing_id = "pair-123".to_string();
                            st.issuer_device_id = path_device_id;
                            st.code_hash = body_json["code_hash"].as_str().unwrap().to_string();
                            st.issuer_eph_pub = body_json["ephemeral_public_key"]
                                .as_str()
                                .unwrap()
                                .to_string();
                            st.status = "open".to_string();
                            let expires_at =
                                (Utc::now() + chrono::Duration::minutes(10)).to_rfc3339();
                            (
                                "200 OK",
                                serde_json::json!({
                                    "pairingId": st.pairing_id,
                                    "expiresAt": expires_at,
                                    "keyVersion": 3,
                                    "requireSas": true,
                                    "issuerSigningPub": test_issuer_signing_key().public_key_b64(),
                                })
                                .to_string(),
                            )
                        } else if method == "POST" && path.ends_with("/pairings/claim") {
                            st.claim_requests += 1;
                            let code = body_json["code"].as_str().unwrap();
                            assert_eq!(crypto::hash_pairing_code(code), st.code_hash);
                            st.claimer_device_id = Some(path_device_id);
                            st.claimer_eph_pub = Some(
                                body_json["ephemeral_public_key"]
                                    .as_str()
                                    .unwrap()
                                    .to_string(),
                            );
                            st.claimer_signing_pub =
                                body_json["signing_public_key"].as_str().map(str::to_string);
                            st.status = "claimed".to_string();
                            let expires_at =
                                (Utc::now() + chrono::Duration::minutes(10)).to_rfc3339();
                            (
                                "200 OK",
                                serde_json::json!({
                                    "sessionId": st.pairing_id,
                                    "issuerDeviceId": st.issuer_device_id,
                                    "issuerEphemeralPub": st.issuer_eph_pub,
                                    "issuerSigningPub": test_issuer_signing_key().public_key_b64(),
                                    "protocolVersion": 2,
                                    "e2eeKeyVersion": 3,
                                    "requireSas": true,
                                    "expiresAt": expires_at,
                                })
                                .to_string(),
                            )
                        } else if method == "GET" && path.ends_with("/pairings/pair-123") {
                            if st.return_404_on_get_pairing {
                                (
                                    "404 Not Found",
                                    serde_json::json!({
                                        "code": "PAIRING_SESSION_NOT_FOUND",
                                        "message": "Pairing session not found or expired"
                                    })
                                    .to_string(),
                                )
                            } else {
                                let expires_at =
                                    (Utc::now() + chrono::Duration::minutes(10)).to_rfc3339();
                                (
                                    "200 OK",
                                    serde_json::json!({
                                        "pairingId": st.pairing_id,
                                        "status": st.status,
                                        "claimerDeviceId": st.claimer_device_id,
                                        "claimerEphemeralPub": st.claimer_eph_pub,
                                        "claimerSigningPub": st.claimer_signing_pub,
                                        "protocolVersion": if st.claimer_signing_pub.is_some() { 2 } else { 1 },
                                        "expiresAt": expires_at,
                                    })
                                    .to_string(),
                                )
                            }
                        } else if method == "POST" && path.ends_with("/pairings/pair-123/approve") {
                            if st.fail_approve_once_cloud_403_approved {
                                st.fail_approve_once_cloud_403_approved = false;
                                st.status = "approved".to_string();
                                (
                                    "403 Forbidden",
                                    serde_json::json!({
                                        "code": "FORBIDDEN",
                                        "message": "Pairing session cannot be approved in current state"
                                    })
                                    .to_string(),
                                )
                            } else if st.fail_approve_once_already_approved {
                                st.fail_approve_once_already_approved = false;
                                st.status = "approved".to_string();
                                (
                                    "409 Conflict",
                                    serde_json::json!({
                                        "code": "PAIRING_ALREADY_APPROVED",
                                        "message": "Pairing already approved"
                                    })
                                    .to_string(),
                                )
                            } else {
                                st.status = "approved".to_string();
                                ("200 OK", serde_json::json!({ "success": true }).to_string())
                            }
                        } else if method == "POST" && path.ends_with("/pairings/pair-123/complete")
                        {
                            st.encrypted_key_bundle = body_json["encrypted_key_bundle"]
                                .as_str()
                                .map(str::to_string);
                            st.sas_proof = Some(body_json["sas_proof"].clone());
                            st.complete_signature =
                                body_json["signature"].as_str().map(str::to_string);
                            st.key_bundle_created_at = "2026-12-15T12:00:00Z".to_string();
                            st.status = "completed".to_string();
                            if st.fail_complete_after_commit {
                                st.fail_complete_after_commit = false;
                                (
                                    "502 Bad Gateway",
                                    serde_json::json!({
                                        "code": "BAD_GATEWAY",
                                        "message": "Lost upstream response"
                                    })
                                    .to_string(),
                                )
                            } else {
                                ("200 OK", serde_json::json!({ "success": true }).to_string())
                            }
                        } else if method == "GET" && path.ends_with("/pairings/pair-123/messages") {
                            let messages = if let (Some(ref bundle), Some(ref sig)) =
                                (&st.encrypted_key_bundle, &st.complete_signature)
                            {
                                let envelope = serde_json::json!({
                                    "v": 2,
                                    "encrypted_key_bundle": bundle,
                                    "signature": sig,
                                })
                                .to_string();
                                vec![serde_json::json!({
                                    "id": "msg-1",
                                    "payloadType": "rk_transfer_v2",
                                    "payload": BASE64.encode(envelope.as_bytes()),
                                    "createdAt": st.key_bundle_created_at,
                                })]
                            } else {
                                vec![]
                            };
                            (
                                "200 OK",
                                serde_json::json!({
                                    "sessionStatus": st.status,
                                    "messages": messages,
                                })
                                .to_string(),
                            )
                        } else if method == "POST" && path.ends_with("/pairings/pair-123/confirm") {
                            st.confirm_requests += 1;
                            st.confirm_proof = body_json["proof"].as_str().map(str::to_string);
                            st.confirm_signature =
                                body_json["confirm_signature"].as_str().map(str::to_string);
                            if st.fail_confirm_once_already_confirmed {
                                st.fail_confirm_once_already_confirmed = false;
                                (
                                    "409 Conflict",
                                    serde_json::json!({
                                        "code": "PAIRING_ALREADY_CONFIRMED",
                                        "message": "Pairing already confirmed"
                                    })
                                    .to_string(),
                                )
                            } else {
                                (
                                    "200 OK",
                                    serde_json::json!({
                                        "success": true,
                                        "keyVersion": 3,
                                        "signingKeyBound": true,
                                    })
                                    .to_string(),
                                )
                            }
                        } else if method == "POST" && path.ends_with("/pairings/pair-123/cancel") {
                            st.status = "canceled".to_string();
                            st.canceled = true;
                            ("200 OK", serde_json::json!({ "success": true }).to_string())
                        } else {
                            (
                                "404 Not Found",
                                serde_json::json!({ "message": "not found" }).to_string(),
                            )
                        }
                    };

                    let resp = format!(
                        "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                        resp_body.len()
                    );
                    let _ = socket.write_all(resp.as_bytes()).await;
                });
            }
        });
        (format!("http://{addr}"), handle)
    }

    fn seed_identity(store: &MemorySecrets, identity: &SyncIdentity) {
        store
            .set_secret(SYNC_IDENTITY_KEY, &serde_json::to_string(identity).unwrap())
            .unwrap();
        if identity.root_key.is_some() {
            store
                .set_secret(
                    wealthfolio_core::secrets::DEVICE_SIGNING_KEY,
                    &test_issuer_signing_key().seed_b64(),
                )
                .unwrap();
        }
    }

    #[tokio::test]
    async fn issuer_and_claimer_complete_key_exchange_wire_compatibly() {
        let relay_state = Arc::new(Mutex::new(MockRelayState::default()));
        let (base_url, server) = spawn_mock_relay(Arc::clone(&relay_state)).await;
        let client = DeviceSyncClient::new(&base_url);

        let issuer_root = crypto::generate_root_key();
        let issuer_store = MemorySecrets::default();
        seed_identity(
            &issuer_store,
            &SyncIdentity {
                version: 2,
                device_nonce: Some("issuer-nonce".into()),
                device_id: Some("issuer-dev".into()),
                root_key: Some(issuer_root.clone()),
                key_version: Some(3),
                device_secret_key: None,
                device_public_key: None,
            },
        );
        let claimer_store = MemorySecrets::default();
        seed_identity(
            &claimer_store,
            &SyncIdentity {
                version: 2,
                device_nonce: Some("claimer-nonce".into()),
                device_id: Some("claimer-dev".into()),
                root_key: None,
                key_version: None,
                device_secret_key: None,
                device_public_key: None,
            },
        );

        let issuer_rt = DeviceSyncRuntimeState::new();
        let claimer_rt = DeviceSyncRuntimeState::new();

        // 1. Issuer starts session — no secrets in returned JSON
        let started = start_issuer_session(&issuer_rt, &issuer_store, &client, || async {
            Ok("tok".to_string())
        })
        .await
        .unwrap();
        let started_json = serde_json::to_string(&started).unwrap();
        assert!(!started_json.contains(&issuer_root));
        assert!(!started_json.contains("issuer-nonce"));

        // 2. Claimer claims session
        let claimed = claim_pairing_session(
            &claimer_rt,
            &claimer_store,
            &client,
            || async { Ok("tok".to_string()) },
            started.code.clone(),
        )
        .await
        .unwrap();

        // 3. Issuer polls and derives matching SAS
        let polled = poll_issuer_session(&issuer_rt, &client, "tok", &started.handle_id)
            .await
            .unwrap();
        assert!(polled.claimed);
        assert_eq!(polled.claimer_device_id.as_deref(), Some("claimer-dev"));
        assert_eq!(polled.sas.as_deref(), Some(claimed.sas.as_str()));

        // Debug output on runtime pairing slots must redact all secrets including nonce
        let issuer_debug = format!("{:?}", issuer_rt.pairing.lock().unwrap());
        assert!(!issuer_debug.contains(&issuer_root));
        assert!(!issuer_debug.contains("issuer-nonce"));
        assert!(issuer_debug.contains("[REDACTED]"));

        // 4. Key-only issuer approval + send (independent of snapshot transfer)
        let approved = approve_issuer_pairing(&issuer_rt, &client, "tok", &started.handle_id)
            .await
            .unwrap();
        assert!(!approved.already_completed);
        prepare_and_send_issuer_key_bundle(
            &issuer_rt,
            &issuer_store,
            &client,
            || async { Ok("tok".to_string()) },
            &started.handle_id,
        )
        .await
        .unwrap();
        assert!(!issuer_rt.is_pairing_handle_active(&started.handle_id));

        // Secret-free tombstone still allows lost-response recovery via poll_issuer_session
        let tombstone_debug = format!("{:?}", issuer_rt.pairing.lock().unwrap());
        assert!(tombstone_debug.contains("CompletedIssuer"));
        assert!(!tombstone_debug.contains(&issuer_root));
        let recovered_after_ipc_drop =
            poll_issuer_session(&issuer_rt, &client, "tok", &started.handle_id)
                .await
                .unwrap();
        assert_eq!(recovered_after_ipc_drop.status, PairingStatus::Completed);

        // 5. Claimer polls keys — rootKey stays inside Rust
        let keys_polled = poll_claimer_keys(&claimer_rt, &client, "tok", &claimed.handle_id)
            .await
            .unwrap();
        assert!(keys_polled.received);
        assert_eq!(keys_polled.key_version, Some(3));
        let keys_json = serde_json::to_string(&keys_polled).unwrap();
        assert!(!keys_json.contains(&issuer_root));

        let claimer_debug = format!("{:?}", claimer_rt.pairing.lock().unwrap());
        assert!(!claimer_debug.contains(&issuer_root));
        assert!(!claimer_debug.contains("claimer-nonce"));
        assert!(claimer_debug.contains("[REDACTED]"));

        // 6. Claimer key-only completion persists exact camelCase identity and confirms on Cloud
        let completed = complete_claimer_key_exchange(
            &claimer_rt,
            &claimer_store,
            &client,
            "tok",
            &claimed.handle_id,
        )
        .await
        .unwrap();
        assert_eq!(completed.device_id, "claimer-dev");
        assert_eq!(completed.key_version, 3);

        // Pairing v2 binds the claimer's local signing key atomically on confirm.
        assert!(
            signing::load_device_signing_key(&claimer_store)
                .unwrap()
                .is_some(),
            "Pairing v2 must retain bound local signing key"
        );

        // Verify persisted JSON preserves camelCase schema and nonce
        let raw_saved = claimer_store
            .get_secret(SYNC_IDENTITY_KEY)
            .unwrap()
            .unwrap();
        let saved_val: serde_json::Value = serde_json::from_str(&raw_saved).unwrap();
        assert_eq!(saved_val["version"], 2);
        assert_eq!(saved_val["deviceNonce"], "claimer-nonce");
        assert_eq!(saved_val["deviceId"], "claimer-dev");
        assert_eq!(saved_val["rootKey"], issuer_root);
        assert_eq!(saved_val["keyVersion"], 3);
        assert!(saved_val["deviceSecretKey"].as_str().is_some());
        assert!(saved_val["devicePublicKey"].as_str().is_some());

        // Verify Cloud received Pairing v2 SAS proof, Ed25519 signatures, and confirm HMAC
        let st = relay_state.lock().unwrap();
        assert_eq!(
            st.sas_proof,
            Some(serde_json::Value::String(claimed.sas.clone()))
        );
        assert!(st
            .complete_signature
            .as_ref()
            .is_some_and(|s| s.len() == 88));
        assert!(st.confirm_signature.as_ref().is_some_and(|s| s.len() == 88));
        assert!(st.confirm_proof.as_ref().is_some_and(|s| s.len() == 64));

        server.abort();
    }

    #[tokio::test]
    async fn lost_responses_recover_cleanly_on_issuer_and_claimer() {
        let relay_state = Arc::new(Mutex::new(MockRelayState {
            fail_approve_once_cloud_403_approved: true,
            fail_complete_after_commit: true,
            ..Default::default()
        }));
        let (base_url, server) = spawn_mock_relay(Arc::clone(&relay_state)).await;
        let client = DeviceSyncClient::new(&base_url);

        let issuer_root = crypto::generate_root_key();
        let issuer_store = MemorySecrets::default();
        seed_identity(
            &issuer_store,
            &SyncIdentity {
                version: 2,
                device_nonce: Some("i-nonce".into()),
                device_id: Some("i-dev".into()),
                root_key: Some(issuer_root.clone()),
                key_version: Some(3),
                ..Default::default()
            },
        );
        let claimer_store = MemorySecrets::default();
        seed_identity(
            &claimer_store,
            &SyncIdentity {
                version: 2,
                device_nonce: Some("c-nonce".into()),
                device_id: Some("c-dev".into()),
                ..Default::default()
            },
        );

        let issuer_rt = DeviceSyncRuntimeState::new();
        let claimer_rt = DeviceSyncRuntimeState::new();

        let started = start_issuer_session(&issuer_rt, &issuer_store, &client, || async {
            Ok("tok".to_string())
        })
        .await
        .unwrap();
        let claimed = claim_pairing_session(
            &claimer_rt,
            &claimer_store,
            &client,
            || async { Ok("tok".to_string()) },
            started.code.clone(),
        )
        .await
        .unwrap();
        poll_issuer_session(&issuer_rt, &client, "tok", &started.handle_id)
            .await
            .unwrap();

        // Approve returns Cloud's actual 403 Forbidden while GET reports status=approved → recovers
        let approved = approve_issuer_pairing(&issuer_rt, &client, "tok", &started.handle_id)
            .await
            .unwrap();
        assert!(!approved.already_completed);

        // Complete commits on server then returns 502 (lost response) → handle stays alive
        let complete_err = prepare_and_send_issuer_key_bundle(
            &issuer_rt,
            &issuer_store,
            &client,
            || async { Ok("tok".to_string()) },
            &started.handle_id,
        )
        .await;
        assert!(complete_err.is_err());
        assert!(issuer_rt.is_pairing_handle_active(&started.handle_id));

        // Polling detects server already Completed and clears the handle
        let recovered = poll_issuer_session(&issuer_rt, &client, "tok", &started.handle_id)
            .await
            .unwrap();
        assert_eq!(recovered.status, PairingStatus::Completed);
        assert!(!issuer_rt.is_pairing_handle_active(&started.handle_id));

        // Claimer receives keys, confirms once (200 OK), and repeated confirm retries succeed
        // with Cloud's actual 200 OK idempotency AND with legacy 409 PAIRING_ALREADY_CONFIRMED.
        let keys = poll_claimer_keys(&claimer_rt, &client, "tok", &claimed.handle_id)
            .await
            .unwrap();
        assert!(keys.received);
        let done = complete_claimer_key_exchange(
            &claimer_rt,
            &claimer_store,
            &client,
            "tok",
            &claimed.handle_id,
        )
        .await
        .unwrap();
        assert_eq!(done.key_version, 3);

        let done_retry_200 = complete_claimer_key_exchange(
            &claimer_rt,
            &claimer_store,
            &client,
            "tok",
            &claimed.handle_id,
        )
        .await
        .unwrap();
        assert_eq!(done_retry_200.key_version, 3);

        relay_state
            .lock()
            .unwrap()
            .fail_confirm_once_already_confirmed = true;
        let done_retry_409 = complete_claimer_key_exchange(
            &claimer_rt,
            &claimer_store,
            &client,
            "tok",
            &claimed.handle_id,
        )
        .await
        .unwrap();
        assert_eq!(done_retry_409.key_version, 3);
        assert_eq!(relay_state.lock().unwrap().confirm_requests, 3);

        let saved: SyncIdentity = serde_json::from_str(
            &claimer_store
                .get_secret(SYNC_IDENTITY_KEY)
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(saved.root_key.as_deref(), Some(issuer_root.as_str()));

        server.abort();
    }

    #[tokio::test]
    async fn cancellation_during_token_refresh_blocks_key_transmission_and_local_wipe_precedes_auth(
    ) {
        let relay_state = Arc::new(Mutex::new(MockRelayState::default()));
        let (base_url, server) = spawn_mock_relay(Arc::clone(&relay_state)).await;
        let client = DeviceSyncClient::new(&base_url);

        let issuer_store = MemorySecrets::default();
        seed_identity(
            &issuer_store,
            &SyncIdentity {
                version: 2,
                device_nonce: Some("i-nonce".into()),
                device_id: Some("i-dev".into()),
                root_key: Some(crypto::generate_root_key()),
                key_version: Some(3),
                ..Default::default()
            },
        );
        let claimer_store = MemorySecrets::default();
        seed_identity(
            &claimer_store,
            &SyncIdentity {
                version: 2,
                device_nonce: Some("c-nonce".into()),
                device_id: Some("c-dev".into()),
                ..Default::default()
            },
        );

        let issuer_rt = Arc::new(DeviceSyncRuntimeState::new());
        let claimer_rt = Arc::new(DeviceSyncRuntimeState::new());

        // Teardown during token acquisition on start_issuer_session must abort before calling Cloud
        let rt_start = Arc::clone(&issuer_rt);
        let start_cancelled = start_issuer_session(&issuer_rt, &issuer_store, &client, || {
            let rt = Arc::clone(&rt_start);
            async move {
                rt.clear_pairing_sessions();
                Ok("tok".to_string())
            }
        })
        .await
        .unwrap_err();
        assert!(start_cancelled.starts_with(SYNC_PAIRING_SESSION_INVALID));
        assert_eq!(relay_state.lock().unwrap().create_requests, 0);
        assert!(issuer_rt.pairing.lock().unwrap().entry.is_none());

        let started = start_issuer_session(&issuer_rt, &issuer_store, &client, || async {
            Ok("tok".to_string())
        })
        .await
        .unwrap();

        // Teardown during token acquisition on claim_pairing_session must abort before calling Cloud
        let rt_claim = Arc::clone(&claimer_rt);
        let claim_cancelled = claim_pairing_session(
            &claimer_rt,
            &claimer_store,
            &client,
            || {
                let rt = Arc::clone(&rt_claim);
                async move {
                    rt.clear_pairing_sessions();
                    Ok("tok".to_string())
                }
            },
            started.code.clone(),
        )
        .await
        .unwrap_err();
        assert!(claim_cancelled.starts_with(SYNC_PAIRING_SESSION_INVALID));
        assert_eq!(relay_state.lock().unwrap().claim_requests, 0);
        assert!(claimer_rt.pairing.lock().unwrap().entry.is_none());

        let _claimed = claim_pairing_session(
            &claimer_rt,
            &claimer_store,
            &client,
            || async { Ok("tok".to_string()) },
            started.code.clone(),
        )
        .await
        .unwrap();
        poll_issuer_session(&issuer_rt, &client, "tok", &started.handle_id)
            .await
            .unwrap();

        // Cancel happens while token_provider is awaiting → must NOT send encrypted key bundle!
        let rt_for_cb = Arc::clone(&issuer_rt);
        let err = prepare_and_send_issuer_key_bundle(
            &issuer_rt,
            &issuer_store,
            &client,
            || {
                let rt = Arc::clone(&rt_for_cb);
                async move {
                    rt.clear_pairing_sessions();
                    Ok("tok".to_string())
                }
            },
            &started.handle_id,
        )
        .await
        .unwrap_err();
        assert!(err.starts_with(SYNC_PAIRING_SESSION_INVALID));
        assert!(relay_state.lock().unwrap().encrypted_key_bundle.is_none());

        // Cancel with failing token refresh still immediately wipes local handle & secrets!
        let started2 = start_issuer_session(&issuer_rt, &issuer_store, &client, || async {
            Ok("tok".to_string())
        })
        .await
        .unwrap();
        assert!(issuer_rt.is_pairing_handle_active(&started2.handle_id));
        let cancel_err = cancel_pairing_session(
            &issuer_rt,
            &client,
            || async { Err("token refresh failed".to_string()) },
            &started2.handle_id,
        )
        .await;
        assert!(cancel_err.is_err());
        assert!(!issuer_rt.is_pairing_handle_active(&started2.handle_id));

        server.abort();
    }

    #[tokio::test]
    async fn late_create_response_cannot_resurrect_cleared_session_and_cancel_during_confirm_blocks_restore(
    ) {
        let relay_state = Arc::new(Mutex::new(MockRelayState {
            delay_create_ms: 80,
            delay_confirm_ms: 80,
            ..Default::default()
        }));
        let (base_url, server) = spawn_mock_relay(Arc::clone(&relay_state)).await;
        let client = DeviceSyncClient::new(&base_url);

        let issuer_store = Arc::new(MemorySecrets::default());
        seed_identity(
            &issuer_store,
            &SyncIdentity {
                version: 2,
                device_nonce: Some("i-nonce".into()),
                device_id: Some("i-dev".into()),
                root_key: Some(crypto::generate_root_key()),
                key_version: Some(3),
                ..Default::default()
            },
        );
        let claimer_store = Arc::new(MemorySecrets::default());
        seed_identity(
            &claimer_store,
            &SyncIdentity {
                version: 2,
                device_nonce: Some("c-nonce".into()),
                device_id: Some("c-dev".into()),
                ..Default::default()
            },
        );

        let issuer_rt = Arc::new(DeviceSyncRuntimeState::new());
        let rt_clear = Arc::clone(&issuer_rt);
        let clear_task = tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            rt_clear.clear_pairing_sessions();
        });
        let late_err = start_issuer_session(&issuer_rt, issuer_store.as_ref(), &client, || async {
            Ok("tok".to_string())
        })
        .await
        .unwrap_err();
        clear_task.await.unwrap();
        assert!(late_err.starts_with(SYNC_PAIRING_SESSION_INVALID));
        assert!(issuer_rt.pairing.lock().unwrap().entry.is_none());

        // Clear delay_create_ms and complete issuer side
        relay_state.lock().unwrap().delay_create_ms = 0;
        let started = start_issuer_session(&issuer_rt, issuer_store.as_ref(), &client, || async {
            Ok("tok".to_string())
        })
        .await
        .unwrap();
        let claimer_rt = Arc::new(DeviceSyncRuntimeState::new());
        let claimed = claim_pairing_session(
            &claimer_rt,
            claimer_store.as_ref(),
            &client,
            || async { Ok("tok".to_string()) },
            started.code.clone(),
        )
        .await
        .unwrap();
        poll_issuer_session(&issuer_rt, &client, "tok", &started.handle_id)
            .await
            .unwrap();
        approve_issuer_pairing(&issuer_rt, &client, "tok", &started.handle_id)
            .await
            .unwrap();
        prepare_and_send_issuer_key_bundle(
            &issuer_rt,
            issuer_store.as_ref(),
            &client,
            || async { Ok("tok".to_string()) },
            &started.handle_id,
        )
        .await
        .unwrap();
        poll_claimer_keys(&claimer_rt, &client, "tok", &claimed.handle_id)
            .await
            .unwrap();

        // Clear runtime while confirm_pairing is in flight → must reject restore handoff
        let claimer_clear_rt = Arc::clone(&claimer_rt);
        let clear_confirm = tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            claimer_clear_rt.clear_restore().await;
        });
        let confirm_err = complete_claimer_key_exchange(
            &claimer_rt,
            claimer_store.as_ref(),
            &client,
            "tok",
            &claimed.handle_id,
        )
        .await
        .unwrap_err();
        clear_confirm.await.unwrap();
        assert!(confirm_err.starts_with(SYNC_PAIRING_SESSION_INVALID));

        server.abort();
    }

    #[tokio::test]
    async fn expiration_nonce_change_and_concurrency_fail_closed() {
        let relay_state = Arc::new(Mutex::new(MockRelayState::default()));
        let (base_url, server) = spawn_mock_relay(Arc::clone(&relay_state)).await;
        let client = DeviceSyncClient::new(&base_url);

        let issuer_store = MemorySecrets::default();
        seed_identity(
            &issuer_store,
            &SyncIdentity {
                version: 2,
                device_nonce: Some("i-nonce".into()),
                device_id: Some("i-dev".into()),
                root_key: Some(crypto::generate_root_key()),
                key_version: Some(3),
                ..Default::default()
            },
        );
        let claimer_store = MemorySecrets::default();
        seed_identity(
            &claimer_store,
            &SyncIdentity {
                version: 2,
                device_nonce: Some("c-nonce".into()),
                device_id: Some("c-dev".into()),
                ..Default::default()
            },
        );

        let issuer_rt = DeviceSyncRuntimeState::new();
        let claimer_rt = DeviceSyncRuntimeState::new();

        let started = start_issuer_session(&issuer_rt, &issuer_store, &client, || async {
            Ok("tok".to_string())
        })
        .await
        .unwrap();
        let claimed = claim_pairing_session(
            &claimer_rt,
            &claimer_store,
            &client,
            || async { Ok("tok".to_string()) },
            started.code.clone(),
        )
        .await
        .unwrap();
        poll_issuer_session(&issuer_rt, &client, "tok", &started.handle_id)
            .await
            .unwrap();

        // Wrong role rejected
        assert!(
            poll_claimer_keys(&issuer_rt, &client, "tok", &started.handle_id)
                .await
                .is_err()
        );

        // Concurrent in-flight completion rejected, then released when guard drops
        {
            let _guard = issuer_rt
                .begin_pairing_in_flight(&started.handle_id, true)
                .unwrap();
            assert!(issuer_rt
                .begin_pairing_in_flight(&started.handle_id, true)
                .is_err());
        }
        assert!(issuer_rt
            .begin_pairing_in_flight(&started.handle_id, true)
            .is_ok());

        // Complete issuer so claimer can fetch keys
        approve_issuer_pairing(&issuer_rt, &client, "tok", &started.handle_id)
            .await
            .unwrap();
        prepare_and_send_issuer_key_bundle(
            &issuer_rt,
            &issuer_store,
            &client,
            || async { Ok("tok".to_string()) },
            &started.handle_id,
        )
        .await
        .unwrap();
        poll_claimer_keys(&claimer_rt, &client, "tok", &claimed.handle_id)
            .await
            .unwrap();

        // Nonce-only replacement with same device_id must fail closed!
        seed_identity(
            &claimer_store,
            &SyncIdentity {
                version: 2,
                device_nonce: Some("replaced-nonce".into()),
                device_id: Some("c-dev".into()),
                ..Default::default()
            },
        );
        let nonce_err = complete_claimer_key_exchange(
            &claimer_rt,
            &claimer_store,
            &client,
            "tok",
            &claimed.handle_id,
        )
        .await
        .unwrap_err();
        assert!(nonce_err.starts_with(SYNC_IDENTITY_CHANGED));
        let saved: SyncIdentity = serde_json::from_str(
            &claimer_store
                .get_secret(SYNC_IDENTITY_KEY)
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        assert!(saved.root_key.is_none());

        // Restore original nonce, then force local expiry into the past → must fail closed and drop secrets!
        seed_identity(
            &claimer_store,
            &SyncIdentity {
                version: 2,
                device_nonce: Some("c-nonce".into()),
                device_id: Some("c-dev".into()),
                ..Default::default()
            },
        );
        {
            let mut slot = claimer_rt.pairing.lock().unwrap();
            if let Some(PairingSlotEntry::Active(s)) = slot.entry.as_mut() {
                s.expires_at = Utc::now() - chrono::Duration::seconds(5);
            }
        }
        let exp_err = complete_claimer_key_exchange(
            &claimer_rt,
            &claimer_store,
            &client,
            "tok",
            &claimed.handle_id,
        )
        .await
        .unwrap_err();
        assert!(exp_err.starts_with(SYNC_PAIRING_SESSION_EXPIRED));
        assert!(claimer_rt.pairing.lock().unwrap().entry.is_none());
        let saved_after_exp: SyncIdentity = serde_json::from_str(
            &claimer_store
                .get_secret(SYNC_IDENTITY_KEY)
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        assert!(saved_after_exp.root_key.is_none());

        server.abort();
    }

    #[tokio::test]
    async fn cloud_canceled_spelling_expired_404_and_transient_keychain_error() {
        let relay_state = Arc::new(Mutex::new(MockRelayState::default()));
        let (base_url, server) = spawn_mock_relay(Arc::clone(&relay_state)).await;
        let client = DeviceSyncClient::new(&base_url);

        let issuer_root = crypto::generate_root_key();
        let issuer_store = MemorySecrets::default();
        seed_identity(
            &issuer_store,
            &SyncIdentity {
                version: 2,
                device_nonce: Some("i-nonce".into()),
                device_id: Some("i-dev".into()),
                root_key: Some(issuer_root.clone()),
                key_version: Some(3),
                ..Default::default()
            },
        );
        let claimer_store = FlakyMemorySecrets {
            inner: MemorySecrets::default(),
            fail_reads: std::sync::atomic::AtomicBool::new(false),
        };
        seed_identity(
            &claimer_store.inner,
            &SyncIdentity {
                version: 2,
                device_nonce: Some("c-nonce".into()),
                device_id: Some("c-dev".into()),
                ..Default::default()
            },
        );

        let issuer_rt = DeviceSyncRuntimeState::new();
        let claimer_rt = DeviceSyncRuntimeState::new();

        // 1. Cloud returns US spelling "canceled" -> both issuer & claimer deserialize cleanly
        //    to PairingStatus::Cancelled and immediately drop & zeroize their active sessions.
        let started = start_issuer_session(&issuer_rt, &issuer_store, &client, || async {
            Ok("tok".to_string())
        })
        .await
        .unwrap();
        let claimed = claim_pairing_session(
            &claimer_rt,
            &claimer_store,
            &client,
            || async { Ok("tok".to_string()) },
            started.code.clone(),
        )
        .await
        .unwrap();
        relay_state.lock().unwrap().status = "canceled".to_string();

        let issuer_polled = poll_issuer_session(&issuer_rt, &client, "tok", &started.handle_id)
            .await
            .unwrap();
        assert_eq!(issuer_polled.status, PairingStatus::Cancelled);
        assert!(issuer_rt.pairing.lock().unwrap().entry.is_none());

        let claimer_polled = poll_claimer_keys(&claimer_rt, &client, "tok", &claimed.handle_id)
            .await
            .unwrap();
        assert_eq!(claimer_polled.status, PairingStatus::Cancelled);
        assert!(claimer_rt.pairing.lock().unwrap().entry.is_none());

        // 2. Expired issuer session when Cloud returns 404 PAIRING_SESSION_NOT_FOUND
        //    must still clear & zeroize local secrets and report PairingStatus::Expired.
        let started2 = start_issuer_session(&issuer_rt, &issuer_store, &client, || async {
            Ok("tok".to_string())
        })
        .await
        .unwrap();
        {
            let mut slot = issuer_rt.pairing.lock().unwrap();
            if let Some(PairingSlotEntry::Active(s)) = slot.entry.as_mut() {
                s.expires_at = Utc::now() - chrono::Duration::seconds(5);
            }
        }
        relay_state.lock().unwrap().return_404_on_get_pairing = true;
        let expired_poll = poll_issuer_session(&issuer_rt, &client, "tok", &started2.handle_id)
            .await
            .unwrap();
        assert_eq!(expired_poll.status, PairingStatus::Expired);
        assert!(issuer_rt.pairing.lock().unwrap().entry.is_none());

        // 3. Transient SecretStoreUnavailable during claimer key persistence must NOT be mapped
        //    to terminal SYNC_IDENTITY_CHANGED; once store recovers, same-handle retry succeeds.
        relay_state.lock().unwrap().return_404_on_get_pairing = false;
        let started3 = start_issuer_session(&issuer_rt, &issuer_store, &client, || async {
            Ok("tok".to_string())
        })
        .await
        .unwrap();
        let claimed3 = claim_pairing_session(
            &claimer_rt,
            &claimer_store,
            &client,
            || async { Ok("tok".to_string()) },
            started3.code.clone(),
        )
        .await
        .unwrap();
        poll_issuer_session(&issuer_rt, &client, "tok", &started3.handle_id)
            .await
            .unwrap();
        approve_issuer_pairing(&issuer_rt, &client, "tok", &started3.handle_id)
            .await
            .unwrap();
        prepare_and_send_issuer_key_bundle(
            &issuer_rt,
            &issuer_store,
            &client,
            || async { Ok("tok".to_string()) },
            &started3.handle_id,
        )
        .await
        .unwrap();
        poll_claimer_keys(&claimer_rt, &client, "tok", &claimed3.handle_id)
            .await
            .unwrap();

        claimer_store
            .fail_reads
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let transient_err = complete_claimer_key_exchange(
            &claimer_rt,
            &claimer_store,
            &client,
            "tok",
            &claimed3.handle_id,
        )
        .await
        .unwrap_err();
        assert_eq!(
            transient_err,
            wealthfolio_core::secrets::SECRET_STORE_UNAVAILABLE
        );
        assert!(claimer_rt.is_pairing_handle_active(&claimed3.handle_id));

        claimer_store
            .fail_reads
            .store(false, std::sync::atomic::Ordering::SeqCst);
        let completed = complete_claimer_key_exchange(
            &claimer_rt,
            &claimer_store,
            &client,
            "tok",
            &claimed3.handle_id,
        )
        .await
        .unwrap();
        assert_eq!(completed.key_version, 3);
        let saved: SyncIdentity = serde_json::from_str(
            &claimer_store
                .inner
                .get_secret(SYNC_IDENTITY_KEY)
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(saved.root_key.as_deref(), Some(issuer_root.as_str()));

        // 4. Finishing an expired handle while a new code is starting must not invalidate the new session.
        let old_started = start_issuer_session(&issuer_rt, &issuer_store, &client, || async {
            Ok("tok".to_string())
        })
        .await
        .unwrap();
        let old_handle = old_started.handle_id.clone();
        let new_started = start_issuer_session(&issuer_rt, &issuer_store, &client, || {
            issuer_rt.finish_pairing_handle(&old_handle);
            async { Ok("tok".to_string()) }
        })
        .await
        .unwrap();
        assert!(issuer_rt.is_pairing_handle_active(&new_started.handle_id));
        assert!(!issuer_rt.is_pairing_handle_active(&old_started.handle_id));

        server.abort();
    }

    #[tokio::test]
    async fn pairing_v2_signed_roundtrip_and_security_rejections() {
        let issuer_store = MemorySecrets::default();
        let claimer_store = MemorySecrets::default();
        let issuer_device_id = "11111111-1111-4111-8111-111111111111";
        let claimer_device_id = "22222222-2222-4222-8222-222222222222";
        let issuer_root = crypto::generate_root_key();

        let issuer_signing_kp = signing::load_or_create_device_signing_key(&issuer_store).unwrap();
        let issuer_signing_pub = issuer_signing_kp.public_key_b64();
        issuer_store
            .set_secret(
                SYNC_IDENTITY_KEY,
                &serde_json::to_string(&SyncIdentity {
                    version: 2,
                    device_id: Some(issuer_device_id.to_string()),
                    device_nonce: Some("nonce-issuer-v2".to_string()),
                    root_key: Some(issuer_root.clone()),
                    key_version: Some(4),
                    ..Default::default()
                })
                .unwrap(),
            )
            .unwrap();
        claimer_store
            .set_secret(
                SYNC_IDENTITY_KEY,
                &serde_json::to_string(&SyncIdentity {
                    version: 2,
                    device_id: Some(claimer_device_id.to_string()),
                    device_nonce: Some("nonce-claimer-v2".to_string()),
                    ..Default::default()
                })
                .unwrap(),
            )
            .unwrap();

        #[derive(Default)]
        struct V2Relay {
            pairing_id: String,
            issuer_eph_pub: String,
            issuer_signing_pub: Option<String>,
            claimer_eph_pub: Option<String>,
            claimer_signing_pub: Option<String>,
            status: String,
            stored_payload_type: Option<String>,
            stored_payload_b64: Option<String>,
            confirm_signature: Option<String>,
            tamper_bundle_sig: bool,
            force_v1_downgrade_msg: bool,
            force_v1_claim_response: bool,
            force_v1_poll_response: bool,
            cancel_count: usize,
        }

        let relay = Arc::new(Mutex::new(V2Relay {
            issuer_signing_pub: Some(issuer_signing_pub.clone()),
            ..Default::default()
        }));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!("http://{}", listener.local_addr().unwrap());
        let relay_srv = Arc::clone(&relay);

        let server = tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                let header_end = loop {
                    let n = socket.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        break None;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        break Some(pos);
                    }
                };
                let Some(header_end) = header_end else {
                    continue;
                };
                let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
                let mut lines = head.lines();
                let req_line = lines.next().unwrap_or_default().to_string();
                let mut parts = req_line.split_whitespace();
                let method = parts.next().unwrap_or_default().to_string();
                let path = parts.next().unwrap_or_default().to_string();
                let mut content_len = 0usize;
                for line in lines {
                    if let Some((k, v)) = line.split_once(':') {
                        if k.trim().eq_ignore_ascii_case("content-length") {
                            content_len = v.trim().parse().unwrap_or(0);
                        }
                    }
                }
                let mut body = buf[header_end + 4..].to_vec();
                while body.len() < content_len {
                    let n = socket.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    body.extend_from_slice(&chunk[..n]);
                }
                body.truncate(content_len);
                let body_json: serde_json::Value =
                    serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null);

                let expires_at = (Utc::now() + chrono::Duration::minutes(5)).to_rfc3339();
                let body_str = {
                    let mut st = relay_srv.lock().unwrap();
                    let resp_body = if method == "POST" && path.ends_with("/pairings") {
                        st.pairing_id = Uuid::new_v4().to_string();
                        st.issuer_eph_pub = body_json["ephemeral_public_key"]
                            .as_str()
                            .unwrap()
                            .to_string();
                        st.claimer_eph_pub = None;
                        st.claimer_signing_pub = None;
                        st.stored_payload_type = None;
                        st.stored_payload_b64 = None;
                        st.confirm_signature = None;
                        st.status = "open".to_string();
                        serde_json::json!({
                            "pairing_id": st.pairing_id,
                            "expires_at": expires_at,
                            "key_version": 4,
                            "require_sas": true,
                            "issuer_signing_pub": st.issuer_signing_pub
                        })
                    } else if method == "POST" && path.ends_with("/pairings/claim") {
                        st.claimer_eph_pub = body_json["ephemeral_public_key"]
                            .as_str()
                            .map(str::to_string);
                        st.claimer_signing_pub =
                            body_json["signing_public_key"].as_str().map(str::to_string);
                        st.status = "claimed".to_string();
                        if st.force_v1_claim_response {
                            serde_json::json!({
                                "session_id": st.pairing_id,
                                "issuer_device_id": issuer_device_id,
                                "issuer_ephemeral_pub": st.issuer_eph_pub,
                                "issuer_signing_pub": null,
                                "protocol_version": 1,
                                "e2ee_key_version": 4,
                                "require_sas": true,
                                "expires_at": expires_at
                            })
                        } else {
                            serde_json::json!({
                                "session_id": st.pairing_id,
                                "issuer_device_id": issuer_device_id,
                                "issuer_ephemeral_pub": st.issuer_eph_pub,
                                "issuer_signing_pub": st.issuer_signing_pub,
                                "protocol_version": 2,
                                "e2ee_key_version": 4,
                                "require_sas": true,
                                "expires_at": expires_at
                            })
                        }
                    } else if method == "GET"
                        && path.contains("/pairings/")
                        && !path.ends_with("/messages")
                    {
                        if st.force_v1_poll_response {
                            serde_json::json!({
                                "pairing_id": st.pairing_id,
                                "status": st.status,
                                "claimer_device_id": st.claimer_eph_pub.as_ref().map(|_| claimer_device_id),
                                "claimer_ephemeral_pub": st.claimer_eph_pub,
                                "claimer_signing_pub": null,
                                "protocol_version": 1,
                                "expires_at": expires_at
                            })
                        } else {
                            serde_json::json!({
                                "pairing_id": st.pairing_id,
                                "status": st.status,
                                "claimer_device_id": st.claimer_eph_pub.as_ref().map(|_| claimer_device_id),
                                "claimer_ephemeral_pub": st.claimer_eph_pub,
                                "claimer_signing_pub": st.claimer_signing_pub,
                                "protocol_version": if st.claimer_signing_pub.is_some() { 2 } else { 1 },
                                "expires_at": expires_at
                            })
                        }
                    } else if method == "POST" && path.ends_with("/approve") {
                        st.status = "approved".to_string();
                        serde_json::json!({ "success": true })
                    } else if method == "POST" && path.ends_with("/complete") {
                        assert_eq!(body_json["payload_type"].as_str(), Some("rk_transfer_v2"));
                        let bundle_b64 = body_json["encrypted_key_bundle"].as_str().unwrap();
                        let mut sig_b64 = body_json["signature"].as_str().unwrap().to_string();
                        let issuer_sig_pub = st.issuer_signing_pub.as_deref().unwrap();
                        let transcript = signing::build_pairing_v2_transcript(
                            &signing::PairingV2TranscriptParams {
                                session_id: &st.pairing_id,
                                key_version: 4,
                                issuer_device_id,
                                claimer_device_id,
                                issuer_eph_pub: &st.issuer_eph_pub,
                                claimer_eph_pub: st.claimer_eph_pub.as_deref().unwrap(),
                                issuer_signing_pub: issuer_sig_pub,
                                claimer_signing_pub: st.claimer_signing_pub.as_deref().unwrap(),
                            },
                        );
                        let raw_bundle = BASE64.decode(bundle_b64).unwrap();
                        let msg = signing::build_pairing_v2_issuer_bundle_message(
                            &transcript,
                            &raw_bundle,
                        );
                        signing::verify_ed25519_signature(issuer_sig_pub, &msg, &sig_b64)
                            .expect("Cloud verifies issuer Pairing v2 signature");
                        if st.tamper_bundle_sig {
                            let mut sig_bytes = BASE64.decode(&sig_b64).unwrap();
                            sig_bytes[0] ^= 0xff;
                            sig_b64 = BASE64.encode(sig_bytes);
                        }
                        let envelope = serde_json::json!({
                            "v": 2,
                            "encrypted_key_bundle": bundle_b64,
                            "signature": sig_b64
                        })
                        .to_string();
                        st.stored_payload_type = Some(if st.force_v1_downgrade_msg {
                            "rk_transfer_v1".to_string()
                        } else {
                            "rk_transfer_v2".to_string()
                        });
                        st.stored_payload_b64 = Some(BASE64.encode(envelope.as_bytes()));
                        st.status = "completed".to_string();
                        serde_json::json!({ "success": true, "remote_seed_present": false })
                    } else if method == "GET" && path.ends_with("/messages") {
                        let messages = match (&st.stored_payload_type, &st.stored_payload_b64) {
                            (Some(pt), Some(pl)) => vec![serde_json::json!({
                                "id": Uuid::new_v4().to_string(),
                                "payload_type": pt,
                                "payload": pl,
                                "created_at": "2026-05-01T00:00:00.000Z"
                            })],
                            _ => vec![],
                        };
                        serde_json::json!({
                            "session_status": st.status,
                            "messages": messages
                        })
                    } else if method == "POST" && path.ends_with("/confirm") {
                        let confirm_sig = body_json["confirm_signature"]
                            .as_str()
                            .expect("Pairing v2 must send confirm_signature")
                            .to_string();
                        let issuer_sig_pub = st.issuer_signing_pub.as_deref().unwrap();
                        let transcript = signing::build_pairing_v2_transcript(
                            &signing::PairingV2TranscriptParams {
                                session_id: &st.pairing_id,
                                key_version: 4,
                                issuer_device_id,
                                claimer_device_id,
                                issuer_eph_pub: &st.issuer_eph_pub,
                                claimer_eph_pub: st.claimer_eph_pub.as_deref().unwrap(),
                                issuer_signing_pub: issuer_sig_pub,
                                claimer_signing_pub: st.claimer_signing_pub.as_deref().unwrap(),
                            },
                        );
                        let confirm_msg =
                            signing::build_pairing_v2_claimer_confirm_message(&transcript);
                        signing::verify_ed25519_signature(
                            st.claimer_signing_pub.as_deref().unwrap(),
                            &confirm_msg,
                            &confirm_sig,
                        )
                        .expect("Cloud verifies claimer Pairing v2 confirm signature");
                        st.confirm_signature = Some(confirm_sig);
                        serde_json::json!({
                            "success": true,
                            "key_version": 4,
                            "portfolio_generation": 1,
                            "remote_seed_present": false,
                            "signing_key_bound": true
                        })
                    } else if method == "POST" && path.ends_with("/cancel") {
                        st.cancel_count += 1;
                        st.status = "canceled".to_string();
                        serde_json::json!({ "success": true })
                    } else {
                        serde_json::json!({ "success": true })
                    };
                    resp_body.to_string()
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body_str}",
                    body_str.len()
                );
                let _ = socket.write_all(resp.as_bytes()).await;
            }
        });

        let client = DeviceSyncClient::new(&base_url);
        let issuer_rt = DeviceSyncRuntimeState::new();
        let claimer_rt = DeviceSyncRuntimeState::new();

        // 1. Happy-path Pairing v2 roundtrip: exact SAS v2 match + signed bundle + signed confirm.
        let started = start_issuer_session(&issuer_rt, &issuer_store, &client, || async {
            Ok("tok".to_string())
        })
        .await
        .unwrap();
        let claimed = claim_pairing_session(
            &claimer_rt,
            &claimer_store,
            &client,
            || async { Ok("tok".to_string()) },
            started.code.clone(),
        )
        .await
        .unwrap();
        let polled = poll_issuer_session(&issuer_rt, &client, "tok", &started.handle_id)
            .await
            .unwrap();
        assert!(polled.claimed);
        assert_eq!(polled.sas.as_deref(), Some(claimed.sas.as_str()));

        approve_issuer_pairing(&issuer_rt, &client, "tok", &started.handle_id)
            .await
            .unwrap();
        prepare_and_send_issuer_key_bundle(
            &issuer_rt,
            &issuer_store,
            &client,
            || async { Ok("tok".to_string()) },
            &started.handle_id,
        )
        .await
        .unwrap();
        let keys = poll_claimer_keys(&claimer_rt, &client, "tok", &claimed.handle_id)
            .await
            .unwrap();
        assert!(keys.received);
        assert_eq!(keys.key_version, Some(4));

        let completed = complete_claimer_key_exchange(
            &claimer_rt,
            &claimer_store,
            &client,
            "tok",
            &claimed.handle_id,
        )
        .await
        .unwrap();
        assert_eq!(completed.key_version, 4);
        assert!(relay.lock().unwrap().confirm_signature.is_some());
        let saved: SyncIdentity = serde_json::from_str(
            &claimer_store
                .get_secret(SYNC_IDENTITY_KEY)
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(saved.root_key.as_deref(), Some(issuer_root.as_str()));

        // 1b. Legacy v1 issuer rejected on claim and cancelled immediately on Cloud.
        let started_v1_issuer =
            start_issuer_session(&issuer_rt, &issuer_store, &client, || async {
                Ok("tok".to_string())
            })
            .await
            .unwrap();
        relay.lock().unwrap().force_v1_claim_response = true;
        let v1_claim_err = claim_pairing_session(
            &claimer_rt,
            &claimer_store,
            &client,
            || async { Ok("tok".to_string()) },
            started_v1_issuer.code.clone(),
        )
        .await
        .unwrap_err();
        assert!(v1_claim_err.contains("PAIRING_UPDATE_REQUIRED"));
        assert_eq!(relay.lock().unwrap().cancel_count, 1);
        assert_eq!(relay.lock().unwrap().status, "canceled");
        relay.lock().unwrap().force_v1_claim_response = false;

        // 1c. Legacy v1 claimer rejected on issuer poll before approval and cancelled on Cloud.
        let started_v1_claimer =
            start_issuer_session(&issuer_rt, &issuer_store, &client, || async {
                Ok("tok".to_string())
            })
            .await
            .unwrap();
        let _ = claim_pairing_session(
            &claimer_rt,
            &claimer_store,
            &client,
            || async { Ok("tok".to_string()) },
            started_v1_claimer.code.clone(),
        )
        .await
        .unwrap();
        relay.lock().unwrap().force_v1_poll_response = true;
        let v1_poll_err =
            poll_issuer_session(&issuer_rt, &client, "tok", &started_v1_claimer.handle_id)
                .await
                .unwrap_err();
        assert!(v1_poll_err.contains("PAIRING_UPDATE_REQUIRED"));
        assert_eq!(relay.lock().unwrap().cancel_count, 2);
        assert!(!issuer_rt.is_pairing_handle_active(&started_v1_claimer.handle_id));
        relay.lock().unwrap().force_v1_poll_response = false;

        // 2. Tampered issuer bundle signature MUST fail closed before decrypting.
        relay.lock().unwrap().tamper_bundle_sig = true;
        let started2 = start_issuer_session(&issuer_rt, &issuer_store, &client, || async {
            Ok("tok".to_string())
        })
        .await
        .unwrap();
        let claimed2 = claim_pairing_session(
            &claimer_rt,
            &claimer_store,
            &client,
            || async { Ok("tok".to_string()) },
            started2.code.clone(),
        )
        .await
        .unwrap();
        poll_issuer_session(&issuer_rt, &client, "tok", &started2.handle_id)
            .await
            .unwrap();
        prepare_and_send_issuer_key_bundle(
            &issuer_rt,
            &issuer_store,
            &client,
            || async { Ok("tok".to_string()) },
            &started2.handle_id,
        )
        .await
        .unwrap();
        let tamper_err = poll_claimer_keys(&claimer_rt, &client, "tok", &claimed2.handle_id)
            .await
            .unwrap_err();
        assert!(tamper_err.contains(SYNC_PAIRING_SESSION_INVALID));

        // 3. v2-to-v1 downgrade message MUST fail closed.
        {
            let mut st = relay.lock().unwrap();
            st.tamper_bundle_sig = false;
            st.force_v1_downgrade_msg = true;
        }
        let started3 = start_issuer_session(&issuer_rt, &issuer_store, &client, || async {
            Ok("tok".to_string())
        })
        .await
        .unwrap();
        let claimed3 = claim_pairing_session(
            &claimer_rt,
            &claimer_store,
            &client,
            || async { Ok("tok".to_string()) },
            started3.code.clone(),
        )
        .await
        .unwrap();
        poll_issuer_session(&issuer_rt, &client, "tok", &started3.handle_id)
            .await
            .unwrap();
        prepare_and_send_issuer_key_bundle(
            &issuer_rt,
            &issuer_store,
            &client,
            || async { Ok("tok".to_string()) },
            &started3.handle_id,
        )
        .await
        .unwrap();
        let downgrade_err = poll_claimer_keys(&claimer_rt, &client, "tok", &claimed3.handle_id)
            .await
            .unwrap_err();
        assert!(downgrade_err.contains("Downgrade"));

        // 4. Unbound issuer (no signing_public_key on Cloud) fails closed and cancels session.
        relay.lock().unwrap().issuer_signing_pub = None;
        let unbound_err = start_issuer_session(&issuer_rt, &issuer_store, &client, || async {
            Ok("tok".to_string())
        })
        .await
        .unwrap_err();
        assert!(unbound_err.contains("PAIRING_SIGNING_KEY_REQUIRED"));
        assert_eq!(relay.lock().unwrap().cancel_count, 3);
        relay.lock().unwrap().issuer_signing_pub = Some(issuer_signing_pub.clone());

        // 5. Mismatched local issuer signing key fails closed and cancels Cloud session.
        signing::clear_device_signing_key(&issuer_store).unwrap();
        let mismatch_err = start_issuer_session(&issuer_rt, &issuer_store, &client, || async {
            Ok("tok".to_string())
        })
        .await
        .unwrap_err();
        assert!(mismatch_err.contains(SYNC_IDENTITY_CHANGED));
        assert_eq!(relay.lock().unwrap().cancel_count, 4);

        server.abort();
    }
}
