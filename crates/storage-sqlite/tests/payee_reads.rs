#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]
//! Every read uses the payee shown: a merged payee is the one it was merged
//! into, and one this device does not have is no payee. The fixture has one
//! transaction of each kind and reads them everywhere payees appear.

mod common;

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use diesel::connection::SimpleConnection;
use wealthfolio_core::accounts::AccountService;
use wealthfolio_core::events::NoOpDomainEventSink;
use wealthfolio_core::exports::SpendingExportSource;
use wealthfolio_core::fx::FxService;
use wealthfolio_core::taxonomies::TaxonomyService;
use wealthfolio_spending::activity_assignments::{
    ActivityTaxonomyAssignmentService, BulkCategoryAssignment,
};
use wealthfolio_spending::analytics::{AnalyticsService, EventSummariesRequest};
use wealthfolio_spending::budget::BudgetService;
use wealthfolio_spending::cash_activities::{
    CashActivity, CashActivityFilter, CashActivitySearchRequest, CashActivityService,
    CashActivityStatusFilter,
};
use wealthfolio_spending::categorization_rules::{
    CategorizationRulesService, NewCategorizationRule,
};
use wealthfolio_spending::events::EventsService;
use wealthfolio_spending::exports::SpendingDataExportSource;
use wealthfolio_spending::insight::{InsightService, SpendingInsightRequest, TopPayees};
use wealthfolio_spending::payees::PayeeRepositoryTrait;
use wealthfolio_spending::settings::{SpendingSettingsService, SpendingSettingsUpdate};
use wealthfolio_storage_sqlite::accounts::AccountRepository;
use wealthfolio_storage_sqlite::activities::ActivityRepository;
use wealthfolio_storage_sqlite::assets::AssetRepository;
use wealthfolio_storage_sqlite::db;
use wealthfolio_storage_sqlite::fx::FxRepository;
use wealthfolio_storage_sqlite::market_data::QuoteSyncStateRepository;
use wealthfolio_storage_sqlite::spending::activity_assignments::ActivityTaxonomyAssignmentRepository;
use wealthfolio_storage_sqlite::spending::activity_events::ActivityEventsRepository;
use wealthfolio_storage_sqlite::spending::activity_splits::ActivitySplitRepository;
use wealthfolio_storage_sqlite::spending::budget::BudgetRepository;
use wealthfolio_storage_sqlite::spending::categorization_rules::CategorizationRulesRepository;
use wealthfolio_storage_sqlite::spending::events::{EventTypesRepository, EventsRepository};
use wealthfolio_storage_sqlite::spending::payees::PayeeRepository;
use wealthfolio_storage_sqlite::spending::settings::SpendingSettingsRepository;
use wealthfolio_storage_sqlite::taxonomies::TaxonomyRepository;

const START: &str = "2026-06-01T00:00:00Z";
const END: &str = "2026-06-30T23:59:59Z";

struct Fixture {
    pool: Arc<db::DbPool>,
    payees: Arc<PayeeRepository>,
    cash: Arc<CashActivityService>,
    rules: Arc<CategorizationRulesService>,
    analytics: Arc<AnalyticsService>,
    insight: InsightService,
    exports: SpendingDataExportSource,
    settings: Arc<SpendingSettingsService>,
    _dir: common::TestDir,
}

/// A transaction: ID, type, amount, payee, imported name and source.
type Row<'a> = (
    &'a str,
    &'a str,
    &'a str,
    Option<&'a str>,
    Option<&'a str>,
    &'a str,
);

impl Fixture {
    async fn new(payee_ids: &[&str], rows: &[Row<'_>]) -> Self {
        let dir = common::TestDir::new();
        let access = db::DbAccess::plaintext(dir.path().join("app.db").to_str().unwrap());
        access.prepare().unwrap();
        access.run_migrations().unwrap();
        let pool = access.create_pool().unwrap();
        let writer = db::write_actor::spawn_writer((*pool).clone()).unwrap();
        macro_rules! repo {
            ($repo:ident) => {
                Arc::new($repo::new(pool.clone(), writer.clone()))
            };
        }
        let settings = Arc::new(SpendingSettingsService::new(repo!(
            SpendingSettingsRepository
        )));
        let activities = repo!(ActivityRepository);
        let accounts = repo!(AccountRepository);
        let assignments = repo!(ActivityTaxonomyAssignmentRepository);
        let splits = repo!(ActivitySplitRepository);
        let activity_events = repo!(ActivityEventsRepository);
        let budgets = repo!(BudgetRepository);
        let payees = repo!(PayeeRepository);
        let taxonomy = Arc::new(TaxonomyService::new(repo!(TaxonomyRepository)));
        let fx = Arc::new(FxService::new(repo!(FxRepository)));
        let events = Arc::new(EventsService::new(
            repo!(EventTypesRepository),
            repo!(EventsRepository),
            activities.clone(),
            activity_events.clone(),
        ));
        let assignment_service =
            Arc::new(ActivityTaxonomyAssignmentService::new(assignments.clone()));
        let cash = Arc::new(CashActivityService::new(
            activities.clone(),
            accounts.clone(),
            settings.clone(),
            assignment_service.clone(),
            splits.clone(),
            activity_events.clone(),
            events.clone(),
            fx.clone(),
            taxonomy.clone(),
            payees.clone(),
        ));
        let rules = Arc::new(CategorizationRulesService::new(
            repo!(CategorizationRulesRepository),
            cash.clone(),
            assignment_service,
            payees.clone(),
        ));
        let analytics = Arc::new(AnalyticsService::new(
            activities.clone(),
            accounts.clone(),
            assignments.clone(),
            splits.clone(),
            settings.clone(),
            taxonomy.clone(),
            events.clone(),
            fx.clone(),
            activity_events.clone(),
            payees.clone(),
        ));
        let insight = InsightService::new(
            budgets.clone(),
            activities.clone(),
            accounts.clone(),
            assignments.clone(),
            splits.clone(),
            settings.clone(),
            taxonomy.clone(),
            fx.clone(),
            payees.clone(),
        );
        let exports = SpendingDataExportSource::new(
            taxonomy.clone(),
            Arc::new(AccountService::new(
                accounts.clone(),
                fx.clone(),
                Arc::new(RwLock::new("EUR".to_string())),
                Arc::new(NoOpDomainEventSink),
                repo!(AssetRepository),
                repo!(QuoteSyncStateRepository),
            )),
            assignments.clone(),
            splits.clone(),
            activity_events,
            events,
            budgets.clone(),
            Arc::new(BudgetService::new(
                budgets,
                activities,
                accounts,
                assignments,
                splits,
                settings.clone(),
                taxonomy,
                fx,
            )),
            analytics.clone(),
            rules.clone(),
            payees.clone(),
            settings.clone(),
        );
        let fixture = Self {
            pool,
            payees,
            cash,
            rules,
            analytics,
            insight,
            exports,
            settings,
            _dir: dir,
        };
        fixture.execute(
            "INSERT INTO accounts (id, name, account_type, currency, is_default, is_active, \
             created_at, updated_at, is_archived, tracking_mode) VALUES \
             ('checking', 'Checking', 'CASH', 'EUR', 0, 1, CURRENT_TIMESTAMP, \
             CURRENT_TIMESTAMP, 0, 'TRANSACTIONS'), \
             ('untracked', 'Other', 'CASH', 'EUR', 0, 1, CURRENT_TIMESTAMP, \
             CURRENT_TIMESTAMP, 0, 'TRANSACTIONS')",
        );
        for id in payee_ids {
            fixture.execute(&format!(
                "INSERT INTO spending_payees (id, name, normalized_name, created_at, \
                 updated_at) VALUES ('{id}', 'The {id}', 'the {id}', '2026', '2026')"
            ));
        }
        for (id, activity_type, amount, payee, imported, source) in rows {
            fixture.activity(id, "checking", activity_type, amount);
            fixture.link(id, *payee, *imported, source);
        }
        fixture.enable(true).await;
        fixture
    }

    fn execute(&self, sql: &str) {
        db::get_connection(&self.pool)
            .unwrap()
            .batch_execute(sql)
            .unwrap();
    }

    fn activity(&self, id: &str, account: &str, activity_type: &str, amount: &str) {
        self.execute(&format!(
            "INSERT INTO activities (id, account_id, activity_type, status, activity_date, \
             amount, currency, source_system, is_user_modified, needs_review, created_at, \
             updated_at) VALUES ('{id}', '{account}', '{activity_type}', 'POSTED', \
             '2026-06-10T12:00:00+00:00', '{amount}', 'EUR', 'MANUAL', 0, 0, \
             CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)"
        ));
    }

    fn link(&self, id: &str, payee: Option<&str>, imported: Option<&str>, source: &str) {
        let text =
            |value: Option<&str>| value.map_or("NULL".to_string(), |value| format!("'{value}'"));
        self.execute(&format!(
            "INSERT INTO spending_activity_payees VALUES ('{id}', {}, {}, '{source}', \
             NULL, '2026-06-10T12:00:00+00:00', '2026-06-10T12:00:00+00:00')",
            text(payee),
            text(imported)
        ));
    }

    async fn enable(&self, enabled: bool) {
        self.settings
            .update(SpendingSettingsUpdate {
                enabled: Some(enabled),
                account_ids: Some(vec!["checking".into()]),
                excluded_income_category_ids: None,
                excluded_category_ids: None,
            })
            .await
            .unwrap();
    }

    async fn search(&self, request: CashActivitySearchRequest) -> Vec<String> {
        let request = CashActivitySearchRequest {
            limit: 100,
            ..request
        };
        let found = self.cash.search(request, None, "UTC").await.unwrap();
        assert_eq!(found.items.len(), found.total_count);
        sorted_ids(&found.items)
    }

    async fn insight(
        &self,
        payee_ids: Option<&[&str]>,
    ) -> wealthfolio_spending::insight::SpendingInsight {
        let request = SpendingInsightRequest {
            start_date: START.into(),
            end_date: END.into(),
            compare_start_date: None,
            compare_end_date: None,
            account_ids: None,
            payee_ids: payee_ids.map(strings),
            compare: None,
        };
        self.insight.compute(request, "EUR", "UTC").await.unwrap()
    }
}

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| value.to_string()).collect()
}

fn sorted_ids(rows: &[CashActivity]) -> Vec<String> {
    let mut ids: Vec<String> = rows.iter().map(|row| row.activity.id.clone()).collect();
    ids.sort();
    ids
}

/// Name, amount and count of the top payees, then what is left and without
/// one. Their sum is the headline.
fn breakdown(payees: &TopPayees, headline: f64) -> Vec<(String, f64, u32)> {
    let mut rows: Vec<_> = payees
        .top
        .iter()
        .map(|row| (row.payee.name.clone(), row.total.amount, row.total.count))
        .collect();
    let (other, none) = (payees.other, payees.unassigned);
    rows.push((
        format!("{} others", payees.other_payees),
        other.amount,
        other.count,
    ));
    rows.push(("none".into(), none.amount, none.count));
    let total: f64 = rows.iter().map(|(_, amount, _)| amount).sum();
    assert!((total - headline).abs() < 0.005, "{rows:?} of {headline}");
    rows
}

fn expected(rows: &[(&str, f64, u32)]) -> Vec<(String, f64, u32)> {
    rows.iter()
        .map(|(name, amount, count)| (name.to_string(), *amount, *count))
        .collect()
}

#[tokio::test]
async fn all_time_payee_income_respects_splits_without_changing_the_ledger() {
    let f = Fixture::new(
        &["employer"],
        &[("pay", "DEPOSIT", "100", Some("employer"), None, "manual")],
    )
    .await;
    f.execute("INSERT INTO spending_activity_splits (id,activity_id,taxonomy_id,category_id,amount,sort_order,created_at,updated_at) VALUES
            ('salary','pay','income_sources','cat_income_salary','20',0,'2026','2026'),
            ('pass','pay','income_sources','cat_income_gifts','80',1,'2026','2026')");
    f.settings
        .update(SpendingSettingsUpdate {
            enabled: None,
            account_ids: None,
            excluded_category_ids: None,
            excluded_income_category_ids: Some(vec!["cat_income_other".into()]),
        })
        .await
        .unwrap();
    f.activity("draft", "checking", "DEPOSIT", "100");
    f.execute("UPDATE activities SET status='DRAFT' WHERE id='draft'");
    f.link("draft", Some("employer"), None, "manual");
    let context = serde_json::to_value(f.cash.context().await.unwrap()).unwrap();
    assert_eq!(
        context["excludedIncomeCategoryIds"],
        serde_json::json!(["cat_income_other"])
    );
    let usage = f.cash.payee_usage("EUR", "UTC").await.unwrap();
    assert_eq!(usage[0].income, 20.0);
    assert_eq!(f.insight(None).await.headline.income, 20.0);
    let rows = f.cash.list(CashActivityFilter::default()).await.unwrap();
    let pay = rows.iter().find(|row| row.activity.id == "pay").unwrap();
    assert_eq!(pay.net_amount, 100.0);
    assert_eq!(
        serde_json::to_value(pay).unwrap()["visibleIncomeAmount"],
        20.0
    );
    assert!(rows
        .iter()
        .filter(|row| row.activity.id == "draft")
        .all(|row| row.visible_income_amount.is_zero()));
}

#[tokio::test]
async fn every_surface_reads_the_payee_shown() {
    let fixture = Fixture::new(
        &["cafe", "old-cafe", "employer"],
        &[
            (
                "shown",
                "WITHDRAWAL",
                "10",
                Some("cafe"),
                Some("CAFE*1"),
                "import",
            ),
            ("merged", "WITHDRAWAL", "5", Some("old-cafe"), None, "rule"),
            ("refund", "CREDIT", "2", Some("cafe"), None, "manual"),
            (
                "missing",
                "WITHDRAWAL",
                "40",
                Some("gone"),
                Some("GONE*7"),
                "import",
            ),
            (
                "cleared",
                "WITHDRAWAL",
                "20",
                None,
                Some("CAFE*1"),
                "manual",
            ),
            ("open", "WITHDRAWAL", "30", None, Some("NEW SHOP"), "import"),
            ("salary", "DEPOSIT", "900", Some("employer"), None, "manual"),
            (
                "missing-income",
                "DEPOSIT",
                "100",
                Some("gone"),
                None,
                "rule",
            ),
        ],
    )
    .await;
    fixture.execute(
        "INSERT INTO spending_payee_merges VALUES ('old-cafe', 'cafe', '2026', '2026'); \
         UPDATE activities SET subtype = 'REFUND' WHERE id = 'refund'; \
         INSERT INTO spending_event_types (id, name, created_at, updated_at) \
         VALUES ('type', 'Trips', '2026', '2026'); \
         INSERT INTO spending_events (id, name, event_type_id, start_date, end_date, \
         created_at, updated_at) VALUES ('trip', 'Trip', 'type', '2026-06-01', \
         '2026-06-30', '2026', '2026');",
    );
    for id in ["merged", "missing", "open"] {
        fixture
            .cash
            .set_event(id, Some("trip".to_string()))
            .await
            .unwrap();
    }
    fixture.activity("outside", "untracked", "WITHDRAWAL", "7");
    fixture.link("outside", None, Some("OUTSIDE*1"), "import");

    // Lists.
    let rows = fixture
        .cash
        .list(CashActivityFilter::default())
        .await
        .unwrap();
    let shown: HashMap<_, _> = rows
        .iter()
        .map(|row| {
            let payee = row.payee.as_ref().map(|payee| payee.name.as_str());
            let imported = row.imported_payee.as_deref();
            (row.activity.id.as_str(), (payee, imported))
        })
        .collect();
    assert_eq!(shown["merged"], (Some("The cafe"), None));
    assert_eq!(shown["missing"], (None, Some("GONE*7")));
    assert_eq!(shown["cleared"], (None, Some("CAFE*1")));

    // Filters: a merged payee's ID stands for the one shown, one that is gone
    // matches nothing, and no filter at all keeps every row.
    let none = ["cleared", "missing", "missing-income", "open"];
    for (filter, found) in [
        (&["cafe"][..], &["merged", "refund", "shown"][..]),
        (&["old-cafe"], &["merged", "refund", "shown"]),
        (&["gone"], &[]),
        (&["__none__"], &none),
        (
            &["employer", "gone", "__none__"],
            &["cleared", "missing", "missing-income", "open", "salary"],
        ),
    ] {
        let request = CashActivitySearchRequest {
            payee_ids: Some(strings(filter)),
            ..Default::default()
        };
        assert_eq!(fixture.search(request).await, found, "{filter:?}");
    }
    let unfiltered = CashActivitySearchRequest {
        payee_ids: Some(Vec::new()),
        ..Default::default()
    };
    assert_eq!(fixture.search(unfiltered).await.len(), rows.len());
    let text = CashActivitySearchRequest {
        search: Some("gone".to_string()),
        ..Default::default()
    };
    assert_eq!(fixture.search(text).await, ["missing"], "its imported name");

    // Insights, all and filtered.
    let insight = fixture.insight(None).await;
    assert_eq!(
        breakdown(&insight.spending_payees, insight.headline.spent),
        expected(&[
            ("The cafe", 13.0, 3),
            ("0 others", 0.0, 0),
            ("none", 90.0, 3)
        ])
    );
    assert_eq!(
        breakdown(&insight.income_payees, insight.headline.income),
        expected(&[
            ("The employer", 900.0, 1),
            ("0 others", 0.0, 0),
            ("none", 100.0, 1),
        ])
    );
    for (filter, spent, income) in [
        (&["old-cafe"][..], 13.0, 0.0),
        (&["gone"], 0.0, 0.0),
        (&["__none__"], 90.0, 100.0),
        (&["cafe", "employer"], 13.0, 900.0),
        (&[], 103.0, 1000.0),
    ] {
        let headline = fixture.insight(Some(filter)).await.headline;
        let totals = (headline.spent, headline.income);
        assert_eq!(totals, (spent, income), "{filter:?}");
    }

    // Events.
    for (filter, total) in [
        (None, 75.0),
        (Some(&["cafe"][..]), 5.0),
        (Some(&["gone"]), 0.0),
        (Some(&["__none__"]), 70.0),
    ] {
        let request = EventSummariesRequest {
            start_date: None,
            end_date: None,
            payee_ids: filter.map(strings),
            currency: Some("EUR".to_string()),
        };
        let summaries = fixture
            .analytics
            .event_spending_summaries(request, "UTC")
            .await
            .unwrap();
        assert_eq!(summaries[0].total_spending, total, "{filter:?}");
    }

    // Usage, for the payees that have any.
    let usage = fixture.cash.payee_usage("EUR", "UTC").await.unwrap();
    let usage: Vec<_> = usage
        .iter()
        .map(|payee| {
            let totals = (payee.transaction_count, payee.spent, payee.income);
            let names: Vec<&str> = payee.imported_names.iter().map(String::as_str).collect();
            assert!(payee.last_date.starts_with("2026-06-10"));
            assert!(!payee.missing_rates);
            (payee.payee_id.as_str(), totals, names)
        })
        .collect();
    assert_eq!(
        usage,
        [
            ("cafe", (3, 13.0, 0.0), vec!["CAFE*1"]),
            ("employer", (1, 0.0, 900.0), vec![]),
        ]
    );

    // Exports, also of a row outside Spending. With Spending off, only the
    // imported names are left.
    let ids = strings(&["merged", "missing", "cleared", "outside"]);
    for enabled in [true, false] {
        fixture.enable(enabled).await;
        let columns = fixture.exports.activity_spending(&ids).await.unwrap();
        let cells = |id: &str| {
            let row = &columns[id];
            (row.payee.as_deref(), row.imported_payee.as_deref())
        };
        assert_eq!(cells("merged"), (enabled.then_some("The cafe"), None));
        assert_eq!(cells("missing"), (None, Some("GONE*7")));
        assert_eq!(cells("cleared"), (None, Some("CAFE*1")));
        assert_eq!(cells("outside"), (None, Some("OUTSIDE*1")));
    }
    assert!(fixture
        .cash
        .payee_usage("EUR", "UTC")
        .await
        .unwrap()
        .is_empty());
    assert!(fixture.insight(None).await.spending_payees.top.is_empty());
}

/// The payees past the top ones are added up, so the card still adds up to the
/// headline, refunds included.
#[tokio::test]
async fn the_top_payees_and_the_rest_add_up_to_the_headline() {
    let payees: Vec<String> = (10..23).map(|n| format!("p{n}")).collect();
    let ids: Vec<String> = payees.iter().map(|payee| format!("{payee}-row")).collect();
    let amounts: Vec<String> = (10..23).map(|n| n.to_string()).collect();
    let mut rows: Vec<Row> = (0..payees.len())
        .map(|i| {
            let payee = Some(payees[i].as_str());
            let (id, amount) = (ids[i].as_str(), amounts[i].as_str());
            (id, "WITHDRAWAL", amount, payee, None, "manual")
        })
        .collect();
    rows.push(("none", "WITHDRAWAL", "0.5", None, None, "manual"));
    let payee_ids: Vec<&str> = payees.iter().map(String::as_str).collect();
    let fixture = Fixture::new(&payee_ids, &rows).await;

    let insight = fixture.insight(None).await;
    let rows = breakdown(&insight.spending_payees, insight.headline.spent);
    assert_eq!(rows.len(), 12);
    assert_eq!(rows[0], ("The p22".into(), 22.0, 1));
    assert_eq!(rows[9], ("The p13".into(), 13.0, 1));
    assert_eq!(
        rows[10..],
        expected(&[("3 others", 33.0, 3), ("none", 0.5, 1)])
    );
    assert_eq!(insight.income_payees, TopPayees::default());
}

/// Payees are set by hand only on transactions in Spending, all or none.
/// Automatic again, only those rows are looked up, by rules and then by name;
/// nothing is categorized and no other row changes.
#[tokio::test]
async fn payees_are_set_and_resumed_in_the_spending_scope_only() {
    let fixture = Fixture::new(
        &["cafe", "other"],
        &[
            ("named", "WITHDRAWAL", "1", None, Some("THE CAFE"), "import"),
            ("plain", "WITHDRAWAL", "2", None, None, "manual"),
            ("ruled", "WITHDRAWAL", "3", None, Some("THE CAFE"), "import"),
            ("later", "WITHDRAWAL", "4", None, Some("THE CAFE"), "import"),
        ],
    )
    .await;
    fixture.activity("outside", "untracked", "WITHDRAWAL", "5");
    fixture.execute("UPDATE activities SET notes = 'RULED' WHERE id = 'ruled'");
    for target in [
        serde_json::json!({"payeeId": "other"}),
        serde_json::json!({"taxonomyId": "spending_categories", "categoryId": "cat_food"}),
    ] {
        let mut rule = serde_json::json!({"name": "Rule", "pattern": "RULED"});
        rule.as_object_mut()
            .unwrap()
            .extend(target.as_object().unwrap().clone());
        let rule: wealthfolio_spending::categorization_rules::NewCategorizationRule =
            serde_json::from_value(rule).unwrap();
        fixture.rules.create(rule).await.unwrap();
    }
    let link = |id: &'static str| {
        let payees = fixture.payees.clone();
        async move {
            let links = payees.links_for_activities(&strings(&[id])).await.unwrap();
            links
                .into_values()
                .next()
                .map(|link| (link.payee_id, link.source))
        }
    };
    let linked = |payee: &str, source: &str| Some((Some(payee.to_string()), source.to_string()));

    let cafe = || Some("cafe".to_string());
    let batch = strings(&["named", "outside"]);
    assert!(fixture.cash.set_payee(&batch, cafe()).await.is_err());
    assert_eq!(link("named").await, Some((None, "import".to_string())));
    let too_many = vec!["named".to_string(); 1_001];
    assert!(fixture.cash.set_payee(&too_many, cafe()).await.is_err());
    let gone = Some("gone".to_string());
    let batch = strings(&["named", "plain", "ruled"]);
    assert!(fixture.cash.set_payee(&batch, gone).await.is_err());
    assert_eq!(link("plain").await, Some((None, "manual".to_string())));

    fixture.cash.set_payee(&batch, cafe()).await.unwrap();
    assert_eq!(link("plain").await, linked("cafe", "manual"));
    fixture.cash.set_payee(&batch, None).await.unwrap();
    assert_eq!(link("ruled").await, Some((None, "manual".to_string())));

    let mixed = strings(&["named", "outside"]);
    assert!(fixture.rules.resume_payees(&mixed).await.is_err());
    assert_eq!(link("named").await, Some((None, "manual".to_string())));
    fixture.rules.resume_payees(&batch).await.unwrap();
    assert_eq!(link("named").await, linked("cafe", "import"));
    assert_eq!(link("ruled").await, linked("other", "rule"));
    assert_eq!(link("plain").await, None, "there is nothing to find it by");
    assert_eq!(link("later").await, Some((None, "import".to_string())));
    let rows = fixture
        .cash
        .list(CashActivityFilter::default())
        .await
        .unwrap();
    assert!(rows.iter().all(|row| row.assignments.is_empty()));

    fixture.enable(false).await;
    assert!(fixture.cash.set_payee(&batch, None).await.is_err());
    assert!(fixture.rules.resume_payees(&batch).await.is_err());
    assert_eq!(link("named").await, linked("cafe", "import"));
}

const SPENDING: &str = "spending_categories";
const FOOD: &str = "cat_groceries";
const FUN: &str = "cat_entertainment";

fn by_hand(activity_id: &str, taxonomy_id: &str, category_id: &str) -> BulkCategoryAssignment {
    BulkCategoryAssignment {
        activity_id: activity_id.into(),
        taxonomy_id: taxonomy_id.into(),
        category_id: category_id.into(),
        expected_splits: None,
    }
}

impl Fixture {
    async fn categorize(&self, rows: &[(&str, &str)]) {
        let items: Vec<_> = rows
            .iter()
            .map(|(id, category)| by_hand(id, SPENDING, category))
            .collect();
        self.cash.bulk_assign_categories(&items).await.unwrap();
    }

    fn split(&self, id: &str) {
        self.execute(&format!(
            "INSERT INTO spending_activity_splits (id, activity_id, taxonomy_id, category_id, \
             amount, sort_order, created_at, updated_at) VALUES ('split-{id}', '{id}', \
             '{SPENDING}', '{FOOD}', '1', 0, '2026', '2026')"
        ));
    }

    async fn rule(&self, id: &str, change: impl FnOnce(&mut NewCategorizationRule)) {
        let mut rule: NewCategorizationRule = serde_json::from_value(serde_json::json!({
            "id": id, "name": id, "pattern": id, "matchType": "contains",
            "priority": 1, "isGlobal": true,
        }))
        .unwrap();
        change(&mut rule);
        self.rules.create(rule).await.unwrap();
    }

    /// The category and source of each row that has one in its own taxonomy.
    async fn categories(&self) -> Vec<(String, String, String)> {
        let rows = self.cash.list(CashActivityFilter::default()).await.unwrap();
        let mut categories: Vec<_> = rows
            .into_iter()
            .flat_map(|row| row.assignments)
            .map(|a| (a.activity_id, a.category_id, a.source))
            .collect();
        categories.sort();
        categories
    }
}

/// A row no rule matched gets the category its payee's rows were given by
/// hand, in both modes, and only while it has none. A rule of its own
/// taxonomy decides, also one that sets nothing; one for another taxonomy
/// does not. The preview counts the same.
#[tokio::test]
async fn uncategorized_rows_take_the_category_chosen_for_their_payee() {
    for only_uncategorized in [true, false] {
        let spent = |id, payee| (id, "WITHDRAWAL", "10", payee, None, "manual");
        let cafe = Some("cafe");
        let fixture = Fixture::new(
            &["cafe", "old-cafe"],
            &[
                spent("chosen-1", cafe),
                spent("chosen-2", Some("old-cafe")),
                spent("open", cafe),
                spent("other-taxonomy", cafe),
                spent("ruled", cafe),
                spent("blocked", cafe),
                spent("by-rule-before", cafe),
                spent("split", cafe),
                spent("no-payee", None),
                spent("missing", Some("gone")),
                ("income", "DEPOSIT", "10", cafe, None, "manual"),
            ],
        )
        .await;
        fixture.execute(
            "INSERT INTO spending_payee_merges VALUES ('old-cafe', 'cafe', '2026', '2026');
             UPDATE activities SET notes = id;",
        );
        fixture
            .categorize(&[("chosen-1", FOOD), ("chosen-2", FOOD)])
            .await;
        fixture.execute(&format!(
            "INSERT INTO activity_taxonomy_assignments (id, activity_id, taxonomy_id, \
             category_id, weight, source, created_at, updated_at) VALUES ('before', \
             'by-rule-before', '{SPENDING}', '{FUN}', 10000, 'rule', '2026', '2026')"
        ));
        fixture.split("split");
        fixture
            .rule("other-taxonomy", |rule| {
                rule.taxonomy_id = Some("income_sources".into());
                rule.category_id = Some("cat_income_salary".into());
            })
            .await;
        fixture
            .rule("ruled", |rule| {
                rule.taxonomy_id = Some(SPENDING.into());
                rule.category_id = Some(FUN.into());
            })
            .await;
        fixture.rule("blocked", |_| {}).await;

        let accounts = ["checking".to_string()];
        let preview = fixture
            .rules
            .preview_rerun(&accounts, only_uncategorized)
            .await
            .unwrap();
        let run = fixture
            .rules
            .rerun_detailed(&accounts, only_uncategorized)
            .await
            .unwrap();
        assert_eq!((run.matched, run.decisions.changed), (3, 3));
        assert_eq!((preview.matched, preview.decisions.eligible), (3, 3));
        assert_eq!(run.decisions.incompatible, 0, "it was learned instead");
        assert_eq!(run.decisions.protected_splits, 0);

        let expected: Vec<_> = [
            ("by-rule-before", FUN, "rule"),
            ("chosen-1", FOOD, "manual"),
            ("chosen-2", FOOD, "manual"),
            ("open", FOOD, "history"),
            ("other-taxonomy", FOOD, "history"),
            ("ruled", FUN, "rule"),
        ]
        .map(|(id, category, source)| (id.into(), category.into(), source.into()))
        .into();
        assert_eq!(fixture.categories().await, expected);

        // What was learned neither changes nor votes.
        fixture
            .categorize(&[("chosen-1", FUN), ("chosen-2", FUN)])
            .await;
        fixture
            .rules
            .rerun_all(&accounts, only_uncategorized)
            .await
            .unwrap();
        let open = fixture.categories().await;
        assert!(open.contains(&("open".into(), FOOD.into(), "history".into())));
    }
}

/// Both statuses read the rows as they are: nothing is stored, and an edit
/// changes them only through what the existing pass fills. A payee the user
/// cleared or that was deleted is settled, unlike in the payee filter.
#[tokio::test]
async fn the_review_list_has_what_needs_the_user() {
    let fixture = Fixture::new(
        &[],
        &[
            ("done", "WITHDRAWAL", "10", None, None, "manual"),
            ("waiting", "WITHDRAWAL", "10", None, Some(" "), "import"),
            ("cleared", "WITHDRAWAL", "10", None, None, "manual"),
            ("missing", "WITHDRAWAL", "10", Some("gone"), None, "rule"),
            (
                "uncategorized",
                "WITHDRAWAL",
                "10",
                Some("cafe"),
                None,
                "manual",
            ),
        ],
    )
    .await;
    fixture.activity("no-row", "checking", "WITHDRAWAL", "10");
    fixture.activity("flagged", "checking", "WITHDRAWAL", "10");
    fixture.link("flagged", Some("cafe"), None, "manual");
    fixture.execute("UPDATE activities SET needs_review = 1 WHERE id = 'flagged'");
    fixture.activity("transfer", "checking", "TRANSFER_OUT", "10");
    fixture.activity("back", "checking", "TRANSFER_IN", "10");
    fixture
        .execute("UPDATE activities SET source_group_id = 'pair' WHERE id IN ('transfer', 'back')");
    fixture
        .categorize(
            &["done", "waiting", "cleared", "missing", "no-row", "flagged"].map(|id| (id, FOOD)),
        )
        .await;
    let status = |status| CashActivitySearchRequest {
        status,
        ..Default::default()
    };
    use CashActivityStatusFilter::{NoPayee, ToReview};

    // Without a payee, no payee can be missing from the review list.
    let no_payee = strings(&["no-row", "waiting"]);
    assert_eq!(fixture.search(status(NoPayee)).await, no_payee);
    let to_review = strings(&["flagged", "uncategorized"]);
    assert_eq!(fixture.search(status(ToReview)).await, to_review);

    // Without a payee, a row is to review only when its text recurs.
    fixture.activity("again", "checking", "WITHDRAWAL", "10");
    fixture.activity("once", "checking", "WITHDRAWAL", "10");
    fixture.categorize(&[("again", FOOD), ("once", FOOD)]).await;
    for (id, text) in [
        ("no-row", "COBS BREAD 1"),
        ("waiting", "COBS BREAD 2"),
        ("again", "COBS BREAD 3"),
        ("once", "LONELY DINER"),
    ] {
        fixture.execute(&format!(
            "UPDATE activities SET description = '{text}' WHERE id = '{id}'"
        ));
    }
    fixture.execute(
        "INSERT INTO spending_payees (id, name, normalized_name, created_at, updated_at) \
         VALUES ('cafe', 'Cafe', 'cafe', '2026', '2026')",
    );
    let to_review = strings(&["again", "flagged", "no-row", "uncategorized", "waiting"]);
    assert_eq!(fixture.search(status(ToReview)).await, to_review);
    assert!(fixture
        .search(status(NoPayee))
        .await
        .contains(&"once".into()));
    let without = CashActivitySearchRequest {
        payee_ids: Some(strings(&["__none__"])),
        ..Default::default()
    };
    assert!(fixture.search(without).await.contains(&"cleared".into()));

    // An edited text changes nothing by itself; a pass that finds a payee does.
    fixture.execute("UPDATE activities SET notes = 'CAFE' WHERE id = 'no-row'");
    assert_eq!(fixture.search(status(ToReview)).await, to_review);
    fixture
        .rule("CAFE", |rule| rule.payee_id = Some("cafe".into()))
        .await;
    assert_eq!(fixture.search(status(ToReview)).await, to_review);
    fixture
        .rules
        .rerun_all(&["checking".to_string()], true)
        .await
        .unwrap();
    // The payee was also the second choice of a category for the cafe, so the
    // same pass categorized its other row.
    let to_review = strings(&["again", "flagged", "waiting"]);
    assert_eq!(fixture.search(status(ToReview)).await, to_review);
}

/// The offer lists unresolved rows of the same direction whose current text is
/// similar. Saving it skips the rows that have since been settled, though not
/// one whose text has changed.
#[tokio::test]
async fn similar_rows_without_a_payee_are_set_unless_settled_meanwhile() {
    let text = |id: &str| match id {
        "note-only" => "notes = 'SQ *OWL CAFE'".to_string(),
        "other" => "description = 'BAKERY', notes = 'SQ *OWL CAFE'".to_string(),
        "blank" => "description = ' ', notes = NULL".to_string(),
        _ => format!(
            "description = 'SQ *OWL  CAFE 30{}', notes = 'Lunch'",
            id.len()
        ),
    };
    let fixture = Fixture::new(&["cafe", "old-cafe", "bakery"], &[]).await;
    for id in [
        "set",
        "similar",
        "named",
        "note-only",
        "other",
        "blank",
        "settled",
        "cleared",
        "missing",
    ] {
        fixture.activity(id, "checking", "WITHDRAWAL", "10");
    }
    fixture.activity("income", "checking", "DEPOSIT", "10");
    fixture.activity("elsewhere", "untracked", "WITHDRAWAL", "10");
    for id in [
        "set",
        "similar",
        "named",
        "note-only",
        "other",
        "blank",
        "settled",
        "cleared",
        "missing",
        "income",
        "elsewhere",
    ] {
        fixture.execute(&format!(
            "UPDATE activities SET {} WHERE id = '{id}'",
            text(id)
        ));
    }
    fixture
        .execute("INSERT INTO spending_payee_merges VALUES ('old-cafe', 'cafe', '2026', '2026')");
    fixture.link("named", None, Some("Owl"), "import");
    fixture.link("settled", Some("bakery"), None, "rule");
    fixture.link("cleared", None, None, "manual");
    fixture.link("missing", Some("gone"), None, "import");

    let similar = fixture.cash.similar_without_payee("set").await.unwrap();
    let listed = strings(&["named", "note-only", "similar"]);
    assert_eq!(sorted_ids(&similar), listed);
    for id in ["blank", "elsewhere"] {
        let none = fixture.cash.similar_without_payee(id).await;
        assert!(none.map_or(true, |rows| rows.is_empty()), "{id}");
    }

    // One row is settled and another's text changes before the user agrees.
    fixture
        .cash
        .set_payee(&strings(&["similar"]), Some("bakery".into()))
        .await
        .unwrap();
    fixture.execute("UPDATE activities SET notes = 'Other' WHERE id = 'note-only'");
    let set = fixture
        .cash
        .set_unresolved_payees(&listed, "old-cafe".into())
        .await
        .unwrap();
    // Only the rows it set, which are the ones to categorize after.
    assert_eq!(set, strings(&["named", "note-only"]));
    let links = fixture.payees.links_for_activities(&listed).await.unwrap();
    for (id, payee, imported) in [
        ("similar", "bakery", None),
        ("named", "cafe", Some("Owl")),
        ("note-only", "cafe", None),
    ] {
        assert_eq!(links[id].payee_id.as_deref(), Some(payee), "{id}");
        assert_eq!(links[id].imported_name.as_deref(), imported, "{id}");
        assert_eq!(links[id].source, "manual", "{id}");
    }

    let gone = fixture
        .cash
        .set_unresolved_payees(&strings(&["set"]), "gone".into())
        .await;
    assert!(gone.is_err());
    let untracked = fixture
        .cash
        .set_unresolved_payees(&strings(&["elsewhere"]), "cafe".into())
        .await;
    assert!(untracked.is_err());
}

/// A category offered for uncategorized rows is the user's choice, but never
/// replaces a category or splits a row got while the offer was open. It is
/// checked like any other choice by hand.
#[tokio::test]
async fn a_category_offered_for_uncategorized_rows_only_fills_empty_ones() {
    let spent = |id| (id, "WITHDRAWAL", "10", Some("cafe"), None, "manual");
    let fixture = Fixture::new(
        &["cafe"],
        &[
            spent("open"),
            spent("categorized"),
            spent("split"),
            ("income", "DEPOSIT", "10", Some("cafe"), None, "manual"),
        ],
    )
    .await;
    fixture.categorize(&[("categorized", FUN)]).await;
    fixture.split("split");

    let offered = ["open", "categorized", "split"].map(|id| by_hand(id, SPENDING, FOOD));
    let count = fixture.cash.assign_uncategorized(&offered).await.unwrap();
    assert_eq!(count, 1);
    let expected: Vec<_> = [("categorized", FUN), ("open", FOOD)]
        .map(|(id, category)| (id.into(), category.into(), "manual".into()))
        .into();
    assert_eq!(fixture.categories().await, expected);

    for invalid in [
        by_hand("income", SPENDING, FOOD),
        by_hand("open", SPENDING, "cat_income_salary"),
    ] {
        assert!(fixture.cash.assign_uncategorized(&[invalid]).await.is_err());
    }
}
