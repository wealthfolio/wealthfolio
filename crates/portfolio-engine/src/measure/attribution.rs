use std::collections::{HashMap, HashSet};

use chrono::NaiveDate;
use rust_decimal::Decimal;

use crate::arith;
use crate::model::*;
use crate::value::Window;

use super::{
    push_residual_diagnostic, refresh_quality_status, refresh_summary, total_value_delta,
    unreconciled_delta, Baseline, Effect, EffectSet, MeasureInputs, Seed,
};

pub(super) fn finalize_attribution(
    inputs: &MeasureInputs<'_>,
    result: &mut PerformanceResult,
    scope: &[AccountId],
    history: &[DailyValuation],
    baseline: Baseline,
    opening: super::Opening,
    seed: Seed,
) {
    let mut effects = base_effects(result, seed.include_base_market_movement);
    effects.extend(seed.effects);
    let mut warnings = seed.warnings;

    // Cash revaluation survives a scoped investment seed replacing the base
    // market movement. Conversions' execution differences are separate from
    // holding FX and count once, including same-account pairs on direct reads.
    let cash_fx = cash_fx_attribution(inputs, result, scope);
    effects.extend(cash_fx.effects);
    warnings.extend(cash_fx.warnings);
    let index = TransferIndex::new(inputs);
    let transfers = transfer_pair_effects(inputs, result, scope, baseline, &index);
    effects.extend(transfers.effects);
    warnings.extend(transfers.warnings);

    let activity = activity_effects(inputs, result, scope, baseline);
    effects.extend(activity.effects);
    warnings.extend(activity.warnings);

    let disposals = period_disposals(inputs, result, scope, baseline);
    let transfer = transfer_market_movement(inputs, result, scope, baseline, &disposals, &index);
    let priced_transfer = transfer.is_some();
    effects.extend(transfer);
    let realized = realized_effects(inputs, &disposals);
    effects.extend(realized.effects);
    warnings.extend(realized.warnings);

    let charges = trade_charge_effects(inputs, result, scope, baseline, &disposals, &index);
    effects.extend(charges.effects);
    warnings.extend(charges.warnings);

    result.attribution = attribution_from_effects(&effects);
    result.data_quality.warnings.extend(warnings);
    if result.coverage_unavailable {
        gate_breakdown(result);
    } else {
        recompute_residual(result, history, baseline);
    }
    refresh_summary(result);
    if result.summary.amount.is_none() || result.amounts.flows != FlowKnowledge::Confirmed {
        return;
    }
    // A funded return can start after the first income, and a synthetic
    // opening close can exclude first-day book movement. The inception
    // headline still spans the full history and its actual external flows.
    if !transfers.complete && baseline == Baseline::Inception {
        if let Some(end) = result.amounts.end_value {
            let a = &result.attribution;
            result.summary.amount = Some(end - a.contributions + a.distributions);
        }
    } else if (priced_transfer || !transfers.complete)
        && !(baseline == Baseline::Inception && opening == super::Opening::Close)
        && result.amounts.start_date.is_none()
    {
        result.summary.amount = result.amounts.gain.or(result.summary.amount);
    }
}

fn cash_fx_attribution(
    inputs: &MeasureInputs<'_>,
    result: &PerformanceResult,
    scope: &[AccountId],
) -> EffectSet {
    let (Some(start), Some(end)) = (result.period_start, result.period_end) else {
        return EffectSet::default();
    };
    let mut set = EffectSet::default();
    let mut total = Decimal::ZERO;
    // Keep known daily FX when another day is unavailable. The warning marks
    // the result Partial; completeness is not used to substitute a fallback
    // here, unlike the scoped investment seed.
    for account in scope {
        let mut warned = false;
        for day in inputs
            .cash_fx
            .as_ref()
            .and_then(|fx| fx.get(account))
            .into_iter()
            .flatten()
            .filter(|day| day.date > start && day.date <= end)
        {
            match day.amount {
                Some(amount) => total += amount,
                None if !warned => {
                    set.warnings.push(QualityNote::CashFxUnavailable {
                        account: account.as_str().to_string(),
                        date: day.date,
                    });
                    warned = true;
                }
                None => {}
            }
        }
    }
    if !total.is_zero() {
        set.effects.push(Effect {
            fx_effect: total,
            ..Effect::default()
        });
    }
    set
}

/// With an UNAVAILABLE period endpoint the P&L has no value to break down:
/// only the flows (contributions, distributions) are known, every
/// value-derived component is reported as zero alongside the coverage
/// reason, and no residual is computed against a partial delta.
pub(super) fn gate_breakdown(result: &mut PerformanceResult) {
    result.attribution = Attribution {
        contributions: result.attribution.contributions,
        distributions: result.attribution.distributions,
        ..Attribution::default()
    };
}

fn base_effects(result: &PerformanceResult, include_market_movement: bool) -> Vec<Effect> {
    let attribution = &result.attribution;
    let mut effects = Vec::new();
    if !attribution.contributions.is_zero() {
        effects.push(Effect {
            external_flow: attribution.contributions,
            ..Effect::default()
        });
    }
    if !attribution.distributions.is_zero() {
        effects.push(Effect {
            external_flow: -attribution.distributions,
            ..Effect::default()
        });
    }
    if include_market_movement
        && (!attribution.unrealized_pnl_change.is_zero() || !attribution.fx_effect.is_zero())
    {
        effects.push(Effect {
            unrealized: attribution.unrealized_pnl_change,
            fx_effect: attribution.fx_effect,
            ..Effect::default()
        });
    }
    effects
}

fn attribution_from_effects(effects: &[Effect]) -> Attribution {
    let mut a = Attribution::default();
    for effect in effects {
        if effect.external_flow.is_sign_positive() {
            a.contributions += effect.external_flow;
        } else if effect.external_flow.is_sign_negative() {
            a.distributions += effect.external_flow.abs();
        }
        a.income += effect.income;
        a.realized_pnl += effect.realized_pnl;
        a.unrealized_pnl_change += effect.unrealized;
        a.fx_effect += effect.fx_effect;
        a.fees += effect.fee;
        a.taxes += effect.tax;
    }
    let r = |v: Decimal| v.round_dp(STORED_PRECISION);
    Attribution {
        contributions: r(a.contributions),
        distributions: r(a.distributions),
        income: r(a.income),
        realized_pnl: r(a.realized_pnl),
        unrealized_pnl_change: r(a.unrealized_pnl_change),
        fx_effect: r(a.fx_effect),
        fees: r(a.fees),
        taxes: r(a.taxes),
        residual: Decimal::ZERO,
    }
}

fn recompute_residual(
    result: &mut PerformanceResult,
    history: &[DailyValuation],
    baseline: Baseline,
) {
    let (Some(start), Some(end)) = (history.first(), history.last()) else {
        return;
    };
    let end_value = end.total_value_base;
    let delta_total_value = total_value_delta(start, end, baseline);
    result.attribution.residual = Decimal::ZERO;
    let unreconciled = unreconciled_delta(delta_total_value, &result.attribution);
    push_residual_diagnostic(
        &mut result.data_quality,
        unreconciled,
        delta_total_value,
        end_value,
    );
    refresh_quality_status(&mut result.data_quality);
}

/// The days whose events a window attributes. Against a period-start
/// baseline the start row already holds that day's activity, so counting
/// starts the day after; against an inception baseline the delta runs from
/// zero, so the first day's fees, income and trades count too.
#[derive(Debug, Clone, Copy)]
struct Period {
    start: NaiveDate,
    end: NaiveDate,
    includes_start: bool,
}

impl Period {
    fn of(result: &PerformanceResult, baseline: Baseline) -> Option<Self> {
        Some(Self {
            start: result.period_start?,
            end: result.period_end?,
            includes_start: baseline == Baseline::Inception,
        })
    }

    fn contains(self, date: NaiveDate) -> bool {
        let after_start = if self.includes_start {
            date >= self.start
        } else {
            date > self.start
        };
        after_start && date <= self.end
    }
}

/// Income, fees and taxes of the period's events, as `compile` decided them
/// (`EconomicEvent::attribution`), priced in base on the event date.
fn activity_effects(
    inputs: &MeasureInputs<'_>,
    result: &PerformanceResult,
    scope: &[AccountId],
    baseline: Baseline,
) -> EffectSet {
    let Some(period) = Period::of(result, baseline) else {
        return EffectSet::default();
    };
    let mut set = EffectSet::default();
    for event in inputs
        .effects
        .events
        .iter()
        .filter(|e| scope.contains(&e.account) && period.contains(e.date))
    {
        let mut effect = Effect::default();
        let mut has_effect = false;
        for (component, priced, slot) in [
            (Component::Income, event.income, &mut effect.income),
            (Component::Fee, event.fee, &mut effect.fee),
            (Component::Tax, event.tax, &mut effect.tax),
        ] {
            if priced.is_some_and(|amount| amount.is_zero()) {
                continue;
            }
            match priced {
                Some(amount) => {
                    *slot = amount;
                    has_effect = true;
                }
                None => set.warnings.push(QualityNote::AttributionSkipped {
                    component,
                    activity: event.source.as_str().to_string(),
                }),
            }
        }
        if has_effect {
            set.effects.push(effect);
        }
    }
    set
}

/// Disposals of the period whose disposing event realizes (a trade, an
/// option's expiry, units a transfer delivered into a short, or a return of
/// capital, rules R7.4) and is dated inside the period. The previous
/// calculator kept trades only, which left out the P&L of an expiry or a
/// transfer cover.
fn period_disposals<'a>(
    inputs: &'a MeasureInputs<'a>,
    result: &PerformanceResult,
    scope: &[AccountId],
    baseline: Baseline,
) -> Vec<&'a LotDisposal> {
    let Some(period) = Period::of(result, baseline) else {
        return Vec::new();
    };
    let realizing: HashSet<&str> = inputs
        .effects
        .events
        .iter()
        .filter(|e| e.realizes && scope.contains(&e.account) && period.contains(e.date))
        .map(|e| e.id.as_str())
        .collect();
    inputs
        .disposals
        .iter()
        .filter(|d| scope.contains(&d.account) && period.contains(d.date))
        .filter(|d| realizing.contains(d.event.as_str()))
        .collect()
}

/// Lookup only. Keep each group in input order so matching, allocation
/// and rounding follow the same order as the underlying rows.
#[derive(Default)]
struct TransferIndex<'a> {
    legs: HashMap<&'a ActivityId, Vec<&'a EventEffect>>,
    incoming: HashMap<&'a ActivityId, Vec<&'a PairEffect>>,
    opened: HashMap<&'a ActivityId, Vec<&'a LotRecord>>,
    disposed: HashMap<(&'a AccountId, &'a str), Vec<&'a LotDisposal>>,
}

impl<'a> TransferIndex<'a> {
    fn new(inputs: &'a MeasureInputs<'_>) -> Self {
        let mut index = Self {
            legs: crate::value::pair_events(&inputs.effects),
            ..Self::default()
        };
        for pair in &inputs.effects.pairs {
            index
                .incoming
                .entry(&pair.transfer_in)
                .or_default()
                .push(pair);
            if pair.security {
                index.opened.entry(&pair.transfer_in).or_default();
            }
            index
                .disposed
                .entry((&pair.out_account, pair.transfer_out.as_str()))
                .or_default();
        }
        // A priced boundary leg can be unpaired. An internal delivery
        // can also close an opposite position, even when unpriced.
        for event in &inputs.effects.events {
            if index.opened.contains_key(&event.source)
                || event
                    .flow
                    .is_some_and(|f| f.source == FlowSource::QuoteDerivedMarketValue)
            {
                index.opened.entry(&event.source).or_default();
                index
                    .disposed
                    .entry((&event.account, event.id.as_str()))
                    .or_default();
            }
        }
        if index.opened.is_empty() {
            return index;
        }
        for lot in inputs.lots {
            if let Some(rows) = lot
                .open_activity
                .as_ref()
                .and_then(|id| index.opened.get_mut(id))
            {
                rows.push(lot);
            }
        }
        for disposal in inputs.disposals {
            if let Some(rows) = index
                .disposed
                .get_mut(&(&disposal.account, disposal.event.as_str()))
            {
                rows.push(disposal);
            }
        }
        index
    }

    fn lots(&self, source: &ActivityId) -> impl Iterator<Item = &'a LotRecord> + Clone + '_ {
        self.opened.get(source).into_iter().flatten().copied()
    }

    /// Lots opened by this delivery, in units at the instant of arrival.
    fn delivered_lots<'b>(
        &'b self,
        inputs: &'b MeasureInputs<'b>,
        event: &'b EventEffect,
    ) -> impl Iterator<Item = (&'a LotRecord, Decimal)> + Clone + 'b {
        self.lots(&event.source)
            .filter(|lot| lot.account == event.account)
            .filter_map(|lot| Some((lot, lot_units_on(inputs, lot, event.date, &event.id)?)))
    }

    fn disposals<'b>(
        &'b self,
        account: &'b AccountId,
        event: &'b str,
    ) -> impl Iterator<Item = &'a LotDisposal> + Clone + 'b {
        self.disposed
            .get(&(account, event))
            .into_iter()
            .flatten()
            .copied()
    }
}

fn has_scoped_counterparty(event: &EventEffect, scope: &[AccountId]) -> bool {
    matches!(&event.boundary, Boundary::Internal { counterparty } if scope.contains(counterparty))
}

fn priced_delivery(
    index: &TransferIndex<'_>,
    event: &EventEffect,
    scope: &[AccountId],
) -> Option<PricedFlow> {
    let flow = event.flow?;
    if flow.source != FlowSource::QuoteDerivedMarketValue
        || flow.units.is_zero()
        || !scope.contains(&event.account)
    {
        return None;
    }
    if !has_scoped_counterparty(event, scope) {
        return Some(flow);
    }
    if !event.realizes {
        return None;
    }
    let pair = index
        .incoming
        .get(&event.source)?
        .iter()
        .find(|p| p.security)?;
    let sent = index.legs.get(&pair.transfer_out)?.first()?.flow?;
    crate::value::delivery_shortfall(flow, sent)
}

/// The original lot size in units of the transfer or disposal day. A lot
/// stops accumulating splits when it closes, even on a historical read.
fn lot_units_on(
    inputs: &MeasureInputs<'_>,
    lot: &LotRecord,
    day: NaiveDate,
    event: &EventId,
) -> Option<Decimal> {
    let mut later = Decimal::ONE;
    // Effects retain ledger order, including the split-first tie break.
    // Only events on the same day need an order comparison.
    let index = |id: &EventId| inputs.effects.events.iter().position(|e| &e.id == id);
    for (id, split) in inputs.lot_splits.get(&lot.account).into_iter().flatten() {
        let date = split.split_date;
        if split.asset != lot.asset
            || date <= lot.open_date
            || date < day
            || date > lot.close_date.unwrap_or(inputs.effects.range.end)
        {
            continue;
        }
        if date == day && index(id)? <= index(event)? {
            continue;
        }
        if lot.close_date == Some(date) {
            if let Some(close) = &lot.close_event {
                if index(id)? > index(close)? {
                    continue;
                }
            }
        }
        later = arith::mul(later, split.ratio)?;
    }
    arith::mul(
        lot.original_quantity.abs(),
        arith::div(lot.split_ratio, later)?,
    )
}

struct LotMove<'a> {
    from: &'a LotDisposal,
    // No lot opens when all incoming shares go toward a cover.
    to: Option<&'a LotRecord>,
    held: Decimal,
}

/// Projection numbers the disposals and received lots in the same order.
/// Stored rows can come back in any order. Only carry an unambiguous match.
fn internal_lot_moves<'a>(
    index: &TransferIndex<'a>,
    inputs: &'a MeasureInputs<'_>,
    event: &EventEffect,
    scope: &[AccountId],
) -> Option<Vec<LotMove<'a>>> {
    if !event.realizes || !matches!(event.boundary, Boundary::Internal { .. }) {
        return None;
    }
    let pair =
        index.incoming.get(&event.source)?.iter().find(|p| {
            p.security && scope.contains(&p.in_account) && scope.contains(&p.out_account)
        })?;
    let sent = index.disposals(&pair.out_account, pair.transfer_out.as_str());
    let mut received: HashMap<_, _> = index
        .lots(&pair.transfer_in)
        .filter(|l| l.account == pair.in_account)
        .map(|lot| (lot.id.as_str(), lot))
        .collect();
    let count = received.len();
    let mut moves = Vec::with_capacity(count);
    let mut covered = Decimal::ZERO;
    for from in sent {
        let index = if count <= 1 {
            0
        } else {
            from.id.rsplit_once(':')?.1.parse().ok()?
        };
        let id = crate::project::transferred_lot_id(event.id.as_str(), index, count);
        let (to, held) = if count == 0 {
            (None, Decimal::ZERO)
        } else {
            let to = received.remove(id.as_str())?;
            (Some(to), lot_units_on(inputs, to, event.date, &event.id)?)
        };
        if held > from.quantity.abs() {
            return None;
        }
        covered += from.quantity.abs() - held;
        moves.push(LotMove { from, to, held });
    }
    // A missing lot alone is not evidence of a cover. Check the actual
    // reduction of the opposite position on the receiving leg.
    if !covered.is_zero() {
        let closed: Decimal = index
            .disposals(&event.account, event.id.as_str())
            .map(|d| d.quantity.abs())
            .sum();
        if covered != closed {
            return None;
        }
    }
    received.is_empty().then_some(moves)
}

/// Carry both parts across sales, even if price and FX offset in base.
#[derive(Clone, Copy)]
struct TransferGap {
    base: Decimal,
    // Preserve the price gap in lot currency across intervening base accounts.
    local: Option<Decimal>,
    price: Decimal,
}

impl TransferGap {
    fn realize(self, movement: &mut Effect) {
        movement.realized_pnl += self.base;
        movement.unrealized -= self.price;
        movement.fx_effect -= self.base - self.price;
    }
}

/// Match unrealized_components: compare the cost and delivery value in
/// account currency, then translate that price change at the period end.
/// A basis in another currency cannot be used as an account-currency cost.
fn transfer_price_change(
    inputs: &MeasureInputs<'_>,
    event: &EventEffect,
    end: NaiveDate,
    market: Decimal,
    basis: Decimal,
    currency: &Currency,
) -> Option<Decimal> {
    let days = &inputs.series.get(&event.account)?.days;
    let delivery = days.binary_search_by_key(&event.date, |d| d.date).ok()?;
    let rate = days[delivery].fx_rate_to_base.round_dp(STORED_PRECISION);
    if rate <= Decimal::ZERO {
        return None;
    }
    let local = arith::div(market, rate)?;
    price_in_base(inputs, &event.account, end, local - basis, currency)
}

fn price_in_base(
    inputs: &MeasureInputs<'_>,
    account: &AccountId,
    end: NaiveDate,
    local: Decimal,
    currency: &Currency,
) -> Option<Decimal> {
    let series = inputs.series.get(account)?;
    if inputs.account_is_base(account) || &series.currency != currency {
        return None;
    }
    let days = &series.days;
    let last = days[..days.partition_point(|d| d.date <= end)].last()?;
    let rate = last.fx_rate_to_base.round_dp(STORED_PRECISION);
    if rate <= Decimal::ZERO {
        return None;
    }
    arith::mul(local, rate)
}

/// A quoted security crossing the reporting boundary moves at market for
/// performance. The lots and their disposals still carry acquisition cost.
/// Only the account's own leg is needed, even for a single-account read.
fn transfer_market_movement(
    inputs: &MeasureInputs<'_>,
    result: &PerformanceResult,
    scope: &[AccountId],
    baseline: Baseline,
    disposals: &[&LotDisposal],
    index: &TransferIndex<'_>,
) -> Option<Effect> {
    if result.is_holdings_mode {
        return None;
    }
    let mut movement = Effect::default();
    let period = Period::of(result, baseline)?;
    let mut priced = false;
    let mut gaps = HashMap::new();
    let share = |lot: &LotRecord, gap: TransferGap, d: &LotDisposal, quantity: Decimal| {
        let units = lot_units_on(inputs, lot, d.date, &d.event)?;
        Some(TransferGap {
            base: arith::proportional(gap.base, quantity, units)?,
            price: arith::proportional(gap.price, quantity, units)?,
            local: gap
                .local
                .and_then(|v| arith::proportional(v, quantity, units)),
        })
    };
    for event in inputs
        .effects
        .events
        .iter()
        .filter(|e| e.date <= period.end)
    {
        let Some(flow) = priced_delivery(index, event, scope) else {
            if gaps.is_empty() || scope.len() == 1 {
                continue;
            }
            let Some(moves) = internal_lot_moves(index, inputs, event, scope) else {
                continue;
            };
            for LotMove { from, to, held } in moves {
                let Some(&(lot, gap)) = gaps.get(&(&from.account, from.lot_id.as_str())) else {
                    continue;
                };
                let covered = from.quantity.abs() - held;
                if !covered.is_zero() && period.contains(event.date) {
                    if let Some(closed) = share(lot, gap, from, covered) {
                        closed.realize(&mut movement);
                        priced = true;
                    }
                }
                let Some(to) = to else { continue };
                let Some(mut carried) = share(lot, gap, from, held) else {
                    continue;
                };
                // With no quote currency, staged_lots_in converts the lot
                // at acquisition FX. Carry the local gap in those same units.
                if lot.currency != to.currency {
                    carried.local = carried.local.and_then(|gap| {
                        let rate = arith::div(lot.fx_rate_to_base, to.fx_rate_to_base)?;
                        arith::mul(gap, rate)
                    });
                }
                // Match the destination's unrealized components, retaining
                // the entry price even when only part of the lot moves on.
                let target = if inputs.account_is_base(&to.account) {
                    carried.base
                } else {
                    carried
                        .local
                        .and_then(|local| {
                            price_in_base(inputs, &to.account, period.end, local, &to.currency)
                        })
                        .unwrap_or(carried.price)
                };
                if period.contains(event.date) {
                    movement.unrealized += target - carried.price;
                    movement.fx_effect -= target - carried.price;
                }
                carried.price = target;
                gaps.insert((&to.account, to.id.as_str()), (to, carried));
            }
            continue;
        };
        let in_period = period.contains(event.date);
        priced |= in_period;
        // For shorts the flow direction reverses. Only arrivals can
        // realize P&L (by closing an opposite position).
        let market = if flow.outflow {
            -flow.amount
        } else {
            flow.amount
        };
        let leg = index.disposals(&event.account, event.id.as_str());
        if !event.realizes {
            if in_period {
                // All slices of the outgoing leg belong to the same position.
                let mut base = -market;
                let mut cost = Decimal::ZERO;
                let mut currency = None;
                for d in leg {
                    base -= d.cost_basis_base;
                    cost += d.cost_basis;
                    currency = Some(&d.currency);
                }
                let price = currency
                    .and_then(|ccy| {
                        transfer_price_change(inputs, event, period.end, -market, cost, ccy)
                    })
                    .unwrap_or(base);
                movement.unrealized += price;
                movement.fx_effect += base - price;
            }
            continue;
        }

        let mut opened = market;
        let mut lots: Vec<_> = index.delivered_lots(inputs, event).collect();
        // Only the shortfall crosses the scope. Projection appends it
        // last, after the carried lots, then removes any immediate cover.
        let shortfall = has_scoped_counterparty(event, scope);
        if shortfall {
            let count = lots.len();
            let id = crate::project::transferred_lot_id(
                event.id.as_str(),
                count.saturating_sub(1),
                count,
            );
            let covered: Decimal = leg.clone().map(|d| d.quantity.abs()).sum();
            if !covered.is_zero() {
                let pair = index.incoming.get(&event.source)?.first()?;
                let sent: Decimal = index
                    .disposals(&pair.out_account, pair.transfer_out.as_str())
                    .map(|d| d.cost_basis_base)
                    .sum();
                // The delivery's book cost is what remained open plus
                // what closed the opposite position (signed proceeds).
                let remaining: Decimal = lots.iter().map(|(l, _)| l.original_cost_basis_base).sum();
                let fee = if lots.is_empty() {
                    Decimal::ZERO
                } else {
                    event.fee.unwrap_or_default()
                };
                let extra = remaining - fee - leg.map(|d| d.proceeds_base).sum::<Decimal>() - sent;
                let method = inputs.effects.account(&event.account)?.cost_basis_method;
                lots.retain(|(lot, units)| {
                    if lot.id != id || lot.open_date != event.date {
                        return false;
                    }
                    // With same-day purchases the last surviving lot can
                    // be carried. LIFO takes the shortfall first. HIFO
                    // leaves a cheaper lot if it used up the shortfall.
                    match method {
                        CostBasisMethod::Lifo => covered < flow.units,
                        CostBasisMethod::Hifo => {
                            arith::proportional(extra.abs(), *units, flow.units).is_some_and(
                                |cost| {
                                    cost.round_dp(STORED_PRECISION)
                                        <= lot.original_cost_basis_base.abs()
                                            + Decimal::new(1, STORED_PRECISION)
                                },
                            )
                        }
                        _ => true,
                    }
                });
                let mut realized = extra - market;
                if let Some((lot, units)) = lots.first() {
                    opened = arith::proportional(market, *units, flow.units)?;
                    realized -= lot.original_cost_basis_base - lot.fee_allocated_base - opened;
                }
                if in_period {
                    movement.realized_pnl += realized;
                }
            } else {
                lots.retain(|(lot, _)| lot.id == id);
            }
        } else {
            // An external delivery uses the quote for the entire cover.
            for cover in leg {
                let share = arith::proportional(market, cover.quantity.abs(), flow.units.abs())?;
                opened -= share;
                if in_period {
                    movement.realized_pnl += -share - cover.proceeds_base;
                }
            }
        }
        let total: Decimal = lots.iter().map(|(_, units)| *units).sum();
        for (lot, units) in lots {
            if lot.fx_rate_to_base.is_zero() && !lot.original_cost_basis.is_zero() {
                continue;
            }
            let Some(value) = arith::proportional(opened, units, total) else {
                continue;
            };
            // For an internal shortfall the new lot has only the delivery
            // fee. Its gross-up belongs to trade_charge_effects exactly once.
            let (basis, local) = if shortfall {
                (
                    lot.original_cost_basis_base - lot.fee_allocated_base,
                    lot.original_cost_basis - lot.fee_allocated,
                )
            } else {
                (lot.original_cost_basis_base, lot.original_cost_basis)
            };
            let base = basis - value;
            let price =
                transfer_price_change(inputs, event, period.end, value, local, &lot.currency)
                    .map_or(base, |gain| -gain);
            if in_period {
                movement.unrealized += price;
                movement.fx_effect += base - price;
            }
            let local = inputs
                .transfer_fx
                .get(&event.id)
                .and_then(|rate| arith::div(value, rate.round_dp(STORED_PRECISION)))
                .map(|entry| local - entry);
            if !base.is_zero() || !price.is_zero() || local.is_some_and(|v| !v.is_zero()) {
                gaps.insert(
                    (&lot.account, lot.id.as_str()),
                    (lot, TransferGap { base, price, local }),
                );
            }
        }
    }
    // A sale reclassifies only its own slice, including when the shares
    // arrived before the selected period.
    for sale in disposals {
        if let Some(&(lot, gap)) = gaps.get(&(&sale.account, sale.lot_id.as_str())) {
            if let Some(sold) = share(lot, gap, sale, sale.quantity.abs()) {
                // Price and FX can cancel in base currency. The sale still
                // releases both parts of a pre-period delivery.
                priced = true;
                sold.realize(&mut movement);
            }
        }
    }
    priced.then_some(movement)
}

fn realized_effects(inputs: &MeasureInputs<'_>, disposals: &[&LotDisposal]) -> EffectSet {
    let base = inputs.base().as_str();
    // Adjustments can legitimately exhaust foreign book cost while local
    // cost remains. The lot's acquisition FX distinguishes that known zero
    // from a disposal whose original basis never converted.
    let known_acquisition: HashSet<_> = inputs
        .lots
        .iter()
        .filter(|lot| lot.fx_rate_to_base > Decimal::ZERO)
        .map(|lot| (&lot.account, lot.id.as_str()))
        .collect();
    let mut set = EffectSet::default();
    for disposal in disposals {
        let foreign = !disposal.currency.as_str().eq_ignore_ascii_case(base);
        if foreign && disposal.fx_rate_to_base <= Decimal::ZERO {
            set.warnings.push(QualityNote::RealizedSkipped {
                disposal: disposal.id.clone(),
            });
            continue;
        }
        let sign_mismatch = (disposal.cost_basis.is_sign_positive()
            && disposal.cost_basis_base.is_sign_negative())
            || (disposal.cost_basis.is_sign_negative()
                && disposal.cost_basis_base.is_sign_positive());
        if foreign
            && !disposal.cost_basis.is_zero()
            && ((disposal.cost_basis_base.is_zero()
                && !known_acquisition.contains(&(&disposal.account, disposal.lot_id.as_str())))
                || (!disposal.cost_basis_base.is_zero() && sign_mismatch))
        {
            set.warnings
                .push(QualityNote::RealizedSkippedAcquisitionFx {
                    disposal: disposal.id.clone(),
                });
            continue;
        }
        let realized_pnl = inputs
            .settlements
            .get(&disposal.event)
            .and_then(|&(cash, units)| arith::proportional(cash, disposal.quantity.abs(), units))
            .map_or(disposal.realized_pnl_base, |proceeds| {
                proceeds - disposal.cost_basis_base
            });
        if realized_pnl.is_zero() {
            continue;
        }
        set.effects.push(Effect {
            realized_pnl,
            ..Effect::default()
        });
    }
    set
}

/// Count only charges incurred in this window. Older units still dilute
/// each sale's share. A later purchase cannot affect an earlier sale.
fn pool_charges(
    inputs: &MeasureInputs<'_>,
    scope: &[AccountId],
    period: Period,
) -> (Decimal, Decimal) {
    use super::PoolChange;
    let mut total = Decimal::ZERO;
    let mut realized = Decimal::ZERO;
    for ((account, _), changes) in &inputs.pools {
        if !scope.contains(account) {
            continue;
        }
        let mut units = Decimal::ZERO;
        let mut charges = Decimal::ZERO;
        let mut today = Decimal::ZERO;
        let mut last = None;
        for &(date, ref change) in changes {
            if date > period.end {
                break;
            }
            if last != Some(date) {
                today = Decimal::ZERO;
                last = Some(date);
            }
            match *change {
                PoolChange::Buy {
                    units: bought,
                    charge,
                } => {
                    units += bought;
                    today += bought;
                    if period.contains(date) {
                        total += charge;
                        charges += charge;
                    }
                }
                PoolChange::Split(ratio) => {
                    // Splits apply only to units acquired before the split day.
                    units = arith::mul(units - today, ratio).unwrap_or_default() + today;
                }
                PoolChange::Remove {
                    units: sold,
                    realizes,
                } if units > Decimal::ZERO => {
                    let sold = sold.min(units);
                    let share = arith::proportional(charges, sold, units).unwrap_or_default();
                    today -= arith::proportional(today, sold, units).unwrap_or_default();
                    units -= sold;
                    charges -= share;
                    if realizes {
                        realized += share;
                    }
                }
                PoolChange::Remove { .. } => {}
            }
        }
    }
    (total, realized)
}

/// Legacy `collect_trade_charge_pnl_gross_up_event_effects`: trade charges
/// capitalized into lots are re-expressed as realized/unrealized P&L so
/// reported fees reconcile with value changes.
fn trade_charge_effects(
    inputs: &MeasureInputs<'_>,
    result: &PerformanceResult,
    scope: &[AccountId],
    baseline: Baseline,
    disposals: &[&LotDisposal],
    index: &TransferIndex<'_>,
) -> EffectSet {
    let Some(period) = Period::of(result, baseline) else {
        return EffectSet::default();
    };
    struct Charge {
        charge: Decimal,
        quantity: Decimal,
    }
    let mut charge_by_activity: HashMap<&str, Charge> = HashMap::new();
    let mut fallback_buy_charge: HashMap<&str, Decimal> = HashMap::new();
    for (event, trade) in inputs
        .effects
        .events
        .iter()
        .filter(|e| scope.contains(&e.account) && period.contains(e.date))
        .filter_map(|e| e.trade_charge.map(|trade| (e, trade)))
    {
        if trade.buy {
            fallback_buy_charge.insert(event.source.as_str(), trade.charge);
        }
        charge_by_activity.insert(
            event.source.as_str(),
            Charge {
                charge: trade.charge,
                quantity: trade.quantity,
            },
        );
    }
    // Only internal delivery fees remain in the scope's lots. At a scope
    // boundary transfer_market_movement already replaces book cost with market.
    let mut delivery_fees = HashMap::new();
    // Lots bought before the window keep their acquisition date on every
    // transfer. Carry only the charges paid inside the window, in ledger order.
    let mut window_fees: HashMap<_, (&LotRecord, Decimal)> = HashMap::new();
    for event in &inputs.effects.events {
        if !event.realizes
            || !period.contains(event.date)
            || !scope.contains(&event.account)
            || !has_scoped_counterparty(event, scope)
        {
            continue;
        }
        if !window_fees.is_empty() {
            for m in internal_lot_moves(index, inputs, event, scope).unwrap_or_default() {
                let Some(to) = m.to else { continue };
                let Some(&(lot, fee)) = window_fees.get(&(&m.from.account, m.from.lot_id.as_str()))
                else {
                    continue;
                };
                if let Some(carried) = lot_units_on(inputs, lot, m.from.date, &m.from.event)
                    .and_then(|units| arith::proportional(fee, m.held, units))
                {
                    window_fees.insert((&to.account, to.id.as_str()), (to, carried));
                }
            }
        }
        let Some(fee) = event.fee.filter(|fee| !fee.is_zero()) else {
            continue;
        };
        if !event
            .flow
            .is_some_and(|f| f.source == FlowSource::QuoteDerivedMarketValue)
        {
            continue;
        }
        // A delivery used entirely to cover an opposite position capitalizes
        // nothing. Otherwise projection spreads the charge by surviving units.
        let opened = index.delivered_lots(inputs, event);
        let units: Decimal = opened.clone().map(|(_, n)| n).sum();
        if units.is_zero() {
            continue;
        }
        delivery_fees.insert(event.source.as_str(), fee);
        for (lot, n) in opened.filter(|(lot, _)| !period.contains(lot.open_date)) {
            if let Some(part) = arith::proportional(fee, n, units) {
                window_fees
                    .entry((&lot.account, lot.id.as_str()))
                    .or_insert((lot, Decimal::ZERO))
                    .1 += part;
            }
        }
    }
    if charge_by_activity.is_empty() && delivery_fees.is_empty() {
        return EffectSet::default();
    }

    let lots: Vec<&LotRecord> = inputs
        .lots
        .iter()
        .filter(|lot| scope.contains(&lot.account))
        .collect();
    let lot_by_id: HashMap<(&AccountId, &str), &LotRecord> = lots
        .iter()
        .map(|lot| ((&lot.account, lot.id.as_str()), *lot))
        .collect();

    // A lot a transfer moved within the scope keeps the purchase charges it
    // was bought with (its original date and allocation): they were counted
    // where they were paid, so the lot gives them back like the lot its
    // purchase opened (rules R3.5).
    let moved_pairs: Vec<&PairEffect> = inputs
        .effects
        .pairs
        .iter()
        .filter(|pair| {
            pair.security && scope.contains(&pair.in_account) && scope.contains(&pair.out_account)
        })
        .collect();
    let moved_in: HashSet<&str> = moved_pairs
        .iter()
        .map(|pair| pair.transfer_in.as_str())
        .collect();
    let charged = |lot: &LotRecord| {
        lot.open_activity.as_ref().is_some_and(|activity| {
            window_fees.contains_key(&(&lot.account, lot.id.as_str()))
                || (period.contains(lot.open_date)
                    && (charge_by_activity.contains_key(activity.as_str())
                        || moved_in.contains(activity.as_str())))
        })
    };
    let period_charge = |lot: &LotRecord| {
        if period.contains(lot.open_date) {
            return lot.fee_allocated_base + lot.tax_allocated_base;
        }
        window_fees
            .get(&(&lot.account, lot.id.as_str()))
            .map_or(Decimal::ZERO, |(_, fee)| *fee)
    };
    let charge_share = |lot: &LotRecord, disposal: &LotDisposal| {
        let charge = period_charge(lot);
        let effective_units =
            lot_units_on(inputs, lot, disposal.date, &disposal.event).unwrap_or_default();
        if effective_units > Decimal::ZERO {
            arith::proportional(charge, disposal.quantity.abs(), effective_units)
                .unwrap_or_default()
        } else if lot.original_cost_basis_base.abs() > Decimal::ZERO {
            arith::proportional(
                charge,
                disposal.cost_basis_base.abs(),
                lot.original_cost_basis_base.abs(),
            )
            .unwrap_or(Decimal::ZERO)
        } else {
            Decimal::ZERO
        }
    };

    // A moved lot's charges were counted at the lot its purchase opened.
    let mut saw_period_open_lots = false;
    let mut period_open_charges = Decimal::ZERO;
    for lot in lots.iter().copied().filter(|lot| charged(lot)) {
        if lot
            .open_activity
            .as_ref()
            .is_some_and(|id| moved_in.contains(id.as_str()))
        {
            continue;
        }
        saw_period_open_lots = true;
        period_open_charges += lot.fee_allocated_base + lot.tax_allocated_base;
    }

    let mut acquisition_charges_disposed = Decimal::ZERO;
    let mut disposal_activity_ids: HashSet<&str> = HashSet::new();
    let mut disposed_quantity_by_activity: HashMap<&str, Decimal> = HashMap::new();
    for disposal in disposals {
        disposal_activity_ids.insert(disposal.event.as_str());
        *disposed_quantity_by_activity
            .entry(disposal.event.as_str())
            .or_default() += disposal.quantity.abs();
        let Some(lot) = lot_by_id.get(&(&disposal.account, disposal.lot_id.as_str())) else {
            continue;
        };
        if charged(lot) {
            acquisition_charges_disposed += charge_share(lot, disposal);
        }
    }
    // Charges a moved lot carried into a cover leave no lot behind: they are
    // what the transfer out took from charged lots less what its lots opened
    // with on arrival.
    for pair in &moved_pairs {
        let sent: Decimal = index
            .disposals(&pair.out_account, pair.transfer_out.as_str())
            .filter(|d| period.contains(d.date))
            .filter_map(|d| {
                let lot = lot_by_id.get(&(&d.account, d.lot_id.as_str()))?;
                charged(lot).then(|| charge_share(lot, d))
            })
            .sum();
        let arrived: Decimal = index
            .lots(&pair.transfer_in)
            .filter(|lot| scope.contains(&lot.account))
            .map(period_charge)
            .sum();
        let fee = delivery_fees
            .get(pair.transfer_in.as_str())
            .copied()
            .unwrap_or_default();
        acquisition_charges_disposed +=
            (sent - (arrived - fee).max(Decimal::ZERO)).max(Decimal::ZERO);
    }

    let (pooled_charges, pooled_relieved) = pool_charges(inputs, scope, period);

    let r = |v: Decimal| v.round_dp(STORED_PRECISION);
    if !saw_period_open_lots {
        // The window's purchases, pooled ones included.
        period_open_charges = r(fallback_buy_charge
            .iter()
            .filter(|(id, _)| !disposal_activity_ids.contains(*id))
            .map(|(_, charge)| *charge)
            .sum());
    } else {
        period_open_charges = r(period_open_charges + pooled_charges);
    }
    acquisition_charges_disposed += pooled_relieved;
    period_open_charges += delivery_fees.values().copied().sum::<Decimal>();
    let period_disposal_charges = r(disposed_quantity_by_activity
        .iter()
        .filter_map(|(id, disposed)| {
            let input = charge_by_activity.get(id)?;
            Some(if input.quantity > Decimal::ZERO {
                arith::proportional(input.charge, *disposed, input.quantity)
                    .map_or(input.charge, |charge| charge.min(input.charge))
            } else {
                input.charge
            })
        })
        .sum());
    let acquisition_charges_disposed = r(acquisition_charges_disposed.min(period_open_charges));
    // Every purchase charge is counted once. The part not relieved by a
    // realizing disposal stays with price movement, including shares sent
    // outside this scope and lots sold after this window.
    let remaining_period_open = r(period_open_charges - acquisition_charges_disposed);

    let mut set = EffectSet::default();
    if !period_disposal_charges.is_zero() || !acquisition_charges_disposed.is_zero() {
        set.effects.push(Effect {
            realized_pnl: r(period_disposal_charges + acquisition_charges_disposed),
            ..Effect::default()
        });
    }
    if !remaining_period_open.is_zero() {
        set.effects.push(Effect {
            unrealized: r(remaining_period_open),
            ..Effect::default()
        });
    }
    set
}

/// Legacy `scoped_unrealized_attribution_components` over per-account rows.
pub(super) fn scoped_unrealized_effects(
    inputs: &MeasureInputs<'_>,
    result: &PerformanceResult,
    scope: &[AccountId],
    baseline: Baseline,
) -> EffectSet {
    let (Some(start), Some(end)) = (result.period_start, result.period_end) else {
        return EffectSet::default();
    };
    let window = Window {
        start: Some(start),
        end: Some(end),
    };
    let mut unrealized = Decimal::ZERO;
    let mut fx_effect = Decimal::ZERO;
    let mut warnings = Vec::new();
    let mut saw_account = false;
    let mut complete = true;
    for account in scope {
        let history = inputs.history(account, window);
        if history.is_empty() {
            continue;
        }
        let start_point = if baseline == Baseline::Inception {
            None
        } else {
            history.iter().rev().find(|d| d.date <= start)
        };
        let Some(end_point) = history.iter().rev().find(|d| d.date <= end) else {
            continue;
        };
        let end_fx = if inputs.account_is_base(account) {
            Decimal::ONE
        } else {
            end_point.fx_rate_to_base
        };
        if end_fx <= Decimal::ZERO {
            complete = false;
            warnings.push(QualityNote::ScopedFxSkippedRate {
                account: account.as_str().to_string(),
            });
            continue;
        }
        let local = |d: &DailyValuation| d.investment_market_value - d.cost_basis;
        let base = |d: &DailyValuation| d.investment_market_value_base - d.cost_basis_base;
        let local_change = local(end_point) - start_point.map_or(Decimal::ZERO, local);
        let base_change = base(end_point) - start_point.map_or(Decimal::ZERO, base);
        let Some(local_at_end_fx) = arith::mul(local_change, end_fx) else {
            complete = false;
            warnings.push(QualityNote::ScopedFxSkippedRange {
                account: account.as_str().to_string(),
            });
            continue;
        };
        unrealized += local_at_end_fx;
        fx_effect += base_change - local_at_end_fx;
        saw_account = true;
    }
    let complete = complete && saw_account;
    if !complete {
        return EffectSet {
            effects: Vec::new(),
            warnings,
            complete: false,
        };
    }
    let unrealized = unrealized.round_dp(STORED_PRECISION);
    let fx_effect = fx_effect.round_dp(STORED_PRECISION);
    let effects = if unrealized.is_zero() && fx_effect.is_zero() {
        Vec::new()
    } else {
        vec![Effect {
            unrealized,
            fx_effect,
            ..Effect::default()
        }]
    };
    EffectSet {
        effects,
        warnings,
        complete: true,
    }
}

/// Legacy `collect_scoped_transfer_pair_attribution_event_effects`: the FX
/// gap between conversion legs or cash in transit inside the scope.
fn transfer_pair_effects(
    inputs: &MeasureInputs<'_>,
    result: &PerformanceResult,
    scope: &[AccountId],
    baseline: Baseline,
    index: &TransferIndex<'_>,
) -> EffectSet {
    let Some(period) = Period::of(result, baseline) else {
        return EffectSet::default();
    };
    let leg = |id: &ActivityId| index.legs.get(id)?.last().copied();
    let mut warnings = Vec::new();
    let mut complete = true;
    let mut fx_total = Decimal::ZERO;
    for pair in &inputs.effects.pairs {
        if !scope.contains(&pair.in_account) || !scope.contains(&pair.out_account) {
            continue;
        }
        // Holdings attribution already derives its entire P&L from snapshots
        // and inferred flows; transaction legs must not be added to it.
        if inputs.tracking(&pair.in_account) == TrackingMode::Holdings
            || inputs.tracking(&pair.out_account) == TrackingMode::Holdings
        {
            continue;
        }
        // Unmarked same-account pairs already put their execution difference
        // into net contribution (and fallback flows), so it is not P&L too.
        if pair.in_account == pair.out_account && !pair.contribution_neutral {
            continue;
        }
        let (Some(transfer_in), Some(transfer_out)) =
            (leg(&pair.transfer_in), leg(&pair.transfer_out))
        else {
            continue;
        };
        let touches_period = [transfer_in, transfer_out]
            .iter()
            .any(|leg| scope.contains(&leg.account) && period.contains(leg.date));
        if !touches_period {
            continue;
        }
        if transfer_in.marked_external || transfer_out.marked_external {
            warnings.push(QualityNote::ExternalMarkerIgnored {
                group: pair.group.clone(),
            });
        }
        // A cash balance between accounts still has FX exposure while in
        // transit. A security delivery carries its lots through the gap.
        if pair.security {
            continue;
        }
        // A cut pair leaves principal in transit under the valuation rules.
        // It is an unreconciled delta, not an execution FX gain or loss.
        // Only a window containing both legs can attribute their difference.
        if !period.contains(transfer_in.date) || !period.contains(transfer_out.date) {
            continue;
        }
        let priced = |leg: &EventEffect| leg.flow.map_or(Decimal::ZERO, |flow| flow.amount);
        let (in_base, out_base) = (priced(transfer_in), priced(transfer_out));
        if transfer_in.currency != transfer_out.currency {
            fx_total += in_base - out_base;
            continue;
        }
        // Revalue the amount sent. A difference in principal is unexplained,
        // even when the two legs also have different exchange rates.
        let transit_fx = if transfer_out.currency == inputs.effects.base_currency
            || transfer_in.date == transfer_out.date
        {
            Decimal::ZERO
        } else {
            let (Some(&sent), Some(&received)) = (
                inputs.transfer_fx.get(&transfer_out.id),
                inputs.transfer_fx.get(&transfer_in.id),
            ) else {
                continue;
            };
            let Some(change) = arith::proportional(out_base, received - sent, sent) else {
                continue;
            };
            change
        };
        complete &= (in_base - out_base - transit_fx)
            .round_dp(STORED_PRECISION)
            .is_zero();
        fx_total += transit_fx;
    }
    let effects = if fx_total.is_zero() {
        Vec::new()
    } else {
        vec![Effect {
            fx_effect: fx_total.round_dp(STORED_PRECISION),
            ..Effect::default()
        }]
    };
    EffectSet {
        effects,
        warnings,
        complete,
    }
}
