//! # Trade-total ownership (the policy table)
//!
//! One table governs who owns a BUY/SELL `amount`, when the backend derives
//! it, when the confidence flag applies, and when an attestation
//! (`needs_review: Some(false)`) is honored. Every writer surface implements
//! exactly one row - adding a surface means filling in a row first, not
//! copying the nearest surface's code.
//!
//! | Source | `amount` supplied | Backend derives when | Mismatch flags review? | Attestation honored |
//! |---|---|---|---|---|
//! | Form create (desktop/mobile) | only if the user typed it | absent | no - every form save attests (the whole form is on screen) | yes - every submission |
//! | Form edit | stored total re-sent (custom) or `null` (calculated) | explicit `null` clear, or economics changed with no amount | no - form saves attest; Draft edits are stripped and keep flagging | yes - every submission except Draft edits |
//! | Grid | only when `_amountEdited` this session | economics cell edited (amount omitted) | yes; silently replacing a custom total always flags | yes (`_amountEdited`, non-Draft) |
//! | AI confirm / batch / MCP commit | only if the user stated it (drafts never synthesize a total) | absent | no - attested by product decision (review is for imports/sync) | yes |
//! | MCP update (as the grid) | only when the row states it | economics changed with no amount | yes; silently replacing a custom total always flags | yes (amount stated, non-Draft) |
//! | CSV import (`ImportApply`) | from the file | absent | yes | no |
//! | Broker sync (`Sync`) | from the provider | absent | yes; a gross-matching total converts to final | no |
//! | Migration (one-shot) | preserved, or derived under LEGACY semantics | reliable legacy inputs only | per legacy-shape rules in `activity_cash_migration` | n/a |
//!
//! Invariants every row obeys:
//! - An attested amount is never mutated: exact-final canonicalization aside,
//!   no rewrite and no gross-to-final conversion.
//! - A patch that changes neither the amount nor the economics never changes
//!   review state. A currency-only edit is deliberately not an economics
//!   change: it is a label correction on real data, and re-deriving from
//!   qty x price would replace an already-correct total. The same holds for
//!   a listing correction - another exchange or crypto quote currency for
//!   the same symbol and instrument type: the row moves to that asset and
//!   keeps its total.
//! - `unit_price`, `amount`, `fee`, and `tax` are all denominated in the
//!   activity currency. The asset quote currency belongs to market valuation,
//!   not transaction arithmetic; only the resolved asset multiplier affects
//!   qty x price. FX converts the resolved activity-currency cash effect into
//!   account currency later when required.
//! - The resolved asset owns the unit multiplier on every read path. Activity
//!   metadata can seed a newly created asset, but does not override it later.
//! - Drafts stay in the review queue until explicitly approved and posted.

use chrono::{DateTime, Duration, NaiveDate, NaiveTime, TimeZone, Utc};
use chrono_tz::Tz;
use log::debug;
use rust_decimal::{Decimal, RoundingStrategy};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, RwLock};

use crate::accounts::{account_types, is_liability_account_type, Account, AccountServiceTrait};
use crate::activities::activities_constants::{
    classify_import_activity, is_cash_symbol, is_garbage_symbol, is_securities_transfer,
    requires_final_cash_amount, requires_symbol, ImportSymbolDisposition,
    ACTIVITY_SUBTYPE_CONVERSION_IN, ACTIVITY_SUBTYPE_CONVERSION_OUT,
    ACTIVITY_SUBTYPE_NOTIONAL_DISTRIBUTION, ACTIVITY_SUBTYPE_OPTION_EXPIRY,
    ACTIVITY_SUBTYPE_RETURN_OF_CAPITAL, ACTIVITY_TYPE_ADJUSTMENT, ACTIVITY_TYPE_BUY,
    ACTIVITY_TYPE_CREDIT, ACTIVITY_TYPE_DEPOSIT, ACTIVITY_TYPE_FEE, ACTIVITY_TYPE_INTEREST,
    ACTIVITY_TYPE_SELL, ACTIVITY_TYPE_SPLIT, ACTIVITY_TYPE_TAX, ACTIVITY_TYPE_TRANSFER_IN,
    ACTIVITY_TYPE_TRANSFER_OUT, ACTIVITY_TYPE_WITHDRAWAL, BROKER_SYMBOL_METADATA_KEY,
    BROKER_SYMBOL_TYPE_CODE_KEY, PRICE_BEARING_ACTIVITY_TYPES,
};
use crate::activities::activities_errors::ActivityError;
use crate::activities::activities_model::*;
use crate::activities::activity_days::{
    activity_day, could_start_elsewhere, has_no_time, holds_two_local_days, local_day_key_date,
    match_days, other_utc_day, was_stored_on, DayMatch,
};
use crate::activities::cash_balances::{
    running_cash_balances, shows_cash_balance, shows_running_cash_balance, ActivityCashBalance,
    CashLedgerActivity,
};
use crate::activities::charges::{
    check_import_charges, normalize_charges, without_charges, CHARGES_METADATA_KEY,
};
use crate::activities::csv_parser::{self, ParseConfig, ParsedStatement};
use crate::activities::idempotency::{
    compute_activity_idempotency_key, compute_idempotency_key,
    compute_source_record_idempotency_key, idempotency_activity_type, idempotency_text,
    IdempotencyText,
};
use crate::activities::{
    is_conversion_row, ActivityRepositoryTrait, ActivityServiceTrait, ConversionPair,
    ConversionPairResolution, TransferLinkState, TransferPair, TransferPairResolution,
};
use crate::activities::{
    ImportRun, ImportRunMode, ImportRunRepositoryTrait, ImportRunSummary, ImportRunType, ReviewMode,
};
use crate::assets::loan::LOAN_PAYMENT_TAG_KEY;
use crate::assets::{
    canonicalize_market_identity, normalize_quote_ccy_code, parse_crypto_pair_symbol,
    parse_symbol_with_known_exchange, resolve_bond_aliases, resolve_import_quote_ccy_precedence,
    resolve_quote_ccy_precedence, Asset, AssetKind,
    AssetResolutionInput as ImportAssetResolutionInput, AssetServiceTrait, AssetSpec,
    InstrumentType, QuoteCcyResolutionSource, QuoteMode,
};
use crate::errors::{DatabaseError, Error};
use crate::events::{DomainEvent, DomainEventSink, NoOpDomainEventSink};
use crate::fx::currency::{
    currency_fraction_digits, get_normalization_rule, normalize_amount, resolve_currency,
};
use crate::fx::FxServiceTrait;
use crate::portfolio::economic_events::{ActivityCashInputs, ActivityEconomicsResolver};
use crate::portfolio::valuation::{DailyCashBalance, ValuationRepositoryTrait, ValuationStatus};
use crate::quotes::constants::DATA_SOURCE_MANUAL;
use crate::quotes::{Quote, QuoteServiceTrait};
use crate::utils::time_utils::{
    activity_date_in_tz, calendar_day_instant, parse_user_timezone_or_default,
};
use crate::Result;
use log::warn;

/// Cache key: (symbol, exchange_mic, instrument_type) → provider quote currency
type QuoteCcyCache = HashMap<(String, Option<String>, Option<String>), Option<String>>;
/// Cache key: (symbol, activity currency, ISIN) → symbol resolution result
type SymbolResolutionKey = (String, String, Option<String>);
use uuid::Uuid;
use wealthfolio_market_data::{canonicalize_exchange_mic, mic_to_currency};

/// The stored assets, read once for a batch of activities and looked up for
/// each row, so a page of broker activities doesn't list the table per row.
struct StoredAssetIndex {
    assets: Vec<Asset>,
    by_instrument_key: HashMap<String, usize>,
    by_symbol: HashMap<String, Vec<usize>>,
}

impl StoredAssetIndex {
    fn new(assets: Vec<Asset>) -> Self {
        let mut by_instrument_key = HashMap::new();
        let mut by_symbol: HashMap<String, Vec<usize>> = HashMap::new();
        for (idx, asset) in assets.iter().enumerate() {
            if let Some(key) = &asset.instrument_key {
                by_instrument_key.entry(key.clone()).or_insert(idx);
            }
            if let Some(symbol) = &asset.instrument_symbol {
                by_symbol
                    .entry(symbol.trim().to_uppercase())
                    .or_default()
                    .push(idx);
            }
        }
        Self {
            assets,
            by_instrument_key,
            by_symbol,
        }
    }

    /// The first stored asset with this instrument key.
    fn with_instrument_key(&self, key: &str) -> Option<&Asset> {
        self.by_instrument_key
            .get(key)
            .and_then(|idx| self.assets.get(*idx))
    }

    /// Stored assets whose symbol is `symbol`, ignoring case and surrounding
    /// spaces, in stored order.
    fn with_symbol(&self, symbol: &str) -> impl Iterator<Item = &Asset> {
        self.by_symbol
            .get(&symbol.trim().to_uppercase())
            .into_iter()
            .flatten()
            .filter_map(|idx| self.assets.get(*idx))
    }
}

/// A complete trade is identified by quantity and unit price. Its final cash
/// amount is derived accounting data and may legitimately change when charges
/// are corrected, so it must not create a different duplicate fingerprint.
fn normalize_isin_key(isin: Option<&str>) -> Option<String> {
    isin.map(str::trim)
        .filter(|isin| !isin.is_empty())
        .map(|isin| isin.to_uppercase())
}

fn normalize_import_resolution_key_part(value: Option<&str>) -> String {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_uppercase)
        .unwrap_or_default()
}

fn import_asset_resolution_key(activity: &ActivityImport, activity_currency: &str) -> String {
    [
        activity.symbol.trim().to_uppercase(),
        activity_currency.trim().to_uppercase(),
        normalize_isin_key(activity.isin.as_deref()).unwrap_or_default(),
        normalize_import_resolution_key_part(activity.exchange_mic.as_deref()),
        normalize_import_resolution_key_part(activity.quote_ccy.as_deref()),
        normalize_import_resolution_key_part(activity.instrument_type.as_deref()),
        normalize_import_resolution_key_part(activity.quote_mode.as_deref()),
        normalize_import_resolution_key_part(activity.provider_id.as_deref()),
        normalize_import_resolution_key_part(activity.provider_symbol.as_deref()),
    ]
    .join("::")
}

/// What an update makes of a transfer leg when it turns it into a securities
/// transfer: its direction, the security and the quantity moved.
struct SecuritiesTransferLeg {
    account_id: String,
    activity_type: String,
    asset: String,
    quantity: Decimal,
}

impl SecuritiesTransferLeg {
    fn from_update(update: &ActivityUpdate) -> Option<Self> {
        let asset_input = update.asset.as_ref()?;
        let asset = asset_input
            .id
            .as_deref()
            .or(asset_input.symbol.as_deref())
            .map(str::trim)
            .filter(|asset| !asset.is_empty())?;
        if !is_securities_transfer(&update.activity_type, Some(asset)) {
            return None;
        }
        let quantity = update
            .quantity
            .flatten()
            .filter(|quantity| !quantity.is_zero())?;
        Some(Self {
            account_id: update.account_id.clone(),
            activity_type: update.activity_type.clone(),
            asset: asset.to_uppercase(),
            quantity: quantity.abs(),
        })
    }

    /// Whether the two legs are the opposite sides of one securities transfer.
    fn pairs_with(&self, other: &Self) -> bool {
        self.account_id != other.account_id
            && self.activity_type != other.activity_type
            && self.asset == other.asset
            && self.quantity == other.quantity
    }
}

struct InternalPairValues {
    source_amount: Decimal,
    destination_amount: Decimal,
    source_currency: String,
    destination_currency: String,
}

/// What converting a deposit or withdrawal writes: rows to retype and, when the
/// other side is new, the leg to create.
struct ConversionPlan {
    source: Activity,
    counterpart: Option<Activity>,
    updates: Vec<ActivityUpdate>,
    creates: Vec<NewActivity>,
}

/// Service for managing activities
pub struct ActivityService {
    activity_repository: Arc<dyn ActivityRepositoryTrait>,
    account_service: Arc<dyn AccountServiceTrait>,
    asset_service: Arc<dyn AssetServiceTrait>,
    fx_service: Arc<dyn FxServiceTrait>,
    quote_service: Arc<dyn QuoteServiceTrait>,
    import_run_repository: Option<Arc<dyn ImportRunRepositoryTrait>>,
    valuation_repository: Option<Arc<dyn ValuationRepositoryTrait>>,
    event_sink: Arc<dyn DomainEventSink>,
    timezone: Arc<RwLock<String>>,
}

#[derive(Clone, Copy)]
enum PreparationMode {
    Save,
    ImportApply,
    Sync,
}

/// Asset facts a trade update needs, fetched once per patch.
struct UpdateTradeFacts {
    /// Multiplier of the effective (possibly replacement) asset.
    unit_multiplier: Decimal,
    /// Multiplier of the row's current asset, for judging the stored amount.
    existing_unit_multiplier: Decimal,
    /// The effective asset is crypto, so a derived total stays exact.
    is_crypto: bool,
    /// The row's current asset is crypto, for judging the stored amount.
    existing_is_crypto: bool,
    /// Quote currency of the effective asset, which fills a blank activity
    /// currency when the update is prepared.
    quote_ccy: Option<String>,
    /// The patch swaps the instrument - by a different resolved id, or by a
    /// bare symbol that names something other than the current asset. An
    /// economics change even though `get_symbol_id()` may be empty (bare
    /// symbols resolve later, in prepare). Another listing of the same
    /// symbol and instrument type is not a swap.
    replaces_asset: bool,
}

impl PreparationMode {
    fn allows_live_resolution(self) -> bool {
        matches!(self, Self::Sync)
    }

    fn is_sync(self) -> bool {
        matches!(self, Self::Sync)
    }

    fn preserves_incomplete_final_cash(self) -> bool {
        matches!(self, Self::ImportApply | Self::Sync)
    }
}

/// How closely two transfers that match line up in time, for the one-to-one
/// test behind a certain match. Ordered loosest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum TransferMatchTiming {
    SameDay,
    SameInstant,
}

/// Most pairs one `link_transfer_pairs` call links, so one call cannot force
/// unbounded writes.
const MAX_TRANSFER_PAIR_LINKS: usize = 500;

/// What a transfer scan reads; see `ActivityService::load_transfer_scan`.
struct TransferScan {
    every_activity: Vec<Activity>,
    transfer_resolution: TransferPairResolution,
    active_account_ids: HashSet<String>,
    open_account_ids: HashSet<String>,
}

impl TransferScan {
    /// Posted transfers in active accounts with no linked other side, with
    /// their link states, newest first.
    fn unlinked_transfers(&self) -> impl Iterator<Item = (&Activity, TransferLinkState)> {
        let mut transfers: Vec<(&Activity, TransferLinkState)> = self
            .every_activity
            .iter()
            .filter(|activity| {
                activity.is_posted() && self.active_account_ids.contains(&activity.account_id)
            })
            .filter_map(|activity| {
                let state = self.transfer_resolution.link_state(activity)?;
                state.is_unlinked().then_some((activity, state))
            })
            .collect();
        transfers.sort_by(|(left, _), (right, _)| {
            right
                .activity_date
                .cmp(&left.activity_date)
                .then_with(|| left.id.cmp(&right.id))
        });
        transfers.into_iter()
    }

    /// Activities in non-archived accounts, where candidates come from.
    fn open_activities(&self) -> impl Iterator<Item = &Activity> {
        self.every_activity
            .iter()
            .filter(|activity| self.open_account_ids.contains(&activity.account_id))
    }
}

/// Posted activities not in a transfer pair, ordered by calendar day, so a
/// match search reads only its date window. Build it once per scan: scanning
/// every activity for each source made a review cost sources × activities.
struct TransferCandidatePool<'a> {
    by_day: Vec<(NaiveDate, &'a Activity)>,
}

impl<'a> TransferCandidatePool<'a> {
    fn new(
        activities: impl IntoIterator<Item = &'a Activity>,
        transfer_resolution: &TransferPairResolution,
    ) -> Self {
        let mut by_day: Vec<(NaiveDate, &'a Activity)> = activities
            .into_iter()
            .filter(|activity| {
                activity.is_posted()
                    && transfer_resolution
                        .pair_for_activity(&activity.id)
                        .is_none()
            })
            .map(|activity| (activity.activity_date.date_naive(), activity))
            .collect();
        by_day.sort_by_key(|(day, _)| *day);
        Self { by_day }
    }

    /// Activities at most `window_days` calendar days before or after `day`.
    fn within_days(
        &self,
        day: NaiveDate,
        window_days: i64,
    ) -> impl Iterator<Item = &'a Activity> + '_ {
        let window = chrono::Days::new(u64::try_from(window_days).unwrap_or(0));
        let first = day.checked_sub_days(window).unwrap_or(NaiveDate::MIN);
        let last = day.checked_add_days(window).unwrap_or(NaiveDate::MAX);
        let start = self.by_day.partition_point(|(other, _)| *other < first);
        let end = self.by_day.partition_point(|(other, _)| *other <= last);
        self.by_day[start..end]
            .iter()
            .map(|(_, activity)| *activity)
    }
}

/// The warning key of a row the import check finds stored with other text. The
/// import still adds such a row; the review screen translates the warning.
const POSSIBLE_DUPLICATE_WARNING: &str = "_possible_duplicate";

/// What the import check keeps of an asset it loaded, to derive a row's total.
#[derive(Clone, Copy)]
struct ImportCashTerms {
    multiplier: Decimal,
    is_crypto: bool,
}

/// A file row with an import key, as the check and the import both see it:
/// its position in the file and the asset it resolved to, if any.
struct KeyedImportRow<'a> {
    position: usize,
    activity: &'a ActivityImport,
    asset_id: Option<&'a str>,
    /// The key the row is stored under.
    key: String,
    /// The key its values give on `key_day`, a UTC day.
    value_key: String,
    key_day: NaiveDate,
    /// Whether an activity found by that key can be on another local day.
    compare_days: bool,
    instant: DateTime<Utc>,
}

impl KeyedImportRow<'_> {
    /// How the row's day compares with that of an activity found by its key.
    fn match_stored_day(&self, stored: DateTime<Utc>, timezone: Tz) -> DayMatch {
        if stored.date_naive() == self.key_day {
            return match_days(self.instant, stored, timezone);
        }
        // Its date was edited since, so only its key says where it was.
        if self.key_day == self.instant.date_naive()
            || was_stored_on(self.instant, self.key_day, timezone)
        {
            DayMatch::Unsure
        } else {
            DayMatch::Different
        }
    }
}

/// The stored activities that an import's rows match.
#[derive(Default)]
struct StoredMatches {
    /// By the key the row is stored under, so copies of a row share its match.
    by_key: HashMap<String, String>,
    /// By row position, for rows that match in another form.
    by_position: HashMap<usize, String>,
    /// By row position, matches on a day that is not surely the row's. They
    /// count for the rows and the activities that nothing else matches.
    unsure: Vec<(usize, String)>,
}

impl StoredMatches {
    fn get(&self, row: &KeyedImportRow) -> Option<&String> {
        self.by_key
            .get(&row.key)
            .or_else(|| self.by_position.get(&row.position))
    }

    fn add_by_key(&mut self, rows: &[KeyedImportRow], found: HashMap<usize, String>) {
        for row in rows {
            if let Some(stored_id) = found.get(&row.position) {
                self.by_key.insert(row.key.clone(), stored_id.clone());
            }
        }
    }

    fn claimed(&self) -> HashSet<String> {
        let by_key = self.by_key.values();
        by_key.chain(self.by_position.values()).cloned().collect()
    }
}

impl ActivityService {
    fn normalize_new_activity_economic_signs(activity: &mut NewActivity) {
        activity.quantity = activity.quantity.map(|v| v.abs());
        activity.unit_price = activity.unit_price.map(|v| v.abs());
        activity.amount = activity.amount.map(|v| v.abs());
        activity.fee = activity.fee.map(|v| v.abs());
        activity.tax = activity.tax.map(|v| v.abs());
    }

    fn is_trade_type(activity_type: &str) -> bool {
        matches!(activity_type, ACTIVITY_TYPE_BUY | ACTIVITY_TYPE_SELL)
    }

    // Thin constructor for `ActivityCashInputs`; the struct itself is the
    // named-argument form, so widening it past clippy's arity cap is fine.
    #[allow(clippy::too_many_arguments)]
    fn activity_cash_inputs<'a>(
        activity_type: &'a str,
        currency: &'a str,
        quantity: Option<Decimal>,
        unit_price: Option<Decimal>,
        amount: Option<Decimal>,
        fee: Option<Decimal>,
        tax: Option<Decimal>,
        unit_multiplier: Decimal,
    ) -> ActivityCashInputs<'a> {
        ActivityCashInputs {
            activity_type,
            currency,
            is_security_transfer: false,
            quantity,
            unit_price,
            amount,
            fee,
            tax,
            unit_multiplier,
        }
    }

    /// Decimal places a derived total is rounded to. Brokers settle stock,
    /// fund, option and bond trades in the currency's minor unit, so a derived
    /// total that keeps sub-unit digits drifts from the statement. Crypto
    /// exchanges settle at their own precision (Kraken keeps USD to 4 places,
    /// Binance USDT to 8), so a derived crypto total stays exact.
    fn derived_cash_scale(currency: &str, is_crypto: bool) -> Option<u32> {
        (!is_crypto).then(|| Self::currency_cash_scale(currency))
    }

    /// Decimal places of one minor unit in `currency`'s own units. A
    /// minor-unit quote such as GBp (pence) is itself one minor unit of its
    /// major currency, so it counts in whole units: an edit derives and checks
    /// its total before the currency is normalized, and this keeps both equal
    /// to a create's, which works in GBP.
    fn currency_cash_scale(currency: &str) -> u32 {
        let digits = currency_fraction_digits(currency);
        match get_normalization_rule(currency) {
            Some(rule) => digits.saturating_sub(rule.factor.scale()),
            None => digits,
        }
    }

    /// Half a minor unit of `currency`: how far a total may sit from the
    /// calculation and still be consistent with it.
    fn half_minor_unit(currency: &str) -> Decimal {
        Decimal::new(5, Self::currency_cash_scale(currency) + 1)
    }

    /// Rounds a derived value half away from zero. A non-zero value that would
    /// round to zero stays exact: a zero trade total means units received for
    /// free.
    fn round_derived_cash(value: Decimal, scale: Option<u32>) -> Decimal {
        let Some(scale) = scale else {
            return value;
        };
        let rounded = value.round_dp_with_strategy(scale, RoundingStrategy::MidpointAwayFromZero);
        if rounded.is_zero() && !value.is_zero() {
            value
        } else {
            rounded
        }
    }

    /// Final cash magnitude of a BUY or SELL from a trade value (`gross`) and
    /// its charges. Readers take a SELL's direction from the exact value
    /// (`ActivityEconomicsResolver`, `isProvenNegativeSell`), so a `gross`
    /// that would turn proceeds into a debit, or a debit into proceeds, gives
    /// way to `exact_gross`.
    fn trade_final_cash(
        activity_type: &str,
        exact_gross: Decimal,
        gross: Decimal,
        fee: Option<Decimal>,
        tax: Option<Decimal>,
    ) -> Option<Decimal> {
        let exact = ActivityEconomicsResolver::trade_cash_effect_from_gross(
            activity_type,
            exact_gross,
            fee,
            tax,
        )?;
        let cash = ActivityEconomicsResolver::trade_cash_effect_from_gross(
            activity_type,
            gross,
            fee,
            tax,
        )?;
        let flips_direction =
            !cash.is_zero() && cash.is_sign_negative() != exact.is_sign_negative();
        Some(if flips_direction { exact } else { cash }.abs())
    }

    /// Units received for free, such as a bonus or demerger allotment: a BUY
    /// of some units at a zero price with no charges. Its total is zero, not
    /// missing.
    fn is_free_buy(
        activity_type: &str,
        quantity: Option<Decimal>,
        unit_price: Option<Decimal>,
        fee: Option<Decimal>,
        tax: Option<Decimal>,
    ) -> bool {
        activity_type == ACTIVITY_TYPE_BUY
            && quantity.is_some_and(|quantity| !quantity.is_zero())
            && unit_price.is_some_and(|price| price.is_zero())
            && fee.unwrap_or_default().is_zero()
            && tax.unwrap_or_default().is_zero()
    }

    /// Final cash for a row that carries none. A trade rounds its value
    /// (quantity × price) to `cash_scale` before adding charges as entered,
    /// the way a statement builds it; a recognized income composite rounds
    /// its value the same way.
    // Same shape as `activity_cash_inputs`: a list of the row's economics.
    #[allow(clippy::too_many_arguments)]
    fn calculated_missing_final_amount(
        activity_type: &str,
        subtype: Option<&str>,
        quantity: Option<Decimal>,
        unit_price: Option<Decimal>,
        fee: Option<Decimal>,
        tax: Option<Decimal>,
        unit_multiplier: Decimal,
        cash_scale: Option<u32>,
    ) -> Option<Decimal> {
        // Derivation only - the currency-scaled tolerance is never consulted.
        let inputs = Self::activity_cash_inputs(
            activity_type,
            "",
            quantity,
            unit_price,
            None,
            fee,
            tax,
            unit_multiplier,
        );
        if Self::is_trade_type(activity_type) {
            if Self::is_free_buy(activity_type, quantity, unit_price, fee, tax) {
                return Some(Decimal::ZERO);
            }
            let gross = ActivityEconomicsResolver::derived_positive_gross(inputs)?;
            Self::trade_final_cash(
                activity_type,
                gross,
                Self::round_derived_cash(gross, cash_scale),
                fee,
                tax,
            )
        } else if matches!(activity_type, ACTIVITY_TYPE_FEE | ACTIVITY_TYPE_TAX) {
            ActivityEconomicsResolver::calculate_standalone_charge_amount(inputs)
        } else {
            ActivityEconomicsResolver::calculate_composite_final_cash(
                activity_type,
                subtype,
                quantity,
                unit_price,
                unit_multiplier,
            )
            .map(|value| Self::round_derived_cash(value, cash_scale))
        }
    }

    /// Settles a supplied trade total and reports whether it needs review.
    /// The supplied total is the cash that moved, so it is stored as given;
    /// the calculation only decides whether it needs review. `amount` is
    /// passed separately from `inputs` so the caller's "an explicit amount
    /// exists" guarantee is carried by the type.
    /// `allow_gross_conversion` is false when the caller honors an explicit
    /// attestation: an attested total is the user's number and must never be
    /// rewritten, even when it happens to equal the derived gross (fee
    /// waived, or the fee booked as its own FEE activity).
    fn mark_trade_amount_confidence(
        currency: &str,
        amount: Decimal,
        inputs: ActivityCashInputs<'_>,
        allow_gross_conversion: bool,
    ) -> (Decimal, bool) {
        if let Some(expected) = ActivityEconomicsResolver::calculate_trade_final_cash(inputs) {
            // Half a minor unit: a statement rounds the trade this calculation
            // prices exactly, so a total that close is consistent and stays
            // as given. A deliberate one-cent difference stays too, and flags.
            let tolerance = Self::half_minor_unit(currency);
            if (amount.abs() - expected).abs() <= tolerance {
                return (amount.abs(), false);
            }
            // A total matching the derived gross is the pre-fee number from a
            // gross-reporting source; add the charges to that number instead
            // of storing it short by the charges.
            let matching_gross = ActivityEconomicsResolver::derived_positive_gross(inputs)
                .filter(|gross| (amount.abs() - gross).abs() <= tolerance);
            if let Some(exact_gross) = matching_gross.filter(|_| allow_gross_conversion) {
                if let Some(final_cash) = Self::trade_final_cash(
                    inputs.activity_type,
                    exact_gross,
                    amount.abs(),
                    inputs.fee,
                    inputs.tax,
                ) {
                    return (final_cash, false);
                }
            }
            return (amount.abs(), true);
        }

        let has_charges = inputs.fee.is_some_and(|value| !value.is_zero())
            || inputs.tax.is_some_and(|value| !value.is_zero());
        (amount.abs(), has_charges)
    }

    /// Canonical writer boundary. Ordinary cash requires an explicit amount;
    /// only trades, standalone charges, and recognized composites can fill a
    /// missing value. `honor_explicit_review_clear` is true for manual saves,
    /// where an incoming `needs_review: Some(false)` attests that the user
    /// confirmed the custom total against the calculated one; import and sync
    /// carry no such attestation and always flag a mismatch.
    ///
    /// All monetary inputs are denominated in `activity.currency`; the asset
    /// quote currency is deliberately irrelevant here. The resolved asset is
    /// consulted only for its contract multiplier and, through `cash_scale`
    /// (see `derived_cash_scale`), for whether a derived total is rounded.
    fn ensure_new_activity_final_amount(
        activity: &mut NewActivity,
        resolved_asset_id: Option<&str>,
        unit_multiplier: Decimal,
        cash_scale: Option<u32>,
        honor_explicit_review_clear: bool,
    ) {
        if activity.activity_type == ACTIVITY_TYPE_SPLIT {
            return;
        }

        if is_securities_transfer(&activity.activity_type, resolved_asset_id) {
            return;
        }

        if let Some(amount) = activity.amount {
            if Self::is_trade_type(&activity.activity_type) {
                let inputs = Self::activity_cash_inputs(
                    &activity.activity_type,
                    &activity.currency,
                    activity.quantity,
                    activity.unit_price,
                    Some(amount),
                    activity.fee,
                    activity.tax,
                    unit_multiplier,
                );
                let attested = honor_explicit_review_clear && activity.needs_review == Some(false);
                let (canonical, needs_review) = Self::mark_trade_amount_confidence(
                    &activity.currency,
                    amount,
                    inputs,
                    !attested,
                );
                activity.amount = Some(canonical);
                if needs_review
                    && !(honor_explicit_review_clear && activity.needs_review == Some(false))
                {
                    activity.needs_review = Some(true);
                }
            } else if matches!(
                activity.activity_type.as_str(),
                ACTIVITY_TYPE_FEE | ACTIVITY_TYPE_TAX
            ) && amount.is_zero()
            {
                // Legacy import shape: charges carried as amount=0 with the
                // value in fee/tax. The amount IS the charge; derive it.
                if let Some(derived) = Self::calculated_missing_final_amount(
                    &activity.activity_type,
                    activity.subtype.as_deref(),
                    activity.quantity,
                    activity.unit_price,
                    activity.fee,
                    activity.tax,
                    unit_multiplier,
                    cash_scale,
                )
                .filter(|value| !value.is_zero())
                {
                    activity.amount = Some(derived);
                }
            }
            return;
        }

        activity.amount = Self::calculated_missing_final_amount(
            &activity.activity_type,
            activity.subtype.as_deref(),
            activity.quantity,
            activity.unit_price,
            activity.fee,
            activity.tax,
            unit_multiplier,
            cash_scale,
        );
    }

    /// Asset facts an update patch needs before preparation. An unresolved
    /// replacement uses the patch's instrument facts rather than the old
    /// asset's multiplier.
    fn update_trade_facts(
        &self,
        activity: &ActivityUpdate,
        existing: &Activity,
    ) -> UpdateTradeFacts {
        let existing_asset = existing
            .asset_id
            .as_deref()
            .and_then(|asset_id| self.asset_service.get_asset_by_id(asset_id).ok());
        // The asset owns the contract multiplier, so an edit reprices at the
        // asset's value and never at the row's metadata: that metadata is a
        // creation-time seed, not a standing override.
        let existing_unit_multiplier = existing_asset
            .as_ref()
            .map(|asset| asset.contract_multiplier())
            .unwrap_or(Decimal::ONE);
        let is_crypto_asset = |asset: Option<&crate::assets::Asset>| {
            asset.is_some_and(|asset| asset.instrument_type == Some(InstrumentType::Crypto))
        };
        let existing_is_crypto = is_crypto_asset(existing_asset.as_ref());

        let submitted_instrument_type = Self::parse_instrument_type(activity.get_instrument_type())
            .or_else(|| {
                activity.get_symbol_code().and_then(|symbol| {
                    self.infer_asset_kind(symbol, activity.get_exchange_mic(), activity.get_kind())
                        .1
                })
            });
        let (normalized_symbol, exchange_mic) = Self::submitted_lookup_identity(
            activity.get_symbol_code(),
            activity.get_exchange_mic().map(str::to_string),
            submitted_instrument_type.as_ref(),
        );
        let mut quote_ccy = Self::submitted_quote_ccy(
            activity.get_symbol_code(),
            submitted_instrument_type.as_ref(),
            Self::normalize_quote_ccy(activity.get_quote_ccy()).as_deref(),
        );
        if submitted_instrument_type == Some(InstrumentType::Fx) {
            quote_ccy = canonicalize_market_identity(
                submitted_instrument_type.clone(),
                activity.get_symbol_code(),
                None,
                quote_ccy.as_deref(),
            )
            .quote_ccy;
        }
        // The row's asset is resolved the way prepare resolves it, so a patch
        // that moves the row to another asset uses that asset's multiplier.
        // A listing correction alone preserves the stored total.
        let resolved_asset_id = match activity.get_symbol_id() {
            Some(asset_id)
                if Some(asset_id) != existing.asset_id.as_deref() || existing_asset.is_none() =>
            {
                Some(asset_id.to_string())
            }
            submitted_id => {
                // The stored id (the grid sends it next to a newly picked
                // symbol) is kept only while the submitted identity still
                // names it.
                let stored_asset_id = submitted_id
                    .and(existing_asset.as_ref())
                    .filter(|asset| {
                        Self::asset_matches_submitted_identity(
                            asset,
                            normalized_symbol.as_deref(),
                            exchange_mic.as_deref(),
                            submitted_instrument_type.as_ref(),
                            quote_ccy.as_deref(),
                        )
                    })
                    .map(|asset| asset.id.clone());
                // An accepted id keeps its pair currency when only the
                // activity currency changes, as preparation does.
                if matches!(
                    submitted_instrument_type.as_ref(),
                    Some(InstrumentType::Crypto | InstrumentType::Fx)
                ) {
                    quote_ccy = quote_ccy
                        .or_else(|| {
                            stored_asset_id
                                .as_ref()
                                .and(existing_asset.as_ref())
                                .map(|asset| asset.quote_ccy.clone())
                        })
                        .or_else(|| Some(self.update_activity_currency(activity)));
                }
                normalized_symbol
                    .as_deref()
                    .and_then(|symbol| {
                        self.find_existing_asset_id(
                            symbol,
                            exchange_mic.as_deref(),
                            submitted_instrument_type.as_ref(),
                            quote_ccy.as_deref(),
                        )
                    })
                    .or(stored_asset_id)
            }
        };
        if let Some(asset_id) = resolved_asset_id.as_deref() {
            if Some(asset_id) == existing.asset_id.as_deref() {
                return UpdateTradeFacts {
                    unit_multiplier: existing_unit_multiplier,
                    existing_unit_multiplier,
                    is_crypto: existing_is_crypto,
                    existing_is_crypto,
                    quote_ccy: existing_asset.as_ref().map(|asset| asset.quote_ccy.clone()),
                    replaces_asset: false,
                };
            }
            let asset = self.asset_service.get_asset_by_id(asset_id).ok();
            return UpdateTradeFacts {
                unit_multiplier: asset
                    .as_ref()
                    .map(|asset| asset.contract_multiplier())
                    .unwrap_or(Decimal::ONE),
                existing_unit_multiplier,
                is_crypto: is_crypto_asset(asset.as_ref()),
                existing_is_crypto,
                quote_ccy: asset.as_ref().map(|asset| asset.quote_ccy.clone()),
                replaces_asset: !asset.as_ref().is_some_and(|asset| {
                    Self::names_same_instrument(
                        existing_asset.as_ref(),
                        asset
                            .instrument_symbol
                            .as_deref()
                            .or(asset.display_code.as_deref()),
                        asset.instrument_type.as_ref(),
                        asset.instrument_exchange_mic.as_deref(),
                    )
                }),
            };
        }
        let patch_symbol = activity
            .get_asset_symbol()
            .map(str::trim)
            .filter(|symbol| !symbol.is_empty());
        if let Some(symbol) = patch_symbol {
            // No existing asset matches the submitted identity, so prepare
            // creates one: price it from the patch's instrument facts.
            let option_metadata = Self::custom_option_multiplier(activity.metadata.as_deref())
                .and_then(|multiplier| {
                    crate::assets::build_option_metadata(
                        normalized_symbol.as_deref().unwrap_or(symbol),
                        multiplier,
                    )
                });
            let unit_multiplier = crate::assets::contract_multiplier_from_asset_metadata(
                submitted_instrument_type.as_ref(),
                option_metadata.as_ref(),
            );
            // A blank currency is filled from the replacement asset when
            // the update is prepared; find an existing asset's quote
            // currency with the same local lookup the save uses.
            let quote_ccy = quote_ccy.or_else(|| {
                if !activity.currency.trim().is_empty() {
                    return None;
                }
                let (base_symbol, suffix_mic) =
                    parse_symbol_with_known_exchange(symbol, activity.get_exchange_mic());
                let exchange_mic = activity.get_exchange_mic().or(suffix_mic);
                self.asset_service.existing_quote_ccy_by_symbol(
                    base_symbol,
                    exchange_mic,
                    submitted_instrument_type.as_ref(),
                )
            });
            return UpdateTradeFacts {
                unit_multiplier,
                existing_unit_multiplier,
                is_crypto: submitted_instrument_type == Some(InstrumentType::Crypto),
                existing_is_crypto,
                quote_ccy,
                replaces_asset: !Self::names_same_instrument(
                    existing_asset.as_ref(),
                    normalized_symbol.as_deref(),
                    submitted_instrument_type.as_ref(),
                    exchange_mic.as_deref(),
                ),
            };
        }
        UpdateTradeFacts {
            unit_multiplier: existing_unit_multiplier,
            existing_unit_multiplier,
            is_crypto: existing_is_crypto,
            existing_is_crypto,
            quote_ccy: existing_asset.as_ref().map(|asset| asset.quote_ccy.clone()),
            replaces_asset: false,
        }
    }

    /// Whether a symbol and instrument type name the stored asset's
    /// instrument on any listing, so moving to that asset - another exchange
    /// or crypto quote currency - is a correction, not a different trade.
    fn names_same_instrument(
        existing_asset: Option<&crate::assets::Asset>,
        symbol: Option<&str>,
        instrument_type: Option<&InstrumentType>,
        exchange_mic: Option<&str>,
    ) -> bool {
        existing_asset.is_some_and(|existing| {
            if existing.instrument_type.is_none()
                || existing.instrument_type.as_ref() != instrument_type
            {
                return false;
            }
            let normalize_symbol = |symbol: Option<&str>, mic: Option<&str>| {
                let (symbol, mic) = Self::submitted_lookup_identity(
                    symbol,
                    mic.map(str::to_string),
                    instrument_type,
                );
                canonicalize_market_identity(
                    instrument_type.cloned(),
                    symbol.as_deref(),
                    mic.as_deref(),
                    None,
                )
                .instrument_symbol
            };
            normalize_symbol(
                existing
                    .instrument_symbol
                    .as_deref()
                    .or(existing.display_code.as_deref()),
                existing.instrument_exchange_mic.as_deref(),
            )
            .zip(normalize_symbol(symbol, exchange_mic))
            .is_some_and(|(stored, submitted)| stored == submitted)
        })
    }

    /// The activity currency prepare resolves for an update: the submitted
    /// one, else the account's, else the base currency.
    fn update_activity_currency(&self, activity: &ActivityUpdate) -> String {
        if !activity.currency.trim().is_empty() {
            return activity.currency.clone();
        }
        let account_currency = self
            .account_service
            .get_account(&activity.account_id)
            .map(|account| account.currency)
            .unwrap_or_default();
        let base_ccy = self.account_service.get_base_currency().unwrap_or_default();
        resolve_currency(&[&account_currency, &base_ccy])
    }

    /// The currency an update's cash is in. A blank currency is filled from
    /// the asset when the update is prepared, so a total is derived and
    /// checked in that currency, as a create does.
    fn update_cash_currency(
        activity: &ActivityUpdate,
        existing: &Activity,
        facts: &UpdateTradeFacts,
    ) -> String {
        if !activity.currency.trim().is_empty() {
            return activity.currency.clone();
        }
        facts
            .quote_ccy
            .clone()
            .unwrap_or_else(|| existing.currency.clone())
    }

    fn missing_final_cash_error(activity_type: &str) -> crate::errors::Error {
        ActivityError::InvalidData(format!(
            "{} activities require a final cash amount",
            activity_type
        ))
        .into()
    }

    fn validate_new_activity_final_amount(
        activity: &NewActivity,
        resolved_asset_id: Option<&str>,
    ) -> Result<()> {
        let is_security_transfer =
            is_securities_transfer(&activity.activity_type, resolved_asset_id);
        if requires_final_cash_amount(&activity.activity_type, is_security_transfer)
            && activity.amount.is_none()
        {
            return Err(Self::missing_final_cash_error(&activity.activity_type));
        }
        Ok(())
    }

    fn hydrate_and_validate_update_against_existing(
        &self,
        activity: &mut ActivityUpdate,
        existing: &Activity,
    ) -> Result<()> {
        // PATCH semantics: omission preserves the current asset. Hydrate the
        // existing id before validation/resolution; an explicit empty object
        // remains empty and is handled as a clear by the repository.
        if activity.asset.is_none() {
            activity.asset = existing
                .asset_id
                .as_ref()
                .map(|asset_id| AssetResolutionInput {
                    id: Some(asset_id.clone()),
                    ..Default::default()
                });
        }

        // A metadata patch carries only the keys its writer owns (e.g. the
        // option form's contract multiplier); merge it over the stored blob
        // so unrelated keys - the migration's legacy_amount breadcrumb,
        // transfer flow flags - survive instead of being wiped by a wholesale
        // replace. Patch keys win.
        if let Some(patch) = activity.metadata.as_deref() {
            activity.metadata = Some(Self::merge_metadata_patch(
                existing.metadata.as_ref(),
                patch,
            ));
        }

        let type_change = (existing.effective_type(), activity.activity_type.as_str());
        let is_card = |account_id: &str| -> Result<bool> {
            Ok(is_liability_account_type(
                &self.account_service.get_account(account_id)?.account_type,
            ))
        };
        // A credit card's payment, which it cannot hold as a deposit. Elsewhere
        // a credit is income or a refund whose subtype the edit sets, so a
        // payment moved to a bank as a refund keeps that subtype. Its transfer
        // flags are still cleared.
        let (card_payment_change, lands_on_card) = if matches!(
            type_change,
            (ACTIVITY_TYPE_CREDIT, ACTIVITY_TYPE_TRANSFER_IN)
                | (ACTIVITY_TYPE_TRANSFER_IN, ACTIVITY_TYPE_CREDIT)
        ) {
            let lands_on_card = is_card(&activity.account_id)?;
            let left_card = if activity.account_id == existing.account_id {
                lands_on_card
            } else {
                is_card(&existing.account_id)?
            };
            (left_card || lands_on_card, lands_on_card)
        } else {
            (false, false)
        };
        let cash_reclassification = card_payment_change
            || matches!(
                type_change,
                (ACTIVITY_TYPE_WITHDRAWAL, ACTIVITY_TYPE_TRANSFER_OUT)
                    | (ACTIVITY_TYPE_TRANSFER_OUT, ACTIVITY_TYPE_WITHDRAWAL)
                    | (ACTIVITY_TYPE_DEPOSIT, ACTIVITY_TYPE_TRANSFER_IN)
                    | (ACTIVITY_TYPE_TRANSFER_IN, ACTIVITY_TYPE_DEPOSIT)
            );
        if cash_reclassification {
            if Self::non_cash_transfer_asset_key(existing).is_some() {
                return Err(Self::invalid_activity_data(
                    "Only cash activities can be reclassified as deposits or withdrawals",
                ));
            }
            // An update that unlinks the pair in the same write (checked
            // against the current counterpart when the pair is loaded) may
            // change the type; otherwise the pair must be unlinked first.
            if activity.unlink_transfer_pair_id.is_none() && self.is_in_transfer_pair(existing)? {
                return Err(Self::invalid_activity_data(
                    "Unlink the transfer pair before changing its activity type",
                ));
            }
            let mut metadata = activity
                .metadata
                .as_deref()
                .and_then(|value| serde_json::from_str::<serde_json::Value>(value).ok())
                .or_else(|| existing.metadata.clone())
                .unwrap_or_else(|| serde_json::json!({}));
            // Preserve other flow facts when reclassification sends a boundary-only patch.
            if let (Some(stored_flow), Some(flow)) = (
                existing
                    .metadata
                    .as_ref()
                    .and_then(|value| value.get("flow"))
                    .and_then(serde_json::Value::as_object),
                metadata
                    .get_mut("flow")
                    .and_then(serde_json::Value::as_object_mut),
            ) {
                for (key, value) in stored_flow {
                    flow.entry(key.clone()).or_insert_with(|| value.clone());
                }
            }
            let becomes_transfer = matches!(
                activity.activity_type.as_str(),
                ACTIVITY_TYPE_TRANSFER_IN | ACTIVITY_TYPE_TRANSFER_OUT
            );
            if becomes_transfer && !metadata.is_object() {
                metadata = serde_json::json!({});
            }
            if let Some(object) = metadata.as_object_mut() {
                if becomes_transfer {
                    let flow = object
                        .entry("flow")
                        .or_insert_with(|| serde_json::json!({}));
                    if !flow.is_object() {
                        *flow = serde_json::json!({});
                    }
                    if let Some(flow) = flow.as_object_mut() {
                        // The pair-conversion action supplies false. A simple
                        // reclassification has no counterpart and defaults external.
                        if flow
                            .get("is_external")
                            .and_then(|value| value.as_bool())
                            .is_none()
                        {
                            flow.insert("is_external".into(), serde_json::json!(true));
                        }
                    }
                } else {
                    object.remove("transfer");
                    if let Some(flow) = object.get_mut("flow").and_then(|flow| flow.as_object_mut())
                    {
                        flow.remove("is_external");
                        if flow.is_empty() {
                            object.remove("flow");
                        }
                    }
                }
            }
            activity.metadata = Some(metadata.to_string());
            let bank_credit = card_payment_change
                && !lands_on_card
                && activity.activity_type == ACTIVITY_TYPE_CREDIT;
            if !bank_credit {
                activity.subtype = Some(String::new());
            }
        }

        if activity
            .subtype
            .as_deref()
            .map(str::trim)
            .is_some_and(|subtype| !subtype.is_empty())
        {
            activity.subtype = NewActivity::canonicalize_subtype_for_activity(
                &activity.activity_type,
                activity.subtype.as_deref(),
            );
        }

        let effective_subtype = match activity.subtype.as_deref().map(str::trim) {
            Some("") => None,
            Some(subtype) => Some(subtype),
            None => existing.subtype.as_deref(),
        };
        // Normalize before classifying transfer economics: a cash repair must
        // preserve its final amount and pass cash validation. An omitted
        // subtype still carries the stored asset requirement.
        if let Some(currency) = Self::cash_symbol_currency(
            activity.asset.as_ref(),
            &activity.activity_type,
            effective_subtype,
        ) {
            if activity.currency.trim().is_empty() {
                activity.currency = currency;
            }
            // Omission preserves the stored asset; an empty patch clears it.
            activity.asset = Some(AssetResolutionInput::default());
        }
        let effective_asset_id = match activity.asset.as_ref() {
            Some(asset) if asset.is_empty() => None,
            _ => activity
                .get_symbol_id()
                .map(str::to_string)
                .or_else(|| existing.asset_id.clone()),
        };
        let is_security_transfer =
            is_securities_transfer(&activity.activity_type, effective_asset_id.as_deref());
        let quantity = activity
            .quantity
            .unwrap_or(existing.quantity)
            .map(|value| value.abs());
        let unit_price = activity
            .unit_price
            .unwrap_or(existing.unit_price)
            .map(|value| value.abs());
        let existing_amount = existing.amount.map(|value| value.abs());
        let mut amount = activity
            .amount
            .unwrap_or(existing_amount)
            .map(|value| value.abs());
        let fee = activity
            .fee
            .unwrap_or(existing.fee)
            .map(|value| value.abs());
        let tax = activity
            .tax
            .unwrap_or(existing.tax)
            .map(|value| value.abs());

        if is_security_transfer {
            if self.should_clear_stale_security_transfer_amount(activity, existing) {
                activity.amount = Some(None);
                amount = None;
            }
        } else if Self::is_trade_type(&activity.activity_type) {
            let trade_facts = self.update_trade_facts(activity, existing);
            let unit_multiplier = trade_facts.unit_multiplier;
            let cash_currency = Self::update_cash_currency(activity, existing, &trade_facts);
            let cash_scale = Self::derived_cash_scale(&cash_currency, trade_facts.is_crypto);
            // The activity currency is deliberately absent from this list: a
            // currency-only edit is a label correction on real data, and
            // treating it as an economics change would re-derive a total
            // that is already correct.
            let economics_changed = activity.activity_type != existing.effective_type()
                || trade_facts.replaces_asset
                || Self::decimal_patch_changes(activity.quantity, existing.quantity)
                || Self::decimal_patch_changes(activity.unit_price, existing.unit_price)
                || Self::decimal_patch_changes(activity.fee, existing.fee)
                || Self::decimal_patch_changes(activity.tax, existing.tax);

            let explicit_amount = activity.amount.flatten();
            let amount_patch_changed =
                Self::decimal_patch_changes(activity.amount, existing.amount);
            let explicit_clear = matches!(activity.amount, Some(None));
            // A stored row without a total (a draft an import could not
            // price) gets the calculated one when the patch leaves it out.
            let missing_total = activity.amount.is_none() && existing_amount.is_none();
            let should_recalculate =
                explicit_amount.is_none() && (economics_changed || explicit_clear || missing_total);
            if should_recalculate {
                if let Some(calculated) = Self::calculated_missing_final_amount(
                    &activity.activity_type,
                    effective_subtype,
                    quantity,
                    unit_price,
                    fee,
                    tax,
                    unit_multiplier,
                    cash_scale,
                ) {
                    // An economics-only patch that never mentioned the
                    // amount may be replacing a deliberate custom total;
                    // surface that instead of letting it vanish silently.
                    // An explicit clear is the user choosing the
                    // calculation and stays quiet.
                    let replaces_custom_total = !explicit_clear
                        && existing_amount.is_some_and(|stored| {
                            Self::calculated_missing_final_amount(
                                existing.effective_type(),
                                existing.subtype.as_deref(),
                                existing.quantity,
                                existing.unit_price,
                                existing.fee,
                                existing.tax,
                                trade_facts.existing_unit_multiplier,
                                Self::derived_cash_scale(
                                    &existing.currency,
                                    trade_facts.existing_is_crypto,
                                ),
                            )
                            .is_none_or(|expected| {
                                (stored - expected).abs() > Self::half_minor_unit(&cash_currency)
                            })
                        });
                    if replaces_custom_total && activity.needs_review != Some(false) {
                        activity.needs_review = Some(true);
                    }
                    activity.amount = Some(Some(calculated));
                    amount = Some(calculated);
                }
            }

            if let Some(current_amount) = explicit_amount.or(amount) {
                let inputs = Self::activity_cash_inputs(
                    &activity.activity_type,
                    &cash_currency,
                    quantity,
                    unit_price,
                    Some(current_amount),
                    fee,
                    tax,
                    unit_multiplier,
                );
                let (canonical, needs_review) = Self::mark_trade_amount_confidence(
                    &cash_currency,
                    current_amount,
                    inputs,
                    activity.needs_review != Some(false),
                );
                if explicit_amount.is_some() || should_recalculate {
                    activity.amount = Some(Some(canonical));
                    amount = Some(canonical);
                }
                // An explicit clear is a human approval and outranks the
                // recomputed confidence flag. A patch that touched neither
                // the total nor its economics keeps the reviewed state
                // instead of re-entering the queue.
                if needs_review
                    && activity.needs_review != Some(false)
                    && (economics_changed || amount_patch_changed)
                {
                    activity.needs_review = Some(true);
                }
            }
        } else if amount.is_none() {
            // Non-trades read the asset facts only to fill a missing
            // composite amount; a patch that keeps its amount skips the
            // asset fetch entirely.
            let trade_facts = self.update_trade_facts(activity, existing);
            if let Some(calculated) = Self::calculated_missing_final_amount(
                &activity.activity_type,
                effective_subtype,
                quantity,
                unit_price,
                fee,
                tax,
                trade_facts.unit_multiplier,
                Self::derived_cash_scale(
                    &Self::update_cash_currency(activity, existing, &trade_facts),
                    trade_facts.is_crypto,
                ),
            ) {
                activity.amount = Some(Some(calculated));
                amount = Some(calculated);
            }
        }

        let effective_status = activity
            .status
            .clone()
            .unwrap_or_else(|| existing.status.clone());
        let effective_review = activity.needs_review.unwrap_or(existing.needs_review);
        if existing.status == ActivityStatus::Draft
            && existing.needs_review
            && effective_status == ActivityStatus::Draft
            && !effective_review
        {
            return Err(Self::invalid_activity_data(
                "Draft activities must remain in review until explicitly approved and posted",
            ));
        }
        if existing.status == ActivityStatus::Draft
            && effective_status == ActivityStatus::Posted
            && effective_review
        {
            return Err(Self::invalid_activity_data(
                "Approving a Draft must clear its review flag",
            ));
        }
        if requires_final_cash_amount(&activity.activity_type, is_security_transfer)
            && amount.is_none()
            && (effective_status == ActivityStatus::Posted || !effective_review)
        {
            return Err(Self::missing_final_cash_error(&activity.activity_type));
        }

        NewActivity::validate_asset_backed_income_values(
            &activity.activity_type,
            effective_subtype,
            quantity,
            unit_price,
            amount,
        )?;

        Ok(())
    }

    fn should_clear_stale_security_transfer_amount(
        &self,
        activity: &ActivityUpdate,
        existing: &Activity,
    ) -> bool {
        if activity.amount.is_some() {
            return false;
        }
        let asset_id = match activity.asset.as_ref() {
            Some(asset) if asset.is_empty() => None,
            _ => activity.get_symbol_id().or(existing.asset_id.as_deref()),
        };
        if !is_securities_transfer(&activity.activity_type, asset_id)
            || self.is_bond_asset(asset_id)
        {
            return false;
        }
        let effective_quantity = activity.quantity.unwrap_or(existing.quantity);
        let effective_unit_price = activity.unit_price.unwrap_or(existing.unit_price);
        if effective_quantity.is_none_or(|quantity| quantity.is_zero())
            || effective_unit_price.is_none_or(|unit_price| unit_price.is_zero())
        {
            return false;
        }

        activity.account_id != existing.account_id
            || !activity.currency.eq_ignore_ascii_case(&existing.currency)
            || Self::decimal_patch_changes(activity.quantity, existing.quantity)
            || Self::decimal_patch_changes(activity.unit_price, existing.unit_price)
            || Self::decimal_patch_changes(activity.fee, existing.fee)
            || Self::decimal_patch_changes(activity.tax, existing.tax)
            || Self::decimal_patch_changes(activity.fx_rate, existing.fx_rate)
    }

    fn is_bond_asset(&self, asset_id: Option<&str>) -> bool {
        asset_id
            .and_then(|asset_id| self.asset_service.get_asset_by_id(asset_id).ok())
            .is_some_and(|asset| asset.instrument_type == Some(InstrumentType::Bond))
    }

    fn decimal_patch_changes(patch: Option<Option<Decimal>>, existing: Option<Decimal>) -> bool {
        match patch {
            None => false,
            Some(value) => {
                value.map(|decimal| decimal.abs()) != existing.map(|decimal| decimal.abs())
            }
        }
    }

    fn validate_new_activity_income_values(activity: &NewActivity) -> Result<()> {
        NewActivity::validate_asset_backed_income_values(
            &activity.activity_type,
            activity.subtype.as_deref(),
            activity.quantity,
            activity.unit_price,
            activity.amount,
        )?;

        Ok(())
    }

    /// A create whose asset only names the account's cash books cash: drop the
    /// asset, keeping the symbol's currency when the row states none.
    fn drop_cash_symbol_asset(activity: &mut NewActivity) {
        if let Some(currency) = Self::cash_symbol_currency(
            activity.asset.as_ref(),
            &activity.activity_type,
            activity.subtype.as_deref(),
        ) {
            if activity.currency.trim().is_empty() {
                activity.currency = currency;
            }
            activity.asset = None;
        }
    }

    fn normalize_activity_for_preparation(mut activity: NewActivity) -> NewActivity {
        activity.subtype = NewActivity::canonicalize_subtype_for_activity(
            &activity.activity_type,
            activity.subtype.as_deref(),
        );
        Self::trim_source_group_id(&mut activity);
        Self::drop_cash_symbol_asset(&mut activity);
        Self::normalize_new_activity_economic_signs(&mut activity);
        activity
    }

    /// Stores a group id trimmed, as the engine and the pair lookups read it.
    fn trim_source_group_id(activity: &mut NewActivity) {
        activity.source_group_id = activity
            .source_group_id
            .take()
            .map(|group| group.trim().to_string())
            .filter(|group| !group.is_empty());
    }

    fn prepare_incomplete_sync_asset_income_for_review(activity: &mut NewActivity) {
        if activity.amount.is_none() {
            activity.amount = ActivityEconomicsResolver::calculate_composite_final_cash(
                &activity.activity_type,
                activity.subtype.as_deref(),
                activity.quantity,
                activity.unit_price,
                Decimal::ONE,
            );
        }
    }

    fn sync_asset_income_needs_review(
        activity: &NewActivity,
        resolved_asset_id: Option<&str>,
    ) -> bool {
        if !NewActivity::is_asset_backed_income_subtype(
            &activity.activity_type,
            activity.subtype.as_deref(),
        ) {
            return false;
        }

        resolved_asset_id.is_none()
            || NewActivity::validate_asset_backed_income_values(
                &activity.activity_type,
                activity.subtype.as_deref(),
                activity.quantity,
                activity.unit_price,
                activity.amount,
            )
            .is_err()
    }

    fn classify_import_symbol_disposition(
        activity_type: &str,
        subtype: Option<&str>,
        symbol: &str,
        quantity: Option<Decimal>,
        unit_price: Option<Decimal>,
    ) -> ImportSymbolDisposition {
        if NewActivity::is_asset_backed_income_subtype(activity_type, subtype)
            || (activity_type.eq_ignore_ascii_case(ACTIVITY_TYPE_ADJUSTMENT)
                && Self::requires_asset_identity(activity_type, subtype))
        {
            ImportSymbolDisposition::ResolveAsset
        } else {
            classify_import_activity(activity_type, symbol, quantity, unit_price)
        }
    }

    /// Currency of a reserved cash placeholder on a symbol-optional activity.
    /// A concrete asset id or an asset-backed subtype keeps asset resolution.
    fn cash_symbol_currency(
        asset: Option<&AssetResolutionInput>,
        activity_type: &str,
        subtype: Option<&str>,
    ) -> Option<String> {
        fn non_empty(value: Option<&str>) -> Option<&str> {
            value.map(str::trim).filter(|v| !v.is_empty())
        }
        let asset = asset?;
        let symbol = non_empty(asset.symbol.as_deref())?;
        if !is_cash_symbol(symbol)
            || non_empty(asset.id.as_deref()).is_some_and(|id| !is_cash_symbol(id))
            || Self::requires_asset_identity(activity_type, subtype)
        {
            return None;
        }
        // Use the same uppercase spelling as is_cash_symbol and split at the
        // currency separator, without slicing the original UTF-8 input.
        symbol
            .to_uppercase()
            .rsplit(['-', '_', ':'])
            .next()
            .map(str::to_string)
    }

    fn requires_asset_identity(activity_type: &str, subtype: Option<&str>) -> bool {
        if activity_type.eq_ignore_ascii_case(ACTIVITY_TYPE_ADJUSTMENT) {
            let subtype = NewActivity::canonicalize_subtype_for_activity(activity_type, subtype);
            return subtype.as_deref().is_some_and(|subtype| {
                [
                    ACTIVITY_SUBTYPE_OPTION_EXPIRY,
                    ACTIVITY_SUBTYPE_RETURN_OF_CAPITAL,
                    ACTIVITY_SUBTYPE_NOTIONAL_DISTRIBUTION,
                    ACTIVITY_SUBTYPE_CONVERSION_OUT,
                    ACTIVITY_SUBTYPE_CONVERSION_IN,
                ]
                .iter()
                .any(|known| subtype.eq_ignore_ascii_case(known))
            });
        }
        requires_symbol(activity_type)
            || NewActivity::is_asset_backed_income_subtype(activity_type, subtype)
    }

    fn has_valid_split_ratio(amount: Option<Decimal>) -> bool {
        amount.is_some_and(|amount| amount.is_sign_positive() && !amount.is_zero())
    }

    fn split_ratio_error() -> crate::errors::Error {
        ActivityError::InvalidData("Split activities require a positive amount ratio".to_string())
            .into()
    }

    fn validate_split_ratio(activity_type: &str, amount: Option<Decimal>) -> Result<()> {
        if activity_type == ACTIVITY_TYPE_SPLIT && !Self::has_valid_split_ratio(amount) {
            return Err(Self::split_ratio_error());
        }
        Ok(())
    }

    fn validate_split_ratio_update(
        &self,
        activity_id: &str,
        activity_type: &str,
        amount: Option<Option<Decimal>>,
    ) -> Result<()> {
        if activity_type != ACTIVITY_TYPE_SPLIT {
            return Ok(());
        }

        match amount {
            Some(Some(amount)) if Self::has_valid_split_ratio(Some(amount)) => Ok(()),
            Some(_) => Err(Self::split_ratio_error()),
            None => {
                let existing = self.activity_repository.get_activity(activity_id)?;
                if existing.activity_type == ACTIVITY_TYPE_SPLIT
                    && Self::has_valid_split_ratio(existing.amount)
                {
                    Ok(())
                } else {
                    Err(Self::split_ratio_error())
                }
            }
        }
    }

    /// `asset` is the request's asset id or symbol, before resolution.
    fn account_activity_validation_message(
        activity_type: &str,
        asset: Option<&str>,
        account: &Account,
    ) -> Option<String> {
        if account.account_type != account_types::CREDIT_CARD {
            return None;
        }

        // A card holds no positions, so a transfer on it moves cash only.
        if is_securities_transfer(activity_type, asset) {
            return Some("Securities transfers are not supported for credit card accounts".into());
        }

        // Charges, payments, refunds, fees and interest, plus TRANSFER_OUT for
        // money a card sends elsewhere: a balance transfer, a cash advance, a
        // wallet top-up. It books as more owed, like a charge, but is not one.
        match activity_type {
            ACTIVITY_TYPE_WITHDRAWAL
            | ACTIVITY_TYPE_TRANSFER_IN
            | ACTIVITY_TYPE_TRANSFER_OUT
            | ACTIVITY_TYPE_CREDIT
            | ACTIVITY_TYPE_FEE
            | ACTIVITY_TYPE_INTEREST => None,
            _ => Some(format!(
                "{} activities are not supported for credit card accounts",
                activity_type
            )),
        }
    }

    fn validate_activity_allowed_for_account(
        activity_type: &str,
        asset: Option<&str>,
        account: &Account,
    ) -> Result<()> {
        if let Some(message) =
            Self::account_activity_validation_message(activity_type, asset, account)
        {
            return Err(ActivityError::InvalidData(message).into());
        }
        Ok(())
    }

    fn duplicate_activity_error(existing_activity_id: Option<&str>) -> crate::errors::Error {
        ActivityError::Duplicate {
            existing_activity_id: existing_activity_id.map(str::to_string),
        }
        .into()
    }

    fn map_duplicate_idempotency_violation(err: crate::errors::Error) -> crate::errors::Error {
        match err {
            crate::errors::Error::Database(crate::errors::DatabaseError::UniqueViolation(
                message,
            )) if message.contains("activities.idempotency_key") => {
                Self::duplicate_activity_error(None)
            }
            crate::errors::Error::Database(crate::errors::DatabaseError::Internal(message))
                if message.contains("activities.idempotency_key")
                    || message.contains("UNIQUE constraint failed: activities.idempotency_key") =>
            {
                Self::duplicate_activity_error(None)
            }
            other => other,
        }
    }

    fn parse_instrument_type(value: Option<&str>) -> Option<InstrumentType> {
        match value?.trim().to_uppercase().as_str() {
            "EQUITY" | "STOCK" | "ETF" | "MUTUALFUND" | "MUTUAL_FUND" | "INDEX" | "FUTURE"
            | "FUTURES" => Some(InstrumentType::Equity),
            "CRYPTO" | "CRYPTOCURRENCY" => Some(InstrumentType::Crypto),
            "FX" | "FOREX" | "CURRENCY" => Some(InstrumentType::Fx),
            "OPTION" => Some(InstrumentType::Option),
            "METAL" | "COMMODITY" => Some(InstrumentType::Metal),
            "BOND" | "FIXEDINCOME" | "FIXED_INCOME" | "DEBT" | "MONEYMARKET" => {
                Some(InstrumentType::Bond)
            }
            _ => None,
        }
    }

    fn normalize_quote_ccy(value: Option<&str>) -> Option<String> {
        let trimmed = value.map(str::trim).filter(|s| !s.is_empty())?;
        if trimmed.eq_ignore_ascii_case("GBP") {
            return Some("GBP".to_string());
        }
        if trimmed == "GBp" {
            return Some("GBp".to_string());
        }
        if trimmed.eq_ignore_ascii_case("GBX") {
            return Some("GBX".to_string());
        }
        if trimmed == "ZAc" || trimmed.eq_ignore_ascii_case("ZAC") {
            return Some("ZAc".to_string());
        }
        if !trimmed.chars().all(|c| c.is_ascii_alphabetic()) {
            return None;
        }
        if !(3..=5).contains(&trimmed.len()) {
            return None;
        }
        Some(trimmed.to_uppercase())
    }

    fn kind_from_instrument_type(instrument_type: &InstrumentType) -> AssetKind {
        match instrument_type {
            InstrumentType::Fx => AssetKind::Fx,
            _ => AssetKind::Investment,
        }
    }

    fn existing_asset_quote_ccy_by_id(&self, asset_id: Option<&str>) -> Option<String> {
        let id = asset_id?.trim();
        if id.is_empty() {
            return None;
        }
        self.asset_service
            .get_asset_by_id(id)
            .ok()
            .and_then(|asset| normalize_quote_ccy_code(Some(asset.quote_ccy.as_str())))
    }

    #[allow(clippy::too_many_arguments)]
    async fn resolve_quote_ccy(
        &self,
        symbol: &str,
        exchange_mic: Option<&str>,
        instrument_type: Option<&InstrumentType>,
        explicit_quote_ccy: Option<&str>,
        existing_asset_quote_ccy: Option<&str>,
        terminal_fallback: &str,
        allow_provider_lookup: bool,
    ) -> (String, QuoteCcyResolutionSource) {
        let has_deterministic_precedence = normalize_quote_ccy_code(explicit_quote_ccy).is_some()
            || normalize_quote_ccy_code(existing_asset_quote_ccy).is_some();
        let provider_quote_ccy = if allow_provider_lookup && !has_deterministic_precedence {
            self.quote_service
                .resolve_symbol_quote(symbol, exchange_mic, instrument_type, None, None, None)
                .await
                .ok()
                .and_then(|q| q.currency)
        } else {
            None
        };

        resolve_quote_ccy_precedence(
            explicit_quote_ccy,
            existing_asset_quote_ccy,
            provider_quote_ccy.as_deref(),
            exchange_mic.and_then(mic_to_currency),
            Some(terminal_fallback),
        )
        .unwrap_or_else(|| {
            (
                terminal_fallback.to_string(),
                QuoteCcyResolutionSource::TerminalFallback,
            )
        })
    }

    /// Fetches the provider's quote currency for a symbol, caching the raw result by
    /// (symbol, mic, instrument_type) so we only hit the provider once per unique symbol
    /// within a batch operation (validation run or sync pass).
    async fn fetch_provider_quote_ccy(
        &self,
        symbol: &str,
        exchange_mic: Option<&str>,
        instrument_type: Option<&InstrumentType>,
        cache: &mut QuoteCcyCache,
    ) -> Option<String> {
        let key = (
            symbol.to_string(),
            exchange_mic.map(str::to_string),
            instrument_type.map(|t| t.as_db_str().to_string()),
        );
        if let Some(cached) = cache.get(&key) {
            return cached.clone();
        }
        let result = self
            .quote_service
            .resolve_symbol_quote(symbol, exchange_mic, instrument_type, None, None, None)
            .await
            .ok()
            .and_then(|q| q.currency);
        cache.insert(key, result.clone());
        result
    }

    /// Creates a new ActivityService instance with injected dependencies
    pub fn new(
        activity_repository: Arc<dyn ActivityRepositoryTrait>,
        account_service: Arc<dyn AccountServiceTrait>,
        asset_service: Arc<dyn AssetServiceTrait>,
        fx_service: Arc<dyn FxServiceTrait>,
        quote_service: Arc<dyn QuoteServiceTrait>,
    ) -> Self {
        Self {
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
            import_run_repository: None,
            valuation_repository: None,
            event_sink: Arc::new(NoOpDomainEventSink),
            timezone: Arc::new(RwLock::new("UTC".to_string())),
        }
    }

    /// Creates a new ActivityService instance with import run tracking support
    pub fn with_import_run_repository(
        activity_repository: Arc<dyn ActivityRepositoryTrait>,
        account_service: Arc<dyn AccountServiceTrait>,
        asset_service: Arc<dyn AssetServiceTrait>,
        fx_service: Arc<dyn FxServiceTrait>,
        quote_service: Arc<dyn QuoteServiceTrait>,
        import_run_repository: Arc<dyn ImportRunRepositoryTrait>,
    ) -> Self {
        Self {
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
            import_run_repository: Some(import_run_repository),
            valuation_repository: None,
            event_sink: Arc::new(NoOpDomainEventSink),
            timezone: Arc::new(RwLock::new("UTC".to_string())),
        }
    }

    fn parse_activity_timestamp_utc(activity_date: &str) -> Option<DateTime<Utc>> {
        DateTime::parse_from_rfc3339(activity_date)
            .map(|dt| dt.with_timezone(&Utc))
            .or_else(|_| {
                NaiveDate::parse_from_str(activity_date, "%Y-%m-%d").map(|date| {
                    Utc.from_utc_datetime(
                        &date.and_hms_opt(0, 0, 0).expect("00:00:00 is a valid time"),
                    )
                })
            })
            .ok()
    }

    fn earliest_activity_at_utc<'a>(
        activities: impl IntoIterator<Item = &'a Activity>,
    ) -> Option<DateTime<Utc>> {
        activities
            .into_iter()
            .map(|activity| activity.activity_date)
            .min()
    }

    fn earliest_new_activity_at_utc<'a>(
        activities: impl IntoIterator<Item = &'a NewActivity>,
    ) -> Option<DateTime<Utc>> {
        activities
            .into_iter()
            .filter_map(|activity| Self::parse_activity_timestamp_utc(&activity.activity_date))
            .min()
    }

    fn earliest_upsert_activity_at_utc<'a>(
        activities: impl IntoIterator<Item = &'a ActivityUpsert>,
    ) -> Option<DateTime<Utc>> {
        activities
            .into_iter()
            .filter_map(|activity| Self::parse_activity_timestamp_utc(&activity.activity_date))
            .min()
    }

    fn emit_activities_changed(
        &self,
        account_ids: Vec<String>,
        asset_ids: Vec<String>,
        currencies: Vec<String>,
        earliest_activity_at_utc: Option<DateTime<Utc>>,
    ) {
        self.event_sink.emit(DomainEvent::activities_changed(
            account_ids,
            asset_ids,
            currencies,
            earliest_activity_at_utc,
        ));
    }

    fn emit_asset_split_activities_changed<'a>(
        &self,
        activities: impl IntoIterator<Item = &'a Activity>,
    ) {
        let split_activities: Vec<&Activity> = activities
            .into_iter()
            .filter(|activity| activity.effective_type() == ACTIVITY_TYPE_SPLIT)
            .collect();
        let asset_ids: HashSet<String> = split_activities
            .iter()
            .filter_map(|activity| activity.asset_id.clone())
            .collect();
        if asset_ids.is_empty() {
            return;
        }

        self.event_sink
            .emit(DomainEvent::asset_split_activities_changed(
                asset_ids.into_iter().collect(),
                Self::earliest_activity_at_utc(split_activities),
            ));
    }

    fn emit_asset_split_change(
        &self,
        asset_ids: Vec<String>,
        earliest_activity_at_utc: Option<DateTime<Utc>>,
    ) {
        if !asset_ids.is_empty() {
            self.event_sink
                .emit(DomainEvent::asset_split_activities_changed(
                    asset_ids,
                    earliest_activity_at_utc,
                ));
        }
    }

    /// Sets the domain event sink for this service.
    ///
    /// Events are emitted after successful mutations (create, update, delete).
    pub fn with_event_sink(mut self, event_sink: Arc<dyn DomainEventSink>) -> Self {
        self.event_sink = event_sink;
        self
    }

    pub fn with_timezone(mut self, timezone: Arc<RwLock<String>>) -> Self {
        self.timezone = timezone;
        self
    }

    /// Sets the valuations a search's end-of-day cash balances come from.
    pub fn with_valuation_repository(
        mut self,
        valuation_repository: Arc<dyn ValuationRepositoryTrait>,
    ) -> Self {
        self.valuation_repository = Some(valuation_repository);
        self
    }

    fn configured_timezone(&self) -> Tz {
        let configured_timezone = self
            .timezone
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        parse_user_timezone_or_default(&configured_timezone)
    }

    /// Validates a submitted activity date and normalizes it for storage. A bare
    /// `YYYY-MM-DD` names a calendar day: it is stored at [`calendar_day_instant`]
    /// in the configured timezone, so the day it shows there is the day given.
    /// UTC midnight, which is where a bare date used to land, falls on the
    /// previous day west of UTC. Timestamps keep their instant.
    fn validate_and_normalize_activity_date(&self, activity_date: &str) -> Result<String> {
        let activity_date = activity_date.trim();
        let timezone = self.configured_timezone();
        if let Ok(day) = NaiveDate::parse_from_str(activity_date, "%Y-%m-%d") {
            return Self::normalize_calendar_day(day, activity_date, timezone);
        }
        Self::validate_activity_timestamp(activity_date, timezone)
    }

    /// Validates a synced broker activity date and places date-only broker dates
    /// (`YYYY-MM-DD`, or exact UTC midnight such as `2026-11-25T00:00:00Z` when
    /// `treat_utc_midnight_as_date_only` is true) on their calendar day in the
    /// configured timezone via [`calendar_day_instant`].
    ///
    /// Day-precision broker feeds (e.g. Schwab read-only, Edward Jones, Chase,
    /// Citi) emit calendar dates padded to UTC midnight (`T00:00:00Z`), which
    /// falls on the previous evening west of UTC (e.g. 7pm EST / 8pm EDT).
    /// `calendar_day_instant` keeps the same UTC calendar date (`%Y-%m-%d`), so
    /// idempotency keys and broker quote dates remain unchanged, while landing on
    /// the broker's trade date in the configured timezone. Real intraday
    /// timestamps, non-UTC offsets, and 24/7 crypto UTC-midnight timestamps keep
    /// their exact instant.
    fn validate_synced_activity_date(
        &self,
        activity_date: &str,
        treat_utc_midnight_as_date_only: bool,
    ) -> Result<String> {
        let activity_date = activity_date.trim();
        let timezone = self.configured_timezone();
        if let Some(day) = Self::date_only_utc_day(activity_date, treat_utc_midnight_as_date_only) {
            return Self::normalize_calendar_day(day, activity_date, timezone);
        }
        Self::validate_activity_timestamp(activity_date, timezone)
    }

    fn date_only_utc_day(
        activity_date: &str,
        treat_utc_midnight_as_date_only: bool,
    ) -> Option<NaiveDate> {
        if let Ok(day) = NaiveDate::parse_from_str(activity_date, "%Y-%m-%d") {
            return Some(day);
        }
        if !treat_utc_midnight_as_date_only {
            return None;
        }
        let dt = DateTime::parse_from_rfc3339(activity_date).ok()?;
        (dt.offset().local_minus_utc() == 0 && dt.time() == chrono::NaiveTime::MIN)
            .then(|| dt.date_naive())
    }

    fn normalize_calendar_day(day: NaiveDate, original: &str, timezone: Tz) -> Result<String> {
        let day_str = day.format("%Y-%m-%d").to_string();
        validate_activity_date_in_timezone(&day_str, timezone)?;
        let instant = calendar_day_instant(day, timezone);
        // At or east of UTC that is UTC midnight: keep the date as given.
        Ok(if instant.time() == chrono::NaiveTime::MIN {
            original.to_string()
        } else {
            instant.with_timezone(&timezone).to_rfc3339()
        })
    }

    fn validate_activity_timestamp(activity_date: &str, timezone: Tz) -> Result<String> {
        validate_activity_date_in_timezone(activity_date, timezone)?;

        // Preserve the submitted timestamp whenever its own calendar date is
        // already supported. Re-encode only the boundary case where the
        // configured timezone makes the date valid but the submitted offset
        // does not; repository validation can then reach the same conclusion.
        if validate_activity_date(activity_date).is_ok() {
            return Ok(activity_date.to_string());
        }

        match DateTime::parse_from_rfc3339(activity_date) {
            Ok(date) => Ok(date.with_timezone(&timezone).to_rfc3339()),
            Err(_) => NaiveDate::parse_from_str(activity_date, "%Y-%m-%d")
                .map(|date| date.format("%Y-%m-%d").to_string())
                .map_err(|error| ActivityError::InvalidData(error.to_string()).into()),
        }
    }

    fn invalid_activity_data(message: impl Into<String>) -> Error {
        ActivityError::InvalidData(message.into()).into()
    }

    /// Refuses an alternative asset kind: alternative assets count toward net
    /// worth on their own, so an account never holds one. A custom asset an
    /// account holds is an investment.
    fn refuse_alternative_kind(kind: Option<&AssetKind>) -> Result<()> {
        match kind {
            Some(kind) if kind.is_alternative() => Err(Error::Validation(
                crate::errors::ValidationError::AlternativeAssetNotInAccount,
            )),
            _ => Ok(()),
        }
    }

    fn internal_transfer_metadata() -> Option<String> {
        Some(
            serde_json::json!({
                "flow": { "is_external": false },
                "transfer": {
                    "source": "wealthfolio",
                    "kind": "internal_cash"
                }
            })
            .to_string(),
        )
    }

    fn activity_asset_input(activity: &Activity) -> Option<AssetResolutionInput> {
        activity
            .asset_id
            .as_ref()
            .map(|asset_id| AssetResolutionInput {
                id: Some(asset_id.clone()),
                ..Default::default()
            })
    }

    fn add_activity_to_event_sets(
        activity: &Activity,
        account_ids: &mut HashSet<String>,
        asset_ids: &mut HashSet<String>,
        currencies: &mut HashSet<String>,
    ) {
        account_ids.insert(activity.account_id.clone());
        if let Some(asset_id) = activity.asset_id.as_ref() {
            asset_ids.insert(asset_id.clone());
        }
        currencies.insert(activity.currency.clone());
    }

    fn transfer_group_is_legacy_wealthfolio(group_id: &str) -> bool {
        group_id.starts_with("wf-transfer-")
    }

    fn activity_has_internal_transfer_marker(activity: &Activity, group_id: &str) -> bool {
        let explicit_internal = activity
            .metadata
            .as_ref()
            .and_then(|metadata| metadata.get("flow"))
            .and_then(|flow| flow.get("is_external"))
            .and_then(|value| value.as_bool())
            == Some(false);

        let wealthfolio_internal = activity
            .metadata
            .as_ref()
            .and_then(|metadata| metadata.get("transfer"))
            .and_then(|transfer| transfer.get("source"))
            .and_then(|value| value.as_str())
            == Some("wealthfolio");

        explicit_internal
            || wealthfolio_internal
            || Self::transfer_group_is_legacy_wealthfolio(group_id)
    }

    fn is_valid_internal_transfer_pair(pair: &TransferPair) -> bool {
        if pair.group_id.trim().is_empty() {
            return false;
        }

        Self::activity_has_internal_transfer_marker(&pair.transfer_in, &pair.group_id)
            && Self::activity_has_internal_transfer_marker(&pair.transfer_out, &pair.group_id)
    }

    fn is_cash_transfer_pair(pair: &TransferPair) -> bool {
        pair.transfer_in.asset_id.is_none() && pair.transfer_out.asset_id.is_none()
    }

    // Provider records have their own posting dates and descriptions. A
    // source record on either leg also protects mixed manual/provider pairs;
    // record IDs need not differ, since providers can scope them by account.
    fn transfer_pair_has_source_records(pair: &TransferPair) -> bool {
        [&pair.transfer_out, &pair.transfer_in].iter().any(|leg| {
            leg.source_record_id
                .as_deref()
                .is_some_and(|id| !id.trim().is_empty())
        })
    }

    fn transfer_pair_shares_date(pair: &TransferPair) -> bool {
        !Self::transfer_pair_has_source_records(pair)
            || crate::activities::is_same_account_cash_fx_conversion(
                &pair.transfer_in,
                &pair.transfer_out,
            )
    }

    fn transfer_pair_response(pair: TransferPair) -> InternalTransferPairResponse {
        InternalTransferPairResponse {
            transfer_out: pair.transfer_out,
            transfer_in: pair.transfer_in,
        }
    }

    fn transfer_match_tolerance() -> Decimal {
        Decimal::new(1, 6)
    }

    fn opposite_transfer_type(activity_type: &str) -> Option<&'static str> {
        match activity_type {
            ACTIVITY_TYPE_TRANSFER_IN => Some(ACTIVITY_TYPE_TRANSFER_OUT),
            ACTIVITY_TYPE_TRANSFER_OUT => Some(ACTIVITY_TYPE_TRANSFER_IN),
            _ => None,
        }
    }

    /// The transfer leg a cash flow becomes when converted into a transfer:
    /// money leaving the account becomes TRANSFER_OUT, money arriving TRANSFER_IN.
    fn cash_flow_transfer_type(activity: &Activity) -> Option<&'static str> {
        if Self::non_cash_transfer_asset_key(activity).is_some() {
            return None;
        }
        match activity.effective_type() {
            ACTIVITY_TYPE_WITHDRAWAL | ACTIVITY_TYPE_TRANSFER_OUT => {
                Some(ACTIVITY_TYPE_TRANSFER_OUT)
            }
            ACTIVITY_TYPE_DEPOSIT | ACTIVITY_TYPE_TRANSFER_IN => Some(ACTIVITY_TYPE_TRANSFER_IN),
            _ => None,
        }
    }

    /// The transfer `activity` becomes when converted: a cash flow's, or a
    /// payment for a credit card's refund or credit. A card holds no deposits,
    /// so a payment towards it can only have been saved as a credit.
    fn conversion_transfer_type(&self, activity: &Activity) -> Result<Option<&'static str>> {
        if let Some(transfer_type) = Self::cash_flow_transfer_type(activity) {
            return Ok(Some(transfer_type));
        }
        if activity.effective_type() != ACTIVITY_TYPE_CREDIT
            || Self::non_cash_transfer_asset_key(activity).is_some()
        {
            return Ok(None);
        }
        let account = self.account_service.get_account(&activity.account_id)?;
        Ok(is_liability_account_type(&account.account_type).then_some(ACTIVITY_TYPE_TRANSFER_IN))
    }

    fn is_in_transfer_pair(&self, activity: &Activity) -> Result<bool> {
        let Some(group_id) = activity
            .source_group_id
            .as_deref()
            .filter(|value| !value.trim().is_empty())
        else {
            return Ok(false);
        };
        let group = self
            .activity_repository
            .get_activities_by_source_group_id(group_id)?;
        Ok(TransferPairResolution::from_activities(&group)
            .pair_for_activity(&activity.id)
            .is_some())
    }

    /// Changes only the type, keeping every other stored field. Broker-synced
    /// rows keep their base type and store the change as a type override.
    /// Validates a conversion request and lists the rows it retypes and creates.
    fn plan_conversion(&self, request: &ConvertToTransferRequest) -> Result<ConversionPlan> {
        let source = self
            .activity_repository
            .get_activity(&request.activity_id)?;
        let source_type = self.conversion_transfer_type(&source)?.ok_or_else(|| {
            Self::invalid_activity_data(
                "Only cash deposits, withdrawals, transfers and card credits can become a transfer",
            )
        })?;
        if source.status == ActivityStatus::Void {
            return Err(Self::invalid_activity_data(
                "A voided activity cannot become a transfer",
            ));
        }
        if self.is_in_transfer_pair(&source)? {
            return Err(Self::invalid_activity_data(
                "Activity is already linked to a transfer",
            ));
        }
        let counterpart_type = match source_type {
            ACTIVITY_TYPE_TRANSFER_OUT => ACTIVITY_TYPE_TRANSFER_IN,
            _ => ACTIVITY_TYPE_TRANSFER_OUT,
        };

        let mut updates = Vec::new();
        let mut creates = Vec::new();
        if source.effective_type() != source_type {
            updates.push(Self::transfer_retype_update(&source, source_type));
        }

        let counterpart = match (
            request.counterpart_activity_id.as_deref(),
            request.counterpart_account_id.as_deref(),
        ) {
            (Some(counterpart_id), None) => {
                let counterpart = self.activity_repository.get_activity(counterpart_id)?;
                if Self::cash_flow_transfer_type(&counterpart) != Some(counterpart_type) {
                    return Err(Self::invalid_activity_data(
                        "The other side must be a cash flow in the opposite direction",
                    ));
                }
                if !counterpart.is_posted() {
                    return Err(Self::invalid_activity_data(
                        "The other side must be a posted activity",
                    ));
                }
                if counterpart.account_id == source.account_id {
                    return Err(Self::invalid_activity_data(
                        "The other side must be in a different account",
                    ));
                }
                if self.is_in_transfer_pair(&counterpart)? {
                    return Err(Self::invalid_activity_data(
                        "The other side is already linked to a transfer",
                    ));
                }
                if counterpart.effective_type() != counterpart_type {
                    updates.push(Self::transfer_retype_update(&counterpart, counterpart_type));
                }
                Some(counterpart)
            }
            (None, Some(account_id)) => {
                if account_id == source.account_id {
                    return Err(Self::invalid_activity_data(
                        "The other side must be in a different account",
                    ));
                }
                let account = self.account_service.get_account(account_id)?;
                let source_amount = source
                    .amount
                    .map(|amount| amount.abs())
                    .filter(|amount| !amount.is_zero())
                    .ok_or_else(|| Self::invalid_activity_data("Activity has no amount"))?;
                let amount = if account.currency.eq_ignore_ascii_case(&source.currency) {
                    source_amount
                } else {
                    request
                        .counterpart_amount
                        .filter(|amount| amount.is_sign_positive() && !amount.is_zero())
                        .ok_or_else(|| {
                            Self::invalid_activity_data(
                                "Amount in the other account's currency is required",
                            )
                        })?
                };
                creates.push(NewActivity {
                    payee: None,
                    description: source.description.clone(),
                    id: None,
                    account_id: account.id.clone(),
                    asset: None,
                    activity_type: counterpart_type.to_string(),
                    subtype: None,
                    activity_date: source.activity_date.to_rfc3339(),
                    quantity: None,
                    unit_price: None,
                    currency: account.currency.clone(),
                    fee: None,
                    tax: None,
                    amount: Some(amount),
                    status: None,
                    notes: source.notes.clone(),
                    fx_rate: None,
                    metadata: Self::internal_transfer_metadata(),
                    needs_review: None,
                    source_system: Some("MANUAL".to_string()),
                    source_record_id: None,
                    source_group_id: None,
                    idempotency_key: None,
                    import_run_id: None,
                });
                None
            }
            _ => {
                return Err(Self::invalid_activity_data(
                    "Choose either an existing activity or an account for the other side",
                ));
            }
        };

        Ok(ConversionPlan {
            source,
            counterpart,
            updates,
            creates,
        })
    }

    fn transfer_retype_update(activity: &Activity, activity_type: &str) -> ActivityUpdate {
        ActivityUpdate {
            unlink_transfer_pair_id: None,
            retype: false,
            unlink_transfer_group_id: None,
            split_review: None,
            id: activity.id.clone(),
            account_id: activity.account_id.clone(),
            asset: None,
            activity_type: activity_type.to_string(),
            // Deposit and withdrawal subtypes do not apply to transfers.
            subtype: Some(String::new()),
            activity_date: activity.activity_date.to_rfc3339(),
            quantity: None,
            unit_price: None,
            currency: activity.currency.clone(),
            fee: None,
            tax: None,
            amount: None,
            status: None,
            needs_review: None,
            notes: None,
            description: None,
            fx_rate: None,
            metadata: Self::internal_transfer_metadata(),
        }
    }

    fn non_cash_transfer_asset_key(activity: &Activity) -> Option<String> {
        activity
            .asset_id
            .as_deref()
            .map(str::trim)
            .filter(|asset_id| !asset_id.is_empty())
            .filter(|asset_id| !is_cash_symbol(asset_id))
            .map(str::to_uppercase)
    }

    fn is_security_transfer_activity(activity: &Activity) -> bool {
        matches!(
            activity.effective_type(),
            ACTIVITY_TYPE_TRANSFER_IN | ACTIVITY_TYPE_TRANSFER_OUT
        ) && Self::non_cash_transfer_asset_key(activity).is_some()
    }

    fn transfer_abs_value(activity: &Activity) -> Option<Decimal> {
        activity.amount.map(|value| value.abs())
    }

    fn decimals_match(left: Option<Decimal>, right: Option<Decimal>) -> bool {
        match (left, right) {
            (Some(left), Some(right)) => {
                (left.abs() - right.abs()).abs() <= Self::transfer_match_tolerance()
            }
            _ => false,
        }
    }

    fn transfer_date_diff_days(left: &Activity, right: &Activity) -> i64 {
        (left.activity_date.date_naive() - right.activity_date.date_naive())
            .num_days()
            .abs()
    }

    /// Score and starting confidence by day gap. Only `rate_transfer_candidates`
    /// raises a candidate to "high", once the match is certain.
    fn transfer_candidate_score(day_diff: i64) -> (i32, String) {
        let score = (100 - (day_diff as i32 * 10)).max(1);
        let confidence = if day_diff <= 3 { "medium" } else { "low" };
        (score, confidence.to_string())
    }

    /// Both booked at the same sub-second instant, as brokers that book both
    /// legs of an internal transfer at once do (Wealthsimple, to the
    /// millisecond). A whole-second time may be a date entered without one.
    fn same_transfer_instant(left: &Activity, right: &Activity) -> bool {
        left.activity_date == right.activity_date
            && left.activity_date.timestamp_subsec_nanos() != 0
    }

    /// How closely `candidate` lines up with `source` when the two could be a
    /// certain pair: two transfers matching with no warning (so on the same
    /// day), not a same-account conversion. `None` when they cannot be.
    fn certain_match_timing(
        source: &Activity,
        candidate: &TransferMatchCandidate,
    ) -> Option<TransferMatchTiming> {
        let is_transfer = |activity: &Activity| {
            matches!(
                activity.effective_type(),
                ACTIVITY_TYPE_TRANSFER_IN | ACTIVITY_TYPE_TRANSFER_OUT
            )
        };
        if !is_transfer(source)
            || !is_transfer(&candidate.activity)
            || candidate.match_kind == "cash_fx_conversion"
            || !candidate.warning_codes.is_empty()
        {
            return None;
        }
        Some(
            if Self::same_transfer_instant(source, &candidate.activity) {
                TransferMatchTiming::SameInstant
            } else {
                TransferMatchTiming::SameDay
            },
        )
    }

    /// Whether a transfer other than `source`, of its type, matches
    /// `candidate` at least as closely as `level`.
    fn has_rival_transfer_source(
        source: &Activity,
        candidate: &Activity,
        level: TransferMatchTiming,
        population: &[&Activity],
    ) -> bool {
        let day = candidate.activity_date.date_naive();
        population.iter().any(|other| {
            other.id != source.id
                && other.effective_type() == source.effective_type()
                && other.activity_date.date_naive() == day
                && Self::build_transfer_match_candidate(candidate, other, 0)
                    .and_then(|rival| Self::certain_match_timing(candidate, &rival))
                    .is_some_and(|timing| timing >= level)
        })
    }

    /// Raises a candidate to "high" when the match is certain: one-to-one in
    /// both directions at the same sub-second instant, or else on the same
    /// day, and neither side marked external, since the marker may be the
    /// user's. A same-day match that is not one-to-one gets a warning.
    fn rate_transfer_candidates(
        source: &Activity,
        candidates: &mut [TransferMatchCandidate],
        population: &[&Activity],
    ) {
        let timings: Vec<Option<TransferMatchTiming>> = candidates
            .iter()
            .map(|candidate| Self::certain_match_timing(source, candidate))
            .collect();
        for (candidate, timing) in candidates.iter_mut().zip(&timings) {
            let Some(timing) = *timing else {
                continue;
            };
            let one_to_one = |level: TransferMatchTiming| {
                timings
                    .iter()
                    .filter(|other| other.is_some_and(|other| other >= level))
                    .count()
                    == 1
                    && !Self::has_rival_transfer_source(
                        source,
                        &candidate.activity,
                        level,
                        population,
                    )
            };
            let certain = (timing == TransferMatchTiming::SameInstant
                && one_to_one(TransferMatchTiming::SameInstant))
                || one_to_one(TransferMatchTiming::SameDay);
            if !certain {
                let warning = TransferMatchWarning::AnotherMatch;
                candidate.warnings.push(warning.text());
                candidate.warning_codes.push(warning);
            } else if !source.is_external_transfer() && !candidate.activity.is_external_transfer() {
                candidate.confidence = "high".to_string();
            }
        }
    }

    /// Counterparts `source` could be linked with, best first: posted
    /// activities of `counterpart_types`, not already in a pair, within
    /// `window_days`.
    fn transfer_match_candidates(
        source: &Activity,
        counterpart_types: &[&str],
        pool: &TransferCandidatePool<'_>,
        window_days: i64,
        limit: usize,
    ) -> Vec<TransferMatchCandidate> {
        // Candidates, and the transfers that could rival `source` for one. A
        // rival falls on a candidate's day, so it is in the window too.
        let population: Vec<&Activity> = pool
            .within_days(source.activity_date.date_naive(), window_days)
            .filter(|activity| {
                let activity_type = activity.effective_type();
                counterpart_types.contains(&activity_type)
                    || activity_type == source.effective_type()
            })
            .collect();
        let mut candidates: Vec<TransferMatchCandidate> = population
            .iter()
            .filter(|candidate| {
                candidate.id != source.id && counterpart_types.contains(&candidate.effective_type())
            })
            .filter_map(|candidate| {
                let day_diff = Self::transfer_date_diff_days(source, candidate);
                Self::build_transfer_match_candidate(source, candidate, day_diff)
            })
            .collect();
        Self::rate_transfer_candidates(source, &mut candidates, &population);

        let time_gap = |candidate: &TransferMatchCandidate| {
            (candidate.activity.activity_date - source.activity_date).abs()
        };
        candidates.sort_by(|left, right| {
            (right.confidence == "high")
                .cmp(&(left.confidence == "high"))
                .then_with(|| right.score.cmp(&left.score))
                .then_with(|| time_gap(left).cmp(&time_gap(right)))
                .then_with(|| {
                    left.activity
                        .activity_date
                        .cmp(&right.activity.activity_date)
                })
                .then_with(|| left.activity.id.cmp(&right.activity.id))
        });
        candidates.truncate(limit);
        candidates
    }

    /// Every activity, the pairs they resolve to, and the accounts a scan
    /// reads: transfers come from the active accounts the Health Center
    /// checks, candidates from the non-archived accounts the Link Transfer
    /// dialog offers. A pair can cross into an archived account, so pairs are
    /// resolved over every account.
    fn load_transfer_scan(
        activity_repository: &dyn ActivityRepositoryTrait,
        account_service: &dyn AccountServiceTrait,
    ) -> Result<TransferScan> {
        let every_activity = activity_repository.get_activities_including_archived_accounts()?;
        let transfer_resolution = TransferPairResolution::from_activities(&every_activity);
        let account_ids = |accounts: Vec<Account>| -> HashSet<String> {
            accounts.into_iter().map(|account| account.id).collect()
        };
        Ok(TransferScan {
            every_activity,
            transfer_resolution,
            active_account_ids: account_ids(account_service.get_active_non_archived_accounts()?),
            open_account_ids: account_ids(account_service.get_non_archived_accounts()?),
        })
    }

    /// The scan behind `find_unlinked_transfers`.
    fn scan_unlinked_transfers(
        activity_repository: &dyn ActivityRepositoryTrait,
        account_service: &dyn AccountServiceTrait,
        request: UnlinkedTransfersRequest,
    ) -> Result<UnlinkedTransfers> {
        let scan = Self::load_transfer_scan(activity_repository, account_service)?;
        let window_days = request.window_days.unwrap_or(7).clamp(0, 90);
        let candidate_limit = request.candidate_limit.unwrap_or(3).clamp(1, 25);
        let limit = request.limit.unwrap_or(25).clamp(1, 100);

        let in_scope = |activity: &Activity, state: TransferLinkState| {
            let date = activity.activity_date.date_naive();
            state.is_unlinked()
                && request
                    .link_states
                    .as_deref()
                    .is_none_or(|states| states.contains(&state))
                && request
                    .activity_id
                    .as_deref()
                    .is_none_or(|id| activity.id == id)
                && request
                    .account_id
                    .as_deref()
                    .is_none_or(|id| activity.account_id == id)
                && request.start_date.is_none_or(|start| date >= start)
                && request.end_date.is_none_or(|end| date <= end)
        };
        let sources: Vec<(&Activity, TransferLinkState, &'static str)> = scan
            .unlinked_transfers()
            .filter_map(|(activity, state)| {
                let opposite_type = Self::opposite_transfer_type(activity.effective_type())?;
                in_scope(activity, state).then_some((activity, state, opposite_type))
            })
            .collect();

        let total = sources.len();
        let pool = TransferCandidatePool::new(scan.open_activities(), &scan.transfer_resolution);
        let transfers = sources
            .into_iter()
            .skip(request.offset.unwrap_or(0))
            .take(limit)
            .map(|(source, link_state, opposite_type)| UnlinkedTransfer {
                activity: source.clone(),
                link_state,
                candidates: Self::transfer_match_candidates(
                    source,
                    &[opposite_type],
                    &pool,
                    window_days,
                    candidate_limit,
                ),
            })
            .collect();
        let linked = request.activity_id.as_deref().and_then(|id| {
            let pair = scan.transfer_resolution.pair_for_activity(id)?;
            let (activity, counterpart) = if pair.transfer_in.id == id {
                (&pair.transfer_in, &pair.transfer_out)
            } else {
                (&pair.transfer_out, &pair.transfer_in)
            };
            Some(LinkedTransfer {
                counterpart_id: counterpart.id.clone(),
                link_state: scan.transfer_resolution.link_state(activity)?,
            })
        });
        Ok(UnlinkedTransfers {
            transfers,
            total,
            linked,
        })
    }

    /// The review behind `review_transfer_matches`, over the transfers the
    /// Health Center reports. A cash transfer's candidates include the
    /// opposite deposit or withdrawal, which converting would make its other
    /// side.
    fn build_transfer_match_review(
        activity_repository: &dyn ActivityRepositoryTrait,
        account_service: &dyn AccountServiceTrait,
    ) -> Result<TransferMatchReview> {
        const WINDOW_DAYS: i64 = 7;
        const CANDIDATES_SHOWN: usize = 3;

        let scan = Self::load_transfer_scan(activity_repository, account_service)?;
        // Only a cash deposit or withdrawal can be converted.
        let pool = TransferCandidatePool::new(
            scan.open_activities().filter(|candidate| {
                !matches!(
                    candidate.effective_type(),
                    ACTIVITY_TYPE_DEPOSIT | ACTIVITY_TYPE_WITHDRAWAL
                ) || Self::cash_flow_transfer_type(candidate).is_some()
            }),
            &scan.transfer_resolution,
        );
        let rows: Vec<(&Activity, TransferLinkState, Vec<TransferMatchCandidate>)> = scan
            .unlinked_transfers()
            .filter(|(_, state)| {
                matches!(
                    state,
                    TransferLinkState::NeedsCounterpart | TransferLinkState::BrokenLink
                )
            })
            .filter_map(|(source, state)| {
                let opposite_transfer = Self::opposite_transfer_type(source.effective_type())?;
                let opposite_cash_flow = if opposite_transfer == ACTIVITY_TYPE_TRANSFER_IN {
                    ACTIVITY_TYPE_DEPOSIT
                } else {
                    ACTIVITY_TYPE_WITHDRAWAL
                };
                let candidates = Self::transfer_match_candidates(
                    source,
                    &[opposite_transfer, opposite_cash_flow],
                    &pool,
                    WINDOW_DAYS,
                    // All of them: rows drop the legs of certain pairs
                    // before keeping CANDIDATES_SHOWN.
                    usize::MAX,
                );
                Some((source, state, candidates))
            })
            .collect();

        let mut review = TransferMatchReview::default();
        let mut covered: HashSet<&str> = HashSet::new();
        for (source, link_state, candidates) in &rows {
            let Some(certain) = candidates
                .iter()
                .find(|candidate| candidate.confidence == "high")
            else {
                continue;
            };
            // The other side reaches the same pair from its own row.
            if covered.contains(source.id.as_str()) {
                continue;
            }
            covered.insert(&source.id);
            covered.insert(&certain.activity.id);
            review.certain.push(UnlinkedTransfer {
                activity: (*source).clone(),
                link_state: *link_state,
                candidates: vec![certain.clone()],
            });
        }

        let is_open =
            |candidate: &&TransferMatchCandidate| !covered.contains(candidate.activity.id.as_str());
        let row_index: HashMap<&str, usize> = rows
            .iter()
            .enumerate()
            .map(|(index, (source, _, _))| (source.id.as_str(), index))
            .collect();
        let mut shown: HashSet<&str> = HashSet::new();
        for (source, link_state, candidates) in &rows {
            if covered.contains(source.id.as_str()) || shown.contains(source.id.as_str()) {
                continue;
            }
            let candidates: Vec<TransferMatchCandidate> = candidates
                .iter()
                .filter(is_open)
                .take(CANDIDATES_SHOWN)
                .cloned()
                .collect();
            // Two transfers that are each other's best candidate share a row.
            if let Some((best_source, _, best_candidates)) = candidates
                .first()
                .and_then(|best| row_index.get(best.activity.id.as_str()))
                .map(|index| &rows[*index])
            {
                if best_candidates
                    .iter()
                    .find(is_open)
                    .is_some_and(|candidate| candidate.activity.id == source.id)
                {
                    shown.insert(&best_source.id);
                }
            }
            shown.insert(&source.id);
            review.needs_review.push(UnlinkedTransfer {
                activity: (*source).clone(),
                link_state: *link_state,
                candidates,
            });
        }

        // A card payment a sync saved as the card's refund or credit: the same
        // amount left another, non-card account within the window. Never
        // certain, since a real refund can match a withdrawal by chance. Only a
        // withdrawal: a one-sided transfer has its own row, so offering it here
        // too would show one leg twice.
        // Any open card, active or not, so no card's charge is offered as the
        // bank side. Only an active card's credits are listed.
        let card_account_ids: HashSet<String> = account_service
            .get_non_archived_accounts()?
            .into_iter()
            .filter(|account| is_liability_account_type(&account.account_type))
            .map(|account| account.id)
            .collect();
        let card_credits = scan.every_activity.iter().filter(|activity| {
            activity.is_posted()
                && card_account_ids.contains(&activity.account_id)
                && scan.active_account_ids.contains(&activity.account_id)
                && activity.effective_type() == ACTIVITY_TYPE_CREDIT
                && Self::non_cash_transfer_asset_key(activity).is_none()
        });
        for source in card_credits {
            let candidates: Vec<TransferMatchCandidate> = Self::transfer_match_candidates(
                source,
                &[ACTIVITY_TYPE_WITHDRAWAL],
                &pool,
                WINDOW_DAYS,
                usize::MAX,
            )
            .into_iter()
            .filter(|candidate| {
                !card_account_ids.contains(&candidate.activity.account_id)
                    && !covered.contains(candidate.activity.id.as_str())
            })
            .take(CANDIDATES_SHOWN)
            .collect();
            if candidates.is_empty() {
                continue;
            }
            review.needs_review.push(UnlinkedTransfer {
                activity: source.clone(),
                link_state: TransferLinkState::NeedsCounterpart,
                candidates,
            });
        }
        Ok(review)
    }

    fn build_transfer_match_candidate(
        source: &Activity,
        candidate: &Activity,
        day_diff: i64,
    ) -> Option<TransferMatchCandidate> {
        let source_is_security = Self::is_security_transfer_activity(source);
        let candidate_is_security = Self::is_security_transfer_activity(candidate);
        let (score, confidence) = Self::transfer_candidate_score(day_diff);
        let mut reasons = Vec::new();
        let mut warnings = Vec::new();
        let date_signal = |reasons: &mut Vec<TransferMatchReason>,
                           warnings: &mut Vec<TransferMatchWarning>| {
            if day_diff != 0 {
                warnings.push(TransferMatchWarning::DatesDiffer { days: day_diff });
            } else if Self::same_transfer_instant(source, candidate) {
                reasons.push(TransferMatchReason::SameTime);
            } else {
                reasons.push(TransferMatchReason::SameDate);
            }
        };
        let is_same_account_cash_fx =
            crate::activities::is_same_account_cash_fx_conversion(source, candidate)
                || crate::activities::is_same_account_cash_fx_conversion(candidate, source);

        if source.account_id == candidate.account_id && !is_same_account_cash_fx {
            return None;
        }

        let match_kind = if source_is_security || candidate_is_security {
            let source_asset = Self::non_cash_transfer_asset_key(source)?;
            let candidate_asset = Self::non_cash_transfer_asset_key(candidate)?;
            if source_asset != candidate_asset {
                return None;
            }
            if !Self::decimals_match(source.quantity, candidate.quantity) {
                return None;
            }
            reasons.push(TransferMatchReason::SameAsset);
            reasons.push(TransferMatchReason::SameQuantity);
            if source.currency != candidate.currency {
                warnings.push(TransferMatchWarning::CurrenciesDiffer {
                    source: source.currency.clone(),
                    candidate: candidate.currency.clone(),
                });
            }
            if let (Some(source_price), Some(candidate_price)) =
                (source.unit_price, candidate.unit_price)
            {
                let max = source_price.abs().max(candidate_price.abs());
                if !max.is_zero()
                    && (source_price.abs() - candidate_price.abs()).abs() / max > Decimal::new(1, 2)
                {
                    warnings.push(TransferMatchWarning::PricesDiffer);
                }
            }
            date_signal(&mut reasons, &mut warnings);
            "security"
        } else if is_same_account_cash_fx {
            reasons.push(TransferMatchReason::SameAccount);
            reasons.push(TransferMatchReason::CashFxConversion);
            date_signal(&mut reasons, &mut warnings);
            "cash_fx_conversion"
        } else {
            if !source.currency.eq_ignore_ascii_case(&candidate.currency) {
                return None;
            }
            if !Self::decimals_match(
                Self::transfer_abs_value(source),
                Self::transfer_abs_value(candidate),
            ) {
                return None;
            }
            reasons.push(TransferMatchReason::SameAmount);
            reasons.push(TransferMatchReason::SameCurrency);
            date_signal(&mut reasons, &mut warnings);
            "cash"
        };

        Some(TransferMatchCandidate {
            activity: candidate.clone(),
            match_kind: match_kind.to_string(),
            confidence,
            score,
            reasons: reasons
                .iter()
                .map(|reason| reason.text().to_string())
                .collect(),
            warnings: warnings.iter().map(TransferMatchWarning::text).collect(),
            reason_codes: reasons,
            warning_codes: warnings,
        })
    }

    /// Links one pair of the batch. Only posted transfers count in
    /// calculations: a pending, draft or void side would hide its posted
    /// other side as an internal transfer.
    async fn link_posted_transfer_pair(
        &self,
        pair: TransferPairLinkRequest,
    ) -> Result<(Activity, Activity)> {
        let ids = [
            pair.activity_a_id.trim().to_string(),
            pair.activity_b_id.trim().to_string(),
        ];
        for id in &ids {
            if !self.activity_repository.get_activity(id)?.is_posted() {
                return Err(Self::invalid_activity_data(format!(
                    "Activity {id} is not posted; only posted transfers can be linked"
                )));
            }
        }
        let [activity_a_id, activity_b_id] = ids;
        self.activity_repository
            .link_transfer_activities(activity_a_id, activity_b_id)
            .await
    }

    fn load_internal_transfer_pair_for_activity(
        &self,
        activity_id: &str,
    ) -> Result<Option<TransferPair>> {
        let activity = self.activity_repository.get_activity(activity_id)?;
        let Some(group_id) = activity
            .source_group_id
            .as_deref()
            .filter(|value| !value.trim().is_empty())
        else {
            return Ok(None);
        };

        let group_activities = self
            .activity_repository
            .get_activities_by_source_group_id(group_id)?;

        if group_activities.len() != 2 {
            return Ok(None);
        }

        let resolution =
            crate::activities::TransferPairResolution::from_activities(&group_activities);
        let Some(pair) = resolution.pair_for_activity(activity_id).cloned() else {
            return Ok(None);
        };

        if Self::is_valid_internal_transfer_pair(&pair) {
            Ok(Some(pair))
        } else {
            Ok(None)
        }
    }

    /// The conversion `activity_id` is a row of (rules R7.5), with its rows
    /// as stored.
    fn load_conversion_pair_for_activity(
        &self,
        activity_id: &str,
    ) -> Result<Option<ConversionPair>> {
        let activity = self.activity_repository.get_activity(activity_id)?;
        let Some(group_id) = activity
            .source_group_id
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        else {
            return Ok(None);
        };
        if !is_conversion_row(&activity) {
            return Ok(None);
        }
        let group_activities = self
            .activity_repository
            .get_activities_by_source_group_id(group_id)?;
        Ok(
            ConversionPairResolution::from_activities(
                &group_activities,
                self.configured_timezone(),
            )
            .pair_for_activity(activity_id)
            .cloned(),
        )
    }

    /// The other row's update when `existing` is a row of a conversion: the
    /// rows stay one conversion, so an edit keeps this row's type and
    /// subtype, and the other row follows its account, day, lifecycle,
    /// review state and notes. Its own asset and units stay as they are.
    fn conversion_counterpart_update(
        update: &ActivityUpdate,
        existing: &Activity,
        pair: &ConversionPair,
        timezone: Tz,
    ) -> Result<Option<ActivityUpdate>> {
        let Some(counterpart) = pair.counterpart(&existing.id) else {
            return Ok(None);
        };
        let keeps_subtype = match update.subtype.as_deref().map(str::trim) {
            None => true,
            Some(subtype) => {
                NewActivity::canonicalize_subtype(Some(subtype))
                    == NewActivity::canonicalize_subtype(existing.subtype.as_deref())
            }
        };
        if !update
            .activity_type
            .eq_ignore_ascii_case(ACTIVITY_TYPE_ADJUSTMENT)
            || !keeps_subtype
        {
            return Err(Self::invalid_activity_data(
                "A conversion row keeps its type and subtype; delete the conversion to record something else",
            ));
        }
        let status_transition = update
            .status
            .clone()
            .filter(|status| *status != existing.status);
        // A voided counterpart counts toward nothing, so it leaves the review
        // queue even when the primary was not in it.
        let review_transition = update
            .needs_review
            .filter(|review| *review != existing.needs_review)
            .or_else(|| {
                (status_transition == Some(ActivityStatus::Void) && counterpart.needs_review)
                    .then_some(false)
            });
        let counterpart_status = status_transition.or_else(|| {
            (review_transition == Some(false) && counterpart.status == ActivityStatus::Draft)
                .then_some(ActivityStatus::Posted)
        });
        // The pair folds at its first row: the other row moves only when the
        // edit moves this one, so an edit of anything else keeps its place.
        let moved = Self::prospective_activity_date(&update.activity_date, timezone)
            != existing.activity_date;
        let counterpart_date = if moved {
            update.activity_date.clone()
        } else {
            counterpart.activity_date.to_rfc3339()
        };
        Ok(Some(ActivityUpdate {
            unlink_transfer_pair_id: None,
            retype: false,
            unlink_transfer_group_id: None,
            split_review: update.split_review.clone(),
            id: counterpart.id.clone(),
            account_id: update.account_id.clone(),
            asset: Self::activity_asset_input(counterpart),
            activity_type: counterpart.effective_type().to_string(),
            subtype: None,
            activity_date: counterpart_date,
            quantity: None,
            unit_price: None,
            currency: counterpart.currency.clone(),
            fee: None,
            tax: None,
            amount: None,
            status: counterpart_status,
            needs_review: review_transition,
            notes: update.notes.clone(),
            // Each row keeps its own source's text.
            description: None,
            fx_rate: None,
            metadata: None,
        }))
    }

    /// Rejects writes that break a conversion (rules R7.5): after the writes,
    /// with the stored rows of their groups, a conversion that was paired
    /// stays paired, a created conversion row pairs, and a conversion's group
    /// holds its two rows only. A row already unpaired may still be edited, so
    /// broken data can be repaired.
    fn check_conversion_writes(
        &self,
        creates: &[NewActivity],
        updates: &[ActivityUpdate],
        deletes: &[String],
    ) -> Result<()> {
        let timezone = self.configured_timezone();
        let mut written: Vec<Activity> = Vec::new();
        let mut created_conversions: Vec<String> = Vec::new();
        for (index, create) in creates.iter().enumerate() {
            let row = Self::prospective_new_activity(create, index, timezone);
            if is_conversion_row(&row) {
                created_conversions.push(row.id.clone());
            }
            written.push(row);
        }
        for update in updates {
            // Loaded as the update paths load it, archived accounts included.
            let existing = self.activity_repository.get_activity(&update.id)?;
            let row = Self::prospective_updated_activity(&existing, update, timezone);
            // A row an edit makes a conversion row pairs, as a created one.
            if is_conversion_row(&row) && !is_conversion_row(&existing) {
                created_conversions.push(row.id.clone());
            }
            written.push(row);
        }
        let group = |row: &Activity| {
            row.source_group_id
                .as_deref()
                .map(str::trim)
                .filter(|group| !group.is_empty())
                .map(str::to_string)
        };
        if written
            .iter()
            .any(|row| created_conversions.contains(&row.id) && group(row).is_none())
        {
            return Err(Self::invalid_activity_data(
                "A conversion is written as a pair: a conversion row must be linked to its other row by a group",
            ));
        }
        let groups: Vec<String> = written
            .iter()
            .filter_map(group)
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        if groups.is_empty() {
            return Ok(());
        }
        let stored = self
            .activity_repository
            .get_activities_by_source_group_ids(&groups)?;
        if created_conversions.is_empty() && !stored.iter().any(is_conversion_row) {
            return Ok(());
        }
        let before = ConversionPairResolution::from_activities(&stored, timezone);
        let mut after_rows: HashMap<String, Activity> = stored
            .iter()
            .map(|row| (row.id.clone(), row.clone()))
            .collect();
        for row in &written {
            after_rows.insert(row.id.clone(), row.clone());
        }
        for delete in deletes {
            after_rows.remove(delete);
        }
        let after_rows: Vec<Activity> = after_rows.into_values().collect();
        // Deleting a row deletes its whole group, so a conversion's group holds
        // its two rows only, whatever their status: checked for the groups of
        // created rows and of rows an edit makes conversion rows.
        let joined_groups = written
            .iter()
            .enumerate()
            .filter(|(index, row)| *index < creates.len() || created_conversions.contains(&row.id))
            .filter_map(|(_, row)| group(row));
        for created_group in joined_groups {
            let members: Vec<&Activity> = after_rows
                .iter()
                .filter(|row| group(row).as_deref() == Some(created_group.as_str()))
                .collect();
            if members.len() > 2 && members.iter().any(|row| is_conversion_row(row)) {
                return Err(Self::invalid_activity_data(
                    "A conversion is written as a pair: its group holds its two rows only",
                ));
            }
        }
        let after = ConversionPairResolution::from_activities(&after_rows, timezone);
        let must_pair = before
            .pairs()
            .iter()
            .flat_map(|pair| [&pair.leaving.id, &pair.arriving.id])
            .chain(created_conversions.iter())
            .filter(|id| !deletes.contains(id));
        for id in must_pair {
            if after.pair_for_activity(id).is_none() {
                let reason = after
                    .invalid_reason(id)
                    .unwrap_or("its other row is missing");
                return Err(Self::invalid_activity_data(format!(
                    "A conversion is written as a pair: {reason}"
                )));
            }
        }
        Ok(())
    }

    /// The import's conversion check (rules R7.5), one conversion at a time:
    /// each refused row's offset in `rows`, with why. A conversion row without
    /// a group is a conversion of its own. Errors other than a refusal pass.
    fn refused_conversion_imports(&self, rows: &[NewActivity]) -> Result<Vec<(usize, String)>> {
        let is_refusal =
            |err: &Error| matches!(err, Error::Activity(ActivityError::InvalidData(_)));
        match self.check_conversion_writes(rows, &[], &[]) {
            Ok(()) => return Ok(Vec::new()),
            Err(err) if !is_refusal(&err) => return Err(err),
            Err(_) => {}
        }
        let timezone = self.configured_timezone();
        let mut conversions: std::collections::BTreeMap<String, Vec<usize>> =
            std::collections::BTreeMap::new();
        for (offset, row) in rows.iter().enumerate() {
            if !is_conversion_row(&Self::prospective_new_activity(row, offset, timezone)) {
                continue;
            }
            let key = row
                .source_group_id
                .as_deref()
                .map(str::trim)
                .filter(|group| !group.is_empty())
                .map(|group| format!("group:{group}"))
                .unwrap_or_else(|| format!("row:{offset}"));
            conversions.entry(key).or_default().push(offset);
        }
        let mut refused = Vec::new();
        for offsets in conversions.values() {
            let conversion: Vec<NewActivity> =
                offsets.iter().map(|&offset| rows[offset].clone()).collect();
            match self.check_conversion_writes(&conversion, &[], &[]) {
                Ok(()) => {}
                Err(err) if is_refusal(&err) => {
                    let message = err.to_string();
                    refused.extend(offsets.iter().map(|&offset| (offset, message.clone())));
                }
                Err(err) => return Err(err),
            }
        }
        if refused.is_empty() {
            // Refused only together: every conversion row carries the refusal.
            if let Err(err) = self.check_conversion_writes(rows, &[], &[]) {
                let message = err.to_string();
                refused.extend(
                    conversions
                        .values()
                        .flatten()
                        .map(|&offset| (offset, message.clone())),
                );
                if refused.is_empty() {
                    return Err(err);
                }
            }
        }
        refused.sort_by_key(|(offset, _)| *offset);
        Ok(refused)
    }

    /// A prepared create as the row it will store, for the conversion check.
    fn prospective_new_activity(create: &NewActivity, index: usize, timezone: Tz) -> Activity {
        let activity_date = Self::prospective_activity_date(&create.activity_date, timezone);
        Activity {
            description: None,
            id: create
                .id
                .clone()
                .unwrap_or_else(|| format!("new-activity-{index}")),
            account_id: create.account_id.clone(),
            // An import may name an asset it has not resolved yet: its symbol
            // and exchange stand for it, as one ticker on two exchanges is two
            // assets.
            asset_id: create.asset.as_ref().and_then(|asset| {
                asset.id.clone().or_else(|| {
                    let symbol = asset.symbol.as_deref()?;
                    Some(match asset.exchange_mic.as_deref().map(str::trim) {
                        Some(mic) if !mic.is_empty() => {
                            format!("{symbol}@{}", canonicalize_exchange_mic(mic))
                        }
                        _ => symbol.to_string(),
                    })
                })
            }),
            activity_type: create.activity_type.clone(),
            activity_type_override: None,
            source_type: None,
            subtype: create.subtype.clone(),
            status: create.status.clone().unwrap_or_default(),
            activity_date,
            settlement_date: None,
            quantity: create.quantity,
            unit_price: create.unit_price,
            amount: create.amount,
            fee: create.fee,
            tax: create.tax,
            currency: create.currency.clone(),
            fx_rate: create.fx_rate,
            notes: None,
            metadata: None,
            source_system: create.source_system.clone(),
            source_record_id: create.source_record_id.clone(),
            source_group_id: create.source_group_id.clone(),
            idempotency_key: None,
            import_run_id: None,
            is_user_modified: false,
            needs_review: false,
            created_at: activity_date,
            updated_at: activity_date,
        }
    }

    /// A prepared update over its stored row, for the conversion check: an
    /// omitted field keeps the stored value.
    fn prospective_updated_activity(
        existing: &Activity,
        update: &ActivityUpdate,
        timezone: Tz,
    ) -> Activity {
        let mut row = existing.clone();
        row.account_id = update.account_id.clone();
        if let Some(asset) = &update.asset {
            row.asset_id = asset.id.clone();
        }
        if !update
            .activity_type
            .eq_ignore_ascii_case(existing.effective_type())
        {
            row.activity_type = update.activity_type.clone();
            row.activity_type_override = None;
        }
        match update.subtype.as_deref().map(str::trim) {
            Some("") => row.subtype = None,
            Some(subtype) => row.subtype = Some(subtype.to_string()),
            None => {}
        }
        row.activity_date = Self::prospective_activity_date(&update.activity_date, timezone);
        if let Some(quantity) = update.quantity {
            row.quantity = quantity;
        }
        if let Some(fee) = update.fee {
            row.fee = fee;
        }
        if let Some(tax) = update.tax {
            row.tax = tax;
        }
        if let Some(status) = &update.status {
            row.status = status.clone();
        }
        row
    }

    fn prospective_activity_date(activity_date: &str, timezone: Tz) -> DateTime<Utc> {
        let activity_date = activity_date.trim();
        if let Ok(day) = NaiveDate::parse_from_str(activity_date, "%Y-%m-%d") {
            return calendar_day_instant(day, timezone);
        }
        DateTime::parse_from_rfc3339(activity_date)
            .map(|instant| instant.with_timezone(&Utc))
            .unwrap_or_else(|_| Utc::now())
    }

    fn require_internal_transfer_pair_for_activity(
        &self,
        activity_id: &str,
    ) -> Result<TransferPair> {
        self.load_internal_transfer_pair_for_activity(activity_id)?
            .ok_or_else(|| {
                Self::invalid_activity_data("Activity is not a valid internal transfer pair")
            })
    }

    fn validate_internal_pair_request(
        &self,
        request: &InternalTransferPairRequest,
    ) -> Result<InternalPairValues> {
        if request.from_account_id.trim().is_empty() {
            return Err(Self::invalid_activity_data("Source account is required"));
        }
        if request.to_account_id.trim().is_empty() {
            return Err(Self::invalid_activity_data(
                "Destination account is required",
            ));
        }
        if request
            .transfer_mode
            .as_deref()
            .is_some_and(|mode| mode != "cash")
        {
            return Err(Self::invalid_activity_data(
                "Pair save currently supports internal cash transfers only",
            ));
        }

        let source_amount = request
            .source_amount
            .filter(|amount| amount.is_sign_positive() && !amount.is_zero())
            .ok_or_else(|| Self::invalid_activity_data("Source amount must be greater than 0"))?;

        let source_currency = request.source_currency.trim();
        let destination_currency = request.destination_currency.trim();
        if source_currency.is_empty() {
            return Err(Self::invalid_activity_data("Source currency is required"));
        }
        if destination_currency.is_empty() {
            return Err(Self::invalid_activity_data(
                "Destination currency is required",
            ));
        }

        self.account_service.get_account(&request.from_account_id)?;
        self.account_service.get_account(&request.to_account_id)?;

        // Normalize units together with amounts, before uppercasing (GBp != GBP).
        let (source_amount, source_currency) = normalize_amount(source_amount, source_currency);
        let (requested_destination_amount, destination_currency) = normalize_amount(
            request.destination_amount.unwrap_or_default(),
            destination_currency,
        );
        let source_currency = source_currency.to_uppercase();
        let destination_currency = destination_currency.to_uppercase();

        if request.from_account_id == request.to_account_id
            && source_currency == destination_currency
        {
            return Err(Self::invalid_activity_data(
                "Same-account cash transfers require different currencies",
            ));
        }

        let destination_amount = if source_currency == destination_currency {
            source_amount
        } else {
            Some(requested_destination_amount)
                .filter(|amount| amount.is_sign_positive() && !amount.is_zero())
                .ok_or_else(|| {
                    Self::invalid_activity_data("Destination amount must be greater than 0")
                })?
        };

        // Legacy callers may send an execution-rate hint. The two cash amounts
        // are authoritative; this is NOT an activity-to-account valuation rate.
        if source_currency != destination_currency
            && request
                .fx_rate
                .is_some_and(|rate| !rate.is_sign_positive() || rate.is_zero())
        {
            return Err(Self::invalid_activity_data("FX rate must be positive"));
        }

        Ok(InternalPairValues {
            source_amount,
            destination_amount,
            source_currency,
            destination_currency,
        })
    }

    fn build_internal_pair_create_request(
        request: &InternalTransferPairRequest,
        values: &InternalPairValues,
    ) -> Vec<NewActivity> {
        let group_id = request
            .source_group_id
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("wf-transfer-{}", Uuid::new_v4()));
        let metadata = Self::internal_transfer_metadata();

        vec![
            NewActivity {
                payee: None,
                description: request.description.clone(),
                id: None,
                account_id: request.from_account_id.clone(),
                asset: None,
                activity_type: ACTIVITY_TYPE_TRANSFER_OUT.to_string(),
                subtype: None,
                activity_date: request.activity_date.clone(),
                quantity: None,
                unit_price: None,
                currency: values.source_currency.clone(),
                fee: None,
                tax: None,
                amount: Some(values.source_amount),
                status: None,
                notes: request.notes.clone(),
                fx_rate: None,
                metadata: metadata.clone(),
                needs_review: None,
                source_system: Some("MANUAL".to_string()),
                source_record_id: None,
                source_group_id: Some(group_id.clone()),
                idempotency_key: None,
                import_run_id: None,
            },
            NewActivity {
                payee: None,
                description: request.description.clone(),
                id: None,
                account_id: request.to_account_id.clone(),
                asset: None,
                activity_type: ACTIVITY_TYPE_TRANSFER_IN.to_string(),
                subtype: None,
                activity_date: request.activity_date.clone(),
                quantity: None,
                unit_price: None,
                currency: values.destination_currency.clone(),
                fee: None,
                tax: None,
                amount: Some(values.destination_amount),
                status: None,
                notes: request.notes.clone(),
                fx_rate: None,
                metadata,
                needs_review: None,
                source_system: Some("MANUAL".to_string()),
                source_record_id: None,
                source_group_id: Some(group_id),
                idempotency_key: None,
                import_run_id: None,
            },
        ]
    }

    fn build_internal_pair_updates(
        &self,
        request: &InternalTransferPairRequest,
        pair: &TransferPair,
        values: &InternalPairValues,
    ) -> Result<Vec<ActivityUpdate>> {
        if request
            .edited_activity_id
            .as_deref()
            .is_some_and(|id| id != pair.transfer_out.id && id != pair.transfer_in.id)
        {
            return Err(Self::invalid_activity_data(
                "Edited activity must belong to the transfer pair",
            ));
        }
        // Validate shared input even when sourced legs retain their own dates.
        self.validate_and_normalize_activity_date(&request.activity_date)?;
        let metadata = Self::internal_transfer_metadata();
        // Preserve user valuation overrides only while their currency pair is unchanged.
        let valuation_rate_patch = |existing: &Activity, account_id: &str, currency: &str| {
            let old_account = self.account_service.get_account(&existing.account_id)?;
            let new_account = self.account_service.get_account(account_id)?;
            Ok::<_, Error>(
                (existing.currency != currency || old_account.currency != new_account.currency)
                    .then_some(None),
            )
        };
        let mut updates = vec![
            ActivityUpdate {
                unlink_transfer_pair_id: None,
                retype: false,
                unlink_transfer_group_id: None,
                split_review: request.split_review.clone(),
                id: pair.transfer_out.id.clone(),
                account_id: request.from_account_id.clone(),
                asset: None,
                activity_type: ACTIVITY_TYPE_TRANSFER_OUT.to_string(),
                subtype: None,
                activity_date: request.activity_date.clone(),
                quantity: Some(None),
                unit_price: Some(None),
                currency: values.source_currency.clone(),
                fee: None,
                tax: None,
                amount: Some(Some(values.source_amount)),
                status: None,
                needs_review: None,
                notes: Some(request.notes.clone()),
                description: None,
                fx_rate: valuation_rate_patch(
                    &pair.transfer_out,
                    &request.from_account_id,
                    &values.source_currency,
                )?,
                metadata: metadata.clone(),
            },
            ActivityUpdate {
                unlink_transfer_pair_id: None,
                retype: false,
                unlink_transfer_group_id: None,
                split_review: request.split_review.clone(),
                id: pair.transfer_in.id.clone(),
                account_id: request.to_account_id.clone(),
                asset: None,
                activity_type: ACTIVITY_TYPE_TRANSFER_IN.to_string(),
                subtype: None,
                activity_date: request.activity_date.clone(),
                quantity: Some(None),
                unit_price: Some(None),
                currency: values.destination_currency.clone(),
                fee: None,
                tax: None,
                amount: Some(Some(values.destination_amount)),
                status: None,
                needs_review: None,
                notes: Some(request.notes.clone()),
                description: None,
                fx_rate: valuation_rate_patch(
                    &pair.transfer_in,
                    &request.to_account_id,
                    &values.destination_currency,
                )?,
                metadata,
            },
        ];
        // Each leg keeps its own source's text: only the edited one is patched.
        for update in &mut updates {
            if request.edited_activity_id.as_deref() == Some(update.id.as_str()) {
                update.description = request.description.clone();
            }
        }
        // A sourced form edits the selected record's details. Older callers
        // without a selection preserve both records. FX dates remain shared.
        if Self::transfer_pair_has_source_records(pair) {
            for (update, leg) in updates
                .iter_mut()
                .zip([&pair.transfer_out, &pair.transfer_in])
            {
                if request.edited_activity_id.as_deref() != Some(leg.id.as_str()) {
                    // Pair edits can move into or out of same-account FX.
                    // The validated destination pair determines date sharing.
                    if request.from_account_id != request.to_account_id {
                        update.activity_date = leg.activity_date.to_rfc3339();
                    }
                    update.notes = None;
                }
            }
        }
        Ok(updates)
    }

    fn build_internal_pair_update_inputs(
        &self,
        request: &InternalTransferPairRequest,
        pair_values: &InternalPairValues,
    ) -> Result<(TransferPair, Vec<ActivityUpdate>)> {
        let transfer_out_id = request
            .transfer_out_id
            .clone()
            .ok_or_else(|| Self::invalid_activity_data("Transfer out id is required"))?;
        let transfer_in_id = request
            .transfer_in_id
            .clone()
            .ok_or_else(|| Self::invalid_activity_data("Transfer in id is required"))?;

        let pair = self.require_internal_transfer_pair_for_activity(&transfer_out_id)?;
        if pair.transfer_in.id != transfer_in_id {
            return Err(Self::invalid_activity_data(
                "Transfer legs do not belong to the same pair",
            ));
        }
        if !Self::is_cash_transfer_pair(&pair) {
            return Err(Self::invalid_activity_data(
                "Pair save currently supports internal cash transfers only",
            ));
        }

        let mut updates = self.build_internal_pair_updates(request, &pair, pair_values)?;
        for update in &mut updates {
            let existing = self.activity_repository.get_activity(&update.id)?;
            self.hydrate_and_validate_update_against_existing(update, &existing)?;
        }
        Ok((pair, updates))
    }

    fn validate_internal_cash_pair_currency_update(
        update: &ActivityUpdate,
        existing: &Activity,
        pair: &TransferPair,
    ) -> Result<()> {
        if update.unlink_transfer_pair_id.is_some() {
            return Ok(());
        }
        if Self::is_cash_transfer_pair(pair)
            && (update.account_id != existing.account_id
                || (!update.currency.is_empty() && update.currency != existing.currency)
                || (pair.transfer_out.account_id == pair.transfer_in.account_id
                    && (update.activity_type != existing.effective_type()
                        || is_securities_transfer(
                            &update.activity_type,
                            update.get_symbol_id().or(update.get_symbol_code()),
                        ))))
        {
            return Err(Self::invalid_activity_data(
                "Use the transfer pair editor to change transfer accounts or currencies",
            ));
        }
        Ok(())
    }

    fn build_counterpart_update(
        &self,
        update: &ActivityUpdate,
        existing: &Activity,
        pair: &TransferPair,
    ) -> Result<Option<ActivityUpdate>> {
        let counterpart = if existing.id == pair.transfer_in.id {
            &pair.transfer_out
        } else if existing.id == pair.transfer_out.id {
            &pair.transfer_in
        } else {
            return Ok(None);
        };

        if let Some(counterpart_id) = &update.unlink_transfer_pair_id {
            if counterpart_id != &counterpart.id {
                return Err(Self::invalid_activity_data(
                    "Transfer pair changed; refresh before editing",
                ));
            }
            // Unlinking changes only link metadata on this leg. It must never
            // enter financial preparation or projection (including type overrides).
            return Ok(None);
        }

        // Lifecycle fields are pair-level actions, but only deliberate
        // transitions travel: the grid echoes the primary's current status on
        // every save, and an ordinary edit must not disturb the counterpart's
        // own lifecycle or review state.
        let status_transition = update
            .status
            .clone()
            .filter(|status| *status != existing.status);
        // A voided counterpart counts toward nothing, so it leaves the review
        // queue even when the primary was not in it.
        let review_transition = update
            .needs_review
            .filter(|review| *review != existing.needs_review)
            .or_else(|| {
                (status_transition == Some(ActivityStatus::Void) && counterpart.needs_review)
                    .then_some(false)
            });
        // Approving a pair must also post a Draft counterpart, or its
        // lifecycle guard would reject clearing the review flag alone.
        let counterpart_status = status_transition.or_else(|| {
            (review_transition == Some(false) && counterpart.status == ActivityStatus::Draft)
                .then_some(ActivityStatus::Posted)
        });

        let mut counterpart_update = ActivityUpdate {
            unlink_transfer_pair_id: None,
            retype: false,
            unlink_transfer_group_id: None,
            split_review: update.split_review.clone(),
            id: counterpart.id.clone(),
            account_id: counterpart.account_id.clone(),
            asset: Self::activity_asset_input(counterpart),
            activity_type: counterpart.effective_type().to_string(),
            subtype: None,
            activity_date: update.activity_date.clone(),
            quantity: None,
            unit_price: None,
            currency: counterpart.currency.clone(),
            fee: None,
            tax: None,
            amount: None,
            status: counterpart_status,
            needs_review: review_transition,
            notes: update.notes.clone(),
            // Each row keeps its own source's text.
            description: None,
            fx_rate: None,
            metadata: None,
        };

        if Self::transfer_pair_has_source_records(pair) {
            if !Self::transfer_pair_shares_date(pair) {
                counterpart_update.activity_date = counterpart.activity_date.to_rfc3339();
            }
            // Omit notes so a newer edit to the untouched record survives.
            counterpart_update.notes = None;
        }

        let Some(Some(amount)) = update.amount else {
            return Ok(Some(counterpart_update));
        };

        if !Self::is_cash_transfer_pair(pair) {
            return Ok(Some(counterpart_update));
        }

        if pair.transfer_out.account_id != pair.transfer_in.account_id
            || super::is_contribution_neutral_same_account_cash_fx_conversion(
                &pair.transfer_in,
                &pair.transfer_out,
            )
        {
            // Grid saves can echo the original amount. A notes/rate-only edit
            // must not recalculate the other leg using a rounded ratio.
            if existing.amount.map(|value| value.abs()) == Some(amount.abs()) {
                return Ok(Some(counterpart_update));
            }
            let counterpart_amount = if existing.currency == counterpart.currency {
                Some(amount.abs())
            } else {
                existing
                    .amount
                    .zip(counterpart.amount)
                    .filter(|(source, destination)| !source.is_zero() && !destination.is_zero())
                    .and_then(|(source, destination)| {
                        amount
                            .abs()
                            .checked_mul(destination.abs())?
                            .checked_div(source.abs())
                    })
            }
            .ok_or_else(|| {
                Self::invalid_activity_data(
                    "Cross-currency transfer amount updates require valid existing amounts",
                )
            })?;
            counterpart_update.amount = Some(Some(counterpart_amount));
            return Ok(Some(counterpart_update));
        }

        if existing
            .currency
            .eq_ignore_ascii_case(&counterpart.currency)
        {
            counterpart_update.amount = Some(Some(amount.abs()));
            return Ok(Some(counterpart_update));
        }

        let rate = pair
            .transfer_in
            .fx_rate
            .or_else(|| update.fx_rate.flatten())
            .filter(|rate| rate.is_sign_positive() && !rate.is_zero())
            .ok_or_else(|| {
                Self::invalid_activity_data(
                    "Cross-currency transfer amount updates require a valid FX rate",
                )
            })?;

        let counterpart_amount = if existing.id == pair.transfer_out.id {
            amount.abs() * rate
        } else {
            amount.abs() / rate
        };
        counterpart_update.amount = Some(Some(counterpart_amount));

        Ok(Some(counterpart_update))
    }

    fn resolve_activity_currency(
        &self,
        activity_currency: &str,
        asset_currency: Option<&str>,
        account_currency: &str,
    ) -> String {
        resolve_currency(&[
            activity_currency,
            asset_currency.unwrap_or(""),
            account_currency,
            self.account_service
                .get_base_currency()
                .as_deref()
                .unwrap_or(""),
        ])
    }

    fn parse_import_date_for_idempotency(date: &str) -> Option<DateTime<Utc>> {
        DateTime::parse_from_rfc3339(date)
            .map(|dt| dt.with_timezone(&Utc))
            .or_else(|_| {
                NaiveDate::parse_from_str(date, "%Y-%m-%d")
                    .map(|d| Utc.from_utc_datetime(&d.and_hms_opt(0, 0, 0).unwrap_or_default()))
            })
            .ok()
    }

    fn build_import_idempotency_key(
        activity: &ActivityImport,
        default_account_id: &str,
    ) -> Option<String> {
        let account_id = activity.account_id.as_deref().unwrap_or(default_account_id);
        if let Some(source_record_id) = activity.source_record_id() {
            return Some(compute_source_record_idempotency_key(
                account_id,
                source_record_id,
            ));
        }
        let date = Self::parse_import_date_for_idempotency(&activity.date)?;

        // Use UUID when the asset already exists in the DB (set during validation).
        // Falls back to symbol@mic for new assets, matching the apply-step convention.
        let symbol = activity.symbol.trim();
        let asset_id = if let Some(id) = activity.asset_id.as_deref() {
            Some(id.to_string())
        } else if symbol.is_empty() {
            None
        } else if let Some(exchange_mic) = activity.exchange_mic.as_deref() {
            Some(format!("{}@{}", symbol, exchange_mic))
        } else {
            Some(symbol.to_string())
        };

        // Normalize to absolute values and major currencies, matching what
        // prepare_activities_internal does before the apply-step key computation.
        let quantity = activity.quantity.map(|v| v.abs());
        let (unit_price, amount, fee, currency) =
            if let Some(rule) = get_normalization_rule(activity.currency.as_str()) {
                let unit_price = activity
                    .unit_price
                    .map(|v| normalize_amount(v.abs(), activity.currency.as_str()).0);
                let amount = activity
                    .amount
                    .map(|v| normalize_amount(v.abs(), activity.currency.as_str()).0);
                let fee = activity
                    .fee
                    .map(|v| normalize_amount(v.abs(), activity.currency.as_str()).0);
                (unit_price, amount, fee, rule.major_code)
            } else {
                let ccy = if activity.currency.trim().is_empty() {
                    "USD"
                } else {
                    activity.currency.as_str()
                };
                (
                    activity.unit_price.map(|v| v.abs()),
                    activity.amount.map(|v| v.abs()),
                    activity.fee.map(|v| v.abs()),
                    ccy,
                )
            };

        Some(compute_idempotency_key(
            account_id,
            &idempotency_activity_type(
                &activity.activity_type,
                activity.subtype.as_deref(),
                activity.source_group_id.as_deref(),
            ),
            &date,
            asset_id.as_deref(),
            quantity,
            unit_price,
            // The final cash amount is authoritative identity, so it is hashed
            // here and on every create/save path.
            amount,
            fee,
            currency,
            None,
            idempotency_text(
                activity.payee.as_deref(),
                activity.description.as_deref(),
                activity.comment.as_deref(),
            ),
        ))
    }

    fn add_legacy_import_duplicates<'a>(
        &self,
        activities: impl Iterator<Item = &'a ActivityImport>,
        existing: &mut HashMap<String, String>,
    ) -> Result<()> {
        let mut keys_by_legacy_key: HashMap<String, HashSet<String>> = HashMap::new();
        // A row with a source record ID is keyed by it, not by its values.
        for activity in activities {
            if !matches!(
                activity.activity_type.as_str(),
                ACTIVITY_TYPE_BUY | ACTIVITY_TYPE_SELL
            ) || activity.amount.is_none()
                || activity.quantity.is_none()
                || activity.unit_price.is_none()
                || activity.source_record_id().is_some()
            {
                continue;
            }
            let Some(account_id) = activity.account_id.as_deref() else {
                continue;
            };
            let Some(key) = Self::build_import_idempotency_key(activity, account_id) else {
                continue;
            };
            if existing.contains_key(&key) {
                continue;
            }

            // Legacy trades could be keyed before their amount was derived. The
            // final-cash migration intentionally preserves those stored keys.
            let mut legacy = activity.clone();
            legacy.amount = None;
            if let Some(legacy_key) = Self::build_import_idempotency_key(&legacy, account_id) {
                keys_by_legacy_key
                    .entry(legacy_key)
                    .or_default()
                    .insert(key);
            }
        }
        if keys_by_legacy_key.is_empty() {
            return Ok(());
        }

        let timezone = self.configured_timezone();
        let candidates =
            self.check_existing_duplicates(keys_by_legacy_key.keys().cloned().collect())?;
        let candidate_ids: Vec<String> = candidates.into_values().collect();
        let payees = self
            .activity_repository
            .imported_payee_names(&candidate_ids)?;
        for stored in self
            .activity_repository
            .get_activities_by_ids(&candidate_ids)?
        {
            let Some(requested_keys) = stored
                .idempotency_key
                .as_ref()
                .and_then(|key| keys_by_legacy_key.get(key))
            else {
                continue;
            };
            // The amount-less key is only a lookup hint, not proof of a duplicate.
            // Require the current stored fields, including final cash, to match.
            // This also avoids matching an edited row using its stale legacy key.
            // A row stored under the key of its local day is compared under it.
            let payee = payees.get(&stored.id).map(String::as_str);
            let day = activity_day(stored.activity_date, timezone);
            let local_day_date = local_day_key_date(day, stored.activity_date.date_naive());
            let mut on_local_day = stored.clone();
            if let Some(date) = local_day_date {
                on_local_day.activity_date = date.and_time(NaiveTime::MIN).and_utc();
            }
            for current in [&stored, &on_local_day] {
                let current_key = compute_activity_idempotency_key(current, payee);
                if requested_keys.contains(&current_key) {
                    existing.insert(current_key, stored.id.clone());
                }
            }
        }
        Ok(())
    }

    /// An import key names the asset by ID when the row carries one and by
    /// symbol@mic otherwise. A trade imported symbol-only keeps the symbol key
    /// after its asset is created, but the check step fills in the asset ID
    /// once the asset exists, and the CSV import sends it. For each row whose
    /// asset is known, also look up the key in the other form. Returns the
    /// matches by row position, since symbol-only rows for different assets
    /// can share a key.
    fn find_other_asset_form_duplicates<'a>(
        &self,
        activities: impl Iterator<Item = (usize, &'a ActivityImport, Option<&'a str>)>,
        existing: &HashMap<String, String>,
    ) -> Result<HashMap<usize, String>> {
        let mut rows_by_other_key: HashMap<String, Vec<(usize, &'a str)>> = HashMap::new();
        for (position, activity, asset_id) in activities {
            // A row with a source record ID is keyed by it, not by its asset.
            if activity.source_record_id().is_some() {
                continue;
            }
            let Some(asset_id) = asset_id.filter(|id| !id.trim().is_empty()) else {
                continue;
            };
            let Some(account_id) = activity.account_id.as_deref() else {
                continue;
            };
            let Some(key) = Self::build_import_idempotency_key(activity, account_id) else {
                continue;
            };
            if existing.contains_key(&key) {
                continue;
            }
            let mut other = activity.clone();
            if activity.asset_id.is_some() {
                // Fill a missing symbol or MIC from the asset, as the check
                // step does.
                if other.symbol.trim().is_empty() || other.exchange_mic.is_none() {
                    self.hydrate_import_activity_from_asset_id(&mut other);
                }
                if other.symbol.trim().is_empty() {
                    continue;
                }
                other.asset_id = None;
            } else {
                other.asset_id = Some(asset_id.to_string());
            }
            if let Some(other_key) = Self::build_import_idempotency_key(&other, account_id) {
                rows_by_other_key
                    .entry(other_key)
                    .or_default()
                    .push((position, asset_id));
            }
        }
        if rows_by_other_key.is_empty() {
            return Ok(HashMap::new());
        }

        let candidates =
            self.check_existing_duplicates(rows_by_other_key.keys().cloned().collect())?;
        let candidate_ids: Vec<String> = candidates.values().cloned().collect();
        let stored_asset_ids: HashMap<String, Option<String>> = self
            .activity_repository
            .get_activities_by_ids(&candidate_ids)?
            .into_iter()
            .map(|stored| (stored.id, stored.asset_id))
            .collect();
        let mut duplicates = HashMap::new();
        for (other_key, stored_id) in candidates {
            let stored_asset_id = stored_asset_ids.get(&stored_id).and_then(Option::as_deref);
            // A symbol key does not pin the asset, so require the stored row to
            // hold the same one.
            for (position, asset_id) in rows_by_other_key.get(&other_key).into_iter().flatten() {
                if stored_asset_id == Some(*asset_id) {
                    duplicates
                        .entry(*position)
                        .or_insert_with(|| stored_id.clone());
                }
            }
        }
        Ok(duplicates)
    }

    fn keyed_import_row<'a>(
        position: usize,
        activity: &'a ActivityImport,
        asset_id: Option<&'a str>,
        key: String,
        timezone: Tz,
    ) -> KeyedImportRow<'a> {
        let instant = Self::prospective_activity_date(&activity.date, timezone);
        let key_day = instant.date_naive();
        KeyedImportRow {
            position,
            activity,
            asset_id,
            value_key: key.clone(),
            key,
            key_day,
            compare_days: holds_two_local_days(key_day, timezone),
            instant,
        }
    }

    /// The row and its key with another date for the key to hash, to look it
    /// up by its values.
    fn keyed_on(activity: &ActivityImport, date: NaiveDate) -> Option<(ActivityImport, String)> {
        let mut activity = activity.clone();
        activity.date = date.to_string();
        activity.source_record_id = None;
        let account_id = activity.account_id.as_deref()?;
        let key = Self::build_import_idempotency_key(&activity, account_id)?;
        Some((activity, key))
    }

    /// The key for a row whose own key an activity of another local day holds.
    fn local_day_key(row: &KeyedImportRow<'_>, timezone: Tz) -> Option<String> {
        let date = local_day_key_date(activity_day(row.instant, timezone), row.key_day)?;
        Self::keyed_on(row.activity, date).map(|(_, key)| key)
    }

    /// The other keys an activity of the row's day can have: the UTC day of
    /// each, and the date it hashes. First the key of the local day on the
    /// row's own UTC day, then both keys on the other UTC day, if any.
    fn other_key_dates(
        row: &KeyedImportRow<'_>,
        timezone: Tz,
    ) -> [Option<(NaiveDate, NaiveDate)>; 3] {
        let day = activity_day(row.instant, timezone);
        let on_local_day = |utc_day: NaiveDate| {
            holds_two_local_days(utc_day, timezone)
                .then(|| local_day_key_date(day, utc_day))
                .flatten()
                .map(|date| (utc_day, date))
        };
        let other = other_utc_day(row.instant, timezone);
        [
            on_local_day(row.key_day),
            other.map(|utc_day| (utc_day, utc_day)),
            other.and_then(on_local_day),
        ]
    }

    /// The rows that repeat an earlier row of the file, by position, with the
    /// position of that row. Rows with one key on two local days are two
    /// activities, so the later one takes the key of its local day.
    fn find_batch_copies(rows: &mut [KeyedImportRow<'_>], timezone: Tz) -> HashMap<usize, usize> {
        let mut first_by_key: HashMap<String, (usize, DateTime<Utc>)> = HashMap::new();
        let mut copies = HashMap::new();
        for row in rows {
            let on_another_day = row.activity.source_record_id().is_none()
                && first_by_key.get(&row.key).is_some_and(|(_, first)| {
                    match_days(*first, row.instant, timezone) != DayMatch::Same
                });
            if let Some(key) = on_another_day
                .then(|| Self::local_day_key(row, timezone))
                .flatten()
            {
                row.key = key;
            }
            if let Some((first, _)) = first_by_key.get(&row.key) {
                copies.insert(row.position, *first);
            } else {
                first_by_key.insert(row.key.clone(), (row.position, row.instant));
            }
        }
        copies
    }

    /// Matches the rows to stored activities, each to at most one row that is
    /// not a copy. `held` has the activities that hold the rows' value keys.
    /// A row whose key is held by an activity of another local day takes the
    /// key of its own. `rows` must be in file order.
    ///
    /// Keys hash the UTC day, and a local day can cover two: a date without a
    /// time and a time of day, or a date stored by an earlier import, then
    /// have two keys. So rows that match nothing on their own UTC day are
    /// looked up on the other one too.
    fn match_stored_activities(
        &self,
        rows: &mut [KeyedImportRow<'_>],
        held: HashMap<String, String>,
        batch_copies: &HashMap<usize, usize>,
        timezone: Tz,
    ) -> Result<StoredMatches> {
        let mut matches = self.match_by_key_day(rows, &held, batch_copies, timezone)?;
        let renamed: HashMap<String, String> = rows
            .iter()
            .filter(|row| !batch_copies.contains_key(&row.position))
            .filter(|row| held.contains_key(&row.key) && !matches.by_key.contains_key(&row.key))
            .filter_map(|row| Some((row.key.clone(), Self::local_day_key(row, timezone)?)))
            .collect();
        for row in rows.iter_mut() {
            if let Some(key) = renamed.get(&row.key) {
                row.key = key.clone();
            }
        }
        let new_keys: HashSet<&String> = rows
            .iter()
            .filter(|row| row.key != row.value_key)
            .map(|row| &row.key)
            .collect();
        let held = self.check_existing_duplicates(new_keys.into_iter().cloned().collect())?;
        matches.by_key.extend(held);

        let unmatched: Vec<&KeyedImportRow> = rows
            .iter()
            .filter(|row| matches.get(row).is_none() && !batch_copies.contains_key(&row.position))
            .collect();
        let other_matches = [0, 1, 2]
            .map(|key| self.match_on_other_key(&unmatched, key, timezone))
            .into_iter()
            .collect::<Result<Vec<_>>>()?;

        // Each match takes its activity from the less sure ones after it.
        let mut left: HashSet<usize> = unmatched.iter().map(|row| row.position).collect();
        let mut taken = matches.claimed();
        let sure = unmatched.iter().flat_map(|row| {
            let found = |matches: &StoredMatches| matches.by_position.get(&row.position).cloned();
            other_matches
                .iter()
                .filter_map(found)
                .map(|stored_id| (row.position, stored_id))
                .collect::<Vec<_>>()
        });
        let unsure = std::mem::take(&mut matches.unsure);
        let other_unsure = other_matches.iter().flat_map(|matches| &matches.unsure);
        for (position, stored_id) in sure.chain(unsure).chain(other_unsure.cloned()) {
            if left.contains(&position) && taken.insert(stored_id.clone()) {
                left.remove(&position);
                matches.by_position.insert(position, stored_id);
            }
        }
        Ok(matches)
    }

    /// Matches rows that are not copies under one of their `other_key_dates`,
    /// by position. Only an activity stored without a record ID is found so.
    fn match_on_other_key(
        &self,
        rows: &[&KeyedImportRow<'_>],
        key: usize,
        timezone: Tz,
    ) -> Result<StoredMatches> {
        let keyed: Vec<(&KeyedImportRow, NaiveDate, ActivityImport, String)> = rows
            .iter()
            .filter_map(|row| {
                let (utc_day, date) = Self::other_key_dates(row, timezone)[key]?;
                let (activity, value_key) = Self::keyed_on(row.activity, date)?;
                Some((*row, utc_day, activity, value_key))
            })
            .collect();
        let rows: Vec<KeyedImportRow> = keyed
            .iter()
            .map(|(row, utc_day, activity, value_key)| KeyedImportRow {
                position: row.position,
                activity,
                asset_id: row.asset_id,
                // Rows can share the other key, and each has its own match.
                key: row.key.clone(),
                value_key: value_key.clone(),
                key_day: *utc_day,
                compare_days: true,
                instant: row.instant,
            })
            .collect();
        let held = self.check_existing_duplicates(Self::value_keys(&rows))?;
        let mut matches = self.match_by_key_day(&rows, &held, &HashMap::new(), timezone)?;
        for row in &rows {
            if let Some(stored_id) = matches.by_key.get(&row.key) {
                matches.by_position.insert(row.position, stored_id.clone());
            }
        }
        Ok(matches)
    }

    fn value_keys(rows: &[KeyedImportRow<'_>]) -> Vec<String> {
        let keys: HashSet<&String> = rows.iter().map(|row| &row.value_key).collect();
        keys.into_iter().cloned().collect()
    }

    /// Matches rows by key and in every other form to the activities stored
    /// on the day their keys hash, and compares the local days of both.
    fn match_by_key_day(
        &self,
        rows: &[KeyedImportRow<'_>],
        held: &HashMap<String, String>,
        batch_copies: &HashMap<usize, usize>,
        timezone: Tz,
    ) -> Result<StoredMatches> {
        let mut matches = StoredMatches::default();
        let mut by_values = HashMap::new();
        for row in rows
            .iter()
            .filter(|row| !batch_copies.contains_key(&row.position))
        {
            let Some(stored_id) = held.get(&row.value_key) else {
                continue;
            };
            // A source record ID names the activity whatever its day.
            if row.activity.source_record_id().is_some() {
                matches.by_key.insert(row.key.clone(), stored_id.clone());
            } else {
                by_values.insert(row.position, stored_id.clone());
            }
        }
        let by_values = self.keep_same_day(rows, by_values, &mut matches.unsure, timezone)?;
        matches.add_by_key(rows, by_values);
        self.add_inexact_duplicates(rows, &mut matches, batch_copies, timezone)?;
        Ok(matches)
    }

    /// The activities found for rows, by position, that are on the row's day.
    /// Those that may be go to `unsure`, in file order.
    fn keep_same_day(
        &self,
        rows: &[KeyedImportRow<'_>],
        mut found: HashMap<usize, String>,
        unsure: &mut Vec<(usize, String)>,
        timezone: Tz,
    ) -> Result<HashMap<usize, String>> {
        let to_compare: Vec<&KeyedImportRow> = rows
            .iter()
            .filter(|row| row.compare_days && found.contains_key(&row.position))
            .collect();
        let ids: HashSet<&String> = to_compare.iter().map(|row| &found[&row.position]).collect();
        let ids: Vec<String> = ids.into_iter().cloned().collect();
        let stored_at: HashMap<String, DateTime<Utc>> = self
            .activity_repository
            .get_activities_by_ids(&ids)?
            .into_iter()
            .map(|stored| (stored.id, stored.activity_date))
            .collect();
        for row in to_compare {
            let Some(stored) = stored_at.get(&found[&row.position]) else {
                continue;
            };
            let day_match = row.match_stored_day(*stored, timezone);
            if day_match == DayMatch::Same {
                continue;
            }
            let stored_id = found.remove(&row.position);
            if day_match == DayMatch::Unsure {
                unsure.extend(stored_id.map(|stored_id| (row.position, stored_id)));
            }
        }
        Ok(found)
    }

    /// Adds the stored activities that rows match other than by their exact
    /// key, by row position, and by key the trades keyed before their cash was
    /// derived. The variants that read the row's own values come first. The
    /// two text hints follow, each on rows still unmatched and stored rows not
    /// yet taken: an import stored before descriptions, then, weakest, an
    /// activity stored before its source sent payees. A match on another day
    /// leaves the row to the next variant. Rows in `batch_copies` keep their
    /// match in the file. `rows` must be in file order.
    fn add_inexact_duplicates<'a>(
        &self,
        rows: &[KeyedImportRow<'a>],
        matches: &mut StoredMatches,
        batch_copies: &HashMap<usize, usize>,
        timezone: Tz,
    ) -> Result<()> {
        let as_tuple = |row: &KeyedImportRow<'a>| -> (usize, &'a ActivityImport, Option<&'a str>) {
            (row.position, row.activity, row.asset_id)
        };
        // A row that has an exact match takes no other stored row from the
        // rows after it.
        let without_exact = |matches: &StoredMatches| -> Vec<&KeyedImportRow<'a>> {
            rows.iter()
                .filter(|row| !matches.by_key.contains_key(&row.key))
                .collect()
        };

        let left = without_exact(matches);
        let mut by_value_key = HashMap::new();
        self.add_legacy_import_duplicates(left.iter().map(|row| row.activity), &mut by_value_key)?;
        let before_cash = left
            .iter()
            .filter(|row| !batch_copies.contains_key(&row.position))
            .filter_map(|row| Some((row.position, by_value_key.get(&row.value_key)?.clone())))
            .collect();
        let before_cash = self.keep_same_day(rows, before_cash, &mut matches.unsure, timezone)?;
        matches.add_by_key(rows, before_cash);

        let left = without_exact(matches);
        let tuples = || left.iter().map(|row| as_tuple(row));
        let mut duplicates = self.find_other_asset_form_duplicates(tuples(), &HashMap::new())?;
        // A row with a source record ID also matches by its values an
        // activity imported before its source sent IDs.
        duplicates.extend(self.find_duplicates_imported_without_source_ids(tuples())?);
        let duplicates = self.keep_same_day(rows, duplicates, &mut matches.unsure, timezone)?;
        // Rows with their own record IDs are separate activities, so a stored
        // one without an ID stands for one of them alone. Those with a time go
        // first: a date alone can also match on the other UTC day of its day.
        let mut taken = matches.claimed();
        let (dates, times): (Vec<_>, Vec<_>) = rows
            .iter()
            .partition(|row| has_no_time(row.instant, timezone));
        for row in times.into_iter().chain(dates) {
            let Some(stored_id) = duplicates.get(&row.position) else {
                continue;
            };
            let is_free = match batch_copies.get(&row.position) {
                Some(first) => matches.by_position.contains_key(first),
                None => {
                    taken.insert(stored_id.clone()) || row.activity.source_record_id().is_none()
                }
            };
            if is_free {
                matches.by_position.insert(row.position, stored_id.clone());
            }
        }

        for before_payees in [false, true] {
            let mut on_another_day: HashSet<usize> = HashSet::new();
            loop {
                let left = rows.iter().filter(|row| {
                    matches.get(row).is_none()
                        && !batch_copies.contains_key(&row.position)
                        && !on_another_day.contains(&row.position)
                });
                let claimed = matches.claimed();
                let found = if before_payees {
                    self.find_duplicates_stored_before_payees(left.map(as_tuple), &claimed)?
                } else {
                    self.find_legacy_text_key_duplicates(left.map(as_tuple), &claimed)?
                };
                let positions: Vec<usize> = found.keys().copied().collect();
                let found = self.keep_same_day(rows, found, &mut matches.unsure, timezone)?;
                let kept = found.len();
                matches.by_position.extend(found);
                if kept == positions.len() {
                    break;
                }
                // The activity of a row on another day is left to the others.
                on_another_day.extend(
                    positions
                        .into_iter()
                        .filter(|position| !matches.by_position.contains_key(position)),
                );
            }
        }
        Ok(())
    }

    /// Rows sent with a payee that match, by the key they would have without
    /// it, an activity stored before its source sent payees, by row position.
    /// Such an activity keyed its description or notes alone, as the row's
    /// exact key would without its payee, so any source counts, as it does
    /// for exact keys, and the key is read in every form an exact key takes.
    /// Stored rows in `claimed` are skipped, and each stored row absorbs at
    /// most one row, the first in file order.
    fn find_duplicates_stored_before_payees<'a>(
        &self,
        rows: impl Iterator<Item = (usize, &'a ActivityImport, Option<&'a str>)>,
        claimed: &HashSet<String>,
    ) -> Result<HashMap<usize, String>> {
        let mut without_payees = Vec::new();
        for (position, activity, asset_id) in rows {
            let sent_payee = matches!(
                idempotency_text(
                    activity.payee.as_deref(),
                    activity.description.as_deref(),
                    activity.comment.as_deref(),
                ),
                IdempotencyText::Payee { .. }
            );
            if !sent_payee {
                continue;
            }
            // Such a row may also predate the source's record IDs, so it was
            // keyed by its values; a row stored with an ID matched exactly.
            let mut without_payee = activity.clone();
            without_payee.payee = None;
            without_payee.source_record_id = None;
            without_payees.push((position, without_payee, asset_id));
        }
        let found = self.find_duplicates_by_values(&without_payees)?;
        let mut positions: Vec<usize> = found.keys().copied().collect();
        positions.sort_unstable();
        let mut taken = claimed.clone();
        let mut duplicates = HashMap::new();
        for position in positions {
            let stored_id = &found[&position];
            if taken.insert(stored_id.clone()) {
                duplicates.insert(position, stored_id.clone());
            }
        }
        Ok(duplicates)
    }

    /// Rows that match, through another of their texts, a CSV import stored
    /// before activities had a description, by row position.
    ///
    /// Before that change an import hashed the one text column its mapping
    /// picked: the first of a payee, description or notes column in the file,
    /// or one named exactly "comment". The same file imported now keys on its
    /// payee and description, so without this every such row would import
    /// again as a duplicate. Each text the row does not key on by itself is
    /// tried as a lookup hint: its payee, its description and its notes. A
    /// mapped column with a blank cell (sent as "") is tried as no text, as
    /// the old key hashed it:
    ///
    /// - only stored rows that `imported_before_description` names are
    ///   eligible, so a row imported since is never matched this way;
    /// - a hint counts only when the stored row still holds the row's values;
    ///   the stored key it was found by already proves the imported text, so
    ///   a note or description edited since does not hide it;
    /// - stored rows in `claimed`, which exact keys and the other variants
    ///   already matched, are skipped, and each stored row absorbs at most one
    ///   row, the first in file order (`rows` must be in file order);
    /// - each hint is also tried without its source record ID, in the other
    ///   asset form and, for trades, without final cash, as those variants are;
    /// - a row without an amount (a file with no amount column) was keyed
    ///   without one, while its stored row holds the cash derived at import,
    ///   so its current values are compared without the amount.
    fn find_legacy_text_key_duplicates<'a>(
        &self,
        rows: impl Iterator<Item = (usize, &'a ActivityImport, Option<&'a str>)>,
        claimed: &HashSet<String>,
    ) -> Result<HashMap<usize, String>> {
        struct Hint {
            position: usize,
            current_key: String,
            lookup_keys: Vec<String>,
            without_amount: bool,
        }
        let mut hints = Vec::new();
        for (position, activity, asset_id) in rows {
            let Some(account_id) = activity.account_id.as_deref() else {
                continue;
            };
            let columns = [
                activity.payee.as_deref(),
                activity.description.as_deref(),
                activity.comment.as_deref(),
            ];
            let single = match idempotency_text(columns[0], columns[1], columns[2]) {
                IdempotencyText::Single(text) => Some(text.unwrap_or_default().trim()),
                IdempotencyText::Payee { .. } => None,
            };
            let texts: Vec<&str> = columns
                .into_iter()
                .flatten()
                .map(str::trim)
                .filter(|text| Some(*text) != single)
                .collect();
            if texts.is_empty() {
                continue;
            }
            let asset_id = asset_id.filter(|id| !id.trim().is_empty());
            // The row as an import before the change keyed it: by one text,
            // and by its values, since those imports sent no source IDs.
            let mut values = activity.clone();
            values.payee = None;
            values.description = None;
            values.comment = None;
            values.source_record_id = None;
            let mut forms = vec![values.clone()];
            if let Some(asset_id) = asset_id {
                let mut by_id = values.clone();
                by_id.asset_id = Some(asset_id.to_string());
                let mut by_symbol = values.clone();
                if by_symbol.symbol.trim().is_empty() || by_symbol.exchange_mic.is_none() {
                    by_symbol.asset_id = Some(asset_id.to_string());
                    self.hydrate_import_activity_from_asset_id(&mut by_symbol);
                }
                by_symbol.asset_id = None;
                forms.push(by_id);
                if !by_symbol.symbol.trim().is_empty() {
                    forms.push(by_symbol);
                }
            }
            // A stored row's current key names its asset by ID. The stored key
            // already proves the text it was imported with, so only values
            // are compared: the user may have edited the description since.
            let mut current = values;
            if let Some(asset_id) = asset_id {
                current.asset_id = Some(asset_id.to_string());
            }
            let Some(current_key) = Self::build_import_idempotency_key(&current, account_id) else {
                continue;
            };
            let is_trade_with_cash = matches!(
                activity.activity_type.as_str(),
                ACTIVITY_TYPE_BUY | ACTIVITY_TYPE_SELL
            ) && activity.amount.is_some()
                && activity.quantity.is_some()
                && activity.unit_price.is_some();
            let mut lookup_keys = Vec::new();
            for text in texts {
                for form in &forms {
                    let mut form = form.clone();
                    form.comment = Some(text.to_string());
                    lookup_keys.extend(Self::build_import_idempotency_key(&form, account_id));
                    if is_trade_with_cash {
                        form.amount = None;
                        lookup_keys.extend(Self::build_import_idempotency_key(&form, account_id));
                    }
                }
            }
            lookup_keys.dedup();
            hints.push(Hint {
                position,
                current_key,
                lookup_keys,
                without_amount: activity.amount.is_none(),
            });
        }
        if hints.is_empty() {
            return Ok(HashMap::new());
        }

        let all_keys: Vec<String> = hints
            .iter()
            .flat_map(|hint| hint.lookup_keys.iter().cloned())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        let candidates = self.check_existing_duplicates(all_keys)?;
        let candidate_ids: Vec<String> = candidates
            .values()
            .filter(|id| !claimed.contains(*id))
            .cloned()
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        if candidate_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let eligible = self
            .activity_repository
            .imported_before_description(&candidate_ids)?;
        let stored_rows: HashMap<String, Activity> = self
            .activity_repository
            .get_activities_by_ids(&candidate_ids)?
            .into_iter()
            .filter(|stored| eligible.contains(&stored.id))
            .map(|stored| (stored.id.clone(), stored))
            .collect();
        let current_key = |stored: &Activity, without_amount: bool| {
            let mut stored = stored.clone();
            stored.notes = None;
            stored.description = None;
            if without_amount {
                stored.amount = None;
            }
            compute_activity_idempotency_key(&stored, None)
        };

        hints.sort_by_key(|hint| hint.position);
        let mut taken: HashSet<String> = HashSet::new();
        let mut duplicates = HashMap::new();
        for hint in hints {
            let found = hint.lookup_keys.iter().find_map(|key| {
                let stored_id = candidates.get(key)?;
                let stored = stored_rows.get(stored_id)?;
                (!taken.contains(stored_id)
                    && current_key(stored, hint.without_amount) == hint.current_key)
                    .then(|| stored_id.clone())
            });
            if let Some(stored_id) = found {
                taken.insert(stored_id.clone());
                duplicates.insert(hint.position, stored_id);
            }
        }
        Ok(duplicates)
    }

    /// The rows, by position, that a stored activity of their account matches
    /// in every value an import key hashes except the text: another column
    /// mapped as the description, or an activity entered by hand without one.
    ///
    /// Current stored values are compared, not stored keys, which cannot be
    /// read without their text. Stored rows in `claimed`, which an exact key
    /// or its variants already matched, are skipped, and each stored row
    /// matches at most one row, the first in file order (`rows` must be in
    /// file order). A row with a source record ID is identified by it alone.
    ///
    /// Days are compared as the import compares them. Last, a date without a
    /// time is compared with CSV imports stored at a midnight of another
    /// timezone: one sent from a device set to it kept that midnight.
    async fn find_possible_duplicates(
        &self,
        rows: &[(usize, &ActivityImport)],
        default_account_id: &str,
        cash_terms: &HashMap<String, ImportCashTerms>,
        claimed: HashSet<String>,
        timezone: Tz,
    ) -> Result<Vec<usize>> {
        // Keys without their day, which is compared apart.
        let any_day = DateTime::<Utc>::UNIX_EPOCH;
        let mut keyed: Vec<(usize, String, DateTime<Utc>)> = Vec::new();
        let mut account_ids: HashSet<String> = HashSet::new();
        for (position, row) in rows {
            let asset_id = row.asset_id.as_deref().filter(|id| !id.trim().is_empty());
            // A symbol without an asset yet is in no stored activity.
            if row.source_record_id().is_some()
                || (asset_id.is_none() && !row.symbol.trim().is_empty())
            {
                continue;
            }
            let terms = asset_id.and_then(|id| cash_terms.get(id)).copied();
            let mut values = (*row).clone();
            values.payee = None;
            values.description = None;
            values.comment = None;
            values.date = any_day.to_rfc3339();
            values.amount = Self::imported_final_amount(row, asset_id, terms);
            values.quantity = values.quantity.filter(|value| !value.is_zero());
            values.unit_price = values.unit_price.filter(|value| !value.is_zero());
            let Some(key) = Self::build_import_idempotency_key(&values, default_account_id) else {
                continue;
            };
            let date = Self::prospective_activity_date(&row.date, timezone);
            keyed.push((*position, key, date));
            account_ids.insert(
                row.account_id
                    .as_deref()
                    .unwrap_or(default_account_id)
                    .to_string(),
            );
        }
        let dates = || keyed.iter().map(|(_, _, date)| *date);
        let (Some(first), Some(last)) = (dates().min(), dates().max()) else {
            return Ok(Vec::new());
        };

        // Whole UTC days, and the ones around them that a local day can reach.
        let day_start = |date: DateTime<Utc>| date.date_naive().and_time(NaiveTime::MIN).and_utc();
        let (start, end) = (
            day_start(first) - Duration::days(1),
            day_start(last) + Duration::days(2),
        );
        let account_ids: Vec<String> = account_ids.into_iter().collect();
        let repository = self.activity_repository.clone();
        // A file of years reads the account's whole history.
        let mut available = crate::portfolio::coordinator::blocking(move || {
            let mut available: HashMap<_, Vec<(DateTime<Utc>, bool)>> = HashMap::new();
            for mut activity in
                repository.get_activities_by_account_ids_in_date_range(&account_ids, start, end)?
            {
                if activity.status == ActivityStatus::Void || claimed.contains(&activity.id) {
                    continue;
                }
                activity.description = None;
                activity.notes = None;
                activity.source_record_id = None;
                activity.quantity = activity.quantity.filter(|value| !value.is_zero());
                activity.unit_price = activity.unit_price.filter(|value| !value.is_zero());
                let date = std::mem::replace(&mut activity.activity_date, any_day);
                let is_csv = activity.source_system.as_deref() == Some("CSV");
                available
                    .entry((
                        compute_activity_idempotency_key(&activity, None),
                        date.date_naive(),
                    ))
                    .or_default()
                    .push((date, is_csv));
            }
            Ok(available)
        })
        .await?;

        let mut take = |key: &str, day: NaiveDate, fits: &dyn Fn(DateTime<Utc>, bool) -> bool| {
            let Some(stored) = available.get_mut(&(key.to_string(), day)) else {
                return false;
            };
            let found = stored
                .iter()
                .position(|(date, is_csv)| fits(*date, *is_csv));
            found.map(|index| stored.remove(index)).is_some()
        };
        let mut possible = Vec::new();
        for surest in [DayMatch::Same, DayMatch::Unsure] {
            keyed.retain(|(position, key, date)| {
                let found = std::iter::once(date.date_naive())
                    .chain(other_utc_day(*date, timezone))
                    .any(|day| {
                        take(key, day, &|stored, _| {
                            match_days(*date, stored, timezone) == surest
                        })
                    });
                if found {
                    possible.push(*position);
                }
                !found
            });
        }
        keyed.retain(|(_, _, date)| has_no_time(*date, timezone));
        for (position, key, date) in keyed {
            let day = activity_day(date, timezone);
            let is_midnight_elsewhere = |stored, is_csv| {
                is_csv && !has_no_time(stored, timezone) && could_start_elsewhere(stored, day)
            };
            if day
                .pred_opt()
                .is_some_and(|day_before| take(&key, day_before, &is_midnight_elsewhere))
            {
                possible.push(position);
            }
        }
        Ok(possible)
    }

    /// The final cash the import would store for a row: a missing total is
    /// derived and a trade's total before charges gains them.
    fn imported_final_amount(
        row: &ActivityImport,
        asset_id: Option<&str>,
        terms: Option<ImportCashTerms>,
    ) -> Option<Decimal> {
        let mut activity = NewActivity::from(row.clone());
        Self::normalize_new_activity_economic_signs(&mut activity);
        let cash_scale = Self::derived_cash_scale(
            &activity.currency,
            terms.is_some_and(|terms| terms.is_crypto),
        );
        Self::ensure_new_activity_final_amount(
            &mut activity,
            asset_id,
            terms.map_or(Decimal::ONE, |terms| terms.multiplier),
            cash_scale,
            false,
        );
        activity.amount
    }

    /// The stored activities that rows with a source record ID match by their
    /// values, by row position. An activity imported before its source sent
    /// IDs has no ID and is keyed by its values, so a row matches it the way
    /// the row without its ID would. An activity imported with an ID is keyed
    /// by the ID, so this never matches it.
    fn find_duplicates_imported_without_source_ids<'a>(
        &self,
        activities: impl Iterator<Item = (usize, &'a ActivityImport, Option<&'a str>)>,
    ) -> Result<HashMap<usize, String>> {
        let rows: Vec<(usize, ActivityImport, Option<&str>)> = activities
            .filter(|(_, activity, _)| activity.source_record_id().is_some())
            .map(|(position, activity, asset_id)| {
                let mut row = activity.clone();
                row.source_record_id = None;
                (position, row, asset_id)
            })
            .collect();
        self.find_duplicates_by_values(&rows)
    }

    /// The stored activities that rows match by their keys in every form an
    /// exact key takes, by row position: as built, in the other asset form,
    /// and, for trades, keyed before their cash was derived. The variants
    /// check the stored row before they count.
    fn find_duplicates_by_values(
        &self,
        rows: &[(usize, ActivityImport, Option<&str>)],
    ) -> Result<HashMap<usize, String>> {
        let keys: Vec<(usize, String)> = rows
            .iter()
            .filter_map(|(position, row, _)| {
                let account_id = row.account_id.as_deref()?;
                Some((
                    *position,
                    Self::build_import_idempotency_key(row, account_id)?,
                ))
            })
            .collect();
        if keys.is_empty() {
            return Ok(HashMap::new());
        }

        let unique_keys: HashSet<String> = keys.iter().map(|(_, key)| key.clone()).collect();
        let mut existing = self.check_existing_duplicates(unique_keys.into_iter().collect())?;
        self.add_legacy_import_duplicates(rows.iter().map(|(_, row, _)| row), &mut existing)?;
        let mut duplicates = self.find_other_asset_form_duplicates(
            rows.iter()
                .map(|(position, row, asset_id)| (*position, row, *asset_id)),
            &existing,
        )?;
        for (position, key) in keys {
            if let Some(existing_id) = existing.get(&key) {
                duplicates.insert(position, existing_id.clone());
            }
        }
        Ok(duplicates)
    }

    fn add_activity_warning(activity: &mut ActivityImport, key: &str, message: &str) {
        let warnings = activity.warnings.get_or_insert_with(HashMap::new);
        let entry = warnings.entry(key.to_string()).or_default();
        if !entry.iter().any(|m| m == message) {
            entry.push(message.to_string());
        }
    }

    /// The import's conversion check (rules R7.5), run by the import check on
    /// the rows the import would insert: valid rows that are not duplicates,
    /// unless forced. Their conversions are checked with the stored rows of
    /// their groups, so a conversion the import would refuse, including a
    /// conversion row whose other row is neither inserted nor stored, is
    /// flagged on its rows here instead of failing the whole import.
    fn flag_refused_conversion_imports(&self, rows: &mut [ActivityImport]) -> Result<()> {
        let inserted: Vec<usize> = rows
            .iter()
            .enumerate()
            .filter(|(_, row)| {
                row.is_valid
                    && row.errors.as_ref().is_none_or(HashMap::is_empty)
                    && !Self::import_skips_as_duplicate(row)
            })
            .map(|(index, _)| index)
            .collect();
        let creates: Vec<NewActivity> = inserted
            .iter()
            .map(|&index| {
                let mut create = NewActivity::from(rows[index].clone());
                create.subtype = NewActivity::canonicalize_subtype_for_activity(
                    &create.activity_type,
                    create.subtype.as_deref(),
                );
                Self::normalize_new_activity_economic_signs(&mut create);
                create
            })
            .collect();
        let mut refused_keys = HashMap::new();
        for (offset, message) in self.refused_conversion_imports(&creates)? {
            let row = &mut rows[inserted[offset]];
            if let Some(key) = Self::build_import_idempotency_key(
                row,
                row.account_id.as_deref().unwrap_or_default(),
            ) {
                refused_keys.insert(key, message.clone());
            }
            Self::add_activity_error(row, "general", &message);
        }
        // Removing a refused row makes its batch copies insertable on import.
        for row in rows.iter_mut().filter(|row| {
            row.is_valid
                && row.errors.as_ref().is_none_or(HashMap::is_empty)
                && row.duplicate_of_line_number.is_some()
                && row.duplicate_of_id.is_none()
        }) {
            if let Some(message) = Self::build_import_idempotency_key(
                row,
                row.account_id.as_deref().unwrap_or_default(),
            )
            .and_then(|key| refused_keys.get(&key))
            {
                Self::add_activity_error(row, "general", message);
            }
        }
        Ok(())
    }

    /// Whether the import skips a checked row as a duplicate: one stored or
    /// earlier in the batch, and not forced.
    fn import_skips_as_duplicate(row: &ActivityImport) -> bool {
        !row.force_import
            && (row.duplicate_of_id.is_some() || row.duplicate_of_line_number.is_some())
    }

    fn add_activity_error(activity: &mut ActivityImport, key: &str, message: &str) {
        let errors = activity.errors.get_or_insert_with(HashMap::new);
        let entry = errors.entry(key.to_string()).or_default();
        if !entry.iter().any(|m| m == message) {
            entry.push(message.to_string());
        }
        activity.is_valid = false;
    }

    fn hydrate_import_activity_from_asset_id(&self, activity: &mut ActivityImport) {
        let Some(asset_id) = activity.asset_id.as_deref().map(str::trim) else {
            return;
        };
        if asset_id.is_empty() {
            return;
        }

        let Ok(asset) = self.asset_service.get_asset_by_id(asset_id) else {
            return;
        };

        if activity.symbol.trim().is_empty() {
            activity.symbol = asset
                .display_code
                .clone()
                .or(asset.instrument_symbol.clone())
                .unwrap_or_default();
        }
        if activity.symbol_name.is_none() {
            activity.symbol_name = asset.name.clone();
        }
        if activity.exchange_mic.is_none() {
            activity.exchange_mic = asset.instrument_exchange_mic.clone();
        }
        if activity.quote_ccy.is_none() {
            activity.quote_ccy = Some(asset.quote_ccy.clone());
        }
        if activity.instrument_type.is_none() {
            activity.instrument_type = asset
                .instrument_type
                .as_ref()
                .map(|instrument_type| instrument_type.as_db_str().to_string());
        }
        if activity.quote_mode.is_none() {
            activity.quote_mode = Some(match asset.quote_mode {
                QuoteMode::Manual => "MANUAL".to_string(),
                QuoteMode::Market => "MARKET".to_string(),
            });
        }
        if activity.currency.trim().is_empty() {
            activity.currency = asset.quote_ccy.clone();
        }
    }

    fn asset_to_new_asset_draft(asset: &crate::assets::Asset) -> crate::assets::NewAsset {
        crate::assets::NewAsset {
            id: Some(asset.id.clone()),
            kind: asset.kind.clone(),
            name: asset.name.clone(),
            display_code: asset.display_code.clone(),
            is_active: asset.is_active,
            quote_mode: asset.quote_mode,
            quote_ccy: asset.quote_ccy.clone(),
            instrument_type: asset.instrument_type.clone(),
            instrument_type_label: None,
            instrument_symbol: asset.instrument_symbol.clone(),
            instrument_exchange_mic: asset.instrument_exchange_mic.clone(),
            provider_config: asset.provider_config.clone(),
            provider_id: None,
            provider_symbol: None,
            notes: asset.notes.clone(),
            metadata: asset.metadata.clone(),
        }
    }

    /// Resolves (symbol, currency, optional ISIN) keys to exchange MICs in batch.
    /// AssetService owns import asset resolution, including local DB matching and
    /// provider fallback; ActivityService only consumes the exchange result.
    /// Returns the resolver's output for each resolution key.
    async fn resolve_symbols_batch(
        &self,
        resolution_keys: HashSet<SymbolResolutionKey>,
    ) -> HashMap<SymbolResolutionKey, crate::assets::AssetResolutionOutput> {
        if resolution_keys.is_empty() {
            return HashMap::new();
        }

        let mut key_by_input = HashMap::new();
        let inputs: Vec<ImportAssetResolutionInput> = resolution_keys
            .iter()
            .enumerate()
            .map(|(idx, (symbol, currency, isin))| {
                let key = idx.to_string();
                key_by_input.insert(
                    key.clone(),
                    (symbol.clone(), currency.clone(), isin.clone()),
                );
                ImportAssetResolutionInput {
                    key,
                    source_symbol: symbol.clone(),
                    account_currency: currency.clone(),
                    activity_currency: Some(currency.clone()),
                    exchange_mic: None,
                    quote_ccy: None,
                    instrument_type: None,
                    quote_mode: None,
                    isin: isin.clone(),
                    asset_id: None,
                    provider_id: None,
                    provider_symbol: None,
                    name: None,
                }
            })
            .collect();

        let outputs = match self.asset_service.resolve_import_asset_inputs(inputs).await {
            Ok(outputs) => outputs,
            Err(err) => {
                warn!("Failed to resolve import symbols in batch: {}", err);
                return HashMap::new();
            }
        };

        outputs
            .into_iter()
            .filter_map(|output| key_by_input.remove(&output.key).map(|key| (key, output)))
            .collect()
    }

    /// Upper-case tickers broker sync doesn't search a listing for: an equity
    /// has no exchange and no asset of that ticker is on a listing, however the
    /// asset is priced. The user cleared the exchange or none was ever known,
    /// and a search can file a private fund such as Fidelity's `OAA1` under an
    /// unrelated company's listing.
    fn tickers_kept_without_exchange(assets: &[Asset]) -> HashSet<String> {
        let ticker = |asset: &Asset| {
            asset
                .instrument_symbol
                .as_deref()
                .map(|symbol| symbol.trim().to_uppercase())
                .filter(|symbol| !symbol.is_empty())
        };
        let has_exchange = |asset: &Asset| {
            asset
                .instrument_exchange_mic
                .as_deref()
                .is_some_and(|mic| !mic.trim().is_empty())
        };
        let equities: Vec<&Asset> = assets
            .iter()
            .filter(|asset| asset.instrument_type == Some(InstrumentType::Equity))
            .collect();
        let listed: HashSet<String> = equities
            .iter()
            .copied()
            .filter(|asset| has_exchange(asset))
            .filter_map(ticker)
            .collect();
        equities
            .into_iter()
            .filter(|asset| !has_exchange(asset))
            .filter_map(ticker)
            .filter(|symbol| !listed.contains(symbol))
            .collect()
    }

    /// Creates a quote from activity data to serve as a price fallback.
    /// Uses `DataSource::Manual` for MANUAL-mode assets (provider sync won't overwrite),
    /// and `DataSource::Broker` for MARKET-mode assets (coexists with provider quotes).
    ///
    /// Only called for activity types where `unit_price` represents the asset's
    /// market price (BUY, SELL). Income activities (DIVIDEND,
    /// INTEREST) store payment amounts in `unit_price`, not asset prices.
    async fn create_quote_from_activity(
        &self,
        asset_id: &str,
        unit_price: Decimal,
        currency: &str,
        activity_date: &str,
        data_source: String,
    ) -> Result<()> {
        // Parse activity date
        let timestamp = if let Ok(dt) = DateTime::parse_from_rfc3339(activity_date) {
            dt.with_timezone(&Utc)
        } else if let Ok(date) = NaiveDate::parse_from_str(activity_date, "%Y-%m-%d") {
            Utc.from_utc_datetime(
                &date
                    .and_hms_opt(12, 0, 0)
                    .expect("12:00:00 is a valid time"),
            )
        } else {
            debug!(
                "Could not parse activity date '{}' for quote creation",
                activity_date
            );
            return Ok(());
        };

        let quote_id = if data_source == DATA_SOURCE_MANUAL {
            let date_part = timestamp.format("%Y%m%d").to_string();
            format!("{}_{}", date_part, asset_id.to_uppercase())
        } else {
            let date_str = timestamp.format("%Y-%m-%d").to_string();
            format!("{}_{}_{}", asset_id, date_str, data_source)
        };

        let quote = Quote {
            id: quote_id,
            asset_id: asset_id.to_string(),
            timestamp,
            open: unit_price,
            high: unit_price,
            low: unit_price,
            close: unit_price,
            adjclose: unit_price,
            volume: Decimal::ZERO,
            currency: currency.to_string(),
            data_source,
            created_at: Utc::now(),
            notes: None,
        };

        match self.quote_service.update_quote(quote).await {
            Ok(_) => {
                debug!(
                    "Created quote for asset {} on {} at price {}",
                    asset_id, activity_date, unit_price
                );
            }
            Err(e) => {
                // Log but don't fail the activity creation
                debug!("Failed to create quote for asset {}: {}", asset_id, e);
            }
        }

        Ok(())
    }

    /// Parses CSV content with the given configuration.
    pub fn parse_statement(&self, content: &[u8], config: &ParseConfig) -> Result<ParsedStatement> {
        csv_parser::parse_statement(content, config)
    }
}

impl ActivityService {
    /// JSON metadata key carrying a non-standard contract multiplier on a new
    /// activity (e.g. mini options = 10).
    const METADATA_CONTRACT_MULTIPLIER: &'static str = "contract_multiplier";

    /// The creation-time multiplier seed an activity may carry. Read ONLY when
    /// this row creates its asset or prices an unresolved replacement; an
    /// existing asset's own multiplier takes precedence.
    fn custom_option_multiplier(activity_metadata: Option<&str>) -> Option<Decimal> {
        activity_metadata
            .and_then(|m| serde_json::from_str::<serde_json::Value>(m).ok())
            .and_then(|v| v.get(Self::METADATA_CONTRACT_MULTIPLIER)?.as_f64())
            .and_then(Decimal::from_f64_retain)
            .filter(|d| d.is_sign_positive() && !d.is_zero())
    }

    /// Merges a metadata patch over the stored blob, top-level keys, patch
    /// keys winning. Non-object payloads (either side) fall back to plain
    /// replacement - there is nothing meaningful to merge into.
    fn merge_metadata_patch(existing: Option<&serde_json::Value>, patch: &str) -> String {
        let Ok(serde_json::Value::Object(mut patch_map)) =
            serde_json::from_str::<serde_json::Value>(patch)
        else {
            return patch.to_string();
        };
        // Only the loan payment actions write a withdrawal's loan tag; an edit
        // carrying a stale or new copy of it never changes the stored one.
        patch_map.remove(LOAN_PAYMENT_TAG_KEY);
        let mut merged = match existing {
            Some(serde_json::Value::Object(existing_map)) => existing_map.clone(),
            _ => serde_json::Map::new(),
        };
        merged.extend(patch_map);
        serde_json::Value::Object(merged).to_string()
    }

    /// Whether a metadata patch changes or explicitly clears the stored lines.
    fn sends_new_charges(patch: &str, existing: Option<&serde_json::Value>) -> bool {
        let Ok(serde_json::Value::Object(patch_map)) = serde_json::from_str(patch) else {
            return false;
        };
        let Some(sent) = patch_map.get(CHARGES_METADATA_KEY) else {
            return false;
        };
        let stored = existing
            .and_then(|metadata| metadata.get(CHARGES_METADATA_KEY))
            .unwrap_or(&serde_json::Value::Null);
        sent.is_null() || sent.as_array().is_some_and(Vec::is_empty) || sent != stored
    }

    /// Keeps an update's fee and tax lines consistent with its totals. Lines
    /// it sends must add up to the totals it leaves (checked and converted
    /// from a minor unit like the totals). An update that changes a total
    /// without sending lines drops the stored ones instead of leaving them
    /// stale.
    fn reconcile_update_charges(
        activity: &mut ActivityUpdate,
        existing: &Activity,
        charges_sent: bool,
    ) -> Result<()> {
        let currency = activity.currency.trim().to_string();
        let stored_total = |patch: Option<Option<Decimal>>, existing: Option<Decimal>| match patch {
            Some(value) => value.map(|value| normalize_amount(value.abs(), &currency).0),
            None => existing,
        };
        let fee = stored_total(activity.fee, existing.fee);
        let tax = stored_total(activity.tax, existing.tax);

        if charges_sent {
            activity.metadata = normalize_charges(activity.metadata.take(), &currency, fee, tax)?;
            return Ok(());
        }

        let unchanged = |total: Option<Decimal>, existing: Option<Decimal>| {
            total.unwrap_or(Decimal::ZERO) == existing.unwrap_or(Decimal::ZERO)
        };
        if unchanged(fee, existing.fee) && unchanged(tax, existing.tax) {
            return Ok(());
        }
        let metadata = match activity.metadata.as_deref() {
            Some(merged) => without_charges(merged),
            None => existing
                .metadata
                .as_ref()
                .and_then(|stored| without_charges(&stored.to_string())),
        };
        if metadata.is_some() {
            activity.metadata = metadata;
        }
        Ok(())
    }

    /// New activities never start as loan payments; linking tags them afterwards.
    fn without_loan_payment_tag(metadata: Option<String>) -> Option<String> {
        let text = metadata?;
        match serde_json::from_str::<serde_json::Value>(&text) {
            Ok(serde_json::Value::Object(mut map)) if map.contains_key(LOAN_PAYMENT_TAG_KEY) => {
                map.remove(LOAN_PAYMENT_TAG_KEY);
                Some(serde_json::Value::Object(map).to_string())
            }
            _ => Some(text),
        }
    }

    /// Infers the asset kind and instrument type from symbol, exchange, and input values.
    /// Returns (AssetKind, Option<InstrumentType>).
    fn infer_asset_kind(
        &self,
        symbol: &str,
        exchange_mic: Option<&str>,
        asset_kind_input: Option<&str>,
    ) -> (AssetKind, Option<InstrumentType>) {
        // 1. If explicit input is provided, use it
        if let Some(asset_kind_value) = asset_kind_input {
            match asset_kind_value.to_uppercase().as_str() {
                "SECURITY" | "INVESTMENT" | "EQUITY" => {
                    return (AssetKind::Investment, Some(InstrumentType::Equity))
                }
                "CRYPTO" => return (AssetKind::Investment, Some(InstrumentType::Crypto)),
                "FX_RATE" | "FX" => return (AssetKind::Fx, Some(InstrumentType::Fx)),
                "OPTION" | "OPT" => return (AssetKind::Investment, Some(InstrumentType::Option)),
                "BOND" => return (AssetKind::Investment, Some(InstrumentType::Bond)),
                "COMMODITY" | "CMDTY" | "METAL" => {
                    return (AssetKind::Investment, Some(InstrumentType::Metal))
                }
                "PROPERTY" | "PROP" => return (AssetKind::Property, None),
                "VEHICLE" | "VEH" => return (AssetKind::Vehicle, None),
                "COLLECTIBLE" | "COLL" => return (AssetKind::Collectible, None),
                "PRECIOUS_METAL" | "PREC" => return (AssetKind::PreciousMetal, None),
                "PRIVATE_EQUITY" | "PEQ" => return (AssetKind::PrivateEquity, None),
                "LIABILITY" | "LIAB" => return (AssetKind::Liability, None),
                // A custom "Other" asset bought in an account is held there: an
                // investment, not the alternative kind net worth adds on its own.
                "OTHER" | "ALT" => return (AssetKind::Investment, None),
                _ => {} // Fall through to inference
            }
        }

        // 2. Crypto pair pattern (e.g., BTC-USD, ETH-CAD) — checked before
        //    exchange_mic because brokers may attach their MIC to crypto pairs
        let upper_symbol = symbol.to_uppercase();
        if let Some((_base, quote)) = upper_symbol.rsplit_once('-') {
            let quote = quote.trim();
            let crypto_quotes = [
                "USD", "CAD", "EUR", "GBP", "JPY", "CHF", "AUD", "NZD", "HKD", "SGD", "CNY", "SEK",
                "NOK", "DKK", "PLN", "CZK", "HUF", "TRY", "MXN", "BRL", "KRW", "INR", "ZAR", "BTC",
                "ETH", "USDT", "USDC", "DAI", "BUSD", "USDP", "TUSD", "FDUSD",
            ];
            if crypto_quotes.contains(&quote) {
                return (AssetKind::Investment, Some(InstrumentType::Crypto));
            }
        }

        // 3. OCC option symbol heuristic (e.g. AAPL240119C00150000)
        // Must be checked before exchange MIC — search providers may attach an
        // exchange MIC (e.g. "OPRA") to option symbols, which would otherwise
        // cause them to be misclassified as equities.
        if crate::utils::occ_symbol::looks_like_occ_symbol(&upper_symbol) {
            return (AssetKind::Investment, Some(InstrumentType::Option));
        }

        // 4. If exchange MIC is provided, it's an equity
        if exchange_mic.is_some() {
            return (AssetKind::Investment, Some(InstrumentType::Equity));
        }

        // 5. Common crypto symbols heuristic (no MIC, bare symbol like BTC, ETH)
        if crate::fx::is_crypto_currency(&upper_symbol) {
            return (AssetKind::Investment, Some(InstrumentType::Crypto));
        }

        // 6. Default to equity (most common case)
        (AssetKind::Investment, Some(InstrumentType::Equity))
    }

    fn is_asset_not_found_error(err: &Error) -> bool {
        matches!(err, Error::Database(DatabaseError::NotFound(_)))
    }

    fn has_submitted_asset_identity(
        submitted_symbol: Option<&str>,
        submitted_exchange_mic: Option<&str>,
        submitted_instrument_type: Option<&InstrumentType>,
        submitted_quote_ccy: Option<&str>,
    ) -> bool {
        submitted_symbol
            .map(str::trim)
            .filter(|symbol| !symbol.is_empty())
            .is_some()
            || submitted_exchange_mic
                .map(str::trim)
                .filter(|mic| !mic.is_empty())
                .is_some()
            || submitted_instrument_type.is_some()
            || submitted_quote_ccy
                .map(str::trim)
                .filter(|ccy| !ccy.is_empty())
                .is_some()
    }

    fn asset_matches_submitted_identity(
        existing_asset: &crate::assets::Asset,
        submitted_symbol: Option<&str>,
        submitted_exchange_mic: Option<&str>,
        submitted_instrument_type: Option<&InstrumentType>,
        submitted_quote_ccy: Option<&str>,
    ) -> bool {
        let submitted_identity = canonicalize_market_identity(
            submitted_instrument_type.cloned(),
            submitted_symbol,
            submitted_exchange_mic,
            submitted_quote_ccy,
        );
        let existing_identity = canonicalize_market_identity(
            existing_asset.instrument_type.clone(),
            existing_asset
                .instrument_symbol
                .as_deref()
                .or(existing_asset.display_code.as_deref()),
            existing_asset.instrument_exchange_mic.as_deref(),
            Some(existing_asset.quote_ccy.as_str()),
        );

        if let Some(submitted_type) = submitted_instrument_type {
            if existing_asset.instrument_type.as_ref() != Some(submitted_type) {
                return false;
            }
        }

        if let Some(submitted_symbol) = submitted_identity.instrument_symbol.as_deref() {
            if Some(submitted_symbol) != existing_identity.instrument_symbol.as_deref() {
                return false;
            }
        }

        match submitted_instrument_type.or(existing_asset.instrument_type.as_ref()) {
            Some(InstrumentType::Crypto | InstrumentType::Fx) => {
                if let Some(submitted_quote_ccy) = submitted_identity.quote_ccy.as_deref() {
                    return Some(submitted_quote_ccy) == existing_identity.quote_ccy.as_deref();
                }
                true
            }
            Some(InstrumentType::Option) => true,
            _ => {
                if let Some(submitted_mic) = submitted_identity.instrument_exchange_mic.as_deref() {
                    return Some(submitted_mic)
                        == existing_identity.instrument_exchange_mic.as_deref();
                }
                true
            }
        }
    }

    /// The symbol and MIC a submitted asset is looked up by, from the payload
    /// and a venue suffix only (no live lookup for user save paths): a crypto
    /// pair keeps its base, an OCC symbol is normalized, and crypto and FX
    /// take no MIC.
    fn submitted_lookup_identity(
        symbol: Option<&str>,
        exchange_mic: Option<String>,
        instrument_type: Option<&InstrumentType>,
    ) -> (Option<String>, Option<String>) {
        // A supplied MIC decides whether a trailing `.X` is a venue or part of the
        // ticker: `ZAAA.F` on Cboe Canada is a hedged unit class, not a Frankfurt
        // listing. See `parse_symbol_with_known_exchange`.
        let (base_symbol, suffix_mic) = symbol
            .map(|sym| parse_symbol_with_known_exchange(sym, exchange_mic.as_deref()))
            .unwrap_or(("", None));
        let exchange_mic = if matches!(
            instrument_type,
            Some(InstrumentType::Crypto | InstrumentType::Fx)
        ) {
            None
        } else {
            exchange_mic.or_else(|| suffix_mic.map(|mic| mic.to_string()))
        };
        let normalized_symbol = if base_symbol.is_empty() {
            None
        } else if instrument_type == Some(&InstrumentType::Crypto) {
            Some(
                parse_crypto_pair_symbol(base_symbol)
                    .map(|(base, _)| base)
                    .unwrap_or_else(|| base_symbol.to_string()),
            )
        } else if instrument_type == Some(&InstrumentType::Option) {
            Some(
                crate::utils::occ_symbol::normalize_option_symbol(base_symbol)
                    .unwrap_or_else(|| base_symbol.to_string()),
            )
        } else {
            Some(base_symbol.to_string())
        };
        (normalized_symbol, exchange_mic)
    }

    /// The quote currency a submitted asset names: a crypto pair's own quote
    /// (`BTC-EUR`) wins, as it does when the asset is created; otherwise the
    /// submitted quote currency.
    fn submitted_quote_ccy(
        symbol: Option<&str>,
        instrument_type: Option<&InstrumentType>,
        quote_ccy_input: Option<&str>,
    ) -> Option<String> {
        symbol
            .filter(|_| instrument_type == Some(&InstrumentType::Crypto))
            .and_then(parse_crypto_pair_symbol)
            .map(|(_, quote)| quote)
            .or_else(|| quote_ccy_input.map(str::to_string))
    }

    fn resolved_submitted_asset_id(
        &self,
        submitted_asset_id: Option<&str>,
        submitted_symbol: Option<&str>,
        submitted_exchange_mic: Option<&str>,
        submitted_instrument_type: Option<&InstrumentType>,
        submitted_quote_ccy: Option<&str>,
    ) -> Result<Option<String>> {
        let Some(asset_id) = submitted_asset_id
            .map(str::trim)
            .filter(|id| !id.is_empty())
        else {
            return Ok(None);
        };

        let has_identity = Self::has_submitted_asset_identity(
            submitted_symbol,
            submitted_exchange_mic,
            submitted_instrument_type,
            submitted_quote_ccy,
        );

        match self.asset_service.get_asset_by_id(asset_id) {
            Ok(existing_asset) => {
                if has_identity
                    && !Self::asset_matches_submitted_identity(
                        &existing_asset,
                        submitted_symbol,
                        submitted_exchange_mic,
                        submitted_instrument_type,
                        submitted_quote_ccy,
                    )
                {
                    Ok(None)
                } else {
                    Ok(Some(asset_id.to_string()))
                }
            }
            Err(err) if has_identity && Self::is_asset_not_found_error(&err) => Ok(None),
            Err(err) => Err(err),
        }
    }

    /// Finds an existing asset by instrument fields, searching all assets.
    fn find_existing_asset_id(
        &self,
        symbol: &str,
        exchange_mic: Option<&str>,
        instrument_type: Option<&InstrumentType>,
        quote_ccy: Option<&str>,
    ) -> Option<String> {
        let stored = StoredAssetIndex::new(self.asset_service.get_assets().unwrap_or_default());
        Self::find_stored_asset_id(&stored, symbol, exchange_mic, instrument_type, quote_ccy)
    }

    /// `find_existing_asset_id` over assets already read.
    fn find_stored_asset_id(
        stored: &StoredAssetIndex,
        symbol: &str,
        exchange_mic: Option<&str>,
        instrument_type: Option<&InstrumentType>,
        quote_ccy: Option<&str>,
    ) -> Option<String> {
        let upper_symbol = symbol.to_uppercase();
        let expected_key = instrument_type.and_then(|itype| match itype {
            InstrumentType::Crypto | InstrumentType::Fx => quote_ccy.and_then(|ccy| {
                let normalized_ccy = ccy.trim().to_uppercase();
                if normalized_ccy.is_empty() {
                    None
                } else {
                    Some(format!(
                        "{}:{}/{}",
                        itype.as_db_str(),
                        upper_symbol,
                        normalized_ccy
                    ))
                }
            }),
            _ => exchange_mic
                .filter(|mic| !mic.trim().is_empty())
                .map(|mic| {
                    format!(
                        "{}:{}@{}",
                        itype.as_db_str(),
                        upper_symbol,
                        mic.trim().to_uppercase()
                    )
                })
                .or_else(|| Some(format!("{}:{}", itype.as_db_str(), upper_symbol))),
        });

        // Fallback key for OCC option symbols that were previously misclassified
        // as EQUITY due to exchange MIC taking priority over OCC heuristic.
        // Must mirror the key format the old code would have produced (with MIC when present).
        let fallback_equity_key = if matches!(instrument_type, Some(InstrumentType::Option)) {
            exchange_mic
                .filter(|mic| !mic.trim().is_empty())
                .map(|mic| {
                    format!(
                        "{}:{}@{}",
                        InstrumentType::Equity.as_db_str(),
                        upper_symbol,
                        mic.trim().to_uppercase()
                    )
                })
                .or_else(|| {
                    Some(format!(
                        "{}:{}",
                        InstrumentType::Equity.as_db_str(),
                        upper_symbol,
                    ))
                })
        } else {
            None
        };

        if let Some(ref key) = expected_key {
            // Pass 1: exact instrument key match
            if let Some(asset) = stored.with_instrument_key(key) {
                return Some(asset.id.clone());
            }
            // Pass 2: fallback for legacy misclassified options
            if let Some(asset) = fallback_equity_key
                .as_deref()
                .and_then(|fallback| stored.with_instrument_key(fallback))
            {
                return Some(asset.id.clone());
            }
        }

        if instrument_type == Some(&InstrumentType::Bond) {
            let specs = [AssetSpec::market_instrument(
                symbol.to_string(),
                symbol.to_string(),
                exchange_mic.map(str::to_string),
                InstrumentType::Bond,
                quote_ccy.unwrap_or("USD").to_string(),
            )];
            if let Some(id) = resolve_bond_aliases(&specs, &stored.assets)[0]
                .asset_id
                .clone()
            {
                return Some(id);
            }
        }

        for asset in stored.with_symbol(symbol) {
            if let (Some(ref a_symbol), Some(ref a_type)) =
                (&asset.instrument_symbol, &asset.instrument_type)
            {
                let type_matches = instrument_type.is_none_or(|t| t == a_type);
                let symbol_matches = a_symbol.to_uppercase() == upper_symbol;
                let mic_matches = if matches!(a_type, InstrumentType::Option) {
                    // OCC option ticker is globally unique; tolerate legacy MIC mismatch to avoid duplicates.
                    match (exchange_mic, &asset.instrument_exchange_mic) {
                        (Some(mic), Some(a_mic)) => mic.eq_ignore_ascii_case(a_mic),
                        _ => true,
                    }
                } else {
                    match (exchange_mic, &asset.instrument_exchange_mic) {
                        (Some(mic), Some(a_mic)) => mic.eq_ignore_ascii_case(a_mic),
                        (None, None) => true,
                        _ => false,
                    }
                };
                let ccy_matches = if matches!(a_type, InstrumentType::Crypto | InstrumentType::Fx) {
                    quote_ccy.is_none_or(|ccy| asset.quote_ccy.eq_ignore_ascii_case(ccy))
                } else {
                    true
                };
                if type_matches && symbol_matches && mic_matches && ccy_matches {
                    return Some(asset.id.clone());
                }
            }
        }
        None
    }

    async fn prepare_new_activity(&self, mut activity: NewActivity) -> Result<NewActivity> {
        activity.activity_date =
            self.validate_and_normalize_activity_date(&activity.activity_date)?;
        Self::trim_source_group_id(&mut activity);
        activity.metadata = Self::without_loan_payment_tag(activity.metadata.take());
        activity.subtype = NewActivity::canonicalize_subtype_for_activity(
            &activity.activity_type,
            activity.subtype.as_deref(),
        );
        Self::normalize_new_activity_economic_signs(&mut activity);
        let account: Account = self.account_service.get_account(&activity.account_id)?;
        Self::validate_activity_allowed_for_account(
            &activity.activity_type,
            activity.get_symbol_id().or(activity.get_symbol_code()),
            &account,
        )?;
        Self::drop_cash_symbol_asset(&mut activity);
        let base_ccy = self.account_service.get_base_currency().unwrap_or_default();
        let account_currency = resolve_currency(&[&account.currency, &base_ccy]);

        let currency = resolve_currency(&[&activity.currency, &account_currency, &base_ccy]);
        Self::validate_new_activity_income_values(&activity)?;

        if activity.activity_type == ACTIVITY_TYPE_SPLIT {
            activity.amount = activity.amount.map(|v| v.abs());
            Self::validate_split_ratio(&activity.activity_type, activity.amount)?;
        }

        // Extract asset fields from nested `asset` object
        let symbol = activity.get_symbol_code().map(|s| s.to_string());
        let exchange_mic = activity.get_exchange_mic().map(|s| s.to_string());
        let asset_kind_input = activity.get_kind().map(|s| s.to_string());
        let quote_ccy_input = Self::normalize_quote_ccy(activity.get_quote_ccy());
        let instrument_type_input = Self::parse_instrument_type(activity.get_instrument_type());
        let asset_name = activity.get_name().map(|s| s.to_string());
        let provider_id_input = activity.asset.as_ref().and_then(|a| a.provider_id.clone());
        let provider_symbol_input = activity
            .asset
            .as_ref()
            .and_then(|a| a.provider_symbol.clone());
        let quote_mode = activity.get_quote_mode().map(|s| s.to_string());
        let parsed_quote_mode =
            quote_mode
                .as_deref()
                .and_then(|mode| match mode.to_uppercase().as_str() {
                    "MANUAL" => Some(QuoteMode::Manual),
                    "MARKET" => Some(QuoteMode::Market),
                    _ => None,
                });

        let inferred = symbol.as_deref().map(|s| {
            self.infer_asset_kind(s, exchange_mic.as_deref(), asset_kind_input.as_deref())
        });
        let inferred_instrument_type = inferred.as_ref().and_then(|(_, it)| it.clone());
        let effective_instrument_type = instrument_type_input
            .clone()
            .or(inferred_instrument_type.clone());
        let effective_kind = instrument_type_input
            .as_ref()
            .map(Self::kind_from_instrument_type)
            .or_else(|| inferred.as_ref().map(|(kind, _)| kind.clone()));
        // Refused before any asset is created for the activity.
        Self::refuse_alternative_kind(effective_kind.as_ref())?;

        let quote_ccy_input = Self::submitted_quote_ccy(
            symbol.as_deref(),
            effective_instrument_type.as_ref(),
            quote_ccy_input.as_deref(),
        );
        let is_crypto = effective_instrument_type.as_ref() == Some(&InstrumentType::Crypto);
        let is_option = effective_instrument_type.as_ref() == Some(&InstrumentType::Option);
        let is_non_security_instrument = matches!(
            effective_instrument_type.as_ref(),
            Some(InstrumentType::Crypto | InstrumentType::Fx)
        );
        // A supplied MIC decides whether a trailing `.X` is a venue or part of the
        // ticker: `ZAAA.F` on Cboe Canada is a hedged unit class, not a Frankfurt
        // listing. See `parse_symbol_with_known_exchange`.
        let (base_symbol, suffix_mic) = symbol
            .as_deref()
            .map(|sym| parse_symbol_with_known_exchange(sym, exchange_mic.as_deref()))
            .unwrap_or(("", None));
        let exchange_mic = if is_non_security_instrument {
            None
        } else {
            exchange_mic.or_else(|| suffix_mic.map(|mic| mic.to_string()))
        };
        let normalized_symbol_for_lookup = if base_symbol.is_empty() {
            None
        } else if is_crypto {
            Some(
                parse_crypto_pair_symbol(base_symbol)
                    .map(|(base, _)| base)
                    .unwrap_or_else(|| base_symbol.to_string()),
            )
        } else if is_option {
            // Normalize broker-specific option symbols (e.g. Fidelity's "-MU270115C600")
            // to standard OCC format before storing.
            Some(
                crate::utils::occ_symbol::normalize_option_symbol(base_symbol)
                    .unwrap_or_else(|| base_symbol.to_string()),
            )
        } else {
            Some(base_symbol.to_string())
        };
        let submitted_asset_id = self.resolved_submitted_asset_id(
            activity.get_symbol_id(),
            normalized_symbol_for_lookup.as_deref(),
            exchange_mic.as_deref(),
            effective_instrument_type.as_ref(),
            quote_ccy_input.as_deref(),
        )?;
        if let Some(asset_input) = activity.asset.as_mut() {
            asset_input.id = submitted_asset_id.clone();
        }

        match symbol.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw_symbol) => {
                if is_garbage_symbol(raw_symbol) {
                    return Err(ActivityError::InvalidData(format!(
                        "Invalid symbol '{}'. Please search for a valid ticker.",
                        raw_symbol
                    ))
                    .into());
                }

                self.asset_service.validate_persisted_symbol_metadata(
                    normalized_symbol_for_lookup
                        .as_deref()
                        .unwrap_or(raw_symbol),
                    submitted_asset_id.as_deref(),
                    exchange_mic.as_deref(),
                    effective_instrument_type.as_ref(),
                    parsed_quote_mode,
                    quote_ccy_input.as_deref(),
                )?;
            }
            None if activity
                .get_symbol_id()
                .filter(|id| !id.trim().is_empty())
                .is_none()
                && Self::requires_asset_identity(
                    &activity.activity_type,
                    activity.subtype.as_deref(),
                ) =>
            {
                return Err(ActivityError::InvalidData(
                    "Asset-backed activities need either asset_id or symbol".to_string(),
                )
                .into());
            }
            None => {}
        }

        let quote_lookup_symbol = normalized_symbol_for_lookup.clone().unwrap_or_default();

        // Use pair quote for crypto/FX; otherwise resolve from payload and existing data:
        // explicit input -> existing asset -> MIC fallback -> activity/account.
        let mut quote_ccy_for_asset = quote_ccy_input.clone();
        let asset_currency = if is_non_security_instrument {
            quote_ccy_input.clone().unwrap_or(currency.clone())
        } else {
            let existing_asset_quote_ccy = self
                .existing_asset_quote_ccy_by_id(submitted_asset_id.as_deref())
                .or_else(|| {
                    normalized_symbol_for_lookup
                        .as_deref()
                        .and_then(|resolved_symbol| {
                            self.asset_service.existing_quote_ccy_by_symbol(
                                resolved_symbol,
                                exchange_mic.as_deref(),
                                effective_instrument_type.as_ref(),
                            )
                        })
                });
            let (resolved_quote_ccy, resolution_source) = self
                .resolve_quote_ccy(
                    quote_lookup_symbol.as_str(),
                    exchange_mic.as_deref(),
                    effective_instrument_type.as_ref(),
                    quote_ccy_input.as_deref(),
                    existing_asset_quote_ccy.as_deref(),
                    currency.as_str(),
                    false,
                )
                .await;
            if matches!(
                resolution_source,
                QuoteCcyResolutionSource::ExplicitInput | QuoteCcyResolutionSource::ProviderQuote
            ) {
                quote_ccy_for_asset = Some(resolved_quote_ccy.clone());
            }
            resolved_quote_ccy
        };

        // Resolve asset_id:
        // 1. If symbol is provided, search existing assets or prepare for creation
        // 2. If only asset.id is provided (UUID), use it directly
        // 3. Cash activities: no asset
        let resolved_asset_id = if let Some(ref normalized_symbol) = normalized_symbol_for_lookup {
            // Look up existing asset by instrument fields
            let existing_id = self
                .find_existing_asset_id(
                    normalized_symbol,
                    exchange_mic.as_deref(),
                    effective_instrument_type.as_ref(),
                    Some(&asset_currency),
                )
                .or_else(|| submitted_asset_id.clone());

            if let Some(id) = existing_id {
                Some(id)
            } else {
                // Create new asset with generated UUID
                let new_id = Uuid::new_v4().to_string();

                // Build structured metadata for option/bond/metal assets
                let structured_metadata = if let Some(mult) =
                    Self::custom_option_multiplier(activity.metadata.as_deref())
                {
                    crate::assets::build_option_metadata(normalized_symbol, mult)
                } else {
                    crate::assets::build_asset_metadata(
                        effective_instrument_type.as_ref(),
                        normalized_symbol,
                    )
                };

                let metadata = crate::assets::AssetMetadata {
                    name: asset_name.clone(),
                    kind: effective_kind.clone(),
                    instrument_exchange_mic: exchange_mic.clone(),
                    instrument_symbol: Some(normalized_symbol.clone()),
                    instrument_type: effective_instrument_type.clone(),
                    instrument_type_label: None,
                    display_code: Some(normalized_symbol.clone()),
                    requested_quote_ccy: quote_ccy_for_asset.clone(),
                    provider_config: None,
                    provider_id: provider_id_input.clone(),
                    provider_symbol: provider_symbol_input.clone(),
                    asset_metadata: structured_metadata,
                };
                self.asset_service
                    .get_or_create_minimal_asset(
                        &new_id,
                        Some(asset_currency.clone()),
                        Some(metadata),
                        quote_mode.clone(),
                    )
                    .await?;
                Some(new_id)
            }
        } else if let Some(asset_id) = submitted_asset_id.as_deref() {
            // Existing asset_id provided (UUID from frontend)
            Some(asset_id.to_string())
        } else if !Self::requires_asset_identity(
            &activity.activity_type,
            activity.subtype.as_deref(),
        ) {
            None // Symbol-optional types have no asset when symbol is absent
        } else {
            return Err(ActivityError::InvalidData(
                "Asset-backed activities need either asset_id or symbol".to_string(),
            )
            .into());
        };

        // Update activity's asset with resolved asset_id
        if let Some(ref resolved_id) = resolved_asset_id {
            match activity.asset.as_mut() {
                Some(asset) => asset.id = Some(resolved_id.clone()),
                None => {
                    activity.asset = Some(AssetResolutionInput {
                        id: Some(resolved_id.clone()),
                        ..Default::default()
                    });
                }
            }
        }

        // Facts the final-amount boundary needs from the resolved asset,
        // captured while it is in scope so it is fetched exactly once.
        let mut resolved_asset_multiplier: Option<Decimal> = None;
        let mut resolved_asset_is_crypto = false;

        // Process asset if asset_id is resolved
        if let Some(ref asset_id) = resolved_asset_id {
            let canonical_symbol = normalized_symbol_for_lookup.clone();
            let metadata = crate::assets::AssetMetadata {
                name: asset_name.clone(),
                kind: effective_kind,
                instrument_exchange_mic: exchange_mic.clone(),
                instrument_symbol: canonical_symbol.clone(),
                instrument_type: effective_instrument_type.clone(),
                instrument_type_label: None,
                display_code: canonical_symbol,
                requested_quote_ccy: quote_ccy_for_asset.clone(),
                provider_config: None,
                provider_id: provider_id_input,
                provider_symbol: provider_symbol_input,
                asset_metadata: None,
            };
            let asset = if normalized_symbol_for_lookup.is_none() {
                self.asset_service.get_asset_by_id(asset_id)?
            } else {
                self.asset_service
                    .get_or_create_minimal_asset(
                        asset_id,
                        Some(asset_currency.clone()),
                        Some(metadata),
                        quote_mode.clone(),
                    )
                    .await?
            };
            // An existing alternative asset, picked by ID or matched by symbol,
            // is refused before the activity writes anything to it.
            Self::refuse_alternative_kind(Some(&asset.kind))?;

            resolved_asset_multiplier = Some(asset.contract_multiplier());
            resolved_asset_is_crypto = asset.instrument_type == Some(InstrumentType::Crypto);

            // Create a quote from the activity price as a fallback, but only
            // for MANUAL-mode assets. For MARKET-mode assets the unit price is
            // a cost input, not a market price, and writing it here would
            // shadow provider quotes.
            if asset.quote_mode == QuoteMode::Manual
                && PRICE_BEARING_ACTIVITY_TYPES.contains(&activity.activity_type.as_str())
            {
                if let Some(unit_price) = activity.unit_price {
                    let source = DATA_SOURCE_MANUAL.to_string();
                    self.create_quote_from_activity(
                        asset_id,
                        unit_price,
                        &currency,
                        &activity.activity_date,
                        source,
                    )
                    .await?;
                }
            }

            if activity.currency.is_empty() {
                activity.currency = asset.quote_ccy.clone();
            }

            // Register FX pair for activity currency if different from account currency
            if activity.currency != account_currency {
                self.fx_service
                    .register_currency_pair(activity.currency.as_str(), account_currency.as_str())
                    .await?;
            }

            // Register FX pair for asset currency if different from account currency
            if asset.quote_ccy != account_currency && asset.quote_ccy != activity.currency {
                self.fx_service
                    .register_currency_pair(asset.quote_ccy.as_str(), account_currency.as_str())
                    .await?;
            }
        } else {
            // For pure cash movements without asset, just register FX if needed
            if activity.currency.is_empty() {
                activity.currency = self.resolve_activity_currency("", None, &account_currency);
            }

            if activity.currency != account_currency {
                self.fx_service
                    .register_currency_pair(activity.currency.as_str(), account_currency.as_str())
                    .await?;
            }
        }

        // Normalize amounts to absolute values (direction is determined by activity type)
        activity.quantity = activity.quantity.map(|v| v.abs());
        activity.unit_price = activity.unit_price.map(|v| v.abs());
        activity.amount = activity.amount.map(|v| v.abs());
        activity.fee = activity.fee.map(|v| v.abs());

        // Normalize minor currency units (e.g., GBp -> GBP) and convert amounts
        let charges_currency = activity.currency.clone();
        if get_normalization_rule(&activity.currency).is_some() {
            let input_currency = activity.currency.clone();
            let mut normalized_currency = activity.currency.clone();
            if let Some(unit_price) = activity.unit_price {
                let (normalized_price, _) = normalize_amount(unit_price, &input_currency);
                activity.unit_price = Some(normalized_price);
            }
            if let Some(amount) = activity.amount {
                let (normalized_amount, _) = normalize_amount(amount, &input_currency);
                activity.amount = Some(normalized_amount);
            }
            if let Some(fee) = activity.fee {
                let (normalized_fee, currency) = normalize_amount(fee, &input_currency);
                activity.fee = Some(normalized_fee);
                normalized_currency = currency.to_string();
            }
            if let Some(tax) = activity.tax {
                let (normalized_tax, currency) = normalize_amount(tax, &input_currency);
                activity.tax = Some(normalized_tax);
                normalized_currency = currency.to_string();
            }
            if activity.fee.is_none() && activity.tax.is_none() {
                let (_, currency) = normalize_amount(Decimal::ZERO, &input_currency);
                normalized_currency = currency.to_string();
            }
            activity.currency = normalized_currency;
        }
        activity.metadata = normalize_charges(
            activity.metadata.take(),
            &charges_currency,
            activity.fee,
            activity.tax,
        )?;

        // The asset owns the contract multiplier. Activity metadata only
        // seeds a brand-new asset (see the ensure/create branch above), and
        // that seed is already reflected here because the asset is resolved
        // or created before these facts are read.
        let unit_multiplier = resolved_asset_multiplier.unwrap_or(Decimal::ONE);
        let cash_scale = Self::derived_cash_scale(&activity.currency, resolved_asset_is_crypto);
        Self::ensure_new_activity_final_amount(
            &mut activity,
            resolved_asset_id.as_deref(),
            unit_multiplier,
            cash_scale,
            true,
        );
        Self::validate_new_activity_final_amount(&activity, resolved_asset_id.as_deref())?;

        // Preserve explicit idempotency key when provided (e.g., intentional manual duplicates).
        // Otherwise compute a stable content-based key for deduplication.
        let explicit_idempotency_key = activity
            .idempotency_key
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);

        // An activity sent with a payee also matches, by the keys it would
        // have without it, one stored before its source sent payees.
        let mut keys_without_payee = Vec::new();
        if let Some(key) = explicit_idempotency_key {
            activity.idempotency_key = Some(key);
        } else if let Ok(date) = DateTime::parse_from_rfc3339(&activity.activity_date)
            .map(|dt| dt.with_timezone(&Utc))
            .or_else(|_| {
                NaiveDate::parse_from_str(&activity.activity_date, "%Y-%m-%d")
                    .map(|d| Utc.from_utc_datetime(&d.and_hms_opt(0, 0, 0).unwrap_or_default()))
            })
        {
            let key_for = |source_record_id: Option<&str>, text| {
                compute_idempotency_key(
                    &activity.account_id,
                    &idempotency_activity_type(
                        &activity.activity_type,
                        activity.subtype.as_deref(),
                        activity.source_group_id.as_deref(),
                    ),
                    &date,
                    activity.get_symbol_id(),
                    activity.quantity,
                    activity.unit_price,
                    activity.amount,
                    activity.fee,
                    &activity.currency,
                    source_record_id,
                    text,
                )
            };
            let text = idempotency_text(
                activity.payee.as_deref(),
                activity.description.as_deref(),
                activity.notes.as_deref(),
            );
            if matches!(text, IdempotencyText::Payee { .. }) {
                let without_payee = || {
                    idempotency_text(
                        None,
                        activity.description.as_deref(),
                        activity.notes.as_deref(),
                    )
                };
                // Such an activity was keyed with its record ID, or, from
                // before the source sent record IDs, by its values alone.
                if activity.source_record_id.is_some() {
                    keys_without_payee.push(key_for(
                        activity.source_record_id.as_deref(),
                        without_payee(),
                    ));
                }
                keys_without_payee.push(key_for(None, without_payee()));
            }
            let key = key_for(activity.source_record_id.as_deref(), text);
            activity.idempotency_key = Some(key);
        }

        if let Some(key) = activity.idempotency_key.as_ref() {
            let keys: Vec<String> = std::iter::once(key.clone())
                .chain(keys_without_payee)
                .collect();
            let existing = self.activity_repository.check_existing_duplicates(&keys)?;
            if let Some(existing_activity_id) = keys.iter().find_map(|key| existing.get(key)) {
                return Err(Self::duplicate_activity_error(Some(existing_activity_id)));
            }
        }

        Ok(activity)
    }

    /// The checks an update passes before its asset is resolved: normalizes
    /// the date and split ratio, and returns the account currency.
    fn validate_update_request(&self, activity: &mut ActivityUpdate) -> Result<String> {
        activity.activity_date =
            self.validate_and_normalize_activity_date(&activity.activity_date)?;
        let account: Account = self.account_service.get_account(&activity.account_id)?;
        Self::validate_activity_allowed_for_account(
            &activity.activity_type,
            activity.get_symbol_id().or(activity.get_symbol_code()),
            &account,
        )?;
        let base_ccy = self.account_service.get_base_currency().unwrap_or_default();
        let account_currency = resolve_currency(&[&account.currency, &base_ccy]);

        if activity.asset.as_ref().is_some_and(|asset| {
            !asset.is_empty()
                && asset.id.as_deref().is_none_or(|id| id.trim().is_empty())
                && asset
                    .symbol
                    .as_deref()
                    .is_none_or(|symbol| symbol.trim().is_empty())
        }) {
            return Err(ActivityError::InvalidData(
                "Asset updates need either asset_id or symbol; use an empty asset object to clear"
                    .to_string(),
            )
            .into());
        }

        if activity.activity_type == ACTIVITY_TYPE_SPLIT {
            activity.amount = activity.amount.map(|v| v.map(|d| d.abs()));
            self.validate_split_ratio_update(
                &activity.id,
                &activity.activity_type,
                activity.amount,
            )?;
        }

        Ok(account_currency)
    }

    /// Stores values unsigned (the type sets the direction) and converts
    /// minor-unit currencies such as GBp to their major unit.
    fn normalize_update_values(activity: &mut ActivityUpdate, existing: &Activity) -> Result<()> {
        // Whole-blob writers echo stored lines; only different or cleared lines count as sent.
        let charges_sent = activity
            .metadata
            .as_deref()
            .is_some_and(|patch| Self::sends_new_charges(patch, existing.metadata.as_ref()));
        Self::reconcile_update_charges(activity, existing, charges_sent)?;
        activity.quantity = activity.quantity.map(|v| v.map(|d| d.abs()));
        activity.unit_price = activity.unit_price.map(|v| v.map(|d| d.abs()));
        activity.amount = activity.amount.map(|v| v.map(|d| d.abs()));
        activity.fee = activity.fee.map(|v| v.map(|d| d.abs()));
        activity.tax = activity.tax.map(|v| v.map(|d| d.abs()));

        if get_normalization_rule(&activity.currency).is_some() {
            let input_currency = activity.currency.clone();
            let mut normalized_currency = activity.currency.clone();
            if let Some(Some(unit_price)) = activity.unit_price {
                let (normalized_price, _) = normalize_amount(unit_price, &input_currency);
                activity.unit_price = Some(Some(normalized_price));
            }
            if let Some(Some(amount)) = activity.amount {
                let (normalized_amount, _) = normalize_amount(amount, &input_currency);
                activity.amount = Some(Some(normalized_amount));
            }
            if let Some(Some(fee)) = activity.fee {
                let (normalized_fee, currency) = normalize_amount(fee, &input_currency);
                activity.fee = Some(Some(normalized_fee));
                normalized_currency = currency.to_string();
            }
            if let Some(Some(tax)) = activity.tax {
                let (normalized_tax, currency) = normalize_amount(tax, &input_currency);
                activity.tax = Some(Some(normalized_tax));
                normalized_currency = currency.to_string();
            }
            if !matches!(activity.fee, Some(Some(_))) && !matches!(activity.tax, Some(Some(_))) {
                let (_, currency) = normalize_amount(rust_decimal::Decimal::ZERO, &input_currency);
                normalized_currency = currency.to_string();
            }
            activity.currency = normalized_currency;
        }
        Ok(())
    }

    /// What `prepare_update_activity` makes of `activity`, without its writes
    /// (asset creation, quote-mode changes, manual quotes, FX pairs). The
    /// asset can only be named by id: resolving a symbol may create one.
    fn preview_prepared_update(
        &self,
        mut activity: ActivityUpdate,
        existing: Activity,
    ) -> Result<PreviewedActivityUpdate> {
        let account_currency = self.validate_update_request(&mut activity)?;
        let asset = match activity
            .get_symbol_id()
            .map(str::trim)
            .filter(|id| !id.is_empty())
        {
            Some(asset_id) => Some(self.asset_service.get_asset_by_id(asset_id)?),
            None if Self::requires_asset_identity(
                &activity.activity_type,
                activity.subtype.as_deref(),
            ) =>
            {
                return Err(Self::invalid_activity_data(
                    "Asset-backed activities need either asset_id or symbol",
                ));
            }
            None => None,
        };
        if activity.currency.is_empty() {
            activity.currency = match asset {
                Some(asset) => asset.quote_ccy,
                None => self.resolve_activity_currency("", None, &account_currency),
            };
        }
        Self::normalize_update_values(&mut activity, &existing)?;
        activity.validate()?;
        let activity_date = Self::parse_activity_timestamp_utc(&activity.activity_date)
            .ok_or_else(|| Self::invalid_activity_data("Invalid activity date"))?;

        Ok(PreviewedActivityUpdate {
            existing,
            update: activity,
            activity_date,
        })
    }

    async fn prepare_update_activity(
        &self,
        mut activity: ActivityUpdate,
        existing: &Activity,
    ) -> Result<ActivityUpdate> {
        let account_currency = self.validate_update_request(&mut activity)?;
        let currency = resolve_currency(&[&activity.currency, &account_currency]);

        // Extract asset fields
        let symbol = activity.get_symbol_code().map(|s| s.to_string());
        let exchange_mic = activity.get_exchange_mic().map(|s| s.to_string());
        let asset_kind_input = activity.get_kind().map(|s| s.to_string());
        let quote_ccy_input = Self::normalize_quote_ccy(activity.get_quote_ccy());
        let instrument_type_input = Self::parse_instrument_type(activity.get_instrument_type());
        let asset_name = activity.get_name().map(|s| s.to_string());
        let provider_id_input = activity.asset.as_ref().and_then(|a| a.provider_id.clone());
        let provider_symbol_input = activity
            .asset
            .as_ref()
            .and_then(|a| a.provider_symbol.clone());
        let quote_mode = activity.get_quote_mode().map(|s| s.to_string());
        let parsed_quote_mode =
            quote_mode
                .as_deref()
                .and_then(|mode| match mode.to_uppercase().as_str() {
                    "MANUAL" => Some(QuoteMode::Manual),
                    "MARKET" => Some(QuoteMode::Market),
                    _ => None,
                });

        let inferred = symbol.as_deref().map(|s| {
            self.infer_asset_kind(s, exchange_mic.as_deref(), asset_kind_input.as_deref())
        });
        let inferred_instrument_type = inferred.as_ref().and_then(|(_, it)| it.clone());
        let effective_instrument_type = instrument_type_input
            .clone()
            .or(inferred_instrument_type.clone());
        let effective_kind = instrument_type_input
            .as_ref()
            .map(Self::kind_from_instrument_type)
            .or_else(|| inferred.as_ref().map(|(kind, _)| kind.clone()));
        // Refused before any asset is created for the activity.
        Self::refuse_alternative_kind(effective_kind.as_ref())?;

        let quote_ccy_input = Self::submitted_quote_ccy(
            symbol.as_deref(),
            effective_instrument_type.as_ref(),
            quote_ccy_input.as_deref(),
        );
        let is_non_security_instrument = matches!(
            effective_instrument_type.as_ref(),
            Some(InstrumentType::Crypto | InstrumentType::Fx)
        );
        let (normalized_symbol_for_lookup, exchange_mic) = Self::submitted_lookup_identity(
            symbol.as_deref(),
            exchange_mic,
            effective_instrument_type.as_ref(),
        );
        let submitted_asset_id = self.resolved_submitted_asset_id(
            activity.get_symbol_id(),
            normalized_symbol_for_lookup.as_deref(),
            exchange_mic.as_deref(),
            effective_instrument_type.as_ref(),
            quote_ccy_input.as_deref(),
        )?;
        if let Some(asset_input) = activity.asset.as_mut() {
            asset_input.id = submitted_asset_id.clone();
        }

        match symbol.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw_symbol) => {
                if is_garbage_symbol(raw_symbol) {
                    return Err(ActivityError::InvalidData(format!(
                        "Invalid symbol '{}'. Please search for a valid ticker.",
                        raw_symbol
                    ))
                    .into());
                }

                self.asset_service.validate_persisted_symbol_metadata(
                    normalized_symbol_for_lookup
                        .as_deref()
                        .unwrap_or(raw_symbol),
                    submitted_asset_id.as_deref(),
                    exchange_mic.as_deref(),
                    effective_instrument_type.as_ref(),
                    parsed_quote_mode,
                    quote_ccy_input.as_deref(),
                )?;
            }
            None if activity
                .get_symbol_id()
                .filter(|id| !id.trim().is_empty())
                .is_none()
                && Self::requires_asset_identity(
                    &activity.activity_type,
                    activity.subtype.as_deref(),
                ) =>
            {
                return Err(ActivityError::InvalidData(
                    "Asset-backed activities need either asset_id or symbol".to_string(),
                )
                .into());
            }
            None => {}
        }

        let quote_lookup_symbol = normalized_symbol_for_lookup.clone().unwrap_or_default();
        let mut quote_ccy_for_asset = quote_ccy_input.clone();
        let asset_currency = if is_non_security_instrument {
            quote_ccy_input
                .clone()
                .or_else(|| self.existing_asset_quote_ccy_by_id(submitted_asset_id.as_deref()))
                .unwrap_or_else(|| currency.clone())
        } else {
            let existing_asset_quote_ccy = self
                .existing_asset_quote_ccy_by_id(submitted_asset_id.as_deref())
                .or_else(|| {
                    normalized_symbol_for_lookup
                        .as_deref()
                        .and_then(|resolved_symbol| {
                            self.asset_service.existing_quote_ccy_by_symbol(
                                resolved_symbol,
                                exchange_mic.as_deref(),
                                effective_instrument_type.as_ref(),
                            )
                        })
                });
            let (resolved_quote_ccy, resolution_source) = self
                .resolve_quote_ccy(
                    quote_lookup_symbol.as_str(),
                    exchange_mic.as_deref(),
                    effective_instrument_type.as_ref(),
                    quote_ccy_input.as_deref(),
                    existing_asset_quote_ccy.as_deref(),
                    currency.as_str(),
                    false,
                )
                .await;
            if matches!(
                resolution_source,
                QuoteCcyResolutionSource::ExplicitInput | QuoteCcyResolutionSource::ProviderQuote
            ) {
                quote_ccy_for_asset = Some(resolved_quote_ccy.clone());
            }
            resolved_quote_ccy
        };

        // Resolve asset_id (same logic as prepare_new_activity)
        let resolved_asset_id = if let Some(ref normalized_symbol) = normalized_symbol_for_lookup {
            let existing_id = self
                .find_existing_asset_id(
                    normalized_symbol,
                    exchange_mic.as_deref(),
                    effective_instrument_type.as_ref(),
                    Some(&asset_currency),
                )
                .or_else(|| submitted_asset_id.clone());

            if let Some(id) = existing_id {
                Some(id)
            } else {
                let new_id = Uuid::new_v4().to_string();
                let structured_metadata = if let Some(mult) =
                    Self::custom_option_multiplier(activity.metadata.as_deref())
                {
                    crate::assets::build_option_metadata(normalized_symbol, mult)
                } else {
                    crate::assets::build_asset_metadata(
                        effective_instrument_type.as_ref(),
                        normalized_symbol,
                    )
                };
                let metadata = crate::assets::AssetMetadata {
                    name: asset_name.clone(),
                    kind: effective_kind.clone(),
                    instrument_exchange_mic: exchange_mic.clone(),
                    instrument_symbol: Some(normalized_symbol.clone()),
                    instrument_type: effective_instrument_type.clone(),
                    instrument_type_label: None,
                    display_code: Some(normalized_symbol.clone()),
                    requested_quote_ccy: quote_ccy_for_asset.clone(),
                    provider_config: None,
                    provider_id: provider_id_input.clone(),
                    provider_symbol: provider_symbol_input.clone(),
                    asset_metadata: structured_metadata,
                };
                self.asset_service
                    .get_or_create_minimal_asset(
                        &new_id,
                        Some(asset_currency.clone()),
                        Some(metadata),
                        quote_mode.clone(),
                    )
                    .await?;
                Some(new_id)
            }
        } else if let Some(asset_id) = submitted_asset_id.as_deref() {
            Some(asset_id.to_string())
        } else if !Self::requires_asset_identity(
            &activity.activity_type,
            activity.subtype.as_deref(),
        ) {
            None
        } else {
            return Err(ActivityError::InvalidData(
                "Asset-backed activities need either asset_id or symbol".to_string(),
            )
            .into());
        };

        // Update activity's asset with resolved asset_id
        if let Some(ref resolved_id) = resolved_asset_id {
            match activity.asset.as_mut() {
                Some(asset) => asset.id = Some(resolved_id.clone()),
                None => {
                    activity.asset = Some(AssetResolutionInput {
                        id: Some(resolved_id.clone()),
                        ..Default::default()
                    });
                }
            }
        }

        // Process asset if asset_id is resolved
        if let Some(ref asset_id) = resolved_asset_id {
            let canonical_symbol = normalized_symbol_for_lookup.clone();
            let metadata = crate::assets::AssetMetadata {
                name: asset_name.clone(),
                kind: effective_kind,
                instrument_exchange_mic: exchange_mic.clone(),
                instrument_symbol: canonical_symbol.clone(),
                instrument_type: effective_instrument_type.clone(),
                instrument_type_label: None,
                display_code: canonical_symbol,
                requested_quote_ccy: quote_ccy_for_asset.clone(),
                provider_config: None,
                provider_id: provider_id_input,
                provider_symbol: provider_symbol_input,
                asset_metadata: None,
            };
            let asset = if normalized_symbol_for_lookup.is_none() {
                self.asset_service.get_asset_by_id(asset_id)?
            } else {
                self.asset_service
                    .get_or_create_minimal_asset(
                        asset_id,
                        Some(asset_currency.clone()),
                        Some(metadata),
                        quote_mode.clone(),
                    )
                    .await?
            };
            // An existing alternative asset, picked by ID or matched by symbol,
            // is refused before the activity writes anything to it.
            Self::refuse_alternative_kind(Some(&asset.kind))?;

            // Create a quote from the activity price as a fallback, but only
            // for MANUAL-mode assets. For MARKET-mode assets the unit price is
            // a cost input, not a market price, and writing it here would
            // shadow provider quotes.
            if asset.quote_mode == QuoteMode::Manual
                && PRICE_BEARING_ACTIVITY_TYPES.contains(&activity.activity_type.as_str())
            {
                if let Some(Some(unit_price)) = activity.unit_price {
                    let source = DATA_SOURCE_MANUAL.to_string();
                    self.create_quote_from_activity(
                        asset_id,
                        unit_price,
                        &currency,
                        &activity.activity_date,
                        source,
                    )
                    .await?;
                }
            }

            if activity.currency.is_empty() {
                activity.currency = asset.quote_ccy.clone();
            }

            if activity.currency != account_currency {
                self.fx_service
                    .register_currency_pair(activity.currency.as_str(), account_currency.as_str())
                    .await?;
            }

            if asset.quote_ccy != account_currency && asset.quote_ccy != activity.currency {
                self.fx_service
                    .register_currency_pair(asset.quote_ccy.as_str(), account_currency.as_str())
                    .await?;
            }
        } else {
            if activity.currency.is_empty() {
                activity.currency = self.resolve_activity_currency("", None, &account_currency);
            }

            if activity.currency != account_currency {
                self.fx_service
                    .register_currency_pair(activity.currency.as_str(), account_currency.as_str())
                    .await?;
            }
        }

        Self::normalize_update_values(&mut activity, existing)?;

        Ok(activity)
    }

    /// Builds an AssetSpec from a NewActivity.
    /// Returns None for cash activities that don't need an asset.
    async fn build_asset_spec(
        &self,
        activity: &NewActivity,
        account: &Account,
        stored: &StoredAssetIndex,
        symbol_mic_cache: &HashMap<String, Option<String>>,
        mode: PreparationMode,
        quote_ccy_cache: &mut QuoteCcyCache,
    ) -> Result<Option<crate::assets::AssetSpec>> {
        use crate::assets::{parse_crypto_pair_symbol, AssetSpec};

        let base_ccy = self.account_service.get_base_currency().unwrap_or_default();
        let account_currency = resolve_currency(&[&account.currency, &base_ccy]);
        let quote_ccy_input = Self::normalize_quote_ccy(activity.get_quote_ccy());

        let symbol = match activity.get_symbol_code() {
            Some(s) if !s.is_empty() => s.to_string(),
            _ => {
                // No symbol provided - check if we have an asset_id directly (UUID)
                if let Some(asset_id) = activity.get_symbol_id() {
                    if !asset_id.is_empty() {
                        let asset_id = self
                            .resolved_submitted_asset_id(
                                Some(asset_id),
                                None,
                                None,
                                None,
                                quote_ccy_input.as_deref(),
                            )?
                            .ok_or_else(|| {
                                ActivityError::InvalidData(
                                    "Asset-backed activity needs symbol or asset_id".to_string(),
                                )
                            })?;
                        let existing_asset = self.asset_service.get_asset_by_id(&asset_id)?;

                        // asset_id is a UUID; use the existing asset to build the spec
                        let currency = Self::normalize_quote_ccy(activity.get_quote_ccy())
                            .or_else(|| {
                                if !activity.currency.is_empty() {
                                    Some(activity.currency.clone())
                                } else {
                                    None
                                }
                            })
                            .unwrap_or(existing_asset.quote_ccy);

                        let quote_mode = activity.get_quote_mode().and_then(|s| {
                            match s.to_uppercase().as_str() {
                                "MARKET" => Some(QuoteMode::Market),
                                "MANUAL" => Some(QuoteMode::Manual),
                                _ => None,
                            }
                        });

                        return Ok(Some(AssetSpec {
                            id: Some(asset_id),
                            display_code: None,
                            instrument_symbol: None,
                            instrument_exchange_mic: None,
                            instrument_type: None,
                            broker_instrument_subtype: None,
                            quote_ccy: currency,
                            requested_quote_ccy: quote_ccy_input.clone(),
                            kind: AssetKind::Investment,
                            quote_mode,
                            name: activity.get_name().map(|s| s.to_string()),
                            provider_config: None,
                            provider_id: activity
                                .asset
                                .as_ref()
                                .and_then(|asset| asset.provider_id.clone()),
                            provider_symbol: activity
                                .asset
                                .as_ref()
                                .and_then(|asset| asset.provider_symbol.clone()),
                            metadata: None,
                        }));
                    }
                }
                // Symbol-optional types with no symbol → no asset needed
                if !Self::requires_asset_identity(
                    &activity.activity_type,
                    activity.subtype.as_deref(),
                ) {
                    return Ok(None);
                }
                // The import contract accepts symbol-less DIVIDEND/ADJUSTMENT
                // rows as plain cash income (classify_import_symbol_disposition
                // → CashMovement); honor that here so ImportApply preparation
                // accepts what import validation accepts. Asset-backed income
                // subtypes still classify as ResolveAsset and fall through.
                if matches!(mode, PreparationMode::ImportApply)
                    && Self::classify_import_symbol_disposition(
                        &activity.activity_type,
                        activity.subtype.as_deref(),
                        "",
                        activity.quantity,
                        activity.unit_price,
                    ) == ImportSymbolDisposition::CashMovement
                {
                    return Ok(None);
                }
                return Err(ActivityError::InvalidData(
                    "Asset-backed activity needs symbol or asset_id".to_string(),
                )
                .into());
            }
        };

        if is_garbage_symbol(symbol.as_str()) {
            return Err(ActivityError::InvalidData(format!(
                "Invalid symbol '{}'. Please search for a valid ticker.",
                symbol
            ))
            .into());
        }

        // Strip Yahoo suffix from symbol (e.g. GOOG.TO → GOOG + XTSE), unless the row
        // already names a venue the suffix disagrees with — then the suffix is part of
        // the ticker, as with a `.F` hedged class on Cboe Canada.
        let (base_symbol, suffix_mic) =
            parse_symbol_with_known_exchange(&symbol, activity.get_exchange_mic());

        // Get exchange MIC: prefer explicit value, then a recognized Yahoo suffix, then live lookup.
        // If a CSV says MSF.DE, the suffix is the user's venue intent and must not be
        // overwritten by a provider search result for the US listing.
        let allow_live_resolution = mode.allows_live_resolution();
        let cached_exchange_mic = if allow_live_resolution {
            symbol_mic_cache.get(&symbol).cloned().flatten()
        } else {
            None
        };
        let exchange_mic = activity
            .get_exchange_mic()
            .map(|s| s.to_string())
            .or_else(|| suffix_mic.map(|s| s.to_string()))
            .or(cached_exchange_mic);

        // Determine currency
        let currency = if !activity.currency.is_empty() {
            activity.currency.clone()
        } else {
            account_currency.clone()
        };

        let instrument_type_input = Self::parse_instrument_type(activity.get_instrument_type());

        // Infer asset kind and instrument type using base symbol
        let (inferred_kind, inferred_instrument_type) =
            self.infer_asset_kind(base_symbol, exchange_mic.as_deref(), activity.get_kind());
        let instrument_type = instrument_type_input.clone().or(inferred_instrument_type);
        let kind = instrument_type_input
            .as_ref()
            .map(Self::kind_from_instrument_type)
            .unwrap_or(inferred_kind);

        // Parse quote mode if provided
        let quote_mode = activity
            .get_quote_mode()
            .and_then(|s| match s.to_uppercase().as_str() {
                "MARKET" => Some(QuoteMode::Market),
                "MANUAL" => Some(QuoteMode::Manual),
                _ => None,
            });

        let quote_ccy_input = Self::submitted_quote_ccy(
            Some(base_symbol),
            instrument_type.as_ref(),
            quote_ccy_input.as_deref(),
        );
        let is_crypto = instrument_type.as_ref() == Some(&InstrumentType::Crypto);
        let is_non_security = matches!(
            instrument_type.as_ref(),
            Some(InstrumentType::Crypto | InstrumentType::Fx)
        );
        let is_option = instrument_type.as_ref() == Some(&InstrumentType::Option);
        // OCC option symbols are globally unique — exchange MIC would fragment identity
        let exchange_mic = if is_non_security || is_option {
            None
        } else {
            exchange_mic
        };
        let normalized_symbol = if is_crypto {
            parse_crypto_pair_symbol(base_symbol)
                .map(|(base, _)| base)
                .unwrap_or_else(|| base_symbol.to_string())
        } else if is_option {
            crate::utils::occ_symbol::normalize_option_symbol(base_symbol)
                .unwrap_or_else(|| base_symbol.to_string())
        } else {
            base_symbol.to_string()
        };
        let submitted_asset_id = self.resolved_submitted_asset_id(
            activity.get_symbol_id(),
            Some(normalized_symbol.as_str()),
            exchange_mic.as_deref(),
            instrument_type.as_ref(),
            quote_ccy_input.as_deref(),
        )?;
        let quote_lookup_symbol = normalized_symbol.clone();

        if !allow_live_resolution {
            self.asset_service.validate_persisted_symbol_metadata(
                normalized_symbol.as_str(),
                submitted_asset_id.as_deref(),
                exchange_mic.as_deref(),
                instrument_type.as_ref(),
                quote_mode,
                quote_ccy_input.as_deref(),
            )?;
        }

        // For crypto, use the quote currency from the pair if available
        let mut quote_ccy_for_asset = quote_ccy_input.clone();
        let asset_currency = if is_crypto {
            quote_ccy_input.clone().unwrap_or_else(|| currency.clone())
        } else {
            let existing_asset_quote_ccy = self
                .existing_asset_quote_ccy_by_id(submitted_asset_id.as_deref())
                .or_else(|| {
                    crate::assets::existing_quote_ccy_among(
                        stored.with_symbol(&normalized_symbol),
                        normalized_symbol.as_str(),
                        exchange_mic.as_deref(),
                        instrument_type.as_ref(),
                    )
                });
            // Options take the broker's currency: a provider quote for each
            // contract is slow, and fails once the contract has expired.
            let allow_provider_lookup = allow_live_resolution
                && quote_mode != Some(QuoteMode::Manual)
                && !matches!(
                    instrument_type.as_ref(),
                    Some(InstrumentType::Crypto | InstrumentType::Fx | InstrumentType::Option)
                );
            let has_deterministic_precedence = normalize_quote_ccy_code(quote_ccy_input.as_deref())
                .is_some()
                || normalize_quote_ccy_code(existing_asset_quote_ccy.as_deref()).is_some();
            let provider_ccy = if allow_provider_lookup && !has_deterministic_precedence {
                self.fetch_provider_quote_ccy(
                    quote_lookup_symbol.as_str(),
                    exchange_mic.as_deref(),
                    instrument_type.as_ref(),
                    quote_ccy_cache,
                )
                .await
            } else {
                None
            };
            let (resolved_quote_ccy, resolution_source) = resolve_quote_ccy_precedence(
                quote_ccy_input.as_deref(),
                existing_asset_quote_ccy.as_deref(),
                provider_ccy.as_deref(),
                exchange_mic.as_deref().and_then(mic_to_currency),
                Some(currency.as_str()),
            )
            .unwrap_or_else(|| (currency.clone(), QuoteCcyResolutionSource::TerminalFallback));
            // Sync settles an option's currency here, so `ensure_assets` has
            // nothing to ask a provider about. Other fallbacks stay open for it.
            if (mode.is_sync() && is_option)
                || matches!(
                    resolution_source,
                    QuoteCcyResolutionSource::ExplicitInput
                        | QuoteCcyResolutionSource::ProviderQuote
                )
            {
                quote_ccy_for_asset = Some(resolved_quote_ccy.clone());
            }
            resolved_quote_ccy
        };

        // Normalize activity bonds the same way as holdings before asset lookup.
        let (asset_symbol, asset_exchange_mic) = if instrument_type == Some(InstrumentType::Bond) {
            let canonical = canonicalize_market_identity(
                instrument_type.clone(),
                Some(&normalized_symbol),
                exchange_mic.as_deref(),
                Some(&asset_currency),
            );
            (
                canonical
                    .instrument_symbol
                    .unwrap_or_else(|| normalized_symbol.clone()),
                canonical.instrument_exchange_mic,
            )
        } else {
            (normalized_symbol.clone(), exchange_mic)
        };

        // Look up existing asset by instrument fields to get its UUID
        let existing_id = if instrument_type == Some(InstrumentType::Bond) {
            submitted_asset_id
        } else {
            Self::find_stored_asset_id(
                stored,
                &asset_symbol,
                asset_exchange_mic.as_deref(),
                instrument_type.as_ref(),
                Some(&asset_currency),
            )
            .or(submitted_asset_id)
        };
        let asset_metadata = if is_option {
            Self::custom_option_multiplier(activity.metadata.as_deref()).and_then(|multiplier| {
                crate::assets::build_option_metadata(&normalized_symbol, multiplier)
            })
        } else {
            None
        };

        let broker_instrument_subtype = if mode.is_sync()
            && existing_id.is_none()
            && instrument_type == Some(InstrumentType::Equity)
        {
            activity
                .metadata
                .as_deref()
                .and_then(|metadata| serde_json::from_str::<serde_json::Value>(metadata).ok())
                .and_then(|metadata| {
                    crate::assets::BrokerInstrumentSubtype::from_snaptrade_code(
                        metadata
                            .get(BROKER_SYMBOL_METADATA_KEY)?
                            .get(BROKER_SYMBOL_TYPE_CODE_KEY)?
                            .as_str()?,
                    )
                })
        } else {
            None
        };
        let spec = AssetSpec {
            id: existing_id,
            display_code: Some(asset_symbol.clone()),
            instrument_symbol: Some(asset_symbol),
            instrument_exchange_mic: asset_exchange_mic,
            instrument_type,
            broker_instrument_subtype,
            quote_ccy: asset_currency,
            requested_quote_ccy: quote_ccy_for_asset,
            kind,
            quote_mode,
            name: activity.get_name().map(|s| s.to_string()),
            provider_config: None,
            provider_id: activity
                .asset
                .as_ref()
                .and_then(|asset| asset.provider_id.clone()),
            provider_symbol: activity
                .asset
                .as_ref()
                .and_then(|asset| asset.provider_symbol.clone()),
            metadata: asset_metadata,
        };
        Ok(Some(spec))
    }

    /// Validates currency codes on an activity, marking invalid if malformed.
    fn validate_currency(&self, activity: &mut ActivityImport, account_currency: &str) {
        if activity.currency.is_empty() {
            activity.is_valid = false;
            let mut errors = activity.errors.take().unwrap_or_default();
            errors
                .entry("currency".to_string())
                .or_default()
                .push("Activity currency is missing in the import data.".to_string());
            activity.errors = Some(errors);
        } else if activity.currency != account_currency {
            let from = account_currency;
            let to = &activity.currency;
            if from.len() != 3
                || !from.chars().all(|c| c.is_alphabetic())
                || to.len() != 3
                || !to.chars().all(|c| c.is_alphabetic())
            {
                activity.is_valid = false;
                let mut errors = activity.errors.take().unwrap_or_default();
                errors
                    .entry("currency".to_string())
                    .or_default()
                    .push(format!("Invalid currency code: {} or {}", from, to));
                activity.errors = Some(errors);
            }
        }
    }

    fn normalize_import_activity_subtype(activity: &mut ActivityImport) {
        activity.subtype = NewActivity::canonicalize_subtype_for_activity(
            &activity.activity_type,
            activity.subtype.as_deref(),
        );
        if activity
            .subtype
            .as_deref()
            .is_some_and(|subtype| subtype.eq_ignore_ascii_case(&activity.activity_type))
        {
            activity.subtype = None;
        }
    }

    fn parse_import_quote_mode(quote_mode: Option<&str>) -> Option<QuoteMode> {
        match quote_mode?.trim().to_uppercase().as_str() {
            "MARKET" => Some(QuoteMode::Market),
            "MANUAL" => Some(QuoteMode::Manual),
            _ => None,
        }
    }

    fn reviewed_import_asset_metadata_is_sufficient(activity: &ActivityImport) -> bool {
        ImportAssetResolutionInput {
            key: String::new(),
            source_symbol: activity.symbol.clone(),
            account_currency: String::new(),
            activity_currency: None,
            exchange_mic: activity.exchange_mic.clone(),
            quote_ccy: activity.quote_ccy.clone(),
            instrument_type: Self::parse_instrument_type(activity.instrument_type.as_deref()),
            quote_mode: Self::parse_import_quote_mode(activity.quote_mode.as_deref()),
            isin: None,
            asset_id: activity.asset_id.clone(),
            provider_id: None,
            provider_symbol: None,
            name: None,
        }
        .reviewed_metadata_is_sufficient()
    }

    fn validate_import_asset_backed_income_values(
        activity: &ActivityImport,
    ) -> std::result::Result<(), (String, String)> {
        let quantity = activity.quantity.map(|value| value.abs());
        let unit_price = activity.unit_price.map(|value| value.abs());
        let amount = activity.amount.map(|value| value.abs());

        NewActivity::validate_asset_backed_income_values(
            &activity.activity_type,
            activity.subtype.as_deref(),
            quantity,
            unit_price,
            amount,
        )
        .map_err(|err| {
            let message = err.to_string();
            let field = if message.contains("positive quantity") {
                "quantity"
            } else if message.contains("Income amount") {
                "amount"
            } else {
                "unitPrice"
            };
            (field.to_string(), message)
        })
    }

    async fn check_activities_import_for_account(
        &self,
        account_id: String,
        activities: Vec<ActivityImport>,
    ) -> Result<Vec<ActivityImport>> {
        let account: Account = self.account_service.get_account(&account_id)?;
        let base_ccy = self.account_service.get_base_currency().unwrap_or_default();
        let account_currency = resolve_currency(&[&account.currency, &base_ccy]);

        let asset_resolution_inputs: Vec<ImportAssetResolutionInput> = activities
            .iter()
            .filter_map(|a| {
                let sym = a.symbol.trim();
                if sym.is_empty()
                    || !matches!(
                        Self::classify_import_symbol_disposition(
                            &a.activity_type,
                            a.subtype.as_deref(),
                            sym,
                            a.quantity,
                            a.unit_price,
                        ),
                        ImportSymbolDisposition::ResolveAsset
                    )
                    || a.asset_id
                        .as_deref()
                        .is_some_and(|id| !id.trim().is_empty())
                    || Self::reviewed_import_asset_metadata_is_sufficient(a)
                {
                    return None;
                }

                let activity_currency = a.currency.trim();
                let input_key = import_asset_resolution_key(a, activity_currency);
                Some(ImportAssetResolutionInput {
                    key: input_key,
                    source_symbol: a.symbol.clone(),
                    account_currency: account_currency.clone(),
                    activity_currency: (!activity_currency.is_empty())
                        .then(|| activity_currency.to_string()),
                    exchange_mic: a.exchange_mic.clone(),
                    quote_ccy: a.quote_ccy.clone(),
                    instrument_type: Self::parse_instrument_type(a.instrument_type.as_deref()),
                    quote_mode: Self::parse_import_quote_mode(a.quote_mode.as_deref()),
                    isin: normalize_isin_key(a.isin.as_deref()),
                    asset_id: a.asset_id.clone(),
                    provider_id: a.provider_id.clone(),
                    provider_symbol: a.provider_symbol.clone(),
                    name: None,
                })
            })
            .collect();
        let asset_resolution_outputs = if asset_resolution_inputs.is_empty() {
            Vec::new()
        } else {
            self.asset_service
                .resolve_import_asset_inputs(asset_resolution_inputs)
                .await?
        };
        let mut asset_resolution_cache: HashMap<String, crate::assets::AssetResolutionOutput> =
            HashMap::new();
        for output in asset_resolution_outputs {
            asset_resolution_cache.insert(output.key.clone(), output);
        }
        let mut quote_ccy_cache: QuoteCcyCache = HashMap::new();
        let mut activities_with_status: Vec<ActivityImport> = Vec::new();
        let mut cash_terms: HashMap<String, ImportCashTerms> = HashMap::new();

        for mut activity in activities {
            // Recomputed below: a marker from an earlier check may be stale.
            activity.duplicate_of_id = None;
            activity.duplicate_of_line_number = None;
            if let Some(warnings) = activity.warnings.as_mut() {
                warnings.remove(POSSIBLE_DUPLICATE_WARNING);
            }
            activity.id = Some(Uuid::new_v4().to_string());
            if activity.account_name.is_none() {
                activity.account_name = Some(account.name.clone());
            }
            if activity.account_id.is_none() {
                activity.account_id = Some(account_id.clone());
            }
            // Only the type here: the symbol is checked once the row is known
            // to resolve an asset, so a cash placeholder ("-", "$CASH") is not
            // mistaken for a security.
            if let Some(message) =
                Self::account_activity_validation_message(&activity.activity_type, None, &account)
            {
                Self::add_activity_error(&mut activity, "activityType", &message);
                activities_with_status.push(activity);
                continue;
            }
            // Flag a date the import would reject, so the check agrees with it.
            // The checked row keeps the day as submitted; the import stores it.
            match self.validate_and_normalize_activity_date(&activity.date) {
                Ok(_) => activity.date = activity.date.trim().to_string(),
                Err(error) => {
                    Self::add_activity_error(&mut activity, "activityDate", &error.to_string());
                    activities_with_status.push(activity);
                    continue;
                }
            }
            self.hydrate_import_activity_from_asset_id(&mut activity);
            Self::normalize_import_activity_subtype(&mut activity);
            let symbol = activity.symbol.trim().to_string();

            if let Err((field, message)) =
                Self::validate_import_asset_backed_income_values(&activity)
            {
                activity.is_valid = false;
                let mut errors = std::collections::HashMap::new();
                errors.insert(field, vec![message]);
                activity.errors = Some(errors);
                activities_with_status.push(activity);
                continue;
            }

            match Self::classify_import_symbol_disposition(
                &activity.activity_type,
                activity.subtype.as_deref(),
                &symbol,
                activity.quantity,
                activity.unit_price,
            ) {
                ImportSymbolDisposition::CashMovement => {
                    activity.symbol = String::new();
                    activity.exchange_mic = None;
                    activity.quote_ccy = None;
                    activity.instrument_type = None;
                    if activity.currency.is_empty() {
                        activity.currency = account_currency.clone();
                    }
                    activity.is_valid = true;
                    self.validate_currency(&mut activity, &account_currency);
                    activities_with_status.push(activity);
                    continue;
                }
                ImportSymbolDisposition::NeedsReview(msg) => {
                    activity.is_valid = false;
                    let mut errors = std::collections::HashMap::new();
                    errors.insert("symbol".to_string(), vec![msg]);
                    activity.errors = Some(errors);
                    activities_with_status.push(activity);
                    continue;
                }
                ImportSymbolDisposition::ResolveAsset => {
                    if symbol.is_empty() {
                        activity.is_valid = false;
                        let mut errors = std::collections::HashMap::new();
                        errors.insert(
                            "symbol".to_string(),
                            vec![format!(
                                "Symbol is required for {} activities.",
                                &activity.activity_type
                            )],
                        );
                        activity.errors = Some(errors);
                        activities_with_status.push(activity);
                        continue;
                    }
                    if is_garbage_symbol(&symbol) {
                        activity.is_valid = false;
                        let mut errors = std::collections::HashMap::new();
                        errors.insert(
                            "symbol".to_string(),
                            vec![format!(
                                "Invalid symbol '{}'. Please correct or remove it.",
                                &symbol
                            )],
                        );
                        activity.errors = Some(errors);
                        activities_with_status.push(activity);
                        continue;
                    }
                    if let Some(message) = Self::account_activity_validation_message(
                        &activity.activity_type,
                        Some(&symbol),
                        &account,
                    ) {
                        Self::add_activity_error(&mut activity, "symbol", &message);
                        activities_with_status.push(activity);
                        continue;
                    }
                }
            }

            let resolution_key = import_asset_resolution_key(&activity, activity.currency.trim());
            let asset_resolution = asset_resolution_cache.get(&resolution_key);
            let resolution_quote_ccy = asset_resolution
                .and_then(|output| output.quote_ccy.clone())
                .filter(|currency| !currency.trim().is_empty());
            let resolution_quote_ccy_source =
                asset_resolution.and_then(|output| output.quote_ccy_source);
            let exchange_mic = activity
                .exchange_mic
                .clone()
                .or_else(|| asset_resolution.and_then(|output| output.exchange_mic.clone()));

            // Same rule as the save paths: a venue on the row is better evidence than
            // a suffix that resolves elsewhere, so a contradicted suffix stays on the
            // ticker rather than renaming the instrument.
            let (base_symbol, suffix_mic) =
                parse_symbol_with_known_exchange(&symbol, activity.exchange_mic.as_deref());
            let has_import_market_hint = activity
                .exchange_mic
                .as_deref()
                .map(str::trim)
                .is_some_and(|mic| !mic.is_empty())
                || suffix_mic.is_some();
            let resolved_mic = activity
                .exchange_mic
                .clone()
                .or_else(|| suffix_mic.map(|s| s.to_string()))
                .or(exchange_mic);

            let (inferred_kind, inferred_instrument_type) =
                self.infer_asset_kind(base_symbol, resolved_mic.as_deref(), None);
            let instrument_type_input =
                Self::parse_instrument_type(activity.instrument_type.as_deref());
            let resolution_instrument_type =
                asset_resolution.and_then(|output| output.instrument_type.clone());
            let effective_instrument_type = instrument_type_input
                .clone()
                .or(resolution_instrument_type)
                .or(inferred_instrument_type.clone());
            let resolution_kind = asset_resolution.and_then(|output| output.kind.clone());
            let effective_kind = instrument_type_input
                .as_ref()
                .map(Self::kind_from_instrument_type)
                .or(resolution_kind)
                .unwrap_or(inferred_kind);

            let is_crypto = effective_instrument_type.as_ref() == Some(&InstrumentType::Crypto);
            let is_non_security = matches!(
                effective_instrument_type.as_ref(),
                Some(InstrumentType::Crypto | InstrumentType::Fx)
            );
            let resolved_mic = if is_non_security { None } else { resolved_mic };
            let normalized_symbol = asset_resolution
                .and_then(|output| output.canonical_symbol.clone())
                .unwrap_or_else(|| {
                    if is_crypto {
                        parse_crypto_pair_symbol(base_symbol)
                            .map(|(base, _)| base)
                            .unwrap_or_else(|| base_symbol.to_string())
                    } else {
                        base_symbol.to_string()
                    }
                });

            let is_manual_quote = activity
                .quote_mode
                .as_deref()
                .map(|m| m.to_uppercase() == "MANUAL")
                .unwrap_or(false);

            activity.exchange_mic = resolved_mic.clone();
            activity.symbol = normalized_symbol.clone();
            if activity.instrument_type.is_none() {
                activity.instrument_type = effective_instrument_type
                    .as_ref()
                    .map(|it| it.as_db_str().to_string());
            }
            if activity.provider_id.is_none() {
                activity.provider_id =
                    asset_resolution.and_then(|output| output.provider_id.clone());
            }
            if activity.provider_symbol.is_none() {
                activity.provider_symbol =
                    asset_resolution.and_then(|output| output.provider_symbol.clone());
            }

            let mut asset_currency: Option<String> = None;
            let quote_ccy_input = if matches!(
                effective_instrument_type,
                Some(InstrumentType::Crypto | InstrumentType::Fx)
            ) {
                parse_crypto_pair_symbol(base_symbol)
                    .map(|(_, quote)| quote)
                    .or_else(|| Self::normalize_quote_ccy(activity.quote_ccy.as_deref()))
                    .or_else(|| {
                        let c = activity.currency.trim();
                        if c.is_empty() {
                            None
                        } else {
                            Some(c.to_string())
                        }
                    })
            } else {
                None
            };
            let existing_id = activity
                .asset_id
                .clone()
                .or_else(|| asset_resolution.and_then(|output| output.existing_asset_id.clone()))
                .or_else(|| {
                    self.find_existing_asset_id(
                        &normalized_symbol,
                        resolved_mic.as_deref(),
                        effective_instrument_type.as_ref(),
                        quote_ccy_input.as_deref(),
                    )
                });

            // Equity without MIC must match an existing asset, be manual-quoted or be
            // resolved by its provider without an exchange. Check AFTER
            // find_existing_asset_id so custom assets (e.g. delisted TWTR) with no MIC
            // are still matched.
            let is_equity = effective_kind == AssetKind::Investment
                && effective_instrument_type.as_ref() == Some(&InstrumentType::Equity);
            if is_equity
                && resolved_mic.is_none()
                && !is_manual_quote
                && existing_id.is_none()
                && !asset_resolution.is_some_and(|output| output.resolves_without_exchange)
            {
                activity.is_valid = false;
                let mut errors = std::collections::HashMap::new();
                errors.insert(
                    "symbol".to_string(),
                    vec![format!(
                        "Could not find '{}' in market data. Please search for the correct ticker symbol.",
                        &activity.symbol
                    )],
                );
                activity.errors = Some(errors);
                activities_with_status.push(activity);
                continue;
            }
            let existing_asset = existing_id
                .as_deref()
                .and_then(|id| self.asset_service.get_asset_by_id(id).ok());
            // Alternative assets count toward net worth on their own, so a row
            // can't put one in an account; review shows why before import.
            if effective_kind.is_alternative()
                || existing_asset
                    .as_ref()
                    .is_some_and(|asset| asset.kind.is_alternative())
            {
                activity.is_valid = false;
                Self::add_activity_error(
                    &mut activity,
                    "symbol",
                    crate::assets::ALTERNATIVE_ASSET_NOT_IN_ACCOUNT,
                );
                activities_with_status.push(activity);
                continue;
            }
            if let Some(ref id) = existing_id {
                activity.asset_id = Some(id.clone());
                if let Some(asset) = existing_asset {
                    cash_terms.insert(
                        id.clone(),
                        ImportCashTerms {
                            multiplier: asset.contract_multiplier(),
                            is_crypto: asset.instrument_type == Some(InstrumentType::Crypto),
                        },
                    );
                    activity.symbol_name = asset.name;
                    asset_currency = Some(asset.quote_ccy.clone());
                    if activity.quote_mode.is_none() {
                        activity.quote_mode = Some(match asset.quote_mode {
                            QuoteMode::Manual => "MANUAL".to_string(),
                            QuoteMode::Market => "MARKET".to_string(),
                        });
                    }
                } else {
                    activity.symbol_name = Some(normalized_symbol.clone());
                }
            } else {
                // Use provider-supplied name when available; fall back to symbol
                let reviewed_name = activity
                    .symbol_name
                    .clone()
                    .filter(|n| !n.trim().is_empty());
                let provider_name = asset_resolution
                    .and_then(|output| output.name.clone())
                    .filter(|n| {
                        !n.is_empty() && n.to_uppercase() != normalized_symbol.to_uppercase()
                    });
                activity.symbol_name = reviewed_name
                    .or(provider_name)
                    .or_else(|| Some(normalized_symbol.clone()));
            }

            if activity.quote_ccy.is_none() {
                let terminal_fallback = if activity.currency.trim().is_empty() {
                    account_currency.as_str()
                } else {
                    activity.currency.as_str()
                };
                let resolution_explicit_quote_ccy = if resolution_quote_ccy_source
                    == Some(QuoteCcyResolutionSource::ExplicitInput)
                {
                    resolution_quote_ccy.as_deref()
                } else {
                    None
                };
                let explicit_quote_ccy = Self::normalize_quote_ccy(activity.quote_ccy.as_deref())
                    .or_else(|| Self::normalize_quote_ccy(resolution_explicit_quote_ccy));

                let (resolved_quote_ccy, resolution_source) = if matches!(
                    effective_instrument_type,
                    Some(InstrumentType::Crypto | InstrumentType::Fx)
                ) {
                    self.resolve_quote_ccy(
                        &normalized_symbol,
                        None,
                        effective_instrument_type.as_ref(),
                        parse_crypto_pair_symbol(base_symbol)
                            .map(|(_, quote)| quote)
                            .or(explicit_quote_ccy.clone())
                            .or(resolution_quote_ccy.clone())
                            .as_deref(),
                        asset_currency.as_deref(),
                        terminal_fallback,
                        false,
                    )
                    .await
                } else {
                    let activity_quote_ccy = (has_import_market_hint
                        && !activity.currency.trim().is_empty())
                    .then_some(activity.currency.as_str());
                    let has_deterministic = normalize_quote_ccy_code(explicit_quote_ccy.as_deref())
                        .is_some()
                        || normalize_quote_ccy_code(asset_currency.as_deref()).is_some();
                    let provider_ccy = if resolution_quote_ccy_source
                        == Some(QuoteCcyResolutionSource::ProviderQuote)
                    {
                        resolution_quote_ccy.clone()
                    } else if has_deterministic {
                        None
                    } else {
                        self.fetch_provider_quote_ccy(
                            &normalized_symbol,
                            resolved_mic.as_deref(),
                            effective_instrument_type.as_ref(),
                            &mut quote_ccy_cache,
                        )
                        .await
                    };
                    let mic_fallback_ccy = if resolution_quote_ccy_source
                        == Some(QuoteCcyResolutionSource::MicFallback)
                    {
                        resolution_quote_ccy.as_deref()
                    } else {
                        resolved_mic.as_deref().and_then(mic_to_currency)
                    };
                    resolve_import_quote_ccy_precedence(
                        explicit_quote_ccy.as_deref(),
                        asset_currency.as_deref(),
                        activity_quote_ccy,
                        provider_ccy.as_deref(),
                        mic_fallback_ccy,
                        Some(terminal_fallback),
                    )
                    .unwrap_or_else(|| {
                        (
                            terminal_fallback.to_string(),
                            QuoteCcyResolutionSource::TerminalFallback,
                        )
                    })
                };

                activity.quote_ccy = Some(resolved_quote_ccy);

                if resolution_source == QuoteCcyResolutionSource::MicFallback {
                    let msg = format!(
                        "{} price currency was inferred as {} from the exchange. Please confirm it is correct.",
                        activity.symbol,
                        activity.quote_ccy.as_deref().unwrap_or_default(),
                    );
                    Self::add_activity_warning(&mut activity, "_quote_ccy_fallback", &msg);
                }
            }

            if activity.currency.is_empty() {
                activity.currency = self.resolve_activity_currency(
                    "",
                    asset_currency.as_deref(),
                    &account_currency,
                );
            }

            activity.is_valid = true;
            self.validate_currency(&mut activity, &account_currency);
            activities_with_status.push(activity);
        }

        for activity in activities_with_status
            .iter_mut()
            .filter(|activity| activity.is_valid)
        {
            if let Err(error) = check_import_charges(
                activity.charges.as_deref(),
                &activity.currency,
                activity.fee,
                activity.tax,
            ) {
                Self::add_activity_error(activity, "charges", &error.to_string());
            }
            if let Err(error) = validate_payee_length(activity.payee.as_deref()) {
                Self::add_activity_error(activity, "payee", &error.to_string());
            }
        }

        let timezone = self.configured_timezone();
        let mut rows: Vec<KeyedImportRow> = activities_with_status
            .iter()
            .enumerate()
            .filter(|(_, activity)| {
                activity.is_valid && activity.errors.as_ref().is_none_or(HashMap::is_empty)
            })
            .filter_map(|(position, activity)| {
                let key = Self::build_import_idempotency_key(activity, &account_id)?;
                let asset_id = activity.asset_id.as_deref();
                Some(Self::keyed_import_row(
                    position, activity, asset_id, key, timezone,
                ))
            })
            .collect();
        let batch_dup_sources = Self::find_batch_copies(&mut rows, timezone);
        let held = self
            .check_existing_duplicates(Self::value_keys(&rows))
            .unwrap_or_default();
        let matches =
            self.match_stored_activities(&mut rows, held, &batch_dup_sources, timezone)?;
        let duplicates: HashMap<usize, String> = rows
            .iter()
            .filter_map(|row| Some((row.position, matches.get(row)?.clone())))
            .collect();
        let keyed: Vec<usize> = rows.iter().map(|row| row.position).collect();

        for &idx in &keyed {
            if let Some(existing_id) = duplicates.get(&idx) {
                let activity = &mut activities_with_status[idx];
                Self::add_activity_warning(
                    activity,
                    "_duplicate",
                    "Duplicate activity already exists",
                );
                activity.duplicate_of_id = Some(existing_id.clone());
                continue;
            }

            if let Some(first_idx) = batch_dup_sources.get(&idx).copied() {
                let duplicate_line_number = activities_with_status
                    .get(first_idx)
                    .and_then(|a| a.line_number)
                    .unwrap_or((first_idx + 1) as i32);
                let activity = &mut activities_with_status[idx];
                Self::add_activity_warning(
                    activity,
                    "_duplicate",
                    &format!(
                        "Duplicate of line {} in this import batch",
                        duplicate_line_number
                    ),
                );
                activity.duplicate_of_line_number = Some(duplicate_line_number);
            }
        }

        // What is left matched nothing, so only a row's text can still tell it
        // from a stored activity. That may be a real second activity, so the
        // row is imported unless the user leaves it out.
        let possible_duplicates = {
            let unmatched: Vec<(usize, &ActivityImport)> = keyed
                .iter()
                .map(|&idx| (idx, &activities_with_status[idx]))
                .filter(|(_, activity)| {
                    activity.duplicate_of_id.is_none()
                        && activity.duplicate_of_line_number.is_none()
                })
                .collect();
            let claimed: HashSet<String> = duplicates.into_values().collect();
            // Only advice: a failed read must not make the rows invalid.
            self.find_possible_duplicates(&unmatched, &account_id, &cash_terms, claimed, timezone)
                .await
                .unwrap_or_else(|error| {
                    warn!("Import check could not look for possible duplicates: {error}");
                    Vec::new()
                })
        };
        for position in possible_duplicates {
            Self::add_activity_warning(
                &mut activities_with_status[position],
                POSSIBLE_DUPLICATE_WARNING,
                "Possible duplicate: an activity with the same date, type and values already exists",
            );
        }

        Ok(activities_with_status)
    }

    /// Normalizes an `ActivityImport` for DB insertion. Does NOT add validation errors —
    /// the import apply path runs a lightweight invariant check afterward.
    ///
    /// - CashMovement: clears symbol, exchange_mic, quote_ccy, instrument_type
    /// - Any row: falls back to `account_currency` when currency is missing
    /// - SPLIT: also falls back when the currency is not a 3-letter code
    fn normalize_for_insert(activity: &mut ActivityImport, account_currency: &str) {
        Self::normalize_import_activity_subtype(activity);

        if Self::classify_import_symbol_disposition(
            &activity.activity_type,
            activity.subtype.as_deref(),
            activity.symbol.trim(),
            activity.quantity,
            activity.unit_price,
        ) == ImportSymbolDisposition::CashMovement
        {
            activity.symbol = String::new();
            activity.exchange_mic = None;
            activity.quote_ccy = None;
            activity.instrument_type = None;
        }

        // The review step sends an empty currency whenever the user kept the account
        // currency (`currencySource: "default"` in the import UI), so every row needs
        // this fallback, not just cash movements. It has to run before the idempotency
        // key is built so the stored row matches what the review step keyed on.
        if activity.currency.trim().is_empty() {
            activity.currency = account_currency.to_string();
        }

        if activity.activity_type == ACTIVITY_TYPE_SPLIT {
            let ccy = activity.currency.trim();
            if ccy.len() != 3 || !ccy.chars().all(|c| c.is_ascii_alphabetic()) {
                activity.currency = account_currency.to_string();
            }
        }
    }
}

#[async_trait::async_trait]
impl ActivityServiceTrait for ActivityService {
    fn get_activity(&self, activity_id: &str) -> Result<Activity> {
        self.activity_repository.get_activity(activity_id)
    }

    /// Retrieves all activities
    fn get_activities(&self) -> Result<Vec<Activity>> {
        self.activity_repository.get_activities()
    }

    fn get_activities_including_archived_accounts(&self) -> Result<Vec<Activity>> {
        self.activity_repository
            .get_activities_including_archived_accounts()
    }

    /// Retrieves activities by account ID
    fn get_activities_by_account_id(&self, account_id: &str) -> Result<Vec<Activity>> {
        self.activity_repository
            .get_activities_by_account_id(account_id)
    }

    /// Retrieves activities by account IDs
    fn get_activities_by_account_ids(&self, account_ids: &[String]) -> Result<Vec<Activity>> {
        self.activity_repository
            .get_activities_by_account_ids(account_ids)
    }

    /// Retrieves all trading activities
    fn get_trading_activities(&self) -> Result<Vec<Activity>> {
        self.activity_repository.get_trading_activities()
    }

    /// Retrieves all income activities
    fn get_income_activities(&self) -> Result<Vec<Activity>> {
        self.activity_repository.get_income_activities()
    }

    /// Searches activities with various filters and pagination
    fn search_activities(
        &self,
        page: i64,
        page_size: i64,
        account_id_filter: Option<Vec<String>>,
        activity_type_filter: Option<Vec<String>>,
        asset_id_keyword: Option<String>,
        sort: Option<Sort>,
        needs_review_filter: Option<bool>,
        date_from: Option<NaiveDate>,
        date_to: Option<NaiveDate>,
        instrument_type_filter: Option<Vec<String>>,
        activity_id_filter: Option<Vec<String>>,
        asset_id_filter: Option<Vec<String>>,
    ) -> Result<ActivitySearchResponse> {
        self.activity_repository.search_activities(
            page,
            page_size,
            account_id_filter,
            activity_type_filter,
            asset_id_keyword,
            sort,
            needs_review_filter,
            date_from,
            date_to,
            instrument_type_filter,
            activity_id_filter,
            asset_id_filter,
        )
    }

    /// Searches activities using an exact UTC timestamp window for date filters.
    #[allow(clippy::too_many_arguments)]
    fn search_activities_in_utc_range(
        &self,
        page: i64,
        page_size: i64,
        account_id_filter: Option<Vec<String>>,
        activity_type_filter: Option<Vec<String>>,
        asset_id_keyword: Option<String>,
        sort: Option<Sort>,
        needs_review_filter: Option<bool>,
        date_from_utc: Option<DateTime<Utc>>,
        date_to_utc_exclusive: Option<DateTime<Utc>>,
        instrument_type_filter: Option<Vec<String>>,
        activity_id_filter: Option<Vec<String>>,
        asset_id_filter: Option<Vec<String>>,
    ) -> Result<ActivitySearchResponse> {
        self.activity_repository.search_activities_in_utc_range(
            page,
            page_size,
            account_id_filter,
            activity_type_filter,
            asset_id_keyword,
            sort,
            needs_review_filter,
            date_from_utc,
            date_to_utc_exclusive,
            instrument_type_filter,
            activity_id_filter,
            asset_id_filter,
        )
    }

    fn export_activities(
        &self,
        include_archived: bool,
        date_from_utc: Option<DateTime<Utc>>,
        date_to_utc_exclusive: Option<DateTime<Utc>>,
    ) -> Result<ActivitySearchResponse> {
        self.activity_repository.export_activities(
            include_archived,
            date_from_utc,
            date_to_utc_exclusive,
        )
    }

    /// Balances come from each account's whole history, not the page: a row's
    /// balance depends on every earlier row of its account, loaded or not.
    async fn attach_cash_balances(&self, response: &mut ActivitySearchResponse) -> Result<()> {
        let account_ids: Vec<String> = response
            .data
            .iter()
            .map(|row| row.account_id.clone())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        if account_ids.is_empty() {
            return Ok(());
        }
        // Each posted row's day as the engine dates it: its instant in the
        // configured timezone. Only rows stored with a timezone: older rows
        // without one (a bare date, SQLite's own timestamp shape) are read as
        // UTC by the engine but as local time by a list, so their closing cash
        // could belong to another day than the one they show.
        let timezone = self.configured_timezone();
        let row_days: Vec<(String, String, NaiveDate)> = response
            .data
            .iter()
            .filter(|row| row.status == ActivityStatus::Posted)
            .filter_map(|row| {
                let instant = DateTime::parse_from_rfc3339(&row.date)
                    .ok()?
                    .with_timezone(&Utc);
                Some((
                    row.id.clone(),
                    row.account_id.clone(),
                    activity_date_in_tz(instant, timezone),
                ))
            })
            .collect();
        let activity_repository = Arc::clone(&self.activity_repository);
        let account_service = Arc::clone(&self.account_service);
        let valuation_repository = self.valuation_repository.clone();
        let mut balances = crate::portfolio::coordinator::blocking(move || {
            let (running, mut day_end): (Vec<Account>, Vec<Account>) = account_service
                .get_accounts_by_ids(&account_ids)?
                .into_iter()
                .filter(shows_cash_balance)
                .partition(shows_running_cash_balance);
            let mut balances: HashMap<String, (ActivityCashBalance, CashBalanceScope)> =
                HashMap::new();

            // Cash and credit-card accounts: the cash after each row, from one
            // read of their whole histories.
            if !running.is_empty() {
                let ids: Vec<String> = running.iter().map(|account| account.id.clone()).collect();
                let mut histories: HashMap<String, Vec<CashLedgerActivity>> = HashMap::new();
                for activity in activity_repository.get_cash_ledger_activities(&ids)? {
                    histories
                        .entry(activity.account_id.clone())
                        .or_default()
                        .push(activity);
                }
                for account in running {
                    let history = histories.remove(&account.id).unwrap_or_default();
                    match running_cash_balances(&account, &history) {
                        Some(rows) => balances.extend(
                            rows.into_iter()
                                .map(|(id, balance)| (id, (balance, CashBalanceScope::Row))),
                        ),
                        // Its history holds securities, whose cash only the
                        // engine books: fall back to the engine's day-end cash.
                        None => day_end.push(account),
                    }
                }
            }

            // Other accounts: the cash at the end of each row's day, read from
            // the engine's valuations for the days the page spans. A day the
            // engine could not complete gets none: its cash may leave out a
            // currency it could not convert.
            let Some(valuations) = valuation_repository else {
                return Ok(balances);
            };
            for account in &day_end {
                let days: Vec<(&String, NaiveDate)> = row_days
                    .iter()
                    .filter(|(_, account_id, _)| *account_id == account.id)
                    .map(|(id, _, day)| (id, *day))
                    .collect();
                let (Some(first), Some(last)) = (
                    days.iter().map(|(_, day)| *day).min(),
                    days.iter().map(|(_, day)| *day).max(),
                ) else {
                    continue;
                };
                let by_day: HashMap<NaiveDate, DailyCashBalance> = valuations
                    .get_daily_cash_balances(&account.id, Some(first), Some(last))?
                    .into_iter()
                    .filter(|cash| cash.value_status != ValuationStatus::Unavailable)
                    .map(|cash| (cash.valuation_date, cash))
                    .collect();
                for (id, day) in days {
                    if let Some(cash) = by_day.get(&day) {
                        let balance = ActivityCashBalance {
                            currency: cash.account_currency.clone(),
                            balance: cash.cash_balance,
                        };
                        balances.insert(id.clone(), (balance, CashBalanceScope::Day));
                    }
                }
            }
            Ok(balances)
        })
        .await?;
        for row in &mut response.data {
            if let Some((balance, scope)) = balances.remove(&row.id) {
                row.cash_balance = Some(balance.balance.to_string());
                row.cash_balance_currency = Some(balance.currency);
                row.cash_balance_scope = Some(scope);
            }
        }
        Ok(())
    }

    /// Creates a new activity
    async fn create_activity(&self, activity: NewActivity) -> Result<Activity> {
        let prepared = self.prepare_new_activity(activity).await?;
        self.check_conversion_writes(std::slice::from_ref(&prepared), &[], &[])?;
        let created = self
            .activity_repository
            .create_activity(prepared)
            .await
            .map_err(Self::map_duplicate_idempotency_violation)?;

        // Emit domain event after successful creation
        let account_ids = vec![created.account_id.clone()];
        let asset_ids = created.asset_id.clone().into_iter().collect();
        let currencies = vec![created.currency.clone()];
        self.emit_activities_changed(
            account_ids,
            asset_ids,
            currencies,
            Some(created.activity_date),
        );
        self.emit_asset_split_activities_changed(std::iter::once(&created));

        Ok(created)
    }

    /// Updates an existing activity
    async fn update_activity(&self, mut activity: ActivityUpdate) -> Result<Activity> {
        // Get the existing activity BEFORE the update to capture old account_id and asset_id
        // This ensures we emit events for both old and new locations if they changed
        let existing = self.activity_repository.get_activity(&activity.id)?;
        self.hydrate_and_validate_update_against_existing(&mut activity, &existing)?;

        let pair = self.load_internal_transfer_pair_for_activity(&activity.id)?;
        let conversion = match pair {
            Some(_) => None,
            None => self.load_conversion_pair_for_activity(&activity.id)?,
        };
        let counterpart_update = match (pair.as_ref(), conversion.as_ref()) {
            (Some(pair), _) => {
                Self::validate_internal_cash_pair_currency_update(&activity, &existing, pair)?;
                self.build_counterpart_update(&activity, &existing, pair)?
            }
            (None, Some(conversion)) => Self::conversion_counterpart_update(
                &activity,
                &existing,
                conversion,
                self.configured_timezone(),
            )?,
            (None, None) => None,
        };

        if activity.unlink_transfer_pair_id.is_some() && pair.is_none() {
            return Err(Self::invalid_activity_data(
                "Transfer pair changed; refresh before editing",
            ));
        }
        let prepared = self.prepare_update_activity(activity, &existing).await?;

        let counterpart_id = match (pair.as_ref(), conversion.as_ref()) {
            (Some(pair), _) => Some(if existing.id == pair.transfer_in.id {
                pair.transfer_out.id.clone()
            } else {
                pair.transfer_in.id.clone()
            }),
            (None, Some(conversion)) => conversion
                .counterpart(&existing.id)
                .map(|row| row.id.clone()),
            (None, None) => None,
        };
        if let Some(counterpart_id) = counterpart_id {
            let counterpart_existing = self.activity_repository.get_activity(&counterpart_id)?;
            let mut updates = vec![prepared.clone()];
            if let Some(mut counterpart_update) = counterpart_update {
                self.hydrate_and_validate_update_against_existing(
                    &mut counterpart_update,
                    &counterpart_existing,
                )?;
                updates.push(
                    self.prepare_update_activity(counterpart_update, &counterpart_existing)
                        .await?,
                );
            }
            self.check_conversion_writes(&[], &updates, &[])?;
            let persisted = self
                .activity_repository
                .bulk_mutate_activities(Vec::new(), updates, Vec::new())
                .await?;

            let mut account_ids_set: HashSet<String> = HashSet::new();
            let mut asset_ids_set: HashSet<String> = HashSet::new();
            let mut currencies_set: HashSet<String> = HashSet::new();
            Self::add_activity_to_event_sets(
                &existing,
                &mut account_ids_set,
                &mut asset_ids_set,
                &mut currencies_set,
            );
            Self::add_activity_to_event_sets(
                &counterpart_existing,
                &mut account_ids_set,
                &mut asset_ids_set,
                &mut currencies_set,
            );
            for updated in &persisted.updated {
                Self::add_activity_to_event_sets(
                    updated,
                    &mut account_ids_set,
                    &mut asset_ids_set,
                    &mut currencies_set,
                );
            }

            let updated = persisted
                .updated
                .into_iter()
                .find(|updated| updated.id == prepared.id)
                .ok_or_else(|| Self::invalid_activity_data("Updated pair row was not returned"))?;
            let earliest_activity_at_utc = Self::earliest_activity_at_utc(
                [&existing, &counterpart_existing]
                    .into_iter()
                    .chain(std::iter::once(&updated)),
            );
            self.emit_activities_changed(
                account_ids_set.into_iter().collect(),
                asset_ids_set.into_iter().collect(),
                currencies_set.into_iter().collect(),
                earliest_activity_at_utc,
            );
            // A leg retyped in a paired unlink can become a split, which
            // revalues every account holding the asset.
            self.emit_asset_split_activities_changed([&existing, &updated]);

            return Ok(updated);
        }

        self.check_conversion_writes(&[], std::slice::from_ref(&prepared), &[])?;
        let updated = self.activity_repository.update_activity(prepared).await?;

        // Emit domain event after successful update
        // Include BOTH old and new account_ids and asset_ids (if they differ)
        let mut account_ids_set: HashSet<String> = HashSet::new();
        let mut asset_ids_set: HashSet<String> = HashSet::new();
        let mut currencies_set: HashSet<String> = HashSet::new();

        // Add old values
        account_ids_set.insert(existing.account_id.clone());
        if let Some(ref old_asset_id) = existing.asset_id {
            asset_ids_set.insert(old_asset_id.clone());
        }
        currencies_set.insert(existing.currency.clone());

        // Add new values
        account_ids_set.insert(updated.account_id.clone());
        if let Some(ref new_asset_id) = updated.asset_id {
            asset_ids_set.insert(new_asset_id.clone());
        }
        currencies_set.insert(updated.currency.clone());

        // Only a linked pair's other leg is kept in step (above). Other rows
        // sharing the source group, such as a broker's fee row, stay as they
        // are, as in `bulk_mutate_activities`.

        let account_ids: Vec<String> = account_ids_set.into_iter().collect();
        let asset_ids: Vec<String> = asset_ids_set.into_iter().collect();
        let currencies: Vec<String> = currencies_set.into_iter().collect();
        let earliest_activity_at_utc = existing.activity_date.min(updated.activity_date);
        self.emit_activities_changed(
            account_ids,
            asset_ids,
            currencies,
            Some(earliest_activity_at_utc),
        );
        self.emit_asset_split_activities_changed([&existing, &updated]);

        Ok(updated)
    }

    fn preview_activity_update(
        &self,
        mut activity: ActivityUpdate,
    ) -> Result<ActivityUpdatePreview> {
        // The same steps as `update_activity`, up to its writes.
        let existing = self.activity_repository.get_activity(&activity.id)?;
        if activity
            .get_symbol_code()
            .is_some_and(|symbol| !symbol.trim().is_empty())
        {
            return Err(Self::invalid_activity_data(
                "An update preview names the asset by its id, not by symbol",
            ));
        }
        self.hydrate_and_validate_update_against_existing(&mut activity, &existing)?;

        let pair = self.load_internal_transfer_pair_for_activity(&activity.id)?;
        if activity.unlink_transfer_pair_id.is_some() && pair.is_none() {
            return Err(Self::invalid_activity_data(
                "Transfer pair changed; refresh before editing",
            ));
        }
        let counterpart_update = match pair.as_ref() {
            Some(pair) => self.build_counterpart_update(&activity, &existing, pair)?,
            None => match self.load_conversion_pair_for_activity(&activity.id)? {
                Some(conversion) => Self::conversion_counterpart_update(
                    &activity,
                    &existing,
                    &conversion,
                    self.configured_timezone(),
                )?,
                None => None,
            },
        };
        let activity = self.preview_prepared_update(activity, existing)?;
        let linked = match counterpart_update {
            Some(mut counterpart_update) => {
                let counterpart_existing = self
                    .activity_repository
                    .get_activity(&counterpart_update.id)?;
                self.hydrate_and_validate_update_against_existing(
                    &mut counterpart_update,
                    &counterpart_existing,
                )?;
                Some(self.preview_prepared_update(counterpart_update, counterpart_existing)?)
            }
            None => None,
        };
        // A preview refuses what the save would: an edit that breaks a
        // conversion (rules R7.5).
        let mut updates = vec![activity.update.clone()];
        updates.extend(linked.as_ref().map(|linked| linked.update.clone()));
        self.check_conversion_writes(&[], &updates, &[])?;

        Ok(ActivityUpdatePreview { activity, linked })
    }

    fn review_activity_split_effects(
        &self,
        mut activity: ActivityUpdate,
    ) -> Result<Vec<ActivitySplitEffect>> {
        let existing = self.activity_repository.get_activity(&activity.id)?;
        let pair = self.load_internal_transfer_pair_for_activity(&activity.id)?;
        let counterpart = match pair.as_ref() {
            Some(pair) => self.build_counterpart_update(&activity, &existing, pair)?,
            None => match self.load_conversion_pair_for_activity(&activity.id)? {
                Some(conversion) => Self::conversion_counterpart_update(
                    &activity,
                    &existing,
                    &conversion,
                    self.configured_timezone(),
                )?,
                None => None,
            },
        };
        let unlink_effect = match activity.unlink_transfer_pair_id.as_deref() {
            Some(counterpart_id) => {
                if pair.is_none() {
                    return Err(Self::invalid_activity_data(
                        "Transfer pair changed; refresh before editing",
                    ));
                }
                Some(
                    self.activity_repository
                        .preview_unchanged_split_effect(counterpart_id)?,
                )
            }
            None => None,
        };
        // With no allocations on either leg, only capture state. Resolving a
        // new symbol or deriving its multiplier belongs to the existing write;
        // it cannot remove splits that are absent at this snapshot.
        let mut ids = vec![activity.id.as_str()];
        if let Some(counterpart) = &counterpart {
            ids.push(&counterpart.id);
        }
        let mut any_splits = false;
        for id in ids {
            any_splits |= self.activity_repository.has_spending_splits(id)?;
        }
        if !any_splits {
            let mut effects = vec![self.activity_repository.preview_split_effect(&activity)?];
            if let Some(counterpart) = counterpart {
                effects.push(
                    self.activity_repository
                        .preview_split_effect(&counterpart)?,
                );
            }
            effects.extend(unlink_effect);
            return Ok(effects);
        }
        // Account/type changes already invalidate splits in the financial
        // writer, independently of a new symbol's resolution or multiplier.
        // Capture that effect directly and leave asset creation to the write.
        if activity
            .get_symbol_id()
            .is_none_or(|id| id.trim().is_empty())
            && activity
                .get_symbol_code()
                .is_some_and(|s| !s.trim().is_empty())
            && (activity.account_id != existing.account_id
                || !activity
                    .activity_type
                    .trim()
                    .eq_ignore_ascii_case(effective_activity_type(
                        &existing.activity_type,
                        existing.activity_type_override.as_deref(),
                    )))
        {
            let effect = self.activity_repository.preview_split_effect(&activity)?;
            if effect.removed_splits > 0 {
                let mut effects = vec![effect];
                if let Some(mut counterpart) = counterpart {
                    let stored = self.activity_repository.get_activity(&counterpart.id)?;
                    self.hydrate_and_validate_update_against_existing(&mut counterpart, &stored)?;
                    let preview = self.preview_prepared_update(counterpart, stored)?;
                    effects.push(
                        self.activity_repository
                            .preview_split_effect(&preview.update)?,
                    );
                }
                effects.extend(unlink_effect);
                return Ok(effects);
            }
        }
        // Stored IDs can be priced locally and must retain their own multiplier.
        // Symbol-only native inputs still avoid adding provider calls to review.
        if activity
            .get_symbol_code()
            .is_some_and(|symbol| !symbol.trim().is_empty())
        {
            activity.asset = match activity.get_symbol_id().filter(|id| !id.trim().is_empty()) {
                Some(id) => Some(AssetResolutionInput {
                    id: Some(id.to_string()),
                    ..Default::default()
                }),
                None => Self::activity_asset_input(&existing),
            };
        }
        let preview = self.preview_activity_update(activity)?;
        let mut effects = vec![self
            .activity_repository
            .preview_split_effect(&preview.activity.update)?];
        if let Some(linked) = preview.linked {
            effects.push(
                self.activity_repository
                    .preview_split_effect(&linked.update)?,
            );
        }
        effects.extend(unlink_effect);
        Ok(effects)
    }

    async fn review_internal_transfer_pair_split_effects(
        &self,
        request: InternalTransferPairRequest,
    ) -> Result<Vec<ActivitySplitEffect>> {
        let values = self.validate_internal_pair_request(&request)?;
        let (_, updates) = self.build_internal_pair_update_inputs(&request, &values)?;
        updates
            .into_iter()
            .map(|update| {
                let existing = self.activity_repository.get_activity(&update.id)?;
                // Cash pair inputs have no asset. This existing pure path shares
                // save normalization without registering proposed FX currencies.
                let preview = self.preview_prepared_update(update, existing)?;
                self.activity_repository
                    .preview_split_effect(&preview.update)
            })
            .collect()
    }

    /// Deletes an activity
    async fn delete_activity(&self, activity_id: String) -> Result<Activity> {
        // A transfer pair or a conversion (rules R7.5) is deleted whole.
        let pair_ids = match self.load_internal_transfer_pair_for_activity(&activity_id)? {
            Some(pair) => Some([pair.transfer_out.id, pair.transfer_in.id]),
            None => self
                .load_conversion_pair_for_activity(&activity_id)?
                .map(|pair| [pair.leaving.id, pair.arriving.id]),
        };
        if let Some(pair_ids) = pair_ids {
            let delete_ids = pair_ids.to_vec();
            let persisted = self
                .activity_repository
                .bulk_mutate_activities(Vec::new(), Vec::new(), delete_ids)
                .await?;

            let deleted = persisted
                .deleted
                .iter()
                .find(|activity| activity.id == activity_id)
                .cloned()
                .ok_or_else(|| Self::invalid_activity_data("Deleted pair row was not returned"))?;

            let mut account_ids_set: HashSet<String> = HashSet::new();
            let mut asset_ids_set: HashSet<String> = HashSet::new();
            let mut currencies_set: HashSet<String> = HashSet::new();
            for activity in &persisted.deleted {
                Self::add_activity_to_event_sets(
                    activity,
                    &mut account_ids_set,
                    &mut asset_ids_set,
                    &mut currencies_set,
                );
            }
            self.emit_activities_changed(
                account_ids_set.into_iter().collect(),
                asset_ids_set.into_iter().collect(),
                currencies_set.into_iter().collect(),
                Self::earliest_activity_at_utc(persisted.deleted.iter()),
            );

            return Ok(deleted);
        }

        let deleted = self
            .activity_repository
            .delete_activity(activity_id)
            .await?;

        // Emit domain event after successful deletion
        let account_ids = vec![deleted.account_id.clone()];
        let asset_ids = deleted.asset_id.clone().into_iter().collect();
        let currencies = vec![deleted.currency.clone()];
        self.emit_activities_changed(
            account_ids,
            asset_ids,
            currencies,
            Some(deleted.activity_date),
        );
        self.emit_asset_split_activities_changed(std::iter::once(&deleted));

        Ok(deleted)
    }

    fn get_activity_deletion_ids(&self, activity_id: &str) -> Result<Vec<String>> {
        let activity = self.activity_repository.get_activity(activity_id)?;
        match activity.source_group_id {
            Some(group_id) => Ok(self
                .activity_repository
                .get_activities_by_source_group_ids(&[group_id])?
                .into_iter()
                .map(|activity| activity.id)
                .collect()),
            None => Ok(vec![activity.id]),
        }
    }

    async fn delete_activities_checked(&self, activity_ids: Vec<String>) -> Result<Vec<Activity>> {
        let deleted = self
            .activity_repository
            .delete_activities_checked(activity_ids)
            .await?;
        let mut account_ids = HashSet::new();
        let mut asset_ids = HashSet::new();
        let mut currencies = HashSet::new();
        for activity in &deleted {
            Self::add_activity_to_event_sets(
                activity,
                &mut account_ids,
                &mut asset_ids,
                &mut currencies,
            );
        }
        self.emit_activities_changed(
            account_ids.into_iter().collect(),
            asset_ids.into_iter().collect(),
            currencies.into_iter().collect(),
            Self::earliest_activity_at_utc(deleted.iter()),
        );
        self.emit_asset_split_activities_changed(deleted.iter());
        Ok(deleted)
    }

    fn get_transfer_pair_for_activity(
        &self,
        activity_id: String,
    ) -> Result<Option<InternalTransferPairResponse>> {
        if let Some(pair) = self.load_internal_transfer_pair_for_activity(&activity_id)? {
            return Ok(Some(Self::transfer_pair_response(pair)));
        }
        // A conversion is a pair too (rules R7.5): its leaving row is the
        // outgoing side, its arriving row the incoming one.
        Ok(self
            .load_conversion_pair_for_activity(&activity_id)?
            .map(|pair| InternalTransferPairResponse {
                transfer_out: pair.leaving,
                transfer_in: pair.arriving,
            }))
    }

    fn find_transfer_match_candidates(
        &self,
        request: TransferMatchCandidateRequest,
    ) -> Result<Vec<TransferMatchCandidate>> {
        let source = self
            .activity_repository
            .get_activity(&request.activity_id)?;
        // A deposit or withdrawal can be converted into a transfer, so its
        // candidates include both plain cash flows and transfers. So can a
        // card's credit, which a payment towards the card is saved as.
        let is_cash = Self::cash_flow_transfer_type(&source).is_some();
        let with_cash_flows = is_cash && request.include_cash_flows;
        let counterpart_types: &[&str] = match source.effective_type() {
            ACTIVITY_TYPE_TRANSFER_IN if with_cash_flows => {
                &[ACTIVITY_TYPE_TRANSFER_OUT, ACTIVITY_TYPE_WITHDRAWAL]
            }
            ACTIVITY_TYPE_TRANSFER_IN => &[ACTIVITY_TYPE_TRANSFER_OUT],
            ACTIVITY_TYPE_TRANSFER_OUT if with_cash_flows => {
                &[ACTIVITY_TYPE_TRANSFER_IN, ACTIVITY_TYPE_DEPOSIT]
            }
            ACTIVITY_TYPE_TRANSFER_OUT => &[ACTIVITY_TYPE_TRANSFER_IN],
            ACTIVITY_TYPE_WITHDRAWAL if is_cash => {
                &[ACTIVITY_TYPE_DEPOSIT, ACTIVITY_TYPE_TRANSFER_IN]
            }
            ACTIVITY_TYPE_DEPOSIT if is_cash => {
                &[ACTIVITY_TYPE_WITHDRAWAL, ACTIVITY_TYPE_TRANSFER_OUT]
            }
            ACTIVITY_TYPE_CREDIT if self.conversion_transfer_type(&source)?.is_some() => {
                &[ACTIVITY_TYPE_WITHDRAWAL, ACTIVITY_TYPE_TRANSFER_OUT]
            }
            _ => {
                return Err(Self::invalid_activity_data(
                    "Transfer match candidates require a transfer, deposit or withdrawal",
                ));
            }
        };
        let all_activities = self.activity_repository.get_activities()?;
        let transfer_resolution = TransferPairResolution::from_activities(&all_activities);
        if transfer_resolution.pair_for_activity(&source.id).is_some() {
            return Ok(Vec::new());
        }

        // Only a cash deposit or withdrawal can be converted.
        let convertible = all_activities.iter().filter(|candidate| {
            !matches!(
                candidate.effective_type(),
                ACTIVITY_TYPE_DEPOSIT | ACTIVITY_TYPE_WITHDRAWAL
            ) || Self::cash_flow_transfer_type(candidate).is_some()
        });
        Ok(Self::transfer_match_candidates(
            &source,
            counterpart_types,
            &TransferCandidatePool::new(convertible, &transfer_resolution),
            request.window_days.unwrap_or(7).clamp(0, 90),
            request.limit.unwrap_or(25).clamp(1, 100),
        ))
    }

    async fn find_unlinked_transfers(
        &self,
        request: UnlinkedTransfersRequest,
    ) -> Result<UnlinkedTransfers> {
        let activity_repository = Arc::clone(&self.activity_repository);
        let account_service = Arc::clone(&self.account_service);
        crate::portfolio::coordinator::blocking(move || {
            Self::scan_unlinked_transfers(
                activity_repository.as_ref(),
                account_service.as_ref(),
                request,
            )
        })
        .await
    }

    async fn review_transfer_matches(&self) -> Result<TransferMatchReview> {
        let activity_repository = Arc::clone(&self.activity_repository);
        let account_service = Arc::clone(&self.account_service);
        crate::portfolio::coordinator::blocking(move || {
            Self::build_transfer_match_review(
                activity_repository.as_ref(),
                account_service.as_ref(),
            )
        })
        .await
    }

    async fn save_internal_transfer_pair(
        &self,
        request: InternalTransferPairRequest,
    ) -> Result<InternalTransferPairResponse> {
        let pair_values = self.validate_internal_pair_request(&request)?;

        let is_update = request.transfer_out_id.is_some() || request.transfer_in_id.is_some();
        if !is_update && request.edited_activity_id.is_some() {
            return Err(Self::invalid_activity_data(
                "Edited activity requires an existing transfer pair",
            ));
        }
        let mut old_account_ids: HashSet<String> = HashSet::new();
        let mut old_asset_ids: HashSet<String> = HashSet::new();
        let mut old_currencies: HashSet<String> = HashSet::new();
        let mut old_activities: Vec<Activity> = Vec::new();

        let persisted = if is_update {
            let (pair, updates) = self.build_internal_pair_update_inputs(&request, &pair_values)?;
            let mut prepared_updates = Vec::new();
            for update in updates {
                let existing = if update.id == pair.transfer_out.id {
                    &pair.transfer_out
                } else {
                    &pair.transfer_in
                };
                prepared_updates.push(self.prepare_update_activity(update, existing).await?);
            }

            for activity in [&pair.transfer_out, &pair.transfer_in] {
                Self::add_activity_to_event_sets(
                    activity,
                    &mut old_account_ids,
                    &mut old_asset_ids,
                    &mut old_currencies,
                );
                old_activities.push(activity.clone());
            }

            self.activity_repository
                .bulk_mutate_activities(Vec::new(), prepared_updates, Vec::new())
                .await?
        } else {
            let creates = Self::build_internal_pair_create_request(&request, &pair_values);
            let mut prepared_creates = Vec::new();
            for create in creates {
                prepared_creates.push(self.prepare_new_activity(create).await?);
            }
            // A caller-supplied group must not join a conversion's (rules R7.5).
            self.check_conversion_writes(&prepared_creates, &[], &[])?;
            self.activity_repository
                .bulk_mutate_activities(prepared_creates, Vec::new(), Vec::new())
                .await
                .map_err(Self::map_duplicate_idempotency_violation)?
        };

        let transfer_out = persisted
            .created
            .iter()
            .chain(persisted.updated.iter())
            .find(|activity| activity.effective_type() == ACTIVITY_TYPE_TRANSFER_OUT)
            .cloned()
            .ok_or_else(|| Self::invalid_activity_data("Transfer out leg was not returned"))?;
        let transfer_in = persisted
            .created
            .iter()
            .chain(persisted.updated.iter())
            .find(|activity| activity.effective_type() == ACTIVITY_TYPE_TRANSFER_IN)
            .cloned()
            .ok_or_else(|| Self::invalid_activity_data("Transfer in leg was not returned"))?;

        let mut account_ids_set = old_account_ids;
        let mut asset_ids_set = old_asset_ids;
        let mut currencies_set = old_currencies;
        for activity in [&transfer_out, &transfer_in] {
            Self::add_activity_to_event_sets(
                activity,
                &mut account_ids_set,
                &mut asset_ids_set,
                &mut currencies_set,
            );
        }
        self.emit_activities_changed(
            account_ids_set.into_iter().collect(),
            asset_ids_set.into_iter().collect(),
            currencies_set.into_iter().collect(),
            Self::earliest_activity_at_utc(
                old_activities
                    .iter()
                    .chain(std::iter::once(&transfer_out))
                    .chain(std::iter::once(&transfer_in)),
            ),
        );

        Ok(InternalTransferPairResponse {
            transfer_out,
            transfer_in,
        })
    }

    async fn review_convert_to_transfer_split_effects(
        &self,
        request: ConvertToTransferRequest,
    ) -> Result<Vec<ActivitySplitEffect>> {
        self.plan_conversion(&request)?
            .updates
            .into_iter()
            .map(|mut update| {
                let existing = self.activity_repository.get_activity(&update.id)?;
                self.hydrate_and_validate_update_against_existing(&mut update, &existing)?;
                let preview = self.preview_prepared_update(update, existing)?;
                self.activity_repository
                    .preview_split_effect(&preview.update)
            })
            .collect()
    }

    async fn convert_to_internal_transfer(
        &self,
        request: ConvertToTransferRequest,
    ) -> Result<InternalTransferPairResponse> {
        let ConversionPlan {
            source,
            counterpart,
            updates,
            creates,
        } = self.plan_conversion(&request)?;

        let mut prepared_updates = Vec::new();
        for mut update in updates {
            update.split_review = request.split_review.clone();
            let existing = self.activity_repository.get_activity(&update.id)?;
            self.hydrate_and_validate_update_against_existing(&mut update, &existing)?;
            prepared_updates.push(self.prepare_update_activity(update, &existing).await?);
        }
        let mut prepared_creates = Vec::new();
        for create in creates {
            prepared_creates.push(self.prepare_new_activity(create).await?);
        }
        let (transfer_in, transfer_out) = self
            .activity_repository
            .mutate_and_link_transfer(
                prepared_creates,
                prepared_updates,
                source.id.clone(),
                counterpart.map(|counterpart| counterpart.id),
            )
            .await
            .map_err(Self::map_duplicate_idempotency_violation)?;

        let mut account_ids: HashSet<String> = HashSet::new();
        let mut asset_ids: HashSet<String> = HashSet::new();
        let mut currencies: HashSet<String> = HashSet::new();
        for activity in [&transfer_in, &transfer_out] {
            Self::add_activity_to_event_sets(
                activity,
                &mut account_ids,
                &mut asset_ids,
                &mut currencies,
            );
        }
        self.emit_activities_changed(
            account_ids.into_iter().collect(),
            asset_ids.into_iter().collect(),
            currencies.into_iter().collect(),
            Some(transfer_in.activity_date.min(transfer_out.activity_date)),
        );

        Ok(InternalTransferPairResponse {
            transfer_out,
            transfer_in,
        })
    }

    async fn link_transfer_activities(
        &self,
        activity_a_id: String,
        activity_b_id: String,
    ) -> Result<(Activity, Activity)> {
        let (transfer_in, transfer_out) = self
            .activity_repository
            .link_transfer_activities(activity_a_id, activity_b_id)
            .await?;

        let mut account_ids: HashSet<String> = HashSet::new();
        let mut asset_ids: HashSet<String> = HashSet::new();
        let mut currencies: HashSet<String> = HashSet::new();
        for activity in [&transfer_in, &transfer_out] {
            account_ids.insert(activity.account_id.clone());
            if let Some(ref asset_id) = activity.asset_id {
                asset_ids.insert(asset_id.clone());
            }
            currencies.insert(activity.currency.clone());
        }
        let earliest_at = transfer_in.activity_date.min(transfer_out.activity_date);
        self.emit_activities_changed(
            account_ids.into_iter().collect(),
            asset_ids.into_iter().collect(),
            currencies.into_iter().collect(),
            Some(earliest_at),
        );

        Ok((transfer_in, transfer_out))
    }

    async fn link_transfer_pairs(
        &self,
        pairs: Vec<TransferPairLinkRequest>,
    ) -> Result<LinkTransferPairsResult> {
        if pairs.len() > MAX_TRANSFER_PAIR_LINKS {
            return Err(Self::invalid_activity_data(format!(
                "Link at most {MAX_TRANSFER_PAIR_LINKS} pairs at once, got {}",
                pairs.len()
            )));
        }
        let mut result = LinkTransferPairsResult::default();
        let mut linked_activities: Vec<Activity> = Vec::new();
        for (index, pair) in pairs.into_iter().enumerate() {
            match self.link_posted_transfer_pair(pair).await {
                Ok((transfer_in, transfer_out)) => {
                    result.linked.push(LinkedTransferPair {
                        transfer_in_id: transfer_in.id.clone(),
                        transfer_out_id: transfer_out.id.clone(),
                    });
                    linked_activities.extend([transfer_in, transfer_out]);
                }
                Err(error) => result.errors.push(TransferPairLinkError {
                    index,
                    message: error.to_string(),
                }),
            }
        }

        if !linked_activities.is_empty() {
            let mut account_ids: HashSet<String> = HashSet::new();
            let mut asset_ids: HashSet<String> = HashSet::new();
            let mut currencies: HashSet<String> = HashSet::new();
            for activity in &linked_activities {
                Self::add_activity_to_event_sets(
                    activity,
                    &mut account_ids,
                    &mut asset_ids,
                    &mut currencies,
                );
            }
            self.emit_activities_changed(
                account_ids.into_iter().collect(),
                asset_ids.into_iter().collect(),
                currencies.into_iter().collect(),
                Self::earliest_activity_at_utc(&linked_activities),
            );
        }
        Ok(result)
    }

    async fn unlink_transfer_activities(
        &self,
        activity_a_id: String,
        activity_b_id: String,
    ) -> Result<(Activity, Activity)> {
        let (transfer_in, transfer_out) = self
            .activity_repository
            .unlink_transfer_activities(activity_a_id, activity_b_id)
            .await?;

        let mut account_ids: HashSet<String> = HashSet::new();
        let mut asset_ids: HashSet<String> = HashSet::new();
        let mut currencies: HashSet<String> = HashSet::new();
        for activity in [&transfer_in, &transfer_out] {
            account_ids.insert(activity.account_id.clone());
            if let Some(ref asset_id) = activity.asset_id {
                asset_ids.insert(asset_id.clone());
            }
            currencies.insert(activity.currency.clone());
        }
        let earliest_at = transfer_in.activity_date.min(transfer_out.activity_date);
        self.emit_activities_changed(
            account_ids.into_iter().collect(),
            asset_ids.into_iter().collect(),
            currencies.into_iter().collect(),
            Some(earliest_at),
        );

        Ok((transfer_in, transfer_out))
    }

    async fn bulk_mutate_activities(
        &self,
        request: ActivityBulkMutationRequest,
    ) -> Result<ActivityBulkMutationResult> {
        let mut errors: Vec<ActivityBulkMutationError> = Vec::new();
        let mut prepared_creates: Vec<NewActivity> = Vec::new();
        let mut prepared_updates: Vec<ActivityUpdate> = Vec::new();
        let mut valid_delete_ids: Vec<String> = Vec::new();

        // Capture OLD account_ids and asset_ids BEFORE updates/deletes for proper event emission
        // This ensures that when an activity moves accounts or changes assets, both old and new locations get recalculated
        let mut old_account_ids: HashSet<String> = HashSet::new();
        let mut old_asset_ids: HashSet<String> = HashSet::new();
        let mut old_currencies: HashSet<String> = HashSet::new();
        let mut old_activity_dates: Vec<DateTime<Utc>> = Vec::new();
        let mut old_activities: Vec<Activity> = Vec::new();

        let explicit_update_ids: HashSet<String> = request
            .updates
            .iter()
            .map(|update| update.id.clone())
            .collect();
        let securities_legs: HashMap<String, SecuritiesTransferLeg> = request
            .updates
            .iter()
            .filter_map(|update| {
                SecuritiesTransferLeg::from_update(update).map(|leg| (update.id.clone(), leg))
            })
            .collect();
        let mut update_requests: Vec<ActivityUpdate> = Vec::new();
        for update_request in request.updates {
            match self.activity_repository.get_activity(&update_request.id) {
                Ok(existing) => {
                    if let Some(pair) =
                        self.load_internal_transfer_pair_for_activity(&update_request.id)?
                    {
                        let counterpart_id = if existing.id == pair.transfer_in.id {
                            pair.transfer_out.id.clone()
                        } else {
                            pair.transfer_in.id.clone()
                        };
                        // The pair editor converts a cash pair to a securities
                        // transfer by updating both legs together; that is a
                        // complete pair edit, not a single-leg one.
                        let converts_pair_to_securities = securities_legs
                            .get(&update_request.id)
                            .zip(securities_legs.get(&counterpart_id))
                            .is_some_and(|(leg, counterpart)| leg.pairs_with(counterpart));
                        if !converts_pair_to_securities {
                            if let Err(err) = Self::validate_internal_cash_pair_currency_update(
                                &update_request,
                                &existing,
                                &pair,
                            ) {
                                errors.push(ActivityBulkMutationError {
                                    id: Some(update_request.id.clone()),
                                    action: "update".to_string(),
                                    message: err.to_string(),
                                });
                                continue;
                            }
                        }

                        if !explicit_update_ids.contains(&counterpart_id) {
                            match self.build_counterpart_update(&update_request, &existing, &pair) {
                                Ok(Some(counterpart_update)) => {
                                    update_requests.push(counterpart_update);
                                }
                                Ok(None) => {}
                                Err(err) => {
                                    errors.push(ActivityBulkMutationError {
                                        id: Some(update_request.id.clone()),
                                        action: "update".to_string(),
                                        message: err.to_string(),
                                    });
                                }
                            }
                        }
                    } else if let Some(conversion) =
                        self.load_conversion_pair_for_activity(&update_request.id)?
                    {
                        let counterpart_explicit = conversion
                            .counterpart(&existing.id)
                            .is_some_and(|row| explicit_update_ids.contains(&row.id));
                        match Self::conversion_counterpart_update(
                            &update_request,
                            &existing,
                            &conversion,
                            self.configured_timezone(),
                        ) {
                            Ok(Some(counterpart_update)) if !counterpart_explicit => {
                                update_requests.push(counterpart_update);
                            }
                            Ok(_) => {}
                            Err(err) => {
                                errors.push(ActivityBulkMutationError {
                                    id: Some(update_request.id.clone()),
                                    action: "update".to_string(),
                                    message: err.to_string(),
                                });
                                continue;
                            }
                        }
                    }
                }
                Err(_) => {
                    // The normal update preparation path below will report the not-found error.
                }
            }
            update_requests.push(update_request);
        }

        let mut valid_delete_ids_seen: HashSet<String> = HashSet::new();
        let mut delete_requests: Vec<String> = Vec::new();
        for delete_id in request.delete_ids {
            if self.activity_repository.get_activity(&delete_id).is_ok() {
                if let Some(pair) = self.load_internal_transfer_pair_for_activity(&delete_id)? {
                    for pair_delete_id in [pair.transfer_out.id, pair.transfer_in.id] {
                        if valid_delete_ids_seen.insert(pair_delete_id.clone()) {
                            delete_requests.push(pair_delete_id);
                        }
                    }
                } else if let Some(pair) = self.load_conversion_pair_for_activity(&delete_id)? {
                    for pair_delete_id in [pair.leaving.id, pair.arriving.id] {
                        if valid_delete_ids_seen.insert(pair_delete_id.clone()) {
                            delete_requests.push(pair_delete_id);
                        }
                    }
                } else if valid_delete_ids_seen.insert(delete_id.clone()) {
                    delete_requests.push(delete_id);
                }
            } else if valid_delete_ids_seen.insert(delete_id.clone()) {
                delete_requests.push(delete_id);
            }
        }

        if !errors.is_empty() {
            return Ok(ActivityBulkMutationResult {
                errors,
                ..Default::default()
            });
        }

        // Use save preparation for the creates, one account at a time.
        //
        // Save preparation is account-scoped: it enforces the per-account-type
        // activity rules and resolves symbols and currencies against the
        // account currency. A bulk request may span accounts, so preparing
        // every create against a single account would judge rows by an account
        // they do not belong to (e.g. rejecting a bank DEPOSIT because an
        // unrelated credit-card row happened to be listed first).
        if !request.creates.is_empty() {
            // Store temp_ids for error reporting (prepare result uses indices)
            let temp_ids: Vec<Option<String>> =
                request.creates.iter().map(|a| a.id.clone()).collect();

            // Group creates by account, keeping each row's index in the
            // original request so errors and prepared rows can be reported
            // back in request order.
            let mut grouped: Vec<(String, Vec<(usize, NewActivity)>)> = Vec::new();
            let mut group_positions: HashMap<String, usize> = HashMap::new();
            for (idx, activity) in request.creates.into_iter().enumerate() {
                let account_id = activity.account_id.clone();
                let position = match group_positions.get(&account_id) {
                    Some(position) => *position,
                    None => {
                        group_positions.insert(account_id.clone(), grouped.len());
                        grouped.push((account_id, Vec::new()));
                        grouped.len() - 1
                    }
                };
                grouped[position].1.push((idx, activity));
            }

            let mut create_errors: Vec<(usize, ActivityBulkMutationError)> = Vec::new();
            let mut ordered_creates: Vec<Option<NewActivity>> = vec![None; temp_ids.len()];

            for (account_id, entries) in grouped {
                let account = self.account_service.get_account(&account_id)?;
                let indexes: Vec<usize> = entries.iter().map(|(idx, _)| *idx).collect();
                let account_creates: Vec<NewActivity> =
                    entries.into_iter().map(|(_, activity)| activity).collect();

                let prepare_result = self
                    .prepare_activities_for_save(account_creates, &account)
                    .await?;

                // Convert preparation errors to bulk mutation errors. Preparation
                // reports indices within the group it was handed, so map each one
                // back to its position in the original request.
                let failed_offsets: HashSet<usize> = prepare_result
                    .errors
                    .iter()
                    .map(|(offset, _)| *offset)
                    .collect();
                for (offset, error) in prepare_result.errors {
                    let idx = indexes.get(offset).copied().unwrap_or(offset);
                    create_errors.push((
                        idx,
                        ActivityBulkMutationError {
                            id: temp_ids.get(idx).cloned().flatten(),
                            action: "create".to_string(),
                            message: error,
                        },
                    ));
                }

                // Preparation yields one prepared row per input row that did not
                // error, in input order, so walking the surviving offsets puts
                // each row back at its original request position.
                let mut prepared = prepare_result.prepared.into_iter();
                for (offset, idx) in indexes.into_iter().enumerate() {
                    if failed_offsets.contains(&offset) {
                        continue;
                    }
                    match prepared.next() {
                        Some(prepared_activity) => {
                            ordered_creates[idx] = Some(prepared_activity.activity);
                        }
                        None => break,
                    }
                }
            }

            // Report errors and prepared activities in request order, so the
            // result does not depend on how the creates grouped by account.
            create_errors.sort_by_key(|(idx, _)| *idx);
            errors.extend(create_errors.into_iter().map(|(_, error)| error));

            prepared_creates = ordered_creates.into_iter().flatten().collect();
        }

        // For updates: capture OLD values before preparing the update
        for update_request in update_requests {
            let mut update_request = update_request;
            let target_id = update_request.id.clone();
            // Get the existing activity to capture old account_id and asset_id
            let existing = match self.activity_repository.get_activity(&target_id) {
                Ok(existing) => {
                    old_account_ids.insert(existing.account_id.clone());
                    if let Some(ref asset_id) = existing.asset_id {
                        old_asset_ids.insert(asset_id.clone());
                    }
                    old_currencies.insert(existing.currency.clone());
                    old_activity_dates.push(existing.activity_date);
                    old_activities.push(existing.clone());
                    if let Err(err) = self.hydrate_and_validate_update_against_existing(
                        &mut update_request,
                        &existing,
                    ) {
                        errors.push(ActivityBulkMutationError {
                            id: Some(target_id),
                            action: "update".to_string(),
                            message: err.to_string(),
                        });
                        continue;
                    }
                    existing
                }
                Err(err) => {
                    errors.push(ActivityBulkMutationError {
                        id: Some(target_id),
                        action: "update".to_string(),
                        message: err.to_string(),
                    });
                    continue;
                }
            };
            match self
                .prepare_update_activity(update_request, &existing)
                .await
            {
                Ok(prepared) => prepared_updates.push(prepared),
                Err(err) => {
                    errors.push(ActivityBulkMutationError {
                        id: Some(target_id),
                        action: "update".to_string(),
                        message: err.to_string(),
                    });
                }
            }
        }

        // For deletes: capture OLD values before deletion
        for delete_id in delete_requests {
            match self.activity_repository.get_activity(&delete_id) {
                Ok(existing) => {
                    // Capture old values for event emission
                    old_account_ids.insert(existing.account_id.clone());
                    if let Some(ref asset_id) = existing.asset_id {
                        old_asset_ids.insert(asset_id.clone());
                    }
                    old_currencies.insert(existing.currency.clone());
                    old_activity_dates.push(existing.activity_date);
                    old_activities.push(existing.clone());
                    valid_delete_ids.push(delete_id.clone());
                }
                Err(err) => {
                    errors.push(ActivityBulkMutationError {
                        id: Some(delete_id),
                        action: "delete".to_string(),
                        message: err.to_string(),
                    });
                }
            }
        }

        if errors.is_empty() {
            if let Err(err) = self.check_conversion_writes(
                &prepared_creates,
                &prepared_updates,
                &valid_delete_ids,
            ) {
                errors.push(ActivityBulkMutationError {
                    id: None,
                    action: "save".to_string(),
                    message: err.to_string(),
                });
            }
        }

        if !errors.is_empty() {
            let outcome = ActivityBulkMutationResult {
                errors,
                ..Default::default()
            };
            return Ok(outcome);
        }

        let mut persisted = self
            .activity_repository
            .bulk_mutate_activities(prepared_creates, prepared_updates, valid_delete_ids)
            .await
            .map_err(Self::map_duplicate_idempotency_violation)?;

        persisted.errors = errors;

        // Emit ONE aggregated domain event for all mutations
        // Start with OLD values captured before updates/deletes (to recalculate old locations)
        let mut account_ids_set: HashSet<String> = old_account_ids;
        let mut asset_ids_set: HashSet<String> = old_asset_ids;
        let mut currencies_set: HashSet<String> = old_currencies;

        // Add NEW values from created and updated activities
        for activity in &persisted.created {
            account_ids_set.insert(activity.account_id.clone());
            if let Some(ref asset_id) = activity.asset_id {
                asset_ids_set.insert(asset_id.clone());
            }
            currencies_set.insert(activity.currency.clone());
        }
        for activity in &persisted.updated {
            account_ids_set.insert(activity.account_id.clone());
            if let Some(ref asset_id) = activity.asset_id {
                asset_ids_set.insert(asset_id.clone());
            }
            currencies_set.insert(activity.currency.clone());
        }
        for activity in &persisted.deleted {
            account_ids_set.insert(activity.account_id.clone());
            if let Some(ref asset_id) = activity.asset_id {
                asset_ids_set.insert(asset_id.clone());
            }
            currencies_set.insert(activity.currency.clone());
        }

        // Only emit if there were actual changes
        if !account_ids_set.is_empty() {
            let account_ids: Vec<String> = account_ids_set.into_iter().collect();
            let asset_ids: Vec<String> = asset_ids_set.into_iter().collect();
            let currencies: Vec<String> = currencies_set.into_iter().collect();
            let earliest_activity_at_utc = old_activity_dates
                .into_iter()
                .chain(Self::earliest_activity_at_utc(
                    persisted
                        .created
                        .iter()
                        .chain(persisted.updated.iter())
                        .chain(persisted.deleted.iter()),
                ))
                .min();
            self.emit_activities_changed(
                account_ids,
                asset_ids,
                currencies,
                earliest_activity_at_utc,
            );
        }
        self.emit_asset_split_activities_changed(
            old_activities
                .iter()
                .chain(persisted.created.iter())
                .chain(persisted.updated.iter())
                .chain(persisted.deleted.iter()),
        );

        Ok(persisted)
    }

    async fn check_activities_import(
        &self,
        activities: Vec<ActivityImport>,
    ) -> Result<Vec<ActivityImport>> {
        let mut missing_account_results: Vec<(usize, ActivityImport)> = Vec::new();
        let mut grouped: HashMap<String, Vec<(usize, ActivityImport)>> = HashMap::new();

        for (idx, mut activity) in activities.into_iter().enumerate() {
            let Some(account_id) = activity
                .account_id
                .clone()
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
            else {
                Self::add_activity_error(
                    &mut activity,
                    "accountId",
                    "Account is required before running backend validation.",
                );
                missing_account_results.push((idx, activity));
                continue;
            };

            activity.account_id = Some(account_id.clone());
            grouped.entry(account_id).or_default().push((idx, activity));
        }

        let total_len =
            grouped.values().map(Vec::len).sum::<usize>() + missing_account_results.len();
        let mut ordered: Vec<Option<ActivityImport>> = vec![None; total_len];

        for (idx, activity) in missing_account_results {
            ordered[idx] = Some(activity);
        }

        for (account_id, entries) in grouped {
            let indexes: Vec<usize> = entries.iter().map(|(idx, _)| *idx).collect();
            let account_activities: Vec<ActivityImport> =
                entries.into_iter().map(|(_, activity)| activity).collect();

            match self
                .check_activities_import_for_account(account_id.clone(), account_activities.clone())
                .await
            {
                Ok(validated) => {
                    for (offset, activity) in validated.into_iter().enumerate() {
                        if let Some(idx) = indexes.get(offset).copied() {
                            ordered[idx] = Some(activity);
                        }
                    }
                }
                Err(e) => {
                    // Per-account validation failed (e.g., account not found,
                    // DB error). Mark all activities in this group with the
                    // error instead of failing the entire batch.
                    log::warn!(
                        "check_activities_import: account {} validation failed: {}",
                        account_id,
                        e
                    );
                    for (offset, mut activity) in account_activities.into_iter().enumerate() {
                        Self::add_activity_error(
                            &mut activity,
                            "general",
                            &format!("Validation failed: {}", e),
                        );
                        if let Some(idx) = indexes.get(offset).copied() {
                            ordered[idx] = Some(activity);
                        }
                    }
                }
            }
        }

        let mut checked: Vec<ActivityImport> = ordered.into_iter().flatten().collect();
        self.flag_refused_conversion_imports(&mut checked)?;
        Ok(checked)
    }

    async fn preview_import_assets(
        &self,
        candidates: Vec<ImportAssetCandidate>,
    ) -> Result<Vec<ImportAssetPreviewItem>> {
        if candidates.is_empty() {
            return Ok(Vec::new());
        }

        let inputs: Vec<ImportAssetResolutionInput> = candidates
            .iter()
            .map(|candidate| {
                let account_currency = self
                    .account_service
                    .get_account(&candidate.account_id)
                    .ok()
                    .map(|account| account.currency)
                    .or_else(|| self.account_service.get_base_currency())
                    .unwrap_or_else(|| "USD".to_string());
                ImportAssetResolutionInput {
                    key: candidate.key.clone(),
                    source_symbol: candidate.symbol.clone(),
                    account_currency,
                    activity_currency: candidate.currency.clone(),
                    exchange_mic: candidate.exchange_mic.clone(),
                    quote_ccy: candidate.quote_ccy.clone(),
                    instrument_type: Self::parse_instrument_type(
                        candidate.instrument_type.as_deref(),
                    ),
                    quote_mode: candidate.quote_mode.as_deref().and_then(|mode| {
                        match mode.trim().to_uppercase().as_str() {
                            "MARKET" => Some(QuoteMode::Market),
                            "MANUAL" => Some(QuoteMode::Manual),
                            _ => None,
                        }
                    }),
                    isin: candidate.isin.clone(),
                    asset_id: None,
                    provider_id: candidate.provider_id.clone(),
                    provider_symbol: candidate.provider_symbol.clone(),
                    name: candidate.name.clone(),
                }
            })
            .collect();
        let resolved_by_key: HashMap<String, crate::assets::AssetResolutionOutput> = self
            .asset_service
            .resolve_import_asset_inputs(inputs)
            .await?
            .into_iter()
            .map(|output| (output.key.clone(), output))
            .collect();

        let previews = candidates
            .into_iter()
            .map(|candidate| {
                let Some(resolved) = resolved_by_key.get(&candidate.key) else {
                    return ImportAssetPreviewItem {
                        key: candidate.key,
                        status: ImportAssetPreviewStatus::NeedsFixing,
                        resolution_source: "missing_preview_result".to_string(),
                        review_symbol: Some(candidate.symbol),
                        asset_id: None,
                        draft: None,
                        errors: Some(HashMap::from([(
                            "symbol".to_string(),
                            vec!["Asset preview did not return a result.".to_string()],
                        )])),
                        warnings: None,
                    };
                };

                if let Some(asset_id) = resolved.existing_asset_id.clone() {
                    let draft = self
                        .asset_service
                        .get_asset_by_id(&asset_id)
                        .ok()
                        .map(|asset| Self::asset_to_new_asset_draft(&asset));
                    return ImportAssetPreviewItem {
                        key: candidate.key,
                        status: ImportAssetPreviewStatus::ExistingAsset,
                        resolution_source: "existing_asset".to_string(),
                        review_symbol: resolved.review_symbol.clone(),
                        asset_id: Some(asset_id),
                        draft,
                        errors: None,
                        warnings: None,
                    };
                }

                let is_equity = resolved.instrument_type.as_ref() == Some(&InstrumentType::Equity);
                let is_manual = candidate
                    .quote_mode
                    .as_deref()
                    .map(|m| m.eq_ignore_ascii_case("MANUAL"))
                    .unwrap_or(false);
                if is_equity
                    && resolved.exchange_mic.is_none()
                    && !is_manual
                    && !resolved.resolves_without_exchange
                {
                    let mut errors = HashMap::new();
                    errors.insert(
                        "symbol".to_string(),
                        vec![format!(
                            "Could not determine the exchange for '{}'. Please search for the correct ticker.",
                            resolved.canonical_symbol.as_deref().unwrap_or(&candidate.symbol)
                        )],
                    );
                    return ImportAssetPreviewItem {
                        key: candidate.key,
                        status: ImportAssetPreviewStatus::NeedsFixing,
                        resolution_source: "missing_exchange".to_string(),
                        review_symbol: resolved.review_symbol.clone(),
                        asset_id: None,
                        draft: resolved.draft.clone(),
                        errors: Some(errors),
                        warnings: None,
                    };
                }

                ImportAssetPreviewItem {
                    key: candidate.key,
                    status: ImportAssetPreviewStatus::AutoResolvedNewAsset,
                    resolution_source: "provider_resolution".to_string(),
                    review_symbol: resolved.review_symbol.clone(),
                    asset_id: None,
                    draft: resolved.draft.clone(),
                    errors: None,
                    warnings: None,
                }
            })
            .collect();

        Ok(previews)
    }

    async fn import_activities(
        &self,
        activities: Vec<ActivityImport>,
    ) -> Result<ImportActivitiesResult> {
        let total = activities.len();

        // ── 1. Separate valid from missing-account ───────────────────────────
        let mut ordered: Vec<Option<ActivityImport>> = vec![None; total];
        let mut valid: Vec<(usize, ActivityImport)> = Vec::with_capacity(total);

        for (idx, mut activity) in activities.into_iter().enumerate() {
            let account_id = activity
                .account_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);

            match account_id {
                Some(id) => {
                    activity.account_id = Some(id);
                    valid.push((idx, activity));
                }
                None => {
                    Self::add_activity_error(
                        &mut activity,
                        "accountId",
                        "Account is required before importing activities.",
                    );
                    ordered[idx] = Some(activity);
                }
            }
        }

        if valid.is_empty() {
            return Ok(ImportActivitiesResult {
                persisted_rows: Vec::new(),
                activities: ordered.into_iter().flatten().collect(),
                import_run_id: String::new(),
                summary: ImportActivitiesSummary {
                    total: total as u32,
                    imported: 0,
                    skipped: total as u32,
                    duplicates: 0,
                    assets_created: 0,
                    success: false,
                    error_message: Some("Account is required for all activities.".to_string()),
                },
            });
        }

        // ── 2. Resolve account currencies (one query per unique account) ─────
        let base_ccy = self.account_service.get_base_currency().unwrap_or_default();
        let unique_account_ids: HashSet<String> = valid
            .iter()
            .filter_map(|(_, a)| a.account_id.clone())
            .collect();

        let mut account_currencies: HashMap<String, String> =
            HashMap::with_capacity(unique_account_ids.len());
        // The accounts themselves are kept: step 4.5 needs them for the writer
        // boundary, and re-fetching would be a second query per account.
        let mut accounts: HashMap<String, Account> =
            HashMap::with_capacity(unique_account_ids.len());

        for account_id in &unique_account_ids {
            let account = self.account_service.get_account(account_id)?;
            let currency = resolve_currency(&[&account.currency, &base_ccy]);
            account_currencies.insert(account_id.clone(), currency);
            accounts.insert(account_id.clone(), account);
        }

        // ── 3. Normalize + convert each activity ─────────────────────────────
        let mut import_activities_indexed: Vec<(usize, ActivityImport)> =
            Vec::with_capacity(valid.len());

        for (idx, mut activity) in valid {
            let account_id = activity.account_id.as_deref().unwrap_or("");
            let account_currency = account_currencies
                .get(account_id)
                .map(String::as_str)
                .unwrap_or(&base_ccy);
            Self::normalize_for_insert(&mut activity, account_currency);
            import_activities_indexed.push((idx, activity));
        }

        // ── 3.5: Lightweight pre-insert validation (no asset/FX resolution) ───
        // Catches rows that slipped through the review step without proper resolution.
        // Use the review-grid field key so invalid dates highlight the date cell.
        let mut has_validation_errors = false;
        for (_, activity) in import_activities_indexed.iter_mut() {
            let has_symbol = !activity.symbol.trim().is_empty();
            let has_asset_id = activity
                .asset_id
                .as_deref()
                .map(str::trim)
                .is_some_and(|asset_id| !asset_id.is_empty());
            let symbol_disposition = Self::classify_import_symbol_disposition(
                &activity.activity_type,
                activity.subtype.as_deref(),
                activity.symbol.trim(),
                activity.quantity,
                activity.unit_price,
            );
            match self.validate_and_normalize_activity_date(&activity.date) {
                Ok(date) => activity.date = date,
                Err(error) => {
                    activity.is_valid = false;
                    Self::add_activity_error(activity, "activityDate", &error.to_string());
                    has_validation_errors = true;
                    continue;
                }
            }
            if let Err((field, message)) =
                Self::validate_import_asset_backed_income_values(activity)
            {
                activity.is_valid = false;
                Self::add_activity_error(activity, &field, &message);
                has_validation_errors = true;
                continue;
            }
            if let Err(error) = validate_payee_length(activity.payee.as_deref()) {
                Self::add_activity_error(activity, "payee", &error.to_string());
                activity.is_valid = false;
                has_validation_errors = true;
                continue;
            }
            if let ImportSymbolDisposition::NeedsReview(message) = &symbol_disposition {
                Self::add_activity_error(activity, "symbol", message);
                activity.is_valid = false;
                has_validation_errors = true;
                continue;
            }
            if matches!(symbol_disposition, ImportSymbolDisposition::ResolveAsset)
                && !has_symbol
                && !has_asset_id
            {
                Self::add_activity_error(
                    activity,
                    "symbol",
                    "Symbol or asset_id is required to import this activity.",
                );
                activity.is_valid = false;
                has_validation_errors = true;
                continue;
            }
            // Symbol-required rows with no asset_id need quote_ccy + instrument_type
            // so the asset can be created or matched by the writer boundary in
            // step 4.5, before any row is persisted.
            if matches!(symbol_disposition, ImportSymbolDisposition::ResolveAsset)
                && !has_asset_id
                && has_symbol
            {
                if activity
                    .quote_ccy
                    .as_deref()
                    .map(str::trim)
                    .unwrap_or("")
                    .is_empty()
                {
                    Self::add_activity_error(
                        activity,
                        "quoteCcy",
                        "Price currency (quoteCcy) is required to import this activity.",
                    );
                    activity.is_valid = false;
                    has_validation_errors = true;
                }
                if activity
                    .instrument_type
                    .as_deref()
                    .map(str::trim)
                    .unwrap_or("")
                    .is_empty()
                {
                    Self::add_activity_error(
                        activity,
                        "instrumentType",
                        "Instrument type is required to import this activity.",
                    );
                    activity.is_valid = false;
                    has_validation_errors = true;
                }
            }
        }

        if has_validation_errors {
            let skipped = import_activities_indexed
                .iter()
                .filter(|(_, a)| !a.is_valid)
                .count() as u32;
            for (idx, activity) in import_activities_indexed {
                ordered[idx] = Some(activity);
            }
            return Ok(ImportActivitiesResult {
                persisted_rows: Vec::new(),
                activities: ordered.into_iter().flatten().collect(),
                import_run_id: String::new(),
                summary: ImportActivitiesSummary {
                    total: total as u32,
                    imported: 0,
                    skipped,
                    duplicates: 0,
                    assets_created: 0,
                    success: false,
                    error_message: Some("Validation errors found in activities.".to_string()),
                },
            });
        }

        // ── 4. Convert to NewActivity ────────────────────────────────────────
        // source_slice keeps the original ActivityImport values for idempotency
        // and later transfer-pair matching using the pre-normalized data.
        let source_slice: Vec<ActivityImport> = import_activities_indexed
            .iter()
            .map(|(_, a)| a.clone())
            .collect();

        let mut new_activities: Vec<NewActivity> = source_slice
            .iter()
            .cloned()
            .map(NewActivity::from)
            .collect();

        for (new_act, src) in new_activities.iter_mut().zip(source_slice.iter()) {
            new_act.subtype = NewActivity::canonicalize_subtype_for_activity(
                &new_act.activity_type,
                new_act.subtype.as_deref(),
            );
            Self::normalize_new_activity_economic_signs(new_act);
            new_act.idempotency_key = Self::build_import_idempotency_key(src, &new_act.account_id);
        }

        // ── 4.5 Writer boundary: run ImportApply preparation on every row ────
        // Ordering matters: the import idempotency keys above are computed from
        // the raw file values and preparation preserves explicit keys, so
        // duplicate detection in step 5 stays stable across re-imports.
        let (policy_failed_positions, assets_created_count) = self
            .apply_import_writer_policy(
                &mut new_activities,
                &mut import_activities_indexed,
                &accounts,
            )
            .await;

        // ── 5. Partition hard duplicates before insert ───────────────────────
        // Pass the asset step 4.5 resolved, so a symbol-only row is also
        // looked up under its asset ID.
        let timezone = self.configured_timezone();
        let mut rows: Vec<KeyedImportRow> = source_slice
            .iter()
            .zip(new_activities.iter())
            .enumerate()
            .filter(|(position, _)| !policy_failed_positions.contains(position))
            .filter_map(|(position, (activity, prepared))| {
                let key = prepared.idempotency_key.clone()?;
                let asset_id = prepared.get_symbol_id();
                Some(Self::keyed_import_row(
                    position, activity, asset_id, key, timezone,
                ))
            })
            .collect();
        let batch_dup_sources = Self::find_batch_copies(&mut rows, timezone);
        let held = self.check_existing_duplicates(Self::value_keys(&rows))?;
        let StoredMatches {
            by_key: existing_duplicates,
            by_position: inexact_duplicates,
            ..
        } = self.match_stored_activities(&mut rows, held, &batch_dup_sources, timezone)?;
        let keys: Vec<(usize, String)> = rows
            .into_iter()
            .map(|row| (row.position, row.key))
            .collect();
        for (position, key) in keys {
            new_activities[position].idempotency_key = Some(key);
        }

        let mut duplicate_count = 0u32;
        let mut insertable_positions: Vec<usize> = Vec::with_capacity(new_activities.len());
        // The keys the rows to insert keep, so no two keep the same one.
        let mut insertable_keys = HashSet::new();

        for (position, activity) in new_activities.iter_mut().enumerate() {
            if policy_failed_positions.contains(&position) {
                continue;
            }
            // Clone to avoid holding a borrow on `activity` across the mutable
            // `activity.idempotency_key = None` needed for force-import.
            let Some(key) = activity.idempotency_key.clone() else {
                insertable_positions.push(position);
                continue;
            };

            let is_force_import = import_activities_indexed
                .get(position)
                .is_some_and(|(_, imp)| imp.force_import);

            if let Some(existing_id) = existing_duplicates
                .get(&key)
                .or_else(|| inexact_duplicates.get(&position))
            {
                if is_force_import {
                    // User explicitly chose to import despite DB duplicate.
                    // Clear key so the unique constraint is not violated. A
                    // key that only matched another form of the row, such as
                    // its values without the record ID or the payee, is free
                    // and stays, so the row is found by it next time instead
                    // of taking that stored row from the row it belongs to.
                    if existing_duplicates.contains_key(&key) || !insertable_keys.insert(key) {
                        activity.idempotency_key = None;
                    }
                    insertable_positions.push(position);
                } else {
                    if let Some((_, import_activity)) = import_activities_indexed.get_mut(position)
                    {
                        Self::add_activity_warning(
                            import_activity,
                            "_duplicate",
                            "Duplicate activity already exists",
                        );
                        import_activity.duplicate_of_id = Some(existing_id.clone());
                    }
                    duplicate_count += 1;
                }
                continue;
            }

            if let Some(first_idx) = batch_dup_sources.get(&position).copied() {
                if is_force_import {
                    // User explicitly chose to import despite batch duplicate.
                    // The key stays when no stored row or earlier row keeps it.
                    if existing_duplicates.contains_key(&key) || !insertable_keys.insert(key) {
                        activity.idempotency_key = None;
                    }
                    insertable_positions.push(position);
                } else {
                    let duplicate_line_number = import_activities_indexed
                        .get(first_idx)
                        .and_then(|(_, activity)| activity.line_number)
                        .unwrap_or((first_idx + 1) as i32);
                    if let Some((_, import_activity)) = import_activities_indexed.get_mut(position)
                    {
                        Self::add_activity_warning(
                            import_activity,
                            "_duplicate",
                            &format!(
                                "Duplicate of line {} in this import batch",
                                duplicate_line_number
                            ),
                        );
                        import_activity.duplicate_of_line_number = Some(duplicate_line_number);
                    }
                    duplicate_count += 1;
                }
                continue;
            }

            // Not a duplicate — force_import is a no-op, key is preserved.
            insertable_keys.insert(key);
            insertable_positions.push(position);
        }

        let mut insertable_sources: Vec<(usize, ActivityImport)> =
            Vec::with_capacity(insertable_positions.len());
        let mut insertable_new_activities: Vec<NewActivity> =
            Vec::with_capacity(insertable_positions.len());
        // Where each insertable row sits in `import_activities_indexed`.
        let mut insertable_new_positions: Vec<usize> =
            Vec::with_capacity(insertable_positions.len());

        for position in insertable_positions {
            if let Some(indexed_activity) = import_activities_indexed.get(position).cloned() {
                insertable_sources.push(indexed_activity);
            }
            if let Some(new_activity) = new_activities.get(position).cloned() {
                insertable_new_activities.push(new_activity);
                insertable_new_positions.push(position);
            }
        }

        let insertable_source_slice: Vec<ActivityImport> = insertable_sources
            .iter()
            .map(|(_, activity)| activity.clone())
            .collect();
        // Link only rows that will be inserted so a duplicate-skipped leg cannot
        // leave its counterpart with an orphan source_group_id.
        self.link_imported_transfer_pairs(&insertable_source_slice, &mut insertable_new_activities);
        // A conversion's two rows are imported together (rules R7.5). A
        // refusal fails the import as validation errors do, on the rows of
        // the conversion it concerns.
        let refused = self.refused_conversion_imports(&insertable_new_activities)?;
        if !refused.is_empty() {
            for (offset, message) in &refused {
                if let Some((_, import_activity)) = insertable_new_positions
                    .get(*offset)
                    .and_then(|&position| import_activities_indexed.get_mut(position))
                {
                    Self::add_activity_error(import_activity, "general", message);
                }
            }
            let error_message = refused.first().map(|(_, message)| message.clone());
            let skipped = import_activities_indexed
                .iter()
                .filter(|(_, a)| !a.is_valid)
                .count() as u32;
            for (idx, activity) in import_activities_indexed {
                ordered[idx] = Some(activity);
            }
            return Ok(ImportActivitiesResult {
                persisted_rows: Vec::new(),
                activities: ordered.into_iter().flatten().collect(),
                import_run_id: String::new(),
                summary: ImportActivitiesSummary {
                    total: total as u32,
                    imported: 0,
                    skipped,
                    duplicates: duplicate_count,
                    assets_created: assets_created_count,
                    success: false,
                    error_message,
                },
            });
        }

        // ── 6. Ensure FX pairs (one batch call) ──────────────────────────────
        let mut fx_pairs: HashSet<(String, String)> = HashSet::new();
        for (new_act, (_, src)) in insertable_new_activities
            .iter()
            .zip(insertable_sources.iter())
        {
            let account_id = src.account_id.as_deref().unwrap_or("");
            let account_currency = account_currencies
                .get(account_id)
                .cloned()
                .unwrap_or_else(|| base_ccy.clone());
            let act_ccy = new_act.currency.clone();
            if !act_ccy.is_empty() && act_ccy != account_currency {
                fx_pairs.insert((act_ccy.clone(), account_currency.clone()));
            }
            if let Some(quote_ccy) = new_act.get_quote_ccy() {
                let quote_ccy = quote_ccy.to_string();
                if quote_ccy != account_currency && quote_ccy != act_ccy {
                    fx_pairs.insert((quote_ccy, account_currency.clone()));
                }
            }
        }
        if !fx_pairs.is_empty() {
            self.fx_service
                .ensure_fx_pairs(fx_pairs.into_iter().collect())
                .await?;
        }

        // ── 7. Create ImportRun ───────────────────────────────────────────────
        let first_account_id = import_activities_indexed
            .first()
            .and_then(|(_, a)| a.account_id.as_deref())
            .unwrap_or("")
            .to_string();

        let mut import_run = ImportRun::new(
            first_account_id,
            "csv".to_string(),
            ImportRunType::Import,
            ImportRunMode::Incremental,
            ReviewMode::Never,
        );
        // Recorded before any row is stored, so its rows are never taken for
        // imports keyed by their notes.
        import_run.summary = Some(ImportRunSummary {
            description_keys: true,
            ..ImportRunSummary::default()
        });
        let import_run_id = import_run.id.clone();

        let import_run_created = if let Some(ref repo) = self.import_run_repository {
            match repo.create(import_run.clone()).await {
                Ok(_) => true,
                Err(e) => {
                    warn!("Failed to create import run: {}", e);
                    false
                }
            }
        } else {
            false
        };

        if import_run_created {
            for activity in &mut insertable_new_activities {
                activity.import_run_id = Some(import_run_id.clone());
            }
        }

        // ── 8. Collect event metadata ─────────────────────────────────────────
        let account_ids: Vec<String> = insertable_sources
            .iter()
            .filter_map(|(_, a)| a.account_id.clone())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        let asset_ids: Vec<String> = insertable_new_activities
            .iter()
            .filter_map(|a| a.get_symbol_id().map(str::to_string))
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        let currencies: Vec<String> = insertable_new_activities
            .iter()
            .map(|a| a.currency.clone())
            .filter(|c| !c.is_empty())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        let earliest_at = Self::earliest_new_activity_at_utc(insertable_new_activities.iter());
        let split_asset_ids: Vec<String> = insertable_new_activities
            .iter()
            .filter(|activity| activity.activity_type == ACTIVITY_TYPE_SPLIT)
            .filter_map(|activity| activity.get_symbol_id().map(str::to_string))
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();

        // ── 9. Insert all non-duplicate activities in one transaction ────────
        let persisted_sources = insertable_sources
            .iter()
            .map(|(index, _)| *index)
            .collect::<Vec<_>>();
        let persisted = if insertable_new_activities.is_empty() {
            Vec::new()
        } else {
            match self
                .activity_repository
                .create_activities_returning(insertable_new_activities)
                .await
                .map_err(Self::map_duplicate_idempotency_violation)
            {
                Ok(rows) => rows,
                Err(e) => {
                    if let Some(ref repo) = self.import_run_repository {
                        let mut failed_run = import_run.clone();
                        failed_run.fail(e.to_string());
                        if let Err(ue) = repo.update(failed_run).await {
                            warn!("Failed to mark import run as failed: {}", ue);
                        }
                    }
                    return Err(e);
                }
            }
        };

        let inserted_count = persisted.len() as u32;
        let persisted_rows = persisted_sources
            .into_iter()
            .zip(persisted)
            .map(|(index, row)| crate::activities::ImportedActivityIdentity {
                index,
                activity_id: row.id,
            })
            .collect();

        // ── 10. Finalize ImportRun ────────────────────────────────────────────
        if let Some(ref repo) = self.import_run_repository {
            let mut completed_run = import_run;
            completed_run.complete();
            completed_run.summary = Some(ImportRunSummary {
                fetched: total as u32,
                inserted: inserted_count,
                updated: 0,
                skipped: duplicate_count + policy_failed_positions.len() as u32,
                warnings: duplicate_count,
                errors: policy_failed_positions.len() as u32,
                removed: 0,
                assets_created: assets_created_count,
                description_keys: true,
            });
            if let Err(e) = repo.update(completed_run).await {
                warn!("Failed to update import run with success status: {}", e);
            }
        }

        // ── 11. Emit events + build ordered result ────────────────────────────
        if inserted_count > 0 {
            self.emit_activities_changed(account_ids, asset_ids, currencies, earliest_at);
            self.emit_asset_split_change(split_asset_ids, earliest_at);
        }

        for (idx, activity) in import_activities_indexed {
            ordered[idx] = Some(activity);
        }

        Ok(ImportActivitiesResult {
            persisted_rows,
            activities: ordered.into_iter().flatten().collect(),
            import_run_id,
            summary: ImportActivitiesSummary {
                total: total as u32,
                imported: inserted_count,
                skipped: duplicate_count + policy_failed_positions.len() as u32,
                duplicates: duplicate_count,
                assets_created: assets_created_count,
                success: true,
                error_message: None,
            },
        })
    }

    /// Gets the first activity date for given account IDs
    fn get_first_activity_date(
        &self,
        account_ids: Option<&[String]>,
    ) -> Result<Option<chrono::DateTime<Utc>>> {
        self.activity_repository
            .get_first_activity_date(account_ids)
    }

    /// Gets the import mapping for a given account ID and context kind.
    /// Normalizes legacy values ("ACTIVITY" → "CSV_ACTIVITY", "HOLDINGS" → "CSV_HOLDINGS").
    fn get_import_mapping(
        &self,
        account_id: String,
        context_kind: String,
    ) -> Result<ImportMappingData> {
        let saved = self.get_saved_import_mapping(account_id.clone(), context_kind.clone())?;
        Ok(saved.unwrap_or_else(|| ImportMappingData {
            account_id,
            context_kind: normalize_context_kind_value(&context_kind).to_string(),
            ..Default::default()
        }))
    }

    fn get_saved_import_mapping(
        &self,
        account_id: String,
        context_kind: String,
    ) -> Result<Option<ImportMappingData>> {
        let context_kind = normalize_context_kind_value(&context_kind).to_string();
        let Some(mapping) = self
            .activity_repository
            .get_import_mapping(&account_id, &context_kind)?
        else {
            return Ok(None);
        };
        let mut result = mapping.to_mapping_data().map_err(|e| {
            ActivityError::InvalidData(format!("Failed to parse mapping data: {}", e))
        })?;
        result.account_id = account_id;
        result.context_kind = context_kind;
        Ok(Some(result))
    }

    fn list_import_templates(&self) -> Result<Vec<ImportTemplateData>> {
        self.activity_repository
            .list_import_templates()?
            .into_iter()
            .map(|template| {
                template.to_template_data().map_err(|e| {
                    crate::errors::Error::from(ActivityError::InvalidData(format!(
                        "Failed to parse import template data: {}",
                        e
                    )))
                })
            })
            .collect()
    }

    fn get_import_template(&self, template_id: String) -> Result<ImportTemplateData> {
        let template = self.activity_repository.get_import_template(&template_id)?;
        match template {
            Some(template) => template.to_template_data().map_err(|e| {
                ActivityError::InvalidData(format!("Failed to parse import template data: {}", e))
                    .into()
            }),
            None => Ok(ImportTemplateData {
                id: template_id,
                ..ImportTemplateData::default()
            }),
        }
    }

    async fn link_account_template(
        &self,
        account_id: String,
        template_id: String,
        context_kind: String,
    ) -> Result<()> {
        let context_kind = normalize_context_kind_value(&context_kind).to_string();
        self.activity_repository
            .link_account_template(&account_id, &template_id, &context_kind)
            .await
    }

    /// Saves or updates an import mapping
    async fn save_import_mapping(
        &self,
        mut mapping_data: ImportMappingData,
    ) -> Result<ImportMappingData> {
        mapping_data.context_kind =
            normalize_context_kind_value(&mapping_data.context_kind).to_string();
        let mapping = ImportMapping::from_mapping_data(&mapping_data)?;
        self.activity_repository
            .save_import_mapping(&mapping)
            .await?;
        Ok(mapping_data)
    }

    async fn save_import_template(
        &self,
        template_data: ImportTemplateData,
    ) -> Result<ImportTemplateData> {
        let template = ImportTemplate::from_template_data(&template_data)?;
        self.activity_repository
            .save_import_template(&template)
            .await?;
        Ok(template_data)
    }

    async fn delete_import_template(&self, template_id: String) -> Result<()> {
        self.activity_repository
            .delete_import_template(&template_id)
            .await
    }

    fn get_broker_sync_profile(
        &self,
        account_id: String,
        source_system: String,
    ) -> Result<BrokerSyncProfileData> {
        let template = self
            .activity_repository
            .get_broker_sync_profile(&account_id, &source_system)?;
        match template {
            Some(t) => t.to_broker_profile_data().map_err(|e| {
                ActivityError::InvalidData(format!("Failed to parse broker profile data: {}", e))
                    .into()
            }),
            None => Ok(BrokerSyncProfileData {
                source_system,
                ..BrokerSyncProfileData::default()
            }),
        }
    }

    async fn save_broker_sync_profile_rules(
        &self,
        request: SaveBrokerSyncProfileRulesRequest,
    ) -> Result<BrokerSyncProfileData> {
        use super::activities_model::BrokerProfileScope;

        // Determine template ID based on scope
        let template_id = if request.scope == BrokerProfileScope::Account {
            format!(
                "broker_{}_{}",
                request.source_system.to_lowercase(),
                request.account_id
            )
        } else {
            format!("broker_{}", request.source_system.to_lowercase())
        };

        // Load the base profile to merge patches into.
        // 1. If the exact target template already exists, use it (subsequent saves).
        // 2. Otherwise, seed from the precedence chain so inherited defaults are preserved.
        //    For BROKER scope: skip account-specific profiles to avoid leaking private overrides.
        let existing = match self.activity_repository.get_import_template(&template_id)? {
            Some(t) if t.kind == TemplateKind::BrokerActivity => {
                t.to_broker_profile_data().unwrap_or_default()
            }
            _ => {
                // First save — seed from effective baseline.
                // get_broker_sync_profile respects account→broker→system precedence.
                // For BROKER scope, use empty account_id so it skips account-specific lookup.
                let seed_account = if request.scope == BrokerProfileScope::Account {
                    &request.account_id
                } else {
                    ""
                };
                self.get_broker_sync_profile(
                    seed_account.to_string(),
                    request.source_system.clone(),
                )?
            }
        };

        // Merge patches into existing
        let mut activity_mappings = existing.activity_mappings;
        for (key, values) in request.activity_rule_patches {
            activity_mappings.insert(key, values);
        }
        let mut symbol_mappings = existing.symbol_mappings;
        for (key, value) in request.security_rule_patches {
            symbol_mappings.insert(key, value);
        }
        let mut symbol_mapping_meta = existing.symbol_mapping_meta;
        for (key, meta) in request.security_rule_meta_patches {
            symbol_mapping_meta.insert(key, meta);
        }

        let profile_data = BrokerSyncProfileData {
            id: template_id,
            name: format!("{} Profile", request.source_system),
            scope: ImportTemplateScope::User,
            source_system: request.source_system.clone(),
            activity_mappings,
            symbol_mappings,
            symbol_mapping_meta,
        };

        let template = ImportTemplate::from_broker_profile_data(&profile_data).map_err(|e| {
            crate::errors::Error::from(ActivityError::InvalidData(format!(
                "Failed to serialize broker profile: {}",
                e
            )))
        })?;

        self.activity_repository
            .save_broker_sync_profile(&template)
            .await?;

        // Link to account if scope is Account
        if request.scope == BrokerProfileScope::Account {
            self.activity_repository
                .link_broker_sync_profile(
                    &request.account_id,
                    &profile_data.id,
                    &request.source_system,
                )
                .await?;
        }

        Ok(profile_data)
    }

    /// Checks for existing activities with the given idempotency keys.
    ///
    /// Returns a map of {idempotency_key: existing_activity_id} for keys that already exist.
    fn check_existing_duplicates(
        &self,
        idempotency_keys: Vec<String>,
    ) -> Result<HashMap<String, String>> {
        self.activity_repository
            .check_existing_duplicates(&idempotency_keys)
    }

    fn parse_statement(
        &self,
        content: &[u8],
        config: &csv_parser::ParseConfig,
    ) -> Result<csv_parser::ParsedStatement> {
        csv_parser::parse_statement(content, config)
    }

    /// Upserts multiple activities (insert or update on conflict).
    /// Used by broker sync to efficiently sync activities.
    /// Emits a single aggregated ActivitiesChanged event for all upserted activities.
    async fn upsert_activities_bulk(
        &self,
        activities: Vec<ActivityUpsert>,
    ) -> Result<BulkUpsertResult> {
        if activities.is_empty() {
            return Ok(BulkUpsertResult::default());
        }

        let earliest_activity_at_utc = Self::earliest_upsert_activity_at_utc(&activities);
        let split_asset_ids: Vec<String> = activities
            .iter()
            .filter(|activity| activity.activity_type == ACTIVITY_TYPE_SPLIT)
            .filter_map(|activity| activity.asset_id.clone())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();

        // Collect unique account_ids, asset_ids, and currencies for the event before the upsert
        let account_ids: Vec<String> = activities
            .iter()
            .map(|a| a.account_id.clone())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();

        let asset_ids: Vec<String> = activities
            .iter()
            .filter_map(|a| a.asset_id.clone())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        let currencies: Vec<String> = activities
            .iter()
            .map(|a| a.currency.clone())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();

        // Perform the upsert via repository
        let result = self.activity_repository.bulk_upsert(activities).await?;

        // Emit single aggregated event if any activities were affected
        if result.upserted > 0 {
            self.emit_activities_changed(
                account_ids,
                asset_ids,
                currencies,
                earliest_activity_at_utc,
            );
            // Include pre-existing SPLIT rows that this upsert overwrote (possibly
            // reclassified or moved to another asset), not just incoming SPLIT rows.
            let split_asset_ids: Vec<String> = split_asset_ids
                .into_iter()
                .chain(result.updated_split_asset_ids.iter().cloned())
                .collect::<HashSet<_>>()
                .into_iter()
                .collect();
            self.emit_asset_split_change(split_asset_ids, earliest_activity_at_utc);
        }

        Ok(result)
    }

    async fn prepare_activities_for_save(
        &self,
        activities: Vec<NewActivity>,
        account: &Account,
    ) -> Result<PrepareActivitiesResult> {
        self.prepare_activities_internal(activities, account, PreparationMode::Save)
            .await
    }

    async fn prepare_activities_for_import(
        &self,
        activities: Vec<NewActivity>,
        account: &Account,
    ) -> Result<PrepareActivitiesResult> {
        self.prepare_activities_internal(activities, account, PreparationMode::ImportApply)
            .await
    }

    async fn prepare_activities_for_sync(
        &self,
        activities: Vec<NewActivity>,
        account: &Account,
    ) -> Result<PrepareActivitiesResult> {
        self.prepare_activities_internal(activities, account, PreparationMode::Sync)
            .await
    }
}

// Private helper methods for ActivityService
impl ActivityService {
    /// Marks import rows as rejected by the writer boundary: the reason lands
    /// on the row the user sees, and the position is recorded so the caller
    /// skips it at insert time.
    fn fail_import_positions(
        failed: &mut HashSet<usize>,
        import_activities_indexed: &mut [(usize, ActivityImport)],
        positions: &[usize],
        field: &str,
        message: &str,
    ) {
        for &position in positions {
            if let Some((_, import_activity)) = import_activities_indexed.get_mut(position) {
                Self::add_activity_error(import_activity, field, message);
            }
            failed.insert(position);
        }
    }

    /// Step 4.5 of [`Self::import_activities`]: put every row through the same
    /// ImportApply writer boundary that every other entry surface takes (see
    /// the ownership table in this module's docs). Assets are resolved or
    /// created, a missing final cash amount is derived, a gross total is
    /// canonicalized, a contradictory total is kept but flagged, and a row
    /// whose final cash cannot be established is demoted to a review draft
    /// instead of silently booking zero.
    ///
    /// Prepared rows are written back into `new_activities` in place. Returns
    /// the positions the policy rejected — which the caller must not insert —
    /// and the number of assets created.
    async fn apply_import_writer_policy(
        &self,
        new_activities: &mut [NewActivity],
        import_activities_indexed: &mut [(usize, ActivityImport)],
        accounts: &HashMap<String, Account>,
    ) -> (HashSet<usize>, u32) {
        let mut failed: HashSet<usize> = HashSet::new();
        let mut assets_created = 0u32;

        // Preparation is per-account, so group positions by account while
        // preserving input order within each group.
        let mut grouped: Vec<(String, Vec<usize>)> = Vec::new();
        let mut group_positions: HashMap<String, usize> = HashMap::new();
        for (position, activity) in new_activities.iter().enumerate() {
            let account_id = activity.account_id.clone();
            let group = match group_positions.get(&account_id) {
                Some(group) => *group,
                None => {
                    group_positions.insert(account_id.clone(), grouped.len());
                    grouped.push((account_id, Vec::new()));
                    grouped.len() - 1
                }
            };
            grouped[group].1.push(position);
        }

        for (account_id, positions) in grouped {
            let Some(account) = accounts.get(&account_id) else {
                Self::fail_import_positions(
                    &mut failed,
                    import_activities_indexed,
                    &positions,
                    "accountId",
                    "Account could not be resolved for this activity.",
                );
                continue;
            };

            let batch: Vec<NewActivity> = positions
                .iter()
                .map(|&position| new_activities[position].clone())
                .collect();
            let prepare_result = match self.prepare_activities_for_import(batch, account).await {
                Ok(result) => result,
                Err(error) => {
                    Self::fail_import_positions(
                        &mut failed,
                        import_activities_indexed,
                        &positions,
                        "general",
                        &format!("Preparation failed: {}", error),
                    );
                    continue;
                }
            };

            assets_created += prepare_result.assets_created;

            let failed_offsets: HashSet<usize> = prepare_result
                .errors
                .iter()
                .map(|(offset, _)| *offset)
                .collect();
            for (offset, message) in &prepare_result.errors {
                if let Some(&position) = positions.get(*offset) {
                    Self::fail_import_positions(
                        &mut failed,
                        import_activities_indexed,
                        &[position],
                        "general",
                        message,
                    );
                }
            }

            // Preparation yields one prepared row per non-errored input, in
            // input order; walk the surviving offsets to put each prepared
            // activity back at its original position.
            let mut prepared = prepare_result.prepared.into_iter();
            for (offset, &position) in positions.iter().enumerate() {
                if failed_offsets.contains(&offset) {
                    continue;
                }
                let Some(prepared_activity) = prepared.next() else {
                    break;
                };
                if prepared_activity.activity.status == Some(ActivityStatus::Draft) {
                    if let Some((_, import_activity)) = import_activities_indexed.get_mut(position)
                    {
                        import_activity.is_draft = true;
                        Self::add_activity_warning(
                            import_activity,
                            "amount",
                            "Final cash amount could not be established; imported as a draft for review.",
                        );
                    }
                }
                new_activities[position] = prepared_activity.activity;
            }
        }

        (failed, assets_created)
    }
    async fn prepare_activities_internal(
        &self,
        activities: Vec<NewActivity>,
        account: &Account,
        mode: PreparationMode,
    ) -> Result<PrepareActivitiesResult> {
        use crate::assets::AssetSpec;

        if activities.is_empty() {
            return Ok(PrepareActivitiesResult::default());
        }

        let is_crypto_account = account
            .account_type
            .eq_ignore_ascii_case(account_types::CRYPTOCURRENCY);
        let mut activities: Vec<NewActivity> = activities
            .into_iter()
            .map(|activity| {
                let mut activity = Self::normalize_activity_for_preparation(activity);
                let date = if mode.is_sync() {
                    // Normalize bare dates and non-UTC offsets before
                    // `activity.validate()`, while deferring crypto-dependent
                    // UTC-midnight date-only rewriting until after
                    // `ensure_assets` resolves ID-only rows.
                    self.validate_synced_activity_date(&activity.activity_date, false)
                } else {
                    self.validate_and_normalize_activity_date(&activity.activity_date)
                };
                if let Ok(date) = date {
                    activity.activity_date = date;
                }
                activity
            })
            .collect();

        let mut result = PrepareActivitiesResult::default();
        let base_ccy = self.account_service.get_base_currency().unwrap_or_default();
        let account_currency = resolve_currency(&[&account.currency, &base_ccy]);

        // Only rows with a symbol look up stored assets. A failed read must not
        // look like an empty portfolio to sync: it would search for, and could
        // create, assets the user already holds.
        let needs_stored_assets = activities
            .iter()
            .any(|activity| activity.get_symbol_code().is_some_and(|s| !s.is_empty()));
        let stored_assets = StoredAssetIndex::new(if !needs_stored_assets {
            Vec::new()
        } else if mode.allows_live_resolution() {
            self.asset_service.get_assets()?
        } else {
            self.asset_service.get_assets().unwrap_or_default()
        });

        // 1. Batch resolve symbols → MICs when live resolution is enabled.
        // Options are never searched: OCC symbols carry no venue.
        let symbol_mic_cache: HashMap<String, Option<String>> = if mode.allows_live_resolution() {
            let kept_without_exchange = Self::tickers_kept_without_exchange(&stored_assets.assets);
            let symbols_to_resolve: HashSet<SymbolResolutionKey> = activities
                .iter()
                .filter_map(|a| {
                    let symbol = a.get_symbol_code()?;
                    let has_mic = a.get_exchange_mic().is_some();
                    let instrument_type_input =
                        Self::parse_instrument_type(a.get_instrument_type());
                    let takes_no_exchange = matches!(
                        instrument_type_input,
                        Some(InstrumentType::Crypto | InstrumentType::Fx | InstrumentType::Option)
                    ) || crate::utils::occ_symbol::looks_like_occ_symbol(
                        &symbol.trim().to_uppercase(),
                    );
                    let is_cash = symbol.starts_with("CASH:");
                    if !has_mic
                        && !is_cash
                        && !takes_no_exchange
                        && !kept_without_exchange.contains(&symbol.trim().to_uppercase())
                    {
                        Some((symbol.to_string(), account_currency.clone(), None))
                    } else {
                        None
                    }
                })
                .collect();

            self.resolve_symbols_batch(symbols_to_resolve)
                .await
                .into_iter()
                .map(|((symbol, _, _), output)| (symbol, output.exchange_mic))
                .collect()
        } else {
            HashMap::new()
        };

        // 2. Build AssetSpecs for each activity
        let mut asset_specs: Vec<AssetSpec> = Vec::new();
        let mut activity_asset_map: Vec<Option<String>> = Vec::with_capacity(activities.len());
        let mut quote_ccy_cache: QuoteCcyCache = HashMap::new();
        let mut sync_review_indices: HashSet<usize> = HashSet::new();

        for (idx, activity) in activities.iter().enumerate() {
            if let Err(e) = Self::validate_activity_allowed_for_account(
                &activity.activity_type,
                activity.get_symbol_id().or(activity.get_symbol_code()),
                account,
            ) {
                if mode.is_sync() {
                    warn!(
                        "Broker sync activity at index {} is not allowed for this account and will be imported for review: {}",
                        idx, e
                    );
                    sync_review_indices.insert(idx);
                } else {
                    result.errors.push((idx, e.to_string()));
                    activity_asset_map.push(None);
                    continue;
                }
            }

            if let Err(e) = activity.validate() {
                if mode.is_sync() {
                    warn!(
                        "Broker sync activity at index {} failed validation and will be imported for review: {}",
                        idx, e
                    );
                    sync_review_indices.insert(idx);
                } else {
                    result.errors.push((idx, e.to_string()));
                    activity_asset_map.push(None);
                    continue;
                }
            }

            match self
                .build_asset_spec(
                    activity,
                    account,
                    &stored_assets,
                    &symbol_mic_cache,
                    mode,
                    &mut quote_ccy_cache,
                )
                .await
            {
                Ok(Some(spec)) if spec.kind.is_alternative() => {
                    // Refused before ensure_assets could create it in the account.
                    if mode.is_sync() {
                        warn!(
                            "Broker sync activity at index {} names an alternative asset and will be imported for review",
                            idx
                        );
                        sync_review_indices.insert(idx);
                    } else {
                        result.errors.push((
                            idx,
                            crate::assets::ALTERNATIVE_ASSET_NOT_IN_ACCOUNT.to_string(),
                        ));
                    }
                    activity_asset_map.push(None);
                }
                Ok(Some(spec)) => {
                    // Use spec.id if available, or instrument_key for mapping
                    let map_key = spec.id.clone().or_else(|| spec.instrument_key());
                    activity_asset_map.push(map_key);
                    asset_specs.push(spec);
                }
                Ok(None) => {
                    // Cash activities have no asset
                    activity_asset_map.push(None);
                }
                Err(e) => {
                    if mode.is_sync() {
                        warn!(
                            "Broker sync activity at index {} could not resolve an asset and will be imported for review: {}",
                            idx, e
                        );
                        sync_review_indices.insert(idx);
                    } else {
                        result.errors.push((idx, e.to_string()));
                    }
                    activity_asset_map.push(None);
                }
            }
        }

        // 3. Deduplicate specs and call ensure_assets()
        let unique_specs: Vec<AssetSpec> = asset_specs
            .into_iter()
            .fold(HashMap::new(), |mut map, spec| {
                let key = spec
                    .id
                    .clone()
                    .unwrap_or_else(|| spec.instrument_key().unwrap_or_default());
                map.entry(key)
                    .and_modify(|existing: &mut AssetSpec| {
                        existing.broker_instrument_subtype = existing
                            .broker_instrument_subtype
                            .or(spec.broker_instrument_subtype);
                    })
                    .or_insert(spec);
                map
            })
            .into_values()
            .collect();

        let ensure_result = self
            .asset_service
            .ensure_assets(unique_specs, self.activity_repository.as_ref())
            .await?;

        result.assets_created = ensure_result.created_ids.len() as u32;
        result.created_asset_ids = ensure_result.created_ids.clone();

        // Resolve activity_asset_map entries: replace instrument_key refs with actual asset IDs
        for entry in &mut activity_asset_map {
            if let Some(ref map_key) = entry {
                if let Some(asset_id) = ensure_result.input_to_asset_id.get(map_key) {
                    *entry = Some(asset_id.clone());
                } else {
                    warn!(
                        "Could not resolve asset for key '{}'; activity will have no linked asset",
                        map_key
                    );
                    *entry = None;
                }
            }
        }

        // Now that assets are resolved (including ID-only rows), normalize
        // date-only UTC-midnight broker timestamps while keeping exact instants
        // for 24/7 crypto accounts and resolved crypto instruments.
        if mode.is_sync() {
            for (idx, activity) in activities.iter_mut().enumerate() {
                let is_crypto = is_crypto_account
                    || Self::parse_instrument_type(activity.get_instrument_type())
                        == Some(InstrumentType::Crypto)
                    || activity_asset_map
                        .get(idx)
                        .and_then(|id| id.as_ref())
                        .and_then(|asset_id| ensure_result.assets.get(asset_id))
                        .is_some_and(|asset| asset.instrument_type == Some(InstrumentType::Crypto));
                if let Ok(date) =
                    self.validate_synced_activity_date(&activity.activity_date, !is_crypto)
                {
                    activity.activity_date = date;
                }
            }
        }

        // An existing alternative asset matched by ID or symbol: alternative
        // assets count toward net worth on their own, never in an account.
        for (idx, entry) in activity_asset_map.iter_mut().enumerate() {
            let alternative = entry
                .as_ref()
                .and_then(|asset_id| ensure_result.assets.get(asset_id))
                .is_some_and(|asset| asset.kind.is_alternative());
            if !alternative {
                continue;
            }
            *entry = None;
            if mode.is_sync() {
                warn!(
                    "Broker sync activity at index {} matched an alternative asset and will be imported for review",
                    idx
                );
                sync_review_indices.insert(idx);
            } else {
                result.errors.push((
                    idx,
                    crate::assets::ALTERNATIVE_ASSET_NOT_IN_ACCOUNT.to_string(),
                ));
            }
        }

        // 4. Collect FX pairs and call ensure_fx_pairs()
        // Include both activity currency and asset currency pairs
        let mut fx_pairs: Vec<(String, String)> = Vec::new();

        for (idx, a) in activities.iter().enumerate() {
            let activity_currency = if !a.currency.is_empty() {
                a.currency.clone()
            } else if let Some(asset_id) = activity_asset_map.get(idx).and_then(|id| id.as_ref()) {
                ensure_result
                    .assets
                    .get(asset_id)
                    .map(|asset| asset.quote_ccy.clone())
                    .unwrap_or_else(|| account_currency.clone())
            } else {
                account_currency.clone()
            };

            // Activity currency vs account currency
            if activity_currency != account_currency {
                fx_pairs.push((activity_currency.clone(), account_currency.clone()));
            }

            // Asset currency vs account currency (when asset currency differs from both)
            if let Some(asset_id) = activity_asset_map.get(idx).and_then(|id| id.as_ref()) {
                if let Some(asset) = ensure_result.assets.get(asset_id) {
                    if asset.quote_ccy != account_currency && asset.quote_ccy != activity_currency {
                        fx_pairs.push((asset.quote_ccy.clone(), account_currency.clone()));
                    }
                }
            }
        }

        self.fx_service.ensure_fx_pairs(fx_pairs).await?;

        // 5. Build PreparedActivity for each valid activity
        for (idx, mut activity) in activities.into_iter().enumerate() {
            // Skip if we already recorded an error for this index
            if result.errors.iter().any(|(i, _)| *i == idx) {
                continue;
            }

            let resolved_asset_id = activity_asset_map.get(idx).cloned().flatten();

            // Determine FX pair needed
            let activity_currency = if !activity.currency.is_empty() {
                activity.currency.clone()
            } else if let Some(asset_id) = resolved_asset_id.as_ref() {
                ensure_result
                    .assets
                    .get(asset_id)
                    .map(|asset| asset.quote_ccy.clone())
                    .unwrap_or_else(|| account_currency.clone())
            } else {
                account_currency.clone()
            };
            let fx_pair = if activity_currency != account_currency {
                Some((activity_currency.clone(), account_currency.clone()))
            } else {
                None
            };

            // Validate the activity
            if let Err(e) = activity.validate() {
                if mode.is_sync() {
                    warn!(
                        "Broker sync activity at index {} failed final validation and will be imported for review: {}",
                        idx, e
                    );
                    sync_review_indices.insert(idx);
                } else {
                    result.errors.push((idx, e.to_string()));
                    continue;
                }
            }

            // Fee and tax lines must add up to the totals as stored: unsigned
            // and in the major unit (GBp lines become GBP like the totals).
            let stored_fee = activity
                .fee
                .map(|fee| normalize_amount(fee.abs(), &activity_currency).0);
            let stored_tax = activity
                .tax
                .map(|tax| normalize_amount(tax.abs(), &activity_currency).0);
            let activity_metadata = activity.metadata.take();
            match normalize_charges(
                activity_metadata.clone(),
                &activity_currency,
                stored_fee,
                stored_tax,
            ) {
                Ok(metadata) => activity.metadata = metadata,
                Err(_) if mode.is_sync() => {
                    warn!(
                        "Broker sync activity at index {} has invalid fee and tax lines; dropping them",
                        idx
                    );
                    activity.metadata = activity_metadata
                        .as_deref()
                        .and_then(without_charges)
                        .or(activity_metadata);
                }
                Err(e) => {
                    result.errors.push((idx, e.to_string()));
                    continue;
                }
            }

            if mode.is_sync()
                && Self::sync_asset_income_needs_review(&activity, resolved_asset_id.as_deref())
            {
                Self::prepare_incomplete_sync_asset_income_for_review(&mut activity);
                sync_review_indices.insert(idx);
            }

            // Update activity's asset with resolved asset_id
            if let Some(ref asset_id) = resolved_asset_id {
                match activity.asset.as_mut() {
                    Some(asset) => asset.id = Some(asset_id.clone()),
                    None => {
                        activity.asset = Some(AssetResolutionInput {
                            id: Some(asset_id.clone()),
                            ..Default::default()
                        });
                    }
                }
            }

            // 6. Create a quote from the activity price as a fallback, but only
            // for MANUAL-mode assets. For MARKET-mode assets the unit price is
            // a cost input, not a market price; writing it as BROKER would
            // misattribute user input as broker-sourced (BROKER is reserved
            // for connect-synced activities) and can shadow provider quotes.
            if PRICE_BEARING_ACTIVITY_TYPES.contains(&activity.activity_type.as_str()) {
                if let Some(ref asset_id) = resolved_asset_id {
                    if let Some(unit_price) = activity.unit_price {
                        let is_manual_mode = ensure_result
                            .assets
                            .get(asset_id)
                            .is_some_and(|a| a.quote_mode == QuoteMode::Manual);
                        if is_manual_mode {
                            let currency = if !activity.currency.is_empty() {
                                &activity.currency
                            } else {
                                &account_currency
                            };
                            self.create_quote_from_activity(
                                asset_id,
                                unit_price,
                                currency,
                                &activity.activity_date,
                                DATA_SOURCE_MANUAL.to_string(),
                            )
                            .await?;
                        }
                    }
                }
            }

            // Ensure currency is set for cash activities or missing currency
            if activity.currency.is_empty() {
                if let Some(asset_id) = resolved_asset_id.as_ref() {
                    if let Some(asset) = ensure_result.assets.get(asset_id) {
                        activity.currency = asset.quote_ccy.clone();
                    } else {
                        activity.currency = account_currency.clone();
                    }
                } else {
                    activity.currency = account_currency.clone();
                }
            }

            // Normalize amounts to absolute values (direction is determined by activity type)
            activity.quantity = activity.quantity.map(|v| v.abs());
            activity.unit_price = activity.unit_price.map(|v| v.abs());
            activity.amount = activity.amount.map(|v| v.abs());
            activity.fee = activity.fee.map(|v| v.abs());
            activity.tax = activity.tax.map(|v| v.abs());

            if let Err(e) = Self::validate_split_ratio(&activity.activity_type, activity.amount) {
                if mode.is_sync() {
                    warn!(
                        "Broker sync activity at index {} has invalid split data and will be imported for review: {}",
                        idx, e
                    );
                    sync_review_indices.insert(idx);
                } else {
                    return Err(e);
                }
            }

            if mode.is_sync() && sync_review_indices.contains(&idx) {
                activity.needs_review = Some(true);
                activity.status = Some(ActivityStatus::Draft);
            }

            // Normalize minor currency units (e.g., GBp -> GBP) and convert amounts
            if get_normalization_rule(&activity.currency).is_some() {
                let input_currency = activity.currency.clone();
                if let Some(unit_price) = activity.unit_price {
                    let (normalized_price, _) = normalize_amount(unit_price, &input_currency);
                    activity.unit_price = Some(normalized_price);
                }
                if let Some(amount) = activity.amount {
                    let (normalized_amount, _) = normalize_amount(amount, &input_currency);
                    activity.amount = Some(normalized_amount);
                }
                if let Some(fee) = activity.fee {
                    let (normalized_fee, normalized_currency) =
                        normalize_amount(fee, &input_currency);
                    activity.fee = Some(normalized_fee);
                    activity.currency = normalized_currency.to_string();
                }
                if let Some(tax) = activity.tax {
                    let (normalized_tax, normalized_currency) =
                        normalize_amount(tax, &input_currency);
                    activity.tax = Some(normalized_tax);
                    activity.currency = normalized_currency.to_string();
                }
                if activity.fee.is_none() && activity.tax.is_none() {
                    let (_, normalized_currency) = normalize_amount(Decimal::ZERO, &input_currency);
                    activity.currency = normalized_currency.to_string();
                }
            }

            let prepared_asset = resolved_asset_id
                .as_ref()
                .and_then(|asset_id| ensure_result.assets.get(asset_id));
            // The asset owns the contract multiplier; `ensure_assets` above
            // has already applied any creation-time seed from this row.
            let unit_multiplier = prepared_asset
                .map(|asset| asset.contract_multiplier())
                .unwrap_or(Decimal::ONE);
            let cash_scale = Self::derived_cash_scale(
                &activity.currency,
                prepared_asset
                    .is_some_and(|asset| asset.instrument_type == Some(InstrumentType::Crypto)),
            );
            // A broker that reports no price sends zero (#1546), so a synced
            // zero-price BUY without a total is a missing price, not a free
            // allotment: leave it without a total so it waits for review.
            let synced_price_missing = mode.is_sync()
                && activity.amount.is_none()
                && Self::is_free_buy(
                    &activity.activity_type,
                    activity.quantity,
                    activity.unit_price,
                    activity.fee,
                    activity.tax,
                );
            Self::ensure_new_activity_final_amount(
                &mut activity,
                resolved_asset_id.as_deref(),
                unit_multiplier,
                cash_scale,
                matches!(mode, PreparationMode::Save),
            );
            if synced_price_missing {
                activity.amount = None;
            }
            if let Err(error) =
                Self::validate_new_activity_final_amount(&activity, resolved_asset_id.as_deref())
            {
                if mode.preserves_incomplete_final_cash() {
                    warn!(
                        "Imported activity at index {} has no canonical final cash and will be kept as Draft for review: {}",
                        idx, error
                    );
                    activity.needs_review = Some(true);
                    activity.status = Some(ActivityStatus::Draft);
                } else {
                    result.errors.push((idx, error.to_string()));
                    continue;
                }
            }

            let explicit_idempotency_key = activity
                .idempotency_key
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string);

            if let Some(key) = explicit_idempotency_key {
                activity.idempotency_key = Some(key);
            } else if let Ok(date) = DateTime::parse_from_rfc3339(&activity.activity_date)
                .map(|dt| dt.with_timezone(&Utc))
                .or_else(|_| {
                    NaiveDate::parse_from_str(&activity.activity_date, "%Y-%m-%d")
                        .map(|d| Utc.from_utc_datetime(&d.and_hms_opt(0, 0, 0).unwrap_or_default()))
                })
            {
                let key = compute_idempotency_key(
                    &activity.account_id,
                    &idempotency_activity_type(
                        &activity.activity_type,
                        activity.subtype.as_deref(),
                        activity.source_group_id.as_deref(),
                    ),
                    &date,
                    activity.get_symbol_id(),
                    activity.quantity,
                    activity.unit_price,
                    activity.amount,
                    activity.fee,
                    &activity.currency,
                    activity.source_record_id.as_deref(),
                    idempotency_text(
                        activity.payee.as_deref(),
                        activity.description.as_deref(),
                        activity.notes.as_deref(),
                    ),
                );
                activity.idempotency_key = Some(key);
            }

            result.prepared.push(PreparedActivity {
                activity,
                resolved_asset_id,
                fx_pair,
            });
        }

        Ok(result)
    }

    /// Links matching TRANSFER_IN and TRANSFER_OUT activities by setting a shared source_group_id.
    /// Standard transfers match on same date, currency, symbol, and amount.
    /// Same-account cash FX conversions match on same date/account with different currencies.
    fn link_imported_transfer_pairs(
        &self,
        validated_activities: &[ActivityImport],
        new_activities: &mut [NewActivity],
    ) {
        #[derive(Debug, Clone, PartialEq, Eq, Hash)]
        struct TransferMatchKey {
            date: NaiveDate,
            currency: String,
            symbol: String,
            amount: Decimal,
        }

        #[derive(Debug, Clone)]
        struct ImportedFxMetadata {
            source_currency: String,
            destination_currency: String,
            source_amount: Decimal,
            destination_amount: Decimal,
            implied_rate: Decimal,
        }

        fn parse_activity_date(date_str: &str) -> Option<NaiveDate> {
            if let Ok(dt) = DateTime::parse_from_rfc3339(date_str) {
                return Some(dt.date_naive());
            }
            NaiveDate::parse_from_str(date_str, "%Y-%m-%d").ok()
        }

        fn transfer_amount(activity: &ActivityImport) -> Option<Decimal> {
            if is_cash_transfer_import(activity) {
                return activity.amount;
            }
            activity.amount.or_else(|| {
                let quantity = activity.quantity?;
                let unit_price = activity.unit_price?;
                Some(quantity * unit_price)
            })
        }

        fn transfer_match_key(activity: &ActivityImport) -> Option<TransferMatchKey> {
            let date = parse_activity_date(&activity.date)?;
            let amount = transfer_amount(activity)?;
            if amount.is_zero() {
                return None;
            }
            Some(TransferMatchKey {
                date,
                currency: activity.currency.clone(),
                symbol: activity.symbol.clone(),
                amount,
            })
        }

        fn is_cash_transfer_import(activity: &ActivityImport) -> bool {
            let symbol = activity.symbol.trim();
            let asset_id = activity.asset_id.as_deref().unwrap_or("").trim();
            (symbol.is_empty() || is_cash_symbol(symbol))
                && (asset_id.is_empty() || is_cash_symbol(asset_id))
        }

        fn normalize_import_label(value: &str) -> String {
            value
                .trim()
                .chars()
                .filter(|c| !matches!(c, ' ' | '_' | '-'))
                .flat_map(char::to_uppercase)
                .collect()
        }

        fn is_fx_import_label(value: &str) -> bool {
            matches!(
                normalize_import_label(value).as_str(),
                "FXEXCHANGE"
                    | "FXCONVERSION"
                    | "CURRENCYEXCHANGE"
                    | "CURRENCYCONVERSION"
                    | "FOREIGNEXCHANGE"
                    | "FOREIGNEXCHANGECONVERSION"
            )
        }

        fn has_fx_import_provenance(activity: &ActivityImport) -> bool {
            activity.subtype.as_deref().is_some_and(is_fx_import_label)
                || activity
                    .description
                    .as_deref()
                    .is_some_and(is_fx_import_label)
                || activity.comment.as_deref().is_some_and(is_fx_import_label)
                || activity.payee.as_deref().is_some_and(is_fx_import_label)
        }

        fn is_explicit_internal_fx_import(activity: &ActivityImport) -> bool {
            activity.is_external == Some(false) && has_fx_import_provenance(activity)
        }

        fn same_account_cash_fx_metadata(
            transfer_in: &ActivityImport,
            transfer_out: &ActivityImport,
        ) -> Option<ImportedFxMetadata> {
            if !is_explicit_internal_fx_import(transfer_in)
                || !is_explicit_internal_fx_import(transfer_out)
            {
                return None;
            }
            let in_account = transfer_in.account_id.as_deref()?;
            let out_account = transfer_out.account_id.as_deref()?;
            if in_account != out_account {
                return None;
            }
            if parse_activity_date(&transfer_in.date)? != parse_activity_date(&transfer_out.date)? {
                return None;
            }
            if !is_cash_transfer_import(transfer_in) || !is_cash_transfer_import(transfer_out) {
                return None;
            }
            if transfer_in
                .currency
                .trim()
                .eq_ignore_ascii_case(transfer_out.currency.trim())
            {
                return None;
            }

            let destination_amount = transfer_amount(transfer_in)?.abs();
            let source_amount = transfer_amount(transfer_out)?.abs();
            if destination_amount.is_zero() || source_amount.is_zero() {
                return None;
            }

            Some(ImportedFxMetadata {
                source_currency: transfer_out.currency.clone(),
                destination_currency: transfer_in.currency.clone(),
                source_amount,
                destination_amount,
                implied_rate: destination_amount / source_amount,
            })
        }

        fn set_transfer_metadata(
            metadata: Option<String>,
            is_external: bool,
            fx_metadata: Option<&ImportedFxMetadata>,
        ) -> Option<String> {
            let mut value = metadata
                .and_then(|metadata| serde_json::from_str::<serde_json::Value>(&metadata).ok())
                .unwrap_or_else(|| serde_json::json!({}));

            if !value.is_object() {
                value = serde_json::json!({});
            }

            let object = value
                .as_object_mut()
                .expect("transfer metadata value should be an object");
            {
                let flow = object
                    .entry("flow")
                    .or_insert_with(|| serde_json::json!({}));
                if !flow.is_object() {
                    *flow = serde_json::json!({});
                }
                if let Some(flow_object) = flow.as_object_mut() {
                    flow_object.insert("is_external".to_string(), serde_json::json!(is_external));
                }
            }

            if let Some(fx_metadata) = fx_metadata {
                object.insert(
                    "fx".to_string(),
                    serde_json::json!({
                        "sourceCurrency": fx_metadata.source_currency.as_str(),
                        "destinationCurrency": fx_metadata.destination_currency.as_str(),
                        "sourceAmount": fx_metadata.source_amount.to_string(),
                        "destinationAmount": fx_metadata.destination_amount.to_string(),
                        "impliedRate": fx_metadata.implied_rate.to_string(),
                        "rateSource": "implied_from_import"
                    }),
                );
            }

            Some(value.to_string())
        }

        fn same_account(
            validated_activities: &[ActivityImport],
            in_idx: usize,
            out_idx: usize,
        ) -> bool {
            let in_account = validated_activities
                .get(in_idx)
                .and_then(|activity| activity.account_id.as_deref());
            let out_account = validated_activities
                .get(out_idx)
                .and_then(|activity| activity.account_id.as_deref());

            matches!((in_account, out_account), (Some(in_account), Some(out_account)) if in_account == out_account)
        }

        fn apply_transfer_link(
            new_activities: &mut [NewActivity],
            in_idx: usize,
            out_idx: usize,
            fx_metadata: Option<&ImportedFxMetadata>,
        ) {
            let group_id = Uuid::new_v4().to_string();
            if let Some(activity) = new_activities.get_mut(in_idx) {
                activity.source_group_id = Some(group_id.clone());
                activity.metadata =
                    set_transfer_metadata(activity.metadata.take(), false, fx_metadata);
            }
            if let Some(activity) = new_activities.get_mut(out_idx) {
                activity.source_group_id = Some(group_id);
                activity.metadata =
                    set_transfer_metadata(activity.metadata.take(), false, fx_metadata);
            }
        }

        let mut transfer_in: HashMap<TransferMatchKey, Vec<usize>> = HashMap::new();
        let mut transfer_out: HashMap<TransferMatchKey, Vec<usize>> = HashMap::new();
        let mut transfer_in_indices = Vec::new();
        let mut transfer_out_indices = Vec::new();

        for (idx, activity) in validated_activities.iter().enumerate() {
            let activity_type = activity.activity_type.as_str();
            if activity_type != ACTIVITY_TYPE_TRANSFER_IN
                && activity_type != ACTIVITY_TYPE_TRANSFER_OUT
            {
                continue;
            }
            if let Some(key) = transfer_match_key(activity) {
                if activity_type == ACTIVITY_TYPE_TRANSFER_IN {
                    transfer_in.entry(key).or_default().push(idx);
                    transfer_in_indices.push(idx);
                } else {
                    transfer_out.entry(key).or_default().push(idx);
                    transfer_out_indices.push(idx);
                }
            }
        }

        let mut linked_indices = HashSet::new();
        for (key, in_indices) in transfer_in {
            if let Some(out_indices) = transfer_out.get(&key) {
                let mut used_out_indices = HashSet::new();
                for in_idx in in_indices {
                    let Some(out_idx) = out_indices.iter().copied().find(|out_idx| {
                        !used_out_indices.contains(out_idx)
                            && !same_account(validated_activities, in_idx, *out_idx)
                    }) else {
                        continue;
                    };
                    used_out_indices.insert(out_idx);
                    linked_indices.insert(in_idx);
                    linked_indices.insert(out_idx);
                    apply_transfer_link(new_activities, in_idx, out_idx, None);
                }
            }
        }

        let mut used_fx_out_indices = HashSet::new();
        for in_idx in transfer_in_indices {
            if linked_indices.contains(&in_idx) {
                continue;
            }
            let Some((out_idx, fx_metadata)) = transfer_out_indices
                .iter()
                .copied()
                .filter(|out_idx| {
                    !linked_indices.contains(out_idx) && !used_fx_out_indices.contains(out_idx)
                })
                .find_map(|out_idx| {
                    same_account_cash_fx_metadata(
                        validated_activities.get(in_idx)?,
                        validated_activities.get(out_idx)?,
                    )
                    .map(|metadata| (out_idx, metadata))
                })
            else {
                continue;
            };

            used_fx_out_indices.insert(out_idx);
            linked_indices.insert(in_idx);
            linked_indices.insert(out_idx);
            apply_transfer_link(new_activities, in_idx, out_idx, Some(&fx_metadata));
        }
    }
}

#[cfg(test)]
mod securities_transfer_tests {
    use super::is_securities_transfer;

    #[test]
    fn transfer_with_security_asset_is_securities() {
        assert!(is_securities_transfer("TRANSFER_IN", Some("AAPL")));
        assert!(is_securities_transfer("TRANSFER_OUT", Some("FWIA")));
    }

    #[test]
    fn transfer_with_cash_asset_is_not_securities() {
        assert!(!is_securities_transfer("TRANSFER_IN", Some("CASH:USD")));
        assert!(!is_securities_transfer("TRANSFER_OUT", Some("$CASH-EUR")));
        assert!(!is_securities_transfer("TRANSFER_IN", Some("CASH-GBP")));
    }

    #[test]
    fn transfer_without_resolved_asset_is_not_securities() {
        assert!(!is_securities_transfer("TRANSFER_IN", None));
    }

    #[test]
    fn non_transfer_types_are_not_securities_transfers() {
        assert!(!is_securities_transfer("BUY", Some("AAPL")));
        assert!(!is_securities_transfer("DEPOSIT", Some("CASH:USD")));
    }
}

#[cfg(test)]
mod reviewed_import_metadata_tests {
    use super::ActivityService;
    use crate::activities::ActivityImport;

    fn import_with_metadata(
        symbol: &str,
        instrument_type: Option<&str>,
        quote_ccy: Option<&str>,
        exchange_mic: Option<&str>,
        quote_mode: Option<&str>,
    ) -> ActivityImport {
        ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2026-01-01".to_string(),
            symbol: symbol.to_string(),
            activity_type: "BUY".to_string(),
            quantity: None,
            unit_price: None,
            currency: "USD".to_string(),
            fee: None,
            tax: None,
            amount: None,
            comment: None,
            account_id: None,
            account_name: None,
            symbol_name: Some("Reviewed asset".to_string()),
            exchange_mic: exchange_mic.map(str::to_string),
            quote_ccy: quote_ccy.map(str::to_string),
            instrument_type: instrument_type.map(str::to_string),
            quote_mode: quote_mode.map(str::to_string),
            provider_id: Some("YAHOO".to_string()),
            provider_symbol: Some(symbol.to_string()),
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: true,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        }
    }

    #[test]
    fn reviewed_equity_metadata_is_sufficient_when_exchange_is_known() {
        let activity = import_with_metadata("ZFL", Some("EQUITY"), Some("CAD"), Some("XTSE"), None);

        assert!(ActivityService::reviewed_import_asset_metadata_is_sufficient(&activity));
    }

    #[test]
    fn unresolved_equity_without_exchange_still_needs_resolution() {
        let activity = import_with_metadata("ZFL", Some("EQUITY"), Some("CAD"), None, None);

        assert!(!ActivityService::reviewed_import_asset_metadata_is_sufficient(&activity));
    }

    #[test]
    fn manual_reviewed_asset_does_not_need_exchange_resolution() {
        let activity =
            import_with_metadata("MYCO", Some("EQUITY"), Some("USD"), None, Some("MANUAL"));

        assert!(ActivityService::reviewed_import_asset_metadata_is_sufficient(&activity));
    }
}

#[cfg(test)]
mod duplicate_idempotency_violation_tests {
    use super::ActivityService;
    use crate::errors::{DatabaseError, Error};

    #[test]
    fn a_unique_violation_on_the_idempotency_key_is_a_public_duplicate_refusal() {
        for error in [
            DatabaseError::UniqueViolation(
                "UNIQUE constraint failed: activities.idempotency_key".into(),
            ),
            DatabaseError::Internal("UNIQUE constraint failed: activities.idempotency_key".into()),
        ] {
            let mapped = ActivityService::map_duplicate_idempotency_violation(Error::from(error));
            assert_eq!(mapped.public_error().error_code, "DUPLICATE_ACTIVITY");
        }

        // Other unique violations keep their generic conflict code.
        let other = ActivityService::map_duplicate_idempotency_violation(Error::from(
            DatabaseError::UniqueViolation("UNIQUE constraint failed: assets.id".into()),
        ));
        assert_eq!(other.public_error().error_code, "conflict");
    }
}
