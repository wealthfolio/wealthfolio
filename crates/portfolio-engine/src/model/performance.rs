//! Performance outputs: the legacy `PerformanceResult` contract, typed.

use std::fmt;

use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::canonical::TrackingMode;
use super::scalar::{AccountId, ActivityId, Currency};
use super::valuation::BasisStatus;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum ReturnMethod {
    #[default]
    TimeWeighted,
    ValueReturn,
    /// Price-only return of a quoted symbol (no cash flows).
    SymbolPriceBased,
    NotApplicable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum QualityStatus {
    Ok,
    Partial,
    NoData,
    NotApplicable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum SummaryBasis {
    MarketValue,
    BookBasis,
    Mixed,
    #[default]
    NotApplicable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum SummaryStatus {
    Complete,
    #[default]
    Unavailable,
}

/// One way of measuring return over the period: its value for the period,
/// its yearly rate where one is computed, its cumulative curve when a
/// series was requested, and why the period value is missing when it is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ReturnView {
    /// Dates used for the return, including any synthetic opening close and excluding idle days after exit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measurement_period: Option<super::state::DateRange>,
    #[serde(default, with = "crate::model::decimal_serde::option")]
    pub period: Option<Decimal>,
    #[serde(default, with = "crate::model::decimal_serde::option")]
    pub annualized: Option<Decimal>,
    #[serde(default)]
    pub series: Vec<SeriesPoint>,
    #[serde(default)]
    pub unavailable_reason: Option<QualityNote>,
}

impl ReturnView {
    pub(crate) fn unavailable(reason: QualityNote) -> Self {
        Self {
            unavailable_reason: Some(reason),
            ..Self::default()
        }
    }
}

/// Every return the engine computes for a scope. Each view keeps one
/// meaning for every kind of scope; a host picks which one to show.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Returns {
    /// Time-weighted: compounded sub-period returns, so deposits and
    /// withdrawals do not move it.
    pub twr: ReturnView,
    /// Money-weighted: the internal rate of return on the dated deposits
    /// and withdrawals, for the period; the yearly rate is the same rate
    /// over a year. Only for scopes whose accounts all record them.
    pub money_weighted: ReturnView,
    /// ROI, the gain over the capital put in: book cost for a holdings
    /// account over its full history, and for a scope mixing holdings and
    /// transactions accounts the sum of their gains over the sum of their
    /// capital. It has no yearly rate.
    pub return_on_cost: ReturnView,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Attribution {
    #[serde(with = "crate::model::decimal_serde")]
    pub contributions: Decimal,
    #[serde(with = "crate::model::decimal_serde")]
    pub distributions: Decimal,
    #[serde(with = "crate::model::decimal_serde")]
    pub income: Decimal,
    #[serde(with = "crate::model::decimal_serde")]
    pub realized_pnl: Decimal,
    #[serde(with = "crate::model::decimal_serde")]
    pub unrealized_pnl_change: Decimal,
    #[serde(with = "crate::model::decimal_serde")]
    pub fx_effect: Decimal,
    #[serde(with = "crate::model::decimal_serde")]
    pub fees: Decimal,
    #[serde(with = "crate::model::decimal_serde")]
    pub taxes: Decimal,
    #[serde(with = "crate::model::decimal_serde")]
    pub residual: Decimal,
}

impl Attribution {
    /// Profit and loss across the attributed components.
    pub fn pnl(&self) -> Decimal {
        self.income + self.realized_pnl + self.unrealized_pnl_change + self.fx_effect
            - self.fees
            - self.taxes
    }
}

/// How the money in and out of a period is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum FlowKnowledge {
    /// Recorded transactions.
    #[default]
    Confirmed,
    /// Estimated: read from the change between two holdings snapshots, or
    /// from a fallback when a transaction's amount was not recorded.
    Inferred,
    /// A flow in the period has no known amount or boundary.
    Missing,
}

impl FlowKnowledge {
    /// The weaker of two: one missing or inferred part marks the total.
    pub(crate) fn combine(self, other: Self) -> Self {
        use FlowKnowledge::*;
        match (self, other) {
            (Missing, _) | (_, Missing) => Missing,
            (Inferred, _) | (_, Inferred) => Inferred,
            _ => Confirmed,
        }
    }
}

/// The amounts a period's return is built from, in base currency, so a host
/// can show what stands behind the percentage. An amount that does not apply
/// to the scope, or cannot be known, is absent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Amounts {
    /// The close the amounts open on, when it is later than the period's
    /// start: an account that earned income before any money was put in is
    /// measured from the close before its first deposit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_date: Option<NaiveDate>,
    /// Value at the opening close; zero when the period opens at inception.
    #[serde(default, with = "crate::model::decimal_serde::option")]
    pub start_value: Option<Decimal>,
    /// Money put in: deposits and transfers in; in an account that does not
    /// track cash, purchases.
    #[serde(default, with = "crate::model::decimal_serde::option")]
    pub money_in: Option<Decimal>,
    /// Money taken out.
    #[serde(default, with = "crate::model::decimal_serde::option")]
    pub money_out: Option<Decimal>,
    #[serde(default, with = "crate::model::decimal_serde::option")]
    pub gain: Option<Decimal>,
    #[serde(default, with = "crate::model::decimal_serde::option")]
    pub end_value: Option<Decimal>,
    /// The capital an ROI divides the gain by: book cost for a holdings
    /// account over its full history, the summed capital of a mixed scope.
    #[serde(default, with = "crate::model::decimal_serde::option")]
    pub capital: Option<Decimal>,
    pub flows: FlowKnowledge,
    /// A mixed scope's two halves: its accounts tracked by transactions and
    /// those tracked by holdings.
    #[serde(default)]
    pub parts: Vec<AmountsPart>,
}

/// The gain and capital of the accounts of one tracking mode in a mixed
/// scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AmountsPart {
    pub tracking: TrackingMode,
    #[serde(with = "crate::model::decimal_serde")]
    pub gain: Decimal,
    #[serde(with = "crate::model::decimal_serde")]
    pub capital: Decimal,
}

/// A transfer in the period that is neither matched to another account nor
/// marked external: the reason a return is withheld.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UnclassifiedTransfer {
    pub activity: ActivityId,
    pub account: AccountId,
    pub date: NaiveDate,
    /// In `currency`, unsigned; absent for a transfer of securities.
    #[serde(default, with = "crate::model::decimal_serde::option")]
    pub amount: Option<Decimal>,
    pub currency: Currency,
    pub outflow: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Risk {
    #[serde(default, with = "crate::model::decimal_serde::option")]
    pub volatility: Option<Decimal>,
    #[serde(default, with = "crate::model::decimal_serde::option")]
    pub max_drawdown: Option<Decimal>,
    pub peak_date: Option<NaiveDate>,
    pub trough_date: Option<NaiveDate>,
    pub recovery_date: Option<NaiveDate>,
    pub drawdown_duration_days: Option<i64>,
    /// Annualised return divided by the depth of the maximum drawdown as
    /// reported.
    #[serde(default, with = "crate::model::decimal_serde::option")]
    pub calmar_ratio: Option<Decimal>,
    /// Annualised return less the risk-free rate, divided by annualised
    /// volatility. The return is the compounded one reported beside it, not
    /// the mean of the period returns, and the volatility is of log returns,
    /// so it can be negative while the mean period return is positive.
    /// Absent, with Sortino, when a loss of 100% or more leaves the
    /// volatility without one of the returns.
    #[serde(default, with = "crate::model::decimal_serde::option")]
    pub sharpe_ratio: Option<Decimal>,
    /// Annualised return less the risk-free rate, divided by annualised
    /// downside deviation: each period's shortfall below its share of the
    /// risk-free rate (below zero without one).
    #[serde(default, with = "crate::model::decimal_serde::option")]
    pub sortino_ratio: Option<Decimal>,
    /// The yearly rate of the `RiskFreeRate` the measurement was given, when
    /// one is set; without one Sharpe and Sortino measure against 0%. A rate
    /// for another currency is reported too, with the ratios withheld.
    #[serde(default, with = "crate::model::decimal_serde::option")]
    pub risk_free_rate: Option<Decimal>,
    /// Why each ratio above is absent. Set whenever the risk figures were
    /// computed and the ratio was not.
    #[serde(default)]
    pub calmar_unavailable_reason: Option<RatioNote>,
    #[serde(default)]
    pub sharpe_unavailable_reason: Option<RatioNote>,
    #[serde(default)]
    pub sortino_unavailable_reason: Option<RatioNote>,
    /// Number of return observations in the series the figures above were
    /// computed from. Volatility, and so Sharpe and Sortino, use the same
    /// observations less any loss of 100% or more, which has no log return.
    #[serde(default)]
    pub period_count: Option<usize>,
}

/// Why a risk ratio is absent: a stable code a host can localise.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RatioNote {
    /// The window is too short to annualise its return.
    UnderAYear,
    /// The window is long enough, but its return, or the samples the
    /// deviations come from, are incomplete.
    IncompleteHistory,
    /// Calmar: the window has no drawdown to divide by.
    NoDrawdown,
    /// Sharpe: the returns do not vary.
    NoVolatility,
    /// Sortino: no return was a loss.
    NoLosses,
    /// Sharpe and Sortino: a loss of 100% or more has no log return, so the
    /// deviations cannot include it.
    TotalLoss,
    /// Sharpe and Sortino: the risk-free rate is set for another currency
    /// than the series is in, so it says nothing about what cash in the
    /// series' currency earns.
    OtherCurrency,
    /// Sortino with a nonzero risk-free rate: no return fell below its share
    /// of it. A zero rate keeps `NoLosses`.
    NoneBelowRiskFree,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DataQuality {
    pub status: QualityStatus,
    pub warnings: Vec<QualityNote>,
    pub not_applicable_reasons: Vec<QualityNote>,
}

/// Which figure a note is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Metric {
    Twr,
    MoneyWeighted,
    ReturnOnCost,
    Pnl,
}

impl fmt::Display for Metric {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Twr => "TWR",
            Self::MoneyWeighted => "Money-weighted return",
            Self::ReturnOnCost => "ROI",
            Self::Pnl => "P&L",
        })
    }
}

/// What a note's figure was computed for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "account", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Subject {
    HoldingsScope,
    HoldingsAccount(String),
}

impl fmt::Display for Subject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::HoldingsScope => f.write_str("holdings-only scope"),
            Self::HoldingsAccount(account) => write!(f, "holdings account {account}"),
        }
    }
}

/// Attribution component a skipped conversion belonged to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Component {
    Income,
    Fee,
    Tax,
}

impl fmt::Display for Component {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Income => "Income",
            Self::Fee => "Fee",
            Self::Tax => "Tax",
        })
    }
}

/// A warning or not-applicable reason on a performance result: a stable
/// code with its data, so a host can localise it. `Display` renders the
/// English text hosts show today.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "code", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum QualityNote {
    TwoValuationPointsRequired,
    NoAccountsSelected,
    ScopeHistoryIncomplete {
        detail: String,
    },
    ScopeMetricsUnavailable,
    TwoQuotePointsRequired,
    NonPositiveStartingQuote,
    PriceSeriesOutOfRange,
    SymbolPriceOnly,
    HoldingsTwrNotApplicable,
    HoldingsReturnOutOfRange,
    FlowsNotInferred {
        metric: Metric,
        subject: Subject,
    },
    HoldingsValueReturnUnavailable,
    HoldingsNonPositiveStart,
    NonPositiveBookBasis {
        metric: Metric,
        subject: Subject,
    },
    IncompleteBookBasis {
        metric: Metric,
        subject: Subject,
    },
    PnlUnavailable {
        subject: Subject,
    },
    HoldingsFlowsEstimated,
    HoldingsMoneyWeightedNotApplicable,
    ReturnOnCostNotApplicable,
    MoneyWeightedUnknownFlow,
    MoneyWeightedNoCapital,
    MoneyWeightedNoSolution,
    MoneyWeightedOutOfRange,
    /// A benchmark asked to replay a scope's money could not: the scope's
    /// own money-weighted return is unavailable, or its history could not be
    /// read.
    BenchmarkReplayUnavailable,
    CoverageUnavailable {
        metric: Metric,
    },
    NetContributionFlows,
    DegradedFlowProvenance,
    PartialUnpricedRows,
    TwrUnknownFlow {
        date: NaiveDate,
    },
    TwrCoverageUnavailable {
        date: NaiveDate,
    },
    TwrNegativeValue {
        date: NaiveDate,
    },
    TwrNegativeDenominator {
        date: NaiveDate,
    },
    TwrOutOfRange {
        date: NaiveDate,
    },
    TwrNoChain,
    AttributionIncomplete {
        #[serde(with = "crate::model::decimal_serde")]
        difference: Decimal,
        #[serde(with = "crate::model::decimal_serde")]
        tolerance: Decimal,
    },
    AttributionSkipped {
        component: Component,
        activity: String,
    },
    RealizedSkipped {
        disposal: String,
    },
    RealizedSkippedAcquisitionFx {
        disposal: String,
    },
    ScopedFxSkippedRate {
        account: String,
    },
    ScopedFxSkippedRange {
        account: String,
    },
    CashFxUnavailable {
        account: String,
        date: NaiveDate,
    },
    ExternalMarkerIgnored {
        group: String,
    },
    MixedScope,
    MixedTwrNotApplicable,
    MixedMoneyWeightedNotApplicable,
    MixedSkippedTwoPoints {
        account: String,
    },
    MixedSkippedNegative {
        account: String,
    },
    MixedHoldingsFlowsEstimated {
        account: String,
    },
    MixedExcludedFlows {
        account: String,
    },
    MixedExcludedBasis {
        account: String,
    },
    MixedPercentExcluded {
        account: String,
    },
    MixedPercentNoDenominator {
        account: String,
    },
    MixedCoverageDiffers,
    MixedReturnOutOfRange,
    MixedNonPositiveDenominators,
    MixedSeriesUnavailable,
    MixedAttributionUnreconciled {
        #[serde(with = "crate::model::decimal_serde")]
        delta: Decimal,
    },
}

impl QualityNote {
    /// Stable `SCREAMING_SNAKE_CASE` code matching this note's serialized
    /// `"code"` tag, without allocating a JSON representation.
    pub const fn code(&self) -> &'static str {
        use QualityNote::*;
        match self {
            TwoValuationPointsRequired => "TWO_VALUATION_POINTS_REQUIRED",
            NoAccountsSelected => "NO_ACCOUNTS_SELECTED",
            ScopeHistoryIncomplete { .. } => "SCOPE_HISTORY_INCOMPLETE",
            ScopeMetricsUnavailable => "SCOPE_METRICS_UNAVAILABLE",
            TwoQuotePointsRequired => "TWO_QUOTE_POINTS_REQUIRED",
            NonPositiveStartingQuote => "NON_POSITIVE_STARTING_QUOTE",
            PriceSeriesOutOfRange => "PRICE_SERIES_OUT_OF_RANGE",
            SymbolPriceOnly => "SYMBOL_PRICE_ONLY",
            HoldingsTwrNotApplicable => "HOLDINGS_TWR_NOT_APPLICABLE",
            HoldingsReturnOutOfRange => "HOLDINGS_RETURN_OUT_OF_RANGE",
            FlowsNotInferred { .. } => "FLOWS_NOT_INFERRED",
            HoldingsValueReturnUnavailable => "HOLDINGS_VALUE_RETURN_UNAVAILABLE",
            HoldingsNonPositiveStart => "HOLDINGS_NON_POSITIVE_START",
            NonPositiveBookBasis { .. } => "NON_POSITIVE_BOOK_BASIS",
            IncompleteBookBasis { .. } => "INCOMPLETE_BOOK_BASIS",
            PnlUnavailable { .. } => "PNL_UNAVAILABLE",
            HoldingsFlowsEstimated => "HOLDINGS_FLOWS_ESTIMATED",
            HoldingsMoneyWeightedNotApplicable => "HOLDINGS_MONEY_WEIGHTED_NOT_APPLICABLE",
            ReturnOnCostNotApplicable => "RETURN_ON_COST_NOT_APPLICABLE",
            MoneyWeightedUnknownFlow => "MONEY_WEIGHTED_UNKNOWN_FLOW",
            MoneyWeightedNoCapital => "MONEY_WEIGHTED_NO_CAPITAL",
            MoneyWeightedNoSolution => "MONEY_WEIGHTED_NO_SOLUTION",
            MoneyWeightedOutOfRange => "MONEY_WEIGHTED_OUT_OF_RANGE",
            BenchmarkReplayUnavailable => "BENCHMARK_REPLAY_UNAVAILABLE",
            CoverageUnavailable { .. } => "COVERAGE_UNAVAILABLE",
            NetContributionFlows => "NET_CONTRIBUTION_FLOWS",
            DegradedFlowProvenance => "DEGRADED_FLOW_PROVENANCE",
            PartialUnpricedRows => "PARTIAL_UNPRICED_ROWS",
            TwrUnknownFlow { .. } => "TWR_UNKNOWN_FLOW",
            TwrCoverageUnavailable { .. } => "TWR_COVERAGE_UNAVAILABLE",
            TwrNegativeValue { .. } => "TWR_NEGATIVE_VALUE",
            TwrNegativeDenominator { .. } => "TWR_NEGATIVE_DENOMINATOR",
            TwrOutOfRange { .. } => "TWR_OUT_OF_RANGE",
            TwrNoChain => "TWR_NO_CHAIN",
            AttributionIncomplete { .. } => "ATTRIBUTION_INCOMPLETE",
            AttributionSkipped { .. } => "ATTRIBUTION_SKIPPED",
            RealizedSkipped { .. } => "REALIZED_SKIPPED",
            RealizedSkippedAcquisitionFx { .. } => "REALIZED_SKIPPED_ACQUISITION_FX",
            ScopedFxSkippedRate { .. } => "SCOPED_FX_SKIPPED_RATE",
            ScopedFxSkippedRange { .. } => "SCOPED_FX_SKIPPED_RANGE",
            CashFxUnavailable { .. } => "CASH_FX_UNAVAILABLE",
            ExternalMarkerIgnored { .. } => "EXTERNAL_MARKER_IGNORED",
            MixedScope => "MIXED_SCOPE",
            MixedTwrNotApplicable => "MIXED_TWR_NOT_APPLICABLE",
            MixedMoneyWeightedNotApplicable => "MIXED_MONEY_WEIGHTED_NOT_APPLICABLE",
            MixedSkippedTwoPoints { .. } => "MIXED_SKIPPED_TWO_POINTS",
            MixedSkippedNegative { .. } => "MIXED_SKIPPED_NEGATIVE",
            MixedHoldingsFlowsEstimated { .. } => "MIXED_HOLDINGS_FLOWS_ESTIMATED",
            MixedExcludedFlows { .. } => "MIXED_EXCLUDED_FLOWS",
            MixedExcludedBasis { .. } => "MIXED_EXCLUDED_BASIS",
            MixedPercentExcluded { .. } => "MIXED_PERCENT_EXCLUDED",
            MixedPercentNoDenominator { .. } => "MIXED_PERCENT_NO_DENOMINATOR",
            MixedCoverageDiffers => "MIXED_COVERAGE_DIFFERS",
            MixedReturnOutOfRange => "MIXED_RETURN_OUT_OF_RANGE",
            MixedNonPositiveDenominators => "MIXED_NON_POSITIVE_DENOMINATORS",
            MixedSeriesUnavailable => "MIXED_SERIES_UNAVAILABLE",
            MixedAttributionUnreconciled { .. } => "MIXED_ATTRIBUTION_UNRECONCILED",
        }
    }
}

impl fmt::Display for QualityNote {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use QualityNote::*;
        const REVIEW: &str = "Review the underlying transactions, prices, and cash balances.";
        match self {
            TwoValuationPointsRequired => f.write_str("Performance unavailable: at least two valuation points are required."),
            NoAccountsSelected => f.write_str("Performance unavailable: no accounts selected."),
            ScopeHistoryIncomplete { detail } => write!(f, "Performance is partially unavailable for this scope because valuation history is incomplete: {detail}"),
            ScopeMetricsUnavailable => f.write_str("Performance metrics unavailable because scoped valuation history is incomplete."),
            TwoQuotePointsRequired => f.write_str("Performance unavailable: at least two quote points are required."),
            NonPositiveStartingQuote => f.write_str("Performance unavailable: starting quote price is non-positive."),
            PriceSeriesOutOfRange => f.write_str("Performance unavailable: the price series is outside the supported range."),
            SymbolPriceOnly => f.write_str("Symbol-only performance uses price quotes only; dividends and distributions are excluded unless the quote series is total-return adjusted."),
            HoldingsTwrNotApplicable => f.write_str("TWR unavailable for holdings-only scopes because transaction cash flows are not tracked."),
            HoldingsReturnOutOfRange => f.write_str("TWR unavailable for holdings-only scope because the compounded return is outside the supported range."),
            FlowsNotInferred { metric, subject } => write!(f, "{metric} unavailable for {subject} because external cash flows could not be inferred from snapshots."),
            HoldingsValueReturnUnavailable => f.write_str("ROI unavailable for holdings-only scope."),
            HoldingsNonPositiveStart => f.write_str("TWR unavailable for holdings-only scope because starting total value is zero or negative."),
            NonPositiveBookBasis { metric, subject } => write!(f, "{metric} unavailable for {subject} because ending book basis is zero or negative."),
            IncompleteBookBasis { metric, subject } => write!(f, "{metric} unavailable for {subject} because book basis is incomplete."),
            PnlUnavailable { subject } => write!(f, "P&L unavailable for {subject}."),
            HoldingsFlowsEstimated => f.write_str("External cash flows for this holdings-tracked scope are estimated from position and cash changes between snapshots; cash income received between snapshots may not be captured in period gains."),
            HoldingsMoneyWeightedNotApplicable => f.write_str("Money-weighted return unavailable for a holdings account because its deposits and withdrawals are not recorded."),
            ReturnOnCostNotApplicable => f.write_str("ROI (gain over what was paid) applies to holdings accounts over their full history."),
            MoneyWeightedUnknownFlow => f.write_str("Money-weighted return unavailable because a deposit or withdrawal in the period has no known amount."),
            MoneyWeightedNoCapital => f.write_str("Money-weighted return unavailable because no capital was invested on average over the period."),
            MoneyWeightedNoSolution => f.write_str("Money-weighted return unavailable because no rate of return fits the deposits, withdrawals and values in the period."),
            MoneyWeightedOutOfRange => f.write_str("Money-weighted return unavailable because it is outside the supported range."),
            BenchmarkReplayUnavailable => f.write_str("The benchmark's money-weighted return is unavailable because the selected accounts' deposits and withdrawals could not be replayed into it: their own money-weighted return is unavailable."),
            CoverageUnavailable { metric } => write!(f, "{metric} unavailable because valuation coverage is unavailable at the period start or end; review missing prices or manual valuations."),
            NetContributionFlows => f.write_str("External cash flows were inferred from net contribution deltas for part of this period because gross daily flow data was unavailable; same-day deposits and withdrawals may be netted."),
            DegradedFlowProvenance => f.write_str("External cash flow provenance is incomplete for part of this period; return and attribution results may include degraded flow data."),
            PartialUnpricedRows => f.write_str("Some valuation rows exclude unpriced held positions; returns are computed on the priced subset and may not represent the full scope."),
            TwrUnknownFlow { date } => write!(f, "TWR unavailable for {date} because an external flow amount or transfer boundary is unknown."),
            TwrCoverageUnavailable { date } => write!(f, "TWR unavailable for {date} because valuation coverage is unavailable; review missing prices or manual valuations."),
            TwrNegativeValue { date } => write!(f, "TWR unavailable for {date} because portfolio value is negative. {REVIEW}"),
            TwrNegativeDenominator { date } => write!(f, "TWR unavailable for {date} because the return denominator (opening value + inflow) is negative. {REVIEW}"),
            TwrOutOfRange { date } => write!(f, "TWR unavailable for {date} because the compounded return is outside the supported range."),
            TwrNoChain => f.write_str("TWR unavailable: no period starts with positive opening value and denominator of at least 1 base currency unit."),
            AttributionIncomplete { difference, tolerance } => write!(f, "Performance attribution is incomplete for this period. Difference: {difference}; tolerance: {tolerance}. Review Health Center for possible data issues."),
            AttributionSkipped { component, activity } => write!(f, "{component} attribution skipped for activity {activity} because FX conversion failed."),
            RealizedSkipped { disposal } => write!(f, "Realized P&L attribution skipped for disposal {disposal} because FX conversion was unavailable."),
            RealizedSkippedAcquisitionFx { disposal } => write!(f, "Realized P&L attribution skipped for disposal {disposal} because acquisition FX conversion was unavailable."),
            ScopedFxSkippedRate { account } => write!(f, "Scoped FX attribution skipped for account {account} because its end-date FX rate is unavailable."),
            ScopedFxSkippedRange { account } => write!(f, "Scoped FX attribution skipped for account {account} because its converted movement is outside the supported range."),
            CashFxUnavailable { account, date } => write!(f, "Cash FX attribution is incomplete for account {account} on {date} because its exposure or valuation rate is unavailable."),
            ExternalMarkerIgnored { group } => write!(f, "Transfer group {group} ignored external transfer metadata because the valid pair is internal to the selected scope."),
            MixedScope => f.write_str("This scope mixes transaction-mode and holdings-mode accounts, so time-weighted and money-weighted returns are unavailable. ROI adds up each account's gain and invested capital."),
            MixedTwrNotApplicable => f.write_str("TWR unavailable for mixed transaction and holdings scopes."),
            MixedMoneyWeightedNotApplicable => f.write_str("Money-weighted return unavailable for mixed transaction and holdings scopes because holdings accounts have no recorded deposits and withdrawals."),
            MixedSkippedTwoPoints { account } => write!(f, "Mixed performance skipped account {account} because at least two valuation points are required."),
            MixedSkippedNegative { account } => write!(f, "Mixed performance skipped account {account} because it has negative portfolio value in its history. Please review the underlying transactions and holdings."),
            MixedHoldingsFlowsEstimated { account } => write!(f, "External cash flows for holdings account {account} are estimated from position and cash changes between snapshots."),
            MixedExcludedFlows { account } => write!(f, "Mixed performance excluded account {account} because its external cash flows could not be inferred from snapshots."),
            MixedExcludedBasis { account } => write!(f, "Mixed performance excluded account {account} from all-time gain/loss because its holdings basis is incomplete or unavailable."),
            MixedPercentExcluded { account } => write!(f, "Mixed performance percentage excluded account {account} because its summary amount is unavailable."),
            MixedPercentNoDenominator { account } => write!(f, "Mixed performance percentage unavailable because account {account} contributes to the summary amount but has no valid return denominator."),
            MixedCoverageDiffers => f.write_str("ROI unavailable for mixed scope because some accounts have no gain or invested capital to add up."),
            MixedReturnOutOfRange => f.write_str("ROI unavailable for mixed scope because it is outside the supported range."),
            MixedNonPositiveDenominators => f.write_str("ROI unavailable for mixed scope because no capital was invested on average."),
            MixedSeriesUnavailable => f.write_str("Return series unavailable for mixed scopes because transaction and holdings components use different baselines."),
            MixedAttributionUnreconciled { delta } => write!(f, "Mixed performance attribution did not reconcile to the summary amount; unreconciled delta is {delta}."),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Summary {
    #[serde(default, with = "crate::model::decimal_serde::option")]
    pub amount: Option<Decimal>,
    pub basis: SummaryBasis,
    pub quality: QualityStatus,
    pub amount_status: SummaryStatus,
    pub basis_status: BasisStatus,
    pub reasons: Vec<QualityNote>,
}

impl Default for Summary {
    fn default() -> Self {
        Self {
            amount: None,
            basis: SummaryBasis::NotApplicable,
            quality: QualityStatus::NotApplicable,
            amount_status: SummaryStatus::Unavailable,
            basis_status: BasisStatus::NotApplicable,
            reasons: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SeriesPoint {
    /// When a point carries a prior exit return, the date that return was measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_date: Option<NaiveDate>,
    pub date: NaiveDate,
    #[serde(with = "crate::model::decimal_serde")]
    pub value: Decimal,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PerformanceResult {
    pub scope: String,
    pub currency: Currency,
    pub period_start: Option<NaiveDate>,
    pub period_end: Option<NaiveDate>,
    pub method: ReturnMethod,
    pub returns: Returns,
    pub attribution: Attribution,
    pub risk: Risk,
    pub data_quality: DataQuality,
    pub basis_status: BasisStatus,
    pub summary: Summary,
    pub is_holdings_mode: bool,
    pub is_mixed_tracking_mode: bool,
    /// What the returns are built from.
    #[serde(default)]
    pub amounts: Amounts,
    /// Transfers in the period whose boundary is unknown; any one withholds
    /// the time- and money-weighted returns.
    #[serde(default)]
    pub unclassified_transfers: Vec<UnclassifiedTransfer>,
    /// Dated holdings scope with an unpriceable transition: the summary
    /// amount and every return stay unavailable through every refresh. Internal
    /// to `measure`; not part of the result a host reads.
    #[serde(skip)]
    pub(crate) holdings_flows_unavailable: bool,
    /// A period endpoint is UNAVAILABLE: every return and the headline
    /// amount stay unavailable through every refresh. Internal to
    /// `measure`; not part of the result a host reads.
    #[serde(skip)]
    pub(crate) coverage_unavailable: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    #[test]
    fn notes_render_the_english_hosts_show_and_serialise_as_codes() {
        let note = QualityNote::IncompleteBookBasis {
            metric: Metric::Pnl,
            subject: Subject::HoldingsAccount("acc-1".into()),
        };
        assert_eq!(
            note.to_string(),
            "P&L unavailable for holdings account acc-1 because book basis is incomplete."
        );
        let residual = QualityNote::AttributionIncomplete {
            difference: dec!(-5),
            tolerance: dec!(2.09),
        };
        assert_eq!(
            residual.to_string(),
            "Performance attribution is incomplete for this period. Difference: -5; tolerance: 2.09. Review Health Center for possible data issues."
        );
        let json = serde_json::to_value(&residual).unwrap();
        assert_eq!(json["code"], residual.code());
        assert_eq!(json["code"], "ATTRIBUTION_INCOMPLETE");
        assert_eq!(json["difference"], "-5");
        let back: QualityNote = serde_json::from_value(json).unwrap();
        assert_eq!(back, residual);
        assert_eq!(
            note.code(),
            serde_json::to_value(&note).unwrap()["code"]
                .as_str()
                .unwrap()
        );
        assert_eq!(
            QualityNote::BenchmarkReplayUnavailable.code(),
            serde_json::to_value(QualityNote::BenchmarkReplayUnavailable).unwrap()["code"]
                .as_str()
                .unwrap()
        );
    }

    #[test]
    fn every_quality_note_code_matches_its_serde_tag() {
        use QualityNote::*;
        let date = NaiveDate::from_ymd_opt(2026, 1, 2).unwrap();
        let acc = || "acc-1".to_string();
        let all_variants = [
            TwoValuationPointsRequired,
            NoAccountsSelected,
            ScopeHistoryIncomplete { detail: "d".into() },
            ScopeMetricsUnavailable,
            TwoQuotePointsRequired,
            NonPositiveStartingQuote,
            PriceSeriesOutOfRange,
            SymbolPriceOnly,
            HoldingsTwrNotApplicable,
            HoldingsReturnOutOfRange,
            FlowsNotInferred {
                metric: Metric::Twr,
                subject: Subject::HoldingsScope,
            },
            HoldingsValueReturnUnavailable,
            HoldingsNonPositiveStart,
            NonPositiveBookBasis {
                metric: Metric::ReturnOnCost,
                subject: Subject::HoldingsScope,
            },
            IncompleteBookBasis {
                metric: Metric::Pnl,
                subject: Subject::HoldingsScope,
            },
            PnlUnavailable {
                subject: Subject::HoldingsScope,
            },
            HoldingsFlowsEstimated,
            HoldingsMoneyWeightedNotApplicable,
            ReturnOnCostNotApplicable,
            MoneyWeightedUnknownFlow,
            MoneyWeightedNoCapital,
            MoneyWeightedNoSolution,
            MoneyWeightedOutOfRange,
            BenchmarkReplayUnavailable,
            CoverageUnavailable {
                metric: Metric::MoneyWeighted,
            },
            NetContributionFlows,
            DegradedFlowProvenance,
            PartialUnpricedRows,
            TwrUnknownFlow { date },
            TwrCoverageUnavailable { date },
            TwrNegativeValue { date },
            TwrNegativeDenominator { date },
            TwrOutOfRange { date },
            TwrNoChain,
            AttributionIncomplete {
                difference: dec!(1),
                tolerance: dec!(0.5),
            },
            AttributionSkipped {
                component: Component::Income,
                activity: "act-1".into(),
            },
            RealizedSkipped {
                disposal: "disp-1".into(),
            },
            RealizedSkippedAcquisitionFx {
                disposal: "disp-1".into(),
            },
            ScopedFxSkippedRate { account: acc() },
            ScopedFxSkippedRange { account: acc() },
            CashFxUnavailable {
                account: acc(),
                date,
            },
            ExternalMarkerIgnored {
                group: "grp-1".into(),
            },
            MixedScope,
            MixedTwrNotApplicable,
            MixedMoneyWeightedNotApplicable,
            MixedSkippedTwoPoints { account: acc() },
            MixedSkippedNegative { account: acc() },
            MixedHoldingsFlowsEstimated { account: acc() },
            MixedExcludedFlows { account: acc() },
            MixedExcludedBasis { account: acc() },
            MixedPercentExcluded { account: acc() },
            MixedPercentNoDenominator { account: acc() },
            MixedCoverageDiffers,
            MixedReturnOutOfRange,
            MixedNonPositiveDenominators,
            MixedSeriesUnavailable,
            MixedAttributionUnreconciled { delta: dec!(1) },
        ];
        // Exhaustive match so adding a new QualityNote variant reminds this test to cover it.
        for note in &all_variants {
            let serialized = serde_json::to_value(note).unwrap();
            assert_eq!(
                note.code(),
                serialized["code"].as_str().unwrap(),
                "code() drifted from serde tag for {note:?}"
            );
            match note {
                TwoValuationPointsRequired
                | NoAccountsSelected
                | ScopeHistoryIncomplete { .. }
                | ScopeMetricsUnavailable
                | TwoQuotePointsRequired
                | NonPositiveStartingQuote
                | PriceSeriesOutOfRange
                | SymbolPriceOnly
                | HoldingsTwrNotApplicable
                | HoldingsReturnOutOfRange
                | FlowsNotInferred { .. }
                | HoldingsValueReturnUnavailable
                | HoldingsNonPositiveStart
                | NonPositiveBookBasis { .. }
                | IncompleteBookBasis { .. }
                | PnlUnavailable { .. }
                | HoldingsFlowsEstimated
                | HoldingsMoneyWeightedNotApplicable
                | ReturnOnCostNotApplicable
                | MoneyWeightedUnknownFlow
                | MoneyWeightedNoCapital
                | MoneyWeightedNoSolution
                | MoneyWeightedOutOfRange
                | BenchmarkReplayUnavailable
                | CoverageUnavailable { .. }
                | NetContributionFlows
                | DegradedFlowProvenance
                | PartialUnpricedRows
                | TwrUnknownFlow { .. }
                | TwrCoverageUnavailable { .. }
                | TwrNegativeValue { .. }
                | TwrNegativeDenominator { .. }
                | TwrOutOfRange { .. }
                | TwrNoChain
                | AttributionIncomplete { .. }
                | AttributionSkipped { .. }
                | RealizedSkipped { .. }
                | RealizedSkippedAcquisitionFx { .. }
                | ScopedFxSkippedRate { .. }
                | ScopedFxSkippedRange { .. }
                | CashFxUnavailable { .. }
                | ExternalMarkerIgnored { .. }
                | MixedScope
                | MixedTwrNotApplicable
                | MixedMoneyWeightedNotApplicable
                | MixedSkippedTwoPoints { .. }
                | MixedSkippedNegative { .. }
                | MixedHoldingsFlowsEstimated { .. }
                | MixedExcludedFlows { .. }
                | MixedExcludedBasis { .. }
                | MixedPercentExcluded { .. }
                | MixedPercentNoDenominator { .. }
                | MixedCoverageDiffers
                | MixedReturnOutOfRange
                | MixedNonPositiveDenominators
                | MixedSeriesUnavailable
                | MixedAttributionUnreconciled { .. } => {}
            }
        }
        assert_eq!(all_variants.len(), 57);
    }
}
