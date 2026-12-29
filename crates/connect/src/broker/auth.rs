//! Broker unlock key derivation, signing context, and active-profile binding guards.
//!
//! All `broker_unlock_key` derivation stays strictly inside Rust using the verified
//! Connect internal Wealthfolio user UUID (never Supabase `sub`, email, or `team_id`).
//! Derived keys are held in `Zeroizing<[u8; 32]>`, redacted from `Debug`, and never
//! cross Tauri IPC or Axum HTTP boundaries.

use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use std::fmt;
use wealthfolio_core::profiles::ProfileRegistry;
use wealthfolio_core::secrets::{SecretStore, SYNC_IDENTITY_KEY};
use wealthfolio_device_sync::crypto::derive_broker_unlock_key;
use wealthfolio_device_sync::signing::{load_device_signing_key, DeviceSigningKeyPair};
use wealthfolio_device_sync::SyncIdentity;
use zeroize::Zeroizing;

/// Errors deriving local device-authorized broker credentials.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BrokerAuthError {
    #[error("DEVICE_NOT_TRUSTED: {0}")]
    DeviceNotTrusted(String),
    #[error("DEVICE_SIGNATURE_REQUIRED: {0}")]
    SigningKeyMissing(String),
    #[error("VAULT_UNLOCK_KEY_INVALID: {0}")]
    InvalidUnlockInput(String),
    #[error("SECRET_STORE_UNAVAILABLE: {0}")]
    SecretStore(String),
}

/// Ephemeral in-memory credentials required to sign and unlock a brokerage Vault v2 request.
/// Zeroizes secret key bytes on drop and redacts all sensitive fields in `Debug`.
#[derive(Clone)]
pub struct BrokerUnlockContext {
    internal_user_id: String,
    device_id: String,
    signing_key: DeviceSigningKeyPair,
    unlock_key: Zeroizing<[u8; 32]>,
    local_key_version: Option<i32>,
    profile_id: Option<uuid::Uuid>,
}

impl fmt::Debug for BrokerUnlockContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BrokerUnlockContext")
            .field("internal_user_id", &self.internal_user_id)
            .field("device_id", &self.device_id)
            .field("signing_key", &self.signing_key)
            .field("unlock_key", &"[REDACTED]")
            .field("local_key_version", &self.local_key_version)
            .field("profile_id", &self.profile_id)
            .finish()
    }
}

impl BrokerUnlockContext {
    /// Derive a `BrokerUnlockContext` directly from `SecretStore` using the verified
    /// Connect internal Wealthfolio user UUID.
    pub fn derive_from_secret_store(
        store: &dyn SecretStore,
        internal_user_id: &str,
        profile_id: Option<uuid::Uuid>,
    ) -> Result<Self, BrokerAuthError> {
        let parsed_user = uuid::Uuid::parse_str(internal_user_id.trim()).map_err(|_| {
            BrokerAuthError::InvalidUnlockInput(
                "Verified internal Connect user ID must be a UUID".to_string(),
            )
        })?;
        let canonical_user_id = parsed_user.hyphenated().to_string();

        let identity_json = store
            .get_secret(SYNC_IDENTITY_KEY)
            .map_err(|e| BrokerAuthError::SecretStore(e.public_error().error_code))?
            .map(Zeroizing::new)
            .ok_or_else(|| {
                BrokerAuthError::DeviceNotTrusted("Device has no stored sync identity".to_string())
            })?;

        let identity: SyncIdentity = serde_json::from_str(&identity_json).map_err(|_| {
            BrokerAuthError::DeviceNotTrusted("Stored sync identity is invalid".to_string())
        })?;

        let device_id = identity
            .device_id
            .filter(|id| !id.trim().is_empty())
            .ok_or_else(|| {
                BrokerAuthError::DeviceNotTrusted("Device is not enrolled".to_string())
            })?;

        let root_key = identity
            .root_key
            .filter(|key| !key.trim().is_empty())
            .map(Zeroizing::new)
            .ok_or_else(|| {
                BrokerAuthError::DeviceNotTrusted(
                    "Device does not hold the personal root key".to_string(),
                )
            })?;

        let signing_key = load_device_signing_key(store)
            .map_err(BrokerAuthError::SecretStore)?
            .ok_or_else(|| {
                BrokerAuthError::SigningKeyMissing(
                    "Device does not have a bound Ed25519 signing key".to_string(),
                )
            })?;

        let unlock_key = derive_broker_unlock_key(&root_key, &canonical_user_id)
            .map_err(BrokerAuthError::InvalidUnlockInput)?;

        Ok(Self {
            internal_user_id: canonical_user_id,
            device_id,
            signing_key,
            unlock_key,
            local_key_version: identity.key_version,
            profile_id,
        })
    }

    /// Construct directly for tests or staged operations with an explicit signing key.
    pub fn from_parts(
        internal_user_id: String,
        device_id: String,
        signing_key: DeviceSigningKeyPair,
        unlock_key: Zeroizing<[u8; 32]>,
        local_key_version: Option<i32>,
        profile_id: Option<uuid::Uuid>,
    ) -> Self {
        Self {
            internal_user_id,
            device_id,
            signing_key,
            unlock_key,
            local_key_version,
            profile_id,
        }
    }

    pub fn internal_user_id(&self) -> &str {
        &self.internal_user_id
    }

    pub fn device_id(&self) -> &str {
        &self.device_id
    }

    pub fn signing_key(&self) -> &DeviceSigningKeyPair {
        &self.signing_key
    }

    pub fn local_key_version(&self) -> Option<i32> {
        self.local_key_version
    }

    pub fn profile_id(&self) -> Option<uuid::Uuid> {
        self.profile_id
    }

    /// Standard base64 encoding of the 32-byte unlock key, wrapped in `Zeroizing`.
    pub fn unlock_key_b64(&self) -> Zeroizing<String> {
        Zeroizing::new(BASE64.encode(self.unlock_key.as_slice()))
    }
}

/// Snapshot of the active profile and its verified Connect user ID captured before an
/// async brokerage operation. Used to reject cross-profile application if the user
/// switches profiles, signs out, or rebinds Connect mid-flight.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileBindingSnapshot {
    pub profile_id: uuid::Uuid,
    pub internal_user_id: String,
}

impl ProfileBindingSnapshot {
    pub fn capture(registry: &ProfileRegistry, profile_id: uuid::Uuid) -> Result<Self, String> {
        let profile = registry
            .profile(profile_id)
            .map_err(|e| format!("PROFILE_STALE: {e}"))?;
        let binding = profile.connect.ok_or_else(|| {
            "CONNECT_IDENTITY_MISMATCH: Profile has no verified Connect user binding".to_string()
        })?;
        let parsed = uuid::Uuid::parse_str(binding.user_id.trim()).map_err(|_| {
            "CONNECT_IDENTITY_MISMATCH: Verified Connect user ID is not a UUID".to_string()
        })?;
        Ok(Self {
            profile_id,
            internal_user_id: parsed.hyphenated().to_string(),
        })
    }

    /// Verify that the profile still exists and remains bound to the exact same
    /// verified Connect internal user UUID.
    pub fn assert_unchanged(&self, registry: &ProfileRegistry) -> Result<(), String> {
        let current = Self::capture(registry, self.profile_id)?;
        if current.internal_user_id != self.internal_user_id {
            return Err(
                "PROFILE_STALE: Active profile or Connect user changed during brokerage request"
                    .to_string(),
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;
    use wealthfolio_core::secrets::DEVICE_SIGNING_KEY;
    use wealthfolio_device_sync::crypto::generate_root_key;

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

    fn seed_store(store: &MemorySecretStore) {
        let identity = SyncIdentity {
            version: 2,
            device_nonce: Some("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".to_string()),
            device_id: Some("bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb".to_string()),
            root_key: Some(generate_root_key()),
            key_version: Some(3),
            device_secret_key: None,
            device_public_key: None,
        };
        store
            .set_secret(
                SYNC_IDENTITY_KEY,
                &serde_json::to_string(&identity).unwrap(),
            )
            .unwrap();
        let kp = DeviceSigningKeyPair::generate();
        store
            .set_secret(DEVICE_SIGNING_KEY, &kp.seed_b64())
            .unwrap();
    }

    #[test]
    fn derives_context_and_redacts_secrets_in_debug() {
        let store = MemorySecretStore::default();
        seed_store(&store);
        let ctx = BrokerUnlockContext::derive_from_secret_store(
            &store,
            "11111111-1111-4111-8111-111111111111",
            None,
        )
        .unwrap();

        assert_eq!(ctx.device_id(), "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb");
        assert_eq!(ctx.local_key_version(), Some(3));
        let b64 = ctx.unlock_key_b64();
        assert_eq!(BASE64.decode(b64.as_str()).unwrap().len(), 32);

        let debug = format!("{ctx:?}");
        assert!(debug.contains("[REDACTED]"));
        assert!(!debug.contains(b64.as_str()));
        assert!(!debug.contains(ctx.signing_key().seed_b64().as_str()));
    }

    #[test]
    fn rejects_non_uuid_user_ids_such_as_email() {
        let store = MemorySecretStore::default();
        seed_store(&store);
        let err = BrokerUnlockContext::derive_from_secret_store(&store, "user@example.com", None)
            .unwrap_err();
        assert!(matches!(err, BrokerAuthError::InvalidUnlockInput(_)));
    }

    #[test]
    fn rejects_missing_signing_key_or_root_key() {
        let store = MemorySecretStore::default();
        seed_store(&store);
        store.delete_secret(DEVICE_SIGNING_KEY).unwrap();
        let err = BrokerUnlockContext::derive_from_secret_store(
            &store,
            "11111111-1111-4111-8111-111111111111",
            None,
        )
        .unwrap_err();
        assert!(matches!(err, BrokerAuthError::SigningKeyMissing(_)));
    }

    #[test]
    fn profile_binding_snapshot_succeeds_after_legacy_profile_binds_and_detects_rebind() {
        let dir =
            std::env::temp_dir().join(format!("wf-profile-snapshot-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let legacy_db = dir.join("legacy.db");
        std::fs::write(&legacy_db, b"").unwrap();
        let registry = ProfileRegistry::open(
            dir.clone(),
            legacy_db,
            std::sync::Arc::new(MemorySecretStore::default()),
        )
        .unwrap();
        let profile_id = registry.list().unwrap()[0].id;

        // Adopted legacy profile starts without a ConnectBinding until first authentication.
        assert!(ProfileBindingSnapshot::capture(&registry, profile_id).is_err());

        // After ensure_profile_access_token lazily binds the verified Connect user:
        let user_1 = "11111111-1111-4111-8111-111111111111";
        registry
            .bind_connect(
                profile_id,
                wealthfolio_core::profiles::ConnectBinding {
                    issuer: "https://auth.wealthfolio.app".to_string(),
                    user_id: user_1.to_string(),
                    team_id: None,
                },
            )
            .unwrap();

        let snapshot = ProfileBindingSnapshot::capture(&registry, profile_id).unwrap();
        assert_eq!(snapshot.internal_user_id, user_1);
        snapshot.assert_unchanged(&registry).unwrap();

        // Mid-flight account rebind must invalidate the captured snapshot.
        registry
            .replace_connect(
                profile_id,
                wealthfolio_core::profiles::ConnectBinding {
                    issuer: "https://auth.wealthfolio.app".to_string(),
                    user_id: "22222222-2222-4222-8222-222222222222".to_string(),
                    team_id: None,
                },
            )
            .unwrap();
        let err = snapshot.assert_unchanged(&registry).unwrap_err();
        assert!(err.contains("PROFILE_STALE"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
