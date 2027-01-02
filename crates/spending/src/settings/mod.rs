//! Spending-tracker settings: enable toggle + included accounts.
//! Stored in the existing `app_settings` k/v table:
//!   - `spending.enabled`                → "true" | "false"
//!   - `spending.excluded_category_ids`  → JSON array of category IDs excluded from spending aggregates
//!   - `spending.excluded_income_category_ids` → IDs from income_sources
//!
//! Whether an account is included is stored on the account itself.

pub mod model;
pub mod service;
pub mod traits;

pub use model::{SpendingSettings, SpendingSettingsUpdate};
pub use service::SpendingSettingsService;
pub use traits::SpendingSettingsRepositoryTrait;

pub const SETTING_KEY_ENABLED: &str = "spending.enabled";
pub const SETTING_KEY_EXCLUDED_CATEGORY_IDS: &str = "spending.excluded_category_ids";
pub const SETTING_KEY_EXCLUDED_INCOME_CATEGORY_IDS: &str = "spending.excluded_income_category_ids";
