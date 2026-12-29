//! Stage 1: strings → types, once. Bad data becomes diagnostics here; an
//! unusable request becomes an error. Applies the total order (local date,
//! timestamp, same-instant rank, created_at, id), resolves transfer pairs by
//! `source_group_id`, and keeps only POSTED activities (a PENDING transfer leg
//! only confirms where its posted counterpart's money went).

use std::collections::{BTreeMap, HashSet};

use chrono::{DateTime, NaiveDate, Utc};
use chrono_tz::Tz;
use rust_decimal::Decimal;

use crate::diagnostics::{Diagnostic, DiagnosticCode};
use crate::error::EngineError;
use crate::model::*;

#[derive(Debug, Clone, PartialEq)]
pub struct Normalized {
    pub facts: CanonicalFacts,
    pub diagnostics: Vec<Diagnostic>,
}

/// Quantity tolerance for pairing the two legs of a security transfer.
const TRANSFER_PAIR_TOLERANCE: Decimal = Decimal::from_parts(1, 0, 0, false, 6);

pub fn normalize(raw: RawFacts) -> Result<Normalized, EngineError> {
    raw.policy.validate()?;
    let policy = raw.policy;
    let mut diagnostics = Vec::new();

    let mut accounts = BTreeMap::new();
    for account in raw.accounts {
        let id = AccountId::new(account.id.clone());
        let Some(currency) = Currency::parse(&account.currency) else {
            return Err(EngineError::InvalidAccount {
                account: account.id,
                reason: "it has no currency".into(),
            });
        };
        let code = account.cost_basis_method.as_deref().unwrap_or("FIFO");
        let Some(cost_basis_method) = CostBasisMethod::parse(code) else {
            return Err(EngineError::InvalidAccount {
                account: account.id,
                reason: format!("its cost basis method {code:?} is not one the engine computes"),
            });
        };
        let facts = AccountFacts {
            id: id.clone(),
            currency,
            kind: account_kind(&account.account_type),
            tracking: tracking_mode(&account.tracking_mode),
            archived: account.is_archived,
            cost_basis_method,
        };
        if accounts.insert(id, facts).is_some() {
            return Err(EngineError::DuplicateAccountId(account.id));
        }
    }

    let mut assets = BTreeMap::new();
    for asset in raw.assets {
        let id = AssetId::new(asset.id.clone());
        let facts = asset_facts(&id, &asset, &mut diagnostics);
        if assets.insert(id, facts).is_some() {
            return Err(EngineError::DuplicateAssetId(asset.id));
        }
    }

    let mut seen_ids = HashSet::new();
    let mut activities = Vec::new();
    let mut pending_legs = Vec::new();
    for activity in raw.activities {
        if !seen_ids.insert(activity.id.clone()) {
            return Err(EngineError::DuplicateActivityId(activity.id));
        }
        if !is_posted(&activity.status) {
            if let Some(leg) = pending_transfer_leg(activity, &accounts, &policy) {
                pending_legs.push(leg);
            }
            continue;
        }
        let account_id = AccountId::new(activity.account_id.clone());
        let Some(account) = accounts.get(&account_id) else {
            diagnostics.push(Diagnostic::error(
                DiagnosticCode::UnknownAccount,
                activity.id.clone(),
                format!(
                    "activity references unknown account {}",
                    activity.account_id
                ),
            ));
            continue;
        };
        if let Some(reason) = activity_out_of_range(&activity) {
            diagnostics.push(Diagnostic::error(
                DiagnosticCode::ValueOutOfRange,
                activity.id.clone(),
                format!("{reason}; activity ignored"),
            ));
            continue;
        }
        activities.push(canonical_activity(
            activity,
            account,
            &policy,
            &mut diagnostics,
        ));
    }
    // Same-instant activities (e.g. date-only broker feeds or CSV imports
    // where `created_at` reflects arbitrary batch order) apply splits, then
    // inflows/openings, then mid-lifecycle adjustments, then outflows/closings,
    // before falling back to `created_at` and `id`.
    activities.sort_by(|a, b| {
        a.date
            .cmp(&b.date)
            .then_with(|| a.timestamp.cmp(&b.timestamp))
            .then_with(|| same_instant_rank(a).cmp(&same_instant_rank(b)))
            .then_with(|| a.created_at.cmp(&b.created_at))
            .then_with(|| a.id.cmp(&b.id))
    });

    let mut transfer_pairs = resolve_transfer_pairs(&activities, &mut diagnostics);
    mark_settling_legs(&activities, &pending_legs, &mut transfer_pairs);
    let conversions = resolve_conversions(&activities);

    let quotes = normalize_quotes(raw.quotes, &assets, &mut diagnostics);

    let fx_rates = normalize_fx_rates(raw.fx_rates, &mut diagnostics);
    for conflict in fx_conflicts(&fx_rates) {
        diagnostics.push(Diagnostic::warning(
            DiagnosticCode::ConflictingFxRates,
            format!("fx {}/{}", conflict.from, conflict.to),
            format!(
                "{from}/{to} and {to}/{from} disagree on {days} day(s) from {first} to {last}; \
                 each direction converts at its own rate",
                from = conflict.from,
                to = conflict.to,
                days = conflict.days,
                first = conflict.first_day,
                last = conflict.last_day,
            ),
        ));
    }

    let mut observed_snapshots = Vec::new();
    for snapshot in raw.observed_snapshots {
        let account = AccountId::new(snapshot.account_id.clone());
        if snapshot_out_of_range(&snapshot) {
            diagnostics.push(Diagnostic::error(
                DiagnosticCode::ValueOutOfRange,
                format!("observed@{}", snapshot.date),
                format!(
                    "observed snapshot of {} holds a value outside the kernel range; ignored",
                    snapshot.account_id
                ),
            ));
            continue;
        }
        if !accounts.contains_key(&account) {
            diagnostics.push(Diagnostic::error(
                DiagnosticCode::UnknownAccount,
                format!("observed@{}", snapshot.date),
                format!(
                    "observed snapshot references unknown account {}",
                    snapshot.account_id
                ),
            ));
            continue;
        }
        let positions = snapshot
            .positions
            .into_iter()
            .map(|position| {
                (
                    AssetId::new(position.asset_id),
                    ObservedPosition {
                        currency: Currency::parse(&position.currency),
                        quantity: position.quantity,
                        average_cost: position.average_cost,
                        total_cost_basis: position.total_cost_basis,
                        cost_basis_account: position.cost_basis_account,
                        cost_basis_base: position.cost_basis_base,
                    },
                )
            })
            .collect();
        let mut cash = BTreeMap::new();
        for (currency, amount) in snapshot.cash {
            match Currency::parse(&currency) {
                Some(currency) => {
                    cash.insert(currency, amount);
                }
                None => diagnostics.push(Diagnostic::warning(
                    DiagnosticCode::MissingCurrency,
                    format!("observed@{}", snapshot.date),
                    format!(
                        "observed snapshot of {} holds {amount} of cash without a currency; ignored",
                        snapshot.account_id
                    ),
                )),
            }
        }
        observed_snapshots.push(ObservedSnapshot {
            account,
            date: snapshot.date,
            positions,
            cash,
            cost_basis: snapshot.cost_basis,
            net_contribution: snapshot.net_contribution,
            net_contribution_base: snapshot.net_contribution_base,
            cash_total_account_currency: snapshot.cash_total_account_currency,
            cash_total_base_currency: snapshot.cash_total_base_currency,
        });
    }
    observed_snapshots.sort_by(|a, b| a.account.cmp(&b.account).then_with(|| a.date.cmp(&b.date)));

    Ok(Normalized {
        facts: CanonicalFacts {
            policy,
            accounts,
            assets,
            activities,
            transfer_pairs,
            conversions,
            quotes,
            fx_rates,
            observed_snapshots,
        },
        diagnostics,
    })
}

/// FX rows as the surface reads them: pairs of two valid, distinct
/// currencies with a positive rate in range, one observation per pair and
/// day (source rank, then source name, then value). Anything else is
/// reported and ignored.
pub fn normalize_fx_rates(
    raw: Vec<RawFxRate>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Vec<FxObservation> {
    let mut fx_rates = Vec::with_capacity(raw.len());
    for rate in raw {
        match (Currency::parse(&rate.from), Currency::parse(&rate.to)) {
            // A zero or negative rate would convert every bucket to nothing
            // (or its inverse to infinity) while reporting Complete.
            (Some(from), Some(to)) if from != to && rate.rate <= Decimal::ZERO => {
                diagnostics.push(Diagnostic::warning(
                    DiagnosticCode::InvalidFxRate,
                    format!("fx {}/{}@{}", rate.from, rate.to, rate.day),
                    format!("FX rate {} is not positive; ignored", rate.rate),
                ));
            }
            (Some(from), Some(to))
                if from != to && (rate.rate < MIN_RATE || rate.rate > MAX_MAGNITUDE) =>
            {
                diagnostics.push(Diagnostic::warning(
                    DiagnosticCode::ValueOutOfRange,
                    format!("fx {}/{}@{}", rate.from, rate.to, rate.day),
                    format!("FX rate {} is outside the kernel range; ignored", rate.rate),
                ));
            }
            (Some(from), Some(to)) if from != to => fx_rates.push((
                source_rank(&rate.source),
                rate.source,
                FxObservation {
                    from,
                    to,
                    day: rate.day,
                    rate: rate.rate,
                },
            )),
            _ => diagnostics.push(Diagnostic::warning(
                DiagnosticCode::MissingCurrency,
                format!("fx {}/{}@{}", rate.from, rate.to, rate.day),
                "FX observation with an empty or identical currency pair; ignored",
            )),
        }
    }
    // One observation per pair and day, chosen like quotes: source rank,
    // then source name, then value, never by input order.
    fx_rates.sort_by(|(a_rank, a_source, a), (b_rank, b_source, b)| {
        a.from
            .cmp(&b.from)
            .then_with(|| a.to.cmp(&b.to))
            .then_with(|| a.day.cmp(&b.day))
            .then_with(|| a_rank.cmp(b_rank))
            .then_with(|| a_source.cmp(b_source))
            .then_with(|| a.rate.cmp(&b.rate))
    });
    let mut fx_rates: Vec<FxObservation> = fx_rates
        .into_iter()
        .map(|(_, _, observation)| observation)
        .collect();
    fx_rates.dedup_by(|later, earlier| {
        later.from == earlier.from && later.to == earlier.to && later.day == earlier.day
    });
    fx_rates
}

/// Relative gap between a rate and the inverse of the opposite direction's
/// rate on the same day above which the two disagree (provider timing
/// differences stay well below it).
pub const FX_CONFLICT_TOLERANCE: Decimal = Decimal::from_parts(1, 0, 0, false, 2);

/// A pair observed in both directions on `days` days whose rates disagree
/// beyond [`FX_CONFLICT_TOLERANCE`]. The surface converts each direction at
/// its own observation (a direct rate is never replaced by the inverse of
/// the other), so conversions one way and back do not round-trip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FxConflict {
    /// The pair, its currencies in code order.
    pub from: Currency,
    pub to: Currency,
    pub days: usize,
    pub first_day: NaiveDate,
    pub last_day: NaiveDate,
}

/// The pairs whose two directions disagree, from normalised observations.
pub fn fx_conflicts(observations: &[FxObservation]) -> Vec<FxConflict> {
    let rates: BTreeMap<(&str, &str, NaiveDate), Decimal> = observations
        .iter()
        .map(|o| ((o.from.as_str(), o.to.as_str(), o.day), o.rate))
        .collect();
    let mut conflicts: BTreeMap<(&str, &str), FxConflict> = BTreeMap::new();
    for observation in observations {
        let (from, to) = (observation.from.as_str(), observation.to.as_str());
        if from > to {
            continue;
        }
        let Some(opposite) = rates.get(&(to, from, observation.day)) else {
            continue;
        };
        let round_trip = crate::arith::mul(observation.rate, *opposite);
        if round_trip.is_some_and(|r| (r - Decimal::ONE).abs() <= FX_CONFLICT_TOLERANCE) {
            continue;
        }
        conflicts
            .entry((from, to))
            .and_modify(|c| {
                c.days += 1;
                c.first_day = c.first_day.min(observation.day);
                c.last_day = c.last_day.max(observation.day);
            })
            .or_insert_with(|| FxConflict {
                from: observation.from.clone(),
                to: observation.to.clone(),
                days: 1,
                first_day: observation.day,
                last_day: observation.day,
            });
    }
    conflicts.into_values().collect()
}

/// Deterministic precedence for activities sharing the exact same timestamp
/// (e.g. date-only broker feeds or CSV imports).
///
/// 0. `SPLIT` — scales prior-day lots (`< event.date`) before any same-day
///    disposal relieves them (same-day buys are unaffected).
/// 1. Inflows and position-opening/increasing trades — ensures long or short
///    positions exist before same-timestamp closing trades reduce them.
/// 2. Mid-lifecycle adjustments (return of capital—both `ADJUSTMENT` and
///    `DIVIDEND` with `RETURN_OF_CAPITAL`—notional distribution, conversions)
///    — apply after acquisitions and before disposals.
/// 3. Outflows and position-closing/reducing trades (`SELL`, `BUY_TO_CLOSE`,
///    `OPTION_EXPIRY`, `OPTION_EXERCISE`, `OPTION_ASSIGNMENT`, `TRANSFER_OUT`, `FEE`, `TAX`, `WITHDRAWAL`, `UNKNOWN`).
pub(crate) fn same_instant_rank(activity: &Activity) -> u8 {
    same_instant_rank_for(activity.kind, activity.subtype)
}

/// Same-instant tie-breaking rank for raw activity type/subtype strings.
/// Shared with host-side consistency checks so they stay aligned with the
/// engine's total order `(local date, timestamp, rank, created_at, id)`.
pub fn activity_same_instant_rank(activity_type: &str, subtype: Option<&str>) -> u8 {
    let kind = ActivityKind::parse(activity_type).unwrap_or(ActivityKind::Unknown);
    let parsed_subtype = subtype
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|raw| parse_subtype(kind, raw));
    same_instant_rank_for(kind, parsed_subtype)
}

fn same_instant_rank_for(kind: ActivityKind, subtype: Option<Subtype>) -> u8 {
    use ActivityKind::*;
    match kind {
        Split => 0,
        Dividend if subtype == Some(Subtype::ReturnOfCapital) => 2,
        Deposit | Credit | Dividend | Interest | TransferIn => 1,
        Buy if subtype != Some(Subtype::PositionClose) => 1,
        Sell if subtype == Some(Subtype::PositionOpen) => 1,
        Adjustment
            if !matches!(
                subtype,
                Some(Subtype::OptionExpiry | Subtype::OptionExercise)
            ) =>
        {
            2
        }
        Sell | Buy | Adjustment | TransferOut | Fee | Tax | Withdrawal | Unknown => 3,
    }
}

pub(crate) fn is_posted(status: &str) -> bool {
    status.trim().eq_ignore_ascii_case("POSTED")
}

/// A PENDING transfer leg linked to a counterpart, read as a posted one would
/// be. It is never folded, so what is wrong with it is not reported.
fn pending_transfer_leg(
    raw: RawActivity,
    accounts: &BTreeMap<AccountId, AccountFacts>,
    policy: &Policy,
) -> Option<Activity> {
    if !raw.status.trim().eq_ignore_ascii_case("PENDING") || activity_out_of_range(&raw).is_some() {
        return None;
    }
    let account = accounts.get(&AccountId::new(raw.account_id.clone()))?;
    let leg = canonical_activity(raw, account, policy, &mut Vec::new());
    (leg.kind.is_transfer() && leg.source_group_id.is_some()).then_some(leg)
}

fn account_kind(raw: &str) -> AccountKind {
    match raw.trim().to_ascii_uppercase().as_str() {
        "SECURITIES" => AccountKind::Securities,
        "CASH" => AccountKind::Cash,
        "CREDIT_CARD" => AccountKind::CreditCard,
        "CRYPTOCURRENCY" => AccountKind::Cryptocurrency,
        _ => AccountKind::Other,
    }
}

fn tracking_mode(raw: &str) -> TrackingMode {
    match raw.trim().to_ascii_uppercase().as_str() {
        "HOLDINGS" => TrackingMode::Holdings,
        "TRANSACTIONS" => TrackingMode::Transactions,
        _ => TrackingMode::NotSet,
    }
}

/// Same-day quote precedence: a manual price is an explicit override, a
/// provider price is the reference, a broker trade price is the fallback.
/// Quote rows as observations: each resolved to a currency (the row's, else
/// its asset's quote currency), non-positive and out-of-range closes dropped,
/// one observation per asset and day. `normalize` runs it over the facts; a
/// windowed run calls it for each window's quotes against the same assets.
pub fn normalize_quotes(
    raw_quotes: Vec<RawQuote>,
    assets: &BTreeMap<AssetId, AssetFacts>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Vec<QuoteObservation> {
    let mut quotes = Vec::with_capacity(raw_quotes.len());
    for quote in raw_quotes {
        let asset = AssetId::new(quote.asset_id.clone());
        let currency = Currency::parse(&quote.currency)
            .or_else(|| assets.get(&asset).and_then(|a| a.quote_currency.clone()));
        let Some(currency) = currency else {
            diagnostics.push(Diagnostic::warning(
                DiagnosticCode::MissingCurrency,
                format!("{}@{}", quote.asset_id, quote.day),
                "quote without a currency and no asset quote currency; ignored",
            ));
            continue;
        };
        if !is_usable_close(quote.close) {
            let (code, problem) = if quote.close <= Decimal::ZERO {
                (DiagnosticCode::InvalidQuote, "not positive")
            } else {
                (DiagnosticCode::ValueOutOfRange, "outside the kernel range")
            };
            diagnostics.push(Diagnostic::warning(
                code,
                format!("{}@{}", quote.asset_id, quote.day),
                format!("quote close {} is {problem}; ignored", quote.close),
            ));
            continue;
        }
        quotes.push(QuoteObservation {
            asset,
            day: quote.day,
            close: quote.close,
            currency,
            source: quote.source,
        });
    }
    // One observation per asset and day. Several sources may quote the same
    // day (the store is unique on asset, day and source); the winner is
    // decided by source rank, then source name, then value, never by input
    // order.
    quotes.sort_by(|a, b| {
        a.asset
            .cmp(&b.asset)
            .then_with(|| a.day.cmp(&b.day))
            .then_with(|| source_rank(&a.source).cmp(&source_rank(&b.source)))
            .then_with(|| a.source.cmp(&b.source))
            .then_with(|| a.close.cmp(&b.close))
            .then_with(|| a.currency.cmp(&b.currency))
    });
    quotes.dedup_by(|later, earlier| later.asset == earlier.asset && later.day == earlier.day);
    quotes
}

/// Whether a close is a price the kernel uses. A zero or negative one is a
/// broken row: using it would value the position at nothing while reporting
/// Complete. One beyond the kernel range cannot be computed with.
pub fn is_usable_close(close: Decimal) -> bool {
    close > Decimal::ZERO && close <= MAX_MAGNITUDE
}

fn source_rank(source: &str) -> u8 {
    match source.trim().to_ascii_uppercase().as_str() {
        "MANUAL" => 0,
        "BROKER" => 2,
        _ => 1,
    }
}

fn asset_facts(id: &AssetId, asset: &RawAsset, diagnostics: &mut Vec<Diagnostic>) -> AssetFacts {
    let kind = asset.kind.trim().to_ascii_uppercase();
    let instrument = asset
        .instrument_type
        .as_deref()
        .map(|s| s.trim().to_ascii_uppercase());
    let alternative = asset.alternative;
    let is_option = instrument.as_deref() == Some("OPTION");
    let equity_like =
        kind == "INVESTMENT" && matches!(instrument.as_deref(), None | Some("EQUITY"));
    if asset.contract_multiplier.is_some_and(|m| m > MAX_MAGNITUDE) {
        diagnostics.push(Diagnostic::warning(
            DiagnosticCode::ValueOutOfRange,
            id.as_str().to_string(),
            "contract multiplier is outside the kernel range; the instrument default is used",
        ));
    }
    let contract_multiplier = asset
        .contract_multiplier
        .filter(|m| *m > Decimal::ZERO && *m <= MAX_MAGNITUDE)
        .unwrap_or(if is_option {
            Decimal::from(100)
        } else {
            Decimal::ONE
        });
    let quote_currency = Currency::parse(&asset.quote_currency);
    if quote_currency.is_none() {
        diagnostics.push(Diagnostic::warning(
            DiagnosticCode::MissingCurrency,
            id.as_str().to_string(),
            "asset has no quote currency; its positions take the currency of the activity that opens them and its quotes need an explicit currency",
        ));
    }
    AssetFacts {
        id: id.clone(),
        quote_currency,
        alternative,
        contract_multiplier,
        allows_negative_lots: is_option || equity_like,
        requires_explicit_short_intent: equity_like,
        instrument: match instrument.as_deref() {
            Some("OPTION") => InstrumentClass::Option,
            Some(_) => InstrumentClass::NotOption,
            None => InstrumentClass::Untyped,
        },
        option_expiration: asset.option_expiration.filter(|_| is_option),
    }
}

/// Why an activity's magnitudes cannot be computed with, if they cannot
/// (architecture §4.3): a value above `MAX_MAGNITUDE`, or a supplied rate
/// whose inverse would be.
pub(crate) fn activity_out_of_range(raw: &RawActivity) -> Option<String> {
    let fields = [
        ("quantity", raw.quantity),
        ("unit_price", raw.unit_price),
        ("amount", raw.amount),
        ("fee", raw.fee),
        ("tax", raw.tax),
    ];
    if let Some((name, value)) = fields
        .iter()
        .find_map(|(name, value)| value.filter(|v| v.abs() > MAX_MAGNITUDE).map(|v| (name, v)))
    {
        return Some(format!("{name} {value} is outside the kernel range"));
    }
    raw.fx_rate
        .filter(|rate| *rate > Decimal::ZERO && (*rate < MIN_RATE || *rate > MAX_MAGNITUDE))
        .map(|rate| format!("fx_rate {rate} is outside the kernel range"))
}

fn snapshot_out_of_range(snapshot: &RawObservedSnapshot) -> bool {
    let out = |value: &Decimal| value.abs() > MAX_MAGNITUDE;
    [
        snapshot.cost_basis,
        snapshot.net_contribution,
        snapshot.net_contribution_base,
        snapshot.cash_total_account_currency,
        snapshot.cash_total_base_currency,
    ]
    .iter()
    .any(out)
        || snapshot.cash.iter().any(|(_, amount)| out(amount))
        || snapshot.positions.iter().any(|p| {
            [p.quantity, p.average_cost, p.total_cost_basis]
                .iter()
                .chain(p.cost_basis_account.iter())
                .chain(p.cost_basis_base.iter())
                .any(out)
        })
}

/// The type an activity computes as: its override when not blank, else its
/// stored type.
pub(crate) fn effective_type(raw: &RawActivity) -> &str {
    raw.activity_type_override
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(raw.activity_type.as_str())
}

fn canonical_activity(
    raw: RawActivity,
    account: &AccountFacts,
    policy: &Policy,
    diagnostics: &mut Vec<Diagnostic>,
) -> Activity {
    let id = ActivityId::new(raw.id.clone());
    let effective_type = effective_type(&raw);
    let kind = ActivityKind::parse(effective_type).unwrap_or_else(|| {
        diagnostics.push(Diagnostic::error(
            DiagnosticCode::UnknownActivityType,
            raw.id.clone(),
            format!("unknown activity type {effective_type:?}; treated as UNKNOWN"),
        ));
        ActivityKind::Unknown
    });
    let subtype = canonical_subtype(kind, raw.subtype.as_deref(), &raw.id, diagnostics);
    let currency = Currency::parse(&raw.currency).unwrap_or_else(|| {
        diagnostics.push(Diagnostic::warning(
            DiagnosticCode::MissingCurrency,
            raw.id.clone(),
            format!(
                "activity has no currency; the account currency {} is assumed",
                account.currency
            ),
        ));
        account.currency.clone()
    });
    let asset = raw
        .asset_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .filter(|s| !(kind.is_transfer() && is_cash_symbol(s)))
        .map(AssetId::new);
    let is_security_transfer = kind.is_transfer() && asset.is_some();
    let fx_rate = raw.fx_rate.filter(|rate| *rate > Decimal::ZERO);
    let abs = |value: Option<Decimal>| value.map(|value| value.abs()).unwrap_or(Decimal::ZERO);

    Activity {
        id,
        account: account.id.clone(),
        asset,
        kind,
        subtype,
        date: local_date(raw.timestamp, &policy.timezone),
        timestamp: raw.timestamp,
        created_at: raw.created_at,
        quantity: abs(raw.quantity),
        unit_price: abs(raw.unit_price),
        amount: raw.amount.map(|value| value.abs()),
        fee: abs(raw.fee),
        tax: abs(raw.tax),
        currency,
        fx_rate,
        source_group_id: raw
            .source_group_id
            .map(|g| g.trim().to_string())
            .filter(|g| !g.is_empty()),
        external_transfer: raw.external_transfer,
        is_security_transfer,
        source_system: raw
            .source_system
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        is_user_modified: raw.is_user_modified,
        updated_at: raw.updated_at,
    }
}

/// UTC instant → user-local business date, exactly once (architecture §4.7).
pub(crate) fn local_date(instant: DateTime<Utc>, timezone: &Tz) -> NaiveDate {
    instant.with_timezone(timezone).date_naive()
}

/// `$CASH-USD`, `CASH_USD`, `CASH:USD` placeholders (case-insensitive).
pub(crate) fn is_cash_symbol(symbol: &str) -> bool {
    let upper = symbol.trim().to_ascii_uppercase();
    let stripped = upper.strip_prefix('$').unwrap_or(&upper);
    let Some(rest) = stripped.strip_prefix("CASH") else {
        return false;
    };
    rest.strip_prefix('-')
        .or_else(|| rest.strip_prefix('_'))
        .or_else(|| rest.strip_prefix(':'))
        .is_some_and(|currency| {
            currency.len() == 3 && currency.chars().all(|c| c.is_ascii_alphabetic())
        })
}

fn parse_subtype(kind: ActivityKind, raw: &str) -> Option<Subtype> {
    let normalized: String = raw
        .chars()
        .map(|c| match c {
            ' ' | '-' => '_',
            _ => c.to_ascii_uppercase(),
        })
        .collect();
    let intent = match kind {
        ActivityKind::Buy => match normalized.as_str() {
            "BTO" | "BUY_TO_OPEN" | "BUY_OPEN" | "OPEN_BUY" => Some(Subtype::PositionOpen),
            "BTC" | "BUY_TO_CLOSE" | "BUY_CLOSE" | "CLOSE_BUY" | "BUY_TO_COVER" | "BUY_COVER"
            | "COVER_SHORT" => Some(Subtype::PositionClose),
            _ => None,
        },
        ActivityKind::Sell => match normalized.as_str() {
            "STO" | "SELL_TO_OPEN" | "SELL_OPEN" | "OPEN_SELL" | "SELL_SHORT" | "SHORT_SELL"
            | "SELL_SHORT_TO_OPEN" => Some(Subtype::PositionOpen),
            "STC" | "SELL_TO_CLOSE" | "SELL_CLOSE" | "CLOSE_SELL" => Some(Subtype::PositionClose),
            _ => None,
        },
        _ => None,
    };
    if intent.is_some() {
        return intent;
    }
    match normalized.as_str() {
        "DRIP" => Some(Subtype::Drip),
        "DIVIDEND_IN_KIND" => Some(Subtype::DividendInKind),
        "STAKING_REWARD" => Some(Subtype::StakingReward),
        "BONUS" => Some(Subtype::Bonus),
        "REBATE" => Some(Subtype::Rebate),
        "REFUND" => Some(Subtype::Refund),
        "REIMBURSEMENT" => Some(Subtype::Reimbursement),
        "OPTION_EXPIRY" => Some(Subtype::OptionExpiry),
        "OPTION_EXERCISE" | "OPTION_ASSIGNMENT" => Some(Subtype::OptionExercise),
        "POSITION_OPEN" => Some(Subtype::PositionOpen),
        "POSITION_CLOSE" => Some(Subtype::PositionClose),
        "RETURN_OF_CAPITAL" => Some(Subtype::ReturnOfCapital),
        "NOTIONAL_DISTRIBUTION" => Some(Subtype::NotionalDistribution),
        "CONVERSION_OUT" => Some(Subtype::ConversionOut),
        "CONVERSION_IN" => Some(Subtype::ConversionIn),
        _ => None,
    }
}

/// Legacy `canonicalize_subtype_for_activity`: trade intent aliases first,
/// then the shared vocabulary; anything else is reported and dropped.
fn canonical_subtype(
    kind: ActivityKind,
    raw: Option<&str>,
    activity_id: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<Subtype> {
    let raw = raw.map(str::trim).filter(|s| !s.is_empty())?;
    let parsed = parse_subtype(kind, raw);
    if parsed.is_none() {
        diagnostics.push(Diagnostic::info(
            DiagnosticCode::UnknownSubtype,
            activity_id,
            format!("subtype {raw:?} is not canonical; treated as none"),
        ));
    }
    parsed
}

/// Whether a posted activity is a conversion row (rules R7.5).
pub(crate) fn is_conversion_row(activity: &Activity) -> bool {
    activity.kind == ActivityKind::Adjustment
        && matches!(
            activity.subtype,
            Some(Subtype::ConversionOut | Subtype::ConversionIn)
        )
}

/// Pairs conversion rows by `source_group_id` (rules R7.5). A group with a
/// conversion row is a conversion: exactly one `CONVERSION_OUT` and one
/// `CONVERSION_IN` ADJUSTMENT row and nothing else, in one account on one
/// business day, with two different non-cash assets, units on both rows and
/// no fee or tax. Every posted row of a group that breaks this, and a
/// conversion row without a group, is rejected whole. Core's
/// `ConversionPairResolution` applies the same rule when writing; a table
/// test keeps the two in agreement.
fn resolve_conversions(activities: &[Activity]) -> Conversions {
    let mut conversions = Conversions::default();
    let mut groups: BTreeMap<&str, Vec<&Activity>> = BTreeMap::new();
    for activity in activities {
        if let Some(group) = conversion_group(activity) {
            groups.entry(group).or_default().push(activity);
        }
    }
    for activity in activities.iter().filter(|a| is_conversion_row(a)) {
        if conversion_group(activity).is_none() {
            conversions.reject(
                activity.id.clone(),
                "a conversion row must be linked to its other row by a group".into(),
            );
        }
    }
    for (group, rows) in groups {
        if !rows.iter().any(|row| is_conversion_row(row)) {
            continue;
        }
        match build_conversion(group, &rows) {
            Ok(pair) => conversions.insert(pair),
            // The group's conversion rows are rejected; its other rows fold
            // as they would alone, so no reader of them disagrees with the fold.
            Err(reason) => {
                for row in rows.into_iter().filter(|row| is_conversion_row(row)) {
                    conversions.reject(row.id.clone(), reason.clone());
                }
            }
        }
    }
    conversions
}

/// A row's group id; a blank one is none.
fn conversion_group(activity: &Activity) -> Option<&str> {
    activity
        .source_group_id
        .as_deref()
        .filter(|group| !group.trim().is_empty())
}

fn build_conversion(group: &str, rows: &[&Activity]) -> Result<ConversionPair, String> {
    let (out_leg, in_leg) = match rows {
        [first, second] => match (first.subtype, second.subtype) {
            (Some(Subtype::ConversionOut), Some(Subtype::ConversionIn)) => (*first, *second),
            (Some(Subtype::ConversionIn), Some(Subtype::ConversionOut)) => (*second, *first),
            _ => {
                return Err(
                    "a conversion must be one CONVERSION_OUT row and one CONVERSION_IN row".into(),
                )
            }
        },
        _ => {
            return Err(format!(
                "a conversion must be two rows, and its group has {}",
                rows.len()
            ))
        }
    };
    if !is_conversion_row(out_leg) || !is_conversion_row(in_leg) {
        return Err("both rows of a conversion must be adjustments".into());
    }
    if out_leg.account != in_leg.account {
        return Err("both rows of a conversion must be in one account".into());
    }
    if out_leg.date != in_leg.date {
        return Err("both rows of a conversion must be on one day".into());
    }
    let asset = |leg: &Activity| {
        leg.asset
            .as_ref()
            .filter(|asset| !is_cash_symbol(asset.as_str()))
            .map(|asset| asset.as_str().to_ascii_uppercase())
    };
    match (asset(out_leg), asset(in_leg)) {
        (Some(from), Some(to)) if from != to => {}
        _ => return Err("a conversion must exchange two different assets".into()),
    }
    if out_leg.quantity.is_zero() || in_leg.quantity.is_zero() {
        return Err("both rows of a conversion must have units".into());
    }
    if [out_leg, in_leg]
        .iter()
        .any(|leg| !leg.fee.is_zero() || !leg.tax.is_zero())
    {
        return Err("a conversion must not have a fee or tax".into());
    }
    Ok(ConversionPair {
        group_id: group.to_string(),
        out_activity: out_leg.id.clone(),
        in_activity: in_leg.id.clone(),
        account: out_leg.account.clone(),
    })
}

/// Pairs transfer legs by `source_group_id` (legacy `TransferPairResolution`):
/// exactly two legs, one in and one out; same-account legs only as a cash FX
/// conversion between two currencies; security legs on the same asset with
/// quantities within tolerance.
fn resolve_transfer_pairs(
    activities: &[Activity],
    diagnostics: &mut Vec<Diagnostic>,
) -> TransferPairs {
    let mut pairs = TransferPairs::default();
    for (group, legs) in transfer_groups(activities) {
        match build_pair(group, &legs) {
            Ok(pair) => pairs.insert(pair),
            Err(reason) => {
                for leg in legs {
                    diagnostics.push(Diagnostic::warning(
                        DiagnosticCode::InvalidTransferGroup,
                        leg.id.as_str(),
                        format!("transfer group {group:?} is invalid ({reason}); leg treated as unpaired"),
                    ));
                }
            }
        }
    }
    pairs
}

fn transfer_groups<'a>(
    activities: impl IntoIterator<Item = &'a Activity>,
) -> BTreeMap<&'a str, Vec<&'a Activity>> {
    let mut groups: BTreeMap<&str, Vec<&Activity>> = BTreeMap::new();
    for activity in activities.into_iter().filter(|a| a.kind.is_transfer()) {
        if let Some(group) = activity.source_group_id.as_deref() {
            groups.entry(group).or_default().push(activity);
        }
    }
    groups
}

/// Marks the posted legs whose counterpart is still pending: their group makes
/// a valid pair once its pending legs are counted. The pair itself waits for
/// both legs to post, so it moves no lots and nets no flows until then.
fn mark_settling_legs(posted: &[Activity], pending: &[Activity], pairs: &mut TransferPairs) {
    if pending.is_empty() {
        return;
    }
    for (group, legs) in transfer_groups(posted.iter().chain(pending)) {
        if !pairs.by_group.contains_key(group) && build_pair(group, &legs).is_ok() {
            pairs.settling.extend(legs.iter().map(|leg| leg.id.clone()));
        }
    }
}

fn build_pair(group: &str, legs: &[&Activity]) -> Result<TransferPair, String> {
    if legs.len() != 2 {
        return Err(format!("expected exactly two legs, found {}", legs.len()));
    }
    let ins: Vec<&Activity> = legs
        .iter()
        .copied()
        .filter(|a| a.kind == ActivityKind::TransferIn)
        .collect();
    let outs: Vec<&Activity> = legs
        .iter()
        .copied()
        .filter(|a| a.kind == ActivityKind::TransferOut)
        .collect();
    let (&transfer_in, &transfer_out) = match (ins.as_slice(), outs.as_slice()) {
        ([i], [o]) => (i, o),
        _ => {
            return Err(format!(
                "expected one TRANSFER_IN and one TRANSFER_OUT, found {} in and {} out",
                ins.len(),
                outs.len()
            ))
        }
    };

    let is_cash = |a: &Activity| !a.is_security_transfer;
    if transfer_in.account == transfer_out.account {
        let cash_fx_conversion = is_cash(transfer_in)
            && is_cash(transfer_out)
            && transfer_in.amount.is_some_and(|a| !a.is_zero())
            && transfer_out.amount.is_some_and(|a| !a.is_zero())
            && !transfer_in
                .currency
                .as_str()
                .eq_ignore_ascii_case(transfer_out.currency.as_str());
        if !cash_fx_conversion {
            return Err(
                "same-account legs must be a cash FX conversion between two currencies".into(),
            );
        }
    }

    let asset_key = |a: &Activity| a.asset.as_ref().map(|id| id.as_str().to_ascii_uppercase());
    let (in_asset, out_asset) = (asset_key(transfer_in), asset_key(transfer_out));
    let security = in_asset.is_some() || out_asset.is_some();
    if security {
        if in_asset != out_asset {
            return Err("security transfer legs use different assets".into());
        }
        let (in_qty, out_qty) = (transfer_in.quantity, transfer_out.quantity);
        if in_qty.is_zero() || out_qty.is_zero() {
            return Err("security transfer legs must both include a quantity".into());
        }
        if (in_qty - out_qty).abs() > TRANSFER_PAIR_TOLERANCE {
            return Err("security transfer legs use different quantities".into());
        }
    }

    Ok(TransferPair {
        group_id: group.to_string(),
        transfer_out: transfer_out.id.clone(),
        transfer_in: transfer_in.id.clone(),
        out_account: transfer_out.account.clone(),
        in_account: transfer_in.account.clone(),
        security,
        contribution_neutral: is_recorded_fx_conversion(transfer_in, transfer_out),
    })
}

/// A same-account cash FX conversion whose legs are both explicitly internal
/// (`flow.is_external: false`), as the pair form, the transfer link and the
/// import linker record it, whatever the legs' source. A structurally valid
/// pair without that mark keeps the legacy behaviour.
fn is_recorded_fx_conversion(transfer_in: &Activity, transfer_out: &Activity) -> bool {
    transfer_in.account == transfer_out.account
        && !transfer_in.is_security_transfer
        && !transfer_out.is_security_transfer
        && transfer_in.external_transfer == Some(false)
        && transfer_out.external_transfer == Some(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use rust_decimal_macros::dec;

    fn policy(tz: chrono_tz::Tz) -> Policy {
        Policy::new(
            Currency::parse("USD").unwrap(),
            tz,
            NaiveDate::from_ymd_opt(2025, 3, 5).unwrap(),
        )
    }

    fn account(id: &str, currency: &str) -> RawAccount {
        RawAccount {
            id: id.into(),
            currency: currency.into(),
            account_type: "SECURITIES".into(),
            tracking_mode: "TRANSACTIONS".into(),
            is_archived: false,
            cost_basis_method: None,
        }
    }

    #[test]
    fn same_instant_activities_fold_by_rank_then_created_at_then_id() {
        // Within the same rank, created_at still breaks ties before id.
        let mut later_id_created_first =
            activity("z-first", "a1", "DEPOSIT", "2025-01-03T00:00:00Z");
        later_id_created_first.created_at = "2025-01-03T15:00:00Z".parse().unwrap();
        let mut earlier_id_created_second =
            activity("a-second", "a1", "DEPOSIT", "2025-01-03T00:00:00Z");
        earlier_id_created_second.created_at = "2025-01-03T15:00:01Z".parse().unwrap();
        let raw = facts(
            vec![earlier_id_created_second, later_id_created_first],
            chrono_tz::UTC,
        );
        let ids: Vec<String> = normalize(raw)
            .unwrap()
            .facts
            .activities
            .iter()
            .map(|a| a.id.as_str().to_string())
            .collect();
        assert_eq!(ids, vec!["z-first", "a-second"]);
    }

    #[test]
    fn same_instant_inflows_and_openings_precede_outflows_and_closings() {
        let mut sell_first = activity("01-sell", "a1", "SELL", "2026-11-25T00:00:00Z");
        sell_first.created_at = "2026-11-27T23:05:19.001Z".parse().unwrap();
        let mut buy_second = activity("99-buy", "a1", "BUY", "2026-11-25T00:00:00Z");
        buy_second.created_at = "2026-11-27T23:05:19.002Z".parse().unwrap();
        let mut split_last = activity("zz-split", "a1", "SPLIT", "2026-11-25T00:00:00Z");
        split_last.created_at = "2026-11-27T23:05:19.003Z".parse().unwrap();

        let raw = facts(vec![sell_first, buy_second, split_last], chrono_tz::UTC);
        let ids: Vec<String> = normalize(raw)
            .unwrap()
            .facts
            .activities
            .iter()
            .map(|a| a.id.as_str().to_string())
            .collect();
        assert_eq!(ids, vec!["zz-split", "99-buy", "01-sell"]);
    }

    #[test]
    fn same_instant_short_open_precedes_buy_to_cover() {
        let mut cover_first = activity("01-cover", "a1", "BUY", "2026-11-25T00:00:00Z");
        cover_first.subtype = Some("BUY_TO_CLOSE".into());
        cover_first.created_at = "2026-11-27T23:05:19.001Z".parse().unwrap();
        let mut short_open_second = activity("99-short", "a1", "SELL", "2026-11-25T00:00:00Z");
        short_open_second.subtype = Some("SELL_TO_OPEN".into());
        short_open_second.created_at = "2026-11-27T23:05:19.002Z".parse().unwrap();

        let raw = facts(vec![cover_first, short_open_second], chrono_tz::UTC);
        let ids: Vec<String> = normalize(raw)
            .unwrap()
            .facts
            .activities
            .iter()
            .map(|a| a.id.as_str().to_string())
            .collect();
        assert_eq!(ids, vec!["99-short", "01-cover"]);
    }

    #[test]
    fn distinct_timestamps_never_reorder_sell_after_buy() {
        let sell_morning = activity("01-sell", "a1", "SELL", "2026-11-25T14:30:00Z");
        let buy_afternoon = activity("02-buy", "a1", "BUY", "2026-11-25T19:00:00Z");

        let raw = facts(vec![buy_afternoon, sell_morning], chrono_tz::UTC);
        let ids: Vec<String> = normalize(raw)
            .unwrap()
            .facts
            .activities
            .iter()
            .map(|a| a.id.as_str().to_string())
            .collect();
        assert_eq!(ids, vec!["01-sell", "02-buy"]);
    }

    #[test]
    fn same_instant_dividend_return_of_capital_runs_after_buy_and_before_sell() {
        let mut sell_first = activity("01-sell", "a1", "SELL", "2026-11-25T00:00:00Z");
        sell_first.created_at = "2026-11-27T23:05:19.001Z".parse().unwrap();
        let mut roc_div = activity("02-roc", "a1", "DIVIDEND", "2026-11-25T00:00:00Z");
        roc_div.subtype = Some("RETURN_OF_CAPITAL".into());
        roc_div.created_at = "2026-11-27T23:05:19.002Z".parse().unwrap();
        let mut buy_last = activity("03-buy", "a1", "BUY", "2026-11-25T00:00:00Z");
        buy_last.created_at = "2026-11-27T23:05:19.003Z".parse().unwrap();

        let raw = facts(vec![sell_first, roc_div, buy_last], chrono_tz::UTC);
        let ids: Vec<String> = normalize(raw)
            .unwrap()
            .facts
            .activities
            .iter()
            .map(|a| a.id.as_str().to_string())
            .collect();
        assert_eq!(ids, vec!["03-buy", "02-roc", "01-sell"]);

        assert_eq!(activity_same_instant_rank("SPLIT", None), 0);
        assert_eq!(activity_same_instant_rank("BUY", None), 1);
        assert_eq!(activity_same_instant_rank("SELL", Some("SELL_TO_OPEN")), 1);
        assert_eq!(
            activity_same_instant_rank("DIVIDEND", Some("RETURN_OF_CAPITAL")),
            2
        );
        assert_eq!(activity_same_instant_rank("BUY", Some("BUY_TO_CLOSE")), 3);
        assert_eq!(activity_same_instant_rank("SELL", None), 3);
    }

    fn activity(id: &str, account: &str, kind: &str, ts: &str) -> RawActivity {
        RawActivity {
            id: id.into(),
            account_id: account.into(),
            asset_id: None,
            activity_type: kind.into(),
            activity_type_override: None,
            subtype: None,
            status: "POSTED".into(),
            timestamp: DateTime::parse_from_rfc3339(ts)
                .unwrap()
                .with_timezone(&Utc),
            quantity: None,
            unit_price: None,
            amount: Some(dec!(100)),
            fee: None,
            tax: None,
            currency: "USD".into(),
            fx_rate: None,
            source_group_id: None,
            external_transfer: None,
            source_system: None,
            is_user_modified: false,
            created_at: Utc.with_ymd_and_hms(2025, 1, 1, 0, 0, 0).unwrap(),
            updated_at: Utc.with_ymd_and_hms(2025, 1, 1, 0, 0, 0).unwrap(),
        }
    }

    fn facts(activities: Vec<RawActivity>, tz: chrono_tz::Tz) -> RawFacts {
        RawFacts {
            policy: policy(tz),
            accounts: vec![account("a1", "USD"), account("a2", "CAD")],
            assets: vec![],
            activities,
            quotes: vec![],
            fx_rates: vec![],
            observed_snapshots: vec![],
        }
    }

    #[test]
    fn an_account_takes_the_cost_basis_method_its_settings_name() {
        // Rules R7.2: none means FIFO; a code the engine does not compute is
        // refused, never relabelled.
        let mut raw = facts(vec![], chrono_tz::UTC);
        raw.accounts[1].cost_basis_method = Some(" fifo ".into());
        let normalized = normalize(raw.clone()).unwrap();
        assert!(normalized
            .facts
            .accounts
            .values()
            .all(|account| account.cost_basis_method == CostBasisMethod::Fifo));

        raw.accounts[1].cost_basis_method = Some("wac".into());
        let normalized = normalize(raw.clone()).unwrap();
        assert_eq!(
            normalized.facts.accounts[&AccountId::new("a2")].cost_basis_method,
            CostBasisMethod::Wac
        );

        for (code, method) in [
            ("lifo", CostBasisMethod::Lifo),
            ("HIFO", CostBasisMethod::Hifo),
        ] {
            raw.accounts[1].cost_basis_method = Some(code.into());
            let normalized = normalize(raw.clone()).unwrap();
            assert_eq!(
                normalized.facts.accounts[&AccountId::new("a2")].cost_basis_method,
                method
            );
        }

        raw.accounts[1].cost_basis_method = Some("ACB".into());
        let refused = normalize(raw).unwrap_err();
        assert!(
            matches!(&refused, EngineError::InvalidAccount { account, .. } if account == "a2"),
            "{refused}"
        );
    }

    #[test]
    fn a_stored_split_row_reads_as_normalize_reads_it() {
        use crate::model::DateRange;
        use crate::resolve::{group_splits, resolve_surfaces, SplitEvent, SplitRow};
        let tz = chrono_tz::America::New_York;
        let split = |id: &str, ts: &str, asset: &str| RawActivity {
            asset_id: Some(asset.into()),
            amount: Some(dec!(-2)),
            ..activity(id, "a1", "SPLIT", ts)
        };
        // 03:00 UTC on 01-03 is 01-02 in New York.
        let user = split("s1", "2025-01-03T03:00:00Z", "x");
        // A blank override is none; a provider's row a day later is the
        // same split, and the user's wins.
        let provider = RawActivity {
            activity_type_override: Some(" ".into()),
            source_system: Some("GENERATED".into()),
            amount: Some(dec!(3)),
            ..split("s2", "2025-01-03T15:00:00Z", "x")
        };
        let draft = RawActivity {
            status: "DRAFT".into(),
            ..split("s3", "2025-01-10T15:00:00Z", "x")
        };
        let by_quantity = RawActivity {
            amount: None,
            quantity: Some(dec!(4)),
            ..split("s4", "2025-01-20T15:00:00Z", "y")
        };
        // Rejected whole, as normalize rejects it.
        let out_of_range = RawActivity {
            fee: Some(Decimal::MAX),
            ..split("s5", "2025-02-10T15:00:00Z", "z")
        };
        let buy = activity("b1", "a1", "BUY", "2025-01-05T15:00:00Z");
        let rows = vec![user, provider, draft, by_quantity, out_of_range, buy];

        let stored: Vec<SplitRow> = rows
            .iter()
            .filter_map(|row| SplitRow::from_raw(row, &tz))
            .collect();
        let normalized = normalize(facts(rows, tz)).unwrap();
        let range = DateRange {
            start: NaiveDate::from_ymd_opt(2025, 1, 1).unwrap(),
            end: NaiveDate::from_ymd_opt(2025, 12, 31).unwrap(),
        };
        let resolved = resolve_surfaces(&normalized.facts, range).recorded_splits;
        assert_eq!(group_splits(stored), resolved);
        assert_eq!(
            resolved,
            vec![
                SplitEvent {
                    asset: AssetId::new("x"),
                    split_date: NaiveDate::from_ymd_opt(2025, 1, 2).unwrap(),
                    ratio: dec!(2),
                },
                SplitEvent {
                    asset: AssetId::new("y"),
                    split_date: NaiveDate::from_ymd_opt(2025, 1, 20).unwrap(),
                    ratio: dec!(4),
                },
            ]
        );
    }

    #[test]
    fn orders_by_local_date_then_timestamp_then_id() {
        let mut late = activity("b", "a1", "DEPOSIT", "2025-01-02T03:30:00Z");
        late.id = "b".into();
        let early = activity("a", "a1", "DEPOSIT", "2025-01-02T23:30:00Z");
        let facts = facts(vec![early, late], chrono_tz::America::Toronto);
        let normalized = normalize(facts).unwrap();
        let dates: Vec<_> = normalized
            .facts
            .activities
            .iter()
            .map(|a| (a.id.as_str().to_string(), a.date))
            .collect();
        assert_eq!(dates[0].1, NaiveDate::from_ymd_opt(2025, 1, 1).unwrap());
        assert_eq!(dates[0].0, "b");
        assert_eq!(dates[1].1, NaiveDate::from_ymd_opt(2025, 1, 2).unwrap());
    }

    #[test]
    fn rejects_duplicate_ids_and_drops_non_posted() {
        let mut draft = activity("d", "a1", "DEPOSIT", "2025-01-03T10:00:00Z");
        draft.status = "DRAFT".into();
        let normalized = normalize(facts(
            vec![
                activity("x", "a1", "DEPOSIT", "2025-01-02T10:00:00Z"),
                draft,
            ],
            chrono_tz::UTC,
        ))
        .unwrap();
        assert_eq!(normalized.facts.activities.len(), 1);

        let dup = normalize(facts(
            vec![
                activity("x", "a1", "DEPOSIT", "2025-01-02T10:00:00Z"),
                activity("x", "a1", "DEPOSIT", "2025-01-03T10:00:00Z"),
            ],
            chrono_tz::UTC,
        ));
        assert_eq!(
            dup.unwrap_err(),
            EngineError::DuplicateActivityId("x".into())
        );
    }

    #[test]
    fn empty_currency_falls_back_to_account_currency_with_diagnostic() {
        let mut raw = activity("x", "a2", "DEPOSIT", "2025-01-02T10:00:00Z");
        raw.currency = "".into();
        let normalized = normalize(facts(vec![raw], chrono_tz::UTC)).unwrap();
        assert_eq!(normalized.facts.activities[0].currency.as_str(), "CAD");
        assert_eq!(
            normalized.diagnostics[0].code,
            DiagnosticCode::MissingCurrency
        );
    }

    #[test]
    fn pairs_transfers_by_group_and_reports_invalid_groups() {
        let mut out = activity("out", "a1", "TRANSFER_OUT", "2025-01-02T10:00:00Z");
        out.source_group_id = Some("g1".into());
        let mut into = activity("in", "a2", "TRANSFER_IN", "2025-01-02T11:00:00Z");
        into.source_group_id = Some("g1".into());
        let mut lonely = activity("lonely", "a1", "TRANSFER_OUT", "2025-01-03T10:00:00Z");
        lonely.source_group_id = Some("g2".into());
        let normalized = normalize(facts(vec![out, into, lonely], chrono_tz::UTC)).unwrap();
        let pair = normalized
            .facts
            .transfer_pairs
            .pair_for(&ActivityId::from("in"))
            .unwrap();
        assert_eq!(
            pair.counterparty(&ActivityId::from("in")).unwrap().as_str(),
            "a1"
        );
        assert!(normalized
            .facts
            .transfer_pairs
            .pair_for(&ActivityId::from("lonely"))
            .is_none());
        assert!(normalized
            .diagnostics
            .iter()
            .any(|d| d.code == DiagnosticCode::InvalidTransferGroup));
    }

    #[test]
    fn trade_intent_aliases_canonicalize() {
        let mut sell = activity("s", "a1", "SELL", "2025-01-02T10:00:00Z");
        sell.subtype = Some("sell short".into());
        let mut buy = activity("b", "a1", "BUY", "2025-01-02T11:00:00Z");
        buy.subtype = Some("BTC".into());
        let normalized = normalize(facts(vec![sell, buy], chrono_tz::UTC)).unwrap();
        assert_eq!(
            normalized.facts.activities[0].subtype,
            Some(Subtype::PositionOpen)
        );
        assert_eq!(
            normalized.facts.activities[1].subtype,
            Some(Subtype::PositionClose)
        );
    }

    #[test]
    fn cash_placeholder_transfers_are_cash() {
        let mut out = activity("out", "a1", "TRANSFER_OUT", "2025-01-02T10:00:00Z");
        out.asset_id = Some("$CASH-USD".into());
        let normalized = normalize(facts(vec![out], chrono_tz::UTC)).unwrap();
        assert!(normalized.facts.activities[0].asset.is_none());
        assert!(!normalized.facts.activities[0].is_security_transfer);
    }
}
