use chrono::NaiveDate;
use rust_decimal::prelude::{FromPrimitive, ToPrimitive};
use rust_decimal::{Decimal, MathematicalOps};
use rust_decimal_macros::dec;

use crate::arith;
use crate::model::*;

use super::{
    PeriodFlow, ReturnSample, RiskSample, TwrComputation, DAYS_PER_YEAR, MIN_ANNUALIZATION_DAYS,
    MIN_RETURN_BASE,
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
    if (end - start).num_days() < MIN_ANNUALIZATION_DAYS {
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
    if samples.len() < 2 {
        return None;
    }
    let (usable, log_returns) = usable_log_returns(samples);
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
    let factor = periods_per_year(&usable)?.sqrt()?;
    Some((period * factor).round_dp(STORED_PRECISION))
}

/// Annualised downside deviation of the same log returns `volatility` reads:
/// the root mean square of the losses below zero, averaged over every
/// observation, scaled the same way. `None` without a loss to measure.
fn downside_deviation(samples: &[RiskSample]) -> Option<Decimal> {
    let (usable, log_returns) = usable_log_returns(samples);
    if log_returns.len() < 2 {
        return None;
    }
    let sum_squared: Decimal = log_returns
        .iter()
        .filter(|r| r.is_sign_negative())
        .map(|r| r * r)
        .sum();
    let period = (sum_squared / Decimal::from(log_returns.len())).sqrt()?;
    if period.is_zero() {
        return None;
    }
    let factor = periods_per_year(&usable)?.sqrt()?;
    Some((period * factor).round_dp(STORED_PRECISION))
}

/// `annualization_start` and `annualization_end` bound the days the scope's
/// reported annualised return covers, so the ratios annualise over the same
/// days.
pub(super) fn risk_from_samples(
    samples: &[RiskSample],
    opening_date: Option<NaiveDate>,
    annualization_start: NaiveDate,
    annualization_end: NaiveDate,
) -> Risk {
    let mut risk = Risk {
        volatility: volatility(samples),
        period_count: Some(samples.len()),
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
    risk.max_drawdown = Some(max_drawdown.round_dp(STORED_PRECISION));
    risk.peak_date = Some(max_peak_date);
    risk.trough_date = Some(trough_date);
    risk.recovery_date = recovery_date;
    risk.drawdown_duration_days = Some((duration_end - max_peak_date).num_days());
    // The ratios annualise the series the drawdown and volatility were measured
    // on, so both halves of each come from one series, and over the days the
    // reported annualised return covers: for an account funded after the window
    // opens they start later than the window does, and dormant days at its end,
    // which add no sample, still count. Windows too short to annualise honestly
    // have none, on the threshold the reported annualised returns already use.
    // Sharpe and Sortino take the risk-free rate as zero.
    if (annualization_end - annualization_start).num_days() >= MIN_ANNUALIZATION_DAYS {
        if let Some(annualized) = annualized_return(
            annualization_start,
            annualization_end,
            cumulative - Decimal::ONE,
        ) {
            risk.calmar_ratio = calmar_ratio(annualized, max_drawdown);
            risk.sharpe_ratio = return_over(annualized, risk.volatility);
            risk.sortino_ratio = return_over(annualized, downside_deviation(samples));
        }
    }
    risk
}

/// Annualised return over an annualised deviation; undefined without one.
fn return_over(annualized_return: Decimal, deviation: Option<Decimal>) -> Option<Decimal> {
    deviation
        .filter(|deviation| !deviation.is_zero())
        .and_then(|deviation| arith::div(annualized_return, deviation))
        .map(|value| value.round_dp(STORED_PRECISION))
}

/// Annualised return over the depth of the maximum drawdown; undefined
/// without a drawdown to divide by.
fn calmar_ratio(annualized_return: Decimal, max_drawdown: Decimal) -> Option<Decimal> {
    let depth = max_drawdown.abs();
    (!depth.is_zero())
        .then(|| arith::div(annualized_return, depth))
        .flatten()
        .map(|value| value.round_dp(STORED_PRECISION))
}
