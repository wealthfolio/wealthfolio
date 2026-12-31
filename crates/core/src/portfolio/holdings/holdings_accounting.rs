use std::collections::VecDeque;
use std::collections::{HashMap, HashSet};

use rust_decimal::Decimal;

use super::holdings_service::{asset_income_amount, gain_pct, refresh_total_return};
use super::{Holding, HoldingType, HoldingsRead, MonetaryValue};
use crate::activities::{
    Activity, NewActivity, ACTIVITY_SUBTYPE_OPTION_ASSIGNMENT, ACTIVITY_SUBTYPE_OPTION_EXERCISE,
    ACTIVITY_SUBTYPE_OPTION_EXPIRY, ACTIVITY_SUBTYPE_RETURN_OF_CAPITAL,
};
use crate::fx::currency::{normalize_amount, normalize_currency_code};
use crate::fx::currency_converter::CurrencyConverter;
use crate::portfolio::snapshot::{AccountStateSnapshot, Position};
use crate::utils::time_utils::{activity_date_in_tz, parse_user_timezone_or_default};

/// Select a recorded book in the requested currency. Minor-unit denomination
/// changes are exact; changing historical FX or relabelling an amount is not.
pub(super) fn recorded(amount: Option<Decimal>, currency: &str, target: &str) -> Option<Decimal> {
    if normalize_currency_code(currency) != normalize_currency_code(target) {
        return None;
    }
    Some(normalize_amount(amount?, currency).0 / normalize_amount(Decimal::ONE, target).0)
}

pub(super) fn snapshot_cost(
    position: &Position,
    snapshot: &AccountStateSnapshot,
    target: &str,
) -> Option<Decimal> {
    // A closed position has no lots to book a cost from; it costs nothing in
    // any currency.
    if position.quantity.is_zero() {
        return Some(Decimal::ZERO);
    }
    recorded(Some(position.total_cost_basis), &position.currency, target)
        .or_else(|| recorded(position.cost_basis_account, &snapshot.currency, target))
        .or_else(|| {
            recorded(
                position.cost_basis_base,
                snapshot.base_currency.as_deref()?,
                target,
            )
        })
}

pub(super) fn translate(
    converter: &CurrencyConverter,
    amount: Decimal,
    from: &str,
    to: &str,
    day: chrono::NaiveDate,
) -> Option<Decimal> {
    let (amount, from) = normalize_amount(amount, from);
    let (factor, to) = normalize_amount(Decimal::ONE, to);
    converter
        .convert_amount(amount, from, to, day)
        .ok()
        .map(|value| value / factor)
}

pub(super) fn realizes(activity: &Activity) -> bool {
    let kind = activity.effective_type();
    let subtype = NewActivity::canonicalize_subtype(activity.subtype.as_deref());
    activity.is_posted()
        && (matches!(kind, "BUY" | "SELL" | "TRANSFER_IN")
            || (kind == "ADJUSTMENT"
                && matches!(
                    subtype.as_deref(),
                    Some(
                        ACTIVITY_SUBTYPE_OPTION_EXPIRY
                            | ACTIVITY_SUBTYPE_OPTION_EXERCISE
                            | ACTIVITY_SUBTYPE_OPTION_ASSIGNMENT
                    )
                ))
            || (matches!(kind, "ADJUSTMENT" | "DIVIDEND")
                && subtype.as_deref() == Some(ACTIVITY_SUBTYPE_RETURN_OF_CAPITAL)))
}

pub(super) fn display_lots(
    read: &HoldingsRead,
    account: &str,
    position: &Position,
) -> Option<VecDeque<crate::portfolio::snapshot::Lot>> {
    let rows: Vec<_> = read
        .lots
        .iter()
        .filter(|lot| {
            lot.account_id == account && lot.asset_id == position.asset_id && !lot.is_closed
        })
        .collect();
    let mut quantity = Decimal::ZERO;
    let mut cost = Decimal::ZERO;
    let mut base_cost = Decimal::ZERO;
    let base_book = read
        .snapshots
        .get(account)
        .and_then(|snapshot| snapshot.base_currency.as_deref())
        .zip(position.cost_basis_base);
    let mut result = VecDeque::new();
    for row in rows {
        if normalize_currency_code(&row.currency) != normalize_currency_code(&position.currency)
            || chrono::NaiveDate::parse_from_str(&row.open_date, "%Y-%m-%d").is_err()
        {
            return None;
        }
        for value in [
            &row.original_quantity,
            &row.original_cost_basis,
            &row.cost_per_unit,
            &row.fee_allocated,
            &row.tax_allocated,
        ] {
            value.parse::<Decimal>().ok()?;
        }
        let split = row
            .split_ratio
            .parse::<Decimal>()
            .ok()
            .filter(|ratio| *ratio > Decimal::ZERO)?;
        quantity += row
            .remaining_quantity
            .parse::<Decimal>()
            .ok()?
            .checked_mul(split)?;
        cost += recorded(
            row.remaining_cost_basis.parse().ok(),
            &row.currency,
            &position.currency,
        )?;
        if let Some((currency, _)) = base_book {
            base_cost += recorded(
                row.remaining_cost_basis_base.parse().ok(),
                &row.base_currency,
                currency,
            )?;
        }
        let mut lot = crate::lots::lot_record_to_snapshot_lot(&position.id, row.clone());
        lot.fx_rate_to_base = lot.fx_rate_to_base.filter(|rate| *rate > Decimal::ZERO);
        lot.fx_rate_to_account = lot.fx_rate_to_account.filter(|rate| *rate > Decimal::ZERO);
        scale_lot(
            &mut lot,
            normalize_amount(Decimal::ONE, &row.currency).0
                / normalize_amount(Decimal::ONE, &position.currency).0,
        );
        result.push_back(lot);
    }
    if crate::portfolio::snapshot::is_quantity_significant(&(quantity - position.quantity))
        || !(cost - position.total_cost_basis)
            .round_dp(crate::constants::DECIMAL_PRECISION)
            .is_zero()
    {
        return None;
    }
    if base_book.is_some_and(|(_, recorded)| {
        !(base_cost - recorded)
            .round_dp(crate::constants::DECIMAL_PRECISION)
            .is_zero()
    }) {
        return None;
    }
    Some(result)
}

pub(super) fn scale_lot(lot: &mut crate::portfolio::snapshot::Lot, factor: Decimal) {
    lot.cost_basis *= factor;
    lot.acquisition_price *= factor;
    lot.acquisition_fees *= factor;
    lot.original_acquisition_fees *= factor;
    lot.original_acquisition_taxes *= factor;
    lot.acquisition_taxes *= factor;
    lot.fx_rate_to_position = lot.fx_rate_to_position.map(|rate| rate * factor);
    lot.fx_rate_to_base = lot.fx_rate_to_base.map(|rate| rate / factor);
    lot.fx_rate_to_account = lot.fx_rate_to_account.map(|rate| rate / factor);
}

#[allow(clippy::too_many_arguments)]
pub(super) fn income_from_activities<'a>(
    activities: impl IntoIterator<Item = &'a Activity>,
    rejected: &HashSet<String>,
    currencies: &HashMap<String, String>,
    base: &str,
    convert: impl Fn(Decimal, &str, &str, chrono::NaiveDate) -> Option<Decimal>,
    timezone: chrono_tz::Tz,
    as_of: chrono::NaiveDate,
) -> HashMap<String, MonetaryValue> {
    let mut result = HashMap::new();
    for activity in activities {
        let day = activity_date_in_tz(activity.activity_date, timezone);
        if !activity.is_posted() || rejected.contains(&activity.id) || day > as_of {
            continue;
        }
        let Some(asset) = activity.asset_id.as_ref() else {
            continue;
        };
        let Some(local) = currencies.get(asset) else {
            continue;
        };
        let Some(amount) = asset_income_amount(activity).filter(|amount| !amount.is_zero()) else {
            continue;
        };
        let value = MonetaryValue::new(
            convert(amount, &activity.currency, local, day),
            convert(amount, &activity.currency, base, day),
        );
        let entry = result
            .entry(asset.clone())
            .or_insert_with(MonetaryValue::zero);
        *entry = entry.add(&value);
    }
    result
}

/// Pre-indexed read-path history so multi-account holdings reads avoid
/// rescanning every activity and disposal for every account and holding.
pub(super) struct HistoryIndex<'a> {
    rejected: HashSet<String>,
    activities_by_account: HashMap<&'a str, Vec<&'a Activity>>,
    disposals_by_account_asset: HashMap<(&'a str, &'a str), Vec<&'a crate::lots::LotDisposal>>,
}

impl<'a> HistoryIndex<'a> {
    pub(super) fn new(read: &'a HoldingsRead) -> Self {
        let rejected: HashSet<String> = read
            .issues
            .iter()
            .filter(|i| i.kind == crate::portfolio::projection::ActivityIssueKind::Rejected)
            .map(|i| i.activity_id.clone())
            .collect();
        let mut activities_by_account: HashMap<&'a str, Vec<&'a Activity>> = HashMap::new();
        for activity in &read.activities {
            activities_by_account
                .entry(activity.account_id.as_str())
                .or_default()
                .push(activity);
        }
        let mut disposals_by_account_asset: HashMap<
            (&'a str, &'a str),
            Vec<&'a crate::lots::LotDisposal>,
        > = HashMap::new();
        for disposal in &read.disposals {
            disposals_by_account_asset
                .entry((disposal.account_id.as_str(), disposal.asset_id.as_str()))
                .or_default()
                .push(disposal);
        }
        Self {
            rejected,
            activities_by_account,
            disposals_by_account_asset,
        }
    }
}

/// Current position basis is already supplied by the snapshot. This function
/// supplies only recorded realized history and income, from the captured read.
pub(super) fn apply_history(
    read: &HoldingsRead,
    index: &HistoryIndex<'_>,
    converter: &CurrencyConverter,
    account_id: &str,
    holdings: &mut [Holding],
) -> crate::Result<()> {
    let timezone = parse_user_timezone_or_default(&read.timezone);
    let account_activities = index
        .activities_by_account
        .get(account_id)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let currencies: HashMap<String, String> = holdings
        .iter()
        .filter_map(|h| {
            h.instrument
                .as_ref()
                .map(|i| (i.id.clone(), h.local_currency.clone()))
        })
        .collect();
    let base = holdings
        .first()
        .map(|h| h.base_currency.as_str())
        .unwrap_or(&read.base_currency);
    let incomes = income_from_activities(
        account_activities.iter().copied(),
        &index.rejected,
        &currencies,
        base,
        |amount, from, to, day| translate(converter, amount, from, to, day),
        timezone,
        read.day,
    );
    let trades: HashSet<&str> = account_activities
        .iter()
        .copied()
        .filter(|a| realizes(a))
        .filter(|a| {
            activity_date_in_tz(a.activity_date, timezone) <= read.day
                && !index.rejected.contains(a.id.as_str())
        })
        .map(|a| a.id.as_str())
        .collect();
    for holding in holdings {
        if holding.holding_type == HoldingType::Cash {
            holding.income = Some(MonetaryValue::zero());
            holding.return_basis = holding.cost_basis.clone();
            holding.gross_cost_basis = holding.cost_basis.as_ref().map(MonetaryValue::abs);
            holding.gross_return_basis = holding.gross_cost_basis.clone();
            refresh_total_return(holding);
            continue;
        }
        let Some(asset_id) = holding.instrument.as_ref().map(|i| i.id.as_str()) else {
            continue;
        };
        let mut realized = MonetaryValue::zero();
        let mut disposed = MonetaryValue::zero();
        let mut gross_disposed = MonetaryValue::zero();
        let mut has_disposals = false;
        let asset_disposals = index
            .disposals_by_account_asset
            .get(&(account_id, asset_id))
            .map(Vec::as_slice)
            .unwrap_or_default();
        for disposal in asset_disposals
            .iter()
            .copied()
            .filter(|d| trades.contains(d.disposal_activity_id.as_str()))
        {
            has_disposals = true;
            let local_profit = disposal.realized_pnl.parse().ok();
            let local_cost = disposal.cost_basis.parse().ok();
            let base_profit = (disposal.proceeds_base_known == Some(true)
                && disposal.cost_basis_base_known == Some(true))
            .then(|| disposal.realized_pnl_base.parse().ok())
            .flatten();
            let base_cost = (disposal.cost_basis_base_known == Some(true))
                .then(|| disposal.cost_basis_base.parse().ok())
                .flatten();
            let select = |local, base, target: &str| {
                recorded(local, &disposal.currency, target)
                    .or_else(|| recorded(base, &disposal.base_currency, target))
            };
            realized = realized.add(&MonetaryValue::new(
                select(local_profit, base_profit, &holding.local_currency),
                select(local_profit, base_profit, &holding.base_currency),
            ));
            let cost = MonetaryValue::new(
                select(local_cost, base_cost, &holding.local_currency),
                select(local_cost, base_cost, &holding.base_currency),
            );
            disposed = disposed.add(&cost);
            gross_disposed = gross_disposed.add(&cost.abs());
        }
        // An observed cost does not establish a sales history. Retained,
        // compatible recorded sales remain useful, without overriding its basis.
        if holding.translate_observed_basis && !has_disposals {
            realized = MonetaryValue::unavailable();
            disposed = MonetaryValue::unavailable();
            gross_disposed = MonetaryValue::unavailable();
        }
        holding.realized_gain_pct = gain_pct(realized.local, gross_disposed.local);
        holding.realized_gain = Some(realized.clone());
        let open_cost = holding
            .cost_basis
            .clone()
            .unwrap_or_else(MonetaryValue::unavailable);
        holding.return_basis = Some(open_cost.add(&disposed));
        // One account holds one side at a time, but its sales and covers can
        // be of either side.
        holding.gross_cost_basis = Some(open_cost.abs());
        holding.gross_return_basis = Some(open_cost.abs().add(&gross_disposed));
        let unrealized = if holding.is_closed {
            MonetaryValue::zero()
        } else {
            holding
                .unrealized_gain
                .clone()
                .unwrap_or_else(MonetaryValue::unavailable)
        };
        holding.total_gain = Some(unrealized.add(&realized));
        let income = incomes
            .get(asset_id)
            .cloned()
            .unwrap_or_else(MonetaryValue::zero);
        holding.income = Some(income);
        refresh_total_return(holding);
    }
    Ok(())
}
