//! Account domain models.

use chrono::NaiveDateTime;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{errors::ValidationError, Error, Result};

use super::accounts_constants::{
    account_types, is_spending_account_type, AccountPurpose, ACCOUNT_NUMBER_MAX_CHARS,
    BROKER_REBOUND_ACCOUNT_ID_META_KEY, INSTITUTION_ACCOUNT_ID_META_KEY, OWNERSHIP_KIND_META_KEY,
};

/// Tracking mode for an account - determines how holdings are tracked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TrackingMode {
    /// Holdings are calculated from transaction history
    Transactions,
    /// Holdings are manually entered or imported directly
    Holdings,
    /// Tracking mode has not been set yet
    #[default]
    NotSet,
}

/// Ownership classification for an account, derived from `accounts.meta`.
///
/// Separates personal/joint accounts from legacy v1 partner accounts imported
/// into personal SQLite (`meta.owner.is_own_account = false`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AccountOwnershipKind {
    #[default]
    Personal,
    Joint,
    LegacyPartner,
}

impl AccountOwnershipKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Personal => "PERSONAL",
            Self::Joint => "JOINT",
            Self::LegacyPartner => "LEGACY_PARTNER",
        }
    }

    pub fn from_code(value: &str) -> Result<Self> {
        match value.trim().to_ascii_uppercase().as_str() {
            "PERSONAL" => Ok(Self::Personal),
            "JOINT" => Ok(Self::Joint),
            "LEGACY_PARTNER" => Ok(Self::LegacyPartner),
            other => Err(Error::Validation(ValidationError::InvalidInput(format!(
                "Unknown account ownership kind '{}'",
                other
            )))),
        }
    }
}

impl std::fmt::Display for AccountOwnershipKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// External broker feed binding attached to a permanent Wealthfolio account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrokerAccountBinding {
    pub provider: String,
    pub provider_account_id: String,
    #[serde(default)]
    pub institution_account_id: Option<String>,
    #[serde(default)]
    pub brokerage_authorization: Option<String>,
    #[serde(default)]
    pub platform_id: Option<String>,
    #[serde(default)]
    pub account_number: Option<String>,
    #[serde(default)]
    pub reactivate_if_archived: bool,
    #[serde(default)]
    pub replace_existing_binding: bool,
}

impl BrokerAccountBinding {
    pub fn validate(&self) -> Result<()> {
        if self.provider.trim().is_empty() {
            return Err(Error::Validation(ValidationError::InvalidInput(
                "Broker provider cannot be empty".to_string(),
            )));
        }
        if self.provider_account_id.trim().is_empty() {
            return Err(Error::Validation(ValidationError::InvalidInput(
                "Provider account ID cannot be empty".to_string(),
            )));
        }
        Ok(())
    }
}

/// Reads the stable underlying institution account ID from `accounts.meta`.
pub fn institution_account_id_from_meta(raw_meta: Option<&str>) -> Option<String> {
    let parsed: Value = serde_json::from_str(raw_meta?.trim()).ok()?;
    parsed
        .get(INSTITUTION_ACCOUNT_ID_META_KEY)?
        .as_str()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

/// Reads account ownership classification from `accounts.meta`.
///
/// Uses explicit `ownership_kind` when present, otherwise infers `LegacyPartner`
/// from `meta.owner.is_own_account == false`, defaulting to `Personal`.
pub fn ownership_kind_from_meta(raw_meta: Option<&str>) -> AccountOwnershipKind {
    let Some(parsed) = raw_meta
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
    else {
        return AccountOwnershipKind::Personal;
    };

    if let Some(code) = parsed.get(OWNERSHIP_KIND_META_KEY).and_then(Value::as_str) {
        if let Ok(kind) = AccountOwnershipKind::from_code(code) {
            return kind;
        }
    }

    if parsed
        .get("owner")
        .and_then(|owner| owner.get("is_own_account"))
        .and_then(Value::as_bool)
        == Some(false)
    {
        return AccountOwnershipKind::LegacyPartner;
    }

    AccountOwnershipKind::Personal
}

/// Returns true when `raw_meta` carries an explicit rebind marker matching `provider_account_id`.
pub fn is_explicit_rebind_for_broker_id(raw_meta: Option<&str>, provider_account_id: &str) -> bool {
    let broker_id = provider_account_id.trim();
    if broker_id.is_empty() {
        return false;
    }
    let Some(parsed) = raw_meta
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
    else {
        return false;
    };
    parsed
        .get(BROKER_REBOUND_ACCOUNT_ID_META_KEY)
        .and_then(Value::as_str)
        .map(str::trim)
        == Some(broker_id)
}

/// Unconditionally preserves protected broker identity, ownership, and rebind metadata keys
/// from `existing_meta` during ordinary `AccountUpdate` writes.
///
/// Ordinary updates can neither clear/overwrite stored protected keys (even with explicit
/// `null` or forged values) nor inject protected keys that were absent in storage.
pub fn preserve_protected_account_meta(
    existing_meta: Option<&str>,
    incoming_meta: Option<String>,
) -> Option<String> {
    const PROTECTED_KEYS: [&str; 4] = [
        INSTITUTION_ACCOUNT_ID_META_KEY,
        OWNERSHIP_KIND_META_KEY,
        "owner",
        BROKER_REBOUND_ACCOUNT_ID_META_KEY,
    ];

    let Some(incoming_text) = incoming_meta else {
        return existing_meta.map(str::to_string);
    };
    let Ok(Value::Object(mut incoming_obj)) = serde_json::from_str::<Value>(&incoming_text) else {
        return Some(incoming_text);
    };
    let existing_obj = existing_meta
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
        .and_then(|value| match value {
            Value::Object(map) => Some(map),
            _ => None,
        });

    let mut changed = false;
    for key in PROTECTED_KEYS {
        let stored_value = existing_obj.as_ref().and_then(|obj| obj.get(key));
        match stored_value {
            Some(value) => {
                if incoming_obj.get(key) != Some(value) {
                    incoming_obj.insert(key.to_string(), value.clone());
                    changed = true;
                }
            }
            None => {
                if incoming_obj.remove(key).is_some() {
                    changed = true;
                }
            }
        }
    }

    if changed {
        Some(Value::Object(incoming_obj).to_string())
    } else {
        Some(incoming_text)
    }
}

/// Inventory cost-basis method configured for an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CostBasisMethod {
    #[default]
    Fifo,
    Lifo,
    Hifo,
    Wac,
}

impl CostBasisMethod {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fifo => "FIFO",
            Self::Lifo => "LIFO",
            Self::Hifo => "HIFO",
            Self::Wac => "WAC",
        }
    }

    pub fn from_code(value: &str) -> Result<Self> {
        match value.trim().to_ascii_uppercase().as_str() {
            "FIFO" => Ok(Self::Fifo),
            "LIFO" => Ok(Self::Lifo),
            "HIFO" => Ok(Self::Hifo),
            "WAC" => Ok(Self::Wac),
            other => Err(Error::Validation(ValidationError::InvalidInput(format!(
                "Unknown cost basis method '{}'",
                other
            )))),
        }
    }

    /// Whether the portfolio engine computes this method: the engine alone
    /// says which methods it computes (engine rules §7).
    pub fn ensure_supported_for_calculation(self, account_id: &str) -> Result<()> {
        if wealthfolio_portfolio_engine::model::CostBasisMethod::parse(self.as_str()).is_some() {
            return Ok(());
        }
        let computed: Vec<&str> = wealthfolio_portfolio_engine::model::CostBasisMethod::ALL
            .iter()
            .map(|method| method.as_str())
            .collect();
        Err(Error::Validation(ValidationError::InvalidInput(format!(
            "Cost basis method {} for account {} is not supported yet; supported: {}.",
            self.as_str(),
            account_id,
            computed.join(", ")
        ))))
    }
}

impl std::fmt::Display for CostBasisMethod {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Jurisdiction/accounting profile used to interpret a cost-basis method.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CostBasisProfile {
    #[default]
    Generic,
    CanadaAcb,
}

impl CostBasisProfile {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Generic => "GENERIC",
            Self::CanadaAcb => "CANADA_ACB",
        }
    }

    pub fn from_code(value: &str) -> Result<Self> {
        match value.trim().to_ascii_uppercase().as_str() {
            "GENERIC" => Ok(Self::Generic),
            "CANADA_ACB" => Ok(Self::CanadaAcb),
            other => Err(Error::Validation(ValidationError::InvalidInput(format!(
                "Unknown cost basis profile '{}'",
                other
            )))),
        }
    }
}

/// Scope over which lots are pooled before a method is applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PoolingScope {
    #[default]
    Account,
    Portfolio,
}

impl PoolingScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Account => "ACCOUNT",
            Self::Portfolio => "PORTFOLIO",
        }
    }

    pub fn from_code(value: &str) -> Result<Self> {
        match value.trim().to_ascii_uppercase().as_str() {
            "ACCOUNT" => Ok(Self::Account),
            "PORTFOLIO" => Ok(Self::Portfolio),
            other => Err(Error::Validation(ValidationError::InvalidInput(format!(
                "Unknown pooling scope '{}'",
                other
            )))),
        }
    }
}

/// Optional selection policy for methods that require choosing a specific lot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LotSelectionStrategy {
    SpecificId,
    HighestCost,
    LowestCost,
}

impl LotSelectionStrategy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SpecificId => "SPECIFIC_ID",
            Self::HighestCost => "HIGHEST_COST",
            Self::LowestCost => "LOWEST_COST",
        }
    }

    pub fn from_code(value: &str) -> Result<Self> {
        match value.trim().to_ascii_uppercase().as_str() {
            "SPECIFIC_ID" => Ok(Self::SpecificId),
            "HIGHEST_COST" => Ok(Self::HighestCost),
            "LOWEST_COST" => Ok(Self::LowestCost),
            other => Err(Error::Validation(ValidationError::InvalidInput(format!(
                "Unknown lot selection strategy '{}'",
                other
            )))),
        }
    }
}

/// Per-account accounting policy used by the holdings and lot generation engine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountAccountingSettings {
    pub account_id: String,
    pub cost_basis_method: CostBasisMethod,
    pub cost_basis_profile: CostBasisProfile,
    pub pooling_scope: PoolingScope,
    pub lot_selection_strategy: Option<LotSelectionStrategy>,
    pub settings_json: String,
    pub created_at: String,
    pub updated_at: String,
}

impl AccountAccountingSettings {
    pub fn default_for_account(account_id: impl Into<String>) -> Self {
        let now = chrono::Utc::now()
            .format("%Y-%m-%dT%H:%M:%S%.3fZ")
            .to_string();
        Self {
            account_id: account_id.into(),
            cost_basis_method: CostBasisMethod::Fifo,
            cost_basis_profile: CostBasisProfile::Generic,
            pooling_scope: PoolingScope::Account,
            lot_selection_strategy: None,
            settings_json: "{}".to_string(),
            created_at: now.clone(),
            updated_at: now,
        }
    }

    pub fn ensure_supported_for_calculation(&self) -> Result<()> {
        self.cost_basis_method
            .ensure_supported_for_calculation(&self.account_id)?;

        if self.cost_basis_profile != CostBasisProfile::Generic {
            return Err(Error::Validation(ValidationError::InvalidInput(format!(
                "Cost basis profile {} for account {} is not supported by the snapshot calculator yet; only GENERIC is supported.",
                self.cost_basis_profile.as_str(),
                self.account_id
            ))));
        }

        if self.pooling_scope != PoolingScope::Account {
            return Err(Error::Validation(ValidationError::InvalidInput(format!(
                "Pooling scope {} for account {} is not supported by the snapshot calculator yet; only ACCOUNT is supported.",
                self.pooling_scope.as_str(),
                self.account_id
            ))));
        }

        if let Some(strategy) = self.lot_selection_strategy {
            return Err(Error::Validation(ValidationError::InvalidInput(format!(
                "Lot selection strategy {} for account {} is not supported by the snapshot calculator yet.",
                strategy.as_str(),
                self.account_id
            ))));
        }

        Ok(())
    }

    /// `raw_meta` with these settings stored under its `accounting` entry when
    /// it has none. Meta that is not a JSON object is returned as it is.
    pub fn merge_into_meta(&self, raw_meta: Option<&str>) -> Result<Option<String>> {
        let accounting = serde_json::to_value(AccountAccountingSettingsMeta::from_settings(self))?;

        let Some(raw_meta) = raw_meta.map(str::trim).filter(|value| !value.is_empty()) else {
            let mut object = Map::new();
            object.insert(ACCOUNTING_META_KEY.to_string(), accounting);
            return Ok(Some(Value::Object(object).to_string()));
        };

        let Ok(mut meta) = serde_json::from_str::<Value>(raw_meta) else {
            return Ok(Some(raw_meta.to_string()));
        };
        let Some(object) = meta.as_object_mut() else {
            return Ok(Some(raw_meta.to_string()));
        };

        object
            .entry(ACCOUNTING_META_KEY.to_string())
            .or_insert(accounting);
        Ok(Some(meta.to_string()))
    }
}

/// The entry of an account's `meta` that holds its accounting settings.
const ACCOUNTING_META_KEY: &str = "accounting";

/// Accounting settings as stored under an account's `meta`.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct AccountAccountingSettingsMeta {
    #[serde(default, alias = "cost_basis_method")]
    cost_basis_method: Option<CostBasisMethod>,
    #[serde(default, alias = "cost_basis_profile")]
    cost_basis_profile: Option<CostBasisProfile>,
    #[serde(default, alias = "pooling_scope")]
    pooling_scope: Option<PoolingScope>,
    #[serde(default, alias = "lot_selection_strategy")]
    lot_selection_strategy: Option<LotSelectionStrategy>,
    #[serde(default, alias = "settings_json")]
    settings_json: Option<Value>,
    #[serde(default, alias = "created_at")]
    created_at: Option<String>,
    #[serde(default, alias = "updated_at")]
    updated_at: Option<String>,
}

impl AccountAccountingSettingsMeta {
    fn from_settings(settings: &AccountAccountingSettings) -> Self {
        let settings_json = serde_json::from_str(&settings.settings_json)
            .unwrap_or_else(|_| Value::String(settings.settings_json.clone()));

        Self {
            cost_basis_method: Some(settings.cost_basis_method),
            cost_basis_profile: Some(settings.cost_basis_profile),
            pooling_scope: Some(settings.pooling_scope),
            lot_selection_strategy: settings.lot_selection_strategy,
            settings_json: Some(settings_json),
            created_at: Some(settings.created_at.clone()),
            updated_at: Some(settings.updated_at.clone()),
        }
    }

    fn into_settings(self, account_id: String) -> Result<AccountAccountingSettings> {
        let mut settings = AccountAccountingSettings::default_for_account(account_id);

        if let Some(cost_basis_method) = self.cost_basis_method {
            settings.cost_basis_method = cost_basis_method;
        }
        if let Some(cost_basis_profile) = self.cost_basis_profile {
            settings.cost_basis_profile = cost_basis_profile;
        }
        if let Some(pooling_scope) = self.pooling_scope {
            settings.pooling_scope = pooling_scope;
        }
        settings.lot_selection_strategy = self.lot_selection_strategy;
        if let Some(settings_json) = self.settings_json {
            settings.settings_json = match settings_json {
                Value::String(value) => value,
                value => serde_json::to_string(&value)?,
            };
        }
        if let Some(created_at) = self.created_at {
            settings.created_at = created_at;
        }
        if let Some(updated_at) = self.updated_at {
            settings.updated_at = updated_at;
        }

        Ok(settings)
    }
}

/// The entry of an account's `meta` that holds which dashboard tabs count it.
/// A tab without a stored value counts the account.
const INCLUDE_IN_META_KEY: &str = "includeIn";
const INCLUDE_IN_INVESTMENTS_KEY: &str = "investments";
const INCLUDE_IN_NET_WORTH_KEY: &str = "netWorth";
const INCLUDE_IN_SPENDING_KEY: &str = "spending";

/// `raw_meta` with the account's Spending choice stored; its other entries stay.
/// Meta that is not a JSON object is replaced.
pub fn meta_with_spending_choice(raw_meta: Option<&str>, included: bool) -> String {
    let mut meta = raw_meta
        .and_then(|raw| serde_json::from_str::<Map<String, Value>>(raw).ok())
        .unwrap_or_default();
    let include_in = meta
        .entry(INCLUDE_IN_META_KEY)
        .or_insert_with(|| Value::Object(Map::new()));
    if !include_in.is_object() {
        *include_in = Value::Object(Map::new());
    }
    include_in[INCLUDE_IN_SPENDING_KEY] = Value::Bool(included);
    Value::Object(meta).to_string()
}

/// Domain model representing an account in the system.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub id: String,
    pub name: String,
    pub account_type: String,
    pub group: Option<String>,
    pub currency: String,
    pub is_default: bool,
    pub is_active: bool,
    pub created_at: NaiveDateTime,
    pub updated_at: NaiveDateTime,
    pub platform_id: Option<String>,
    /// Account number from the broker
    pub account_number: Option<String>,
    /// Additional metadata as JSON string
    pub meta: Option<String>,
    /// Provider name (e.g., 'SNAPTRADE', 'PLAID', 'MANUAL')
    pub provider: Option<String>,
    /// Account ID in the provider's system
    pub provider_account_id: Option<String>,
    /// Whether the account is archived
    pub is_archived: bool,
    /// Tracking mode for the account
    pub tracking_mode: TrackingMode,
}

impl Account {
    /// Stable underlying institution account ID from `meta`, when supplied by the broker.
    pub fn institution_account_id(&self) -> Option<String> {
        institution_account_id_from_meta(self.meta.as_deref())
    }

    /// Account ownership classification derived from `meta`.
    pub fn ownership_kind(&self) -> AccountOwnershipKind {
        ownership_kind_from_meta(self.meta.as_deref())
    }

    /// The account's stored choice for one dashboard tab; included without one.
    fn is_included_in(&self, tab_key: &str) -> bool {
        self.meta
            .as_deref()
            .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
            .and_then(|meta| meta.get(INCLUDE_IN_META_KEY)?.get(tab_key)?.as_bool())
            .unwrap_or(true)
    }

    /// Whether the account counts in Spending: a cash account or a credit card
    /// that was not left out.
    pub fn is_included_in_spending(&self) -> bool {
        is_spending_account_type(&self.account_type) && self.is_included_in(INCLUDE_IN_SPENDING_KEY)
    }

    pub fn cash_allocation_category_id(&self) -> Option<String> {
        let meta = self.meta.as_deref()?.trim();
        if meta.is_empty() {
            return None;
        }
        let parsed: serde_json::Value = serde_json::from_str(meta).ok()?;
        parsed
            .get("allocation")?
            .get("cashCategoryId")?
            .as_str()
            .filter(|s| !s.is_empty())
            .map(String::from)
    }

    /// The account's accounting settings, read from its `meta` (engine rules
    /// R7.2). An account without any (no meta, or no `accounting` entry in it)
    /// takes the defaults. Settings this version cannot read (meta that is not
    /// JSON, an `accounting` entry that is not an object, a code it does not
    /// know) are an error for this account, never the defaults.
    pub fn accounting_settings(&self) -> Result<AccountAccountingSettings> {
        let Some(raw_meta) = self
            .meta
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
        else {
            return Ok(AccountAccountingSettings::default_for_account(
                self.id.clone(),
            ));
        };
        // Failures are logged, so the reason names what could not be read and
        // never echoes the stored value (serde's messages quote it).
        let unreadable = |reason: &str| {
            Error::Validation(ValidationError::InvalidInput(format!(
                "Accounting settings for account {} cannot be read: {reason}.",
                self.id
            )))
        };

        let meta = serde_json::from_str::<Value>(raw_meta)
            .map_err(|_| unreadable("its meta is not JSON"))?;
        let Some(accounting) = meta.get(ACCOUNTING_META_KEY) else {
            return Ok(AccountAccountingSettings::default_for_account(
                self.id.clone(),
            ));
        };
        if !accounting.is_object() {
            return Err(unreadable("its accounting entry is not an object"));
        }
        serde_json::from_value::<AccountAccountingSettingsMeta>(accounting.clone())
            .map_err(|_| {
                unreadable("its accounting entry holds a value this version does not know")
            })?
            .into_settings(self.id.clone())
    }
}

/// Whether the "All accounts" totals for `purpose` count `account`: each
/// dashboard tab follows its own choice. An account or portfolio the user picks
/// always counts, so its reads must not call this.
pub fn account_in_aggregate_scope(account: &Account, purpose: AccountPurpose) -> bool {
    match purpose {
        AccountPurpose::Performance | AccountPurpose::Holdings | AccountPurpose::Income => {
            account.is_included_in(INCLUDE_IN_INVESTMENTS_KEY)
        }
        AccountPurpose::NetWorth => account.is_included_in(INCLUDE_IN_NET_WORTH_KEY),
        AccountPurpose::Spending => account.is_included_in_spending(),
        AccountPurpose::GoalFunding | AccountPurpose::ContributionLimits => true,
    }
}

/// The account number a user entered for a manual account, as stored: trimmed,
/// and `None` when blank. Broker-synced accounts keep the number their broker
/// sends and never go through this.
pub fn normalize_account_number(value: &str) -> Result<Option<String>> {
    let value = value.trim();
    if value.chars().count() > ACCOUNT_NUMBER_MAX_CHARS {
        return Err(Error::Validation(ValidationError::InvalidInput(format!(
            "Account number must not be longer than {ACCOUNT_NUMBER_MAX_CHARS} characters"
        ))));
    }
    Ok((!value.is_empty()).then(|| value.to_string()))
}

/// Input model for creating a new account.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewAccount {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub name: String,
    pub account_type: String,
    pub group: Option<String>,
    pub currency: String,
    pub is_default: bool,
    pub is_active: bool,
    pub platform_id: Option<String>,
    pub account_number: Option<String>,
    pub meta: Option<String>,
    pub provider: Option<String>,
    pub provider_account_id: Option<String>,
    #[serde(default)]
    pub is_archived: bool,
    #[serde(default)]
    pub tracking_mode: TrackingMode,
}

impl NewAccount {
    /// Validates the new account data.
    pub fn validate(&self) -> Result<()> {
        if self.name.trim().is_empty() {
            return Err(Error::Validation(ValidationError::InvalidInput(
                "Account name cannot be empty".to_string(),
            )));
        }
        if self.currency.trim().is_empty() {
            return Err(Error::Validation(ValidationError::InvalidInput(
                "Currency cannot be empty".to_string(),
            )));
        }
        if self.account_type == account_types::CREDIT_CARD
            && self.tracking_mode == TrackingMode::Holdings
        {
            return Err(Error::Validation(ValidationError::InvalidInput(
                "Credit card accounts cannot use HOLDINGS tracking mode".to_string(),
            )));
        }
        Ok(())
    }
}

/// Input model for updating an existing account.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountUpdate {
    pub id: Option<String>,
    pub name: String,
    pub account_type: String,
    #[serde(
        default,
        deserialize_with = "deserialize_nullable_string",
        skip_serializing_if = "Option::is_none"
    )]
    pub group: Option<Option<String>>,
    pub is_default: bool,
    pub is_active: bool,
    /// The institution of a manual account: left out keeps the stored one,
    /// null clears it. A broker-synced account always keeps its broker's.
    #[serde(
        default,
        deserialize_with = "deserialize_nullable_string",
        skip_serializing_if = "Option::is_none"
    )]
    pub platform_id: Option<Option<String>>,
    pub account_number: Option<String>,
    pub meta: Option<String>,
    pub provider: Option<String>,
    pub provider_account_id: Option<String>,
    pub is_archived: Option<bool>,
    pub tracking_mode: Option<TrackingMode>,
    /// Removes broker sync's review mark from the stored metadata, keeping the
    /// rest of it as stored.
    #[serde(default)]
    pub clear_pending_review: bool,
}

pub fn deserialize_nullable_string<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<Option<String>>, D::Error> {
    Option::<String>::deserialize(deserializer).map(Some)
}

impl AccountUpdate {
    /// Validates the account update data.
    pub fn validate(&self) -> Result<()> {
        if self.id.is_none() {
            return Err(Error::Validation(ValidationError::InvalidInput(
                "Account ID is required for updates".to_string(),
            )));
        }
        if self.name.trim().is_empty() {
            return Err(Error::Validation(ValidationError::InvalidInput(
                "Account name cannot be empty".to_string(),
            )));
        }
        if self.account_type == account_types::CREDIT_CARD
            && self.tracking_mode == Some(TrackingMode::Holdings)
        {
            return Err(Error::Validation(ValidationError::InvalidInput(
                "Credit card accounts cannot use HOLDINGS tracking mode".to_string(),
            )));
        }
        Ok(())
    }
}
