//! Contract tests for the dashboard pages: each bridge call over a real
//! database. The rules behind the figures are tested in their own crates.

use chrono::{Days, NaiveDate};
use rust_decimal::Decimal;
use wealthfolio_core::assets::{
    AlternativeAssetServiceTrait, AssetKind, CreateAlternativeAssetRequest,
};
use wealthfolio_core::goals::{GoalTimeLeft, NewGoal};
use wealthfolio_core::portfolio::dashboard_period::{
    DayRange, PeriodLabel, PeriodPick, PortfolioPreset, SpendingPreset,
};
use wealthfolio_core::portfolios::{NewPortfolio, PortfolioServiceTrait};
use wealthfolio_core::valuation::ValuationStatus;
use wealthfolio_spending::settings::SpendingSettingsUpdate;

use crate::contract_tests::Fixture;
use crate::net_worth::*;
use crate::types::*;

fn d(value: i64) -> Decimal {
    Decimal::from(value)
}

fn days_ago(fixture: &Fixture, days: u64) -> NaiveDate {
    fixture
        .core
        .today()
        .checked_sub_days(Days::new(days))
        .expect("a past day")
}

/// Two accounts in one group and one alone, each with a deposit 40 days ago.
fn funded() -> (Fixture, Vec<String>) {
    let fixture = Fixture::new();
    fixture.set_up_usd();
    let start = days_ago(&fixture, 40).to_string();
    let ids: Vec<String> = [("Brokerage", 1000), ("Retirement", 3000), ("Savings", 500)]
        .into_iter()
        .map(|(name, amount)| {
            let account = fixture.account(name);
            fixture.deposit(&account.id, &start, amount);
            account.id
        })
        .collect();
    let mut alone = fixture
        .block_on(fixture.core.list_accounts(false))
        .expect("accounts")
        .into_iter()
        .find(|account| account.id == ids[2])
        .expect("savings");
    alone.group = None;
    fixture
        .block_on(fixture.core.update_account(
            alone.id.clone(),
            AccountInput {
                name: alone.name,
                account_type: alone.account_type,
                group: None,
                currency: alone.currency,
                is_default: alone.is_default,
                is_active: true,
                is_archived: false,
                tracking_mode: alone.tracking_mode,
                account_number: None,
            },
        ))
        .expect("group removed");
    fixture.refresh();
    (fixture, ids)
}

fn add_asset(fixture: &Fixture, kind: AssetKind, name: &str, value: i64, sub_type: &str) -> String {
    let context = fixture.core.context().expect("core is open");
    fixture
        .block_on(context.alternative_asset_service.create_alternative_asset(
            CreateAlternativeAssetRequest {
                kind,
                name: name.into(),
                currency: "USD".into(),
                current_value: d(value),
                value_date: days_ago(fixture, 20),
                purchase_price: None,
                purchase_date: None,
                metadata: Some(serde_json::json!({ "sub_type": sub_type })),
                linked_asset_id: None,
                loan: None,
            },
        ))
        .expect("asset created")
        .asset_id
}

#[test]
fn a_pick_survives_being_saved_and_read_back() {
    let fixture = Fixture::new();
    fixture.set_up_usd();
    let pick = PeriodPick::Year { year: 2025 };
    let text = crate::period_pick_to_text(pick);
    assert_eq!(crate::period_pick_from_text(text), Some(pick));
    assert_eq!(crate::period_pick_from_text("not a pick".into()), None);

    let own = fixture
        .core
        .portfolio_period(None, PortfolioPreset::ThreeMonths);
    assert_eq!(own.selected_preset, Some(PortfolioPreset::ThreeMonths));
    let year = fixture
        .core
        .portfolio_period(Some(pick), PortfolioPreset::ThreeMonths);
    assert_eq!(year.label, PeriodLabel::Year(2025));
    assert!(year.is_historical);
    let spending = fixture.core.spending_period(
        Some(pick),
        PeriodPick::Spending {
            code: SpendingPreset::MonthToDate,
        },
    );
    assert_eq!(spending.range.from.to_string(), "2025-01-01");
}

#[test]
fn a_base_gain_reads_in_the_accounts_own_currency() {
    let mut value = CurrentAccountValue {
        account_id: "euro".into(),
        account_currency: "EUR".into(),
        total_value: d(1000),
        total_value_base: d(1250),
        investment_market_value_base: d(1250),
        fx_rate_to_base: Some(Decimal::new(125, 2)),
        value_status: ValuationStatus::Complete,
        account_value_status: ValuationStatus::Complete,
    };
    let own =
        |value: &CurrentAccountValue| crate::base_amount_in_account_currency(d(50), value.clone());
    assert_eq!(own(&value), Some(d(40)));
    value.fx_rate_to_base = Some(Decimal::ZERO);
    assert_eq!(own(&value), None);
    value.fx_rate_to_base = None;
    assert_eq!(own(&value), None);
}

#[test]
fn groups_add_up_the_accounts_of_the_same_valuation() {
    let (fixture, ids) = funded();
    let all = fixture
        .block_on(fixture.core.get_dashboard_valuation(None))
        .expect("valuation");
    assert_eq!(all.valuation.total_value, d(4500));
    assert_eq!(all.valuation.value_status, ValuationStatus::Complete);
    assert_eq!(all.accounts.len(), 3);
    assert_eq!(all.groups.len(), 1);
    assert_eq!(all.groups[0].name, "Investments");
    assert_eq!(all.groups[0].total_value, d(4000));
    let mut members = all.groups[0].account_ids.clone();
    members.sort();
    let mut expected = ids[..2].to_vec();
    expected.sort();
    assert_eq!(members, expected);

    // The same total the web reads one request at a time.
    let group = fixture
        .block_on(
            fixture
                .core
                .get_current_valuation(PortfolioScope::Accounts {
                    account_ids: ids[..2].to_vec(),
                }),
        )
        .expect("group valuation");
    assert_eq!(group.total_value, all.groups[0].total_value);
}

#[test]
fn a_saved_portfolio_limits_the_dashboard_to_its_accounts() {
    let (fixture, ids) = funded();
    let context = fixture.core.context().expect("core is open");
    let saved = fixture
        .block_on(context.portfolio_service.create_portfolio(NewPortfolio {
            name: "Long term".into(),
            description: None,
            sort_order: 0,
            account_ids: ids[1..].to_vec(),
        }))
        .expect("portfolio saved");
    let listed = fixture
        .block_on(fixture.core.list_saved_portfolios())
        .expect("portfolios");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].name, "Long term");

    let limited = fixture
        .block_on(fixture.core.get_dashboard_valuation(Some(saved.id.clone())))
        .expect("valuation");
    assert_eq!(limited.valuation.total_value, d(3500));
    assert_eq!(limited.accounts.len(), 2);
    assert_eq!(limited.groups[0].total_value, d(3000));

    let missing = fixture.block_on(
        fixture
            .core
            .get_dashboard_valuation(Some("no such portfolio".into())),
    );
    assert!(missing.is_err());
}

#[test]
fn goals_list_the_active_ones_with_their_time_left() {
    let fixture = Fixture::new();
    fixture.set_up_usd();
    let context = fixture.core.context().expect("core is open");
    fixture
        .block_on(context.goal_service.create_goal(NewGoal {
            title: "House".into(),
            target_amount: Some(50_000.0),
            ..new_goal()
        }))
        .expect("goal created");
    let goals = fixture
        .block_on(fixture.core.get_dashboard_goals())
        .expect("goals");
    assert_eq!(goals.hidden_count, 0);
    assert_eq!(goals.goals.len(), 1);
    assert_eq!(goals.goals[0].title, "House");
    assert_eq!(goals.goals[0].target, Some(d(50_000)));
    assert_eq!(goals.goals[0].time_left, GoalTimeLeft::NoDeadline);
    assert_eq!(goals.goals[0].currency, "USD");
}

fn new_goal() -> NewGoal {
    NewGoal {
        id: None,
        goal_type: "custom_save_up".into(),
        title: String::new(),
        description: None,
        target_amount: None,
        status_lifecycle: None,
        status_health: None,
        priority: None,
        cover_image_key: None,
        currency: None,
        start_date: None,
        target_date: None,
        created_at: None,
        updated_at: None,
    }
}

#[test]
fn net_worth_reads_the_balance_sheet_and_what_a_period_changed() {
    let (fixture, ids) = funded();
    let home = add_asset(&fixture, AssetKind::Property, "Home", 10_000, "residence");
    let mortgage = add_asset(
        &fixture,
        AssetKind::Liability,
        "Mortgage",
        4_000,
        "mortgage",
    );
    fixture.refresh();

    let sheet = fixture
        .block_on(fixture.core.get_net_worth())
        .expect("net worth");
    assert_eq!(sheet.net_worth, d(10_500));
    assert_eq!(sheet.total_assets, d(14_500));
    assert_eq!(sheet.total_liabilities, d(4_000));
    assert_eq!(sheet.value_status, ValuationStatus::Complete);
    assert_eq!(sheet.liabilities[0].key.as_deref(), Some(mortgage.as_str()));
    assert_eq!(sheet.liabilities[0].share, Decimal::ONE);
    let cash = sheet
        .assets
        .iter()
        .find(|row| row.category == "cash")
        .expect("cash row");
    assert!(cash.items.iter().any(|item| item.target
        == Some(NetWorthItemTarget::Account {
            account_id: ids[0].clone()
        })));
    let property = sheet
        .assets
        .iter()
        .find(|row| row.category == "properties")
        .expect("property row");
    assert_eq!(
        property.items[0].target,
        Some(NetWorthItemTarget::Asset {
            asset_id: home.clone()
        })
    );

    let period = fixture
        .core
        .portfolio_period(None, PortfolioPreset::OneMonth);
    let history = fixture
        .block_on(fixture.core.get_net_worth_history(period.clone()))
        .expect("history");
    assert!(history.is_complete);
    let range = period.range.expect("a month has dates");
    assert!(history
        .points
        .iter()
        .all(|point| point.date >= range.from && point.date <= range.to));
    // The home and its mortgage arrived within the month.
    assert_eq!(history.change.expect("change").amount, d(6_000));
    let row = |key: &str| {
        history
            .rows
            .iter()
            .find(|row| row.key == key)
            .map(|row| row.change.clone())
    };
    assert!(row("properties").expect("property change").is_new);
    assert_eq!(row("cash").expect("cash change").amount, d(0));
    assert!(row(&mortgage).expect("mortgage change").is_new);
    assert_eq!(history.pace.expect("pace").change, d(6_000));
    assert_eq!(history.momentum.expect("momentum").change, d(6_000));

    let trend = fixture
        .block_on(
            fixture
                .core
                .get_net_worth_trend(period, "properties".into()),
        )
        .expect("trend");
    assert_eq!(trend.len(), history.points.len());
    assert_eq!(trend.last().expect("a day").value, d(10_000));

    let all = fixture.core.portfolio_period(None, PortfolioPreset::All);
    let whole = fixture
        .block_on(fixture.core.get_net_worth_history(all))
        .expect("history");
    assert!(whole.points.len() > history.points.len());
    assert_eq!(whole.momentum, None);
}

#[test]
fn the_flow_diagram_links_every_asset_to_net_worth_and_debts() {
    let (fixture, _) = funded();
    add_asset(&fixture, AssetKind::Property, "Home", 10_000, "residence");
    add_asset(
        &fixture,
        AssetKind::Liability,
        "Mortgage",
        4_000,
        "mortgage",
    );
    fixture.refresh();
    let flow = fixture
        .block_on(fixture.core.get_net_worth_flow())
        .expect("flow")
        .expect("there are assets");
    let amount = |kind| {
        flow.nodes
            .iter()
            .find(|node| node.kind == kind)
            .map(|node| node.amount)
    };
    assert_eq!(amount(NetWorthFlowNodeKind::Assets), Some(d(14_500)));
    assert_eq!(amount(NetWorthFlowNodeKind::NetWorth), Some(d(10_500)));
    assert_eq!(amount(NetWorthFlowNodeKind::Debts), Some(d(4_000)));
    let nodes = u32::try_from(flow.nodes.len()).expect("few nodes");
    assert!(flow
        .links
        .iter()
        .all(|link| link.source < nodes && link.target < nodes));
}

#[test]
fn an_empty_portfolio_has_no_flow_and_no_classes() {
    let fixture = Fixture::new();
    fixture.set_up_usd();
    assert_eq!(
        fixture
            .block_on(fixture.core.get_net_worth_flow())
            .expect("flow"),
        None
    );
    assert!(fixture
        .block_on(fixture.core.get_investment_classes())
        .expect("classes")
        .is_empty());
    assert!(fixture
        .block_on(fixture.core.get_class_holdings("EQUITY".into()))
        .expect("holdings")
        .is_empty());
}

#[test]
fn a_mortgage_needs_attention_until_it_is_linked() {
    let (fixture, _) = funded();
    let home = add_asset(&fixture, AssetKind::Property, "Home", 10_000, "residence");
    let mortgage = add_asset(
        &fixture,
        AssetKind::Liability,
        "Mortgage",
        4_000,
        "mortgage",
    );
    let loan = add_asset(&fixture, AssetKind::Liability, "Car loan", 900, "auto_loan");
    let links = fixture
        .block_on(fixture.core.get_mortgage_links())
        .expect("links");
    assert_eq!(links.unlinked.len(), 1);
    assert_eq!(links.unlinked[0].id, mortgage);
    assert_eq!(links.properties[0].id, home);
    assert!(links.liability_ids.contains(&loan));

    fixture
        .block_on(fixture.core.link_mortgage(mortgage, home))
        .expect("linked");
    let links = fixture
        .block_on(fixture.core.get_mortgage_links())
        .expect("links");
    assert!(links.unlinked.is_empty());
}

#[test]
fn spending_shows_only_when_turned_on_and_adds_up_the_period() {
    let (fixture, ids) = funded();
    let context = fixture.core.context().expect("core is open");
    let turn = |enabled, account_ids| {
        fixture
            .block_on(
                context
                    .spending_dashboard
                    .settings
                    .update(SpendingSettingsUpdate {
                        enabled: Some(enabled),
                        account_ids,
                        excluded_category_ids: None,
                    }),
            )
            .expect("setting saved")
    };
    turn(false, None);
    assert!(!fixture
        .block_on(fixture.core.is_spending_enabled())
        .expect("setting"));
    let cash = fixture
        .block_on(fixture.core.create_account(AccountInput {
            name: "Checking".into(),
            account_type: "CASH".into(),
            group: None,
            currency: "USD".into(),
            is_default: false,
            is_active: true,
            is_archived: false,
            tracking_mode: wealthfolio_core::accounts::TrackingMode::Transactions,
            account_number: None,
        }))
        .expect("account created");
    fixture.deposit(&cash.id, &days_ago(&fixture, 3).to_string(), 900);
    let today = fixture.core.today();
    fixture
        .block_on(fixture.core.create_activity(ActivityInput {
            account_id: cash.id.clone(),
            activity_type: "WITHDRAWAL".into(),
            subtype: None,
            activity_date: days_ago(&fixture, 2).to_string(),
            asset: None,
            quantity: None,
            unit_price: None,
            amount: Some(d(120)),
            fee: None,
            tax: None,
            currency: "USD".into(),
            fx_rate: None,
            notes: Some("Groceries".into()),
        }))
        .expect("withdrawal created");
    turn(true, Some(vec![cash.id.clone()]));
    assert!(fixture
        .block_on(fixture.core.is_spending_enabled())
        .expect("setting"));

    let period = fixture.core.spending_period(
        None,
        PeriodPick::Spending {
            code: SpendingPreset::OneWeek,
        },
    );
    let overview = fixture
        .block_on(fixture.core.get_spending_overview(period.clone()))
        .expect("overview");
    assert_eq!(overview.account_count, 1);
    assert_eq!(overview.total, d(120));
    assert_eq!(overview.cash_flow.income, d(900));
    assert_eq!(overview.cash_flow.net, d(780));
    assert_eq!(overview.uncategorized_count, 1);
    assert_eq!(
        overview.bars.iter().map(|bar| bar.amount).sum::<Decimal>(),
        d(120)
    );

    let recent = fixture
        .block_on(fixture.core.get_recent_spending(period.range))
        .expect("recent");
    assert!(recent
        .activities
        .iter()
        .any(|row| row.amount == d(120) && row.is_outflow));
    // Accounts left out of Spending stay out of it.
    assert!(!ids.contains(&cash.id));

    let card = fixture
        .block_on(fixture.core.get_budget_card(period.budget_month))
        .expect("budget");
    assert!(card.is_current_month);
    assert_eq!(card.target, d(0));
    assert_eq!(card.next_month, None);
    assert_eq!(card.month.to_string(), today.format("%Y-%m").to_string());

    let event = fixture
        .block_on(fixture.core.get_spending_event(DayRange {
            from: days_ago(&fixture, 7),
            to: today,
        }))
        .expect("event");
    assert_eq!(event, None);
}

#[test]
fn a_holding_names_its_option_contract() {
    let (fixture, ids) = funded();
    fixture
        .block_on(fixture.core.create_activity(ActivityInput {
            account_id: ids[0].clone(),
            activity_type: "BUY".into(),
            subtype: None,
            activity_date: days_ago(&fixture, 10).to_string(),
            asset: Some(AssetSelection {
                symbol: Some("AAPL270115C00150000".into()),
                instrument_type: Some("OPTION".into()),
                quote_currency: Some("USD".into()),
                quote_mode: Some("MANUAL".into()),
                ..AssetSelection::default()
            }),
            quantity: Some(d(1)),
            unit_price: Some(d(2)),
            amount: None,
            fee: None,
            tax: None,
            currency: "USD".into(),
            fx_rate: None,
            notes: None,
        }))
        .expect("option bought");
    fixture.refresh();
    let holdings = fixture
        .block_on(fixture.core.get_holdings(PortfolioScope::All, false))
        .expect("holdings")
        .holdings;
    let contract = holdings
        .iter()
        .find_map(|holding| holding.option.clone())
        .expect("an option");
    assert_eq!(contract.underlying, "AAPL");
    assert_eq!(contract.strike, d(150));
    assert!(contract.is_call);
    assert!(holdings
        .iter()
        .filter(|holding| holding.option.is_none())
        .all(|holding| !holding.is_alternative));
}
