use std::sync::Arc;

use anyhow::Result;
use tokio::sync::Mutex;

use super::model::{SpendingSettings, SpendingSettingsUpdate};
use super::traits::SpendingSettingsRepositoryTrait;
use super::{SETTING_KEY_ACCOUNT_IDS, SETTING_KEY_ENABLED, SETTING_KEY_EXCLUDED_CATEGORY_IDS};

pub struct SpendingSettingsService {
    repo: Arc<dyn SpendingSettingsRepositoryTrait>,
    op_lock: Arc<Mutex<()>>,
}

impl SpendingSettingsService {
    pub fn new(repo: Arc<dyn SpendingSettingsRepositoryTrait>) -> Self {
        Self {
            repo,
            op_lock: Arc::new(Mutex::new(())),
        }
    }

    pub async fn get(&self) -> Result<SpendingSettings> {
        let _guard = self.op_lock.lock().await;
        self.read_settings().await
    }

    async fn read_settings(&self) -> Result<SpendingSettings> {
        let enabled = self
            .repo
            .get_setting(SETTING_KEY_ENABLED)
            .await?
            .map(|s| s == "true")
            .unwrap_or(false);

        let account_ids = self
            .repo
            .get_setting(SETTING_KEY_ACCOUNT_IDS)
            .await?
            .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
            .unwrap_or_default();

        let excluded_category_ids = self
            .repo
            .get_setting(SETTING_KEY_EXCLUDED_CATEGORY_IDS)
            .await?
            .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
            .unwrap_or_default();

        Ok(SpendingSettings {
            enabled,
            account_ids,
            excluded_category_ids,
        })
    }

    pub async fn update(&self, patch: SpendingSettingsUpdate) -> Result<SpendingSettings> {
        let (_, after) = self.update_with_previous(patch).await?;
        Ok(after)
    }

    pub async fn update_with_previous(
        &self,
        patch: SpendingSettingsUpdate,
    ) -> Result<(SpendingSettings, SpendingSettings)> {
        let _guard = self.op_lock.lock().await;
        let before = self.read_settings().await?;
        let mut values = Vec::new();
        if let Some(enabled) = patch.enabled {
            values.push((
                SETTING_KEY_ENABLED.to_string(),
                (if enabled { "true" } else { "false" }).to_string(),
            ));
        }
        if let Some(ids) = patch.account_ids {
            let json = serde_json::to_string(&ids)?;
            values.push((SETTING_KEY_ACCOUNT_IDS.to_string(), json));
        }
        if let Some(mut ids) = patch.excluded_category_ids {
            // Stable payloads keep device-sync diffs deterministic.
            ids.sort();
            ids.dedup();
            let json = serde_json::to_string(&ids)?;
            values.push((SETTING_KEY_EXCLUDED_CATEGORY_IDS.to_string(), json));
        }
        if !values.is_empty() {
            self.repo.set_settings(values).await?;
        }
        let after = self.read_settings().await?;
        Ok((before, after))
    }

    /// Auto-include a new CASH account in the spending-tracked set when spending
    /// is enabled. No-op when disabled.
    pub async fn auto_include_account(&self, account_id: &str) -> Result<()> {
        let _guard = self.op_lock.lock().await;
        let mut current = self.read_settings().await?;
        if !current.enabled {
            return Ok(());
        }
        if !current.account_ids.iter().any(|id| id == account_id) {
            current.account_ids.push(account_id.to_string());
            let json = serde_json::to_string(&current.account_ids)?;
            self.repo
                .set_setting(SETTING_KEY_ACCOUNT_IDS, &json)
                .await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Mutex as StdMutex;

    use async_trait::async_trait;

    use super::*;

    #[derive(Default)]
    struct MemoryRepo {
        values: StdMutex<HashMap<String, String>>,
    }

    #[async_trait]
    impl SpendingSettingsRepositoryTrait for MemoryRepo {
        async fn get_setting(&self, key: &str) -> Result<Option<String>> {
            Ok(self.values.lock().expect("settings").get(key).cloned())
        }

        async fn set_setting(&self, key: &str, value: &str) -> Result<()> {
            self.values
                .lock()
                .expect("settings")
                .insert(key.to_string(), value.to_string());
            Ok(())
        }

        async fn set_settings(&self, values: Vec<(String, String)>) -> Result<()> {
            self.values.lock().expect("settings").extend(values);
            Ok(())
        }
    }

    fn service(enabled: bool, account_ids: &[&str]) -> SpendingSettingsService {
        let repo = MemoryRepo::default();
        repo.values.lock().expect("settings").extend([
            (SETTING_KEY_ENABLED.to_string(), enabled.to_string()),
            (
                SETTING_KEY_ACCOUNT_IDS.to_string(),
                serde_json::to_string(account_ids).expect("ids"),
            ),
        ]);
        SpendingSettingsService::new(Arc::new(repo))
    }

    #[tokio::test]
    async fn auto_include_adds_the_account_once_while_spending_is_on() {
        let settings = service(true, &["checking"]);

        settings
            .auto_include_account("card")
            .await
            .expect("include");
        settings
            .auto_include_account("card")
            .await
            .expect("include again");

        assert_eq!(
            settings.get().await.expect("settings").account_ids,
            ["checking", "card"]
        );
    }

    #[tokio::test]
    async fn auto_include_leaves_spending_alone_while_it_is_off() {
        let settings = service(false, &["checking"]);

        settings
            .auto_include_account("card")
            .await
            .expect("include");

        assert_eq!(
            settings.get().await.expect("settings").account_ids,
            ["checking"]
        );
    }
}
