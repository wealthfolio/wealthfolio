//! What the Net Worth page reads out of a balance sheet and its history:
//! changes over a period, monthly pace, momentum against the period before, and
//! how the assets flow into net worth.
//!
//! These are the rules of the web page (`pages/net-worth/components/utils.ts`
//! and `net-worth-flow-utils.ts`), worked out here so every client shows the
//! same figures.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use chrono::{Days, NaiveDate};
use regex::Regex;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;

use super::net_worth_model::{BreakdownItem, NetWorthHistoryPoint, NetWorthResponse};
use crate::portfolio::dashboard_period::DayRange;
use crate::portfolio::valuation::ValuationStatus;

/// A starting value below this is no baseline to divide by. Over long periods
/// the first point is often zero, or rounding residue carried from years ago.
const BASELINE_FLOOR: Decimal = Decimal::ONE;
/// Amounts closer to zero than this don't count as money.
const EPSILON: Decimal = dec!(0.005);
const DAYS_PER_MONTH: Decimal = dec!(30.4375);
/// Holdings drawn per category before the smallest fold into one.
const MAX_VISIBLE_LEAVES: usize = 4;
/// Category key of the investments row, whose items are accounts.
const INVESTMENTS: &str = "investments";

#[derive(Debug, Clone, PartialEq)]
pub struct ValueChange {
    /// Positive when it is good for net worth: a debt that shrank is positive.
    pub amount: Decimal,
    /// Change over the starting value (0.145 = 14.5%); `None` when the period
    /// starts with no usable baseline.
    pub ratio: Option<Decimal>,
    /// Added during the period.
    pub is_new: bool,
}

/// Change from the first to the last value of a period.
pub fn value_change(
    first: Decimal,
    last: Decimal,
    is_liability: bool,
    had_earlier_balance: bool,
) -> ValueChange {
    let amount = if is_liability {
        first - last
    } else {
        last - first
    };
    let has_baseline = first.abs() >= BASELINE_FLOOR;
    ValueChange {
        amount,
        ratio: has_baseline.then(|| amount / first.abs()),
        is_new: !has_baseline && !had_earlier_balance && last.abs() >= BASELINE_FLOOR,
    }
}

/// Values can be compared only when every day of the period is complete:
/// bridging a gap would read as growth.
pub fn comparable(history: &[NetWorthHistoryPoint]) -> &[NetWorthHistoryPoint] {
    let complete = history
        .iter()
        .all(|point| point.value_status == ValuationStatus::Complete);
    if complete && history.len() >= 2 {
        history
    } else {
        &[]
    }
}

fn ends(
    history: &[NetWorthHistoryPoint],
) -> Option<(&NetWorthHistoryPoint, &NetWorthHistoryPoint)> {
    let history = comparable(history);
    Some((history.first()?, history.last()?))
}

/// Change of net worth itself. Its ratio is left out when the period starts at
/// or below zero, or ends below it: a percentage of a debt says nothing.
pub fn net_worth_change(history: &[NetWorthHistoryPoint]) -> Option<ValueChange> {
    let (first, last) = ends(history)?;
    let mut change = value_change(first.net_worth, last.net_worth, false, false);
    if first.net_worth <= Decimal::ZERO || last.net_worth < Decimal::ZERO {
        change.ratio = None;
        change.is_new = false;
    }
    Some(change)
}

/// Value of one breakdown row on a day. `key` is the category for assets and
/// the item's id for liabilities.
pub fn row_value(point: &NetWorthHistoryPoint, key: &str) -> Decimal {
    point.breakdown.get(key).copied().unwrap_or_default()
}

/// Change of one breakdown row. `first_value_date` tells a card paid off before
/// the period and used again from one opened during it.
pub fn row_change(
    history: &[NetWorthHistoryPoint],
    key: &str,
    is_liability: bool,
    first_value_date: Option<NaiveDate>,
) -> Option<ValueChange> {
    let (first, last) = ends(history)?;
    Some(value_change(
        row_value(first, key),
        row_value(last, key),
        is_liability,
        first_value_date.is_some_and(|date| date < first.date),
    ))
}

/// `value` as a fraction of `total`.
pub fn share_of(value: Decimal, total: Decimal) -> Decimal {
    if total > Decimal::ZERO {
        value / total
    } else {
        Decimal::ZERO
    }
}

// ── Pace ────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaceDriverKind {
    /// Portfolio value beyond what was paid in.
    Investments,
    /// Properties, vehicles and the like, including newly recorded ones.
    OtherAssets,
    Contributions,
    /// Positive when debts shrank.
    Debt,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PaceDriver {
    pub kind: PaceDriverKind,
    pub amount: Decimal,
    pub per_month: Decimal,
}

/// How fast net worth moved over a period, and what moved it.
#[derive(Debug, Clone, PartialEq)]
pub struct NetWorthPace {
    pub start_date: NaiveDate,
    pub change: Decimal,
    pub per_month: Decimal,
    /// What moved, largest first.
    pub drivers: Vec<PaceDriver>,
    /// This pace over the trailing year's, when both point the same way.
    pub trailing_year_multiple: Option<Decimal>,
}

fn months_between(from: NaiveDate, to: NaiveDate) -> Decimal {
    Decimal::from((to - from).num_days().max(0)) / DAYS_PER_MONTH
}

fn per_month(amount: Decimal, months: Decimal) -> Decimal {
    if months > Decimal::ZERO {
        amount / months
    } else {
        amount
    }
}

/// Pace over `history`. `trailing` covers at least the year before `today` when
/// the comparison with it makes sense; pass nothing for the whole history.
pub fn net_worth_pace(
    history: &[NetWorthHistoryPoint],
    trailing: Option<&[NetWorthHistoryPoint]>,
    today: NaiveDate,
) -> Option<NetWorthPace> {
    let (first, last) = ends(history)?;
    let months = months_between(first.date, last.date);
    let invested_gain =
        |point: &NetWorthHistoryPoint| point.portfolio_value - point.net_contribution;
    let mut drivers: Vec<PaceDriver> = [
        (
            PaceDriverKind::Investments,
            invested_gain(last) - invested_gain(first),
        ),
        (
            PaceDriverKind::OtherAssets,
            last.alternative_assets_value - first.alternative_assets_value,
        ),
        (
            PaceDriverKind::Contributions,
            last.net_contribution - first.net_contribution,
        ),
        (
            PaceDriverKind::Debt,
            first.total_liabilities - last.total_liabilities,
        ),
    ]
    .into_iter()
    .filter(|(_, amount)| amount.abs() >= EPSILON)
    .map(|(kind, amount)| PaceDriver {
        kind,
        amount,
        per_month: per_month(amount, months),
    })
    .collect();
    drivers.sort_by_key(|driver| std::cmp::Reverse(driver.amount.abs()));

    let change = last.net_worth - first.net_worth;
    let pace = per_month(change, months);
    let trailing_pace = trailing.and_then(|points| trailing_year_pace(points, months, today));
    Some(NetWorthPace {
        start_date: first.date,
        change,
        per_month: pace,
        drivers,
        trailing_year_multiple: trailing_pace
            .filter(|trailing| trailing.abs() > EPSILON)
            .map(|trailing| pace / trailing)
            .filter(|multiple| *multiple > Decimal::ZERO),
    })
}

/// Average monthly change over the year before `today`. `None` when the history
/// is shorter than a year, or the period shown spans nearly all of it and would
/// always compare at about 1×.
fn trailing_year_pace(
    history: &[NetWorthHistoryPoint],
    months_shown: Decimal,
    today: NaiveDate,
) -> Option<Decimal> {
    let cutoff = today.checked_sub_days(Days::new(366))?;
    let year_ago = today.checked_sub_days(Days::new(365))?;
    let complete = comparable(history);
    let from = complete.partition_point(|point| point.date < cutoff);
    let (first, last) = ends(&complete[from..])?;
    let months = months_between(first.date, last.date);
    (first.date <= year_ago && months - months_shown >= Decimal::ONE)
        .then(|| per_month(last.net_worth - first.net_worth, months))
}

// ── Momentum ────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub struct MonthlyChange {
    /// `YYYY-MM`.
    pub month: String,
    pub amount: Decimal,
    /// In the period shown rather than the one before.
    pub is_current: bool,
}

/// The change over a period against the one over the period before.
#[derive(Debug, Clone, PartialEq)]
pub struct NetWorthMomentum {
    pub change: Decimal,
    /// `None` when the history doesn't reach the period before.
    pub prior_change: Option<Decimal>,
    /// This change minus the prior one.
    pub ahead_by: Option<Decimal>,
    pub months: Vec<MonthlyChange>,
}

/// First day of the period `range` is compared with: the year before for a
/// calendar year, otherwise as many days before.
fn prior_start(range: DayRange, calendar_year: Option<i32>) -> Option<NaiveDate> {
    match calendar_year {
        Some(year) => NaiveDate::from_ymd_opt(year - 1, 1, 1),
        None => {
            let days = (range.to - range.from).num_days().max(1);
            range.from.checked_sub_days(Days::new(days.unsigned_abs()))
        }
    }
}

/// First day of history the page needs: enough for the period before and for
/// the trailing year.
pub fn history_start(range: DayRange, calendar_year: Option<i32>) -> NaiveDate {
    let year_before = range.to.checked_sub_days(Days::new(366));
    [prior_start(range, calendar_year), year_before]
        .into_iter()
        .flatten()
        .fold(range.from, NaiveDate::min)
}

/// Net worth on a day: the last point on or before it, else the first one.
fn net_worth_on(history: &[NetWorthHistoryPoint], date: NaiveDate) -> Decimal {
    let after = history.partition_point(|point| point.date <= date);
    history
        .get(after.saturating_sub(1))
        .map(|point| point.net_worth)
        .unwrap_or_default()
}

/// `history` must reach back to [`history_start`].
pub fn net_worth_momentum(
    history: &[NetWorthHistoryPoint],
    range: DayRange,
    calendar_year: Option<i32>,
) -> Option<NetWorthMomentum> {
    let history = comparable(history);
    let earliest = history.first()?.date;
    let prior_start = prior_start(range, calendar_year)?;
    let start_value = net_worth_on(history, range.from);
    let change = net_worth_on(history, range.to) - start_value;
    let prior_end_value = match calendar_year {
        Some(year) => net_worth_on(history, NaiveDate::from_ymd_opt(year - 1, 12, 31)?),
        None => start_value,
    };
    let prior_change =
        (earliest <= prior_start).then(|| prior_end_value - net_worth_on(history, prior_start));

    let mut month_ends: BTreeMap<String, Decimal> = BTreeMap::new();
    for point in history.iter().filter(|point| point.date >= prior_start) {
        month_ends.insert(point.date.format("%Y-%m").to_string(), point.net_worth);
    }
    let current_month = range.from.format("%Y-%m").to_string();
    let mut previous = None;
    let months = month_ends
        .into_iter()
        .map(|(month, end)| {
            let amount = previous.map_or(Decimal::ZERO, |previous| end - previous);
            previous = Some(end);
            MonthlyChange {
                is_current: month >= current_month,
                month,
                amount,
            }
        })
        .collect();
    Some(NetWorthMomentum {
        change,
        prior_change,
        ahead_by: prior_change.map(|prior| change - prior),
        months,
    })
}

// ── Flow ────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FlowNodeKind {
    /// One holding or account.
    Item,
    /// The smaller items of a category folded together.
    SmallerItems {
        count: usize,
    },
    /// What a category holds beyond its listed items.
    Unattributed,
    Category,
    Assets,
    NetWorth,
    Debts,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FlowNode {
    pub kind: FlowNodeKind,
    /// The item's or category's own name; empty for the kinds a client names.
    pub name: String,
    pub amount: Decimal,
    /// Category the node belongs to; `None` for the totals.
    pub category: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FlowLink {
    /// Indexes into [`NetWorthFlow::nodes`].
    pub source: usize,
    pub target: usize,
    pub amount: Decimal,
    pub category: Option<String>,
}

/// Holdings → categories → assets → net worth and debts.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NetWorthFlow {
    pub nodes: Vec<FlowNode>,
    pub links: Vec<FlowLink>,
}

impl NetWorthFlow {
    fn push(
        &mut self,
        kind: FlowNodeKind,
        name: &str,
        amount: Decimal,
        category: Option<&str>,
    ) -> usize {
        self.nodes.push(FlowNode {
            kind,
            name: name.to_string(),
            amount,
            category: category.map(str::to_string),
        });
        self.nodes.len() - 1
    }

    fn link(&mut self, source: usize, target: usize, category: Option<&str>) {
        // A total's own figure, not its source's: assets feed two totals.
        let amount = if category.is_some() {
            self.nodes[source].amount
        } else {
            self.nodes[target].amount
        };
        self.links.push(FlowLink {
            source,
            target,
            amount,
            category: category.map(str::to_string),
        });
    }
}

/// Builds the flow, or `None` when there are no assets to draw.
///
/// The balance sheet lists no items under investments, so `investment_accounts`
/// supplies them as (account name, investments). They are left out when they add
/// up to more than the category: a ribbon can't be negative, and neither total
/// may be adjusted to fit the other.
pub fn net_worth_flow(
    net_worth: &NetWorthResponse,
    investment_accounts: &[(String, Decimal)],
) -> Option<NetWorthFlow> {
    let mut flow = NetWorthFlow::default();
    let mut categories = Vec::new();
    for category in &net_worth.assets.breakdown {
        if category.value > EPSILON {
            categories.push((
                push_category(&mut flow, category, investment_accounts),
                category,
            ));
        }
    }
    if categories.is_empty() {
        return None;
    }
    let assets = flow.push(FlowNodeKind::Assets, "", net_worth.assets.total, None);
    for (index, category) in categories {
        flow.link(index, assets, Some(&category.category));
    }
    // A negative net worth has no honest ribbon; the page's total still shows it.
    if net_worth.net_worth > EPSILON {
        let total = flow.push(FlowNodeKind::NetWorth, "", net_worth.net_worth, None);
        flow.link(assets, total, None);
    }
    if net_worth.liabilities.total > EPSILON {
        let debts = flow.push(FlowNodeKind::Debts, "", net_worth.liabilities.total, None);
        flow.link(assets, debts, None);
    }
    Some(flow)
}

/// Adds a category after its items, and returns its index.
fn push_category(
    flow: &mut NetWorthFlow,
    category: &BreakdownItem,
    investment_accounts: &[(String, Decimal)],
) -> usize {
    let key = category.category.as_str();
    let account_total: Decimal = investment_accounts.iter().map(|(_, value)| *value).sum();
    let mut items: Vec<(&str, Decimal)> = if key == INVESTMENTS
        && !investment_accounts.is_empty()
        && account_total - category.value <= EPSILON
    {
        investment_accounts
            .iter()
            .map(|(name, value)| (name.as_str(), *value))
            .collect()
    } else {
        category
            .children
            .iter()
            .map(|child| (child.name.as_str(), child.value))
            .collect()
    };
    items.retain(|(_, value)| *value > EPSILON);
    let remainder = category.value - items.iter().map(|(_, value)| *value).sum::<Decimal>();

    let mut sources = Vec::new();
    // An overdraft can make the positive items exceed the category's net total;
    // the category then stays whole.
    if !items.is_empty() && remainder >= -EPSILON {
        items.sort_by_key(|(_, value)| std::cmp::Reverse(*value));
        let visible = if items.len() > MAX_VISIBLE_LEAVES {
            MAX_VISIBLE_LEAVES - 1
        } else {
            items.len()
        };
        for (name, value) in &items[..visible] {
            let name = short_item_name(name);
            sources.push(flow.push(FlowNodeKind::Item, &name, *value, Some(key)));
        }
        let folded = &items[visible..];
        if !folded.is_empty() {
            let kind = FlowNodeKind::SmallerItems {
                count: folded.len(),
            };
            let value = folded.iter().map(|(_, value)| *value).sum();
            sources.push(flow.push(kind, "", value, Some(key)));
        }
        if remainder > EPSILON {
            sources.push(flow.push(FlowNodeKind::Unattributed, "", remainder, Some(key)));
        }
    }
    let index = flow.push(
        FlowNodeKind::Category,
        &category.name,
        category.value,
        Some(key),
    );
    for source in sources {
        flow.link(source, index, Some(key));
    }
    index
}

/// Drops a trailing parenthetical or date from a name drawn in the flow:
/// "Example Fund LP ($50K Basis) - 12/31/2024" → "Example Fund LP". Only a
/// parenthetical after a space is a suffix: "401(k)" is the name.
fn short_item_name(name: &str) -> String {
    static PARENTHETICAL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\s+\([^()]*\)").expect("valid pattern"));
    static TRAILING_DATE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\s*[-–]\s*[\d/.:]+\s*$").expect("valid pattern"));
    let without_notes = PARENTHETICAL.replace_all(name, "");
    let short = TRAILING_DATE.replace(without_notes.trim(), "");
    if short.trim().is_empty() {
        name.to_string()
    } else {
        short.trim().to_string()
    }
}

#[cfg(test)]
mod tests {
    //! The cases of the web's `utils.test.ts` and `net-worth-flow-utils.test.ts`.
    use super::*;
    use crate::portfolio::net_worth::{AssetsSection, LiabilitiesSection};

    fn day(text: &str) -> NaiveDate {
        text.parse().expect("test date")
    }

    fn range(from: &str, to: &str) -> DayRange {
        DayRange {
            from: day(from),
            to: day(to),
        }
    }

    fn point(date: &str, net_worth: i64) -> NetWorthHistoryPoint {
        NetWorthHistoryPoint {
            value_status: ValuationStatus::Complete,
            missing_fx: Vec::new(),
            date: day(date),
            portfolio_value: Decimal::ZERO,
            alternative_assets_value: Decimal::ZERO,
            total_liabilities: Decimal::ZERO,
            total_assets: Decimal::ZERO,
            net_worth: Decimal::from(net_worth),
            net_contribution: Decimal::ZERO,
            breakdown: BTreeMap::new(),
            currency: "USD".into(),
        }
    }

    fn change(first: Decimal, last: Decimal, is_liability: bool) -> ValueChange {
        value_change(first, last, is_liability, false)
    }

    #[test]
    fn changes_follow_the_direction_that_is_good_for_net_worth() {
        let grown = change(dec!(100), dec!(125), false);
        assert_eq!((grown.amount, grown.ratio), (dec!(25), Some(dec!(0.25))));
        let paid_down = change(dec!(125), dec!(100), true);
        assert_eq!(
            (paid_down.amount, paid_down.ratio),
            (dec!(25), Some(dec!(0.2)))
        );
    }

    #[test]
    fn a_period_without_a_baseline_has_no_ratio() {
        let added = change(dec!(0), dec!(400000), false);
        assert_eq!((added.ratio, added.is_new), (None, true));
        // Rounding residue is no baseline, and residue at the end is not new.
        assert_eq!(change(dec!(0.00000002), dec!(25000), false).ratio, None);
        assert!(!change(dec!(0), dec!(0.00000002), false).is_new);
        assert_eq!(change(dec!(1), dec!(3), false).ratio, Some(dec!(2)));
        // A new mortgage is new although its change is negative; dust cleared
        // to zero never was a balance.
        let mortgage = change(dec!(0), dec!(400000), true);
        assert_eq!((mortgage.amount, mortgage.is_new), (dec!(-400000), true));
        let dust = change(dec!(0.5), dec!(0), true);
        assert_eq!((dust.ratio, dust.is_new), (None, false));
    }

    #[test]
    fn a_card_paid_off_and_used_again_is_not_new() {
        let mut history = vec![point("2025-06-01", 0), point("2026-06-01", 0)];
        history[1].breakdown.insert("card".into(), dec!(300));
        let is_new = |first: Option<&str>| {
            row_change(&history, "card", true, first.map(day))
                .expect("two points")
                .is_new
        };
        assert!(!is_new(Some("2024-01-10")));
        assert!(is_new(Some("2025-09-01")));
        assert!(is_new(None));
    }

    #[test]
    fn incomplete_days_are_never_bridged() {
        let mut history = vec![
            point("2024-01-01", 100),
            point("2024-01-02", 100_000),
            point("2024-01-03", 120),
        ];
        history[1].value_status = ValuationStatus::Unavailable;
        assert_eq!(net_worth_change(&history), None);
        assert_eq!(row_change(&history, "cash", false, None), None);
        assert_eq!(net_worth_pace(&history, None, day("2024-01-03")), None);
        assert_eq!(
            net_worth_momentum(&history, range("2024-01-01", "2024-01-03"), None),
            None
        );
        assert_eq!(net_worth_change(&history[..1]), None);
    }

    #[test]
    fn net_worth_has_a_ratio_only_between_positive_values() {
        let ratio = |first, last| {
            net_worth_change(&[point("2024-01-01", first), point("2024-02-01", last)])
                .expect("two points")
                .ratio
        };
        assert_eq!(ratio(100, 150), Some(dec!(0.5)));
        assert_eq!(ratio(100, 0), Some(dec!(-1)));
        assert_eq!(ratio(-100, 50), None);
        assert_eq!(ratio(100, -20), None);
        assert_eq!(ratio(0, 50), None);
    }

    #[test]
    fn pace_separates_gains_other_assets_contributions_and_debt() {
        let mut history = vec![point("2024-01-01", 900), point("2024-02-01", 1120)];
        for (point, (portfolio, other, contributed, debt)) in history
            .iter_mut()
            .zip([(700, 300, 600, 100), (820, 380, 650, 80)])
        {
            point.portfolio_value = Decimal::from(portfolio);
            point.alternative_assets_value = Decimal::from(other);
            point.net_contribution = Decimal::from(contributed);
            point.total_liabilities = Decimal::from(debt);
        }
        let pace = net_worth_pace(&history, None, day("2024-02-01")).expect("pace");
        assert_eq!(pace.change, dec!(220));
        assert_eq!(pace.per_month.round_dp(6), dec!(216.008065));
        let drivers: Vec<_> = pace
            .drivers
            .iter()
            .map(|driver| (driver.kind, driver.amount))
            .collect();
        assert_eq!(
            drivers,
            [
                (PaceDriverKind::OtherAssets, dec!(80)),
                (PaceDriverKind::Investments, dec!(70)),
                (PaceDriverKind::Contributions, dec!(50)),
                (PaceDriverKind::Debt, dec!(20)),
            ]
        );
        assert_eq!(pace.trailing_year_multiple, None);
    }

    #[test]
    fn the_trailing_year_is_compared_only_when_it_is_a_year() {
        let today = day("2026-01-01");
        let shown = [point("2025-12-01", 1100), point("2026-01-01", 1200)];
        let multiple = |points: &[NetWorthHistoryPoint]| {
            net_worth_pace(&shown, Some(points), today)
                .expect("pace")
                .trailing_year_multiple
                .map(|multiple| multiple.round_dp(2))
        };
        // 100 in 31 days against 600 in 366.
        let year = [
            point("2024-12-31", 600),
            point("2025-12-01", 1100),
            point("2026-01-01", 1200),
        ];
        assert_eq!(multiple(&year), Some(dec!(1.97)));
        assert_eq!(multiple(&year[1..]), None);
        // Opposite directions have no multiple.
        let falling = [point("2024-12-31", 9000), point("2026-01-01", 1200)];
        assert_eq!(multiple(&falling), None);
        // A period that is nearly the whole year always compares at about 1×.
        let pace = net_worth_pace(&year, Some(&year), today).expect("pace");
        assert_eq!(pace.trailing_year_multiple, None);
    }

    #[test]
    fn momentum_compares_with_an_equal_window_before() {
        let history = [
            point("2024-01-01", 100),
            point("2024-02-01", 130),
            point("2024-03-01", 150),
            point("2024-04-01", 210),
        ];
        let momentum = net_worth_momentum(&history, range("2024-03-01", "2024-04-01"), None)
            .expect("momentum");
        assert_eq!(momentum.change, dec!(60));
        assert_eq!(momentum.prior_change, Some(dec!(50)));
        assert_eq!(momentum.ahead_by, Some(dec!(10)));
        let months: Vec<_> = momentum
            .months
            .iter()
            .map(|bar| (bar.month.as_str(), bar.amount, bar.is_current))
            .collect();
        assert_eq!(
            months,
            [
                ("2024-02", dec!(0), false),
                ("2024-03", dec!(20), true),
                ("2024-04", dec!(60), true),
            ]
        );
        // Without history before the period there is nothing to compare with.
        let momentum = net_worth_momentum(&history[2..], range("2024-03-01", "2024-04-01"), None)
            .expect("momentum");
        assert_eq!((momentum.prior_change, momentum.ahead_by), (None, None));
    }

    #[test]
    fn a_calendar_year_compares_with_the_whole_year_before() {
        let history = [
            point("2024-01-01", 100),
            point("2024-01-02", 225),
            point("2024-12-31", 300),
            point("2025-01-01", 400),
            point("2025-12-31", 700),
        ];
        let shown = range("2025-01-01", "2025-12-31");
        let momentum = net_worth_momentum(&history, shown, Some(2025)).expect("momentum");
        assert_eq!(momentum.change, dec!(300));
        assert_eq!(momentum.prior_change, Some(dec!(200)));
        assert_eq!(momentum.ahead_by, Some(dec!(100)));
        assert_eq!(history_start(shown, Some(2025)), day("2024-01-01"));
        assert_eq!(
            history_start(range("2026-03-01", "2026-03-31"), None),
            day("2025-03-30")
        );
        assert_eq!(
            history_start(range("2021-03-31", "2026-03-31"), None),
            day("2016-03-31")
        );
    }

    fn item(category: &str, name: &str, value: Decimal) -> BreakdownItem {
        BreakdownItem {
            category: category.into(),
            name: name.into(),
            value,
            asset_id: None,
            first_value_date: None,
            children: Vec::new(),
        }
    }

    fn sheet(net_worth: Decimal, debts: Decimal, assets: Vec<BreakdownItem>) -> NetWorthResponse {
        let mut sheet = NetWorthResponse::empty(day("2026-01-01"), "USD".into());
        sheet.net_worth = net_worth;
        sheet.assets = AssetsSection {
            total: assets.iter().map(|item| item.value).sum(),
            breakdown: assets,
        };
        sheet.liabilities = LiabilitiesSection {
            total: debts,
            breakdown: Vec::new(),
        };
        sheet
    }

    fn with_children(mut parent: BreakdownItem, children: &[(&str, Decimal)]) -> BreakdownItem {
        parent.children = children
            .iter()
            .map(|(name, value)| item(&parent.category, name, *value))
            .collect();
        parent
    }

    fn describe(flow: &NetWorthFlow) -> Vec<(FlowNodeKind, &str, Decimal)> {
        flow.nodes
            .iter()
            .map(|node| (node.kind.clone(), node.name.as_str(), node.amount))
            .collect()
    }

    #[test]
    fn items_flow_through_their_category_into_the_totals() {
        let houses = with_children(
            item("properties", "Real Estate", dec!(900)),
            &[("House A", dec!(500)), ("House B", dec!(400))],
        );
        let flow = net_worth_flow(&sheet(dec!(700), dec!(200), vec![houses]), &[]).expect("flow");
        assert_eq!(
            describe(&flow),
            [
                (FlowNodeKind::Item, "House A", dec!(500)),
                (FlowNodeKind::Item, "House B", dec!(400)),
                (FlowNodeKind::Category, "Real Estate", dec!(900)),
                (FlowNodeKind::Assets, "", dec!(900)),
                (FlowNodeKind::NetWorth, "", dec!(700)),
                (FlowNodeKind::Debts, "", dec!(200)),
            ]
        );
        let links: Vec<_> = flow
            .links
            .iter()
            .map(|link| (link.source, link.target, link.amount))
            .collect();
        assert_eq!(
            links,
            [
                (0, 2, dec!(500)),
                (1, 2, dec!(400)),
                (2, 3, dec!(900)),
                (3, 4, dec!(700)),
                (3, 5, dec!(200)),
            ]
        );
        assert_eq!(net_worth_flow(&sheet(dec!(0), dec!(0), vec![]), &[]), None);
    }

    #[test]
    fn small_items_fold_together_and_nothing_is_dropped() {
        let names: Vec<String> = (0..8).map(|index| format!("Account {index}")).collect();
        let children: Vec<(&str, Decimal)> = names
            .iter()
            .enumerate()
            .map(|(index, name)| (name.as_str(), Decimal::from((index + 1) * 10)))
            .collect();
        let category = with_children(item("properties", "Real Estate", dec!(365)), &children);
        let flow = net_worth_flow(&sheet(dec!(365), dec!(0), vec![category]), &[]).expect("flow");
        assert_eq!(
            describe(&flow)[..5],
            [
                (FlowNodeKind::Item, "Account 7", dec!(80)),
                (FlowNodeKind::Item, "Account 6", dec!(70)),
                (FlowNodeKind::Item, "Account 5", dec!(60)),
                (FlowNodeKind::SmallerItems { count: 5 }, "", dec!(150)),
                (FlowNodeKind::Unattributed, "", dec!(5)),
            ]
        );
    }

    #[test]
    fn a_category_stays_whole_when_its_items_exceed_it() {
        let cash = with_children(
            item("cash", "Cash", dec!(80)),
            &[("Checking", dec!(100)), ("Overdrawn", dec!(-20))],
        );
        let flow = net_worth_flow(&sheet(dec!(80), dec!(0), vec![cash]), &[]).expect("flow");
        assert_eq!(flow.nodes.len(), 3);
        assert_eq!(flow.nodes[0].kind, FlowNodeKind::Category);
    }

    #[test]
    fn a_negative_net_worth_has_no_ribbon() {
        let cash = item("cash", "Cash", dec!(100));
        let empty = item("vehicles", "Cars", dec!(0));
        let flow =
            net_worth_flow(&sheet(dec!(-200), dec!(300), vec![cash, empty]), &[]).expect("flow");
        let kinds: Vec<_> = flow.nodes.iter().map(|node| node.kind.clone()).collect();
        assert_eq!(
            kinds,
            [
                FlowNodeKind::Category,
                FlowNodeKind::Assets,
                FlowNodeKind::Debts
            ]
        );
    }

    #[test]
    fn investments_fan_in_by_account_unless_the_accounts_exceed_them() {
        let investments = || vec![item("investments", "Investments", dec!(1000))];
        let accounts = |values: &[(&str, Decimal)]| -> Vec<(String, Decimal)> {
            values
                .iter()
                .map(|(name, value)| (name.to_string(), *value))
                .collect()
        };
        let sheet = sheet(dec!(1000), dec!(0), investments());
        let flow = net_worth_flow(
            &sheet,
            &accounts(&[("Roth IRA", dec!(200)), ("Brokerage", dec!(500))]),
        )
        .expect("flow");
        assert_eq!(
            describe(&flow)[..3],
            [
                (FlowNodeKind::Item, "Brokerage", dec!(500)),
                (FlowNodeKind::Item, "Roth IRA", dec!(200)),
                (FlowNodeKind::Unattributed, "", dec!(300)),
            ]
        );
        let over = accounts(&[("Roth IRA", dec!(900)), ("Brokerage", dec!(500))]);
        let flow = net_worth_flow(&sheet, &over).expect("flow");
        assert_eq!(flow.nodes[0].kind, FlowNodeKind::Category);
    }

    #[test]
    fn drawn_names_lose_only_their_suffixes() {
        for (name, short) in [
            ("Example Fund LP ($50K Basis)", "Example Fund LP"),
            (
                "Example Fund LP ($50K Basis) - 12/31/2024",
                "Example Fund LP",
            ),
            ("401(k)", "401(k)"),
            ("Solo 401(k) (Rollover)", "Solo 401(k)"),
            ("Roth IRA", "Roth IRA"),
            ("(100%)", "(100%)"),
        ] {
            assert_eq!(short_item_name(name), short);
        }
    }
}
