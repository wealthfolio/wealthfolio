//! Keychain-backed `SecretStore` for the native Apple apps.
//!
//! Reuses the credential-store crates the Tauri app already ships on Apple
//! platforms (`keyring-core` + `apple-native-keyring-store`): the login
//! keychain on macOS, the data-protection keychain on iOS. Service names use
//! the core's `format_service_id` (`wealthfolio_` prefix), so every existing
//! secret key constant (`DATABASE_KEY_SECRET`, provider API keys, …) keeps its
//! persisted name. Secret values are never logged; failures log only a kind.

use std::sync::Arc;

use wealthfolio_core::secrets::SecretStore;

#[cfg(any(target_os = "ios", target_os = "macos"))]
pub(crate) use apple::KeychainSecretStore;

/// The secret store for this platform, or an error where none is implemented.
pub(crate) fn platform_secret_store() -> Result<Arc<dyn SecretStore>, String> {
    #[cfg(any(target_os = "ios", target_os = "macos"))]
    {
        Ok(Arc::new(KeychainSecretStore))
    }
    #[cfg(not(any(target_os = "ios", target_os = "macos")))]
    {
        Err("The native bridge has a secret store only on Apple platforms".to_string())
    }
}

#[cfg(any(target_os = "ios", target_os = "macos"))]
mod apple {
    use std::sync::{Arc, OnceLock};

    use keyring_core::api::CredentialStore;
    use keyring_core::Entry;
    use wealthfolio_core::errors::Error;
    use wealthfolio_core::secrets::{format_service_id, SecretStore, SERVICE_PREFIX};
    use wealthfolio_core::Result;

    /// Same account name the desktop store uses for every entry.
    const USERNAME: &str = "default";

    #[derive(Debug, Default)]
    pub(crate) struct KeychainSecretStore;

    fn native_store() -> Result<&'static Arc<CredentialStore>> {
        static STORE: OnceLock<Arc<CredentialStore>> = OnceLock::new();
        if let Some(store) = STORE.get() {
            return Ok(store);
        }
        #[cfg(target_os = "macos")]
        let store = apple_native_keyring_store::keychain::Store::new();
        #[cfg(target_os = "ios")]
        let store = apple_native_keyring_store::protected::Store::new();
        let store: Arc<CredentialStore> = store.map_err(|err| native_error("initialize", err))?;
        Ok(STORE.get_or_init(|| store))
    }

    fn entry_for(service: &str) -> Result<Entry> {
        native_store()?
            .build(&format_service_id(service), USERNAME, None)
            .map_err(|err| native_error("build", err))
    }

    fn native_error(operation: &'static str, error: keyring_core::Error) -> Error {
        let kind = match &error {
            keyring_core::Error::TooLong(..) => "too_long",
            keyring_core::Error::NoStorageAccess(_) => "no_storage_access",
            keyring_core::Error::PlatformFailure(_) => "platform_failure",
            keyring_core::Error::NoEntry => "no_entry",
            _ => "other",
        };
        log::error!("Keychain {operation} failed: kind={kind}");
        match error {
            keyring_core::Error::TooLong(..) => Error::SecretTooLarge,
            keyring_core::Error::NoStorageAccess(_) => Error::SecretStoreUnavailable,
            _ => Error::Secret(format!("Keychain {operation} failed")),
        }
    }

    impl SecretStore for KeychainSecretStore {
        fn list_secrets(&self) -> Result<Vec<String>> {
            let entries = native_store()?
                .search(&std::collections::HashMap::new())
                .map_err(|err| native_error("list", err))?;
            Ok(entries
                .into_iter()
                .filter_map(|entry| entry.get_specifiers())
                .filter(|(_, user)| user == USERNAME)
                .filter_map(|(service, _)| service.strip_prefix(SERVICE_PREFIX).map(str::to_owned))
                .collect())
        }

        fn set_secret(&self, service: &str, secret: &str) -> Result<()> {
            entry_for(service)?
                .set_password(secret)
                .map_err(|err| native_error("set", err))
        }

        fn get_secret(&self, service: &str) -> Result<Option<String>> {
            match entry_for(service)?.get_password() {
                Ok(value) => Ok(Some(value)),
                Err(keyring_core::Error::NoEntry) => Ok(None),
                Err(err) => Err(native_error("get", err)),
            }
        }

        fn delete_secret(&self, service: &str) -> Result<()> {
            match entry_for(service)?.delete_credential() {
                Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
                Err(err) => Err(native_error("delete", err)),
            }
        }
    }
}

/// Opens databases another install encrypted, using the key the desktop app
/// stores under `DATABASE_KEY_SECRET`. The native app does not encrypt new
/// databases yet (iOS data protection covers files at rest), so `create`
/// refuses instead of minting a key.
pub(crate) struct ExistingKeyProvider {
    pub(crate) store: Arc<dyn SecretStore>,
}

impl wealthfolio_storage_sqlite::db::KeyProvider for ExistingKeyProvider {
    fn existing(
        &self,
    ) -> wealthfolio_core::Result<Option<wealthfolio_storage_sqlite::db::DbEncryptionKey>> {
        match self
            .store
            .get_secret(wealthfolio_core::profiles::DATABASE_KEY_SECRET)?
        {
            Some(value) if !value.trim().is_empty() => {
                wealthfolio_storage_sqlite::db::DbEncryptionKey::from_hex(&value).map(Some)
            }
            _ => Ok(None),
        }
    }

    fn create(&self) -> wealthfolio_core::Result<wealthfolio_storage_sqlite::db::DbEncryptionKey> {
        Err(wealthfolio_core::Error::Unexpected(
            "Database encryption is not available in the native app yet".to_string(),
        ))
    }
}

#[cfg(test)]
pub(crate) mod memory {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use wealthfolio_core::secrets::SecretStore;

    /// Test-only store; never used by a shipped build.
    #[derive(Default)]
    pub(crate) struct MemorySecretStore(Mutex<HashMap<String, String>>);

    impl SecretStore for MemorySecretStore {
        fn set_secret(&self, service: &str, secret: &str) -> wealthfolio_core::Result<()> {
            self.0
                .lock()
                .expect("test store lock")
                .insert(service.to_lowercase(), secret.to_owned());
            Ok(())
        }
        fn get_secret(&self, service: &str) -> wealthfolio_core::Result<Option<String>> {
            Ok(self
                .0
                .lock()
                .expect("test store lock")
                .get(&service.to_lowercase())
                .cloned())
        }
        fn delete_secret(&self, service: &str) -> wealthfolio_core::Result<()> {
            self.0
                .lock()
                .expect("test store lock")
                .remove(&service.to_lowercase());
            Ok(())
        }
    }
}
