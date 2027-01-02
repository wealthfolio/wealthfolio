//! Core error types for the Wealthfolio application.
//!
//! This module defines database-agnostic error types. Storage-specific errors
//! (from Diesel, SQLite, etc.) are converted to these types by the storage layer.

use chrono::{DateTime, NaiveDate, ParseError as ChronoParseError, Utc};
use std::num::ParseFloatError;
use thiserror::Error;

use crate::activities::ActivityError;
use crate::fx::FxError;
use crate::quotes::MarketDataError;

/// Reviewed client-facing error content. Arbitrary Display/Debug output can
/// contain credentials or portfolio data and must never become a public message.
#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicError {
    pub error_code: String,
    pub message: String,
}

impl PublicError {
    pub fn new(code: &'static str, message: &'static str) -> Self {
        Self {
            error_code: code.into(),
            message: message.into(),
        }
    }

    pub fn internal() -> Self {
        Self::new("internal_error", "The operation could not be completed.")
    }

    pub fn invalid_input() -> Self {
        Self::new("invalid_input", "Check your input and try again.")
    }

    pub fn provider_unavailable() -> Self {
        Self::new(
            "provider_unavailable",
            "The provider could not complete the request. Check your provider settings.",
        )
    }

    /// Recover only reviewed control outcomes and refusals from legacy string
    /// boundaries. The cloud API wrappers are accepted: device sync's
    /// "API error (403): CODE: …" and Connect's "API error 403: CODE: …" or,
    /// without a code, "API error 429 (…)". Diagnostic suffixes are discarded.
    pub fn from_control_message(message: &str) -> Option<Self> {
        let (status, message) = if let Some(api) = message.strip_prefix("API error (") {
            let (status, message) = api.split_once("): ")?;
            (Some(status), message)
        } else if let Some(api) = message.strip_prefix("API error ") {
            let (status, rest) = (api.get(..3)?, api.get(3..)?);
            if !(rest.is_empty() || rest.starts_with([':', ' '])) {
                return None;
            }
            (Some(status), rest.strip_prefix(": ").unwrap_or_default())
        } else {
            (None, message)
        };
        if status.is_some_and(|status| {
            status.len() != 3 || !status.bytes().all(|byte| byte.is_ascii_digit())
        }) {
            return None;
        }
        let code = message.split(':').next()?;
        // Connect and sync answer every subscription denial with its own
        // SUBSCRIPTION_* code; the app treats them alike.
        if code == "BACKUP_SUBSCRIPTION_REQUIRED"
            || code.strip_prefix("SUBSCRIPTION_").is_some_and(|reason| {
                !reason.is_empty()
                    && reason
                        .bytes()
                        .all(|byte| byte.is_ascii_uppercase() || byte == b'_')
            })
        {
            return Some(Self::new(
                "SUBSCRIPTION_REQUIRED",
                "An active subscription is required.",
            ));
        }
        match code {
            "PROFILE_BUSY"
            | "Profile operations are running. Wait for them to finish and try again."
            | "Connect account change is in progress. Try again." => Some(Self::new(
                "PROFILE_BUSY", "PROFILE_BUSY: Profile operations are running. Wait for them to finish and try again.",
            )),
            "CONNECT_REBIND_REQUIRED" => Some(Self::new(
                "CONNECT_REBIND_REQUIRED",
                "CONNECT_REBIND_REQUIRED: Confirm changing this profile's Connect account or team.",
            )),
            "PROFILE_LOCKED" => Some(Self::new(
                "PROFILE_LOCKED",
                "PROFILE_LOCKED: Unlock this profile to continue.",
            )),
            "PROFILE_STALE" => Some(Self::new(
                "PROFILE_STALE",
                "PROFILE_STALE: This profile session has ended.",
            )),
            "BACKUP_REAUTHENTICATION_REQUIRED" => Some(Self::new(
                "BACKUP_REAUTHENTICATION_REQUIRED",
                "Sign in again to continue this backup operation.",
            )),
            "BACKUP_MANUAL_LIMIT" => Some(Self::new(
                "BACKUP_MANUAL_LIMIT",
                "The daily manual backup limit has been reached.",
            )),
            ADDON_MANIFEST_MISSING => Some(Self::new(
                ADDON_MANIFEST_MISSING,
                "The add-on ZIP file has no manifest.json.",
            )),
            ADDON_MAIN_FILE_MISSING => Some(Self::new(
                ADDON_MAIN_FILE_MISSING,
                "The add-on ZIP file doesn't contain the main file its manifest names.",
            )),
            ADDON_NEEDS_NEWER_VERSION => Some(Self::new(
                ADDON_NEEDS_NEWER_VERSION,
                "This add-on needs a newer version of Wealthfolio.",
            )),
            ADDON_HOST_NOT_APPROVED => Some(Self::new(
                ADDON_HOST_NOT_APPROVED,
                "The add-on's network host is not approved.",
            )),
            AGENT_SCOPE_UNKNOWN => Some(Self::new(
                AGENT_SCOPE_UNKNOWN,
                "A requested scope is not recognized.",
            )),
            AGENT_SCOPE_DEPENDENCY => Some(Self::new(
                AGENT_SCOPE_DEPENDENCY,
                "A write scope needs its matching read, draft or suggest scope.",
            )),
            SYNC_PAIRING_SESSION_EXPIRED => Some(Self::new(
                SYNC_PAIRING_SESSION_EXPIRED,
                "This pairing session has expired.",
            )),
            PAIRING_SESSION_EXPIRED => Some(Self::new(
                PAIRING_SESSION_EXPIRED,
                "This pairing session has expired.",
            )),
            PAIRING_INVALID_CODE => Some(Self::new(
                PAIRING_INVALID_CODE,
                "This pairing code is invalid or no longer active.",
            )),
            SYNC_PAIRING_SESSION_INVALID => Some(Self::new(
                SYNC_PAIRING_SESSION_INVALID,
                "This pairing session is no longer active.",
            )),
            SYNC_IDENTITY_CHANGED => Some(Self::new(
                SYNC_IDENTITY_CHANGED,
                "Device enrollment changed. Start sync setup again.",
            )),
            "SECRET_STORE_UNAVAILABLE" => Some(Self::new(
                "SECRET_STORE_UNAVAILABLE",
                "Secure credential storage is unavailable or full.",
            )),
            "SECRET_TOO_LARGE" => Some(Self::new(
                "SECRET_TOO_LARGE",
                "This secret is too large to store.",
            )),
            "RECENT_AUTH_REQUIRED" => Some(Self::new(
                "RECENT_AUTH_REQUIRED",
                "Sign in again to complete this security update.",
            )),
            "SIGNING_KEY_ALREADY_BOUND" => Some(Self::new(
                "SIGNING_KEY_ALREADY_BOUND",
                "This device already has a signing key bound.",
            )),
            "SIGNING_KEY_INVALID" => Some(Self::new(
                "SIGNING_KEY_INVALID",
                "Device signing key verification failed.",
            )),
            "DEVICE_SIGNATURE_EXPIRED" => Some(Self::new(
                "DEVICE_SIGNATURE_EXPIRED",
                "Your device's date and time are out of sync. Turn on automatic date and time, then try again.",
            )),
            "PAIRING_SIGNATURE_INVALID" => Some(Self::new(
                "PAIRING_SIGNATURE_INVALID",
                "Pairing signature verification failed. Start pairing again.",
            )),
            "PAIRING_UPDATE_REQUIRED" => Some(Self::new(
                "PAIRING_UPDATE_REQUIRED",
                "Update Wealthfolio on the other device before pairing.",
            )),
            "HOUSEHOLD_SHARING_DISABLED" => Some(Self::new(
                "HOUSEHOLD_SHARING_DISABLED",
                "Encrypted household balance sharing is not enabled yet.",
            )),
            "HOUSEHOLD_SHARING_PLAN_REQUIRED" => Some(Self::new(
                "HOUSEHOLD_SHARING_PLAN_REQUIRED",
                "An active Duo or Plus household plan is required to share balances.",
            )),
            "HOUSEHOLD_SHARE_NOT_FOUND" => Some(Self::new(
                "HOUSEHOLD_SHARE_NOT_FOUND",
                "This household share could not be found.",
            )),
            "HOUSEHOLD_SHARE_NOT_ACTIVE" => Some(Self::new(
                "HOUSEHOLD_SHARE_NOT_ACTIVE",
                "This household share is no longer active.",
            )),
            "HOUSEHOLD_SHARE_ALREADY_EXISTS" => Some(Self::new(
                "HOUSEHOLD_SHARE_ALREADY_EXISTS",
                "A household share with this partner is already active or pending.",
            )),
            "HOUSEHOLD_SHARE_REVISION_CONFLICT" => Some(Self::new(
                "HOUSEHOLD_SHARE_REVISION_CONFLICT",
                "Household balances changed elsewhere. Refresh and try again.",
            )),
            "HOUSEHOLD_SHARE_SNAPSHOT_TOO_LARGE" => Some(Self::new(
                "HOUSEHOLD_SHARE_SNAPSHOT_TOO_LARGE",
                "The selected household balance summary exceeds the size limit.",
            )),
            "HOUSEHOLD_SHARE_DIGEST_MISMATCH" => Some(Self::new(
                "HOUSEHOLD_SHARE_DIGEST_MISMATCH",
                "Household balance verification failed. Please try again.",
            )),
            "HOUSEHOLD_PAIRING_EXPIRED" => Some(Self::new(
                "HOUSEHOLD_PAIRING_EXPIRED",
                "This household invite code has expired. Ask your partner for a new one.",
            )),
            "HOUSEHOLD_PAIRING_INVALID_STATE" => Some(Self::new(
                "HOUSEHOLD_PAIRING_INVALID_STATE",
                "This household pairing step is no longer valid. Start a new link.",
            )),
            "HOUSEHOLD_PAIRING_MAX_ATTEMPTS" => Some(Self::new(
                "HOUSEHOLD_PAIRING_MAX_ATTEMPTS",
                "Too many pairing attempts. Start a new household link.",
            )),
            "PAIRING_SIGNING_KEY_REQUIRED" => Some(Self::new(
                "PAIRING_SIGNING_KEY_REQUIRED",
                "Sign in again on this device to finish security setup before pairing.",
            )),
            "PLAN_UPGRADE_REQUIRED" => Some(Self::new(
                "PLAN_UPGRADE_REQUIRED",
                "Upgrade your plan to use this feature.",
            )),
            "DEVICE_LIMIT_EXCEEDED" => Some(Self::new(
                "DEVICE_LIMIT_EXCEEDED",
                "You have reached the device limit for your plan. Remove an unused device and try again.",
            )),
            "BROKER_VAULT_V2_REQUIRED" => Some(Self::new(
                "BROKER_VAULT_V2_REQUIRED",
                "Upgrade your broker connection security to continue syncing.",
            )),
            "BROKER_VAULT_V2_DISABLED" => Some(Self::new(
                "BROKER_VAULT_V2_DISABLED",
                "Broker vault v2 is not yet enabled.",
            )),
            "BROKER_VAULT_RESET_REQUIRED" => Some(Self::new(
                "BROKER_VAULT_RESET_REQUIRED",
                "Confirm resetting your broker vault before resetting device trust.",
            )),
            "BROKER_VAULT_RECOVERY_REQUIRED" => Some(Self::new(
                "BROKER_VAULT_RECOVERY_REQUIRED",
                "Your broker vault requires recovery before setting up a new device.",
            )),
            "BROKER_DELETION_PENDING" => Some(Self::new(
                "BROKER_DELETION_PENDING",
                "Your previous brokerage disconnection is still completing. Try again shortly.",
            )),
            "BROKER_DELETION_FAILED" => Some(Self::new(
                "BROKER_DELETION_FAILED",
                "A previous brokerage disconnection needs attention before reconnecting.",
            )),
            "ROOT_EPOCH_MISMATCH" => Some(Self::new(
                "ROOT_EPOCH_MISMATCH",
                "This device's encryption keys are out of date. Re-pair or reset device trust.",
            )),
            "DEVICE_REVOKED" => Some(Self::new(
                "DEVICE_REVOKED",
                "This device was revoked and can no longer access broker connections.",
            )),
            "DEVICE_NOT_TRUSTED" => Some(Self::new(
                "DEVICE_NOT_TRUSTED",
                "This device must be trusted before accessing broker connections.",
            )),
            "DEVICE_SIGNATURE_REQUIRED" => Some(Self::new(
                "DEVICE_SIGNATURE_REQUIRED",
                "A signed trusted device is required for this brokerage operation.",
            )),
            "DEVICE_SIGNATURE_INVALID" => Some(Self::new(
                "DEVICE_SIGNATURE_INVALID",
                "Device signature verification failed.",
            )),
            "DEVICE_SIGNATURE_REPLAYED" => Some(Self::new(
                "DEVICE_SIGNATURE_REPLAYED",
                "This signed request was already used. Please retry.",
            )),
            "VAULT_UNLOCK_KEY_REQUIRED" => Some(Self::new(
                "VAULT_UNLOCK_KEY_REQUIRED",
                "A device-derived broker unlock key is required.",
            )),
            "VAULT_UNLOCK_KEY_INVALID" => Some(Self::new(
                "VAULT_UNLOCK_KEY_INVALID",
                "The broker unlock key is invalid.",
            )),
            "VAULT_DECRYPT_FAILED" => Some(Self::new(
                "VAULT_DECRYPT_FAILED",
                "Unable to unlock your broker credentials with this device's key.",
            )),
            "VAULT_CONFLICT" => Some(Self::new(
                "VAULT_CONFLICT",
                "Your broker vault changed concurrently. Refresh and try again.",
            )),
            "IDEMPOTENCY_KEY_CONFLICT" => Some(Self::new(
                "IDEMPOTENCY_KEY_CONFLICT",
                "A conflicting brokerage operation is already recorded. Refresh and try again.",
            )),
            _ if status == Some("429") => Some(Self::new(
                "RATE_LIMITED",
                "Too many requests. Wait a minute and try again.",
            )),
            _ => None,
        }
    }

    /// Preserve typed core classifications through wrapping errors, without
    /// exposing arbitrary sources or context strings.
    pub fn from_error(error: &(dyn std::error::Error + 'static)) -> Self {
        let mut source = Some(error);
        while let Some(error) = source {
            if let Some(error) = error.downcast_ref::<Error>() {
                return error.public_error();
            }
            source = error.source();
        }
        Self::internal()
    }
}

impl Error {
    pub fn public_error(&self) -> PublicError {
        match self {
            Self::SecretTooLarge => PublicError::new(
                crate::secrets::SECRET_TOO_LARGE,
                "This secret is too large to store. Reduce its size and try again.",
            ),
            Self::SecretStoreUnavailable => PublicError::new(
                crate::secrets::SECRET_STORE_UNAVAILABLE,
                "Secure credential storage is unavailable or full. Check your system credential store or restart Wealthfolio, then try again.",
            ),
            // LoanError is a closed enum of stable codes, with no user data.
            Self::Validation(ValidationError::Loan(error)) => PublicError {
                error_code: error.to_string(),
                message: error.to_string(),
            },
            // A closed set of fixed messages with nothing from the file.
            Self::Validation(ValidationError::Ofx(refusal)) => PublicError {
                error_code: refusal.code().into(),
                message: refusal.to_string(),
            },
            Self::Validation(ValidationError::InvalidSnapshotDate { .. }) => PublicError::new(
                "INVALID_SNAPSHOT_DATE",
                "This date is outside the supported snapshot range.",
            ),
            Self::Validation(ValidationError::CustomProviderCodeReserved) => PublicError::new(
                "custom_provider_code_reserved", "This provider code is reserved. Choose a different code.",
            ),
            Self::Validation(ValidationError::CustomProviderInUse) => PublicError::new(
                "custom_provider_in_use", "Change the provider for affected assets or remove their symbol mappings before deleting it.",
            ),
            // A closed refusal with fixed text: the Risk Lab explains it.
            Self::Validation(ValidationError::RetirementProjectionChanged) => PublicError::new(
                "RETIREMENT_PROJECTION_CHANGED",
                "This plan has changed since the page loaded. Reload the page, then run the paths again.",
            ),
            // A closed refusal with fixed text: the forms explain it.
            Self::Validation(ValidationError::AlternativeAssetNotInAccount) => PublicError::new(
                "ALTERNATIVE_ASSET_NOT_IN_ACCOUNT",
                crate::assets::ALTERNATIVE_ASSET_NOT_IN_ACCOUNT,
            ),
            // Closed refusals with fixed text: the upload step shows them.
            Self::Validation(ValidationError::SpreadsheetPasswordProtected) => PublicError::new(
                SPREADSHEET_PASSWORD_PROTECTED,
                SPREADSHEET_PASSWORD_PROTECTED_MESSAGE,
            ),
            Self::Validation(ValidationError::SpreadsheetUnreadable) => {
                PublicError::new(SPREADSHEET_UNREADABLE, SPREADSHEET_UNREADABLE_MESSAGE)
            }
            Self::Validation(ValidationError::SpreadsheetEmpty) => {
                PublicError::new(SPREADSHEET_EMPTY, SPREADSHEET_EMPTY_MESSAGE)
            }
            Self::Validation(ValidationError::BrokerRelinkStartDateNotReady) => PublicError::new(
                BROKER_RELINK_START_DATE_NOT_READY,
                "Your brokerage is still preparing this account's data. Try again shortly, or clear the start date to connect now.",
            ),
            Self::Validation(_) => PublicError::invalid_input(),
            // The activity form names this refusal; only the static text is compared.
            Self::Activity(ActivityError::InvalidData(message))
                if message == QUOTE_CURRENCY_REQUIRED_MESSAGE =>
            {
                PublicError::new(
                    "QUOTE_CURRENCY_REQUIRED",
                    "Quote currency is required. Select the symbol again from the search results.",
                )
            }
            // An expected refusal, not a fault: clients can skip the row. The
            // existing activity's id stays out of the public message.
            Self::Activity(ActivityError::Duplicate { .. }) => PublicError::new(
                "DUPLICATE_ACTIVITY",
                "A matching activity already exists, so this one was not saved.",
            ),
            // The asset editor names this refusal; the code is fixed by core,
            // so only the static message below leaves the process.
            Self::ConstraintViolation(message)
                if message.starts_with(ASSET_IDENTITY_CONFLICT_PREFIX) =>
            {
                PublicError::new(
                    "ASSET_IDENTITY_CONFLICT",
                    "An asset with this identity already exists. Your changes were not saved.",
                )
            }
            Self::ConstraintViolation(_)
            | Self::Database(
                DatabaseError::UniqueViolation(_) | DatabaseError::ForeignKeyViolation(_),
            ) => PublicError::new("conflict", "The change conflicts with existing data."),
            Self::Database(DatabaseError::NotFound(_)) => {
                PublicError::new("not_found", "The requested item was not found.")
            }
            // Expected states, not faults: holdings are rebuilt for a moment
            // after each import, and some accounts lack the inputs to value them.
            Self::AccountPerformancePending => PublicError::new(
                ACCOUNT_PERFORMANCE_PENDING,
                "Account performance is being recalculated.",
            ),
            Self::HoldingsPending(_) => PublicError::new(
                "HOLDINGS_PENDING",
                "Holdings are updating. Try again in a moment.",
            ),
            Self::HoldingsUnavailable(_) => PublicError::new(
                "HOLDINGS_UNAVAILABLE",
                "Holdings values are unavailable for this account.",
            ),
            _ => PublicError::internal(),
        }
    }
}

/// Code of `Error::AccountPerformancePending`, also set on each return of a
/// batch scope that waits for the same recalculation.
pub const ACCOUNT_PERFORMANCE_PENDING: &str = "ACCOUNT_PERFORMANCE_PENDING";

/// Prefix of the core refusal raised when an asset profile edit would collide
/// with another asset's identity (symbol, exchange, instrument type).
pub const ASSET_IDENTITY_CONFLICT_PREFIX: &str = "ASSET_IDENTITY_CONFLICT:";

/// Import refusals for spreadsheet files the reader can't open.
pub const SPREADSHEET_PASSWORD_PROTECTED: &str = "SPREADSHEET_PASSWORD_PROTECTED";
pub const SPREADSHEET_PASSWORD_PROTECTED_MESSAGE: &str =
    "This spreadsheet is password-protected. Import a copy saved without a password.";
pub const SPREADSHEET_UNREADABLE: &str = "SPREADSHEET_UNREADABLE";
pub const SPREADSHEET_UNREADABLE_MESSAGE: &str =
    "This spreadsheet can't be read. Save it as an .xlsx workbook or a CSV file and try again.";
pub const SPREADSHEET_EMPTY: &str = "SPREADSHEET_EMPTY";
pub const SPREADSHEET_EMPTY_MESSAGE: &str =
    "The first visible sheet of this spreadsheet is empty. Move your data there and try again.";

/// Refusal raised when linking a broker account with an explicit start date
/// before the provider has finished preparing transaction history.
pub const BROKER_RELINK_START_DATE_NOT_READY: &str = "BROKER_RELINK_START_DATE_NOT_READY";

/// The activity refusal for a security saved without a quote currency.
pub const QUOTE_CURRENCY_REQUIRED_MESSAGE: &str =
    "Quote currency is required. Please re-select the symbol.";

// Refusals that add-on packages, add-on network requests and agent token
// scopes raise as text start with one of these codes and a colon.
// `PublicError::from_control_message` gives each a fixed public message.
pub const ADDON_MANIFEST_MISSING: &str = "ADDON_MANIFEST_MISSING";
pub const ADDON_MAIN_FILE_MISSING: &str = "ADDON_MAIN_FILE_MISSING";
pub const ADDON_NEEDS_NEWER_VERSION: &str = "ADDON_NEEDS_NEWER_VERSION";
pub const ADDON_HOST_NOT_APPROVED: &str = "ADDON_HOST_NOT_APPROVED";
pub const AGENT_SCOPE_UNKNOWN: &str = "AGENT_SCOPE_UNKNOWN";
pub const AGENT_SCOPE_DEPENDENCY: &str = "AGENT_SCOPE_DEPENDENCY";
pub const SYNC_PAIRING_SESSION_INVALID: &str = "SYNC_PAIRING_SESSION_INVALID";
pub const SYNC_PAIRING_SESSION_EXPIRED: &str = "SYNC_PAIRING_SESSION_EXPIRED";
pub const PAIRING_INVALID_CODE: &str = "PAIRING_INVALID_CODE";
pub const PAIRING_SESSION_EXPIRED: &str = "PAIRING_SESSION_EXPIRED";
pub const SYNC_IDENTITY_CHANGED: &str = "SYNC_IDENTITY_CHANGED";

/// Type alias for Result using our Error type.
pub type Result<T> = std::result::Result<T, Error>;

/// Root error type for the portfolio application.
///
/// This enum represents all possible errors that can occur in the application.
/// Database-specific errors are wrapped in string form to keep this type
/// database-agnostic.
#[derive(Error, Debug)]
pub enum Error {
    #[error("Database operation failed: {0}")]
    Database(#[from] DatabaseError),

    #[error("Asset operation failed: {0}")]
    Asset(String),

    #[error("Constraint violation: {0}")]
    ConstraintViolation(String),

    #[error("Failed to convert between currencies: {0}")]
    CurrencyConversionFailed(String),

    #[error("Currency '{0}' is not supported")]
    UnsupportedCurrency(String),

    #[error("Invalid exchange rate: {0}")]
    InvalidExchangeRate(String),

    #[error("{0}")]
    Validation(#[from] ValidationError),

    #[error("Failed to load configuration: {0}")]
    ConfigIO(String),

    #[error("Invalid configuration value: {0}")]
    InvalidConfigValue(String),

    #[error("Missing configuration key: {0}")]
    MissingConfigKey(String),

    #[error("Market data operation failed: {0}")]
    MarketData(#[from] MarketDataError),

    #[error("Activity error: {0}")]
    Activity(#[from] ActivityError),

    #[error("Repository error: {0}")]
    Repository(String),

    #[error("Holdings values are unavailable: {0}")]
    HoldingsUnavailable(String),

    #[error("Account currency history is pending recalculation")]
    AccountPerformancePending,

    #[error("Holdings are updating for accounts {0:?}")]
    HoldingsPending(Vec<String>),

    #[error("Holdings calculation failed: {0}")]
    Calculation(#[from] CalculatorError),

    #[error("Secret store error: {0}")]
    Secret(String),

    #[error("Secret exceeds the storage size limit")]
    SecretTooLarge,

    #[error("Secure credential storage is unavailable")]
    SecretStoreUnavailable,

    #[error("Unexpected error: {0}")]
    Unexpected(String),

    #[error("Fx error: {0}")]
    Fx(#[from] FxError),
}

/// Database-agnostic error type for storage operations.
///
/// This enum uses `String` for all error details, allowing the storage layer
/// to convert storage-specific errors (Diesel, SQLite, etc.) into this format.
#[derive(Error, Debug)]
pub enum DatabaseError {
    /// Failed to establish a database connection.
    #[error("Failed to connect to database: {0}")]
    ConnectionFailed(String),

    /// Failed to create or configure the connection pool.
    #[error("Failed to create database pool: {0}")]
    PoolCreationFailed(String),

    /// A database query failed to execute.
    #[error("Database query failed: {0}")]
    QueryFailed(String),

    /// The requested record was not found.
    #[error("Record not found: {0}")]
    NotFound(String),

    /// A unique constraint was violated (e.g., duplicate key).
    #[error("Unique constraint violation: {0}")]
    UniqueViolation(String),

    /// A foreign key constraint was violated.
    #[error("Foreign key violation: {0}")]
    ForeignKeyViolation(String),

    /// A database transaction failed.
    #[error("Transaction failed: {0}")]
    TransactionFailed(String),

    /// Database migration failed.
    #[error("Database migration failed: {0}")]
    MigrationFailed(String),

    /// Database backup operation failed.
    #[error("Database backup failed: {0}")]
    BackupFailed(String),

    /// Database restore operation failed.
    #[error("Database restore failed: {0}")]
    RestoreFailed(String),

    /// The database could not be opened with the available key, or key material
    /// could not be read, written or parsed.
    #[error("Database encryption error: {0}")]
    Encryption(String),

    /// Internal/unexpected database error.
    #[error("Internal database error: {0}")]
    Internal(String),
}

/// Errors that occur during portfolio calculations.
#[derive(Error, Debug)]
pub enum CalculatorError {
    #[error("Invalid activity data: {0}")]
    InvalidActivity(String),

    #[error("Insufficient shares for asset {asset_id} in account {account_id} on date {date}")]
    InsufficientShares {
        asset_id: String,
        account_id: String,
        date: DateTime<Utc>,
    },

    #[error("Currency mismatch for position {position_id} ({}): Activity {activity_id} has currency {}. Requires currency conversion activity first.",
        position_currency, activity_currency
    )]
    CurrencyMismatch {
        position_id: String,
        position_currency: String,
        activity_id: String,
        activity_currency: String,
    },

    #[error("Currency conversion failed: {0}")]
    CurrencyConversion(String),

    #[error("FX rate {0}->{1} not found in pre-fetched cache for date {2}")]
    MissingFxRate(String, String, NaiveDate),

    #[error("Position not found for asset {asset_id} in account {account_id} during operation")]
    PositionNotFound {
        asset_id: String,
        account_id: String,
    },

    #[error("Lot not found during operation (this should not happen): Lot ID {lot_id}")]
    LotNotFound { lot_id: String },

    #[error("Unsupported activity type: {0}")]
    UnsupportedActivityType(String),

    #[error("Calculation failed: {0}")]
    Calculation(String),
}

/// Validation errors for user input and data parsing.
#[derive(Error, Debug)]
pub enum ValidationError {
    #[error("Failed to parse number: {0}")]
    NumberParse(#[from] ParseFloatError),

    #[error("Invalid input: {0}")]
    InvalidInput(String),

    /// A built-in provider owns this code; no user-supplied code is public.
    #[error("This provider code is reserved. Choose a different code.")]
    CustomProviderCodeReserved,

    /// Provider transaction history is not ready to apply a start-date cutoff during relink.
    #[error("Broker data is still preparing for this account. Try again shortly, or clear the start date to connect now.")]
    BrokerRelinkStartDateNotReady,

    /// A crash-path request made from figures the saved retirement goal no longer gives.
    #[error("The retirement projection has changed since the page loaded")]
    RetirementProjectionChanged,

    /// Provider deletion is blocked by existing asset references.
    #[error("Change the provider for affected assets or remove their symbol mappings before deleting it.")]
    CustomProviderInUse,

    /// A save would put an alternative asset in an account.
    #[error("{}", crate::assets::ALTERNATIVE_ASSET_NOT_IN_ACCOUNT)]
    AlternativeAssetNotInAccount,

    /// An import file is an encrypted Excel workbook.
    #[error("{SPREADSHEET_PASSWORD_PROTECTED_MESSAGE}")]
    SpreadsheetPasswordProtected,

    /// An import file looks like a spreadsheet but isn't a readable .xlsx workbook.
    #[error("{SPREADSHEET_UNREADABLE_MESSAGE}")]
    SpreadsheetUnreadable,

    /// An Excel workbook has nothing on its first visible sheet, or no such sheet.
    #[error("{SPREADSHEET_EMPTY_MESSAGE}")]
    SpreadsheetEmpty,

    /// A loan action refused by the loan rules; the message is a stable code.
    #[error("{0}")]
    Loan(#[from] crate::assets::loan::LoanError),

    /// An OFX file the importer can't take; the message is fixed text.
    #[error("{0}")]
    Ofx(crate::activities::OfxRefusal),

    #[error("Required field '{0}' is missing")]
    MissingField(String),

    #[error("Failed to parse decimal number: {0}")]
    DecimalParse(#[from] rust_decimal::Error),

    #[error("Failed to parse date/time: {0}")]
    DateTimeParse(#[from] ChronoParseError),

    #[error(
        "INVALID_SNAPSHOT_DATE: {date} can't be used for account {account_id}. Supported dates are {min_date} to {max_date}. Source: {snapshot_source}."
    )]
    InvalidSnapshotDate {
        account_id: String,
        date: NaiveDate,
        min_date: NaiveDate,
        max_date: NaiveDate,
        snapshot_source: String,
    },
}

// === From implementations for common error types ===

impl From<rust_decimal::Error> for Error {
    fn from(err: rust_decimal::Error) -> Self {
        Error::Validation(ValidationError::DecimalParse(err))
    }
}

impl From<Box<dyn std::error::Error>> for Error {
    fn from(err: Box<dyn std::error::Error>) -> Self {
        Error::Validation(ValidationError::InvalidInput(err.to_string()))
    }
}

impl From<Box<dyn std::error::Error + Send + Sync>> for Error {
    fn from(err: Box<dyn std::error::Error + Send + Sync>) -> Self {
        Error::Validation(ValidationError::InvalidInput(err.to_string()))
    }
}

impl From<std::io::Error> for Error {
    fn from(err: std::io::Error) -> Self {
        Error::Validation(ValidationError::InvalidInput(err.to_string()))
    }
}

impl From<serde_json::Error> for Error {
    fn from(err: serde_json::Error) -> Self {
        Error::Validation(ValidationError::InvalidInput(err.to_string()))
    }
}

impl From<ChronoParseError> for Error {
    fn from(err: ChronoParseError) -> Self {
        Error::Validation(ValidationError::DateTimeParse(err))
    }
}

impl From<Error> for String {
    fn from(err: Error) -> Self {
        // Legacy desktop commands use String errors. Keep their transport shape,
        // but pass a stable identifier rather than internal diagnostic text.
        err.public_error().error_code
    }
}

#[cfg(test)]
mod public_error_tests {
    use super::*;

    #[test]
    fn secret_refusals_have_stable_public_codes() {
        for (error, code) in [
            (Error::SecretTooLarge, crate::secrets::SECRET_TOO_LARGE),
            (
                Error::SecretStoreUnavailable,
                crate::secrets::SECRET_STORE_UNAVAILABLE,
            ),
        ] {
            assert_eq!(error.public_error().error_code, code);
            let wrapped = anyhow::Error::new(error).context("FAKE-KEY private-credential-name");
            let public = PublicError::from_error(wrapped.as_ref());
            assert_eq!(public.error_code, code);
            assert!(!serde_json::to_string(&public).unwrap().contains("FAKE-KEY"));
        }
    }

    #[test]
    fn legacy_control_codes_discard_private_suffixes_and_reject_unknown_codes() {
        let private = "FAKE-KEY-2531 /private/portfolio.db account_balance";
        for code in [
            "BACKUP_REAUTHENTICATION_REQUIRED",
            "BACKUP_MANUAL_LIMIT",
            "PROFILE_LOCKED",
            "PROFILE_STALE",
            "PROFILE_BUSY",
            "CONNECT_REBIND_REQUIRED",
            ADDON_MANIFEST_MISSING,
            ADDON_MAIN_FILE_MISSING,
            ADDON_NEEDS_NEWER_VERSION,
            ADDON_HOST_NOT_APPROVED,
            AGENT_SCOPE_UNKNOWN,
            AGENT_SCOPE_DEPENDENCY,
            SYNC_PAIRING_SESSION_INVALID,
            SYNC_PAIRING_SESSION_EXPIRED,
            PAIRING_SESSION_EXPIRED,
            PAIRING_INVALID_CODE,
            SYNC_IDENTITY_CHANGED,
        ] {
            for message in [
                format!("{code}: {private}"),
                format!("API error (409): {code}: {private}"),
            ] {
                let public = PublicError::from_control_message(&message).unwrap();
                assert_eq!(public.error_code, code);
                assert!(!serde_json::to_string(&public).unwrap().contains("FAKE-KEY"));
            }
            assert!(
                PublicError::from_control_message(&format!("{code}_OTHER: {private}")).is_none()
            );
            assert!(PublicError::from_control_message(&format!("{private}: {code}")).is_none());
        }
    }

    #[test]
    fn actionable_custom_provider_refusals_have_public_codes() {
        for (error, code) in [
            (
                ValidationError::CustomProviderCodeReserved,
                "custom_provider_code_reserved",
            ),
            (
                ValidationError::CustomProviderInUse,
                "custom_provider_in_use",
            ),
            (
                ValidationError::RetirementProjectionChanged,
                "RETIREMENT_PROJECTION_CHANGED",
            ),
            (
                ValidationError::BrokerRelinkStartDateNotReady,
                BROKER_RELINK_START_DATE_NOT_READY,
            ),
        ] {
            assert_eq!(Error::from(error).public_error().error_code, code);
        }
    }

    #[test]
    fn public_errors_exclude_secrets_paths_and_database_details() {
        const PRIVATE: &str = "FAKE-KEY-2531 /private/portfolio.db SELECT account_balance";
        for error in [
            Error::Database(DatabaseError::QueryFailed(PRIVATE.into())),
            Error::Secret(PRIVATE.into()),
            Error::Unexpected(PRIVATE.into()),
            Error::Validation(ValidationError::InvalidInput(PRIVATE.into())),
            Error::Validation(ValidationError::MissingField(PRIVATE.into())),
            Error::ConstraintViolation(PRIVATE.into()),
        ] {
            let json = serde_json::to_string(&error.public_error()).unwrap();
            for private in PRIVATE.split_whitespace() {
                assert!(!json.contains(private), "{json}");
            }
            let legacy: String = error.into();
            assert!(!legacy.contains("FAKE-KEY"));
            assert!(!legacy.contains("/private"));
        }
        let wrapped = anyhow::Error::new(Error::Validation(ValidationError::InvalidInput(
            PRIVATE.into(),
        )))
        .context(PRIVATE);
        assert_eq!(
            PublicError::from_error(wrapped.as_ref()).error_code,
            "invalid_input"
        );
    }

    #[test]
    fn connect_api_errors_keep_subscription_plan_and_rate_limit_codes() {
        let private = "request_id=FAKE-KEY-2531 /private/portfolio.db";
        for (message, code) in [
            (
                format!("API error 403: SUBSCRIPTION_CANCELED: Subscription required ({private})"),
                Some("SUBSCRIPTION_REQUIRED"),
            ),
            (
                format!("API error (403): BACKUP_SUBSCRIPTION_REQUIRED: {private}"),
                Some("SUBSCRIPTION_REQUIRED"),
            ),
            (
                format!("API error 403: PLAN_UPGRADE_REQUIRED: Upgrade ({private})"),
                Some("PLAN_UPGRADE_REQUIRED"),
            ),
            (format!("API error 429 ({private})"), Some("RATE_LIMITED")),
            (
                format!("API error 429: RATE_LIMITED: Too many requests ({private})"),
                Some("RATE_LIMITED"),
            ),
            (format!("API error (429): {private}"), Some("RATE_LIMITED")),
            (format!("API error 403: SUBSCRIPTION_: {private}"), None),
            (
                format!("API error 403: SUBSCRIPTION_canceled: {private}"),
                None,
            ),
            (format!("API error 401: UNAUTHORIZED: {private}"), None),
            (format!("API error 4290: {private}"), None),
            (format!("{private}: API error 429"), None),
        ] {
            let public = PublicError::from_control_message(&message);
            assert_eq!(
                public.as_ref().map(|public| public.error_code.as_str()),
                code,
                "{message}"
            );
            assert!(!serde_json::to_string(&public).unwrap().contains("FAKE-KEY"));
        }
    }

    #[test]
    fn a_missing_quote_currency_keeps_its_public_code() {
        let public = Error::Activity(ActivityError::InvalidData(
            QUOTE_CURRENCY_REQUIRED_MESSAGE.to_string(),
        ))
        .public_error();
        assert_eq!(public.error_code, "QUOTE_CURRENCY_REQUIRED");

        // Other invalid activity data stays generic.
        let other = Error::Activity(ActivityError::InvalidData(format!(
            "{QUOTE_CURRENCY_REQUIRED_MESSAGE} FAKE-KEY-2531"
        )))
        .public_error();
        assert_eq!(other.error_code, "internal_error");
        assert!(!serde_json::to_string(&other).unwrap().contains("FAKE-KEY"));
    }

    #[test]
    fn a_duplicate_activity_has_its_own_public_code_without_the_existing_id() {
        for existing_activity_id in [Some("FAKE-KEY-2531".to_string()), None] {
            let error = Error::Activity(ActivityError::Duplicate {
                existing_activity_id,
            });
            let public = error.public_error();
            assert_eq!(public.error_code, "DUPLICATE_ACTIVITY");
            assert!(!serde_json::to_string(&public).unwrap().contains("FAKE-KEY"));
            // Desktop commands that return String errors pass the code.
            assert_eq!(String::from(error), "DUPLICATE_ACTIVITY");
        }
    }

    #[test]
    fn asset_identity_conflict_keeps_its_public_code_without_details() {
        let public = Error::ConstraintViolation(format!(
            "{ASSET_IDENTITY_CONFLICT_PREFIX} FAKE-KEY-2531 /private/portfolio.db"
        ))
        .public_error();
        assert_eq!(public.error_code, "ASSET_IDENTITY_CONFLICT");
        let json = serde_json::to_string(&public).unwrap();
        assert!(
            !json.contains("FAKE-KEY") && !json.contains("/private"),
            "{json}"
        );

        // Only the leading code counts; other constraint failures stay generic.
        let other = Error::ConstraintViolation("UNIQUE failed: ASSET_IDENTITY_CONFLICT:".into());
        assert_eq!(other.public_error().error_code, "conflict");
    }

    #[test]
    fn public_errors_explain_an_alternative_asset_refusal() {
        let error = Error::Validation(ValidationError::AlternativeAssetNotInAccount).public_error();
        assert_eq!(error.error_code, "ALTERNATIVE_ASSET_NOT_IN_ACCOUNT");
        assert_eq!(
            error.message,
            crate::assets::ALTERNATIVE_ASSET_NOT_IN_ACCOUNT
        );
        // Desktop commands that return String errors pass the code.
        assert_eq!(
            String::from(Error::Validation(
                ValidationError::AlternativeAssetNotInAccount
            )),
            "ALTERNATIVE_ASSET_NOT_IN_ACCOUNT"
        );
    }

    #[test]
    fn public_errors_explain_an_ofx_refusal() {
        let error = Error::from(crate::activities::OfxRefusal::InvestmentStatement).public_error();
        assert_eq!(error.error_code, "OFX_INVESTMENT_STATEMENT");
        assert!(error.message.contains("investment statement"));
        // Desktop commands that return String errors pass the code.
        assert_eq!(
            String::from(Error::from(
                crate::activities::OfxRefusal::InvestmentStatement
            )),
            "OFX_INVESTMENT_STATEMENT"
        );
    }

    #[test]
    fn public_errors_preserve_typed_loan_refusals() {
        let error = Error::from(crate::assets::loan::LoanError::EventChanged).public_error();
        assert_eq!(error.error_code, "LOAN_EVENT_CHANGED");
        assert_eq!(error.message, "LOAN_EVENT_CHANGED");
    }

    #[test]
    fn device_limit_exceeded_keeps_its_public_code_without_leaking_details() {
        let public = PublicError::from_control_message(
            "API error (403): DEVICE_LIMIT_EXCEEDED: max 6 devices for user FAKE-KEY-999",
        )
        .expect("DEVICE_LIMIT_EXCEEDED should map to a public error");
        assert_eq!(public.error_code, "DEVICE_LIMIT_EXCEEDED");
        let json = serde_json::to_string(&public).unwrap();
        assert!(!json.contains("FAKE-KEY"), "{json}");
    }
}
