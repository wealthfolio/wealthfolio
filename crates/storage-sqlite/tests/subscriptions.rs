#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]
//! Subscriptions over real storage: which transactions are read, what the
//! saved decisions do, and what is sent to other devices.

mod common;

use std::sync::Arc;

use chrono::NaiveDate;
use diesel::connection::SimpleConnection;
use diesel::prelude::*;
use rust_decimal::Decimal;
use wealthfolio_core::activities::ActivityRepositoryTrait;
use wealthfolio_core::fx::{FxService, FxServiceTrait};
use wealthfolio_core::sync::{SyncEntity, SyncOperation};
use wealthfolio_core::taxonomies::TaxonomyService;
use wealthfolio_spending::activity_assignments::ActivityTaxonomyAssignmentService;
use wealthfolio_spending::cash_activities::CashActivityService;
use wealthfolio_spending::events::EventsService;
use wealthfolio_spending::recurring::{
    Cadence, MonthProgress, NewSubscription, PaymentDirection, SeriesPayment, Subscription,
    SubscriptionProposal, SubscriptionRepositoryTrait, SubscriptionService, SubscriptionStatus,
    SubscriptionView, SubscriptionsOverview, UpdateSubscription,
};
use wealthfolio_spending::settings::{SpendingSettingsService, SpendingSettingsUpdate};
use wealthfolio_storage_sqlite::accounts::AccountRepository;
use wealthfolio_storage_sqlite::activities::ActivityRepository;
use wealthfolio_storage_sqlite::db;
use wealthfolio_storage_sqlite::fx::FxRepository;
use wealthfolio_storage_sqlite::schema::{spending_subscriptions, sync_outbox};
use wealthfolio_storage_sqlite::spending::activity_assignments::ActivityTaxonomyAssignmentRepository;
use wealthfolio_storage_sqlite::spending::activity_events::ActivityEventsRepository;
use wealthfolio_storage_sqlite::spending::activity_splits::ActivitySplitRepository;
use wealthfolio_storage_sqlite::spending::events::{EventTypesRepository, EventsRepository};
use wealthfolio_storage_sqlite::spending::payees::PayeeRepository;
use wealthfolio_storage_sqlite::spending::settings::SpendingSettingsRepository;
use wealthfolio_storage_sqlite::spending::subscriptions::SubscriptionRepository;
use wealthfolio_storage_sqlite::taxonomies::TaxonomyRepository;

const TODAY: &str = "2026-04-10";

struct Fixture {
    pool: Arc<db::DbPool>,
    activities: Arc<ActivityRepository>,
    fx: Arc<FxService>,
    repo: Arc<SubscriptionRepository>,
    settings: Arc<SpendingSettingsService>,
    service: SubscriptionService,
    _dir: common::TestDir,
}

fn amount(text: &str) -> Decimal {
    text.parse().unwrap()
}

impl Fixture {
    async fn new() -> Self {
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
        let activities_repo = activities.clone();
        let activity_events = repo!(ActivityEventsRepository);
        let fx = Arc::new(FxService::new(repo!(FxRepository)));
        let cash = Arc::new(CashActivityService::new(
            activities.clone(),
            repo!(AccountRepository),
            settings.clone(),
            Arc::new(ActivityTaxonomyAssignmentService::new(repo!(
                ActivityTaxonomyAssignmentRepository
            ))),
            repo!(ActivitySplitRepository),
            activity_events.clone(),
            Arc::new(EventsService::new(
                repo!(EventTypesRepository),
                repo!(EventsRepository),
                activities,
                activity_events,
            )),
            fx.clone(),
            Arc::new(TaxonomyService::new(repo!(TaxonomyRepository))),
            repo!(PayeeRepository),
        ));
        let repo = repo!(SubscriptionRepository);
        let fixture = Self {
            service: SubscriptionService::new(repo.clone(), cash, fx.clone()),
            activities: activities_repo,
            pool,
            fx,
            repo,
            settings,
            _dir: dir,
        };
        fixture.execute(
            "INSERT INTO accounts (id, name, account_type, currency, is_default, is_active, \
             created_at, updated_at, is_archived, tracking_mode) VALUES \
             ('checking', 'Checking', 'CASH', 'EUR', 0, 1, CURRENT_TIMESTAMP, \
             CURRENT_TIMESTAMP, 0, 'TRANSACTIONS'), \
             ('savings', 'Savings', 'CASH', 'EUR', 0, 1, CURRENT_TIMESTAMP, \
             CURRENT_TIMESTAMP, 0, 'TRANSACTIONS')",
        );
        for id in ["netflix", "netflix-2", "employer"] {
            fixture.payee(id);
        }
        fixture.enable(true).await;
        fixture
    }

    async fn enable(&self, enabled: bool) {
        self.settings
            .update(SpendingSettingsUpdate {
                enabled: Some(enabled),
                account_ids: Some(vec!["checking".into(), "savings".into()]),
                excluded_income_category_ids: None,
                excluded_category_ids: None,
            })
            .await
            .unwrap();
    }

    fn execute(&self, sql: &str) {
        db::get_connection(&self.pool)
            .unwrap()
            .batch_execute(sql)
            .unwrap();
    }

    fn payee(&self, id: &str) {
        self.execute(&format!(
            "INSERT INTO spending_payees (id, name, normalized_name, created_at, updated_at) \
             VALUES ('{id}', 'The {id}', 'the {id}', '2026', '2026')"
        ));
    }

    /// A payment on an account at noon UTC, or at the given time. Returns its ID.
    fn pay(&self, account: &str, kind: &str, payee: &str, day: &str, amount: &str) -> String {
        let instant = match day.contains('T') {
            true => day.to_string(),
            false => format!("{day}T12:00:00+00:00"),
        };
        let id = format!("{payee}-{kind}-{day}-{amount}");
        self.execute(&format!(
            "INSERT INTO activities (id, account_id, activity_type, status, activity_date, \
             amount, currency, source_system, is_user_modified, needs_review, created_at, \
             updated_at) VALUES ('{id}', '{account}', '{kind}', 'POSTED', '{instant}', \
             '{amount}', 'EUR', 'MANUAL', 0, 0, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP);
             INSERT INTO spending_activity_payees VALUES ('{id}', '{payee}', NULL, 'manual', \
             NULL, '2026', '2026');"
        ));
        id
    }

    /// What a series of monthly payments of 10 finds.
    fn pay_monthly(&self, payee: &str, months: &[&str]) {
        for month in months {
            self.pay(
                "checking",
                "WITHDRAWAL",
                payee,
                &format!("{month}-05"),
                "10",
            );
        }
    }

    async fn overview_on(&self, day: &str) -> SubscriptionsOverview {
        let day: NaiveDate = day.parse().unwrap();
        self.service.overview_at("EUR", "UTC", day).await.unwrap()
    }

    async fn overview(&self) -> SubscriptionsOverview {
        self.overview_on(TODAY).await
    }

    async fn proposal(&self) -> SubscriptionProposal {
        let mut proposals = self.overview().await.proposals;
        assert_eq!(proposals.len(), 1, "{proposals:?}");
        proposals.remove(0)
    }

    async fn saved(
        &self,
        payee_id: &str,
        currency: &str,
        amount: &str,
        cadence: Cadence,
    ) -> String {
        let new = NewSubscription {
            payee_id: payee_id.into(),
            direction: PaymentDirection::Outflow,
            currency: currency.into(),
            cadence,
            anchor_date: "2026-01-05".parse().unwrap(),
            expected_amount: self::amount(amount),
            status: SubscriptionStatus::Active,
            activity_ids: Vec::new(),
            varies: false,
        };
        self.service.decide(new).await.unwrap().id
    }

    /// The operation, ID and payload of each subscription event.
    fn sent(&self) -> Vec<(String, String, serde_json::Value)> {
        self.sent_of(SyncEntity::SpendingSubscription)
    }

    fn sent_of(&self, entity: SyncEntity) -> Vec<(String, String, serde_json::Value)> {
        let entity = serde_json::to_value(entity).unwrap();
        sync_outbox::table
            .filter(sync_outbox::entity.eq(entity.as_str().unwrap()))
            .order(sync_outbox::created_at.asc())
            .select((
                sync_outbox::op,
                sync_outbox::entity_id,
                sync_outbox::payload,
            ))
            .load::<(String, String, String)>(&mut db::get_connection(&self.pool).unwrap())
            .unwrap()
            .into_iter()
            .map(|(op, id, payload)| (op, id, serde_json::from_str(&payload).unwrap()))
            .collect()
    }

    fn stored(&self) -> i64 {
        spending_subscriptions::table
            .count()
            .get_result(&mut db::get_connection(&self.pool).unwrap())
            .unwrap()
    }
}

fn decision(found: &SubscriptionProposal, status: SubscriptionStatus) -> NewSubscription {
    NewSubscription {
        payee_id: found.payee.id.clone(),
        direction: found.direction,
        currency: found.currency.clone(),
        cadence: found.cadence,
        anchor_date: found.anchor_date,
        expected_amount: found.expected_amount,
        status,
        activity_ids: Vec::new(),
        varies: false,
    }
}

fn op(operation: SyncOperation) -> String {
    let op = serde_json::to_value(operation).unwrap();
    op.as_str().unwrap().to_string()
}

#[tokio::test]
async fn recurring_income_counts_only_the_included_split() {
    let f = Fixture::new().await;
    for day in ["2026-01-05", "2026-02-05", "2026-03-05"] {
        f.pay("checking", "DEPOSIT", "employer", day, "100");
    }
    let found = f.overview_on("2026-03-06").await.proposals.remove(0);
    f.service
        .decide(decision(&found, SubscriptionStatus::Active))
        .await
        .unwrap();
    let id = f.pay("checking", "DEPOSIT", "employer", "2026-04-05", "100");
    f.execute(&format!("INSERT INTO spending_activity_splits (id,activity_id,taxonomy_id,category_id,amount,sort_order,created_at,updated_at) VALUES
          ('salary-{id}','{id}','income_sources','cat_income_salary','20',0,'2026','2026'),
          ('pass-{id}','{id}','income_sources','cat_income_gifts','80',1,'2026','2026')"));
    exclude_other_income(&f).await;
    let overview = f.overview().await;
    let view = &overview.subscriptions[0];
    assert!(view.late.is_none());
    assert_eq!(view.subscription.expected_amount, amount("100"));
    assert_eq!(view.last_payment.as_ref().unwrap().amount, amount("20"));
    assert_eq!(view.category_id.as_deref(), Some("cat_income_salary"));
    assert_eq!(
        overview.totals[0].this_month.as_ref().unwrap().paid,
        amount("20")
    );
}

#[tokio::test]
async fn changing_a_schedule_keeps_hidden_income_payments() {
    for hidden in [0, 3] {
        let f = Fixture::new().await;
        let ids = ["2026-01-05", "2026-02-05", "2026-03-05", "2026-04-05"]
            .map(|day| f.pay("checking", "DEPOSIT", "employer", day, "100"));
        let proposal = f.proposal().await;
        let subscription = f
            .service
            .decide(decision(&proposal, SubscriptionStatus::Active))
            .await
            .unwrap();
        let id = &ids[hidden];
        f.execute(&format!("INSERT INTO spending_activity_splits (id,activity_id,taxonomy_id,category_id,amount,sort_order,created_at,updated_at) VALUES
            ('gift-{id}','{id}','income_sources','cat_income_gifts','100',0,'2026','2026')"));
        exclude_other_income(&f).await;
        let visible = f.overview().await;
        if hidden == 3 {
            assert!(visible.subscriptions.is_empty());
        } else {
            assert_eq!(visible.subscriptions[0].payments.len(), 3);
        }
        f.service
            .update_at(
                &subscription.id,
                UpdateSubscription {
                    anchor_date: Some("2026-04-20".parse().unwrap()),
                    ..Default::default()
                },
                "UTC",
                "2026-04-10".parse().unwrap(),
            )
            .await
            .unwrap();
        f.settings
            .update(SpendingSettingsUpdate {
                enabled: None,
                account_ids: None,
                excluded_category_ids: None,
                excluded_income_category_ids: Some(vec![]),
            })
            .await
            .unwrap();
        let restored = f.overview().await;
        let payments = &restored.subscriptions[0].payments;
        assert_eq!(
            payments
                .iter()
                .map(|p| p.activity_id.clone())
                .collect::<Vec<_>>(),
            ids
        );
    }
}

async fn exclude_other_income(f: &Fixture) {
    f.settings
        .update(SpendingSettingsUpdate {
            enabled: None,
            account_ids: None,
            excluded_category_ids: None,
            excluded_income_category_ids: Some(vec!["cat_income_other".into()]),
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn weekly_income_omits_earlier_excluded_deposits_from_actuals() {
    let f = Fixture::new().await;
    for day in [
        "2026-03-11",
        "2026-03-18",
        "2026-03-25",
        "2026-04-01",
        "2026-04-08",
    ] {
        let id = f.pay("checking", "DEPOSIT", "employer", day, "100");
        if day == "2026-04-01" {
            f.execute(&format!("INSERT INTO spending_activity_splits (id,activity_id,taxonomy_id,category_id,amount,sort_order,created_at,updated_at) VALUES
              ('pass-{id}','{id}','income_sources','cat_income_gifts','100',0,'2026','2026')"));
        }
    }
    exclude_other_income(&f).await;
    let found = f.proposal().await;
    assert_eq!(found.payments.len(), 4);
    f.service
        .decide(decision(&found, SubscriptionStatus::Active))
        .await
        .unwrap();
    let overview = f.overview().await;
    assert_eq!(overview.subscriptions[0].payments.len(), 4);
    assert_eq!(
        overview.totals[0].this_month.as_ref().unwrap().paid,
        amount("100")
    );
}

/// Only posted spending and income of a payee is read, up to the day. Each of
/// the other rows would otherwise make two payments in one slot.
#[tokio::test]
async fn only_posted_spending_and_income_is_detected() {
    let fixture = Fixture::new().await;
    fixture.pay_monthly("netflix", &["2026-01", "2026-02", "2026-03", "2026-04"]);
    for day in ["2026-01-28", "2026-02-28", "2026-03-28"] {
        fixture.pay("checking", "DEPOSIT", "employer", day, "3000");
    }
    let pay = |kind, day| fixture.pay("checking", kind, "netflix", day, "10.1");
    let draft = pay("WITHDRAWAL", "2026-02-06");
    pay("CREDIT", "2026-02-06");
    pay("WITHDRAWAL", "2026-04-11");
    let out = pay("TRANSFER_OUT", "2026-03-06");
    let back = fixture.pay("savings", "TRANSFER_IN", "netflix", "2026-03-06", "10.1");
    let dated = pay("TRANSFER_OUT", "2026-03-07");
    // Its other side is outside the window, where it still counts as one.
    let old = fixture.pay("savings", "TRANSFER_IN", "netflix", "2020-03-07", "10.1");
    fixture.execute(&format!(
        "UPDATE activities SET status = 'DRAFT' WHERE id = '{draft}';
         UPDATE activities SET source_group_id = 'near' WHERE id IN ('{out}', '{back}');
         UPDATE activities SET source_group_id = 'far' WHERE id IN ('{dated}', '{old}');"
    ));

    let overview = fixture.overview().await;
    let found: Vec<_> = overview
        .proposals
        .iter()
        .map(|found| {
            let next = found.next_date.to_string();
            (found.payee.name.as_str(), found.direction, next)
        })
        .collect();
    assert_eq!(
        found,
        [
            (
                "The employer",
                PaymentDirection::Inflow,
                "2026-04-28".into()
            ),
            (
                "The netflix",
                PaymentDirection::Outflow,
                "2026-05-05".into()
            ),
        ]
    );
    assert_eq!(overview.proposals[1].payments.len(), 4);
    assert!(overview.subscriptions.is_empty() && overview.totals.is_empty());

    fixture.enable(false).await;
    let off = fixture.overview().await;
    assert!(off.proposals.is_empty() && off.subscriptions.is_empty());
}

/// A payment is on the user's day, also at the end of the month and of the
/// window.
#[tokio::test]
async fn payments_are_on_the_users_day() {
    let fixture = Fixture::new().await;
    for instant in [
        "2025-12-31T15:30:00+00:00",
        "2026-01-31T15:30:00+00:00",
        "2026-02-28T15:30:00+00:00",
    ] {
        fixture.pay("checking", "WITHDRAWAL", "netflix", instant, "10");
    }
    let first_of_the_month = fixture
        .service
        .overview_at("EUR", "Asia/Tokyo", "2026-03-01".parse().unwrap())
        .await
        .unwrap();
    let found = &first_of_the_month.proposals[0];
    let days: Vec<String> = found.payments.iter().map(|p| p.date.to_string()).collect();
    assert_eq!(days, ["2026-01-01", "2026-02-01", "2026-03-01"]);
    assert_eq!(found.anchor_date.to_string(), "2026-01-01");

    // In UTC these are the last days of the months, and in Tokyo the last
    // one is not there yet a day before.
    let utc = fixture.overview_on("2026-03-01").await;
    assert_eq!(utc.proposals[0].anchor_date.to_string(), "2025-12-31");
    let before = fixture
        .service
        .overview_at("EUR", "Asia/Tokyo", "2026-02-28".parse().unwrap())
        .await
        .unwrap();
    assert!(before.proposals.is_empty());
}

/// A decision is remembered: the series is not proposed again. Deciding the
/// same series again, as another window can, changes it instead of adding
/// one, so the last decision counts.
#[tokio::test]
async fn a_decision_is_saved_once_and_the_last_one_counts() {
    use SubscriptionStatus::{Active, Dismissed};
    let fixture = Fixture::new().await;
    fixture.pay_monthly("netflix", &["2026-01", "2026-02", "2026-03"]);
    let found = fixture.proposal().await;

    let dismissed = fixture.service.decide(decision(&found, Dismissed)).await;
    let dismissed = dismissed.unwrap();
    let overview = fixture.overview().await;
    assert!(overview.proposals.is_empty() && overview.subscriptions.is_empty());
    assert!(overview.totals.is_empty());

    fixture.pay_monthly("netflix", &["2026-04"]);
    let later = fixture.overview_on("2026-05-01").await;
    assert!(later.proposals.is_empty(), "also with a new payment");

    let confirmed = fixture.service.decide(decision(&found, Active)).await;
    assert_eq!(confirmed.unwrap().id, dismissed.id);
    assert_eq!(fixture.stored(), 1);
    let overview = fixture.overview().await;
    let view = &overview.subscriptions[0];
    assert_eq!(view.subscription.status, Active);
    assert_eq!(view.next_date, Some("2026-05-05".parse().unwrap()));
    let last = view.last_payment.as_ref().unwrap();
    assert_eq!(
        (last.date.to_string(), last.amount),
        ("2026-04-05".into(), amount("10"))
    );
    assert_eq!((&view.late, view.new_amount), (&None, None));

    let (mut first, mut second) = (decision(&found, Dismissed), decision(&found, Active));
    for decision in [&mut first, &mut second] {
        decision.payee_id = "employer".into();
    }
    let (first, second) = tokio::join!(
        fixture.service.decide(first),
        fixture.service.decide(second)
    );
    assert_eq!(first.unwrap().id, second.unwrap().id);
    assert_eq!(fixture.stored(), 2);

    let sent = fixture.sent();
    assert_eq!(
        sent.iter().map(|sent| sent.0.clone()).collect::<Vec<_>>()[..2],
        [op(SyncOperation::Create), op(SyncOperation::Update)]
    );
    assert_eq!(sent[1].1, dismissed.id);
    assert_eq!(sent[1].2["status"], "active");
    assert_eq!(sent[1].2["expected_amount"], "10", "a decimal string");
    assert_eq!(sent[1].2["anchor_date"], "2026-01-05");
}

#[tokio::test]
async fn a_decision_needs_a_payee_and_valid_values() {
    use SubscriptionStatus::{Active, Cancelled, Paused};
    let fixture = Fixture::new().await;
    fixture.pay_monthly("netflix", &["2026-01", "2026-02", "2026-03"]);
    let found = fixture.proposal().await;
    // Deleted between reading the proposal and deciding.
    fixture.execute("DELETE FROM spending_payees WHERE id = 'netflix'");
    assert!(fixture
        .service
        .decide(decision(&found, Active))
        .await
        .is_err());
    fixture.payee("netflix");

    for invalid in [
        NewSubscription {
            expected_amount: Decimal::ZERO,
            ..decision(&found, Active)
        },
        NewSubscription {
            currency: " ".into(),
            ..decision(&found, Active)
        },
        NewSubscription {
            expected_amount: amount("1000000000000.01"),
            ..decision(&found, Active)
        },
        // Not a currency code: letters only, as exchange rates take them.
        NewSubscription {
            currency: "EUR/USD".into(),
            ..decision(&found, Active)
        },
        NewSubscription {
            currency: "US1".into(),
            ..decision(&found, Active)
        },
        decision(&found, Paused),
        decision(&found, Cancelled),
    ] {
        assert!(fixture.service.decide(invalid).await.is_err());
    }
    assert_eq!((fixture.stored(), fixture.sent().len()), (0, 0));

    let id = fixture
        .service
        .decide(decision(&found, Active))
        .await
        .unwrap()
        .id;
    let update = |status, expected_amount| {
        let patch = UpdateSubscription {
            status,
            expected_amount,
            ..Default::default()
        };
        fixture.service.update(&id, patch, "UTC")
    };
    assert!(update(None, Some(amount("-1"))).await.is_err());
    assert!(update(None, Some(amount("1000000000001"))).await.is_err());
    assert!(update(None, Some(amount("1000000000000"))).await.is_ok());
    assert!(update(None, Some(found.expected_amount)).await.is_ok());
    let missing = fixture
        .service
        .update("gone", UpdateSubscription::default(), "UTC");
    assert!(missing.await.is_err());
    let updated = update(Some(Paused), Some(amount("10.50"))).await.unwrap();
    assert_eq!(updated.status, Paused);
    assert_eq!(updated.anchor_date, found.anchor_date);
    assert_eq!(fixture.sent().last().unwrap().2["expected_amount"], "10.5");

    // Paused and cancelled ones expect nothing and are in no total, but keep
    // their payments.
    for status in [Paused, Cancelled] {
        update(Some(status), None).await.unwrap();
        let overview = fixture.overview_on("2026-12-01").await;
        let view = &overview.subscriptions[0];
        assert_eq!((view.next_date, &view.late), (None, &None));
        assert!(view.last_payment.is_some());
        assert!(overview.totals.is_empty() && overview.proposals.is_empty());
    }
}

/// How often it comes and a day it is due can be changed: the days it is due
/// follow from them. The payments it had stay with it, though they are not on
/// its new days, and are not found again as another one.
#[tokio::test]
async fn a_subscription_takes_another_cadence_and_day() {
    use SubscriptionStatus::Active;
    let fixture = Fixture::new().await;
    fixture.pay_monthly("netflix", &["2026-01", "2026-02", "2026-03"]);
    let found = fixture.proposal().await;
    let id = fixture
        .service
        .decide(decision(&found, Active))
        .await
        .unwrap()
        .id;
    let patch = UpdateSubscription {
        cadence: Some(Cadence::Quarterly),
        anchor_date: Some("2026-03-20".parse().unwrap()),
        ..Default::default()
    };
    let day = "2026-03-10".parse().unwrap();
    let updated = fixture.service.update_at(&id, patch, "UTC", day);
    assert_eq!(updated.await.unwrap().cadence, Cadence::Quarterly);
    assert_eq!(fixture.sent().last().unwrap().2["cadence"], "quarterly");
    let kept = fixture.sent_of(SyncEntity::SpendingActivityPayee);
    assert_eq!(kept.len(), 3);
    assert!(kept
        .iter()
        .all(|row| row.2["subscription_id"] == id.as_str()));

    let overview = fixture.overview_on("2026-03-10").await;
    assert!(overview.proposals.is_empty(), "{:?}", overview.proposals);
    let view = &overview.subscriptions[0];
    let paid: Vec<_> = view.payments.iter().map(|p| p.date.to_string()).collect();
    assert_eq!(paid, ["2026-01-05", "2026-02-05", "2026-03-05"]);
    assert_eq!(
        view.last_payment.as_ref().map(|p| p.date),
        view.payments.last().map(|p| p.date)
    );
    assert_eq!(view.subscription.anchor_date.to_string(), "2026-03-20");
    let due: Vec<_> = view
        .due_dates
        .iter()
        .take(3)
        .map(|day| day.to_string())
        .collect();
    assert_eq!(due, ["2026-03-20", "2026-06-20", "2026-09-20"]);
}

/// A transaction made recurring at another amount than its own is kept with
/// its recurring payment, which nothing else would find it for. Saving the
/// same decision again writes nothing more.
#[tokio::test]
async fn a_payment_is_kept_with_what_it_was_made_recurring_as() {
    let fixture = Fixture::new().await;
    let first = fixture.pay("checking", "WITHDRAWAL", "netflix", "2026-03-05", "25");
    let made = NewSubscription {
        payee_id: "netflix".into(),
        direction: PaymentDirection::Outflow,
        currency: "EUR".into(),
        cadence: Cadence::Monthly,
        anchor_date: "2026-03-05".parse().unwrap(),
        expected_amount: amount("20"),
        status: SubscriptionStatus::Active,
        activity_ids: vec![first.clone(), "gone".into()],
        varies: false,
    };
    let unkept = NewSubscription {
        payee_id: "employer".into(),
        activity_ids: Vec::new(),
        ..made.clone()
    };
    fixture.pay("checking", "WITHDRAWAL", "employer", "2026-03-05", "25");
    fixture.service.decide(unkept).await.unwrap();
    let id = fixture.service.decide(made.clone()).await.unwrap().id;
    assert_eq!(fixture.service.decide(made).await.unwrap().id, id);

    let kept = fixture.sent_of(SyncEntity::SpendingActivityPayee);
    assert_eq!(kept.len(), 1);
    assert_eq!(
        (kept[0].1.as_str(), &kept[0].2["payee_id"]),
        (first.as_str(), &"netflix".into())
    );
    assert_eq!(kept[0].2["subscription_id"], id.as_str());

    let overview = fixture.overview_on("2026-03-10").await;
    for view in &overview.subscriptions {
        let paid: Vec<_> = view
            .payments
            .iter()
            .map(|p| p.activity_id.clone())
            .collect();
        match view.subscription.id == id {
            true => {
                assert_eq!(paid, std::slice::from_ref(&first));
                // Its month is paid, by the payment it was made from.
                assert_eq!(view.next_date, "2026-04-05".parse().ok());
            }
            false => assert!(paid.is_empty(), "{paid:?}"),
        }
        assert_eq!(view.last_payment.is_some(), view.subscription.id == id);
    }
    assert_eq!(overview.subscriptions.len(), 2);
}

/// One saved by mistake is not a recurring payment after all: it joins the
/// dismissed ones, with its duplicates gone so none counts in its place, and
/// is not found again. Confirmed again, it is back.
#[tokio::test]
async fn a_saved_subscription_can_be_dismissed_and_confirmed_again() {
    use SubscriptionStatus::{Active, Dismissed};
    let fixture = Fixture::new().await;
    fixture.pay_monthly("netflix", &["2026-01", "2026-02", "2026-03"]);
    let found = fixture.proposal().await;
    let id = fixture
        .service
        .decide(decision(&found, Active))
        .await
        .unwrap()
        .id;
    // The same series, saved on another device.
    fixture.execute(&format!(
        "INSERT INTO spending_subscriptions VALUES ('other', 'netflix', 'outflow', 'EUR', \
         'monthly', '{}', '{}', 'active', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 0)",
        found.anchor_date, found.expected_amount
    ));
    let overview = fixture.overview().await;
    assert_eq!(overview.subscriptions[0].duplicate_ids, vec!["other"]);

    let patch = |status| UpdateSubscription {
        status: Some(status),
        ..Default::default()
    };
    fixture
        .service
        .update(&id, patch(Dismissed), "UTC")
        .await
        .unwrap();
    let overview = fixture.overview().await;
    assert!(overview.subscriptions.is_empty() && overview.proposals.is_empty());
    assert!(overview.totals.is_empty());
    assert_eq!(overview.dismissed[0].subscription.id, id);
    assert_eq!(fixture.stored(), 1);
    assert!(fixture
        .sent()
        .iter()
        .any(|sent| sent.0 == op(SyncOperation::Delete) && sent.1 == "other"));

    fixture
        .service
        .update(&id, patch(Active), "UTC")
        .await
        .unwrap();
    let overview = fixture.overview().await;
    assert!(overview.dismissed.is_empty());
    assert_eq!(overview.subscriptions[0].subscription.id, id);
}

/// Without its payee, a subscription has no effect, whatever its status, and
/// its payee can also arrive after it. When two payees are merged, so are
/// their series.
#[tokio::test]
async fn a_subscription_needs_a_payee_this_device_has() {
    use SubscriptionStatus::{Active, Dismissed};
    for status in [Active, Dismissed] {
        let fixture = Fixture::new().await;
        fixture.pay_monthly("netflix", &["2026-01", "2026-02", "2026-03"]);
        let found = fixture.proposal().await;
        fixture
            .service
            .decide(decision(&found, status))
            .await
            .unwrap();
        let shown = usize::from(status == Active);
        let counts = |overview: &SubscriptionsOverview| {
            (
                overview.subscriptions.len(),
                overview.totals.len(),
                overview.proposals.len(),
            )
        };
        assert_eq!(counts(&fixture.overview().await), (shown, shown, 0));

        fixture.execute("DELETE FROM spending_payees WHERE id = 'netflix'");
        assert_eq!(counts(&fixture.overview().await), (0, 0, 0));
        // Nor can it be confirmed from a list read before that.
        let (before, sent) = (fixture.repo.list().await.unwrap(), fixture.sent().len());
        let confirm = UpdateSubscription {
            status: Some(Active),
            ..Default::default()
        };
        let confirmed = fixture.service.update(&before[0].id, confirm, "UTC").await;
        assert!(confirmed.is_err());
        assert_eq!(fixture.repo.list().await.unwrap(), before);
        assert_eq!(fixture.sent().len(), sent);
        // It suppresses nothing: the same payments with a payee are proposed.
        fixture.execute(
            "UPDATE spending_activity_payees SET payee_id = 'employer' WHERE payee_id = 'netflix'",
        );
        assert_eq!(counts(&fixture.overview().await), (0, 0, 1));

        fixture.execute(
            "UPDATE spending_activity_payees SET payee_id = 'netflix' WHERE payee_id = 'employer'",
        );
        fixture.payee("netflix");
        assert_eq!(counts(&fixture.overview().await), (shown, shown, 0));

        fixture.execute(
            "INSERT INTO spending_payee_merges VALUES ('netflix', 'employer', '2026', '2026')",
        );
        let merged = fixture.overview().await;
        assert_eq!(counts(&merged), (shown, shown, 0));
        if let Some(view) = merged.subscriptions.first() {
            assert_eq!(view.subscription.payee_id, "employer");
            assert_eq!(view.payee.name, "The employer");
        }
        // A change of something else does not rewrite the payee it was saved with.
        let stored = fixture.repo.list().await.unwrap().remove(0);
        assert_eq!(stored.payee_id, "netflix");
        let updated = fixture
            .service
            .decide(decision(&found, status))
            .await
            .unwrap();
        assert_eq!(
            (updated.id, updated.payee_id.as_str()),
            (stored.id, "netflix")
        );
    }
}

/// Two devices can each save a series, and a merge can bring two together.
/// The one changed last counts on every device, then the smaller ID. Merging
/// deletes the others, also a dismissed one, which alone asks for no merge.
/// Plans that differ in amount, day or cadence are not
/// duplicates.
#[tokio::test]
async fn duplicates_are_shown_once_and_merged_on_request() {
    let fixture = Fixture::new().await;
    fixture.pay_monthly("netflix", &["2026-01", "2026-02", "2026-03"]);
    let insert = |id: &str, payee: &str, rest: &str, status: &str, updated: &str| {
        fixture.execute(&format!(
            "INSERT INTO spending_subscriptions VALUES ('{id}', '{payee}', 'outflow', 'EUR', \
             {rest}, '{status}', '2026-01-01T00:00:00Z', '2026-{updated}T00:00:00Z', 0)"
        ));
    };
    let monthly = "'monthly', '2026-01-05', '10'";
    insert("b", "netflix", monthly, "dismissed", "03-01");
    insert(
        "c",
        "netflix-2",
        "'monthly', '2025-11-08', '10.2'",
        "active",
        "03-02",
    );
    insert("a", "netflix-2", monthly, "paused", "03-02");
    insert(
        "amount",
        "netflix",
        "'monthly', '2026-01-05', '20'",
        "active",
        "01-01",
    );
    insert(
        "day",
        "netflix",
        "'monthly', '2026-01-15', '10'",
        "active",
        "01-01",
    );
    insert(
        "cadence",
        "netflix",
        "'yearly', '2026-01-05', '10'",
        "active",
        "01-01",
    );
    // Values only a newer app knows.
    insert(
        "newer",
        "netflix",
        "'daily', '2026-01-05', '10'",
        "active",
        "04-01",
    );

    let shown = |overview: SubscriptionsOverview| {
        let mut shown: Vec<_> = overview
            .subscriptions
            .into_iter()
            .map(|view| (view.subscription.id, view.duplicate_ids))
            .collect();
        shown.sort();
        shown
    };
    let plans = |duplicates: &[&str]| {
        let ids = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect::<Vec<_>>();
        vec![
            ("a".to_string(), ids(duplicates)),
            ("amount".into(), vec![]),
            ("cadence".into(), vec![]),
            ("day".into(), vec![]),
        ]
    };
    assert_eq!(shown(fixture.overview().await), plans(&["c"]));

    fixture.execute(
        "INSERT INTO spending_payee_merges VALUES ('netflix-2', 'netflix', '2026', '2026')",
    );
    let overview = fixture.overview().await;
    assert!(overview.proposals.is_empty());
    assert!(overview.dismissed.is_empty());
    assert_eq!(shown(overview), plans(&["c"]));

    // Asked for one of the others, it still keeps the one that counts.
    assert_eq!(fixture.service.merge_duplicates("c").await.unwrap(), "a");
    assert_eq!(shown(fixture.overview().await), plans(&[]));
    assert_eq!(fixture.stored(), 5, "the one it cannot read is kept");
    let deleted: Vec<_> = fixture
        .sent()
        .into_iter()
        .filter(|sent| sent.0 == op(SyncOperation::Delete))
        .map(|sent| sent.1)
        .collect();
    assert_eq!(deleted.len(), 2);
    assert!(["b", "c"]
        .iter()
        .all(|id| deleted.contains(&id.to_string())));
    assert!(fixture.service.merge_duplicates("c").await.is_err());
}

/// A payment kept with a duplicate, which only its link finds, counts for the
/// one that counts, and stays with it when the duplicate is merged away.
#[tokio::test]
async fn a_payment_kept_with_a_duplicate_stays_with_the_one_that_counts() {
    let fixture = Fixture::new().await;
    let paid = fixture.pay("checking", "WITHDRAWAL", "netflix", "2026-03-05", "25");
    let insert = |id: &str, updated: &str| {
        fixture.execute(&format!(
            "INSERT INTO spending_subscriptions VALUES ('{id}', 'netflix', 'outflow', 'EUR', \
             'monthly', '2026-03-05', '20', 'active', '2026-01-01T00:00:00Z', \
             '2026-{updated}T00:00:00Z', 0)"
        ));
    };
    insert("a", "03-02");
    insert("c", "03-01");
    fixture.execute(&format!(
        "UPDATE spending_activity_payees SET subscription_id = 'c' WHERE activity_id = '{paid}'"
    ));
    let payments = |overview: SubscriptionsOverview| {
        assert!(overview.proposals.is_empty(), "{:?}", overview.proposals);
        overview
            .subscriptions
            .into_iter()
            .map(|view| {
                let ids: Vec<_> = view.payments.into_iter().map(|p| p.activity_id).collect();
                (view.subscription.id, ids)
            })
            .collect::<Vec<_>>()
    };
    let kept = vec![("a".to_string(), vec![paid.clone()])];
    assert_eq!(payments(fixture.overview_on("2026-03-10").await), kept);

    assert_eq!(fixture.service.merge_duplicates("c").await.unwrap(), "a");
    let moved = fixture.sent_of(SyncEntity::SpendingActivityPayee);
    assert_eq!(moved.len(), 1);
    assert_eq!(
        (moved[0].1.as_str(), &moved[0].2["subscription_id"]),
        (paid.as_str(), &"a".into())
    );
    assert_eq!(payments(fixture.overview_on("2026-03-10").await), kept);
}

/// A missing payment is not claimed to be unpaid: either none was found, or
/// the account has nothing from that day yet. Only an active subscription
/// with a payment says so.
#[tokio::test]
async fn a_missing_payment_says_whether_the_account_was_imported() {
    let fixture = Fixture::new().await;
    fixture.pay_monthly("netflix", &["2026-01", "2026-02", "2026-03"]);
    fixture
        .saved("netflix", "EUR", "10", Cadence::Monthly)
        .await;
    fixture
        .saved("employer", "EUR", "10", Cadence::Monthly)
        .await;
    let late = async |day: &str| {
        let overview = fixture.overview_on(day).await;
        let view = |payee: &str| {
            let mut views = overview.subscriptions.iter();
            views.find(|view| view.payee.id == payee).unwrap().clone()
        };
        assert_eq!(view("employer").late, None, "there is no history");
        let view = view("netflix");
        let late = view.late.map(|l| (l.expected_date.to_string(), l.imported));
        (late, view.next_date.unwrap().to_string())
    };
    assert_eq!(late("2026-04-16").await, (None, "2026-04-05".into()));
    // Nothing was imported since March. Another account does not matter.
    fixture.pay("savings", "WITHDRAWAL", "employer", "2026-04-15", "5");
    let april = |imported| Some(("2026-04-05".to_string(), imported));
    assert_eq!(
        late("2026-04-17").await,
        (april(false), "2026-05-05".into())
    );
    assert_eq!(
        late("2026-06-01").await,
        (april(false), "2026-06-05".into())
    );

    fixture.pay("checking", "WITHDRAWAL", "employer", "2026-04-05", "5");
    assert_eq!(late("2026-04-17").await, (april(true), "2026-05-05".into()));
    fixture.pay_monthly("netflix", &["2026-04"]);
    assert_eq!(late("2026-04-17").await, (None, "2026-05-05".into()));
}

/// Undoing a payee suggestion takes the payee off its payments. Those kept with
/// a subscription still pay it, so it is late when the next one is missing.
#[tokio::test]
async fn a_payment_kept_with_a_subscription_pays_it_without_its_payee() {
    let fixture = Fixture::new().await;
    fixture.pay_monthly("netflix", &["2026-01", "2026-02", "2026-03"]);
    let id = fixture
        .service
        .decide(decision(
            &fixture.proposal().await,
            SubscriptionStatus::Active,
        ))
        .await
        .unwrap()
        .id;
    fixture.execute(&format!(
        "UPDATE spending_activity_payees SET payee_id = NULL, source = 'import', \
         subscription_id = '{id}'"
    ));

    let overview = fixture.overview_on("2026-04-17").await;
    assert!(overview.proposals.is_empty(), "{:?}", overview.proposals);
    let view = &overview.subscriptions[0];
    assert_eq!(view.payments.len(), 3);
    let late = view
        .late
        .as_ref()
        .map(|late| late.expected_date.to_string());
    assert_eq!(late.as_deref(), Some("2026-04-05"));
}

/// Two payments of another amount offer it, and it is saved only on request.
#[tokio::test]
async fn a_new_price_is_offered_and_kept_with_its_subscription() {
    let fixture = Fixture::new().await;
    fixture.pay_monthly("netflix", &["2025-12", "2026-01", "2026-02"]);
    let id = fixture
        .saved("netflix", "EUR", "10", Cadence::Monthly)
        .await;
    let pay = |day| fixture.pay("checking", "WITHDRAWAL", "netflix", day, "13");
    let paid = |view: &SubscriptionView| -> Vec<String> {
        let month = |payment: &SeriesPayment| payment.date.format("%m").to_string();
        view.payments.iter().map(month).collect()
    };
    pay("2026-03-05");
    let overview = fixture.overview().await;
    assert_eq!(overview.subscriptions[0].new_amount, None);
    assert_eq!(
        paid(&overview.subscriptions[0]),
        ["12", "01", "02"],
        "one of another amount can be anything"
    );
    pay("2026-04-05");
    let overview = fixture.overview().await;
    let view = &overview.subscriptions[0];
    assert_eq!(view.new_amount, Some(amount("13")));
    assert_eq!(view.subscription.expected_amount, amount("10"));
    assert_eq!(view.late, None, "it was paid");
    assert_eq!(paid(view), ["12", "01", "02", "03", "04"]);
    // While the new price is offered, every figure is of it.
    assert_eq!(view.amount(), amount("13"));
    assert_eq!(view.yearly_amount, amount("156"));
    assert_eq!(overview.totals[0].by_currency[0].monthly, amount("13"));

    let patch = UpdateSubscription {
        expected_amount: Some(amount("13")),
        ..Default::default()
    };
    fixture.service.update(&id, patch, "UTC").await.unwrap();
    let overview = fixture.overview().await;
    assert_eq!(overview.subscriptions[0].new_amount, None);
    assert!(overview.proposals.is_empty());
    assert_eq!(
        paid(&overview.subscriptions[0]),
        ["12", "01", "02", "03", "04"],
        "those at the old price stay"
    );
}

/// An amount set by hand may never be paid. Two payments after that offer the
/// one that is, by the user's day.
#[tokio::test]
async fn a_new_price_is_offered_when_the_saved_one_was_never_paid() {
    let fixture = Fixture::new().await;
    fixture
        .saved("netflix", "EUR", "20", Cadence::Monthly)
        .await;
    fixture.pay_monthly("netflix", &["2026-01", "2026-02", "2026-03", "2026-04"]);
    for (changed, expected) in [
        ("2026-02-20T12:00:00Z", Some(amount("10"))),
        ("2026-03-05T12:00:00Z", None),
    ] {
        fixture.execute(&format!(
            "UPDATE spending_subscriptions SET updated_at = '{changed}'"
        ));
        let overview = fixture.overview().await;
        assert!(overview.proposals.is_empty());
        let view = &overview.subscriptions[0];
        assert_eq!(view.new_amount, expected, "{changed}");
        assert_eq!(view.last_payment.is_some(), expected.is_some());
    }
}

/// The run rate is per direction and month. One figure is given only when
/// every currency can be converted on the day, else each currency's own.
#[tokio::test]
async fn totals_are_converted_only_when_every_one_can_be() {
    let fixture = Fixture::new().await;
    fixture.fx.initialize().unwrap();
    fixture.saved("netflix", "EUR", "12", Cadence::Yearly).await;
    fixture
        .saved("netflix", "EUR", "3", Cadence::Quarterly)
        .await;
    fixture.saved("netflix", "EUR", "9", Cadence::Monthly).await;
    fixture
        .saved("netflix", "EUR", "6", Cadence::Biweekly)
        .await;
    let weekly = fixture.saved("netflix", "EUR", "3", Cadence::Weekly).await;
    let overview = fixture.overview().await;
    assert_eq!(overview.currency, "EUR");
    let [total] = &overview.totals[..] else {
        panic!("{:?}", overview.totals);
    };
    // 1 + 1 + 9 + 6 * 26 / 12 + 3 * 52 / 12.
    assert_eq!(total.monthly, Some(amount("37")));
    assert_eq!(total.yearly, Some(amount("444")));
    assert_eq!((total.count, total.without_rate), (5, 0));

    let usd = fixture
        .saved("netflix", "USD", "10", Cadence::Monthly)
        .await;
    let mut salary = NewSubscription {
        payee_id: "employer".into(),
        direction: PaymentDirection::Inflow,
        currency: "EUR".into(),
        cadence: Cadence::Monthly,
        anchor_date: "2026-01-28".parse().unwrap(),
        expected_amount: amount("3000"),
        status: SubscriptionStatus::Active,
        activity_ids: Vec::new(),
        varies: false,
    };
    salary.currency = " EUR ".into();
    fixture.service.decide(salary).await.unwrap();
    let totals = fixture.overview().await.totals;
    assert_eq!(totals.len(), 2);
    assert_eq!(totals[0].direction, PaymentDirection::Outflow);
    assert_eq!((totals[0].monthly, totals[0].yearly), (None, None));
    assert_eq!((totals[0].count, totals[0].without_rate), (6, 1));
    let native: Vec<_> = totals[0]
        .by_currency
        .iter()
        .map(|rate| (rate.currency.as_str(), rate.monthly, rate.count))
        .collect();
    assert_eq!(native, [("EUR", amount("37"), 5), ("USD", amount("10"), 1)]);
    assert_eq!(totals[1].monthly, Some(amount("3000")));

    // Paused ones do not count, so the rest can be converted again.
    for id in [usd, weekly] {
        let patch = UpdateSubscription {
            status: Some(SubscriptionStatus::Paused),
            ..Default::default()
        };
        fixture.service.update(&id, patch, "UTC").await.unwrap();
    }
    let totals = fixture.overview().await.totals;
    assert_eq!(totals[0].monthly, Some(amount("24")));
}

/// The stored form reads back as it was, so a device and its peers agree.
#[tokio::test]
async fn a_subscription_reads_back_as_saved() {
    let fixture = Fixture::new().await;
    for (cadence, amount) in Cadence::ALL.into_iter().zip(["1", "2", "3", "4", "5.25"]) {
        fixture.saved("netflix", "EUR", amount, cadence).await;
    }
    let stored: Vec<Subscription> = fixture.repo.list().await.unwrap();
    let found = |cadence| stored.iter().find(|s| s.cadence == cadence).unwrap();
    for cadence in Cadence::ALL {
        assert_eq!(found(cadence).anchor_date.to_string(), "2026-01-05");
        assert_eq!(found(cadence).status, SubscriptionStatus::Active);
        assert_eq!(found(cadence).created_at, found(cadence).updated_at);
    }
    assert_eq!(found(Cadence::Yearly).expected_amount, amount("5.25"));
}

/// A purchase near the due date is not the payment, at any amount. Another
/// amount counts once two payments agree on it, and one after that does not
/// take it back.
#[tokio::test]
async fn one_payment_of_another_amount_is_not_the_expected_one() {
    let fixture = Fixture::new().await;
    fixture.pay_monthly("netflix", &["2025-11", "2025-12", "2026-01"]);
    fixture
        .saved("netflix", "EUR", "10", Cadence::Monthly)
        .await;
    let pay = |day, amount| fixture.pay("checking", "WITHDRAWAL", "netflix", day, amount);
    let shown = async |day: &str| {
        let view = fixture.overview_on(day).await.subscriptions.remove(0);
        (
            view.last_payment.unwrap().date.to_string(),
            view.next_date.unwrap().to_string(),
            view.late.map(|late| late.expected_date.to_string()),
            view.new_amount,
        )
    };

    pay("2026-02-04", "250");
    let paid = |last: &str, next: &str| (last.to_string(), next.to_string());
    let (last, next, late, new) = shown("2026-02-06").await;
    assert_eq!((last, next), paid("2026-01-05", "2026-02-05"));
    assert_eq!((late, new), (None, None));
    let (_, _, late, _) = shown("2026-02-20").await;
    assert_eq!(late.as_deref(), Some("2026-02-05"));

    pay("2026-03-05", "13");
    pay("2026-04-05", "13");
    let (last, next, late, new) = shown("2026-04-10").await;
    assert_eq!((last, next), paid("2026-04-05", "2026-05-05"));
    assert_eq!((late, new), (None, Some(amount("13"))));

    pay("2026-05-04", "99");
    let (last, next, late, new) = shown("2026-05-06").await;
    assert_eq!((last, next), paid("2026-04-05", "2026-05-05"));
    assert_eq!((late, new), (None, Some(amount("13"))));
}

/// A category left out of Spending reports is left out here too: its series
/// is neither proposed nor shown or counted, and comes back with it.
#[tokio::test]
async fn a_series_in_an_excluded_category_is_hidden() {
    let fixture = Fixture::new().await;
    fixture.pay_monthly("netflix", &["2026-01", "2026-02", "2026-03", "2026-04"]);
    fixture.execute(
        "INSERT INTO activity_taxonomy_assignments (id, activity_id, taxonomy_id, category_id, \
         weight, source, created_at, updated_at) SELECT id, id, 'spending_categories', \
         'cat_entertainment', 10000, 'manual', '2026', '2026' FROM activities",
    );
    let exclude = |ids: Vec<String>| {
        fixture.settings.update(SpendingSettingsUpdate {
            enabled: None,
            account_ids: None,
            excluded_income_category_ids: None,
            excluded_category_ids: Some(ids),
        })
    };
    let counts = async || {
        let overview = fixture.overview().await;
        let (saved, totals) = (overview.subscriptions.len(), overview.totals.len());
        (saved, totals, overview.proposals.len())
    };

    let found = fixture.proposal().await;
    exclude(vec!["cat_entertainment".into()]).await.unwrap();
    assert_eq!(counts().await, (0, 0, 0));

    let confirmed = decision(&found, SubscriptionStatus::Active);
    fixture.service.decide(confirmed).await.unwrap();
    assert_eq!(counts().await, (0, 0, 0));
    exclude(vec![]).await.unwrap();
    assert_eq!(counts().await, (1, 1, 0));
}

/// A second plan of the same price, due within the tolerance of a saved one,
/// cannot be told apart from it when saved. It is not proposed, so deciding
/// about it cannot change the saved one.
#[tokio::test]
async fn a_second_plan_that_cannot_be_saved_apart_is_not_proposed() {
    let fixture = Fixture::new().await;
    fixture.pay_monthly(
        "netflix",
        &["2025-12", "2026-01", "2026-02", "2026-03", "2026-04"],
    );
    fixture
        .saved("netflix", "EUR", "10", Cadence::Monthly)
        .await;
    for month in ["2026-02", "2026-03", "2026-04"] {
        let day = format!("{month}-07");
        fixture.pay("checking", "WITHDRAWAL", "netflix", &day, "10");
    }
    let overview = fixture.overview().await;
    assert_eq!(overview.subscriptions.len(), 1);
    assert!(overview.proposals.is_empty(), "{:?}", overview.proposals);

    // Due further from it, it can be.
    for month in ["2026-01", "2026-02", "2026-03"] {
        let day = format!("{month}-20");
        fixture.pay("checking", "WITHDRAWAL", "employer", &day, "10");
    }
    fixture
        .saved("employer", "EUR", "10", Cadence::Monthly)
        .await;
    let proposals = fixture.overview().await.proposals;
    assert_eq!(proposals.len(), 1);
    assert_eq!(proposals[0].anchor_date.to_string(), "2026-01-20");
}

/// Dismissing what was found again under another payee does not say that the
/// saved subscription is over. When the payees are merged, the saved one
/// counts, though the dismissal is newer. There is nothing to merge on
/// request, and a new amount does not bring the dismissed one back.
#[tokio::test]
async fn a_dismissed_duplicate_does_not_hide_a_saved_subscription() {
    use SubscriptionStatus::{Active, Cancelled, Dismissed, Paused};
    for status in [Active, Paused, Cancelled] {
        let fixture = Fixture::new().await;
        fixture.pay_monthly("netflix-2", &["2026-01", "2026-02", "2026-03"]);
        let found = fixture.proposal().await;
        let saved = fixture
            .saved("netflix", "EUR", "10", Cadence::Monthly)
            .await;
        let update = |status, expected_amount| {
            let patch = UpdateSubscription {
                status,
                expected_amount,
                ..Default::default()
            };
            fixture.service.update(&saved, patch, "UTC")
        };
        update(Some(status), None).await.unwrap();
        let dismissed = fixture.service.decide(decision(&found, Dismissed)).await;
        let dismissed = dismissed.unwrap();
        fixture.execute(
            "INSERT INTO spending_payee_merges VALUES ('netflix-2', 'netflix', '2026', '2026')",
        );

        let check = async || {
            let overview = fixture.overview().await;
            let shown: Vec<_> = overview
                .subscriptions
                .iter()
                .map(|view| (view.subscription.id.as_str(), view.subscription.status))
                .collect();
            assert_eq!(shown, [(saved.as_str(), status)]);
            assert!(overview.subscriptions[0].duplicate_ids.is_empty());
            assert_eq!(overview.totals.len(), usize::from(status == Active));
            assert!(overview.proposals.is_empty() && overview.dismissed.is_empty());
        };
        check().await;
        assert_eq!(fixture.stored(), 2, "reading deletes nothing");

        update(None, Some(amount("13"))).await.unwrap();
        check().await;
        assert_eq!(fixture.stored(), 1);
        let sent = fixture.sent();
        let deleted = sent.iter().find(|s| s.0 == op(SyncOperation::Delete));
        assert_eq!(deleted.unwrap().1, dismissed.id);
    }
}

/// A dismissed series is listed apart, the last one first, and in no total.
/// Confirming it there makes it active, with the payments it has.
#[tokio::test]
async fn a_dismissed_series_can_be_confirmed_later() {
    use SubscriptionStatus::{Active, Dismissed};
    let fixture = Fixture::new().await;
    let mut ids = vec![];
    for payee in ["netflix", "employer", "netflix-2"] {
        fixture.pay_monthly(payee, &["2026-01", "2026-02", "2026-03"]);
        let found = fixture.proposal().await;
        let dismissed = fixture.service.decide(decision(&found, Dismissed)).await;
        ids.insert(0, dismissed.unwrap().id);
    }
    let dismissed = |overview: &SubscriptionsOverview| {
        let dismissed = overview.dismissed.iter();
        dismissed
            .map(|view| view.subscription.id.clone())
            .collect::<Vec<_>>()
    };
    let overview = fixture.overview_on("2026-06-01").await;
    assert_eq!(dismissed(&overview), ids);
    assert!(overview.subscriptions.is_empty() && overview.proposals.is_empty());
    assert!(overview.totals.is_empty());
    let view = &overview.dismissed[0];
    let last = view.last_payment.as_ref().unwrap();
    assert_eq!(last.date.to_string(), "2026-03-05");
    assert_eq!((view.next_date, &view.late), (None, &None));

    let patch = UpdateSubscription {
        status: Some(Active),
        ..Default::default()
    };
    let confirmed = ids.remove(1);
    fixture
        .service
        .update(&confirmed, patch, "UTC")
        .await
        .unwrap();
    let overview = fixture.overview().await;
    assert_eq!(dismissed(&overview), ids);
    assert_eq!(overview.subscriptions.len(), 1);
    let view = &overview.subscriptions[0];
    assert_eq!(view.subscription.id, confirmed);
    assert!(view.last_payment.is_some() && view.next_date.is_some());
    assert_eq!(overview.totals[0].count, 1);
    assert_eq!(fixture.stored(), 3);
}

/// A subscription lists the payments that paid it and its yearly cost, and a
/// month says what was paid and what is still expected before it ends.
#[tokio::test]
async fn a_month_says_what_was_paid_and_what_is_left() {
    let fixture = Fixture::new().await;
    fixture.fx.initialize().unwrap();
    fixture.pay_monthly("netflix", &["2026-01", "2026-02", "2026-03", "2026-04"]);
    fixture
        .saved("netflix", "EUR", "10", Cadence::Monthly)
        .await;
    fixture.payee("gym");
    for day in ["2026-01-25", "2026-02-25", "2026-03-25"] {
        fixture.pay("checking", "WITHDRAWAL", "gym", day, "30");
    }
    let gym = NewSubscription {
        payee_id: "gym".into(),
        direction: PaymentDirection::Outflow,
        currency: "EUR".into(),
        cadence: Cadence::Monthly,
        anchor_date: "2026-01-25".parse().unwrap(),
        expected_amount: amount("30"),
        status: SubscriptionStatus::Active,
        activity_ids: Vec::new(),
        varies: false,
    };
    fixture.service.decide(gym).await.unwrap();

    // Its last payment is in a category.
    fixture.execute(
        "INSERT INTO activity_taxonomy_assignments (id, activity_id, taxonomy_id, category_id, \
         weight, source, created_at, updated_at) SELECT id, id, 'spending_categories', \
         'cat_entertainment', 10000, 'manual', '2026', '2026' FROM activities \
         WHERE id LIKE 'netflix-%2026-04-05%'",
    );
    let overview = fixture.overview().await;
    let netflix = overview
        .subscriptions
        .iter()
        .find(|view| view.payee.id == "netflix")
        .unwrap();
    assert_eq!(netflix.category_id.as_deref(), Some("cat_entertainment"));
    assert_eq!(netflix.due_dates.len(), 12);
    assert_eq!(netflix.due_dates[0].to_string(), "2026-04-05");
    let dates: Vec<String> = netflix
        .payments
        .iter()
        .map(|payment| payment.date.to_string())
        .collect();
    assert_eq!(
        dates,
        ["2026-01-05", "2026-02-05", "2026-03-05", "2026-04-05"]
    );
    assert_eq!(netflix.yearly_amount, amount("120"));
    // Netflix was paid on April 5; the gym is due on April 25.
    assert_eq!(
        overview.totals[0].this_month,
        Some(MonthProgress {
            paid: amount("10"),
            left: amount("30"),
        })
    );
}

/// A bill whose amount varies is paid by any amount on a day it is due. No
/// other price is offered for it, and it is not late because of the amount.
#[tokio::test]
async fn a_bill_whose_amount_varies_is_paid_by_any_amount() {
    let fixture = Fixture::new().await;
    let pay = |day, amount| fixture.pay("checking", "WITHDRAWAL", "netflix", day, amount);
    pay("2026-01-05", "80");
    pay("2026-02-06", "131.4");
    pay("2026-03-05", "64");
    pay("2026-04-04", "64.5");
    let id = fixture
        .saved("netflix", "EUR", "80", Cadence::Monthly)
        .await;
    let shown = async || {
        let view = fixture.overview().await.subscriptions.remove(0);
        let days: Vec<String> = view.payments.iter().map(|p| p.date.to_string()).collect();
        (
            days,
            view.next_date.unwrap().to_string(),
            view.late.map(|late| late.expected_date.to_string()),
            view.new_amount,
            view.price_changes.len(),
        )
    };

    // At one amount, February was missed and the last two are a new price.
    let (days, _, _, new, changes) = shown().await;
    assert_eq!(days, ["2026-01-05", "2026-03-05", "2026-04-04"]);
    assert_eq!((new, changes), (Some(amount("64.5")), 1));
    let late = fixture.overview_on("2026-02-20").await.subscriptions[0]
        .late
        .clone();
    assert!(late.is_some(), "131.40 is not the 80 expected");

    let patch = UpdateSubscription {
        varies: Some(true),
        ..Default::default()
    };
    let updated = fixture.service.update(&id, patch, "UTC").await.unwrap();
    assert!(updated.varies);
    assert_eq!(fixture.sent().last().unwrap().2["varies"], true);
    assert!(fixture.repo.list().await.unwrap()[0].varies);

    let (days, next, late, new, changes) = shown().await;
    assert_eq!(
        days,
        ["2026-01-05", "2026-02-06", "2026-03-05", "2026-04-04"]
    );
    assert_eq!(next, "2026-05-05");
    assert_eq!((late, new, changes), (None, None, 0));
    let late = fixture.overview_on("2026-02-20").await.subscriptions[0]
        .late
        .clone();
    assert_eq!(late, None, "any amount paid February");
    assert!(fixture.overview().await.proposals.is_empty());

    // Off again, as Undo does: the payments it found only while it varied
    // are not kept with it.
    let patch = UpdateSubscription {
        varies: Some(false),
        ..Default::default()
    };
    fixture.service.update(&id, patch, "UTC").await.unwrap();
    let (days, _, _, new, _) = shown().await;
    assert_eq!(days, ["2026-01-05", "2026-03-05", "2026-04-04"]);
    assert_eq!(new, Some(amount("64.5")));

    // Saved as one that varies, as "Make recurring" does.
    let made = NewSubscription {
        payee_id: "employer".into(),
        direction: PaymentDirection::Inflow,
        currency: "EUR".into(),
        cadence: Cadence::Monthly,
        anchor_date: "2026-01-28".parse().unwrap(),
        expected_amount: amount("3000"),
        status: SubscriptionStatus::Active,
        activity_ids: Vec::new(),
        varies: true,
    };
    assert!(fixture.service.decide(made).await.unwrap().varies);
}

/// What is left this month is of this month's days. A payment of last month
/// that is still in its grace days is late, and not added to it.
#[tokio::test]
async fn last_months_open_payment_is_late_and_not_left_this_month() {
    let fixture = Fixture::new().await;
    fixture.fx.initialize().unwrap();
    for day in ["2026-01-28", "2026-02-28"] {
        fixture.pay("checking", "WITHDRAWAL", "netflix", day, "30");
    }
    let rent = NewSubscription {
        payee_id: "netflix".into(),
        direction: PaymentDirection::Outflow,
        currency: "EUR".into(),
        cadence: Cadence::Monthly,
        anchor_date: "2026-01-28".parse().unwrap(),
        expected_amount: amount("30"),
        status: SubscriptionStatus::Active,
        activity_ids: Vec::new(),
        varies: false,
    };
    fixture.service.decide(rent).await.unwrap();
    let shown = async |day: &str| {
        let overview = fixture.overview_on(day).await;
        let view = &overview.subscriptions[0];
        (
            view.next_date.unwrap().to_string(),
            view.late
                .as_ref()
                .map(|late| late.expected_date.to_string()),
            overview.totals[0].this_month.clone().unwrap().left,
        )
    };

    // March 28 is open until April 8. Only April 28 is April's.
    assert_eq!(
        shown("2026-04-03").await,
        ("2026-03-28".into(), Some("2026-03-28".into()), amount("30"))
    );
    // In its own month an open date is not late, and is left to pay.
    assert_eq!(
        shown("2026-03-30").await,
        ("2026-03-28".into(), None, amount("30"))
    );
    // Once its grace days are over it is missed, as before.
    assert_eq!(
        shown("2026-04-09").await,
        ("2026-04-28".into(), Some("2026-03-28".into()), amount("30"))
    );
}

/// Amounts that agree are one price: only a payment that does not agree with
/// the one before it is a price change.
#[tokio::test]
async fn a_price_change_is_a_payment_that_does_not_agree_with_the_one_before() {
    let fixture = Fixture::new().await;
    let pay = |day, amount| fixture.pay("checking", "WITHDRAWAL", "netflix", day, amount);
    pay("2025-11-05", "10");
    pay("2025-12-05", "10.3");
    pay("2026-01-05", "9.9");
    pay("2026-02-05", "13");
    pay("2026-03-05", "13.2");
    fixture
        .saved("netflix", "EUR", "10", Cadence::Monthly)
        .await;
    let view = fixture.overview().await.subscriptions.remove(0);
    assert_eq!(view.payments.len(), 5);
    let changes: Vec<_> = view
        .price_changes
        .iter()
        .map(|change| (change.date.to_string(), change.from, change.to))
        .collect();
    assert_eq!(
        changes,
        [("2026-02-05".to_string(), amount("9.9"), amount("13"))]
    );
}

/// A card autopay confirmed as recurring stops counting once a bank sync
/// links its payments as transfers between the user's accounts: linking
/// pauses it, whether it takes every payment or only the newest, paid after
/// it was confirmed. Another recurring payment keeps counting.
#[tokio::test]
async fn linking_its_payments_as_transfers_pauses_a_recurring_payment() {
    let all = ["2025-12", "2026-01", "2026-02", "2026-03"];
    for linked in [&all[..], &all[3..]] {
        let fixture = Fixture::new().await;
        fixture.pay_monthly("netflix", &all[..3]);
        fixture.pay_monthly("employer", &all[..3]);
        let overview = fixture.overview_on("2026-03-01").await;
        for found in &overview.proposals {
            let mut decided = decision(found, SubscriptionStatus::Active);
            decided.activity_ids = found
                .payments
                .iter()
                .map(|payment| payment.activity_id.clone())
                .collect();
            fixture.service.decide(decided).await.unwrap();
        }
        // Paid after they were confirmed: they count by their payee alone.
        fixture.pay_monthly("netflix", &all[3..]);
        fixture.pay_monthly("employer", &all[3..]);
        let paid = |view: &SubscriptionView| view.payments.len();
        let before = fixture.overview_on("2026-03-20").await;
        assert_eq!(before.subscriptions.iter().map(paid).sum::<usize>(), 8);
        assert_eq!(before.totals[0].count, 2);

        for month in linked {
            let day = format!("{month}-05");
            let out = format!("netflix-WITHDRAWAL-{day}-10");
            let card = fixture.pay("savings", "TRANSFER_IN", "netflix-2", &day, "10");
            fixture.execute(&format!(
                "UPDATE activities SET activity_type = 'TRANSFER_OUT' WHERE id = '{out}'"
            ));
            fixture
                .activities
                .link_transfer_activities(out, card)
                .await
                .unwrap();
        }

        let overview = fixture.overview_on("2026-03-20").await;
        let view = |payee: &str| {
            overview
                .subscriptions
                .iter()
                .find(|view| view.payee.id == payee)
                .unwrap()
        };
        let card = view("netflix");
        assert_eq!(
            card.subscription.status,
            SubscriptionStatus::Paused,
            "{linked:?}"
        );
        assert_eq!(card.late, None, "{linked:?}");
        assert_eq!(card.payments.len(), 4 - linked.len(), "{linked:?}");
        assert_eq!(
            view("employer").subscription.status,
            SubscriptionStatus::Active
        );
        assert_eq!(overview.totals.len(), 1, "{linked:?}");
        assert_eq!(overview.totals[0].count, 1, "only the other one counts");
    }
}

/// Linking a card autopay pauses only the recurring payment its legs paid.
/// The bank that is its payee also takes a monthly fee on the same days and
/// pays a salary into the account the card is paid from: both keep counting,
/// whether the link takes every autopay leg or only the newest.
#[tokio::test]
async fn linking_an_autopay_leaves_the_other_recurring_payments_of_its_payee_alone() {
    let all = ["2025-12", "2026-01", "2026-02", "2026-03"];
    for linked in [&all[..], &all[3..]] {
        let fixture = Fixture::new().await;
        fixture.payee("bank");
        let pay_bank = |months: &[&str]| {
            for month in months {
                let day = format!("{month}-05");
                fixture.pay("checking", "WITHDRAWAL", "bank", &day, "10");
                fixture.pay("checking", "WITHDRAWAL", "bank", &day, "3");
                fixture.pay("checking", "DEPOSIT", "bank", &day, "2000");
            }
        };
        pay_bank(&all[..3]);
        let overview = fixture.overview_on("2026-03-01").await;
        assert_eq!(overview.proposals.len(), 3, "{:?}", overview.proposals);
        for found in &overview.proposals {
            let mut decided = decision(found, SubscriptionStatus::Active);
            decided.activity_ids = found
                .payments
                .iter()
                .map(|payment| payment.activity_id.clone())
                .collect();
            fixture.service.decide(decided).await.unwrap();
        }
        // Paid after they were confirmed: they count by their payee alone.
        pay_bank(&all[3..]);

        for month in linked {
            let day = format!("{month}-05");
            let out = format!("bank-WITHDRAWAL-{day}-10");
            let card = fixture.pay("savings", "TRANSFER_IN", "bank", &day, "10");
            fixture.execute(&format!(
                "UPDATE activities SET activity_type = 'TRANSFER_OUT' WHERE id = '{out}'"
            ));
            fixture
                .activities
                .link_transfer_activities(out, card)
                .await
                .unwrap();
        }

        let overview = fixture.overview_on("2026-03-20").await;
        let mut statuses: Vec<_> = overview
            .subscriptions
            .iter()
            .map(|view| {
                let subscription = &view.subscription;
                (
                    subscription.direction,
                    subscription.expected_amount,
                    subscription.status,
                )
            })
            .collect();
        statuses.sort_by_key(|(_, expected, _)| *expected);
        assert_eq!(
            statuses,
            [
                (
                    PaymentDirection::Outflow,
                    amount("3"),
                    SubscriptionStatus::Active
                ),
                (
                    PaymentDirection::Outflow,
                    amount("10"),
                    SubscriptionStatus::Paused
                ),
                (
                    PaymentDirection::Inflow,
                    amount("2000"),
                    SubscriptionStatus::Active
                ),
            ],
            "{linked:?}"
        );
    }
}

/// A bank charge whose amount varies, due a day after the autopay, would
/// also take the autopay's amount. The recurring view gives the payment to
/// the autopay, so linking it pauses only the autopay, whether the leg was
/// kept with it or counts by its amount.
#[tokio::test]
async fn linking_an_autopay_leaves_a_varying_charge_of_its_payee_alone() {
    let all = ["2025-12", "2026-01", "2026-02", "2026-03"];
    for linked in [&all[..], &all[3..]] {
        let fixture = Fixture::new().await;
        fixture.payee("bank");
        let autopay = |months: &[&str]| -> Vec<String> {
            months
                .iter()
                .map(|month| {
                    let day = format!("{month}-05");
                    fixture.pay("checking", "WITHDRAWAL", "bank", &day, "10")
                })
                .collect()
        };
        let charges: Vec<String> = all[..3]
            .iter()
            .zip(["4", "7", "5"])
            .map(|(month, amount)| {
                let day = format!("{month}-06");
                fixture.pay("checking", "WITHDRAWAL", "bank", &day, amount)
            })
            .collect();
        let paid = autopay(&all[..3]);
        let new = |anchor: &str, expected: &str, varies: bool, activity_ids: Vec<String>| {
            NewSubscription {
                payee_id: "bank".into(),
                direction: PaymentDirection::Outflow,
                currency: "EUR".into(),
                cadence: Cadence::Monthly,
                anchor_date: anchor.parse().unwrap(),
                expected_amount: amount(expected),
                status: SubscriptionStatus::Active,
                activity_ids,
                varies,
            }
        };
        let fixed = fixture
            .service
            .decide(new("2025-12-05", "10", false, paid))
            .await
            .unwrap()
            .id;
        let varying = fixture
            .service
            .decide(new("2025-12-06", "5", true, charges))
            .await
            .unwrap()
            .id;
        // Paid after they were confirmed: it counts by its amount alone.
        autopay(&all[3..]);

        for month in linked {
            let day = format!("{month}-05");
            let out = format!("bank-WITHDRAWAL-{day}-10");
            let card = fixture.pay("savings", "TRANSFER_IN", "bank-2", &day, "10");
            fixture.execute(&format!(
                "UPDATE activities SET activity_type = 'TRANSFER_OUT' WHERE id = '{out}'"
            ));
            fixture
                .activities
                .link_transfer_activities(out, card)
                .await
                .unwrap();
        }

        let overview = fixture.overview_on("2026-03-20").await;
        let status = |id: &str| {
            overview
                .subscriptions
                .iter()
                .find(|view| view.subscription.id == id)
                .map(|view| view.subscription.status)
        };
        assert_eq!(
            status(&fixed),
            Some(SubscriptionStatus::Paused),
            "{linked:?}"
        );
        assert_eq!(
            status(&varying),
            Some(SubscriptionStatus::Active),
            "{linked:?}"
        );
    }
}

/// A payment kept with a duplicate counts for the one the view shows, so
/// linking it as a transfer pauses that one, whatever the duplicate's status.
#[tokio::test]
async fn linking_a_payment_kept_with_a_duplicate_pauses_the_one_shown() {
    for duplicate in ["paused", "dismissed"] {
        let fixture = Fixture::new().await;
        let day = "2026-03-05";
        let paid = fixture.pay("checking", "WITHDRAWAL", "netflix", day, "20");
        let insert = |id: &str, status: &str, updated: &str| {
            fixture.execute(&format!(
                "INSERT INTO spending_subscriptions VALUES ('{id}', 'netflix', 'outflow', \
                 'EUR', 'monthly', '2026-01-05', '20', '{status}', '2026-01-01T00:00:00Z', \
                 '2026-{updated}T00:00:00Z', 0)"
            ));
        };
        insert("a", "active", "03-02");
        insert("c", duplicate, "03-01");
        fixture.execute(&format!(
            "UPDATE spending_activity_payees SET subscription_id = 'c' \
             WHERE activity_id = '{paid}'"
        ));
        let card = fixture.pay("savings", "TRANSFER_IN", "netflix-2", day, "20");
        fixture.execute(&format!(
            "UPDATE activities SET activity_type = 'TRANSFER_OUT' WHERE id = '{paid}'"
        ));
        fixture
            .activities
            .link_transfer_activities(paid, card)
            .await
            .unwrap();

        let overview = fixture.overview_on("2026-03-20").await;
        let shown = overview
            .subscriptions
            .iter()
            .find(|view| view.subscription.id == "a")
            .map(|view| view.subscription.status);
        assert_eq!(shown, Some(SubscriptionStatus::Paused), "{duplicate}");
    }
}

/// A varying charge of an autopay's payee can be paid the autopay's amount a
/// day after it. The autopay's month already has its payment, so the view
/// counts that one for the varying charge, and linking it as a transfer
/// pauses the varying charge, not the autopay.
#[tokio::test]
async fn linking_the_payment_a_varying_charge_counted_pauses_that_charge() {
    let fixture = Fixture::new().await;
    fixture.payee("bank");
    let months = ["2025-12", "2026-01", "2026-02"];
    let pay = |months: &[&str], day: &str, amounts: &[&str]| -> Vec<String> {
        months
            .iter()
            .zip(amounts)
            .map(|(month, paid)| {
                let date = format!("{month}-{day}");
                fixture.pay("checking", "WITHDRAWAL", "bank", &date, paid)
            })
            .collect()
    };
    let new =
        |anchor: &str, expected: &str, varies: bool, activity_ids: Vec<String>| NewSubscription {
            payee_id: "bank".into(),
            direction: PaymentDirection::Outflow,
            currency: "EUR".into(),
            cadence: Cadence::Monthly,
            anchor_date: anchor.parse().unwrap(),
            expected_amount: amount(expected),
            status: SubscriptionStatus::Active,
            activity_ids,
            varies,
        };
    let fixed_paid = pay(&months, "05", &["10", "10", "10"]);
    let varying_paid = pay(&months, "06", &["4", "7", "5"]);
    let fixed = fixture
        .service
        .decide(new("2025-12-05", "10", false, fixed_paid))
        .await
        .unwrap()
        .id;
    let varying = fixture
        .service
        .decide(new("2025-12-06", "5", true, varying_paid))
        .await
        .unwrap()
        .id;
    // Paid after they were confirmed: they count by their amount and day.
    pay(&["2026-03"], "05", &["10"]);
    let out = pay(&["2026-03"], "06", &["10"]).remove(0);
    let card = fixture.pay("savings", "TRANSFER_IN", "bank-2", "2026-03-06", "10");
    fixture.execute(&format!(
        "UPDATE activities SET activity_type = 'TRANSFER_OUT' WHERE id = '{out}'"
    ));
    fixture
        .activities
        .link_transfer_activities(out, card)
        .await
        .unwrap();

    let overview = fixture.overview_on("2026-03-20").await;
    let status = |id: &str| {
        overview
            .subscriptions
            .iter()
            .find(|view| view.subscription.id == id)
            .map(|view| view.subscription.status)
    };
    assert_eq!(status(&fixed), Some(SubscriptionStatus::Active));
    assert_eq!(status(&varying), Some(SubscriptionStatus::Paused));
}
