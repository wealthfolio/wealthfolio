//! Models representing broker data from the cloud API.
//! These models mirror Wealthfolio Connect API response structures.

use super::relink::PendingBrokerRelink;
use serde::{Deserialize, Serialize};
pub(super) use wealthfolio_core::accounts::BROKERAGE_AUTHORIZATION_META_KEY;
use wealthfolio_core::accounts::{INSTITUTION_ACCOUNT_ID_META_KEY, PENDING_REVIEW_META_KEY};

/// Broker account balance total (amount + currency)
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct BrokerBalanceTotal {
    /// Balance amount
    pub amount: Option<f64>,
    /// Currency code (e.g., "USD", "CAD")
    pub currency: Option<String>,
}

/// Broker account balance information (new API format)
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct BrokerAccountBalance {
    /// Total balance with currency
    pub total: Option<BrokerBalanceTotal>,
}

/// Account owner information from the API
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AccountOwner {
    /// User ID (UUID)
    pub user_id: Option<String>,
    /// Full name of the account owner
    #[serde(alias = "user_full_name")]
    pub full_name: Option<String>,
    /// Email address
    pub email: Option<String>,
    /// Avatar URL
    pub avatar_url: Option<String>,
    /// Whether this is the current user's own account
    #[serde(default)]
    pub is_own_account: bool,
}

/// Sync status for a broker account
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrokerAccountSyncStatus {
    pub transactions: Option<BrokerSyncStatusDetail>,
    pub holdings: Option<BrokerSyncStatusDetail>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrokerSyncStatusDetail {
    pub initial_sync_completed: Option<bool>,
    pub last_successful_sync: Option<String>,
    pub first_transaction_date: Option<String>,
}

/// A broker account from the cloud API (new REST API format)
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct BrokerAccount {
    /// Unique identifier for the connected brokerage account (UUID) - NOW NULLABLE
    pub id: Option<String>,

    /// Stable underlying institution account identifier when provided by the broker
    #[serde(default)]
    pub institution_account_id: Option<String>,

    /// Display name for the account
    pub name: Option<String>,

    /// Account number from the broker (may be masked) - NOW NULLABLE
    #[serde(alias = "number")]
    pub account_number: Option<String>,

    /// Canonical account type normalized by the API from `raw_type`
    /// ("SECURITIES", "CASH", "CRYPTOCURRENCY" or "CREDIT_CARD")
    #[serde(rename = "type")]
    pub account_type: Option<String>,

    /// The account type as provided by the brokerage (e.g., "TFSA", "RRSP", "MARGIN")
    #[serde(default)]
    pub raw_type: Option<String>,

    /// Account currency
    pub currency: Option<String>,

    /// Account balance information
    pub balance: Option<BrokerAccountBalance>,

    /// Additional metadata from the API
    pub meta: Option<serde_json::Value>,

    /// Account owner information (for shared/team accounts)
    pub owner: Option<AccountOwner>,

    // ─────────────────────────────────────────────────────────────────────────
    // Legacy fields for backward compatibility with existing sync code
    // These may not be present in the new API response
    // ─────────────────────────────────────────────────────────────────────────
    /// Unique identifier for the connection (brokerage authorization UUID)
    #[serde(default)]
    pub brokerage_authorization: Option<String>,

    /// Name of the brokerage institution (legacy, may be in meta now)
    #[serde(default)]
    pub institution_name: Option<String>,

    /// When the account was created in the broker system
    #[serde(default)]
    pub created_date: Option<String>,

    /// Sync status information (not in new API)
    #[serde(default)]
    pub sync_status: Option<BrokerAccountSyncStatus>,

    /// Account status: "open", "closed", "archived", "unavailable"
    #[serde(default)]
    pub status: Option<String>,

    /// Whether this is a paper (simulated) trading account
    #[serde(default)]
    pub is_paper: bool,

    /// Whether sync is enabled for this account
    #[serde(default = "default_sync_enabled")]
    pub sync_enabled: bool,

    /// Whether this account is shared with the household
    #[serde(default)]
    pub shared_with_household: bool,
}

fn default_sync_enabled() -> bool {
    true
}

/// A brokerage/institution from the cloud API
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrokerBrokerage {
    /// Unique identifier for the brokerage (UUID)
    pub id: Option<String>,

    /// Short, unique identifier (slug) - e.g., "QUESTRADE", "INTERACTIVE_BROKERS"
    pub slug: Option<String>,

    /// Full name of the brokerage
    pub name: Option<String>,

    /// Display-friendly name
    pub display_name: Option<String>,

    /// URL to the brokerage's website
    pub url: Option<String>,

    /// Whether the brokerage is enabled
    #[serde(default)]
    pub enabled: bool,
}

/// A brokerage connection/authorization from the cloud API
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrokerConnection {
    /// Unique identifier for the authorization (UUID)
    pub id: String,

    /// The brokerage information
    pub brokerage: Option<BrokerConnectionBrokerage>,

    /// Connection type (e.g., "read", "trade")
    #[serde(rename = "type")]
    pub connection_type: Option<String>,

    /// Connection status (e.g., "connected", "disconnected")
    pub status: Option<String>,

    /// Whether the connection is disabled
    #[serde(default)]
    pub disabled: bool,

    /// When the connection was disabled
    pub disabled_date: Option<String>,

    /// When the connection was last updated
    pub updated_at: Option<String>,

    /// Connection name (user-assigned)
    pub name: Option<String>,

    /// What the cloud knows this brokerage cannot provide, as short phrases to show the user
    #[serde(default)]
    pub known_limitations: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrokerConnectionBrokerage {
    pub id: Option<String>,
    pub slug: Option<String>,
    pub name: Option<String>,
    pub display_name: Option<String>,
    pub aws_s3_logo_url: Option<String>,
    pub aws_s3_square_logo_url: Option<String>,
}

/// Response from syncing accounts
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncAccountsResponse {
    pub synced: usize,
    pub created: usize,
    pub updated: usize,
    pub skipped: usize,
    /// List of (account_id, currency) for newly created accounts
    /// Used to trigger FX rate registration
    #[serde(default)]
    pub created_accounts: Vec<(String, String)>,
    /// Detailed info about newly created accounts (for tracking mode configuration)
    #[serde(default)]
    pub new_accounts_info: Vec<NewAccountInfo>,
    /// Newly discovered broker accounts held out of `accounts` because one or more
    /// existing local accounts may match them and require user relink confirmation.
    #[serde(default)]
    pub pending_relinks: Vec<PendingBrokerRelink>,
}

/// Response from syncing connections/platforms
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncConnectionsResponse {
    pub synced: usize,
    pub platforms_created: usize,
    pub platforms_updated: usize,
}

/// Pagination details from the broker API.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PaginationDetails {
    #[serde(default)]
    pub offset: Option<i64>,
    #[serde(default)]
    pub limit: Option<i64>,
    #[serde(default)]
    pub total: Option<i64>,
    /// Whether there are more results available (new API)
    #[serde(default)]
    pub has_more: Option<bool>,
}

/// A paginated list of universal activity objects.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PaginatedUniversalActivity {
    #[serde(default)]
    #[serde(
        alias = "activities",
        alias = "universalActivities",
        alias = "universal_activities"
    )]
    pub data: Vec<AccountUniversalActivity>,
    #[serde(default)]
    #[serde(alias = "paginationDetails", alias = "page")]
    pub pagination: Option<PaginationDetails>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AccountUniversalActivityCurrency {
    pub id: Option<String>,
    pub code: Option<String>,
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AccountUniversalActivityExchange {
    pub id: Option<String>,
    pub code: Option<String>,
    /// MIC (Market Identifier Code) - prefer this over code for exchange_mic field
    pub mic_code: Option<String>,
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AccountUniversalActivitySymbol {
    pub id: Option<String>,
    pub symbol: Option<String>,
    pub raw_symbol: Option<String>,
    pub description: Option<String>,
    #[serde(rename = "type")]
    pub symbol_type: Option<AccountUniversalActivitySymbolType>,
    /// Exchange information for the symbol
    pub exchange: Option<AccountUniversalActivityExchange>,
    /// Symbol's native currency
    pub currency: Option<AccountUniversalActivityCurrency>,
    /// FIGI identifier
    pub figi_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AccountUniversalActivitySymbolType {
    pub id: Option<String>,
    pub code: Option<String>,
    pub description: Option<String>,
    #[serde(default)]
    pub is_supported: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AccountUniversalActivityUnderlyingSymbol {
    pub id: Option<String>,
    pub symbol: Option<String>,
    pub raw_symbol: Option<String>,
    pub description: Option<String>,
    pub currency: Option<AccountUniversalActivityCurrency>,
    pub exchange: Option<AccountUniversalActivityExchange>,
    #[serde(rename = "type")]
    pub symbol_type: Option<AccountUniversalActivitySymbolType>,
    pub figi_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AccountUniversalActivityOptionSymbol {
    pub id: Option<String>,
    pub ticker: Option<String>,
    pub option_type: Option<String>,
    pub strike_price: Option<f64>,
    pub expiration_date: Option<String>,
    pub is_mini_option: Option<bool>,
    pub underlying_symbol: Option<AccountUniversalActivityUnderlyingSymbol>,
}

/// Performance-boundary metadata for transfer and credit activities.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct FlowMetadata {
    /// Whether the activity crosses the tracked-account performance boundary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_external: Option<bool>,
}

/// Mapping metadata from the API describing how the activity was classified
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MappingMetadata {
    /// Performance-boundary information for transfer and credit activities.
    pub flow: Option<FlowMetadata>,
    /// Reasons/warnings from the mapping process
    #[serde(default)]
    pub reasons: Vec<String>,
    /// Confidence score of the mapping (0.0 to 1.0)
    pub confidence: Option<f64>,
}

/// A transaction or activity from an institution.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AccountUniversalActivity {
    /// Unique identifier for this activity from the API
    pub id: Option<String>,

    /// Unique activity identifier from the upstream provider
    pub provider_activity_id: Option<String>,

    /// Symbol information for the security
    pub symbol: Option<AccountUniversalActivitySymbol>,

    /// Option symbol information (for options trades)
    #[serde(rename = "option_symbol")]
    pub option_symbol: Option<AccountUniversalActivityOptionSymbol>,

    /// Price per unit
    pub price: Option<f64>,

    /// Number of units/shares
    pub units: Option<f64>,

    /// Total amount of the transaction
    pub amount: Option<f64>,

    /// Currency of the transaction
    pub currency: Option<AccountUniversalActivityCurrency>,

    /// Canonical activity type (BUY, SELL, DIVIDEND, etc.)
    #[serde(rename = "type")]
    pub activity_type: Option<String>,

    /// Subtype for semantic variations (DRIP, STAKING_REWARD, etc.)
    pub subtype: Option<String>,

    /// Provider's original activity type before mapping
    pub raw_type: Option<String>,

    /// Option type (CALL, PUT) for options trades
    #[serde(rename = "option_type")]
    pub option_type: Option<String>,

    /// Description of the activity
    pub description: Option<String>,

    /// Trade date (when the trade was executed)
    #[serde(rename = "trade_date")]
    pub trade_date: Option<String>,

    /// Settlement date (when the trade settles)
    #[serde(rename = "settlement_date")]
    pub settlement_date: Option<String>,

    /// Transaction fee
    pub fee: Option<f64>,

    /// Foreign exchange rate (if applicable)
    pub fx_rate: Option<f64>,

    /// Institution/brokerage name
    pub institution: Option<String>,

    /// Grouping reference from the provider; not a unique activity identity
    #[serde(rename = "external_reference_id")]
    pub external_reference_id: Option<String>,

    /// Provider type (e.g., "SNAPTRADE")
    #[serde(rename = "provider_type")]
    pub provider_type: Option<String>,

    // ─────────────────────────────────────────────────────────────────────────
    // New fields for sync system
    // ─────────────────────────────────────────────────────────────────────────
    /// Source system that generated this activity (SNAPTRADE, MANUAL, CSV)
    pub source_system: Option<String>,

    /// Provider's unique ID for this record (for deduplication)
    pub source_record_id: Option<String>,

    /// Group ID for multi-leg transactions (e.g., options spreads)
    pub source_group_id: Option<String>,

    /// Mapping metadata with flow info, confidence, and reasons
    pub mapping_metadata: Option<MappingMetadata>,

    /// Whether this activity needs user review
    #[serde(default)]
    pub needs_review: bool,
}

/// Response from syncing activities.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SyncActivitiesResponse {
    pub accounts_synced: usize,
    pub activities_upserted: usize,
    pub assets_inserted: usize,
    pub accounts_failed: usize,
    /// Accounts with soft warnings (e.g., reference-only activity sync issues).
    #[serde(default)]
    pub accounts_warned: usize,
    /// IDs of newly created assets (for background enrichment)
    #[serde(default)]
    pub new_asset_ids: Vec<String>,
}

// ─────────────────────────────────────────────────────────────────────────────
// Broker Holdings API Types
// ─────────────────────────────────────────────────────────────────────────────

/// Currency information from the holdings API.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct HoldingsCurrency {
    pub id: Option<String>,
    pub code: Option<String>,
    pub name: Option<String>,
}

/// Cash balance from the holdings API.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct HoldingsBalance {
    pub currency: Option<HoldingsCurrency>,
    pub cash: Option<f64>,
    pub buying_power: Option<f64>,
}

/// Symbol type information.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct HoldingsSymbolType {
    pub id: Option<String>,
    pub code: Option<String>,
    pub description: Option<String>,
}

/// Exchange information from the holdings API.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct HoldingsExchange {
    pub id: Option<String>,
    pub code: Option<String>,
    pub mic_code: Option<String>,
    pub name: Option<String>,
    pub suffix: Option<String>,
}

/// Inner symbol information.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct HoldingsInnerSymbol {
    pub id: Option<String>,
    pub symbol: Option<String>,
    pub raw_symbol: Option<String>,
    pub description: Option<String>,
    pub name: Option<String>,
    pub currency: Option<HoldingsCurrency>,
    #[serde(rename = "type")]
    pub symbol_type: Option<HoldingsSymbolType>,
    pub exchange: Option<HoldingsExchange>,
}

/// Symbol wrapper from the holdings API.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct HoldingsSymbol {
    pub symbol: Option<HoldingsInnerSymbol>,
    pub id: Option<String>,
    pub description: Option<String>,
}

/// A position (stock/ETF/mutual fund) from the holdings API.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct HoldingsPosition {
    pub symbol: Option<HoldingsSymbol>,
    pub units: Option<f64>,
    pub price: Option<f64>,
    pub open_pnl: Option<f64>,
    pub average_purchase_price: Option<f64>,
    pub currency: Option<HoldingsCurrency>,
    /// Number of underlying units represented by one position unit.
    #[serde(default)]
    pub contract_multiplier: Option<f64>,
    #[serde(default)]
    pub cash_equivalent: Option<bool>,
}

/// Underlying symbol for options.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct HoldingsUnderlyingSymbol {
    pub id: Option<String>,
    pub symbol: Option<String>,
    pub description: Option<String>,
}

/// Option symbol information.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct HoldingsOptionSymbol {
    pub id: Option<String>,
    pub ticker: Option<String>,
    pub option_type: Option<String>,
    pub strike_price: Option<f64>,
    pub expiration_date: Option<String>,
    /// Exact number of underlying units represented by one option contract.
    #[serde(default)]
    pub multiplier: Option<f64>,
    /// Deprecated compatibility flag used when multiplier is absent.
    #[serde(default)]
    pub is_mini_option: Option<bool>,
    pub underlying_symbol: Option<HoldingsUnderlyingSymbol>,
}

/// An option position from the holdings API.
///
/// The API provides option contract details in both `option_symbol` (recommended)
/// and nested inside the deprecated `symbol.option_symbol` wrapper.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct HoldingsOptionPosition {
    /// Top-level option contract details (recommended field).
    pub option_symbol: Option<HoldingsOptionSymbol>,
    /// Deprecated account-scoped wrapper (contains `option_symbol` nested inside).
    pub symbol: Option<HoldingsOptionSymbolWrapper>,
    pub units: Option<f64>,
    pub price: Option<f64>,
    pub average_purchase_price: Option<f64>,
    pub currency: Option<HoldingsCurrency>,
}

/// Deprecated wrapper around option symbol from the holdings API.
/// Contains the actual `HoldingsOptionSymbol` nested inside.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct HoldingsOptionSymbolWrapper {
    pub option_symbol: Option<HoldingsOptionSymbol>,
    pub id: Option<String>,
    pub description: Option<String>,
}

impl HoldingsOptionPosition {
    /// Returns the option symbol, preferring the top-level `option_symbol` field
    /// and falling back to the deprecated `symbol.option_symbol` wrapper.
    pub fn resolved_option_symbol(&self) -> Option<&HoldingsOptionSymbol> {
        self.option_symbol
            .as_ref()
            .or_else(|| self.symbol.as_ref().and_then(|s| s.option_symbol.as_ref()))
    }
}

/// Account info from holdings response.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct HoldingsAccount {
    pub id: Option<String>,
    pub name: Option<String>,
    pub number: Option<String>,
    pub raw_type: Option<String>,
}

/// Response from the broker holdings API endpoint.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct BrokerHoldingsResponse {
    pub account: Option<HoldingsAccount>,
    #[serde(default)]
    pub balances: Option<Vec<HoldingsBalance>>,
    #[serde(default)]
    pub positions: Option<Vec<HoldingsPosition>>,
    #[serde(default)]
    pub option_positions: Option<Vec<HoldingsOptionPosition>>,
}

/// Response from syncing holdings.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SyncHoldingsResponse {
    pub accounts_synced: usize,
    pub snapshots_upserted: usize,
    pub positions_upserted: usize,
    pub assets_inserted: usize,
    pub accounts_failed: usize,
    /// Accounts with soft warnings (e.g., provider holdings sync is still preparing).
    #[serde(default)]
    pub accounts_warned: usize,
    /// IDs of newly created assets (for background enrichment)
    #[serde(default)]
    pub new_asset_ids: Vec<String>,
}

/// Position-level diff for a holdings sync, compared to the latest snapshot.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct HoldingsDiff {
    pub total_positions: usize,
    pub added_positions: usize,
    pub updated_positions: usize,
    pub removed_positions: usize,
    pub unchanged_positions: usize,
    pub snapshot_saved: bool,
}

/// Information about a newly created account that needs user configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewAccountInfo {
    /// Local account ID in wealthfolio
    pub local_account_id: String,
    /// Provider's account ID (e.g., from SnapTrade)
    pub provider_account_id: String,
    /// Default display name from the broker
    pub default_name: String,
    /// Currency of the account
    pub currency: String,
    /// Name of the brokerage institution
    pub institution_name: Option<String>,
}

/// Combined result from a full broker sync operation.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SyncResult {
    /// Whether the sync completed successfully (no errors)
    pub success: bool,
    /// Human-readable summary message
    pub message: String,
    /// Result of syncing connections/platforms
    pub connections_synced: Option<SyncConnectionsResponse>,
    /// Result of syncing accounts
    pub accounts_synced: Option<SyncAccountsResponse>,
    /// Result of syncing activities (for TRANSACTIONS mode accounts)
    pub activities_synced: Option<SyncActivitiesResponse>,
    /// Result of syncing holdings (for HOLDINGS mode accounts)
    pub holdings_synced: Option<SyncHoldingsResponse>,
    /// List of newly created accounts that need tracking mode configuration
    pub new_accounts: Option<Vec<NewAccountInfo>>,
}

impl SyncResult {
    /// Payload of the sync error event for a run that ended with failures: its message,
    /// and the accounts it had already created, so the app can still ask for their review.
    pub fn error_event_payload(&self) -> serde_json::Value {
        let created: &[NewAccountInfo] = self
            .accounts_synced
            .as_ref()
            .map_or(&[], |accounts| accounts.new_accounts_info.as_slice());
        serde_json::json!({ "error": self.message, "newAccounts": created })
    }
}

/// Key of the provider account label in the account metadata written by `to_meta_json`.
pub(super) const RAW_TYPE_META_KEY: &str = "raw_type";

impl BrokerAccount {
    /// Get the currency, preferring the direct currency field, then balance currency,
    /// then base currency if provided, defaulting to USD.
    pub fn get_currency(&self, base_currency: Option<&str>) -> String {
        // First try the direct currency field (new API)
        if let Some(ref currency) = self.currency {
            if !currency.is_empty() {
                return currency.clone();
            }
        }
        // Fall back to balance.total.currency
        self.balance
            .as_ref()
            .and_then(|b| b.total.as_ref())
            .and_then(|t| t.currency.clone())
            .or_else(|| {
                base_currency
                    .filter(|c| !c.is_empty())
                    .map(|c| c.to_string())
            })
            .unwrap_or_else(|| "USD".to_string())
    }

    /// Get the account type, preferring the direct account_type field, then mapping raw_type
    pub fn get_account_type(&self) -> String {
        // First try the direct account_type field (new API)
        if let Some(ref account_type) = self.account_type {
            if !account_type.is_empty() {
                return map_broker_account_type(account_type);
            }
        }
        // Fall back to mapping the provider label
        map_broker_account_type(self.raw_type.as_deref().unwrap_or(""))
    }

    /// Get account name, falling back to institution + the account number's
    /// last four characters, as the app shows a number beside a name.
    pub fn display_name(&self) -> String {
        self.name
            .clone()
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| {
                let inst = self.institution_name.as_deref().unwrap_or("Unknown");
                let compact: String = self
                    .account_number
                    .as_deref()
                    .unwrap_or_default()
                    .chars()
                    .filter(|c| !c.is_whitespace())
                    .collect();
                if compact.is_empty() {
                    return format!("{} - Account", inst);
                }
                let last_four: String = compact
                    .chars()
                    .skip(compact.chars().count().saturating_sub(4))
                    .collect();
                format!("{} - ··{}", inst, last_four)
            })
    }

    /// Convert to JSON meta string with all relevant broker metadata
    pub fn to_meta_json(&self) -> Option<String> {
        let meta = serde_json::json!({
            "institution_name": self.institution_name,
            INSTITUTION_ACCOUNT_ID_META_KEY: self
                .institution_account_id
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty()),
            BROKERAGE_AUTHORIZATION_META_KEY: self.brokerage_authorization,
            "created_date": self.created_date,
            "status": self.status,
            "broker_account_type": self.account_type,
            "broker_raw_type": self.raw_type,
            RAW_TYPE_META_KEY: self.raw_type,
            PENDING_REVIEW_META_KEY: true,
            "is_paper": self.is_paper,
            "sync_enabled": self.sync_enabled,
            "shared_with_household": self.shared_with_household,
            "sync_status": self.sync_status.as_ref().map(|s| serde_json::json!({
                "transactions": s.transactions.as_ref().map(|t| serde_json::json!({
                    "initial_sync_completed": t.initial_sync_completed,
                    "last_successful_sync": t.last_successful_sync,
                    "first_transaction_date": t.first_transaction_date,
                })),
                "holdings": s.holdings.as_ref().map(|h| serde_json::json!({
                    "initial_sync_completed": h.initial_sync_completed,
                    "last_successful_sync": h.last_successful_sync,
                })),
            })),
            "owner": self.owner.as_ref().map(|o| serde_json::json!({
                "user_id": o.user_id,
                "full_name": o.full_name,
                "email": o.email,
                "avatar_url": o.avatar_url,
                "is_own_account": o.is_own_account,
            })),
        });
        serde_json::to_string(&meta).ok()
    }
}

fn map_broker_account_type(raw: &str) -> String {
    let raw = raw.trim().to_uppercase();

    // Map common broker account types to standardized types
    match raw.as_str() {
        // Investment wrappers are not account types in Wealthfolio's domain model.
        "RRSP" | "RSP" | "TFSA" | "FHSA" | "RESP" | "LIRA" | "LRSP" | "RRIF" | "LIF" | "DPSP" => {
            "SECURITIES".to_string()
        }

        // US retirement accounts
        "IRA" | "TRADITIONAL_IRA" | "TRADITIONAL IRA" | "ROTH_IRA" | "ROTH IRA" | "ROTH"
        | "401K" | "401(K)" | "403B" | "403(B)" | "SEP_IRA" | "SEP IRA" | "SEP" | "SIMPLE_IRA"
        | "SIMPLE IRA" | "529" | "HSA" => "SECURITIES".to_string(),

        // Standard accounts
        "SECURITIES" | "SECURITY" => "SECURITIES".to_string(),
        "CRYPTOCURRENCY" | "CRYPTO" | "CRYPTO_ACCOUNT" | "CRYPTO ACCOUNT" => {
            "CRYPTOCURRENCY".to_string()
        }
        "MARGIN" | "MARGIN_ACCOUNT" => "SECURITIES".to_string(),
        "CASH" | "CASH_ACCOUNT" => "CASH".to_string(),
        "CREDIT_CARD" | "CREDIT CARD" | "CREDITCARD" | "CARD" => "CREDIT_CARD".to_string(),
        "INVESTMENT" | "BROKERAGE" | "INDIVIDUAL" | "JOINT" | "JOINT_ACCOUNT" | "CORPORATE"
        | "BUSINESS" | "TRUST" => "SECURITIES".to_string(),

        // Default fallback
        _ if raw.contains("CREDIT") && raw.contains("CARD") => "CREDIT_CARD".to_string(),
        _ if raw.contains("CRYPTO") => "CRYPTOCURRENCY".to_string(),
        _ if raw.contains("RRSP")
            || raw.contains("TFSA")
            || raw.contains("MARGIN")
            || raw.contains("IRA")
            || raw.contains("401")
            || raw.contains("BROKERAGE")
            || raw.contains("INVESTMENT") =>
        {
            "SECURITIES".to_string()
        }
        _ if raw.contains("CASH") => "CASH".to_string(),
        _ => "SECURITIES".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        map_broker_account_type, BrokerAccount, NewAccountInfo, SyncAccountsResponse, SyncResult,
    };

    #[test]
    fn maps_direct_account_type_to_supported_constant() {
        let account = BrokerAccount {
            account_type: Some("Credit Card".to_string()),
            raw_type: Some("CASH".to_string()),
            ..Default::default()
        };

        assert_eq!(account.get_account_type(), "CREDIT_CARD");
    }

    #[test]
    fn preserves_direct_canonical_crypto_account_type() {
        let account = BrokerAccount {
            account_type: Some("CRYPTOCURRENCY".to_string()),
            raw_type: Some("CASH".to_string()),
            ..Default::default()
        };

        assert_eq!(account.get_account_type(), "CRYPTOCURRENCY");
    }

    #[test]
    fn unnamed_account_is_named_with_the_end_of_its_number() {
        let account = |number: Option<&str>| BrokerAccount {
            institution_name: Some("Citi".to_string()),
            account_number: number.map(str::to_string),
            ..BrokerAccount::default()
        };

        assert_eq!(
            account(Some("4111 1111 1111 1234")).display_name(),
            "Citi - ··1234"
        );
        assert_eq!(account(Some("987")).display_name(), "Citi - ··987");
        assert_eq!(account(None).display_name(), "Citi - Account");
        let named = BrokerAccount {
            name: Some("Rewards Visa".to_string()),
            ..account(Some("4111111111111234"))
        };
        assert_eq!(named.display_name(), "Rewards Visa");
    }

    #[test]
    fn error_event_payload_carries_the_accounts_the_failed_run_created() {
        let failed = SyncResult {
            success: false,
            message: "Sync completed. 1 accounts created (1 failed).".to_string(),
            accounts_synced: Some(SyncAccountsResponse {
                synced: 1,
                created: 1,
                updated: 0,
                skipped: 0,
                created_accounts: vec![("local-card".to_string(), "USD".to_string())],
                new_accounts_info: vec![NewAccountInfo {
                    local_account_id: "local-card".to_string(),
                    provider_account_id: "broker-card".to_string(),
                    default_name: "Credit card".to_string(),
                    currency: "USD".to_string(),
                    institution_name: Some("Citi".to_string()),
                }],
                pending_relinks: Vec::new(),
            }),
            ..Default::default()
        };

        let payload = failed.error_event_payload();
        assert_eq!(payload["error"], failed.message);
        assert_eq!(payload["newAccounts"][0]["localAccountId"], "local-card");
        assert_eq!(payload["newAccounts"][0]["institutionName"], "Citi");

        // A run that failed before the accounts step has none to report.
        let early = SyncResult {
            message: "boom".to_string(),
            ..Default::default()
        };
        assert_eq!(
            early.error_event_payload(),
            serde_json::json!({ "error": "boom", "newAccounts": [] })
        );
    }

    #[test]
    fn maps_broker_account_type_variants() {
        assert_eq!(map_broker_account_type("credit_card"), "CREDIT_CARD");
        assert_eq!(map_broker_account_type("Credit Card"), "CREDIT_CARD");
        assert_eq!(map_broker_account_type("card"), "CREDIT_CARD");
        assert_eq!(map_broker_account_type("crypto"), "CRYPTOCURRENCY");
        assert_eq!(map_broker_account_type("TFSA"), "SECURITIES");
        assert_eq!(map_broker_account_type("RRSP"), "SECURITIES");
        assert_eq!(map_broker_account_type("MARGIN"), "SECURITIES");
        assert_eq!(map_broker_account_type("INVESTMENT"), "SECURITIES");
        assert_eq!(map_broker_account_type("Roth IRA"), "SECURITIES");
        assert_eq!(map_broker_account_type("TFSA Cash"), "SECURITIES");
        assert_eq!(map_broker_account_type("Brokerage Cash"), "SECURITIES");
    }

    #[test]
    fn preserves_raw_broker_type_metadata() {
        let account = BrokerAccount {
            account_type: Some("TFSA".to_string()),
            raw_type: Some("registered_account".to_string()),
            ..Default::default()
        };

        let meta: serde_json::Value =
            serde_json::from_str(&account.to_meta_json().expect("broker account metadata"))
                .expect("valid json metadata");

        assert_eq!(meta["broker_account_type"], "TFSA");
        assert_eq!(meta["broker_raw_type"], "registered_account");
        assert_eq!(meta["raw_type"], "registered_account");
    }

    #[test]
    fn marks_new_broker_account_as_pending_review() {
        let meta: serde_json::Value = serde_json::from_str(
            &BrokerAccount::default()
                .to_meta_json()
                .expect("broker account metadata"),
        )
        .expect("valid json metadata");

        assert_eq!(meta["pending_review"], true);
    }

    #[test]
    fn broker_account_writes_institution_account_id_into_meta() {
        let account: BrokerAccount = serde_json::from_value(serde_json::json!({
            "id": "st-acc-1",
            "institution_account_id": " inst-acct-99 ",
            "name": "TFSA",
            "type": "SECURITIES",
            "owner": { "is_own_account": false }
        }))
        .expect("deserialize broker account");
        let meta_json = account.to_meta_json().expect("meta json");
        assert_eq!(
            wealthfolio_core::accounts::institution_account_id_from_meta(Some(&meta_json))
                .as_deref(),
            Some("inst-acct-99")
        );
        assert_eq!(
            wealthfolio_core::accounts::ownership_kind_from_meta(Some(&meta_json)),
            wealthfolio_core::accounts::AccountOwnershipKind::LegacyPartner
        );
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Subscription Plans Types
// ─────────────────────────────────────────────────────────────────────────────

/// Pricing information for a subscription plan
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanPricing {
    pub monthly: f64,
    pub yearly: f64,
    #[serde(default)]
    pub yearly_per_month: Option<f64>,
}

/// Plan limits/quotas
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanLimits {
    pub household_size: i32,
    pub institution_connections: PlanLimitValue,
    pub devices: i32,
}

/// A plan limit value that can be a number or "unlimited"
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PlanLimitValue {
    Limited(i32),
    Unlimited(String),
}

impl PlanLimitValue {
    pub fn display(&self) -> String {
        match self {
            PlanLimitValue::Limited(n) => n.to_string(),
            PlanLimitValue::Unlimited(_) => "Unlimited".to_string(),
        }
    }
}

/// A subscription plan
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionPlan {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub tagline: Option<String>,
    pub description: String,
    pub pricing: PlanPricing,
    pub limits: PlanLimits,
    #[serde(default)]
    pub features: Vec<String>,
    #[serde(default)]
    pub features_extended: Option<Vec<String>>,
    #[serde(default)]
    pub is_available: bool,
    #[serde(default)]
    pub is_coming_soon: bool,
    #[serde(default)]
    pub badge: Option<String>,
    #[serde(default)]
    pub yearly_discount_percent: Option<i32>,
}

/// Response containing subscription plans
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlansResponse {
    pub plans: Vec<SubscriptionPlan>,
}

// ─────────────────────────────────────────────────────────────────────────────
// User Info Types
// ─────────────────────────────────────────────────────────────────────────────

/// User's team information
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserTeam {
    pub id: String,
    pub name: String,
    pub logo_url: Option<String>,
    pub plan: Option<String>,
    pub subscription_status: Option<String>,
    pub subscription_current_period_end: Option<String>,
    pub subscription_cancel_at_period_end: Option<bool>,
    pub canceled_at: Option<String>,
    pub country_code: Option<String>,
    pub created_at: Option<String>,
}

/// User information from the cloud API
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserInfo {
    pub id: String,
    pub full_name: Option<String>,
    pub email: Option<String>,
    pub avatar_url: Option<String>,
    pub locale: Option<String>,
    pub week_starts_on_monday: Option<bool>,
    pub timezone: Option<String>,
    pub timezone_auto_sync: Option<bool>,
    pub time_format: Option<i32>,
    pub date_format: Option<String>,
    pub team_id: Option<String>,
    pub team_role: Option<String>,
    pub team: Option<UserTeam>,
}
