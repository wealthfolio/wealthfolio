//! The dashboard: the period its pages share, its accounts and groups, saved
//! portfolios and goals.

use std::collections::{BTreeMap, HashMap};

use chrono::NaiveDate;
use rust_decimal::prelude::FromPrimitive;
use rust_decimal::Decimal;
use wealthfolio_core::accounts::{
    account_supports_portfolio_scope, Account, AccountPurpose, AccountServiceTrait,
};
use wealthfolio_core::goals::{self, GoalTimeLeft};
use wealthfolio_core::portfolio::dashboard_period::{
    self, BucketSize, CalendarMonth, DayRange, PeriodLabel, PeriodPick, PortfolioPeriod,
    PortfolioPreset, PresetPick, PresetWindow, SpendingPeriod, SpendingPreset,
};
use wealthfolio_core::portfolios::PortfolioServiceTrait;
use wealthfolio_core::utils::time_utils::{parse_user_timezone_or_default, user_today};
use wealthfolio_core::valuation::ValuationStatus;

use crate::api::{current_valuation, WealthfolioCore};
use crate::context::CoreContext;
use crate::error::BridgeResult;
use crate::types::{AccountRecord, CurrentAccountValue, CurrentValuation, PortfolioScope};

// ── The shared period ───────────────────────────────────────────────────────

// Days and months cross as `YYYY-MM-DD` and `YYYY-MM` text.
uniffi::custom_type!(NaiveDate, String, {
    remote,
    lower: |date| date.to_string(),
    try_lift: |text| Ok(text.parse()?),
});

uniffi::custom_type!(CalendarMonth, String, {
    remote,
    lower: |month| month.to_string(),
    try_lift: |text| text.parse().map_err(|error: String| uniffi::deps::anyhow::anyhow!(error)),
});

#[uniffi::remote(Enum)]
pub enum PortfolioPreset {
    OneDay,
    OneWeek,
    OneMonth,
    ThreeMonths,
    SixMonths,
    YearToDate,
    OneYear,
    FiveYears,
    All,
}

#[uniffi::remote(Enum)]
pub enum SpendingPreset {
    OneWeek,
    MonthToDate,
    LastMonth,
    ThreeMonths,
    SixMonths,
    YearToDate,
    OneYear,
}

#[uniffi::remote(Enum)]
pub enum PresetPick {
    Portfolio(PortfolioPreset),
    Spending(SpendingPreset),
}

#[uniffi::remote(Record)]
pub struct PresetWindow {
    pub preset: PresetPick,
    pub anchor: NaiveDate,
    pub offset: i32,
}

#[uniffi::remote(Enum)]
pub enum PeriodPick {
    Portfolio {
        code: PortfolioPreset,
    },
    Spending {
        code: SpendingPreset,
    },
    Month {
        month: CalendarMonth,
    },
    Year {
        year: i32,
    },
    Range {
        from: NaiveDate,
        to: NaiveDate,
        window: Option<PresetWindow>,
    },
}

#[uniffi::remote(Record)]
pub struct DayRange {
    pub from: NaiveDate,
    pub to: NaiveDate,
}

#[uniffi::remote(Enum)]
pub enum PeriodLabel {
    Portfolio(PortfolioPreset),
    Spending(SpendingPreset),
    Month(CalendarMonth),
    Year(i32),
    Range(DayRange),
}

#[uniffi::remote(Record)]
pub struct PortfolioPeriod {
    pub range: Option<DayRange>,
    pub label: PeriodLabel,
    pub selected_preset: Option<PortfolioPreset>,
    pub live_preset: Option<PortfolioPreset>,
    pub is_historical: bool,
    pub earlier: Option<PeriodPick>,
    pub later: Option<PeriodPick>,
}

#[uniffi::remote(Enum)]
pub enum BucketSize {
    Day,
    Week,
    Month,
}

#[uniffi::remote(Record)]
pub struct SpendingPeriod {
    pub range: DayRange,
    pub label: PeriodLabel,
    pub selected_preset: Option<SpendingPreset>,
    pub prior: DayRange,
    pub bucket: BucketSize,
    pub budget_month: CalendarMonth,
    pub earlier: Option<PeriodPick>,
    pub later: Option<PeriodPick>,
}

/// The text a pick is saved as; the same as the web app's.
#[uniffi::export]
pub fn period_pick_to_text(pick: PeriodPick) -> String {
    serde_json::to_string(&pick).unwrap_or_default()
}

/// `None` for text no version of the app writes.
#[uniffi::export]
pub fn period_pick_from_text(text: String) -> Option<PeriodPick> {
    serde_json::from_str(&text).ok()
}

/// A base-currency amount in the currency of the account it belongs to, at the
/// rate its value was converted with. `None` without a rate.
#[uniffi::export]
pub fn base_amount_in_account_currency(
    amount: Decimal,
    value: CurrentAccountValue,
) -> Option<Decimal> {
    amount.checked_div(value.fx_rate_to_base?)
}

/// The Investments and Net Worth preset a Spending preset moves them to.
#[uniffi::export]
pub fn portfolio_preset_for_spending(preset: SpendingPreset) -> PortfolioPreset {
    dashboard_period::portfolio_preset_for(preset)
}

impl CoreContext {
    /// Today in the settings timezone.
    pub(crate) fn today(&self) -> NaiveDate {
        user_today(parse_user_timezone_or_default(&self.timezone()))
    }
}

#[uniffi::export]
impl WealthfolioCore {
    /// Today in the settings timezone; the default one once the core closed.
    pub fn today(&self) -> NaiveDate {
        self.context()
            .map(|context| context.today())
            .unwrap_or_else(|_| user_today(parse_user_timezone_or_default("")))
    }

    /// What Investments and Net Worth show for the shared pick, or for the
    /// page's own preset before any page has picked one.
    pub fn portfolio_period(
        &self,
        pick: Option<PeriodPick>,
        own_preset: PortfolioPreset,
    ) -> PortfolioPeriod {
        dashboard_period::portfolio_period(pick.as_ref(), own_preset, self.today())
    }

    /// What Spending shows for the shared pick, or for the page's own.
    pub fn spending_period(
        &self,
        pick: Option<PeriodPick>,
        own_pick: PeriodPick,
    ) -> SpendingPeriod {
        dashboard_period::spending_period(pick.as_ref(), &own_pick, self.today())
    }
}

// ── Accounts ────────────────────────────────────────────────────────────────

/// Accounts sharing a group name. Hidden members count toward the group's
/// value and performance but get no row of their own.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct AccountGroupValue {
    pub name: String,
    /// Every member, hidden ones included: the scope of its performance.
    pub account_ids: Vec<String>,
    pub total_value: Decimal,
    /// The value is a known subtotal unless this is `Complete`.
    pub value_status: ValuationStatus,
}

/// Today's value of the dashboard's scope, its accounts and their groups.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct DashboardValuation {
    pub valuation: CurrentValuation,
    /// Every account of the scope that can be in a portfolio, hidden ones too.
    pub accounts: Vec<AccountRecord>,
    /// Groups with a visible member, largest value first.
    pub groups: Vec<AccountGroupValue>,
}

/// The name the web gives to accounts without a group; they are listed alone.
const UNGROUPED: &str = "Uncategorized";

/// Sums the members of each group from values already read.
fn account_groups(accounts: &[Account], valuation: &CurrentValuation) -> Vec<AccountGroupValue> {
    let values: HashMap<_, _> = valuation
        .accounts
        .iter()
        .map(|value| (value.account_id.as_str(), value))
        .collect();
    let mut members: BTreeMap<&str, Vec<&Account>> = BTreeMap::new();
    for account in accounts {
        if let Some(group) = account.group.as_deref().filter(|name| *name != UNGROUPED) {
            members.entry(group).or_default().push(account);
        }
    }
    let mut groups: Vec<_> = members
        .into_iter()
        .filter(|(_, accounts)| accounts.iter().any(|account| account.is_active))
        .map(|(name, accounts)| {
            let mut group = AccountGroupValue {
                name: name.to_string(),
                account_ids: accounts.iter().map(|account| account.id.clone()).collect(),
                total_value: Decimal::ZERO,
                value_status: ValuationStatus::Complete,
            };
            for value in accounts.iter().filter_map(|a| values.get(a.id.as_str())) {
                group.total_value += value.total_value_base;
                group.value_status = group.value_status.combine(value.value_status);
            }
            group
        })
        .collect();
    groups.sort_by_key(|group| std::cmp::Reverse(group.total_value));
    groups
}

#[uniffi::export(async_runtime = "tokio")]
impl WealthfolioCore {
    /// `get_current_valuation` of all accounts or of a saved portfolio, with
    /// the dashboard's account rows. Groups are added up from the same
    /// valuation, so nothing is valued twice.
    pub async fn get_dashboard_valuation(
        &self,
        portfolio_id: Option<String>,
    ) -> BridgeResult<DashboardValuation> {
        self.run(move |context| async move {
            let scope = match portfolio_id {
                Some(portfolio_id) => PortfolioScope::Portfolio { portfolio_id },
                None => PortfolioScope::All,
            };
            let valuation = current_valuation(&context, scope).await?;
            let members: Vec<_> = valuation
                .accounts
                .iter()
                .map(|v| v.account_id.clone())
                .collect();
            let accounts: Vec<Account> = context
                .account_service
                .get_accounts_by_ids(&members)?
                .into_iter()
                .filter(|account| {
                    !account.is_archived
                        && account_supports_portfolio_scope(account, AccountPurpose::Performance)
                })
                .collect();
            Ok(DashboardValuation {
                groups: account_groups(&accounts, &valuation),
                accounts: accounts.into_iter().map(AccountRecord::from).collect(),
                valuation,
            })
        })
        .await
    }

    /// `get_portfolios`: the saved portfolios a dashboard can be limited to.
    pub async fn list_saved_portfolios(&self) -> BridgeResult<Vec<SavedPortfolio>> {
        self.run(|context| async move {
            Ok(context
                .portfolio_service
                .list_portfolios()?
                .into_iter()
                .map(|portfolio| SavedPortfolio {
                    id: portfolio.id,
                    name: portfolio.name,
                    account_ids: portfolio.account_ids,
                })
                .collect())
        })
        .await
    }

    /// `get_goals`, as the dashboard lists them.
    pub async fn get_dashboard_goals(&self) -> BridgeResult<DashboardGoals> {
        self.run(|context| async move {
            let goals = goals::dashboard_goals(context.goal_service.get_goals()?, context.today());
            let base_currency = context.base_currency();
            Ok(DashboardGoals {
                hidden_count: u32::try_from(goals.hidden_count).unwrap_or(u32::MAX),
                goals: goals
                    .shown
                    .into_iter()
                    .map(|(goal, time_left)| DashboardGoal {
                        id: goal.id,
                        title: goal.title,
                        health: goal.status_health,
                        current_value: goal.summary_current_value.map(amount),
                        target: goal
                            .summary_target_amount
                            .or(goal.target_amount)
                            .filter(|target| *target > 0.0)
                            .map(amount),
                        progress: goal
                            .summary_current_value
                            .is_some()
                            .then(|| goal.summary_progress.unwrap_or_default().clamp(0.0, 1.0)),
                        is_reached: goal.summary_current_value.is_some()
                            && goal.summary_progress.unwrap_or_default() >= 1.0,
                        currency: base_currency.clone(),
                        time_left,
                    })
                    .collect(),
            })
        })
        .await
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SavedPortfolio {
    pub id: String,
    pub name: String,
    pub account_ids: Vec<String>,
}

// ── Goals ───────────────────────────────────────────────────────────────────

#[uniffi::remote(Enum)]
pub enum GoalTimeLeft {
    NoDeadline,
    Due,
    Left { years: u32, months: u32 },
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct DashboardGoal {
    pub id: String,
    pub title: String,
    /// "on_track", "at_risk", "off_track" or "not_applicable".
    pub health: String,
    /// `None` until the goal's summary is worked out.
    pub current_value: Option<Decimal>,
    pub target: Option<Decimal>,
    /// From 0 to 1; `None` without a current value.
    pub progress: Option<f64>,
    pub is_reached: bool,
    pub currency: String,
    pub time_left: GoalTimeLeft,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct DashboardGoals {
    pub goals: Vec<DashboardGoal>,
    /// Active goals beyond those listed.
    pub hidden_count: u32,
}

/// Services that work in `f64` cross the bridge as decimals too, so Swift
/// formats every amount the same way.
pub(crate) fn amount(value: f64) -> Decimal {
    Decimal::from_f64(value).unwrap_or_default()
}
