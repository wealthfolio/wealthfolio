#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]
//! Local writes of payees: what they check, what they leave alone and what
//! they send to the other devices.

mod common;

use std::sync::Arc;

use diesel::connection::SimpleConnection;
use diesel::prelude::*;
use wealthfolio_core::sync::{SyncEntity, SyncOperation};
use wealthfolio_spending::payees::{
    ActivityPayee, NewPayee, Payee, PayeeRepositoryTrait, PayeeService, UpdatePayee,
};
use wealthfolio_storage_sqlite::db::{self, get_connection};
use wealthfolio_storage_sqlite::schema::{spending_activity_payees, spending_payees};
use wealthfolio_storage_sqlite::spending::payees::PayeeRepository;
use wealthfolio_storage_sqlite::sync::app_sync::AppSyncRepository;

/// Imported, with a bank name and no payee yet.
const IMPORTED: &str = "act-imported";
/// No payee row at all.
const PLAIN: &str = "act-plain";
/// Its per-activity rows do not sync.
const BROKER: &str = "act-broker";

struct Db {
    pool: Arc<db::DbPool>,
    repo: Arc<PayeeRepository>,
    service: PayeeService,
    sync: AppSyncRepository,
    _dir: common::TestDir,
}

impl Db {
    fn new() -> Self {
        let dir = common::TestDir::new();
        let access = db::DbAccess::plaintext(dir.path().join("app.db").to_str().unwrap());
        access.prepare().unwrap();
        access.run_migrations().unwrap();
        let pool = access.create_pool().unwrap();
        let (writer, _task) = db::write_actor::spawn_writer_with_sync_state(
            (*pool).clone(),
            Arc::new(|| {}),
            Arc::default(),
        )
        .unwrap();
        let activity = |id: &str, source: &str, record: &str| {
            format!(
                "INSERT INTO activities (id, account_id, activity_type, status, activity_date, \
                 amount, currency, source_system, source_record_id, is_user_modified, \
                 needs_review, created_at, updated_at) VALUES ('{id}', 'acc', 'WITHDRAWAL', \
                 'POSTED', '2026-03-10T00:00:00Z', '4.5', 'USD', '{source}', {record}, 0, 0, \
                 '2026-03-10T00:00:00Z', '2026-03-10T00:00:00Z');"
            )
        };
        get_connection(&pool)
            .unwrap()
            .batch_execute(&format!(
                "INSERT INTO accounts (id, name, account_type, currency, is_default, is_active, \
                 created_at, updated_at, is_archived, tracking_mode) \
                 VALUES ('acc', 'Checking', 'CASH', 'USD', 0, 1, '2026-01-01 00:00:00', \
                 '2026-01-01 00:00:00', 0, 'TRANSACTIONS'); {} {} {} \
                 INSERT INTO spending_activity_payees VALUES ('{IMPORTED}', NULL, 'CAFE*3021', \
                 'import', '2026-03-10', '2026-03-10');",
                activity(IMPORTED, "CSV", "NULL"),
                activity(PLAIN, "MANUAL", "NULL"),
                activity(BROKER, "SNAPTRADE", "'provider-1'"),
            ))
            .unwrap();
        let repo = Arc::new(PayeeRepository::new(pool.clone(), writer.clone()));
        Self {
            service: PayeeService::new(repo.clone()),
            sync: AppSyncRepository::new(pool.clone(), writer),
            pool,
            repo,
            _dir: dir,
        }
    }

    async fn create(&self, name: &str) -> Payee {
        self.service
            .find_or_create(NewPayee {
                name: name.to_string(),
                ..NewPayee::default()
            })
            .await
            .unwrap()
    }

    async fn rename(&self, id: &str, name: &str) -> anyhow::Result<Payee> {
        self.service
            .update(
                id,
                UpdatePayee {
                    name: Some(name.to_string()),
                    ..UpdatePayee::default()
                },
            )
            .await
    }

    async fn link(&self, activity_id: &str) -> Option<ActivityPayee> {
        self.repo
            .links_for_activities(&[activity_id.to_string()])
            .await
            .unwrap()
            .remove(activity_id)
    }

    fn sent(&self) -> Vec<(SyncEntity, String, SyncOperation, serde_json::Value)> {
        self.sync
            .list_pending_outbox(1_000)
            .unwrap()
            .into_iter()
            .map(|event| {
                (
                    event.entity,
                    event.entity_id,
                    event.op,
                    serde_json::from_str(&event.payload).unwrap(),
                )
            })
            .collect()
    }

    fn payee_count(&self) -> i64 {
        spending_payees::table
            .count()
            .get_result(&mut get_connection(&self.pool).unwrap())
            .unwrap()
    }
}

#[tokio::test]
async fn no_payee_exists_until_one_is_created_and_a_name_is_reused() {
    let db = Db::new();
    assert_eq!(db.payee_count(), 0, "no brand is seeded");

    let cafe = db.create("  Cafe   Nero ").await;
    assert_eq!(cafe.name, "Cafe   Nero", "only the ends are trimmed");
    assert_eq!(db.create("CAFE NERO").await.id, cafe.id);
    assert_eq!(db.payee_count(), 1);
    assert!(db
        .service
        .find_or_create(NewPayee::default())
        .await
        .is_err());

    let roaster = db.create("Roaster").await;
    db.service.merge(&cafe.id, &roaster.id).await.unwrap();
    assert_eq!(
        db.create("cafe nero").await.id,
        roaster.id,
        "a merged payee's name gives the payee it was merged into"
    );
}

#[tokio::test]
async fn a_brand_is_matched_once_and_then_belongs_to_the_user() {
    let db = Db::new();
    let netflix = db.create("NETFLIX").await;
    assert_eq!(netflix.brand_key.as_deref(), Some("netflix"));
    assert_eq!(db.create("NETFLIX.COM 866-579").await.brand_key, None);

    let renamed = db.rename(&netflix.id, "Family streaming").await.unwrap();
    assert_eq!(renamed.brand_key.as_deref(), Some("netflix"));

    let patch = |brand_key: Option<&str>| UpdatePayee {
        brand_key: Some(brand_key.map(str::to_string)),
        ..UpdatePayee::default()
    };
    let cleared = db.service.update(&netflix.id, patch(None)).await.unwrap();
    assert_eq!(cleared.brand_key, None);
    assert_eq!(
        db.sent().last().unwrap().3.get("brand_key"),
        Some(&serde_json::Value::Null),
        "a cleared field is sent as null"
    );
    let back = db.rename(&netflix.id, "Netflix").await.unwrap();
    assert_eq!(back.brand_key, None, "a rename never matches again");
    assert!(db
        .service
        .update(&netflix.id, patch(Some("not-a-brand")))
        .await
        .is_err());
}

#[tokio::test]
async fn a_rename_cannot_take_a_shown_payees_name() {
    let db = Db::new();
    let cafe = db.create("Cafe").await;
    let roaster = db.create("Roaster").await;
    assert!(db.rename(&cafe.id, "ROASTER").await.is_err());
    db.rename(&cafe.id, "CAFÉ").await.unwrap();
    db.rename(&cafe.id, "Café").await.unwrap();

    let bakery = db.create("Bakery").await;
    db.service.merge(&roaster.id, &bakery.id).await.unwrap();
    db.rename(&cafe.id, "Roaster")
        .await
        .expect("a merged payee's name is free");
}

#[tokio::test]
async fn a_merge_adds_a_redirect_and_rewrites_nothing() {
    let db = Db::new();
    let (cafe, roaster, bakery) = (
        db.create("Cafe").await,
        db.create("Roaster").await,
        db.create("Bakery").await,
    );
    db.repo
        .set_manual(&[PLAIN.to_string()], Some(cafe.id.clone()))
        .await
        .unwrap();
    let before = db.sent().len();

    db.service.merge(&cafe.id, &roaster.id).await.unwrap();
    let sent = db.sent();
    assert_eq!(sent.len(), before + 1);
    assert_eq!(sent.last().unwrap().0, SyncEntity::SpendingPayeeMerge);
    assert_eq!(
        db.link(PLAIN).await.unwrap().payee_id,
        Some(cafe.id.clone())
    );

    for (source, target) in [
        (&roaster.id, &cafe.id),
        (&roaster.id, &roaster.id),
        (&cafe.id, &bakery.id),
    ] {
        assert!(db.service.merge(source, target).await.is_err());
    }
    assert!(db.service.merge(&roaster.id, "missing").await.is_err());
    assert!(db.service.merge("missing", &roaster.id).await.is_err());

    db.service.merge(&bakery.id, &cafe.id).await.unwrap();
    let directory = db.service.directory().await.unwrap();
    for id in [&cafe.id, &bakery.id] {
        assert_eq!(directory.canonical_id(id), Some(roaster.id.as_str()));
    }
    assert_eq!(
        db.sent().last().unwrap().3["target_id"],
        roaster.id.as_str(),
        "a merge stores the payee its target is shown as"
    );

    db.repo
        .set_manual(&[BROKER.to_string()], Some(cafe.id.clone()))
        .await
        .unwrap();
    assert_eq!(
        db.link(BROKER).await.unwrap().payee_id,
        Some(roaster.id.clone()),
        "so does a new assignment"
    );
}

#[tokio::test]
async fn deleting_a_payee_deletes_its_merge_group_and_nothing_else() {
    let db = Db::new();
    let (cafe, roaster, other) = (
        db.create("Cafe").await,
        db.create("Roaster").await,
        db.create("Other").await,
    );
    db.repo
        .set_manual(&[IMPORTED.to_string()], Some(cafe.id.clone()))
        .await
        .unwrap();
    db.service.merge(&cafe.id, &roaster.id).await.unwrap();
    assert!(
        db.service.delete(&cafe.id).await.is_err(),
        "a merged payee is not deleted on its own"
    );
    let before = db.sent().len();

    db.service.delete(&roaster.id).await.unwrap();

    let mut deleted: Vec<_> = db.sent()[before..]
        .iter()
        .map(|(entity, id, op, _)| (*entity, id.clone(), *op))
        .collect();
    deleted.sort_by(|a, b| a.1.cmp(&b.1));
    let mut expected = [&cafe.id, &roaster.id]
        .map(|id| (SyncEntity::SpendingPayee, id.clone(), SyncOperation::Delete));
    expected.sort_by(|a, b| a.1.cmp(&b.1));
    assert_eq!(
        deleted, expected,
        "the payees' tombstones and no other event"
    );

    let link = db.link(IMPORTED).await.unwrap();
    assert_eq!(link.payee_id.as_deref(), Some(cafe.id.as_str()));
    assert_eq!(link.imported_name.as_deref(), Some("CAFE*3021"));
    let directory = db.service.directory().await.unwrap();
    assert!(directory.get(&cafe.id).is_none());
    assert!(directory.get(&other.id).is_some());
}

#[tokio::test]
async fn setting_clearing_and_resuming_keep_the_imported_name() {
    let db = Db::new();
    let cafe = db.create("Cafe").await;
    let both = [IMPORTED.to_string(), PLAIN.to_string()];
    let state = |link: &ActivityPayee| {
        (
            link.payee_id.clone(),
            link.imported_name.clone(),
            link.source.clone(),
        )
    };
    let name = Some("CAFE*3021".to_string());

    db.repo
        .set_manual(&both, Some(cafe.id.clone()))
        .await
        .unwrap();
    let set = Some(cafe.id.clone());
    assert_eq!(
        state(&db.link(IMPORTED).await.unwrap()),
        (set.clone(), name.clone(), "manual".into())
    );
    assert_eq!(
        state(&db.link(PLAIN).await.unwrap()),
        (set, None, "manual".into())
    );

    db.repo.set_manual(&both, None).await.unwrap();
    assert_eq!(
        state(&db.link(IMPORTED).await.unwrap()),
        (None, name.clone(), "manual".into())
    );
    assert_eq!(
        state(&db.link(PLAIN).await.unwrap()),
        (None, None, "manual".into())
    );

    db.repo.resume_automatic(&both).await.unwrap();
    assert_eq!(
        state(&db.link(IMPORTED).await.unwrap()),
        (None, name, "import".into())
    );
    assert!(db.link(PLAIN).await.is_none());
    let last = db.sent().pop().unwrap();
    assert_eq!(
        (last.0, last.1.as_str(), last.2),
        (
            SyncEntity::SpendingActivityPayee,
            PLAIN,
            SyncOperation::Delete
        )
    );

    let before = db.sent().len();
    db.repo
        .resume_automatic(&[PLAIN.to_string()])
        .await
        .unwrap();
    assert_eq!(db.sent().len(), before, "nothing to delete, nothing sent");
}

/// The payee is checked when the write commits, not when it was picked.
#[tokio::test]
async fn a_payee_deleted_before_the_write_is_rejected_for_the_whole_batch() {
    let db = Db::new();
    let cafe = db.create("Cafe").await;
    db.service.delete(&cafe.id).await.unwrap();

    let batch = [IMPORTED.to_string(), PLAIN.to_string()];
    assert!(db
        .repo
        .set_manual(&batch, Some(cafe.id.clone()))
        .await
        .is_err());
    assert_eq!(db.link(IMPORTED).await.unwrap().source, "import");
    assert!(db.link(PLAIN).await.is_none());
    assert!(db.rename(&cafe.id, "Cafe Nero").await.is_err());
    assert_eq!(db.payee_count(), 0, "a rename does not bring it back");
}

#[tokio::test]
async fn a_broker_rows_payee_stays_on_this_device() {
    let db = Db::new();
    let cafe = db.create("Cafe").await;
    let before = db.sent().len();
    let broker = [BROKER.to_string()];
    db.repo
        .set_manual(&broker, Some(cafe.id.clone()))
        .await
        .unwrap();
    assert!(db.link(BROKER).await.is_some());
    db.repo.resume_automatic(&broker).await.unwrap();
    let rows: i64 = spending_activity_payees::table
        .filter(spending_activity_payees::activity_id.eq(BROKER))
        .count()
        .get_result(&mut get_connection(&db.pool).unwrap())
        .unwrap();
    assert_eq!(rows, 0);
    assert_eq!(db.sent().len(), before);
}
