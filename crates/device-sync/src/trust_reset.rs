//! Crash-safe staged recoverable device trust reset.
//!
//! When a trusted device rotates the personal root key and its own Ed25519 signing
//! key (`POST /api/v1/sync/team/keys/reset` with `rekey_broker_vault`), the Cloud
//! atomically re-encrypts the broker vault under the new root key AND binds the new
//! signing public key. If the HTTP response is lost or the process crashes in flight,
//! the old signing key is already invalid on Cloud.
//!
//! To recover cleanly — even after the 24-hour Cloud idempotency window expires — we:
//! 1. Generate and durably persist the candidate `pending_root_key`, `pending_signing_key`,
//!    and `StagedTrustResetMeta` into `SecretStore` (verified via readback) BEFORE calling
//!    Cloud, leaving the active `SYNC_IDENTITY_KEY` and `DEVICE_SIGNING_KEY` untouched.
//! 2. Submit the reset signed with the OLD signing key and containing both
//!    `old_broker_unlock_key` and `new_broker_unlock_key` plus `new_signing_public_key`.
//! 3. On confirmed success (or on restart via `reconcile_staged_trust_reset` using the
//!    server's authoritative `(current_root_epoch, device.signing_key_id)` from
//!    `GET /api/v1/brokerage/status`), promote the staged keys into active `SecretStore`
//!    entries, verify readback, and only then clear the staged entries.

use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use serde::{Deserialize, Serialize};
use std::fmt;
use wealthfolio_core::secrets::{
    SecretStore, DEVICE_SIGNING_KEY, STAGED_TRUST_RESET_META_KEY, STAGED_TRUST_RESET_ROOT_KEY,
    STAGED_TRUST_RESET_SIGNING_KEY, SYNC_IDENTITY_KEY,
};
use zeroize::Zeroizing;

use crate::crypto::{derive_broker_unlock_key, generate_root_key};
use crate::enroll_service::SyncIdentity;
use crate::signing::{load_device_signing_key, DeviceSigningKeyPair};

/// Non-secret metadata tracking an in-flight staged recoverable trust reset.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StagedTrustResetMeta {
    pub operation_id: String,
    pub device_id: String,
    pub internal_user_id: String,
    pub old_epoch: i32,
    pub target_epoch: i32,
    pub old_signing_key_id: String,
    pub pending_signing_key_id: String,
}

/// Complete staged trust reset state held in memory during reset or recovery.
/// Secret fields are zeroized on drop and redacted from `Debug`.
#[derive(Clone)]
pub struct StagedTrustReset {
    pub pending_root_key: Zeroizing<String>,
    pub pending_signing_key: DeviceSigningKeyPair,
    pub meta: StagedTrustResetMeta,
}

impl fmt::Debug for StagedTrustReset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StagedTrustReset")
            .field("pending_root_key", &"[REDACTED]")
            .field("pending_signing_key", &self.pending_signing_key)
            .field("meta", &self.meta)
            .finish()
    }
}

/// Payload needed to issue a recoverable trust reset request to Cloud.
/// All secret key values are zeroized on drop and redacted from `Debug`.
pub struct StagedRecoverableResetBundle {
    pub staged: StagedTrustReset,
    pub old_signing_key: DeviceSigningKeyPair,
    pub old_broker_unlock_key_b64: Zeroizing<String>,
    pub new_broker_unlock_key_b64: Zeroizing<String>,
    pub new_signing_public_key: String,
}

impl fmt::Debug for StagedRecoverableResetBundle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StagedRecoverableResetBundle")
            .field("staged", &self.staged)
            .field("old_signing_key", &self.old_signing_key)
            .field("old_broker_unlock_key_b64", &"[REDACTED]")
            .field("new_broker_unlock_key_b64", &"[REDACTED]")
            .field("new_signing_public_key", &self.new_signing_public_key)
            .finish()
    }
}

/// Outcome of reconciling an interrupted staged recoverable trust reset against
/// Cloud's authoritative `(current_root_epoch, device.signing_key_id)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StagedResetReconciliation {
    /// No staged trust reset exists in `SecretStore`.
    NoStagedReset,
    /// Cloud committed the staged reset; local active keys have been promoted and
    /// staged entries removed.
    Promoted {
        new_epoch: i32,
        signing_key_id: String,
    },
    /// Cloud is still on the previous epoch and signing key; the caller may either
    /// retry using the same `operation_id` or discard the staged reset.
    NotCommittedCanRetry { operation_id: String },
    /// Cloud moved to an unexpected epoch or signing key; staged secrets were discarded
    /// without clobbering active credentials.
    ConflictDiscarded { server_epoch: i32 },
}

fn secret_err(err: wealthfolio_core::Error) -> String {
    err.public_error().error_code
}

/// Stage a fresh candidate root key + Ed25519 signing key in `SecretStore` and
/// verify readback durability BEFORE modifying active credentials or calling Cloud.
pub fn stage_recoverable_trust_reset(
    store: &dyn SecretStore,
    internal_user_id: &str,
    old_epoch: i32,
) -> Result<StagedRecoverableResetBundle, String> {
    if old_epoch < 1 {
        return Err("Active root epoch must be at least 1 for recoverable reset".to_string());
    }
    let parsed_user = uuid::Uuid::parse_str(internal_user_id.trim())
        .map_err(|_| "Invalid internal user ID (must be a UUID)".to_string())?;
    let canonical_user_id = parsed_user.hyphenated().to_string();

    // Load active identity & active signing key (must remain intact until promotion).
    let active_json = store
        .get_secret(SYNC_IDENTITY_KEY)
        .map_err(secret_err)?
        .map(Zeroizing::new)
        .ok_or_else(|| "DEVICE_NOT_TRUSTED: Device is not enrolled".to_string())?;
    let active_identity: SyncIdentity = serde_json::from_str(&active_json)
        .map_err(|_| "Invalid stored sync identity".to_string())?;
    let device_id = active_identity
        .device_id
        .clone()
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| "DEVICE_NOT_TRUSTED: Missing device ID".to_string())?;
    let old_root_key = active_identity
        .root_key
        .clone()
        .filter(|k| !k.trim().is_empty())
        .map(Zeroizing::new)
        .ok_or_else(|| "DEVICE_NOT_TRUSTED: Missing active root key".to_string())?;
    let old_signing_key = load_device_signing_key(store)?
        .ok_or_else(|| "DEVICE_SIGNATURE_REQUIRED: Missing active signing key".to_string())?;

    // If a staged reset already exists for this exact `(device_id, internal_user_id, old_epoch)`,
    // reuse it so retries after a network blip keep the exact same operation_id and keys.
    let staged = match load_staged_trust_reset(store)? {
        Some(existing)
            if existing.meta.device_id == device_id
                && existing.meta.internal_user_id == canonical_user_id
                && existing.meta.old_epoch == old_epoch
                && existing.meta.old_signing_key_id == old_signing_key.key_id() =>
        {
            existing
        }
        _ => {
            clear_staged_trust_reset(store)?;
            let pending_root_key = Zeroizing::new(generate_root_key());
            let pending_signing_key = DeviceSigningKeyPair::generate();
            let target_epoch = old_epoch
                .checked_add(1)
                .ok_or_else(|| "Root epoch overflow".to_string())?;
            let meta = StagedTrustResetMeta {
                operation_id: uuid::Uuid::new_v4().to_string(),
                device_id: device_id.clone(),
                internal_user_id: canonical_user_id.clone(),
                old_epoch,
                target_epoch,
                old_signing_key_id: old_signing_key.key_id(),
                pending_signing_key_id: pending_signing_key.key_id(),
            };
            persist_and_verify_staged(store, &pending_root_key, &pending_signing_key, &meta)?;
            StagedTrustReset {
                pending_root_key,
                pending_signing_key,
                meta,
            }
        }
    };

    let old_unlock_raw = derive_broker_unlock_key(&old_root_key, &canonical_user_id)?;
    let new_unlock_raw = derive_broker_unlock_key(&staged.pending_root_key, &canonical_user_id)?;
    let new_signing_public_key = staged.pending_signing_key.public_key_b64();

    Ok(StagedRecoverableResetBundle {
        staged,
        old_signing_key,
        old_broker_unlock_key_b64: Zeroizing::new(BASE64.encode(old_unlock_raw.as_slice())),
        new_broker_unlock_key_b64: Zeroizing::new(BASE64.encode(new_unlock_raw.as_slice())),
        new_signing_public_key,
    })
}

fn persist_and_verify_staged(
    store: &dyn SecretStore,
    pending_root_key: &Zeroizing<String>,
    pending_signing_key: &DeviceSigningKeyPair,
    meta: &StagedTrustResetMeta,
) -> Result<(), String> {
    let pending_seed = pending_signing_key.seed_b64();
    let meta_json =
        serde_json::to_string(meta).map_err(|_| "Failed to serialize staged reset metadata")?;

    store
        .set_secret(STAGED_TRUST_RESET_ROOT_KEY, pending_root_key)
        .map_err(secret_err)?;
    store
        .set_secret(STAGED_TRUST_RESET_SIGNING_KEY, &pending_seed)
        .map_err(secret_err)?;
    store
        .set_secret(STAGED_TRUST_RESET_META_KEY, &meta_json)
        .map_err(secret_err)?;

    // Verify durable readback before returning so a silently failing keychain can never
    // send a reset whose new keys we cannot reload after a crash.
    let read_root = store
        .get_secret(STAGED_TRUST_RESET_ROOT_KEY)
        .map_err(secret_err)?
        .map(Zeroizing::new);
    let read_seed = store
        .get_secret(STAGED_TRUST_RESET_SIGNING_KEY)
        .map_err(secret_err)?
        .map(Zeroizing::new);
    let read_meta = store
        .get_secret(STAGED_TRUST_RESET_META_KEY)
        .map_err(secret_err)?;

    let readback_ok = read_root.as_deref().map(String::as_str) == Some(pending_root_key.as_str())
        && read_seed.as_deref().map(String::as_str) == Some(pending_seed.as_str())
        && read_meta.as_deref() == Some(meta_json.as_str());
    if !readback_ok {
        let _ = clear_staged_trust_reset(store);
        return Err("SECRET_STORE_UNAVAILABLE".to_string());
    }
    Ok(())
}

/// Load any staged recoverable trust reset from `SecretStore`.
/// Returns `Ok(None)` if no staged reset is present.
pub fn load_staged_trust_reset(
    store: &dyn SecretStore,
) -> Result<Option<StagedTrustReset>, String> {
    let meta_raw = store
        .get_secret(STAGED_TRUST_RESET_META_KEY)
        .map_err(secret_err)?;
    let Some(meta_json) = meta_raw else {
        return Ok(None);
    };
    let meta: StagedTrustResetMeta = serde_json::from_str(&meta_json)
        .map_err(|_| "Corrupted staged trust reset metadata".to_string())?;
    let Some(pending_root_key) = store
        .get_secret(STAGED_TRUST_RESET_ROOT_KEY)
        .map_err(secret_err)?
        .map(Zeroizing::new)
    else {
        return Err("Incomplete staged trust reset (missing pending root key)".to_string());
    };
    let Some(pending_seed) = store
        .get_secret(STAGED_TRUST_RESET_SIGNING_KEY)
        .map_err(secret_err)?
        .map(Zeroizing::new)
    else {
        return Err("Incomplete staged trust reset (missing pending signing key)".to_string());
    };
    let pending_signing_key = DeviceSigningKeyPair::from_seed_b64(pending_seed.trim())?;
    Ok(Some(StagedTrustReset {
        pending_root_key,
        pending_signing_key,
        meta,
    }))
}

/// Check cheaply whether a staged trust reset metadata entry is present.
pub fn has_staged_trust_reset(store: &dyn SecretStore) -> bool {
    store
        .get_secret(STAGED_TRUST_RESET_META_KEY)
        .ok()
        .flatten()
        .is_some()
}

/// Remove all staged recoverable trust reset entries from `SecretStore`.
pub fn clear_staged_trust_reset(store: &dyn SecretStore) -> Result<(), String> {
    for key in [
        STAGED_TRUST_RESET_META_KEY,
        STAGED_TRUST_RESET_ROOT_KEY,
        STAGED_TRUST_RESET_SIGNING_KEY,
    ] {
        let present = store
            .get_secret(key)
            .map_err(secret_err)?
            .map(Zeroizing::new);
        if present.is_some() {
            drop(present);
            store.delete_secret(key).map_err(secret_err)?;
        }
    }
    Ok(())
}

/// Atomically promote a Cloud-confirmed staged trust reset into the active
/// `SYNC_IDENTITY_KEY` and `DEVICE_SIGNING_KEY`, verify readback, and only then
/// remove the staged entries.
pub fn promote_staged_trust_reset(
    store: &dyn SecretStore,
    staged: &StagedTrustReset,
) -> Result<(), String> {
    let active_json = store
        .get_secret(SYNC_IDENTITY_KEY)
        .map_err(secret_err)?
        .map(Zeroizing::new)
        .ok_or_else(|| "Missing active sync identity during staged promotion".to_string())?;
    let mut identity: SyncIdentity = serde_json::from_str(&active_json)
        .map_err(|_| "Invalid active sync identity during staged promotion".to_string())?;

    if identity.device_id.as_deref() != Some(staged.meta.device_id.as_str()) {
        return Err("SYNC_IDENTITY_CHANGED: Device enrollment changed during reset".to_string());
    }

    identity.version = identity.version.max(2);
    identity.root_key = Some(staged.pending_root_key.to_string());
    identity.key_version = Some(staged.meta.target_epoch);

    let updated_identity_json = Zeroizing::new(
        serde_json::to_string(&identity)
            .map_err(|_| "Failed to serialize promoted sync identity".to_string())?,
    );
    let pending_seed = staged.pending_signing_key.seed_b64();

    // Write active identity & active signing key first while staged keys still exist as backup.
    store
        .set_secret(SYNC_IDENTITY_KEY, &updated_identity_json)
        .map_err(secret_err)?;
    store
        .set_secret(DEVICE_SIGNING_KEY, &pending_seed)
        .map_err(secret_err)?;

    // Verify durable readback of BOTH active secrets before clearing staging.
    let verify_identity = store
        .get_secret(SYNC_IDENTITY_KEY)
        .map_err(secret_err)?
        .map(Zeroizing::new);
    let verify_seed = store
        .get_secret(DEVICE_SIGNING_KEY)
        .map_err(secret_err)?
        .map(Zeroizing::new);
    if verify_identity.as_deref().map(String::as_str) != Some(updated_identity_json.as_str())
        || verify_seed.as_deref().map(String::as_str) != Some(pending_seed.as_str())
    {
        return Err("SECRET_STORE_UNAVAILABLE".to_string());
    }

    clear_staged_trust_reset(store)?;
    Ok(())
}

/// Reconcile an interrupted staged recoverable trust reset using the authoritative
/// `(current_root_epoch, device.signing_key_id)` reported by `GET /api/v1/brokerage/status`.
///
/// Works reliably even if more than 24 hours have passed and the Cloud idempotency
/// record has already expired.
pub fn reconcile_staged_trust_reset(
    store: &dyn SecretStore,
    server_root_epoch: i32,
    server_signing_key_id: Option<&str>,
) -> Result<StagedResetReconciliation, String> {
    let Some(staged) = load_staged_trust_reset(store)? else {
        return Ok(StagedResetReconciliation::NoStagedReset);
    };

    if server_root_epoch == staged.meta.target_epoch
        && server_signing_key_id == Some(staged.meta.pending_signing_key_id.as_str())
    {
        promote_staged_trust_reset(store, &staged)?;
        return Ok(StagedResetReconciliation::Promoted {
            new_epoch: staged.meta.target_epoch,
            signing_key_id: staged.meta.pending_signing_key_id,
        });
    }

    if server_root_epoch == staged.meta.old_epoch
        && server_signing_key_id == Some(staged.meta.old_signing_key_id.as_str())
    {
        return Ok(StagedResetReconciliation::NotCommittedCanRetry {
            operation_id: staged.meta.operation_id,
        });
    }

    // Cloud moved to another epoch or key (e.g., another device reset or revoked this device).
    // Discard staging without touching active credentials; caller surfaces RootEpochMismatch.
    clear_staged_trust_reset(store)?;
    Ok(StagedResetReconciliation::ConflictDiscarded {
        server_epoch: server_root_epoch,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    #[derive(Default)]
    struct MemorySecretStore(Mutex<HashMap<String, String>>);

    impl SecretStore for MemorySecretStore {
        fn set_secret(&self, service: &str, secret: &str) -> wealthfolio_core::errors::Result<()> {
            self.0
                .lock()
                .unwrap()
                .insert(service.to_string(), secret.to_string());
            Ok(())
        }
        fn get_secret(&self, service: &str) -> wealthfolio_core::errors::Result<Option<String>> {
            Ok(self.0.lock().unwrap().get(service).cloned())
        }
        fn delete_secret(&self, service: &str) -> wealthfolio_core::errors::Result<()> {
            self.0.lock().unwrap().remove(service);
            Ok(())
        }
    }

    fn seed_active_device(store: &MemorySecretStore) -> (String, String, DeviceSigningKeyPair) {
        let user_id = "11111111-1111-4111-8111-111111111111".to_string();
        let root_key = generate_root_key();
        let signing_key = DeviceSigningKeyPair::generate();
        let identity = SyncIdentity {
            version: 2,
            device_nonce: Some("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".to_string()),
            device_id: Some("bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb".to_string()),
            root_key: Some(root_key.clone()),
            key_version: Some(2),
            device_secret_key: None,
            device_public_key: None,
        };
        store
            .set_secret(
                SYNC_IDENTITY_KEY,
                &serde_json::to_string(&identity).unwrap(),
            )
            .unwrap();
        store
            .set_secret(DEVICE_SIGNING_KEY, &signing_key.seed_b64())
            .unwrap();
        (user_id, root_key, signing_key)
    }

    #[test]
    fn staging_preserves_active_identity_and_reuses_pending_operation() {
        let store = MemorySecretStore::default();
        let (user_id, old_root, old_sig) = seed_active_device(&store);

        let bundle1 = stage_recoverable_trust_reset(&store, &user_id, 2).unwrap();
        assert_eq!(bundle1.staged.meta.old_epoch, 2);
        assert_eq!(bundle1.staged.meta.target_epoch, 3);
        assert_ne!(
            bundle1.old_broker_unlock_key_b64.as_str(),
            bundle1.new_broker_unlock_key_b64.as_str()
        );
        assert_ne!(
            bundle1.staged.meta.old_signing_key_id,
            bundle1.staged.meta.pending_signing_key_id
        );

        // Active secrets remain completely untouched while staged.
        let active_identity: SyncIdentity =
            serde_json::from_str(&store.get_secret(SYNC_IDENTITY_KEY).unwrap().unwrap()).unwrap();
        assert_eq!(active_identity.root_key.as_deref(), Some(old_root.as_str()));
        assert_eq!(active_identity.key_version, Some(2));
        assert_eq!(
            load_device_signing_key(&store).unwrap().unwrap().key_id(),
            old_sig.key_id()
        );

        // Re-staging for the same epoch reuses the exact staged operation_id and keys.
        let bundle2 = stage_recoverable_trust_reset(&store, &user_id, 2).unwrap();
        assert_eq!(
            bundle1.staged.meta.operation_id,
            bundle2.staged.meta.operation_id
        );
        assert_eq!(
            bundle1.new_signing_public_key,
            bundle2.new_signing_public_key
        );
    }

    #[test]
    fn reconcile_promotes_staged_keys_when_cloud_committed_after_crash() {
        let store = MemorySecretStore::default();
        let (user_id, _old_root, _old_sig) = seed_active_device(&store);

        let bundle = stage_recoverable_trust_reset(&store, &user_id, 2).unwrap();
        let pending_key_id = bundle.staged.meta.pending_signing_key_id.clone();
        let pending_root = bundle.staged.pending_root_key.to_string();

        // Simulate crash before receiving HTTP 200; on restart GET /brokerage/status shows
        // epoch 3 and the new signing_key_id.
        let outcome =
            reconcile_staged_trust_reset(&store, 3, Some(pending_key_id.as_str())).unwrap();
        assert_eq!(
            outcome,
            StagedResetReconciliation::Promoted {
                new_epoch: 3,
                signing_key_id: pending_key_id.clone(),
            }
        );

        // Active keys are now promoted, and staged entries are cleaned up.
        assert!(!has_staged_trust_reset(&store));
        let promoted: SyncIdentity =
            serde_json::from_str(&store.get_secret(SYNC_IDENTITY_KEY).unwrap().unwrap()).unwrap();
        assert_eq!(promoted.root_key.as_deref(), Some(pending_root.as_str()));
        assert_eq!(promoted.key_version, Some(3));
        assert_eq!(
            load_device_signing_key(&store).unwrap().unwrap().key_id(),
            pending_key_id
        );
    }

    #[test]
    fn reconcile_reports_retryable_when_cloud_still_on_old_epoch() {
        let store = MemorySecretStore::default();
        let (user_id, _old_root, old_sig) = seed_active_device(&store);

        let bundle = stage_recoverable_trust_reset(&store, &user_id, 2).unwrap();
        let outcome = reconcile_staged_trust_reset(&store, 2, Some(&old_sig.key_id())).unwrap();
        assert_eq!(
            outcome,
            StagedResetReconciliation::NotCommittedCanRetry {
                operation_id: bundle.staged.meta.operation_id,
            }
        );
        // Staged keys stay intact for retry or explicit rollback.
        assert!(has_staged_trust_reset(&store));
    }

    #[test]
    fn reconcile_discards_staging_without_clobbering_active_keys_on_conflict() {
        let store = MemorySecretStore::default();
        let (user_id, old_root, old_sig) = seed_active_device(&store);

        let _bundle = stage_recoverable_trust_reset(&store, &user_id, 2).unwrap();
        // Another device bumped epoch to 4 with a different key.
        let outcome = reconcile_staged_trust_reset(&store, 4, Some("other_key_id")).unwrap();
        assert_eq!(
            outcome,
            StagedResetReconciliation::ConflictDiscarded { server_epoch: 4 }
        );
        assert!(!has_staged_trust_reset(&store));

        // Active keys were NOT clobbered.
        let active: SyncIdentity =
            serde_json::from_str(&store.get_secret(SYNC_IDENTITY_KEY).unwrap().unwrap()).unwrap();
        assert_eq!(active.root_key.as_deref(), Some(old_root.as_str()));
        assert_eq!(
            load_device_signing_key(&store).unwrap().unwrap().key_id(),
            old_sig.key_id()
        );
    }

    #[test]
    fn debug_output_redacts_staged_secrets() {
        let store = MemorySecretStore::default();
        let (user_id, _, _) = seed_active_device(&store);
        let bundle = stage_recoverable_trust_reset(&store, &user_id, 2).unwrap();
        let debug_str = format!("{bundle:?}");
        assert!(debug_str.contains("[REDACTED]"));
        assert!(!debug_str.contains(bundle.old_broker_unlock_key_b64.as_str()));
        assert!(!debug_str.contains(bundle.new_broker_unlock_key_b64.as_str()));
        assert!(!debug_str.contains(bundle.staged.pending_root_key.as_str()));
    }
}
