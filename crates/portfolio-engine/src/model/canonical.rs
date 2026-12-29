//! Canonical (typed, ordered, validated) facts produced by `normalize`.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::policy::{CostBasisMethod, Policy};
use super::scalar::{AccountId, ActivityId, AssetId, Currency};

/// Facts as `normalize` validated and ordered them: the only way to build
/// one, so every later stage can rely on its invariants (known accounts,
/// the total order, resolved pairs, one observation per key and day).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CanonicalFacts {
    pub(crate) policy: Policy,
    pub(crate) accounts: BTreeMap<AccountId, AccountFacts>,
    pub(crate) assets: BTreeMap<AssetId, AssetFacts>,
    /// Posted activities in the total order (local date, timestamp,
    /// same-instant rank, created_at, id).
    pub(crate) activities: Vec<Activity>,
    pub(crate) transfer_pairs: TransferPairs,
    /// Conversion pairs by `source_group_id`, and the rows refused (rules R7.5).
    pub(crate) conversions: Conversions,
    pub(crate) quotes: Vec<QuoteObservation>,
    pub(crate) fx_rates: Vec<FxObservation>,
    pub(crate) observed_snapshots: Vec<ObservedSnapshot>,
}

impl CanonicalFacts {
    pub fn policy(&self) -> &Policy {
        &self.policy
    }

    pub fn accounts(&self) -> &BTreeMap<AccountId, AccountFacts> {
        &self.accounts
    }

    pub fn assets(&self) -> &BTreeMap<AssetId, AssetFacts> {
        &self.assets
    }

    /// Posted activities in the total order (local date, timestamp,
    /// same-instant rank, created_at, id).
    pub fn activities(&self) -> &[Activity] {
        &self.activities
    }

    pub fn transfer_pairs(&self) -> &TransferPairs {
        &self.transfer_pairs
    }

    pub fn conversions(&self) -> &Conversions {
        &self.conversions
    }

    pub fn quotes(&self) -> &[QuoteObservation] {
        &self.quotes
    }

    pub fn fx_rates(&self) -> &[FxObservation] {
        &self.fx_rates
    }

    pub fn observed_snapshots(&self) -> &[ObservedSnapshot] {
        &self.observed_snapshots
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AccountKind {
    Securities,
    Cash,
    CreditCard,
    Cryptocurrency,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TrackingMode {
    Transactions,
    Holdings,
    NotSet,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AccountFacts {
    pub id: AccountId,
    pub currency: Currency,
    pub kind: AccountKind,
    pub tracking: TrackingMode,
    pub archived: bool,
    /// How its disposals choose the lots they relieve (rules §7).
    pub cost_basis_method: CostBasisMethod,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssetFacts {
    pub id: AssetId,
    /// May be a minor-unit code (`GBp`); the policy table normalizes it.
    /// `None` when the asset row carries no currency: positions then take
    /// the currency of the activity that opens them, never a default.
    pub quote_currency: Option<Currency>,
    /// Alternative assets (property, vehicles, …) are net-worth only.
    pub alternative: bool,
    #[serde(with = "crate::model::decimal_serde")]
    pub contract_multiplier: Decimal,
    /// Options and equity-like assets may carry negative (short) lots.
    pub allows_negative_lots: bool,
    /// Equity-like assets need explicit POSITION_OPEN/CLOSE intent to go short.
    pub requires_explicit_short_intent: bool,
    /// Whether the asset is an option contract, as its instrument type says.
    #[serde(default)]
    pub instrument: InstrumentClass,
    /// An option contract's last day; a week after it a position still held is
    /// worth nothing.
    #[serde(default)]
    pub option_expiration: Option<chrono::NaiveDate>,
}

impl AssetFacts {
    /// Facts assumed for an asset the request did not include (legacy: the
    /// activity currency, multiplier 1, not shortable).
    pub fn fallback(id: AssetId, currency: Currency) -> Self {
        Self {
            id,
            quote_currency: Some(currency),
            alternative: false,
            contract_multiplier: Decimal::ONE,
            allows_negative_lots: false,
            requires_explicit_short_intent: false,
            instrument: InstrumentClass::Untyped,
            option_expiration: None,
        }
    }
}

/// What an asset's instrument type says about it, for the rules that apply
/// only to option contracts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum InstrumentClass {
    /// An option contract.
    Option,
    /// A typed instrument that is not an option (equity, bond, crypto, ...).
    NotOption,
    /// No instrument type: a legacy or custom asset that may be either.
    #[default]
    Untyped,
}

/// The closed vocabulary of 14 activity types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ActivityKind {
    Buy,
    Sell,
    Dividend,
    Interest,
    Deposit,
    Withdrawal,
    TransferIn,
    TransferOut,
    Fee,
    Tax,
    Split,
    Credit,
    Adjustment,
    Unknown,
}

impl ActivityKind {
    pub fn parse(raw: &str) -> Option<Self> {
        Some(match raw.trim() {
            "BUY" => Self::Buy,
            "SELL" => Self::Sell,
            "DIVIDEND" => Self::Dividend,
            "INTEREST" => Self::Interest,
            "DEPOSIT" => Self::Deposit,
            "WITHDRAWAL" => Self::Withdrawal,
            "TRANSFER_IN" => Self::TransferIn,
            "TRANSFER_OUT" => Self::TransferOut,
            "FEE" => Self::Fee,
            "TAX" => Self::Tax,
            "SPLIT" => Self::Split,
            "CREDIT" => Self::Credit,
            "ADJUSTMENT" => Self::Adjustment,
            "UNKNOWN" => Self::Unknown,
            _ => return None,
        })
    }

    pub fn is_transfer(self) -> bool {
        matches!(self, Self::TransferIn | Self::TransferOut)
    }
}

/// The 15 canonical subtypes (broker aliases collapse onto these).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Subtype {
    Drip,
    StakingReward,
    DividendInKind,
    Bonus,
    Rebate,
    Refund,
    Reimbursement,
    OptionExpiry,
    /// On an ADJUSTMENT: a contract exercised or assigned. Without cash it
    /// closes the contract as an expiry does; the shares are their own trade.
    OptionExercise,
    PositionOpen,
    PositionClose,
    /// Capital paid back, not income: on a DIVIDEND or an ADJUSTMENT, lowers
    /// the asset's cost basis (rules R7.4).
    ReturnOfCapital,
    /// On an ADJUSTMENT: a taxable distribution reinvested without new
    /// units, which raises the asset's cost basis (rules R7.4).
    NotionalDistribution,
    /// On an ADJUSTMENT: the asset and units that leave in a conversion
    /// (rules R7.5).
    ConversionOut,
    /// On an ADJUSTMENT: the asset and units that arrive in a conversion.
    ConversionIn,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Activity {
    pub id: ActivityId,
    pub account: AccountId,
    pub asset: Option<AssetId>,
    /// Effective kind (`activity_type_override` wins).
    pub kind: ActivityKind,
    pub subtype: Option<Subtype>,
    /// User-local business date (policy timezone), computed once.
    pub date: NaiveDate,
    pub timestamp: DateTime<Utc>,
    /// Same-instant tiebreaker after type rank (insertion order), then the id.
    pub created_at: DateTime<Utc>,
    /// Magnitudes: direction comes solely from the kind.
    #[serde(with = "crate::model::decimal_serde")]
    pub quantity: Decimal,
    #[serde(with = "crate::model::decimal_serde")]
    pub unit_price: Decimal,
    /// Stored final cash magnitude; `None` books zero cash.
    #[serde(default, with = "crate::model::decimal_serde::option")]
    pub amount: Option<Decimal>,
    #[serde(with = "crate::model::decimal_serde")]
    pub fee: Decimal,
    #[serde(with = "crate::model::decimal_serde")]
    pub tax: Decimal,
    pub currency: Currency,
    /// Activity → account currency rate supplied with the row (positive).
    #[serde(default, with = "crate::model::decimal_serde::option")]
    pub fx_rate: Option<Decimal>,
    pub source_group_id: Option<String>,
    /// `metadata.flow.is_external` when present.
    pub external_transfer: Option<bool>,
    /// Transfer of a non-cash asset (cash placeholders count as cash).
    pub is_security_transfer: bool,
    /// Provenance used to rank competing split rows (`resolve_surfaces`).
    pub source_system: Option<String>,
    pub is_user_modified: bool,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TransferPair {
    pub group_id: String,
    pub transfer_out: ActivityId,
    pub transfer_in: ActivityId,
    pub out_account: AccountId,
    pub in_account: AccountId,
    pub security: bool,
    /// A same-account cash FX conversion whose legs are both explicitly
    /// internal: the money only changes currency, so neither leg moves net
    /// contribution.
    #[serde(default)]
    pub contribution_neutral: bool,
}

impl TransferPair {
    pub fn counterparty(&self, activity: &ActivityId) -> Option<&AccountId> {
        if *activity == self.transfer_in {
            Some(&self.out_account)
        } else if *activity == self.transfer_out {
            Some(&self.in_account)
        } else {
            None
        }
    }
}

/// Resolved transfer pairs keyed by `source_group_id`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TransferPairs {
    pub(crate) by_group: BTreeMap<String, TransferPair>,
    group_by_activity: BTreeMap<ActivityId, String>,
    /// Legs of a valid pair that is not resolved yet because at least one of
    /// them is pending.
    #[serde(default)]
    pub(crate) settling: BTreeSet<ActivityId>,
}

impl TransferPairs {
    /// Resolved pairs in group order.
    pub fn iter(&self) -> impl Iterator<Item = &TransferPair> {
        self.by_group.values()
    }

    pub(crate) fn insert(&mut self, pair: TransferPair) {
        self.group_by_activity
            .insert(pair.transfer_in.clone(), pair.group_id.clone());
        self.group_by_activity
            .insert(pair.transfer_out.clone(), pair.group_id.clone());
        self.by_group.insert(pair.group_id.clone(), pair);
    }

    pub fn pair_for(&self, activity: &ActivityId) -> Option<&TransferPair> {
        self.group_by_activity
            .get(activity)
            .and_then(|group| self.by_group.get(group))
    }

    /// Whether this leg's counterpart is known but not posted yet.
    pub(crate) fn is_settling(&self, activity: &ActivityId) -> bool {
        self.settling.contains(activity)
    }
}

/// A conversion (rules R7.5): two posted rows of one account and day,
/// folded as one event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConversionPair {
    pub group_id: String,
    /// The `CONVERSION_OUT` row.
    pub out_activity: ActivityId,
    /// The `CONVERSION_IN` row.
    pub in_activity: ActivityId,
    pub account: AccountId,
}

/// Resolved conversions, keyed by either row.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Conversions {
    pairs: Vec<ConversionPair>,
    pair_by_activity: BTreeMap<ActivityId, usize>,
    /// Conversion rows rejected before the fold, with why.
    rejected: BTreeMap<ActivityId, String>,
}

impl Conversions {
    pub(crate) fn insert(&mut self, pair: ConversionPair) {
        let index = self.pairs.len();
        self.pair_by_activity
            .insert(pair.out_activity.clone(), index);
        self.pair_by_activity
            .insert(pair.in_activity.clone(), index);
        self.pairs.push(pair);
    }

    pub(crate) fn reject(&mut self, activity: ActivityId, reason: String) {
        self.rejected.entry(activity).or_insert(reason);
    }

    /// Pairs in group order.
    pub fn iter(&self) -> impl Iterator<Item = &ConversionPair> {
        self.pairs.iter()
    }

    pub fn pair_for(&self, activity: &ActivityId) -> Option<&ConversionPair> {
        self.pair_by_activity
            .get(activity)
            .and_then(|index| self.pairs.get(*index))
    }

    /// Why a conversion row is rejected before the fold, if it is.
    pub fn rejection(&self, activity: &ActivityId) -> Option<&str> {
        self.rejected.get(activity).map(String::as_str)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuoteObservation {
    pub asset: AssetId,
    pub day: NaiveDate,
    #[serde(with = "crate::model::decimal_serde")]
    pub close: Decimal,
    pub currency: Currency,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FxObservation {
    pub from: Currency,
    pub to: Currency,
    pub day: NaiveDate,
    #[serde(with = "crate::model::decimal_serde")]
    pub rate: Decimal,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ObservedSnapshot {
    pub account: AccountId,
    pub date: NaiveDate,
    pub positions: BTreeMap<AssetId, ObservedPosition>,
    #[serde(default, with = "crate::model::decimal_serde::map")]
    pub cash: BTreeMap<Currency, Decimal>,
    #[serde(with = "crate::model::decimal_serde")]
    pub cost_basis: Decimal,
    #[serde(with = "crate::model::decimal_serde")]
    pub net_contribution: Decimal,
    #[serde(with = "crate::model::decimal_serde")]
    pub net_contribution_base: Decimal,
    #[serde(with = "crate::model::decimal_serde")]
    pub cash_total_account_currency: Decimal,
    #[serde(with = "crate::model::decimal_serde")]
    pub cash_total_base_currency: Decimal,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ObservedPosition {
    /// Stored position currency; `None` means the asset's quote currency.
    #[serde(default)]
    pub currency: Option<Currency>,
    #[serde(with = "crate::model::decimal_serde")]
    pub quantity: Decimal,
    #[serde(with = "crate::model::decimal_serde")]
    pub average_cost: Decimal,
    #[serde(with = "crate::model::decimal_serde")]
    pub total_cost_basis: Decimal,
    #[serde(default, with = "crate::model::decimal_serde::option")]
    pub cost_basis_account: Option<Decimal>,
    #[serde(default, with = "crate::model::decimal_serde::option")]
    pub cost_basis_base: Option<Decimal>,
}
