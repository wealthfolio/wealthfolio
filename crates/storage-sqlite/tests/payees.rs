#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]
//! Local writes of payees: what they check, what they leave alone and what
//! they send to the other devices.

mod common;

use std::sync::Arc;

use diesel::connection::SimpleConnection;
use diesel::prelude::*;
use wealthfolio_core::sync::{SyncEntity, SyncOperation};
use wealthfolio_spending::payees::{
    ActivityPayee, AutomaticPayee, AutomaticPayeeAssignment, NewPayee, Payee, PayeeHistory,
    PayeeRepositoryTrait, PayeeService, UpdatePayee,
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

    fn execute(&self, sql: &str) {
        get_connection(&self.pool)
            .unwrap()
            .batch_execute(sql)
            .unwrap();
    }

    async fn assign(&self, activity_id: &str, payee: AutomaticPayee, overwrite: bool) {
        let assignment = AutomaticPayeeAssignment {
            activity_id: activity_id.to_string(),
            payee,
        };
        self.repo
            .assign_automatic(vec![assignment], overwrite)
            .await
            .unwrap();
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

fn named(name: &str) -> AutomaticPayee {
    AutomaticPayee::Named(name.to_string())
}

/// One payee is created for all rows with a name, with its brand, and an
/// existing one is used; the imported name stays, and each write is sent.
#[tokio::test]
async fn an_imported_name_finds_or_creates_its_payee() {
    let db = Db::new();
    let assignments = [IMPORTED, PLAIN, BROKER, "no-such-activity"]
        .into_iter()
        .zip(["NETFLIX", " netflix ", "Netflix", "Other"])
        .map(|(activity_id, name)| AutomaticPayeeAssignment {
            activity_id: activity_id.to_string(),
            payee: named(name),
        })
        .collect();
    db.repo.assign_automatic(assignments, false).await.unwrap();

    assert_eq!(db.payee_count(), 1, "an activity that is gone makes none");
    let payee = db.create("Netflix").await;
    assert_eq!(payee.name, "NETFLIX");
    assert_eq!(payee.brand_key.as_deref(), Some("netflix"));
    for id in [IMPORTED, PLAIN, BROKER] {
        let link = db.link(id).await.unwrap();
        assert_eq!(link.payee_id.as_deref(), Some(payee.id.as_str()));
        assert_eq!(link.source, "import");
    }
    let imported = db.link(IMPORTED).await.unwrap();
    assert_eq!(imported.imported_name.as_deref(), Some("CAFE*3021"));
    let sent: Vec<_> = db
        .sent()
        .into_iter()
        .map(|(entity, id, ..)| (entity, id))
        .collect();
    assert_eq!(
        sent,
        [
            (SyncEntity::SpendingPayee, payee.id),
            (SyncEntity::SpendingActivityPayee, IMPORTED.to_string()),
            (SyncEntity::SpendingActivityPayee, PLAIN.to_string()),
        ]
    );
}

/// Synced payees can share a name: the one with the smallest ID is used.
#[tokio::test]
async fn the_smallest_id_is_used_when_payees_share_a_name() {
    let db = Db::new();
    db.execute(
        "INSERT INTO spending_payees (id, name, normalized_name, created_at, updated_at) VALUES \
         ('p-2', 'Cafe', 'cafe', '2026', '2026'), ('p-1', 'CAFE', 'cafe', '2026', '2026')",
    );
    db.assign(PLAIN, named("Cafe"), false).await;
    let link = db.link(PLAIN).await.unwrap();
    assert_eq!(link.payee_id.as_deref(), Some("p-1"));
}

/// A user's choice made after a run planned its writes wins in both modes, as
/// does a deleted payee; one a rule or an import set changes only when the run
/// overwrites. A payee deleted since the plan is skipped, and the rest of the
/// run is written.
#[tokio::test]
async fn automatic_writes_check_the_row_and_the_payee_when_they_commit() {
    for overwrite in [false, true] {
        let db = Db::new();
        let chosen = db.create("Chosen").await.id;
        let found = db.create("Found").await.id;
        let gone = db.create("Gone").await.id;
        let rule = |id: &str| AutomaticPayee::Rule(id.to_string());

        for choice in [Some(chosen.clone()), None] {
            let row = [IMPORTED.to_string()];
            db.repo.set_manual(&row, choice).await.unwrap();
            let before = db.link(IMPORTED).await;
            db.assign(IMPORTED, rule(&found), overwrite).await;
            assert_eq!(db.link(IMPORTED).await, before);
        }

        db.assign(PLAIN, rule(&found), overwrite).await;
        assert_eq!(db.link(PLAIN).await.unwrap().source, "rule");
        db.assign(PLAIN, AutomaticPayee::History(chosen.clone()), overwrite)
            .await;
        let expected = if overwrite {
            (chosen, "import")
        } else {
            (found.clone(), "rule")
        };
        let link = db.link(PLAIN).await.unwrap();
        assert_eq!((link.payee_id.unwrap(), link.source.as_str()), expected);

        db.assign(BROKER, rule(&gone), overwrite).await;
        db.service.delete(&gone).await.unwrap();
        db.assign(BROKER, rule(&found), overwrite).await;
        let link = db.link(BROKER).await.unwrap();
        assert_eq!(
            link.payee_id.as_deref(),
            Some(gone.as_str()),
            "stays deleted"
        );

        let reset = [IMPORTED.to_string(), PLAIN.to_string()];
        db.repo.resume_automatic(&reset).await.unwrap();
        let batch = [(IMPORTED, rule(&gone)), (PLAIN, rule(&found))]
            .map(|(id, payee)| AutomaticPayeeAssignment {
                activity_id: id.to_string(),
                payee,
            })
            .to_vec();
        db.repo.assign_automatic(batch, overwrite).await.unwrap();
        assert_eq!(db.link(IMPORTED).await.unwrap().payee_id, None);
        assert_eq!(db.link(PLAIN).await.unwrap().payee_id, Some(found));
    }
}

/// An overwriting run after a merge keeps the links that name the merged
/// payee, so if the payee it was merged into is deleted elsewhere, the merged
/// one stands alone again with its transactions. New links name the payee
/// that is shown.
#[tokio::test]
async fn a_run_after_a_merge_does_not_rewrite_links_to_the_merged_payee() {
    let db = Db::new();
    let source = db.create("Cafe Old").await.id;
    let target = db.create("Cafe").await.id;
    db.assign(IMPORTED, AutomaticPayee::Rule(source.clone()), false)
        .await;
    db.service.merge(&source, &target).await.unwrap();
    let before = db.sent().len();
    for payee in [
        AutomaticPayee::Rule(source.clone()),
        AutomaticPayee::History(target.clone()),
        named("Cafe"),
        named("cafe old"),
    ] {
        db.assign(IMPORTED, payee, true).await;
    }
    let link = db.link(IMPORTED).await.unwrap();
    assert_eq!(link.payee_id.as_deref(), Some(source.as_str()));
    assert_eq!(db.sent().len(), before);

    db.assign(PLAIN, AutomaticPayee::Rule(source.clone()), false)
        .await;
    let new_link = db.link(PLAIN).await.unwrap();
    assert_eq!(new_link.payee_id.as_deref(), Some(target.as_str()));

    // The delete of the target as it arrives from another device.
    db.execute(&format!(
        "DELETE FROM spending_payees WHERE id = '{target}'"
    ));
    let directory = db.repo.directory().await.unwrap();
    assert_eq!(directory.payee_of(&link).unwrap().id, source);
    assert!(directory.payee_of(&new_link).is_none());
}

/// The history keeps a renamed payee attached to its imported name, whether
/// the app or the user set it. A rule's links do not count.
#[tokio::test]
async fn a_renamed_payee_still_resolves_its_imported_name() {
    for by_hand in [false, true] {
        let db = Db::new();
        let cafe = db.create("CAFE*3021").await.id;
        if by_hand {
            let row = [IMPORTED.to_string()];
            db.repo.set_manual(&row, Some(cafe.clone())).await.unwrap();
        } else {
            db.assign(IMPORTED, named("CAFE*3021"), false).await;
        }
        db.rename(&cafe, "Corner Cafe").await.unwrap();

        let history = db.repo.history().await.unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].by_hand, by_hand);
        let directory = db.repo.directory().await.unwrap();
        let resolved = PayeeHistory::new(&history, &directory);
        assert_eq!(resolved.payee_for("cafe*3021"), Some(cafe.as_str()));

        db.execute("UPDATE spending_activity_payees SET source = 'rule'");
        assert!(db.repo.history().await.unwrap().is_empty());
    }
}
