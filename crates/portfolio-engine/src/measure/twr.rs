use chrono::NaiveDate;
use rust_decimal::prelude::{FromPrimitive, ToPrimitive};
use rust_decimal::{Decimal, MathematicalOps};
use rust_decimal_macros::dec;

use crate::arith;
use crate::model::*;

use super::{
    PeriodFlow, ReturnSample, RiskFreeRate, RiskSample, TwrComputation, DAYS_PER_YEAR,
    MAX_RISK_FREE_QUOTE_GAP_DAYS, MIN_ANNUALIZATION_DAYS, MIN_RETURN_BASE,
};

/// Each day's external flow as the value stage stamped it, with its
/// provenance: measure infers nothing from stored rows.
pub(super) fn period_flows(history: &[DailyValuation]) -> Vec<PeriodFlow> {
    history
        .iter()
        .skip(1)
        .map(|day| PeriodFlow {
            date: day.date,
            inflow: day.flow.inflow_base,
            outflow: day.flow.outflow_base,
            source: day.flow.source,
        })
        .collect()
}

pub(super) fn flow_quality_warnings(flows: &[PeriodFlow]) -> Vec<QualityNote> {
    let mut warnings = Vec::new();
    if flows
        .iter()
        .any(|f| f.source == FlowSource::NetContributionFallback)
    {
        warnings.push(QualityNote::NetContributionFlows);
    }
    if flows.iter().any(|f| f.source.is_degraded()) {
        warnings.push(QualityNote::DegradedFlowProvenance);
    }
    warnings
}

/// Money has come in by this close: a contribution, in either currency (a
/// conversion can round the base amount away).
pub(super) fn contributed(day: &DailyValuation) -> bool {
    day.net_contribution_base > Decimal::ZERO || day.net_contribution > Decimal::ZERO
}

/// The close a history measured from inception is funded on: the first one
/// with money contributed, or the close before the first money comes in
/// (a deposit, or any inflow such as a transfer from another account).
/// Income earned before it has no capital behind it, so both return methods
/// start here. `None` when no money ever comes in.
pub(super) fn funded_index(history: &[DailyValuation], flows: &[PeriodFlow]) -> Option<usize> {
    (0..history.len()).find(|&index| {
        let day = &history[index];
        contributed(day)
            || (index == 0 && day.flow.inflow_base > Decimal::ZERO)
            || flows
                .get(index)
                .is_some_and(|flow| flow.inflow > Decimal::ZERO)
    })
}

/// `from_inception`: the period starts when the scope does, so the chain
/// waits for money to come in; a later period starts already funded.
pub(super) fn time_weighted_returns(
    history: &[DailyValuation],
    flows: &[PeriodFlow],
    from_inception: bool,
) -> TwrComputation {
    let mut factor = Decimal::ONE;
    let mut samples = Vec::new();
    let mut warnings = Vec::new();
    let mut reasons = Vec::new();
    let mut chain_started = false;
    let mut chain_start = None;
    let mut warned_partial = false;
    // From inception the chain waits for money to come in; a later period
    // starts already funded.
    let funded_from = if from_inception {
        funded_index(history, flows)
    } else {
        Some(0)
    };

    let excluded = |factor: Decimal| ReturnSample {
        twr: Decimal::ZERO,
        cumulative: factor - Decimal::ONE,
        excluded: true,
    };

    for (index, (pair, flow)) in history.windows(2).zip(flows).enumerate() {
        let (prev, curr) = (&pair[0], &pair[1]);
        let prev_value = prev.total_value_base;
        let curr_value = curr.total_value_base;

        if flow.source.is_unavailable_for_returns() {
            reasons.push(QualityNote::TwrUnknownFlow { date: curr.date });
            samples.push((curr.date, excluded(factor)));
            continue;
        }
        if prev.value_status.is_unavailable_for_returns()
            || curr.value_status.is_unavailable_for_returns()
        {
            reasons.push(QualityNote::TwrCoverageUnavailable { date: curr.date });
            samples.push((curr.date, excluded(factor)));
            continue;
        }
        if !warned_partial && (prev.value_status.is_degraded() || curr.value_status.is_degraded()) {
            warnings.push(QualityNote::PartialUnpricedRows);
            warned_partial = true;
        }

        // A contiguous negative prefix before the chain starts is skipped;
        // afterwards any negative value is fatal.
        let leading_negative_prefix = !chain_started && prev_value.is_sign_negative();
        if (prev_value.is_sign_negative() || curr_value.is_sign_negative())
            && !leading_negative_prefix
        {
            reasons.push(QualityNote::TwrNegativeValue { date: curr.date });
            samples.push((curr.date, excluded(factor)));
            continue;
        }

        let denominator = prev_value + flow.inflow;
        let benign_low_base = denominator >= Decimal::ZERO && denominator < MIN_RETURN_BASE;
        if denominator < Decimal::ZERO && (chain_started || prev_value > Decimal::ZERO) {
            reasons.push(QualityNote::TwrNegativeDenominator { date: curr.date });
            samples.push((curr.date, excluded(factor)));
            continue;
        }
        // The chain starts once money has come in: closes funded only by
        // income before the first deposit are too small a base to compound
        // (a few dollars of dividends would multiply into thousands of percent).
        let funded = funded_from.is_some_and(|from| index >= from);
        if !chain_started && (prev_value <= Decimal::ZERO || benign_low_base || !funded) {
            samples.push((
                curr.date,
                ReturnSample {
                    twr: Decimal::ZERO,
                    cumulative: Decimal::ZERO,
                    excluded: true,
                },
            ));
            continue;
        }
        if !chain_started {
            chain_start = Some(prev.date);
        }
        chain_started = true;

        // A near-zero positive denominator is a dormant/dust day: pause
        // compounding without nulling the headline.
        let step = if benign_low_base {
            Some((Decimal::ZERO, factor))
        } else {
            arith::div(
                curr_value + flow.outflow - prev_value - flow.inflow,
                denominator,
            )
            .and_then(|twr| arith::mul(factor, Decimal::ONE + twr).map(|next| (twr, next)))
        };
        let Some((twr, next_factor)) = step else {
            reasons.push(QualityNote::TwrOutOfRange { date: curr.date });
            samples.push((curr.date, excluded(factor)));
            continue;
        };
        factor = next_factor;
        samples.push((
            curr.date,
            ReturnSample {
                twr,
                cumulative: factor - Decimal::ONE,
                excluded: benign_low_base,
            },
        ));
    }

    let cumulative = if !chain_started {
        reasons.push(QualityNote::TwrNoChain);
        None
    } else if !reasons.is_empty() {
        None
    } else {
        Some(factor - Decimal::ONE)
    };
    TwrComputation {
        start: chain_start,
        cumulative,
        samples,
        warnings,
        reasons,
    }
}

pub(super) fn annualize(
    start: NaiveDate,
    end: NaiveDate,
    value: Option<Decimal>,
) -> Option<Decimal> {
    annualize_from(MIN_ANNUALIZATION_DAYS, start, end, value)
}

/// `annualize` with the shortest span that counts as a year given.
pub(super) fn annualize_from(
    min_days: i64,
    start: NaiveDate,
    end: NaiveDate,
    value: Option<Decimal>,
) -> Option<Decimal> {
    if (end - start).num_days() < min_days {
        return None;
    }
    value.and_then(|v| annualized_return(start, end, v).map(|a| a.round_dp(STORED_PRECISION)))
}

/// `None` when the power overflows `Decimal` (a >100x move inside a short
/// window): the annualised figure is not representable, so it is not
/// applicable rather than a panic.
pub(super) fn annualized_return(
    start: NaiveDate,
    end: NaiveDate,
    total_return: Decimal,
) -> Option<Decimal> {
    if start > end {
        return Some(Decimal::ZERO);
    }
    if total_return <= dec!(-1) {
        return Some(dec!(-1));
    }
    let days = (end - start).num_days();
    if days <= 0 {
        return Some(total_return);
    }
    let years = Decimal::from(days) / DAYS_PER_YEAR;
    let base = Decimal::ONE + total_return;
    if base <= Decimal::ZERO {
        return Some(dec!(-1));
    }
    base.checked_powd(Decimal::ONE / years)
        .map(|p| p - Decimal::ONE)
}

/// Observations a year implied by the periods the samples actually cover:
/// 365.25 for a calendar-daily series, about 252 for trading days, correct
/// for gapped and weekly series too.
pub(super) fn periods_per_year(samples: &[RiskSample]) -> Option<Decimal> {
    let covered_days = samples
        .iter()
        .try_fold(0i64, |total, sample| total.checked_add(sample.period_days))?;
    if samples.is_empty() || covered_days <= 0 {
        return None;
    }
    arith::div(
        Decimal::from(samples.len()) * DAYS_PER_YEAR,
        Decimal::from(covered_days),
    )
}

/// The samples that have a log return, with it. A loss of 100% or more has
/// none, so it is left out.
fn usable_log_returns(samples: &[RiskSample]) -> (Vec<RiskSample>, Vec<Decimal>) {
    samples
        .iter()
        .filter_map(|sample| {
            let factor = Decimal::ONE + sample.simple_return;
            if factor <= Decimal::ZERO {
                return None;
            }
            let log_return = factor.to_f64().and_then(|f| Decimal::from_f64(f.ln()))?;
            Some((*sample, log_return))
        })
        .unzip()
}

/// Annualised standard deviation of log returns, scaled by the frequency of
/// the samples the variance is taken over.
pub(super) fn volatility(samples: &[RiskSample]) -> Option<Decimal> {
    let (usable, log_returns) = usable_log_returns(samples);
    log_volatility(&usable, &log_returns)
}

fn log_volatility(samples: &[RiskSample], log_returns: &[Decimal]) -> Option<Decimal> {
    if log_returns.len() < 2 {
        return None;
    }
    let count = Decimal::from(log_returns.len());
    let mean = log_returns.iter().sum::<Decimal>() / count;
    let sum_squared: Decimal = log_returns
        .iter()
        .map(|r| {
            let diff = *r - mean;
            diff * diff
        })
        .sum();
    let variance = sum_squared / (count - Decimal::ONE);
    if variance.is_sign_negative() {
        return None;
    }
    let period = variance.sqrt().unwrap_or(Decimal::ZERO);
    let factor = periods_per_year(samples)?.sqrt()?;
    Some((period * factor).round_dp(STORED_PRECISION))
}

/// A yearly rate in log terms, `ln(1 + rate)`: a period earns its share of
/// it by the calendar days it covers, as `periods_per_year` counts them.
/// `None` for a rate of -100% or less, which has no log return.
pub(super) fn yearly_log_rate(rate: Decimal) -> Option<Decimal> {
    let factor = Decimal::ONE + rate;
    if factor <= Decimal::ZERO {
        return None;
    }
    // `ln_1p` keeps a small rate's digits that `1 + rate` would round away.
    // Nearer -100%, the rate's own float loses the factor's digits instead,
    // so the factor, which Decimal holds exactly, takes the logarithm.
    let log = if rate > dec!(-0.5) {
        rate.to_f64()?.ln_1p()
    } else {
        factor.to_f64()?.ln()
    };
    Decimal::from_f64(log)
}

/// Root mean square of shortfalls, averaged over all observations. Unrounded
/// so a small but measurable divisor is not lost.
fn downside_deviation(samples: &[RiskSample], excess: &[Decimal]) -> Option<Decimal> {
    let sum_squared: Decimal = excess
        .iter()
        .filter(|shortfall| shortfall.is_sign_negative())
        .map(|shortfall| *shortfall * *shortfall)
        .sum();
    let period = (sum_squared / Decimal::from(excess.len())).sqrt()?;
    if period.is_zero() {
        return None;
    }
    let factor = periods_per_year(samples)?.sqrt()?;
    Some(period * factor)
}

/// Each pair of closes accrues evenly in log terms between their dates.
fn security_log_return(
    closes: &[(NaiveDate, Decimal)],
    start: NaiveDate,
    end: NaiveDate,
) -> Option<Decimal> {
    if start > end {
        return None;
    }
    let opening = closes
        .partition_point(|(date, _)| *date <= start)
        .checked_sub(1)?;
    if closes[opening].0 == end {
        return (closes[opening].1 > Decimal::ZERO).then_some(Decimal::ZERO);
    }
    let mut total = Decimal::ZERO;
    for pair in closes[opening..].windows(2) {
        let (before, from) = pair[0];
        let (after, to) = pair[1];
        let days = (after - before).num_days();
        if !(1..=MAX_RISK_FREE_QUOTE_GAP_DAYS).contains(&days)
            || from <= Decimal::ZERO
            || to <= Decimal::ZERO
        {
            return None;
        }
        let covered = (end.min(after) - start.max(before)).num_days();
        let log = Decimal::from_f64((to.to_f64()? / from.to_f64()?).ln())?;
        total += log * Decimal::from(covered) / Decimal::from(days);
        if after >= end {
            return Some(total);
        }
    }
    None
}

/// The annualised return the ratios divide, or why there is none: a window
/// shorter than `min_days`, or a return missing over a longer one.
pub(super) fn ratio_return(
    annualized: Option<Decimal>,
    start: NaiveDate,
    end: NaiveDate,
    min_days: i64,
) -> Result<Decimal, RatioNote> {
    annualized.ok_or(if (end - start).num_days() < min_days {
        RatioNote::UnderAYear
    } else {
        RatioNote::IncompleteHistory
    })
}

/// `ratio_return` is the annualised return the caller reports for the same
/// window, or why it has none. Calmar, Sharpe and Sortino divide it, so they
/// agree with it and are absent, with that reason, whenever it is. Sharpe and
/// Sortino divide the part of it above `risk_free`.
pub(super) fn risk_from_samples(
    samples: &[RiskSample],
    opening_date: Option<NaiveDate>,
    (start, end): (NaiveDate, NaiveDate),
    ratio_return: Result<Decimal, RatioNote>,
    risk_free: RiskFreeRate<'_>,
) -> Risk {
    let security_rate = match risk_free {
        RiskFreeRate::Security(security) => security
            .closes
            .as_ref()
            .map_err(|note| *note)
            .and_then(|closes| {
                let log = security_log_return(closes, start, end)
                    .ok_or(RatioNote::RiskFreePricesMissing)?;
                if start == end {
                    return Ok(None);
                }
                let annual_log = log * DAYS_PER_YEAR / Decimal::from((end - start).num_days());
                annual_log
                    .to_f64()
                    .and_then(|log| Decimal::from_f64(log.exp_m1()))
                    .map(Some)
                    .ok_or(RatioNote::IncompleteHistory)
            }),
        _ => Ok(None),
    };
    let missing_prices = security_rate
        .err()
        .filter(|note| *note == RatioNote::RiskFreePricesMissing);
    let mut risk = Risk {
        volatility: volatility(samples),
        period_count: Some(samples.len()),
        risk_free_rate: match risk_free {
            RiskFreeRate::Zero => None,
            RiskFreeRate::Yearly(rate) | RiskFreeRate::OtherCurrency(rate) => Some(rate),
            RiskFreeRate::Security(_) => security_rate.ok().flatten(),
        },
        risk_free_asset: match risk_free {
            RiskFreeRate::Security(security) => Some(security.asset.clone()),
            _ => None,
        },
        sharpe_unavailable_reason: missing_prices,
        sortino_unavailable_reason: missing_prices,
        ..Risk::default()
    };
    if samples.is_empty() {
        return risk;
    }
    let mut cumulative = Decimal::ONE;
    let mut peak_value = Decimal::ONE;
    let mut peak_date = opening_date.unwrap_or(samples[0].date);
    let mut max_drawdown = Decimal::ZERO;
    let mut max_peak_date = peak_date;
    let mut trough_date = samples[0].date;
    let mut recovery_date = None;
    let mut in_max_drawdown = false;
    for sample in samples {
        // A path outside the kernel range has no drawdown to report.
        let Some(next) = arith::mul(cumulative, Decimal::ONE + sample.simple_return) else {
            return risk;
        };
        cumulative = next;
        if cumulative >= peak_value {
            peak_value = cumulative;
            peak_date = sample.date;
            if in_max_drawdown && recovery_date.is_none() {
                recovery_date = Some(sample.date);
            }
        }
        if peak_value > Decimal::ZERO {
            let drawdown = (cumulative - peak_value) / peak_value;
            if drawdown < max_drawdown {
                max_drawdown = drawdown;
                max_peak_date = peak_date;
                trough_date = sample.date;
                recovery_date = None;
                in_max_drawdown = true;
            }
        }
    }
    let duration_end = recovery_date.unwrap_or(trough_date);
    let max_drawdown = max_drawdown.round_dp(STORED_PRECISION);
    risk.max_drawdown = Some(max_drawdown);
    risk.peak_date = Some(max_peak_date);
    risk.trough_date = Some(trough_date);
    risk.recovery_date = recovery_date;
    risk.drawdown_duration_days = Some((duration_end - max_peak_date).num_days());
    let annualized = match ratio_return {
        Ok(annualized) => annualized,
        Err(note) => {
            risk.calmar_unavailable_reason = Some(note);
            risk.sharpe_unavailable_reason.get_or_insert(note);
            risk.sortino_unavailable_reason.get_or_insert(note);
            return risk;
        }
    };
    risk.calmar_ratio = calmar_ratio(annualized, max_drawdown);
    if max_drawdown.is_zero() {
        risk.calmar_unavailable_reason = Some(RatioNote::NoDrawdown);
    }
    // A loss of 100% or more is in the return but has no log return, so the
    // deviations leave it out and cannot divide that return.
    let (_, log_returns) = usable_log_returns(samples);
    if log_returns.len() < samples.len() {
        risk.sharpe_unavailable_reason
            .get_or_insert(RatioNote::TotalLoss);
        risk.sortino_unavailable_reason
            .get_or_insert(RatioNote::TotalLoss);
        return risk;
    }
    // Neither deviation can be taken from a single return.
    if samples.len() < 2 {
        risk.sharpe_unavailable_reason
            .get_or_insert(RatioNote::IncompleteHistory);
        risk.sortino_unavailable_reason
            .get_or_insert(RatioNote::IncompleteHistory);
        return risk;
    }
    // Sharpe and Sortino measure the return above the risk-free rate: 0%
    // without one. A rate set for another currency says nothing about what
    // cash in this series' currency earns.
    let adjusted = match risk_free {
        RiskFreeRate::Security(security) => security
            .closes
            .as_ref()
            .map_err(|note| *note)
            .and_then(|closes| {
                let rate = security_rate?.ok_or(RatioNote::IncompleteHistory)?;
                let returns = samples
                    .iter()
                    .zip(log_returns)
                    .map(|(sample, log)| {
                        let previous = sample
                            .date
                            .checked_sub_signed(chrono::Duration::days(sample.period_days))?;
                        Some(log - security_log_return(closes, previous, sample.date)?)
                    })
                    .collect::<Option<Vec<_>>>()
                    .ok_or(RatioNote::RiskFreePricesMissing)?;
                risk.sharpe_volatility = log_volatility(samples, &returns);
                Ok((rate, returns))
            }),
        RiskFreeRate::OtherCurrency(_) => Err(RatioNote::OtherCurrency),
        RiskFreeRate::Zero | RiskFreeRate::Yearly(_) => {
            let rate = risk.risk_free_rate.unwrap_or(Decimal::ZERO);
            yearly_log_rate(rate)
                .ok_or(RatioNote::TotalLoss)
                .map(|log_rate| {
                    let returns = samples
                        .iter()
                        .zip(log_returns)
                        .map(|(sample, log)| {
                            log - log_rate * Decimal::from(sample.period_days) / DAYS_PER_YEAR
                        })
                        .collect();
                    (rate, returns)
                })
        }
    };
    let (rate, returns) = match adjusted {
        Ok(adjusted) => adjusted,
        Err(note) => {
            risk.sharpe_unavailable_reason = Some(note);
            risk.sortino_unavailable_reason = Some(note);
            return risk;
        }
    };
    let excess = annualized - rate;
    let volatility = if matches!(risk_free, RiskFreeRate::Security(_)) {
        risk.sharpe_volatility
    } else {
        risk.volatility
    };
    risk.sharpe_ratio = return_over(excess, volatility);
    if volatility.is_none_or(|volatility| volatility.is_zero()) {
        risk.sharpe_unavailable_reason = Some(RatioNote::NoVolatility);
    }
    let downside = downside_deviation(samples, &returns);
    risk.sortino_ratio = return_over(excess, downside);
    if downside.is_none() {
        risk.sortino_unavailable_reason = Some(
            if rate.is_zero() && !matches!(risk_free, RiskFreeRate::Security(_)) {
                RatioNote::NoLosses
            } else {
                RatioNote::NoneBelowRiskFree
            },
        );
    }
    risk
}

pub(super) fn single_point_risk(date: Option<NaiveDate>, risk_free: RiskFreeRate<'_>) -> Risk {
    match (date, risk_free) {
        (Some(date), RiskFreeRate::Security(security)) => {
            let mut risk = risk_from_samples(
                &[],
                Some(date),
                (date, date),
                Err(RatioNote::IncompleteHistory),
                risk_free,
            );
            let reason = security
                .closes
                .as_ref()
                .err()
                .copied()
                .unwrap_or(RatioNote::IncompleteHistory);
            risk.sharpe_unavailable_reason.get_or_insert(reason);
            risk.sortino_unavailable_reason.get_or_insert(reason);
            risk
        }
        _ => Risk::default(),
    }
}

/// Annualised return over an annualised deviation; undefined without one.
fn return_over(annualized_return: Decimal, deviation: Option<Decimal>) -> Option<Decimal> {
    deviation
        .filter(|deviation| !deviation.is_zero())
        .and_then(|deviation| arith::div(annualized_return, deviation))
        .map(|value| value.round_dp(STORED_PRECISION))
}

/// Annualised return over the depth of the maximum drawdown as reported;
/// undefined without a drawdown to divide by.
fn calmar_ratio(annualized_return: Decimal, max_drawdown: Decimal) -> Option<Decimal> {
    let depth = max_drawdown.abs();
    (!depth.is_zero())
        .then(|| arith::div(annualized_return, depth))
        .flatten()
        .map(|value| value.round_dp(STORED_PRECISION))
}
