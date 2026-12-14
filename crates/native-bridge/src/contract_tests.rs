//! Contract tests: a temp database, real migrations and services, and the
//! bridge's answers compared with what the underlying services return for the
//! same question. Market data is disabled, so nothing here touches the network.

use std::sync::{Arc, Mutex};

use rust_decimal::Decimal;
use wealthfolio_core::accounts::{AccountServiceTrait, TrackingMode};
use wealthfolio_core::activities::ActivityServiceTrait;
use wealthfolio_core::goals::{GoalFundingRuleInput, NewGoal};
use wealthfolio_core::performance::{PerformanceServiceTrait, PerformanceSummaryProfile};
use wealthfolio_core::portfolio::holdings::HoldingsServiceTrait;
use wealthfolio_core::portfolio::valuation::ValuationServiceTrait;
use wealthfolio_core::portfolios::{AccountScope, PortfolioServiceTrait};
use wealthfolio_core::settings::SettingsServiceTrait;

use crate::api::{CoreConfig, WealthfolioCore};
use crate::error::BridgeError;
use crate::events::{CoreEvent, CoreEventListener};
use crate::secrets::memory::MemorySecretStore;
use crate::types::*;

pub(crate) struct Fixture {
    pub(crate) core: Arc<WealthfolioCore>,
    _dir: tempfile::TempDir,
}

impl Fixture {
    pub(crate) fn new() -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        let core = WealthfolioCore::open_with_secret_store(
            CoreConfig {
                data_dir: dir.path().to_string_lossy().into_owned(),
                app_identifier: "com.teymz.wealthfolio.test".into(),
                profile_id: None,
                password: None,
                folder_database: false,
                market_data_enabled: false,
            },
            Arc::new(MemorySecretStore::default()),
        )
        .expect("core opens on a fresh database");
        Self { core, _dir: dir }
    }

    /// Drives a future on the core's runtime from this test thread.
    pub(crate) fn block_on<T>(&self, future: impl std::future::Future<Output = T>) -> T {
        self.core.handle.block_on(future)
    }

    pub(crate) fn set_up_usd(&self) {
        self.block_on(self.core.update_settings(SettingsPatch {
            base_currency: Some("USD".into()),
            timezone: Some("UTC".into()),
            onboarding_completed: Some(true),
            ..SettingsPatch::default()
        }))
        .expect("settings saved");
    }

    pub(crate) fn account(&self, name: &str) -> AccountRecord {
        self.block_on(self.core.create_account(AccountInput {
            name: name.into(),
            account_type: "SECURITIES".into(),
            group: Some("Investments".into()),
            currency: "USD".into(),
            is_default: false,
            is_active: true,
            is_archived: false,
            tracking_mode: TrackingMode::Transactions,
            account_number: None,
        }))
        .expect("account created")
    }

    pub(crate) fn deposit(&self, account_id: &str, date: &str, amount: i64) -> String {
        self.block_on(self.core.create_activity(ActivityInput {
            account_id: account_id.into(),
            activity_type: "DEPOSIT".into(),
            subtype: None,
            activity_date: date.into(),
            asset: None,
            quantity: None,
            unit_price: None,
            amount: Some(Decimal::from(amount)),
            fee: None,
            tax: None,
            currency: "USD".into(),
            fx_rate: None,
            notes: Some("test".into()),
        }))
        .expect("deposit created")
    }

    pub(crate) fn refresh(&self) -> PortfolioJobSummary {
        self.block_on(self.core.refresh_portfolio(false, false))
            .expect("portfolio job runs")
    }
}

fn d(value: i64) -> Decimal {
    Decimal::from(value)
}

#[test]
fn fresh_database_needs_onboarding_and_settings_round_trip() {
    let fixture = Fixture::new();
    let core = &fixture.core;
    let before = fixture.block_on(core.get_settings()).expect("settings");
    assert!(!before.onboarding_completed);

    fixture.set_up_usd();
    let after = fixture.block_on(core.get_settings()).expect("settings");
    let direct = core
        .context()
        .expect("core is open")
        .settings_service
        .get_settings()
        .expect("service");
    assert!(after.onboarding_completed);
    assert_eq!(after.base_currency, "USD");
    assert_eq!(after.base_currency, direct.base_currency);
    assert_eq!(after.timezone, direct.timezone);
    // The live values the services read were updated with the setting.
    assert_eq!(core.context().expect("core is open").base_currency(), "USD");
    assert_eq!(core.context().expect("core is open").timezone(), "UTC");
}

#[test]
fn the_formatting_region_saves_and_rejects_unsupported_regions() {
    let fixture = Fixture::new();
    let core = &fixture.core;
    assert_eq!(
        fixture
            .block_on(core.get_settings())
            .expect("settings")
            .formatting_region,
        "system"
    );

    let saved = fixture
        .block_on(core.update_settings(SettingsPatch {
            formatting_region: Some("DE".into()),
            ..Default::default()
        }))
        .expect("save");
    assert_eq!(saved.formatting_region, "DE");
    assert_eq!(
        fixture
            .block_on(core.get_settings())
            .expect("settings")
            .formatting_region,
        "DE"
    );

    let rejected = fixture.block_on(core.update_settings(SettingsPatch {
        formatting_region: Some("ZZ".into()),
        ..Default::default()
    }));
    assert!(rejected.is_err());
    assert_eq!(
        fixture
            .block_on(core.get_settings())
            .expect("settings")
            .formatting_region,
        "DE"
    );
}

#[test]
fn accounts_match_the_account_service() {
    let fixture = Fixture::new();
    fixture.set_up_usd();
    let created = fixture.account("Brokerage");
    let core = &fixture.core;

    let listed = fixture.block_on(core.list_accounts(false)).expect("list");
    let direct = core
        .context()
        .expect("core is open")
        .account_service
        .get_non_archived_accounts()
        .expect("service");
    assert_eq!(listed.len(), direct.len());
    assert_eq!(listed[0], AccountRecord::from(direct[0].clone()));
    assert_eq!(listed[0], created);

    let updated = fixture
        .block_on(core.update_account(
            created.id.clone(),
            AccountInput {
                name: "Brokerage (renamed)".into(),
                account_type: created.account_type.clone(),
                group: None,
                currency: "EUR".into(), // ignored: the currency is fixed
                is_default: false,
                is_active: true,
                is_archived: false,
                tracking_mode: TrackingMode::Transactions,
                account_number: Some("1234".into()),
            },
        ))
        .expect("update");
    assert_eq!(updated.name, "Brokerage (renamed)");
    assert_eq!(updated.currency, "USD");
    assert_eq!(updated.group, None);
    assert_eq!(updated.account_number.as_deref(), Some("1234"));

    fixture
        .block_on(core.delete_account(created.id.clone()))
        .expect("delete");
    assert!(fixture
        .block_on(core.list_accounts(true))
        .expect("list")
        .is_empty());
}

#[test]
fn invalid_account_input_is_a_validation_error() {
    let fixture = Fixture::new();
    fixture.set_up_usd();
    let error = fixture
        .block_on(fixture.core.create_account(AccountInput {
            name: "   ".into(),
            account_type: "SECURITIES".into(),
            group: None,
            currency: "USD".into(),
            is_default: false,
            is_active: true,
            is_archived: false,
            tracking_mode: TrackingMode::Transactions,
            account_number: None,
        }))
        .expect_err("a blank name is rejected");
    assert!(matches!(error, BridgeError::Validation { .. }), "{error:?}");
}

#[test]
fn activities_page_matches_the_activity_service_and_edits_apply() {
    let fixture = Fixture::new();
    fixture.set_up_usd();
    let account = fixture.account("Cash");
    let first = fixture.deposit(&account.id, "2025-01-02", 1_000);
    fixture.deposit(&account.id, "2025-02-03", 500);
    let core = &fixture.core;

    let page = fixture
        .block_on(core.search_activities(ActivityQuery {
            page: 0,
            page_size: 50,
            sort_descending: true,
            ..ActivityQuery::default()
        }))
        .expect("search");
    let direct = core
        .context()
        .expect("core is open")
        .activity_service
        .search_activities(0, 50, None, None, None, None, None, None, None, None, None)
        .expect("service");
    assert_eq!(page.total_count, 2);
    assert_eq!(page.total_count, direct.meta.total_row_count);
    let mut bridge_ids: Vec<_> = page.activities.iter().map(|a| a.id.clone()).collect();
    let mut direct_ids: Vec<_> = direct.data.iter().map(|a| a.id.clone()).collect();
    bridge_ids.sort();
    direct_ids.sort();
    assert_eq!(bridge_ids, direct_ids);
    // Newest first by default, as on desktop.
    assert!(page.activities[0].date > page.activities[1].date);

    // Local-day filters use the settings timezone.
    let january = fixture
        .block_on(core.search_activities(ActivityQuery {
            page: 0,
            page_size: 50,
            date_from: Some("2025-01-01".into()),
            date_to: Some("2025-01-31".into()),
            sort_descending: true,
            ..ActivityQuery::default()
        }))
        .expect("search");
    assert_eq!(january.total_count, 1);
    assert_eq!(january.activities[0].amount, Some(d(1_000)));
    assert_eq!(january.activities[0].notes.as_deref(), Some("test"));

    fixture
        .block_on(core.update_activity(
            first.clone(),
            ActivityInput {
                account_id: account.id.clone(),
                activity_type: "DEPOSIT".into(),
                subtype: None,
                activity_date: "2025-01-02".into(),
                asset: None,
                quantity: None,
                unit_price: None,
                amount: Some(d(1_250)),
                fee: None,
                tax: None,
                currency: "USD".into(),
                fx_rate: None,
                notes: None,
            },
        ))
        .expect("update");
    let edited = fixture
        .block_on(core.get_activity(first.clone()))
        .expect("get")
        .expect("exists");
    assert_eq!(edited.amount, Some(d(1_250)));
    assert_eq!(edited.notes, None);

    fixture
        .block_on(core.delete_activity(first))
        .expect("delete");
    let after = fixture
        .block_on(core.search_activities(ActivityQuery {
            page: 0,
            page_size: 50,
            ..ActivityQuery::default()
        }))
        .expect("search");
    assert_eq!(after.total_count, 1);
}

#[test]
fn an_edit_keeps_the_values_the_form_leaves_empty() {
    let fixture = Fixture::new();
    fixture.set_up_usd();
    let account = fixture.account("Cash");
    let input = |amount: i64, tax: Option<Decimal>, fx_rate: Option<Decimal>| ActivityInput {
        account_id: account.id.clone(),
        activity_type: "DEPOSIT".into(),
        subtype: None,
        activity_date: "2025-01-02".into(),
        asset: None,
        quantity: None,
        unit_price: None,
        amount: Some(d(amount)),
        fee: None,
        tax,
        currency: "EUR".into(),
        fx_rate,
        notes: None,
    };
    let fx_rate = Decimal::new(11, 1);
    let id = fixture
        .block_on(
            fixture
                .core
                .create_activity(input(1_000, Some(d(2)), Some(fx_rate))),
        )
        .expect("deposit created");

    // The native form has no tax or FX rate fields, so it sends them empty;
    // as on the web, an empty field keeps the stored value.
    fixture
        .block_on(
            fixture
                .core
                .update_activity(id.clone(), input(1_250, None, None)),
        )
        .expect("update");
    let edited = fixture
        .block_on(fixture.core.get_activity(id))
        .expect("get")
        .expect("exists");
    assert_eq!(edited.amount, Some(d(1_250)));
    assert_eq!(edited.tax, Some(d(2)));
    assert_eq!(edited.fx_rate, Some(fx_rate));
}

/// A buy of 10 ACME at 100, with the total the caller gives it.
fn buy(
    account_id: &str,
    activity_date: &str,
    quantity: i64,
    fee: Option<i64>,
    amount: Option<i64>,
) -> ActivityInput {
    ActivityInput {
        account_id: account_id.into(),
        activity_type: "BUY".into(),
        subtype: None,
        activity_date: activity_date.into(),
        asset: Some(AssetSelection {
            symbol: Some("ACME".into()),
            name: Some("Acme Corp".into()),
            quote_currency: Some("USD".into()),
            quote_mode: Some("MANUAL".into()),
            ..AssetSelection::default()
        }),
        quantity: Some(d(quantity)),
        unit_price: Some(d(100)),
        amount: amount.map(d),
        fee: fee.map(d),
        tax: None,
        currency: "USD".into(),
        fx_rate: None,
        notes: None,
    }
}

impl Fixture {
    fn create(&self, input: ActivityInput) -> String {
        self.block_on(self.core.create_activity(input))
            .expect("activity created")
    }

    /// Saves the edit and returns the activity as the list then shows it.
    fn edit(&self, id: &str, input: ActivityInput) -> ActivityRecord {
        self.block_on(self.core.update_activity(id.into(), input))
            .expect("update");
        self.block_on(self.core.get_activity(id.into()))
            .expect("get")
            .expect("exists")
    }
}

fn instant(record: &ActivityRecord) -> chrono::DateTime<chrono::FixedOffset> {
    chrono::DateTime::parse_from_rfc3339(&record.date).expect("stored instant")
}

#[test]
fn an_edit_keeps_the_time_of_day() {
    let fixture = Fixture::new();
    fixture.set_up_usd();
    fixture
        .block_on(fixture.core.update_settings(SettingsPatch {
            timezone: Some("America/New_York".into()),
            ..SettingsPatch::default()
        }))
        .expect("timezone saved");
    let account = fixture.account("Brokerage");
    let id = fixture.create(buy(&account.id, "2025-01-03T15:45:30Z", 10, None, None));

    // The form sends the day it shows, so an edit that leaves it alone keeps
    // the stored instant.
    let edited = fixture.edit(&id, buy(&account.id, "2025-01-03", 20, None, None));
    assert_eq!(edited.quantity, Some(d(20)));
    assert_eq!(
        instant(&edited).to_utc().to_rfc3339(),
        "2025-01-03T15:45:30+00:00"
    );

    // Another day keeps the local time, 10:45:30, across the clock change.
    let moved = fixture.edit(&id, buy(&account.id, "2025-07-03", 20, None, None));
    assert_eq!(
        instant(&moved).to_utc().to_rfc3339(),
        "2025-07-03T14:45:30+00:00"
    );

    // An instant is stored as sent.
    let timed = fixture.edit(
        &id,
        buy(&account.id, "2025-07-04T09:00:00Z", 20, None, None),
    );
    assert_eq!(
        instant(&timed).to_utc().to_rfc3339(),
        "2025-07-04T09:00:00+00:00"
    );
}

#[test]
fn moving_a_date_only_activity_stays_on_the_chosen_day() {
    let fixture = Fixture::new();
    fixture.set_up_usd();
    // Summer time starts between the two days. The date-only instant is UTC
    // midnight, 01:00 in winter: kept as a local time it would fall on the
    // day before in UTC.
    fixture
        .block_on(fixture.core.update_settings(SettingsPatch {
            timezone: Some("Europe/Paris".into()),
            ..SettingsPatch::default()
        }))
        .expect("timezone saved");
    let account = fixture.account("Brokerage");
    let id = fixture.create(buy(&account.id, "2025-01-03", 10, None, None));
    let moved = fixture.edit(&id, buy(&account.id, "2025-07-03", 10, None, None));
    assert_eq!(
        instant(&moved).to_utc().to_rfc3339(),
        "2025-07-03T00:00:00+00:00"
    );
}

#[test]
fn clearing_a_fee_removes_it() {
    let fixture = Fixture::new();
    fixture.set_up_usd();
    let account = fixture.account("Brokerage");
    let id = fixture.create(buy(&account.id, "2025-01-03", 10, Some(5), None));

    let edited = fixture.edit(&id, buy(&account.id, "2025-01-03", 10, None, None));
    assert_eq!(edited.fee.unwrap_or_default(), d(0));
    assert_eq!(edited.amount, Some(d(1_000)));
    assert!(!edited.needs_review);
}

#[test]
fn a_trade_edit_keeps_or_drops_a_custom_total_as_the_form_says() {
    let fixture = Fixture::new();
    fixture.set_up_usd();
    let core = &fixture.core;
    let account = fixture.account("Brokerage");
    // The broker's total is 12 above 10 x 100 plus the fee.
    let id = fixture.create(buy(&account.id, "2025-01-03", 10, Some(5), Some(1_017)));

    let stored = fixture
        .block_on(core.trade_total(
            id.clone(),
            buy(&account.id, "2025-01-03", 10, Some(5), None),
        ))
        .expect("total");
    assert_eq!(stored.calculated, Some(d(1_005)));
    assert!(stored.stored_is_custom);

    // The form shows the custom total and sends it back: it stays, and the
    // save is the review.
    let kept = fixture.edit(
        &id,
        buy(&account.id, "2025-01-03", 20, Some(5), Some(1_017)),
    );
    assert_eq!(kept.quantity, Some(d(20)));
    assert_eq!(kept.amount, Some(d(1_017)));
    assert!(!kept.needs_review);

    // Without a total the core calculates it, and has nothing to flag.
    let calculated = fixture.edit(&id, buy(&account.id, "2025-01-03", 20, Some(5), None));
    assert_eq!(calculated.amount, Some(d(2_005)));
    assert!(!calculated.needs_review);
    let stored = fixture
        .block_on(core.trade_total(id, buy(&account.id, "2025-01-03", 30, Some(5), None)))
        .expect("total");
    assert_eq!(stored.calculated, Some(d(3_005)));
    assert!(!stored.stored_is_custom);
}

#[test]
fn a_portfolio_update_refreshes_stored_goal_progress() {
    let fixture = Fixture::new();
    fixture.set_up_usd();
    let account = fixture.account("Savings");
    let goals = fixture
        .core
        .context()
        .expect("core is open")
        .goal_service
        .clone();
    let goal = fixture
        .block_on(goals.create_goal(NewGoal {
            id: None,
            goal_type: "custom_save_up".into(),
            title: "House".into(),
            description: None,
            target_amount: Some(10_000.0),
            status_lifecycle: None,
            status_health: None,
            priority: None,
            cover_image_key: None,
            currency: Some("USD".into()),
            start_date: None,
            target_date: None,
            created_at: None,
            updated_at: None,
        }))
        .expect("goal created");
    fixture
        .block_on(goals.save_goal_funding(
            &goal.id,
            vec![GoalFundingRuleInput {
                account_id: account.id.clone(),
                share_percent: 100.0,
                tax_bucket: None,
            }],
        ))
        .expect("funding saved");

    fixture.deposit(&account.id, "2025-01-02", 1_000);
    fixture.refresh();

    // Desktop and server refresh goal progress after every update; the
    // Goals screen reads these stored fields.
    let stored = goals
        .get_goals()
        .expect("goals")
        .into_iter()
        .find(|g| g.id == goal.id)
        .expect("goal exists");
    assert_eq!(stored.summary_current_value, Some(1_000.0));
}

#[test]
fn an_activity_without_an_account_is_rejected_by_the_core() {
    let fixture = Fixture::new();
    fixture.set_up_usd();
    let result = fixture.block_on(fixture.core.create_activity(ActivityInput {
        account_id: "missing".into(),
        activity_type: "DEPOSIT".into(),
        subtype: None,
        activity_date: "2025-01-02".into(),
        asset: None,
        quantity: None,
        unit_price: None,
        amount: Some(d(1)),
        fee: None,
        tax: None,
        currency: "USD".into(),
        fx_rate: None,
        notes: None,
    }));
    assert!(result.is_err());
}

#[test]
fn portfolio_reads_match_the_services_after_a_recalculation() {
    let fixture = Fixture::new();
    fixture.set_up_usd();
    let account = fixture.account("Brokerage");
    fixture.deposit(&account.id, "2025-01-02", 10_000);
    fixture.deposit(&account.id, "2025-03-03", 2_500);
    let job = fixture.refresh();
    assert!(job.failed_account_ids.is_empty(), "{job:?}");
    let core = &fixture.core;
    let context = core.context().expect("core is open");

    // Current valuation: cash only, so the total is the deposits.
    let current = fixture
        .block_on(core.get_current_valuation(PortfolioScope::All))
        .expect("current valuation");
    assert_eq!(current.base_currency, "USD");
    assert_eq!(current.total_value, d(12_500));
    assert_eq!(current.accounts.len(), 1);
    assert_eq!(current.accounts[0].account_id, account.id);

    // Holdings: the same rows the holdings service returns.
    let holdings = fixture
        .block_on(core.get_holdings(PortfolioScope::All, false))
        .expect("holdings");
    let resolved = context
        .portfolio_service
        .resolve_account_scope_for_purpose(
            &AccountScope::All,
            "USD",
            wealthfolio_core::accounts::AccountPurpose::Holdings,
        )
        .expect("scope");
    let direct = fixture
        .block_on(context.holdings_service.get_holdings_scope(
            &resolved.account_ids,
            "USD",
            &resolved.scope_id,
            false,
        ))
        .expect("service");
    assert_eq!(holdings.holdings.len(), direct.holdings.len());
    for (bridge, service) in holdings.holdings.iter().zip(direct.holdings) {
        assert_eq!(bridge, &HoldingRecord::from(service));
    }
    let cash: Decimal = holdings
        .holdings
        .iter()
        .filter_map(|holding| holding.market_value.base)
        .sum();
    assert_eq!(cash, d(12_500));

    // Valuation history: one account → that account's stored rows.
    let history = fixture
        .block_on(core.get_valuation_history(
            PortfolioScope::Account {
                account_id: account.id.clone(),
            },
            DateRange {
                start_date: Some("2025-01-01".into()),
                end_date: Some("2025-04-30".into()),
            },
        ))
        .expect("history");
    let direct_history = context
        .valuation_service
        .get_historical_valuations(
            &account.id,
            chrono::NaiveDate::from_ymd_opt(2025, 1, 1),
            chrono::NaiveDate::from_ymd_opt(2025, 4, 30),
        )
        .expect("service");
    assert!(!history.is_empty());
    assert_eq!(history.len(), direct_history.len());
    for (bridge, row) in history.iter().zip(&direct_history) {
        assert_eq!(bridge.date, row.valuation_date.to_string());
        assert_eq!(bridge.total_value, row.total_value_base);
        assert_eq!(bridge.net_contribution, row.net_contribution_base);
    }
    let last = history.last().expect("rows");
    assert_eq!(last.total_value, d(12_500));
    assert_eq!(last.net_contribution, d(12_500));

    // Performance: the bridge's report carries the service's figures.
    let range = DateRange {
        start_date: Some("2025-01-01".into()),
        end_date: Some("2025-04-30".into()),
    };
    let report = fixture
        .block_on(core.get_performance(PortfolioScope::All, range.clone(), false))
        .expect("performance");
    let accounts = context
        .account_service
        .get_all_accounts()
        .expect("accounts");
    let modes = accounts
        .iter()
        .map(|a| (a.id.clone(), a.tracking_mode))
        .collect();
    let types = accounts
        .iter()
        .map(|a| (a.id.clone(), a.account_type.clone()))
        .collect();
    let scope = context
        .portfolio_service
        .resolve_account_scope(&AccountScope::All, "USD")
        .expect("scope");
    let direct_performance = fixture
        .block_on(
            context
                .performance_service
                .calculate_performance_summary_for_accounts(
                    &scope.scope_id,
                    &scope.account_ids,
                    "USD",
                    &modes,
                    &types,
                    chrono::NaiveDate::from_ymd_opt(2025, 1, 1),
                    chrono::NaiveDate::from_ymd_opt(2025, 4, 30),
                    PerformanceSummaryProfile::Dashboard,
                ),
        )
        .expect("service");
    assert_eq!(report.scope_id, direct_performance.scope.id);
    assert_eq!(
        report.time_weighted.period,
        direct_performance.returns.twr.period
    );
    assert_eq!(report.end_value, direct_performance.amounts.end_value);
    assert_eq!(
        report.gain,
        crate::presentation::period_gain(&direct_performance)
    );

    // The per-account batch answers for the one account.
    let per_account = fixture
        .block_on(core.get_account_performances(vec![account.id.clone()], range.clone()))
        .expect("account performances");
    assert_eq!(per_account.len(), 1);
    assert_eq!(per_account[0].account_id, account.id);

    // A group scope is the same summary as the whole portfolio here, which
    // has only this account.
    let groups = fixture
        .block_on(core.get_group_performances(vec![vec![account.id.clone()]], range))
        .expect("group performances");
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].account_ids, vec![account.id.clone()]);
    assert_eq!(groups[0].report.end_value, report.end_value);
    assert_eq!(groups[0].report.gain, report.gain);
}

#[derive(Default)]
struct Recorder(Mutex<Vec<CoreEvent>>);

impl CoreEventListener for Recorder {
    fn on_event(&self, event: CoreEvent) {
        self.0.lock().expect("recorder").push(event);
    }
}

#[test]
fn recalculation_reports_progress_without_market_sync_when_disabled() {
    let fixture = Fixture::new();
    fixture.set_up_usd();
    let account = fixture.account("Brokerage");
    fixture.deposit(&account.id, "2025-01-02", 100);
    let recorder = Arc::new(Recorder::default());
    fixture.core.set_event_listener(Some(recorder.clone()));

    // Asked to sync, but market data is disabled: no sync is attempted.
    let job = fixture
        .block_on(fixture.core.refresh_portfolio(true, true))
        .expect("job");
    assert!(!job.market_sync_failed);
    let events = recorder.0.lock().expect("recorder").clone();
    assert!(
        events.contains(&CoreEvent::PortfolioUpdateStarted),
        "{events:?}"
    );
    assert!(
        events.contains(&CoreEvent::PortfolioUpdateCompleted),
        "{events:?}"
    );
    assert!(
        !events.iter().any(|event| matches!(
            event,
            CoreEvent::MarketSyncStarted | CoreEvent::MarketSyncCompleted { .. }
        )),
        "{events:?}"
    );
}

#[test]
fn period_range_ends_today_in_the_settings_timezone() {
    let fixture = Fixture::new();
    fixture.set_up_usd();
    let range = fixture.core.period_range(ChartPeriod::ThreeMonths);
    let today = wealthfolio_core::utils::time_utils::user_today(chrono_tz::UTC);
    assert_eq!(range.end_date, Some(today.to_string()));
    assert!(range.start_date.is_some());
    assert_eq!(
        fixture.core.period_range(ChartPeriod::All),
        DateRange {
            start_date: None,
            end_date: None
        }
    );
}

fn config(
    data_dir: &std::path::Path,
    profile_id: Option<String>,
    password: Option<&str>,
) -> CoreConfig {
    CoreConfig {
        data_dir: data_dir.to_string_lossy().into_owned(),
        app_identifier: "com.teymz.wealthfolio.test".into(),
        profile_id,
        password: password.map(str::to_owned),
        folder_database: false,
        market_data_enabled: false,
    }
}

fn profile_code<T>(result: crate::error::BridgeResult<T>) -> String {
    match result {
        Err(BridgeError::Profile { code, .. }) => code,
        Err(other) => panic!("expected a profile error, got {other:?}"),
        Ok(_) => panic!("expected a profile error, but the core opened"),
    }
}

#[test]
fn a_second_core_cannot_open_the_same_profiles() {
    let fixture = Fixture::new();
    let second = WealthfolioCore::open_with_secret_store(
        config(fixture._dir.path(), None, None),
        Arc::new(MemorySecretStore::default()),
    );
    // The first core holds the installation lock, as the desktop app does.
    assert_eq!(profile_code(second), "PROFILE_UNAVAILABLE");
}

#[test]
fn a_released_core_lets_another_profile_open() {
    let dir = tempfile::tempdir().expect("temp dir");
    let store: Arc<dyn wealthfolio_core::secrets::SecretStore> =
        Arc::new(MemorySecretStore::default());
    let open = |profile: Option<String>| {
        WealthfolioCore::open_with_secret_store(config(dir.path(), profile, None), store.clone())
    };

    let first = open(None).expect("the only profile opens");
    assert_eq!(first.profile_count().expect("count"), 1);
    let renamed = first
        .update_profile(" Family ".into(), "clay-fluff-animated".into())
        .expect("profile updated");
    assert_eq!(renamed.name, "Family");
    assert_eq!(renamed.avatar_id, "clay-fluff-animated");
    assert!(first.update_profile("  ".into(), "default".into()).is_err());
    assert_eq!(first.profile().expect("profile"), renamed);

    let added = first
        .create_profile("Business".into(), "pixel-fox-animated".into())
        .expect("profile created");
    assert_eq!(first.profile_count().expect("count"), 2);

    // Still referenced, as by a screen that has not gone away yet.
    first.release_for_exit();
    assert!(matches!(first.profile(), Err(BridgeError::Cancelled)));
    let second = open(Some(added.id.clone())).expect("the other profile opens");
    assert_eq!(second.profile().expect("profile"), added);
    second.release_for_exit();
    let reopened = open(Some(renamed.id.clone())).expect("and the first again");
    assert_eq!(reopened.profile().expect("profile"), renamed);
}

#[test]
fn profiles_open_as_desktop_startup_opens_them() {
    let dir = tempfile::tempdir().expect("temp dir");
    let store: Arc<dyn wealthfolio_core::secrets::SecretStore> =
        Arc::new(MemorySecretStore::default());
    let locked = {
        let registry = wealthfolio_core::profiles::ProfileRegistry::open(
            dir.path().into(),
            dir.path().join("app.db"),
            store.clone(),
        )
        .expect("registry opens");
        registry
            .create_with_password(
                "Locked",
                "abstract-architect-animated",
                Some("correct horse"),
            )
            .expect("locked profile created")
            .0
            .id
            .to_string()
    };
    let open = |profile: Option<String>, password: Option<&str>| {
        WealthfolioCore::open_with_secret_store(
            config(dir.path(), profile, password),
            store.clone(),
        )
    };

    let data_dir = dir.path().to_string_lossy().into_owned();
    let listed = crate::profiles::list(&data_dir, store.clone()).expect("profiles listed");
    assert_eq!(listed.len(), 2);
    assert!(listed.iter().any(|p| p.id == locked && p.lock_enabled));

    assert_eq!(profile_code(open(None, None)), "PROFILE_CHOICE_REQUIRED");
    assert_eq!(
        profile_code(open(Some(locked.clone()), None)),
        "PROFILE_LOCKED"
    );
    assert_eq!(
        profile_code(open(Some(locked.clone()), Some("wrong"))),
        "PROFILE_PASSWORD_INVALID"
    );
    let core = open(Some(locked.clone()), Some("correct horse")).expect("password unlocks");
    drop(core);

    // The unlocked profile's database is its own, under profiles/<id>/.
    assert!(dir
        .path()
        .join("profiles")
        .join(&locked)
        .join("app.db")
        .exists());
}

#[test]
fn a_copied_folder_opens_its_own_database() {
    let original = tempfile::tempdir().expect("temp dir");
    let copy = tempfile::tempdir().expect("temp dir");
    let store: Arc<dyn wealthfolio_core::secrets::SecretStore> =
        Arc::new(MemorySecretStore::default());
    // Desktop's registry stores the default profile's database as an
    // absolute path; copying profiles.json copies that path.
    std::fs::write(original.path().join("app.db"), b"").expect("database file");
    drop(
        wealthfolio_core::profiles::ProfileRegistry::open(
            original.path().into(),
            original.path().join("app.db"),
            store.clone(),
        )
        .expect("registry opens"),
    );
    std::fs::copy(
        original.path().join("profiles.json"),
        copy.path().join("profiles.json"),
    )
    .expect("profiles.json copied");
    let copy_dir = copy.path().to_string_lossy().into_owned();

    let opened =
        crate::profiles::open(&copy_dir, store.clone(), None, None, true).expect("copy opens");
    assert_eq!(opened.paths.database, copy.path().join("app.db"));
    drop(opened);

    // Without the option the stored path wins, as on desktop.
    let opened = crate::profiles::open(&copy_dir, store, None, None, false).expect("copy opens");
    assert_eq!(opened.paths.database, original.path().join("app.db"));
}

#[test]
fn a_manual_security_purchase_becomes_a_holding() {
    let fixture = Fixture::new();
    fixture.set_up_usd();
    let account = fixture.account("Brokerage");
    fixture.deposit(&account.id, "2025-01-02", 5_000);
    let core = &fixture.core;
    fixture
        .block_on(core.create_activity(ActivityInput {
            account_id: account.id.clone(),
            activity_type: "BUY".into(),
            subtype: None,
            activity_date: "2025-01-03".into(),
            asset: Some(AssetSelection {
                symbol: Some("ACME".into()),
                name: Some("Acme Corp".into()),
                quote_currency: Some("USD".into()),
                quote_mode: Some("MANUAL".into()),
                ..AssetSelection::default()
            }),
            quantity: Some(d(10)),
            unit_price: Some(d(100)),
            amount: None,
            fee: Some(d(5)),
            tax: None,
            currency: "USD".into(),
            fx_rate: None,
            notes: None,
        }))
        .expect("buy created");
    fixture.refresh();

    let holdings = fixture
        .block_on(core.get_holdings(
            PortfolioScope::Account {
                account_id: account.id.clone(),
            },
            false,
        ))
        .expect("holdings");
    let acme = holdings
        .holdings
        .iter()
        .find(|holding| holding.symbol.as_deref() == Some("ACME"))
        .expect("the security is held");
    assert_eq!(
        acme.holding_type,
        wealthfolio_core::holdings::HoldingType::Security
    );
    assert_eq!(acme.quantity, d(10));
    let asset_id = acme.asset_id.clone().expect("instrument id");
    let single = fixture
        .block_on(core.get_holding(account.id.clone(), asset_id.clone()))
        .expect("holding")
        .expect("exists");
    assert_eq!(single.quantity, d(10));
    // The purchase price was saved as the manual asset's quote.
    let prices = fixture
        .block_on(core.get_price_history(asset_id))
        .expect("prices");
    let direct = core
        .context()
        .expect("core is open")
        .quote_service
        .get_historical_quotes(&single.asset_id.clone().expect("id"))
        .expect("service");
    assert_eq!(prices.len(), direct.len());
}

#[test]
fn releasing_for_exit_closes_every_database_connection() {
    let fixture = Fixture::new();
    fixture.set_up_usd();
    let account = fixture.account("Brokerage");
    fixture.deposit(&account.id, "2024-01-02", 1000);
    fixture.refresh();
    // A base currency change leaves a full recalculation running.
    fixture
        .block_on(fixture.core.update_settings(SettingsPatch {
            base_currency: Some("EUR".into()),
            ..SettingsPatch::default()
        }))
        .expect("settings saved");
    let core = &fixture.core;
    let owner = core
        .owner
        .lock()
        .expect("owner")
        .as_ref()
        .map(Arc::downgrade)
        .expect("the core holds the database lock");
    assert!(
        owner.strong_count() > 1,
        "the pool holds open connections before the release"
    );

    core.release_for_exit();

    assert_eq!(owner.strong_count(), 0, "every connection closed");
    assert!(matches!(
        fixture.block_on(core.get_settings()),
        Err(BridgeError::Cancelled)
    ));
    assert!(matches!(
        fixture.block_on(core.refresh_portfolio(false, false)),
        Err(BridgeError::Cancelled)
    ));
}
