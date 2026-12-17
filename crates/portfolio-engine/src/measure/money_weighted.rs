use chrono::NaiveDate;
use rust_decimal::prelude::{FromPrimitive, ToPrimitive};
use rust_decimal::Decimal;

use crate::arith;
use crate::model::*;

use super::twr::{annualize, contributed, funded_index};
use super::{PeriodFlow, MIN_RETURN_BASE};

/// Money-weighted return over a history: the internal rate of return, the
/// one rate at which the opening capital and every deposit, less every
/// withdrawal, grow to the closing value. It is reported for the period; the
/// yearly rate is the same rate over a year. A deposit counts from the
/// previous close, as the time-weighted step does (`prev + inflow` is its
/// base); a withdrawal counts until the close of the day it leaves.
pub(super) struct MoneyWeighted {
    /// The interval used in the solve, excluding idle days after a full exit.
    pub(super) interval: Option<DateRange>,
    pub(super) period: Option<Decimal>,
    pub(super) reason: Option<QualityNote>,
    pub(super) series: Vec<SeriesPoint>,
}

/// Gain and average capital invested at a close (Modified Dietz). A mixed
/// scope sums them across its accounts for its ROI, and the money-weighted
/// solve starts from their ratio.
#[derive(Debug, Clone, Copy)]
pub(super) struct DietzPoint {
    pub(super) date: NaiveDate,
    pub(super) gain: Decimal,
    pub(super) capital: Decimal,
}

impl MoneyWeighted {
    pub(super) fn annualized(&self) -> Option<Decimal> {
        let DateRange { start, end } = self.interval?;
        annualize(start, end, self.period)
    }

    pub(super) fn unavailable(reason: QualityNote) -> Self {
        Self {
            interval: None,
            period: None,
            reason: Some(reason),
            series: Vec::new(),
        }
    }
}

/// One dated amount of the money-weighted equation: the days since the
/// period opened, and the money put in (positive) or taken out (negative).
#[derive(Debug, Clone, Copy)]
struct CashTerm {
    day: f64,
    amount: f64,
}

/// The largest growth the solve considers, as `ln(1 + return)`: beyond it
/// the terms no longer fit a float.
const MAX_LOG_GROWTH: f64 = 600.0;

/// The return over a period of `period_days` at which `terms` grow to
/// `end_value`: each amount compounds for the share of the period it was
/// invested. Solved in `ln(1 + return)`, where every real number is a valid
/// return, by Newton's method from `seed`, and by bisection when a step
/// cannot be taken. The same inputs always give the same return.
fn solve_period_return(
    terms: &[CashTerm],
    period_days: f64,
    end_value: f64,
    seed: f64,
) -> Result<f64, QualityNote> {
    if !terms.iter().any(|term| term.amount > 0.0) {
        return Err(QualityNote::MoneyWeightedNoCapital);
    }
    if period_days <= 0.0 {
        return Ok(0.0);
    }
    // Nothing is left and nothing was taken out: all of it was lost.
    if end_value <= 0.0 && terms.iter().all(|term| term.amount >= 0.0) {
        return if end_value == 0.0 {
            Ok(-1.0)
        } else {
            Err(QualityNote::MoneyWeightedNoSolution)
        };
    }
    let scale = terms
        .iter()
        .map(|term| term.amount.abs())
        .sum::<f64>()
        .max(end_value.abs());
    // What the terms have grown to, less the end value, and how fast that
    // changes with the growth: one pass over the terms for both.
    let evaluate = |log_growth: f64| -> (f64, f64) {
        let (mut value, mut slope) = (-end_value, 0.0);
        for term in terms {
            let share = ((period_days - term.day) / period_days).clamp(0.0, 1.0);
            let grown = term.amount * (log_growth * share).exp();
            value += grown;
            slope += grown * share;
        }
        (value, slope)
    };
    let solved = |log_growth: f64| -> Result<f64, QualityNote> {
        let period_return = log_growth.exp_m1();
        if period_return.is_finite() {
            Ok(period_return)
        } else {
            Err(QualityNote::MoneyWeightedOutOfRange)
        }
    };

    let mut log_growth = if seed > -1.0 && seed.is_finite() {
        seed.ln_1p().clamp(-MAX_LOG_GROWTH, MAX_LOG_GROWTH)
    } else {
        0.0
    };
    let (mut value, mut slope) = evaluate(log_growth);
    for _ in 0..64 {
        if !value.is_finite() || !slope.is_finite() || slope <= 0.0 {
            break;
        }
        let step = value / slope;
        let next = log_growth - step;
        if !next.is_finite() || next.abs() > MAX_LOG_GROWTH {
            break;
        }
        log_growth = next;
        (value, slope) = evaluate(log_growth);
        if step.abs() <= 1e-13 * log_growth.abs().max(1.0) {
            if value.abs() <= 1e-9 * scale {
                return solved(log_growth);
            }
            break;
        }
    }

    // Newton could not finish (a flat or falling stretch, or a jump out of
    // range): bracket a crossing from below to above and halve it.
    let residual = |log_growth: f64| evaluate(log_growth).0;
    let (mut low, mut high) = (-1.0_f64, 1.0_f64);
    while residual(high) < 0.0 && high < MAX_LOG_GROWTH {
        high = (high * 2.0).min(MAX_LOG_GROWTH);
    }
    while residual(low) > 0.0 && low > -MAX_LOG_GROWTH {
        low = (low * 2.0).max(-MAX_LOG_GROWTH);
    }
    let (at_low, at_high) = (residual(low), residual(high));
    if !at_low.is_finite() || !at_high.is_finite() || at_low > 0.0 || at_high < 0.0 {
        return Err(QualityNote::MoneyWeightedNoSolution);
    }
    for _ in 0..200 {
        let middle = (low + high) / 2.0;
        if residual(middle) < 0.0 {
            low = middle;
        } else {
            high = middle;
        }
    }
    solved((low + high) / 2.0)
}

/// What the first close of a money-weighted period opens with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Opening {
    /// The period starts after inception: the opening close is the capital
    /// already invested.
    Close,
    /// The period starts at inception: the capital is the money contributed
    /// by the first close, so the first day's gain counts.
    Contribution,
}

/// Where a period measured from inception opens, and with what. A history
/// whose first close has money contributed opens there with that money. One
/// that starts with income and nothing put in has no capital to earn on yet:
/// it opens on the close [`funded_index`] gives, with what the scope holds
/// then, as the time-weighted chain does. A history no money ever comes
/// into keeps its inception opening: there is nothing later to open on.
pub(super) fn funded_opening(
    history: &[DailyValuation],
    flows: &[PeriodFlow],
    opening: Opening,
) -> (usize, Opening) {
    let unfunded = opening == Opening::Contribution
        && !history
            .first()
            .is_some_and(|first| contributed(first) || first.flow.inflow_base > Decimal::ZERO);
    match funded_index(history, flows) {
        Some(index) if unfunded => (index, Opening::Close),
        _ => (0, opening),
    }
}

/// The money a period measured from inception opens with, in and out: the
/// first day's deposits and withdrawals when its row carries them
/// ([`MeasureInputs::stamp_opening_flow`]), otherwise its net contribution.
pub(super) fn opening_money(first: &DailyValuation) -> (Decimal, Decimal) {
    let flow = first.flow;
    let gross = !flow.outflow_base.is_zero()
        && flow.inflow_base - flow.outflow_base == first.net_contribution_base;
    if gross {
        (flow.inflow_base, flow.outflow_base)
    } else if first.net_contribution_base.is_sign_negative() {
        (Decimal::ZERO, -first.net_contribution_base)
    } else {
        (first.net_contribution_base, Decimal::ZERO)
    }
}

/// The money a period's returns open with from inception, in and out:
/// use the opening flows priced by [`MeasureInputs::stamp_opening_flow`]
/// when available, otherwise [`opening_money`].
pub(super) fn opening_capital(first: &DailyValuation) -> (Decimal, Decimal) {
    let flow = first.flow;
    if flow.source.has_known_amount() && !flow.inflow_base.is_zero() {
        (flow.inflow_base, flow.outflow_base)
    } else {
        opening_money(first)
    }
}

/// The close a money-weighted period opens on, and with what: the funded
/// opening, moved on from a negative close (pre-funding history) to the
/// first valued close with at least one base unit; opening with the
/// contribution needs no such rebase. The reason instead when no close
/// qualifies, or when the close it opens on could not be valued.
pub(super) fn opening_index(
    history: &[DailyValuation],
    flows: &[PeriodFlow],
    opening: Opening,
) -> Result<(usize, Opening), QualityNote> {
    let (start, opening) = funded_opening(history, flows, opening);
    let first = history
        .get(start)
        .ok_or(QualityNote::MoneyWeightedNoCapital)?;
    if opening == Opening::Close && first.total_value_base.is_sign_negative() {
        // An unvalued close carries a partial value: not one to open on.
        return history[start..]
            .iter()
            .position(|d| {
                d.total_value_base >= MIN_RETURN_BASE
                    && !d.value_status.is_unavailable_for_returns()
            })
            .map(|index| (start + index, opening))
            .ok_or(QualityNote::MoneyWeightedNoCapital);
    }
    // What the scope held on an unvalued close is not known, so neither is
    // the capital the period opens with.
    if opening == Opening::Close && first.value_status.is_unavailable_for_returns() {
        return Err(QualityNote::CoverageUnavailable {
            metric: Metric::MoneyWeighted,
        });
    }
    Ok((start, opening))
}

/// Gain and average capital at each close (the first one only when the
/// period opens with a contribution). `known_only` counts a flow only when
/// its amount is known (holdings snapshots); otherwise any flow without a
/// known amount makes the return unavailable.
pub(super) fn dietz_points(
    history: &[DailyValuation],
    flows: &[PeriodFlow],
    known_only: bool,
    opening: Opening,
) -> Result<Vec<DietzPoint>, QualityNote> {
    dietz_points_with_opening(history, flows, known_only, opening).map(|(_, _, points)| points)
}

fn dietz_points_with_opening(
    history: &[DailyValuation],
    flows: &[PeriodFlow],
    known_only: bool,
    opening: Opening,
) -> Result<(usize, Opening, Vec<DietzPoint>), QualityNote> {
    if history.len() < 2 {
        return Err(QualityNote::TwoValuationPointsRequired);
    }
    if !known_only && flows.iter().any(|f| f.source.is_unavailable_for_returns()) {
        return Err(QualityNote::MoneyWeightedUnknownFlow);
    }
    let (start_index, opening) = opening_index(history, flows, opening)?;
    let scoped = &history[start_index..];
    let scoped_flows = &flows[start_index..];
    let first = &scoped[0];
    let opening_value = match opening {
        Opening::Close => first.total_value_base,
        Opening::Contribution => {
            let (money_in, money_out) = opening_capital(first);
            money_in - money_out
        }
    };
    let days_since = |date: NaiveDate| Decimal::from((date - first.date).num_days());

    let mut inflows = Decimal::ZERO;
    let mut inflow_days = Decimal::ZERO;
    let mut outflows = Decimal::ZERO;
    let mut outflow_days = Decimal::ZERO;
    let mut points = Vec::with_capacity(scoped.len());
    if opening == Opening::Contribution {
        points.push(DietzPoint {
            date: first.date,
            gain: first.total_value_base - opening_value,
            capital: opening_value,
        });
    }
    for (pair, flow) in scoped.windows(2).zip(scoped_flows) {
        let (prev, curr) = (&pair[0], &pair[1]);
        let (inflow, outflow) = if !known_only || flow.source.has_known_amount() {
            (flow.inflow, flow.outflow)
        } else {
            (Decimal::ZERO, Decimal::ZERO)
        };
        inflows += inflow;
        outflows += outflow;
        inflow_days += arith::mul(inflow, days_since(prev.date))
            .ok_or(QualityNote::MoneyWeightedOutOfRange)?;
        outflow_days += arith::mul(outflow, days_since(curr.date))
            .ok_or(QualityNote::MoneyWeightedOutOfRange)?;
        let elapsed = days_since(curr.date);
        let weighted = arith::mul(inflows - outflows, elapsed)
            .ok_or(QualityNote::MoneyWeightedOutOfRange)?
            - inflow_days
            + outflow_days;
        let capital = opening_value
            + arith::div(weighted, elapsed).ok_or(QualityNote::MoneyWeightedOutOfRange)?;
        points.push(DietzPoint {
            date: curr.date,
            gain: curr.total_value_base - opening_value - (inflows - outflows),
            capital,
        });
    }
    Ok((start_index, opening, points))
}

pub(super) fn dietz_return(point: &DietzPoint) -> Result<Decimal, QualityNote> {
    if point.capital < MIN_RETURN_BASE {
        return Err(QualityNote::MoneyWeightedNoCapital);
    }
    arith::div(point.gain, point.capital).ok_or(QualityNote::MoneyWeightedOutOfRange)
}

/// A known zero balance after a withdrawal stays idle until another flow
/// or balance resumes the original cash-flow history.
pub(super) fn exit_date(
    previous: Option<NaiveDate>,
    day: &DailyValuation,
    flow: &PeriodFlow,
) -> Option<NaiveDate> {
    if !day.total_value_base.is_zero() || day.value_status.is_unavailable_for_returns() {
        None
    } else if !flow.outflow.is_zero() {
        Some(day.date)
    } else if flow.inflow.is_zero() {
        previous
    } else {
        None
    }
}

pub(super) fn money_weighted_return(
    history: &[DailyValuation],
    flows: &[PeriodFlow],
    include_series: bool,
    opening: Opening,
    scope_idle_days: &[NaiveDate],
) -> MoneyWeighted {
    // The Dietz points carry the checks on the flows and the opening, and
    // each one's gain over capital is where its close's solve starts.
    let (start_index, opening, points) =
        match dietz_points_with_opening(history, flows, false, opening) {
            Ok(opened) => opened,
            Err(reason) => return MoneyWeighted::unavailable(reason),
        };
    if points.is_empty() {
        return MoneyWeighted::unavailable(QualityNote::TwoValuationPointsRequired);
    }
    let scoped = &history[start_index..];
    let scoped_flows = &flows[start_index..];
    let first = &scoped[0];
    // Money put in on the first day was invested for that day, as a later
    // deposit is from the close before it: the period opens a day before
    // the first close. Money taken out that day leaves at the close, as a
    // later withdrawal does. A period opening on a close starts there.
    let (origin, opening_capital, opening_outflow) = match opening {
        Opening::Close => (first.date, first.total_value_base, Decimal::ZERO),
        Opening::Contribution => {
            let (money_in, money_out) = opening_capital(first);
            (
                first.date.pred_opt().unwrap_or(first.date),
                money_in,
                money_out,
            )
        }
    };
    let day_of = |date: NaiveDate| (date - origin).num_days() as f64;
    let seed_of = |point: Option<&DietzPoint>| {
        point
            .and_then(|p| dietz_return(p).ok()?.to_f64())
            .unwrap_or(0.0)
    };
    let solve_at =
        |terms: &[CashTerm], close: &DailyValuation, seed: f64| -> Result<Decimal, QualityNote> {
            let end_value = close
                .total_value_base
                .to_f64()
                .ok_or(QualityNote::MoneyWeightedOutOfRange)?;
            let period_return = solve_period_return(terms, day_of(close.date), end_value, seed)?;
            Decimal::from_f64(period_return).ok_or(QualityNote::MoneyWeightedOutOfRange)
        };

    let mut terms = Vec::with_capacity(scoped.len());
    let push = |terms: &mut Vec<CashTerm>, day: f64, amount: Decimal| {
        if let Some(amount) = amount.to_f64().filter(|amount| *amount != 0.0) {
            terms.push(CashTerm { day, amount });
        }
    };
    push(&mut terms, 0.0, opening_capital);
    push(&mut terms, day_of(first.date), -opening_outflow);

    // One point per close, so the curve lines up with the time-weighted
    // one. A close before any capital is invested, or without a value,
    // holds the last value; a close the solve cannot answer has no point.
    let mut series = Vec::new();
    let mut current = Decimal::ZERO;
    let mut measured_on = None;
    let mut plot = |series: &mut Vec<SeriesPoint>,
                    date: NaiveDate,
                    effective_date: Option<NaiveDate>,
                    solved: &Result<Decimal, QualityNote>| {
        if !include_series {
            return;
        }
        match solved {
            Ok(value) => {
                current = value.round_dp(STORED_PRECISION);
                measured_on = Some(effective_date.unwrap_or(date));
            }
            Err(QualityNote::MoneyWeightedNoCapital) => {}
            Err(_) => return,
        }
        series.push(SeriesPoint {
            effective_date: measured_on.filter(|day| *day != date),
            date,
            value: current,
        });
    };
    for day in &history[..start_index] {
        plot(
            &mut series,
            day.date,
            None,
            &Err(QualityNote::MoneyWeightedNoCapital),
        );
    }
    let (mut last, step_points) = match opening {
        Opening::Close => (Ok(Decimal::ZERO), &points[..]),
        Opening::Contribution => (
            solve_at(&terms, first, seed_of(points.first())),
            &points[1..],
        ),
    };
    plot(&mut series, first.date, None, &last);
    let mut exited_on =
        (!opening_outflow.is_zero() && first.total_value_base.is_zero()).then_some(first.date);
    for (index, (pair, flow)) in scoped.windows(2).zip(scoped_flows).enumerate() {
        let (prev, curr) = (&pair[0], &pair[1]);
        // An outperforming benchmark may still hold units after the scope
        // exits. Carry the same reporting date without inventing a larger
        // withdrawal, so a later deposit resumes the original dated flows.
        if scope_idle_days.binary_search(&curr.date).is_ok() {
            exited_on.get_or_insert(prev.date);
        } else {
            exited_on = exit_date(exited_on, curr, flow);
        }
        if exited_on.is_some_and(|exit| exit < curr.date) {
            plot(&mut series, curr.date, exited_on, &last);
            continue;
        }
        push(&mut terms, day_of(prev.date), flow.inflow);
        push(&mut terms, day_of(curr.date), -flow.outflow);
        let is_last = curr.date == scoped[scoped.len() - 1].date;
        if !is_last && curr.value_status.is_unavailable_for_returns() {
            // An unvalued close carries a partial value, not one to solve
            // on: its point holds the last one.
            plot(
                &mut series,
                curr.date,
                None,
                &Err(QualityNote::MoneyWeightedNoCapital),
            );
        } else if include_series || is_last || exited_on.is_some() {
            last = solve_at(&terms, curr, seed_of(step_points.get(index)));
            plot(&mut series, curr.date, None, &last);
        }
    }

    let (period, reason) = match last {
        Ok(value) => (Some(value), None),
        Err(reason) => (None, Some(reason)),
    };
    MoneyWeighted {
        interval: Some(DateRange {
            start: origin,
            end: exited_on.unwrap_or(scoped[scoped.len() - 1].date),
        }),
        period,
        reason,
        series: if period.is_some() { series } else { Vec::new() },
    }
}
