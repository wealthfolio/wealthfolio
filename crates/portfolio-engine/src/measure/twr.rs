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

/// One in every `N` observations falls in the tail at each VaR confidence level,
/// so a series shorter than `N` has no observation there and no historical
/// estimate to report.
const VAR_95_TAIL_DENOMINATOR: usize = 20;
const VAR_99_TAIL_DENOMINATOR: usize = 100;
/// The classic Sterling adjustment. Adding it to the drawdown is the only thing
/// that separates the Sterling ratio from Calmar.
const STERLING_DRAWDOWN_ADJUSTMENT: Decimal = dec!(0.10);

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

/// Annualised standard deviation of log returns, scaled by the frequency of
/// the samples the variance is taken over.
pub(super) fn volatility(samples: &[RiskSample]) -> Option<Decimal> {
    if samples.len() < 2 {
        return None;
    }
    let (usable, log_returns): (Vec<RiskSample>, Vec<Decimal>) = samples
        .iter()
        .filter_map(|sample| {
            let factor = Decimal::ONE + sample.simple_return;
            if factor <= Decimal::ZERO {
                return None;
            }
            let log_return = factor.to_f64().and_then(|f| Decimal::from_f64(f.ln()))?;
            Some((*sample, log_return))
        })
        .unzip();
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

/// `annualization_start` and `annualization_end` bound the days the scope's
/// reported annualised return covers, so the drawdown ratios annualise over
/// the same days.
pub(super) fn risk_from_samples(
    samples: &[RiskSample],
    opening_date: Option<NaiveDate>,
    annualization_start: NaiveDate,
    annualization_end: NaiveDate,
) -> Risk {
    let returns: Vec<Decimal> = samples.iter().map(|sample| sample.simple_return).collect();
    let mut sorted_returns = returns.clone();
    sorted_returns.sort();
    let tail_95 = historical_var_cvar(&sorted_returns, VAR_95_TAIL_DENOMINATOR);
    let tail_99 = historical_var_cvar(&sorted_returns, VAR_99_TAIL_DENOMINATOR);
    let mut risk = Risk {
        volatility: volatility(samples),
        var_95: tail_95.map(|(value_at_risk, _)| value_at_risk),
        var_99: tail_99.map(|(value_at_risk, _)| value_at_risk),
        cvar_95: tail_95.map(|(_, conditional)| conditional),
        cvar_99: tail_99.map(|(_, conditional)| conditional),
        var_method: (tail_95.is_some() || tail_99.is_some()).then_some(VarMethod::Historical),
        skewness: skewness(&returns),
        excess_kurtosis: excess_kurtosis(&returns),
        period_count: Some(returns.len()),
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
    // `None` once a drawdown is too deep to square: the Ulcer index is then
    // declined, and the rest of the pass still runs.
    let mut sum_squared_drawdown = Some(Decimal::ZERO);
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
            sum_squared_drawdown = sum_squared_drawdown
                .zip(arith::mul(drawdown, drawdown))
                .map(|(sum, square)| sum + square);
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
    // Every sample contributes a drawdown term: `peak_value` starts at one and
    // only ever rises, so the guard above never skips one.
    risk.ulcer_index = sum_squared_drawdown
        .and_then(|sum| (sum / Decimal::from(samples.len())).sqrt())
        .map(|value| value.round_dp(STORED_PRECISION));
    // Calmar and Sterling annualise the series the drawdown was measured on, so
    // both halves of each ratio come from one series, and over the days the
    // reported annualised return covers: for an account funded after the
    // window opens they start later than the window does, and dormant days
    // at its end, which add no sample, still count. Windows too short to
    // annualise honestly have neither, on the threshold the reported
    // annualised returns already use.
    if (annualization_end - annualization_start).num_days() >= MIN_ANNUALIZATION_DAYS {
        if let Some(annualized) = annualized_return(
            annualization_start,
            annualization_end,
            cumulative - Decimal::ONE,
        ) {
            let (calmar, sterling) = drawdown_ratios(annualized, max_drawdown);
            risk.calmar_ratio = calmar;
            risk.sterling_ratio = sterling;
        }
    }
    risk
}

/// Historical VaR and the conditional loss beyond it, read off the sorted
/// return series. `tail_denominator` is the reciprocal of the tail
/// probability - 20 for 95%, 100 for 99%.
///
/// A series shorter than that denominator has no observation in the tail at
/// all, so there is nothing to measure and the answer is `None` rather than
/// the worst return dressed up as a quantile.
fn historical_var_cvar(
    sorted_returns: &[Decimal],
    tail_denominator: usize,
) -> Option<(Decimal, Decimal)> {
    let count = sorted_returns.len();
    if count < tail_denominator {
        return None;
    }
    let tail_size = count.div_ceil(tail_denominator);
    let tail = &sorted_returns[..tail_size];
    let value_at_risk = *tail.last()?;
    let conditional = arith::div(tail.iter().sum::<Decimal>(), Decimal::from(tail_size))?;
    Some((
        value_at_risk.round_dp(STORED_PRECISION),
        conditional.round_dp(STORED_PRECISION),
    ))
}

/// Calmar and Sterling, both annualised return over drawdown depth. Calmar is
/// undefined without a drawdown to divide by; Sterling stays defined because
/// its adjustment keeps the denominator away from zero.
fn drawdown_ratios(
    annualized_return: Decimal,
    max_drawdown: Decimal,
) -> (Option<Decimal>, Option<Decimal>) {
    let depth = max_drawdown.abs();
    let calmar = (!depth.is_zero())
        .then(|| arith::div(annualized_return, depth))
        .flatten()
        .map(|value| value.round_dp(STORED_PRECISION));
    let sterling = arith::div(annualized_return, depth + STERLING_DRAWDOWN_ADJUSTMENT)
        .map(|value| value.round_dp(STORED_PRECISION));
    (calmar, sterling)
}

/// Sample standard deviation of the raw returns, on an n-1 divisor. `None` for
/// a flat series, where the standardised moments below have nothing to divide
/// by, and for one whose deviations are too wide to square.
fn sample_standard_deviation(returns: &[Decimal], mean: Decimal) -> Option<Decimal> {
    if returns.len() < 2 {
        return None;
    }
    let sum_squared_diff = returns.iter().try_fold(Decimal::ZERO, |sum, value| {
        let diff = *value - mean;
        arith::mul(diff, diff).map(|square| sum + square)
    })?;
    let variance = sum_squared_diff / (Decimal::from(returns.len()) - Decimal::ONE);
    if variance.is_sign_negative() {
        return None;
    }
    let deviation = variance.sqrt()?;
    (!deviation.is_zero()).then_some(deviation)
}

/// Sum of the standardised deviations raised to `power`. Checked throughout:
/// a near-flat series with one outlier produces a large standardised value,
/// and the fourth power of one can leave the range a `Decimal` holds.
fn standardized_moment_sum(
    returns: &[Decimal],
    mean: Decimal,
    deviation: Decimal,
    power: u32,
) -> Option<Decimal> {
    returns.iter().try_fold(Decimal::ZERO, |acc, value| {
        let standardized = (*value - mean).checked_div(deviation)?;
        let mut term = Decimal::ONE;
        for _ in 0..power {
            term = term.checked_mul(standardized)?;
        }
        acc.checked_add(term)
    })
}

/// Sample skewness, adjusted Fisher-Pearson - the estimator Excel `SKEW`
/// reports, chosen to match the n-1 divisor volatility uses.
pub(super) fn skewness(returns: &[Decimal]) -> Option<Decimal> {
    if returns.len() < 3 {
        return None;
    }
    let count = Decimal::from(returns.len());
    let mean = returns.iter().sum::<Decimal>() / count;
    let deviation = sample_standard_deviation(returns, mean)?;
    let cubed = standardized_moment_sum(returns, mean, deviation, 3)?;
    let factor = count / ((count - Decimal::ONE) * (count - dec!(2)));
    Some((factor * cubed).round_dp(STORED_PRECISION))
}

/// Sample excess kurtosis, matching Excel `KURT`. Already net of the 3.0 a
/// normal distribution carries, so zero means normal-tailed and positive
/// means a normal tail assumption is optimistic.
pub(super) fn excess_kurtosis(returns: &[Decimal]) -> Option<Decimal> {
    if returns.len() < 4 {
        return None;
    }
    let count = Decimal::from(returns.len());
    let mean = returns.iter().sum::<Decimal>() / count;
    let deviation = sample_standard_deviation(returns, mean)?;
    let quartic = standardized_moment_sum(returns, mean, deviation, 4)?;
    let scale = (count * (count + Decimal::ONE))
        / ((count - Decimal::ONE) * (count - dec!(2)) * (count - dec!(3)));
    let normal_correction = (dec!(3) * (count - Decimal::ONE) * (count - Decimal::ONE))
        / ((count - dec!(2)) * (count - dec!(3)));
    Some((scale * quartic - normal_correction).round_dp(STORED_PRECISION))
}
