use std::sync::Arc;

use anyhow::Result;
use tokio::sync::Mutex;

use super::model::{SpendingSettings, SpendingSettingsUpdate};
use super::traits::SpendingSettingsRepositoryTrait;
use super::{
    SETTING_KEY_ENABLED, SETTING_KEY_EXCLUDED_CATEGORY_IDS,
    SETTING_KEY_EXCLUDED_INCOME_CATEGORY_IDS,
};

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

        let account_ids = self.repo.included_account_ids().await?;

        Ok(SpendingSettings {
            enabled,
            account_ids,
            excluded_category_ids: self.exclusions(SETTING_KEY_EXCLUDED_CATEGORY_IDS).await?,
            excluded_income_category_ids: self
                .exclusions(SETTING_KEY_EXCLUDED_INCOME_CATEGORY_IDS)
                .await?,
        })
    }

    async fn exclusions(&self, key: &str) -> Result<Vec<String>> {
        Ok(self
            .repo
            .get_setting(key)
            .await?
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default())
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
        for (key, ids) in [
            (
                SETTING_KEY_EXCLUDED_CATEGORY_IDS,
                patch.excluded_category_ids,
            ),
            (
                SETTING_KEY_EXCLUDED_INCOME_CATEGORY_IDS,
                patch.excluded_income_category_ids,
            ),
        ] {
            let Some(mut ids) = ids else { continue };
            // Stable payloads keep device-sync diffs deterministic.
            ids.sort();
            ids.dedup();
            let json = serde_json::to_string(&ids)?;
            values.push((key.to_string(), json));
        }
        if !values.is_empty() || patch.account_ids.is_some() {
            self.repo.save(values, patch.account_ids).await?;
        }
        let after = self.read_settings().await?;
        Ok((before, after))
    }
}
