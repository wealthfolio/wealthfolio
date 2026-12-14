//! The period the dashboard's Investments, Net Worth and Spending pages share.
//!
//! The last pick made on any page is stored once, in the vocabulary of the page
//! it was made on, and each page maps it to the nearest period it can show.
//! These are the web dashboard's rules (`features/spending/lib/
//! dashboard-period-sync.ts` and `pages/dashboard/use-dashboard-period.ts`);
//! the serialized form of a pick is the one the web app stores.

use std::fmt;
use std::str::FromStr;

use chrono::{Datelike, Days, Months, NaiveDate};
use serde::{Deserialize, Serialize};

/// Explicit years and stepped windows stop here.
pub const MIN_CALENDAR_YEAR: i32 = 1970;

/// Presets of the Investments and Net Worth pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PortfolioPreset {
    #[serde(rename = "1D")]
    OneDay,
    #[serde(rename = "1W")]
    OneWeek,
    #[serde(rename = "1M")]
    OneMonth,
    #[serde(rename = "3M")]
    ThreeMonths,
    #[serde(rename = "6M")]
    SixMonths,
    #[serde(rename = "YTD")]
    YearToDate,
    #[serde(rename = "1Y")]
    OneYear,
    #[serde(rename = "5Y")]
    FiveYears,
    #[serde(rename = "ALL")]
    All,
}

/// Presets of the Spending page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SpendingPreset {
    #[serde(rename = "1W")]
    OneWeek,
    #[serde(rename = "MTD")]
    MonthToDate,
    #[serde(rename = "LAST_MONTH")]
    LastMonth,
    #[serde(rename = "3M")]
    ThreeMonths,
    #[serde(rename = "6M")]
    SixMonths,
    #[serde(rename = "YTD")]
    YearToDate,
    #[serde(rename = "1Y")]
    OneYear,
}

/// Presets a picked range can match; `All` has no fixed start to pick.
const RANGE_PRESETS: [PortfolioPreset; 8] = [
    PortfolioPreset::OneDay,
    PortfolioPreset::OneWeek,
    PortfolioPreset::OneMonth,
    PortfolioPreset::ThreeMonths,
    PortfolioPreset::SixMonths,
    PortfolioPreset::YearToDate,
    PortfolioPreset::OneYear,
    PortfolioPreset::FiveYears,
];

/// A calendar month, written `YYYY-MM`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct CalendarMonth {
    first_day: NaiveDate,
}

impl CalendarMonth {
    pub fn of(date: NaiveDate) -> Self {
        Self {
            first_day: date.with_day(1).unwrap_or(date),
        }
    }

    pub fn first_day(self) -> NaiveDate {
        self.first_day
    }

    pub fn last_day(self) -> NaiveDate {
        self.first_day
            .checked_add_months(Months::new(1))
            .and_then(|next| next.pred_opt())
            .unwrap_or(self.first_day)
    }

    pub fn range(self) -> DayRange {
        DayRange {
            from: self.first_day,
            to: self.last_day(),
        }
    }

    /// The month `months` later (earlier when negative).
    pub fn plus(self, months: i32) -> Option<Self> {
        add_months(self.first_day, months).map(Self::of)
    }
}

impl fmt::Display for CalendarMonth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.first_day.format("%Y-%m"))
    }
}

impl FromStr for CalendarMonth {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if text.len() != 7 {
            return Err(format!("Not a calendar month: {text}"));
        }
        NaiveDate::parse_from_str(&format!("{text}-01"), "%Y-%m-%d")
            .map(Self::of)
            .map_err(|_| format!("Not a calendar month: {text}"))
    }
}

impl TryFrom<String> for CalendarMonth {
    type Error = String;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl From<CalendarMonth> for String {
    fn from(month: CalendarMonth) -> Self {
        month.to_string()
    }
}

/// Inclusive calendar days.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DayRange {
    pub from: NaiveDate,
    pub to: NaiveDate,
}

impl DayRange {
    pub fn days(self) -> i64 {
        (self.to - self.from).num_days() + 1
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "code", rename_all = "lowercase")]
pub enum PresetPick {
    Portfolio(PortfolioPreset),
    Spending(SpendingPreset),
}

/// The preset and original as-of date of a window that was stepped into the
/// past, so stepping forward returns to exactly that preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PresetWindow {
    pub preset: PresetPick,
    pub anchor: NaiveDate,
    /// Windows back from the preset; always negative.
    pub offset: i32,
}

/// A period picked on any dashboard page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum PeriodPick {
    Portfolio {
        code: PortfolioPreset,
    },
    Spending {
        code: SpendingPreset,
    },
    Month {
        #[serde(rename = "monthKey")]
        month: CalendarMonth,
    },
    Year {
        year: i32,
    },
    Range {
        from: NaiveDate,
        to: NaiveDate,
        #[serde(
            rename = "presetWindow",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        window: Option<PresetWindow>,
    },
}

impl From<PresetPick> for PeriodPick {
    fn from(preset: PresetPick) -> Self {
        match preset {
            PresetPick::Portfolio(code) => Self::Portfolio { code },
            PresetPick::Spending(code) => Self::Spending { code },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepDirection {
    Earlier,
    Later,
}

impl StepDirection {
    fn sign(self) -> i32 {
        match self {
            Self::Earlier => -1,
            Self::Later => 1,
        }
    }
}

/// How a page names the period it shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeriodLabel {
    Portfolio(PortfolioPreset),
    Spending(SpendingPreset),
    Month(CalendarMonth),
    Year(i32),
    Range(DayRange),
}

/// What Investments and Net Worth show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortfolioPeriod {
    /// `None` covers the whole history.
    pub range: Option<DayRange>,
    pub label: PeriodLabel,
    /// The preset highlighted in the selector.
    pub selected_preset: Option<PortfolioPreset>,
    /// The preset whose live window is shown; `None` for months, years, custom
    /// ranges and stepped windows.
    pub live_preset: Option<PortfolioPreset>,
    /// The period ended before today, so the value shown above the chart is
    /// captioned as the current one.
    pub is_historical: bool,
    pub earlier: Option<PeriodPick>,
    pub later: Option<PeriodPick>,
}

/// Width of the bars in the Spending page's chart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BucketSize {
    Day,
    Week,
    Month,
}

/// What Spending shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpendingPeriod {
    pub range: DayRange,
    pub label: PeriodLabel,
    pub selected_preset: Option<SpendingPreset>,
    /// The window the period is compared with.
    pub prior: DayRange,
    pub bucket: BucketSize,
    /// The month the budget card opens on.
    pub budget_month: CalendarMonth,
    pub earlier: Option<PeriodPick>,
    pub later: Option<PeriodPick>,
}

/// Month arithmetic that clamps to the last day, as the web's does.
fn add_months(date: NaiveDate, months: i32) -> Option<NaiveDate> {
    let count = Months::new(months.unsigned_abs());
    if months < 0 {
        date.checked_sub_months(count)
    } else {
        date.checked_add_months(count)
    }
}

fn add_days(date: NaiveDate, days: i64) -> Option<NaiveDate> {
    let count = Days::new(days.unsigned_abs());
    if days < 0 {
        date.checked_sub_days(count)
    } else {
        date.checked_add_days(count)
    }
}

/// The dates of an Investments or Net Worth preset; `None` for `All`.
pub fn portfolio_preset_range(preset: PortfolioPreset, today: NaiveDate) -> Option<DayRange> {
    let from = match preset {
        PortfolioPreset::OneDay => add_days(today, -1),
        PortfolioPreset::OneWeek => add_days(today, -7),
        PortfolioPreset::OneMonth => add_months(today, -1),
        PortfolioPreset::ThreeMonths => add_months(today, -3),
        PortfolioPreset::SixMonths => add_months(today, -6),
        PortfolioPreset::YearToDate => NaiveDate::from_ymd_opt(today.year(), 1, 1),
        PortfolioPreset::OneYear => add_months(today, -12),
        PortfolioPreset::FiveYears => add_months(today, -60),
        PortfolioPreset::All => None,
    }?;
    Some(DayRange { from, to: today })
}

/// The dates of a Spending preset. A week holds seven days, not eight: spending
/// sums its days, where a portfolio period compares its two ends.
pub fn spending_preset_range(preset: SpendingPreset, today: NaiveDate) -> DayRange {
    let month = CalendarMonth::of(today);
    if preset == SpendingPreset::LastMonth {
        return month.plus(-1).unwrap_or(month).range();
    }
    let from = match preset {
        SpendingPreset::OneWeek => add_days(today, -6),
        SpendingPreset::YearToDate => NaiveDate::from_ymd_opt(today.year(), 1, 1),
        SpendingPreset::ThreeMonths => add_months(today, -3),
        SpendingPreset::SixMonths => add_months(today, -6),
        SpendingPreset::OneYear => add_months(today, -12),
        SpendingPreset::MonthToDate | SpendingPreset::LastMonth => Some(month.first_day()),
    };
    DayRange {
        from: from.unwrap_or(today),
        to: today,
    }
}

/// The Investments and Net Worth preset a Spending preset moves them to.
pub fn portfolio_preset_for(preset: SpendingPreset) -> PortfolioPreset {
    match preset {
        SpendingPreset::OneWeek => PortfolioPreset::OneWeek,
        SpendingPreset::MonthToDate | SpendingPreset::LastMonth => PortfolioPreset::OneMonth,
        SpendingPreset::ThreeMonths => PortfolioPreset::ThreeMonths,
        SpendingPreset::SixMonths => PortfolioPreset::SixMonths,
        SpendingPreset::YearToDate => PortfolioPreset::YearToDate,
        SpendingPreset::OneYear => PortfolioPreset::OneYear,
    }
}

/// The Spending preset with the same name, when there is one.
fn spending_preset_for(preset: PortfolioPreset) -> Option<SpendingPreset> {
    match preset {
        PortfolioPreset::OneWeek => Some(SpendingPreset::OneWeek),
        PortfolioPreset::ThreeMonths => Some(SpendingPreset::ThreeMonths),
        PortfolioPreset::SixMonths => Some(SpendingPreset::SixMonths),
        PortfolioPreset::YearToDate => Some(SpendingPreset::YearToDate),
        PortfolioPreset::OneYear => Some(SpendingPreset::OneYear),
        _ => None,
    }
}

/// Years before this one; the current year is the year-to-date preset.
fn is_completed_year(year: i32, today: NaiveDate) -> bool {
    (MIN_CALENDAR_YEAR..today.year()).contains(&year)
}

fn year_range(year: i32) -> Option<DayRange> {
    Some(DayRange {
        from: NaiveDate::from_ymd_opt(year, 1, 1)?,
        to: NaiveDate::from_ymd_opt(year, 12, 31)?,
    })
}

enum WindowUnit {
    Days(i64),
    Months(i32),
}

fn window_unit(preset: PresetPick) -> WindowUnit {
    use PortfolioPreset as P;
    use SpendingPreset as S;
    match preset {
        PresetPick::Portfolio(P::OneDay) => WindowUnit::Days(1),
        PresetPick::Portfolio(P::OneWeek) | PresetPick::Spending(S::OneWeek) => WindowUnit::Days(7),
        PresetPick::Portfolio(P::ThreeMonths) | PresetPick::Spending(S::ThreeMonths) => {
            WindowUnit::Months(3)
        }
        PresetPick::Portfolio(P::SixMonths) | PresetPick::Spending(S::SixMonths) => {
            WindowUnit::Months(6)
        }
        PresetPick::Portfolio(P::OneYear | P::YearToDate)
        | PresetPick::Spending(S::OneYear | S::YearToDate) => WindowUnit::Months(12),
        PresetPick::Portfolio(P::FiveYears) => WindowUnit::Months(60),
        _ => WindowUnit::Months(1),
    }
}

fn window_range(window: &PresetWindow) -> Option<DayRange> {
    if window.preset == PresetPick::Portfolio(PortfolioPreset::All) {
        return None;
    }
    let unit = window_unit(window.preset);
    let shifted = |steps: i32| match unit {
        WindowUnit::Days(days) => add_days(window.anchor, days.checked_mul(i64::from(steps))?),
        WindowUnit::Months(months) => add_months(window.anchor, months.checked_mul(steps)?),
    };
    let as_of = shifted(window.offset)?;
    let range = match window.preset {
        PresetPick::Spending(SpendingPreset::OneWeek) => DayRange {
            from: add_days(as_of, -6)?,
            to: as_of,
        },
        PresetPick::Portfolio(PortfolioPreset::YearToDate) => {
            portfolio_preset_range(PortfolioPreset::YearToDate, as_of)?
        }
        PresetPick::Spending(
            preset @ (SpendingPreset::YearToDate
            | SpendingPreset::MonthToDate
            | SpendingPreset::LastMonth),
        ) => spending_preset_range(preset, as_of),
        // Both ends come from the same anchor: a March 31 → February 28 step
        // must not move the next boundary from January 31 to January 28.
        _ => DayRange {
            from: shifted(window.offset.checked_sub(1)?)?,
            to: as_of,
        },
    };
    (range.from.year() >= MIN_CALENDAR_YEAR).then_some(range)
}

impl PeriodPick {
    /// The window of a stepped preset; `None` when its dates don't match, so it
    /// reads as an ordinary custom range.
    fn window(&self) -> Option<PresetWindow> {
        let Self::Range {
            from,
            to,
            window: Some(window),
        } = self
        else {
            return None;
        };
        (window.offset < 0
            && window_range(window)
                == Some(DayRange {
                    from: *from,
                    to: *to,
                }))
        .then_some(*window)
    }

    fn preset(&self) -> Option<PresetPick> {
        match self {
            Self::Portfolio {
                code: PortfolioPreset::All,
            } => None,
            Self::Portfolio { code } => Some(PresetPick::Portfolio(*code)),
            Self::Spending { code } => Some(PresetPick::Spending(*code)),
            _ => None,
        }
    }
}

/// Steps a month or a year; presets and custom ranges don't move.
fn step_calendar(
    pick: &PeriodPick,
    direction: StepDirection,
    today: NaiveDate,
) -> Option<PeriodPick> {
    match pick {
        PeriodPick::Year { year } if is_completed_year(*year, today) => {
            let year = year + direction.sign();
            is_completed_year(year, today).then_some(PeriodPick::Year { year })
        }
        PeriodPick::Month { month } => {
            let month = month.plus(direction.sign())?;
            (month.first_day().year() >= MIN_CALENDAR_YEAR && month < CalendarMonth::of(today))
                .then_some(PeriodPick::Month { month })
        }
        _ => None,
    }
}

/// The period before or after `pick`. Presets move to the same length of time
/// just before; months and years move by one; ranges don't move.
pub fn step_period(
    pick: &PeriodPick,
    direction: StepDirection,
    today: NaiveDate,
) -> Option<PeriodPick> {
    let this_month = CalendarMonth::of(today);
    match pick {
        PeriodPick::Spending {
            code: code @ (SpendingPreset::MonthToDate | SpendingPreset::LastMonth),
        } => {
            let month = if *code == SpendingPreset::MonthToDate {
                if direction == StepDirection::Later {
                    return None;
                }
                this_month
            } else {
                this_month.plus(-1)?
            };
            return step_period(&PeriodPick::Month { month }, direction, today);
        }
        PeriodPick::Month { month }
            if direction == StepDirection::Later && month.plus(1) == Some(this_month) =>
        {
            return Some(PeriodPick::Spending {
                code: SpendingPreset::MonthToDate,
            });
        }
        PeriodPick::Month { .. } | PeriodPick::Year { .. } => {
            return step_calendar(pick, direction, today)
        }
        _ => {}
    }
    let previous = pick.window();
    let preset = previous.map(|w| w.preset).or_else(|| pick.preset())?;
    let offset = previous.map_or(0, |w| w.offset) + direction.sign();
    if offset > 0 {
        return None;
    }
    if offset == 0 {
        return Some(preset.into());
    }
    let window = PresetWindow {
        preset,
        anchor: previous.map_or(today, |w| w.anchor),
        offset,
    };
    if window.anchor > today {
        return None;
    }
    let range = window_range(&window)?;
    (range.to <= today).then_some(PeriodPick::Range {
        from: range.from,
        to: range.to,
        window: Some(window),
    })
}

fn matching_preset(range: DayRange, today: NaiveDate) -> Option<PortfolioPreset> {
    RANGE_PRESETS
        .into_iter()
        .find(|preset| portfolio_preset_range(*preset, today) == Some(range))
}

/// The preset shown, if any, and the dates. `None` when the pick can't be read.
fn portfolio_view(
    pick: &PeriodPick,
    today: NaiveDate,
) -> Option<(Option<PortfolioPreset>, Option<DayRange>)> {
    match pick {
        PeriodPick::Portfolio { code } => Some((Some(*code), portfolio_preset_range(*code, today))),
        PeriodPick::Spending { code } => {
            let code = portfolio_preset_for(*code);
            Some((Some(code), portfolio_preset_range(code, today)))
        }
        PeriodPick::Year { year } => is_completed_year(*year, today)
            .then(|| (None, year_range(*year)))
            .filter(|(_, range)| range.is_some()),
        PeriodPick::Month { month } => {
            let range = month.range();
            Some((matching_preset(range, today), Some(range)))
        }
        PeriodPick::Range { from, to, .. } => {
            let range = DayRange {
                from: *from,
                to: *to,
            };
            (from <= to).then(|| (matching_preset(range, today), Some(range)))
        }
    }
}

/// What Investments and Net Worth show for the shared pick. Before any page has
/// picked one, each shows `own_preset`, the preset it saved itself.
pub fn portfolio_period(
    pick: Option<&PeriodPick>,
    own_preset: PortfolioPreset,
    today: NaiveDate,
) -> PortfolioPeriod {
    let read = pick.and_then(|pick| Some((*pick, portfolio_view(pick, today)?)));
    let (live_preset, range) = read.map_or_else(
        || (Some(own_preset), portfolio_preset_range(own_preset, today)),
        |(_, view)| view,
    );
    let pick = read.map(|(pick, _)| pick);
    let window = pick.and_then(|pick| pick.window());
    let calendar_pick = pick.filter(|pick| {
        live_preset.is_none() && matches!(pick, PeriodPick::Month { .. } | PeriodPick::Year { .. })
    });
    let navigation = match (calendar_pick, window, pick) {
        (Some(pick), _, _) => pick,
        (None, Some(_), Some(pick)) => pick,
        _ => PeriodPick::Portfolio {
            code: live_preset.unwrap_or(PortfolioPreset::All),
        },
    };
    let step = |direction| match navigation {
        // These pages have no "this month" to step into.
        PeriodPick::Month { .. } => step_calendar(&navigation, direction, today),
        _ => step_period(&navigation, direction, today),
    };
    let label = match (live_preset, calendar_pick, range) {
        (Some(preset), _, _) => PeriodLabel::Portfolio(preset),
        (None, Some(PeriodPick::Month { month }), _) => PeriodLabel::Month(month),
        (None, Some(PeriodPick::Year { year }), _) => PeriodLabel::Year(year),
        (None, _, Some(range)) => PeriodLabel::Range(range),
        (None, _, None) => PeriodLabel::Portfolio(PortfolioPreset::All),
    };
    PortfolioPeriod {
        range,
        label,
        selected_preset: match window.map(|w| w.preset) {
            Some(PresetPick::Portfolio(code)) => Some(code),
            Some(PresetPick::Spending(code)) => Some(portfolio_preset_for(code)),
            None => live_preset,
        },
        live_preset,
        is_historical: calendar_pick.is_some() || window.is_some(),
        earlier: step(StepDirection::Earlier),
        later: step(StepDirection::Later),
    }
}

/// What Spending shows for a pick: the pick in Spending's own terms, the dates,
/// and the preset they came from.
fn spending_view(
    pick: &PeriodPick,
    today: NaiveDate,
) -> Option<(PeriodPick, DayRange, Option<PresetPick>)> {
    let spending = |code| {
        (
            PeriodPick::Spending { code },
            spending_preset_range(code, today),
            Some(PresetPick::Spending(code)),
        )
    };
    match pick {
        PeriodPick::Spending { code } => Some(spending(*code)),
        PeriodPick::Portfolio { code } => match spending_preset_for(*code) {
            Some(code) => Some(spending(code)),
            None => portfolio_preset_range(*code, today)
                .map(|range| (*pick, range, Some(PresetPick::Portfolio(*code)))),
        },
        PeriodPick::Month { month } => Some((*pick, month.range(), None)),
        PeriodPick::Year { year } => is_completed_year(*year, today)
            .then(|| year_range(*year))
            .flatten()
            .map(|range| (*pick, range, None)),
        PeriodPick::Range { from, to, .. } => (from <= to).then(|| {
            let range = DayRange {
                from: *from,
                to: *to,
            };
            (*pick, range, pick.window().map(|w| w.preset))
        }),
    }
}

fn bucket_size(pick: &PeriodPick, range: DayRange, preset: Option<PresetPick>) -> BucketSize {
    use PortfolioPreset as P;
    use SpendingPreset as S;
    match (pick, preset) {
        (PeriodPick::Year { .. }, _) => BucketSize::Month,
        (PeriodPick::Month { .. }, _) => BucketSize::Day,
        (
            _,
            Some(
                PresetPick::Portfolio(P::ThreeMonths | P::SixMonths)
                | PresetPick::Spending(S::ThreeMonths | S::SixMonths),
            ),
        ) => BucketSize::Week,
        (
            _,
            Some(
                PresetPick::Portfolio(P::OneYear | P::FiveYears | P::YearToDate)
                | PresetPick::Spending(S::OneYear | S::YearToDate),
            ),
        ) => BucketSize::Month,
        (_, Some(_)) => BucketSize::Day,
        (_, None) => match range.days() {
            ..=45 => BucketSize::Day,
            46..=180 => BucketSize::Week,
            _ => BucketSize::Month,
        },
    }
}

/// The window just before `range`: the month before for a calendar month, the
/// year before for a year, otherwise as many days ending the day before.
fn prior_range(pick: &PeriodPick, range: DayRange) -> DayRange {
    let same_length = || {
        let to = range.from.pred_opt()?;
        Some(DayRange {
            from: add_days(to, 1 - range.days())?,
            to,
        })
    };
    match pick {
        PeriodPick::Year { year } => year_range(year - 1),
        PeriodPick::Month { .. }
        | PeriodPick::Spending {
            code: SpendingPreset::LastMonth,
        } => CalendarMonth::of(range.from).plus(-1).map(|m| m.range()),
        _ => same_length(),
    }
    .unwrap_or(range)
}

/// What Spending shows for the shared pick. `own_pick` is the page's own last
/// selection, used until a page picks a period Spending can show (it can't show
/// the whole history).
pub fn spending_period(
    pick: Option<&PeriodPick>,
    own_pick: &PeriodPick,
    today: NaiveDate,
) -> SpendingPeriod {
    let this_month = CalendarMonth::of(today);
    let (shown, range, preset) = pick
        .and_then(|pick| spending_view(pick, today))
        .or_else(|| spending_view(own_pick, today))
        .unwrap_or_else(|| {
            let code = SpendingPreset::MonthToDate;
            (
                PeriodPick::Spending { code },
                spending_preset_range(code, today),
                Some(PresetPick::Spending(code)),
            )
        });
    let budget_month = match shown {
        PeriodPick::Spending {
            code: SpendingPreset::LastMonth,
        } => this_month.plus(-1).unwrap_or(this_month),
        PeriodPick::Month { month } if month <= this_month => month,
        _ => this_month,
    };
    SpendingPeriod {
        range,
        label: match shown {
            PeriodPick::Spending { code } => PeriodLabel::Spending(code),
            PeriodPick::Month { month } => PeriodLabel::Month(month),
            PeriodPick::Year { year } => PeriodLabel::Year(year),
            _ => PeriodLabel::Range(range),
        },
        selected_preset: match preset {
            Some(PresetPick::Spending(code)) => Some(code),
            Some(PresetPick::Portfolio(code)) => spending_preset_for(code),
            None => None,
        },
        prior: prior_range(&shown, range),
        bucket: bucket_size(&shown, range, preset),
        budget_month,
        earlier: step_period(&shown, StepDirection::Earlier, today),
        later: step_period(&shown, StepDirection::Later, today),
    }
}

#[cfg(test)]
mod tests {
    //! The cases of the web's `dashboard-period-sync.test.ts`.
    use super::*;
    use PortfolioPreset as P;
    use SpendingPreset as S;

    const TODAY: &str = "2026-03-31";

    fn day(text: &str) -> NaiveDate {
        text.parse().expect("test date")
    }

    fn range(from: &str, to: &str) -> DayRange {
        DayRange {
            from: day(from),
            to: day(to),
        }
    }

    fn month(text: &str) -> PeriodPick {
        PeriodPick::Month {
            month: text.parse().expect("test month"),
        }
    }

    fn custom(from: &str, to: &str) -> PeriodPick {
        PeriodPick::Range {
            from: day(from),
            to: day(to),
            window: None,
        }
    }

    fn portfolio(code: P) -> PeriodPick {
        PeriodPick::Portfolio { code }
    }

    fn spending(code: S) -> PeriodPick {
        PeriodPick::Spending { code }
    }

    fn earlier(pick: &PeriodPick, today: &str) -> Option<PeriodPick> {
        step_period(pick, StepDirection::Earlier, day(today))
    }

    fn later(pick: &PeriodPick, today: &str) -> Option<PeriodPick> {
        step_period(pick, StepDirection::Later, day(today))
    }

    fn shown_range(pick: &PeriodPick, today: &str) -> Option<DayRange> {
        portfolio_period(Some(pick), P::ThreeMonths, day(today)).range
    }

    #[test]
    fn spending_weeks_do_not_overlap_and_return_to_the_live_preset() {
        let today = "2026-03-10";
        let original = spending(S::OneWeek);
        assert_eq!(
            spending_preset_range(S::OneWeek, day(today)),
            range("2026-03-04", "2026-03-10")
        );
        let prior = earlier(&original, today).expect("prior week");
        assert_eq!(
            shown_range(&prior, today),
            Some(range("2026-02-25", "2026-03-03"))
        );
        let older = earlier(&prior, today).expect("older week");
        assert_eq!(
            shown_range(&older, today),
            Some(range("2026-02-18", "2026-02-24"))
        );
        assert_eq!(later(&older, today), Some(prior));
        assert_eq!(later(&prior, "2026-03-11"), Some(original));
        assert_eq!(later(&original, today), None);
    }

    #[test]
    fn portfolio_presets_step_by_their_own_length() {
        for (code, from, to) in [
            (P::OneDay, "2026-03-29", "2026-03-30"),
            (P::OneWeek, "2026-03-17", "2026-03-24"),
            (P::OneMonth, "2026-01-31", "2026-02-28"),
            (P::ThreeMonths, "2025-09-30", "2025-12-31"),
            (P::SixMonths, "2025-03-31", "2025-09-30"),
            (P::YearToDate, "2025-01-01", "2025-03-31"),
            (P::OneYear, "2024-03-31", "2025-03-31"),
            (P::FiveYears, "2016-03-31", "2021-03-31"),
        ] {
            let original = portfolio(code);
            let prior = earlier(&original, TODAY).expect("prior window");
            assert_eq!(
                shown_range(&prior, TODAY),
                Some(range(from, to)),
                "{code:?}"
            );
            let older = earlier(&prior, TODAY).expect("older window");
            assert_eq!(later(&older, TODAY), Some(prior));
            assert_eq!(later(&prior, "2026-04-01"), Some(original));
            assert_eq!(later(&original, TODAY), None);
            let shown = portfolio_period(Some(&prior), P::All, day(TODAY));
            assert_eq!(shown.selected_preset, Some(code));
            assert_eq!(shown.live_preset, None);
            assert!(shown.is_historical);
        }
    }

    #[test]
    fn spending_presets_keep_their_name_when_stepped() {
        for (code, from, to) in [
            (S::ThreeMonths, "2025-09-30", "2025-12-31"),
            (S::SixMonths, "2025-03-31", "2025-09-30"),
            (S::YearToDate, "2025-01-01", "2025-03-31"),
            (S::OneYear, "2024-03-31", "2025-03-31"),
        ] {
            let prior = earlier(&spending(code), TODAY).expect("prior window");
            let shown = spending_period(Some(&prior), &spending(S::MonthToDate), day(TODAY));
            assert_eq!(shown.range, range(from, to));
            assert_eq!(shown.selected_preset, Some(code));
            assert_eq!(shown.later, Some(spending(code)));
        }
    }

    #[test]
    fn leap_day_anchors_survive_repeated_steps() {
        let today = "2024-03-31";
        let previous = earlier(&portfolio(P::OneMonth), today).expect("prior month");
        assert_eq!(
            shown_range(&previous, today),
            Some(range("2024-01-31", "2024-02-29"))
        );
        let older = earlier(&previous, today).expect("older month");
        assert_eq!(
            shown_range(&older, today),
            Some(range("2023-12-31", "2024-01-31"))
        );
        assert_eq!(later(&older, today), Some(previous));
        assert_eq!(
            spending_preset_range(S::LastMonth, day(today)),
            range("2024-02-01", "2024-02-29")
        );
    }

    #[test]
    fn this_month_steps_through_full_calendar_months() {
        let today = "2026-09-15";
        let prior = earlier(&spending(S::MonthToDate), today);
        assert_eq!(prior, Some(month("2026-08")));
        assert_eq!(
            later(&month("2026-08"), today),
            Some(spending(S::MonthToDate))
        );
        assert_eq!(
            earlier(&spending(S::LastMonth), today),
            Some(month("2026-07"))
        );
        assert_eq!(
            later(&spending(S::LastMonth), today),
            Some(spending(S::MonthToDate))
        );
        assert_eq!(later(&spending(S::MonthToDate), today), None);
        // Investments has no "this month", so the same pick can't go later.
        let shown = portfolio_period(Some(&month("2026-08")), P::ThreeMonths, day(today));
        assert_eq!(shown.later, None);
        assert_eq!(shown.earlier, Some(month("2026-07")));
    }

    #[test]
    fn whole_history_and_custom_ranges_do_not_step() {
        assert_eq!(earlier(&portfolio(P::All), TODAY), None);
        assert_eq!(earlier(&custom("2025-01-01", "2025-03-01"), TODAY), None);
        assert_eq!(earlier(&portfolio(P::FiveYears), "1975-01-01"), None);
    }

    #[test]
    fn a_window_whose_dates_do_not_match_reads_as_a_custom_range() {
        let window = |preset, anchor: &str, offset| PeriodPick::Range {
            from: day("2025-03-31"),
            to: day("2025-09-30"),
            window: Some(PresetWindow {
                preset,
                anchor: day(anchor),
                offset,
            }),
        };
        for pick in [
            window(PresetPick::Portfolio(P::All), TODAY, -1),
            window(PresetPick::Portfolio(P::SixMonths), TODAY, i32::MIN),
            window(PresetPick::Portfolio(P::SixMonths), "2020-01-01", -1),
            window(PresetPick::Portfolio(P::SixMonths), TODAY, 1),
        ] {
            assert_eq!(earlier(&pick, TODAY), None);
            assert!(shown_range(&pick, TODAY).is_some());
            assert!(!portfolio_period(Some(&pick), P::All, day(TODAY)).is_historical);
        }
    }

    #[test]
    fn a_year_reads_the_same_on_every_page() {
        let pick = PeriodPick::Year { year: 2025 };
        let shown = portfolio_period(Some(&pick), P::ThreeMonths, day(TODAY));
        assert_eq!(shown.range, Some(range("2025-01-01", "2025-12-31")));
        assert_eq!(shown.label, PeriodLabel::Year(2025));
        assert!(shown.is_historical);
        let shown = spending_period(Some(&pick), &spending(S::MonthToDate), day(TODAY));
        assert_eq!(shown.label, PeriodLabel::Year(2025));
        assert_eq!(shown.prior, range("2024-01-01", "2024-12-31"));
        assert_eq!(shown.bucket, BucketSize::Month);
        // This year isn't over: both pages keep their own period.
        let unfinished = PeriodPick::Year { year: 2026 };
        assert_eq!(
            portfolio_period(Some(&unfinished), P::ThreeMonths, day(TODAY)).live_preset,
            Some(P::ThreeMonths)
        );
    }

    #[test]
    fn calendar_picks_stop_at_the_first_year_and_before_today() {
        let year = |year| PeriodPick::Year { year };
        assert_eq!(earlier(&year(2025), TODAY), Some(year(2024)));
        assert_eq!(later(&year(2025), TODAY), None);
        assert_eq!(earlier(&year(1970), TODAY), None);
        assert_eq!(earlier(&month("2024-03"), TODAY), Some(month("2024-02")));
        assert_eq!(later(&month("2025-12"), TODAY), Some(month("2026-01")));
        assert_eq!(earlier(&month("1970-01"), TODAY), None);
    }

    #[test]
    fn spending_takes_the_dates_of_presets_it_lacks() {
        let own = spending(S::MonthToDate);
        let shown = |code| spending_period(Some(&portfolio(code)), &own, day(TODAY));
        assert_eq!(shown(P::OneDay).range, range("2026-03-30", "2026-03-31"));
        assert_eq!(shown(P::OneWeek).selected_preset, Some(S::OneWeek));
        assert_eq!(shown(P::OneMonth).range, range("2026-02-28", "2026-03-31"));
        assert_eq!(shown(P::OneMonth).bucket, BucketSize::Day);
        assert_eq!(shown(P::FiveYears).range, range("2021-03-31", "2026-03-31"));
        assert_eq!(shown(P::FiveYears).bucket, BucketSize::Month);
        assert_eq!(shown(P::OneMonth).selected_preset, None);
        // The whole history leaves Spending on its own period.
        let shown = spending_period(
            Some(&portfolio(P::All)),
            &spending(S::SixMonths),
            day(TODAY),
        );
        assert_eq!(shown.selected_preset, Some(S::SixMonths));
    }

    #[test]
    fn calendar_month_presets_move_the_other_pages_to_one_month() {
        for code in [S::MonthToDate, S::LastMonth] {
            let shown = portfolio_period(Some(&spending(code)), P::All, day(TODAY));
            assert_eq!(shown.live_preset, Some(P::OneMonth));
            assert_eq!(shown.range, Some(range("2026-02-28", "2026-03-31")));
        }
    }

    #[test]
    fn a_range_equal_to_a_preset_shows_as_that_preset() {
        let live = |from, to| {
            portfolio_period(Some(&custom(from, to)), P::ThreeMonths, day(TODAY)).live_preset
        };
        assert_eq!(live("2026-03-24", "2026-03-31"), Some(P::OneWeek));
        assert_eq!(live("2026-01-01", "2026-03-31"), Some(P::YearToDate));
        assert_eq!(live("2026-01-05", "2026-02-10"), None);
        // Backwards dates can't be read: the page keeps its own period.
        assert_eq!(live("2026-03-10", "2026-03-01"), Some(P::ThreeMonths));
    }

    #[test]
    fn spending_compares_with_the_window_just_before() {
        let own = spending(S::MonthToDate);
        let prior = |pick: PeriodPick| spending_period(Some(&pick), &own, day(TODAY)).prior;
        // As many days, ending the day before.
        assert_eq!(
            prior(spending(S::MonthToDate)),
            range("2026-01-29", "2026-02-28")
        );
        assert_eq!(
            prior(custom("2026-01-05", "2026-01-14")),
            range("2025-12-26", "2026-01-04")
        );
        // Calendar months compare with the month before, whatever its length.
        assert_eq!(
            prior(spending(S::LastMonth)),
            range("2026-01-01", "2026-01-31")
        );
        assert_eq!(prior(month("2025-12")), range("2025-11-01", "2025-11-30"));
    }

    #[test]
    fn bars_widen_with_the_length_of_a_custom_range() {
        let own = spending(S::MonthToDate);
        let bucket = |from, to| spending_period(Some(&custom(from, to)), &own, day(TODAY)).bucket;
        assert_eq!(bucket("2026-01-01", "2026-02-14"), BucketSize::Day);
        assert_eq!(bucket("2026-01-01", "2026-02-15"), BucketSize::Week);
        assert_eq!(bucket("2025-01-01", "2025-06-29"), BucketSize::Week);
        assert_eq!(bucket("2025-01-01", "2025-06-30"), BucketSize::Month);
    }

    #[test]
    fn the_budget_opens_on_the_month_shown() {
        let own = spending(S::MonthToDate);
        let opened = |pick| {
            spending_period(Some(&pick), &own, day(TODAY))
                .budget_month
                .to_string()
        };
        assert_eq!(opened(spending(S::LastMonth)), "2026-02");
        assert_eq!(opened(month("2025-11")), "2025-11");
        assert_eq!(opened(spending(S::SixMonths)), "2026-03");
    }

    #[test]
    fn picks_are_stored_in_the_web_form() {
        let stepped = earlier(&portfolio(P::SixMonths), TODAY).expect("prior window");
        for (pick, json) in [
            (
                portfolio(P::ThreeMonths),
                r#"{"kind":"portfolio","code":"3M"}"#,
            ),
            (
                spending(S::LastMonth),
                r#"{"kind":"spending","code":"LAST_MONTH"}"#,
            ),
            (month("2026-02"), r#"{"kind":"month","monthKey":"2026-02"}"#),
            (
                PeriodPick::Year { year: 2025 },
                r#"{"kind":"year","year":2025}"#,
            ),
            (
                custom("2026-01-05", "2026-02-10"),
                r#"{"kind":"range","from":"2026-01-05","to":"2026-02-10"}"#,
            ),
            (
                stepped,
                r#"{"kind":"range","from":"2025-03-31","to":"2025-09-30","presetWindow":{"preset":{"kind":"portfolio","code":"6M"},"anchor":"2026-03-31","offset":-1}}"#,
            ),
        ] {
            assert_eq!(serde_json::to_string(&pick).expect("serialize"), json);
            assert_eq!(
                serde_json::from_str::<PeriodPick>(json).expect("parse"),
                pick
            );
        }
        for unreadable in [
            r#"{"kind":"month","monthKey":"2026-13"}"#,
            r#"{"kind":"range","from":"not-a-date","to":"2026-03-01"}"#,
            r#"{"kind":"portfolio","code":"2Y"}"#,
            "null",
        ] {
            assert!(serde_json::from_str::<PeriodPick>(unreadable).is_err());
        }
    }
}
