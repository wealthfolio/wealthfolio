#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]
//! Local writes of payees: what they check, what they leave alone and what
//! they send to the other devices.

mod common;

use std::sync::Arc;

use diesel::connection::SimpleConnection;
use diesel::prelude::*;
use wealthfolio_core::sync::{SyncEntity, SyncOperation};
use wealthfolio_spending::categorization_rules::{
    CategorizationRule, CategorizationRulesRepositoryTrait, NewCategorizationRule, RuleMatchType,
    UpdateCategorizationRule,
};
use wealthfolio_spending::payees::{
    accepts_automatic_payee, ActivityPayee, AutomaticPayee, AutomaticPayeeAssignment, ClearedPayee,
    NewPayee, PayeeHistory, PayeeLinkState, PayeeRepositoryTrait, PayeeService, PayeeSummary,
    UpdatePayee,
};
use wealthfolio_storage_sqlite::db::{self, get_connection};
use wealthfolio_storage_sqlite::schema::{
    entity_images, spending_activity_payees, spending_payees,
};
use wealthfolio_storage_sqlite::spending::categorization_rules::CategorizationRulesRepository;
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
    rules: CategorizationRulesRepository,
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
                 'import', NULL, '2026-03-10', '2026-03-10');",
                activity(IMPORTED, "CSV", "NULL"),
                activity(PLAIN, "MANUAL", "NULL"),
                activity(BROKER, "SNAPTRADE", "'provider-1'"),
            ))
            .unwrap();
        let repo = Arc::new(PayeeRepository::new(pool.clone(), writer.clone()));
        Self {
            service: PayeeService::new(repo.clone()),
            rules: CategorizationRulesRepository::new(pool.clone(), writer.clone()),
            sync: AppSyncRepository::new(pool.clone(), writer),
            pool,
            repo,
            _dir: dir,
        }
    }

    async fn create(&self, name: &str) -> PayeeSummary {
        self.service
            .find_or_create(NewPayee {
                name: name.to_string(),
                ..NewPayee::default()
            })
            .await
            .unwrap()
    }

    async fn rename(&self, id: &str, name: &str) -> anyhow::Result<PayeeSummary> {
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
    // A rename to a brand's name attaches it, as creating the payee does,
    // unless the same edit chooses the brand.
    let back = db.rename(&netflix.id, "Netflix").await.unwrap();
    assert_eq!(back.brand_key.as_deref(), Some("netflix"));
    let rename = |name: &str, brand_key: Option<&str>| UpdatePayee {
        name: Some(name.to_string()),
        ..patch(brand_key)
    };
    let chosen = db
        .service
        .update(&netflix.id, rename("Spotify", None))
        .await
        .unwrap();
    assert_eq!(chosen.brand_key, None);
    let same_name = db.rename(&netflix.id, " SPOTIFY ").await.unwrap();
    assert_eq!(same_name.brand_key, None, "the name did not change");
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

    // The name then finds the payee renamed to it, also when the payee the
    // merged one shows is older.
    let target = db.create("Target").await;
    let merged = db.create("Merged").await;
    db.service.merge(&merged.id, &target.id).await.unwrap();
    let renamed = db.create("Other").await;
    db.rename(&renamed.id, "Merged").await.unwrap();
    assert_eq!(db.create("MERGED").await.id, renamed.id);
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
    let directory = db.repo.directory().await.unwrap();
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

/// The recurring payment a transaction is kept with is not its payee's to
/// change: another payee set by hand, and finding it automatically again,
/// leave it.
#[tokio::test]
async fn a_payee_change_keeps_the_recurring_payment() {
    let db = Db::new();
    let cafe = db.create("Cafe").await;
    db.execute(&format!(
        "UPDATE spending_activity_payees SET subscription_id = 'sub-1' \
         WHERE activity_id = '{IMPORTED}'"
    ));
    let row = [IMPORTED.to_string()];
    db.repo.set_manual(&row, Some(cafe.id)).await.unwrap();
    assert_eq!(
        db.link(IMPORTED).await.unwrap().subscription_id.as_deref(),
        Some("sub-1")
    );
    db.repo.resume_automatic(&row).await.unwrap();
    let link = db.link(IMPORTED).await.unwrap();
    assert_eq!(
        (link.payee_id, link.subscription_id.as_deref()),
        (None, Some("sub-1"))
    );

    // Also on a transaction without an imported name, whose row would
    // otherwise go.
    let plain = [PLAIN.to_string()];
    db.repo
        .set_manual(&plain, Some(db.create("Bakery").await.id))
        .await
        .unwrap();
    db.execute(&format!(
        "UPDATE spending_activity_payees SET subscription_id = 'sub-2' \
         WHERE activity_id = '{PLAIN}'"
    ));
    db.repo.resume_automatic(&plain).await.unwrap();
    let link = db.link(PLAIN).await.unwrap();
    assert_eq!(
        (link.payee_id, link.subscription_id.as_deref()),
        (None, Some("sub-2"))
    );
}

/// A payee the user cleared is put back with the source it had: one a rule
/// found is a rule's again, so a later run may change it and it is no
/// correction, and a row that had none is unresolved again. Setting it by hand
/// instead would make every one the user's own choice.
#[tokio::test]
async fn a_cleared_payee_is_put_back_with_its_source() {
    let db = Db::new();
    let (by_rule, chosen, newer) = (
        db.create("By rule").await.id,
        db.create("Chosen").await.id,
        db.create("Newer").await.id,
    );
    let before = |link: Option<ActivityPayee>| {
        link.map(|link| PayeeLinkState {
            payee_id: link.payee_id,
            source: link.source,
        })
    };
    let state = async |activity: &str| before(db.link(activity).await);
    let cleared = async |activity: &str| ClearedPayee {
        activity_id: activity.to_string(),
        link: state(activity).await,
    };

    // A rule's payee on the imported row, the user's own on the broker row,
    // and no row at all on the plain one.
    db.assign(IMPORTED, AutomaticPayee::Rule(by_rule.clone()), false)
        .await;
    db.repo
        .set_manual(&[BROKER.to_string()], Some(chosen.clone()))
        .await
        .unwrap();
    let was = [
        cleared(IMPORTED).await,
        cleared(BROKER).await,
        cleared(PLAIN).await,
    ];
    assert_eq!(was[0].link.as_ref().unwrap().source, "rule");
    assert_eq!(was[2].link, None);

    let all = [IMPORTED, BROKER, PLAIN].map(str::to_string);
    db.repo.set_manual(&all, None).await.unwrap();
    for activity in &all {
        let link = state(activity).await.unwrap();
        assert_eq!((link.payee_id, link.source.as_str()), (None, "manual"));
    }

    assert_eq!(db.repo.restore_cleared(was.to_vec()).await.unwrap(), 3);
    assert_eq!(state(IMPORTED).await, was[0].link);
    assert_eq!(state(BROKER).await, was[1].link);
    assert_eq!(state(PLAIN).await, None);
    let link = db.link(IMPORTED).await.unwrap();
    assert_eq!(link.imported_name.as_deref(), Some("CAFE*3021"));
    // The rule's payee is automatic again: a run that overwrites may change it.
    let directory = db.repo.directory().await.unwrap();
    assert!(accepts_automatic_payee(Some(&link), &directory, true));
    // None of it is a correction; only the user's own choice is in the history.
    let history = db.repo.history().await.unwrap();
    assert!(history.iter().all(|link| !link.by_hand));

    // A row whose payee was chosen again since keeps that choice, and one
    // that is not cleared is not touched.
    db.repo.set_manual(&all, None).await.unwrap();
    db.repo
        .set_manual(&[IMPORTED.to_string()], Some(newer.clone()))
        .await
        .unwrap();
    assert_eq!(db.repo.restore_cleared(was.to_vec()).await.unwrap(), 2);
    let link = state(IMPORTED).await.unwrap();
    assert_eq!(
        (link.payee_id, link.source.as_str()),
        (Some(newer), "manual")
    );
    assert_eq!(db.repo.restore_cleared(was.to_vec()).await.unwrap(), 0);

    // One that was already cleared by hand stays as it is.
    db.repo.set_manual(&all[..1], None).await.unwrap();
    let again = [cleared(IMPORTED).await];
    assert_eq!(db.repo.restore_cleared(again.to_vec()).await.unwrap(), 0);

    // A payee that is gone is not put back: the row stays cleared.
    let gone = ClearedPayee {
        activity_id: IMPORTED.to_string(),
        link: Some(PayeeLinkState {
            payee_id: Some("deleted".into()),
            source: "rule".into(),
        }),
    };
    assert_eq!(db.repo.restore_cleared(vec![gone]).await.unwrap(), 0);
    let link = state(IMPORTED).await.unwrap();
    assert_eq!((link.payee_id, link.source.as_str()), (None, "manual"));
}

/// Clearing the payees rules set checks each row when it writes: a payee set
/// by hand or by an import since stays. A cleared row keeps its imported name
/// as an unresolved import; one that held nothing else goes.
#[tokio::test]
async fn only_a_payee_a_rule_set_is_cleared_as_stale() {
    let db = Db::new();
    let cafe = db.create("Cafe").await;
    let rows = [IMPORTED.to_string(), PLAIN.to_string(), BROKER.to_string()];
    db.execute(&format!(
        "UPDATE spending_activity_payees SET payee_id = '{0}', source = 'rule' \
         WHERE activity_id = '{IMPORTED}'; \
         INSERT INTO spending_activity_payees VALUES ('{PLAIN}', '{0}', NULL, 'rule', NULL, \
         '2026-03-10', '2026-03-10'); \
         INSERT INTO spending_activity_payees VALUES ('{BROKER}', '{0}', NULL, 'manual', NULL, \
         '2026-03-10', '2026-03-10');",
        cafe.id
    ));

    assert_eq!(db.repo.clear_rule_payees(&rows).await.unwrap(), 2);
    let imported = db.link(IMPORTED).await.unwrap();
    assert_eq!(
        (imported.payee_id, imported.imported_name.as_deref()),
        (None, Some("CAFE*3021"))
    );
    assert_eq!(imported.source, "import");
    assert!(db.link(PLAIN).await.is_none());
    assert_eq!(
        db.link(BROKER).await.unwrap().payee_id,
        Some(cafe.id.clone())
    );

    db.assign(IMPORTED, AutomaticPayee::History(cafe.id.clone()), false)
        .await;
    assert_eq!(db.repo.clear_rule_payees(&rows).await.unwrap(), 0);
    assert_eq!(db.link(IMPORTED).await.unwrap().payee_id, Some(cafe.id));
}

/// Undoing an accepted suggestion deletes the payee it created only when
/// nothing names it by then.
#[tokio::test]
async fn only_a_payee_nothing_names_is_deleted_if_unused() {
    let db = Db::new();
    let (linked, in_rule, matched, recurring, merged, target, unused) = (
        db.create("Linked").await,
        db.create("In rule").await,
        db.create("Matched").await,
        db.create("Recurring").await,
        db.create("Merged").await,
        db.create("Target").await,
        db.create("Unused").await,
    );
    db.repo
        .set_manual(&[IMPORTED.to_string()], Some(linked.id.clone()))
        .await
        .unwrap();
    db.execute(&format!(
        "INSERT INTO spending_categorization_rules (id, name, pattern, match_type, payee_id) \
         VALUES ('r1', 'R1', 'CAFE', 'contains', '{}')",
        in_rule.id
    ));
    db.execute(&format!(
        "INSERT INTO spending_categorization_rules (id, name, pattern, match_type, match_payee_id) \
         VALUES ('r2', 'R2', '', 'payee', '{}')",
        matched.id
    ));
    db.execute(&format!(
        "INSERT INTO spending_subscriptions VALUES ('sub-1', '{}', 'outflow', 'USD', \
         'monthly', '2026-01-01', '10', 'active', 't', 't', 0)",
        recurring.id
    ));
    db.repo.merge(&merged.id, &target.id).await.unwrap();

    for payee in [&linked, &in_rule, &matched, &recurring, &merged, &target] {
        assert!(
            !db.repo.delete_if_unused(&payee.id).await.unwrap(),
            "{} is kept",
            payee.name
        );
    }
    assert!(db.repo.delete_if_unused(&unused.id).await.unwrap());
    assert!(!db.repo.delete_if_unused(&unused.id).await.unwrap());
    let left: Vec<String> = db
        .repo
        .directory()
        .await
        .unwrap()
        .shown()
        .map(|payee| payee.name.clone())
        .collect();
    assert!(!left.contains(&"Unused".to_string()));
    assert!(left.contains(&"Target".to_string()));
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
    for payee in [&cafe, &roaster, &other] {
        db.execute(&format!(
            "INSERT INTO entity_images VALUES ('payee:{0}:logo', 'payee', '{0}', 'logo', \
             'image/png', '{1}', 'sha', 1, 1, 't', 't')",
            payee.id, payee.name
        ));
    }
    let logos = || -> Vec<(String, String)> {
        entity_images::table
            .select((entity_images::entity_id, entity_images::data))
            .order(entity_images::entity_id)
            .load(&mut get_connection(&db.pool).unwrap())
            .unwrap()
    };
    let mut all = [&cafe, &roaster, &other].map(|p| (p.id.clone(), p.name.clone()));
    all.sort();

    db.service.merge(&cafe.id, &roaster.id).await.unwrap();
    // A merge rewrites no image: the transaction shows the payee kept, whose
    // logo is its own.
    assert_eq!(logos(), all);
    let directory = db.repo.directory().await.unwrap();
    let shown = directory
        .payee_of(&db.link(IMPORTED).await.unwrap())
        .unwrap();
    assert_eq!(shown.id, roaster.id);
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
    let directory = db.repo.directory().await.unwrap();
    assert!(directory.get(&cafe.id).is_none());
    assert!(directory.get(&other.id).is_some());
    // Its logo goes by trigger on every device, so no event is needed for it.
    assert_eq!(logos(), [(other.id, other.name)]);
}

/// Deleting a payee leaves its transactions unresolved, not cleared by hand,
/// so a payee rule fills them on the next run. A row the user cleared by hand
/// stays cleared. A row with an imported name keeps naming the deleted payee,
/// so the next pass does not create it again from that name.
#[tokio::test]
async fn a_rule_fills_the_transactions_of_a_deleted_payee_on_the_next_run() {
    let db = Db::new();
    let (cafe, roaster) = (db.create("Cafe").await, db.create("Roaster").await);
    db.repo
        .set_manual(
            &[IMPORTED.to_string(), PLAIN.to_string()],
            Some(cafe.id.clone()),
        )
        .await
        .unwrap();
    db.repo
        .set_manual(&[BROKER.to_string()], None)
        .await
        .unwrap();

    db.service.delete(&cafe.id).await.unwrap();
    let payees = db.payee_count();
    db.assign(IMPORTED, named("CAFE*3021"), false).await;
    for activity_id in [PLAIN, BROKER] {
        db.assign(activity_id, AutomaticPayee::Rule(roaster.id.clone()), false)
            .await;
    }

    let state = |link: Option<ActivityPayee>| {
        link.map(|link| (link.payee_id, link.imported_name, link.source))
    };
    assert_eq!(
        state(db.link(PLAIN).await),
        Some((Some(roaster.id.clone()), None, "rule".into()))
    );
    assert_eq!(
        state(db.link(BROKER).await),
        Some((None, None, "manual".into())),
        "cleared by hand"
    );
    assert_eq!(
        state(db.link(IMPORTED).await),
        Some((
            Some(cafe.id.clone()),
            Some("CAFE*3021".into()),
            "manual".into()
        )),
        "stays deleted"
    );
    assert_eq!(db.payee_count(), payees, "not created again");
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
    let changed = db.repo.assign_automatic(assignments, false).await.unwrap();
    assert_eq!(changed, 3);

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
/// does a payee deleted elsewhere; one a rule or an import set changes only when the run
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
        // Deleted here, its rows are left unresolved for the rule to fill.
        db.assign(BROKER, rule(&found), overwrite).await;
        let link = db.link(BROKER).await.unwrap();
        assert_eq!(link.payee_id.as_deref(), Some(found.as_str()));
        // A row naming a payee this device does not have, as one deleted
        // on another device, stays as it is.
        db.execute(&format!(
            "UPDATE spending_activity_payees SET payee_id = '{gone}', source = 'rule' \
             WHERE activity_id = '{BROKER}'"
        ));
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
        let changed = db.repo.assign_automatic(batch, overwrite).await.unwrap();
        assert_eq!(changed, 1, "not the one whose payee is gone");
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
        assert!(history[0].imported);
        let directory = db.repo.directory().await.unwrap();
        let resolved = PayeeHistory::new(&history, &directory);
        assert_eq!(resolved.payee_for("cafe*3021"), Some(cafe.as_str()));

        db.execute("UPDATE spending_activity_payees SET source = 'rule'");
        assert!(db.repo.history().await.unwrap().is_empty());
    }
}

/// A row without an imported name is in the history under its description,
/// else its note; a blank description, as a cleared one is stored, is none.
/// A row with neither is not in it.
#[tokio::test]
async fn the_history_reads_the_description_then_the_note_of_a_row_without_an_imported_name() {
    let db = Db::new();
    let cafe = db.create("Cafe").await.id;
    let row = [PLAIN.to_string()];
    db.repo.set_manual(&row, Some(cafe.clone())).await.unwrap();
    assert!(db.repo.history().await.unwrap().is_empty());

    let text_of = |history: Vec<wealthfolio_spending::payees::PayeeHistoryLink>| {
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].payee_id.as_deref(), Some(cafe.as_str()));
        assert!(history[0].by_hand);
        assert!(!history[0].imported, "a description or note");
        history[0].text.clone()
    };
    db.execute(&format!(
        "UPDATE activities SET description = '', notes = 'lunch' WHERE id = '{PLAIN}'"
    ));
    assert_eq!(text_of(db.repo.history().await.unwrap()), "lunch");
    db.execute(&format!(
        "UPDATE activities SET description = 'JOES DINER 0042' WHERE id = '{PLAIN}'"
    ));
    assert_eq!(text_of(db.repo.history().await.unwrap()), "JOES DINER 0042");

    // A row the user cleared is in it, by hand and with no payee.
    db.repo.set_manual(&row, None).await.unwrap();
    let history = db.repo.history().await.unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].payee_id, None);
    assert!(history[0].by_hand);
    assert_eq!(history[0].text, "JOES DINER 0042");
}

/// A new rule; `payee_rule` matches the payee instead of the text.
fn text_rule(id: &str) -> NewCategorizationRule {
    serde_json::from_value(serde_json::json!({"id": id, "name": id, "pattern": "CAFE"})).unwrap()
}

fn payee_rule(id: &str, payee_id: &str) -> NewCategorizationRule {
    NewCategorizationRule {
        match_type: RuleMatchType::Payee,
        match_payee_id: Some(payee_id.to_string()),
        ..text_rule(id)
    }
}

impl Db {
    async fn rule(&self, id: &str) -> CategorizationRule {
        self.rules.get(id).await.unwrap().unwrap()
    }

    /// The edit, also as a reviewed one, which must end the same way.
    async fn edit_rule(
        &self,
        id: &str,
        reviewed: bool,
        patch: UpdateCategorizationRule,
    ) -> anyhow::Result<CategorizationRule> {
        if reviewed {
            let expected = self.rule(id).await;
            return self.rules.update_reviewed(expected, patch).await;
        }
        self.rules.update(id, patch).await
    }
}

/// A rule stores the payee that is shown, must name one that exists, and sends
/// both payee fields, null included.
#[tokio::test]
async fn a_new_rule_names_a_payee_that_exists() {
    let db = Db::new();
    let old = db.create("Old").await.id;
    let cafe = db.create("Cafe").await.id;
    db.service.merge(&old, &cafe).await.unwrap();

    let sets = |id: &str, payee: &str| NewCategorizationRule {
        payee_id: Some(payee.to_string()),
        ..text_rule(id)
    };
    let created = db.rules.create(sets("sets", &old)).await.unwrap();
    assert_eq!(created.payee_id.as_deref(), Some(cafe.as_str()));
    let created = db.rules.create(payee_rule("matches", &old)).await.unwrap();
    assert_eq!(created.match_payee_id.as_deref(), Some(cafe.as_str()));
    assert_eq!(created.match_type, RuleMatchType::Payee);
    assert_eq!(created.pattern, "", "not used");
    assert_eq!(db.rule("matches").await, created);
    db.rules.create(text_rule("text")).await.unwrap();
    let sent: Vec<_> = db
        .sent()
        .into_iter()
        .filter(|event| event.0 == SyncEntity::SpendingCategorizationRule)
        .map(|event| {
            let field = |key: &str| event.3.as_object().unwrap()[key].clone();
            (event.1, field("payee_id"), field("match_payee_id"))
        })
        .collect();
    let null = serde_json::Value::Null;
    assert_eq!(
        sent,
        [
            ("sets".to_string(), cafe.clone().into(), null.clone()),
            ("matches".to_string(), null.clone(), cafe.into()),
            ("text".to_string(), null.clone(), null),
        ]
    );

    assert!(db.rules.create(sets("missing", "gone")).await.is_err());
    assert!(db
        .rules
        .create(payee_rule("missing", "gone"))
        .await
        .is_err());
    let mut untargeted = payee_rule("missing", "gone");
    untargeted.match_payee_id = None;
    assert!(db.rules.create(untargeted).await.is_err(), "the database");
    let both = NewCategorizationRule {
        taxonomy_id: Some("spending_categories".into()),
        category_id: Some("cat_groceries".into()),
        ..sets("both", &old)
    };
    assert!(db.rules.create(both).await.is_err(), "the database");
    assert_eq!(db.rules.list().await.unwrap().len(), 3);
}

/// A rule sets a payee or a category: an edit that would leave it setting
/// both is refused.
#[tokio::test]
async fn an_edit_cannot_leave_a_rule_that_sets_a_payee_and_a_category() {
    for reviewed in [false, true] {
        let db = Db::new();
        let cafe = db.create("Cafe").await.id;
        let sets = NewCategorizationRule {
            payee_id: Some(cafe.clone()),
            ..text_rule("sets")
        };
        db.rules.create(sets).await.unwrap();
        let add_category = UpdateCategorizationRule {
            taxonomy_id: Some(Some("spending_categories".into())),
            category_id: Some(Some("cat_groceries".into())),
            ..Default::default()
        };
        assert!(db
            .edit_rule("sets", reviewed, add_category.clone())
            .await
            .is_err());
        let swap = UpdateCategorizationRule {
            payee_id: Some(None),
            ..add_category
        };
        let edited = db.edit_rule("sets", reviewed, swap).await.unwrap();
        assert_eq!(edited.payee_id, None);
        assert_eq!(edited.category_id.as_deref(), Some("cat_groceries"));
    }
}

/// An edit is checked as the rule it would leave: what is matched and the
/// payee it names change together, and text a rule starts to match must be
/// new, as the pattern of a rule that matches a payee is empty.
#[tokio::test]
async fn an_edit_cannot_leave_a_rule_that_matches_everything() {
    for reviewed in [false, true] {
        let db = Db::new();
        let cafe = db.create("Cafe").await.id;
        db.rules.create(payee_rule("rule", &cafe)).await.unwrap();
        let before = db.rule("rule").await;
        let to_text = |pattern: Option<&str>| UpdateCategorizationRule {
            match_type: Some(RuleMatchType::Contains),
            match_payee_id: Some(None),
            pattern: pattern.map(str::to_string),
            ..Default::default()
        };
        for patch in [
            UpdateCategorizationRule {
                match_payee_id: Some(None),
                ..Default::default()
            },
            UpdateCategorizationRule {
                match_type: Some(RuleMatchType::Contains),
                pattern: Some("CAFE".to_string()),
                ..Default::default()
            },
            UpdateCategorizationRule {
                payee_id: Some(Some(cafe.clone())),
                ..Default::default()
            },
            to_text(None),
            to_text(Some("")),
            to_text(Some("  ")),
        ] {
            let edit = db.edit_rule("rule", reviewed, patch.clone()).await;
            assert!(edit.is_err(), "{patch:?}");
            assert_eq!(db.rule("rule").await, before);
        }

        let text = db
            .edit_rule("rule", reviewed, to_text(Some("CAFE")))
            .await
            .unwrap();
        assert_eq!(
            (text.pattern.as_str(), text.match_payee_id.as_deref()),
            ("CAFE", None)
        );
        let to_payee = UpdateCategorizationRule {
            match_type: Some(RuleMatchType::Payee),
            match_payee_id: Some(Some(cafe.clone())),
            ..Default::default()
        };
        let matches = db.edit_rule("rule", reviewed, to_payee).await.unwrap();
        assert_eq!(
            (matches.pattern.as_str(), matches.match_payee_id.as_deref()),
            ("", Some(cafe.as_str()))
        );

        // A text rule with an empty pattern keeps working as it did.
        let mut empty = text_rule("empty");
        empty.pattern.clear();
        db.rules.create(empty).await.unwrap();
        let rename = UpdateCategorizationRule {
            name: Some("Renamed".to_string()),
            ..Default::default()
        };
        assert!(db.edit_rule("empty", reviewed, rename).await.is_ok());
    }
}

/// A rule whose payee was deleted can still be edited and cleared. Only a
/// payee the edit chooses is checked.
#[tokio::test]
async fn an_unrelated_edit_keeps_a_payee_that_is_gone() {
    let db = Db::new();
    let gone = db.create("Gone").await.id;
    let cafe = db.create("Cafe").await.id;
    let sets = NewCategorizationRule {
        payee_id: Some(gone.clone()),
        ..text_rule("sets")
    };
    db.rules.create(sets).await.unwrap();
    db.rules.create(payee_rule("matches", &gone)).await.unwrap();
    db.service.delete(&gone).await.unwrap();

    // The editor sends the stored payees back with any edit.
    let sets = UpdateCategorizationRule {
        name: Some("Renamed".to_string()),
        payee_id: Some(Some(gone.clone())),
        match_payee_id: Some(None),
        ..Default::default()
    };
    let edited = db.rules.update("sets", sets).await.unwrap();
    assert_eq!(edited.payee_id.as_deref(), Some(gone.as_str()));
    let rename = UpdateCategorizationRule {
        name: Some("Renamed".to_string()),
        ..Default::default()
    };
    let edited = db.rules.update("matches", rename).await.unwrap();
    assert_eq!(edited.match_payee_id.as_deref(), Some(gone.as_str()));

    let choose = |id: &str| UpdateCategorizationRule {
        match_payee_id: Some(Some(id.to_string())),
        ..Default::default()
    };
    assert!(db.rules.update("matches", choose("other")).await.is_err());
    let edited = db.rules.update("matches", choose(&cafe)).await.unwrap();
    assert_eq!(edited.match_payee_id, Some(cafe));
    let clear = UpdateCategorizationRule {
        payee_id: Some(None),
        ..Default::default()
    };
    let edited = db.rules.update("sets", clear).await.unwrap();
    assert_eq!(edited.payee_id, None);
    let (.., payload) = db.sent().pop().unwrap();
    assert_eq!(payload["payee_id"], serde_json::Value::Null);
    assert!(payload.as_object().unwrap().contains_key("payee_id"));
}

/// An add-on saving its rule again keeps the payee the user attached. It
/// cannot replace a rule the user changed to match a payee.
#[tokio::test]
async fn an_addon_keeps_the_payees_of_its_rule() {
    let db = Db::new();
    let cafe = db.create("Cafe").await.id;
    let id = "addon:bank:1";
    db.rules.upsert(text_rule(id)).await.unwrap();
    let attach = UpdateCategorizationRule {
        payee_id: Some(Some(cafe.clone())),
        ..Default::default()
    };
    db.rules.update(id, attach).await.unwrap();
    let mut saved_again = text_rule(id);
    saved_again.pattern = "BAKERY".to_string();
    let saved = db.rules.upsert(saved_again.clone()).await.unwrap();
    assert_eq!(saved.pattern, "BAKERY");
    assert_eq!(saved.payee_id.as_deref(), Some(cafe.as_str()));

    let to_payee = UpdateCategorizationRule {
        match_type: Some(RuleMatchType::Payee),
        payee_id: Some(None),
        match_payee_id: Some(Some(cafe)),
        ..Default::default()
    };
    let before = db.rules.update(id, to_payee).await.unwrap();
    assert!(db.rules.upsert(saved_again.clone()).await.is_err());
    assert_eq!(db.rule(id).await, before);

    db.rules.delete(id).await.unwrap();
    let recreated = db.rules.upsert(saved_again).await.unwrap();
    assert_eq!(recreated.match_type, RuleMatchType::Contains);
}

/// The list has the payees shown, by name, each with those merged into it, so
/// a rule that names a merged one can be told from one whose payee is gone.
#[tokio::test]
async fn the_list_names_the_payees_merged_into_each() {
    let db = Db::new();
    let old = db.create("Z old").await.id;
    let older = db.create("Older").await.id;
    let cafe = db.create("cafe").await.id;
    let bakery = db.create("Bakery").await.id;
    db.service.merge(&older, &old).await.unwrap();
    db.service.merge(&old, &cafe).await.unwrap();
    let listed = db.service.list().await.unwrap();
    let listed: Vec<_> = listed
        .into_iter()
        .map(|item| (item.payee.id, item.merged_ids))
        .collect();
    let mut merged = vec![old, older];
    merged.sort();
    assert_eq!(listed, [(bakery, vec![]), (cafe, merged)]);
}
