use chrono::NaiveDate;
use rust_decimal::Decimal;

use crate::arith;
use crate::error::EngineError;
use crate::model::*;
use crate::value::{aggregate_scope, has_started, Window};

use super::money_weighted::{
    exit_date, money_weighted_return, opening_capital, opening_index, Opening,
};
use super::twr::{annualize_from, period_flows, ratio_return, risk_from_samples};
use super::{
    build_result, check_window, data_quality, empty_response, MeasureInputs, RiskFreeRate,
    RiskSample, MIN_ANNUALIZATION_DAYS,
};

/// A price series has closes on trading days only, so a year asked from a
/// weekend or a holiday opens on the next close and ends on the last one: a
/// few days under a year of closes for a full year's window. It annualises
/// from this many days short of one.
const PRICE_SERIES_YEAR_SLACK_DAYS: i64 = 7;

fn annualize_price_series(
    start: NaiveDate,
    end: NaiveDate,
    total_return: Decimal,
) -> Option<Decimal> {
    annualize_from(
        MIN_ANNUALIZATION_DAYS - PRICE_SERIES_YEAR_SLACK_DAYS,
        start,
        end,
        Some(total_return),
    )
}

/// A price series has no cash flows, so its time-weighted and
/// money-weighted returns are both the price return.
fn price_returns(
    start: NaiveDate,
    end: NaiveDate,
    total_return: Decimal,
    series: Vec<SeriesPoint>,
) -> Returns {
    let view = ReturnView {
        replay_period: None,
        period: Some(total_return.round_dp(STORED_PRECISION)),
        annualized: annualize_price_series(start, end, total_return),
        series,
        unavailable_reason: None,
    };
    Returns {
        twr: view.clone(),
        money_weighted: view,
        return_on_cost: ReturnView::unavailable(QualityNote::ReturnOnCostNotApplicable),
    }
}

/// Symbol performance from a price series (legacy
/// `calculate_symbol_performance`): chained daily price returns, no cash
/// flows, so only the value return and risk are meaningful. `points` must be
/// sorted by date with one close per day. `risk_free` is the rate Sharpe and
/// Sortino measure against, for the series' `currency`.
pub fn measure_price_series(
    scope: &str,
    currency: &Currency,
    points: &[(NaiveDate, Decimal)],
    risk_free: RiskFreeRate,
) -> PerformanceResult {
    let requested_start = points.first().map(|(d, _)| *d);
    let requested_end = points.last().map(|(d, _)| *d);
    if points.len() < 2 {
        return empty_response(
            scope,
            currency,
            requested_start,
            requested_end,
            QualityNote::TwoQuotePointsRequired,
        );
    }
    let (start_date, start_price) = points[0];
    let (end_date, end_price) = points[points.len() - 1];
    if start_price <= Decimal::ZERO {
        return empty_response(
            scope,
            currency,
            Some(start_date),
            Some(end_date),
            QualityNote::NonPositiveStartingQuote,
        );
    }
    let mut series = Vec::with_capacity(points.len());
    let mut risk_samples = Vec::with_capacity(points.len() - 1);
    let mut cumulative = Decimal::ONE;
    let mut previous = start_price;
    series.push(SeriesPoint {
        date: start_date,
        value: Decimal::ZERO,
    });
    let out_of_range = || {
        empty_response(
            scope,
            currency,
            Some(start_date),
            Some(end_date),
            QualityNote::PriceSeriesOutOfRange,
        )
    };
    let mut previous_date = start_date;
    // A non-positive close drops the returns on either side of it, so the
    // samples no longer cover the first-to-last return reported below.
    let mut samples_broken = false;
    for (date, price) in points.iter().copied().skip(1) {
        if price <= Decimal::ZERO || previous <= Decimal::ZERO {
            samples_broken = true;
            previous = price;
            previous_date = date;
            continue;
        }
        let Some(ratio) = arith::div(price, previous) else {
            return out_of_range();
        };
        let daily_return = ratio - Decimal::ONE;
        risk_samples.push(RiskSample {
            date,
            simple_return: daily_return,
            period_days: (date - previous_date).num_days(),
        });
        let Some(next) = arith::mul(cumulative, ratio) else {
            return out_of_range();
        };
        cumulative = next;
        series.push(SeriesPoint {
            date,
            value: (cumulative - Decimal::ONE).round_dp(STORED_PRECISION),
        });
        previous = price;
        previous_date = date;
    }
    let Some(total_return) = arith::div(end_price, start_price).map(|r| r - Decimal::ONE) else {
        return out_of_range();
    };
    build_result(
        scope.to_string(),
        currency.clone(),
        Some(start_date),
        Some(end_date),
        ReturnMethod::SymbolPriceBased,
        price_returns(start_date, end_date, total_return, series),
        Attribution::default(),
        risk_from_samples(
            &risk_samples,
            Some(start_date),
            // The ratios pair this return with the samples' deviations, so
            // they need samples that cover it.
            if samples_broken {
                Err(RatioNote::IncompleteHistory)
            } else {
                ratio_return(
                    annualize_price_series(start_date, end_date, total_return),
                    start_date,
                    end_date,
                    MIN_ANNUALIZATION_DAYS - PRICE_SERIES_YEAR_SLACK_DAYS,
                )
            },
            risk_free,
        ),
        data_quality(vec![QualityNote::SymbolPriceOnly], Vec::new(), false),
        false,
        false,
    )
}

// ------------------------------------------------------------ benchmark replay

/// The money a scope put in and took out over a window, to replay into a
/// benchmark: the capital it opened with and each day's deposits and
/// withdrawals, in base currency.
#[derive(Debug, Clone, PartialEq)]
pub struct ScopeCashFlows {
    pub opening_date: NaiveDate,
    /// Last close of the scope in the measured window; the replay carries the
    /// benchmark's last price forward across weekends and holidays to this day
    /// so its time weights match the scope's calendar-daily history.
    pub end_date: NaiveDate,
    pub opening_capital: Decimal,
    /// Money taken out on the opening day, which leaves at its close.
    pub opening_outflow: Decimal,
    /// The opening capital is the opening day's deposits, invested from the
    /// close before it as any later deposit is; otherwise it is what the
    /// scope held at the opening close.
    pub invested_before_opening: bool,
    /// `(date, inflow, outflow)`, both legs non-negative.
    pub flows: Vec<(NaiveDate, Decimal, Decimal)>,
    /// Sorted closes after a full scope withdrawal, excluding the exit itself.
    pub idle_days: Vec<NaiveDate>,
}

/// The scope's opening capital and dated flows over `window`, on the same
/// terms as its money-weighted return: from inception the capital is the
/// money put in on the first day, with the money taken out that day apart
/// (or, for a history that starts with income only, what it holds on its
/// funded close), otherwise the first close. `None` when the scope has no money-weighted return to replay: it
/// includes a holdings account (whose deposits and withdrawals are not
/// recorded), has fewer than two closes in the window, an unvalued first or
/// last close, or a flow of unknown amount.
pub fn scope_cash_flows(
    inputs: &MeasureInputs<'_>,
    scope: &[AccountId],
    window: Window,
) -> Result<Option<ScopeCashFlows>, EngineError> {
    check_window(window)?;
    let started: Vec<AccountId> = scope
        .iter()
        .filter(|a| has_started(&inputs.effects, a))
        .cloned()
        .collect();
    // A scope with a holdings account has no money-weighted return: its
    // flows are estimated from snapshots, so there is no record to replay.
    if started
        .iter()
        .any(|a| inputs.tracking(a) == TrackingMode::Holdings)
    {
        return Ok(None);
    }
    let Ok(scoped) = aggregate_scope(&inputs.effects, inputs.series, &started, window) else {
        return Ok(None);
    };
    let mut history: Vec<DailyValuation> = scoped.days.iter().map(DailyValuation::stored).collect();
    if history.len() < 2 {
        return Ok(None);
    }
    let baseline = inputs.attribution_baseline(false, window.start, &started);
    let opening = inputs.stamp_opening_flow(&started, baseline, &mut history);
    // An unvalued endpoint leaves the scope's own money-weighted return
    // unavailable: its partial value is not capital to replay.
    if [history.first(), history.last()]
        .into_iter()
        .flatten()
        .any(|day| day.value_status.is_unavailable_for_returns())
    {
        return Ok(None);
    }
    let all_flows = period_flows(&history);
    // The replay opens where the scope's own money-weighted return does.
    let Ok((start_index, opening)) = opening_index(&history, &all_flows, opening) else {
        return Ok(None);
    };
    let first = &history[start_index];
    let (opening_capital, opening_outflow) = match opening {
        Opening::Contribution => opening_capital(first),
        Opening::Close => (first.total_value_base, Decimal::ZERO),
    };
    // A flow without a known amount leaves the scope's own money-weighted
    // return unavailable: replaying the rest would compare different money.
    if all_flows
        .iter()
        .any(|f| f.source.is_unavailable_for_returns())
    {
        return Ok(None);
    }
    let mut flows = Vec::new();
    let mut idle_days = Vec::new();
    let mut exited_on =
        (!opening_outflow.is_zero() && first.total_value_base.is_zero()).then_some(first.date);
    for (day, flow) in history[start_index + 1..]
        .iter()
        .zip(&all_flows[start_index..])
    {
        exited_on = exit_date(exited_on, day, flow);
        if exited_on.is_some_and(|exit| exit < day.date) {
            idle_days.push(day.date);
        }
        if flow.source.has_known_amount() && (!flow.inflow.is_zero() || !flow.outflow.is_zero()) {
            flows.push((flow.date, flow.inflow, flow.outflow));
        }
    }
    let end_date = history.last().map_or(first.date, |day| day.date);
    Ok(Some(ScopeCashFlows {
        opening_date: first.date,
        end_date,
        opening_capital,
        opening_outflow,
        invested_before_opening: opening == Opening::Contribution,
        idle_days,
        flows,
    }))
}

/// One day of a simulated account holding only the benchmark.
fn replay_day(
    date: NaiveDate,
    value: Decimal,
    contributed: Decimal,
    flow: DailyFlow,
) -> DailyValuation {
    DailyValuation {
        date,
        fx_rate_to_base: Decimal::ONE,
        cash_balance: Decimal::ZERO,
        investment_market_value: value,
        total_value: value,
        cost_basis: contributed,
        book_basis: contributed,
        net_contribution: contributed,
        cash_balance_base: Decimal::ZERO,
        investment_market_value_base: value,
        total_value_base: value,
        cost_basis_base: contributed,
        book_basis_base: contributed,
        net_contribution_base: contributed,
        performance_eligible_value_base: value,
        value_status: ValueStatus::Complete,
        basis_status: BasisStatus::default(),
        flow,
    }
}

/// How far past a benchmark's last quote the replay carries that close across
/// weekends and market holidays to meet `ScopeCashFlows::end_date`; a stale or
/// delisted benchmark beyond this gap stops at its own last quote instead of
/// fabricating months of flat returns.
const MAX_REPLAY_CARRY_DAYS: i64 = 10;

/// A benchmark measured with a scope's own money: the opening capital buys
/// the symbol at the first close, each deposit buys at the previous close
/// and each withdrawal sells at its day's close, as the money-weighted
/// return counts them. The time-weighted view stays the price return; the
/// money-weighted view is the simulated account's. Prices only, without FX:
/// the same basis as the price return. `points` must be sorted by date.
///
/// `earlier` is the benchmark's last close before `points`, when known: money
/// a scope put in on its first day is invested from the close before, as the
/// scope's own return counts it.
pub fn measure_price_series_replayed(
    scope: &str,
    currency: &Currency,
    points: &[(NaiveDate, Decimal)],
    earlier: Option<(NaiveDate, Decimal)>,
    cash: &ScopeCashFlows,
    risk_free: RiskFreeRate,
) -> PerformanceResult {
    let mut result = measure_price_series(scope, currency, points, risk_free);
    if result.returns.twr.period.is_none() {
        return result;
    }
    let replayable: Vec<(NaiveDate, Decimal)> = earlier
        .filter(|(date, _)| points.first().is_none_or(|(first, _)| date < first))
        .into_iter()
        .chain(points.iter().copied())
        .collect();
    result.returns.money_weighted = match replay_history(&replayable, cash) {
        Ok(history) => {
            let flows = period_flows(&history);
            let replayed =
                money_weighted_return(&history, &flows, true, Opening::Close, &cash.idle_days);
            let annualized = replayed.annualized();
            let mut series = replayed.series;
            // When the opening day's deposits were anchored on the calendar day
            // before, drop that synthetic 0 % point so the benchmark's curve
            // opens on the scope's first day, as the scope's own curve does.
            if history
                .first()
                .is_some_and(|first| first.date < cash.opening_date)
            {
                series.retain(|point| point.date >= cash.opening_date);
            }
            ReturnView {
                replay_period: replayed
                    .interval
                    .map(|(start, end)| DateRange { start, end }),
                period: replayed.period.map(|v| v.round_dp(STORED_PRECISION)),
                annualized,
                series,
                unavailable_reason: replayed.reason,
            }
        }
        Err(reason) => ReturnView::unavailable(reason),
    };
    result
}

/// A benchmark asked to replay a scope's money when the scope has none to
/// replay ([`scope_cash_flows`] gave nothing, or its read failed): the price
/// return, with the money-weighted view withheld and its reason, rather than
/// the price return presented as what the scope's money would have earned.
pub fn measure_price_series_unreplayed(
    scope: &str,
    currency: &Currency,
    points: &[(NaiveDate, Decimal)],
    risk_free: RiskFreeRate,
) -> PerformanceResult {
    let mut result = measure_price_series(scope, currency, points, risk_free);
    if result.returns.twr.period.is_some() {
        result.returns.money_weighted =
            ReturnView::unavailable(QualityNote::BenchmarkReplayUnavailable);
    }
    result
}

pub(super) fn replay_history(
    points: &[(NaiveDate, Decimal)],
    cash: &ScopeCashFlows,
) -> Result<Vec<DailyValuation>, QualityNote> {
    let positive: Vec<(NaiveDate, Decimal)> = points
        .iter()
        .copied()
        .filter(|(_, price)| *price > Decimal::ZERO)
        .collect();
    // Carry the benchmark's last positive close across every calendar day up
    // to `cash.end_date`, matching the scope's calendar-daily valuation grid
    // so weekend and holiday deposits share the exact same time weights.
    let (first_date, first_price) = if cash.invested_before_opening {
        if let Some(&(_, prior_price)) =
            positive.iter().rfind(|(date, _)| *date < cash.opening_date)
        {
            // Open on the calendar day before `opening_date`, as the scope's
            // own money-weighted return does for inception deposits.
            (
                cash.opening_date.pred_opt().unwrap_or(cash.opening_date),
                prior_price,
            )
        } else {
            let Some(&first) = positive.iter().find(|(date, _)| *date >= cash.opening_date) else {
                return Err(QualityNote::TwoQuotePointsRequired);
            };
            first
        }
    } else if let Some(&(_, carried_price)) = positive
        .iter()
        .rfind(|(date, _)| *date <= cash.opening_date)
    {
        (cash.opening_date, carried_price)
    } else {
        let Some(&first) = positive.iter().find(|(date, _)| *date >= cash.opening_date) else {
            return Err(QualityNote::TwoQuotePointsRequired);
        };
        first
    };

    if cash.end_date <= cash.opening_date {
        return Err(QualityNote::TwoQuotePointsRequired);
    }
    let last_quote_date = positive
        .iter()
        .rfind(|(date, _)| *date <= cash.end_date)
        .map_or(first_date, |(date, _)| *date);
    let end_date =
        if cash.end_date <= last_quote_date + chrono::Duration::days(MAX_REPLAY_CARRY_DAYS) {
            cash.end_date
        } else {
            last_quote_date
        };
    if end_date <= first_date {
        return Err(QualityNote::TwoQuotePointsRequired);
    }
    // Require at least one observed benchmark quote after the opening close so
    // a single stale pre-window quote carried forward never pretends to be a
    // return series.
    let has_later_quote = positive
        .iter()
        .any(|(date, _)| *date > first_date && *date <= end_date);
    if !has_later_quote {
        return Err(QualityNote::TwoQuotePointsRequired);
    }

    // The opening day's withdrawals leave at its close, as later ones do.
    let opening_outflow = (!cash.opening_outflow.is_zero()).then_some((
        cash.opening_date,
        Decimal::ZERO,
        cash.opening_outflow,
    ));
    let mut flows = opening_outflow.iter().chain(cash.flows.iter()).peekable();
    // Flows up to the opening close join the opening capital, which cannot go
    // below nothing: the replay sells at most what it holds.
    let mut contributed = cash.opening_capital;
    while let Some(&(_, inflow, outflow)) = flows.next_if(|(date, _, _)| *date <= first_date) {
        contributed += inflow - outflow;
    }
    contributed = contributed.max(Decimal::ZERO);
    let out_of_range = QualityNote::MoneyWeightedOutOfRange;
    let mut units = arith::div(contributed, first_price).ok_or(out_of_range.clone())?;
    let mut history = vec![replay_day(
        first_date,
        contributed,
        contributed,
        DailyFlow::default(),
    )];
    let mut quote_idx = positive.partition_point(|(date, _)| *date <= first_date);
    let mut price = first_price;
    let mut previous_price = first_price;
    let mut date = first_date;
    while let Some(next_date) = date.succ_opt() {
        if next_date > end_date {
            break;
        }
        date = next_date;
        while quote_idx < positive.len() && positive[quote_idx].0 <= date {
            price = positive[quote_idx].1;
            quote_idx += 1;
        }
        let (mut inflow, mut outflow) = (Decimal::ZERO, Decimal::ZERO);
        while let Some(&(_, day_in, day_out)) =
            flows.next_if(|(flow_date, _, _)| *flow_date <= date)
        {
            inflow += day_in;
            outflow += day_out;
        }
        units += arith::div(inflow, previous_price).ok_or(out_of_range.clone())?;
        // A withdrawal sells at most what the replay holds: the scope may
        // take out more than the benchmark would have grown to.
        let wanted = arith::div(outflow, price).ok_or(out_of_range.clone())?;
        let sold = wanted.min(units.max(Decimal::ZERO));
        units -= sold;
        let outflow = arith::mul(sold, price).ok_or(out_of_range.clone())?;
        contributed += inflow - outflow;
        let value = arith::mul(units, price).ok_or(out_of_range.clone())?;
        let flow = DailyFlow {
            inflow_base: inflow,
            outflow_base: outflow,
            source: if inflow.is_zero() && outflow.is_zero() {
                FlowSource::NoFlow
            } else {
                FlowSource::CashAmount
            },
        };
        history.push(replay_day(date, value, contributed, flow));
        previous_price = price;
    }
    Ok(history)
}
