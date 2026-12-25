//! Settings domain models.

use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const INSIGHTS_OVERVIEW_LAYOUT_KEY: &str = "insights_overview_layout";
/// The user's own order of accounts, as a JSON list of account ids. Synced between
/// paired devices; an id one of them does not know stays in the list. Accounts it
/// does not list come last.
pub const ACCOUNT_ORDER_KEY: &str = "account_order";
/// The user's own order of account groups, as a JSON list of group keys: `grp:<group
/// name>` for an account group, `inst:<institution id>` for an institution and
/// `type:<account type>` for Spending's account types. Synced like
/// [`ACCOUNT_ORDER_KEY`]; groups it does not list come last.
pub const ACCOUNT_GROUP_ORDER_KEY: &str = "account_group_order";
pub const CURRENCY_FORMATTING_REGIONS_KEY: &str = "currency_formatting_regions";
/// Selected theme (palette and shape). Device-local: sync shares only the keys it
/// lists. The frontend owns the theme list and shows the default theme for an ID
/// it does not know, so an ID saved by a newer version survives an older one.
pub const THEME_ID_KEY: &str = "theme_id";
/// New profiles start on Signature with the font it suggests. Profiles that
/// finished onboarding before Signature became the default kept Classic and Mono:
/// migration `2026-10-29-000002_signature_default_theme` stored them.
pub const DEFAULT_THEME_ID: &str = "signature";
pub const DEFAULT_FONT: &str = "font-sans";
/// Text size: a name the frontend maps to a root font size. Device-local like the
/// theme, and the frontend shows the default size for a name it does not know.
/// Unset until the user picks one, so the frontend can start from the device's
/// own font size.
pub const TEXT_SIZE_KEY: &str = "text_size";
/// Gain and loss colours: green up (the default), red up, or red up and blue down.
/// Synced with the Insights layout: it is about what a colour means, not one
/// screen's look. A stored value this version doesn't know reads as green up and
/// stays stored, so a value saved by a newer version survives an older one.
pub const GAIN_COLORS_KEY: &str = "gain_colors";
pub const GAIN_COLORS: [&str; 3] = ["green-up", "red-up", "red-up-blue-down"];
pub const DEFAULT_GAIN_COLORS: &str = "green-up";
/// The persisted name of the money-weighted return method.
pub const DEFAULT_RETURN_METRIC: &str = "irr";
/// The yearly risk-free rate Sharpe and Sortino measure returns against, in
/// percent as entered ("6.5" for 6.5% a year), for cash in the base currency.
/// Unset, or saved empty, they measure against 0%. Device-local, like the
/// return method.
pub const RISK_FREE_RATE_PERCENT_KEY: &str = "risk_free_rate_percent";
/// Device-local ID of the investment whose stored closes track the risk-free return.
pub const RISK_FREE_ASSET_ID_KEY: &str = "risk_free_asset_id";

/// The yearly rate a risk-free rate setting gives, as a fraction (0.065 for
/// "6.5"). A rate must be above -100%, which has no log return, and at most
/// 1000%, in hundredths of a percent at most, as the settings field takes it
/// and the Risk panel shows it. `None` for an empty or invalid setting.
pub fn risk_free_rate_from_percent(percent: &str) -> Option<Decimal> {
    // Exact: a value with more digits than a Decimal holds is refused, not
    // rounded into range.
    let percent = Decimal::from_str_exact(percent.trim()).ok()?.normalize();
    (percent > dec!(-100) && percent <= dec!(1000) && percent.scale() <= 2)
        .then(|| percent / dec!(100))
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    #[serde(default = "default_theme_id")]
    pub theme_id: String,
    #[serde(default = "default_gain_colors")]
    pub gain_colors: String,
    /// Appearance mode: light, dark or system.
    pub theme: String,
    pub font: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_size: Option<String>,
    pub language: String,
    pub formatting_region: String,
    /// Formatting regions for amounts in specific currencies, keyed by currency
    /// code. Other currencies follow `formatting_region`.
    #[serde(default)]
    pub currency_formatting_regions: BTreeMap<String, String>,
    pub base_currency: String,
    pub timezone: String,
    pub onboarding_completed: bool,
    pub auto_update_check_enabled: bool,
    pub menu_bar_visible: bool,
    pub sync_enabled: bool,
    /// Read-only restore state; clearing UI feedback must not authorize sync.
    #[serde(default)]
    pub restore_reconnect_required: bool,
    pub default_return_metric: String,
    /// See [`RISK_FREE_RATE_PERCENT_KEY`]; `None` without a rate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk_free_rate_percent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk_free_asset_id: Option<String>,
    /// Versioned dashboard preferences; the frontend validates the layout schema.
    #[serde(default)]
    pub insights_overview_layout: Option<serde_json::Map<String, serde_json::Value>>,
    /// See [`ACCOUNT_ORDER_KEY`]; empty until the user orders their accounts.
    #[serde(default)]
    pub account_order: Vec<String>,
    /// See [`ACCOUNT_GROUP_ORDER_KEY`]; empty until the user orders their groups.
    #[serde(default)]
    pub account_group_order: Vec<String>,
}

fn default_theme_id() -> String {
    DEFAULT_THEME_ID.to_string()
}

fn default_gain_colors() -> String {
    DEFAULT_GAIN_COLORS.to_string()
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme_id: default_theme_id(),
            gain_colors: default_gain_colors(),
            theme: "light".to_string(),
            font: DEFAULT_FONT.to_string(),
            text_size: None,
            language: "en".to_string(),
            formatting_region: "system".to_string(),
            currency_formatting_regions: BTreeMap::new(),
            base_currency: "".to_string(),
            timezone: "".to_string(),
            onboarding_completed: false,
            auto_update_check_enabled: true,
            menu_bar_visible: true,
            sync_enabled: true,
            restore_reconnect_required: false,
            default_return_metric: DEFAULT_RETURN_METRIC.to_string(),
            risk_free_rate_percent: None,
            risk_free_asset_id: None,
            insights_overview_layout: None,
            account_order: Vec::new(),
            account_group_order: Vec::new(),
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct SettingsUpdate {
    pub theme_id: Option<String>,
    pub gain_colors: Option<String>,
    pub theme: Option<String>,
    pub font: Option<String>,
    pub text_size: Option<String>,
    pub language: Option<String>,
    pub formatting_region: Option<String>,
    /// Replaces the whole map; an empty map removes every override.
    pub currency_formatting_regions: Option<BTreeMap<String, String>>,
    pub base_currency: Option<String>,
    pub timezone: Option<String>,
    pub onboarding_completed: Option<bool>,
    pub auto_update_check_enabled: Option<bool>,
    pub menu_bar_visible: Option<bool>,
    pub sync_enabled: Option<bool>,
    pub default_return_metric: Option<String>,
    /// A yearly rate in percent; an empty string removes the rate.
    pub risk_free_rate_percent: Option<String>,
    /// An existing investment in the base currency; empty clears the security.
    pub risk_free_asset_id: Option<String>,
    pub insights_overview_layout: Option<serde_json::Map<String, serde_json::Value>>,
    /// Replaces the whole order.
    pub account_order: Option<Vec<String>>,
    /// Replaces the whole order.
    pub account_group_order: Option<Vec<String>>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Sort {
    pub id: String,
    pub desc: bool,
}

/// Domain model for app setting key-value pair
#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AppSetting {
    pub setting_key: String,
    pub setting_value: String,
}
