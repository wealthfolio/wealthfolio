use anyhow::Result;
use async_trait::async_trait;

/// Repository trait for spending settings — backed by the existing `app_settings`
/// k/v table and the accounts. Storage layer (storage-sqlite) provides the impl.
#[async_trait]
pub trait SpendingSettingsRepositoryTrait: Send + Sync {
    /// Read a single setting value by key. Returns None if absent.
    async fn get_setting(&self, key: &str) -> Result<Option<String>>;

    /// The cash accounts and credit cards that count in Spending.
    async fn included_account_ids(&self) -> Result<Vec<String>>;

    /// Upsert setting values and, when given, include exactly these accounts,
    /// in one storage transaction. Only accounts whose choice changes are written.
    async fn save(
        &self,
        values: Vec<(String, String)>,
        included_account_ids: Option<Vec<String>>,
    ) -> Result<()>;
}
