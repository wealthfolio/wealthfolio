use std::collections::HashSet;

use chrono::NaiveDate;
use rust_decimal::Decimal;

use crate::arith;
use crate::error::EngineError;
use crate::model::*;
use crate::value::Window;

use super::attribution::finalize_attribution;
use super::money_weighted::{dietz_points, DietzPoint, Opening};
use super::twr::period_flows;
use super::{
    build_result, data_quality, has_estimated_holdings_flows, holdings_all_time_unavailable_reason,
    holdings_basis_is_complete, holdings_return, performance_core, period_amounts, refresh_summary,
    unavailable_returns, Baseline, MeasureInputs, MeasureProfile, PerformanceOptions, PeriodFlow,
    Seed, MIN_RETURN_BASE,
};

struct MixedComponent<'a> {
    scope: &'a [AccountId],
    account: AccountId,
    tracking: TrackingMode,
    history: Vec<DailyValuation>,
    opening: Opening,
}

struct ComponentMetrics {
    account: AccountId,
    start_date: NaiveDate,
    end_date: NaiveDate,
    amount: Option<Decimal>,
    /// Gain and the capital it was earned on, for the scope's ROI; a
    /// holdings account over its full history counts at cost (value less
    /// book cost, over book cost).
    gain: Option<Decimal>,
    capital: Option<Decimal>,
    holdings: bool,
    amounts: Amounts,
    contributes_to_scope: bool,
    coverage_unavailable: bool,
    basis_status: BasisStatus,
    attribution: Attribution,
    warnings: Vec<QualityNote>,
    reasons: Vec<QualityNote>,
}

/// A component's gain and the capital it was earned on, for the scope's
/// ROI: the average capital invested over the period (Modified Dietz), or
/// the book cost for a holdings account over its full history. The capital
/// is tested on the scope's total, so an account at zero, or one that took
/// out more than it held on average, still adds up.
pub(super) fn component_gain_and_capital(
    history: &[DailyValuation],
    flows: &[PeriodFlow],
    tracking: TrackingMode,
    is_all_time: bool,
    opening: Opening,
    amount: Option<Decimal>,
) -> (Option<Decimal>, Option<Decimal>) {
    // Like a single account's return, a component's gain needs both endpoints
    // valued.
    let unvalued = |day: Option<&DailyValuation>| {
        day.is_none_or(|d| d.value_status.is_unavailable_for_returns())
    };
    if unvalued(history.first()) || unvalued(history.last()) {
        return (None, None);
    }
    if tracking == TrackingMode::Holdings && is_all_time {
        let capital = history
            .last()
            .filter(|d| holdings_basis_is_complete(d))
            .map(|d| d.book_basis_base)
            .filter(|book| *book >= MIN_RETURN_BASE);
        return (amount.filter(|_| capital.is_some()), capital);
    }
    let holdings = tracking == TrackingMode::Holdings;
    match dietz_points(history, flows, holdings, opening)
        .ok()
        .and_then(|points| points.last().copied())
    {
        Some(point) => (Some(point.gain), Some(point.capital)),
        None => (None, None),
    }
}

/// Legacy `compute_mixed_scope_performance_from_account_histories_with_attribution`.
pub(super) fn mixed_scope_performance(
    inputs: &MeasureInputs<'_>,
    scope: &[AccountId],
    window: Window,
    profile: MeasureProfile,
    include_series: bool,
) -> Result<PerformanceResult, EngineError> {
    let is_all_time = window.start.is_none();
    // Legacy: dashboard requests measure components with the dashboard
    // profile, everything else with the summary profile.
    let component_profile = if profile == MeasureProfile::Dashboard {
        MeasureProfile::Dashboard
    } else {
        MeasureProfile::Summary
    };
    let base = inputs.base();
    let mut components: Vec<MixedComponent> = scope
        .iter()
        .map(|account| {
            let (history, opening) = inputs.measured_history(account, window);
            MixedComponent {
                scope: std::slice::from_ref(account),
                account: account.clone(),
                tracking: inputs.tracking(account),
                history,
                opening,
            }
        })
        .collect();

    let mut skipped = Vec::new();
    components.retain(|component| {
        let history = &component.history;
        if history.len() < 2 {
            skipped.push(QualityNote::MixedSkippedTwoPoints {
                account: component.account.as_str().to_string(),
            });
            return false;
        }
        if history
            .iter()
            .any(|d| d.total_value_base.is_sign_negative())
        {
            skipped.push(QualityNote::MixedSkippedNegative {
                account: component.account.as_str().to_string(),
            });
            return false;
        }
        true
    });

    // Net linked deliveries before measuring gain, capital and attribution.
    // An account-by-account sum loses the price change between delivery days.
    // Leave excluded accounts separate so they keep their own diagnostics.
    let trading: Vec<_> = components
        .iter()
        .filter(|c| {
            c.tracking != TrackingMode::Holdings
                && !c.history[0].value_status.is_unavailable_for_returns()
                && !c.history[c.history.len() - 1]
                    .value_status
                    .is_unavailable_for_returns()
        })
        .map(|c| c.account.clone())
        .collect();
    // Only linked accounts share a return window. An unrelated account
    // keeps its own opening capital, even when it started later.
    let mut groups: Vec<Vec<AccountId>> = Vec::new();
    for pair in &inputs.effects.pairs {
        if pair.in_account == pair.out_account
            || !trading.contains(&pair.in_account)
            || !trading.contains(&pair.out_account)
        {
            continue;
        }
        let leg = |source: &ActivityId| inputs.effects.events.iter().find(|e| e.source == *source);
        let (Some(incoming), Some(outgoing)) = (leg(&pair.transfer_in), leg(&pair.transfer_out))
        else {
            continue;
        };
        if !window.contains(incoming.date) && !window.contains(outgoing.date) {
            continue;
        }
        let (Some(received), Some(sent)) = (incoming.flow, outgoing.flow) else {
            continue;
        };
        // Cash with an FX difference needs the same netting as securities.
        // A flat cash transfer need not join independent return windows.
        if !pair.security && received.amount == sent.amount {
            continue;
        }
        // A new pair can join two previously independent groups.
        let mut group = vec![pair.in_account.clone(), pair.out_account.clone()];
        groups.retain(|members| {
            if members.contains(&pair.in_account) || members.contains(&pair.out_account) {
                group.extend_from_slice(members);
                false
            } else {
                true
            }
        });
        group.sort();
        group.dedup();
        groups.push(group);
    }
    for trading in &groups {
        match super::aggregate_scope(&inputs.effects, inputs.series, trading, window) {
            Ok(grouped) => {
                let mut history: Vec<_> = grouped.days.iter().map(DailyValuation::stored).collect();
                let baseline = inputs.attribution_baseline(false, window.start, trading);
                let opening = inputs.stamp_opening_flow(trading, baseline, &mut history);
                components.retain(|c| !trading.contains(&c.account));
                components.push(MixedComponent {
                    account: grouped.account,
                    scope: trading,
                    tracking: TrackingMode::Transactions,
                    history,
                    opening,
                });
            }
            Err(error) => skipped.push(QualityNote::ScopeHistoryIncomplete {
                detail: error.to_string(),
            }),
        }
    }

    let mut metrics = Vec::new();
    let mut series_unavailable = is_all_time;
    for component in &components {
        let history = &component.history;
        let start_point = &history[0];
        let end_point = &history[history.len() - 1];
        let contributes_to_scope = start_point.total_value_base > Decimal::ZERO
            || end_point.total_value_base > Decimal::ZERO;
        let mut coverage_unavailable = false;
        let mut warnings = Vec::new();
        let mut reasons = Vec::new();

        let holdings = component.tracking == TrackingMode::Holdings;
        let flows = period_flows(history);
        let (amount, attribution, basis_status, amounts) = if holdings {
            let flows_unavailable =
                !is_all_time && flows.iter().any(|f| f.source.is_unavailable_for_returns());
            let (amount, _) = if flows_unavailable {
                (None, None)
            } else {
                holdings_return(start_point, end_point, &flows, is_all_time)
            };
            if !is_all_time && has_estimated_holdings_flows(&flows) {
                warnings.push(QualityNote::MixedHoldingsFlowsEstimated {
                    account: component.account.as_str().to_string(),
                });
            }
            let mut attribution = Attribution::default();
            if let Some(amount) = amount {
                attribution.unrealized_pnl_change = amount.round_dp(STORED_PRECISION);
            } else if flows_unavailable {
                warnings.push(QualityNote::MixedExcludedFlows {
                    account: component.account.as_str().to_string(),
                });
                reasons.push(QualityNote::FlowsNotInferred {
                    metric: Metric::Pnl,
                    subject: Subject::HoldingsAccount(component.account.as_str().to_string()),
                });
            } else {
                let subject = Subject::HoldingsAccount(component.account.as_str().to_string());
                let reason =
                    holdings_all_time_unavailable_reason(end_point, Metric::Pnl, subject.clone())
                        .unwrap_or(QualityNote::PnlUnavailable { subject });
                warnings.push(QualityNote::MixedExcludedBasis {
                    account: component.account.as_str().to_string(),
                });
                reasons.push(reason);
            }
            let amounts = period_amounts(history, &flows, holdings, is_all_time, component.opening);
            (amount, attribution, end_point.basis_status, amounts)
        } else {
            let baseline = inputs.attribution_baseline(false, window.start, component.scope);
            let mut component_result = performance_core(
                history,
                &flows,
                PerformanceOptions {
                    holdings: false,
                    window_start: window.start,
                    baseline,
                    opening: component.opening,
                    include_series: false,
                    profile: component_profile,
                    account_is_base: component.scope.len() > 1
                        || inputs.account_is_base(&component.account),
                    currency: base,
                    risk_free: inputs.risk_free,
                },
            );
            component_result.scope = component.account.as_str().to_string();
            // The bounded series measures changes from the opening close; it
            // cannot represent a gain measured from inception.
            series_unavailable |= baseline == Baseline::Inception;
            if component_profile != MeasureProfile::Dashboard {
                let seed = if component.scope.len() > 1 {
                    super::scope_seed(inputs, &component_result, component.scope, baseline)
                } else {
                    Seed::default()
                };
                finalize_attribution(
                    inputs,
                    &mut component_result,
                    component.scope,
                    history,
                    baseline,
                    component.opening,
                    seed,
                );
            }
            coverage_unavailable = component_result.coverage_unavailable;
            warnings = component_result.data_quality.warnings;
            reasons = component_result.data_quality.not_applicable_reasons;
            (
                component_result.summary.amount,
                component_result.attribution,
                BasisStatus::NotApplicable,
                component_result.amounts,
            )
        };

        let (gain, capital) = if amount.is_some() {
            component_gain_and_capital(
                history,
                &flows,
                component.tracking,
                is_all_time,
                component.opening,
                amount,
            )
        } else {
            (None, None)
        };
        metrics.push(ComponentMetrics {
            account: component.account.clone(),
            start_date: start_point.date,
            end_date: end_point.date,
            amount,
            gain,
            capital,
            holdings,
            amounts,
            contributes_to_scope,
            coverage_unavailable,
            basis_status,
            attribution,
            warnings,
            reasons,
        });
    }
    Ok(build_mixed_result(
        &components,
        &metrics,
        skipped,
        base,
        window.start,
        include_series,
        series_unavailable,
    ))
}

fn build_mixed_result(
    components: &[MixedComponent<'_>],
    metrics: &[ComponentMetrics],
    skipped: Vec<QualityNote>,
    currency: &Currency,
    start_opt: Option<NaiveDate>,
    include_series: bool,
    series_unavailable: bool,
) -> PerformanceResult {
    let mut attribution = Attribution::default();
    let mut summary_amount = Decimal::ZERO;
    let mut gain = Decimal::ZERO;
    let mut capital = Decimal::ZERO;
    let mut warnings = vec![QualityNote::MixedScope];
    warnings.extend(skipped);
    let mut reasons = vec![
        QualityNote::MixedTwrNotApplicable,
        QualityNote::MixedMoneyWeightedNotApplicable,
    ];
    // A missing conversion in one transaction account invalidates the
    // combined gain, even if the other components have known amounts.
    let coverage_unavailable = metrics
        .iter()
        .any(|component| component.coverage_unavailable);
    let mut coverage_complete = !coverage_unavailable;
    // Gain and capital of the transactions accounts, then of the holdings
    // accounts; the amounts of the accounts the ROI is measured on.
    let mut parts = [(Decimal::ZERO, Decimal::ZERO); 2];
    let mut amounts = Amounts {
        start_value: Some(Decimal::ZERO),
        money_in: Some(Decimal::ZERO),
        money_out: Some(Decimal::ZERO),
        end_value: Some(Decimal::ZERO),
        ..Amounts::default()
    };

    if metrics.is_empty() {
        reasons.push(QualityNote::TwoValuationPointsRequired);
        let mut result = build_result(
            String::new(),
            currency.clone(),
            start_opt,
            None,
            ReturnMethod::NotApplicable,
            unavailable_returns(&QualityNote::TwoValuationPointsRequired),
            Attribution::default(),
            Risk::default(),
            data_quality(warnings, reasons, true),
            false,
            true,
        );
        result.basis_status = BasisStatus::Unknown;
        refresh_summary(&mut result);
        return result;
    }

    let mut actual_start = metrics[0].start_date;
    let mut actual_end = metrics[0].end_date;
    for component in metrics {
        actual_start = actual_start.min(component.start_date);
        actual_end = actual_end.max(component.end_date);
        warnings.extend(component.warnings.iter().cloned());
        reasons.extend(component.reasons.iter().cloned());
        if let Some(amount) = component.amount {
            summary_amount += amount;
            add_attribution(&mut attribution, &component.attribution);
        }
        match (component.capital, component.gain) {
            (Some(value), Some(component_gain)) => {
                capital += value;
                gain += component_gain;
                let part = &mut parts[usize::from(component.holdings)];
                part.0 += component_gain;
                part.1 += value;
                add_amounts(&mut amounts, &component.amounts);
            }
            _ if component.amount.is_none() && component.contributes_to_scope => {
                coverage_complete = false;
                warnings.push(QualityNote::MixedPercentExcluded {
                    account: component.account.as_str().to_string(),
                });
            }
            _ if component.amount.is_some() => {
                coverage_complete = false;
                warnings.push(QualityNote::MixedPercentNoDenominator {
                    account: component.account.as_str().to_string(),
                });
            }
            _ => {}
        }
    }

    let value_return = if !coverage_complete {
        reasons.push(QualityNote::MixedCoverageDiffers);
        None
    } else if capital >= MIN_RETURN_BASE {
        let value_return = arith::div(gain, capital);
        if value_return.is_none() {
            reasons.push(QualityNote::MixedReturnOutOfRange);
        }
        value_return
    } else {
        reasons.push(QualityNote::MixedNonPositiveDenominators);
        None
    };

    let mut series = Vec::new();
    if include_series && value_return.is_some() {
        if series_unavailable {
            warnings.push(QualityNote::MixedSeriesUnavailable);
        } else {
            series = mixed_bounded_series(components, actual_start);
        }
    }

    let residual = summary_amount - attribution.pnl();
    // Storage rounding across components can leave a sub-cent difference.
    if residual.abs() >= Decimal::new(1, 2) {
        warnings.push(QualityNote::MixedAttributionUnreconciled {
            delta: residual.round_dp(STORED_PRECISION),
        });
    }

    let mut result = build_result(
        String::new(),
        currency.clone(),
        Some(actual_start),
        Some(actual_end),
        ReturnMethod::ValueReturn,
        Returns {
            twr: ReturnView::unavailable(QualityNote::MixedTwrNotApplicable),
            // A holdings account has no recorded deposits or withdrawals, so
            // the scope has no dated cash flows to solve a rate on.
            money_weighted: ReturnView::unavailable(QualityNote::MixedMoneyWeightedNotApplicable),
            // The scope's one figure: its accounts' gains over the capital
            // they were earned on. How long that capital was held is not
            // known for a holdings account, so it has no yearly rate.
            return_on_cost: ReturnView {
                period: value_return.map(|v| v.round_dp(STORED_PRECISION)),
                annualized: None,
                series,
                unavailable_reason: value_return
                    .is_none()
                    .then(|| reasons.last().cloned())
                    .flatten(),
            },
        },
        attribution,
        Risk::default(),
        data_quality(warnings, reasons, false),
        false,
        true,
    );
    // The amounts stand behind the ROI: without it there is nothing to show.
    if value_return.is_some() {
        let stored = |value: Decimal| value.round_dp(STORED_PRECISION);
        amounts.gain = Some(stored(gain));
        amounts.capital = Some(stored(capital));
        amounts.parts = [TrackingMode::Transactions, TrackingMode::Holdings]
            .into_iter()
            .zip(parts)
            .map(|(tracking, (gain, capital))| AmountsPart {
                tracking,
                gain: stored(gain),
                capital: stored(capital),
            })
            .collect();
        result.amounts = amounts;
    }
    result.basis_status = metrics
        .iter()
        .map(|m| m.basis_status)
        .fold(BasisStatus::NotApplicable, BasisStatus::combine);
    result.coverage_unavailable = coverage_unavailable;
    let amount_available = metrics.iter().any(|m| m.amount.is_some());
    result.summary.amount_status = if amount_available {
        SummaryStatus::Complete
    } else {
        SummaryStatus::Unavailable
    };
    refresh_summary(&mut result);
    if result.summary.amount.is_some() {
        result.summary.amount = Some(summary_amount.round_dp(STORED_PRECISION));
    }
    result
}

/// Adds one account's amounts to a scope's: an amount one account lacks is
/// lacking for the scope, and the weakest knowledge of the flows marks it.
fn add_amounts(total: &mut Amounts, part: &Amounts) {
    let add = |total: &mut Option<Decimal>, part: Option<Decimal>| {
        *total = total.zip(part).map(|(total, part)| total + part);
    };
    add(&mut total.start_value, part.start_value);
    add(&mut total.money_in, part.money_in);
    add(&mut total.money_out, part.money_out);
    add(&mut total.end_value, part.end_value);
    total.flows = total.flows.combine(part.flows);
}

fn add_attribution(target: &mut Attribution, source: &Attribution) {
    target.contributions += source.contributions;
    target.distributions += source.distributions;
    target.income += source.income;
    target.realized_pnl += source.realized_pnl;
    target.unrealized_pnl_change += source.unrealized_pnl_change;
    target.fx_effect += source.fx_effect;
    target.fees += source.fees;
    target.taxes += source.taxes;
}

/// A component's gain and capital at each close, signed as the headline
/// counts them: the scope adds them up before judging the capital.
fn mixed_component_series(component: &MixedComponent<'_>) -> Vec<DietzPoint> {
    let history = &component.history;
    let flows = period_flows(history);
    let holdings = component.tracking == TrackingMode::Holdings;
    if holdings && flows.iter().any(|f| f.source.is_unavailable_for_returns()) {
        return Vec::new();
    }
    // The bounded series only exists when no component starts at its
    // inception, so every component opens on its first close. An unvalued
    // close carries a partial value: the component holds its last point.
    let unvalued: HashSet<NaiveDate> = history
        .iter()
        .filter(|day| day.value_status.is_unavailable_for_returns())
        .map(|day| day.date)
        .collect();
    let mut points = dietz_points(history, &flows, holdings, Opening::Close).unwrap_or_default();
    points.retain(|point| !unvalued.contains(&point.date));
    points
}

fn mixed_bounded_series(
    components: &[MixedComponent<'_>],
    actual_start: NaiveDate,
) -> Vec<SeriesPoint> {
    let component_series: Vec<Vec<DietzPoint>> =
        components.iter().map(mixed_component_series).collect();
    let mut dates: Vec<NaiveDate> = component_series
        .iter()
        .flat_map(|s| s.iter().map(|p| p.date))
        .filter(|d| *d >= actual_start)
        .collect();
    dates.push(actual_start);
    dates.sort_unstable();
    dates.dedup();

    let mut series = Vec::with_capacity(dates.len());
    let mut cursors: Vec<Option<usize>> = vec![None; component_series.len()];
    for date in dates {
        if date == actual_start {
            series.push(SeriesPoint {
                date,
                value: Decimal::ZERO,
            });
            continue;
        }
        let mut gain = Decimal::ZERO;
        let mut capital = Decimal::ZERO;
        for (index, points) in component_series.iter().enumerate() {
            let mut next = cursors[index].map_or(0, |i| i + 1);
            while next < points.len() && points[next].date <= date {
                cursors[index] = Some(next);
                next += 1;
            }
            if let Some(point) = cursors[index].map(|i| &points[i]) {
                gain += point.gain;
                capital += point.capital;
            }
        }
        if let Some(value) = (capital >= MIN_RETURN_BASE)
            .then(|| arith::div(gain, capital))
            .flatten()
        {
            series.push(SeriesPoint {
                date,
                value: value.round_dp(STORED_PRECISION),
            });
        }
    }
    series
}

#[cfg(test)]
#[path = "fork_mixed.rs"]
mod fork_mixed;
