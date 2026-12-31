//! Portfolio snapshot domain models.

use chrono::{NaiveDate, NaiveDateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sha2::Digest;
use std::collections::HashMap;
use uuid::Uuid;

use super::Position;

/// Source of a snapshot - how it was created.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SnapshotSource {
    /// Calculated from transaction history
    #[default]
    Calculated,
    /// Manually entered by user
    ManualEntry,
    /// Imported from broker connection
    BrokerImported,
    /// Imported from CSV file
    CsvImport,
}

/// Lightweight snapshot metadata used by listing and remediation flows.
///
/// `snapshot_date` and `source` intentionally remain raw strings so a corrupt
/// stored row can still be inspected and deleted without deserializing it as a
/// valid portfolio snapshot.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotMetadata {
    pub id: String,
    pub account_id: String,
    pub snapshot_date: String,
    pub source: String,
    pub position_count: usize,
    pub cash_currency_count: usize,
    pub cash_total_account_currency: String,
}

/// A stored snapshot's identity, date and source, without its holdings.
///
/// The date and source stay raw for the same reason as in [`SnapshotMetadata`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotDateRecord {
    pub id: String,
    pub snapshot_date: String,
    pub source: String,
}

impl From<SnapshotMetadata> for SnapshotDateRecord {
    fn from(metadata: SnapshotMetadata) -> Self {
        Self {
            id: metadata.id,
            snapshot_date: metadata.snapshot_date,
            source: metadata.source,
        }
    }
}

impl From<&AccountStateSnapshot> for SnapshotMetadata {
    fn from(snapshot: &AccountStateSnapshot) -> Self {
        Self {
            id: snapshot.id.clone(),
            account_id: snapshot.account_id.clone(),
            snapshot_date: snapshot.snapshot_date.format("%Y-%m-%d").to_string(),
            source: snapshot.source.as_str().to_string(),
            position_count: snapshot.positions.len(),
            cash_currency_count: snapshot.cash_balances.len(),
            cash_total_account_currency: snapshot.cash_total_account_currency.to_string(),
        }
    }
}

impl SnapshotSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            SnapshotSource::Calculated => "CALCULATED",
            SnapshotSource::ManualEntry => "MANUAL_ENTRY",
            SnapshotSource::BrokerImported => "BROKER_IMPORTED",
            SnapshotSource::CsvImport => "CSV_IMPORT",
        }
    }
}

/// Represents a warning that occurred during holdings calculation.
/// These are non-fatal issues where calculation continued but with potential data quality concerns.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HoldingsCalculationWarning {
    pub activity_id: String,
    pub account_id: String,
    pub date: NaiveDate,
    pub message: String,
}

impl std::fmt::Display for HoldingsCalculationWarning {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Activity {} (account: {}, date: {}): {}",
            self.activity_id, self.account_id, self.date, self.message
        )
    }
}

/// Result of holdings calculation containing both the snapshot and any warnings.
/// The snapshot is always returned (even on partial failures), but warnings indicate
/// which activities could not be processed correctly.
#[derive(Debug, Clone)]
pub struct HoldingsCalculationResult {
    pub snapshot: AccountStateSnapshot,
    pub warnings: Vec<HoldingsCalculationWarning>,
}

impl HoldingsCalculationResult {
    pub fn new(snapshot: AccountStateSnapshot) -> Self {
        Self {
            snapshot,
            warnings: Vec::new(),
        }
    }

    pub fn with_warnings(
        snapshot: AccountStateSnapshot,
        warnings: Vec<HoldingsCalculationWarning>,
    ) -> Self {
        Self { snapshot, warnings }
    }

    pub fn has_warnings(&self) -> bool {
        !self.warnings.is_empty()
    }
}

/// Represents the comprehensive state of an account at the close of a specific day.
/// This becomes the primary data structure stored and retrieved by the ValuationRepository.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AccountStateSnapshot {
    pub id: String, // Stable UUID derived from (account_id, snapshot_date)
    pub account_id: String,
    pub snapshot_date: NaiveDate,
    pub currency: String, // Account's reporting currency
    /// Currency used for the precomputed base amounts. Absent on legacy or observed snapshots.
    #[serde(default)]
    pub base_currency: Option<String>,

    // --- Core State ---
    // Use the detailed Position struct for accuracy, including lots.
    #[serde(default)]
    pub positions: HashMap<String, Position>, // asset_id -> Position (holds quantity, lots, cost basis info)

    #[serde(default)]
    pub cash_balances: HashMap<String, Decimal>, // currency -> amount

    // --- Calculated Aggregates (Account Currency) ---
    #[serde(default)]
    pub cost_basis: Decimal, // Historical book cost of all positions in account currency
    #[serde(default)]
    pub net_contribution: Decimal, // Cumulative net deposits in account currency
    #[serde(default)]
    pub net_contribution_base: Decimal, // portfolio base currency

    /// Cached total of all cash balances converted to account currency.
    /// Computed once at end of daily holdings calculation.
    #[serde(default)]
    pub cash_total_account_currency: Decimal,

    /// Cached total of all cash balances converted to base currency.
    /// Computed once at end of daily holdings calculation.
    #[serde(default)]
    pub cash_total_base_currency: Decimal,

    pub calculated_at: NaiveDateTime, // When this snapshot was generated

    /// Source of this snapshot (how it was created)
    #[serde(default)]
    pub source: SnapshotSource,
}

impl Default for AccountStateSnapshot {
    fn default() -> Self {
        AccountStateSnapshot {
            id: String::new(),
            account_id: String::new(),
            snapshot_date: NaiveDate::from_ymd_opt(1970, 1, 1).expect("1970-01-01 is a valid date"),
            currency: String::new(),
            positions: HashMap::new(),
            cash_balances: HashMap::new(),
            cost_basis: Decimal::ZERO,
            net_contribution: Decimal::ZERO,
            net_contribution_base: Decimal::ZERO,
            cash_total_account_currency: Decimal::ZERO,
            cash_total_base_currency: Decimal::ZERO,
            base_currency: None,
            calculated_at: Utc::now().naive_utc(),
            source: SnapshotSource::default(),
        }
    }
}

impl AccountStateSnapshot {
    /// Returns a stable UUID for a snapshot identity (account_id + snapshot_date).
    pub fn stable_id(account_id: &str, snapshot_date: NaiveDate) -> String {
        Self::id_in_namespace("wealthfolio:snapshot", account_id, snapshot_date)
    }

    /// Derived rows must never replace a user's observation for the same date.
    pub fn calculated_id(account_id: &str, snapshot_date: NaiveDate) -> String {
        Self::id_in_namespace("wealthfolio:calculated-snapshot", account_id, snapshot_date)
    }

    fn id_in_namespace(namespace: &str, account_id: &str, snapshot_date: NaiveDate) -> String {
        // Derive a deterministic UUID from account/date so upserts target the same row.
        let name = format!(
            "{}:{}:{}",
            namespace,
            account_id,
            snapshot_date.format("%Y-%m-%d")
        );
        let digest = sha2::Sha256::digest(name.as_bytes());
        let mut bytes = [0u8; 16];
        bytes.copy_from_slice(&digest[..16]);
        // RFC4122 variant + version 5 bit layout.
        bytes[6] = (bytes[6] & 0x0f) | 0x50;
        bytes[8] = (bytes[8] & 0x3f) | 0x80;
        Uuid::from_bytes(bytes).to_string()
    }

    /// Compares the core content of two snapshots (positions and cash_balances).
    /// Returns true if the holdings are effectively the same, ignoring metadata
    /// like id, snapshot_date, calculated_at, source, etc.
    ///
    /// For positions, compares: asset_id, quantity, average_cost, total_cost_basis,
    /// currency, and contract_multiplier.
    /// Ignores: lots, timestamps, inception_date.
    pub fn is_content_equal(&self, other: &Self) -> bool {
        // Compare cash balances
        if self.cash_balances != other.cash_balances {
            return false;
        }

        // Compare positions count
        if self.positions.len() != other.positions.len() {
            return false;
        }

        // Compare each position by key fields
        for (asset_id, pos) in &self.positions {
            match other.positions.get(asset_id) {
                None => return false,
                Some(other_pos) => {
                    if !Self::positions_equal(pos, other_pos) {
                        return false;
                    }
                }
            }
        }

        true
    }

    /// Compares two positions by their essential financial fields.
    /// Ignores lots, timestamps, and other metadata.
    fn positions_equal(a: &Position, b: &Position) -> bool {
        a.asset_id == b.asset_id
            && a.quantity == b.quantity
            && a.average_cost == b.average_cost
            && a.total_cost_basis == b.total_cost_basis
            && a.currency == b.currency
            && a.contract_multiplier == b.contract_multiplier
    }
}
