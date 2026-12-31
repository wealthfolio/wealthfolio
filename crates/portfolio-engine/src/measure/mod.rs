//! Stage 6: performance over stored valuation rows — a port of the legacy
//! performance service (time-weighted and money-weighted returns, value
//! return, attribution, risk, holdings-mode and mixed-scope handling).
//!
//! Rows are read as storage keeps them (8 decimal places); windows select
//! rows by date. Transaction windows covering inception include the opening
//! day's attribution; later windows count from their first stored day's close.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use chrono::NaiveDate;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;

use crate::arith;
use crate::error::EngineError;
use crate::model::*;
use crate::value::{aggregate_scope, day_flow, has_started, Window};

mod attribution;
mod mixed;
mod money_weighted;
mod replay;
mod twr;

#[cfg(test)]
mod tests;

use attribution::{finalize_attribution, gate_breakdown, scoped_unrealized_effects};
use mixed::mixed_scope_performance;
use money_weighted::{
    funded_opening, money_weighted_return, opening_capital, opening_money, MoneyWeighted, Opening,
};
pub use replay::{
    measure_price_series, measure_price_series_replayed, measure_price_series_unreplayed,
    scope_cash_flows, ScopeCashFlows,
};
use twr::{
    annualize, flow_quality_warnings, period_flows, ratio_return, risk_from_samples,
    time_weighted_returns,
};

pub(super) const DAYS_PER_YEAR: Decimal = dec!(365.25);
/// A yearly rate needs a year of measured history: a shorter period
/// compounded to a year overstates what was earned (3% in a month reads as
/// 43% a year).
pub(super) const MIN_ANNUALIZATION_DAYS: i64 = 365;
pub(super) const MIN_RETURN_BASE: Decimal = Decimal::ONE;
pub(super) const RESIDUAL_TOLERANCE_RATE: Decimal = dec!(0.002);
/// How far the opening day's activities may be from its row's net
/// contribution and still be read as its gross money: storage rounding.
const OPENING_FLOW_TOLERANCE: Decimal = dec!(0.01);

/// Inputs of the read path, all plain data: the priced events
/// (`value::effects`) plus valuation series, lots and disposals, computed or
/// stored. Measuring reads no raw facts and resolves no rates.
pub struct MeasureInputs<'a> {
    pub effects: Effects,
    /// Prepared daily cash FX by account. None means preparation was skipped
    /// for Dashboard; Some with empty daily entries means known zero FX.
    /// Attribution reads require an entry for each transaction account used.
    pub cash_fx: Option<BTreeMap<AccountId, Vec<CashFxEffect>>>,
    pub series: &'a BTreeMap<AccountId, ValuationSeries>,
    pub lots: &'a [LotRecord],
    pub disposals: &'a [LotDisposal],
    /// Currency to base for incoming lots and each leg of an internal cash transfer.
    pub(crate) transfer_fx: BTreeMap<EventId, Decimal>,
    /// Broker-settled cash in base and the trade quantity it covers.
    pub(crate) settlements: BTreeMap<EventId, (Decimal, Decimal)>,
    /// Splits applied by each account's projection, independent of quote adjustment.
    pub(crate) lot_splits: BTreeMap<AccountId, Vec<(EventId, crate::SplitEvent)>>,
    /// Ordered changes for WAC purchases that no longer have individual lots.
    pub(crate) pools: BTreeMap<(AccountId, AssetId), Vec<(NaiveDate, PoolChange)>>,
    /// What Sharpe and Sortino measure the returns against. Accounts and
    /// scopes are measured in the base currency, so it is the base
    /// currency's rate or none.
    pub risk_free: RiskFreeRate,
}

#[derive(Clone, Copy)]
pub(crate) enum PoolChange {
    Buy { units: Decimal, charge: Decimal },
    Split(Decimal),
    Remove { units: Decimal, realizes: bool },
}

/// The rate Sharpe and Sortino measure a series' returns against.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RiskFreeRate {
    /// No rate is set: they measure against 0%.
    #[default]
    Zero,
    /// A yearly rate for the series' currency, compounded: 0.065 for 6.5%.
    /// Above -100%.
    Yearly(Decimal),
    /// A yearly rate set for another currency than the series is in: Sharpe
    /// and Sortino are withheld, and the rate is still reported.
    OtherCurrency(Decimal),
}

/// Revaluation of opening cash exposure, priced before measurement. These
/// transient inputs are independent of investment and conversion execution.
#[derive(Debug, Clone, PartialEq)]
pub struct CashFxEffect {
    pub date: NaiveDate,
    /// None means exposure or its valuation rate could not be determined.
    pub amount: Option<Decimal>,
}

impl MeasureInputs<'_> {
    pub(super) fn base(&self) -> &Currency {
        &self.effects.base_currency
    }

    /// Stored rows of one account inside `window`.
    pub(super) fn history(&self, account: &AccountId, window: Window) -> Vec<DailyValuation> {
        self.series
            .get(account)
            .map(|series| {
                series
                    .days
                    .iter()
                    .filter(|day| window.contains(day.date))
                    .map(DailyValuation::stored)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Stored rows of one account inside `window`; a transactions account's
    /// first row carries its opening day's money when the window starts at
    /// inception ([`Self::stamp_opening_flow`]), returning how the period opens.
    pub(super) fn measured_history(
        &self,
        account: &AccountId,
        window: Window,
    ) -> (Vec<DailyValuation>, Opening) {
        let mut history = self.history(account, window);
        let opening = if self.tracking(account) == TrackingMode::Holdings {
            Opening::Close
        } else {
            let scope = std::slice::from_ref(account);
            let baseline = self.attribution_baseline(false, window.start, scope);
            self.stamp_opening_flow(scope, baseline, &mut history)
        };
        (history, opening)
    }

    /// Recover the opening day's gross flows from its activities. Reconcile
    /// rounding to the stored contribution when they agree within a cent.
    /// A transfer can carry a different cost from its market value. Returns
    /// `Opening::Close` when an unknown transfer or unpriced shortfall
    /// falls back to opening at the first day's close.
    pub(super) fn stamp_opening_flow(
        &self,
        scope: &[AccountId],
        baseline: Baseline,
        history: &mut [DailyValuation],
    ) -> Opening {
        if baseline != Baseline::Inception {
            return Opening::Close;
        }
        let Some(first) = history.first_mut() else {
            return Opening::Contribution;
        };
        let flow = match day_flow(&self.effects, scope, first.date) {
            Some(flow) => flow,
            // A matched pair can be the only activity, with shares the
            // sender acquired before its recorded history.
            None if scope.len() > 1 => DailyFlow::default(),
            None => return Opening::Contribution,
        };
        let inflow = first.net_contribution_base + flow.outflow_base;
        let known = flow.source.has_known_amount();
        if known
            && !inflow.is_sign_negative()
            && (flow.inflow_base - inflow).abs() <= OPENING_FLOW_TOLERANCE
        {
            first.flow = DailyFlow {
                inflow_base: inflow,
                ..flow
            };
            Opening::Contribution
        } else if known && !flow.inflow_base.is_zero() {
            // A priced transfer crossing the scope keeps first-day fees
            // and trading gains, even alongside another account's deposit.
            first.flow = flow;
            Opening::Contribution
        } else if first.total_value_base > Decimal::ZERO {
            // Unknown transfers or unpriced shortfalls open at the close.
            first.flow = DailyFlow {
                inflow_base: first.total_value_base + flow.outflow_base,
                outflow_base: flow.outflow_base,
                source: FlowSource::QuoteDerivedMarketValue,
            };
            Opening::Close
        } else {
            Opening::Contribution
        }
    }

    /// Use the full stored history, not the first row left by the window:
    /// a dated read that covers inception has no earlier value to subtract.
    /// Holdings keep their existing snapshot-based attribution rules.
    pub(super) fn attribution_baseline(
        &self,
        holdings: bool,
        start: Option<NaiveDate>,
        scope: &[AccountId],
    ) -> Baseline {
        let inception = scope
            .iter()
            .filter_map(|account| self.series.get(account)?.days.first().map(|day| day.date))
            .min();
        if !holdings && start.is_none_or(|start| inception.is_some_and(|date| start <= date)) {
            Baseline::Inception
        } else {
            Baseline::PeriodStart
        }
    }

    pub(super) fn account_is_base(&self, account: &AccountId) -> bool {
        self.series.get(account).is_some_and(|s| {
            s.currency
                .as_str()
                .eq_ignore_ascii_case(self.base().as_str())
        })
    }

    pub(super) fn tracking(&self, account: &AccountId) -> TrackingMode {
        self.effects
            .account(account)
            .map(|a| a.tracking)
            .unwrap_or(TrackingMode::Transactions)
    }
}

/// What the caller will render (architecture §4.3).
/// `Summary` skips IRR, annualisation and risk; `Dashboard`
/// additionally reports the exact value change net of flows as the headline
/// amount and skips attribution, as the legacy dashboard cards did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MeasureProfile {
    #[default]
    Full,
    Summary,
    Dashboard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Baseline {
    PeriodStart,
    Inception,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct PeriodFlow {
    pub(super) date: NaiveDate,
    pub(super) inflow: Decimal,
    pub(super) outflow: Decimal,
    pub(super) source: FlowSource,
}

impl PeriodFlow {
    pub(super) fn net(self) -> Decimal {
        self.inflow - self.outflow
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct ReturnSample {
    pub(super) twr: Decimal,
    pub(super) cumulative: Decimal,
    pub(super) excluded: bool,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct RiskSample {
    pub(super) date: NaiveDate,
    pub(super) simple_return: Decimal,
    /// Calendar days this return covers, from the observation before it.
    /// Carried per sample because the series is not evenly spaced: an
    /// excluded day leaves a gap without lengthening the next return, and a
    /// quote series only has trading days.
    pub(super) period_days: i64,
}

pub(super) struct TwrComputation {
    /// The close the chain starts on: the period's first close, or, for a
    /// history measured from inception that starts with income only, the
    /// close it is funded on. The yearly rate counts from it.
    pub(super) start: Option<NaiveDate>,
    pub(super) cumulative: Option<Decimal>,
    pub(super) samples: Vec<(NaiveDate, ReturnSample)>,
    pub(super) warnings: Vec<QualityNote>,
    pub(super) reasons: Vec<QualityNote>,
}

#[derive(Debug, Clone, Default)]
pub(super) struct Effect {
    pub(super) external_flow: Decimal,
    pub(super) realized_pnl: Decimal,
    pub(super) unrealized: Decimal,
    pub(super) income: Decimal,
    pub(super) fee: Decimal,
    pub(super) tax: Decimal,
    pub(super) fx_effect: Decimal,
}

pub(super) struct EffectSet {
    pub(super) effects: Vec<Effect>,
    pub(super) warnings: Vec<QualityNote>,
    pub(super) complete: bool,
}

impl Default for EffectSet {
    fn default() -> Self {
        Self {
            effects: Vec::new(),
            warnings: Vec::new(),
            complete: true,
        }
    }
}

pub(super) struct Seed {
    pub(super) include_base_market_movement: bool,
    pub(super) effects: Vec<Effect>,
    pub(super) warnings: Vec<QualityNote>,
}

impl Default for Seed {
    fn default() -> Self {
        Self {
            include_base_market_movement: true,
            effects: Vec::new(),
            warnings: Vec::new(),
        }
    }
}

pub(super) fn check_window(window: Window) -> Result<(), EngineError> {
    match (window.start, window.end) {
        (Some(start), Some(end)) if start > end => Err(EngineError::InvertedRange { start, end }),
        _ => Ok(()),
    }
}

/// Archived accounts are neither projected nor valued (architecture §4.5),
/// so a scope naming one has no complete answer: refused, not guessed.
pub(super) fn check_not_archived(
    inputs: &MeasureInputs<'_>,
    scope: &[AccountId],
) -> Result<(), EngineError> {
    match scope.iter().find(|id| {
        inputs
            .effects
            .account(id)
            .is_some_and(|account| account.archived)
    }) {
        Some(archived) => Err(EngineError::ArchivedAccountInScope(
            archived.as_str().to_string(),
        )),
        None => Ok(()),
    }
}

pub(super) fn check_cash_fx_prepared(
    inputs: &MeasureInputs<'_>,
    scope: &[AccountId],
    window: Window,
    profile: MeasureProfile,
) -> Result<(), EngineError> {
    if profile == MeasureProfile::Dashboard {
        return Ok(());
    }
    for account in scope {
        if inputs.tracking(account) == TrackingMode::Holdings {
            continue;
        }
        let points = inputs.series.get(account).map_or(0, |series| {
            series
                .days
                .iter()
                .filter(|day| window.contains(day.date))
                .take(2)
                .count()
        });
        if points == 2
            && inputs
                .cash_fx
                .as_ref()
                .and_then(|fx| fx.get(account))
                .is_none()
        {
            return Err(EngineError::CashFxNotPrepared {
                account: account.as_str().to_string(),
            });
        }
    }
    Ok(())
}

/// Performance of one account (legacy `calculate_account_performance`).
/// `include_series` adds the daily return series (history responses only).
pub fn measure_account(
    inputs: &MeasureInputs<'_>,
    account: &AccountId,
    window: Window,
    profile: MeasureProfile,
    include_series: bool,
) -> Result<PerformanceResult, EngineError> {
    check_window(window)?;
    let scope = std::slice::from_ref(account);
    check_not_archived(inputs, scope)?;
    check_cash_fx_prepared(inputs, scope, window, profile)?;
    let (history, opening) = inputs.measured_history(account, window);
    if history.len() < 2 {
        return Ok(empty_response(
            account.as_str(),
            inputs.base(),
            history.first().map(|d| d.date).or(window.start),
            history.last().map(|d| d.date).or(window.end),
            QualityNote::TwoValuationPointsRequired,
        ));
    }
    let holdings = inputs.tracking(account) == TrackingMode::Holdings;
    let baseline = inputs.attribution_baseline(holdings, window.start, scope);
    let mut result = performance_core(
        &history,
        &period_flows(&history),
        PerformanceOptions {
            holdings,
            window_start: window.start,
            baseline,
            opening,
            include_series,
            profile,
            account_is_base: inputs.account_is_base(account),
            currency: inputs.base(),
            risk_free: inputs.risk_free,
        },
    );
    result.scope = account.as_str().to_string();
    result.unclassified_transfers = unclassified_transfers(inputs, scope, &result);
    if profile == MeasureProfile::Dashboard {
        return Ok(result);
    }
    finalize_attribution(
        inputs,
        &mut result,
        scope,
        &history,
        baseline,
        opening,
        Seed::default(),
    );
    Ok(result)
}

/// Performance of an account scope (legacy `calculate_scoped_performance`);
/// `include_series` as in [`measure_account`].
pub fn measure_scope(
    inputs: &MeasureInputs<'_>,
    scope_id: &str,
    scope: &[AccountId],
    window: Window,
    profile: MeasureProfile,
    include_series: bool,
) -> Result<PerformanceResult, EngineError> {
    check_window(window)?;
    check_not_archived(inputs, scope)?;
    let base = inputs.base();
    if scope.is_empty() {
        return Ok(empty_response(
            scope_id,
            base,
            window.start,
            window.end,
            QualityNote::NoAccountsSelected,
        ));
    }
    // An account that has not started holds and moves nothing: it takes no
    // part, in the scope's mix of tracking modes either (P-IDLE).
    let started: Vec<AccountId> = scope
        .iter()
        .filter(|a| has_started(&inputs.effects, a))
        .cloned()
        .collect();
    let scope = started.as_slice();
    check_cash_fx_prepared(inputs, scope, window, profile)?;
    let has_holdings = scope
        .iter()
        .any(|a| inputs.tracking(a) == TrackingMode::Holdings);
    let has_transactions = scope
        .iter()
        .any(|a| inputs.tracking(a) != TrackingMode::Holdings);

    if has_holdings && has_transactions {
        let mut result = mixed_scope_performance(inputs, scope, window, profile, include_series)?;
        result.scope = scope_id.to_string();
        result.unclassified_transfers = unclassified_transfers(inputs, scope, &result);
        return Ok(result);
    }

    let mut history = match aggregate_scope(&inputs.effects, inputs.series, scope, window) {
        Ok(scoped) => scoped
            .days
            .iter()
            .map(DailyValuation::stored)
            .collect::<Vec<_>>(),
        Err(error) => {
            return Ok(partial_response(
                scope_id,
                base,
                window.start,
                window.end,
                QualityNote::ScopeHistoryIncomplete {
                    detail: error.to_string(),
                },
            ));
        }
    };
    if history.len() < 2 {
        return Ok(empty_response(
            scope_id,
            base,
            history.first().map(|d| d.date).or(window.start),
            history.last().map(|d| d.date).or(window.end),
            QualityNote::TwoValuationPointsRequired,
        ));
    }

    let baseline = inputs.attribution_baseline(has_holdings, window.start, scope);
    let opening = if has_holdings {
        Opening::Close
    } else {
        inputs.stamp_opening_flow(scope, baseline, &mut history)
    };
    let mut result = performance_core(
        &history,
        &period_flows(&history),
        PerformanceOptions {
            holdings: has_holdings,
            window_start: window.start,
            baseline,
            opening,
            include_series,
            profile,
            account_is_base: true,
            currency: base,
            risk_free: inputs.risk_free,
        },
    );
    result.scope = scope_id.to_string();
    result.unclassified_transfers = unclassified_transfers(inputs, scope, &result);
    if profile == MeasureProfile::Dashboard {
        return Ok(result);
    }

    let seed = scope_seed(inputs, &result, scope, baseline);
    finalize_attribution(
        inputs,
        &mut result,
        scope,
        &history,
        baseline,
        opening,
        seed,
    );
    Ok(result)
}

/// Measure several scopes against shared inputs while partitioning events,
/// pairs, lots, and disposals by each scope's transfer-partner closure so
/// attribution does not rescan unrelated accounts on every scope.
pub fn measure_scopes(
    inputs: &MeasureInputs<'_>,
    scopes: &[(String, Vec<AccountId>)],
    window: Window,
    profile: MeasureProfile,
    include_series: bool,
) -> Vec<(String, Result<PerformanceResult, EngineError>)> {
    if scopes.len() <= 1 {
        return scopes
            .iter()
            .map(|(id, scope)| {
                (
                    id.clone(),
                    measure_scope(inputs, id, scope, window, profile, include_series),
                )
            })
            .collect();
    }

    let mut events_by_account: HashMap<&AccountId, Vec<usize>> = HashMap::new();
    let mut partners: HashMap<&AccountId, Vec<&AccountId>> = HashMap::new();
    for (idx, event) in inputs.effects.events.iter().enumerate() {
        events_by_account
            .entry(&event.account)
            .or_default()
            .push(idx);
        if let Boundary::Internal { counterparty } = &event.boundary {
            partners
                .entry(&event.account)
                .or_default()
                .push(counterparty);
            partners
                .entry(counterparty)
                .or_default()
                .push(&event.account);
        }
    }

    let mut pairs_by_account: HashMap<&AccountId, Vec<usize>> = HashMap::new();
    for (idx, pair) in inputs.effects.pairs.iter().enumerate() {
        pairs_by_account
            .entry(&pair.out_account)
            .or_default()
            .push(idx);
        if pair.in_account != pair.out_account {
            pairs_by_account
                .entry(&pair.in_account)
                .or_default()
                .push(idx);
            partners
                .entry(&pair.out_account)
                .or_default()
                .push(&pair.in_account);
            partners
                .entry(&pair.in_account)
                .or_default()
                .push(&pair.out_account);
        }
    }

    let mut lots_by_account: HashMap<&AccountId, Vec<usize>> = HashMap::new();
    for (idx, lot) in inputs.lots.iter().enumerate() {
        lots_by_account.entry(&lot.account).or_default().push(idx);
    }

    let mut disposals_by_account: HashMap<&AccountId, Vec<usize>> = HashMap::new();
    for (idx, disposal) in inputs.disposals.iter().enumerate() {
        disposals_by_account
            .entry(&disposal.account)
            .or_default()
            .push(idx);
    }

    let mut pools_by_account: HashMap<&AccountId, Vec<&AssetId>> = HashMap::new();
    for (account, asset) in inputs.pools.keys() {
        pools_by_account.entry(account).or_default().push(asset);
    }

    let total_accounts = inputs.effects.accounts.len();
    let mut out = Vec::with_capacity(scopes.len());

    for (scope_id, scope) in scopes {
        let mut closure: HashSet<&AccountId> = HashSet::with_capacity(scope.len());
        let mut queue: VecDeque<&AccountId> = VecDeque::with_capacity(scope.len());
        for account in scope {
            if closure.insert(account) {
                queue.push_back(account);
            }
        }
        while let Some(account) = queue.pop_front() {
            if let Some(neighbors) = partners.get(account) {
                for &neighbor in neighbors {
                    if closure.insert(neighbor) {
                        queue.push_back(neighbor);
                    }
                }
            }
        }

        if closure.len() >= total_accounts {
            out.push((
                scope_id.clone(),
                measure_scope(inputs, scope_id, scope, window, profile, include_series),
            ));
            continue;
        }

        let event_indices = collect_sorted_indices(&closure, &events_by_account);
        let pair_indices = collect_sorted_indices(&closure, &pairs_by_account);
        let lot_indices = collect_sorted_indices(&closure, &lots_by_account);
        let disposal_indices = collect_sorted_indices(&closure, &disposals_by_account);

        let scoped_events: Vec<EventEffect> = event_indices
            .into_iter()
            .map(|i| inputs.effects.events[i].clone())
            .collect();
        let scoped_pairs: Vec<PairEffect> = pair_indices
            .into_iter()
            .map(|i| inputs.effects.pairs[i].clone())
            .collect();
        let scoped_lots: Vec<LotRecord> = lot_indices
            .into_iter()
            .map(|i| inputs.lots[i].clone())
            .collect();
        let scoped_disposals: Vec<LotDisposal> = disposal_indices
            .into_iter()
            .map(|i| inputs.disposals[i].clone())
            .collect();

        let scoped_accounts: BTreeMap<AccountId, AccountProfile> = closure
            .iter()
            .filter_map(|&account| {
                inputs
                    .effects
                    .accounts
                    .get(account)
                    .map(|p| (account.clone(), p.clone()))
            })
            .collect();
        let scoped_cash_fx = inputs.cash_fx.as_ref().map(|cash_fx| {
            closure
                .iter()
                .filter_map(|&account| {
                    cash_fx
                        .get(account)
                        .map(|rows| (account.clone(), rows.clone()))
                })
                .collect()
        });
        let scoped_lot_splits: BTreeMap<AccountId, Vec<(EventId, crate::SplitEvent)>> = closure
            .iter()
            .filter_map(|&account| {
                inputs
                    .lot_splits
                    .get(account)
                    .map(|rows| (account.clone(), rows.clone()))
            })
            .collect();
        let mut scoped_pools = BTreeMap::new();
        for &account in &closure {
            if let Some(assets) = pools_by_account.get(account) {
                for &asset in assets {
                    let key = (account.clone(), asset.clone());
                    if let Some(changes) = inputs.pools.get(&key) {
                        scoped_pools.insert(key, changes.clone());
                    }
                }
            }
        }
        let mut scoped_transfer_fx = BTreeMap::new();
        let mut scoped_settlements = BTreeMap::new();
        for event in &scoped_events {
            if let Some(&rate) = inputs.transfer_fx.get(&event.id) {
                scoped_transfer_fx.insert(event.id.clone(), rate);
            }
            if let Some(&settlement) = inputs.settlements.get(&event.id) {
                scoped_settlements.insert(event.id.clone(), settlement);
            }
        }
        for disposal in &scoped_disposals {
            if let Some(&settlement) = inputs.settlements.get(&disposal.event) {
                scoped_settlements.insert(disposal.event.clone(), settlement);
            }
        }

        let scoped_inputs = MeasureInputs {
            effects: Effects {
                base_currency: inputs.effects.base_currency.clone(),
                range: inputs.effects.range,
                accounts: scoped_accounts,
                events: scoped_events,
                pairs: scoped_pairs,
            },
            cash_fx: scoped_cash_fx,
            series: inputs.series,
            lots: &scoped_lots,
            disposals: &scoped_disposals,
            transfer_fx: scoped_transfer_fx,
            settlements: scoped_settlements,
            lot_splits: scoped_lot_splits,
            pools: scoped_pools,
            risk_free: inputs.risk_free,
        };

        out.push((
            scope_id.clone(),
            measure_scope(
                &scoped_inputs,
                scope_id,
                scope,
                window,
                profile,
                include_series,
            ),
        ));
    }

    out
}

fn collect_sorted_indices(
    accounts: &HashSet<&AccountId>,
    by_account: &HashMap<&AccountId, Vec<usize>>,
) -> Vec<usize> {
    let mut indices = Vec::new();
    for &account in accounts {
        if let Some(list) = by_account.get(account) {
            indices.extend_from_slice(list);
        }
    }
    indices.sort_unstable();
    indices.dedup();
    indices
}

fn scope_seed(
    inputs: &MeasureInputs<'_>,
    result: &PerformanceResult,
    scope: &[AccountId],
    baseline: Baseline,
) -> Seed {
    let mut seed = Seed::default();
    let mut unrealized = scoped_unrealized_effects(inputs, result, scope, baseline);
    if unrealized.complete {
        seed.include_base_market_movement = false;
        if result.is_holdings_mode {
            // A holdings scope's gain is its value change less the inferred
            // flows: counting an account that starts mid-period from its cost
            // would add what its shares had gained before. Only the FX part
            // is taken from here.
            let fx_effect = unrealized.effects.iter().map(|e| e.fx_effect).sum();
            unrealized.effects = vec![Effect {
                unrealized: result.attribution.pnl() - fx_effect,
                fx_effect,
                ..Effect::default()
            }];
        }
        seed.effects.extend(unrealized.effects);
    }
    seed.warnings.extend(unrealized.warnings);
    seed
}

// ------------------------------------------------------------ core math

struct PerformanceOptions<'a> {
    holdings: bool,
    /// A dated window can still cover inception. Holdings use the requested
    /// start to distinguish a dated return from a return on book cost.
    window_start: Option<NaiveDate>,
    baseline: Baseline,
    opening: Opening,
    include_series: bool,
    profile: MeasureProfile,
    account_is_base: bool,
    currency: &'a Currency,
    risk_free: RiskFreeRate,
}

/// Legacy `compute_account_performance_with_flow_basis` (base currency).
fn performance_core(
    history: &[DailyValuation],
    flows: &[PeriodFlow],
    options: PerformanceOptions<'_>,
) -> PerformanceResult {
    let PerformanceOptions {
        holdings,
        window_start,
        baseline,
        opening,
        include_series,
        profile,
        account_is_base,
        currency,
        risk_free,
    } = options;
    let is_all_time = window_start.is_none();
    debug_assert!(history.len() >= 2);
    debug_assert_eq!(flows.len(), history.len() - 1);
    let start_point = &history[0];
    let end_point = &history[history.len() - 1];
    let actual_start = start_point.date;
    let actual_end = end_point.date;
    let full = profile == MeasureProfile::Full;

    let end_value = end_point.total_value_base;
    // A gain needs both endpoints valued: an UNAVAILABLE endpoint carries a
    // partial (or zero) base value, so IRR, value return and the headline
    // amount are unavailable rather than silently zero (legacy had no row).
    let coverage_unavailable = start_point.value_status.is_unavailable_for_returns()
        || end_point.value_status.is_unavailable_for_returns();
    let holdings_flows_unavailable =
        holdings && !is_all_time && flows.iter().any(|f| f.source.is_unavailable_for_returns());

    // A holdings scope has no transaction flows: its time-weighted return
    // for a dated window is the chained snapshot return below, and over the
    // full history it has none.
    let twr = if holdings {
        TwrComputation {
            start: None,
            cumulative: None,
            samples: Vec::new(),
            warnings: Vec::new(),
            reasons: if is_all_time {
                vec![QualityNote::HoldingsTwrNotApplicable]
            } else {
                Vec::new()
            },
        }
    } else {
        time_weighted_returns(history, flows, baseline == Baseline::Inception)
    };
    let mut risk_samples = Vec::new();
    let mut series = Vec::new();
    if include_series {
        series.push(SeriesPoint {
            date: actual_start,
            value: Decimal::ZERO,
        });
    }

    let mut holdings_chained: Option<Decimal> = None;
    let mut holdings_out_of_range = false;
    if holdings && !holdings_flows_unavailable {
        let mut factor = Decimal::ONE;
        let mut has_base = false;
        for (index, pair) in history.windows(2).enumerate() {
            let prev_value = pair[0].total_value_base;
            let curr_value = pair[1].total_value_base;
            let flow = flows[index];
            let (inflow, outflow) = if flow.source.has_known_amount() {
                (flow.inflow, flow.outflow)
            } else {
                (Decimal::ZERO, Decimal::ZERO)
            };
            let day_gain = curr_value + outflow - prev_value - inflow;
            if prev_value > Decimal::ZERO {
                has_base = true;
                let step = arith::div(day_gain, prev_value).and_then(|daily_return| {
                    arith::mul(factor, Decimal::ONE + daily_return).map(|next| (daily_return, next))
                });
                let Some((daily_return, next)) = step else {
                    holdings_out_of_range = true;
                    break;
                };
                factor = next;
                if full {
                    risk_samples.push(RiskSample {
                        date: pair[1].date,
                        simple_return: daily_return,
                        period_days: (pair[1].date - pair[0].date).num_days(),
                    });
                }
            }
            if include_series {
                series.push(SeriesPoint {
                    date: pair[1].date,
                    value: (factor - Decimal::ONE).round_dp(STORED_PRECISION),
                });
            }
        }
        if has_base && !holdings_out_of_range {
            holdings_chained = Some(factor - Decimal::ONE);
        }
    } else if !holdings {
        // Each sample covers one window step: the previous sample's date (or
        // the first row's) opens its period.
        let mut period_start = actual_start;
        for (date, sample) in &twr.samples {
            if full && !sample.excluded {
                risk_samples.push(RiskSample {
                    date: *date,
                    simple_return: sample.twr,
                    period_days: (*date - period_start).num_days(),
                });
            }
            period_start = *date;
            if include_series {
                series.push(SeriesPoint {
                    date: *date,
                    value: sample.cumulative.round_dp(STORED_PRECISION),
                });
            }
        }
    }

    let holdings_value_return = if holdings {
        Some(if holdings_flows_unavailable {
            (None, None)
        } else {
            holdings_return(start_point, end_point, flows, is_all_time)
        })
    } else {
        None
    };

    let holdings_return_reason = |metric: Metric| {
        if holdings_out_of_range && !is_all_time {
            QualityNote::HoldingsReturnOutOfRange
        } else if holdings_flows_unavailable {
            QualityNote::FlowsNotInferred {
                metric,
                subject: Subject::HoldingsScope,
            }
        } else if coverage_unavailable {
            QualityNote::CoverageUnavailable { metric }
        } else if is_all_time {
            holdings_all_time_unavailable_reason(end_point, metric, Subject::HoldingsScope)
                .unwrap_or(QualityNote::HoldingsValueReturnUnavailable)
        } else {
            QualityNote::HoldingsNonPositiveStart
        }
    };
    let method = if holdings {
        ReturnMethod::ValueReturn
    } else {
        ReturnMethod::TimeWeighted
    };
    // Holdings scopes: the chained snapshot return is the time-weighted
    // return of a dated window. Over the full history they report gain on
    // book cost instead, which keeps gains made before the first snapshot.
    let (twr_period, twr_reason) = if !holdings {
        let reason = twr
            .cumulative
            .is_none()
            .then(|| twr.reasons.first().cloned())
            .flatten();
        (twr.cumulative, reason)
    } else if is_all_time {
        (None, Some(QualityNote::HoldingsTwrNotApplicable))
    } else {
        // The chained return ends on the last snapshot's value: an
        // unvalued endpoint leaves it as unknown as the other returns.
        let ret = if holdings_flows_unavailable || coverage_unavailable {
            None
        } else {
            holdings_chained
        };
        (
            ret,
            ret.is_none().then(|| holdings_return_reason(Metric::Twr)),
        )
    };
    // Over the days the chain covers, as money-weighted does.
    let twr_annualized = if full {
        annualize(twr.start.unwrap_or(actual_start), actual_end, twr_period)
    } else {
        None
    };
    let risk = if full {
        risk_from_samples(
            &risk_samples,
            Some(actual_start),
            ratio_return(
                twr_annualized,
                twr.start.unwrap_or(actual_start),
                actual_end,
                MIN_ANNUALIZATION_DAYS,
            ),
            risk_free,
        )
    } else {
        Risk::default()
    };
    let (return_on_cost, return_on_cost_reason) = match holdings_value_return {
        Some((_, all_time_return)) if is_all_time => (
            all_time_return,
            all_time_return
                .is_none()
                .then(|| holdings_return_reason(Metric::ReturnOnCost)),
        ),
        _ => (None, Some(QualityNote::ReturnOnCostNotApplicable)),
    };
    // A holdings scope has no recorded deposits or withdrawals to weigh: the
    // flows between its snapshots are inferred, in amount and in date.
    let money_weighted = if holdings {
        MoneyWeighted::unavailable(QualityNote::HoldingsMoneyWeightedNotApplicable)
    } else if coverage_unavailable {
        MoneyWeighted::unavailable(QualityNote::CoverageUnavailable {
            metric: Metric::MoneyWeighted,
        })
    } else {
        money_weighted_return(history, flows, include_series, opening, &[])
    };
    let holdings_pnl_reason = holdings_value_return.and_then(|(amount, _)| {
        if amount.is_none() && is_all_time {
            holdings_all_time_unavailable_reason(end_point, Metric::Pnl, Subject::HoldingsScope)
        } else if amount.is_none() && holdings_flows_unavailable {
            Some(QualityNote::FlowsNotInferred {
                metric: Metric::Pnl,
                subject: Subject::HoldingsScope,
            })
        } else {
            None
        }
    });

    let (contributions, distributions, unrealized_change, fx_effect) =
        if let Some((holdings_amount, _)) = holdings_value_return {
            (
                Decimal::ZERO,
                Decimal::ZERO,
                holdings_amount
                    .unwrap_or(Decimal::ZERO)
                    .round_dp(STORED_PRECISION),
                Decimal::ZERO,
            )
        } else {
            let (contributions, distributions) =
                flows_for_attribution(flows, start_point, baseline, opening);
            let (unrealized_change, fx_effect) =
                unrealized_components(start_point, end_point, baseline, account_is_base);
            (contributions, distributions, unrealized_change, fx_effect)
        };
    let delta_total_value = total_value_delta(start_point, end_point, baseline);
    let attribution = Attribution {
        contributions,
        distributions,
        unrealized_pnl_change: unrealized_change,
        fx_effect,
        ..Attribution::default()
    };

    let mut warnings = flow_quality_warnings(flows);
    if holdings && !is_all_time && has_estimated_holdings_flows(flows) {
        warnings.push(QualityNote::HoldingsFlowsEstimated);
    }
    warnings.extend(twr.warnings);
    let mut reasons = twr.reasons;
    if holdings {
        reasons.extend(twr_reason.clone().filter(|_| !is_all_time));
        reasons.extend(return_on_cost_reason.clone().filter(|_| is_all_time));
    }
    reasons.extend(money_weighted.reason.clone());
    reasons.extend(holdings_pnl_reason);
    if coverage_unavailable {
        reasons.push(QualityNote::CoverageUnavailable {
            metric: Metric::Pnl,
        });
    }
    let mut data_quality = data_quality(warnings, reasons, false);
    if !holdings && profile != MeasureProfile::Dashboard {
        let unreconciled = unreconciled_delta(delta_total_value, &attribution);
        push_residual_diagnostic(
            &mut data_quality,
            unreconciled,
            delta_total_value,
            end_value,
        );
        refresh_quality_status(&mut data_quality);
    }

    let mut result = build_result(
        String::new(),
        currency.clone(),
        Some(actual_start),
        Some(actual_end),
        method,
        Returns {
            twr: ReturnView {
                period: twr_period.map(|v| v.round_dp(STORED_PRECISION)),
                annualized: twr_annualized,
                series: if twr_period.is_some() {
                    series
                } else {
                    Vec::new()
                },
                unavailable_reason: twr_reason,
            },
            money_weighted: ReturnView {
                period: money_weighted.period.map(|v| v.round_dp(STORED_PRECISION)),
                // The same rate over a year, counted from the day the
                // measurement opens, so the two never disagree.
                annualized: if full {
                    money_weighted.annualized()
                } else {
                    None
                },
                series: money_weighted.series,
                unavailable_reason: money_weighted.reason,
            },
            return_on_cost: ReturnView {
                period: return_on_cost.map(|v| v.round_dp(STORED_PRECISION)),
                // How long the positions were held is not known: no yearly rate.
                annualized: None,
                series: if include_series && return_on_cost.is_some() {
                    return_on_cost_series(history)
                } else {
                    Vec::new()
                },
                unavailable_reason: return_on_cost_reason,
            },
        },
        attribution,
        risk,
        data_quality,
        holdings,
        false,
    );
    result.coverage_unavailable = coverage_unavailable;
    result.amounts = period_amounts(history, flows, holdings, is_all_time, opening);
    if holdings {
        result.basis_status = end_point.basis_status;
        result.holdings_flows_unavailable = holdings_flows_unavailable;
        // An incomplete book cost hides the gain amount: say why, rather than
        // leaving the amount unavailable without a reason.
        let basis_incomplete = matches!(
            result.basis_status,
            BasisStatus::Unknown | BasisStatus::PartialUnknown
        );
        let explained = result
            .data_quality
            .not_applicable_reasons
            .iter()
            .any(|note| {
                matches!(
                    note,
                    QualityNote::IncompleteBookBasis {
                        metric: Metric::Pnl,
                        ..
                    } | QualityNote::NonPositiveBookBasis {
                        metric: Metric::Pnl,
                        ..
                    }
                )
            });
        if basis_incomplete && !explained {
            result
                .data_quality
                .not_applicable_reasons
                .push(QualityNote::IncompleteBookBasis {
                    metric: Metric::Pnl,
                    subject: Subject::HoldingsScope,
                });
            refresh_quality_status(&mut result.data_quality);
        }
        refresh_summary(&mut result);
    }
    if profile == MeasureProfile::Dashboard {
        apply_dashboard_amount(&mut result, start_point, end_point, flows, opening);
    }
    result
}

/// The Dashboard shows the value change net of flows. From inception,
/// use the same opening capital as the return and its breakdown.
fn apply_dashboard_amount(
    result: &mut PerformanceResult,
    start: &DailyValuation,
    end: &DailyValuation,
    flows: &[PeriodFlow],
    opening: Opening,
) {
    if result.coverage_unavailable {
        gate_breakdown(result);
    } else if !result.is_holdings_mode {
        let opening_gain = match opening {
            Opening::Contribution => {
                let (money_in, money_out) = opening_capital(start);
                start.total_value_base - money_in + money_out
            }
            Opening::Close => Decimal::ZERO,
        };
        let net: Decimal = flows.iter().map(|f| f.net()).sum();
        let change = end.total_value_base - start.total_value_base - net;
        result.attribution = Attribution {
            unrealized_pnl_change: (change + opening_gain).round_dp(STORED_PRECISION),
            ..Attribution::default()
        };
    }
    refresh_summary(result);
}

pub(super) fn total_flows(flows: &[PeriodFlow]) -> (Decimal, Decimal) {
    flows
        .iter()
        .fold((Decimal::ZERO, Decimal::ZERO), |(i, o), f| {
            (i + f.inflow, o + f.outflow)
        })
}

pub(super) fn flows_for_attribution(
    flows: &[PeriodFlow],
    start_point: &DailyValuation,
    baseline: Baseline,
    opening: Opening,
) -> (Decimal, Decimal) {
    let (mut contributions, mut distributions) = total_flows(flows);
    if baseline == Baseline::Inception {
        // A synthetic opening close funds returns, but is not a contribution.
        let (money_in, money_out) = match opening {
            Opening::Contribution => opening_capital(start_point),
            Opening::Close => opening_money(start_point),
        };
        contributions += money_in;
        distributions += money_out;
    }
    (contributions, distributions)
}

pub(super) fn total_value_delta(
    start: &DailyValuation,
    end: &DailyValuation,
    baseline: Baseline,
) -> Decimal {
    if baseline == Baseline::Inception {
        end.total_value_base
    } else {
        end.total_value_base - start.total_value_base
    }
}

pub(super) fn residual_threshold(delta_total_value: Decimal, end_value: Decimal) -> Decimal {
    Decimal::ONE.max(
        delta_total_value
            .abs()
            .max(end_value.abs())
            .max(Decimal::ONE)
            * RESIDUAL_TOLERANCE_RATE,
    )
}

pub(super) fn component_total(attribution: &Attribution) -> Decimal {
    attribution.contributions - attribution.distributions + attribution.pnl()
}

pub(super) fn unreconciled_delta(delta_total_value: Decimal, attribution: &Attribution) -> Decimal {
    (delta_total_value - component_total(attribution)).round_dp(STORED_PRECISION)
}

pub(super) fn push_residual_diagnostic(
    quality: &mut DataQuality,
    unreconciled: Decimal,
    delta_total_value: Decimal,
    end_value: Decimal,
) {
    quality
        .warnings
        .retain(|w| !matches!(w, QualityNote::AttributionIncomplete { .. }));
    let threshold = residual_threshold(delta_total_value, end_value);
    if unreconciled.abs() > threshold {
        quality.warnings.push(QualityNote::AttributionIncomplete {
            difference: unreconciled.round_dp(STORED_PRECISION),
            tolerance: threshold.round_dp(STORED_PRECISION),
        });
    }
}

/// Legacy `unrealized_attribution_components`: local movement at the end
/// rate, and the FX residual, when the account is not in base currency.
pub(super) fn unrealized_components(
    start: &DailyValuation,
    end: &DailyValuation,
    baseline: Baseline,
    account_is_base: bool,
) -> (Decimal, Decimal) {
    let end_base = end.investment_market_value_base - end.cost_basis_base;
    let start_base = if baseline == Baseline::Inception {
        Decimal::ZERO
    } else {
        start.investment_market_value_base - start.cost_basis_base
    };
    let base_change = end_base - start_base;
    if account_is_base {
        return (base_change, Decimal::ZERO);
    }
    let start_local = if baseline == Baseline::Inception {
        Decimal::ZERO
    } else {
        start.investment_market_value - start.cost_basis
    };
    let local_change = (end.investment_market_value - end.cost_basis) - start_local;
    let Some(local_at_end_fx) = arith::mul(local_change, end.fx_rate_to_base) else {
        // Not separable into local movement and FX: all of it is movement.
        return (base_change, Decimal::ZERO);
    };
    (
        local_at_end_fx.round_dp(STORED_PRECISION),
        (base_change - local_at_end_fx).round_dp(STORED_PRECISION),
    )
}

pub(super) fn holdings_basis_is_complete(point: &DailyValuation) -> bool {
    matches!(
        point.basis_status,
        BasisStatus::Complete | BasisStatus::NotApplicable
    )
}

pub(super) fn holdings_all_time_unavailable_reason(
    end: &DailyValuation,
    metric: Metric,
    subject: Subject,
) -> Option<QualityNote> {
    if end.book_basis_base <= Decimal::ZERO {
        return Some(QualityNote::NonPositiveBookBasis { metric, subject });
    }
    if !holdings_basis_is_complete(end) {
        return Some(QualityNote::IncompleteBookBasis { metric, subject });
    }
    None
}

/// Gain over book cost at each close, for a holdings account over its full
/// history; a close without a value or a complete book cost holds the
/// previous value. The last point is the period's return on cost.
pub(super) fn return_on_cost_series(history: &[DailyValuation]) -> Vec<SeriesPoint> {
    let mut current = Decimal::ZERO;
    history
        .iter()
        .map(|day| {
            // The same book cost the headline accepts, so the last point
            // is the period's return.
            if !day.value_status.is_unavailable_for_returns()
                && holdings_basis_is_complete(day)
                && day.book_basis_base > Decimal::ZERO
            {
                if let Some(value) = arith::div(
                    day.total_value_base - day.book_basis_base,
                    day.book_basis_base,
                ) {
                    current = value.round_dp(STORED_PRECISION);
                }
            }
            SeriesPoint {
                date: day.date,
                value: current,
            }
        })
        .collect()
}

/// Legacy `compute_holdings_value_return`: gain versus ending book basis
/// (all time) or flow-adjusted value change over the starting value.
pub(super) fn holdings_return(
    start: &DailyValuation,
    end: &DailyValuation,
    flows: &[PeriodFlow],
    is_all_time: bool,
) -> (Option<Decimal>, Option<Decimal>) {
    if is_all_time {
        let end_book = end.book_basis_base;
        if end_book <= Decimal::ZERO || !holdings_basis_is_complete(end) {
            return (None, None);
        }
        let gain = end.total_value_base - end_book;
        return (Some(gain), arith::div(gain, end_book));
    }
    let start_value = start.total_value_base;
    let net_explicit: Decimal = flows
        .iter()
        .filter(|f| f.source.has_known_amount())
        .map(|f| f.net())
        .sum();
    let change = end.total_value_base - start_value - net_explicit;
    let value_return = (start_value > Decimal::ZERO)
        .then(|| arith::div(change, start_value))
        .flatten();
    (Some(change), value_return)
}

/// The amounts behind a period's return, from the same rows and flows the
/// percentages use: what the scope opened with, what went in and out, what
/// it closed with, and the gain left once the flows are taken out.
pub(super) fn period_amounts(
    history: &[DailyValuation],
    flows: &[PeriodFlow],
    holdings: bool,
    is_all_time: bool,
    opening: Opening,
) -> Amounts {
    let (Some(first), Some(end)) = (history.first(), history.last()) else {
        return Amounts::default();
    };
    let valued = |day: &DailyValuation| !day.value_status.is_unavailable_for_returns();
    let stored = |value: Decimal| value.round_dp(STORED_PRECISION);
    let end_value = valued(end).then_some(end.total_value_base);
    // Over its full history a holdings account has no opening value and no
    // dated flows: its gain is measured on what its positions cost.
    if holdings && is_all_time {
        let capital = Some(end.book_basis_base)
            .filter(|book| *book > Decimal::ZERO && holdings_basis_is_complete(end));
        return Amounts {
            gain: end_value
                .zip(capital)
                .map(|(value, book)| stored(value - book)),
            end_value: end_value.map(stored),
            capital: capital.map(stored),
            flows: FlowKnowledge::Inferred,
            ..Amounts::default()
        };
    }
    // The amounts open where the returns do: a history that starts with
    // income and no money put in opens on its funded close.
    let (start_index, opening) = funded_opening(history, flows, opening);
    let start = &history[start_index];
    let start_value = if opening == Opening::Contribution {
        Some(Decimal::ZERO)
    } else {
        valued(start).then_some(start.total_value_base)
    };
    let knowledge = if flows.iter().any(|f| f.source.is_unavailable_for_returns()) {
        FlowKnowledge::Missing
    } else if holdings || flows.iter().any(|f| f.source.is_degraded()) {
        FlowKnowledge::Inferred
    } else {
        FlowKnowledge::Confirmed
    };
    let measured_flows = flows.get(start_index..).unwrap_or_default();
    let (money_in, money_out) = if knowledge == FlowKnowledge::Missing {
        (None, None)
    } else if opening == Opening::Contribution {
        let (opened_in, opened_out) = opening_capital(first);
        let (money_in, money_out) = total_flows(measured_flows);
        (Some(money_in + opened_in), Some(money_out + opened_out))
    } else {
        let (money_in, money_out) = total_flows(measured_flows);
        (Some(money_in), Some(money_out))
    };
    let gain = match (start_value, money_in, money_out, end_value) {
        (Some(start), Some(money_in), Some(money_out), Some(end)) => {
            Some(end - start - money_in + money_out)
        }
        _ => None,
    };
    Amounts {
        start_date: (start_index > 0).then_some(start.date),
        start_value: start_value.map(stored),
        money_in: money_in.map(stored),
        money_out: money_out.map(stored),
        gain: gain.map(stored),
        end_value: end_value.map(stored),
        capital: None,
        flows: knowledge,
        parts: Vec::new(),
    }
}

/// The transfers of `scope` inside the measured period that are neither
/// matched nor marked external, oldest first. The first row of a period only
/// opens it, so a transfer on that day is outside.
pub(super) fn unclassified_transfers(
    inputs: &MeasureInputs<'_>,
    scope: &[AccountId],
    result: &PerformanceResult,
) -> Vec<UnclassifiedTransfer> {
    let (Some(start), Some(end)) = (result.period_start, result.period_end) else {
        return Vec::new();
    };
    let mut transfers: Vec<UnclassifiedTransfer> = inputs
        .effects
        .events
        .iter()
        .filter(|event| event.date > start && event.date <= end && scope.contains(&event.account))
        .filter_map(|event| {
            let flow = event.flow.as_ref()?;
            (flow.source == FlowSource::UnknownBoundaryTransfer).then(|| UnclassifiedTransfer {
                activity: event.source.clone(),
                account: event.account.clone(),
                date: event.date,
                amount: flow.unclassified,
                currency: event.currency.clone(),
                outflow: flow.leg_outflow,
            })
        })
        .collect();
    transfers.sort_by(|a, b| (a.date, &a.activity).cmp(&(b.date, &b.activity)));
    transfers.dedup_by(|a, b| a.activity == b.activity);
    transfers
}

pub(super) fn has_estimated_holdings_flows(flows: &[PeriodFlow]) -> bool {
    flows
        .iter()
        .any(|f| f.source.has_known_amount() && (!f.inflow.is_zero() || !f.outflow.is_zero()))
}

// -------------------------------------------------------- result shaping

pub(super) fn data_quality(
    warnings: Vec<QualityNote>,
    reasons: Vec<QualityNote>,
    no_data: bool,
) -> DataQuality {
    let status = if no_data {
        QualityStatus::NoData
    } else if !warnings.is_empty() || !reasons.is_empty() {
        QualityStatus::Partial
    } else {
        QualityStatus::Ok
    };
    DataQuality {
        status,
        warnings,
        not_applicable_reasons: reasons,
    }
}

pub(super) fn refresh_quality_status(quality: &mut DataQuality) {
    if matches!(
        quality.status,
        QualityStatus::NoData | QualityStatus::NotApplicable
    ) {
        return;
    }
    quality.status = if quality.warnings.is_empty() && quality.not_applicable_reasons.is_empty() {
        QualityStatus::Ok
    } else {
        QualityStatus::Partial
    };
}

#[allow(clippy::too_many_arguments)]
pub(super) fn build_result(
    scope: String,
    currency: Currency,
    period_start: Option<NaiveDate>,
    period_end: Option<NaiveDate>,
    method: ReturnMethod,
    returns: Returns,
    attribution: Attribution,
    risk: Risk,
    data_quality: DataQuality,
    is_holdings_mode: bool,
    is_mixed_tracking_mode: bool,
) -> PerformanceResult {
    let basis_status =
        if is_holdings_mode || is_mixed_tracking_mode || method == ReturnMethod::ValueReturn {
            BasisStatus::Complete
        } else {
            BasisStatus::NotApplicable
        };
    let mut result = PerformanceResult {
        scope,
        currency,
        period_start,
        period_end,
        method,
        returns,
        attribution,
        risk,
        data_quality,
        basis_status,
        summary: Summary {
            amount_status: SummaryStatus::Complete,
            ..Summary::default()
        },
        is_holdings_mode,
        is_mixed_tracking_mode,
        amounts: Amounts::default(),
        unclassified_transfers: Vec::new(),
        holdings_flows_unavailable: false,
        coverage_unavailable: false,
    };
    refresh_summary(&mut result);
    result
}

pub(super) fn summary_gated(result: &PerformanceResult) -> bool {
    result.holdings_flows_unavailable
        || result.coverage_unavailable
        || (result.is_holdings_mode
            && matches!(
                result.basis_status,
                BasisStatus::Unknown | BasisStatus::PartialUnknown
            ))
}

/// Clears the returns a gated scope cannot support, each with the reason
/// that applies to it.
pub(super) fn gate_returns(result: &mut PerformanceResult) {
    let gate = |view: &mut ReturnView, reason: QualityNote| {
        if view.period.is_some() || view.unavailable_reason.is_none() {
            *view = ReturnView::unavailable(reason);
        }
    };
    let returns = &mut result.returns;
    if result.coverage_unavailable {
        gate(
            &mut returns.money_weighted,
            QualityNote::CoverageUnavailable {
                metric: Metric::MoneyWeighted,
            },
        );
        gate(
            &mut returns.return_on_cost,
            QualityNote::CoverageUnavailable {
                metric: Metric::ReturnOnCost,
            },
        );
        // The transaction TWR excludes unvalued days itself; the chained
        // holdings return ends on the unvalued snapshot.
        if result.is_holdings_mode {
            gate(
                &mut returns.twr,
                QualityNote::CoverageUnavailable {
                    metric: Metric::Twr,
                },
            );
        }
    }
    if result.holdings_flows_unavailable {
        for (view, metric) in [
            (&mut returns.twr, Metric::Twr),
            (&mut returns.money_weighted, Metric::MoneyWeighted),
            (&mut returns.return_on_cost, Metric::ReturnOnCost),
        ] {
            gate(
                view,
                QualityNote::FlowsNotInferred {
                    metric,
                    subject: Subject::HoldingsScope,
                },
            );
        }
    }
    if result.is_holdings_mode
        && matches!(
            result.basis_status,
            BasisStatus::Unknown | BasisStatus::PartialUnknown
        )
    {
        gate(
            &mut returns.return_on_cost,
            QualityNote::IncompleteBookBasis {
                metric: Metric::ReturnOnCost,
                subject: Subject::HoldingsScope,
            },
        );
    }
}

pub(super) fn refresh_summary(result: &mut PerformanceResult) {
    let mut amount_available = result.summary.amount_status == SummaryStatus::Complete;
    if summary_gated(result) {
        amount_available = false;
        gate_returns(result);
    }
    let reasons: Vec<QualityNote> = result
        .data_quality
        .warnings
        .iter()
        .chain(result.data_quality.not_applicable_reasons.iter())
        .cloned()
        .collect();
    let amount = if !amount_available
        || matches!(
            result.method,
            ReturnMethod::NotApplicable | ReturnMethod::SymbolPriceBased
        )
        || matches!(
            result.data_quality.status,
            QualityStatus::NoData | QualityStatus::NotApplicable
        ) {
        None
    } else {
        Some(result.attribution.pnl())
    };
    let basis = if result.is_mixed_tracking_mode {
        SummaryBasis::Mixed
    } else if result.is_holdings_mode || result.method == ReturnMethod::ValueReturn {
        SummaryBasis::BookBasis
    } else if matches!(
        result.method,
        ReturnMethod::TimeWeighted | ReturnMethod::SymbolPriceBased
    ) {
        SummaryBasis::MarketValue
    } else {
        SummaryBasis::NotApplicable
    };
    result.summary = Summary {
        amount,
        basis,
        quality: result.data_quality.status,
        amount_status: if amount.is_some() {
            SummaryStatus::Complete
        } else {
            SummaryStatus::Unavailable
        },
        basis_status: result.basis_status,
        reasons,
    };
}

pub(super) fn unavailable_returns(reason: &QualityNote) -> Returns {
    Returns {
        twr: ReturnView::unavailable(reason.clone()),
        money_weighted: ReturnView::unavailable(reason.clone()),
        return_on_cost: ReturnView::unavailable(reason.clone()),
    }
}

pub(super) fn empty_response(
    scope: &str,
    currency: &Currency,
    start: Option<NaiveDate>,
    end: Option<NaiveDate>,
    reason: QualityNote,
) -> PerformanceResult {
    build_result(
        scope.to_string(),
        currency.clone(),
        start,
        end,
        ReturnMethod::NotApplicable,
        unavailable_returns(&reason),
        Attribution::default(),
        Risk::default(),
        DataQuality {
            status: QualityStatus::NoData,
            warnings: Vec::new(),
            not_applicable_reasons: vec![reason],
        },
        false,
        false,
    )
}

pub(super) fn partial_response(
    scope: &str,
    currency: &Currency,
    start: Option<NaiveDate>,
    end: Option<NaiveDate>,
    warning: QualityNote,
) -> PerformanceResult {
    build_result(
        scope.to_string(),
        currency.clone(),
        start,
        end,
        ReturnMethod::NotApplicable,
        unavailable_returns(&QualityNote::ScopeMetricsUnavailable),
        Attribution::default(),
        Risk::default(),
        DataQuality {
            status: QualityStatus::Partial,
            warnings: vec![warning],
            not_applicable_reasons: vec![QualityNote::ScopeMetricsUnavailable],
        },
        false,
        false,
    )
}
