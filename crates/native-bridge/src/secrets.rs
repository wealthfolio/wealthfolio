//! The native apps' secret store is the desktop app's keychain store
//! (`wealthfolio-keyring-store`) under the app's bundle identifier, so both
//! apps read and write the same keychain entries under the same names.

use std::sync::Arc;

use wealthfolio_core::secrets::SecretStore;

pub(crate) fn platform_secret_store(app_identifier: &str) -> Arc<dyn SecretStore> {
    wealthfolio_keyring_store::shared_secret_store(app_identifier)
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
